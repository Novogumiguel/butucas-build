//! Frame times in a release build (`VICTORY_FRAME_TIMES=1`, off by
//! default): the diagnostics build's frame-rate line and its "frame times,
//! ms:" line, in the same words and at the same pace, so that
//! `scripts/capture/capture.sh` with `RELEASE=1` measures what players run.
//! Logged at info under the target `victory_gpu::frames`
//! (`VICTORY_LOG=warn,victory_gpu::frames=info`).
//!
//! The pace matters: capture.sh starts measuring after three frame-rate
//! lines in a row agree. The diagnostics build writes one every five
//! seconds (the rate over the last second, `host::Meter`); one a second
//! here made three lines three seconds, so release runs were measured
//! from some 17 s earlier in the title's loading, through its hitches.

use std::sync::Mutex;

/// The frame-rate line: the rate over the last second or more, one each
/// this often (the diagnostics build's `host::Meter`).
const RATE_EVERY_US: u64 = 5_000_000;
/// The frame-rate line's window.
const RATE_OVER_US: u64 = 1_000_000;
/// The frame times line, one each this often.
const TIMES_EVERY_US: u64 = 5_000_000;

/// Presents since the last window, their times (microseconds), and when the
/// last present, window and lines were.
struct Count {
    times: Vec<u64>,
    frames: u64,
    last_present: u64,
    since: u64,
    last_rate: u64,
    last_times: u64,
}

/// Said once, with the first frame-rate line: the value each switch of the combined run has in this process (the
/// layer reads each once; "-" is unset). Without it a log cannot tell a switch the launcher did not pass from one
/// that was passed and logs nothing.
fn switches_once() {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        let names = [
            "VICTORY_NATIVE_R2",
            "VICTORY_NATIVE_RING",
            "VICTORY_ASYNC_COMPUTE",
            "VICTORY_ASYNC_RANGES",
            "VICTORY_STORE_MARKS",
            "VICTORY_STORE_MARKS_CHECK",
            "VICTORY_STORE_MARKS_TYPED",
            "VICTORY_STORE_MARKS_NARROW",
            "VICTORY_STORE_MARKS_CENSUS",
            "VICTORY_LOOP_LANE_EXIT",
            "VICTORY_NATIVE_PASSES",
            "VICTORY_UPSCALE_MIP_BIAS",
            "VICTORY_FORCE_ANISO",
            "VICTORY_PRESENT_DEADLINE",
            "VICTORY_FENCE_PARK",
        ];
        let set: Vec<String> = names
            .iter()
            .map(|n| format!("{n}={}", std::env::var(n).unwrap_or_else(|_| "-".into())))
            .collect();
        tracing::info!(target: "victory_gpu::frames", "switches in this process: {}", set.join(" "));
    });
}

/// What a present writes.
#[derive(Debug, Default, PartialEq)]
struct Lines {
    /// Frames per second and ms per frame.
    rate: Option<(f64, f64)>,
    /// Each frame's time since the last line, in microseconds.
    times: Option<Vec<u64>>,
}

impl Count {
    const fn new() -> Self {
        Count { times: Vec::new(), frames: 0, last_present: 0, since: 0, last_rate: 0, last_times: 0 }
    }

    /// A frame presented at `now` (microseconds).
    fn presented(&mut self, now: u64) -> Lines {
        let mut lines = Lines::default();
        if self.last_present > 0 {
            self.times.push(now.saturating_sub(self.last_present));
            self.frames += 1;
        }
        self.last_present = now;
        if self.since == 0 {
            (self.since, self.last_rate, self.last_times) = (now, now, now);
            return lines;
        }
        if now >= self.since + RATE_OVER_US {
            let ms = (now - self.since) as f64 / 1e3 / self.frames.max(1) as f64;
            (self.since, self.frames) = (now, 0);
            if now >= self.last_rate + RATE_EVERY_US {
                self.last_rate = now;
                lines.rate = Some((1000.0 / ms, ms));
            }
        }
        if now >= self.last_times + TIMES_EVERY_US {
            lines.times = Some(std::mem::take(&mut self.times));
            self.last_times = now;
        }
        lines
    }
}

static COUNT: Mutex<Count> = Mutex::new(Count::new());

/// Draws run and frames presented as of the last frame-rate line, for the
/// draws a frame since it: capture.sh tells the world from the loading
/// screens by that count (a world frame has thousands, a loading screen a
/// handful), so a release run can start measuring on the first steady world
/// lines instead of waiting out a fixed time.
static AT_RATE: Mutex<(u64, u64, u64)> = Mutex::new((0, 0, 0));
/// Frames presented so far, counted here.
static PRESENTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Frames presented so far.
#[cfg(feature = "ab")]
pub(crate) fn presents() -> u64 {
    PRESENTS.load(std::sync::atomic::Ordering::Relaxed)
}

fn on() -> bool {
    crate::toggled_off!("VICTORY_FRAME_TIMES")
}

/// `VICTORY_PRESENT_LOG=<file>` (`ab` builds): the performance counter at each present, eight
/// bytes each, for a sampler of stacks outside to tell long frames' samples from the others'.
#[cfg(feature = "ab")]
fn present_log() {
    use std::io::Write;
    static FILE: std::sync::OnceLock<Option<Mutex<std::io::BufWriter<std::fs::File>>>> = std::sync::OnceLock::new();
    let file = FILE.get_or_init(|| {
        let path = std::env::var_os("VICTORY_PRESENT_LOG")?;
        Some(Mutex::new(std::io::BufWriter::with_capacity(1024, std::fs::File::create(path).ok()?)))
    });
    if let Some(file) = file {
        let mut at = 0i64;
        // SAFETY: a plain query.
        unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut at) };
        let _ = file.lock().unwrap_or_else(|e| e.into_inner()).write_all(&at.to_le_bytes());
    }
}

/// A frame was presented: every five seconds the frame-rate line (the last
/// second's) and the frame times.
pub(crate) fn presented() {
    if !on() {
        return;
    }
    let now = crate::host::now_us();
    #[cfg(feature = "ab")]
    present_log();
    let presents = PRESENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let lines = COUNT.lock().unwrap_or_else(|e| e.into_inner()).presented(now);
    if let Some((fps, ms)) = lines.rate {
        let drawn = crate::draw::drawn();
        let dropped_ever = crate::draw::dropped_ever();
        let (draws, dropped, window) = {
            let mut at = AT_RATE.lock().unwrap_or_else(|e| e.into_inner());
            let frames = presents.saturating_sub(at.1).max(1) as f64;
            let per = [drawn.saturating_sub(at.0), dropped_ever.saturating_sub(at.2)].map(|n| n as f64 / frames);
            *at = (drawn, presents, dropped_ever);
            (per[0], per[1], frames)
        };
        // (What flickers in a cold run: a draw whose pipeline is not made yet is left out.)
        let making = crate::pipeline::making();
        tracing::info!(
            target: "victory_gpu::frames",
            "{fps:.1} fps, {ms:.1} ms/frame (release), {draws:.0} draws/frame, {dropped:.1} dropped, {making} pipelines being made"
        );
        crate::frame::pace_report();
        switches_once();
        // The stats lines of the switches, which the diagnostics build writes from `host::Meter` and a release
        // build did not write at all (a run with the line absent could not tell a switch that was off from one
        // that was not reported).
        crate::host::switch_lines(window);
        #[cfg(feature = "ab")]
        {
            let t = crate::draw::TABLES_MADE.each_ref().map(|n| n.load(std::sync::atomic::Ordering::Relaxed));
            tracing::info!(target: "victory_gpu::frames", "tables made {} slots {} named {} over {presents} presents", t[0], t[1], t[2]);
            let t = crate::draw::CBV_SNAPSHOTS.each_ref().map(|n| n.load(std::sync::atomic::Ordering::Relaxed));
            tracing::info!(target: "victory_gpu::frames", "tables made again for a write over their constants {} let go at a cut of their list {}", t[0], t[1]);
            tracing::info!(target: "victory_gpu::frames", "dwords the title had written over before a landing came for them {}", crate::land::NEWER_KEPT.swap(0, std::sync::atomic::Ordering::Relaxed));
            crate::fresh::line();
            crate::draw::native_census::line();
            crate::draw::native::line();
            let t = crate::queue::lane_since_start();
            tracing::info!(target: "victory_gpu::frames", "the line's thread in this window, ms: worked {} empty {} stuck {} title at presents {} room {}; runs {} joined {} over {presents} presents", t[0], t[1], t[2], t[3], t[4], t[5], t[6]);
            let t = crate::draw::REST_USED.each_ref().map(|n| n.load(std::sync::atomic::Ordering::Relaxed));
            tracing::info!(target: "victory_gpu::frames", "tables made from an earlier one's descriptors {} slots {}", t[0], t[1]);
            let t = crate::draw::TABLES_OF.each_ref().map(|n| n.load(std::sync::atomic::Ordering::Relaxed));
            tracing::info!(target: "victory_gpu::frames", "tables of: with constants {} without {}; the rest seen this frame {} lately {} never {}; constants {} indexed {}", t[0], t[1], t[2], t[3], t[4], t[5], t[6]);
        }
    }
    if let Some(times) = lines.times {
        let ms: Vec<String> = times.iter().map(|&us| format!("{:.1}", us as f64 / 1e3)).collect();
        tracing::info!(target: "victory_gpu::frames", "frame times, ms: {}", ms.join(" "));
    }
}

#[cfg(test)]
mod tests {
    use super::Count;

    /// 30 frames a second for `seconds`, from 1 s: the frame-rate lines.
    fn rates(seconds: u64) -> Vec<(u64, f64)> {
        let mut c = Count::new();
        let frame = 1_000_000 / 30;
        (0..seconds * 30)
            .filter_map(|i| {
                let now = 1_000_000 + i * frame;
                c.presented(now).rate.map(|(fps, _)| (now, fps))
            })
            .collect()
    }

    #[test]
    fn the_frame_rate_line_comes_every_five_seconds_as_in_diagnostics_builds() {
        // One a second made capture.sh's "three lines agree" three seconds
        // of the title's loading instead of fifteen.
        let lines = rates(31);
        assert_eq!(lines.len(), 5, "{lines:?}");
        for pair in lines.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= 5_000_000, "{lines:?}");
        }
    }

    #[test]
    fn the_frame_rate_is_the_last_seconds() {
        let mut c = Count::new();
        let mut now = 1_000_000;
        // Five seconds at 30 fps, then seven at 10 fps: the last line,
        // whose second was all at 10 fps, says 10.
        for _ in 0..150 {
            now += 33_333;
            c.presented(now);
        }
        let mut rate = None;
        for _ in 0..70 {
            now += 100_000;
            rate = c.presented(now).rate.or(rate);
        }
        let (fps, _) = rate.expect("a frame-rate line");
        assert!((fps - 10.0).abs() < 1.5, "{fps}");
    }

    #[test]
    fn frame_times_hold_every_frame_since_the_last_line() {
        let mut c = Count::new();
        let (mut all, mut lines, mut last) = (0, 0, 0);
        for i in 0..400u64 {
            if let Some(times) = c.presented(1_000_000 + i * 33_333).times {
                (all, lines, last) = (all + times.len(), lines + 1, i);
            }
        }
        // Frame `i` ends the `i`th frame time: none lost, none twice.
        assert_eq!((lines, all), (2, last as usize));
    }
}
