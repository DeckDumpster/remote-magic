//! A game of Magic on a table that knows no rules. A [`Table`] holds the state and the record lines
//! that made it; [`Table::act`] is the only way either changes, so the lines always rebuild the state.
//!
//! What the record has no field for is a fact on the object: `position` (a spot on its controller's
//! board, as that player sees it), `face_down`, `printed` (the looks a face-down card gets back) and
//! `commander`. A line says who did it in its `by` fact, which cards it moved in `moved`, and an undo
//! which line it put back in `undoes`.

pub mod board;
mod moves;
mod undo;

use std::fmt;

use record::{Event, Fact, Facts, Known, Line, Object, ObjectId, Seat, Seq, State, What};
use serde_json::Value;

pub use moves::{Move, Place, Source, To};
pub use undo::Undo;

/// Something a seat does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Move(Move),
    Undo(Undo),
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
    NoSuchLine,
    NotMoved,
    NotYours,
    AlreadyUndone,
    MovedAgain,
    ChangedAgain,
    Shuffled,
    ShuffleStays,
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
            Refusal::NoSuchLine => "there is no such line",
            Refusal::NotMoved => "that line did not move that card",
            Refusal::NotYours => "that line is not yours to put back",
            Refusal::AlreadyUndone => "that has been put back already",
            Refusal::MovedAgain => "it has moved again since",
            Refusal::ChangedAgain => "it has changed again since",
            Refusal::Shuffled => "that library has been shuffled since",
            Refusal::ShuffleStays => "a shuffle can't be put back",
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
        let mut facts = Facts::new();
        let (name, moved) = match action {
            Action::Move(action) => {
                let named = action.apply(seat, &mut after, &mut next)?;
                ("move", undo::moved(&self.state, &after, &named))
            }
            Action::Undo(action) => {
                let moved = action.apply(&self.lines, seat, &mut after, &mut next)?;
                facts.insert(undo::UNDOES.into(), fact(action.line, Known::All));
                ("undo", moved)
            }
        };
        let sets = self.state.until(&after);
        // An undo is written even if it found nothing to change, so that it counts.
        if sets.is_empty() && name == "move" {
            return Ok(Vec::new());
        }
        facts.insert("by".into(), fact(seat, Known::All));
        // Ids of hidden cards, so for the table alone: no seat is sent them.
        let nobody = Known::Only(Default::default());
        facts.insert(undo::MOVED.into(), fact(moved, nobody));
        let line = Line {
            seq: self.lines.len() as Seq,
            what: What::Event(Event {
                name: name.into(),
                because: None,
                to: Vec::new(),
                amount: None,
                facts,
                sets,
            }),
        };
        (self.state, self.next) = (after, next);
        self.lines.push(line.clone());
        Ok(vec![line])
    }

    /// Puts a line back for `seat`, or only its part in the cards `only`.
    pub fn undo(
        &mut self,
        seat: Seat,
        line: Seq,
        only: Option<Vec<ObjectId>>,
    ) -> Result<Vec<Line>, Refusal> {
        self.act(seat, Action::Undo(Undo { line, only }))
    }

    /// Why [`Table::undo`] would be refused, if it would.
    pub fn can_undo(
        &self,
        seat: Seat,
        line: Seq,
        only: Option<Vec<ObjectId>>,
    ) -> Result<(), Refusal> {
        Undo { line, only }.check(&self.lines, &self.state, seat)
    }

    /// The newest line that moved this card and has not been put back; undo lines are passed over.
    pub fn last_on(&self, seat: Seat, card: ObjectId) -> Result<Option<Seq>, Refusal> {
        visible(&self.state, seat, card)?;
        Ok(undo::last_on(&self.lines, card))
    }
}

fn fact(value: impl Into<Value>, known: Known) -> Fact {
    let value = value.into();
    Fact { value, known }
}

/// The object with this id, if this seat can see it.
fn visible(state: &State, seat: Seat, id: ObjectId) -> Result<&Object, Refusal> {
    let found = state.objects.get(&id).filter(|o| sees(&o.seen, seat));
    found.ok_or(Refusal::NoSuchCard)
}

fn sees(known: &Known, seat: Seat) -> bool {
    match known {
        Known::All => true,
        Known::Only(seats) => seats.contains(&seat),
    }
}
