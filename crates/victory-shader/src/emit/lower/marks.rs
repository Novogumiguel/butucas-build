//! Store marks (`VICTORY_STORE_MARKS=1`): a program that stores to buffer views says which 64 KiB
//! pieces of the host's copies of title memory it wrote, so that the compare on the card (which
//! hashes every piece a flight may have written) can leave the others out.
//!
//! What a marked program does: after each store or atomic to a buffer view it writes a dword of 1
//! to the marks' buffer, at the number of the piece the store lies in
//! (`origin + ((skew + byte) >> 16)`, the host gives `origin` and `skew` per view when it binds).
//! A store that lies in two pieces marks both. A store out of its view is dropped by the card and
//! its mark may land on another piece, which only costs that piece a compare.
//!
//! When a program is marked: only if every store it can make is one of those, through a view whose
//! place in the host's copies the host can tell (a root view, or a table entry at a fixed place).
//! A program with any other store form (by address, typed or format stores, scalar stores, views
//! picked by a computed index or joined from several descriptors, a spilled user-data table, code
//! that does not decode) is translated as without the switch, byte for byte, and has no
//! [`USER_MARK_SLOT`] user-data dword: that is how the host knows it is not marked, and keeps its
//! flights declared for the compare as before.

use std::cell::Cell;

use super::{Lower, V};
use crate::emit::bitcode::{Attr, Bin, pred};
use crate::emit::shader::{USER_MARK_ORIGIN, USER_MARK_SLOT};
use crate::native::{NativeProgram, ResourceType, RootType};
use crate::resource::Source;

/// Whether programs are translated with marks (`VICTORY_STORE_MARKS=1`; off by default, read
/// once). The shader cache keys on it while it is on.
pub fn asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_STORE_MARKS").is_some_and(|v| v == "1"))
}

thread_local! {
    /// This thread is translating with marks.
    static ON: Cell<bool> = const { Cell::new(false) };
    /// A store of the program being translated has no mark: the program is not marked.
    static INCOMPLETE: Cell<bool> = const { Cell::new(false) };
}

fn on() -> bool {
    ON.get()
}

/// Runs `translate` with marks on, and says whether every store the program can make has its
/// mark.
pub(in crate::emit) fn with<R>(translate: impl FnOnce() -> R) -> (R, bool) {
    let before = (ON.replace(true), INCOMPLETE.replace(false));
    let result = translate();
    let complete = !INCOMPLETE.replace(before.1);
    ON.set(before.0);
    (result, complete)
}

fn incomplete() {
    INCOMPLETE.set(true);
}

/// Whether no instruction of `native` can store to a buffer but through a buffer instruction that
/// [`Lower::mark_written`] covers.
fn covered_code(native: &NativeProgram) -> bool {
    use crate::gfx10::{Encoding, decode};
    if crate::spill::is_spilled(native) {
        return false;
    }
    let Ok(code) = decode(&native.code) else {
        return false;
    };
    code.iter().all(|i| {
        // A whitelist: an encoding is allowed only where this file knows what it can write.
        let alu = matches!(
            i.encoding,
            Encoding::Sop1 | Encoding::Sop2 | Encoding::Sopk | Encoding::Sopc | Encoding::Sopp | Encoding::Vop1 | Encoding::Vop2 | Encoding::Vopc | Encoding::Vop3 | Encoding::Vop3p | Encoding::Vintrp | Encoding::Exp
        );
        let Some(name) = i.name() else {
            // (An instruction outside the table: it may be any.)
            return alu && i.encoding != Encoding::Exp;
        };
        let writes = name.contains("store") || name.contains("atomic");
        match i.encoding {
            // Buffer stores of dwords and below, and buffer atomics: marked by the lowering.
            Encoding::Mubuf => {
                !writes || (name.starts_with("buffer_store_") && !name.contains("format") && !name.contains("lds")) || name.starts_with("buffer_atomic_")
            }
            // Typed buffer stores, scalar stores and flat, global and scratch stores or atomics
            // reach memory the marks do not name.
            Encoding::Mtbuf | Encoding::Smem | Encoding::Flat | Encoding::Global | Encoding::Scratch => !writes,
            // LDS only; the forms that reach the global data share (counters, append, ordered
            // count, wave sync) are not marked.
            Encoding::Ds => !(name.contains("gds") || name.contains("gws") || name.contains("append") || name.contains("consume") || name.contains("ordered")),
            // Image stores and atomics write textures: an image descriptor is a texture's, and
            // no compared copy is a texture (copies are of buffers, `Shadow`); a typed buffer
            // goes through the Mtbuf and Mubuf forms above.
            Encoding::Mimg => true,
            Encoding::Sop1 => !matches!(name, "s_setpc_b64" | "s_swappc_b64"),
            _ => alu,
        }
    })
}

/// Called when the lowering of a program begins: a program with a store this file does not cover
/// is not marked.
pub(super) fn begin(native: &NativeProgram) {
    if on() && !covered_code(native) {
        incomplete();
    }
}

impl Lower<'_> {
    /// The place the host finds a view by (`slot`, `dword`) for the buffer descriptor `src`, if it
    /// can tell it: a table entry at a fixed place of a table, or a root view.
    fn mark_binding(&self, src: &Source) -> Option<(u8, u32)> {
        let layout = &self.x.native.layout;
        match src {
            Source::Loaded { .. } => {
                let (param, byte) = self.entry(src)?;
                let rp = *layout.get(param)?;
                let used = self.used_kind(src)?;
                (rp.root == RootType::Table && byte % 32 == 0 && used.kind == ResourceType::Uav && used.dwords == 4)
                    .then_some((rp.slot, byte / 4))
            }
            Source::Built { address, .. } => {
                let rp = *layout.get(address.param)?;
                let used = self.x.native.used.iter().find(|u| u.user_data == rp.user_data)?;
                (rp.root == RootType::Descriptor && used.kind == ResourceType::Uav).then_some((rp.slot, 0))
            }
            _ => None,
        }
    }

    /// A store or atomic of `bytes` bytes at byte `at` of the view `src` is made: marks the
    /// pieces it lies in (in the block being made, inside the store's guard). Without marks on,
    /// nothing.
    pub(super) fn mark_written(&mut self, src: &Source, at: V, bytes: u32) {
        if !on() {
            return;
        }
        let Some((slot, dword)) = self.mark_binding(src) else {
            incomplete();
            return;
        };
        let origin = self.host_word(RootType::Other(USER_MARK_ORIGIN), slot, dword);
        let skew = self.host_word(RootType::Other(USER_MARK_ORIGIN + 1), slot, dword);
        let view = self.host_word(RootType::Other(USER_MARK_SLOT), 0, 0);
        let c = self.cur;
        let handle = self.s.heap_handle(c, view, false, false, (11 | 0x1000, 0));
        let (iu, void) = (self.s.m.undef(self.s.t.i32), self.s.t.void);
        let one = self.s.m.i32(1);
        let (k16, k4) = (self.s.m.i32(16), self.s.m.i32(2));
        // The first byte's piece, and the last byte's when the store has more than a byte and
        // that is another piece (a branch, taken by the few stores that cross one).
        let piece_of = |l: &mut Self, end: V| {
            let c = l.cur;
            let in_piece = l.s.m.bin(c, Bin::Add, skew, end);
            let piece = l.s.m.bin(c, Bin::LShr, in_piece, k16);
            l.s.m.bin(c, Bin::Add, origin, piece)
        };
        let first = piece_of(self, at);
        let last = (bytes > 1).then(|| {
            let c = self.cur;
            let k = self.s.m.i32(bytes - 1);
            let end = self.s.m.bin(c, Bin::Add, at, k);
            piece_of(self, end)
        });
        let store = |l: &mut Self, number: V| {
            let c = l.cur;
            let byte = l.s.m.bin(c, Bin::Shl, number, k4);
            let mask = l.s.m.i8(1);
            let align = l.s.m.i32(4);
            let args = [handle, byte, iu, one, iu, iu, iu, mask, align];
            l.s.op(l.cur, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &args);
        };
        store(self, first);
        if let Some(last) = last {
            let c = self.cur;
            let crosses = self.s.m.cmp(c, pred::NE, first, last);
            let at = self.begin_guarded(Some(crosses));
            store(self, last);
            self.end_guarded(at, &[]);
        }
    }

    /// The byte of a view a store reaches, for [`Self::mark_written`]: `off`, past `index`
    /// elements of `stride` bytes (a stride of 1: the index is the byte). Nothing is made without
    /// marks.
    pub(super) fn mark_offset(&mut self, index: Option<V>, off: V, stride: u32) -> V {
        let Some(index) = index.filter(|_| on()) else {
            return off;
        };
        let c = self.cur;
        let scaled = if stride > 1 {
            let k = self.s.m.i32(stride);
            self.s.m.bin(c, Bin::Mul, index, k)
        } else {
            index
        };
        self.s.m.bin(c, Bin::Add, scaled, off)
    }

    /// A store this lowering has no mark for: the program is not marked.
    pub(super) fn mark_missing(&self) {
        if on() {
            incomplete();
        }
    }
}
