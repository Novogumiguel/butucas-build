//! A certificate for independent host waves must preserve a console wave's shared counter.
//! The input buffer and instruction words are synthetic; paired execution supplies an exact
//! control before the certified local form and the production selector are compared with it.

use super::*;
use crate::ShaderError;

const LANES: usize = 64;
const WORDS: usize = LANES + 1;

#[derive(Clone, Copy, Debug)]
enum Guard {
    LoadedZero,
    FirstOrThreadOne,
    FirstAndThreadZero,
    FirstOnly,
}

impl Guard {
    fn total(self, repeat: bool) -> u32 {
        let rounds = (LANES * (LANES + 1) / 2) as u32;
        match (self, repeat) {
            (Self::LoadedZero, _) => 64 * 64,
            (Self::FirstOrThreadOne, false) => 2 * 64,
            (Self::FirstOrThreadOne, true) => rounds + 64,
            (Self::FirstOnly, true) => rounds,
            (Self::FirstAndThreadZero | Self::FirstOnly, _) => 64,
        }
    }
}

fn counter(guard: Guard, repeat: bool) -> NativeProgram {
    let mut body = vec![
        vop1(1, 3, 0x80), // shared counter address
        vop1(1, 6, 0x80),
        0xBE8C_047E, // s_mov_b64 s[12:13], exec
        0x7D24_0080, // v_cmpx_eq_i32 exec, 0, v0: only global thread 0 initializes
    ];
    body.extend_from_slice(&ds(DS_WRITE_B32, 0, 3, 6));
    body.extend_from_slice(&[
        0xBEFE_040C, // s_mov_b64 exec, s[12:13]
        S_BARRIER,
    ]);
    match guard {
        Guard::LoadedZero => {
            // Word 0 remains zero throughout the dispatch. A load keeps the purported lane
            // number opaque to the compiler, while every console lane compares equal to first.
            body.extend_from_slice(&[
                0xE030_0000, 0x8002_0500, // buffer_load_dword v5, off, s[8:11], 0
                0xBF8C_0F70, // s_waitcnt vmcnt(0)
            ]);
        }
        Guard::FirstOrThreadOne | Guard::FirstAndThreadZero | Guard::FirstOnly => {
            body.extend_from_slice(&vop3(0x365, 2, 0xC1, 0x80, 0)); // mbcnt_lo -1, 0
            body.extend_from_slice(&vop3(0x366, 5, 0xC1, vgpr(2), 0)); // mbcnt_hi -1, v2
        }
    }
    if repeat {
        // Lane t stays active for t+1 rounds. Each full-wave first-only
        // reservation therefore adds up to 1+...+64, independent of scheduling.
        body.extend_from_slice(&[
            vop2(0x25, 2, 0x81, 0), // v_add_nc_u32 v2, 1, v0
            0xBE96_047E, // s_mov_b64 s[22:23], exec
        ]);
    }
    let loop_head = body.len();
    body.extend_from_slice(&[
        0xBE8E_107E, // s_bcnt1_i32_b64 s14, exec
        0xBE90_147E, // s_ff1_i32_b64 s16, exec
        0xBE92_047E, // s_mov_b64 s[18:19], exec
        vop1(1, 6, sgpr(14)),
    ]);
    match guard {
        Guard::LoadedZero | Guard::FirstOnly => {
            body.push(0x7D24_0A10); // v_cmpx_eq_i32 exec, s16, v5
        }
        Guard::FirstOrThreadOne | Guard::FirstAndThreadZero => {
            // The extra condition names a global thread. Using a host-local
            // lane would select the same number of reservations in both halves.
            let (compare, combine) = if matches!(guard, Guard::FirstOrThreadOne) {
                (0x7D04_0081, 0x11) // thread 1, OR
            } else {
                (0x7D04_0080, 0x0F) // thread 0, AND: omit the upper half's reservation
            };
            body.extend_from_slice(&[
                0x7D04_0A10, // v_cmp_eq_i32 vcc, s16, v5
                0xBE94_046A, // s_mov_b64 s[20:21], vcc
                compare, // v_cmp_eq_i32 vcc, global thread, v0
                sop2(combine, 20, 20, 106),
                sop2(0x0F, 126, 20, 18), // s_and_b64 exec, s[20:21], s[18:19]
            ]);
        }
    }
    body.extend_from_slice(&ds(0x20, 7, 3, 6)); // ds_add_rtn_u32 v7, v3, v6
    body.push(0xBEFE_0412); // s_mov_b64 exec, s[18:19]
    if repeat {
        body.extend_from_slice(&[
            vop2(0x25, 2, 0xC1, 2), // v_add_nc_u32 v2, -1, v2
            0x7D82_0480, // v_cmp_lt_u32 vcc, 0, v2
            sop2(0x0F, 126, 106, 126), // s_and_b64 exec, vcc, exec
        ]);
        let back = i16::try_from(loop_head as isize - body.len() as isize - 1).expect("loop branch fits");
        body.push(0xBF89_0000 | u32::from(back as u16)); // s_cbranch_execnz loop_head
        body.push(0xBEFE_0416); // s_mov_b64 exec, s[22:23]
    }
    body.push(S_BARRIER);
    body.extend_from_slice(&ds(DS_READ_B32, 1, 3, 0));
    body.extend_from_slice(&[
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
        vop2(0x1A, 7, 0x82, 0), // one output dword per global thread
        0xE070_1004, 0x8002_0107, // buffer_store_dword v1, v7, s[8:11], 0 offen offset:4
        S_ENDPGM,
    ]);
    let mut native = native_cs(&body, LANES as u32, 512);
    native.wave64 = true;
    native
}

fn certificate(guard: Guard) -> Result<(), (usize, &'static str)> {
    let native = counter(guard, false);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("counter IR");
    let st = structure::structure(&p).expect("counter structure");
    lower::wave_local(&p, &st)
}

#[test]
fn wave_local_certificate_rejects_a_loaded_lane_number() {
    let got = certificate(Guard::LoadedZero);
    assert!(got.is_err(), "an arbitrary VGPR was certified as the lane number: {got:?}");
}

#[test]
fn wave_local_certificate_rejects_an_extra_lane_in_the_first_mask() {
    let got = certificate(Guard::FirstOrThreadOne);
    assert!(got.is_err(), "first OR another lane was certified as first-only: {got:?}");
}

#[test]
fn wave_local_certificate_rejects_an_extra_condition_on_the_first_mask() {
    let got = certificate(Guard::FirstAndThreadZero);
    assert!(got.is_err(), "first AND another condition may omit a host wave's reservation: {got:?}");
}

#[test]
fn wave_local_certificate_keeps_the_canonical_first_lane_idiom() {
    assert_eq!(certificate(Guard::FirstOnly), Ok(()));
}

#[test]
fn wave_local_loop_latch_is_inside_its_lane_branch_region() {
    let native = counter(Guard::FirstOnly, true);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("counter IR");
    let st = structure::structure(&p).expect("counter structure");
    let latch = p.blocks.iter().enumerate().find_map(|(b, block)| {
        matches!(block.exit, ir::Exit::Branch { taken, not_taken } if taken == b || not_taken == b)
            .then_some(b)
    }).expect("the synthetic loop closes in its own block");
    assert!(!st.wide.contains(&latch), "the initial loop must remain per lane");
    assert!(lower::branches_around_each(&st, &[latch]).contains(&latch),
        "a barrier in the latch needs the loop itself to run wave-wide");
}

fn execute(host: &Host, shader: &HostShader, guard: Guard, form: &str) -> [u32; LANES] {
    let (root, pso) = host.compute_pipeline(shader)
        .unwrap_or_else(|e| panic!("{guard:?} {form}: compute pipeline: {e}"));
    let mut ud = vec![0; shader.user_data_dwords().max(1) as usize];
    for u in &shader.user_data {
        ud[u.index as usize] = match (u.root, u.slot) {
            (RootType::Constants, 0) | (RootType::Table, 1) => 0,
            other => panic!("unexpected counter user data {other:?}"),
        };
    }
    let out = host.dispatch(&root, &pso, &Dispatch {
        roots: vec![(0, Root::Constants(ud))],
        views: &[View::RawUav(WORDS as u32)],
        samplers: &[],
        groups: [1, 1, 1],
    }).unwrap_or_else(|e| panic!("{guard:?} {form}: dispatch: {e}"));
    assert_eq!(out[0][0], 0, "{guard:?} {form}: the loaded input word changed");
    out[0][1..WORDS].try_into().expect("one output per console lane")
}

fn check_counter(guard: Guard, repeat: bool) {
    let (paired, local, selected, certified) = super::super::with_test_host_wave(32, || {
        let native = counter(guard, repeat);
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("counter IR");
        let st = structure::structure(&p).expect("counter structure");
        let io = io::raise(&p, &native).expect("counter IO");
        let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("counter resources");
        let c = crate::Container { digest: [0; 16], version: (1, 0), parts: Vec::new() };
        let certified = lower::wave_local(&p, &st);
        let emit = || resource::with_proven(&res.proven, || {
            super::super::emit_program(&c, &native, &p, &st, &io, &res)
        });
        let original = emit().map(|(_, wave)| wave);
        eprintln!("wave-local {guard:?}, loop={repeat}: certificate={certified:?}, original={original:?}");
        let paired = super::super::paired_form(&c, &native, &p).expect("exact paired counter");
        let local = match lower::with_local_waves(emit) {
            Ok((shader, Some(32))) => Some(shader),
            Err(ShaderError::Unsupported { what, offset })
                if repeat && lower::needs_every_lane(what) =>
            {
                eprintln!("wave-local {guard:?}, loop=true: local refused at {offset:#x}: {what}");
                None
            }
            Ok((_, Some(64))) if repeat => {
                eprintln!("wave-local {guard:?}, loop=true: local still needs 64 host lanes; not executable on this host");
                None
            }
            Ok((_, wave)) => panic!("{guard:?}: the local control needs 32-lane host waves, got {wave:?}"),
            Err(e) => panic!("{guard:?}: forced local counter: {e}"),
        };
        let (selected, paired_enabled) = super::super::with_test_paired_lanes(true, || {
            let selected = super::super::emit_forms(&c, &native, &p, &st, &io, &res)
                .expect("production counter selection");
            (selected, super::super::paired_lanes())
        });
        eprintln!(
            "wave-local {guard:?}, loop={repeat}: option={:?}, paired_enabled={}, selected_matches_paired={}, selected_matches_local={}, barriers paired/local/selected={:?}/{:?}/{:?}",
            std::env::var_os("VICTORY_WAVE_LOCAL"), paired_enabled,
            selected.dxil == paired.dxil, local.as_ref().is_some_and(|shader| selected.dxil == shader.dxil),
            super::super::barriers_of(&paired.dxil), local.as_ref().and_then(|shader| super::super::barriers_of(&shader.dxil)),
            super::super::barriers_of(&selected.dxil),
        );
        for (form, shader) in [("paired", Some(&paired)), ("local", local.as_ref()), ("selected", Some(&selected))] {
            let Some(shader) = shader else { continue };
            if let Ok(mut validator) = validator::Validator::load(validator::Validator::default_path().as_deref()) {
                let mut dxil = shader.dxil.clone();
                validator.validate(&mut dxil)
                    .unwrap_or_else(|e| panic!("{guard:?} {form}: DXIL validation: {e}"));
            }
        }
        (paired, local, selected, certified)
    });
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let host = Host::new(false).unwrap_or_else(|e| {
        panic!("wave-local regression requires an SM6.6 hardware device; execution cannot be skipped: {e}")
    });
    let want = [guard.total(repeat); LANES];
    let exact = execute(&host, &paired, guard, "paired");
    assert_eq!(exact, want, "{guard:?}: the exact control disagrees with console semantics");
    let independent = local.as_ref().map(|shader| execute(&host, shader, guard, "local"));
    let actual = execute(&host, &selected, guard, "selected");
    eprintln!("wave-local {guard:?}, loop={repeat}: console={}, paired={exact:?}, local={independent:?}, selected={actual:?}", guard.total(repeat));
    assert_eq!(actual, want, "{guard:?}: the production selector changed the console counter");
    if let Some(independent) = independent && certified.is_ok() {
        assert_eq!(independent, want, "{guard:?}: the certificate admitted a different console counter");
    }
}

#[test]
fn wave_local_loaded_lane_preserves_the_console_counter() {
    check_counter(Guard::LoadedZero, false);
}

#[test]
fn wave_local_extra_lane_preserves_the_console_counter() {
    check_counter(Guard::FirstOrThreadOne, false);
}

#[test]
fn wave_local_subset_of_first_lanes_preserves_the_console_counter() {
    check_counter(Guard::FirstAndThreadZero, false);
}

#[test]
fn wave_local_first_lane_keeps_independent_reservations_equivalent() {
    check_counter(Guard::FirstOnly, false);
}

#[test]
fn wave_local_loop_loaded_lane_preserves_the_console_counter() {
    check_counter(Guard::LoadedZero, true);
}

#[test]
fn wave_local_loop_extra_lane_preserves_the_console_counter() {
    check_counter(Guard::FirstOrThreadOne, true);
}

#[test]
fn wave_local_loop_subset_of_first_lanes_preserves_the_console_counter() {
    check_counter(Guard::FirstAndThreadZero, true);
}

#[test]
fn wave_local_loop_first_lane_keeps_independent_reservations_equivalent() {
    check_counter(Guard::FirstOnly, true);
}
