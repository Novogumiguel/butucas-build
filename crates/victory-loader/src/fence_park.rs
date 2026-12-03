//! `VICTORY_FENCE_PARK=1` (off by default; live with `VICTORY_AB`): the title's wait for a fence stops
//! spinning on `Sleep(0)` and waits on the fence's value instead.
//!
//! The title waits for a fence in a loop: read the value the fence holds, compare it with the one wanted,
//! and if it is short, `Sleep(0)` and read again. With every logical CPU busy, `Sleep(0)` finds nobody
//! to yield to and returns at once, so that thread burns a CPU (a quarter of one, in a trace) and holds the
//! SMT sibling of a thread that has work. The one call to `Sleep` inside that loop is replaced by [`park`].
//!
//! Where the bytes are: the fence's value lies in memory shared with us; the relay writes it when the card
//! has run the list and then calls `WakeByAddressAll` on it (`fence.rs`). Nothing is copied here.
//!
//! Why it keeps the title's meaning:
//! - No early wake: the loop is the title's own and reads the value and compares it again after every return
//!   from [`park`], whatever woke it (a wake, the 1 ms cap, or another address's change). `park` decides
//!   nothing about the fence.
//! - No lost wake: `WaitOnAddress` compares the value with the one read just before, atomically with
//!   going to sleep, so a write after that read returns at once. A write that comes before it is seen in the
//!   same read, which returns without waiting when the fence is already reached (or lost: all ones).
//!   The cap of 1 ms bounds the wait if some writer does not call `WakeByAddressAll`.
//! - The device-lost value (all ones) and the title's own comparison are left to the loop.
//!
//! Thread: whichever thread of the title runs that wait. The place and the bytes are the title's facts
//! (`fence_park.rva`, `fence_park.expect` in `title.toml`); this file knows only that the place calls
//! `Sleep` with the fence value's address in `rdi` and the wanted value in `rsi`, as the loop of that build keeps them.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
use windows_sys::Win32::System::Threading::{Sleep, WaitOnAddress};

/// The switch that installs the hook (read once at load); `VICTORY_AB` naming it installs it too.
pub(crate) const ENV: &str = "VICTORY_FENCE_PARK";

/// Whether the hook is wanted at all in this run.
pub(crate) fn asked() -> bool {
    std::env::var_os(ENV).is_some_and(|v| v == "1") || std::env::var("VICTORY_AB").is_ok_and(|v| v.contains(ENV))
}

/// Who says whether the hook is live now (the host's switch, which `VICTORY_AB` flips); until one is
/// given the variable decides.
static GATE: AtomicUsize = AtomicUsize::new(0);

/// Gives the live switch; the hook parks while it answers true.
pub fn set_gate(gate: fn() -> bool) {
    GATE.store(gate as usize, Relaxed);
}

fn live() -> bool {
    match GATE.load(Relaxed) {
        0 => {
            static ENV_ON: OnceLock<bool> = OnceLock::new();
            *ENV_ON.get_or_init(|| std::env::var_os(ENV).is_some_and(|v| v == "1"))
        }
        // SAFETY: only `set_gate` stores here, and it stores a `fn() -> bool`.
        gate => unsafe { std::mem::transmute::<usize, fn() -> bool>(gate)() },
    }
}

static CALLS: AtomicU64 = AtomicU64::new(0);
/// Calls that went to sleep on the value, and how they ended: woken (or the value changed) or the cap.
static SLEPT: AtomicU64 = AtomicU64::new(0);
static WOKEN: AtomicU64 = AtomicU64::new(0);
/// Calls that found the fence reached, or lost, at once.
static READY: AtomicU64 = AtomicU64::new(0);
static LAST_NS: AtomicU64 = AtomicU64::new(0);
/// The thread that last slept on a value, for the line.
static LAST_THREAD: AtomicU64 = AtomicU64::new(0);

/// What the hook does where the title called `Sleep(0)`; `at` is the fence's value, `wanted` the title's target.
extern "win64" fn park(at: *const u64, wanted: u64) {
    CALLS.fetch_add(1, Relaxed);
    if !live() || !(at as usize).is_multiple_of(8) {
        // SAFETY: a plain yield, what the title asked for.
        unsafe { Sleep(0) };
        return;
    }
    // SAFETY: the loop that called us has just read this address.
    let seen = unsafe { std::ptr::read_volatile(at) };
    // The title's own test, on its default predicate: a distance under 2^55 means reached. A custom predicate
    // may say otherwise; then the loop simply asks again.
    if seen == u64::MAX || seen.wrapping_sub(wanted) & (1 << 55) == 0 {
        READY.fetch_add(1, Relaxed);
        return;
    }
    SLEPT.fetch_add(1, Relaxed);
    // SAFETY: a plain query.
    LAST_THREAD.store(unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() } as u64, Relaxed);
    // SAFETY: `at` and `seen` are valid for 8 bytes; returns on a change, a wake or after 1 ms.
    let woken = unsafe { WaitOnAddress(at.cast(), (&raw const seen).cast(), 8, 1) } != 0;
    if woken {
        WOKEN.fetch_add(1, Relaxed);
    }
    line();
}

/// Every five seconds one line: calls a second, and how the sleeps ended.
fn line() {
    static START: OnceLock<Instant> = OnceLock::new();
    let now = START.get_or_init(Instant::now).elapsed().as_nanos() as u64;
    let last = LAST_NS.load(Relaxed);
    if now.saturating_sub(last) < 5_000_000_000 || LAST_NS.compare_exchange(last, now, Relaxed, Relaxed).is_err() {
        return;
    }
    let secs = (now.saturating_sub(last) as f64 / 1e9).max(1.0);
    let (calls, slept, woken, ready) = (CALLS.swap(0, Relaxed), SLEPT.swap(0, Relaxed), WOKEN.swap(0, Relaxed), READY.swap(0, Relaxed));
    tracing::info!(
        "fence park ({ENV}), per second: {:.0} calls, {:.0} slept on the value ({:.0} ended by a wake, {:.0} by the 1 ms cap), {:.0} found it reached (thread {})",
        calls as f64 / secs,
        slept as f64 / secs,
        woken as f64 / secs,
        slept.saturating_sub(woken) as f64 / secs,
        ready as f64 / secs,
        LAST_THREAD.load(Relaxed)
    );
}

/// `mov rcx, rdi; mov rdx, rsi; mov rax, park; jmp rax`: the title's `call` lands here and `park` returns to it.
fn stub_code() -> [u8; 18] {
    let mut code = [0u8; 18];
    code[..6].copy_from_slice(&[0x48, 0x89, 0xF9, 0x48, 0x89, 0xF2]);
    code[6..8].copy_from_slice(&[0x48, 0xB8]);
    code[8..16].copy_from_slice(&(park as *const () as usize as u64).to_le_bytes());
    code[16..].copy_from_slice(&[0xFF, 0xE0]);
    code
}

/// The stub in memory within a `call rel32` of `near` (a page asked for at a place next to the image, then the
/// next, until one is given), or none.
pub(crate) fn stub_near(near: usize) -> Option<usize> {
    code_near(near, &stub_code())
}

/// `code` in memory within a `call rel32` of `near` (see [`stub_near`]), or none.
pub(crate) fn code_near(near: usize, code: &[u8]) -> Option<usize> {
    let start = near.saturating_sub(0x4000_0000) & !0xFFFF;
    // Past the image first (it is mapped at its base, with its sections), then back.
    for step in 0..0x4000usize {
        let at = (near & !0xFFFF) + 0x0100_0000 + step * 0x1_0000;
        let at = if at > near + 0x7000_0000 { start + step * 0x1_0000 } else { at };
        // SAFETY: asks for a fresh page at `at`; a taken place makes it return null.
        let page = unsafe { VirtualAlloc(at as _, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
        if page != 0 {
            let reach = page as i64 - (near as i64 + 5);
            if i32::try_from(reach).is_err() {
                return None;
            }
            // SAFETY: our own page, large enough.
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
            return Some(page);
        }
    }
    None
}
