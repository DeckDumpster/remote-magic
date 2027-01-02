//! Look at the top of your library, or all of it, and then send cards out of a library: the one you
//! looked at, or one you were shown. Cards not sent stay where they are.

use std::collections::BTreeSet;

use record::{ObjectId, Seat, State, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::moves::{Place, To, place, stack_of};
use crate::{Refusal, board, reveal_to, visible};

/// Look at this many cards from the top of your own library; none is all of it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    #[serde(default)]
    pub count: Option<u32>,
}

/// Where a card sent out of a library goes. Every zone is the owner's but the battlefield, which is
/// the sender's.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dest {
    Top,
    Bottom,
    Hand,
    Graveyard,
    Exile,
    Battlefield,
}

/// Cards in a library, in the order chosen. The first named for the top is drawn first, and the last
/// named for the bottom lies lowest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Send {
    pub cards: Vec<(ObjectId, Dest)>,
}

impl Look {
    /// Shows the cards to `by` and says which they are, from the top down.
    pub(crate) fn apply(self, by: Seat, state: &mut State) -> Result<Vec<ObjectId>, Refusal> {
        let library = stack_of(state, ZoneKind::Library, by);
        let count = self.count.map_or(library.len(), |count| count as usize);
        if count > library.len() {
            return Err(Refusal::NotThatMany);
        }
        let ids: Vec<_> = library.into_iter().rev().take(count).collect();
        for id in &ids {
            reveal_to(state, *id, Some(by));
        }
        Ok(ids)
    }
}

impl Send {
    pub(crate) fn apply(
        &self,
        by: Seat,
        state: &mut State,
        next: &mut ObjectId,
    ) -> Result<Vec<(ObjectId, Option<ObjectId>)>, Refusal> {
        let mut named = BTreeSet::new();
        for (id, _) in &self.cards {
            if visible(state, by, *id)?.zone != ZoneKind::Library {
                return Err(Refusal::NotInLibrary);
            }
            if !named.insert(*id) {
                return Err(Refusal::NamedTwice);
            }
        }
        // Each for the top goes on those already there, so the first named goes last.
        let top = self.cards.iter().rev().filter(|(_, to)| *to == Dest::Top);
        let rest = self.cards.iter().filter(|(_, to)| *to != Dest::Top);
        let sent = top
            .chain(rest)
            .map(|(id, dest)| {
                let (zone, at) = match dest {
                    Dest::Top => (ZoneKind::Library, Place::Top),
                    Dest::Bottom => (ZoneKind::Library, Place::Bottom),
                    Dest::Hand => (ZoneKind::Hand, Place::Top),
                    Dest::Graveyard => (ZoneKind::Graveyard, Place::Top),
                    Dest::Exile => (ZoneKind::Exile, Place::Top),
                    Dest::Battlefield => (ZoneKind::Battlefield, Place::Top),
                };
                let to = To {
                    seat: by,
                    zone,
                    place: at,
                    tapped: false,
                    face_down: false,
                    other: false,
                };
                (*id, place(state, next, by, *id, &to))
            })
            .collect();
        board::settle(state);
        Ok(sent)
    }
}
