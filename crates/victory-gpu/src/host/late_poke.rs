//! The poke that follows a send, for the thread that resets landed lists
//! ([`super::late_helper`]).

/// Flights of landed lists the helper lets pile up above [`super::bury_lag`]
/// before a send wakes it.
const SLACK: u64 = 4;

/// `VICTORY_LATE_POKE_BATCH=1` (off by default, read once, live with
/// `VICTORY_AB`; only with the relay): the wake that follows each send is
/// for the helper's list resets, and one flight's lists are recycled as
/// well with five as with one. Every send woke the helper (two wake calls
/// each: [`super::wake_late_helper`] and the poke), for a thread that took
/// a core and the line's lock to reset one flight's lists, and then looked
/// at what queues hold. With the switch a send pokes only when the landed
/// flights above the lag are [`SLACK`] or more, and not at all when a poke
/// is already waiting for the helper; the pokes of a settle (what queues
/// hold may have moved) and of the card finishing are as before. The lists
/// are given back at most [`SLACK`] flights later than they were.
pub(super) fn on() -> bool {
    super::relay() && crate::toggled_off!("VICTORY_LATE_POKE_BATCH")
}

/// After a send: pokes the helper, as the switch says.
pub(super) fn after_send() {
    if on() {
        let mut line = super::line();
        if line.poke || (line.landed.len() as u64) < super::bury_lag() + SLACK {
            return;
        }
        line.poke = true;
        drop(line);
        super::LINE_MOVED.notify_one();
        return;
    }
    super::line().poke = true;
    super::LINE_MOVED.notify_all();
}
