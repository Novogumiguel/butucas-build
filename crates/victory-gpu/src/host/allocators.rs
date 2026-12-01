//! Command allocators shared by host lists.
//!
//! Every host list and prelude had an allocator of its own, from when it was
//! made: some 1,000 of them, idle ones and the open, empty ones the title's
//! next recordings take included. The driver keeps 0.7 MB for each at the
//! least, and an allocator keeps what its largest recording took, so with
//! lists taken from a stack every one of them grew to the size of a large
//! list (run ntm2: 5.4 GB of private bytes grown while lists were made,
//! 3.3 GB of it in memory). Now a list has an allocator only from its first
//! command to the end of its run on the card, and up to [`per`] recordings
//! lie one after another in the same one, as D3D12 allows: one of them open
//! at a time, the allocator reset when the card is done with all of them.
//! A probe (1,000 lists of 20 dispatches, RTX 4070 SUPER): 1,082 MB private
//! with an allocator each, 402 with 40 lists in one, and recording them
//! took 4.7 ms in place of 12.6, as their memory is not cold.
//!
//! No bytes of the title's pass through here.
//!
//! `VICTORY_LISTS_PER_ALLOCATOR` (16, read once): 1 is an allocator for each
//! recording.

use std::collections::VecDeque;
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Result;

/// An allocator, and how many recordings were put into it since its reset.
/// The pool holds one reference, each recording that lies in it another,
/// until the card is done with it ([`Pooled::recycle`]).
struct Shared {
    allocator: ID3D12CommandAllocator,
    recordings: AtomicU64,
}

/// Allocators no list is recording into: with room for more recordings, and
/// full, oldest first.
struct Pool {
    open: Vec<Arc<Shared>>,
    full: VecDeque<Arc<Shared>>,
}

static DIRECT: Mutex<Pool> = Mutex::new(Pool { open: Vec::new(), full: VecDeque::new() });
static COMPUTE: Mutex<Pool> = Mutex::new(Pool { open: Vec::new(), full: VecDeque::new() });

/// Allocators made, for the diagnostics' memory line.
static MADE: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "diagnostics")]
pub(crate) fn made() -> u64 {
    MADE.load(Relaxed)
}

fn pool_of(kind: D3D12_COMMAND_LIST_TYPE) -> &'static Mutex<Pool> {
    if kind == D3D12_COMMAND_LIST_TYPE_COMPUTE { &COMPUTE } else { &DIRECT }
}

fn per() -> u64 {
    static PER: OnceLock<u64> = OnceLock::new();
    *PER.get_or_init(|| {
        std::env::var("VICTORY_LISTS_PER_ALLOCATOR").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(16).max(1)
    })
}

/// An allocator nothing is being recorded into, for one list to record into.
fn take(device: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE) -> Result<Arc<Shared>> {
    let found = {
        let mut pool = super::lock(pool_of(kind));
        // The one last recorded into, its memory is warm. Else one of the
        // full ones whose recordings have all run (they run in the order
        // they were filled, but for lists the title keeps).
        match pool.open.pop() {
            Some(shared) => Some(shared),
            None => {
                let at = pool.full.iter().position(|s| Arc::strong_count(s) == 1);
                at.and_then(|at| pool.full.remove(at))
            }
        }
    };
    if let Some(mut shared) = found {
        // Nothing else holds a place in it (`get_mut` sees what the last
        // holder did before it let go): what was recorded into it has run.
        if let Some(own) = Arc::get_mut(&mut shared)
            && *own.recordings.get_mut() > 0
        {
            // SAFETY: no list that has commands in it is open or on the card.
            unsafe { own.allocator.Reset()? };
            *own.recordings.get_mut() = 0;
        }
        return Ok(shared);
    }
    // SAFETY: plain object creation.
    let allocator = unsafe { device.CreateCommandAllocator(kind)? };
    MADE.fetch_add(1, Relaxed);
    Ok(Arc::new(Shared { allocator, recordings: AtomicU64::new(0) }))
}

/// The list that recorded into it is closed: the next may.
fn give_back(kind: D3D12_COMMAND_LIST_TYPE, shared: Arc<Shared>) {
    let recordings = shared.recordings.fetch_add(1, Relaxed) + 1;
    let mut pool = super::lock(pool_of(kind));
    if recordings >= per() {
        pool.full.push_back(shared);
    } else {
        pool.open.push(shared);
    }
}

/// A D3D12 list that takes an allocator at its first command. Recorded by
/// one thread at a time (which one may change).
pub(crate) struct Pooled {
    list: ID3D12GraphicsCommandList,
    kind: D3D12_COMMAND_LIST_TYPE,
    /// Whether the list was begun since its last [`Pooled::recycle`], read on
    /// every use.
    begun: AtomicBool,
    /// The allocator of the recording, and whether the list is open (and the
    /// allocator with it out of the pool).
    held: Mutex<(Option<Arc<Shared>>, bool)>,
}

// SAFETY: free-threaded D3D12 objects; what changes is behind the mutex.
unsafe impl Send for Pooled {}
// SAFETY: as above.
unsafe impl Sync for Pooled {}

impl Pooled {
    pub(crate) fn new(device: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE) -> Result<Self> {
        let shared = take(device, kind)?;
        // SAFETY: plain object creation, with an allocator no list records into.
        let made = unsafe {
            device
                .CreateCommandList(0, kind, &shared.allocator, None)
                .and_then(|list: ID3D12GraphicsCommandList| list.Close().map(|()| list))
        };
        // (Counted as a recording: the list lay open in it.)
        give_back(kind, shared);
        Ok(Self {
            list: made?,
            kind,
            begun: AtomicBool::new(false),
            held: Mutex::new((None, false)),
        })
    }

    /// The D3D12 list: open only after [`Pooled::begin`].
    pub(crate) fn list(&self) -> &ID3D12GraphicsCommandList {
        &self.list
    }

    /// The list, open if it was not begun since its last recycling.
    pub(crate) fn begin(&self) -> &ID3D12GraphicsCommandList {
        if !self.begun.load(Acquire) {
            self.begin_now();
        }
        &self.list
    }

    #[cold]
    fn begin_now(&self) {
        let mut held = super::lock(&self.held);
        if self.begun.load(Relaxed) {
            return;
        }
        // SAFETY: a live list of ours; the device it was made by.
        let begun = unsafe {
            let mut device: Option<ID3D12Device> = None;
            self.list.GetDevice(&mut device).and_then(|()| {
                let device = device.expect("a list's device");
                let shared = take(&device, self.kind)?;
                // A closed list whose last run is over (`recycle`), and an
                // allocator no list records into.
                self.list.Reset(&shared.allocator, None)?;
                Ok(shared)
            })
        };
        match begun {
            Ok(shared) => *held = (Some(shared), true),
            Err(e) => super::fail(format_args!("a host command list did not reset ({e})")),
        }
        self.begun.store(true, Release);
    }

    /// Closes the list; its allocator goes on to the next.
    pub(crate) fn close(&self) -> Result<()> {
        self.begin();
        let mut held = super::lock(&self.held);
        // SAFETY: an open list of ours.
        let closed = unsafe { self.list.Close() };
        if std::mem::take(&mut held.1)
            && let Some(shared) = held.0.clone()
        {
            give_back(self.kind, shared);
        }
        closed
    }

    /// Only when the card is done with the list: its place in the allocator
    /// is let go, and the next use begins it anew. One still open (never
    /// submitted) is closed first.
    pub(crate) fn recycle(&self) {
        if !self.begun.load(Acquire) {
            return;
        }
        let mut held = super::lock(&self.held);
        if std::mem::take(&mut held.1) {
            // SAFETY: an open list of ours; what went into it goes with it.
            let _ = unsafe { self.list.Close() };
            if let Some(shared) = held.0.clone() {
                give_back(self.kind, shared);
            }
        }
        held.0 = None;
        self.begun.store(false, Release);
    }
}

impl Drop for Pooled {
    /// As [`Pooled::recycle`]: an allocator out of the pool with an open list
    /// goes back.
    fn drop(&mut self) {
        self.recycle();
    }
}
