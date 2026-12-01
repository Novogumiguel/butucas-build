//! The joint form of a lane branch the paired form cannot serialise (`VICTORY_PAIRED_LANES`).
//!
//! A region that holds wave operations, loops, or both reads and writes of memory cannot run
//! bank 0 and then bank 1 ([`super`] says why). Here both banks run it together, the way the
//! console's execution mask does: every block of the region is made once, in an order where each
//! block follows the blocks that lead to it, and each bank has a mask per block (the lanes of
//! that bank that reach the block, from the masks of the edges into it). What a lane that is not
//! in the mask must not do is held back:
//! - writes and atomics run behind a branch on the mask of their bank;
//! - a wave operation sees only the lanes of the masks: the operand of a sum or a minimum is the
//!   operation's identity outside them, a ballot or a vote takes the mask in, the first lane is
//!   the lowest console lane of either mask;
//! - the console's branches become edge masks, so the two banks may go two ways at once: the
//!   blocks are made in sequence, and a block that is big is run when any of the wave's lanes
//!   reaches it. The host branch stays uniform so a lane outside the console's mask still holds
//!   the register values another lane can read. Values leave through phis when the whole wave skips.
//!
//! A loop is a host loop that goes round while any lane of either bank takes the console's way
//! back. A lane that left stays out of the masks, and what it took out of the loop (the values it
//! made, the edges it left by) is kept from the round it left in.
//!
//! Where a lane never comes back (a loop cut short at its limit, which ends the program) the way
//! to it is dropped. A region that ends in the program's end ends it for the lanes that go there.
//!
//! Written for this layer; nothing of another implementation is copied.

use super::*;
use std::collections::HashMap;

/// A block this many instructions or more is run behind a host branch.
const GUARD_FROM: usize = 6;

/// What the region is: its head, the block it ends in (`blocks.len()` where it runs to the
/// program's end) and the blocks between.
pub(super) struct Plan {
    pub head: usize,
    pub join: usize,
    /// Every block the head reaches before the join, with the loop-limit ways out.
    pub all: Vec<usize>,
    /// The same without those.
    pub body: Vec<usize>,
}

/// Whether the region can be made jointly.
pub(super) fn plan(
    m: &Module,
    insts: &[Inst],
    blocks: &[Block],
    g: &Graph,
    abort: &[bool],
    head: usize,
    join: usize,
) -> Result<Plan> {
    let n = blocks.len();
    if !matches!(blocks[head].term, Some(Term::CondBr(..))) {
        return Err("a lane branch that is not a branch");
    }
    let all = interior(blocks, head, join);
    if all.contains(&head) {
        return Err("a lane branch in a loop");
    }
    let body: Vec<usize> = all.iter().copied().filter(|&b| !abort[b]).collect();
    for &x in &body {
        if g.preds[x].iter().any(|p| *p != head && !all.contains(p)) {
            return Err("a lane branch with more than one way in");
        }
        if join < n && matches!(blocks[x].term, Some(Term::Ret)) {
            return Err("a lane branch where some lanes end the program");
        }
        for &i in &blocks[x].body {
            if let Op::Call(_, args) = &insts[i as usize].op
                && args.first().and_then(|&a| m.int_value(a)) == Some(80)
                && args
                    .get(1)
                    .and_then(|&a| m.int_value(a))
                    .is_none_or(|mode| mode & 1 != 0)
            {
                return Err("a group barrier where only some lanes run");
            }
        }
    }
    if join < n && g.preds[join].iter().any(|p| *p != head && !all.contains(p)) {
        return Err("a lane branch with more than one way out");
    }
    Ok(Plan {
        head,
        join,
        all,
        body,
    })
}

// ---- the order the blocks are made in ----

pub(super) enum Item {
    Block(usize),
    /// The header, the blocks of the loop, and what they are made as.
    Loop(usize, Vec<usize>, Vec<Item>),
}

/// The blocks of `members` in an order where each follows those that lead to it, with each loop
/// as one item. Ways to `skip` (a loop's header, when the loop's own blocks are ordered) do not
/// count.
fn schedule(old: &[Block], g: &Graph, members: &[usize], skip: Option<usize>) -> Result<Vec<Item>> {
    let n = old.len();
    let mut inset = vec![false; n];
    for &b in members {
        inset[b] = true;
    }
    let ways = |b: usize| -> Vec<usize> {
        successors(old[b].term)
            .iter()
            .copied()
            .filter(|&t| inset[t] && Some(t) != skip)
            .collect()
    };
    // Tarjan, without recursion
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut open = vec![false; n];
    let mut path: Vec<usize> = Vec::new();
    let mut found: Vec<Vec<usize>> = Vec::new();
    let mut counter = 0usize;
    for &root in members {
        if index[root] != usize::MAX {
            continue;
        }
        let mut stack: Vec<(usize, Vec<usize>, usize)> = Vec::new();
        index[root] = counter;
        low[root] = counter;
        counter += 1;
        open[root] = true;
        path.push(root);
        stack.push((root, ways(root), 0));
        while let Some(top) = stack.last_mut() {
            let v = top.0;
            if let Some(&w) = top.1.get(top.2) {
                top.2 += 1;
                if index[w] == usize::MAX {
                    index[w] = counter;
                    low[w] = counter;
                    counter += 1;
                    open[w] = true;
                    path.push(w);
                    stack.push((w, ways(w), 0));
                } else if open[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                stack.pop();
                if let Some(up) = stack.last() {
                    let u = up.0;
                    low[u] = low[u].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut scc = Vec::new();
                    while let Some(w) = path.pop() {
                        open[w] = false;
                        scc.push(w);
                        if w == v {
                            break;
                        }
                    }
                    found.push(scc);
                }
            }
        }
    }
    found.reverse();
    let mut out = Vec::new();
    for scc in found {
        let is_loop = scc.len() > 1 || ways(scc[0]).contains(&scc[0]);
        if !is_loop {
            out.push(Item::Block(scc[0]));
            continue;
        }
        let entries: Vec<usize> = scc
            .iter()
            .copied()
            .filter(|&b| g.preds[b].iter().any(|p| !scc.contains(p)))
            .collect();
        let [header] = entries[..] else {
            return Err("a loop with more than one way in");
        };
        let inner = schedule(old, g, &scc, Some(header))?;
        out.push(Item::Loop(header, scc, inner));
    }
    Ok(out)
}

// ---- making the blocks ----

/// What the pass knows of the program and the console's threads.
pub(super) struct Shared<'a> {
    pub insts: &'a [Inst],
    pub old: &'a [Block],
    pub g: &'a Graph,
    pub same: &'a [bool],
    pub abort: &'a [bool],
    pub lanes: Pair,
    pub flat: Pair,
    pub shape: [u32; 3],
    /// The block each instruction is in.
    pub def: &'a [usize],
}

struct Joint<'a, 'b> {
    c: &'b Shared<'a>,
    /// The lanes of each bank that take each way between two blocks, as the blocks after it see
    /// them.
    edge: HashMap<(usize, usize), Pair>,
    /// Whether the value is read outside its own block.
    escape: Vec<bool>,
}

/// The join (or the program's end) after the region is made; `cur` is the block the head ends in
/// and gets a terminator. Returns the block the region ends in, which has none.
pub(super) fn emit(
    s: &mut Shader,
    c: &Shared,
    plan: &Plan,
    values: &mut Values,
    cur: usize,
) -> Result<usize> {
    let n = c.old.len();
    let mut escape = vec![false; c.insts.len()];
    for (u, blk) in c.old.iter().enumerate() {
        for &i in blk.phis.iter().chain(&blk.body) {
            let mut op = c.insts[i as usize].op.clone();
            let phi = matches!(op, Op::Phi(_));
            opt::map_operands(&mut op, |v| {
                if let V::Inst(k) = v
                    && (phi || c.def[k as usize] != u)
                {
                    escape[k as usize] = true;
                }
                v
            });
        }
        if let Some(Term::CondBr(V::Inst(k), ..)) = blk.term
            && c.def[k as usize] != u
        {
            escape[k as usize] = true;
        }
    }
    let mut j = Joint {
        c,
        edge: HashMap::new(),
        escape,
    };
    let Some(Term::CondBr(cond, t, f)) = c.old[plan.head].term else {
        unreachable!()
    };
    let mask = values.get(cond)?;
    let yes = s.m.bool(true);
    if t == f {
        j.set_edge(plan.head, t, [yes; 2]);
    } else {
        j.set_edge(plan.head, t, mask);
        let not = mask.map(|v| s.m.bin(cur, Bin::Xor, v, yes));
        j.set_edge(plan.head, f, not);
    }
    let items = schedule(c.old, c.g, &plan.body, None)?;
    let mut cur = cur;
    for item in &items {
        cur = j.item(s, values, item, cur)?;
    }
    if plan.join < n {
        // the values the join's phis take: the edge each lane came by decides
        for &i in &c.old[plan.join].phis {
            let Op::Phi(edges) = &c.insts[i as usize].op else {
                unreachable!()
            };
            let mut pair: Option<Pair> = None;
            for &(v, pred) in edges {
                if !c.g.reach[pred] {
                    continue;
                }
                let Some(&em) = j.edge.get(&(pred, plan.join)) else {
                    continue;
                };
                let val = values.get(v)?;
                pair = Some(match pair {
                    None => val,
                    Some(acc) => [0, 1].map(|k| s.m.select(cur, em[k], val[k], acc[k])),
                });
            }
            values.0[i as usize] = Some(pair.ok_or("a join no lane of the region reaches")?);
        }
    }
    Ok(cur)
}

impl Joint<'_, '_> {
    fn set_edge(&mut self, from: usize, to: usize, mask: Pair) {
        if !self.c.abort[to] {
            self.edge.insert((from, to), mask);
        }
    }

    fn any(&self, s: &mut Shader, b: usize, list: &[Pair]) -> Pair {
        let mut out = [s.m.bool(false); 2];
        for (n, p) in list.iter().enumerate() {
            out = if n == 0 {
                *p
            } else {
                [0, 1].map(|k| s.m.bin(b, Bin::Or, out[k], p[k]))
            };
        }
        out
    }

    fn item(
        &mut self,
        s: &mut Shader,
        values: &mut Values,
        item: &Item,
        cur: usize,
    ) -> Result<usize> {
        match item {
            Item::Block(b) => self.block(s, values, *b, cur, None),
            Item::Loop(header, members, inner) => {
                self.looped(s, values, *header, members, inner, cur)
            }
        }
    }

    /// The value a phi of `b` has in each bank, from the edges into the block.
    fn merged(
        &self,
        s: &mut Shader,
        values: &Values,
        b: usize,
        edges: &[(V, usize)],
        cur: usize,
    ) -> Result<Pair> {
        let mut pair: Option<Pair> = None;
        for &(v, pred) in edges {
            if !self.c.g.reach[pred] {
                continue;
            }
            let Some(&em) = self.edge.get(&(pred, b)) else {
                continue;
            };
            let val = values.get(v)?;
            pair = Some(match pair {
                None => val,
                Some(acc) => [0, 1].map(|k| s.m.select(cur, em[k], val[k], acc[k])),
            });
        }
        pair.ok_or("a phi no lane of the region reaches")
    }

    fn block(
        &mut self,
        s: &mut Shader,
        values: &mut Values,
        b: usize,
        start: usize,
        header: Option<Pair>,
    ) -> Result<usize> {
        let c = self.c;
        let blk = &c.old[b];
        let m = match header {
            Some(m) => m,
            None => {
                let ems: Vec<Pair> = c.g.preds[b]
                    .iter()
                    .filter_map(|p| self.edge.get(&(*p, b)).copied())
                    .collect();
                self.any(s, start, &ems)
            }
        };
        let simple = |s: &Shader, i: u32| {
            !self.escape[i as usize]
                || matches!(
                    s.m.types[c.insts[i as usize].ty.0 as usize],
                    TypeDef::Int(_) | TypeDef::Float | TypeDef::Double
                )
        };
        let guarded = header.is_none()
            && blk.phis.len() + blk.body.len() >= GUARD_FROM
            && blk.phis.iter().chain(&blk.body).all(|&i| simple(s, i));
        let mut cur = start;
        let mut after = usize::MAX;
        if guarded {
            let host = {
                // A lane read ignores the console's EXEC mask; its source must still take part
                // in the host shuffle. Writes and atomics keep the individual bank masks below.
                let lanes = s.m.bin(start, Bin::Or, m[0], m[1]);
                s.op(start, "waveAnyTrue", Attr::NoUnwind, s.t.i1, 113, &[lanes])
            };
            let run = s.m.new_block();
            after = s.m.new_block();
            s.m.terminate(start, Term::CondBr(host, run, after));
            cur = run;
        }
        if header.is_none() {
            for &i in &blk.phis {
                let Op::Phi(edges) = &c.insts[i as usize].op else {
                    unreachable!()
                };
                let pair = self.merged(s, values, b, edges, cur)?;
                values.0[i as usize] = Some(pair);
            }
        }
        let mut access = None;
        for &i in &blk.body {
            self.inst(s, values, i, m, &mut cur, &mut access)?;
        }
        let mut produced: Vec<(usize, usize)> = Vec::new();
        let mut keep = |j: &mut Self, from: usize, to: usize, mask: Pair| {
            j.set_edge(from, to, mask);
            produced.push((from, to));
        };
        match blk.term.ok_or("an unterminated block")? {
            Term::Br(t) => keep(self, b, t, m),
            Term::CondBr(cond, t, f) => {
                let cv = values.get(cond)?;
                let yes = s.m.bool(true);
                let go = [0, 1].map(|k| s.m.bin(cur, Bin::And, m[k], cv[k]));
                let stay = [0, 1].map(|k| {
                    let not = s.m.bin(cur, Bin::Xor, cv[k], yes);
                    s.m.bin(cur, Bin::And, m[k], not)
                });
                if t == f {
                    keep(self, b, t, m);
                } else {
                    keep(self, b, t, go);
                    keep(self, b, f, stay);
                }
            }
            Term::Ret => {}
        }
        if guarded {
            s.m.terminate(cur, Term::Br(after));
            let no = s.m.bool(false);
            for (from, to) in produced {
                if let Some(mask) = self.edge.get(&(from, to)).copied() {
                    let made = mask.map(|v| {
                        let p = s.m.phi(after, s.t.i1);
                        s.m.set_phi(p, vec![(v, cur), (no, start)]);
                        p
                    });
                    self.edge.insert((from, to), made);
                }
            }
            for &i in blk.phis.iter().chain(&blk.body) {
                if !self.escape[i as usize] {
                    continue;
                }
                let Some(pair) = values.0[i as usize] else {
                    continue;
                };
                let ty = c.insts[i as usize].ty;
                let none = s.m.undef(ty);
                let leave = |s: &mut Shader, v: V| {
                    let p = s.m.phi(after, ty);
                    s.m.set_phi(p, vec![(v, cur), (none, start)]);
                    p
                };
                let first = leave(s, pair[0]);
                let second = if pair[1] == pair[0] {
                    first
                } else {
                    leave(s, pair[1])
                };
                values.0[i as usize] = Some([first, second]);
            }
            cur = after;
        }
        Ok(cur)
    }

    fn looped(
        &mut self,
        s: &mut Shader,
        values: &mut Values,
        header: usize,
        members: &[usize],
        inner: &[Item],
        pre: usize,
    ) -> Result<usize> {
        let c = self.c;
        let n = c.old.len();
        let mut inside = vec![false; n];
        for &b in members {
            inside[b] = true;
        }
        // the ways in
        let outs: Vec<usize> = c.g.preds[header]
            .iter()
            .copied()
            .filter(|&p| !inside[p])
            .collect();
        let ems: Vec<Pair> = outs
            .iter()
            .filter_map(|p| self.edge.get(&(*p, header)).copied())
            .collect();
        let enter = self.any(s, pre, &ems);
        let phis = c.old[header].phis.clone();
        let mut entry_values: Vec<Pair> = Vec::new();
        for &i in &phis {
            let Op::Phi(edges) = &c.insts[i as usize].op else {
                unreachable!()
            };
            let outside: Vec<(V, usize)> =
                edges.iter().copied().filter(|&(_, p)| !inside[p]).collect();
            entry_values.push(self.merged(s, values, header, &outside, pre)?);
        }
        // the ways out, and the values the loop makes for what follows it
        let mut exits: Vec<(usize, usize)> = Vec::new();
        for &b in members {
            for &t in successors(c.old[b].term).iter() {
                if !inside[t] && !c.abort[t] && !exits.contains(&(b, t)) {
                    exits.push((b, t));
                }
            }
        }
        let mut kept: Vec<u32> = Vec::new();
        for (u, blk) in c.old.iter().enumerate() {
            if inside[u] {
                continue;
            }
            for &i in blk.phis.iter().chain(&blk.body) {
                let mut op = c.insts[i as usize].op.clone();
                opt::map_operands(&mut op, |v| {
                    if let V::Inst(k) = v
                        && inside[c.def[k as usize]]
                        && !kept.contains(&k)
                    {
                        kept.push(k);
                    }
                    v
                });
            }
            if let Some(Term::CondBr(V::Inst(k), ..)) = blk.term
                && inside[c.def[k as usize]]
                && !kept.contains(&k)
            {
                kept.push(k);
            }
        }
        let lh = s.m.new_block();
        s.m.terminate(pre, Term::Br(lh));
        let i1 = s.t.i1;
        let mask_phi = [s.m.phi(lh, i1), s.m.phi(lh, i1)];
        let mut header_phis: Vec<Pair> = Vec::new();
        for &i in &phis {
            let ty = c.insts[i as usize].ty;
            let pair = [s.m.phi(lh, ty), s.m.phi(lh, ty)];
            values.0[i as usize] = Some(pair);
            header_phis.push(pair);
        }
        let mut exit_phis: Vec<Pair> = Vec::new();
        for _ in &exits {
            exit_phis.push([s.m.phi(lh, i1), s.m.phi(lh, i1)]);
        }
        let mut kept_phis: Vec<Pair> = Vec::new();
        for &k in &kept {
            let ty = c.insts[k as usize].ty;
            kept_phis.push([s.m.phi(lh, ty), s.m.phi(lh, ty)]);
        }
        // the loop
        let mut cur = lh;
        for item in inner {
            cur = match item {
                Item::Block(b) if *b == header => self.block(s, values, *b, cur, Some(mask_phi))?,
                other => self.item(s, values, other, cur)?,
            };
        }
        let end = cur;
        let backs: Vec<Pair> = c.g.preds[header]
            .iter()
            .filter(|&&p| inside[p])
            .filter_map(|p| self.edge.get(&(*p, header)).copied())
            .collect();
        let back = self.any(s, end, &backs);
        for k in 0..2 {
            s.m.set_phi(mask_phi[k], vec![(enter[k], pre), (back[k], end)]);
        }
        for (n, &i) in phis.iter().enumerate() {
            let Op::Phi(edges) = &c.insts[i as usize].op else {
                unreachable!()
            };
            let again: Vec<(V, usize)> =
                edges.iter().copied().filter(|&(_, p)| inside[p]).collect();
            let next = self.merged(s, values, header, &again, end)?;
            for k in 0..2 {
                s.m.set_phi(
                    header_phis[n][k],
                    vec![(entry_values[n][k], pre), (next[k], end)],
                );
            }
        }
        let no = s.m.bool(false);
        let mut left_now = [no; 2];
        for (n, &(from, to)) in exits.iter().enumerate() {
            let now = self.edge.get(&(from, to)).copied().unwrap_or([no; 2]);
            let total = [0, 1].map(|k| s.m.bin(end, Bin::Or, exit_phis[n][k], now[k]));
            for k in 0..2 {
                s.m.set_phi(exit_phis[n][k], vec![(no, pre), (total[k], end)]);
                left_now[k] = if n == 0 {
                    now[k]
                } else {
                    s.m.bin(end, Bin::Or, left_now[k], now[k])
                };
            }
            self.edge.insert((from, to), total);
        }
        for (n, &i) in kept.iter().enumerate() {
            let ty = c.insts[i as usize].ty;
            let none = s.m.undef(ty);
            let Some(made) = values.0[i as usize] else {
                for k in 0..2 {
                    s.m.set_phi(kept_phis[n][k], vec![(none, pre), (none, end)]);
                }
                continue;
            };
            let mut out = [none; 2];
            for k in 0..2 {
                out[k] = s.m.select(end, left_now[k], made[k], kept_phis[n][k]);
                s.m.set_phi(kept_phis[n][k], vec![(none, pre), (out[k], end)]);
            }
            values.0[i as usize] = Some(out);
        }
        let go = {
            let both = [s.m.bin(end, Bin::Or, back[0], back[1])];
            s.op(end, "waveAnyTrue", Attr::NoUnwind, s.t.i1, 113, &both)
        };
        let after = s.m.new_block();
        s.m.terminate(end, Term::CondBr(go, lh, after));
        Ok(after)
    }

    fn inst(
        &mut self,
        s: &mut Shader,
        values: &mut Values,
        i: u32,
        m: Pair,
        cur: &mut usize,
        access: &mut Option<u8>,
    ) -> Result<()> {
        let c = self.c;
        let Inst { ty, op } = c.insts[i as usize].clone();
        let special: Option<Pair> = match &op {
            Op::Call(f, args) => {
                let opcode = args
                    .first()
                    .and_then(|&a| s.m.int_value(a))
                    .ok_or("an unknown DXIL call")?;
                match opcode {
                    111 => Some(c.lanes),
                    112 => Some([s.m.i32(2 * HALF); 2]),
                    96 => Some(c.flat),
                    95 => {
                        let dim =
                            s.m.int_value(args[1])
                                .ok_or("a thread dimension that is not constant")?;
                        let dim = usize::try_from(dim)
                            .ok()
                            .filter(|&d| d < 3)
                            .ok_or("an invalid thread dimension")?;
                        let stride = s.m.i32(c.shape[..dim].iter().product());
                        let size = s.m.i32(c.shape[dim]);
                        Some([0, 1].map(|k| {
                            let at = s.m.bin(*cur, Bin::UDiv, c.flat[k], stride);
                            s.m.bin(*cur, Bin::URem, at, size)
                        }))
                    }
                    80 => {
                        if s.m.int_value(args[1]).is_none_or(|mode| mode & 1 != 0) {
                            return Err("a group barrier where only some lanes run");
                        }
                        Some([s.m.call(*cur, V::Func(*f), args.clone()); 2])
                    }
                    110 | 113..=123 => {
                        Some(wave(s, *cur, *f, opcode, args, values, Some((m, c.lanes)))?)
                    }
                    _ => None,
                }
            }
            Op::Extract(V::Inst(a), field) if matches!(&c.insts[*a as usize].op, Op::Call(_, args) if s.m.int_value(args[0]) == Some(116)) =>
            {
                let ballot = values.get(V::Inst(*a))?;
                Some(if *field < 2 {
                    let word = s.m.extract(*cur, ballot[*field as usize], 0);
                    [word; 2]
                } else {
                    [s.m.i32(0); 2]
                })
            }
            _ => None,
        };
        let pair = match special {
            Some(pair) => pair,
            None => {
                let kind = match &op {
                    Op::Load(p) if shared(&s.m, values.get(*p)?[0]) => Some(READ),
                    Op::Store(p, _) | Op::AtomicRmw(_, p, _) | Op::CmpXchg(p, ..)
                        if shared(&s.m, values.get(*p)?[0]) =>
                    {
                        Some(WRITE)
                    }
                    _ => None,
                };
                if let Some(kind) = kind {
                    if *access != Some(kind) {
                        let mode = s.m.i32(8);
                        let void = s.t.void;
                        s.op(*cur, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
                    }
                    *access = Some(kind);
                }
                let writes = match &op {
                    Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
                    Op::Call(..) => memory(&s.m, &op).1,
                    _ => false,
                };
                if writes {
                    let mut pair = [V::Const(0); 2];
                    for k in 0..2 {
                        let made = values.operation(&op, k)?;
                        pair[k] = guarded(s, cur, m[k], ty, made);
                    }
                    pair
                } else if c.same[i as usize] {
                    let v = s.m.push(*cur, ty, values.operation(&op, 0)?);
                    [v; 2]
                } else {
                    let mut pair = [V::Const(0); 2];
                    for k in 0..2 {
                        pair[k] = s.m.push(*cur, ty, values.operation(&op, k)?);
                    }
                    pair
                }
            }
        };
        values.0[i as usize] = Some(pair);
        Ok(())
    }
}

/// `op` run only where `mask` is set; the value it makes is `undef` elsewhere.
fn guarded(s: &mut Shader, cur: &mut usize, mask: V, ty: Ty, op: Op) -> V {
    let run = s.m.new_block();
    let rest = s.m.new_block();
    s.m.terminate(*cur, Term::CondBr(mask, run, rest));
    let v = s.m.push(run, ty, op);
    s.m.terminate(run, Term::Br(rest));
    let out = if ty == s.t.void {
        v
    } else {
        let none = s.m.undef(ty);
        let p = s.m.phi(rest, ty);
        s.m.set_phi(p, vec![(v, run), (none, *cur)]);
        p
    };
    *cur = rest;
    out
}
