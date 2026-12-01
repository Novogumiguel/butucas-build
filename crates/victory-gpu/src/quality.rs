//! Numbers of the title's own that say how much it draws, written over at
//! every present (off without its variables): the title was tuned for a
//! console whose CPU and GPU share one memory, and a draw costs more here
//! (the title's threads that record it, ours that translate it, the bytes it
//! reads that must reach the card, and the card). Nothing else cuts all of
//! them at once.
//!
//! - `VICTORY_LOD_SCALE=<x>`: the title's own "lod distance scale" (a float
//!   of its settings, 1 as it comes; read once per frame into the
//!   views' LOD scales through a getter).
//! - `VICTORY_CASCADES_MAX=<2..4>`: the most shadow cascades (a
//!   tunable of the title's it holds to 4 itself).
//! - `VICTORY_NUMBERS1` to `VICTORY_NUMBERS8`: `<offset in the image,
//!   hex>:<f|i|b>:<value>` (float, 32-bit, byte), a list with commas: to try
//!   others. All of them flip with `VICTORY_AB` (`ab` builds), which puts back
//!   what the title had there.
//!
//! - `VICTORY_TITLE_SETTINGS=<offset, hex>:<f|i|b>:<value>,...`: fields of the
//!   title's graphics settings, written before it applies them (load time;
//!   `log` alone writes none; the object is logged either way, before).
//!
//! The offsets are those of the title's image, which the player names. The place must
//! be writable data of the image. A value the title writes there later is
//! what is put back.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

struct Number {
    at: usize,
    bytes: usize,
    value: u32,
    /// What the title had there, while ours is written.
    theirs: Option<u32>,
}

struct Slot {
    switch: &'static str,
    numbers: Vec<Number>,
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicUsize = AtomicUsize::new(0);

/// Where the title's image is, before any of it runs.
pub fn title_at(base: usize, size: usize) {
    SIZE.store(size, Relaxed);
    BASE.store(base, Relaxed);
}

fn number(text: &str, size: usize) -> Option<Number> {
    let mut parts = text.trim().splitn(3, ':');
    let at = usize::from_str_radix(parts.next()?.trim_start_matches("0x"), 16).ok()?;
    let kind = parts.next()?;
    let value = parts.next()?;
    let (bytes, value) = match kind {
        "f" => (4, value.parse::<f32>().ok()?.to_bits()),
        "i" => (4, value.parse::<i32>().ok()? as u32),
        "b" => (1, u32::from(value.parse::<u8>().ok()?)),
        _ => return None,
    };
    (at.checked_add(bytes)? <= size).then_some(Number { at, bytes, value, theirs: None })
}

/// What the title's own apply function did before ours was put in front
/// (`victory_loader::title_settings`).
static APPLY: AtomicUsize = AtomicUsize::new(0);
/// The size of the settings object (the last field its copy copies lies at 0x2b8).
const SETTINGS: usize = 0x2bc;

/// `VICTORY_TITLE_SETTINGS`: where the title's apply function is to begin.
pub fn settings_entry() -> Option<usize> {
    std::env::var("VICTORY_TITLE_SETTINGS").is_ok_and(|v| !matches!(v.trim(), "" | "0")).then_some(applying as *const () as usize)
}

/// Where what the function did before is called ([`settings_entry`]).
pub fn settings_apply_at(at: usize) {
    APPLY.store(at, Relaxed);
}

/// The title applies its settings (a thread of its own).
extern "system" fn applying(settings: *mut u8, first: u8) {
    let asked = std::env::var("VICTORY_TITLE_SETTINGS").unwrap_or_default();
    let mut seen = String::new();
    for at in (0x28..SETTINGS).step_by(4) {
        // SAFETY: the title's settings object, of at least that size.
        let v = unsafe { settings.add(at).cast::<u32>().read_unaligned() };
        if v == 0 {
            continue;
        }
        let f = f32::from_bits(v);
        use std::fmt::Write;
        let _ = if v > 0x10000 && f.is_finite() && f.abs() > 1e-6 && f.abs() < 1e7 {
            write!(seen, " {at:x}={f}f")
        } else {
            write!(seen, " {at:x}={v:#x}")
        };
    }
    tracing::info!(target: "victory_gpu::frames", first, settings = seen, "the title's numbers: it applies its graphics settings");
    for n in asked.split(',').filter_map(|t| number(t, SETTINGS)) {
        // SAFETY: inside the object (checked by `number`), before the title
        // reads it.
        unsafe {
            let at = settings.add(n.at);
            let was = if n.bytes == 1 { u32::from(at.read()) } else { at.cast::<u32>().read_unaligned() };
            if n.bytes == 1 { at.write(n.value as u8) } else { at.cast::<u32>().write_unaligned(n.value) }
            tracing::info!(target: "victory_gpu::frames", at = format_args!("{:#x}", n.at), was = format_args!("{was:#x}"), now = format_args!("{:#x}", n.value), "the title's numbers: a setting written over");
        }
    }
    let apply = APPLY.load(Relaxed);
    if apply != 0 {
        // SAFETY: the moved beginning of the title's own function, which
        // takes these two arguments.
        unsafe { std::mem::transmute::<usize, extern "system" fn(*mut u8, u8)>(apply)(settings, first) }
    }
}

fn slots(size: usize) -> Vec<Slot> {
    let mut slots = Vec::new();
    let mut add = |switch: &'static str, text: String| {
        let numbers: Vec<Number> = text.split(',').filter_map(|t| number(t, size)).collect();
        if numbers.is_empty() {
            tracing::info!(target: "victory_gpu::frames", switch, text, "the title's numbers: nothing to write is named");
        } else {
            slots.push(Slot { switch, numbers });
        }
    };
    let asked = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty() && v != "0");
    if let Some(x) = asked("VICTORY_LOD_SCALE") {
        add("VICTORY_LOD_SCALE", format!("a15e200:f:{x}"));
    }
    if let Some(n) = asked("VICTORY_CASCADES_MAX") {
        add("VICTORY_CASCADES_MAX", format!("84ddbe0:i:{n}"));
    }
    const NUMBERS: [&str; 8] = [
        "VICTORY_NUMBERS1",
        "VICTORY_NUMBERS2",
        "VICTORY_NUMBERS3",
        "VICTORY_NUMBERS4",
        "VICTORY_NUMBERS5",
        "VICTORY_NUMBERS6",
        "VICTORY_NUMBERS7",
        "VICTORY_NUMBERS8",
    ];
    for name in NUMBERS {
        if let Some(text) = asked(name) {
            add(name, text);
        }
    }
    slots
}

/// Whether `[at, at + bytes)` may be written, as Windows has it now.
fn writable(at: usize, bytes: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
    };
    // SAFETY: plain integers and a null pointer, all valid as zeros.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a query of any address, into a structure of ours.
    let said = unsafe { VirtualQuery(at as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
    said != 0
        && info.State == MEM_COMMIT
        && info.Protect & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY) != 0
        && at + bytes <= info.BaseAddress as usize + info.RegionSize
}

/// A present of the title's is over (the title's presenting thread).
pub(crate) fn frame() {
    static SLOTS: OnceLock<Mutex<Vec<Slot>>> = OnceLock::new();
    let base = BASE.load(Relaxed);
    if base == 0 {
        return;
    }
    let slots = SLOTS.get_or_init(|| {
        let mut slots = slots(SIZE.load(Relaxed));
        for slot in &mut slots {
            let switch = slot.switch;
            slot.numbers.retain(|n| {
                let good = writable(base + n.at, n.bytes);
                if !good {
                    tracing::info!(target: "victory_gpu::frames", switch, at = format_args!("{:#x}", n.at), "the title's numbers: not writable data");
                }
                good
            });
        }
        Mutex::new(slots)
    });
    let mut slots = slots.lock().unwrap_or_else(|e| e.into_inner());
    for slot in slots.iter_mut() {
        #[cfg(feature = "ab")]
        let on = crate::ab::pick(slot.switch).unwrap_or(true);
        #[cfg(not(feature = "ab"))]
        let on = true;
        let switch = slot.switch;
        for n in &mut slot.numbers {
            // SAFETY: writable data of the title's image (checked when the
            // slots were made), which stays mapped; a number of one or four
            // bytes that the title's threads read whole.
            unsafe {
                let at = (base + n.at) as *mut u8;
                let read = || if n.bytes == 1 { u32::from(at.read_volatile()) } else { at.cast::<u32>().read_unaligned() };
                let write = |v: u32| if n.bytes == 1 { at.write_volatile(v as u8) } else { at.cast::<u32>().write_unaligned(v) };
                let there = read();
                if on && there != n.value {
                    if n.theirs.is_none() {
                        tracing::info!(
                            target: "victory_gpu::frames",
                            switch,
                            at = format_args!("{:#x}", n.at),
                            was = format_args!("{there:#x} ({})", f32::from_bits(there)),
                            now = format_args!("{:#x} ({})", n.value, f32::from_bits(n.value)),
                            "the title's numbers: written over"
                        );
                    }
                    n.theirs = Some(there);
                    write(n.value);
                } else if !on && there == n.value && n.theirs.is_some_and(|t| t != there) {
                    write(n.theirs.unwrap_or(there));
                }
            }
        }
    }
}
