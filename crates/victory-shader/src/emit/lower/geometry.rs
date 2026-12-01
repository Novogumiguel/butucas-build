//! Geometry programs: the console's legacy geometry stage, run on the host as a geometry shader.
//!
//! The console runs the vertex shader as an export stage that leaves each vertex in LDS (the
//! ES-to-GS ring) and the geometry program once per primitive, one primitive to a lane. The
//! program reads its vertices from that ring, writes each vertex it emits to a second area of
//! LDS (the GS-to-VS ring) and sends `GS_OP_EMIT` to make it a vertex of the output strip,
//! `GS_OP_CUT` to end the strip. The host has neither ring, so the two are mapped here:
//!
//! * Ring in: the hardware hands the program the offsets of its vertices (v0 and v1, two to a
//!   dword), the program adds an immediate and reads. The offsets are ours: vertex n of the
//!   primitive sits at [`ITEM_DWORDS`] times n, whatever the vertex stage's real item size, so
//!   the vertex of a read is its address divided by [`ITEM_DWORDS`] and what it reads is the
//!   immediate: dword d of an item is channel d % 4 of the vertex shader output in register
//!   d / 4 (the export program that comes with the vertex program in the same container stores
//!   its outputs in register order, four dwords each: the position at 0 and the first parameter
//!   at 16 bytes). That is `loadInput` of the input signature at a vertex index.
//! * Ring out: the compiler writes vertex n of the program at a fixed place in its lane's area,
//!   n times the item size (four dwords per register of the output signature) from its start,
//!   each channel at four times its register's number plus its column, then sends the message.
//!   `gs_finish` refuses a program with a write that does not fit that. A write goes
//!   to a table by item and dword, and the n-th message stores that item's dwords with
//!   `storeOutput` and emits. The place the area starts at is the hardware's (it comes through a
//!   table whose address the title does not set) and is never read.
//!
//! Only programs without branches are lowered: the n-th message is then the n-th in the code.

use super::*;

/// Dwords between the items of two vertices of the ring as the program sees it. It must exceed
/// the item size of any vertex stage (32 registers of four dwords at the most) so that an
/// address, with an immediate under that, names one vertex.
const ITEM_DWORDS: u32 = 512;
/// `ITEM_DWORDS` times four bytes, as a shift.
const ITEM_SHIFT: u32 = 11;

/// `s_sendmsg` ids and operations of a geometry program.
const MSG_GS: u16 = 2;
const OP_CUT: u16 = 1;
const OP_EMIT: u16 = 2;
const OP_EMIT_CUT: u16 = 3;

/// The scalars a geometry shader may emit per invocation (vertices times output components).
pub(super) const MAX_SCALARS: u32 = 1024;

/// What lowering has seen of the geometry program's rings.
#[derive(Default)]
pub(super) struct State {
    /// What the program wrote to the output ring, by dword from the start of the area.
    ring: HashMap<u32, V>,
    /// The register that addresses the output ring: every write goes through one value.
    base: Option<Value>,
    /// Vertices emitted so far, in the code's order.
    emitted: u32,
}

/// The message of an `s_sendmsg`: its id, operation and stream.
fn message(imm: u16) -> (u16, u16, u16) {
    (imm & 0xF, imm >> 4 & 3, imm >> 8 & 3)
}

/// The vertices the program emits at most, if it can be run as a host geometry shader.
pub(super) fn max_vertices(p: &Program) -> Result<u32, Why> {
    if p.blocks.len() != 1 {
        return Err("a geometry program with branches");
    }
    let mut n = 0;
    for inst in &p.blocks[0].insts {
        if let Fields::Sopp { imm } = &inst.fields
            && inst.name() == "s_sendmsg"
            && let (MSG_GS, op, stream) = message(*imm)
        {
            if stream != 0 {
                return Err("a geometry stream but the first");
            }
            n += u32::from(matches!(op, OP_EMIT | OP_EMIT_CUT));
        }
    }
    Ok(n)
}

impl Lower<'_> {
    /// The offsets of the vertices in v0 (vertices 0 and 1) and v1 (2 and 3).
    pub(super) fn gs_offsets(&mut self, k: u8) -> Val {
        let [lo, hi] = [2 * k, 2 * k + 1].map(|n| u32::from(n) * ITEM_DWORDS);
        Val::I32(self.s.m.i32(lo | hi << 16))
    }

    /// A read of the vertex ring: `loadInput` of each dword read.
    pub(super) fn gs_read(&mut self, inst: &Inst, b: usize, i: usize) -> Result<(), Why> {
        let Fields::Ds {
            dst,
            addr,
            offset0,
            offset1,
            ..
        } = &inst.fields
        else {
            unreachable!()
        };
        let name = inst.name();
        let guard = self.guard(b, i)?;
        let (Some(Operand::Vector { reg: dst, .. }), Some(addr)) = (dst, addr) else {
            return Err("a ring read without a register");
        };
        let offsets: Vec<u32> = match name {
            "ds_read_b32" => vec![u32::from(*offset0) | u32::from(*offset1) << 8],
            "ds_read2_b32" => vec![4 * u32::from(*offset0), 4 * u32::from(*offset1)],
            _ => return Err("a ring read of this width"),
        };
        let a = self.vgprs(inst, addr, 1)?[0];
        let vertex = {
            let k = self.s.m.i32(ITEM_SHIFT);
            self.s.m.bin(self.cur, Bin::LShr, a, k)
        };
        for (n, offset) in offsets.into_iter().enumerate() {
            if offset % 4 != 0 {
                return Err("a ring read off a dword");
            }
            let dword = offset / 4;
            let (row, channel) = (dword / 4, (dword % 4) as u8);
            let Some((id, col)) = u8::try_from(row).ok().and_then(|r| self.find_input(r, channel))
            else {
                return Err("a ring read of a register the input signature lacks");
            };
            let x = self.load_vertex_input(id, col, vertex)?;
            self.write(inst, Reg::V(dst + n as u8), x, guard);
        }
        Ok(())
    }

    /// Channel `col` of input `id` at vertex number `vertex` of the primitive, as dword bits.
    fn load_vertex_input(&mut self, id: usize, col: u8, vertex: V) -> Result<V, Why> {
        let e = &mut self.s.inputs[id];
        if e.half {
            return Err("a 16-bit ring input");
        }
        e.usage |= 1 << col;
        let float = e.comp == 9;
        let (ty, suffix) = if float {
            (self.s.t.f32, ".f32")
        } else {
            (self.s.t.i32, ".i32")
        };
        let c = self.cur;
        let args = [
            self.s.m.i32(id as u32),
            self.s.m.i32(0),
            self.s.m.i8(col),
            vertex,
        ];
        let v = self.s.op(c, &format!("loadInput{suffix}"), Attr::ReadNone, ty, 4, &args);
        Ok(if float { self.as_int(v) } else { v })
    }

    /// A write to the output ring: kept for the message that makes it a vertex.
    pub(super) fn gs_write(&mut self, inst: &Inst) -> Result<(), Why> {
        let Fields::Ds {
            addr,
            data,
            offset0,
            offset1,
            ..
        } = &inst.fields
        else {
            unreachable!()
        };
        let Some(Operand::Vector { reg, .. }) = addr else {
            return Err("a ring write without an address");
        };
        let base = inst.read(Reg::V(*reg)).ok_or("a ring write without an address")?;
        if *self.gs.base.get_or_insert(base) != base {
            return Err("ring writes through more than one address");
        }
        // (the address itself is the hardware's: where the lane's area lies)
        let offsets: Vec<u32> = match inst.name() {
            "ds_write_b32" => vec![u32::from(*offset0) | u32::from(*offset1) << 8],
            "ds_write2_b32" => vec![4 * u32::from(*offset0), 4 * u32::from(*offset1)],
            _ => return Err("a ring write of this width"),
        };
        for (n, offset) in offsets.into_iter().enumerate() {
            if offset % 4 != 0 {
                return Err("a ring write off a dword");
            }
            let x = self.vgprs(inst, data.get(n).ok_or("a ring write without data")?, 1)?[0];
            self.gs.ring.insert(offset / 4, x);
        }
        Ok(())
    }

    /// The ring writes all land on a channel of the output signature of a vertex the program
    /// emits: the layout above is the compiler's if nothing falls outside it.
    pub(super) fn gs_finish(&self) -> Result<(), Why> {
        let item = self.gs_item();
        let max = self.s.geometry.map_or(0, |g| g.max_vertices);
        if item == 0 {
            return Err("a geometry program without outputs");
        }
        if self.gs.emitted != max {
            return Err("a geometry program whose messages the lowering did not all see");
        }
        for &dword in self.gs.ring.keys() {
            let (row, channel) = (dword % item / 4, dword % 4);
            let named = self.s.outputs.iter().any(|e| {
                e.row == Some(row) && (e.col..e.col + e.cols).contains(&(channel as u8))
            });
            if dword >= item * max || !named {
                return Err("a ring write outside the output signature");
            }
        }
        Ok(())
    }

    /// Dwords of one vertex in the output ring: four to a register of the output signature.
    fn gs_item(&self) -> u32 {
        4 * self.s.outputs.iter().filter_map(|e| e.row).map(|r| r + 1).max().unwrap_or(0)
    }

    /// `s_sendmsg`: a vertex emitted, the strip ended, or nothing the host has.
    pub(super) fn gs_message(&mut self, imm: u16, b: usize, i: usize) -> Result<(), Why> {
        let (msg, op, _) = message(imm);
        // GS_DONE (id 3) ends the program's use of the ring.
        if msg != MSG_GS {
            return Ok(());
        }
        let guard = self.guard(b, i)?;
        let at = self.begin_guarded(guard);
        let void = self.s.t.void;
        let stream = self.s.m.i8(0);
        if matches!(op, OP_EMIT | OP_EMIT_CUT) {
            let item = self.gs_item();
            let first = self.gs.emitted * item;
            self.gs.emitted += 1;
            for id in 0..self.s.outputs.len() {
                let e = &self.s.outputs[id];
                let (row, col0, cols, float) = (e.row.ok_or("an output without a register")?, e.col, e.cols, e.comp == 9);
                for col in 0..cols {
                    // (a channel the program never wrote reads as zero)
                    let x = match self.gs.ring.get(&(first + 4 * row + u32::from(col0 + col))) {
                        Some(&x) => x,
                        None => self.s.m.i32(0),
                    };
                    let (x, name) = if float {
                        (self.as_float(x), "storeOutput.f32")
                    } else {
                        (x, "storeOutput.i32")
                    };
                    let args = [self.s.m.i32(id as u32), self.s.m.i32(0), self.s.m.i8(col), x];
                    self.s.op(self.cur, name, Attr::NoUnwind, void, 5, &args);
                }
                self.s.outputs[id].usage = (1 << cols) - 1;
            }
            self.s.op(self.cur, "emitStream", Attr::NoUnwind, void, 97, &[stream]);
        }
        if matches!(op, OP_CUT | OP_EMIT_CUT) {
            self.s.op(self.cur, "cutStream", Attr::NoUnwind, void, 98, &[stream]);
        }
        self.end_guarded(at, &[]);
        Ok(())
    }
}
