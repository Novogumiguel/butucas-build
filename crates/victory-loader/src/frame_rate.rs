//! The title's frame rate (`VICTORY_FRAME_INTERVAL_MS`, off without it): the
//! rate the title asks for is a setting of its own, and two
//! places in its code are changed at load to read another.
//!
//! What the title does:
//!
//! - Its graphics settings hold a frame rate (30 on Series X). Two functions
//!   that apply the settings turn it into a frame time: `frame_us = 1e6 /
//!   clamp(rate)`, 0 and 1000 or more being 1000 (the code's "no limit").
//! - Another sets the frame interval from it: the display's rate is 60, or
//!   120 if its mode list (the output's `GetDisplayModeList`) has a 120 Hz
//!   mode; the divisor is `min(display / rate, 4)`, or 1 for a rate above the
//!   display's; the interval is a table (`[16667, 16667, 33333, 50000, 66667]`
//!   at 60 Hz, `[8333, 8333, 16667, 25000, 33333]` at 120 Hz) and goes to
//!   `SetFrameIntervalX`, with `ScheduleFrameEventX` after it. At 30 and 60 Hz:
//!   33,333 us, the flat 33.3 ms of the menus and videos.
//! - A limiter of its own, once a flag is up, on `QueryPerformanceCounter`:
//!   it waits until `1000 / trunc(1e6 / frame_us)` ms have passed since the
//!   last frame.
//! - A getter hands `1e6 / frame_us` to scripts, and another function scales
//!   per-frame amounts by it (1.0 below 60 except 0.7 at 40, 0.5 from 60).
//! - The simulation: each of its timers is handed the real time since the
//!   last frame (`QueryPerformanceCounter`) and makes the step of it, at most
//!   1/15 s and at least `1 / rate` (a global made from the same setting). So
//!   at 30 every frame shorter than 33.3 ms still moves game time 33.3 ms: a
//!   fixed 30 Hz step for fast frames, delta time for slow ones.
//!
//! So reporting a 120 Hz display alone changes nothing at 30 (divisor 4,
//! 33,333 us). Here the two loads of the setting (`mov eax, [reg+210h]`)
//! become `mov eax, rate ; nop`, so the title's frame time, interval and
//! own limiter follow the rate asked for, and the function that reads the
//! setting for the timers returns the rate too (1000 for no limit), so the
//! shortest step follows; the setting itself is left as it is. Where each
//! site is and its bytes, from the load to the store of the frame time, are
//! facts of the title in its `title` folder ([`victory_core::title`], keys
//! `frame.N.*`, `frame.fps.*`); they are compared before anything is written,
//! and a site whose bytes differ is left alone and said so (another build of
//! the title). Without them nothing is patched.

use std::sync::OnceLock;
use victory_core::title;

/// The switch: the interval in milliseconds our frame clock ticks at
/// (`victory-gpu`'s `frame`), 0 for no wait at all. `None` if unset or
/// malformed (said why).
///
/// `VICTORY_FRAME_INTERVAL_US` (the launcher's switch for the same clock,
/// `victory-gpu`'s `frame`) counts too: with our clock alone made faster
/// and the title's setting left at 30, its timers still step at least
/// 1/30 s, so every frame shorter than 33.3 ms moved game time 33.3 ms and
/// the game ran as many times too fast as frames were made above 30 a
/// second ([`Kind::SimRate`]).
pub fn asked_interval_ms() -> Option<f64> {
    let ms = std::env::var("VICTORY_FRAME_INTERVAL_MS").ok();
    let us = std::env::var("VICTORY_FRAME_INTERVAL_US").ok();
    let interval = interval_ms_of(ms.as_deref(), us.as_deref());
    if let (Some(spec), None) = (&ms, interval) {
        eprintln!("VIctory: VICTORY_FRAME_INTERVAL_MS={spec}: expected milliseconds from 0 (no wait) to 1000");
    }
    interval
}

/// The interval of the two switches, as `victory-gpu`'s `frame` picks it:
/// the milliseconds if they are set and well formed, else the microseconds
/// if they are within its 1,000..=1,000,000.
pub fn interval_ms_of(ms: Option<&str>, us: Option<&str>) -> Option<f64> {
    ms.and_then(parse_interval_ms).or_else(|| {
        let us = us?.trim().parse::<u64>().ok()?;
        (1_000..=1_000_000).contains(&us).then(|| us as f64 / 1000.0)
    })
}

/// `16.667` â†’ 16.667; 0 is allowed (no wait), more than a second is not.
pub fn parse_interval_ms(spec: &str) -> Option<f64> {
    spec.trim().parse::<f64>().ok().filter(|ms| ms.is_finite() && (0.0..=1000.0).contains(ms))
}

/// The frame rate the title is given for an interval: `1000 / ms` rounded
/// (16.667 â†’ 60, 8.333 â†’ 120, 33.333 â†’ 30), 0 for no wait (the title's own
/// "no limit"). `VICTORY_TITLE_FPS=<rate>` gives it outright, `off` leaves the
/// title as it is (only our clock changes).
pub fn title_rate(interval_ms: f64, title_fps: Option<&str>) -> Option<u32> {
    match title_fps.map(str::trim) {
        Some("off") => None,
        Some(rate) => rate.parse::<u32>().ok().filter(|r| *r <= 1000),
        None if interval_ms <= 0.0 => Some(0),
        None => Some(((1000.0 / interval_ms).round() as u32).clamp(1, 1000)),
    }
}

/// The frame time the title derives from a rate, in microseconds, as its
/// code computes it (single-precision division, truncated).
pub fn title_frame_us(rate: u32) -> u32 {
    let clamped = if rate == 0 || rate >= 1000 { 1000 } else { rate };
    (1_000_000.0_f32 / clamped as f32) as u32
}

/// The interval the title then asks for (`SetFrameIntervalX`), in
/// microseconds, on a display of 60 Hz (or 120 Hz).
pub fn title_interval_us(rate: u32, display_120: bool) -> u32 {
    const TABLE: [[u32; 5]; 2] = [[16667, 16667, 33333, 50000, 66667], [8333, 8333, 16667, 25000, 33333]];
    let fps = (1_000_000.0_f32 / title_frame_us(rate) as f32) as u32 & 0xffff;
    let display = if display_120 { 120 } else { 60 };
    let index = if fps <= display { (display / fps.max(1)).min(4) } else { 1 };
    TABLE[usize::from(display_120)][index as usize]
}

/// A read of the setting to change: its offset in the image, what it is,
/// and the bytes there (compared first; the replacement goes at the start).
/// `resume` is, for [`Kind::SimRate`], where in the bytes the code goes on
/// after the read (0 for the others).
pub struct Site {
    pub at: usize,
    pub kind: Kind,
    pub bytes: &'static [u8],
    pub resume: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `mov eax, [reg+210h]` before the frame time is made of it: becomes
    /// `mov eax, rate ; nop` (6 bytes).
    Load,
    /// The function that gives the rate the timers' shortest step is made of
    /// (`1 / rate`): `cmp dword [rax+210h], 0` becomes `mov eax, rate ; jmp`
    /// to its `vcvtsi2ss` (7 bytes). Left as it was, the timers step at
    /// least 1/30 s however short the frame: at 60 frames a second the game
    /// ran at twice its speed (run fps-1, menus). For no limit, 1000.
    SimRate,
    /// The frame rate getter ([`fps_site`], `VICTORY_FRAME_DT_FIX=1` only):
    /// becomes a read of a cell of ours holding the measured rate.
    FpsRead,
}

/// The site `n` of the title's facts.
fn site(prefix: &str, kind: Kind) -> Option<Site> {
    let key = |field: &str| format!("{prefix}.{field}");
    Some(Site {
        at: usize::try_from(title::number(&key("at"))?).ok()?,
        kind,
        bytes: Box::leak(title::bytes(&key("bytes"))?.into_boxed_slice()),
        resume: title::number(&key("resume")).map_or(0, |n| n as usize),
    })
}

/// The three reads of the setting (`frame.0`, `frame.1`: the loads, `frame.2`:
/// the timers' rate; image offsets), read once. Empty unless all three are
/// there.
pub fn sites() -> &'static [Site] {
    static SITES: OnceLock<Vec<Site>> = OnceLock::new();
    SITES.get_or_init(|| {
        let all: Option<Vec<Site>> = [("frame.0", Kind::Load), ("frame.1", Kind::Load), ("frame.2", Kind::SimRate)]
            .into_iter()
            .map(|(prefix, kind)| site(prefix, kind))
            .collect();
        all.unwrap_or_default()
    })
}

/// Title data worth seeing while it runs (`VICTORY_TIMER_LOG=1`): the frame
/// time (`frame.frame_us`) and the limiter's flag (`frame.limiter_on`), image
/// offsets from the title's facts.
pub fn frame_us() -> Option<usize> {
    title::number("frame.frame_us").and_then(|n| usize::try_from(n).ok())
}

/// See [`frame_us`].
pub fn limiter_on() -> Option<usize> {
    title::number("frame.limiter_on").and_then(|n| usize::try_from(n).ok())
}

/// The title's timers (`frame.timers`, a list of image offsets): +0 and +4
/// times, +0xc the step in seconds, +0x10 in milliseconds.
pub fn timers() -> Vec<usize> {
    title::list("frame.timers").iter().filter_map(|t| usize::from_str_radix(t.trim_start_matches("0x"), 16).ok()).collect()
}

/// What goes at a site of `kind` for `rate`.
pub fn replacement(kind: Kind, rate: u32, resume: usize) -> Vec<u8> {
    match kind {
        // mov eax, rate ; nop
        Kind::Load => {
            let r = rate.to_le_bytes();
            vec![0xb8, r[0], r[1], r[2], r[3], 0x90]
        }
        // mov eax, rate ; jmp (to the vcvtsi2ss, at the site's `resume`)
        Kind::SimRate => {
            let r = (if rate == 0 { 1000 } else { rate }).to_le_bytes();
            vec![0xb8, r[0], r[1], r[2], r[3], 0xeb, (resume.saturating_sub(7)) as u8]
        }
        // Made by `fps_getter`: it needs the cell.
        Kind::FpsRead => Vec::new(),
    }
}

/// What became of a site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Patched {
    Done,
    /// Its bytes are not the ones expected: left alone.
    Differs,
    Failed(&'static str),
}

/// Makes each site of `sites` in the image of `size` bytes at `base` load
/// `rate`. What became of each, said in the log too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
#[cfg(windows)]
pub unsafe fn apply(base: usize, size: usize, rate: u32, sites: &[Site]) -> Vec<Patched> {
    sites
        .iter()
        .map(|site| {
            // SAFETY: as for this function.
            let done = unsafe { patch(base, size, site, &replacement(site.kind, rate, site.resume)) };
            report(site, done, rate);
            done
        })
        .collect()
}

/// `VICTORY_FRAME_DT_FIX=1` (off without it; read once by the launcher
/// that calls this): what the title is told about its frame rate follows
/// what frames really take, and the limiter stays as asked. The launcher
/// then calls [`apply`] with the two loads of [`sites`] only, and this makes
/// the third (`SimRate`) site itself.
///
/// With no limit (or any rate the title is given), its frame time is the
/// limiter's target (1 ms for no limit) and every reader of "my frame rate"
/// got `1e6 / that`: 1000 for scripts, and 0.5 in the scaler of its frame
/// counts, while frames took 33 ms. Its delta time was never wrong (the
/// timers step by the time a frame took); the rate was. [`Kind::FpsRead`]
/// points the getter at `fps_cell` (`victory-gpu`'s measured rate), and the
/// timers' shortest step is held to 1/240 s ([`SIM_RATE_MAX`]) in place of
/// 1/1000 for no limit.
///
/// # Safety
/// As for [`apply`]; `fps_cell` is the address of a `u32` that lives as long
/// as the title does.
#[cfg(windows)]
pub unsafe fn apply_dt_fix(base: usize, size: usize, rate: u32, fps_cell: usize) -> Vec<Patched> {
    let (Some(sim), Some(fps)) = (sites().get(2), fps_site()) else {
        return Vec::new();
    };
    let sim_rate = sim_rate_for_fix(rate);
    // SAFETY: as for this function.
    let done = unsafe {
        [
            (sim, patch(base, size, sim, &replacement(Kind::SimRate, sim_rate, sim.resume))),
            (fps, patch(base, size, fps, &fps_getter(fps_cell))),
        ]
    };
    done.iter()
        .map(|&(site, done)| {
            report(site, done, sim_rate);
            done
        })
        .collect()
}

/// The shortest step of the title's timers is `1 / rate`: with the fix, the
/// real frame time clamped to between 1/240 s and the title's own 1/15 s.
pub const SIM_RATE_MAX: u32 = 240;

/// The rate the timers' shortest step is made of under the fix: the rate
/// asked for, 0 (no limit) being as fast as allowed, and no more than
/// [`SIM_RATE_MAX`].
pub fn sim_rate_for_fix(rate: u32) -> u32 {
    if rate == 0 { SIM_RATE_MAX } else { rate.min(SIM_RATE_MAX) }
}

/// The title's frame rate getter, whole (`frame.fps.*`): reads the frame
/// time, returns `1e6 / frame_time` truncated. Two callers: the native that
/// hands the rate to scripts and the scaler of frame counts (1.0 under 60, 0.7
/// at 40, 0.5 from 60). `None` without the title's facts.
pub fn fps_site() -> Option<&'static Site> {
    static SITE: OnceLock<Option<Site>> = OnceLock::new();
    SITE.get_or_init(|| site("frame.fps", Kind::FpsRead)).as_ref()
}

/// `mov rax, cell ; mov eax, [rax] ; ret` (13 bytes, the getter is 29).
pub fn fps_getter(cell: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0xb8];
    code.extend((cell as u64).to_le_bytes());
    code.extend([0x8b, 0x00, 0xc3]);
    code
}

#[cfg(windows)]
fn report(site: &Site, done: Patched, rate: u32) {
    let offset = format_args!("{:#x}", site.at);
    match done {
        Patched::Done => tracing::info!(site = %offset, kind = ?site.kind, rate, "frame rate: the title's read of its frame rate setting patched (VICTORY_FRAME_INTERVAL_MS)"),
        Patched::Differs => tracing::warn!(site = %offset, id = "E-LOADER-FRAME-RATE-FRAME-RATE-PATCHED-TITLE", "frame rate: not patched, the title's bytes there are not the ones expected (another build?)"),
        Patched::Failed(why) => tracing::warn!(site = %offset, why, id = "E-LOADER-FRAME-RATE-FRAME-RATE-PATCHED", "frame rate: not patched"),
    }
}

/// Writes `code` at the start of `site` if the bytes there are the ones
/// expected.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
#[cfg(windows)]
unsafe fn patch(base: usize, size: usize, site: &Site, code: &[u8]) -> Patched {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let len = code.len();
    if site.bytes.len() < len || site.at.checked_add(site.bytes.len()).is_none_or(|end| end > size) {
        return Patched::Failed("outside the image");
    }
    let at = base + site.at;
    // SAFETY: inside the mapped image (checked above).
    let there = unsafe { std::slice::from_raw_parts(at as *const u8, site.bytes.len()) };
    if there != site.bytes {
        return Patched::Differs;
    }
    let mut old = 0;
    // SAFETY: the site's bytes, made writable for this and put back; nothing
    // runs them yet.
    unsafe {
        if VirtualProtect(at as *const _, len, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Patched::Failed("Windows would not make it writable");
        }
        std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, len);
        VirtualProtect(at as *const _, len, old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), at as *const _, len);
    }
    Patched::Done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_and_rates() {
        assert_eq!(parse_interval_ms("16.667"), Some(16.667));
        assert_eq!(parse_interval_ms(" 0 "), Some(0.0));
        assert_eq!(parse_interval_ms("-1"), None);
        assert_eq!(parse_interval_ms("fast"), None);
        assert_eq!(parse_interval_ms("1001"), None);
        assert_eq!(title_rate(16.667, None), Some(60));
        assert_eq!(title_rate(8.333, None), Some(120));
        assert_eq!(title_rate(33.333, None), Some(30));
        assert_eq!(title_rate(0.0, None), Some(0));
        assert_eq!(title_rate(0.5, None), Some(1000));
        assert_eq!(title_rate(16.667, Some("off")), None);
        assert_eq!(title_rate(0.0, Some("90")), Some(90));
        assert_eq!(title_rate(0.0, Some("lots")), None);
    }

    /// The launcher's microseconds give the title its rate as the
    /// milliseconds do; the milliseconds go first, as for our clock.
    #[test]
    fn the_launchers_microseconds_count() {
        assert_eq!(interval_ms_of(None, None), None);
        assert_eq!(interval_ms_of(Some("16.667"), Some("1000")), Some(16.667));
        assert_eq!(interval_ms_of(None, Some(" 16667 ")), Some(16.667));
        // No cap (the launcher's 1000 us): the title's own "no limit".
        assert_eq!(interval_ms_of(None, Some("1000")).and_then(|ms| title_rate(ms, None)), Some(1000));
        assert_eq!(interval_ms_of(None, Some("8333")).and_then(|ms| title_rate(ms, None)), Some(120));
        // Outside what our clock takes, or malformed: the title is left alone.
        assert_eq!(interval_ms_of(None, Some("999")), None);
        assert_eq!(interval_ms_of(None, Some("fast")), None);
        assert_eq!(interval_ms_of(Some("fast"), Some("33333")), Some(33.333));
    }

    /// The title's own arithmetic: its 30 is the 33,333 us the log shows,
    /// on a 60 Hz display and on a 120 Hz one.
    #[test]
    fn the_titles_intervals() {
        assert_eq!(title_frame_us(30), 33333);
        assert_eq!(title_frame_us(60), 16666);
        assert_eq!(title_frame_us(0), 1000);
        assert_eq!(title_frame_us(5000), 1000);
        assert_eq!(title_interval_us(30, false), 33333);
        assert_eq!(title_interval_us(30, true), 33333);
        assert_eq!(title_interval_us(40, true), 25000);
        assert_eq!(title_interval_us(60, false), 16667);
        assert_eq!(title_interval_us(60, true), 16667);
        assert_eq!(title_interval_us(120, true), 8333);
        assert_eq!(title_interval_us(120, false), 16667);
        assert_eq!(title_interval_us(0, false), 16667);
        assert_eq!(title_interval_us(0, true), 8333);
        assert_eq!(title_interval_us(20, false), 50000);
    }


    #[test]
    fn the_sites_are_reads_of_the_setting() {
        let Some(fps) = fps_site() else { return };
        for site in sites().iter().filter(|s| s.kind == Kind::Load) {
            // mov eax, [reg+disp32]; the window ends with the store of eax.
            assert_eq!(site.bytes[0], 0x8b);
            assert_eq!(&site.bytes[site.bytes.len() - 6..site.bytes.len() - 4], &[0x89, 0x05]);
            // RIP-relative: the store is of the frame time.
            let disp = i32::from_le_bytes(site.bytes[site.bytes.len() - 4..].try_into().unwrap());
            let end = site.at + site.bytes.len();
            assert_eq!(end as i64 + i64::from(disp), frame_us().unwrap() as i64);
        }
        assert!(fps.bytes.len() >= 13);
        let sim = sites().iter().find(|s| s.kind == Kind::SimRate).unwrap();
        // The code goes on at `resume` with a vcvtsi2ss.
        assert_eq!(&sim.bytes[sim.resume..sim.resume + 4], &[0xc4, 0xe1, 0xfa, 0x2a]);
        let code = replacement(Kind::SimRate, 60, sim.resume);
        assert_eq!(code.len() + usize::from(code[6]), sim.resume, "the jump lands on the vcvtsi2ss");
        assert_eq!(replacement(Kind::Load, 60, 0), [0xb8, 60, 0, 0, 0, 0x90]);
        assert_eq!(replacement(Kind::SimRate, 0, sim.resume)[1..5], 1000u32.to_le_bytes());
    }

    #[test]
    fn the_fix_gives_a_getter_and_a_bounded_step() {
        let g = fps_getter(0x1122_3344_5566_7788);
        assert_eq!(g.len(), 13);
        assert_eq!(&g[..2], &[0x48, 0xb8]);
        assert_eq!(g[2..10], 0x1122_3344_5566_7788u64.to_le_bytes());
        assert_eq!(&g[10..], &[0x8b, 0x00, 0xc3]);
        // The getter is one function: it ends at its ret, and ours fits in it.
        if let Some(fps) = fps_site() {
            assert!(g.len() <= fps.bytes.len());
            assert_eq!(fps.bytes.last(), Some(&0xc3));
        }
        assert_eq!(sim_rate_for_fix(0), 240);
        assert_eq!(sim_rate_for_fix(30), 30);
        assert_eq!(sim_rate_for_fix(1000), 240);
    }

    #[cfg(windows)]
    #[test]
    fn sites_take_the_rate_and_others_are_left_alone() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        let all = sites();
        if all.len() < 3 {
            return;
        }
        // SAFETY: fresh memory of our own, written and run inside it.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            assert!(!place.is_null());
            let bytes = all[0].bytes;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.add(0x100), bytes.len());
            let mut other = all[1].bytes.to_vec();
            other[2] ^= 1; // another displacement
            std::ptr::copy_nonoverlapping(other.as_ptr(), place.add(0x200), other.len());
            // The simulation's rate as a function: rax = settings (the rate, 30,
            // at every dword), the window, ret.
            let settings = [30u32; 0x100];
            let sim = all[2].bytes;
            let mut f = vec![0x48, 0xb8];
            f.extend((settings.as_ptr() as u64).to_le_bytes());
            let window_at = f.len();
            f.extend(sim);
            f.push(0xc3);
            std::ptr::copy_nonoverlapping(f.as_ptr(), place.add(0x300), f.len());
            let mine = [
                Site { at: 0x100, kind: Kind::Load, bytes, resume: 0 },
                Site { at: 0x200, kind: Kind::Load, bytes: all[1].bytes, resume: 0 },
                Site { at: 0x300 + window_at, kind: Kind::SimRate, bytes: sim, resume: all[2].resume },
                Site { at: 0xfff0, kind: Kind::Load, bytes, resume: 0 },
            ];
            let done = apply(place as usize, 0x10000, 60, &mine);
            assert_eq!(done[..3], [Patched::Done, Patched::Differs, Patched::Done]);
            assert!(matches!(done[3], Patched::Failed(_)));
            let after = std::slice::from_raw_parts(place.add(0x100), bytes.len());
            assert_eq!(after[..6], replacement(Kind::Load, 60, 0)[..]);
            assert_eq!(after[6..], bytes[6..]);
            assert_eq!(std::slice::from_raw_parts(place.add(0x200), other.len()), &other[..]);
            let rate: extern "system" fn() -> f32 = std::mem::transmute(place.add(0x300));
            assert_eq!(rate(), 60.0);
            VirtualFree(place.cast(), 0, MEM_RELEASE);
        }
    }
}
