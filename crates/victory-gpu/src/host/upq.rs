//! What changed on the CPU's side of copies in the card's memory goes up on
//! a copy queue of its own (`VICTORY_UP_QUEUE=0` disables it; A/B-able
//! with `VICTORY_AB=<s>,VICTORY_UP_QUEUE`).
//!
//! Without it the drawing queue copies the changed ranges from the PC's
//! memory to the card's side before a submission's lists: in a replay of
//! capture replay5, 269 copies and 76.6 MB, about 5 ms in which the drawing
//! queue does nothing else (PCIe-bound). With it the copy queue brings the
//! same bytes into a buffer of ours in the card's memory as soon as the
//! submission is prepared, while the drawing queue still runs earlier
//! submissions; the drawing queue waits for that copy (a fence) and then
//! copies from our buffer to the card's side, in the card's memory (about
//! 0.2 ms for those 76 MB), at the same place in its order as before. So
//! every list of the submission and of later ones finds the new bytes, and
//! no earlier one does: the card's side is still written only by the
//! drawing queue.
//!
//! With the sends of `send` (`VICTORY_SEND_OWN`, on by default) the bytes are
//! in the submission's own memory in the PC's: that comes up whole, in one
//! copy, and the sends (copies and pairs of offset and word) read it from our
//! buffer instead.
//!
//! The copy queue reads the CPU's side when the drawing queue would have,
//! or earlier, and never before the bytes were put there (it is sent after
//! that). Our buffer and lists belong to the submission's plan
//! (`CardPlan::up`) and come back with it when its submission has run
//! (`Host::card_done`), so they are not written again while in use.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;

/// Whether it is on now (off with `VICTORY_UP_QUEUE=0`, or in the off phase of `VICTORY_AB`).
///
/// Off while the frame recorder is on: the copy queue's lists are not in a
/// capture, so a replay would find our buffer as it was at the frame's start
/// and the passes that read it (the pairs of `send`) would write where
/// stale pairs say, and lose the card (capture of 2/12). Without the queue
/// those copies are commands of the drawing queue, which the recorder keeps.
pub(super) fn on() -> bool {
    #[cfg(all(windows, feature = "diagnostics"))]
    if crate::replay::record::on() {
        static TOLD: std::sync::Once = std::sync::Once::new();
        TOLD.call_once(|| {
            tracing::info!("frame recorder: the up queue is off while recording; what goes up is copied on the drawing queue, so the capture holds those copies");
        });
        return false;
    }
    crate::toggled!("VICTORY_UP_QUEUE")
}

/// The most bytes one submission sends this way; more go as before.
const MOST: u64 = 128 << 20;

/// The combined size of the queue's buffers, idle and in flight.
const BUDGET: u64 = 256 << 20;

/// Our buffers are made in sizes of powers of two from this on.
const LEAST: u64 = 4 << 20;

/// One submission's: a copy list and our buffer in the card's memory.
pub(super) struct Slot {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    bounce: Option<(ID3D12Resource, u64)>,
    fence: ID3D12Fence,
    sent: u64,
}

// SAFETY: free-threaded D3D12 objects, used by one submission at a time.
unsafe impl Send for Slot {}

impl Slot {
    /// Our buffer, which holds what went up.
    pub(super) fn bounce(&self) -> Option<&ID3D12Resource> {
        self.bounce.as_ref().map(|b| &b.0)
    }

    fn capacity(&self) -> u64 {
        self.bounce.as_ref().map_or(0, |b| b.1)
    }

    /// Enqueue the wait after the send thread has handed off older draws.
    pub(super) fn before_consumer(&self, drawing: &ID3D12CommandQueue) {
        wait_before(drawing, &self.fence, self.sent);
    }

    /// What [`wait_before`] waits for, for a list another thread sends.
    pub(super) fn consumer(&self) -> (ID3D12Fence, u64) {
        (self.fence.clone(), self.sent)
    }
}

/// The drawing queue waits for a slot's copies.
pub(super) fn wait_before(drawing: &ID3D12CommandQueue, fence: &ID3D12Fence, sent: u64) {
    // SAFETY: the copy queue will signal this slot's fence value.
    if let Err(e) = unsafe { drawing.Wait(fence, sent) } {
        tracing::warn!(error = %e, id = "E-GPU-HOST-UPQ-DRAWING-QUEUE-COULD-WAIT", "the drawing queue could not wait for the up queue: waited on the CPU");
        // SAFETY: a null event waits until the value is reached.
        if let Err(e) = unsafe { fence.SetEventOnCompletion(sent, windows::Win32::Foundation::HANDLE::default()) } {
            super::fail(format_args!("could not wait for the upload copy queue: {e}"));
        }
    }
}

struct Queue {
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    sent: u64,
    allocated: u64,
    free: Vec<Slot>,
}

// SAFETY: as `Slot`.
unsafe impl Send for Queue {}

/// `None` inside: none could be made (then nothing goes this way).
static QUEUE: Mutex<Option<Option<Queue>>> = Mutex::new(None);

/// Since the last frame-rate line: submissions, bytes, copies sent on the
/// copy queue; submissions that fell back to the drawing queue.
struct UpqStats {
    submissions: AtomicU64,
    bytes: AtomicU64,
    copies: AtomicU64,
    fallback: AtomicU64,
}

static STATS: UpqStats = UpqStats {
    submissions: AtomicU64::new(0),
    bytes: AtomicU64::new(0),
    copies: AtomicU64::new(0),
    fallback: AtomicU64::new(0),
};

fn make_queue(device: &ID3D12Device) -> Option<Queue> {
    // SAFETY: plain object creation.
    let made = unsafe {
        (|| -> windows::core::Result<Queue> {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_COPY,
                Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
                ..Default::default()
            })?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            Ok(Queue { queue, fence, sent: 0, allocated: 0, free: Vec::new() })
        })()
    };
    match made {
        Ok(q) => {
            super::name(&q.queue, || "copies in the card's memory: up queue".into());
            Some(q)
        }
        Err(e) => {
            tracing::warn!(error = %e, id = "E-GPU-HOST-UPQ-COPY-QUEUE-WHAT-GOES", "no copy queue for what goes up to copies in the card's memory: it goes on the drawing queue");
            None
        }
    }
}

fn make_slot(device: &ID3D12Device, fence: &ID3D12Fence) -> Option<Slot> {
    // SAFETY: plain object creation.
    unsafe {
        (|| -> windows::core::Result<Slot> {
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)?;
            list.Close()?;
            Ok(Slot { allocator, list, bounce: None, fence: fence.clone(), sent: 0 })
        })()
        .ok()
    }
}

impl Queue {
    fn take_slot(&mut self, host: &super::Host, total: u64) -> Option<Slot> {
        if let Some((index, _)) = self.free.iter().enumerate()
            .filter(|(_, slot)| slot.capacity() >= total)
            .min_by_key(|(_, slot)| slot.capacity())
        {
            return Some(self.free.swap_remove(index));
        }

        if !crate::resource::room_lately() {
            return None;
        }
        let size = total.next_power_of_two().max(LEAST);
        while self.allocated + size > BUDGET {
            self.allocated -= self.free.pop()?.capacity();
        }
        let mut slot = make_slot(&host.device, &self.fence)?;
        let buffer = host.uav_buffer(size)?;
        super::name(&buffer, || format!("copies in the card's memory: what goes up, {} MB", size >> 20));
        slot.bounce = Some((buffer, size));
        self.allocated += size;
        Some(slot)
    }
}

/// One range: the card side, its offset, the CPU side, the bytes.
pub(super) type Range<'a> = (&'a ID3D12Resource, u64, &'a ID3D12Resource, u64);

/// Sends `ranges` (card side, offset, CPU side, bytes; the same offset on
/// both sides) up on the copy queue into our buffer, then `record` gets, for
/// each range, our buffer and its offset in it. The caller must enqueue
/// the slot's wait before executing the consumer on the drawing queue.
/// `None`: nothing was sent (too many bytes, or nothing could be made); the
/// caller copies as before.
///
/// # Safety
/// Live buffers, the ranges lie in them; the CPU's sides hold the bytes to
/// send and remain live until the consumer finishes.
pub(super) unsafe fn send(
    host: &super::Host,
    ranges: &[Range<'_>],
    mut record: impl FnMut(usize, &ID3D12Resource, u64),
) -> Option<Slot> {
    let total: u64 = ranges.iter().map(|r| r.3.next_multiple_of(256)).sum();
    if total == 0 || total > MOST {
        STATS.fallback.fetch_add(1, Relaxed);
        return None;
    }
    let mut guard = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(q) = guard.get_or_insert_with(|| make_queue(&host.device)).as_mut() else {
        STATS.fallback.fetch_add(1, Relaxed);
        return None;
    };
    let Some(mut slot) = q.take_slot(host, total) else {
        STATS.fallback.fetch_add(1, Relaxed);
        return None;
    };
    let bounce = slot.bounce().expect("an upload slot has a buffer");
    // SAFETY: the slot's last submission has run (it came back with its
    // plan); the caller's for the buffers.
    let recorded = unsafe {
        (|| -> windows::core::Result<ID3D12CommandList> {
            slot.allocator.Reset()?;
            slot.list.Reset(&slot.allocator, None)?;
            let mut at = 0u64;
            for &(_, offset, cpu, bytes) in ranges {
                slot.list.CopyBufferRegion(bounce, at, cpu, offset, bytes);
                at += bytes.next_multiple_of(256);
            }
            slot.list.Close()?;
            windows::core::Interface::cast(&slot.list)
        })()
    };
    let list = match recorded {
        Ok(list) => list,
        Err(e) => {
            tracing::warn!(error = %e, id = "E-GPU-HOST-UPQ-WHAT-GOES-UP-COPIES", "what goes up to copies in the card's memory could not go on the copy queue: as before");
            q.allocated -= slot.capacity();
            STATS.fallback.fetch_add(1, Relaxed);
            return None;
        }
    };
    q.sent += 1;
    // SAFETY: the list is closed and the plan holds its allocator and buffer
    // until the drawing queue's fence completes.
    unsafe {
        q.queue.ExecuteCommandLists(&[Some(list)]);
        if let Err(e) = q.queue.Signal(&slot.fence, q.sent) {
            super::fail(format_args!("upload copy queue could not signal its fence: {e}"));
        }
    }
    let mut at = 0u64;
    for (i, r) in ranges.iter().enumerate() {
        record(i, bounce, at);
        at += r.3.next_multiple_of(256);
    }
    slot.sent = q.sent;
    STATS.submissions.fetch_add(1, Relaxed);
    STATS.bytes.fetch_add(ranges.iter().map(|r| r.3).sum::<u64>(), Relaxed);
    STATS.copies.fetch_add(ranges.len() as u64, Relaxed);
    Some(slot)
}

/// A plan's slot, back once its submission has run.
pub(super) fn give_back(slot: Slot) {
    let mut guard = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(Some(q)) = guard.as_mut() {
        q.free.push(slot);
    }
}

/// For the frame-rate line.
pub(super) fn line(frames: f64) {
    let take = |a: &AtomicU64| a.swap(0, Relaxed) as f64 / frames;
    let subs = take(&STATS.submissions);
    let bytes = take(&STATS.bytes);
    let copies = take(&STATS.copies);
    let before = take(&STATS.fallback);
    if subs + before > 0.0 {
        tracing::info!(
            "copies in the card's memory brought up on a copy queue per frame (VICTORY_UP_QUEUE): {subs:.1} submissions, \
             {copies:.0} ranges, {:.1} MB; {before:.1} submissions sent up on the drawing queue (too big, or nothing to send with)",
            bytes / 1048576.0
        );
    }
}

/// Whether the bytes of a title buffer reach its host copy only through
/// copies the card's front end reads after a fence (the up queue), and no copy
/// of ours is recorded into a list at its place (`place`): then what a copy
/// no shader can write holds was written by the title's CPU
/// (`VICTORY_CLAMP_GONE`, `indirect::straight`).
pub(crate) fn copies_arrive_fenced() -> bool {
    on() && !super::place::on()
}
