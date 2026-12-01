//! What a compute program's group memory needs of the order its lanes run in: which accesses no
//! other lane can meet, and where two host waves of one console wave have to meet.

use super::*;

/// [`LdsOrder`] of `p`: the program cut at its `s_barrier`s into pieces joined by the edges
/// between blocks; an access is ordered when a plain write stands in a piece it can reach or
/// be reached from (or it is a plain write that can reach itself or another access).
pub(in crate::emit) fn lds_order(p: &crate::ir::Program, st: &Structured) -> LdsOrder {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Read,
        Write,
        Atomic,
    }
    let n = st.exits.len().min(p.blocks.len());
    // pieces: per block, the barriers' places; piece k of block b lies after its k-th barrier
    let mut first = vec![0usize; n + 1];
    for b in 0..n {
        let barriers = p.blocks[b].insts.iter().filter(|i| i.name() == "s_barrier").count();
        first[b + 1] = first[b] + barriers + 1;
    }
    let pieces = first[n];
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); pieces];
    let mut accesses: Vec<Vec<(usize, usize, Kind)>> = vec![Vec::new(); pieces];
    for b in 0..n {
        let mut k = first[b];
        for (i, inst) in p.blocks[b].insts.iter().enumerate() {
            let name = inst.name();
            if name == "s_barrier" {
                k += 1;
                continue;
            }
            if !matches!(inst.fields, Fields::Ds { gds: false, .. }) || name.starts_with("ds_swizzle") || name.contains("permute") {
                continue;
            }
            let kind = if name.starts_with("ds_read") {
                Kind::Read
            } else if name.starts_with("ds_write") {
                Kind::Write
            } else {
                Kind::Atomic
            };
            accesses[k].push((b, i, kind));
        }
        let last = first[b + 1] - 1;
        let to: Vec<usize> = match st.exits[b] {
            LaneExit::Jump(t) => vec![t],
            LaneExit::Branch { taken, not_taken, .. } => vec![taken, not_taken],
            LaneExit::End => Vec::new(),
            // (anywhere: every access stays ordered)
            LaneExit::Indirect => return LdsOrder::default(),
        };
        succ[last].extend(to.into_iter().filter(|&t| t < n).map(|t| first[t]));
    }
    let mut pred: Vec<Vec<usize>> = vec![Vec::new(); pieces];
    for (a, s) in succ.iter().enumerate() {
        for &t in s {
            pred[t].push(a);
        }
    }
    // the pieces reachable from each (`next`) and reaching it, itself only on a cycle
    let reach = |edges: &Vec<Vec<usize>>, from: usize| -> Vec<bool> {
        let mut seen = vec![false; pieces];
        let mut stack = edges[from].clone();
        while let Some(x) = stack.pop() {
            if !seen[x] {
                seen[x] = true;
                stack.extend(edges[x].iter().copied());
            }
        }
        seen
    };
    let mut out = LdsOrder::default();
    for k in 0..pieces {
        if accesses[k].is_empty() {
            continue;
        }
        let (fwd, bwd) = (reach(&succ, k), reach(&pred, k));
        let near: Vec<&(usize, usize, Kind)> = (0..pieces)
            .filter(|&x| x == k || fwd[x] || bwd[x])
            .flat_map(|x| accesses[x].iter())
            .collect();
        let writes = near.iter().any(|a| a.2 == Kind::Write);
        let atomics = near.iter().any(|a| a.2 == Kind::Atomic);
        for &(b, i, kind) in &accesses[k] {
            let ordered = match kind {
                Kind::Read | Kind::Atomic => writes,
                Kind::Write => fwd[k] || near.iter().any(|a| (a.0, a.1) != (b, i)),
            };
            if !ordered {
                out.unordered.insert((b, i));
                if kind == Kind::Read && atomics {
                    out.unstable.insert((b, i));
                }
            }
        }
    }
    out
}

/// The LDS accesses (block, instruction) that one thread of the group makes, with no access
/// by another thread between the barriers around them: the lanes of the same console wave in
/// the other host wave have nothing to be ordered against, so they need no meeting. A block is
/// one thread's when every lane that enters it passes a compare of the thread number (the
/// group's `v0`, in a one-dimensional group) with an inline constant; the accesses of a
/// stretch of the program that no `s_barrier` cuts all have to be that one thread's.
/// (The thread-0 block of a reduction: read the total, write the cleared counter, wait.)
pub(in crate::emit) fn single_thread_lds(p: &Program, st: &Structured, threads: [u32; 3]) -> HashSet<(usize, usize)> {
    if threads[1] != 1 || threads[2] != 1 {
        return HashSet::new();
    }
    let Some(&(_, id)) = p.inputs.iter().find(|(r, _)| *r == Reg::V(0)) else {
        return HashSet::new();
    };
    // the compares of the thread number with an inline constant: the mask value, and which thread
    let mut is: HashMap<Value, u8> = HashMap::new();
    for inst in p.blocks.iter().flat_map(|b| &b.insts) {
        let Fields::Valu(v) = &inst.fields else { continue };
        if !matches!(inst.name(), "v_cmp_eq_u32" | "v_cmp_eq_i32") {
            continue;
        }
        let [a, b] = v.src.as_slice() else { continue };
        let k = match (a, b) {
            (&Operand::Const(k @ 128..=192), Operand::Vector { reg, .. })
            | (Operand::Vector { reg, .. }, &Operand::Const(k @ 128..=192))
                if inst.read(Reg::V(*reg)) == Some(id) =>
            {
                k
            }
            _ => continue,
        };
        if let Some(Operand::Scalar { code, .. }) = v.dst
            && let Some(m) = inst.write(Reg::S(code))
        {
            is.insert(m, k);
        }
    }
    if is.is_empty() {
        return HashSet::new();
    }
    // per block: the thread that runs it, if it is one
    let n = st.exits.len();
    let who: Vec<Option<u8>> = (0..n)
        .map(|b| {
            let ks: HashSet<u8> = is
                .iter()
                .filter(|(m, _)| st.bools.requires(st.reach[b], Atom::Lane(**m)))
                .map(|(_, k)| *k)
                .collect();
            if ks.len() == 1 { ks.into_iter().next() } else { None }
        })
        .collect();
    // stretches between barriers: nodes `b` (a block's start) and `b + n` (its end, a node of
    // its own only in a block with a barrier), joined along the edges between blocks
    let has_barrier: Vec<bool> = p.blocks.iter().map(|b| b.insts.iter().any(|i| i.name() == "s_barrier")).collect();
    let mut piece: Vec<usize> = (0..2 * n).collect();
    fn find(piece: &mut [usize], mut x: usize) -> usize {
        while piece[x] != x {
            piece[x] = piece[piece[x]];
            x = piece[x];
        }
        x
    }
    for b in 0..n {
        let end = if has_barrier[b] { b + n } else { b };
        piece[b + n] = end;
        let to = match st.exits[b] {
            LaneExit::Jump(t) => vec![t],
            LaneExit::Branch { taken, not_taken, .. } => vec![taken, not_taken],
            LaneExit::End => Vec::new(),
            LaneExit::Indirect => return HashSet::new(),
        };
        for t in to.into_iter().filter(|&t| t < n) {
            let (x, y) = (find(&mut piece, end), find(&mut piece, t));
            piece[x] = y;
        }
    }
    // per stretch: the one thread all its accesses are by, `None` once another comes
    let mut by: HashMap<usize, Option<u8>> = HashMap::new();
    let mut accesses: Vec<(usize, usize, usize)> = Vec::new();
    for (b, block) in p.blocks.iter().enumerate() {
        let barriers: Vec<usize> =
            block.insts.iter().enumerate().filter(|(_, i)| i.name() == "s_barrier").map(|(k, _)| k).collect();
        for (k, inst) in block.insts.iter().enumerate() {
            let name = inst.name();
            if !matches!(inst.fields, Fields::Ds { .. }) || name.starts_with("ds_swizzle") || name.contains("permute") {
                continue;
            }
            let node = match (barriers.first(), barriers.last()) {
                (None, _) => b,
                (Some(&first), _) if k < first => b,
                (_, Some(&last)) if k > last => b + n,
                // (between two barriers of one block: not looked at)
                _ => return HashSet::new(),
            };
            let x = find(&mut piece, node);
            match by.get(&x) {
                None => {
                    by.insert(x, who[b]);
                }
                Some(&cur) if cur != who[b] => {
                    by.insert(x, None);
                }
                Some(_) => {}
            }
            accesses.push((b, k, x));
        }
    }
    accesses.into_iter().filter(|(_, _, x)| matches!(by.get(x), Some(Some(_)))).map(|(b, k, _)| (b, k)).collect()
}

/// there: before the exit of an all-lane block into a region with LDS accesses, and at the
/// start of an all-lane block entered from one. Accesses in all-lane blocks get their own
/// barrier as before. What that cannot order is a write and a read inside one region (blocks
/// joined without an all-lane block between them): refused.
/// shortcut: two writes in one region are taken not to hit the same dword from both halves.
pub(super) fn lds_meetings(
    p: &crate::ir::Program,
    st: &Structured,
    all: &[bool],
    unordered: &HashSet<(usize, usize)>,
) -> Option<Vec<(bool, bool)>> {
    let n = st.exits.len();
    let succ = |b: usize| -> Vec<usize> {
        match st.exits[b] {
            LaneExit::Jump(t) => vec![t],
            LaneExit::Branch { taken, not_taken, .. } => vec![taken, not_taken],
            LaneExit::End | LaneExit::Indirect => Vec::new(),
        }
    };
    // regions: blocks not every lane runs, joined by the edges between them
    let mut region: Vec<usize> = (0..n).collect();
    fn find(region: &mut [usize], mut b: usize) -> usize {
        while region[b] != b {
            region[b] = region[region[b]];
            b = region[b];
        }
        b
    }
    for b in 0..n {
        for t in succ(b) {
            if !all[b] && !all[t] {
                let (x, y) = (find(&mut region, b), find(&mut region, t));
                region[x] = y;
            }
        }
    }
    // per region: LDS reads, LDS writes
    let mut reads = vec![false; n];
    let mut writes = vec![false; n];
    for (b, block) in p.blocks.iter().enumerate().take(n) {
        if all[b] {
            continue;
        }
        let r = find(&mut region, b);
        for (k, i) in block.insts.iter().enumerate() {
            let name = i.name();
            if !matches!(i.fields, Fields::Ds { .. }) || name.starts_with("ds_swizzle") || name.contains("permute") {
                continue;
            }
            if unordered.contains(&(b, k)) {
                continue; // (no meeting: [`LdsOrder`])
            }
            if name.starts_with("ds_read") {
                reads[r] = true;
            } else {
                writes[r] = true;
            }
        }
    }
    if (0..n).any(|r| reads[r] && writes[r]) {
        return None;
    }
    let mut meet = vec![(false, false); n];
    for b in 0..n {
        for t in succ(b) {
            if all[b] && !all[t] {
                let r = find(&mut region, t);
                meet[b].1 |= reads[r] || writes[r];
            } else if !all[b] && all[t] {
                let r = find(&mut region, b);
                meet[t].0 |= reads[r] || writes[r];
            }
        }
    }
    Some(meet)
}

/// For `VICTORY_WAVE_WHY`: the regions [`lds_meetings`] refuses, each as the byte offsets of the
/// blocks and the names of the LDS accesses in them that count.
pub(super) fn lds_conflicts(
    p: &crate::ir::Program,
    st: &Structured,
    all: &[bool],
    unordered: &HashSet<(usize, usize)>,
) -> Vec<String> {
    let n = st.exits.len();
    let succ = |b: usize| -> Vec<usize> {
        match st.exits[b] {
            LaneExit::Jump(t) => vec![t],
            LaneExit::Branch { taken, not_taken, .. } => vec![taken, not_taken],
            LaneExit::End | LaneExit::Indirect => Vec::new(),
        }
    };
    let mut region: Vec<usize> = (0..n).collect();
    fn find(region: &mut [usize], mut b: usize) -> usize {
        while region[b] != b {
            region[b] = region[region[b]];
            b = region[b];
        }
        b
    }
    for b in 0..n {
        for t in succ(b) {
            if !all[b] && !all[t] {
                let (x, y) = (find(&mut region, b), find(&mut region, t));
                region[x] = y;
            }
        }
    }
    let mut seen: Vec<Vec<(usize, usize, &'static str, bool)>> = vec![Vec::new(); n];
    for (b, block) in p.blocks.iter().enumerate().take(n) {
        if all[b] {
            continue;
        }
        let r = find(&mut region, b);
        for (k, i) in block.insts.iter().enumerate() {
            let name = i.name();
            if !matches!(i.fields, Fields::Ds { .. }) || name.starts_with("ds_swizzle") || name.contains("permute") {
                continue;
            }
            if unordered.contains(&(b, k)) {
                continue;
            }
            seen[r].push((b, block.offset, name, name.starts_with("ds_read")));
        }
    }
    seen.iter()
        .enumerate()
        .filter(|(_, v)| v.iter().any(|a| a.3) && v.iter().any(|a| !a.3))
        .map(|(r, v)| {
            let list: Vec<String> = v.iter().map(|a| format!("B{}@{:#x} {}", a.0, a.1, a.2)).collect();
            format!("region {r}: {}", list.join("; "))
        })
        .collect()
}
