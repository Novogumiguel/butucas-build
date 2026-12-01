//! `ab` builds: time added on purpose to one stage of the frame, to see which stages the frame waits for
//! (a delay in a stage off the critical path moves nothing). `VICTORY_AB=2,VICTORY_BURN_SUBMIT,VICTORY_BURN_LIST,...`
//! and `VICTORY_BURN_US` (default 250): that long is spun each time the stage is passed while its switch is on.

/// Spins for `VICTORY_BURN_US` microseconds (times `times`) if `on`.
pub(crate) fn spin(on: bool, times: u32) {
    if !on {
        return;
    }
    static US: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let us = *US.get_or_init(|| crate::switch::parsed("VICTORY_BURN_US").unwrap_or(250)) * u64::from(times);
    let began = std::time::Instant::now();
    while (began.elapsed().as_micros() as u64) < us {
        std::hint::spin_loop();
    }
}
