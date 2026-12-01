//! Making new memory of the card resident before anything can name it, and
//! the counters of what that waits for.

use super::*;

/// How new memory is made resident (`VICTORY_WAIT_RESIDENT`, read once at
/// load; not live through `VICTORY_AB`):
///
/// - 1 (unset): made resident and waited for ([`resident`], [`mapped`])
///   before anything can name it. A heap or resource of the default kind is
///   resident once it is made, but its mapping into the card's address
///   space is work of the system's that runs later: only lists sent after
///   it wait for it. Lists sent before run on, and read our descriptor heaps
///   as they are: a slot that shows a texture in a new block is a page
///   fault for them until the block is mapped. The device losses of the
///   night of 2026-11-25 were that (run n08: the fault lay in a texture
///   made in the same tenth of a second, in a new block).
/// - 0: no wait at all, which also drops the wait that guards those slots.
/// - 2: the wait stays for memory that a descriptor slot, a raw arena or a
///   block of a pool can show to lists already in flight, and is moved off
///   the submitting and list threads where it can be (the blocks the pools
///   make ahead, [`crate::pool::blocks_ahead`]); memory that only lists
///   sent after its creation can name ([`not_resident_listed`]) is made
///   with no wait, since the system orders those lists behind its mapping.
///   What still waits on the asking thread is counted in [`waits_line`].
fn resident_mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var_os("VICTORY_WAIT_RESIDENT") {
        Some(v) if v == "0" => 0,
        Some(v) if v == "2" => 2,
        _ => 1,
    })
}

pub(super) fn wait_resident() -> bool {
    resident_mode() != 0
}

/// Whether `VICTORY_WAIT_RESIDENT=2` is set (see [`resident_mode`]).
pub(crate) fn resident_for_slots_only() -> bool {
    resident_mode() == 2
}

/// The flag memory is made with that [`resident`] waits for.
pub(crate) fn not_resident() -> D3D12_HEAP_FLAGS {
    if wait_resident() { D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT } else { D3D12_HEAP_FLAG_NONE }
}

/// [`not_resident`] for memory that only lists sent after it was made can
/// name, by their own commands (addresses in the list, copies in it), never
/// a descriptor slot, a raw arena or a block of a pool. With
/// `VICTORY_WAIT_RESIDENT=2` it is made resident at once and nothing waits.
pub(crate) fn not_resident_listed() -> D3D12_HEAP_FLAGS {
    if resident_for_slots_only() { D3D12_HEAP_FLAG_NONE } else { not_resident() }
}

/// [`resident`] for memory made with [`not_resident_listed`].
#[track_caller]
pub(crate) fn resident_listed(device: &ID3D12Device, object: &impl Interface) -> windows::core::Result<()> {
    if resident_for_slots_only() {
        WAITS[0].fetch_add(1, Ordering::Relaxed);
        return Ok(());
    }
    resident(device, object)
}

/// [`mapped`] for memory made with [`not_resident_listed`].
#[track_caller]
pub(crate) fn mapped_listed(device: &ID3D12Device) -> windows::core::Result<()> {
    if resident_for_slots_only() {
        return Ok(());
    }
    mapped(device)
}

thread_local! {
    /// Set on the threads that make memory ahead of need ([`waits_off_path`]).
    static OFF_PATH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Marks the calling thread as one that makes memory ahead of need, so that
/// the waits it makes in [`resident`] and [`mapped`] count as off the path.
pub(crate) fn waits_off_path() {
    OFF_PATH.set(true);
}

/// With `VICTORY_WAIT_RESIDENT=2`, since the last [`waits_line`]: 0 buffers
/// made with no wait ([`resident_listed`]), 1 and 2 waits and microseconds
/// on threads that make memory ahead, 3 and 4 waits and microseconds on any
/// other thread (the fallback: whoever asked found nothing ready), 5 the
/// longest of those.
static WAITS: [std::sync::atomic::AtomicU64; 6] = [const { std::sync::atomic::AtomicU64::new(0) }; 6];

/// Counts one wait of `us` microseconds ([`WAITS`]).
fn note_wait(us: u64) {
    if !resident_for_slots_only() {
        return;
    }
    if OFF_PATH.get() {
        WAITS[1].fetch_add(1, Ordering::Relaxed);
        WAITS[2].fetch_add(us, Ordering::Relaxed);
    } else {
        WAITS[3].fetch_add(1, Ordering::Relaxed);
        WAITS[4].fetch_add(us, Ordering::Relaxed);
        WAITS[5].fetch_max(us, Ordering::Relaxed);
    }
}

/// The periodic line of `VICTORY_WAIT_RESIDENT=2` ([`WAITS`]), per frame of
/// the frame-rate line; nothing in the other modes.
pub(crate) fn waits_line(frames: f64) {
    if !resident_for_slots_only() {
        return;
    }
    let [free, ahead, ahead_us, inline, inline_us, longest] = std::array::from_fn(|i| WAITS[i].swap(0, Ordering::Relaxed));
    if free + ahead + inline == 0 {
        return;
    }
    tracing::info!(
        "new memory waits per frame (VICTORY_WAIT_RESIDENT=2): {:.2} made with no wait, {:.2} waited for on a worker ahead ({:.2} ms), \
         {:.2} waited for by the asking thread as a fallback ({:.2} ms, the longest {:.2} ms)",
        free as f64 / frames,
        ahead as f64 / frames,
        ahead_us as f64 / 1000.0 / frames,
        inline as f64 / frames,
        inline_us as f64 / 1000.0 / frames,
        longest as f64 / 1000.0
    );
}

/// A queue of its own that new memory is waited for with ([`mapped`]).
struct Aside {
    queue: ID3D12CommandQueue,
    list: ID3D12CommandList,
    fence: ID3D12Fence,
    event: windows::Win32::Foundation::HANDLE,
    value: u64,
    _keep: (ID3D12CommandAllocator, [ID3D12Resource; 2]),
}
// SAFETY: D3D12 objects are free-threaded, the event is waited on by one
// thread at a time (the lock).
unsafe impl Send for Aside {}

/// New memory of the card is mapped into its address space when this
/// returns: a copy of a few bytes is sent to a queue of ours after the
/// memory was made, which the system starts only when all mappings asked
/// for so far are done, and waited for. (`MakeResident` came back before
/// that: run n11 was lost as n08 was with it alone.) Best done off a hot
/// path: a tenth of a millisecond to some.
#[track_caller]
pub(crate) fn mapped(device: &ID3D12Device) -> windows::core::Result<()> {
    #[cfg(feature = "diagnostics")]
    made_by(std::panic::Location::caller(), 0);
    static ASIDE: Mutex<Option<Aside>> = Mutex::new(None);
    if !wait_resident() {
        return Ok(());
    }
    #[cfg(test)]
    called(1);
    let started = std::time::Instant::now();
    let _phase = crate::freeze::enter("new card memory: made, mapped and waited for (a copy on a queue of ours)");
    let mut aside = ASIDE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: plain object creation; the objects the list names are kept.
    unsafe {
        if aside.is_none() {
            let buffer = |kind: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES| -> windows::core::Result<ID3D12Resource> {
                let mut made: Option<ID3D12Resource> = None;
                device.CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: 256,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    state,
                    None,
                    &mut made,
                )?;
                made.ok_or_else(windows::core::Error::empty)
            };
            let from = buffer(D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ)?;
            let to = buffer(D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST)?;
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_COPY,
                ..Default::default()
            })?;
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?;
            list.CopyBufferRegion(&to, 0, &from, 0, 16);
            list.Close()?;
            *aside = Some(Aside {
                queue,
                list: list.cast()?,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                event: CreateEventW(None, false, false, None)?,
                value: 0,
                _keep: (allocator, [from, to]),
            });
        }
        let Some(a) = aside.as_mut() else { return Ok(()) };
        a.queue.ExecuteCommandLists(&[Some(a.list.clone())]);
        a.value += 1;
        a.queue.Signal(&a.fence, a.value)?;
        if a.fence.GetCompletedValue() < a.value {
            a.fence.SetEventOnCompletion(a.value, a.event)?;
            WaitForSingleObject(a.event, INFINITE);
        }
    }
    let us = started.elapsed().as_micros() as u64;
    note_wait(us);
    MAPPED[0].fetch_add(1, Ordering::Relaxed);
    MAPPED[1].fetch_add(us, Ordering::Relaxed);
    MAPPED[2].fetch_max(us, Ordering::Relaxed);
    let n = MAPPED[0].load(Ordering::Relaxed);
    if n == 1 || n.is_multiple_of(200) {
        tracing::info!(
            "new card memory waited for until it is mapped (VICTORY_WAIT_RESIDENT=0: not), since the start: {n} times, {:.1} ms, the longest {:.1} ms",
            MAPPED[1].load(Ordering::Relaxed) as f64 / 1000.0,
            MAPPED[2].load(Ordering::Relaxed) as f64 / 1000.0
        );
    }
    Ok(())
}

/// Times, microseconds and the longest of [`mapped`].
static MAPPED: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// New memory (made with [`not_resident`]) is resident when this returns.
#[track_caller]
pub(crate) fn resident(device: &ID3D12Device, object: &impl Interface) -> windows::core::Result<()> {
    #[cfg(feature = "diagnostics")]
    made_by(std::panic::Location::caller(), 0);
    if !wait_resident() {
        return Ok(());
    }
    #[cfg(test)]
    called(0);
    let started = std::time::Instant::now();
    let _phase = crate::freeze::enter("new memory: MakeResident");
    let object: ID3D12Pageable = object.cast()?;
    let call = crate::freeze::call("MakeResident", 0);
    // SAFETY: a live heap or resource of the device's.
    let made = unsafe { device.MakeResident(&[Some(object)]) };
    drop(call);
    crate::copyskip::note_resident();
    let us = started.elapsed().as_micros() as u64;
    note_wait(us);
    RESIDENT[0].fetch_add(1, Ordering::Relaxed);
    RESIDENT[1].fetch_add(us, Ordering::Relaxed);
    RESIDENT[2].fetch_max(us, Ordering::Relaxed);
    static SAID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = RESIDENT[0].load(Ordering::Relaxed);
    if n >= 1000 * (SAID.load(Ordering::Relaxed) + 1) {
        SAID.store(n / 1000, Ordering::Relaxed);
        tracing::info!(
            "new memory waited for (VICTORY_WAIT_RESIDENT=0: not), since the start: {n} times, {:.1} ms, the longest {:.1} ms",
            RESIDENT[1].load(Ordering::Relaxed) as f64 / 1000.0,
            RESIDENT[2].load(Ordering::Relaxed) as f64 / 1000.0
        );
    }
    made
}

/// Where new memory waited for ([`resident`], [`mapped`]) was asked for,
/// since the start, said every 5,000.
#[cfg(feature = "diagnostics")]
pub(super) fn made_by(at: &'static std::panic::Location<'static>, which: usize) {
    static BY: Mutex<Option<std::collections::HashMap<(u32, &'static str), [u64; 2]>>> = Mutex::new(None);
    static ALL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut by = BY.lock().unwrap_or_else(|e| e.into_inner());
    by.get_or_insert_with(Default::default).entry((at.line(), at.file())).or_default()[which] += 1;
    if (ALL.fetch_add(1, Ordering::Relaxed) + 1).is_multiple_of(5000) {
        let mut all: Vec<_> = by.as_ref().into_iter().flatten().map(|(k, v)| (*k, *v)).collect();
        all.sort_by_key(|(_, v)| std::cmp::Reverse(v[0] + v[1]));
        let said: Vec<String> = all.iter().take(8).map(|((line, file), [r, m])| format!("{file}:{line} {r}+{m}")).collect();
        tracing::info!("new memory waited for, by where it was asked for (waits, buffers made): {}", said.join(", "));
    }
}

/// Which callers made the committed unordered-access buffers, said every 20
/// made (callers by file and line with their count and bytes, the top six),
/// so that a freeze that made many in one frame names who asked.
pub(super) fn uav_made_by(at: &'static std::panic::Location<'static>, size: u64) {
    static BY: Mutex<Option<std::collections::HashMap<(u32, &'static str), [u64; 2]>>> = Mutex::new(None);
    static ALL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut by = BY.lock().unwrap_or_else(|e| e.into_inner());
    let entry = by.get_or_insert_with(Default::default).entry((at.line(), at.file())).or_default();
    entry[0] += 1;
    entry[1] += size;
    if (ALL.fetch_add(1, Ordering::Relaxed) + 1).is_multiple_of(20) {
        let mut all: Vec<_> = by.as_ref().into_iter().flatten().map(|(k, v)| (*k, *v)).collect();
        all.sort_by_key(|(_, v)| std::cmp::Reverse(v[1]));
        let said: Vec<String> = all.iter().take(6).map(|((line, file), [n, b])| format!("{file}:{line} {n} ({} MB)", b >> 20)).collect();
        tracing::info!("committed unordered-access buffers made, by caller: {}", said.join(", "));
    }
}

/// Times, microseconds and the longest of [`resident`].
pub(super) static RESIDENT: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];
