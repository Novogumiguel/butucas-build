//! `VICTORY_NATIVE_R2` (off by default, read once): the part of the title's graphics heap that only its CPU writes
//! (the constant chunks, descriptor tables and allocator nodes, called R2 in the notes) kept where the card reads it.
//!
//! Where the bytes are, and who moves them. Today the title writes R2 in PC memory, the layer watches the pages, copies
//! what changed into the card's copy of the heap, compares that copy and reads constants out of it again for fills. The
//! design (docs/findings.md, "Phase 1, native memory") puts the title's R2 pointers in card memory the CPU maps
//! (a `GPU_UPLOAD` heap): one move per byte, the title's store, and nothing of ours reads R2 with the CPU, since a
//! scalar read of that memory costs 0.5 to 1.6 microseconds. The condition is therefore a count: every read of R2 by
//! code of ours, per frame, on a stats line.
//!
//! This module is the counter, and the place: the card's heap and where the title's block goes so that R2 to R4 lie on it
//! (stage B, below). The title facts it needs are in the title folder (`r2.area_global`, `r2.records_global`,
//! `r2.chunk_global`: image offsets; `r2.heap_bytes`: the bytes of R2, R3 and R4 together, which the title lays out
//! one after the other at the end of its graphics block); without them the range is unknown and nothing is counted or
//! placed.
//!
//! Stage B. The title reserves one block for its graphics heap (`XMemVirtualAlloc`, 32-bit, placeholder) and cuts it
//! into five regions in one order: R0, R1, R2, R3, R4. R2 to R4 are the last `r2.heap_bytes` of it, so the block's
//! size says where R2 starts. At launch (`prepare`) the layer makes one `GPU_UPLOAD` heap of that size (card memory the
//! CPU maps through the resizable BAR) with the address space closed around `CreateHeap` but one hole below 4 GiB,
//! where the driver maps it (measured: the mapping lands on the hole's start; `tests/native_mem_probe.rs`), and keeps a
//! free margin below the hole. When the title asks for the block, `block` says where: the margin's end, so that the
//! block's tail is the mapping. The title's own calls over that tail (splitting the reservation, committing, mapping
//! physical pages) are answered as done, since the memory is there (`owns_range`). Buffers and windows over it are
//! placed in the heap (`place_for`, shaped as the other title memory in place: no host copy, no write watch, no refresh,
//! no compare). Any step that fails leaves everything as without the switch, and says so once.
//!
//! Where the bytes are, and who moves them, in stage B: the title's CPU writes them once, into the card's memory (the
//! move it makes anyway); shaders read them where they are; a fill of constants or a copy whose source lies there is a
//! copy on the card (`HostList::card_fill`), not a read of ours. A CPU read of the heap by any code of ours is counted.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows_sys::Win32::System::Memory as mem;
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

use crate::inplace::Placed;

const MIB: usize = 1 << 20;
const GIB: usize = 1 << 30;
/// The unit the system reserves and heaps are cut in.
const GRAIN: usize = 64 << 10;
/// Free address space kept below the hole for R0 and R1 (11.5 MB in the title), given back at `block`.
const MARGIN: usize = 64 * MIB;
/// Rooms left open above 4 GiB while the heap is made: smaller than the heap, so the driver cannot map it there, and
/// as large as that allows, since they are all the address space the process has meanwhile: the driver's own threads
/// (made with the device, before the heap) may allocate in it. Of our threads only the launching one exists then (it
/// runs `prepare` before the image is loaded and before any worker or the title's threads are started, and the log
/// writes in the calling thread), and it allocates nothing between the first reservation and the release but the
/// vector of reservations, sized beforehand.
const ROOM: usize = 128 * MIB;

/// Whether the switch is on.
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_NATIVE_R2").is_some_and(|v| v == "1"))
}

static IMAGE: AtomicUsize = AtomicUsize::new(0);

/// Where the title's main image is mapped.
pub fn image(base: usize) {
    IMAGE.store(base, Relaxed);
}

/// The chunk area of the title's constant allocator: R2.
pub(crate) struct Area {
    pub start: usize,
    pub end: usize,
    pub records: usize,
    pub chunk: usize,
}

/// Reads the title's chunk globals (places from the title folder). The count of records is the run of records whose
/// base lies in the area, as the title's allocator lays them out.
pub(crate) fn area() -> Option<Area> {
    let base = IMAGE.load(Relaxed);
    if base == 0 {
        return None;
    }
    let at = |key: &str| victory_core::title::number(key).map(|rva| base + rva as usize);
    let (area_at, records_at, chunk_at) = (at("r2.area_global")?, at("r2.records_global")?, at("r2.chunk_global")?);
    // SAFETY: the title is running; these are its own globals at places its facts name. Unaligned reads; the array
    // is bounded below.
    unsafe {
        let area = (area_at as *const usize).read_unaligned();
        let records = (records_at as *const usize).read_unaligned();
        let size = (chunk_at as *const u32).read_unaligned() as usize;
        if area == 0 || records == 0 || size == 0 || size > (16 << 20) {
            return None;
        }
        let mut n = 0usize;
        let mut top = area;
        while n < 4096 {
            let b = ((records + n * 88 + 0x10) as *const usize).read_unaligned();
            if b < area || b >= area + (256 << 20) || !(b - area).is_multiple_of(size) {
                break;
            }
            top = top.max(b + size);
            n += 1;
        }
        (n > 0).then_some(Area { start: area, end: top, records: n, chunk: size })
    }
}

static LO: AtomicUsize = AtomicUsize::new(usize::MAX);
static HI: AtomicUsize = AtomicUsize::new(0);
static LOOKS: AtomicUsize = AtomicUsize::new(0);
static CHUNKS: AtomicUsize = AtomicUsize::new(0);
static CHUNK: AtomicUsize = AtomicUsize::new(0);
static READS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

/// The layer read `len` bytes of title memory at `src` with the CPU (a refresh into a host copy, a fill, a copy
/// step). Counted when they lie in R2, or, with the heap placed, anywhere in it (every read of it crosses the bus).
#[inline]
pub(crate) fn read(src: usize, len: usize) {
    if !enabled() {
        return;
    }
    let (mut lo, mut hi) = (LO.load(Relaxed), HI.load(Relaxed));
    if hi == 0
        && LOOKS.fetch_add(1, Relaxed).is_multiple_of(4096)
        && let Some(a) = area()
    {
        LO.store(a.start, Relaxed);
        HI.store(a.end, Relaxed);
        CHUNKS.store(a.records, Relaxed);
        CHUNK.store(a.chunk, Relaxed);
        (lo, hi) = (a.start, a.end);
    }
    if ACTIVE.load(Relaxed) {
        (lo, hi) = (BASE.load(Relaxed), BASE.load(Relaxed) + SIZE.load(Relaxed));
    }
    if src < hi && src + len > lo {
        READS.fetch_add(1, Relaxed);
        BYTES.fetch_add(len as u64, Relaxed);
    }
}

/// The stats line.
pub(crate) fn log(frames: f64) {
    if !enabled() {
        return;
    }
    let (reads, bytes) = (READS.swap(0, Relaxed), BYTES.swap(0, Relaxed));
    let (lo, hi) = (LO.load(Relaxed), HI.load(Relaxed));
    let placed = if ACTIVE.load(Relaxed) {
        format!(
            "; placed on the card at {:#x}+{:#x}: {} buffers or windows in it, {} fills or copies done on the card ({:.2} MB), {} title calls over it answered as done, {:.1} MB of it zeroed on decommits and releases",
            BASE.load(Relaxed),
            SIZE.load(Relaxed),
            PLACED.load(Relaxed),
            CARD_FILLS.swap(0, Relaxed),
            CARD_BYTES.swap(0, Relaxed) as f64 / 1e6,
            ANSWERED.load(Relaxed),
            WIPED.load(Relaxed) as f64 / 1e6,
        )
    } else {
        String::new()
    };
    if hi == 0 {
        tracing::info!(target: "victory_gpu::frames", "native r2: range of R2 not known (no title facts or the title has not made it yet){placed}");
        return;
    }
    tracing::info!(
        target: "victory_gpu::frames", "native r2: R2 {lo:#x}..{hi:#x} ({:.1} MB, {} chunks of {:#x}); reads of it by the layer's CPU per frame: {:.1} calls, {:.3} MB (each one is a stall of 0.5 to 1.6 microseconds if R2 were card memory){placed}",
        (hi - lo) as f64 / 1e6,
        CHUNKS.load(Relaxed),
        CHUNK.load(Relaxed),
        reads as f64 / frames,
        bytes as f64 / 1e6 / frames,
    );
}

// ---- stage B: the card's heap, and where the title's block goes ----

/// The mapped heap: the CPU's pointer, the heap and one buffer over all of it.
struct Arena {
    base: usize,
    size: usize,
    heap: ID3D12Heap,
    whole: ID3D12Resource,
    /// The free room below the hole, reserved until `block` gives it back: base and bytes.
    margin: Mutex<Option<(usize, usize)>>,
}

// SAFETY: D3D12 objects are free-threaded; the mapping is plain memory.
unsafe impl Send for Arena {}
// SAFETY: as above; the margin is behind its lock.
unsafe impl Sync for Arena {}

static ARENA: OnceLock<Option<Arena>> = OnceLock::new();
/// The title's block was placed on the arena: the memory is the card's from here on.
static ACTIVE: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicUsize = AtomicUsize::new(0);
static PLACED: AtomicU64 = AtomicU64::new(0);
static ANSWERED: AtomicU64 = AtomicU64::new(0);
static WIPED: AtomicU64 = AtomicU64::new(0);
static CARD_FILLS: AtomicU64 = AtomicU64::new(0);
static CARD_BYTES: AtomicU64 = AtomicU64::new(0);

fn arena() -> Option<&'static Arena> {
    ARENA.get().and_then(Option::as_ref)
}

/// Said once: a step of stage B did not hold and the run goes on as without the switch.
fn fall_back(why: &str) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::info!("VICTORY_NATIVE_R2: falls back to the old path (R2 stays in the PC): {why}");
    }
}

/// At launch, with the switch set: the host device and the heap are made now, before the title has a thread
/// (`CreateHeap` takes seconds with the address space closed).
pub fn prepare() {
    if !enabled() {
        return;
    }
    let started = Instant::now();
    let made = ARENA.get_or_init(make).is_some();
    tracing::info!(made, ms = started.elapsed().as_secs_f64() * 1e3, "VICTORY_NATIVE_R2: the card's heap made at launch");
}

fn make() -> Option<Arena> {
    let Some(bytes) = victory_core::title::number("r2.heap_bytes").map(|n| n as usize).filter(|n| n.is_multiple_of(GRAIN) && *n >= 16 * MIB)
    else {
        fall_back("the title folder has no r2.heap_bytes");
        return None;
    };
    let Some(host) = crate::host::host() else {
        fall_back("no host device");
        return None;
    };
    if !host.mapped_card_memory() {
        fall_back("the card offers no CPU-mapped memory (GPU upload heaps)");
        return None;
    }
    let mut why = String::new();
    for attempt in 1..=2 {
        match map_in_hole(host, bytes) {
            Ok(arena) => {
                tracing::info!(
                    mapped = format_args!("{:#x}", arena.base),
                    mb = bytes / MIB,
                    attempt,
                    "VICTORY_NATIVE_R2: a heap of the card's memory, mapped for the CPU below 4 GiB"
                );
                return Some(arena);
            }
            Err(e) => why = e,
        }
    }
    fall_back(&format!("the heap could not be mapped below 4 GiB in two tries: {why}"));
    None
}

/// The address space reserved while the heap is made: released on drop.
#[derive(Default)]
struct Reserved(Vec<usize>);

impl Reserved {
    /// Reserves `[base, base + size)`, in halves where a whole run is refused.
    fn run(&mut self, base: usize, size: usize) {
        if size < GRAIN {
            return;
        }
        // SAFETY: reserves address space only, at an address we name; a refusal is handled.
        let got = unsafe { mem::VirtualAlloc(base as *const _, size, mem::MEM_RESERVE, mem::PAGE_NOACCESS) };
        if !got.is_null() {
            self.0.push(got as usize);
        } else if size > GRAIN {
            let half = (size / 2) / GRAIN * GRAIN;
            self.run(base, half);
            self.run(base + half, size - half);
        }
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        for &b in &self.0 {
            // SAFETY: a reservation of ours, released whole.
            unsafe { mem::VirtualFree(b as *mut _, 0, mem::MEM_RELEASE) };
        }
    }
}

/// The free runs of `[lo, hi)` in grains: `(base, size)`.
fn free_runs(lo: usize, hi: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = lo;
    while at < hi {
        // SAFETY: a query of the address space; `info` is written.
        let mut info: mem::MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { mem::VirtualQuery(at as *const _, &mut info, size_of_val(&info)) } == 0 {
            break;
        }
        let base = info.BaseAddress as usize;
        let end = base.saturating_add(info.RegionSize).min(hi);
        if info.State == mem::MEM_FREE {
            let (b, e) = (base.max(at).div_ceil(GRAIN) * GRAIN, end / GRAIN * GRAIN);
            if e > b {
                out.push((b, e - b));
            }
        }
        if end <= at {
            break;
        }
        at = end;
    }
    out
}

/// One try. The driver picks the CPU address of a GPU upload heap when the heap is made (measured on the 4070 SUPER:
/// the later calls, residency, the buffer, `Map`, missed a hole every time), so the address space is closed around
/// `CreateHeap` and only it: reserved but one hole of the heap's size below 4 GiB and two small rooms above, with a
/// margin below the hole kept for the title's R0 and R1. The mapping lands on the hole's start. Seconds with the space
/// closed, which is why it is done at launch.
fn map_in_hole(host: &crate::host::Host, bytes: usize) -> Result<Arena, String> {
    // Everything the walks need is made before the address space closes: allocations of ours while it is closed
    // could fail.
    // SAFETY: fills `sys`.
    let top = {
        let mut sys: SYSTEM_INFO = unsafe { std::mem::zeroed() };
        unsafe { GetSystemInfo(&mut sys) };
        sys.lpMaximumApplicationAddress as usize + 1
    };
    let low = free_runs(GRAIN, 4 * GIB);
    let above = free_runs(4 * GIB, top);
    let hole_at = low
        .iter()
        .rev()
        .find_map(|&(b, s)| {
            let end = (b + s) / GRAIN * GRAIN;
            (end >= bytes + MARGIN && end - bytes - MARGIN >= b).then_some(end - bytes)
        })
        .ok_or("no free hole below 4 GiB")?;
    // SAFETY: reserves address space only; kept (not in `reserved`) until `block`.
    let margin = unsafe { mem::VirtualAlloc((hole_at - MARGIN) as *const _, MARGIN, mem::MEM_RESERVE, mem::PAGE_NOACCESS) };
    if margin.is_null() {
        return Err("the margin below the hole is not free".into());
    }
    let release_margin = |margin: *mut std::ffi::c_void| {
        // SAFETY: the reservation made above.
        unsafe { mem::VirtualFree(margin, 0, mem::MEM_RELEASE) };
    };
    let device = &host.device;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes as u64,
        Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_GPU_UPLOAD, ..Default::default() },
        Alignment: 0,
        Flags: crate::host::not_resident() | D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    let mut reserved = Reserved::default();
    reserved.0.reserve(low.len() + above.len() + 8);
    let closed = Instant::now();
    let mut rooms = 0;
    for (b, s) in above {
        let (mut from, to) = (b, b + s);
        if rooms < 2 && to - from > 2 * ROOM && ROOM < bytes {
            from += ROOM;
            rooms += 1;
        }
        reserved.run(from, to - from);
    }
    for (b, s) in low {
        let (from, to) = (b, b + s);
        if from <= hole_at && hole_at < to {
            // The margin is reserved already.
            reserved.run(from, hole_at - MARGIN - from);
            reserved.run(hole_at + bytes, to - (hole_at + bytes));
        } else {
            reserved.run(from, to - from);
        }
    }
    // SAFETY: plain creation of a heap; the call that makes the driver pick its CPU address.
    let made = unsafe { device.CreateHeap(&desc, &mut heap) };
    drop(reserved);
    tracing::info!(closed_ms = closed.elapsed().as_secs_f64() * 1e3, "VICTORY_NATIVE_R2: the address space was closed around the heap's creation");
    let fail = |why: String| {
        release_margin(margin);
        Err(why)
    };
    if let Err(e) = made {
        return fail(format!("no heap: {e}"));
    }
    let Some(heap) = heap else { return fail("no heap".into()) };
    let mut whole: Option<ID3D12Resource> = None;
    let mut data = std::ptr::null_mut();
    // SAFETY: residency of the heap, then one buffer over all of it and the CPU's pointer to it.
    let mapped = unsafe {
        crate::host::resident(device, &heap)
            .and_then(|()| crate::host::mapped(device))
            .and_then(|()| {
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: bytes as u64,
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    // Shaders may write what the title declares writable; the CPU only writes.
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..Default::default()
                };
                device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut whole)
            })
            .and_then(|()| match &whole {
                Some(w) => w.Map(0, None, Some(&mut data)),
                None => Err(windows::core::Error::empty()),
            })
    };
    if let Err(e) = mapped {
        return fail(format!("the heap could not be made resident or mapped: {e}"));
    }
    let (ptr, Some(whole)) = (data as usize, whole) else { return fail("no buffer".into()) };
    if ptr != hole_at {
        return fail(format!("the mapping at {ptr:#x} is not on the hole at {hole_at:#x} (stolen, or the driver chose)"));
    }
    Ok(Arena { base: ptr, size: bytes, heap, whole, margin: Mutex::new(Some((hole_at - MARGIN, MARGIN))) })
}

/// The title asks for its graphics block: `size` bytes, 32-bit, reserved as placeholders. If the heap is mapped and
/// `size` leaves room for it, the bytes of the block that come before the heap: the caller reserves
/// `[base, base + len)` (the margin below the mapping, given back now) and no more, and says so with [`block_placed`].
/// `None`: the block is made as before.
pub fn block(size: usize) -> Option<(usize, usize)> {
    let a = arena()?;
    // Other 32-bit reservations of the title that are no bigger than the heap are not the block: no word about them.
    let below = size.checked_sub(a.size).filter(|b| *b > 0)?;
    if below > MARGIN || !below.is_multiple_of(GRAIN) {
        fall_back(&format!("the block of {size:#x} bytes needs {below:#x} below the heap of {:#x}: not a whole number of grains, or more than the margin", a.size));
        return None;
    }
    let (at, _) = a.margin.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    // SAFETY: the reservation made at launch, given back whole so that the caller can reserve inside it.
    unsafe { mem::VirtualFree(at as *mut _, 0, mem::MEM_RELEASE) };
    Some((a.base - below, below))
}

/// The block was reserved as [`block`] said: the heap is the title's R2 to R4 from here on.
pub fn block_placed() {
    let a = arena().expect("block_placed follows block");
    BASE.store(a.base, Relaxed);
    SIZE.store(a.size, Relaxed);
    ACTIVE.store(true, Relaxed);
    tracing::info!(at = format_args!("{:#x}", a.base), mb = a.size / MIB, "VICTORY_NATIVE_R2: the title's R2 to R4 are the card's memory the CPU maps");
}

/// The block could not be reserved where [`block`] said: made as before; the heap stays unused.
pub fn block_refused() {
    fall_back("the block could not be reserved below the heap");
}

/// Whether `[start, start + len)` shares a byte with the placed heap.
pub fn owns_range(start: usize, len: usize) -> bool {
    ACTIVE.load(Relaxed) && start < BASE.load(Relaxed) + SIZE.load(Relaxed) && start.saturating_add(len.max(1)) > BASE.load(Relaxed)
}

/// The title asked (split, join, commit, mapped pages over) a range that lies whole inside the heap: nothing to do,
/// the memory is there. A range that only overlaps the heap is not answered: [`outside`] gives the parts the real
/// call is still made for.
pub fn answered(start: usize, len: usize) -> bool {
    let own = owns(start as u64, len as u64);
    if own {
        ANSWERED.fetch_add(1, Relaxed);
    }
    own
}

/// Whether `[start, start + len)` ends exactly where the placed heap begins. The block's reservation stops there (it holds
/// only R0 and R1), so the title's last split of it (`VirtualFree` with `MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER` over R1,
/// which in the title's own reservation leaves R2 to R4 as the rest) names the whole of what is left of the placeholder:
/// Windows refuses such a split (ERROR_INVALID_ADDRESS, measured with a probe), the title then gives up its graphics
/// memory and stops at a trap. There is nothing to split, so the call is answered as done.
pub fn ends_at_heap(start: usize, len: usize) -> bool {
    ACTIVE.load(Relaxed) && len != 0 && start.checked_add(len) == Some(BASE.load(Relaxed))
}

/// The parts of `[start, start + len)` that lie outside the placed heap (empty ones have length 0): below it and above
/// it. Used when a range overlaps the heap without lying inside it.
pub fn outside(start: usize, len: usize) -> [(usize, usize); 2] {
    let (base, end) = (BASE.load(Relaxed), BASE.load(Relaxed) + SIZE.load(Relaxed));
    let stop = start.saturating_add(len);
    let below = (start, base.min(stop).saturating_sub(start));
    let above_from = end.max(start);
    [below, (above_from, stop.saturating_sub(above_from))]
}

/// A decommit or a release reached a range of the heap: the memory stays (it is the card's) and reads as zero when
/// the title commits it again, as decommitted pages do. Zeroes the part of `[start, start + len)` inside the heap.
pub fn wipe(start: usize, len: usize) {
    if !owns_range(start, len) {
        return;
    }
    let (base, end) = (BASE.load(Relaxed), BASE.load(Relaxed) + SIZE.load(Relaxed));
    let (from, to) = (start.max(base), start.saturating_add(len).min(end));
    // SAFETY: inside the mapped heap, which lives for the process; the title gave these pages back.
    unsafe { std::ptr::write_bytes(from as *mut u8, 0, to - from) };
    WIPED.fetch_add((to - from) as u64, Relaxed);
}

/// Whether `[start, start + len)` lies inside the placed heap.
pub(crate) fn owns(start: u64, len: u64) -> bool {
    let (base, end) = (BASE.load(Relaxed) as u64, (BASE.load(Relaxed) + SIZE.load(Relaxed)) as u64);
    ACTIVE.load(Relaxed) && start >= base && start.saturating_add(len.max(1)) <= end
}

/// A buffer or window over title memory `[start, start + len)` in the heap, placed in it: no copy of ours.
pub(crate) fn place_for(start: u64, len: u64, window: bool) -> Option<Placed> {
    if !owns(start, len) {
        return None;
    }
    let a = arena()?;
    let bias = start - a.base as u64;
    // SAFETY: a live buffer.
    let gpu = unsafe { a.whole.GetGPUVirtualAddress() } + bias;
    crate::inplace::counted(window, len);
    PLACED.fetch_add(1, Relaxed);
    Some(Placed { buffer: a.whole.clone(), heap: a.heap.clone(), gpu, bias })
}

/// A fill or a copy of `len` bytes was done on the card out of the heap.
pub(crate) fn card_filled(len: u64) {
    CARD_FILLS.fetch_add(1, Relaxed);
    CARD_BYTES.fetch_add(len, Relaxed);
}
