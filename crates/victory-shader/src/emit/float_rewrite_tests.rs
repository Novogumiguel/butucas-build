//! Bitwise differential coverage of the exact float rewrites ported from
//! Mandy 52db6f8d (trustno1-coder/VIctory-NVIDIA d08360e3, mizzied).
//! Every shader is constructed here; no title shader bytes are used.

use super::*;

const INPUTS: [u32; 26] = [
    0,
    0x8000_0000,
    1,
    0x8000_0001,
    0x007F_FFFF,
    0x807F_FFFF,
    0x0080_0000,
    0x8080_0000,
    (-7.0f32).to_bits(),
    (-1.0f32).to_bits(),
    (-0.5f32).to_bits(),
    0.5f32.to_bits(),
    1.0f32.to_bits(),
    1.5f32.to_bits(),
    2.0f32.to_bits(),
    3.0f32.to_bits(),
    0x7F7F_FFFF,
    0xFF7F_FFFF,
    0x7F80_0000,
    0xFF80_0000,
    0x7FC0_0000,
    0x7FC1_2345,
    0xFFC0_0001,
    0x7F80_0001,
    0xFF80_0001,
    0xFFFF_FFFF,
];

fn compile(body: &[u32], rewrites: (bool, bool)) -> HostShader {
    struct Restore {
        rewrites: Option<(bool, bool)>,
        rdna: Option<u32>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            lower::TEST_FLOAT_REWRITES.set(self.rewrites);
            lower::TEST_RDNA.set(self.rdna);
        }
    }
    let _restore = Restore {
        rewrites: lower::TEST_FLOAT_REWRITES.replace(Some(rewrites)),
        rdna: lower::TEST_RDNA.replace(Some(0)),
    };
    build_valu_cs(body)
}

fn max_min_body(op: u16, constant: u32, first: bool) -> Vec<u32> {
    let mut body = vec![vop1(0x001, 5, 255), constant];
    let (a, b) = if first { (vgpr(5), vgpr(1)) } else { (vgpr(1), vgpr(5)) };
    body.extend_from_slice(&vop3(op, 0, a, b, 0));
    body
}

fn med3_body(c1: u32, c2: u32, variable: usize) -> Vec<u32> {
    let mut body = vec![vop1(0x001, 5, 255), c1, vop1(0x001, 6, 255), c2];
    let mut operands = [vgpr(1), vgpr(5), vgpr(6)];
    operands.swap(0, variable);
    body.extend_from_slice(&vop3(0x157, 0, operands[0], operands[1], operands[2]));
    body
}

fn compare_bits(name: &str, body: &[u32], rewrites: (bool, bool), smaller: bool) {
    let general = compile(body, (false, false));
    let rewritten = compile(body, rewrites);
    assert!(
        rewritten.dxil.len() <= general.dxil.len(),
        "{name}: rewrite grew DXIL from {} to {} bytes",
        general.dxil.len(),
        rewritten.dxil.len(),
    );
    if smaller {
        assert!(
            rewritten.dxil.len() < general.dxil.len(),
            "{name}: the canonical rewrite must remove DXIL",
        );
    }
    let cases: Vec<_> = INPUTS.into_iter().map(|x| [x, 0, 0, 0]).collect();
    let mut expected = std::collections::BTreeMap::new();
    run_cases(&general, &cases, |backend, i, _, bits| {
        expected.insert((backend.to_owned(), i), bits);
    });
    assert_eq!(
        expected.len(),
        cases.len() * 2,
        "{name}: both hardware and WARP must execute the reference",
    );
    let mut checked = 0;
    run_cases(&rewritten, &cases, |backend, i, inputs, bits| {
        let want = expected[&(backend.to_owned(), i)];
        assert_eq!(
            bits, want,
            "{backend}: {name}, input {:#010x}, rewritten {bits:#010x}, general {want:#010x}",
            inputs[0],
        );
        checked += 1;
    });
    assert_eq!(checked, expected.len(), "{name}: both backends must execute the rewrite");
    eprintln!(
        "{name}: DXIL {} -> {} bytes; {checked} bit-exact stores on hardware and WARP",
        general.dxil.len(),
        rewritten.dxil.len(),
    );
}

#[test]
fn minmax_nonzero_matches_general_bits() {
    // Both operand orders, both operations, and constants whose bits defeat the
    // two-zero test even if a host flushes subnormals or quiets a signaling NaN.
    let cases = [
        ("max one first", 0x110, 1.0f32.to_bits(), true, true),
        ("min one last", 0x10F, 1.0f32.to_bits(), false, true),
        ("max negative one last", 0x110, (-1.0f32).to_bits(), false, true),
        ("min negative one first", 0x10F, (-1.0f32).to_bits(), true, true),
        ("max subnormal first", 0x110, 1, true, false),
        ("min negative subnormal last", 0x10F, 0x8000_0001, false, false),
        ("max infinity last", 0x110, 0x7F80_0000, false, false),
        ("min negative infinity first", 0x10F, 0xFF80_0000, true, false),
        ("max quiet NaN last", 0x110, 0x7FC1_2345, false, false),
        ("min signaling NaN first", 0x10F, 0x7F80_0001, true, false),
        ("max negative quiet NaN first", 0x110, 0xFFC0_0001, true, false),
        ("min negative signaling NaN last", 0x10F, 0xFF80_0001, false, false),
    ];
    for (name, op, constant, first, smaller) in cases {
        compare_bits(name, &max_min_body(op, constant, first), (true, false), smaller);
    }
}

#[test]
fn med3_clamp_matches_general_bits() {
    let (low, high) = ((-1.0f32).to_bits(), 2.0f32.to_bits());
    for variable in 0..3 {
        compare_bits(
            &format!("med3 normal bounds, variable {variable}"),
            &med3_body(low, high, variable),
            (false, true),
            true,
        );
    }
    let cases = [
        ("med3 reversed bounds", high, low, 0),
        ("med3 both infinities", 0xFF80_0000, 0x7F80_0000, 0),
        ("med3 positive infinite bound", 1.0f32.to_bits(), 0x7F80_0000, 1),
        ("med3 negative infinite bound", 0xFF80_0000, low, 2),
        ("med3 equal normal bounds", 1.0f32.to_bits(), 1.0f32.to_bits(), 0),
        ("med3 equal negative infinities", 0xFF80_0000, 0xFF80_0000, 1),
        ("med3 equal positive infinities", 0x7F80_0000, 0x7F80_0000, 2),
    ];
    for (name, c1, c2, variable) in cases {
        compare_bits(name, &med3_body(c1, c2, variable), (false, true), false);
    }
}

#[test]
fn exceptional_bounds_and_variable_forms_keep_general_dxil() {
    let unchanged = |name: &str, body: &[u32]| {
        let general = compile(body, (false, false));
        let rewritten = compile(body, (true, true));
        assert_eq!(rewritten.dxil, general.dxil, "{name}: must retain the general form");
    };
    for op in [0x110, 0x10F] {
        for zero in [0, 0x8000_0000] {
            for first in [false, true] {
                unchanged("max/min with a zero constant", &max_min_body(op, zero, first));
            }
        }
        unchanged("max/min with two variables", &vop3(op, 0, vgpr(1), vgpr(2), 0));
    }
    // A rejected constant in either bound, and the variable in every position.
    for bound in [0, 0x8000_0000, 1, 0x8000_0001, 0x007F_FFFF, 0x7FC1_2345, 0x7F80_0001] {
        for variable in 0..3 {
            unchanged(
                "med3 with a zero, subnormal or NaN bound",
                &med3_body(bound, 1.0f32.to_bits(), variable),
            );
            unchanged(
                "med3 with a reversed exceptional bound",
                &med3_body(1.0f32.to_bits(), bound, variable),
            );
        }
    }
    unchanged("med3 with three variables", &vop3(0x157, 0, vgpr(1), vgpr(2), vgpr(3)));
    unchanged("med3 with two variables", &vop3(0x157, 0, vgpr(1), vgpr(2), 242));
    unchanged("med3 with three constants", &vop3(0x157, 0, 243, 242, 244));
}

