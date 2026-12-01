//! Views of `VICTORY_NATIVE_DRAW` that stay (`VICTORY_NATIVE_KEPT=0`: each list makes its own; live
//! with `VICTORY_AB`).
//!
//! A draw's tables name 92,000 views a frame, of which the title made 11,700 records of placed
//! buffers anew; what they say is mostly what some record said in the frames before (a range of
//! geometry, a window of a block that comes round again, a texture). A view is found here by the
//! two words of its record, in one table all list threads read without a lock; its descriptor is
//! made once, in a dynamic slot of the host's view heap that is its own for as long as it stays,
//! and a table's entry is that slot's index.
//!
//! What a descriptor is made from can change under it: the host copy of a buffer's bytes, the host
//! copy of a texture. Each thread asks that the first time a list uses the view after the list (or
//! the copies, [`super::ready_stamp`]) changed, with what the list needs done for the view anyway
//! (the buffer's refresh, the texture's state and upload): a buffer's copy is found again and
//! compared, a texture's copy by its serial number. Then the view is good for the list as it
//! stands ([`Ready`]).
//!
//! A view not used for [`AGE`] frames goes, and one that was made again: after [`LAG`] frames (no
//! thread looks at it then) and what was submitted by then has run; then its slot is free.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Mutex, OnceLock};

use super::*;
use crate::descriptor::host::HostHeap;
use crate::shadow::Shadow;

const SETS: usize = 1 << 15;
const WAYS: usize = 4;
const AGE: u64 = 24;
/// The same for a view of the title's frame memory, which goes round in a few frames.
const AGE_FRAME: u64 = 2;
const LAG: u64 = 4;

pub(crate) fn on() -> bool {
    crate::toggled!("VICTORY_NATIVE_KEPT")
}

/// What a kept descriptor was made from.
enum Made {
    /// The host copy of a buffer's bytes; of a buffer the title placed itself (nothing of the
    /// view but its bytes is brought up to date).
    Buffer(Arc<Shadow>, bool),
    Texture(TextureStamp),
}

/// The host copy's serial number, its first level and the first one shown.
type TextureStamp = (usize, u64, u32, u32);

pub(super) struct Kept {
    key: u64,
    age: u64,
    /// Title heap, host heap.
    heap: (usize, u64),
    pub(super) index: u32,
    pub(super) view: View,
    pub(super) texture: bool,
    made: Made,
    /// [`crate::descriptor::views_gone`] when its record was last asked.
    gone: AtomicU64,
}

impl Drop for Kept {
    fn drop(&mut self) {
        give_slot(self.heap, self.index);
    }
}

/// Slots of kept views not in use, by heap: taken of the heap's dynamic ones a block at a time and
/// never given back, so that views that stay for seconds do not lie strewn among the runs the draws'
/// tables are made in.
static SLOTS: Mutex<Vec<((usize, u64), Vec<u32>)>> = Mutex::new(Vec::new());
const BLOCK: u32 = 256;

fn take_slot(heap: (usize, u64), host: &HostHeap) -> Option<u32> {
    let mut all = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    let at = all.iter().position(|(h, _)| *h == heap).unwrap_or_else(|| {
        all.push((heap, Vec::new()));
        all.len() - 1
    });
    let free = &mut all[at].1;
    if free.is_empty() {
        let (first, n) = [BLOCK, 32, 1].into_iter().find_map(|n| Some((host.dynamic(n)?, n)))?;
        free.extend((first..first + n).rev());
    }
    free.pop()
}

fn give_slot(heap: (usize, u64), index: u32) {
    crate::descriptor::let_go_dynamic(heap.0, heap.1, index);
    let mut all = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, free)) = all.iter_mut().find(|(h, _)| *h == heap) {
        free.push(index);
    }
}

struct Cell {
    key: AtomicU64,
    kept: AtomicPtr<Kept>,
    /// The frame it was used in last, plus how long it stays.
    until: AtomicU64,
}

fn cells() -> &'static [Cell] {
    static CELLS: OnceLock<Vec<Cell>> = OnceLock::new();
    CELLS.get_or_init(|| (0..SETS * WAYS).map(|_| Cell { key: AtomicU64::new(0), kept: AtomicPtr::new(std::ptr::null_mut()), until: AtomicU64::new(0) }).collect())
}

/// Held to change a set.
static CHANGE: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];
/// Views that went, and when.
static GONE: Mutex<VecDeque<(u64, Box<Kept>)>> = Mutex::new(VecDeque::new());
/// Made, made again for what they were made from, and not kept for want of a place.
pub(crate) static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn set_of(key: u64) -> usize {
    (key ^ key >> 32).wrapping_mul(0x9e37_79b9_7f4a_7c15) as usize >> 49 & (SETS - 1)
}

fn key_of(words: [u32; 3]) -> u64 {
    u64::from(words[1]) | u64::from(words[2]) << 32
}

/// What the last list this thread worked on found brought up to date.
#[derive(Default)]
pub(super) struct Ready {
    stamp: ReadyStamp,
    tested: usize,
    now: u32,
    /// By cell: when (`now`), [`SHOWN`] and [`DEPTH`]; the recording and the title's slot told.
    cells: Vec<(u32, u32, u32, u32)>,
}

/// The view was brought up to date for a shader that reads it.
const SHOWN: u32 = 1;
/// Doing so read the depth target the draw tests.
const DEPTH: u32 = 2;
/// Its descriptor is good, whoever reads it.
const GOOD: u32 = 4;
/// Where the index begins beside them.
const INDEX: u32 = 3;

thread_local! {
    static READY: std::cell::RefCell<Ready> = std::cell::RefCell::new(Ready::default());
}

impl Ready {
    fn turn(&mut self, list: &HostList, tested: usize) {
        if self.cells.is_empty() {
            self.cells.resize(SETS * WAYS, (0, 0, 0, 0));
        }
        let stamp = ready_stamp(list);
        if self.stamp != stamp || self.tested != tested || self.now == 0 {
            self.stamp = stamp;
            self.tested = tested;
            self.now = self.now.wrapping_add(1).max(1);
        }
    }
}

fn texture_stamp(view: &View) -> Option<TextureStamp> {
    let placed = crate::descriptor::host::placed_texture(view);
    let View::Shader(resource, _) = placed.as_ref().unwrap_or(view) else {
        return None;
    };
    let copy = crate::resource::made_copy(*resource as This)?;
    let shown = if crate::tiles::wanted() { copy.tiled.as_ref().and_then(|t| t.first_shown()).map_or(u32::MAX, |l| l + 1) } else { 0 };
    Some((*resource, copy.serial, copy.base, shown))
}

/// What the descriptor of `view` is made from now.
fn source(view: &View) -> Option<Made> {
    let buffer = match view {
        View::Shader(r, Some(_)) => crate::resource::buffer_bytes(*r as This).is_some().then_some(false),
        View::Placed(false, resource, _) if resource[0] == 1 => Some(true),
        View::Placed(false, ..) => None,
        _ => return None,
    };
    match buffer {
        Some(placed) => Some(Made::Buffer(crate::descriptor::host::buffer_copy(view)?.0, placed)),
        None => texture_stamp(view).map(Made::Texture),
    }
}

fn same(a: &Made, b: &Made) -> bool {
    match (a, b) {
        (Made::Buffer(a, _), Made::Buffer(b, _)) => Arc::ptr_eq(a, b),
        (Made::Texture(a), Made::Texture(b)) => a == b,
        _ => false,
    }
}

/// The kept view of the record `words`, made if there is none; `old`: not that one, which is no
/// longer good. `None`: not a view that is kept.
fn get(words: [u32; 3], heap: (usize, u64), host: &HostHeap, old: *const Kept) -> Option<(usize, &'static Kept)> {
    let key = key_of(words);
    let set = set_of(key) * WAYS;
    let cells = cells();
    let find = || {
        (set..set + WAYS).find_map(|at| {
            if cells[at].key.load(Acquire) != key {
                return None;
            }
            let p = cells[at].kept.load(Acquire);
            // SAFETY: what a cell names goes `LAG` frames after the cell was emptied; nobody holds
            // it over more than the making of a table's entry.
            let kept = (!p.is_null()).then(|| unsafe { &*p })?;
            (kept.key == key && kept.heap == heap && !std::ptr::eq(p, old)).then_some((at, kept))
        })
    };
    let frame = crate::frame::current();
    if let Some((at, kept)) = find() {
        let until = frame + kept.age;
        if cells[at].until.load(Relaxed) < until {
            cells[at].until.store(until, Relaxed);
        }
        return Some((at, kept));
    }
    // (Told apart before any work: constants are copied, unordered views are the list's own.)
    let view = crate::descriptor::view_at(words[1], words[2])?;
    if !matches!(view, View::Shader(_, Some(_)) | View::Placed(false, ..)) {
        return None;
    }
    let _held = CHANGE[set / WAYS % CHANGE.len()].lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, kept)) = find() {
        return Some((at, kept));
    }
    // Its own place, an empty one, or that of a view not used for long.
    let at = (set..set + WAYS)
        .find(|&at| cells[at].key.load(Relaxed) == key)
        .or_else(|| (set..set + WAYS).find(|&at| cells[at].kept.load(Relaxed).is_null()))
        .or_else(|| {
            let at = (set..set + WAYS).min_by_key(|&at| cells[at].until.load(Relaxed))?;
            (cells[at].until.load(Relaxed) < frame).then_some(at)
        });
    let Some(at) = at else {
        COUNTS[2].fetch_add(1, Relaxed);
        return None;
    };
    let index = take_slot(heap, host)?;
    let gone = crate::descriptor::views_gone();
    let mut made = source(&view);
    // Made until what it was made from is the same before and after.
    let mut good = false;
    for _ in 0..4 {
        host.make_at(index, &view);
        let after = source(&view);
        good = matches!((&made, &after), (Some(a), Some(b)) if same(a, b));
        made = after;
        if good {
            break;
        }
    }
    let Some(made) = made.filter(|_| good) else {
        give_slot(heap, index);
        return None;
    };
    let age = match &view {
        View::Placed(false, resource, desc) if resource[0] == 1 && native::frame_window(u64::from(desc[10]) | u64::from(desc[11]) << 32) => AGE_FRAME,
        _ => AGE,
    };
    let kept = Box::into_raw(Box::new(Kept {
        key,
        age,
        heap,
        index,
        texture: crate::descriptor::host::is_texture_view(&view),
        view,
        made,
        gone: AtomicU64::new(gone),
    }));
    let was = cells[at].kept.swap(std::ptr::null_mut(), Release);
    cells[at].key.store(key, Release);
    cells[at].until.store(frame + age, Relaxed);
    cells[at].kept.store(kept, Release);
    if !was.is_null() {
        // SAFETY: the cell's own, made by `Box::into_raw` and taken out of it once.
        went(frame, unsafe { Box::from_raw(was) });
    }
    COUNTS[usize::from(!old.is_null())].fetch_add(1, Relaxed);
    // SAFETY: as in `find`.
    Some((at, unsafe { &*kept }))
}

fn went(frame: u64, kept: Box<Kept>) {
    GONE.lock().unwrap_or_else(|e| e.into_inner()).push_back((frame, kept));
}

/// Once a frame, on whichever thread comes first: views not used for long go (a part of the table
/// a frame), and those that went a while ago are let go of.
pub(super) fn turn() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    static FROM: AtomicU64 = AtomicU64::new(0);
    const PART: usize = SETS * WAYS / 8;
    let frame = crate::frame::current();
    let last = LAST.load(Relaxed);
    if frame == last || LAST.compare_exchange(last, frame, Relaxed, Relaxed).is_err() {
        return;
    }
    native::ring_turned(0, Default::default());
    let cells = cells();
    let from = FROM.fetch_add(PART as u64, Relaxed) as usize % cells.len();
    for at in from..(from + PART).min(cells.len()) {
        if cells[at].until.load(Relaxed) >= frame || cells[at].kept.load(Relaxed).is_null() {
            continue;
        }
        let _held = CHANGE[at / WAYS % CHANGE.len()].lock().unwrap_or_else(|e| e.into_inner());
        if cells[at].until.load(Relaxed) >= frame {
            continue;
        }
        cells[at].key.store(0, Release);
        let was = cells[at].kept.swap(std::ptr::null_mut(), Release);
        if !was.is_null() {
            // SAFETY: as in `get`.
            went(frame, unsafe { Box::from_raw(was) });
        }
    }
    let mut old = Vec::new();
    {
        let mut gone = GONE.lock().unwrap_or_else(|e| e.into_inner());
        while gone.front().is_some_and(|(at, _)| at + LAG <= frame) {
            old.extend(gone.pop_front().map(|(_, kept)| kept));
        }
    }
    if !old.is_empty() {
        crate::host::retire(old);
    }
}

/// The heap index of the record `words`, its view brought up to date in `list` for a shader that
/// reads it if `shown`; whether the title's slot `title` is to be told of it (`recording`: once
/// for each). `None`: not a kept view.
pub(super) fn entry(
    list: &HostList,
    words: [u32; 3],
    heap: (usize, u64),
    host: &HostHeap,
    shown: bool,
    recording: u32,
    title: Option<u32>,
) -> Option<(u32, &'static Kept, bool)> {
    READY.with(|ready| {
        let mut ready = ready.borrow_mut();
        let mut old = std::ptr::null();
        for _ in 0..3 {
            let (at, kept) = get(words, heap, host, old)?;
            let tested = TESTED_DEPTH.get();
            ready.turn(list, tested.0);
            let now = ready.now;
            let cell = &mut ready.cells[at];
            if cell.0 != now {
                (cell.0, cell.1) = (now, 0);
            }
            // (A cell taken by another view since: its answers were the other's.)
            if cell.1 >> INDEX != kept.index {
                cell.1 = kept.index << INDEX;
            }
            let has = cell.1;
            if has & SHOWN != 0 || !shown && has & GOOD != 0 {
                if has & DEPTH != 0 {
                    TESTED_DEPTH.set((tested.0, true));
                }
            } else {
                match up_to_date(list, kept, words, shown) {
                    None => {
                        old = std::ptr::from_ref(kept);
                        continue;
                    }
                    Some((settled, depth)) => {
                        // (What this changed itself it need not do again.)
                        ready.turn(list, tested.0);
                        let now = ready.now;
                        let cell = &mut ready.cells[at];
                        if settled {
                            let what = if shown { SHOWN } else { 0 } | if depth { DEPTH } else { 0 } | GOOD;
                            (cell.0, cell.1) = (now, kept.index << INDEX | what);
                        }
                    }
                }
            }
            let mut tell = false;
            if let Some(title) = title
                && kept.texture
            {
                let cell = &mut ready.cells[at];
                let told = title << 1 | u32::from(shown);
                tell = (cell.2, cell.3) != (recording, told);
                (cell.2, cell.3) = (recording, told);
            }
            return Some((kept.index, kept, tell));
        }
        None
    })
}

/// Brings what `kept` shows up to date in `list` (`shown`: a shader reads it) and says whether the
/// list need not do it again and whether the depth target the draw tests is read; `None`: the
/// descriptor is no longer what would be made now.
fn up_to_date(list: &HostList, kept: &Kept, words: [u32; 3], shown: bool) -> Option<(bool, bool)> {
    let gone = crate::descriptor::views_gone();
    if kept.gone.load(Relaxed) != gone {
        crate::descriptor::view_at(words[1], words[2])?;
        kept.gone.store(gone, Relaxed);
    }
    match &kept.made {
        Made::Buffer(copy, true) => {
            let (now, address, len) = crate::descriptor::host::buffer_copy(&kept.view)?;
            if !Arc::ptr_eq(&now, copy) {
                return None;
            }
            if shown {
                now.refresh(list, address, len);
            }
            Some((true, false))
        }
        Made::Buffer(copy, false) => {
            if shown {
                readable(list, ResourceType::Srv, &kept.view);
            }
            let (now, ..) = crate::descriptor::host::buffer_copy(&kept.view)?;
            Arc::ptr_eq(&now, copy).then_some((true, false))
        }
        Made::Texture(stamp) => {
            let mut answer = (true, false);
            if shown {
                let tested = TESTED_DEPTH.get();
                let _ = crate::residency::take_staging_deferred();
                TESTED_DEPTH.set((tested.0, false));
                readable(list, ResourceType::Srv, &kept.view);
                let depth = TESTED_DEPTH.get().1;
                TESTED_DEPTH.set((tested.0, tested.1 || depth));
                answer = (!crate::residency::take_staging_deferred(), depth);
            }
            (texture_stamp(&kept.view)? == *stamp).then_some(answer)
        }
    }
}
