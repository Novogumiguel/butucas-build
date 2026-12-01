//! `VICTORY_SHADER_PACK16=1`: the 16-bit scalar packs and the pixel system input that
//! used to fail translation (`s_pack_*_b32_b16`, POS_FIXED_PT).
//!
//! Layouts from public sources only (Mesa `aco_optimizer.cpp` for the packs, Mesa
//! `ac_nir_lower_intrinsics_to_args.c` for the inputs): the result of a pack is `D[15:0]`
//! from S0 and `D[31:16]` from S1; POS_FIXED_PT is x in the low 16 bits and y in the high 16
//! bits (integer pixel coordinates).
//!
//! ANCILLARY stays refused, with or without the switch: it carries the variable-rate-shading
//! rates (bits 2-5), the sample id (bits 8-11) and the layer id (bits 16 and up). The
//! translator does not see the pipeline's sample count (the title's `SampleDesc` is passed
//! through to the host pipeline unchanged), so a constant would be wrong for a multisampled
//! pipeline, and the layer would need SV_RenderTargetArrayIndex, which is not wired.

use super::{Lower, SigElement, V, Val};
use crate::emit::bitcode::{Bin, Cast};
use crate::io::Input;

impl Lower<'_> {
    /// `s_pack_{ll,lh,hh}_b32_b16` on two scalar dwords, all scalar integer ops in `c`.
    /// LL: low half of both sources; LH: low half of S0, high half of S1; HH: high halves.
    pub(super) fn pack_halves(&mut self, c: usize, name: &str, a: V, b: V) -> V {
        let low = self.s.m.i32(0xFFFF);
        let high = self.s.m.i32(0xFFFF_0000);
        let k16 = self.s.m.i32(16);
        let lo = if name == "s_pack_hh_b32_b16" {
            self.s.m.bin(c, Bin::LShr, a, k16)
        } else {
            self.s.m.bin(c, Bin::And, a, low)
        };
        let hi = if name == "s_pack_ll_b32_b16" {
            let masked = self.s.m.bin(c, Bin::And, b, low);
            self.s.m.bin(c, Bin::Shl, masked, k16)
        } else {
            self.s.m.bin(c, Bin::And, b, high)
        };
        self.s.m.bin(c, Bin::Or, lo, hi)
    }

    /// The pixel signature's SV_Position, added when it has none. A program made from pieces
    /// declares the position only when its packet enables the position VGPRs (input address
    /// bits 8-11), and one that enables POS_FIXED_PT alone (`SPI_PS_INPUT_ADDR` 0x8002 in the
    /// logs) would find no row to read: the console's rasteriser hands the integer position
    /// over without a row, and the host needs the system value declared. The row follows the
    /// others, as the vertex and instance ids' do; the mode is the one `emit` gives a position
    /// (centroid, with a conservative depth output, as there).
    fn declare_position(&mut self) {
        if self.s.inputs.iter().any(|e| e.kind == 3) {
            return;
        }
        let row = self.s.inputs.iter().filter_map(|e| e.row).map(|r| r + 1).max().unwrap_or(0);
        let conservative = self.s.outputs.iter().any(|e| matches!(e.kind, 18 | 19));
        self.s.inputs.push(SigElement {
            name: "SV_Position".into(),
            index: 0,
            kind: 3,
            comp: 9,
            interp: if conservative { 5 } else { 4 },
            row: Some(row),
            col: 0,
            cols: 4,
            usage: 0,
            half: false,
            norm: 0,
        });
    }

    /// POS_FIXED_PT (an SV_Position element of the signature, added by [`Self::declare_position`] when missing): `(uint)SV_Position.x | (uint)SV_Position.y << 16`. Pixel positions are
    /// not negative, so the truncating float-to-uint is the floor.
    pub(super) fn fixed_position(&mut self) -> Val {
        self.declare_position();
        let entry = self.s.entry;
        let mut parts = [None; 2];
        for (c, slot) in parts.iter_mut().enumerate() {
            match self.input(Input::Position(c as u8)) {
                Val::I32(bits) => {
                    let f = self.s.m.cast(entry, Cast::Bitcast, bits, self.s.t.f32);
                    *slot = Some(self.s.m.cast(entry, Cast::FpToUi, f, self.s.t.i32));
                }
                other => return other,
            }
        }
        let [Some(x), Some(y)] = parts else {
            unreachable!()
        };
        let k16 = self.s.m.i32(16);
        let y = self.s.m.bin(entry, Bin::Shl, y, k16);
        Val::I32(self.s.m.bin(entry, Bin::Or, x, y))
    }
}
