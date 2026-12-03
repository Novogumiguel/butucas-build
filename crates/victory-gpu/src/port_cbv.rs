//! Renderer port #5: the title's constant buffers read by the card where the
//! title has them (`VICTORY_PORT_CBV=1`, off by default; read in [`on`]).
//!
//! What the console allows: a constant buffer anywhere on 16 bytes. What
//! D3D12 asks: a constant buffer view on 256. So the layer made every
//! constant buffer a draw's tables name afresh at each submission: a copy of
//! its bytes (out of title memory, on the CPU) into upload memory of its own
//! on 256, and a view of that ([`crate::draw`]'s tables, `defer_constants`):
//! ~23,000 a frame of the city, ~9 MB, and as many steps of the submitting
//! thread. With renderer port 1 (`VICTORY_PORT_CONSTANTS=1`) the memory they
//! are copied out of is the card's to read in place already.
//!
//! What is done here instead: shaders are translated to read constant buffers
//! as raw bytes (`victory_shader::emit::constants_raw`): a table's through
//! the raw twin of its slot, a root one as a root SRV. A raw view starts on 16
//! bytes, a root SRV on 4. So a constant buffer of a table in title memory in
//! place is a raw view of the title's bytes, made in the twin of its slot,
//! and nothing is copied or done at submission; a root one is bound at its
//! address as root SRVs are. Constant buffers anywhere else are copied as
//! before (the twin of their slot is a raw view of the copy, as it was).
//! The twin of a title slot that holds a constant buffer view is a raw view
//! of its bytes too (it was a constant buffer view: a raw read through one
//! on AMD has no end).
//!
//! What it assumes: what the card reads of a constant buffer at a draw is
//! what the title's CPU wrote before it submitted, as for every other title
//! buffer in place (renderer port 1): before, the copy at submission was
//! taken then whatever the title wrote after. The title writes its constants
//! into a ring it waits on its fences for.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether renderer port #5 is on: the shaders' side
/// (`victory_shader::emit::constants_raw`) and the host's views follow the
/// same switch.
pub(crate) fn on() -> bool {
    victory_shader::emit::constants_raw()
}

/// Whether a table's constant buffer in title memory in place is given to the
/// card where it is (on with the port; `VICTORY_PORT_CBV_PLACE=0`: copied as
/// before, and read through the raw twin all the same). With
/// `VICTORY_AB=<s>,VICTORY_PORT_CBV_PLACE` (diagnostics builds) on and off
/// while the title runs: both sides measured in one run.
pub(crate) fn in_place_on() -> bool {
    on() && crate::toggled!("VICTORY_PORT_CBV_PLACE")
}

/// Whether a table's constant buffer inside a title buffer whose host copy
/// is in the card's memory is read there, with no fill
/// (`VICTORY_PORT_CBV_CARD`, on with the port; `0`: filled as before).
///
/// Before, the constants took four ways: the title's ring into the host
/// copy's CPU side (its refresh), up to its card side, and a fill of each
/// constant buffer into the list's upload memory: on the CPU at preparing,
/// or, with flights in the air that may write the ring, on the card in front
/// of the submission (`crate::host::card_steps`: some 5,800 a frame, 3 ms of
/// the submitting thread planning them). Now the slot's raw twin is a view of
/// the card side at the title's offset, and the list refreshes the range as
/// for any buffer view of the copy. Filled as before where the submission is
/// in the way (`card_steps::views`).
pub(crate) fn card_on() -> bool {
    on() && crate::toggled!("VICTORY_PORT_CBV_CARD")
}

/// Whether the tables that hold constant buffers are kept in place
/// (`VICTORY_TABLES_INPLACE=1`, off by default; live with `VICTORY_AB` in `ab`
/// builds).
///
/// What it changes: a table with constant buffers was made afresh for each draw
/// (new slots past the title's own, a key over the records of its entries, the
/// views of its other entries copied into them, the constant bytes filled into
/// scratch). The title's own slot can hold the constant buffer view of the bytes
/// where they lie: the slot is made once from its record, a draw only brings the
/// bytes up to date (a refresh of the range, as for any buffer view of the host
/// copy), and the table is the title's own table, bound at the title's own slot
/// numbers like a table without constant buffers. Which view: where the host has
/// raw twins (`VICTORY_PORT_CBV=1` on a host that takes heaps of 2^22 views) the
/// slot's raw twin, a view that starts on 16 bytes, which is where the title puts
/// them; on a host that caps view heaps (NVIDIA: 1,000,000, no twins, so the port
/// reads no table constant raw) a constant buffer view, which starts on 256, so
/// only the constants the title puts on 256 bytes. Only where every constant buffer
/// of the table lies in title memory read in place or in a host copy in the card's
/// memory, such a view can be made, and no write of the list (before or after the
/// draw) touches it; any other table is made afresh as before
/// ([`crate::draw`], `State::constants_inplace`).
pub(crate) fn inplace_on() -> bool {
    crate::toggled_off!("VICTORY_TABLES_INPLACE")
}

/// Since the last frame-rate line, [`inplace_on`]: tables kept in place, their constant
/// buffers, what refused a constant buffer (not a view of memory the card reads, off
/// 16 bytes or no twin, the list wrote over it, too many in the list, a hit in the
/// list's own memo), lists translated anew for a later write, and submissions' constant
/// buffers in the way of flights, shaders' writes or copies of other lists (must be 0).
static INPLACE: [AtomicU64; 20] = [const { AtomicU64::new(0) }; 20];

/// Indices of [`INPLACE`].
pub(crate) mod count {
    pub(crate) const TABLES: usize = 0;
    pub(crate) const CONSTANTS: usize = 1;
    pub(crate) const MEMO: usize = 2;
    pub(crate) const NOT_VIEW: usize = 3;
    pub(crate) const NOT_CARD: usize = 4;
    pub(crate) const NO_TWIN: usize = 5;
    pub(crate) const WRITTEN: usize = 6;
    pub(crate) const REFUSED_TABLES: usize = 7;
    pub(crate) const REDONE: usize = 8;
    pub(crate) const UNALIGNED: usize = 12;
    /// A constant buffer of a copy in the card's memory that lies on 256 bytes (a host without raw twins).
    pub(crate) const ALIGNED_SEEN: usize = 13;
    /// Why a table with constant buffers was made afresh (each table once): no host heap for it,
    /// a sampler heap or a table off 32 bytes, a shader that picks slots by a number, a title
    /// table with no name of its slots, slots past the host heap, or one of its constants refused.
    pub(crate) const NO_HEAP: usize = 14;
    pub(crate) const SAMPLERS: usize = 15;
    pub(crate) const INDEXED: usize = 16;
    pub(crate) const UNNAMED: usize = 17;
    pub(crate) const PAST_HOST: usize = 18;
    pub(crate) const ENTRY: usize = 19;
}

/// `VICTORY_TABLES_INPLACE_CENSUS=1` (off by default, read once): the line of
/// [`inplace_line`] is written without the switch, with what the title's constant buffer
/// views are made of ([`cbv_made`]).
fn census() -> bool {
    crate::asked_for!("VICTORY_TABLES_INPLACE_CENSUS")
}

/// Since the last line: constant buffer views the title made, those at an address on 16 and
/// on 256 bytes, those whose size is a whole number of 256s, and the bytes the sizes would
/// grow by if rounded up to 256 (what a title that aligned its constants would waste).
static MADE: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// The title's own code that made constant buffer views, as it was seen on every 8th one: the
/// title's return address in its image (an offset), then the views made there and those of them
/// on 256 bytes. The census of which of the title's allocators are not aligned (`VICTORY_CB_ALIGN256`).
static MADE_AT: std::sync::Mutex<Option<std::collections::HashMap<usize, (u64, u64)>>> = std::sync::Mutex::new(None);

/// The title's return address into its image, as an offset (0: not found).
#[inline(never)]
fn title_site() -> usize {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let mut frames = [std::ptr::null_mut::<std::ffi::c_void>(); 6];
    // SAFETY: room for six frames; the first one that is not in our own program is the title's.
    let got = unsafe { RtlCaptureStackBackTrace(1, 6, frames.as_mut_ptr(), std::ptr::null_mut()) };
    // SAFETY: the handle of our own program.
    let ours = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    for &frame in frames.iter().take(usize::from(got)) {
        let mut module = std::ptr::null_mut();
        // SAFETY: looks up the module holding the address, no reference kept.
        let found = unsafe {
            GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, frame as *const u16, &mut module)
        };
        if found != 0 && module as usize != ours {
            return (frame as usize).wrapping_sub(module as usize);
        }
    }
    0
}

/// A constant buffer view of `size` bytes at `address` was made by the title (its thread).
pub(crate) fn cbv_made(address: u64, size: u32) {
    if !(inplace_on() || census()) {
        return;
    }
    if MADE[0].load(Relaxed).is_multiple_of(8) {
        let site = title_site();
        let mut guard = MADE_AT.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get_or_insert_with(Default::default).entry(site).or_default();
        entry.0 += 1;
        entry.1 += u64::from(address.is_multiple_of(256));
    }
    MADE[0].fetch_add(1, Relaxed);
    MADE[1].fetch_add(u64::from(address.is_multiple_of(16)), Relaxed);
    MADE[2].fetch_add(u64::from(address.is_multiple_of(256)), Relaxed);
    MADE[3].fetch_add(u64::from(size.is_multiple_of(256)), Relaxed);
    MADE[4].fetch_add(u64::from(size.next_multiple_of(256) - size), Relaxed);
}

/// Tables with constant buffers by where their first slot lies in the title's view heap, since the
/// last line: [0..13] bands of 100,000 slots, [13] those past the host heap's slots.
static BANDS: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];

/// The 8192 slot chunks (256 KiB of the title's frame allocator, which the title's view heap is
/// the memory of) a table with constant buffers was seen in, since the last line (a bit each).
static CHUNKS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// A table with constant buffers starts at title slot `slot`, and the host heap holds `host` of the
/// title's slots (the census of where the title keeps its tables; the title's heap is bigger than the host's).
pub(crate) fn slot_seen(slot: u64, host: u32) {
    BANDS[usize::try_from(slot / 100_000).unwrap_or(12).min(12)].fetch_add(1, Relaxed);
    if slot >= u64::from(host) {
        BANDS[13].fetch_add(1, Relaxed);
    }
    let chunk = slot / 8192;
    if chunk < 256 {
        CHUNKS[usize::try_from(chunk / 64).unwrap_or(0)].fetch_or(1 << (chunk % 64), Relaxed);
    }
}

/// Counts one of [`count`].
pub(crate) fn inplace_count(which: usize) {
    INPLACE[which].fetch_add(1, Relaxed);
}

/// A submission's in place constant buffers by what stood in the way: none, a copy of the
/// submission, its shaders' writes, flights in the air.
pub(crate) fn inplace_way(way: [u64; 4]) {
    for (stat, n) in INPLACE[9..12].iter().zip(&way[1..]) {
        stat.fetch_add(*n, Relaxed);
    }
}

/// [`inplace_line`], written on the frames target (shown by a release capture's default filter).
pub(crate) fn inplace_log(frames: f64) {
    if let Some(line) = inplace_line(frames) {
        tracing::info!(target: "victory_gpu::frames", "{line}");
    }
}

/// The line of the switch, for the frame-rate line (release and diagnostics).
pub(crate) fn inplace_line(frames: f64) -> Option<String> {
    if !inplace_on() && !census() {
        return None;
    }
    let f = frames.max(1e-9);
    let t = |i: usize| INPLACE[i].swap(0, Relaxed) as f64 / f;
    let m = |i: usize| MADE[i].swap(0, Relaxed) as f64 / f;
    let made = format!(
        "the title made {:.0} constant buffer views a frame: {:.0} on 16 bytes, {:.0} on 256 bytes, {:.0} of a size in whole 256s, {:.1} KB of padding if rounded to 256",
        m(0),
        m(1),
        m(2),
        m(3),
        m(4) / 1024.0,
    );
    // The sites of the title that made the most views (every 8th seen): offset in its image, views, those on 256.
    let sites = {
        let mut guard = MADE_AT.lock().unwrap_or_else(|e| e.into_inner());
        let mut all: Vec<_> = guard.take().unwrap_or_default().into_iter().collect();
        all.sort_by_key(|&(_, (n, _))| std::cmp::Reverse(n));
        all.iter().take(8).map(|&(at, (n, on256))| format!("+{at:#x}: {} views, {} on 256", n * 8, on256 * 8)).collect::<Vec<_>>().join("; ")
    };
    let bands = (0..13).map(|i| format!("{:.0}", BANDS[i].swap(0, Relaxed) as f64 / f)).collect::<Vec<_>>().join(" ");
    let chunks = CHUNKS.iter().map(|c| c.swap(0, Relaxed).count_ones()).sum::<u32>();
    let host_slots = crate::descriptor::with_view_heap(|h| h.count()).unwrap_or(0);
    Some(format!(
        "{made}; \
         tables kept in place (VICTORY_TABLES_INPLACE=1) per frame: {:.0} tables, {:.0} constant buffers (of them {:.0} seen again in the list); \
         tables made afresh after all: {:.0} (constants refused: {:.0} not a constant view, {:.0} not in place or in the card's copy, {:.0} no raw twin, \
         {:.0} not on 256 bytes, {:.0} written over by the list or too many in it); of the constants of the card's copies, {:.0} lie on 256 bytes; \
         the title's code that made the most constant buffer views (return address in its image): {sites}; \
         tables with constants by where they lie in the title's view heap (per frame, bands of 100,000 slots from 0): {bands}; {:.0} past the host heap's {host_slots} slots; {chunks} chunks of 8192 slots seen with a table; \
         the tables refused (each draw's table counts): {:.0} no host heap, {:.0} sampler heap or table off 32 bytes, {:.0} shader picks slots by a number, \
         {:.0} no name of its slots, {:.0} slots past the host heap, {:.0} a constant buffer refused; \
         lists translated anew for a write after the draw: {:.2}; \
         constant buffers in the way at submission (must be 0): {:.0} copies of the submission, {:.0} shaders' writes, {:.0} flights'",
        t(count::TABLES),
        t(count::CONSTANTS),
        t(count::MEMO),
        t(count::REFUSED_TABLES),
        t(count::NOT_VIEW),
        t(count::NOT_CARD),
        t(count::NO_TWIN),
        t(count::UNALIGNED),
        t(count::WRITTEN),
        t(count::ALIGNED_SEEN),
        BANDS[13].swap(0, Relaxed) as f64 / f,
        t(count::NO_HEAP),
        t(count::SAMPLERS),
        t(count::INDEXED),
        t(count::UNNAMED),
        t(count::PAST_HOST),
        t(count::ENTRY),
        t(count::REDONE),
        t(9),
        t(10),
        t(11),
    ))
}

struct CbvStats {
    in_place: AtomicU64,
    in_place_bytes: AtomicU64,
    copied_not_in_place: AtomicU64,
    copied_unaligned: AtomicU64,
    twinned: AtomicU64,
}

static STATS: CbvStats = CbvStats {
    in_place: AtomicU64::new(0),
    in_place_bytes: AtomicU64::new(0),
    copied_not_in_place: AtomicU64::new(0),
    copied_unaligned: AtomicU64::new(0),
    twinned: AtomicU64::new(0),
};

/// A table's constant buffer of `size` bytes was given in place.
pub(crate) fn in_place(size: u32) {
    STATS.in_place.fetch_add(1, Relaxed);
    STATS.in_place_bytes.fetch_add(u64::from(size), Relaxed);
}

/// A table's constant buffer was copied as before: `aligned` false when it
/// is in place but not on 16 bytes.
pub(crate) fn copied(aligned: bool) {
    let slot = if aligned { &STATS.copied_not_in_place } else { &STATS.copied_unaligned };
    slot.fetch_add(1, Relaxed);
}

/// A title slot's constant buffer view got a raw twin.
pub(crate) fn twinned() {
    STATS.twinned.fetch_add(1, Relaxed);
}

/// Whether a constant buffer at host address `gpu` can be a raw view of
/// those bytes: on 16 bytes.
pub(crate) fn raw_ok(gpu: u64) -> bool {
    gpu.is_multiple_of(16)
}

/// For the frame-rate line.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    inplace_log(frames);
    let f = frames.max(1e-9);
    let take = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / f;
    tracing::info!(
        target: "victory_gpu::frames",
        "renderer port 5 (VICTORY_PORT_CBV=1) per frame: {:.0} tables' constant buffers read by the card in place ({:.1} KB not copied, \
         no step at submission); copied as before: {:.0} not in place, {:.0} not on 16 bytes; {:.0} title slots' constant buffers with a raw twin",
        take(&STATS.in_place),
        take(&STATS.in_place_bytes) / 1024.0,
        take(&STATS.copied_not_in_place),
        take(&STATS.copied_unaligned),
        take(&STATS.twinned),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_views_need_sixteen_bytes() {
        assert!(raw_ok(0x3500_0010));
        assert!(raw_ok(0x3500_0100));
        assert!(!raw_ok(0x3500_0008));
        assert!(!raw_ok(0x3500_0004));
    }
}
