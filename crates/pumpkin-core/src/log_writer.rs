//! Writes the log away from the threads that log. A disk that stops answering, or a console nobody
//! reads, otherwise holds the tick that logged a line for as long as it lasts.

use std::{
    io::{self, Write},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

/// Lines waiting beyond this size are dropped and counted.
const MAX_WAITING: usize = 4 << 20;
const FLUSH_TIMEOUT: Duration = Duration::from_secs(5);

static WRITERS: Mutex<Vec<LogWriter>> = Mutex::new(Vec::new());

#[derive(Default)]
struct Lines {
    waiting: Vec<u8>,
    dropped: usize,
    writing: bool,
}

impl Lines {
    const fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.dropped == 0
    }
}

#[derive(Default)]
struct Shared {
    lines: Mutex<Lines>,
    changed: Condvar,
}

/// Each call to `write` takes whole lines.
#[derive(Clone)]
pub struct LogWriter(Arc<Shared>);

impl LogWriter {
    /// Everything written goes to `output` from a thread called `name`.
    pub fn new(name: &str, output: impl Write + Send + 'static) -> io::Result<Self> {
        let writer = Self(Arc::default());
        let shared = Arc::clone(&writer.0);
        thread::Builder::new()
            .name(name.into())
            .spawn(move || shared.write_to(output))?;
        WRITERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(writer.clone());
        Ok(writer)
    }
}

impl Shared {
    fn lines(&self) -> MutexGuard<'_, Lines> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write_to(&self, mut output: impl Write) {
        loop {
            let mut lines = self
                .changed
                .wait_while(self.lines(), |lines| lines.is_empty())
                .unwrap_or_else(PoisonError::into_inner);
            let batch = std::mem::take(&mut lines.waiting);
            let dropped = std::mem::take(&mut lines.dropped);
            lines.writing = true;
            drop(lines);

            let _ = output.write_all(&batch);
            if dropped > 0 {
                let _ = writeln!(
                    output,
                    "{dropped} log lines dropped, the output was too slow"
                );
            }
            let _ = output.flush();

            self.lines().writing = false;
            self.changed.notify_all();
        }
    }

    fn flush(&self) {
        drop(
            self.changed
                .wait_timeout_while(self.lines(), FLUSH_TIMEOUT, |lines| {
                    lines.writing || !lines.is_empty()
                })
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}

impl Write for LogWriter {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let mut lines = self.0.lines();
        if lines.waiting.len() + line.len() > MAX_WAITING {
            lines.dropped += 1;
        } else {
            lines.waiting.extend_from_slice(line);
        }
        drop(lines);
        self.0.changed.notify_all();
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Waits until everything logged so far is written, for a few seconds at most.
pub fn flush() {
    let writers = WRITERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    for writer in writers {
        writer.0.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Instant};

    /// Blocks on each write until told to go on.
    struct Stalled(mpsc::Receiver<()>, Arc<Mutex<Vec<u8>>>);

    impl Write for Stalled {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let _ = self.0.recv();
            self.1.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_stalled_output_does_not_hold_the_thread_that_logs() {
        let (resume, stalled) = mpsc::channel();
        let written = Arc::default();
        let mut log = LogWriter::new("Log-Test", Stalled(stalled, Arc::clone(&written))).unwrap();

        let start = Instant::now();
        for i in 0..100 {
            writeln!(log, "{i}").unwrap();
        }
        log.write_all(&vec![b'x'; MAX_WAITING + 1]).unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(written.lock().unwrap().is_empty());

        drop(resume);
        log.0.flush();
        let written = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        let lines: Vec<_> = written.lines().filter(|line| !line.contains(' ')).collect();
        assert_eq!(lines, (0..100).map(|i| i.to_string()).collect::<Vec<_>>());
        assert!(written.contains("1 log lines dropped"), "{written}");
    }
}
