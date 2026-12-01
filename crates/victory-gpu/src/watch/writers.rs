//! Who told of a write to title memory under placed textures, and when.
//!
//! A texture picked by index is uploaded once and looked at again a few
//! times; a change the looks find "with nothing to tell of it" is a write
//! that reached the memory by a way nothing told us of. This ledger says
//! which ways did tell of that memory, and how long ago, so that the line
//! about such a change can name the last known writer of its range (and
//! show that there was none). It is kept per kind of writer and per 2 MiB
//! of address space (the textures that stream in lie at such addresses and
//! are a few MiB), in atomics alone: the callers hold locks of their own.
//! Only memory under placed texture views is noted ([`told`] asks
//! `descriptor::host::spanned`), which is what the notices that reach the
//! texture pass are limited to as well. The table is direct-mapped: a
//! bucket another bucket of the same index overwrote reads as never told.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The ways title memory is told as written, for the ledger.
#[derive(Clone, Copy)]
pub(crate) enum Writer {
    /// The runtime's notice that it wrote through the kernel or one of its
    /// own views (`kernel_will_write`: DirectStorage, file reads).
    Notice,
    /// The kernel writes under a [`super::KernelWrite`].
    Kernel,
    /// DirectStorage's bytes in physical pages, at an address the title
    /// has them mapped (`title_memory_written` with `pages`).
    Pages,
    /// A read to a plain address finished (`title_memory_written`).
    Plain,
    /// The runtime mapped or unmapped the range.
    Mapping,
    /// Shader writes went into title memory (`landing`).
    Landed,
    /// Shader writes went in through another view of the pages
    /// (`landed_beside`).
    Beside,
}

const KINDS: usize = 7;
const NAMES: [&str; KINDS] = ["notice", "kernel", "pages", "plain", "mapping", "landed", "beside"];
const SHIFT: u32 = 21;
const BUCKETS: usize = 1 << 12;
/// Most buckets one call notes: a mapping of a whole pool is not a write
/// to each texture in it, and the first ones tell where it began.
const MOST: usize = 64;
const TAG: u32 = 40;
const FRAME_MASK: u64 = (1 << TAG) - 1;
/// The bucket bits kept in an entry (addresses are below 2^45).
const BUCKET_MASK: u64 = (1 << 24) - 1;

/// Calls and bytes per kind since the start.
static COUNT: [[AtomicU64; 2]; KINDS] = [const { [AtomicU64::new(0), AtomicU64::new(0)] }; KINDS];
/// Per kind and bucket: the bucket's address bits and the frame (plus one)
/// of the last call; 0: none.
static LAST: [[AtomicU64; BUCKETS]; KINDS] = [const { [const { AtomicU64::new(0) }; BUCKETS] }; KINDS];

/// Title memory `[at, at + len)` was told as written by `who`. Does nothing
/// for memory no placed texture view covers. Takes no lock.
pub(crate) fn told(who: Writer, at: usize, len: usize) {
    if len == 0 || !crate::descriptor::host::spanned(at, len) {
        return;
    }
    let kind = who as usize;
    COUNT[kind][0].fetch_add(1, Relaxed);
    COUNT[kind][1].fetch_add(len as u64, Relaxed);
    let (first, last) = (at >> SHIFT, at.saturating_add(len - 1) >> SHIFT);
    let frame = crate::frame::current().wrapping_add(1) & FRAME_MASK;
    for bucket in first..=last.min(first + MOST - 1) {
        LAST[kind][bucket % BUCKETS].store((bucket as u64 & BUCKET_MASK) << TAG | frame, Relaxed);
    }
}

/// For each kind that told of memory `[at, at + len)` since the start, how
/// many frames ago it last did, as text (`none` if no kind did). The answer
/// is by 2 MiB: a neighbour in the same bucket counts.
pub(crate) fn last_told(at: usize, len: usize) -> String {
    let now = crate::frame::current();
    let (first, last) = (at >> SHIFT, at.saturating_add(len.max(1) - 1) >> SHIFT);
    let mut out = Vec::new();
    for (kind, name) in NAMES.iter().enumerate() {
        let newest = (first..=last.min(first + MOST - 1))
            .filter_map(|bucket| {
                let entry = LAST[kind][bucket % BUCKETS].load(Relaxed);
                (entry >> TAG == bucket as u64 & BUCKET_MASK && entry & FRAME_MASK != 0).then(|| (entry & FRAME_MASK) - 1)
            })
            .max();
        if let Some(frame) = newest {
            out.push(format!("{name} {} frames ago", now.saturating_sub(frame)));
        }
    }
    if out.is_empty() { "none".into() } else { out.join(", ") }
}

/// The ledger's counts for the periodic line: calls and MB per kind since
/// the start.
pub(crate) fn tell_line() -> String {
    NAMES
        .iter()
        .zip(&COUNT)
        .map(|(name, n)| format!("{name} {} ({} MB)", n[0].load(Relaxed), n[1].load(Relaxed) >> 20))
        .collect::<Vec<_>>()
        .join(", ")
}
