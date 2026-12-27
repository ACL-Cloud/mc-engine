//! File replacement that survives a crash, a full disk and a power cut.

use std::{
    collections::BTreeMap,
    fs::{File, Metadata},
    hash::{BuildHasher, BuildHasherDefault, DefaultHasher},
    io::{Error, ErrorKind, Result, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

/// Writers of the same path share its temporary file, so they take turns.
static PATH_LOCKS: [Mutex<()>; 16] = [const { Mutex::new(()) }; 16];

/// What this process last put on disk at a path. Most files of a save did not change since the
/// one before, and waiting for the disk is what makes a save slow.
#[derive(PartialEq, Eq)]
struct OnDisk {
    content: u64,
    length: u64,
    modified: Option<SystemTime>,
    /// Tells apart files written within the precision of `modified`.
    #[cfg(unix)]
    inode: u64,
}

static ON_DISK: Mutex<BTreeMap<PathBuf, OnDisk>> = Mutex::new(BTreeMap::new());
const MAX_REMEMBERED: usize = 10_000;

impl OnDisk {
    fn new(file: &Metadata, bytes: &[u8]) -> Self {
        Self {
            content: BuildHasherDefault::<DefaultHasher>::default().hash_one(bytes),
            length: file.len(),
            modified: file.modified().ok(),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(file),
        }
    }
}

/// Replaces the content of `path`. After an interruption at any point the file holds either the
/// old or the new content, never a part of it, and once this returns the new content is on disk.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let on_disk = || ON_DISK.lock().unwrap_or_else(PoisonError::into_inner);
    if let Ok(file) = std::fs::metadata(path)
        && on_disk().get(path) == Some(&OnDisk::new(&file, bytes))
    {
        return Ok(());
    }
    let file = replace(path, |file| file.write_all(bytes), File::sync_all)?;
    let mut on_disk = on_disk();
    if on_disk.len() >= MAX_REMEMBERED {
        on_disk.clear();
    }
    on_disk.insert(path.to_path_buf(), OnDisk::new(&file, bytes));
    Ok(())
}

/// Like `write_atomic`, with the content produced by `write`.
pub fn write_atomic_with<E: From<Error>>(
    path: &Path,
    write: impl FnOnce(&mut File) -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    replace(path, write, File::sync_all).map(|_| ())
}

/// Returns the metadata of the new file.
fn replace<E: From<Error>>(
    path: &Path,
    write: impl FnOnce(&mut File) -> std::result::Result<(), E>,
    sync: impl FnOnce(&File) -> Result<()>,
) -> std::result::Result<Metadata, E> {
    let name = path
        .file_name()
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "path has no file name"))?;
    let mut temp_name = name.to_os_string();
    temp_name.push(".tmp");
    let temp = path.with_file_name(temp_name);

    let hash = BuildHasherDefault::<DefaultHasher>::default().hash_one(path);
    let _turn = PATH_LOCKS[hash as usize % PATH_LOCKS.len()]
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    create_dir_all_synced(parent_of(path))?;
    let result = (|| {
        let mut file = File::create(&temp)?;
        write(&mut file)?;
        // Without this the rename can reach the disk before the data does.
        sync(&file)?;
        let metadata = file.metadata()?;
        drop(file);
        std::fs::rename(&temp, path)?;
        Ok(metadata)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
        return result;
    }
    // The rename itself lives in the directory.
    sync_dir(parent_of(path))?;
    result
}

/// Creates `dir` and its missing parents, and syncs the directories that hold the new entries.
pub fn create_dir_all_synced(dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() || dir.is_dir() {
        return Ok(());
    }
    let missing: Vec<PathBuf> = dir
        .ancestors()
        .take_while(|dir| !dir.as_os_str().is_empty() && !dir.is_dir())
        .map(Path::to_path_buf)
        .collect();
    std::fs::create_dir_all(dir)?;
    missing
        .iter()
        .rev()
        .try_for_each(|dir| sync_dir(parent_of(dir)))
}

/// Makes created, renamed and removed entries of `dir` reach the disk.
pub fn sync_dir(dir: &Path) -> Result<()> {
    // Windows cannot open a directory as a file; NTFS journals its entries.
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Runs `write` on every item, several at a time: a disk syncs many files at once in about the
/// time of one.
pub fn write_together<T: Sync, R: Send>(items: &[T], write: impl Fn(&T) -> R + Sync) -> Vec<R> {
    const WRITERS: usize = 32;
    if items.len() < 2 {
        return items.iter().map(write).collect();
    }
    let write = &write;
    std::thread::scope(|scope| {
        let writers: Vec<_> = items
            .chunks(items.len().div_ceil(WRITERS))
            .map(|chunk| scope.spawn(move || chunk.iter().map(write).collect::<Vec<R>>()))
            .collect();
        writers
            .into_iter()
            .flat_map(|writer| {
                writer
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    })
}

fn parent_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn only_a_file_that_is_already_on_disk_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        let modified = || std::fs::metadata(&path).unwrap().modified().unwrap();
        let pause = || std::thread::sleep(std::time::Duration::from_millis(20));
        // Same content, but not written by this process: it may not be on disk yet.
        std::fs::write(&path, b"one").unwrap();
        let found = modified();
        pause();
        write_atomic(&path, b"one").unwrap();
        let written = modified();
        assert_ne!(written, found);
        pause();
        write_atomic(&path, b"one").unwrap();
        assert_eq!(modified(), written);

        std::fs::write(&path, b"two").unwrap();
        write_atomic(&path, b"one").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"one");
        std::fs::remove_file(&path).unwrap();
        write_atomic(&path, b"one").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"one");
    }

    #[test]
    fn files_written_together_overlap_and_keep_their_order() {
        let dir = tempfile::tempdir().unwrap();
        let numbers: Vec<usize> = (0..20).collect();
        let busy = std::sync::Barrier::new(2);
        let results = write_together(&numbers, |&number| {
            // Only passes when two writers run at the same time.
            if number == 0 || number == 19 {
                busy.wait();
            }
            write_atomic(&dir.path().join(number.to_string()), b"x").map(|()| number)
        });
        let results: Vec<usize> = results.into_iter().map(Result::unwrap).collect();
        assert_eq!(results, numbers);
        assert_eq!(entries(dir.path()), 20);
        assert!(write_together(&[] as &[u8], |_| ()).is_empty());
    }

    #[test]
    fn replaces_the_content_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/player.dat");
        write_atomic(&path, b"old").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(entries(path.parent().unwrap()), 1);
    }

    #[test]
    fn an_interrupted_write_keeps_the_old_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.dat");
        write_atomic(&path, b"old").unwrap();

        let result = write_atomic_with(&path, |file| {
            file.write_all(b"ne")?;
            Err(Error::from(ErrorKind::StorageFull))
        });
        assert_eq!(result.unwrap_err().kind(), ErrorKind::StorageFull);
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(entries(dir.path()), 1);
    }

    #[test]
    fn a_failed_sync_keeps_the_old_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("level.dat");
        write_atomic(&path, b"old").unwrap();
        let result = replace(
            &path,
            |file| file.write_all(b"new"),
            |_| Err(Error::other("sync failed")),
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
    }

    #[test]
    fn concurrent_writers_never_mix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.dat");
        std::thread::scope(|scope| {
            for byte in 0..8u8 {
                let path = &path;
                scope.spawn(move || {
                    for _ in 0..20 {
                        write_atomic(path, &vec![byte; 1000 + usize::from(byte)]).unwrap();
                    }
                });
            }
        });
        let content = std::fs::read(&path).unwrap();
        assert_eq!(content.len(), 1000 + usize::from(content[0]));
        assert!(content.iter().all(|byte| *byte == content[0]));
    }
}
