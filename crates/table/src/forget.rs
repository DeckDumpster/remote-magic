//! Who loses track when cards are picked out of a hand or library by someone choosing which. A seat
//! that can't see where they went forgets every card it could have been, or a known card vanishing
//! or changing place would tell which one was picked. Taking the top cards is no pick.

use std::collections::{BTreeMap, BTreeSet};

use record::{Known, Object, ObjectId, Seat, State, ZoneKind};

use crate::moves::stack_of;
use crate::sees;

/// For each seat that lost track, the cards it may no longer tell apart, by the ids they have after.
pub(crate) type Lost = Vec<(Seat, Vec<ObjectId>)>;

/// Makes the seats that could not follow `by`'s pick forget, and says who lost what. `picked` holds
/// each card's id before and after. None if nothing was picked from a hand or library.
pub(crate) fn picked(
    before: &State,
    after: &mut State,
    by: Seat,
    picked: &[(ObjectId, Option<ObjectId>)],
) -> Option<Lost> {
    let mut piles = BTreeMap::<_, BTreeMap<ObjectId, Option<ObjectId>>>::new();
    for (was, now) in picked {
        let o = &before.objects[was];
        if matches!(o.zone, ZoneKind::Hand | ZoneKind::Library) {
            let pile = piles.entry((o.zone, o.owner)).or_default();
            pile.insert(*was, *now);
        }
    }
    let mut lost = BTreeMap::<Seat, BTreeSet<ObjectId>>::new();
    for (&(zone, owner), picked) in &piles {
        let mut pool = stack_of(before, zone, owner);
        // Of a library, what lies from the lowest to the highest card the picker could see: a
        // card between two of them would shift by which was taken.
        if zone == ZoneKind::Library {
            let seen = |id: &ObjectId| sees(&before.objects[id].seen, by);
            let low = pool.iter().position(seen).unwrap_or(0);
            let high = pool.iter().rposition(seen).unwrap_or(0);
            pool = pool[low..=high].to_vec();
        }
        for &seat in before.players.keys() {
            // Its owner sees all of a hand, before and after.
            let follows = seat == by || zone == ZoneKind::Hand && seat == owner;
            let went_unseen = picked.values().any(|now| {
                let o = now.and_then(|id| after.objects.get(&id));
                o.is_some_and(|o| hidden(o, seat))
            });
            if follows || !went_unseen {
                continue;
            }
            for was in &pool {
                let now = picked.get(was);
                let Some(id) = now.copied().unwrap_or(Some(*was)) else {
                    continue;
                };
                let Some(o) = after.objects.get_mut(&id) else {
                    continue;
                };
                if now.is_some() && !hidden(o, seat) {
                    continue;
                }
                lost.entry(seat).or_default().insert(id);
                if matches!(o.zone, ZoneKind::Hand | ZoneKind::Library) {
                    o.seen = without(&o.seen, seat, before);
                    o.card_known = without(&o.card_known, seat, before);
                }
            }
        }
    }
    let lost = lost.into_iter();
    let lost = lost.map(|(seat, ids)| (seat, ids.into_iter().collect()));
    (!piles.is_empty()).then(|| lost.collect())
}

/// Whether a card that has just arrived where it is can't be told by this seat.
fn hidden(o: &Object, seat: Seat) -> bool {
    match o.zone {
        ZoneKind::Library => true,
        ZoneKind::Hand => seat != o.owner,
        _ => !sees(&o.card_known, seat),
    }
}

/// `known` with this seat left out.
pub(crate) fn without(known: &Known, seat: Seat, state: &State) -> Known {
    let mut seats: BTreeSet<Seat> = match known {
        Known::All => state.players.keys().copied().collect(),
        Known::Only(seats) => seats.clone(),
    };
    seats.remove(&seat);
    Known::Only(seats)
}
