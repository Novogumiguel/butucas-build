//! The title's five recording threads: their priority and, optionally, their
//! processors. Off unless asked for.
//!
//! Where the bytes are: none; this is scheduling only. Who calls: the import
//! wrapper of `SetThreadGroupAffinity` in `victory-hle` (on the title's thread
//! that creates the recorder, before it runs) and, in diagnostics builds,
//! [`keep`] at each present (the title's present thread).
//!
//! Why: in a 15 s trace at 60 without frame generation (stutter60e-1128-0154)
//! each recorder was runnable and not running for about 5.1 s of 15.6 s, while
//! the title's pool-1 workers, with the same mask and priority +2, waited 25
//! times less. The recorders run at the title's priority 0 (normal) under the
//! process's above-normal class; our list translators run beside them. This is
//! a hypothesis from one trace, not a result: nothing here was run in the game.
//!
//! How they are found (from static notes, `D:\VIctory-data\rea\jobs-threads.md`,
//! not re-checked in a run): the title's thread wrapper sets the priority
//! (0 for these), then a group affinity (group 0, mask 0x1f00, logical
//! processors 8 to 12), then resumes the thread. A thread matches when its
//! priority is 0 and its mask is that one (`VICTORY_TITLE_RECORD_MASK=<hex>`
//! changes the mask to look for). The matches are logged once each, and so are
//! the first few threads that have priority 0 and another mask, so that a
//! wrong guess shows in the log instead of silently doing nothing.
//!
//! Switches (off by default, and with neither named the hook does nothing
//! before it has looked at any of the title's pointers):
//! - `VICTORY_TITLE_RECORD_PRIORITY=1|2`: the recorders run that many levels
//!   above normal (`=1` or any other value but `0` means 1). They never go
//!   above the submitting thread's priority, as helpers do not (`cores.rs`
//!   `note_submitter`: at most above normal, which is +1): a recorder that
//!   preempts `victory-submit` (about 97% busy, the frame's cycle) on a shared
//!   processor would trade one wait for another. So `=2` is capped to what the
//!   submitter reports and equals 1 unless that is raised; the log line says
//!   what was applied. Until the submitter has reported, above normal is taken.
//! - `VICTORY_TITLE_RECORD_WIDE=1`: the recorders may run on every processor
//!   the process has (less the last core with `VICTORY_CORE_SPLIT`), not on
//!   8 to 12 only. A separate switch: the Kemerd fork's thread settings gave a
//!   worse p95 on this 16-processor machine.
//!
//! Live: both are `toggled_off!` switches, so in a diagnostics build
//! `VICTORY_AB=<s>,VICTORY_TITLE_RECORD_PRIORITY,VICTORY_TITLE_RECORD_WIDE`
//! flips them in phases. `ab::presented` stores the phase's bits after it has
//! run its callbacks, so [`keep`] (called after it, at the same present) is
//! what notices a flip and sets the recorders' priority and mask again, with
//! the title's own values when a switch goes off. In a player build the
//! switches are read once and applied when each recorder is created. The title
//! changing a recorder's priority after creation is not followed.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU8, Ordering::Relaxed};

use windows_sys::Win32::Foundation::{CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
use windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessAffinityMask, GetThreadId, GetThreadPriority, SetThreadGroupAffinity, SetThreadPriority,
    THREAD_PRIORITY_ABOVE_NORMAL,
};

/// The mask the recorders are created with (see the module comment).
const RECORDER_MASK: usize = 0x1f00;
/// More threads than the title has recorders: the list stays small.
const MOST: usize = 16;

/// A recorder found: a handle of our own to it, and what the title gave it.
struct Recorder {
    id: u32,
    handle: usize,
    base_priority: i32,
    base_mask: usize,
}

static RECORDERS: Mutex<Vec<Recorder>> = Mutex::new(Vec::new());
/// What the recorders have now: levels above their base priority (0: as the
/// title set it) and 1 for the wide mask. Written when one is created and by
/// [`keep`]; the recorders are all created at the start, so one pair serves.
static APPLIED_LEVEL: AtomicU8 = AtomicU8::new(0);
static APPLIED_WIDE: AtomicU8 = AtomicU8::new(0);
/// Threads at priority 0 with another mask that were logged.
static OTHERS_LOGGED: AtomicI32 = AtomicI32::new(0);

/// Whether either switch is named at all (by its variable or by `VICTORY_AB`):
/// if not, the hook returns before it touches anything.
pub fn wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| {
        ["VICTORY_TITLE_RECORD_PRIORITY", "VICTORY_TITLE_RECORD_WIDE"].iter().any(|name| {
            #[cfg(feature = "ab")]
            if crate::ab::bit(name).is_some() {
                return true;
            }
            crate::switch::on(name)
        })
    })
}

fn match_mask() -> usize {
    static MASK: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MASK.get_or_init(|| {
        std::env::var("VICTORY_TITLE_RECORD_MASK")
            .ok()
            .and_then(|v| usize::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok())
            .filter(|m| *m != 0)
            .unwrap_or(RECORDER_MASK)
    })
}

/// The level `VICTORY_TITLE_RECORD_PRIORITY` asks for: 1 or 2.
fn asked_level() -> i32 {
    static LEVEL: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(|| {
        std::env::var("VICTORY_TITLE_RECORD_PRIORITY").ok().and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(1).clamp(1, 2)
    })
}

/// How many levels above the title's own the recorders should be now (0: as
/// the title set them), cut to what the submitting thread runs at.
fn level_now() -> i32 {
    if !crate::toggled_off!("VICTORY_TITLE_RECORD_PRIORITY") {
        return 0;
    }
    let reported = crate::cores::submitter_priority();
    capped_level(asked_level(), reported)
}

/// `asked` levels cut to what the submitter reports. 0 is both "not reported
/// yet" and "reports normal" (`submitter_priority` cannot tell them apart), so
/// it is read as the first and above normal is allowed: a recorder one level
/// above a submitter that really runs at normal is the cost of that doubt, and
/// the next present after the submitter reports above normal makes it moot.
fn capped_level(asked: i32, reported: i32) -> i32 {
    let cap = if reported > 0 { reported } else { THREAD_PRIORITY_ABOVE_NORMAL };
    asked.min(cap)
}

/// Whether a thread seen at `SetThreadGroupAffinity` is a recorder.
fn is_recorder(priority: i32, group: u16, mask: usize, want: usize) -> bool {
    priority == 0 && group == 0 && mask == want
}

fn wide_now() -> bool {
    crate::toggled_off!("VICTORY_TITLE_RECORD_WIDE")
}

/// Every processor of group 0 the process may use, less the last core while
/// `VICTORY_CORE_SPLIT` keeps it; 0 if that is not known.
fn wide_mask() -> usize {
    static MASK: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MASK.get_or_init(|| {
        let (mut process, mut system) = (0usize, 0usize);
        // SAFETY: our own process and two places for the masks.
        let got = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process, &mut system) } != 0;
        if got { process & !crate::split_mask() } else { 0 }
    })
}

/// The mask a recorder with title mask `base` should have now.
fn mask_now(base: usize) -> usize {
    mask_for(base, wide_mask(), wide_now())
}

fn mask_for(base: usize, wide: usize, on: bool) -> usize {
    if on && wide != 0 { wide | base } else { base }
}

fn set_affinity(handle: HANDLE, mask: usize) -> bool {
    let affinity = GROUP_AFFINITY { Mask: mask, Group: 0, Reserved: [0; 3] };
    // SAFETY: a handle of ours to a thread of the title and a local structure.
    unsafe { SetThreadGroupAffinity(handle, &affinity, std::ptr::null_mut()) != 0 }
}

/// The title's threads that asked for processors, as asked: our handle, the
/// mask. (`VICTORY_TITLE_WIDE`, below.)
static PINNED: Mutex<Vec<(u32, usize, usize)>> = Mutex::new(Vec::new());
/// What they have now.
#[cfg(feature = "ab")]
static PINNED_WIDE: AtomicU8 = AtomicU8::new(0);

/// Whether `VICTORY_TITLE_WIDE` is named at all.
pub fn wide_named() -> bool {
    static NAMED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NAMED.get_or_init(|| {
        #[cfg(feature = "ab")]
        if crate::ab::bit("VICTORY_TITLE_WIDE").is_some() {
            return true;
        }
        crate::switch::on("VICTORY_TITLE_WIDE")
    })
}

/// `VICTORY_TITLE_WIDE=1` (off by default, live with `VICTORY_AB`): every
/// thread of the title's may run on every processor of the process, not on
/// those it asked for. It was written for a console that gives it seven cores
/// of its own; here our threads run on the same ones, and a thread bound to
/// one processor waits behind whatever runs there while another stands free
/// (30 % of the title's part of the frame's chain was threads ready to run,
/// prof2-1128-0019). Called from the import wrappers with what the title asks
/// for; the mask to ask the system for instead, if another.
pub fn note_pinned(thread: usize, mask: usize) -> Option<usize> {
    if !wide_named() || mask == 0 {
        return None;
    }
    let thread = thread as HANDLE;
    // SAFETY: a plain query of the thread handle the title passed.
    let id = unsafe { GetThreadId(thread) };
    if id == 0 {
        return None;
    }
    let mut list = PINNED.lock().unwrap_or_else(|e| e.into_inner());
    match list.iter().position(|t| t.0 == id) {
        Some(i) => list[i].2 = mask,
        None if list.len() < 512 => {
            let mut own: HANDLE = std::ptr::null_mut();
            // SAFETY: duplicates the title's thread handle into our own process; `own` is a place for it.
            let copied = unsafe { DuplicateHandle(GetCurrentProcess(), thread, GetCurrentProcess(), &mut own, 0, 0, DUPLICATE_SAME_ACCESS) };
            if copied != 0 && !own.is_null() {
                list.push((id, own as usize, mask));
            }
        }
        None => {}
    }
    (crate::toggled_off!("VICTORY_TITLE_WIDE") && wide_mask() != 0).then(|| wide_mask() | mask)
}

/// Called after a phase's switches are stored: the title's threads' processors as they should be now.
#[cfg(feature = "ab")]
pub(crate) fn keep_pinned() {
    if !wide_named() {
        return;
    }
    let wide = crate::toggled_off!("VICTORY_TITLE_WIDE") && wide_mask() != 0;
    if PINNED_WIDE.swap(u8::from(wide), Relaxed) == u8::from(wide) {
        return;
    }
    let list = PINNED.lock().unwrap_or_else(|e| e.into_inner());
    let failed = list.iter().filter(|t| !set_affinity(t.1 as HANDLE, if wide { wide_mask() | t.2 } else { t.2 })).count();
    tracing::info!(wide, threads = list.len(), failed, masks = ?list.iter().map(|t| format!("{:x}", t.2)).collect::<Vec<_>>(), "the title's threads: processors set again");
}

/// Called from the `SetThreadGroupAffinity` wrapper before the call is passed
/// on, with the thread, and the group and mask the title asked for. If the
/// thread is one of the recorders, it is remembered and has its priority
/// set; the mask to ask the system for instead of the title's is returned
/// when the wide switch is on. Does nothing, and answers `None`, with both
/// switches unnamed.
pub fn note_thread(thread: usize, group: u16, mask: usize) -> Option<usize> {
    if !wanted() {
        return None;
    }
    // The title's handle, an opaque number here.
    let thread = thread as HANDLE;
    // SAFETY: a plain query of a thread handle the title passed; on failure
    // it returns 0x7fffffff, which is no priority and matches nothing.
    let priority = unsafe { GetThreadPriority(thread) };
    if priority != 0 || group != 0 {
        return None;
    }
    if !is_recorder(priority, group, mask, match_mask()) {
        if OTHERS_LOGGED.fetch_add(1, Relaxed) < 8 {
            // SAFETY: a plain query of the same handle.
            let id = unsafe { GetThreadId(thread) };
            tracing::info!(thread = id, mask = format_args!("{mask:#x}"), "recording threads: a thread at priority 0 with another mask, left alone (VICTORY_TITLE_RECORD_MASK)");
        }
        return None;
    }
    let mut own: HANDLE = std::ptr::null_mut();
    // SAFETY: duplicates the title's thread handle into our own process, which
    // outlives the thread's use here; `own` is a place for the new handle.
    let copied = unsafe { DuplicateHandle(GetCurrentProcess(), thread, GetCurrentProcess(), &mut own, 0, 0, DUPLICATE_SAME_ACCESS) };
    if copied == 0 || own.is_null() {
        tracing::warn!(error = %std::io::Error::last_os_error(), id = "E-GPU-RECORDERS-RECORDING-THREADS-RECORDER-S", "recording threads: a recorder's handle could not be kept");
        return None;
    }
    // SAFETY: a plain query of the same handle.
    let id = unsafe { GetThreadId(thread) };
    let found = {
        let mut list = RECORDERS.lock().unwrap_or_else(|e| e.into_inner());
        // A thread the title pins twice is one recorder; the second call
        // already finds it raised, but a flip back to normal could repeat it.
        if list.len() >= MOST || list.iter().any(|r| r.id == id) {
            drop(list);
            // SAFETY: `own` is the handle just duplicated and not stored.
            unsafe { CloseHandle(own) };
            return None;
        }
        list.push(Recorder { id, handle: own as usize, base_priority: priority, base_mask: mask });
        list.len()
    };
    let level = level_now();
    APPLIED_LEVEL.store(level as u8, Relaxed);
    APPLIED_WIDE.store(u8::from(wide_now() && wide_mask() != 0), Relaxed);
    if level != 0 {
        // SAFETY: a handle of ours to the title's thread.
        let set = unsafe { SetThreadPriority(own, priority + level) } != 0;
        tracing::info!(thread = id, found, level, set, "recording thread found (priority 0, mask {mask:#x}): raised (VICTORY_TITLE_RECORD_PRIORITY)");
    } else {
        tracing::info!(thread = id, found, "recording thread found (priority 0, mask {mask:#x}): left as set");
    }
    let wanted_mask = mask_now(mask);
    (wanted_mask != mask).then(|| {
        tracing::info!(thread = id, mask = format_args!("{wanted_mask:#x}"), "recording thread: wide mask (VICTORY_TITLE_RECORD_WIDE)");
        wanted_mask
    })
}

/// The title's present is over (diagnostics builds; after `ab::presented` has
/// stored the phase's switches): sets the recorders' priority and mask again if
/// a switch flipped. A pair of atomic compares when nothing changed.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn keep() {
    if !wanted() {
        return;
    }
    let (level, wide) = (level_now() as u8, u8::from(wide_now() && wide_mask() != 0));
    let changed = APPLIED_LEVEL.swap(level, Relaxed) != level;
    let widened = APPLIED_WIDE.swap(wide, Relaxed) != wide;
    if !changed && !widened {
        return;
    }
    let recorders: Vec<(usize, i32, usize)> =
        RECORDERS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|r| (r.handle, r.base_priority, r.base_mask)).collect();
    let total = recorders.len();
    let mut failed = 0usize;
    for (handle, base, mask) in recorders {
        if changed {
            // SAFETY: a handle of ours to the title's thread.
            failed += usize::from(unsafe { SetThreadPriority(handle as HANDLE, base + i32::from(level)) } == 0);
        }
        if widened {
            failed += usize::from(!set_affinity(handle as HANDLE, mask_now(mask)));
        }
    }
    // A failed call would make the phase an A/A comparison, so it is said.
    tracing::info!(level, wide, recorders = total, failed, "recording threads: priority and mask set again");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recorder_is_priority_zero_group_zero_and_the_mask() {
        assert!(is_recorder(0, 0, RECORDER_MASK, RECORDER_MASK));
        assert!(!is_recorder(2, 0, RECORDER_MASK, RECORDER_MASK));
        assert!(!is_recorder(0, 1, RECORDER_MASK, RECORDER_MASK));
        assert!(!is_recorder(0, 0, 0xff, RECORDER_MASK));
    }

    #[test]
    fn the_level_is_cut_to_the_submitter() {
        assert_eq!(capped_level(2, 0), THREAD_PRIORITY_ABOVE_NORMAL);
        assert_eq!(capped_level(1, 0), 1);
        assert_eq!(capped_level(2, 1), 1);
        assert_eq!(capped_level(1, 2), 1);
    }

    #[test]
    fn the_mask_is_the_title_s_unless_wide() {
        assert_eq!(mask_for(RECORDER_MASK, 0xffff, false), RECORDER_MASK);
        assert_eq!(mask_for(RECORDER_MASK, 0, true), RECORDER_MASK);
        assert_eq!(mask_for(RECORDER_MASK, 0x7fff, true), 0x7fff);
        assert_eq!(mask_for(0x1f00, 0xff, true), 0x1fff);
    }
}
