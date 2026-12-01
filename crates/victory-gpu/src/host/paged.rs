//! `VICTORY_RESIDENT_ASYNC`: a list's own new buffers on the card made
//! resident by the system's paging queue, each thread on a fence of its own,
//! with every host queue told to wait for those fences before the lists that
//! use them ([`paged_before`]). Kept out of `host.rs`, which holds
//! [`resident`] and [`mapped`], the synchronous path this stands beside.
//!
//! Where the bytes are: none move here. The buffers are made on the card by
//! [`Host::uav_buffer_queued`]; this only decides who waits for them to be
//! resident (a queue on the card, not the thread that made them).

use super::*;

/// Whether a list's own buffers on the card are made resident without the
/// thread that made them waiting for it (`VICTORY_RESIDENT_ASYNC=1`, off by
/// default; joins `VICTORY_AB` in a diagnostics build). The worst freezes
/// left in loading were [`resident`] on victory-submit and the list threads
/// (959 and 302 ms in abrback-1128-0812), about three quarters of them for
/// buffers of [`Host::uav_buffer`] that no descriptor slot shows and the CPU
/// never maps. With the switch those of them that only lists recorded after
/// they were made reach, by their address or in copies
/// ([`Host::uav_buffer_queued`]), are handed to the system's paging queue
/// with `EnqueueMakeResident`, which signals a fence of the calling thread's
/// ([`PagedFence`]) when they are resident; every host queue that runs such
/// lists waits for those fences on the card before them ([`paged_before`]),
/// and no copy is waited for ([`mapped`]). Everything else (the memory the
/// CPU maps at once, and what a slot or a raw arena shows to lists already
/// in flight) keeps [`resident`] and [`mapped`] as they are. Off: the same
/// calls as before.
///
/// What this takes off is the making thread's wait (a list thread under the
/// alias lock, or victory-submit under the card-work lock). It does not by
/// itself take the paging off the frame: a queue told to wait stands until
/// the paging is done, and with `VICTORY_SUBMIT_FRAMES=1` victory-submit
/// then waits for that submission's fence. Whether the frame gains is for a
/// run to show: [`resident_line`] counts the waits that were still pending
/// at a send, how many values they were behind and how old the oldest was,
/// next to the longest time from an enqueue to a send seeing it done.
pub(super) fn resident_async() -> bool {
    crate::asked_for!("VICTORY_RESIDENT_ASYNC")
}

/// How many threads may enqueue residencies, each on a fence of its own.
/// The threads that make queued buffers are the list threads
/// (`VICTORY_THIN_THREADS`, at most 32), victory-submit and, without the
/// thin path, the title's recording threads; one past the last slot keeps
/// the synchronous path ([`enqueue_resident`] counts it as refused).
const PAGED_SLOTS: usize = 64;

/// How many of a fence's latest values keep the time they were enqueued
/// ([`Paged::at`]); an older one is simply not timed.
const PAGED_RING: usize = 64;

/// The values one thread had the paging queue signal on its fence. Only the
/// owning thread asks ([`Paged::ask`]), so the values rise in the order that
/// thread enqueued the residencies (the order the paging queue finishes
/// them in) with no lock of ours around the kernel call: a lock shared by
/// every thread that makes such buffers would line the list threads and
/// victory-submit up behind the slowest residency. `asked` is the highest
/// value enqueued, read by any sender without a lock.
struct Paged {
    asked: std::sync::atomic::AtomicU64,
    /// The highest value a sender has seen done ([`Paged::saw`]).
    seen: std::sync::atomic::AtomicU64,
    /// For the latest [`PAGED_RING`] values: microseconds since
    /// [`PAGED_SINCE`] when it was enqueued, shifted up by 24, with the low
    /// 24 bits of the value under it, so a reader knows which value the
    /// time belongs to.
    at: [std::sync::atomic::AtomicU64; PAGED_RING],
}

/// The start of the clock of [`Paged::at`].
static PAGED_SINCE: OnceLock<std::time::Instant> = OnceLock::new();

impl Paged {
    const fn new() -> Paged {
        Paged {
            asked: std::sync::atomic::AtomicU64::new(0),
            seen: std::sync::atomic::AtomicU64::new(0),
            at: [const { std::sync::atomic::AtomicU64::new(0) }; PAGED_RING],
        }
    }

    /// Calls `enqueue` with the next value, and keeps the value only when it
    /// succeeded: a refused enqueue leaves no value behind that nothing will
    /// ever signal (a queue told to wait for it would wait for good). Only
    /// the thread that owns this calls it, so nothing else moves `asked`
    /// between the load and the store.
    fn ask(&self, enqueue: impl FnOnce(u64) -> windows::core::Result<()>) -> windows::core::Result<u64> {
        let value = self.asked.load(Ordering::Relaxed) + 1;
        enqueue(value)?;
        let us = PAGED_SINCE.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64;
        self.at[value as usize % PAGED_RING].store(us << 24 | value & 0xff_ffff, Ordering::Relaxed);
        self.asked.store(value, Ordering::Release);
        Ok(value)
    }

    /// Microseconds since `value` was enqueued, while the ring still holds it.
    fn age(&self, value: u64) -> Option<u64> {
        let at = self.at[value as usize % PAGED_RING].load(Ordering::Relaxed);
        if at & 0xff_ffff != value & 0xff_ffff {
            return None;
        }
        Some((PAGED_SINCE.get()?.elapsed().as_micros() as u64).saturating_sub(at >> 24))
    }

    /// A sender found the fence at `completed`: the oldest value it had not
    /// seen done yet is timed from its enqueue to now ([`RESIDENCY`] 8), an
    /// upper bound on its paging, late by at most the time between sends.
    fn saw(&self, completed: u64) {
        let before = self.seen.fetch_max(completed, Ordering::Relaxed);
        if completed > before
            && let Some(us) = self.age(before + 1)
        {
            RESIDENCY[8].fetch_max(us, Ordering::Relaxed);
        }
    }
}

/// A thread's fence for [`enqueue_resident`] and its values.
struct PagedFence {
    fence: ID3D12Fence,
    paged: Paged,
}

/// One per thread that enqueued a residency, in the order they first did;
/// [`PAGED_TAKEN`] is how many slots were handed out (a slot handed out may
/// still be empty for a moment, or for good when its fence was not made).
static PAGED: [OnceLock<PagedFence>; PAGED_SLOTS] = [const { OnceLock::new() }; PAGED_SLOTS];

/// Slots of [`PAGED`] handed out, possibly past [`PAGED_SLOTS`].
static PAGED_TAKEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

thread_local! {
    /// This thread's slot of [`PAGED`]: [`PAGED_UNTRIED`] before the first
    /// enqueue, [`PAGED_NONE`] when it has none.
    static PAGED_MINE: std::cell::Cell<u8> = const { std::cell::Cell::new(PAGED_UNTRIED) };
}

const PAGED_UNTRIED: u8 = u8::MAX;
const PAGED_NONE: u8 = u8::MAX - 1;

/// This thread's fence for [`enqueue_resident`], made on its first call;
/// `None` past the last slot or when the fence could not be made.
fn paged_mine(device: &ID3D12Device) -> Option<&'static PagedFence> {
    PAGED_MINE.with(|mine| {
        if mine.get() == PAGED_UNTRIED {
            let i = PAGED_TAKEN.fetch_add(1, Ordering::AcqRel);
            // SAFETY: a plain fence of our own.
            let made = (i < PAGED_SLOTS).then(|| unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.ok()).flatten();
            // (The slot is this thread's alone, so the set cannot find it taken.)
            let kept = made.is_some_and(|fence| PAGED[i].set(PagedFence { fence, paged: Paged::new() }).is_ok());
            mine.set(if kept { i as u8 } else { PAGED_NONE });
        }
        let i = mine.get();
        if i == PAGED_NONE { None } else { PAGED[usize::from(i)].get() }
    })
}

/// How far `Host::queue` was told to wait for each fence of [`PAGED`]
/// ([`paged_before`]).
pub(crate) static HOST_PAGED: [std::sync::atomic::AtomicU64; PAGED_SLOTS] =
    [const { std::sync::atomic::AtomicU64::new(0) }; PAGED_SLOTS];

/// How far the compute queue of `VICTORY_ASYNC_COMPUTE` was told to wait for
/// each fence of [`PAGED`].
pub(crate) static COMPUTE_PAGED: [std::sync::atomic::AtomicU64; PAGED_SLOTS] =
    [const { std::sync::atomic::AtomicU64::new(0) }; PAGED_SLOTS];

/// Since the last frame line ([`resident_line`]): 0 residencies enqueued,
/// 1 enqueues refused (made resident and waited for as before instead),
/// 2 waits put on a queue for a residency still pending at the send, 3 waits
/// done on the CPU because a queue could not be told to, 4 microseconds in
/// the enqueue calls and 5 the longest call, 6 sends that found every new
/// value already done (no wait put on the queue), 7 the most values a send
/// found pending on one fence, 8 the longest from an enqueue to a send
/// seeing it done ([`Paged::saw`]) and 9 the age of the oldest residency a
/// send found pending, in microseconds. The enqueue still goes through the
/// kernel's residency work on the calling thread, but under no lock of
/// ours, so a long call (4, 5) is the kernel, not a wait for another thread.
static RESIDENCY: [std::sync::atomic::AtomicU64; 10] = [const { std::sync::atomic::AtomicU64::new(0) }; 10];

// Calls of `resident`, `mapped`, enqueues of `enqueue_resident` and queue
// waits of `paged_before` on this thread, for the tests (each test runs on
// a thread of its own).
#[cfg(test)]
thread_local! {
    static CALLS: std::cell::Cell<[u32; 4]> = const { std::cell::Cell::new([0; 4]) };
}

#[cfg(test)]
pub(super) fn called(which: usize) {
    CALLS.with(|c| {
        let mut n = c.get();
        n[which] += 1;
        c.set(n);
    });
}

/// New memory (made with [`not_resident`]) is resident before any list sent
/// after this returns runs on a queue that called [`paged_before`] first:
/// the residency is enqueued on the system's paging queue and signals this
/// thread's fence ([`paged_mine`]). Only for memory that the CPU does not
/// map and that no list sent before can reach (no descriptor slot, no raw
/// arena): a list in flight has no wait in front of it. Where the enqueue
/// is refused (an older runtime, no fence or no slot left) it is made
/// resident and waited for here, as before ([`resident`], [`mapped`]).
/// Whichever thread makes the memory; it takes no lock of ours.
#[track_caller]
pub(super) fn enqueue_resident(device: &ID3D12Device, object: &impl Interface) -> windows::core::Result<()> {
    if !wait_resident() {
        return Ok(());
    }
    #[cfg(test)]
    called(2);
    let started = std::time::Instant::now();
    let asked = {
        let _phase = crate::freeze::enter("new memory: EnqueueMakeResident (a list's own buffer)");
        (|| -> windows::core::Result<u64> {
            let mine = paged_mine(device).ok_or_else(windows::core::Error::empty)?;
            let device3: ID3D12Device3 = device.cast()?;
            let pageable: ID3D12Pageable = object.cast()?;
            let _call = crate::freeze::call("EnqueueMakeResident", 0);
            // SAFETY: a live heap or resource of the device's; the fence is
            // ours and lives for the run.
            mine.paged.ask(|value| unsafe {
                device3.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_NONE, &[Some(pageable)], &mine.fence, value)
            })
        })()
    };
    let us = started.elapsed().as_micros() as u64;
    RESIDENCY[4].fetch_add(us, Ordering::Relaxed);
    RESIDENCY[5].fetch_max(us, Ordering::Relaxed);
    match asked {
        Ok(_) => {
            RESIDENCY[0].fetch_add(1, Ordering::Relaxed);
            crate::copyskip::note_resident();
            Ok(())
        }
        Err(e) => {
            if RESIDENCY[1].fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::warn!(error = %e, id = "E-GPU-HOST-PAGED-NEW-MEMORY-COULD-MADE", "new memory could not be made resident by the paging queue: made resident and waited for here (VICTORY_RESIDENT_ASYNC=1)");
            }
            resident(device, object).and_then(|()| mapped(device))
        }
    }
}

/// Before lists go on `queue`: the queue waits for every residency
/// [`enqueue_resident`] asked for so far and that is not done yet, once per
/// value and fence (`waited` is how far this queue was told to wait on each
/// fence; one array for each queue). A buffer is enqueued before a list
/// that names it is recorded, and lists reach the thread that sends them
/// through a lock or a channel, so the values read here cover the buffers
/// of every list sent after it. A fence already at its value needs no wait
/// on the queue and gets none. Two senders on one queue may both tell it
/// to wait; one that finds `waited` raised knows the wait is on the queue
/// ahead of it, since `waited` rises only after the call returned.
///
/// Not by the switch: an A/B (`VICTORY_AB`) may turn it off while lists
/// with buffers it enqueued are still to be sent. With the switch never on
/// no slot was handed out, and this returns at the first load. It takes no
/// lock, so victory-send may call it: it still signals every job's fence,
/// and never takes the queue-order, submission or line locks.
pub(crate) fn paged_before(queue: &ID3D12CommandQueue, waited: &[std::sync::atomic::AtomicU64; PAGED_SLOTS]) {
    let taken = PAGED_TAKEN.load(Ordering::Acquire).min(PAGED_SLOTS);
    for (slot, waited) in PAGED[..taken].iter().zip(waited) {
        let Some(slot) = slot.get() else {
            continue;
        };
        let asked = slot.paged.asked.load(Ordering::Acquire);
        let wait = waited.load(Ordering::Acquire) < asked;
        if !wait && slot.paged.seen.load(Ordering::Relaxed) >= asked {
            continue;
        }
        // SAFETY: our fence.
        let completed = unsafe { slot.fence.GetCompletedValue() };
        slot.paged.saw(completed);
        if !wait {
            continue;
        }
        if completed >= asked {
            RESIDENCY[6].fetch_add(1, Ordering::Relaxed);
            waited.fetch_max(asked, Ordering::Release);
            continue;
        }
        RESIDENCY[7].fetch_max(asked - completed, Ordering::Relaxed);
        if let Some(us) = slot.paged.age(completed + 1) {
            RESIDENCY[9].fetch_max(us, Ordering::Relaxed);
        }
        // SAFETY: our queue and our fence, on the same device.
        if let Err(e) = unsafe { queue.Wait(&slot.fence, asked) } {
            if RESIDENCY[3].fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::warn!(error = %e, id = "E-GPU-HOST-PAGED-QUEUE-COULD-TOLD-WAIT", "a queue could not be told to wait for new memory to be resident: waited for here (VICTORY_RESIDENT_ASYNC=1)");
            }
            let _phase = crate::freeze::enter("waiting for new memory to be resident (a queue could not be told to)");
            // SAFETY: our fence; with no event the call returns once the
            // fence has reached the value.
            let waited_here = unsafe {
                if slot.fence.GetCompletedValue() < asked { slot.fence.SetEventOnCompletion(asked, HANDLE::default()) } else { Ok(()) }
            };
            if let Err(e) = waited_here {
                fail(format_args!("new memory could not be waited for until it is resident ({e})"));
            }
        } else {
            RESIDENCY[2].fetch_add(1, Ordering::Relaxed);
            #[cfg(test)]
            called(3);
        }
        waited.fetch_max(asked, Ordering::Release);
    }
}

/// [`RESIDENCY`] for the frame-rate line, with [`resident_async`] on or in a
/// diagnostics build (so both phases of an A/B show it). Kept synchronous is
/// every [`resident`] call since the last line, whatever made it. The
/// pending waits, how far behind and how old they were tell whether the
/// card now stands where a thread stood before: many pending waits with an
/// oldest of hundreds of milliseconds would mean the freeze moved to the
/// queue, not that it went.
pub(super) fn resident_line(frames: f64) {
    static KEPT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let all = RESIDENT[0].load(Ordering::Relaxed);
    let kept = all.saturating_sub(KEPT.swap(all, Ordering::Relaxed)) as f64 / frames;
    let [enqueued, refused, waits, cpu, us, longest, done, behind, to_seen, oldest] =
        std::array::from_fn(|i| RESIDENCY[i].swap(0, Ordering::Relaxed));
    let [enqueued, refused, waits, cpu, done] = [enqueued, refused, waits, cpu, done].map(|n| n as f64 / frames);
    if (cfg!(feature = "diagnostics") || resident_async()) && enqueued + refused + waits + cpu + done + kept > 0.0 {
        tracing::info!(
            "new memory made resident per frame (VICTORY_RESIDENT_ASYNC=1): {enqueued:.2} enqueued ({:.2} ms in the calls, the longest {:.2} ms), \
             {kept:.2} kept synchronous, {refused:.2} enqueues refused, {waits:.2} queue waits for paging still pending \
             (at most {behind} values behind, the oldest {:.2} ms old), {done:.2} sends found it done, \
             the longest from an enqueue to a send seeing it done {:.2} ms, {cpu:.2} waited on the CPU",
            us as f64 / 1000.0 / frames,
            longest as f64 / 1000.0,
            oldest as f64 / 1000.0,
            to_seen as f64 / 1000.0
        );
    }
}

#[cfg(test)]
mod resident_tests {
    use super::*;

    fn calls() -> [u32; 4] {
        CALLS.with(|c| c.replace([0; 4]))
    }

    /// This thread's fence of [`PAGED`], if it has one.
    fn mine() -> Option<(usize, &'static PagedFence)> {
        let i = PAGED_MINE.with(std::cell::Cell::get);
        if i >= PAGED_NONE { None } else { Some((usize::from(i), PAGED[usize::from(i)].get()?)) }
    }

    #[test]
    fn a_refused_enqueue_uses_up_no_value() {
        let paged = Paged::new();
        let refused = paged.ask(|value| {
            assert_eq!(value, 1);
            Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
        });
        assert!(refused.is_err());
        assert_eq!(paged.asked.load(Ordering::Acquire), 0);
        assert_eq!(paged.ask(|value| {
            assert_eq!(value, 1);
            Ok(())
        }).ok(), Some(1));
        assert_eq!(paged.asked.load(Ordering::Acquire), 1);
        assert_eq!(paged.ask(|_| Ok(())).ok(), Some(2));
        // Both kept values were timed, the refused one never was.
        assert!(paged.age(1).is_some() && paged.age(2).is_some());
        assert!(paged.age(3).is_none());
    }

    #[test]
    fn off_the_queued_buffer_is_made_as_before() {
        if resident_async() {
            return;
        }
        let Some(host) = host() else {
            return;
        };
        calls();
        let queued = host.uav_buffer_queued(4096);
        let queued_calls = calls();
        let made = host.uav_buffer(4096);
        let made_calls = calls();
        assert!(queued.is_some() && made.is_some());
        assert_eq!(queued_calls, made_calls);
        assert_eq!(queued_calls[2], 0, "nothing enqueued with the switch off");
    }

    /// A buffer whose residency was enqueued, written by a list on a queue
    /// that waited for it first, holds what the list wrote. On the card the
    /// tests run on (`test_adapter`).
    #[test]
    fn an_enqueued_buffer_is_written_after_the_queue_waited() {
        let Some(host) = host() else {
            return;
        };
        calls();
        let buffer = host.uav_buffer_made(4096, true, false).expect("a buffer");
        let [made, waited_for, enqueued, _] = calls();
        if wait_resident() {
            assert_eq!(enqueued, 1);
            // (A refused enqueue would fall back to both.)
            assert_eq!([made, waited_for], [0, 0], "the runtime refused EnqueueMakeResident");
            assert!(mine().is_some_and(|(_, m)| m.paged.asked.load(Ordering::Acquire) >= 1));
        }
        let device = &host.device;
        // SAFETY: objects of our own, waited for before they go; the
        // read-back buffer is mapped only after the list finished.
        unsafe {
            let back = {
                let mut made: Option<ID3D12Resource> = None;
                device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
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
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut made,
                    )
                    .expect("a read-back buffer");
                made.expect("a read-back buffer")
            };
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .expect("a queue");
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).expect("a list");
            let list2: ID3D12GraphicsCommandList2 = list.cast().expect("WriteBufferImmediate");
            let at = buffer.GetGPUVirtualAddress();
            let words: Vec<D3D12_WRITEBUFFERIMMEDIATE_PARAMETER> =
                (0..4u32).map(|i| D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: at + u64::from(i) * 4, Value: 0x5157_0000 + i }).collect();
            list.ResourceBarrier(&[transition(&buffer, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list2.WriteBufferImmediate(words.len() as u32, words.as_ptr(), None);
            list.ResourceBarrier(&[transition(&buffer, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&back, 0, &buffer, 0, 16);
            list.Close().expect("the list closes");
            let waited: [std::sync::atomic::AtomicU64; PAGED_SLOTS] = [const { std::sync::atomic::AtomicU64::new(0) }; PAGED_SLOTS];
            paged_before(&queue, &waited);
            if wait_resident()
                && let Some((i, _)) = mine()
            {
                assert!(waited[i].load(Ordering::Acquire) >= 1, "the queue was told to wait, or found it done");
            }
            queue.ExecuteCommandLists(&[Some(list.cast().expect("a list"))]);
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
            queue.Signal(&fence, 1).expect("a signal");
            let event = CreateEventW(None, false, false, None).expect("an event");
            fence.SetEventOnCompletion(1, event).expect("an event on completion");
            assert_eq!(WaitForSingleObject(event, 10_000).0, 0, "the list ran within ten seconds");
            let _ = windows::Win32::Foundation::CloseHandle(event);
            let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
            back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 16 }), Some(&mut data)).expect("mapped");
            let read: [u32; 4] = std::ptr::read_unaligned(data.cast());
            back.Unmap(0, None);
            assert_eq!(read, [0x5157_0000, 0x5157_0001, 0x5157_0002, 0x5157_0003]);
        }
    }
}
