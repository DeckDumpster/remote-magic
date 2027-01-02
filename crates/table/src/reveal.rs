//! Reveal from the top of your library until you stop. Each card turned over is a line of its own,
//! marked `revealed` with that line's number; on stopping, the last may be kept and the rest go to
//! the bottom at random.

use record::{Known, ObjectId, Seat, Seq, State, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::chance::Rng;
use crate::moves::{Place, To, place, stack_of};
use crate::{Refusal, board, fact, reveal_to, shuffle};

pub(crate) const REVEALED: &str = "revealed";

/// What becomes of the last card turned over.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Last {
    Battlefield,
    Stack,
    Hand,
    /// It goes to the bottom with the others.
    Rest,
}

/// Turns over the highest card not turned over yet.
pub(crate) fn turn(by: Seat, state: &mut State, line: Seq) -> Result<ObjectId, Refusal> {
    let library = stack_of(state, ZoneKind::Library, by);
    let mut down = library.into_iter().rev();
    let id = down.find(|id| !state.objects[id].facts.contains_key(REVEALED));
    let id = id.ok_or(Refusal::NotThatMany)?;
    reveal_to(state, id, None);
    if let Some(o) = state.objects.get_mut(&id) {
        o.facts.insert(REVEALED.into(), fact(line, Known::All));
    }
    Ok(id)
}

pub(crate) fn stop(
    last: Last,
    by: Seat,
    state: &mut State,
    next: &mut ObjectId,
    rng: &mut Rng,
) -> Result<Vec<(ObjectId, Option<ObjectId>)>, Refusal> {
    let turned = |id: &ObjectId| state.objects[id].facts.get(REVEALED)?.value.as_u64();
    let library = stack_of(state, ZoneKind::Library, by).into_iter();
    let mut found: Vec<_> = library.filter_map(|id| Some((turned(&id)?, id))).collect();
    // In the order they were turned over.
    found.sort_unstable();
    let mut rest: Vec<_> = found.into_iter().map(|(_, id)| id).collect();
    if rest.is_empty() {
        return Err(Refusal::NothingRevealed);
    }
    let to = |zone, place| To {
        seat: by,
        zone,
        place,
        tapped: false,
        face_down: false,
        other: false,
    };
    let kept = match last {
        Last::Battlefield => Some(ZoneKind::Battlefield),
        Last::Stack => Some(ZoneKind::Stack),
        Last::Hand => Some(ZoneKind::Hand),
        Last::Rest => None,
    };
    let mut sent = Vec::new();
    if let Some(zone) = kept
        && let Some(id) = rest.pop()
    {
        sent.push((id, place(state, next, by, id, &to(zone, Place::Top))));
    }
    shuffle::mix(rng, &mut rest);
    for id in rest {
        let now = place(state, next, by, id, &to(ZoneKind::Library, Place::Bottom));
        shuffle::forget(state, id);
        sent.push((id, now));
    }
    board::settle(state);
    Ok(sent)
}
