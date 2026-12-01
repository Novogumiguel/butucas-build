//! Which windows of title memory get a card side, by how much shaders read
//! them (`VICTORY_HOT_ON_CARD`, read in [`crate::shadow`]).
//!
//! Windows are made as the title asks for them, and the first ones that fit
//! under the card room (`shadow::window_card_most`) take it, whatever they
//! turn out to be worth: what comes later is read over the bus. This ranks
//! them by what a frame reads of each, so that the room goes to the windows
//! that are read most per byte of room and a hot window kept in the PC's
//! memory takes the place of a cold one on the card. It only decides; the
//! windows are moved by `shadow::rebalance_hot`, through the paths that
//! make and refresh any window.

/// A window's key: its start and length in title memory.
pub(crate) type Key = (u64, u64);

/// One window as the plan sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    pub(crate) key: Key,
    /// Bytes of card room it takes when it has a card side.
    pub(crate) size: u64,
    /// Bytes shaders read of it in a frame, as far as known: asks a frame
    /// times the span of the window that was ever asked for (no counter says
    /// what a draw reads of a bound range; the span is its upper bound).
    pub(crate) score: u64,
    /// Bytes the title's CPU rewrites in it in a frame (smoothed like
    /// `score`). A card side does not save these: it turns the shaders' reads
    /// over the bus into writes over the bus (the whole changed run goes up,
    /// and the copy the change is found against is kept besides), so each
    /// byte rewritten is charged twice against what the card side saves.
    pub(crate) churn: u64,
    /// Whether it has a card side now.
    pub(crate) carded: bool,
    /// Whether it may be let go of now: nothing but the table holds it, and
    /// it has been seen for a few looks (a window just made has no heat yet).
    pub(crate) movable: bool,
}

/// One exchange: a window to give a card side, and the windows whose card
/// sides give the room for it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Swap {
    pub(crate) promote: Key,
    /// Windows to take the card side from, coldest first. Empty when the room
    /// is free already.
    pub(crate) victims: Vec<Key>,
    /// Bytes of card room the victims give.
    pub(crate) credit: u64,
    /// Bytes of the window's room that were free in the cap already (the
    /// rest of what the victims of an earlier swap gave): `credit + spare`
    /// covers the window, which is what the room test asks of a swap.
    pub(crate) spare: u64,
}

/// What to move, in the order to do it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) swaps: Vec<Swap>,
}

/// A window on the card must read at least this many times what the one it
/// replaces does per byte of room, so that two windows of the same heat do
/// not trade places on every look.
const MARGIN: u128 = 2;

/// Bytes read per byte of room, scaled so that integers keep the ratio.
fn density(w: &Window) -> u128 {
    ((w.net() as u128) << 20) / w.size.max(1) as u128
}

impl Window {
    /// What a card side saves per frame: the bytes read, less twice the bytes
    /// rewritten (see `churn`). Zero for a window rewritten about as much as
    /// it is read.
    pub(crate) fn net(&self) -> u64 {
        self.score.saturating_sub(self.churn.saturating_mul(2))
    }
}

/// The exchanges that give the room `cap` (bytes of windows' card sides) to
/// the hottest windows first, sending at most `move_most` bytes of new card
/// sides. `live` is the bytes of card sides the windows in the table hold now,
/// counted as the room test counts them (arenas and card sides already let go
/// and waiting to drop are not in it: they are not room a window can give or
/// take). Windows that are not movable stay where they are, and so do windows
/// that read nothing. A window is promoted into free room first, then into
/// the room of the coldest movable card sides, each of which must read
/// `MARGIN` times less per byte; otherwise it waits and nothing is taken for
/// nothing. A window too big for the room it can get is passed over, a
/// smaller and cooler one after it may still fit.
pub(crate) fn plan(windows: &[Window], cap: u64, live: u64, move_most: u64) -> Plan {
    let mut plan = Plan::default();
    let mut free = cap.saturating_sub(live);
    let mut hot: Vec<&Window> = windows.iter().filter(|w| !w.carded && w.net() > 0 && w.movable).collect();
    hot.sort_by(|a, b| density(b).cmp(&density(a)).then(b.net().cmp(&a.net())).then(a.key.cmp(&b.key)));
    let mut cold: Vec<&Window> = windows.iter().filter(|w| w.carded && w.movable).collect();
    cold.sort_by(|a, b| density(a).cmp(&density(b)).then(a.net().cmp(&b.net())).then(a.key.cmp(&b.key)));
    let mut next_cold = 0;
    let mut moved = 0u64;
    for w in hot {
        if moved + w.size > move_most {
            continue;
        }
        // Victims for this window only; kept if they make the room.
        let (mut at, mut gain, mut credit, mut victims) = (next_cold, free, 0u64, Vec::new());
        let spare = free.min(w.size);
        while gain < w.size {
            let Some(c) = cold.get(at) else { break };
            if density(c) * MARGIN > density(w) {
                break;
            }
            victims.push(c.key);
            gain += c.size;
            credit += c.size;
            at += 1;
        }
        if gain < w.size {
            continue;
        }
        next_cold = at;
        free = gain - w.size;
        moved += w.size;
        plan.swaps.push(Swap { promote: w.key, victims, credit, spare });
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn live(all: &[Window]) -> u64 {
        all.iter().filter(|w| w.carded).map(|w| w.size).sum()
    }

    fn w(id: u64, size_mb: u64, score_mb: u64, carded: bool) -> Window {
        Window { key: (id * 4 * MB, size_mb * MB), size: size_mb * MB, score: score_mb * MB, carded, churn: 0, movable: true }
    }

    fn promoted(p: &Plan) -> Vec<Key> {
        p.swaps.iter().map(|s| s.promote).collect()
    }

    #[test]
    fn room_goes_to_the_hottest_first() {
        // Room for two 4 MB windows; three are hot, none is carded yet.
        let all = [w(1, 4, 1, false), w(2, 4, 4, false), w(3, 4, 3, false)];
        let p = plan(&all, 8 * MB, live(&all), u64::MAX);
        assert_eq!(promoted(&p), vec![all[1].key, all[2].key]);
        assert!(p.swaps.iter().all(|s| s.victims.is_empty() && s.credit == 0));
    }

    #[test]
    fn a_hot_window_takes_the_place_of_a_cold_one() {
        let all = [w(1, 4, 0, true), w(2, 4, 4, false)];
        let p = plan(&all, 4 * MB, live(&all), u64::MAX);
        assert_eq!(p.swaps, vec![Swap { promote: all[1].key, victims: vec![all[0].key], credit: 4 * MB, spare: 0 }]);
    }

    #[test]
    fn near_equal_heat_does_not_trade_places() {
        let all = [w(1, 4, 3, true), w(2, 4, 4, false)];
        assert_eq!(plan(&all, 4 * MB, live(&all), u64::MAX), Plan::default());
    }

    #[test]
    fn a_window_in_use_stays_where_it_is() {
        let mut busy = w(1, 4, 0, true);
        busy.movable = false;
        let all = [busy, w(2, 4, 4, false)];
        assert_eq!(plan(&all, 4 * MB, live(&all), u64::MAX), Plan::default());
    }

    #[test]
    fn a_hot_window_in_use_is_not_swapped() {
        let mut busy = w(2, 4, 4, false);
        busy.movable = false;
        let all = [w(1, 4, 0, true), busy];
        assert_eq!(plan(&all, 4 * MB, live(&all), u64::MAX), Plan::default());
    }

    #[test]
    fn room_held_by_others_is_not_free() {
        // The cap is 4 MB, all of it held by something that is not a window
        // in the table, and no window carded is there to give it up.
        let hot = [w(2, 4, 4, false)];
        assert_eq!(plan(&hot, 4 * MB, 4 * MB, u64::MAX), Plan::default());
    }

    #[test]
    fn size_counts_as_room_taken() {
        // A 4 MB window read as much as a 1 MB one is a quarter as dense: the
        // small one goes first, and the big one does not fit after it.
        let all = [w(1, 4, 2, false), w(2, 1, 2, false)];
        let p = plan(&all, 4 * MB, live(&all), u64::MAX);
        assert_eq!(promoted(&p), vec![all[1].key]);
    }

    #[test]
    fn a_window_too_big_is_passed_over_for_a_smaller_one() {
        // Room for 2 MB; the densest window needs 4 and nothing cold gives
        // the rest, the next one fits.
        let all = [w(1, 4, 40, false), w(2, 2, 8, false)];
        let p = plan(&all, 2 * MB, 0, u64::MAX);
        assert_eq!(promoted(&p), vec![all[1].key]);
    }

    #[test]
    fn several_cold_windows_make_room_for_one_big() {
        let all = [w(1, 1, 0, true), w(2, 1, 0, true), w(3, 2, 8, false)];
        let p = plan(&all, 2 * MB, live(&all), u64::MAX);
        assert_eq!(promoted(&p), vec![all[2].key]);
        assert_eq!(p.swaps[0].victims.len(), 2);
        assert_eq!(p.swaps[0].credit, 2 * MB);
    }

    #[test]
    fn a_victim_is_given_once() {
        let all = [w(1, 4, 0, true), w(2, 4, 8, false), w(3, 4, 8, false)];
        let p = plan(&all, 4 * MB, live(&all), u64::MAX);
        assert_eq!(p.swaps.len(), 1);
    }

    #[test]
    fn nothing_is_taken_when_the_room_cannot_be_made() {
        // The one cold window is 1 MB, the hot one needs 4.
        let all = [w(1, 1, 0, true), w(2, 4, 8, false)];
        assert_eq!(plan(&all, MB, live(&all), u64::MAX), Plan::default());
    }

    #[test]
    fn the_bytes_sent_a_look_are_bounded() {
        let all = [w(1, 4, 4, false), w(2, 4, 4, false), w(3, 4, 4, false)];
        let p = plan(&all, 64 * MB, live(&all), 8 * MB);
        assert_eq!(p.swaps.len(), 2);
    }

    #[test]
    fn a_window_rewritten_as_much_as_it_is_read_is_not_promoted() {
        let mut churny = w(1, 4, 4, false);
        churny.churn = 2 * MB;
        let mut calm = w(2, 4, 3, false);
        calm.churn = 0;
        let p = plan(&[churny, calm], 4 * MB, 0, u64::MAX);
        assert_eq!(promoted(&p), vec![calm.key]);
    }

    #[test]
    fn room_left_over_is_a_spare_of_the_next_swap() {
        // A 4 MB cold window goes for a 1 MB hot one; the next 1 MB window
        // is paid by the 3 MB that are left, and says so.
        let all = [w(1, 4, 0, true), w(2, 1, 4, false), w(3, 1, 3, false)];
        let p = plan(&all, 4 * MB, live(&all), u64::MAX);
        assert_eq!(p.swaps.len(), 2);
        assert_eq!(p.swaps[0].credit, 4 * MB);
        assert_eq!((p.swaps[1].credit, p.swaps[1].spare), (0, MB));
    }

    #[test]
    fn windows_that_read_nothing_are_not_promoted() {
        let all = [w(1, 4, 0, false)];
        assert_eq!(plan(&all, 64 * MB, live(&all), u64::MAX), Plan::default());
    }
}
