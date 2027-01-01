//! Shuffling: a library, which everyone then forgets; the opening hands; and a mulligan. Any seat
//! may shuffle any library.

use std::collections::BTreeSet;

use record::{Known, ObjectId, Seat, State, ZoneKind};

use crate::Refusal;
use crate::chance::Rng;
use crate::moves::{fresh, renumber, stack_of};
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

/// How many cards a hand is dealt.
const HAND: usize = 7;

/// Shuffles a library that has never been seen and deals a hand off the top. Ids are handed out
/// afresh in the shuffled order, so that none tells where its card stood in a list.
pub(crate) fn deal(seat: Seat, state: &mut State, rng: &mut Rng) {
    let mut order = stack_of(state, ZoneKind::Library, seat);
    let mut ids = order.clone();
    ids.sort_unstable();
    mix(rng, &mut order);
    let cards: Vec<_> = order.iter().map(|id| state.objects[id].clone()).collect();
    let kept = cards.len().saturating_sub(HAND);
    for (at, (id, mut card)) in ids.into_iter().zip(cards).enumerate() {
        card.place = at as u32;
        if at >= kept {
            card.zone = ZoneKind::Hand;
            card.place = (at - kept) as u32;
            card.seen = Known::Only([seat].into());
            card.card_known = card.seen.clone();
        }
        state.objects.insert(id, card);
    }
}

/// Shuffles a seat's hand into its library and deals a new hand. Every card that was or is now in
/// the hand becomes a new object, so that nobody shown the old one can follow it. Says their ids.
pub(crate) fn mulligan(
    seat: Seat,
    state: &mut State,
    next: &mut ObjectId,
    rng: &mut Rng,
) -> Vec<ObjectId> {
    let held = stack_of(state, ZoneKind::Hand, seat);
    let mut pile = stack_of(state, ZoneKind::Library, seat);
    pile.extend(&held);
    mix(rng, &mut pile);
    let kept = pile.len().saturating_sub(HAND);
    let mut renewed = Vec::new();
    for (at, id) in pile.into_iter().enumerate() {
        let (zone, place) = match at.checked_sub(kept) {
            Some(drawn) => (ZoneKind::Hand, drawn),
            None => (ZoneKind::Library, at),
        };
        if zone == ZoneKind::Library && !held.contains(&id) {
            forget(state, id);
            if let Some(o) = state.objects.get_mut(&id) {
                o.place = place as u32;
            }
        } else if let Some(card) = state.objects.remove(&id) {
            let mut card = fresh(card, id, zone);
            card.place = place as u32;
            state.objects.insert(*next, card);
            renewed.push(*next);
            *next += 1;
        }
    }
    renewed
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
