//! Pointing: says what is meant, changing nothing. The line holds the card pointed with and, in
//! `to`, what it points at.

use record::{ObjectId, Seat, State, Target};
use serde::{Deserialize, Serialize};

use crate::{Refusal, visible};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub card: ObjectId,
    pub at: Target,
}

impl Point {
    pub(crate) fn apply(&self, by: Seat, state: &State) -> Result<(), Refusal> {
        visible(state, by, self.card)?;
        match self.at {
            Target::Player(seat) if !state.players.contains_key(&seat) => Err(Refusal::NoSuchSeat),
            Target::Player(_) => Ok(()),
            Target::Object(id) => visible(state, by, id).map(drop),
        }
    }
}
