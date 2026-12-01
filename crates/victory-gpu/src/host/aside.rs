//! Work for a list that a thread of ours does while the title records on:
//! the pass over the heap's buffer views (`crate::draw`), which took 12 to 17
//! ms of one recording thread at the frame's first list that needs it, with
//! the submission of that list, and of those behind it, waiting.
//! `VICTORY_HEAP_PASS_ASIDE=0`: done where it is needed, as before.
//!
//! What it finds are refreshes of host copies, which are steps of the list
//! for its submission, and what it makes are descriptors, which the card
//! reads when the list runs: both are there when the list is closed
//! (`HostList::close` waits), and the refreshes stand at the place in the
//! list's steps where the pass was begun.

use super::*;

/// A host copy, and the title memory of it (from, to).
pub(crate) type Refresh = (std::sync::Arc<crate::shadow::Shadow>, u64, u64);

/// What is being found, until it is.
pub(crate) struct Coming(
    Mutex<Option<Vec<Refresh>>>,
    std::sync::Condvar,
    /// When it was handed to the thread, and the microseconds until the thread began it
    /// and the microseconds it ran: what a long wait at the close was made of (the
    /// thread busy or not scheduled, or the pass itself).
    std::time::Instant,
    std::sync::atomic::AtomicU64,
    std::sync::atomic::AtomicU64,
    /// The work, until the thread for it or a list that waits for it takes it
    /// ([`claims`]).
    Mutex<Option<Work>>,
);

type Work = Box<dyn FnOnce() -> Vec<Refresh> + Send>;

/// `VICTORY_HEAP_PASS_CLAIM=1` (off unless exactly 1, read once; joins the
/// in-run A/B in diagnostics builds): a list that closes while its heap pass
/// has not begun runs the pass itself, on its own thread, instead of waiting
/// for the aside thread to reach it. That thread takes one job after another
/// (the warm pass's slices of [`crate::draw::warm_tick`] and the other
/// lists' passes), so a pass queued behind a slice left the list's thread,
/// the submission and the title's present waiting for a thread that had not
/// started (the freezes of 29/11 of 245 to 303 ms in "a list's close waits
/// for the heap's views", with `victory-aside` busy elsewhere). A pass the
/// thread has begun is waited for, as before: only one thread runs it. The
/// pass works on the heap of one frame and takes no state from the passes
/// before it, so running it early does not change what it finds. Compiled,
/// not run in the game.
fn claims() -> bool {
    crate::asked_for!("VICTORY_HEAP_PASS_CLAIM")
}

/// Since the last frame line: microseconds lists waited at their close.
pub(crate) static WAITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Passes a list ran itself ([`claims`]), since the start.
pub(crate) static CLAIMED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Coming {
    /// What was found.
    pub(crate) fn wait(&self) -> Vec<Refresh> {
        let began = std::time::Instant::now();
        let _waiting = crate::timeline::span("a list's close waits for the heap's views");
        if claims()
            && let Some(work) = self.5.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            // (No thread has begun it: this one does, and the thread for it
            // finds the work gone and goes on to the next job.)
            let _here = crate::timeline::span("the heap's views, made by the list that waited for them");
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_default();
            CLAIMED.fetch_add(1, Ordering::Relaxed);
            WAITED.fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
            return found;
        }
        let mut found = self.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(found) = found.take() {
                let waited = began.elapsed();
                WAITED.fetch_add(waited.as_micros() as u64, Ordering::Relaxed);
                if waited.as_millis() >= 50 {
                    // Info: a pass that runs long at the world's first frames is streaming,
                    // not a fault; this says whether it was the pass or the wait for the thread.
                    tracing::info!(
                        waited_ms = waited.as_millis() as u64,
                        queued_ms = self.2.elapsed().as_millis() as u64,
                        began_after_ms = self.3.load(Ordering::Relaxed) / 1000,
                        ran_ms = self.4.load(Ordering::Relaxed) / 1000,
                        "a list's close waited long for the heap's views"
                    );
                }
                return found;
            }
            found = self.1.wait(found).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn found(&self, what: Vec<Refresh>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(what);
        self.1.notify_all();
    }
}

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_HEAP_PASS_ASIDE").is_none_or(|v| v != "0"))
}

type Job = Box<dyn FnOnce() + Send>;

/// Hands `job` to the thread for it, in order with the others; here and now
/// if there is no such thread.
fn queue(job: Job) {
    static THREAD: OnceLock<Option<Mutex<std::sync::mpsc::Sender<Job>>>> = OnceLock::new();
    let thread = THREAD.get_or_init(|| {
        let (send, jobs) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("victory-aside".into())
            .spawn(move || {
                crate::cores::keep_on_fast_cores("victory-aside");
                // (The submitting thread waits for its pass at the lists' close.)
                let mut priority = crate::cores::Priority::new();
                jobs.into_iter().for_each(|job| {
                    priority.keep();
                    job()
                })
            })
            .ok()
            .map(|_| Mutex::new(send))
    });
    match thread {
        Some(send) => {
            if let Err(job) = send.lock().unwrap_or_else(|e| e.into_inner()).send(job) {
                (job.0)();
            }
        }
        None => job(),
    }
}

/// `job` runs on the thread for it, after what is queued there (no list
/// waits for it: `VICTORY_HEAP_PASS_WARM`).
pub(crate) fn beside(job: impl FnOnce() + Send + 'static) {
    queue(Box::new(job));
}

/// `work` begins on the thread for it, one after another; here and now if
/// there is no such thread.
pub(crate) fn begin(work: impl FnOnce() -> Vec<Refresh> + Send + 'static) -> std::sync::Arc<Coming> {
    let coming = std::sync::Arc::new(Coming(
        Mutex::new(None),
        std::sync::Condvar::new(),
        std::time::Instant::now(),
        Default::default(),
        Default::default(),
        Mutex::new(Some(Box::new(work))),
    ));
    let told = coming.clone();
    let job: Job = Box::new(move || {
        // A list that waited took the work already ([`claims`]): nothing to do.
        let Some(work) = told.5.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        // (However it ends, the list that waits goes on.)
        let _aside = crate::timeline::span("beside: the heap's views");
        told.3.store(told.2.elapsed().as_micros() as u64, Ordering::Relaxed);
        let began = std::time::Instant::now();
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_default();
        told.4.store(began.elapsed().as_micros() as u64, Ordering::Relaxed);
        told.found(found);
    });
    queue(job);
    coming
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_found_is_waited_for_and_a_panic_lets_the_list_go_on() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let coming = begin(move || {
            let _ = wait.recv();
            Vec::new()
        });
        assert!(coming.0.lock().unwrap().is_none());
        go.send(()).unwrap();
        assert!(coming.wait().is_empty());
        assert!(begin(|| panic!("a panic of the work")).wait().is_empty());
        assert!(begin(Vec::new).wait().is_empty());
    }
}
