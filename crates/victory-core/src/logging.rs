//! One tracing setup for every binary.
//!
//! Filter with `VICTORY_LOG` (falls back to `RUST_LOG`), e.g.
//! `VICTORY_LOG=victory_loader=trace,info`. Debug and trace output exist
//! only in builds with the `diagnostics` feature; a plain release build
//! logs info and above whatever the filter asks for.
//!
//! `VICTORY_LOG_FILE=<path>`: every line is added to that file too, without
//! colours (`victory play` names one for each start).
//!
//! `VICTORY_LOG_ASYNC=1` (off unless exactly `1`, read once here): lines go
//! to a queue and a thread of their own writes them to the window and the
//! file. Without it every line is a synchronous console write plus an
//! unbuffered file write on the calling thread. The once-a-second frame
//! meter emits about 60 lines on the submitting thread, and in abwideA and
//! abwideB (28/11) that burst took 0.25 to 0.98 s with gaps of 12 to 125 ms,
//! while the title's present waited for the submit thread. When the queue is
//! full a line is dropped and counted, never waited for. Lines still queued
//! when the process ends are lost, so leave it off to read a crash.

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// The most verbose level this build can log.
const CAP: LevelFilter = if cfg!(feature = "diagnostics") {
    LevelFilter::TRACE
} else {
    LevelFilter::INFO
};

/// Lines waiting for the writer thread before new ones are dropped.
const QUEUE_LINES: usize = 16384;

/// Lines dropped because the queue was full (see `VICTORY_LOG_ASYNC`).
pub static DROPPED_LINES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A writer that only queues: it never blocks and never touches a file or
/// the console, so a title or submit thread can log without waiting.
#[derive(Clone)]
struct Queued(std::sync::mpsc::SyncSender<Vec<u8>>);

impl std::io::Write for Queued {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.0.try_send(buf.to_vec()).is_err() {
            DROPPED_LINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Starts the thread that writes what `Queued` took, in order, until every
/// sender is gone.
fn pump<W: std::io::Write + Send + 'static>(mut sink: W) -> std::io::Result<(Queued, std::thread::JoinHandle<()>)> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(QUEUE_LINES);
    let thread = std::thread::Builder::new().name("victory-log".into()).spawn(move || {
        while let Ok(line) = rx.recv() {
            let _ = sink.write_all(&line);
        }
        let _ = sink.flush();
    })?;
    Ok((Queued(tx), thread))
}

pub fn init(default_level: &str) {
    let filter = std::env::var("VICTORY_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .ok()
        .and_then(|v| EnvFilter::try_new(v).ok())
        .unwrap_or_else(|| EnvFilter::new(default_level));
    // (Opened again right after it was made: a virus scanner may hold a new
    // file for a moment, so a refusal is tried again a few times.)
    let open = |path: &std::ffi::OsString| {
        let mut tries = 0;
        loop {
            match std::fs::OpenOptions::new().create(true).append(true).open(path) {
                Ok(file) => return Some(file),
                Err(_) if tries < 20 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => {
                    eprintln!("VICTORY_LOG_FILE: no log file ({e}); this run logs to this window only");
                    return None;
                }
            }
        }
    };
    let queued = std::env::var("VICTORY_LOG_ASYNC").is_ok_and(|v| v == "1");
    let file = std::env::var_os("VICTORY_LOG_FILE")
        .filter(|path| !path.is_empty())
        .and_then(|path| open(&path))
        .map(|file| {
            let layer = tracing_subscriber::fmt::layer().with_target(true).with_ansi(false);
            match queued.then(|| file.try_clone().and_then(pump)).transpose() {
                Ok(Some((q, _))) => layer.with_writer(move || q.clone()).boxed(),
                _ => layer.with_writer(std::sync::Mutex::new(file)).boxed(),
            }
        });
    let stderr = tracing_subscriber::fmt::layer().with_target(true);
    let stderr = match queued.then(|| pump(std::io::stderr())).transpose() {
        Ok(Some((q, _))) => stderr.with_writer(move || q.clone()).boxed(),
        _ => stderr.with_writer(std::io::stderr).boxed(),
    };
    let _ = tracing_subscriber::registry()
        .with(CAP)
        .with(filter)
        .with(stderr)
        .with(file)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    struct Sink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn queued_lines_arrive_in_order() {
        let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (mut q, thread) = pump(Sink(out.clone())).unwrap();
        q.write_all(b"one
").unwrap();
        q.write_all(b"two
").unwrap();
        drop(q);
        thread.join().unwrap();
        assert_eq!(&*out.lock().unwrap(), b"one
two
");
    }

    #[test]
    fn a_full_queue_drops_and_counts_instead_of_waiting() {
        let (tx, _rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(1);
        let mut q = Queued(tx);
        let before = DROPPED_LINES.load(std::sync::atomic::Ordering::Relaxed);
        q.write_all(b"a").unwrap();
        q.write_all(b"b").unwrap();
        assert!(DROPPED_LINES.load(std::sync::atomic::Ordering::Relaxed) > before);
    }
}
