//! Work of a group's steps that the submitting thread (the lane) hands to two
//! kept threads without taking part (`VICTORY_FILLS_BESIDE`,
//! `VICTORY_WRITES_BESIDE`; both off by default, live with
//! `VICTORY_AB=<s>,VICTORY_FILLS_BESIDE`).
//!
//! The fork-joins of `shadow::wide_each_solo` make the lane work and then
//! stand at the join for the slowest piece. Here the lane hands a batch over
//! and goes on; it waits only where a step needs what the batch writes or
//! writes what the batch reads, and once at the end of the group.
//!
//! Where the bytes are: a fill reads title memory and writes the upload
//! memory of a list (read by the card after the group is sent); a refresh
//! reads title memory and writes the CPU side of a copy. No hop is added or
//! moved: the same `copy_mapped` and `Shadow::update` calls run, on another
//! thread and earlier in time.
//!
//! Threads: [`hand`] runs on the lane; the jobs run on `victory-beside-*`;
//! [`Flight::wait`] runs on the lane (the thread that made the flight).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::shadow::Shadow;

use super::{ByCopy, HostList, PREPARING, Step};

/// Fills of a group go to the threads when this many are noted. A hand-over
/// is a wake (5-10 us of the lane's time); a fill is some 50 ns, so a batch of
/// this size is some 13 us of work: not smaller.
pub(super) const HAND_AT: usize = 256;

/// Whether the group's fills run beside the lane (`VICTORY_FILLS_BESIDE=1`).
///
/// A fill is done (a) after every write to title memory that comes before it
/// in the group (`Copy`, `Placed`, `Run` steps), (b) before the group's lists
/// are sent. A batch handed over is waited for in front of a step that writes
/// what a fill of it reads, or touches what it writes (`Bloom` of 64 KiB
/// blocks, so a false hit only waits earlier than it had to), in front of
/// every `Run` and `Host` step (they may read the upload memory), and at the
/// end of the group. Safe to flip between two lists: a batch in the air is
/// waited for by `Batch::fill` and at the end whatever the switch says.
pub(super) fn fills_on() -> bool {
    crate::toggled_off!("VICTORY_FILLS_BESIDE")
}

/// Whether the refreshes a copy's later writes would make one at a time are
/// made at the start of the group by the threads (`VICTORY_WRITES_BESIDE=1`).
///
/// `front_spans` ends a copy's span at its first shader write of a part, so a
/// refresh after it stays pending until the next `Step::GpuWrite` of that
/// copy (`Batch::flush_one`), made by the lane alone. The threads make the
/// same refreshes early; the step's own refresh then finds nothing new (the
/// journal knows the pages were looked at), as it does behind a refresh in
/// front. Nothing is left out of what the steps do. See [`post_write_refreshes`].
pub(super) fn writes_on() -> bool {
    crate::toggled_off!("VICTORY_WRITES_BESIDE")
}

/// Per frame, summed: [0] fills handed over, [1] hand-overs, [2] waits for
/// them that found work left, [3] ns waited, [4] refreshes handed over, [5]
/// hand-overs of them, [6] waits for those that found work left, [7] ns
/// waited, [8] refreshes the lane made one at a time (`flush_one` that
/// updated), [9] ns of them.
static COUNT: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

pub(super) fn count(i: usize, n: u64) {
    COUNT[i].fetch_add(n, Ordering::Relaxed);
}

/// The frame-rate line's part: nothing if no switch counted anything.
pub(super) fn line(frames: f64) {
    let c: [u64; 10] = std::array::from_fn(|i| COUNT[i].swap(0, Ordering::Relaxed));
    if c.iter().all(|&n| n == 0) {
        return;
    }
    let f = frames.max(1.0);
    tracing::info!(
        "work beside the submitting thread, per frame: {:.0} fills in {:.1} hand-overs (VICTORY_FILLS_BESIDE), the lane waited {:.1} times for {:.2} ms; \
         {:.1} refreshes in {:.1} hand-overs (VICTORY_WRITES_BESIDE), the lane waited {:.1} times for {:.2} ms; \
         the lane still made {:.1} refreshes one at a time before shader writes, {:.2} ms",
        c[0] as f64 / f,
        c[1] as f64 / f,
        c[2] as f64 / f,
        c[3] as f64 / 1e6 / f,
        c[4] as f64 / f,
        c[5] as f64 / f,
        c[6] as f64 / f,
        c[7] as f64 / 1e6 / f,
        c[8] as f64 / f,
        c[9] as f64 / 1e6 / f,
    );
}

/// The jobs of one group that go to the threads, counted: the thread that
/// made it waits for them to reach none.
pub(super) struct Flight {
    left: AtomicUsize,
    waiter: std::thread::Thread,
}

impl Flight {
    fn new() -> Arc<Flight> {
        Arc::new(Flight { left: AtomicUsize::new(0), waiter: std::thread::current() })
    }

    fn done(&self) {
        // The release makes the job's writes the waiter's to see.
        if self.left.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.waiter.unpark();
        }
    }

    /// Whether jobs are still to finish.
    fn busy(&self) -> bool {
        self.left.load(Ordering::Acquire) > 0
    }

    /// Returns when every job handed is done. Runs on the thread that made
    /// the flight. (A park that comes early or twice does no harm: the count
    /// is read again each time.)
    fn wait(&self) {
        while self.busy() {
            std::thread::park();
        }
    }
}

type Job = Box<dyn FnOnce() + Send>;

struct Pool {
    queue: Mutex<VecDeque<(Job, Arc<Flight>)>>,
    more: Condvar,
    /// Threads asleep on `more`, counted under the queue's lock: a hand-over
    /// wakes one only if there is one (a wake is a kernel call).
    sleeping: AtomicUsize,
}

/// Threads kept. Small: all 16 logical CPUs are near full, and a batch is
/// tens of microseconds.
const THREADS: usize = 2;

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let pool = POOL.get_or_init(|| Pool { queue: Mutex::new(VecDeque::new()), more: Condvar::new(), sleeping: AtomicUsize::new(0) });
    STARTED.call_once(|| {
        for i in 0..THREADS {
            let _ = std::thread::Builder::new().name(format!("victory-beside-{i}")).spawn(|| {
                crate::cores::keep_helper_on_fast_cores("victory-beside");
                let mut priority = crate::cores::Priority::new();
                let pool = POOL.get().expect("made above");
                loop {
                    priority.keep();
                    let (job, flight) = {
                        let mut queue = pool.queue.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if let Some(task) = queue.pop_front() {
                                break task;
                            }
                            pool.sleeping.fetch_add(1, Ordering::Relaxed);
                            queue = pool.more.wait(queue).unwrap_or_else(|e| e.into_inner());
                            pool.sleeping.fetch_sub(1, Ordering::Relaxed);
                        }
                    };
                    // (Counted down also if the job unwinds.)
                    struct Done(Arc<Flight>);
                    impl Drop for Done {
                        fn drop(&mut self) {
                            self.0.done();
                        }
                    }
                    let _done = Done(flight);
                    job();
                }
            });
        }
    });
    pool
}

/// Queues `job` on the threads, counted in `flight`; the caller goes on.
fn hand(flight: &Arc<Flight>, job: Job) {
    flight.left.fetch_add(1, Ordering::AcqRel);
    let pool = pool();
    let wake = {
        let mut queue = pool.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.push_back((job, flight.clone()));
        pool.sleeping.load(Ordering::Relaxed) > 0
    };
    if wake {
        pool.more.notify_one();
    }
}

/// Which 64 KiB blocks of memory some bytes touch, in 8192 bits: a hit may be
/// false, a miss never is.
pub(super) struct Bloom {
    bits: [u64; 128],
    any: bool,
    /// A range of 64 blocks or more was added: everything hits.
    wide: bool,
}

impl Default for Bloom {
    fn default() -> Self {
        Bloom { bits: [0; 128], any: false, wide: false }
    }
}

impl Bloom {
    fn place(block: usize) -> (usize, u64) {
        let h = (block as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 51;
        ((h >> 6) as usize, 1 << (h & 63))
    }

    fn blocks(at: usize, len: usize) -> (usize, usize) {
        (at >> 16, at.saturating_add(len).saturating_sub(1) >> 16)
    }

    fn add(&mut self, at: usize, len: usize) {
        if len == 0 {
            return;
        }
        self.any = true;
        let (a, b) = Self::blocks(at, len);
        if b - a >= 64 {
            self.wide = true;
            return;
        }
        for block in a..=b {
            let (word, bit) = Self::place(block);
            self.bits[word] |= bit;
        }
    }

    fn hits(&self, at: usize, len: usize) -> bool {
        if !self.any || len == 0 {
            return false;
        }
        let (a, b) = Self::blocks(at, len);
        if self.wide || b - a >= 64 {
            return true;
        }
        (a..=b).any(|block| {
            let (word, bit) = Self::place(block);
            self.bits[word] & bit != 0
        })
    }

    fn clear(&mut self) {
        if self.any {
            self.bits = [0; 128];
            self.any = false;
            self.wide = false;
        }
    }
}

/// What a batch of a submission has in the air, on the lane's side.
#[derive(Default)]
pub(super) struct Beside {
    /// The fills handed over, and what they read (`src`) and write (`dst`).
    fills: Option<Arc<Flight>>,
    src: Bloom,
    dst: Bloom,
    /// The refreshes handed over, and the copies (by address) they are for.
    writes: Option<Arc<Flight>>,
    copies: Vec<usize>,
}

impl Beside {
    /// Hands `fills` over: `(dst, src, len)` as the steps note them. Runs on
    /// the lane.
    pub(super) fn hand_fills(&mut self, fills: Vec<(usize, usize, usize)>) {
        for &(dst, src, len) in &fills {
            self.src.add(src, len);
            self.dst.add(dst, len);
        }
        count(0, fills.len() as u64);
        count(1, 1);
        let flight = self.fills.get_or_insert_with(Flight::new).clone();
        hand(
            &flight,
            Box::new(move || {
                let started = std::time::Instant::now();
                for (dst, src, len) in fills {
                    super::copy_mapped(dst as *mut u8, src as *const u8, len, false);
                }
                PREPARING[0].fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
            }),
        );
    }

    /// Waits for every fill handed over.
    pub(super) fn wait_fills(&mut self) {
        let Some(flight) = self.fills.take() else {
            return;
        };
        self.src.clear();
        self.dst.clear();
        if flight.busy() {
            let began = std::time::Instant::now();
            flight.wait();
            count(2, 1);
            count(3, began.elapsed().as_nanos() as u64);
        }
    }

    /// Before a step that writes `write` and reads `read` (address, length):
    /// waits for the fills in the air if one reads what it writes, or writes
    /// what it reads or writes (a fill reads title memory and writes the
    /// upload memory of a list).
    pub(super) fn wait_fills_for(&mut self, write: (usize, usize), read: (usize, usize)) {
        if self.fills.is_some()
            && (self.src.hits(write.0, write.1) || self.dst.hits(write.0, write.1) || self.dst.hits(read.0, read.1))
        {
            self.wait_fills();
        }
    }

    /// Hands refreshes over: `(copy, from, to)`. Runs on the lane.
    pub(super) fn hand_writes(&mut self, todo: Vec<(Arc<Shadow>, usize, usize)>) {
        if todo.is_empty() {
            return;
        }
        self.copies.extend(todo.iter().map(|t| Arc::as_ptr(&t.0) as usize));
        let flight = self.writes.get_or_insert_with(Flight::new).clone();
        count(4, todo.len() as u64);
        // Two jobs when there are many: the refreshes are asked about the
        // write watch one by one.
        let mut todo = todo;
        let rest = if todo.len() >= 8 { todo.split_off(todo.len() / 2) } else { Vec::new() };
        for part in [todo, rest] {
            if part.is_empty() {
                continue;
            }
            count(5, 1);
            hand(
                &flight,
                Box::new(move || {
                    for (shadow, from, to) in part {
                        let started = std::time::Instant::now();
                        let copied = shadow.update(from, to - from);
                        shadow.note_heat(copied);
                        PREPARING[0].fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
                        PREPARING[1].fetch_add(copied as u64, Ordering::Relaxed);
                    }
                }),
            );
        }
    }

    /// Waits for every refresh handed over: before the lane touches a copy
    /// they are for, writes title memory, or flushes.
    pub(super) fn wait_writes(&mut self) {
        let Some(flight) = self.writes.take() else {
            return;
        };
        self.copies.clear();
        if flight.busy() {
            let began = std::time::Instant::now();
            flight.wait();
            count(6, 1);
            count(7, began.elapsed().as_nanos() as u64);
        }
    }

    /// [`Beside::wait_writes`] if the copy `key` is one they are for.
    pub(super) fn wait_writes_for(&mut self, key: usize) {
        if self.writes.is_some() && self.copies.contains(&key) {
            self.wait_writes();
        }
    }

    /// Waits for everything in the air.
    pub(super) fn wait_all(&mut self) {
        self.wait_fills();
        self.wait_writes();
    }

}

/// With [`writes_on`]: the refreshes of `runs` that come after their copy was
/// declared written in the group, as `(copy, from, to)`, merged where they
/// overlap or touch, those that overlap what was declared before them left
/// out (the step finds that range pending and skips it; refreshed early, it
/// would not be skipped). Those `ahead` already covers are left out too. A
/// declaration is looked for across the whole group, parts included: fewer
/// refreshes are taken, never more. Runs on the lane.
pub(super) fn post_write_refreshes(runs: &[&HostList], ahead: &ByCopy<(usize, usize)>) -> Vec<(Arc<Shadow>, usize, usize)> {
    let mut declared: ByCopy<Vec<(usize, usize)>> = ByCopy::default();
    let mut at: ByCopy<usize> = ByCopy::default();
    let mut out: Vec<(Arc<Shadow>, usize, usize)> = Vec::new();
    for list in runs {
        for step in &list.deferred().copies {
            match step {
                Step::GpuWrite(shadow, address, len) => {
                    declared.entry(Arc::as_ptr(shadow) as usize).or_default().push((*address, *address + *len));
                }
                Step::Refresh(shadow, address, len) => {
                    let key = Arc::as_ptr(shadow) as usize;
                    let Some(written) = declared.get(&key) else {
                        continue;
                    };
                    let (from, to) = (*address, *address + *len);
                    if written.iter().any(|&(a, e)| from < e && a < to) || ahead.get(&key).is_some_and(|&(a, e)| a <= from && to <= e) {
                        continue;
                    }
                    // Merged into a range of this copy that it overlaps or
                    // touches, else a new one (a copy has a few).
                    let mut joined = false;
                    let mut i = at.get(&key).copied();
                    while let Some(k) = i {
                        let o = &mut out[k];
                        if from <= o.2 && o.1 <= to {
                            (o.1, o.2) = (o.1.min(from), o.2.max(to));
                            joined = true;
                            break;
                        }
                        i = None;
                    }
                    if !joined {
                        // (One entry a copy is followed; a second range of
                        // the same copy is its own entry.)
                        at.insert(key, out.len());
                        out.push((shadow.clone(), from, to));
                    }
                }
                _ => {}
            }
        }
    }
    out
}
