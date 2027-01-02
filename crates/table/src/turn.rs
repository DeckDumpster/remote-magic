//! Advancing the turn: passes to the next player still in, raises the turn counter,
//! untaps that player's cards (except those marked "Doesn't untap"), and clears combat
//! and what lasted until end of turn.

use record::{Seat, State, ZoneKind};

use crate::cards::{self, BOOST, DOES_NOT_UNTAP, FRESH, UNTIL_END_OF_TURN};

/// The first player still in the game, going round the table from `start`.
pub(crate) fn still_in(state: &State, start: Seat) -> Option<Seat> {
    let seats = state.players.len() as Seat;
    (0..seats)
        .map(|offset| (start + offset) % seats)
        .find(|seat| state.players.get(seat).is_some_and(|p| !p.out))
}

/// Advances to the next player still in the game. Returns `None` if no players remain.
pub(crate) fn advance(state: &mut State) -> Option<Seat> {
    let seats = state.players.len() as Seat;
    if seats == 0 {
        return None;
    }
    let start = state.moment.active.map_or(0, |active| (active + 1) % seats);
    let next = still_in(state, start)?;

    state.moment.turn += 1;
    state.moment.active = Some(next);

    for o in state.objects.values_mut() {
        o.links
            .retain(|l| l.name != "attacks" && l.name != "blocks");
        o.damage = 0;
        o.facts.remove(BOOST);
        let mut marks = cards::markers(o);
        let before = marks.len();
        marks.retain(|_, dur| dur != UNTIL_END_OF_TURN);
        if marks.len() != before {
            cards::write_markers(o, marks);
        }
    }

    for o in state.objects.values_mut() {
        if o.zone == ZoneKind::Battlefield && o.controller == next {
            o.facts.remove(FRESH);
            if !cards::has_marker(o, DOES_NOT_UNTAP) {
                o.tapped = false;
            }
        }
    }

    Some(next)
}
