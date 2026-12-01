//! The exchange slots of two host waves that `VICTORY_SHADER_HOT` takes in turn ([`super::crate::emit::hot::TRAIL`]).

use super::{Lower, V};
use crate::emit::bitcode::Bin;

/// Whether the exchanges of two host waves take their slots in turn and leave the barrier that
/// ends each to `bitcode::opt::TRAIL` ([`crate::emit::hot::TRAIL`]). Not where barriers do not wait
/// (`VICTORY_GROUP_SYNC=0`: nothing stands between an exchange and the next).
pub(super) fn trail() -> bool {
    crate::emit::shader_hot() & crate::emit::hot::TRAIL != 0 && crate::emit::group_sync() != 0
}

impl Lower<'_> {
    /// With [`trail`]: the slots this exchange writes and reads, as `(color, offset)`, the
    /// offset being that of the second set from the first (the dwords of a console wave's
    /// pair, or of its two pairs when fused). The next exchange takes the other set.
    pub(super) fn next_slots(&mut self, fused: bool) -> (u8, u32) {
        let color = self.xcolor;
        if trail() {
            self.xcolor ^= 1;
        }
        (color, if fused { 4 } else { 2 })
    }

    /// The first dword of the slots of an exchange of `color` ([`Self::next_slots`]) in `at`.
    pub(super) fn slots_of(&mut self, at: usize, pair: V, color: u8, offset: u32) -> V {
        if color == 0 || !trail() {
            return pair;
        }
        let k = self.s.m.i32(offset);
        self.s.m.bin(at, Bin::Add, pair, k)
    }

    /// Notes that the barrier `b` only ends an exchange of `color` (nothing in `at` reads the
    /// slots after it), for `bitcode::opt::TRAIL`.
    pub(super) fn ends_exchange(&mut self, b: V, color: u8) {
        if trail() {
            self.s.m.mark_exchange(b, crate::emit::bitcode::Exchange::Ends(color));
        }
    }

    /// Notes that the store just made writes the slots of an exchange of `color`.
    pub(super) fn writes_exchange(&mut self, color: u8) {
        if trail() {
            let store = self.s.m.last_inst();
            self.s.m.mark_exchange(store, crate::emit::bitcode::Exchange::Writes(color));
        }
    }
}
