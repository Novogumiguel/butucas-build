//! Freeze catcher: when no frame has been presented for a while, the log
//! says what each thread was inside of, and for how long.
//!
//! Every named stretch of work (a [`crate::timeline::span`], and the waits
//! and kernel calls that have no span: the guards' lock, `VirtualProtect`,
//! `GetWriteWatch`, `MakeResident`, fence waits) is a *phase* of the thread
//! that runs it: [`enter`] stores the name and the time in the thread's own
//! slot (two relaxed stores, no lock) and the guard it returns puts the
//! outer phase back. A watchdog thread wakes every 50 ms, reads the
//! presented-frame stamp and the slots, and:
//!
//! - when no frame was presented for `VICTORY_FREEZE_MS` (see
//!   [`threshold_ms`]), says once which phase each thread is in and since
//!   when, and whether the PC was paging (hard page reads, faults, working set, free RAM);
//! - says again when the freeze has lasted 2, 4, 8 ... seconds;
//! - when a frame comes, says how long it was and where the threads spent
//!   it, as sampled every 50 ms (a freeze of seconds is rarely one phase).
//!
//! - with each of those lines, a second one says how the card and the PC
//!   stood: the card's memory as the system counts it, the queues' fences,
//!   the paging counters and the driver calls that ran long just before
//!   ([`call`]), so that a freeze with an idle card can be told from one
//!   behind a fence or a memory budget.
//!
//! Both builds have it: the lines are warnings of the target
//! `victory_gpu::freeze`.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::Duration;

/// How often the watchdog looks.
const TICK: Duration = Duration::from_millis(50);

/// Microseconds since the first call.
fn now_us() -> u64 {
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
}

/// The calling thread, as the log's other lines name threads.
fn tid() -> u32 {
    #[cfg(windows)]
    {
        // SAFETY: a plain query.
        unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
    }
    #[cfg(not(windows))]
    {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        thread_local! { static ID: u32 = NEXT.fetch_add(1, Relaxed); }
        ID.with(|id| *id)
    }
}

// --- phases ---------------------------------------------------------------

/// A phase's name in one word: the address of its text (47 bits) and its
/// length (16), so that a reader never sees one name's address with
/// another's length. 0 is no phase (and what a name that does not fit packs
/// to: it is then no phase at all).
pub(crate) fn pack(name: &'static str) -> u64 {
    let (at, len) = (name.as_ptr() as u64, name.len() as u64);
    if at >> 47 != 0 || len >> 16 != 0 || len == 0 {
        return 0;
    }
    at | len << 47
}

/// The name [`pack`] made. A word of any other origin is a bug; 0 gives "".
pub(crate) fn unpack(word: u64) -> &'static str {
    if word == 0 {
        return "";
    }
    let (at, len) = ((word & ((1 << 47) - 1)) as usize, (word >> 47) as usize);
    // SAFETY: a word made by `pack` from a `&'static str`: valid UTF-8 for
    // the program's life.
    unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(at as *const u8, len)) }
}

/// What one thread is inside of: the packed name (0: nothing) and since
/// when ([`now_us`]).
struct Slot {
    tid: u32,
    name: String,
    what: AtomicU64,
    since: AtomicU64,
}

static SLOTS: Mutex<Vec<Arc<Slot>>> = Mutex::new(Vec::new());

/// A thread's slot, in [`SLOTS`] while the thread lives.
struct Mine(Arc<Slot>);

impl Mine {
    fn new() -> Mine {
        let slot = Arc::new(Slot {
            tid: tid(),
            name: std::thread::current().name().unwrap_or_default().to_owned(),
            what: AtomicU64::new(0),
            since: AtomicU64::new(0),
        });
        SLOTS.lock().unwrap_or_else(|e| e.into_inner()).push(slot.clone());
        Mine(slot)
    }
}

impl Drop for Mine {
    fn drop(&mut self) {
        SLOTS.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| !Arc::ptr_eq(s, &self.0));
    }
}

thread_local! {
    static MINE: Mine = Mine::new();
}

/// The phase a thread was in before [`enter`], put back when dropped. Not
/// `Send`: the slot is the thread's own.
pub struct Held {
    /// The slot's words before; `None`: no slot (the thread is ending).
    before: Option<(u64, u64)>,
    _thread: std::marker::PhantomData<*const ()>,
}

/// The calling thread is inside `name` until the guard is dropped. Cost:
/// the thread's slot, a clock read and two relaxed stores.
#[inline]
pub(crate) fn enter(name: &'static str) -> Held {
    let before = MINE
        .try_with(|m| {
            let before = (m.0.what.load(Relaxed), m.0.since.load(Relaxed));
            m.0.since.store(now_us(), Relaxed);
            m.0.what.store(pack(name), Relaxed);
            before
        })
        .ok();
    Held { before, _thread: std::marker::PhantomData }
}

/// [`enter`] without the clock read: the phase's name only; the time it
/// began stays that of the phase it is inside (`VICTORY_SPAN_LIGHT`). What
/// is put back when dropped is the same pair as [`enter`] puts back.
#[cfg(not(all(windows, feature = "diagnostics")))]
#[inline]
pub(crate) fn enter_light(name: &'static str) -> Held {
    let before = MINE
        .try_with(|m| {
            let before = (m.0.what.load(Relaxed), m.0.since.load(Relaxed));
            if before.0 == 0 {
                // No phase yet: nothing to take the time from.
                m.0.since.store(now_us(), Relaxed);
            }
            m.0.what.store(pack(name), Relaxed);
            before
        })
        .ok();
    Held { before, _thread: std::marker::PhantomData }
}

impl Held {
    /// This phase ends here and another, `name`, begins; the outer phase
    /// that was before it is still the one put back.
    #[inline]
    pub(crate) fn next(&mut self, name: &'static str) {
        if self.before.is_some() {
            let _ = MINE.try_with(|m| {
                m.0.since.store(now_us(), Relaxed);
                m.0.what.store(pack(name), Relaxed);
            });
        }
    }
}

impl Drop for Held {
    #[inline]
    fn drop(&mut self) {
        if let Some((what, since)) = self.before {
            let _ = MINE.try_with(|m| {
                m.0.since.store(since, Relaxed);
                m.0.what.store(what, Relaxed);
            });
        }
    }
}

/// A thread inside a phase.
struct Row {
    tid: u32,
    thread: String,
    what: u64,
    since: u64,
}

/// Every thread that is inside a phase.
fn rows() -> Vec<Row> {
    let slots: Vec<Arc<Slot>> = SLOTS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    slots
        .iter()
        .filter_map(|s| {
            let what = s.what.load(Relaxed);
            let since = s.since.load(Relaxed);
            (what != 0).then(|| Row { tid: s.tid, thread: s.name.clone(), what, since })
        })
        .collect()
}

/// Thread names by id, for the lines of threads no longer inside a phase.
fn thread_name(tid: u32) -> String {
    let slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    slots.iter().find(|s| s.tid == tid).map(|s| s.name.clone()).unwrap_or_default()
}

fn who(tid: u32, name: &str) -> String {
    if name.is_empty() { format!("thread {tid}") } else { format!("thread {tid} ({name})") }
}

// --- the freeze -------------------------------------------------------------

/// What the watchdog found at a tick.
#[derive(Debug, PartialEq)]
enum Event {
    /// No frame for this many microseconds, and that is the threshold.
    Begin(u64),
    /// Still none, at 2, 4, 8 ... seconds.
    Still(u64),
    /// A frame came, this long after the one before.
    End(u64),
}

/// The bookkeeping of the watchdog: no clock, no threads.
struct Watch {
    /// When the last present seen was (0: none yet).
    seen: u64,
    /// When the last tick was.
    ticked: u64,
    frozen: bool,
    /// The idle time at which [`Event::Still`] is next.
    still_at: u64,
    /// Microseconds each (thread, phase) was seen in since the last frame.
    spent: Vec<(u32, u64, u64)>,
    /// `spent` of the frame that ended last, for the line that says so.
    finished: Vec<(u32, u64, u64)>,
}

impl Watch {
    fn new(now: u64) -> Watch {
        Watch { seen: 0, ticked: now, frozen: false, still_at: 0, spent: Vec::new(), finished: Vec::new() }
    }

    /// One look at `now` with the last frame's present at `last` and the
    /// threads' phases (`tid`, packed name).
    fn tick(&mut self, now: u64, last: u64, threshold: u64, phases: &[(u32, u64)]) -> Option<Event> {
        let spell = now.saturating_sub(std::mem::replace(&mut self.ticked, now));
        if last != self.seen {
            let was = std::mem::replace(&mut self.seen, last);
            let frozen = std::mem::replace(&mut self.frozen, false);
            self.finished = std::mem::take(&mut self.spent);
            return (frozen && was != 0).then(|| Event::End(last.saturating_sub(was)));
        }
        if last == 0 {
            return None;
        }
        for &(tid, what) in phases {
            match self.spent.iter_mut().find(|s| s.0 == tid && s.1 == what) {
                Some(s) => s.2 += spell,
                None => self.spent.push((tid, what, spell)),
            }
        }
        let idle = now.saturating_sub(last);
        if !self.frozen && idle >= threshold {
            self.frozen = true;
            self.still_at = 2_000_000.max(threshold * 2);
            return Some(Event::Begin(idle));
        }
        if self.frozen && idle >= self.still_at {
            self.still_at *= 2;
            return Some(Event::Still(idle));
        }
        None
    }

    /// Where the threads spent the frame: for each thread the phases it was
    /// seen in, the longest first, the busiest threads first.
    fn spent_text(spent: &[(u32, u64, u64)]) -> String {
        let mut threads: Vec<(u32, Vec<(u64, u64)>)> = Vec::new();
        for &(tid, what, us) in spent {
            match threads.iter_mut().find(|t| t.0 == tid) {
                Some(t) => t.1.push((what, us)),
                None => threads.push((tid, vec![(what, us)])),
            }
        }
        for t in &mut threads {
            t.1.sort_by_key(|p| std::cmp::Reverse(p.1));
        }
        threads.sort_by_key(|t| std::cmp::Reverse(t.1.iter().map(|p| p.1).sum::<u64>()));
        let lines: Vec<String> = threads
            .iter()
            .take(6)
            .map(|(tid, phases)| {
                let said: Vec<String> =
                    phases.iter().take(4).map(|&(what, us)| format!("'{}' {:.0} ms", unpack(what), us as f64 / 1e3)).collect();
                format!("{}: {}", who(*tid, &thread_name(*tid)), said.join(", "))
            })
            .collect();
        if lines.is_empty() { "no thread was inside a named phase".into() } else { lines.join("; ") }
    }
}

// --- paging -----------------------------------------------------------------

/// The PC's and the process's counters of memory.
#[derive(Clone, Copy, Default, Debug)]
struct Mem {
    /// Page faults of this process (soft and hard).
    faults: u64,
    /// Pages the system read from disk to resolve faults (all processes),
    /// and the reads that took.
    read_pages: u64,
    reads: u64,
    working_set: u64,
    /// Pages of RAM available, committed, and the commit limit.
    avail: u64,
    committed: u64,
    limit: u64,
}

#[cfg(windows)]
fn mem_now() -> Mem {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: i32, info: *mut core::ffi::c_void, len: u32, returned: *mut u32) -> i32;
    }
    let mut mem = Mem::default();
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a sized structure.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } != 0 {
        (mem.faults, mem.working_set) = (u64::from(c.PageFaultCount), c.WorkingSetSize as u64);
    }
    // SystemPerformanceInformation (class 2): 32-bit counters from byte 44
    // on (AvailablePages, CommittedPages, CommitLimit, PeakCommitment,
    // PageFaultCount, ... PageReadCount at 80, PageReadIoCount at 84).
    let mut info = [0u32; 128];
    let mut returned = 0;
    // SAFETY: a buffer of 512 bytes, which the call fills in at most.
    let status = unsafe { NtQuerySystemInformation(2, info.as_mut_ptr().cast(), size_of_val(&info) as u32, &mut returned) };
    if status >= 0 && returned >= 88 {
        mem.avail = u64::from(info[11]);
        mem.committed = u64::from(info[12]);
        mem.limit = u64::from(info[13]);
        mem.read_pages = u64::from(info[20]);
        mem.reads = u64::from(info[21]);
    }
    mem
}

#[cfg(not(windows))]
fn mem_now() -> Mem {
    Mem::default()
}

/// What paging did between `from` and `to`, and what is free.
fn paging_text(from: &Mem, to: &Mem) -> String {
    const PAGE: f64 = 4096.0;
    let gib = |pages: u64| pages as f64 * PAGE / (1u64 << 30) as f64;
    format!(
        "paging: {} pages read from disk in {} reads (the whole PC), {} page faults of ours (soft and hard), working set {:+.0} MB; \
         {:.1} GiB of RAM free, commit {:.1} of {:.1} GiB",
        to.read_pages.wrapping_sub(from.read_pages) as u32,
        to.reads.wrapping_sub(from.reads) as u32,
        to.faults.wrapping_sub(from.faults) as u32,
        (to.working_set as f64 - from.working_set as f64) / 1e6,
        gib(to.avail),
        gib(to.committed),
        gib(to.limit),
    )
}

// --- the process's threads ----------------------------------------------------

/// What the system says of one thread of ours: where it stands and the
/// CPU time it has had (100 ns).
#[derive(Clone, Copy, Debug, PartialEq)]
struct ThreadLook {
    tid: u32,
    cpu: u64,
    /// 2 running, 1 ready, 5 waiting.
    state: u32,
    /// Why it waits (`KWAIT_REASON`).
    wait: u32,
}

/// The process's hard page faults and its threads, at one moment.
#[derive(Clone, Debug, Default)]
struct Look {
    hard_faults: u32,
    threads: Vec<ThreadLook>,
}

/// The threads of this process from `SystemProcessInformation` (class 5),
/// one call that holds every process's: the entry of ours, found by its
/// id (byte 80), starts with its counters (`HardFaultCount` at byte 16) and
/// ends, at byte 256, in an array of 80-byte thread entries (CPU times at 0
/// and 8, the id at 48, state at 68 and wait reason at 72).
fn parse_look(buffer: &[u8], pid: u32) -> Option<Look> {
    let word = |at: usize, n: usize| -> Option<u64> {
        let b = buffer.get(at..at + n)?;
        Some(b.iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b)))
    };
    let mut at = 0;
    loop {
        let (next, threads) = (word(at, 4)? as usize, word(at + 4, 4)? as usize);
        if word(at + 80, 8)? == u64::from(pid) {
            let threads = (0..threads)
                .map(|i| {
                    let t = at + 256 + i * 80;
                    Some(ThreadLook {
                        tid: word(t + 48, 8)? as u32,
                        cpu: word(t, 8)?.wrapping_add(word(t + 8, 8)?),
                        state: word(t + 68, 4)? as u32,
                        wait: word(t + 72, 4)? as u32,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            return Some(Look { hard_faults: word(at + 16, 4)? as u32, threads });
        }
        if next == 0 {
            return None;
        }
        at += next;
    }
}

#[cfg(windows)]
fn look() -> Option<Look> {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: i32, info: *mut core::ffi::c_void, len: u32, returned: *mut u32) -> i32;
    }
    // SAFETY: a plain query.
    let pid = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
    // 8-byte aligned, grown while the answer does not fit.
    let mut buffer = vec![0u64; 1 << 17];
    for _ in 0..4 {
        let mut returned = 0;
        // SAFETY: a buffer of the length given, which the call fills in at most.
        let status = unsafe { NtQuerySystemInformation(5, buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32, &mut returned) };
        if status >= 0 {
            // SAFETY: the same bytes, seen as such.
            let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 8) };
            return parse_look(bytes, pid);
        }
        // STATUS_INFO_LENGTH_MISMATCH
        if status as u32 != 0xC000_0004 {
            return None;
        }
        buffer = vec![0u64; (returned as usize).max(buffer.len() * 8) / 8 + (1 << 14)];
    }
    None
}

#[cfg(not(windows))]
fn look() -> Option<Look> {
    None
}

/// Why a thread waits, for those that say the PC is short of memory or the
/// thread waits on the address space; `None`: nothing worth a line.
fn wait_name(reason: u32) -> Option<&'static str> {
    Some(match reason {
        1 | 8 => "for a free page",
        2 | 9 => "for a page read from disk (a hard fault)",
        18 => "for virtual memory (a kernel call on the address space)",
        19 => "for a page written to disk",
        27 => "for a resource lock",
        28 => "for a push lock",
        _ => return None,
    })
}

/// Where the threads of a freeze that wait for a page of the disk, or stand in our handler of faults,
/// stand: the addresses of our code on their stacks (`llvm-symbolizer --relative-address`), three
/// threads at most. A line of its own, written by a thread of its own: a context is not given
/// before a page waited for is there.
#[cfg(windows)]
fn say_standing(now: &Look, inside: &[(u32, u64)]) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, CONTEXT_CONTROL_AMD64, GetThreadContext};
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
        GetModuleHandleW,
    };
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    use windows_sys::Win32::System::Threading::{
        OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME,
    };
    /// `GetThreadContext` wants a 16-byte aligned context.
    #[repr(C, align(16))]
    struct Aligned(CONTEXT);
    fn module(address: u64) -> String {
        let mut module = std::ptr::null_mut();
        let mut path = [0u16; 260];
        // SAFETY: an address, no name; plain queries.
        unsafe {
            let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
            if GetModuleHandleExW(flags, address as *const u16, &mut module) == 0 {
                return format!("{address:#x}");
            }
            let len = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
            let path = String::from_utf16_lossy(&path[..len]);
            format!("{}+{:#x}", path.rsplit('\\').next().unwrap_or("?"), address - module as u64)
        }
    }
    const WORDS: usize = 2048;
    let faulting = inside.iter().filter(|r| unpack(r.1) == "a fault looked at").map(|r| r.0);
    let paging = now.threads.iter().filter(|t| t.state == 5 && matches!(t.wait, 2 | 9)).map(|t| t.tid);
    let waiting: Vec<u32> = faulting.chain(paging).take(3).collect();
    if waiting.is_empty() {
        return;
    }
    let work = move || {
        let mut said = Vec::new();
        let mut words = vec![0usize; WORDS];
        for tid in waiting {
            // SAFETY: zeroed is a valid CONTEXT; a thread of our own process, which runs on before
            // anything here allocates or locks; its stack is read from its pointer to the end of
            // the committed region.
            let (rip, n) = unsafe {
                let thread = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT, 0, tid);
                if thread.is_null() {
                    continue;
                }
                let mut context = Aligned(std::mem::zeroed());
                context.0.ContextFlags = CONTEXT_CONTROL_AMD64;
                let mut n = 0;
                if SuspendThread(thread) != u32::MAX {
                    if GetThreadContext(thread, &mut context.0) != 0 {
                        let sp = context.0.Rsp as usize & !7;
                        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                        if VirtualQuery(sp as *const _, &mut info, size_of_val(&info)) != 0 {
                            n = ((info.BaseAddress as usize + info.RegionSize - sp) / 8).min(WORDS);
                            std::ptr::copy_nonoverlapping(sp as *const usize, words.as_mut_ptr(), n);
                        }
                    }
                    ResumeThread(thread);
                }
                CloseHandle(thread);
                (context.0.Rip, n)
            };
            // SAFETY: the process's own module.
            let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
            let ours: Vec<String> =
                words[..n].iter().filter_map(|w| w.checked_sub(base)).filter(|at| (0x1000..0x200_0000).contains(at)).take(40).map(|at| format!("{at:#x}")).collect();
            said.push(format!("{} at {}: {}", who(tid, &thread_name(tid)), module(rip), ours.join(" ")));
        }
        tracing::warn!(id = "E-GPU-FREEZE-STANDING", "where threads stand in a freeze: {}", said.join("; "));
    };
    let _ = std::thread::Builder::new().name("victory-freeze-look".into()).spawn(work);
}

#[cfg(not(windows))]
fn say_standing(_now: &Look, _inside: &[(u32, u64)]) {}

/// The threads of `now` that run, are ready or wait for memory.
fn moving_text(now: &Look) -> String {
    let mut said: Vec<String> = Vec::new();
    for t in &now.threads {
        let what = match t.state {
            2 => "running".to_string(),
            1 => "ready to run".to_string(),
            5 => match wait_name(t.wait) {
                Some(w) => format!("waiting {w}"),
                None => continue,
            },
            _ => continue,
        };
        said.push(format!("{} {what}", who(t.tid, &thread_name(t.tid))));
    }
    if said.is_empty() { "no thread of ours runs or waits for memory".into() } else { said.join("; ") }
}

/// Of a freeze from the look at its beginning to `now`: the hard faults of
/// ours and the threads that had the most CPU time.
fn spent_cpu_text(begun: &Look, now: &Look) -> String {
    let mut used: Vec<(u32, u64)> = now
        .threads
        .iter()
        .map(|t| (t.tid, t.cpu.saturating_sub(begun.threads.iter().find(|b| b.tid == t.tid).map_or(t.cpu, |b| b.cpu))))
        .filter(|&(_, cpu)| cpu >= 100_000)
        .collect();
    used.sort_by_key(|&(_, cpu)| std::cmp::Reverse(cpu));
    let busy: Vec<String> =
        used.iter().take(6).map(|&(tid, cpu)| format!("{} {:.0} ms of CPU", who(tid, &thread_name(tid)), cpu as f64 / 1e4)).collect();
    format!(
        "{} hard page faults of ours since the freeze's first look; {}",
        now.hard_faults.wrapping_sub(begun.hard_faults),
        if busy.is_empty() { "no thread had CPU time".to_string() } else { busy.join(", ") }
    )
}

// --- driver calls that ran long ------------------------------------------------

/// A call into the driver that takes this long (microseconds) or more is kept.
const SLOW_US: u64 = 5_000;
/// How many of them are kept (the newest).
const SLOW_KEPT: usize = 32;

/// One slow call.
struct Slow {
    tid: u32,
    what: &'static str,
    us: u64,
    bytes: u64,
    /// When it ended ([`now_us`]).
    ended: u64,
}

static SLOW: Mutex<(Vec<Slow>, usize)> = Mutex::new((Vec::new(), 0));

/// A call into the driver (or the system) that a freeze may sit in:
/// `MakeResident`, a heap's creation, `Present`, a queue's submission. Two
/// clock reads, and a lock only when the call took [`SLOW_US`] or more; the
/// slow ones are said with the freeze's snapshot. `bytes` is what the call
/// was for (0 when it is not about memory).
pub(crate) struct Call {
    what: &'static str,
    bytes: u64,
    began: std::time::Instant,
}

/// Starts a [`Call`]: it ends when the guard is dropped.
#[inline]
pub(crate) fn call(what: &'static str, bytes: u64) -> Call {
    Call { what, bytes, began: std::time::Instant::now() }
}

impl Drop for Call {
    #[inline]
    fn drop(&mut self) {
        let us = self.began.elapsed().as_micros() as u64;
        if us >= SLOW_US {
            slow(self.what, us, self.bytes);
        }
    }
}

#[cold]
fn slow(what: &'static str, us: u64, bytes: u64) {
    let entry = Slow { tid: tid(), what, us, bytes, ended: now_us() };
    let mut ring = SLOW.lock().unwrap_or_else(|e| e.into_inner());
    let at = ring.1 % SLOW_KEPT;
    if ring.0.len() < SLOW_KEPT {
        ring.0.push(entry);
    } else {
        ring.0[at] = entry;
    }
    ring.1 += 1;
}

/// The slow calls, the newest first, as the log says them.
fn slow_text(now: u64) -> String {
    let mut kept: Vec<(u32, &'static str, u64, u64, u64)> = {
        let ring = SLOW.lock().unwrap_or_else(|e| e.into_inner());
        ring.0.iter().map(|c| (c.tid, c.what, c.us, c.bytes, c.ended)).collect()
    };
    if kept.is_empty() {
        return "no driver call took 5 ms or more before".to_string();
    }
    kept.sort_by_key(|c| std::cmp::Reverse(c.4));
    let said: Vec<String> = kept
        .iter()
        .map(|&(tid, what, us, bytes, ended)| {
            let size = if bytes == 0 { String::new() } else { format!(" for {} MB", bytes >> 20) };
            format!(
                "{what}{size} {:.1} ms on {} ended {:.1} s ago",
                us as f64 / 1e3,
                who(tid, &thread_name(tid)),
                now.saturating_sub(ended) as f64 / 1e6
            )
        })
        .collect();
    format!("driver calls of 5 ms or more, newest first: {}", said.join("; "))
}

// --- the card and its queues ------------------------------------------------------

/// The card's memory and its queues' fences, sampled from a thread of its
/// own: `QueryVideoMemoryInfo` takes a lock of the video memory manager,
/// which a driver call that stands for a second may hold, and the watchdog
/// must go on saying what it sees while one stands. It reads the last
/// sample, and how long the sampler has been inside its call, which says by
/// itself that the lock is held.
#[cfg(windows)]
mod card {
    use super::{Mutex, Relaxed, now_us, pack, unpack};
    use crate::host::QueueFence;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::time::Duration;

    /// How often it looks, and how often while a freeze lasts.
    const EVERY: Duration = Duration::from_millis(250);
    const EVERY_FROZEN: Duration = Duration::from_millis(100);

    #[derive(Clone, Copy)]
    struct Sample {
        /// When it was taken ([`now_us`]) and how long the calls took.
        at: u64,
        took: u64,
        /// For the card's own memory and the PC's shared with it: budget,
        /// use, what could still be reserved, what is reserved.
        memory: Option<[[u64; 4]; 2]>,
        fences: [QueueFence; 2],
    }

    static LATEST: Mutex<Option<Sample>> = Mutex::new(None);
    /// The last sample taken while no freeze was on.
    static BEFORE: Mutex<Option<Sample>> = Mutex::new(None);
    /// The call the sampler is inside of (packed name, 0: none) and since when.
    static INSIDE_WHAT: AtomicU64 = AtomicU64::new(0);
    static INSIDE_SINCE: AtomicU64 = AtomicU64::new(0);
    /// A freeze is on (set and cleared by the watchdog).
    pub(super) static FROZEN: AtomicBool = AtomicBool::new(false);

    pub(super) fn run() {
        loop {
            std::thread::sleep(if FROZEN.load(Relaxed) { EVERY_FROZEN } else { EVERY });
            let Some(host) = crate::host::host() else { continue };
            let began = now_us();
            INSIDE_SINCE.store(began, Relaxed);
            INSIDE_WHAT.store(pack("the queues' fences (GetCompletedValue)"), Relaxed);
            let fences = host.queue_fences();
            INSIDE_WHAT.store(pack("QueryVideoMemoryInfo"), Relaxed);
            let memory = host.video_memory_groups();
            INSIDE_WHAT.store(0, Relaxed);
            let at = now_us();
            let sample = Sample { at, took: at.saturating_sub(began), memory, fences };
            *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(sample);
            if !FROZEN.load(Relaxed) {
                *BEFORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(sample);
            }
        }
    }

    fn memory_text(m: &[[u64; 4]; 2]) -> String {
        let mb = |v: u64| v >> 20;
        let one = |g: &[u64; 4]| {
            format!("use {} of budget {} MB, {} MB could be reserved, {} MB reserved", mb(g[1]), mb(g[0]), mb(g[2]), mb(g[3]))
        };
        format!("the card's own: {}; the PC's shared with the card: {}", one(&m[0]), one(&m[1]))
    }

    fn fences_text(f: &[QueueFence; 2]) -> String {
        let one = |name: &str, q: &QueueFence| {
            let numbered = q.numbered.map_or_else(|| "(held by a submission)".to_string(), |n| n.to_string());
            format!(
                "{name}: numbered {numbered}, signal handed over for {}, reached {} ({} handed over and not reached)",
                q.handed,
                q.done,
                q.handed.saturating_sub(q.done)
            )
        };
        format!("{}; {}", one("drawing queue", &f[0]), one("relay's fetch fence", &f[1]))
    }

    /// The sampler's side of the snapshot at `now`.
    pub(super) fn text(now: u64) -> String {
        let inside = INSIDE_WHAT.load(Relaxed);
        let since = INSIDE_SINCE.load(Relaxed);
        let stuck = if inside != 0 && now.saturating_sub(since) >= 100_000 {
            format!(
                "the sampler has been inside '{}' for {:.0} ms (that driver lock is held); ",
                unpack(inside),
                now.saturating_sub(since) as f64 / 1e3
            )
        } else {
            String::new()
        };
        let latest = *LATEST.lock().unwrap_or_else(|e| e.into_inner());
        let before = *BEFORE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(latest) = latest else { return format!("{stuck}no sample of the card yet") };
        let mut text = format!(
            "{stuck}last sample {:.0} ms old (its calls took {:.2} ms): ",
            now.saturating_sub(latest.at) as f64 / 1e3,
            latest.took as f64 / 1e3
        );
        match &latest.memory {
            Some(m) => text += &memory_text(m),
            None => text += "no video memory figures (the system does not name the adapter)",
        }
        text += &format!("; {}", fences_text(&latest.fences));
        if let Some(b) = before
            && b.at < latest.at
            && let (Some(bm), Some(lm)) = (b.memory, latest.memory)
        {
            let delta = |i: usize| (lm[i][1] as i64 - bm[i][1] as i64) >> 20;
            text += &format!(
                "; since the sample {:.1} s before this one, use of the card's own memory {:+} MB and of the PC's shared {:+} MB, budget of the card's own {:+} MB",
                latest.at.saturating_sub(b.at) as f64 / 1e6,
                delta(0),
                delta(1),
                (lm[0][0] as i64 - bm[0][0] as i64) >> 20
            );
        }
        text
    }
}

#[cfg(not(windows))]
mod card {
    pub(super) static FROZEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub(super) fn run() {}
    pub(super) fn text(_now: u64) -> String {
        "no card".to_string()
    }
}

/// Whether a freeze is a fault worth a warning: only once the world's frames
/// have begun. Before that the title is loading (mapping, streaming and
/// making memory and pipelines on every core, 250 to 1,500 ms without a
/// present in a normal boot), so its freeze reports are info.
fn in_world() -> bool {
    #[cfg(windows)]
    {
        crate::pipeline::failures::world_up()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// The second line of a freeze's report: the card, the queues, the paging
/// counters and the slow driver calls. It only reads, and waits for nothing
/// the driver holds.
fn snapshot(what: &str, now: u64, hard_faults: Option<u32>) {
    let mem = mem_now();
    let gib = |pages: u64| pages as f64 * 4096.0 / (1u64 << 30) as f64;
    macro_rules! say {
        ($level:ident) => {
            tracing::$level!(
                target: "victory_gpu::freeze",
                id = "E-GPU-FREEZE-CARD-MEMORY-SNAPSHOT",
                "{what}: the card and the PC: {}; commit left {:.1} GiB, {:.1} GiB of RAM free{}; {}",
                card::text(now),
                gib(mem.limit.saturating_sub(mem.committed)),
                gib(mem.avail),
                hard_faults.map_or_else(String::new, |n| format!(", {n} hard page faults of ours since the start")),
                slow_text(now),
            )
        };
    }
    // Always info: it explains the freeze line before it (which warns, in the
    // world), and nothing in it is a fault of its own to act on.
    say!(info);
}

// --- the watchdog -----------------------------------------------------------

/// When the last frame was presented ([`now_us`]; 0: none yet).
static LAST_PRESENT: AtomicU64 = AtomicU64::new(0);

/// How long without a frame is a freeze, in milliseconds
/// (`VICTORY_FREEZE_MS`, read once; 250 by default; 0: the watchdog is not
/// started and nothing is said).
pub(crate) fn threshold_ms() -> u64 {
    static MS: OnceLock<u64> = OnceLock::new();
    *MS.get_or_init(|| std::env::var("VICTORY_FREEZE_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(250))
}

/// A frame was presented: stamps it, and starts the watchdog on the first.
pub(crate) fn presented() {
    static START: Once = Once::new();
    LAST_PRESENT.store(now_us().max(1), Relaxed);
    if !START.is_completed() {
        START.call_once(|| {
            let ms = threshold_ms();
            if ms > 0 {
                let _ = std::thread::Builder::new().name("victory-freeze".into()).spawn(move || watch(ms * 1000));
                let _ = std::thread::Builder::new().name("victory-freeze-card".into()).spawn(card::run);
            }
        });
    }
}

fn watch(threshold: u64) {
    let mut watch = Watch::new(now_us());
    let mut base = mem_now();
    // The threads as the first line of the freeze found them.
    let mut begun: Option<Look> = None;
    loop {
        std::thread::sleep(TICK);
        let (now, last) = (now_us(), LAST_PRESENT.load(Relaxed));
        let inside = rows();
        let phases: Vec<(u32, u64)> = inside.iter().map(|r| (r.tid, r.what)).collect();
        let before = watch.seen;
        let Some(event) = watch.tick(now, last, threshold, &phases) else {
            if watch.seen != before {
                base = mem_now();
            }
            continue;
        };
        let paging = paging_text(&base, &mem_now());
        match event {
            Event::Begin(idle) | Event::Still(idle) => {
                let found = look();
                let moving = found.as_ref().map_or_else(String::new, |l| format!("; {}", moving_text(l)));
                if let Some(l) = &found {
                    say_standing(l, &phases);
                }
                if begun.is_none() {
                    begun = found;
                }
                let mut inside = inside;
                inside.sort_by_key(|r| r.since);
                let threads: Vec<String> = inside
                    .iter()
                    .take(12)
                    .map(|r| format!("{} in '{}' for {:.0} ms", who(r.tid, &r.thread), unpack(r.what), now.saturating_sub(r.since) as f64 / 1e3))
                    .collect();
                macro_rules! say {
                    ($level:ident) => {
                        tracing::$level!(
                            target: "victory_gpu::freeze",
                            id = "E-GPU-FREEZE-FRAME-PRESENTED-MS",
                            "{}: no frame presented for {:.0} ms; {}{moving}; {paging}",
                            if matches!(event, Event::Begin(_)) { "frozen" } else { "still frozen" },
                            idle as f64 / 1e3,
                            if threads.is_empty() { "no thread is inside a named phase".to_string() } else { threads.join("; ") },
                        )
                    };
                }
                if in_world() {
                    say!(warn);
                } else {
                    say!(info);
                }
                card::FROZEN.store(true, Relaxed);
                // The rings of the flight recorder: what every thread did up to here
                // (the first three freezes of a run).
                static DUMPED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if matches!(event, Event::Begin(_)) && DUMPED.fetch_add(1, Relaxed) < 3 {
                    crate::flight::dump_async("freeze");
                }
                snapshot(
                    if matches!(event, Event::Begin(_)) { "frozen" } else { "still frozen" },
                    now,
                    begun.as_ref().map(|l| l.hard_faults),
                );
            }
            Event::End(total) => {
                let ended = look();
                let hard_faults = ended.as_ref().map(|l| l.hard_faults);
                let cpu = match (begun.take(), ended) {
                    (Some(begun), Some(now)) => format!("; {}", spent_cpu_text(&begun, &now)),
                    _ => String::new(),
                };
                macro_rules! say {
                    ($level:ident) => {
                        tracing::$level!(
                            target: "victory_gpu::freeze",
                            id = "E-GPU-FREEZE-FREEZE-OVER-FRAME-TOOK",
                            "freeze over: the frame took {:.0} ms; seen every {} ms in: {}{cpu}; {paging}",
                            total as f64 / 1e3,
                            TICK.as_millis(),
                            Watch::spent_text(&watch.finished),
                        )
                    };
                }
                if in_world() {
                    say!(warn);
                } else {
                    say!(info);
                }
                snapshot("freeze over", now, hard_faults);
                card::FROZEN.store(false, Relaxed);
                base = mem_now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This thread's phase, by name.
    fn mine() -> Vec<&'static str> {
        rows().iter().filter(|r| r.tid == tid()).map(|r| unpack(r.what)).collect()
    }

    #[test]
    fn a_phase_is_named_until_its_guard_ends_and_the_outer_one_comes_back() {
        assert!(mine().is_empty());
        let outer = enter("outer");
        assert_eq!(mine(), ["outer"]);
        {
            let mut inner = enter("inner");
            assert_eq!(mine(), ["inner"]);
            inner.next("inner two");
            assert_eq!(mine(), ["inner two"]);
        }
        assert_eq!(mine(), ["outer"]);
        drop(outer);
        assert!(mine().is_empty());
    }

    #[test]
    fn a_phase_keeps_when_it_began_across_an_inner_one() {
        let _outer = enter("outer");
        let began = rows().iter().find(|r| r.tid == tid()).unwrap().since;
        std::thread::sleep(Duration::from_millis(5));
        drop(enter("inner"));
        assert_eq!(rows().iter().find(|r| r.tid == tid()).unwrap().since, began);
    }

    #[test]
    fn another_threads_phase_is_seen_by_the_watchdog_and_gone_with_the_thread() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name("a worker".into())
            .spawn(move || {
                let _held = enter("working");
                tx.send(tid()).unwrap();
                wait.recv().unwrap();
            })
            .unwrap();
        let worker_tid = rx.recv().unwrap();
        let seen: Vec<_> = rows().into_iter().filter(|r| r.tid == worker_tid).collect();
        assert_eq!((seen.len(), unpack(seen[0].what), seen[0].thread.as_str()), (1, "working", "a worker"));
        go.send(()).unwrap();
        worker.join().unwrap();
        assert!(rows().iter().all(|r| r.tid != worker_tid));
    }

    #[test]
    fn a_timeline_span_is_a_phase_in_every_build() {
        let mut span = crate::timeline::span("a span of the timeline");
        assert_eq!(mine(), ["a span of the timeline"]);
        span.next("the next span");
        assert_eq!(mine(), ["the next span"]);
        span.end();
        assert!(mine().is_empty());
    }

    #[test]
    fn names_survive_the_packing() {
        for name in ["a", "the title's Present", "write watch: asking the kernel (GetWriteWatch)"] {
            assert_eq!(unpack(pack(name)), name);
        }
        assert_eq!(unpack(0), "");
    }

    const T: u64 = 250_000;

    /// A watch that has seen a present at 1 s, ticking every 50 ms from it.
    fn ticking() -> (Watch, u64) {
        let mut w = Watch::new(900_000);
        assert_eq!(w.tick(1_000_000, 1_000_000, T, &[]), None);
        (w, 1_000_000)
    }

    #[test]
    fn a_frame_in_time_is_no_freeze() {
        let (mut w, mut now) = ticking();
        let mut last = now;
        for _ in 0..100 {
            now += 50_000;
            if now - last >= 200_000 {
                last = now;
            }
            assert_eq!(w.tick(now, last, T, &[(1, pack("work"))]), None);
        }
    }

    #[test]
    fn a_freeze_is_said_once_at_the_threshold_again_at_two_seconds_and_ends_with_the_frame() {
        let (mut w, start) = ticking();
        let phase = [(7, pack("a copy's refresh"))];
        let mut said = Vec::new();
        let mut now = start;
        while now < start + 2_500_000 {
            now += 50_000;
            if let Some(e) = w.tick(now, start, T, &phase) {
                said.push(e);
            }
        }
        assert_eq!(said, [Event::Begin(250_000), Event::Still(2_000_000)]);
        // The frame comes at 2.6 s: how long it took, and where it went.
        now += 50_000;
        let last = start + 2_600_000;
        assert_eq!(w.tick(now.max(last), last, T, &[]), Some(Event::End(2_600_000)));
        assert!(w.spent.is_empty());
        // What the threads were seen in is what the line of the end says.
        assert_eq!(w.finished.iter().map(|s| s.1).collect::<Vec<_>>(), [pack("a copy's refresh")]);
        assert!(w.finished[0].2 >= 2_500_000, "{:?}", w.finished);
        // And nothing is said again.
        assert_eq!(w.tick(now + 50_000, last, T, &[]), None);
    }

    #[test]
    fn the_time_of_a_freeze_is_counted_to_the_phases_the_threads_were_seen_in() {
        let (mut w, start) = ticking();
        let (copy, wait) = (pack("a copy's refresh"), pack("the guards' lock"));
        let mut now = start;
        for i in 0..20 {
            now += 50_000;
            // 15 ticks in the copy, 5 in the wait; another thread waits all along.
            let phases = [(7, if i < 15 { copy } else { wait }), (9, wait)];
            w.tick(now, start, T, &phases);
        }
        let spent = |tid, what| w.spent.iter().find(|s| s.0 == tid && s.1 == what).map(|s| s.2);
        assert_eq!(spent(7, copy), Some(750_000));
        assert_eq!(spent(7, wait), Some(250_000));
        assert_eq!(spent(9, wait), Some(1_000_000));
        let text = Watch::spent_text(&w.spent);
        assert!(text.contains("thread 7: 'a copy's refresh' 750 ms, 'the guards' lock' 250 ms"), "{text}");
        assert!(text.contains("thread 9: 'the guards' lock' 1000 ms"), "{text}");
    }

    #[test]
    fn nothing_is_said_before_the_first_frame() {
        let mut w = Watch::new(0);
        for i in 1..100 {
            assert_eq!(w.tick(i * 50_000, 0, T, &[(1, pack("loading"))]), None);
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_process_look_finds_this_thread_and_its_hard_faults() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let sleeper = std::thread::spawn(move || {
            tx.send(tid()).unwrap();
            wait.recv().unwrap();
        });
        let sleeper_tid = rx.recv().unwrap();
        // Until it waits, and the system says so.
        let found = (0..200).find_map(|_| {
            std::thread::sleep(Duration::from_millis(10));
            look().filter(|l| l.threads.iter().any(|t| t.tid == sleeper_tid && t.state == 5))
        });
        let found = found.expect("the look found the waiting thread");
        let me = found.threads.iter().find(|t| t.tid == tid()).expect("this thread");
        assert_eq!(me.state, 2, "this thread runs: {me:?}");
        // (Of the faults, hard ones are the fewer; CPU times tick every 15 ms.)
        assert!(u64::from(found.hard_faults) <= mem_now().faults, "{found:?}");
        go.send(()).unwrap();
        sleeper.join().unwrap();
    }

    #[test]
    fn a_look_that_is_cut_short_is_none_not_a_panic() {
        assert!(parse_look(&[0; 100], 1).is_none());
        // One entry of 256 bytes for process 7 that claims 3 threads and has none.
        let mut one = vec![0u8; 256];
        one[4] = 3;
        one[80] = 7;
        assert!(parse_look(&one, 7).is_none());
        assert!(parse_look(&one, 8).is_none());
    }

    #[test]
    fn cpu_time_of_a_freeze_is_the_difference_of_two_looks() {
        let t = |tid, cpu| ThreadLook { tid, cpu, state: 5, wait: 0 };
        let begun = Look { hard_faults: 10, threads: vec![t(1, 1_000_000), t(2, 5_000_000)] };
        let now = Look { hard_faults: 40, threads: vec![t(1, 31_000_000), t(2, 5_000_000), t(3, 2_000_000)] };
        let text = spent_cpu_text(&begun, &now);
        assert!(text.starts_with("30 hard page faults of ours"), "{text}");
        assert!(text.contains("thread 1 3000 ms of CPU"), "{text}");
        assert!(!text.contains("thread 2"), "{text}");
    }

    #[cfg(windows)]
    #[test]
    fn the_pc_counters_read() {
        let m = mem_now();
        assert!(m.faults > 0 && m.working_set > 0 && m.avail > 0 && m.limit >= m.committed && m.read_pages > 0, "{m:?}");
    }
}
