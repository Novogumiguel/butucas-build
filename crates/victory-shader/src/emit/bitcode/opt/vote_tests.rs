//! Constructed IR only. The predicates below agree in every participating lane.

use super::*;
use crate::emit::{shader::{Shader, flags}, with_hot};

#[cfg(windows)]
#[path = "vote_gpu_tests.rs"]
mod gpu;

#[path = "vote_undef_tests.rs"]
mod undef;

// Reserved pass and public switch bits let these tests run before the fold is added.
const VOTES_PASS: u32 = 4096;
const VOTES_HOT: u32 = 64;

#[derive(Clone, Copy)]
enum Predicate {
    False,
    FoldedFalse,
    ThreeTrips,
}

struct Loop {
    shader: Shader,
    head: usize,
    exit: usize,
}

fn looped(predicate: Predicate) -> Loop {
    let mut shader = Shader::new(false);
    shader.threads = Some([32, 1, 1]);
    shader.wave_size = Some(32);
    shader.lds_dwords = 1;
    shader.flags |= flags::WAVE_OPS;
    let (i32t, i1, void) = (shader.t.i32, shader.t.i1, shader.t.void);
    let out = shader.m.global("written", i32t, 3);
    let entry = shader.entry;
    let (head, exit) = (shader.m.new_block(), shader.m.new_block());
    let (zero, one, three) = (shader.m.i32(0), shader.m.i32(1), shader.m.i32(3));
    let count = shader.m.phi(head, i32t);
    let next = shader.m.bin(head, Bin::Add, count, one);
    shader.m.set_phi(count, vec![(zero, entry), (next, head)]);
    shader.m.terminate(entry, Term::Br(head));
    shader.m.store(head, out, next);
    let no = shader.m.bool(false);
    let condition = match predicate {
        Predicate::False => no,
        Predicate::FoldedFalse => shader.m.bin(head, Bin::Or, no, no),
        Predicate::ThreeTrips => shader.m.cmp(head, pred::IULT, next, three),
    };
    let vote = shader.op(head, "waveAnyTrue", Attr::NoUnwind, i1, 113, &[condition]);
    let mode = shader.m.i32(8);
    shader.op(head, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
    shader.m.terminate(head, Term::CondBr(vote, head, exit));
    shader.m.terminate(exit, Term::Ret);
    Loop { shader, head, exit }
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Store(String, u32),
    Barrier(u32),
}

// This small oracle executes the constructed, uniform predicates. It does not
// infer uniformity or stand in for the GPU's lane-dependent wave operations.
fn run(m: &Module, choice: bool) -> Vec<Event> {
    fn value(m: &Module, values: &[u32], v: V) -> u32 {
        match v {
            V::Inst(i) => values[i as usize],
            V::Const(i) => match m.consts[i as usize].1 {
                Const::Int(k) => k as u32,
                ref other => panic!("unexpected constant {other:?}"),
            },
            other => panic!("unexpected value {other:?}"),
        }
    }
    let mut values = vec![0; m.insts.len()];
    let mut events = Vec::new();
    let (mut block, mut previous) = (0, usize::MAX);
    for _ in 0..32 {
        let blk = &m.blocks[block];
        let phis: Vec<_> = blk.phis.iter().map(|&p| {
            let Op::Phi(incoming) = &m.insts[p as usize].op else { panic!("phi") };
            let source = incoming.iter().find(|(_, from)| *from == previous)
                .expect("incoming edge").0;
            (p, value(m, &values, source))
        }).collect();
        for (p, v) in phis {
            values[p as usize] = v;
        }
        for &i in &blk.body {
            let got = match &m.insts[i as usize].op {
                Op::Bin(Bin::Add, a, b) =>
                    value(m, &values, *a).wrapping_add(value(m, &values, *b)),
                Op::Bin(Bin::Or, a, b) => value(m, &values, *a) | value(m, &values, *b),
                Op::Cmp(pred::IULT, a, b) =>
                    u32::from(value(m, &values, *a) < value(m, &values, *b)),
                Op::Load(V::Global(g)) => {
                    assert_eq!(m.globals[*g as usize].name, "choice");
                    u32::from(choice)
                }
                Op::Store(V::Global(g), v) => {
                    events.push(Event::Store(m.globals[*g as usize].name.clone(), value(m, &values, *v)));
                    0
                }
                Op::Call(f, args) => match m.funcs[*f as usize].name.as_str() {
                    "dx.op.waveAnyTrue" => {
                        assert_eq!(value(m, &values, args[0]), 113);
                        u32::from(value(m, &values, args[1]) != 0)
                    }
                    "dx.op.barrier" => {
                        events.push(Event::Barrier(value(m, &values, args[1])));
                        0
                    }
                    name => panic!("unexpected call {name}"),
                },
                other => panic!("unexpected operation {other:?}"),
            };
            values[i as usize] = got;
        }
        let next = match blk.term.expect("terminator") {
            Term::Br(to) => to,
            Term::CondBr(c, yes, no) =>
                if value(m, &values, c) != 0 { yes } else { no },
            Term::Ret => return events,
        };
        previous = block;
        block = next;
    }
    panic!("synthetic program did not terminate");
}

fn calls(m: &Module) -> usize {
    m.blocks.iter().flat_map(|b| &b.body)
        .filter(|&&i| matches!(m.insts[i as usize].op, Op::Call(..))).count()
}

#[test]
fn votes_false_removes_backedge_and_preserves_body() {
    for predicate in [Predicate::False, Predicate::FoldedFalse] {
        let Loop { mut shader, head, exit } = looped(predicate);
        let expected = vec![Event::Store("written".into(), 1), Event::Barrier(8)];
        assert_eq!(run(&shader.m, false), expected);
        shader.m.optimise(MODULE | VOTES_PASS);
        assert_eq!(run(&shader.m, false), expected);
        assert!(matches!(shader.m.blocks[head].term, Some(Term::Br(to)) if to == exit),
            "the literal-false vote left an impossible backedge");
        assert!(shader.m.blocks[head].phis.is_empty());
        assert_eq!(calls(&shader.m), 1, "the barrier must remain");
        shader.m.write();
    }
}

#[test]
fn votes_keep_false_backedge_without_the_flag() {
    for passes in [0, MODULE, ALL | HOIST | SELECTS | RUNS | TRAIL | GUARDS] {
        let Loop { mut shader, head, exit } = looped(Predicate::False);
        let expected = run(&shader.m, false);
        shader.m.optimise(passes);
        assert_eq!(run(&shader.m, false), expected);
        assert!(matches!(shader.m.blocks[head].term, Some(Term::CondBr(_, yes, no))
            if yes == head && no == exit));
        assert_eq!(shader.m.blocks[head].phis.len(), 1);
        assert_eq!(calls(&shader.m), 2);
    }
}

#[test]
fn votes_keep_variable_loop_and_its_stores() {
    let Loop { mut shader, head, exit } = looped(Predicate::ThreeTrips);
    let expected: Vec<_> = (1..=3).flat_map(|n| [
        Event::Store("written".into(), n), Event::Barrier(8),
    ]).collect();
    assert_eq!(run(&shader.m, false), expected);
    shader.m.optimise(MODULE | VOTES_PASS);
    assert_eq!(run(&shader.m, false), expected);
    assert!(matches!(shader.m.blocks[head].term, Some(Term::CondBr(_, yes, no))
        if yes == head && no == exit));
    assert_eq!(shader.m.blocks[head].phis.len(), 1);
    assert_eq!(calls(&shader.m), 2);
    shader.m.write();
}

#[test]
fn votes_prune_only_the_impossible_incoming() {
    let mut shader = Shader::new(false);
    let (i32t, i1) = (shader.t.i32, shader.t.i1);
    let entry = shader.entry;
    let out = shader.m.global("written", i32t, 3);
    let input = shader.m.global("choice", i1, 3);
    let choice = shader.m.load(entry, input);
    let (voting, other, join, exit) = (
        shader.m.new_block(), shader.m.new_block(),
        shader.m.new_block(), shader.m.new_block(),
    );
    shader.m.terminate(entry, Term::CondBr(choice, voting, other));
    let (seven, lost, first, second) = (
        shader.m.i32(7), shader.m.i32(42), shader.m.i32(111), shader.m.i32(222),
    );
    shader.m.store(voting, out, first);
    let no = shader.m.bool(false);
    let vote = shader.op(voting, "waveAnyTrue", Attr::NoUnwind, i1, 113, &[no]);
    shader.m.terminate(voting, Term::CondBr(vote, join, exit));
    shader.m.store(other, out, second);
    shader.m.terminate(other, Term::Br(join));
    let picked = shader.m.phi(join, i32t);
    shader.m.set_phi(picked, vec![(lost, voting), (seven, other)]);
    shader.m.store(join, out, picked);
    shader.m.terminate(join, Term::Br(exit));
    shader.m.terminate(exit, Term::Ret);
    let expected = [
        vec![Event::Store("written".into(), 222), Event::Store("written".into(), 7)],
        vec![Event::Store("written".into(), 111)],
    ];
    for (n, &choice) in [false, true].iter().enumerate() {
        assert_eq!(run(&shader.m, choice), expected[n]);
    }
    shader.m.optimise(MODULE | VOTES_PASS);
    for (n, &choice) in [false, true].iter().enumerate() {
        assert_eq!(run(&shader.m, choice), expected[n]);
    }
    assert!(matches!(shader.m.blocks[voting].term, Some(Term::Br(to)) if to == exit));
    assert!(shader.m.blocks[join].phis.is_empty());
    assert!(!shader.m.blocks[join].body.is_empty(), "the other predecessor still reaches its store");
    shader.m.write();
}

#[derive(Debug, Clone, Copy)]
enum OtherCall {
    Name, Suffix, Opcode, OpcodeWidth, OpcodeFloat, OpcodeVariable,
    True, Undef, PredicateWidth, PredicateVariable, NonCanonicalFalse,
    ReturnType, OpcodeParameter, PredicateParameter, ParameterArity,
    MissingArgument, ExtraArgument, ResultType, Body,
    ReadNone, ReadOnly, NoDuplicate, NoAttribute,
}

#[test]
fn votes_reject_other_calls() {
    use OtherCall::*;
    for case in [
        Name, Suffix, Opcode, OpcodeWidth, OpcodeFloat, OpcodeVariable,
        True, Undef, PredicateWidth, PredicateVariable, NonCanonicalFalse,
        ReturnType, OpcodeParameter, PredicateParameter, ParameterArity,
        MissingArgument, ExtraArgument, ResultType, Body,
        ReadNone, ReadOnly, NoDuplicate, NoAttribute,
    ] {
        let mut shader = Shader::new(false);
        let (i32t, i1) = (shader.t.i32, shader.t.i1);
        let i64t = shader.m.int(64);
        let b = shader.entry;
        let mut opcode = shader.m.i32(113);
        let mut predicate = shader.m.bool(false);
        let mut name = "dx.op.waveAnyTrue";
        let mut ret = i1;
        let mut params = vec![i32t, i1];
        let mut attr = Some(Attr::NoUnwind);
        let mut body = false;
        match case {
            Name => name = "waveAnyTrue",
            Suffix => name = "dx.op.waveAnyTrue.i1",
            Opcode => opcode = shader.m.i32(114),
            OpcodeWidth => opcode = shader.m.int_const(i64t, 113),
            OpcodeFloat => opcode = shader.m.f32(113f32.to_bits()),
            OpcodeVariable => {
                let p = shader.m.global("opcode", i32t, 3);
                opcode = shader.m.load(b, p);
            }
            True => predicate = shader.m.bool(true),
            Undef => predicate = shader.m.undef(i1),
            PredicateWidth => predicate = shader.m.i32(0),
            PredicateVariable => {
                let p = shader.m.global("predicate", i1, 3);
                predicate = shader.m.load(b, p);
            }
            NonCanonicalFalse => predicate = shader.m.int_const(i1, 2),
            ReturnType => ret = i32t,
            OpcodeParameter => params[0] = i64t,
            PredicateParameter => params[1] = i32t,
            ParameterArity => params.push(i1),
            Body => body = true,
            ReadNone => attr = Some(Attr::ReadNone),
            ReadOnly => attr = Some(Attr::ReadOnly),
            NoDuplicate => attr = Some(Attr::NoDuplicate),
            NoAttribute => attr = None,
            MissingArgument | ExtraArgument | ResultType => {}
        }
        let fty = shader.m.func_ty(ret, params);
        let f = shader.m.function(name, fty, attr, body);
        let mut args = vec![opcode, predicate];
        match case {
            MissingArgument => { args.pop(); }
            ExtraArgument => args.push(predicate),
            _ => {}
        }
        let got = shader.m.call(b, f, args);
        if matches!(case, ResultType) {
            let V::Inst(i) = got else { unreachable!() };
            shader.m.insts[i as usize].ty = i32t;
        }
        let V::Inst(i) = got else { unreachable!() };
        assert_eq!(shader.m.false_vote(i), None, "{case:?}");
        // Several cases deliberately violate the declaration. Only the matcher
        // sees them: general cleanup and the writer require well-typed IR.
    }
}

#[test]
fn votes_hot_reaches_shader_finish() {
    let finish = |hot| with_hot(hot, || looped(Predicate::False).shader.finish());
    let off = finish(0);
    let on = finish(VOTES_HOT);
    assert_ne!(on, off, "the public bit did not select the cleanup");
    assert!(on.len() < off.len(), "the constructed false loop was not reduced");
    assert_eq!(finish(0), off, "the test override escaped its scope");
}
