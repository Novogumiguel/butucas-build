//! Where the title's `Sleep` time goes (`VICTORY_SLEEP_WATCH=1`, diagnostics
//! builds, read once when the import table is bound: load-time, no live flip).
//!
//! The main thread of the title waits for its fences by polling with
//! `Sleep(0)`, and that wait is not in any counter of ours: a trace shows it as
//! ready threads and the frame line shows it as nothing. With the switch on
//! the title's `Sleep` import is bound to the wrapper below instead of the
//! host's, which times the call and names it by the address it returns to.
//! Every five seconds one line gives, for the callers that slept longest, the
//! milliseconds a frame spent in the call (summed over threads, so a caller
//! that polls on two threads counts twice), the calls a frame and the thread
//! that called last. With the switch off nothing is bound here and the import
//! goes to the host as before.
//!
//! Cost: a clock read and a stack walk of one frame a call, a few hundred
//! nanoseconds on a poll loop that calls it tens of thousands of times a
//! second. That is a diagnostics cost and shifts the frame a little; read the
//! shares between callers, not the absolute frame time, with this on.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, Sleep as host_sleep};

use crate::{HleModule, hle_export};

/// Distinct callers kept in a window; a title has a handful of poll loops.
const SLOTS: usize = 64;

/// How often the line comes, in nanoseconds.
const EVERY_NS: u64 = 5_000_000_000;

struct Slot {
    /// The address the call returns to (0: free).
    caller: AtomicUsize,
    calls: AtomicU64,
    ns: AtomicU64,
    thread: AtomicU32,
}

static TABLE: [Slot; SLOTS] = [const {
    Slot { caller: AtomicUsize::new(0), calls: AtomicU64::new(0), ns: AtomicU64::new(0), thread: AtomicU32::new(0) }
}; SLOTS];

/// Calls that found the table full, since the last line.
static DROPPED: AtomicU64 = AtomicU64::new(0);
/// When the last line was made (nanoseconds since `start`) and the frame
/// count then.
static LAST: AtomicU64 = AtomicU64::new(0);
static LAST_FRAMES: AtomicU64 = AtomicU64::new(0);

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// Whether the wrapper is bound at all: read when the registry is made.
pub(crate) fn serving() -> bool {
    std::env::var_os("VICTORY_SLEEP_WATCH").is_some_and(|v| v == "1")
}

/// The host's `Sleep`, timed and named by caller.
pub extern "system" fn Sleep(ms: u32) {
    let began = Instant::now();
    // SAFETY: a plain sleep.
    unsafe { host_sleep(ms) };
    let ns = began.elapsed().as_nanos() as u64;
    let mut frames = [std::ptr::null_mut::<c_void>(); 1];
    // SAFETY: one slot of output, no hash; frame 0 is this function, so
    // skipping one gives the title's call site.
    let got = unsafe { RtlCaptureStackBackTrace(1, 1, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let caller = if got == 1 { frames[0] as usize } else { 1 };
    record(caller, ns);
    maybe_line();
}

fn record(caller: usize, ns: u64) {
    // Linear probe from a hash of the address; a slot is claimed once.
    let first = (caller >> 2).wrapping_mul(0x9E37_79B1) % SLOTS;
    for i in 0..SLOTS {
        let slot = &TABLE[(first + i) % SLOTS];
        let owner = match slot.caller.compare_exchange(0, caller, Relaxed, Relaxed) {
            Ok(_) => caller,
            Err(other) => other,
        };
        if owner == caller {
            slot.calls.fetch_add(1, Relaxed);
            slot.ns.fetch_add(ns, Relaxed);
            // SAFETY: a plain query.
            slot.thread.store(unsafe { GetCurrentThreadId() }, Relaxed);
            return;
        }
    }
    DROPPED.fetch_add(1, Relaxed);
}

/// Makes the line if five seconds have passed; one thread wins the window.
fn maybe_line() {
    let now = start().elapsed().as_nanos() as u64;
    let last = LAST.load(Relaxed);
    if now.saturating_sub(last) < EVERY_NS || LAST.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let frames_now = victory_gpu::frames_begun();
    let frames = frames_now.saturating_sub(LAST_FRAMES.swap(frames_now, Relaxed)).max(1) as f64;
    // Taken and cleared slot by slot; a call in flight lands in the next
    // window, in the same slot (the owner stays).
    let mut seen: Vec<(usize, u64, u64, u32)> = TABLE
        .iter()
        .filter_map(|s| {
            let caller = s.caller.load(Relaxed);
            (caller != 0).then(|| (caller, s.calls.swap(0, Relaxed), s.ns.swap(0, Relaxed), s.thread.load(Relaxed)))
        })
        .filter(|&(_, calls, _, _)| calls > 0)
        .collect();
    if seen.is_empty() {
        return;
    }
    seen.sort_by_key(|&(_, _, ns, _)| std::cmp::Reverse(ns));
    let total: u64 = seen.iter().map(|s| s.2).sum();
    let top: Vec<String> = seen
        .iter()
        .take(4)
        .map(|&(caller, calls, ns, thread)| {
            format!("{caller:#x} {:.2} ms in {:.0} calls (thread {thread})", ns as f64 / 1e6 / frames, calls as f64 / frames)
        })
        .collect();
    tracing::info!(
        "the title's Sleep per frame (VICTORY_SLEEP_WATCH), summed over threads: {:.2} ms in all; by the address it returns to: {}{}",
        total as f64 / 1e6 / frames,
        top.join(", "),
        match DROPPED.swap(0, Relaxed) {
            0 => String::new(),
            n => format!("; {n} calls from callers past the table"),
        }
    );
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "sleep_watch",
        dlls: &["kernel32.dll", "kernelbase.dll", "api-ms-win-core-synch-*"],
        exports: vec![hle_export!(Sleep)],
    }
}
