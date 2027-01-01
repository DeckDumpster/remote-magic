//! A game of Magic on a table that knows no rules. A [`Table`] holds the state and the record lines
//! that made it; [`Table::act`] is the only way either changes, so the lines always rebuild the state.
//!
//! What the record has no field for is a fact on the object: `position` (a spot on its controller's
//! board, as that player sees it), `face_down`, `printed` (the looks a face-down card gets back) and
//! `commander`. A line says who did it in its `by` fact.

pub mod board;
mod moves;

use std::fmt;

use record::{Event, Fact, Known, Line, Object, ObjectId, Seat, Seq, State, What};
use serde_json::Value;

pub use moves::{Move, Place, Source, To};

/// Something a seat does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Move(Move),
}

/// Why an action changed nothing. It is shown to the seat that asked, so it names no card: a card
/// that seat can't see is refused exactly as one that does not exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoSuchCard,
    NoSuchSeat,
    NotThatMany,
    NamedTwice,
    NoSuchZone,
    NoSuchSpot,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::NoSuchCard => "there is no such card",
            Refusal::NoSuchSeat => "there is no such seat",
            Refusal::NotThatMany => "the library does not hold that many cards",
            Refusal::NamedTwice => "a card is named twice",
            Refusal::NoSuchZone => "there is no such zone",
            Refusal::NoSuchSpot => "there is no such spot",
        })
    }
}

impl std::error::Error for Refusal {}

#[derive(Clone, Debug)]
pub struct Table {
    state: State,
    lines: Vec<Line>,
    /// The id of the next new object; none is ever used again.
    next: ObjectId,
}

impl Table {
    /// A table that starts at `start`, which the first line holds whole. None unless its seats are
    /// two to four, numbered from 0.
    pub fn new(start: State) -> Option<Table> {
        let seats = start.players.len();
        if !(2..=4).contains(&seats) || !start.players.keys().copied().eq(0..seats as Seat) {
            return None;
        }
        let next = start.objects.keys().next_back().map_or(1, |id| id + 1);
        let what = What::State(Box::new(start.clone()));
        Some(Table {
            state: start,
            lines: vec![Line { seq: 0, what }],
            next,
        })
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// Does `action` for `seat` and returns the lines it added, none if nothing changed. A refused
    /// action changes nothing.
    pub fn act(&mut self, seat: Seat, action: Action) -> Result<Vec<Line>, Refusal> {
        if !self.state.players.contains_key(&seat) {
            return Err(Refusal::NoSuchSeat);
        }
        let mut after = self.state.clone();
        let mut next = self.next;
        let name = match action {
            Action::Move(action) => {
                action.apply(seat, &mut after, &mut next)?;
                "move"
            }
        };
        let sets = self.state.until(&after);
        if sets.is_empty() {
            return Ok(Vec::new());
        }
        let line = Line {
            seq: self.lines.len() as Seq,
            what: What::Event(Event {
                name: name.into(),
                because: None,
                to: Vec::new(),
                amount: None,
                facts: [("by".into(), fact(seat, Known::All))].into(),
                sets,
            }),
        };
        (self.state, self.next) = (after, next);
        self.lines.push(line.clone());
        Ok(vec![line])
    }
}

fn fact(value: impl Into<Value>, known: Known) -> Fact {
    let value = value.into();
    Fact { value, known }
}

/// The object with this id, if this seat can see it.
fn visible(state: &State, seat: Seat, id: ObjectId) -> Result<&Object, Refusal> {
    let sees = |o: &&Object| match &o.seen {
        Known::All => true,
        Known::Only(seats) => seats.contains(&seat),
    };
    let found = state.objects.get(&id).filter(sees);
    found.ok_or(Refusal::NoSuchCard)
}
