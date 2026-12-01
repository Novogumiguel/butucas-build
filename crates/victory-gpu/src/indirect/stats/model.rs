//! CPU bookkeeping shared by the native probe and its lifecycle tests.

#[derive(Clone, Copy, Debug)]
pub(crate) enum Operation {
    Direct(u32),
    Indirect {
        records: u32,
        counted: bool,
        merged: bool,
    },
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Calls {
    pub physical: u64,
    pub direct: u64,
    pub indirect: u64,
    pub merged: u64,
    pub counted: u64,
    pub requested_records: u64,
    pub direct_groups: u64,
}

impl Calls {
    pub fn add(&mut self, operation: Operation) {
        self.physical += 1;
        match operation {
            Operation::Direct(groups) => {
                self.direct += 1;
                self.direct_groups += u64::from(groups);
            }
            Operation::Indirect {
                records,
                counted,
                merged,
            } => {
                self.indirect += 1;
                self.merged += u64::from(merged);
                self.counted += u64::from(counted);
                self.requested_records += u64::from(records);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Slots {
    next: u32,
    free: Vec<u32>,
    pub live: u32,
    pub peak: u32,
}

impl Slots {
    pub const fn new() -> Self {
        Self {
            next: 0,
            free: Vec::new(),
            live: 0,
            peak: 0,
        }
    }

    pub fn take(&mut self, limit: u32) -> Option<u32> {
        let slot = if let Some(slot) = self.free.pop() {
            slot
        } else if self.next < limit {
            let slot = self.next;
            self.next += 1;
            slot
        } else {
            return None;
        };
        self.live += 1;
        self.peak = self.peak.max(self.live);
        Some(slot)
    }

    pub fn release(&mut self, slots: impl IntoIterator<Item = u32>) {
        for slot in slots {
            debug_assert!(slot < self.next && self.live > 0);
            self.free.push(slot);
            self.live -= 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Receipt {
    pub execution: u64,
    pub missing_executions: u64,
    pub reused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Landing {
    Nothing,
    Waiting,
    Gap(&'static str),
    Read(Receipt),
}

#[derive(Default)]
pub(super) struct Progress {
    pub submitted: u64,
    pub reported: u64,
    pub domain: usize,
    pub last_fence: u64,
    pub invalid: bool,
}

impl Progress {
    pub fn submit(&mut self, domain: usize, fence: u64) {
        if self.submitted != 0 && (self.domain != domain || fence < self.last_fence) {
            self.invalid = true;
        }
        self.domain = domain;
        self.last_fence = fence;
        self.submitted += 1;
    }

    /// Called with the recording lock held, as are submit and the ensuing Map.
    pub fn landing(&mut self, domain: usize, complete: u64) -> Landing {
        if self.submitted == self.reported {
            return Landing::Nothing;
        }
        if complete == u64::MAX {
            self.invalid = true;
            return Landing::Gap("device_removed");
        }
        if self.invalid || self.domain != domain {
            self.invalid = true;
            return Landing::Gap("retirement_domain_changed");
        }
        if complete < self.last_fence {
            return Landing::Waiting;
        }
        Landing::Read(Receipt {
            execution: self.submitted,
            missing_executions: self.submitted - self.reported - 1,
            reused: self.submitted > 1,
        })
    }

    pub fn acknowledge(&mut self) {
        self.reported = self.submitted;
    }

    /// Reporting does not release a slot: this is consulted only at discard.
    pub fn releasable(&self, complete: u64) -> bool {
        self.submitted == 0
            || (!self.invalid && complete != u64::MAX && complete >= self.last_fence)
    }
}

/// Resolving an uninitialized or unfinished query is invalid. Adjacent slots
/// may be batched only after the recording has supplied both Begin and End.
pub(super) fn resolve_ranges(slots: impl IntoIterator<Item = (u32, bool)>) -> Vec<(u32, u32)> {
    let mut complete: Vec<_> = slots
        .into_iter()
        .filter_map(|(slot, ended)| ended.then_some(slot))
        .collect();
    complete.sort_unstable();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for slot in complete {
        if let Some((first, count)) = ranges.last_mut()
            && *first + *count == slot
        {
            *count += 1;
        } else {
            ranges.push((slot, 1));
        }
    }
    ranges
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct Totals {
    pub words: [u64; 14],
    pub queries: u64,
    pub overflow: bool,
}

impl Totals {
    pub fn add(&mut self, words: [u64; 14]) {
        for (sum, value) in self.words.iter_mut().zip(words) {
            match sum.checked_add(value) {
                Some(value) => *sum = value,
                None => {
                    *sum = u64::MAX;
                    self.overflow = true;
                }
            }
        }
        self.queries += 1;
    }
}
