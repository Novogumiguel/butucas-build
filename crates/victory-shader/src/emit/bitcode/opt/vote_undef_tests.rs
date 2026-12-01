//! Regression for undef kept by a loop phi until its false backedge is removed.

use super::*;

#[path = "vote_undef_selects_tests.rs"]
mod selects;

struct Saved {
    shader: Shader,
    head: usize,
    exit: usize,
    guard: V,
    source: V,
    output: V,
    absent: V,
}

fn saved(reverse: bool, poison: bool) -> Saved {
    let mut shader = Shader::new(false);
    let (i32t, i1) = (shader.t.i32, shader.t.i1);
    let entry = shader.entry;
    let choice = shader.m.global("choice", i1, 3);
    let guard = shader.m.load(entry, choice);
    let input = shader.m.global("input", i32t, 3);
    let output = shader.m.global("output", i32t, 3);
    let head = shader.m.new_block();
    let exit = shader.m.new_block();
    shader.m.terminate(entry, Term::Br(head));
    let prior = shader.m.phi(head, i32t);
    let absent = shader.m.undef(i32t);
    let source = if poison {
        let one = shader.m.i32(1);
        let width = shader.m.i32(32);
        shader.m.bin(head, Bin::Shl, one, width)
    } else {
        shader.m.load(head, input)
    };
    let (yes, no) = if reverse {
        (prior, source)
    } else {
        (source, prior)
    };
    let picked = shader.m.select(head, guard, yes, no);
    shader
        .m
        .set_phi(prior, vec![(absent, entry), (picked, head)]);
    shader.m.store(head, output, picked);
    let no = shader.m.bool(false);
    let vote = shader.op(head, "waveAnyTrue", Attr::NoUnwind, i1, 113, &[no]);
    shader.m.terminate(head, Term::CondBr(vote, head, exit));
    shader.m.terminate(exit, Term::Ret);
    Saved {
        shader,
        head,
        exit,
        guard,
        source,
        output,
        absent,
    }
}

fn stored(m: &Module, output: V) -> V {
    m.blocks
        .iter()
        .flat_map(|b| &b.body)
        .find_map(|&i| {
            if let Op::Store(to, value) = m.insts[i as usize].op
                && to == output
            {
                Some(value)
            } else {
                None
            }
        })
        .expect("observable store")
}

fn operands(m: &Module, value: V) -> (V, V, V) {
    let V::Inst(i) = value else {
        panic!("the select must remain conditional")
    };
    let Op::Select(c, t, f) = m.insts[i as usize].op else {
        panic!("the other arm may be poison; do not replace the select with it")
    };
    (c, t, f)
}

fn zero(m: &Module, value: V, ty: Ty) {
    assert_eq!(m.type_of(value), ty);
    let V::Const(k) = value else {
        panic!("defined zero")
    };
    assert!(matches!(
        m.consts[k as usize].1,
        Const::Int(0) | Const::Float(0)
    ));
}

#[test]
fn votes_undef_phi_defines_only_the_missing_select_arm() {
    for reverse in [false, true] {
        let mut case = saved(reverse, false);
        let original = operands(&case.shader.m, stored(&case.shader.m, case.output));
        assert_ne!(if reverse { original.1 } else { original.2 }, case.absent);
        case.shader.m.optimise(MODULE | VOTES_PASS);
        assert!(case.shader.m.blocks[case.head].phis.is_empty());
        assert!(matches!(case.shader.m.blocks[case.head].term,
            Some(Term::Br(to)) if to == case.exit));
        let (guard, yes, no) = operands(&case.shader.m, stored(&case.shader.m, case.output));
        assert_eq!(guard, case.guard);
        let (defined, absent) = if reverse { (no, yes) } else { (yes, no) };
        assert_eq!(defined, case.source);
        zero(&case.shader.m, absent, case.shader.t.i32);
        case.shader.m.write();
    }
}

#[test]
fn votes_undef_preserves_a_poison_arm_and_handles_literal_conditions() {
    for reverse in [false, true] {
        let mut case = saved(reverse, true);
        case.shader.m.optimise(MODULE | VOTES_PASS);
        let (guard, yes, no) = operands(&case.shader.m, stored(&case.shader.m, case.output));
        assert_eq!(guard, case.guard);
        let (poison, absent) = if reverse { (no, yes) } else { (yes, no) };
        assert_eq!(poison, case.source);
        zero(&case.shader.m, absent, case.shader.t.i32);

        // A literal condition choosing undef must not return undef before the
        // arm is defined. The unchosen oversized shift must not become the result.
        let mut shader = Shader::new(false);
        let b = shader.entry;
        let (one, width) = (shader.m.i32(1), shader.m.i32(32));
        let poison = shader.m.bin(b, Bin::Shl, one, width);
        let absent = shader.m.undef(shader.t.i32);
        let condition = shader.m.bool(reverse);
        let (yes, no) = if reverse {
            (absent, poison)
        } else {
            (poison, absent)
        };
        let picked = shader.m.select(b, condition, yes, no);
        let out = shader.m.global("output", shader.t.i32, 3);
        shader.m.store(b, out, picked);
        shader.m.terminate(b, Term::Ret);
        shader.m.optimise(MODULE | VOTES_PASS);
        zero(&shader.m, stored(&shader.m, out), shader.t.i32);
    }
}

#[test]
fn votes_undef_uses_exact_scalar_types_and_excludes_other_types() {
    for kind in [
        "i1", "i8", "i16", "i32", "i64", "f32", "i128", "f64", "ptr", "struct",
    ] {
        let mut shader = Shader::new(false);
        let b = shader.entry;
        let ty = match kind {
            "f32" => shader.t.f32,
            "f64" => shader.m.double(),
            "ptr" => shader.m.ptr(shader.t.i32),
            "struct" => shader.m.named_struct("kept", vec![shader.t.i32]),
            _ => shader.m.int(kind[1..].parse().unwrap()),
        };
        let choice = shader.m.global("choice", shader.t.i1, 3);
        let guard = shader.m.load(b, choice);
        let input = shader.m.global("input", ty, 3);
        let other = shader.m.load(b, input);
        let absent = shader.m.undef(ty);
        let selected = shader.m.select(b, guard, other, absent);
        let out = shader.m.global("output", ty, 3);
        shader.m.store(b, out, selected);
        shader.m.terminate(b, Term::Ret);
        shader.m.optimise(MODULE | VOTES_PASS);
        let (condition, yes, no) = operands(&shader.m, stored(&shader.m, out));
        assert_eq!((condition, yes), (guard, other), "{kind}");
        if matches!(kind, "i128" | "f64" | "ptr" | "struct") {
            assert_eq!(no, absent, "unsupported select type {kind}");
        } else {
            zero(&shader.m, no, ty);
        }
    }
}

#[test]
fn votes_undef_leaves_phis_conditions_and_unused_resource_operands() {
    let mut case = saved(false, false);
    let Some(Term::CondBr(V::Inst(vote), ..)) = case.shader.m.blocks[case.head].term else {
        panic!("loop vote")
    };
    let Op::Call(_, args) = &mut case.shader.m.insts[vote as usize].op else {
        panic!("vote call")
    };
    args[1] = case.guard;
    let b = case.shader.entry;
    let zero = case.shader.m.i32(0);
    let handle = case
        .shader
        .heap_handle_at(b, zero, false, false, (11 | 0x1000, 0), true);
    let (one, align) = (case.shader.m.i32(1), case.shader.m.i32(4));
    let mask = case.shader.m.i8(1);
    let raw = case.shader.op(
        b,
        "rawBufferStore.i32",
        Attr::NoUnwind,
        case.shader.t.void,
        140,
        &[
            handle,
            zero,
            case.absent,
            one,
            case.absent,
            case.absent,
            case.absent,
            mask,
            align,
        ],
    );
    let undefined_condition = case.shader.m.undef(case.shader.t.i1);
    let picked = case.shader.m.select(b, undefined_condition, one, align);
    let out = case.shader.m.global("condition", case.shader.t.i32, 3);
    case.shader.m.store(b, out, picked);
    case.shader.m.optimise(MODULE | VOTES_PASS);
    assert_eq!(case.shader.m.blocks[case.head].phis.len(), 1);
    let p = case.shader.m.blocks[case.head].phis[0];
    let Op::Phi(incoming) = &case.shader.m.insts[p as usize].op else {
        panic!("phi")
    };
    assert!(incoming.iter().any(|&(v, _)| v == case.absent));
    let (condition, _, _) = operands(&case.shader.m, stored(&case.shader.m, out));
    assert_eq!(condition, undefined_condition);
    let V::Inst(raw) = raw else {
        panic!("raw store")
    };
    let Op::Call(_, args) = &case.shader.m.insts[raw as usize].op else {
        panic!("raw store")
    };
    for index in [3, 5, 6, 7] {
        assert_eq!(
            args[index], case.absent,
            "unused rawBufferStore operand {index}"
        );
    }
    let V::Const(absent) = case.absent else {
        panic!("undef")
    };
    assert_eq!(case.shader.m.consts[absent as usize].1, Const::Undef);
}

#[test]
fn votes_undef_keeps_the_old_path_without_votes() {
    for passes in [0, MODULE, ALL | HOIST | SELECTS | RUNS | TRAIL | GUARDS] {
        let mut case = saved(false, false);
        case.shader.m.optimise(passes);
        assert!(matches!(
            case.shader.m.blocks[case.head].term,
            Some(Term::CondBr(..))
        ));
        assert_eq!(case.shader.m.blocks[case.head].phis.len(), 1);
    }
}

#[cfg(windows)]
fn validator_program(reverse: bool) -> Shader {
    let mut shader = Shader::new(false);
    shader.threads = Some([32, 1, 1]);
    shader.wave_size = Some(32);
    shader.flags |= flags::WAVE_OPS;
    let b = shader.entry;
    let (i32t, i1) = (shader.t.i32, shader.t.i1);
    let (zero, one, four) = (shader.m.i32(0), shader.m.i32(1), shader.m.i32(4));
    let thread = shader.op(b, "threadId.i32", Attr::ReadNone, i32t, 93, &[zero]);
    let bit = shader.m.bin(b, Bin::And, thread, one);
    let guard = shader.m.cmp(b, pred::EQ, bit, zero);
    let value = shader.m.bin(b, Bin::Add, thread, one);
    let handle = shader.heap_handle_at(b, zero, false, false, (11 | 0x1000, 0), true);
    let (head, exit, write, done) = (
        shader.m.new_block(),
        shader.m.new_block(),
        shader.m.new_block(),
        shader.m.new_block(),
    );
    shader.m.terminate(b, Term::Br(head));
    let old = shader.m.phi(head, i32t);
    let undefined = shader.m.undef(i32t);
    let (yes, no) = if reverse { (old, value) } else { (value, old) };
    let picked = shader.m.select(head, guard, yes, no);
    shader.m.set_phi(old, vec![(undefined, b), (picked, head)]);
    let no = shader.m.bool(false);
    let vote = shader.op(head, "waveAnyTrue", Attr::NoUnwind, i1, 113, &[no]);
    shader.m.terminate(head, Term::CondBr(vote, head, exit));
    let (yes, no) = if reverse {
        (done, write)
    } else {
        (write, done)
    };
    shader.m.terminate(exit, Term::CondBr(guard, yes, no));
    let at = shader.m.bin(write, Bin::Mul, thread, four);
    let mask = shader.m.i8(1);
    shader.op(
        write,
        "rawBufferStore.i32",
        Attr::NoUnwind,
        shader.t.void,
        140,
        &[
            handle, at, undefined, picked, undefined, undefined, undefined, mask, four,
        ],
    );
    shader.m.terminate(write, Term::Br(done));
    shader.m.terminate(done, Term::Ret);
    shader
}

#[cfg(windows)]
#[test]
#[ignore = "requires DXIL validator; run by exact name to reject an unavailable validator"]
fn votes_undef_phi_dxil_validates() {
    use crate::emit::validator::Validator;
    let mut validator = Validator::load(Validator::default_path().as_deref())
        .expect("DXIL validation is mandatory for the undef regression");
    for reverse in [false, true] {
        let mut sizes = Vec::new();
        for hot in [0, VOTES_HOT] {
            let mut dxil = with_hot(hot, || validator_program(reverse).finish());
            validator
                .validate(&mut dxil)
                .expect("undef loop/select DXIL validation");
            eprintln!(
                "VOTES undef validated hot={hot} reverse={reverse} bytes={}",
                dxil.len()
            );
            sizes.push(dxil.len());
        }
        assert!(
            sizes[1] < sizes[0],
            "the false backedge must still be removed"
        );
    }
}
