//! Where cards lie on a battlefield. A board is arranged once a card on it has a position, and from
//! then every card on it that is not attached has one. A newcomer's free place is found here, on one
//! board and card size for all, so every browser agrees. It follows `field` in `mockup/page.js`.

use record::{Known, Object, ObjectId, Seat, State, Target, ZoneKind};

use crate::fact;

pub const POSITION: &str = "position";
pub const FACE_DOWN: &str = "face_down";

/// The board that free places are worked out on. Positions are fractions of it.
pub const BOARD: [f64; 2] = [1200.0, 420.0];
/// The width of a creature on that board.
const CARD: f64 = 110.0;
/// A card's width over its height.
const WIDE: f64 = 1.12;
/// How big lands and the like are beside creatures.
const SMALL: f64 = 0.76;
/// The room left between cards.
const GAP: f64 = 4.0;

/// The centre of a card, as fractions of the board.
pub fn position(o: &Object) -> Option<[f64; 2]> {
    serde_json::from_value(o.facts.get(POSITION)?.value.clone()).ok()
}

pub fn face_down(o: &Object) -> bool {
    o.facts.contains_key(FACE_DOWN)
}

fn creature(o: &Object) -> bool {
    face_down(o) || o.is("Creature")
}

/// The width and height of a card on [`BOARD`].
pub fn size(o: &Object) -> [f64; 2] {
    let w = if creature(o) { CARD } else { CARD * SMALL };
    [w, w / WIDE]
}

pub(crate) fn attached(o: &Object) -> bool {
    o.links.iter().any(|l| l.name == "attached_to")
}

pub(crate) fn arranged(state: &State, seat: Seat) -> bool {
    let mut on = state.zone(seat, ZoneKind::Battlefield);
    on.any(|o| o.facts.contains_key(POSITION))
}

/// Whether a spot is on a board.
pub(crate) fn on_board(at: &[f64; 2]) -> bool {
    at.iter().all(|v| (0.0..=1.0).contains(v))
}

/// Keeps the cards of `seat`'s board, all but `moving`, where `drawn` says they are.
pub(crate) fn hold(
    state: &mut State,
    seat: Seat,
    drawn: &[(ObjectId, [f64; 2])],
    moving: &[ObjectId],
) {
    for (id, at) in drawn {
        let there = state.objects.get(id).is_some_and(|o| {
            o.zone == ZoneKind::Battlefield && o.controller == seat && !attached(o)
        });
        if there && !moving.contains(id) {
            put(state, *id, *at);
        }
    }
}

pub(crate) fn put(state: &mut State, id: ObjectId, at: [f64; 2]) {
    if let Some(o) = state.objects.get_mut(&id) {
        o.facts
            .insert(POSITION.into(), fact(at.to_vec(), Known::All));
    }
}

/// Whether two cards can share one place: face-up lands alike but for their printing, or identical
/// tokens, with nothing tied to them.
pub(crate) fn pile(state: &State, a: ObjectId, b: ObjectId) -> bool {
    let alone = |id: ObjectId| {
        let o = state.objects.get(&id)?;
        let tied = state.objects.values().any(|other| {
            let mut links = other.links.iter();
            links.any(|l| l.name != "was" && l.to == Target::Object(id))
        });
        let free = o.links.iter().all(|l| l.name == "was");
        // Never a face-down one: a pile would tell everyone that two hidden cards match.
        let kind = (o.kind == "token" || o.is("Land")) && !face_down(o);
        (kind && free && !tied).then(|| {
            let mut o = o.clone();
            o.facts.remove(POSITION);
            o.facts.remove(crate::cards::FRESH);
            // A land's printing: its pictures, and the card's id where it has no oracle id.
            if o.kind != "token" {
                o.facts.remove(crate::cards::PICTURES);
                o.card = None;
            }
            (o.links, o.place, o.controller) = (Vec::new(), 0, 0);
            o
        })
    };
    alone(a).is_some_and(|a| alone(b) == Some(a))
}

/// Gives every card that needs one a place on the boards that are arranged.
pub(crate) fn settle(state: &mut State) {
    let seats: Vec<_> = state.players.keys().copied().collect();
    for seat in seats {
        if !arranged(state, seat) {
            continue;
        }
        let mut new: Vec<_> = state
            .objects
            .iter()
            .filter(|(_, o)| o.zone == ZoneKind::Battlefield && o.controller == seat)
            .filter(|(_, o)| !attached(o) && !o.facts.contains_key(POSITION))
            .map(|(id, o)| (o.place, *id))
            .collect();
        new.sort_unstable();
        for (_, id) in new {
            let at = free(state, seat, id);
            put(state, id, at);
        }
    }
}

/// A free place beside the cards of its own kind, or the pile of its twin.
fn free(state: &State, seat: Seat, id: ObjectId) -> [f64; 2] {
    let [width, height] = BOARD;
    let kind = |o: &Object| match (creature(o), o.is("Land")) {
        (true, _) => 0,
        (false, true) => 1,
        _ => 2,
    };
    let card = &state.objects[&id];
    let mut taken: Vec<_> = state
        .objects
        .iter()
        .filter(|(_, o)| o.zone == ZoneKind::Battlefield && o.controller == seat && !attached(o))
        .filter_map(|(other, o)| {
            let [x, y] = position(o)?;
            Some((o.place, *other, o, [x * width, y * height]))
        })
        .collect();
    taken.sort_unstable_by_key(|(place, other, ..)| (*place, *other));
    if let Some((_, twin, ..)) = taken.iter().find(|(_, other, ..)| pile(state, id, *other)) {
        return position(&state.objects[twin]).unwrap_or_default();
    }
    let [w, h] = size(card);
    // Its own kind starts at its own place: creatures toward the middle of the table, then lands
    // and the rest along the near edge.
    let mut kin = taken.iter().filter(|(_, _, o, _)| kind(o) == kind(card));
    let right = kin.clone().map(|(.., at)| at[0]).reduce(f64::max);
    let goal = match (right, kin.next_back()) {
        (Some(x), Some((.., at))) => [x + w * 1.1, at[1]],
        _ => [
            [width / 2.0, h],
            [width * 0.3, height - h],
            [width * 0.65, height - h],
        ][kind(card)],
    };
    // Best is least over other cards, then clear of what the page draws over the board's near
    // corners and right side, then nearest the goal.
    let mut best = ((f64::MAX, true, f64::MAX), goal);
    let mut x = w / 2.0 + 6.0;
    while x < width - w / 2.0 - 6.0 {
        let mut y = h / 2.0 + GAP;
        while y < height - h / 2.0 - GAP {
            let over: f64 = taken
                .iter()
                .map(|(_, _, o, at)| {
                    let [v, u] = size(o);
                    ((w + v) / 2.0 + GAP - (x - at[0]).abs()).max(0.0)
                        * ((h + u) / 2.0 + GAP - (y - at[1]).abs()).max(0.0)
                })
                .sum();
            let corner = y > height - 110.0 && (x < 140.0 + w / 2.0 || x > width - 250.0 - w / 2.0);
            let covered = corner || x > width - 132.0 - w / 2.0;
            let cost = (over, covered, (x - goal[0]).hypot((y - goal[1]) * 1.5));
            if cost < best.0 {
                best = (cost, [x, y]);
            }
            y += h / 4.0;
        }
        x += w / 4.0;
    }
    [best.1[0] / width, best.1[1] / height]
}
