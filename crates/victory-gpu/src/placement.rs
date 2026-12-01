//! A physical core of its own for the thread that prepares and sends
//! submissions, and optionally for the one that lands flights.
//!
//! The title sizes its worker pools for the console's seven cores and runs
//! them on every logical processor of the PC; the submitting thread (a frame
//! waits for it, ~33 ms of work in a frame) shares its core with a sibling
//! hardware thread that one of them can fill, and with the scheduler's
//! moves. What placing it gives is not measured yet.
//!
//! `VICTORY_SUBMIT_CORE=<n>|auto` (off unless set; read once, when the thread
//! starts): the thread is kept on one logical processor of physical core
//! `n` (the order of `GetLogicalProcessorInformationEx`, group 0), `auto`
//! being the last core among those that may be used (core 0 takes the
//! system's interrupts). Only a core the process may run on, and, on a
//! processor with two kinds of cores, only one of the fast kind, is taken;
//! else the setting is ignored with a warning. Its sibling hardware thread
//! is left to nobody: every thread of the process that has no selection of
//! its own is moved off both (the process's default CPU sets), and our own
//! helper threads, which have one (`cores`), leave them out of it
//! ([`taken`]). The thread runs at the highest priority, though what its
//! helpers follow (`cores::note_submitter`) stops at above normal, and the
//! scheduler's priority boost is off for it; neither is done if its affinity
//! could not be set. `VICTORY_RELAY_CORE=<n>|auto` does the same for the
//! relay thread (`auto`: the core before the last); it is taken only beside
//! a submit core of another number. Not live: a thread's place is decided
//! once. A title thread that asks for a hard affinity or a selection of its
//! own over these processors is not moved by the default sets.

/// One physical core: the processors it has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Core {
    /// Bits of the logical processors of group 0 that the core has.
    pub(crate) mask: usize,
    /// (bit, CPU set id) of each of them.
    pub(crate) cpus: Vec<(u32, u32)>,
}

/// What a dedicated thread is given.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Pinned {
    pub(crate) core: usize,
    /// The one logical processor the thread may run on (a mask).
    pub(crate) affinity: usize,
    /// The CPU set id of that processor.
    pub(crate) cpu_set: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) submit: Option<Pinned>,
    pub(crate) relay: Option<Pinned>,
    /// CPU set ids left to the rest of the process.
    pub(crate) rest: Vec<u32>,
    /// CPU set ids of the dedicated cores, both processors of each.
    pub(crate) taken: Vec<u32>,
}

impl Plan {
    fn none() -> Self {
        Plan { submit: None, relay: None, rest: Vec::new(), taken: Vec::new() }
    }
}

/// Which core a setting names: a number, or `auto` the `auto_from_end`-th
/// from the last of the `usable` ones. Off for anything else, and for a core
/// that is not usable (not there, outside the process's processors, or of the
/// slow kind where there are two).
fn pick(value: Option<&str>, usable: &[usize], auto_from_end: usize) -> Option<usize> {
    let value = value?.trim();
    if value.eq_ignore_ascii_case("auto") {
        usable.len().checked_sub(1 + auto_from_end).map(|i| usable[i])
    } else {
        value.parse::<usize>().ok().filter(|n| usable.contains(n))
    }
}

/// The place of each dedicated thread and what is left over. `fast` is the
/// CPU set ids of the fast kind of core (empty where all are alike) and
/// `allowed` the processors of group 0 the process may run on. At least four
/// logical processors must remain for the rest, or nothing is taken.
pub(crate) fn plan(cores: &[Core], fast: &[u32], allowed: usize, submit: Option<&str>, relay: Option<&str>) -> Plan {
    let usable: Vec<usize> = (0..cores.len())
        .filter(|&i| {
            let c = &cores[i];
            c.mask & allowed == c.mask && (fast.is_empty() || c.cpus.iter().all(|p| fast.contains(&p.1)))
        })
        .collect();
    let submit = pick(submit, &usable, 0);
    let relay = pick(relay, &usable, 1).filter(|r| Some(*r) != submit);
    let taken: Vec<usize> = submit.into_iter().chain(relay).collect();
    let rest: Vec<u32> =
        cores.iter().enumerate().filter(|(i, _)| !taken.contains(i)).flat_map(|(_, c)| c.cpus.iter().map(|p| p.1)).collect();
    if rest.len() < 4 {
        return Plan::none();
    }
    let pin = |core: usize| {
        // The lowest logical processor of the core: the first of its two.
        let (bit, cpu_set) = *cores[core].cpus.iter().min_by_key(|p| p.0).expect("a core has processors");
        Pinned { core, affinity: 1usize << bit, cpu_set }
    };
    let taken_ids = taken.iter().flat_map(|&i| cores[i].cpus.iter().map(|p| p.1)).collect();
    Plan { submit: submit.map(pin), relay: relay.map(pin), rest, taken: taken_ids }
}

/// The physical cores of group 0 (`GetLogicalProcessorInformationEx`), with
/// their CPU set ids (`GetSystemCpuSetInformation`, by logical processor).
pub(crate) fn cores() -> Vec<Core> {
    use windows_sys::Win32::System::SystemInformation::{
        GetLogicalProcessorInformationEx, GetSystemCpuSetInformation, RelationProcessorCore, SYSTEM_CPU_SET_INFORMATION,
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut bytes = 0u32;
    // SAFETY: a size query, then the call into a buffer of that size.
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut bytes) };
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
    // SAFETY: as above; the buffer holds `bytes` bytes, aligned for the records.
    let ok = unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, buffer.as_mut_ptr().cast(), &mut bytes) };
    let mut masks = Vec::new();
    let mut at = 0usize;
    // A record is at least 8 bytes of header; each says its own size.
    while ok != 0 && at + 8 <= bytes as usize {
        // SAFETY: a record inside the buffer.
        let info = unsafe { &*(buffer.as_ptr().cast::<u8>().add(at).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()) };
        if info.Size == 0 {
            break;
        }
        if info.Relationship == RelationProcessorCore {
            // SAFETY: the relationship says this is a processor record, with a group mask at least.
            let processor = unsafe { &info.Anonymous.Processor };
            if processor.GroupCount >= 1 && processor.GroupMask[0].Group == 0 {
                masks.push(processor.GroupMask[0].Mask);
            }
        }
        at += info.Size as usize;
    }
    let mut sets = Vec::new();
    let mut bytes = 0u32;
    // SAFETY: a size query, then the call into a buffer of that size.
    unsafe { GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut bytes, GetCurrentProcess(), 0) };
    let mut buffer = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
    // SAFETY: as above.
    let ok = unsafe { GetSystemCpuSetInformation(buffer.as_mut_ptr().cast(), bytes, &mut bytes, GetCurrentProcess(), 0) };
    let mut at = 0usize;
    while ok != 0 && at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= bytes as usize {
        // SAFETY: a record inside the buffer; each says its own size.
        let info = unsafe { &*(buffer.as_ptr().cast::<u8>().add(at).cast::<SYSTEM_CPU_SET_INFORMATION>()) };
        if info.Size == 0 {
            break;
        }
        // SAFETY: the record's type is CpuSet (the only one there is).
        let set = unsafe { &info.Anonymous.CpuSet };
        if set.Group == 0 {
            sets.push((u32::from(set.LogicalProcessorIndex), set.Id));
        }
        at += info.Size as usize;
    }
    masks
        .into_iter()
        .map(|mask| Core { mask, cpus: sets.iter().copied().filter(|(bit, _)| *bit < usize::BITS && (mask >> bit) & 1 == 1).collect() })
        .filter(|c| !c.cpus.is_empty())
        .collect()
}

/// The plan of this process, made on first use and applied then: the rest
/// of the process is moved off the dedicated cores.
fn decided() -> &'static Plan {
    static PLAN: std::sync::OnceLock<Plan> = std::sync::OnceLock::new();
    PLAN.get_or_init(|| {
        let submit = std::env::var("VICTORY_SUBMIT_CORE").ok();
        let relay = std::env::var("VICTORY_RELAY_CORE").ok();
        if submit.is_none() && relay.is_none() {
            return Plan::none();
        }
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessAffinityMask, SetProcessDefaultCpuSets};
        let (mut process, mut system) = (0usize, 0usize);
        // SAFETY: our own process and two places for the masks.
        let got = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process, &mut system) } != 0;
        let allowed = if got { process } else { usize::MAX };
        let cores = cores();
        let plan = plan(&cores, &crate::cores::fast_ids(), allowed, submit.as_deref(), relay.as_deref());
        if plan.submit.is_none() && plan.relay.is_none() {
            tracing::warn!(
                cores = cores.len(),
                ?submit,
                ?relay,
                id = "E-GPU-PLACEMENT-CORE-OWN-TAKEN-VICTORY",
                "no core of its own taken (VICTORY_SUBMIT_CORE / VICTORY_RELAY_CORE: not a core of this machine, not of the fast kind or outside the process's processors, or too few left)"
            );
            return plan;
        }
        // SAFETY: our own process and a list of the system's own set ids.
        let ok = unsafe { SetProcessDefaultCpuSets(GetCurrentProcess(), plan.rest.as_ptr(), plan.rest.len() as u32) };
        if ok == 0 {
            // Pinned threads beside a rest that still runs on their cores would
            // only be worse than before: the old behaviour is kept.
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                id = "E-GPU-PLACEMENT-REST-PROCESS-COULD-MOVED",
                "the rest of the process could not be moved off the dedicated cores; no core of its own taken"
            );
            return Plan::none();
        }
        let by = |p: &Option<Pinned>| p.as_ref().map(|p| (p.core, cores[p.core].cpus.iter().map(|c| c.0).collect::<Vec<_>>()));
        tracing::info!(
            submit = ?by(&plan.submit),
            relay = ?by(&plan.relay),
            rest = plan.rest.len(),
            "cores of their own (core number, logical processors; VICTORY_SUBMIT_CORE, VICTORY_RELAY_CORE)"
        );
        plan
    })
}

fn apply(what: &str, pinned: &Pinned) {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadAffinityMask, SetThreadPriority, SetThreadPriorityBoost, SetThreadSelectedCpuSets,
        THREAD_PRIORITY_HIGHEST,
    };
    // The selection the general ask (`cores`) gave leaves the dedicated cores
    // out; this thread's own is its processor, so that it and the affinity agree.
    // SAFETY: our own thread and one of the system's own set ids.
    let selected = unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), &pinned.cpu_set, 1) } != 0;
    // SAFETY: our own thread, and a mask of a processor of this machine.
    let pinned_ok = unsafe { SetThreadAffinityMask(GetCurrentThread(), pinned.affinity) } != 0;
    // Not on its core, a thread at the highest priority with no boost would
    // only take from the title's: it is left as it is then.
    let (priority, boost_off) = if pinned_ok {
        // SAFETY: our own thread.
        let priority = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) } != 0;
        // SAFETY: our own thread; TRUE turns the boost off.
        let boost_off = unsafe { SetThreadPriorityBoost(GetCurrentThread(), 1) } != 0;
        (priority, boost_off)
    } else {
        (false, false)
    };
    tracing::info!(
        what,
        core = pinned.core,
        affinity = format_args!("{:#x}", pinned.affinity),
        selected,
        pinned_ok,
        priority,
        boost_off,
        "the thread has a core of its own"
    );
}

/// CPU set ids of the dedicated cores (both processors of each), for the
/// threads of ours that choose their own processors to leave out.
pub(crate) fn taken() -> &'static [u32] {
    &decided().taken
}

/// Called at the start of the thread that prepares and sends submissions.
pub(crate) fn place_submit(what: &str) {
    if let Some(p) = &decided().submit {
        apply(what, p);
    }
}

/// Called at the start of the thread that lands flights.
pub(crate) fn place_relay(what: &str) {
    if let Some(p) = &decided().relay {
        apply(what, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eight_cores() -> Vec<Core> {
        (0..8u32)
            .map(|c| Core { mask: 3 << (2 * c), cpus: vec![(2 * c, 100 + 2 * c), (2 * c + 1, 101 + 2 * c)] })
            .collect()
    }

    #[test]
    fn a_core_of_its_own_leaves_both_its_processors_to_nobody() {
        let p = plan(&eight_cores(), &[], usize::MAX, Some("auto"), Some("auto"));
        assert_eq!(p.submit, Some(Pinned { core: 7, affinity: 1 << 14, cpu_set: 114 }));
        assert_eq!(p.relay, Some(Pinned { core: 6, affinity: 1 << 12, cpu_set: 112 }));
        assert_eq!(p.rest.len(), 12);
        assert!(!p.rest.contains(&114) && !p.rest.contains(&115) && !p.rest.contains(&112));
        assert_eq!(p.taken, [114, 115, 112, 113]);
        let n = plan(&eight_cores(), &[], usize::MAX, Some("2"), None);
        assert_eq!(n.submit.unwrap().affinity, 1 << 4);
        assert!(n.relay.is_none() && n.rest.len() == 14);
    }

    #[test]
    fn off_or_nonsense_takes_nothing_and_the_relay_never_shares() {
        let all = usize::MAX;
        assert_eq!(plan(&eight_cores(), &[], all, None, None).submit, None);
        assert_eq!(plan(&eight_cores(), &[], all, Some("9"), None).submit, None);
        assert_eq!(plan(&eight_cores(), &[], all, Some("x"), None).submit, None);
        assert_eq!(plan(&eight_cores(), &[], all, Some("3"), Some("3")).relay, None);
        assert_eq!(plan(&eight_cores()[..2], &[], all, Some("auto"), None).submit, None, "too few left");
    }

    #[test]
    fn only_a_fast_core_the_process_may_use_is_taken() {
        let cores = eight_cores();
        // The last two cores are of the slow kind.
        let fast: Vec<u32> = (0..12).map(|i| 100 + i).collect();
        let p = plan(&cores, &fast, usize::MAX, Some("auto"), Some("auto"));
        assert_eq!(p.submit.as_ref().map(|s| s.core), Some(5));
        assert_eq!(p.relay.as_ref().map(|s| s.core), Some(4));
        assert_eq!(p.taken, [110, 111, 108, 109]);
        assert_eq!(plan(&cores, &fast, usize::MAX, Some("7"), None).submit, None, "a slow core by number");
        // The process may not run on the last core.
        let allowed = (1usize << 14) - 1;
        assert_eq!(plan(&cores, &[], allowed, Some("auto"), None).submit.map(|s| s.core), Some(6));
        assert_eq!(plan(&cores, &[], allowed, Some("7"), None).submit, None);
    }

    #[test]
    fn this_machines_cores_are_found() {
        let cores = cores();
        assert!(!cores.is_empty());
        assert!(cores.iter().all(|c| c.mask.count_ones() as usize >= c.cpus.len()));
    }
}
