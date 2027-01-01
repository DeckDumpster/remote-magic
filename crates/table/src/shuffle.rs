//! Shuffle a library; everyone forgets it. Any seat may shuffle any library.

use std::collections::BTreeSet;

use record::{Known, ObjectId, Seat, State, ZoneKind};

use crate::Refusal;
use crate::chance::Rng;
use crate::moves::{renumber, stack_of};
use crate::reveal::REVEALED;

pub(crate) fn apply(seat: Seat, state: &mut State, rng: &mut Rng) -> Result<(), Refusal> {
    if !state.players.contains_key(&seat) {
        return Err(Refusal::NoSuchSeat);
    }
    let mut library = stack_of(state, ZoneKind::Library, seat);
    mix(rng, &mut library);
    renumber(state, &library);
    for id in library {
        forget(state, id);
    }
    Ok(())
}

/// Nobody knows which card this is any more.
pub(crate) fn forget(state: &mut State, id: ObjectId) {
    if let Some(o) = state.objects.get_mut(&id) {
        o.seen = Known::Only(BTreeSet::new());
        o.card_known = o.seen.clone();
        o.facts.remove(REVEALED);
    }
}

/// Puts the cards in an order that follows from the seed alone (Fisher and Yates).
pub(crate) fn mix(rng: &mut Rng, ids: &mut [ObjectId]) {
    for left in (2..=ids.len()).rev() {
        ids.swap(left - 1, rng.under(left as u64) as usize);
    }
}
