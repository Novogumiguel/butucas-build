//! SELECTS must not restore an undef arm from its pre-fold snapshot.

use super::*;

fn dominated(reverse: bool, literal: bool, poison: bool) -> (Saved, V) {
    let mut case = saved(reverse, poison);
    let picked = stored(&case.shader.m, case.output);
    if literal {
        let V::Inst(i) = picked else { panic!("select") };
        let Op::Select(c, t, f) = case.shader.m.insts[i as usize].op else {
            panic!("select")
        };
        case.shader.m.insts[i as usize].op = Op::Select(
            c,
            if reverse { case.absent } else { t },
            if reverse { f } else { case.absent },
        );
    }
    let write = case.shader.m.new_block();
    let done = case.shader.m.new_block();
    let (yes, no) = if reverse {
        (write, done)
    } else {
        (done, write)
    };
    case.shader
        .m
        .terminate(case.exit, Term::CondBr(case.guard, yes, no));
    let output = case
        .shader
        .m
        .global("dominated_output", case.shader.t.i32, 3);
    case.shader.m.store(write, output, picked);
    case.shader.m.terminate(write, Term::Br(done));
    case.shader.m.terminate(done, Term::Ret);
    (case, output)
}

fn combinations() -> [u32; 3] {
    [
        MODULE | VOTES_PASS | SELECTS,
        MODULE | VOTES_PASS | SELECTS | RUNS,
        ALL | HOIST | SELECTS | RUNS | TRAIL | GUARDS | VOTES_PASS,
    ]
}

#[test]
fn votes_undef_selects_refreshes_literal_arms() {
    for passes in combinations() {
        for reverse in [false, true] {
            for poison in [false, true] {
                let (mut case, output) = dominated(reverse, true, poison);
                case.shader.m.optimise(passes);
                zero(
                    &case.shader.m,
                    stored(&case.shader.m, output),
                    case.shader.t.i32,
                );
                case.shader.m.write();
            }
        }
    }
}

#[test]
fn votes_undef_selects_keeps_a_phi_arm_until_it_is_resolved() {
    for passes in combinations() {
        for reverse in [false, true] {
            for poison in [false, true] {
                let (mut case, output) = dominated(reverse, false, poison);
                case.shader.m.optimise(passes);
                assert!(case.shader.m.blocks[case.head].phis.is_empty());
                zero(
                    &case.shader.m,
                    stored(&case.shader.m, output),
                    case.shader.t.i32,
                );
                case.shader.m.write();
            }
        }
    }
}

#[test]
fn votes_undef_selects_still_extracts_a_defined_phi_replacement() {
    for passes in combinations() {
        for reverse in [false, true] {
            let (mut case, output) = dominated(reverse, false, false);
            let replacement = case.shader.m.i32(77);
            let phi = case.shader.m.blocks[case.head].phis[0];
            let Op::Phi(incoming) = &mut case.shader.m.insts[phi as usize].op else {
                panic!("phi")
            };
            for (value, _) in incoming {
                if *value == case.absent {
                    *value = replacement;
                }
            }
            case.shader.m.optimise(passes);
            assert_eq!(stored(&case.shader.m, output), replacement);
            case.shader.m.write();
        }
    }
}

#[cfg(windows)]
fn validator_missing_arm(reverse: bool) -> Shader {
    let mut shader = validator_program(reverse);
    // The original fixture writes only the defined arm. This variant observes
    // the other arm, for which choosing zero is a permitted undef refinement.
    let branch = shader
        .m
        .blocks
        .iter()
        .enumerate()
        .find_map(|(b, block)| match block.term {
            Some(Term::CondBr(c, t, f)) if t != b && f != b => Some((b, c, t, f)),
            _ => None,
        })
        .expect("the branch after the loop");
    shader
        .m
        .terminate(branch.0, Term::CondBr(branch.1, branch.3, branch.2));
    shader
}

#[cfg(windows)]
#[test]
#[ignore = "requires DXIL validator; run by exact name to reject an unavailable validator"]
fn votes_undef_selects_dxil_validates_hot_combinations() {
    use crate::emit::validator::Validator;
    let mut validator = Validator::load(Validator::default_path().as_deref())
        .expect("DXIL validation is mandatory for the SELECTS regression");
    let all = crate::emit::parse_hot(Some("1"));
    assert_eq!(all, crate::emit::hot::ALL);
    for reverse in [false, true] {
        for (setting, hot) in [
            ("0", 0),
            ("64", VOTES_HOT),
            ("80", VOTES_HOT | crate::emit::hot::RUNS),
            ("1", all),
        ] {
            let mut dxil = with_hot(hot, || validator_missing_arm(reverse).finish());
            validator
                .validate(&mut dxil)
                .expect("VOTES/SELECTS undef loop DXIL validation");
            eprintln!(
                "VOTES undef combo validated setting={setting} bits={hot} reverse={reverse} bytes={}",
                dxil.len()
            );
        }
    }
}
