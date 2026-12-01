//! Opt-in compatibility hooks for known title builds.
//!
//! LOCAL: copied from vitutu1/victory-perf crates/victory-loader/src/hooks.rs, which ported it from
//! ZigZagBoi1/ScarlettPort (`runtime/victory`, GPL-3.0-or-later).
//! Nothing of the title itself is kept here (asset policy): the build's hash, the places and the bytes
//! expected there lie in the user's `title` folder ([`victory_core::title`]). Every hook checks the build's
//! hash and the exact bytes it replaces, and does nothing otherwise, and without the facts.

use victory_core::title;
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// Environment variable that turns the watchdog hook on.
pub(crate) const NO_WATCHDOG_ENV: &str = "VICTORY_NO_WATCHDOG";

/// One code patch: `rva` must hold exactly `expect` before `new` is written.
struct Patch {
    what: &'static str,
    rva: usize,
    expect: Vec<u8>,
    new: Vec<u8>,
}

/// The patch `what` at the place of the title's facts under `key` (`<key>.rva`, `<key>.expect`).
fn patch_at(what: &'static str, key: &str, new: Vec<u8>) -> Option<Patch> {
    Some(Patch {
        what,
        rva: usize::try_from(title::number(&format!("{key}.rva"))?).ok()?,
        expect: title::bytes(&format!("{key}.expect"))?,
        new,
    })
}

/// The title's watchdog thread ends the process on purpose when its main
/// thread has not advanced for about 30 one-second ticks. Two places do it:
/// the handler it calls (a store to address 0) and, when the handler
/// returns or is unset, a fallback right after the call (the same store, then
/// `int3`). Jumping over the whole block returns the loop to its normal
/// path (`watchdog.a.new` is that jump); the second patch makes the handler
/// harmless if something else calls it (an eleven-byte NOP).
fn watchdog() -> Vec<Patch> {
    [
        title::bytes("watchdog.a.new").and_then(|new| patch_at("watchdog: skip the call and the fallback fault", "watchdog.a", new)),
        patch_at("watchdog: handler's deliberate fault", "watchdog.b", vec![0x66, 0x66, 0x2E, 0x0F, 0x1F, 0x84, 0, 0, 0, 0, 0]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Applies the watchdog patches whose bytes match. Returns how many applied.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title
/// code is running yet.
pub(crate) unsafe fn disarm_watchdog(base: usize, hash: &blake3::Hash) -> usize {
    if !crate::prepare::known_build(hash) {
        return 0;
    }
    watchdog()
        .iter()
        // SAFETY: forwarded from this function's contract.
        .filter(|p| unsafe { apply(base, p) })
        .count()
}

/// Environment variable that pins the title's internal render scale
/// (`0.2..=1.0` of the output size). Testing lever, off by default.
pub(crate) const RENDER_SCALE_ENV: &str = "VICTORY_RENDER_SCALE";
/// Environment variable that makes the title use its own temporal upscaler
/// on every console profile (Series S otherwise picks FSR).
pub(crate) const OWN_UPSCALER_ENV: &str = "VICTORY_OWN_UPSCALER";

/// The upscaler choice: a load of the own upscaler's number, then a conditional
/// move (FSR when the profile asks for it). NOPing the move keeps the own one.
fn own_upscaler() -> Option<Patch> {
    patch_at("upscaler: always the title's own", "levers.own_upscaler", vec![0x0F, 0x1F, 0x00])
}

/// Read-only float constants of this build usable as the FSR scale (`levers.fsr_scales`, each
/// `"<value> <rva>"`): value, RVA.
fn fsr_scales() -> Vec<(f32, usize)> {
    title::list("levers.fsr_scales")
        .iter()
        .filter_map(|entry| {
            let (value, rva) = entry.split_once(' ')?;
            Some((value.parse().ok()?, usize::from_str_radix(rva.trim().trim_start_matches("0x"), 16).ok()?))
        })
        .collect()
}

/// The render-scale patches for `scale`, with the image at `base` (none without the title's facts):
/// - the own upscaler's minimum scale (an immediate, 2/3 by default) set to
///   `scale` and its maximum made equal to the minimum (`vmaxss` → `vmovss`),
///   so the scale is fixed;
/// - FSR's scale (a load of 2/3 on Series S) pointed at a constant equal to
///   `scale`, when this build has one, and its maximum size made the scaled
///   size (vtable slot 11 → slot 10's function).
fn render_scale_patches(base: usize, scale: f32, fsr: bool) -> Vec<Patch> {
    let (Some(minimum), Some(maximum)) = (
        patch_at("render scale: own upscaler minimum", "levers.scale_min", scale.to_le_bytes().to_vec()),
        title::bytes("levers.scale_max.new").and_then(|new| patch_at("render scale: own upscaler maximum = minimum", "levers.scale_max", new)),
    ) else {
        return Vec::new();
    };
    let mut patches = vec![minimum, maximum];
    if !fsr {
        return patches;
    }
    match fsr_scales().iter().find(|(v, _)| (v - scale).abs() < 1e-3) {
        Some(&(_, constant)) => {
            let (Some(load), Some(max_at), Some(max_to)) = (
                title::number("levers.fsr_load.rva").and_then(|n| usize::try_from(n).ok()),
                title::number("levers.fsr_max.expect").and_then(|n| usize::try_from(n).ok()),
                title::number("levers.fsr_max.new").and_then(|n| usize::try_from(n).ok()),
            ) else {
                return patches;
            };
            // vmovss xmm0, [rip + disp32]; the next instruction is at +8.
            let disp = (constant as i64 - (load as i64 + 8)) as i32;
            let mut new = vec![0xC5, 0xFA, 0x10, 0x05];
            new.extend_from_slice(&disp.to_le_bytes());
            patches.extend(patch_at("render scale: FSR scale", "levers.fsr_load", new));
            if let Some(rva) = title::number("levers.fsr_max.rva").and_then(|n| usize::try_from(n).ok()) {
                patches.push(Patch {
                    what: "render scale: FSR maximum = scaled size",
                    rva,
                    expect: ((base + max_at) as u64).to_le_bytes().to_vec(),
                    new: ((base + max_to) as u64).to_le_bytes().to_vec(),
                });
            }
        }
        None => tracing::warn!(
            scale,
            id = "E-LOADER-HOOKS-FSR-CONSTANT-SCALE-0",
            "no FSR constant for this scale; FSR keeps its own (use {OWN_UPSCALER_ENV}=1)"
        ),
    }
    patches
}
/// The scale `VICTORY_RENDER_SCALE` asks for, if valid.
fn parse_scale(text: &str) -> Option<f32> {
    let v: f32 = text.trim().parse().ok()?;
    (0.2..=1.0).contains(&v).then_some(v)
}

/// Applies the resolution levers asked for in the environment
/// ([`RENDER_SCALE_ENV`], [`OWN_UPSCALER_ENV`]). Returns how many applied.
///
/// # Safety
/// As `disarm_watchdog`.
pub(crate) unsafe fn resolution_levers(base: usize, hash: &blake3::Hash) -> usize {
    let scale = std::env::var(RENDER_SCALE_ENV).ok();
    let own = std::env::var_os(OWN_UPSCALER_ENV).is_some_and(|v| v != "0");
    if scale.is_none() && !own {
        return 0;
    }
    // Every image the loader maps comes here (the title's DLLs too); only
    // the executable the title's facts are of has the patched places.
    if !crate::prepare::known_build(hash) {
        tracing::debug!("resolution levers: not the executable the title's facts are of; nothing patched");
        return 0;
    }
    let mut applied = 0;
    if own {
        // SAFETY: forwarded from this function's contract.
        applied += own_upscaler().is_some_and(|p| unsafe { apply(base, &p) }) as usize;
    }
    if let Some(text) = scale {
        match parse_scale(&text) {
            Some(scale) => {
                // With the own upscaler forced, FSR is left as it is.
                for p in render_scale_patches(base, scale, !own) {
                    // SAFETY: forwarded from this function's contract.
                    applied += usize::from(unsafe { apply(base, &p) });
                }
            }
            None => tracing::warn!(text, id = "E-LOADER-HOOKS-WANTS-NUMBER-0-2", "{RENDER_SCALE_ENV} wants a number in 0.2..=1.0"),
        }
    }
    applied
}

/// # Safety
/// See `disarm_watchdog`.
unsafe fn apply(base: usize, p: &Patch) -> bool {
    let at = (base + p.rva) as *mut u8;
    // SAFETY: the offset is inside the mapped code of this exact build.
    let now = unsafe { std::slice::from_raw_parts(at, p.expect.len()) };
    if now != p.expect || p.new.len() != p.expect.len() {
        tracing::warn!(what = p.what, id = "E-LOADER-HOOKS-HOOK-SKIPPED-BYTES-EXPECTED", "hook skipped: the bytes are not the expected ones");
        return false;
    }
    let mut old = 0;
    // SAFETY: changing the protection of those bytes only, restored below.
    if unsafe { VirtualProtect(at as _, p.new.len(), PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
        return false;
    }
    // SAFETY: writable now; the bytes are the ones checked above.
    unsafe {
        std::ptr::copy_nonoverlapping(p.new.as_ptr(), at, p.new.len());
        VirtualProtect(at as _, p.new.len(), old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), at as _, p.new.len());
    }
    tracing::info!(what = p.what, "hook applied");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_outside_the_floor_are_refused() {
        assert_eq!(parse_scale("0.5"), Some(0.5));
        assert_eq!(parse_scale(" 1 "), Some(1.0));
        assert_eq!(parse_scale("0.1"), None);
        assert_eq!(parse_scale("1.5"), None);
        assert_eq!(parse_scale("half"), None);
    }

    #[test]
    fn half_scale_patches_both_upscalers() {
        let Some(scale_half) = fsr_scales().into_iter().find(|(v, _)| *v == 0.5) else { return };
        let base = 0x7ff0_0000_0000;
        let p = render_scale_patches(base, 0.5, true);
        assert_eq!(p.len(), 4);
        assert_eq!(p[0].new, 0.5f32.to_le_bytes());
        // The FSR load now reads the 0.5 constant: disp from the next instruction.
        let load = title::number("levers.fsr_load.rva").unwrap() as i64;
        assert_eq!(p[2].new[4..], ((scale_half.1 as i64 - (load + 8)) as i32).to_le_bytes());
        assert_eq!(p[3].new, ((base + title::number("levers.fsr_max.new").unwrap() as usize) as u64).to_le_bytes());
        assert!(p.iter().all(|p| p.new.len() == p.expect.len()));
    }

    #[test]
    fn odd_scales_patch_only_the_own_upscaler() {
        if own_upscaler().is_none() {
            return;
        }
        assert_eq!(render_scale_patches(0, 0.6, true).len(), 2);
        assert_eq!(render_scale_patches(0, 0.5, false).len(), 2);
    }
}
