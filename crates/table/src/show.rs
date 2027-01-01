//! Show your hand, your library or single cards to one player or to everyone. It covers the cards
//! there now, and showing them does not show them to you.

use std::collections::BTreeSet;

use record::{ObjectId, Seat, State, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::moves::stack_of;
use crate::{Refusal, board, reveal_to, sees, visible};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shown {
    Hand,
    Library,
    Cards(Vec<ObjectId>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Show {
    pub what: Shown,
    /// None is everyone.
    #[serde(default)]
    pub to: Option<Seat>,
}

impl Show {
    /// Says which cards it showed.
    pub(crate) fn apply(&self, by: Seat, state: &mut State) -> Result<Vec<ObjectId>, Refusal> {
        if self.to.is_some_and(|to| !state.players.contains_key(&to)) {
            return Err(Refusal::NoSuchSeat);
        }
        let ids = match &self.what {
            Shown::Hand => stack_of(state, ZoneKind::Hand, by),
            Shown::Library => stack_of(state, ZoneKind::Library, by),
            Shown::Cards(ids) => {
                let mut named = BTreeSet::new();
                for id in ids {
                    visible(state, by, *id)?;
                    if !named.insert(id) {
                        return Err(Refusal::NamedTwice);
                    }
                }
                let mine = |id: &ObjectId| {
                    let o = &state.objects[id];
                    let put_down = o.facts.get(board::FACE_DOWN);
                    let put_down = put_down.and_then(|f| f.value.as_u64()) == Some(by.into());
                    sees(&o.card_known, by) && (o.owner == by || put_down)
                };
                if !ids.iter().all(mine) {
                    return Err(Refusal::NotYourCard);
                }
                ids.clone()
            }
        };
        for id in &ids {
            reveal_to(state, *id, self.to);
        }
        Ok(ids)
    }
}
