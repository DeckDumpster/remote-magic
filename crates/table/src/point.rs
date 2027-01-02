//! Pointing: says what is meant. The line holds the card pointed with and, in `to`, what it points
//! at. Something on the stack keeps it as a target, until it is pointed at the same thing again.

use record::{Link, ObjectId, Seat, State, Target, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::cards::is_open_zone;
use crate::{Refusal, visible};

pub(crate) const TARGETS: &str = "targets";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub card: ObjectId,
    pub at: Target,
}

impl Point {
    pub(crate) fn apply(&self, by: Seat, state: &mut State) -> Result<(), Refusal> {
        visible(state, by, self.card)?;
        let open = match self.at {
            Target::Player(seat) if !state.players.contains_key(&seat) => {
                return Err(Refusal::NoSuchSeat);
            }
            Target::Player(_) => true,
            Target::Object(id) => is_open_zone(visible(state, by, id)?.zone),
        };
        if let Some(o) = state.objects.get_mut(&self.card)
            && o.zone == ZoneKind::Stack
            && open
        {
            let link = Link {
                name: TARGETS.into(),
                to: self.at.clone(),
            };
            let had = o.links.len();
            o.links.retain(|l| *l != link);
            if o.links.len() == had {
                o.links.push(link);
            }
        }
        Ok(())
    }
}
