//! Writes the small JSON files of `data/` away from the thread that changed them: each write waits
//! for the disk, which takes a second when it is busy, and a command runs inside the tick.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    thread,
};

use pumpkin_util::fs::write_atomic;
use tracing::warn;

struct Queue {
    /// The newest content of each file still to write.
    pending: BTreeMap<PathBuf, String>,
    writing: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    pending: BTreeMap::new(),
    writing: false,
});
static IDLE: Condvar = Condvar::new();

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes `content` soon. [`flush`] waits for it.
pub(super) fn write_later(path: PathBuf, content: String) {
    let mut queue = queue();
    queue.pending.insert(path, content);
    if queue.writing {
        return;
    }
    queue.writing = true;
    drop(queue);
    if thread::Builder::new()
        .name("Data-Writer".into())
        .spawn(write_pending)
        .is_err()
    {
        write_pending();
    }
}

fn write_pending() {
    loop {
        let mut queue = queue();
        let Some((path, content)) = queue.pending.pop_first() else {
            queue.writing = false;
            IDLE.notify_all();
            return;
        };
        drop(queue);
        if let Err(error) = write_atomic(&path, content.as_bytes()) {
            warn!("Couldn't write {}. Reason: {error}", path.display());
        }
    }
}

/// Returns once every file given to [`write_later`] is on disk.
pub fn flush() {
    drop(
        IDLE.wait_while(queue(), |queue| queue.writing)
            .unwrap_or_else(PoisonError::into_inner),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_content_is_on_disk_after_a_flush() {
        let folder = tempfile::tempdir().unwrap();
        let paths = ["a.json", "b.json"].map(|name| folder.path().join(name));
        for i in 0..50 {
            for path in &paths {
                write_later(path.clone(), i.to_string());
            }
        }
        flush();
        for path in paths {
            assert_eq!(std::fs::read_to_string(path).unwrap(), "49");
        }
    }
}
