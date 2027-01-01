//! Shuffle a library; everyone forgets it. Any seat may shuffle any library.

use std::collections::BTreeSet;

use record::{Known, ObjectId, Seat, State, ZoneKind};

use crate::Refusal;
use crate::moves::{renumber, stack_of};
use crate::reveal::REVEALED;

pub(crate) fn apply(seat: Seat, state: &mut State, chance: &mut u64) -> Result<(), Refusal> {
    if !state.players.contains_key(&seat) {
        return Err(Refusal::NoSuchSeat);
    }
    let mut library = stack_of(state, ZoneKind::Library, seat);
    mix(chance, &mut library);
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

/// Puts the cards in an order that follows from the seed alone (splitmix64, Fisher and Yates).
pub(crate) fn mix(chance: &mut u64, ids: &mut [ObjectId]) {
    for left in (2..=ids.len()).rev() {
        *chance = chance.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *chance;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ids.swap(left - 1, ((z ^ (z >> 31)) % left as u64) as usize);
    }
}
