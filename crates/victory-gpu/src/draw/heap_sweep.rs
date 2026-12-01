//! Incremental bounding spans for the buffer views of one descriptor heap.
//!
//! Adapted from ProjectLeonida/mandy d367675c705c758f731ae9eb603839a4ebb2283c,
//! GPL-3.0-or-later. The index keeps CPU metadata and references to host copies;
//! it neither reads title bytes nor moves data to or from the card. The parent
//! holds HostHeap::buffer_sweep while updating slots and deriving refreshes.
use super::{HEAP_ROUND, HeapRanges};
use crate::host::ByCopy;
use std::sync::Arc;

type Span<T> = (Arc<T>, u64, u64);
const PARTS: usize = HEAP_ROUND as usize;

fn copy_key<T>(copy: &Arc<T>) -> usize {
    Arc::as_ptr(copy) as usize
}

/// Both backends describe the same observed slots. Keeping the index boxed
/// leaves the default path's per-heap state small.
pub(super) enum Sweep<T> {
    Legacy(HeapRanges<Arc<T>>),
    Indexed(Box<IndexedSweep<T>>),
}

impl<T> Default for Sweep<T> {
    fn default() -> Self {
        Self::new(false)
    }
}

impl<T> Sweep<T> {
    pub(super) fn new(indexed: bool) -> Self {
        if indexed {
            Self::Indexed(Box::default())
        } else {
            Self::Legacy(HeapRanges(Vec::new()))
        }
    }

    pub(super) fn is_indexed(&self) -> bool {
        matches!(self, Self::Indexed(_))
    }

    /// Transfer exactly the slots already observed, including work made by a
    /// partial warm pass. This does not reread descriptors, reset verdicts,
    /// change the round, or invalidate a still-valid refresh cache.
    pub(super) fn select(&mut self, indexed: bool) {
        if self.is_indexed() == indexed {
            return;
        }
        let slots = self.slot_len();
        let old = std::mem::replace(self, Self::new(indexed));
        match old {
            Self::Legacy(mut ranges) => {
                for (slot, range) in ranges.0.iter_mut().enumerate() {
                    if let Some(range) = range.take() {
                        self.set(slot as u32, Some(range));
                    }
                }
            }
            Self::Indexed(mut sweep) => {
                sweep.take_slots(|slot, range| self.set(slot, Some(range)));
            }
        }
        // A vacant trailing slot must not change the part's iteration bounds.
        match self {
            Self::Legacy(ranges) => ranges.0.resize_with(slots, || None),
            Self::Indexed(sweep) => sweep.slot_len = slots,
        }
    }

    pub(super) fn clear(&mut self) {
        match self {
            Self::Legacy(ranges) => ranges.0.clear(),
            Self::Indexed(sweep) => sweep.clear(),
        }
    }

    pub(super) fn slot_len(&self) -> usize {
        match self {
            Self::Legacy(ranges) => ranges.0.len(),
            Self::Indexed(sweep) => sweep.slot_len,
        }
    }

    pub(super) fn get(&self, slot: u32) -> Option<(&Arc<T>, u64, u64)> {
        match self {
            Self::Legacy(ranges) => {
                ranges.0.get(slot as usize)?.as_ref().map(|(owner, from, to)| (owner, *from, *to))
            }
            Self::Indexed(sweep) => sweep.get(slot),
        }
    }

    pub(super) fn set(&mut self, slot: u32, range: Option<Span<T>>) {
        match self {
            Self::Legacy(ranges) => ranges.set(slot, range),
            Self::Indexed(sweep) => sweep.set(slot, range),
        }
    }

    pub(super) fn forget_part(&mut self, part: u32, parts: u32) {
        debug_assert_eq!(parts as usize, PARTS);
        match self {
            Self::Legacy(ranges) => ranges.forget_part(part, parts),
            Self::Indexed(sweep) => sweep.forget_part(part),
        }
    }

    /// Complete a part's removals before publishing any aggregate.
    pub(super) fn finish(&mut self) {
        if let Self::Indexed(sweep) = self {
            sweep.finish();
        }
    }

    pub(super) fn legacy(&self) -> Option<&HeapRanges<Arc<T>>> {
        match self {
            Self::Legacy(ranges) => Some(ranges),
            Self::Indexed(_) => None,
        }
    }

    pub(super) fn indexed(&self) -> Option<&IndexedSweep<T>> {
        match self {
            Self::Legacy(_) => None,
            Self::Indexed(sweep) => Some(sweep),
        }
    }
}

const NONE: u32 = u32::MAX;
// A slot is either vacant (0) or contains a member index plus one. The top
// bit marks a slot that was seen in the part we are currently looking at.
const SEEN: u32 = 1 << 31;

#[derive(Default)]
struct Part {
    slots: Vec<u32>,
    revisiting: bool,
}

#[derive(Clone, Copy)]
struct Member {
    copy: u32,
    previous: u32,
    next: u32,
    from: u64,
    to: u64,
}

struct CopySpan<T> {
    span: Span<T>,
    head: u32,
    low_count: u32,
    high_count: u32,
    dirty: bool,
}

impl<T> CopySpan<T> {
    fn include(&mut self, from: u64, to: u64) {
        if self.dirty {
            return;
        }
        if from < self.span.1 {
            self.span.1 = from;
            self.low_count = 0;
        }
        if self.span.2 < to {
            self.span.2 = to;
            self.high_count = 0;
        }
        self.low_count += u32::from(from == self.span.1);
        self.high_count += u32::from(to == self.span.2);
    }

    fn exclude(&mut self, from: u64, to: u64) {
        if self.dirty {
            return;
        }
        self.low_count -= u32::from(from == self.span.1);
        self.high_count -= u32::from(to == self.span.2);
        self.dirty = self.low_count == 0 || self.high_count == 0;
    }
}

/// Slots contain only compact membership indices. Each live copy owns one
/// reference, and its members form a list so losing a unique endpoint only
/// revisits the slots of that copy. Indices are reused after unlinking.
pub(super) struct IndexedSweep<T> {
    parts: [Part; PARTS],
    members: Vec<Member>,
    vacant_members: Vec<u32>,
    copies: Vec<Option<CopySpan<T>>>,
    vacant_copies: Vec<u32>,
    by_copy: ByCopy<u32>,
    views: u32,
    slot_len: usize,
}

impl<T> Default for IndexedSweep<T> {
    fn default() -> Self {
        Self {
            parts: std::array::from_fn(|_| Part::default()),
            members: Vec::new(),
            vacant_members: Vec::new(),
            copies: Vec::new(),
            vacant_copies: Vec::new(),
            by_copy: ByCopy::default(),
            views: 0,
            slot_len: 0,
        }
    }
}

impl<T> IndexedSweep<T> {
    pub(super) fn clear(&mut self) {
        for part in &mut self.parts {
            part.slots.clear();
            part.revisiting = false;
        }
        self.members.clear();
        self.vacant_members.clear();
        self.copies.clear();
        self.vacant_copies.clear();
        self.by_copy.clear();
        self.views = 0;
        self.slot_len = 0;
    }

    /// Retain the old memberships until the part is read again. At the end
    /// of the pass, remove precisely the ones that were not seen anew.
    pub(super) fn forget_part(&mut self, part: u32) {
        let part = &mut self.parts[part as usize];
        if part.revisiting {
            for slot in &mut part.slots {
                *slot &= !SEEN;
            }
        }
        part.revisiting = true;
    }

    pub(super) fn set(&mut self, slot: u32, range: Option<Span<T>>) {
        let p = slot as usize % PARTS;
        let at = slot as usize / PARTS;
        let mark = if self.parts[p].revisiting { SEEN } else { 0 };
        if range.is_some() {
            self.slot_len = self.slot_len.max(slot as usize + 1);
        }
        let old = self.parts[p].slots.get(at).copied().unwrap_or(0) & !SEEN;
        let Some((owner, from, to)) = range else {
            if old != 0 {
                self.parts[p].slots[at] = 0;
                self.unlink(old - 1);
            }
            return;
        };

        if old != 0 {
            let member = &mut self.members[(old - 1) as usize];
            let copy = self.copies[member.copy as usize].as_mut().unwrap();
            if std::sync::Arc::ptr_eq(&copy.span.0, &owner) {
                if (member.from, member.to) != (from, to) {
                    copy.exclude(member.from, member.to);
                    (member.from, member.to) = (from, to);
                    copy.include(from, to);
                }
                self.parts[p].slots[at] = old | mark;
                return;
            }
            self.unlink(old - 1);
        }
        let member = self.link(owner, from, to);
        let slots = &mut self.parts[p].slots;
        if slots.len() <= at {
            slots.resize(at + 1, 0);
        }
        slots[at] = (member + 1) | mark;
    }

    /// Match the legacy slot view while a part is being reread: an old member
    /// not seen again is absent even though its storage is retained until finish.
    fn get(&self, slot: u32) -> Option<(&Arc<T>, u64, u64)> {
        let part = &self.parts[slot as usize % PARTS];
        let stored = *part.slots.get(slot as usize / PARTS)?;
        if stored == 0 || (part.revisiting && stored & SEEN == 0) {
            return None;
        }
        let member = &self.members[((stored & !SEEN) - 1) as usize];
        let copy = self.copies[member.copy as usize].as_ref().expect("live member has a copy");
        Some((&copy.span.0, member.from, member.to))
    }

    fn link(&mut self, owner: std::sync::Arc<T>, from: u64, to: u64) -> u32 {
        let copies = &mut self.copies;
        let vacant = &mut self.vacant_copies;
        let copy = *self.by_copy.entry(copy_key(&owner)).or_insert_with(|| {
            let new = CopySpan {
                span: (owner, u64::MAX, 0),
                head: NONE,
                low_count: 0,
                high_count: 0,
                dirty: false,
            };
            if let Some(id) = vacant.pop() {
                copies[id as usize] = Some(new);
                id
            } else {
                let id = u32::try_from(copies.len()).expect("too many heap buffer copies");
                copies.push(Some(new));
                id
            }
        });
        let span = copies[copy as usize].as_mut().unwrap();
        let node = Member {
            copy,
            previous: NONE,
            next: span.head,
            from,
            to,
        };
        let index = if let Some(index) = self.vacant_members.pop() {
            self.members[index as usize] = node;
            index
        } else {
            let index = u32::try_from(self.members.len()).expect("too many heap views");
            assert!(index < SEEN - 1, "too many addressable heap views");
            self.members.push(node);
            index
        };
        if span.head != NONE {
            self.members[span.head as usize].previous = index;
        }
        span.head = index;
        span.include(from, to);
        self.views += 1;
        index
    }

    fn unlink(&mut self, index: u32) {
        let member = self.members[index as usize];
        let slot = &mut self.copies[member.copy as usize];
        let copy = slot.as_mut().unwrap();
        if member.previous == NONE {
            copy.head = member.next;
        } else {
            self.members[member.previous as usize].next = member.next;
        }
        if member.next != NONE {
            self.members[member.next as usize].previous = member.previous;
        }
        if copy.head == NONE {
            self.by_copy.remove(&copy_key(&copy.span.0));
            *slot = None;
            self.vacant_copies.push(member.copy);
        } else {
            copy.exclude(member.from, member.to);
        }
        self.vacant_members.push(index);
        self.views -= 1;
    }

    /// Reconstruct the observed slots for a diagnostic switch of backends.
    /// Finish a partially revisited part first so removed views stay absent.
    fn take_slots(&mut self, mut visit: impl FnMut(u32, Span<T>)) {
        self.finish();
        for (part_index, part) in self.parts.iter().enumerate() {
            for (row, &slot) in part.slots.iter().enumerate().filter(|(_, slot)| **slot != 0) {
                let member = &self.members[(slot - 1) as usize];
                let copy = self.copies[member.copy as usize].as_ref().expect("live member has a copy");
                visit((row * PARTS + part_index) as u32, (copy.span.0.clone(), member.from, member.to));
            }
        }
    }

    pub(super) fn finish(&mut self) {
        for p in 0..PARTS {
            if !std::mem::take(&mut self.parts[p].revisiting) {
                continue;
            }
            for at in 0..self.parts[p].slots.len() {
                let slot = &mut self.parts[p].slots[at];
                if *slot & SEEN != 0 {
                    *slot &= !SEEN;
                } else if *slot != 0 {
                    let member = std::mem::take(slot) - 1;
                    self.unlink(member);
                }
            }
        }
        for copy in self.copies.iter_mut().flatten() {
            if !copy.dirty {
                continue;
            }
            (copy.span.1, copy.span.2) = (u64::MAX, 0);
            (copy.low_count, copy.high_count, copy.dirty) = (0, 0, false);
            let mut index = copy.head;
            while index != NONE {
                let member = self.members[index as usize];
                copy.include(member.from, member.to);
                index = member.next;
            }
        }
    }

    pub(super) fn views(&self) -> u32 {
        self.views
    }

    pub(super) fn len(&self) -> usize {
        self.by_copy.len()
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Span<T>> {
        self.copies.iter().flatten().map(|copy| &copy.span)
    }

}
