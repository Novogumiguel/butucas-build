//! Implicit-level samples in compute programs (`VICTORY_COMPUTE_IMPLICIT_LOD`): the level comes
//! from the coordinates of the quad of lanes, or, with the switch off, is level 0.

use super::host::{Dispatch, Host, Root, View};
use super::intersect_tests::build_compute_shader;
use super::{HostShader, TEST_COMPUTE_IMPLICIT_LOD};
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use windows::Win32::Graphics::Direct3D12::*;

const SIZE: usize = 64;
const MIPS: u16 = 7;
/// Lanes in the group: two quads.
const LANES: u32 = 8;
/// Texels the coordinate moves between neighbouring lanes in x.
const FOOTPRINT: f32 = 4.0;

/// Each lane samples at (column in its quad * footprint / SIZE, 0.5), so the x gradient is a footprint of
/// four texels: level 2, with the y gradient zero. Three forms, each stored for every lane:
/// `image_sample`, `image_sample_cl` with a least level of 3, `image_sample_b` with a bias of 1.
fn program() -> NativeProgram {
    let delta = FOOTPRINT / SIZE as f32;
    let mut words = vec![
        0xBE81_0380,
        0xBE83_0380, // s1, s3 = 0 (upper halves of the tables)
        0xF40C_0400,
        0xFA00_0000, // 2D SRV to s[16:23] from s[0:1]
        0xF408_0300,
        0xFA00_0020, // raw output UAV to s[12:15] from s[0:1]+32
        0xF408_0601,
        0xFA00_0000, // sampler to s[24:27] from s[2:3]
        0x3602_0081, // v_and_b32 v1, 1, v0: the lane's column in its quad
        0x7E02_0D01, // v_cvt_f32_u32 v1, v1
        0x1002_02FF,
        delta.to_bits(), // v_mul_f32 v1, delta, v1
        0x7E08_0301,     // v_mov_b32 v4, v1: the lane's x
        0x341E_0082,     // v_lshlrev_b32 v15, 2, v0: the lane's output byte offset
    ];
    let literal = |reg: u32, v: f32| [0x7E00_02FF | (reg << 17), v.to_bits()];
    let from_x = |reg: u32| [0x7E00_0304 | (reg << 17)];
    // (opcode, address words)
    let forms: [(u32, Vec<u32>); 3] = [
        (0x20, [from_x(1).to_vec(), literal(2, 0.5).to_vec()].concat()),
        (
            0x21,
            [from_x(1).to_vec(), literal(2, 0.5).to_vec(), literal(3, 3.0).to_vec()].concat(),
        ),
        (
            0x25,
            [literal(1, 1.0).to_vec(), from_x(2).to_vec(), literal(3, 0.5).to_vec()].concat(),
        ),
    ];
    for (i, (op, addr)) in forms.iter().enumerate() {
        words.extend(addr);
        // MIMG, 2D, dmask:R, address from v1, SRV s16, sampler s24, result v10.
        words.extend([0xF000_0108 | (op << 18), 0x00C4_0A01]);
        // buffer_store_dword v10, v15, s[12:15], 0 offen offset:i * lanes * 4
        words.extend([0xE070_1000 | (i as u32 * LANES * 4), 0x8003_0A0F]);
    }
    words.push(0xBF81_0000); // s_endpgm
    let table = |slot, user_data| RootParam {
        root: RootType::Table,
        table_offset_dwords: 0,
        sgprs: 1,
        base_register: 0,
        user_data,
        slot,
    };
    let range = |kind, at, words, slot, user_data| UsedResource {
        kind,
        root: RootType::Table,
        table_offset_dwords: at,
        lower_bound: 0,
        stride: 0,
        dwords: words,
        user_data,
        slot,
    };
    NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 16,
        layout: vec![table(0, 0), table(1, 2)],
        used: vec![
            range(ResourceType::Srv, 0, 8, 0, 0),
            range(ResourceType::Uav, 8, 4, 0, 0),
            range(ResourceType::Sampler, 0, 4, 1, 2),
        ],
        io: StageIo::Cs(ComputeIo {
            rsrc2: 3 << 1,
            threads: [LANES, 1, 1],
        }),
        code: words.into_iter().flat_map(u32::to_le_bytes).collect(),
    }
}

fn translate(on: bool) -> HostShader {
    let was = TEST_COMPUTE_IMPLICIT_LOD.replace(Some(on));
    let built = build_compute_shader(&program());
    TEST_COMPUTE_IMPLICIT_LOD.set(was);
    built.expect("translates").0
}

/// The switch changes the program, and the program is counted with it on or off.
#[test]
fn the_switch_takes_the_other_form_and_the_program_is_counted() {
    let off = translate(false);
    let on = translate(true);
    assert_ne!(off.dxil, on.dxil);
    let counts = super::compute_implicit_counts();
    let (_, n) = counts.iter().find(|(t, _)| *t == [LANES, 1, 1]).expect("counted");
    assert!(*n >= 2, "once for each translation");
}

/// Off: level 0 (and a bias is the level). On: the level the neighbours' coordinates give,
/// 2, with the least level of 3, and with the bias of 1 added.
#[test]
fn lanes_give_the_level() {
    let texels: Vec<_> = (0..MIPS)
        .flat_map(|mip| std::iter::repeat_n([f32::from(mip); 4], (SIZE >> mip).pow(2)))
        .collect();
    let sampler = D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: f32::MAX,
        MaxAnisotropy: 1,
        ..Default::default()
    };
    for (name, warp) in [("WARP", true), ("hardware", false)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {name} device; skipped");
            continue;
        };
        // The translation holds the console's wave of 32 (a `WaveSize` the device must have).
        let mut waves = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
        // SAFETY: waves is the correctly sized output for this feature query.
        unsafe {
            host.device
                .CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS1,
                    (&raw mut waves).cast(),
                    size_of_val(&waves) as u32,
                )
                .expect("wave capabilities");
        }
        if waves.WaveLaneCountMin > 32 || waves.WaveLaneCountMax < 32 {
            eprintln!("{name} has no waves of 32; skipped");
            continue;
        }
        for (on, expected) in [(false, [0.0, 0.0, 1.0]), (true, [2.0, 3.0, 3.0])] {
            let shader = translate(on);
            let (root, pso) = host.compute_pipeline(&shader).unwrap_or_else(|e| panic!("{name} switch={on}: {e:?}"));
            let out = host
                .dispatch(
                    &root,
                    &pso,
                    &Dispatch {
                        roots: vec![(
                            0,
                            Root::Constants(vec![0; shader.user_data_dwords() as usize]),
                        )],
                        views: &[
                            View::Mipped(SIZE as u32, SIZE as u32, MIPS, &texels),
                            View::RawUav(3 * LANES),
                        ],
                        samplers: &[sampler],
                        groups: [1, 1, 1],
                    },
                )
                .unwrap();
            let levels: Vec<_> = out[0].iter().copied().map(f32::from_bits).collect();
            for (form, want) in expected.into_iter().enumerate() {
                for lane in 0..LANES as usize {
                    assert_eq!(
                        levels[form * LANES as usize + lane],
                        want,
                        "{name} switch={on} form {form} lane {lane}"
                    );
                }
            }
        }
    }
}
