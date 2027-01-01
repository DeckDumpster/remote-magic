//! A game of Magic on a table that knows no rules. A [`Table`] holds the state and the record lines
//! that made it; [`Table::act`] is the only way either changes, so the lines always rebuild the state.
//!
//! What the record has no field for is a fact on the object: `position` (a spot on its controller's
//! board, as that player sees it), `face_down`, `printed` (the looks a face-down card gets back) and
//! `commander`, and on a card turned over in a reveal `revealed`. The value of `face_down` is the
//! seat that put the card down.
//!
//! A line says who did it in its `by` fact, which cards it was about in `cards`, which it moved in
//! `moved`, who lost track of which in `lost`, and an undo which line it put back in `undoes`.
//! Only `by`, `undoes` and `shown` are for any seat to see; [`Table::text_for`] words the rest.

pub mod board;
mod forget;
mod look;
mod moves;
mod reveal;
mod show;
mod shuffle;
mod text;
mod undo;

use std::fmt;

use record::{Event, Fact, Facts, Known, Line, Object, ObjectId, Seat, Seq, State, Target, What};
use serde::de::DeserializeOwned;
use serde_json::Value;

use forget::Lost;

pub use look::{Dest, Look, Send};
pub use moves::{Move, Place, Source, To};
pub use reveal::Last;
pub use show::{Show, Shown};
pub use undo::Undo;

/// Something a seat does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Move(Move),
    Undo(Undo),
    Look(Look),
    Send(Send),
    /// Turns over the next card of your library.
    Reveal,
    /// Stops revealing.
    Stop(Last),
    Show(Show),
    /// Shuffles this seat's library.
    Shuffle(Seat),
}

/// What an action did, for its line.
#[derive(Default)]
struct Did {
    name: &'static str,
    /// The cards it was about, by the id each had before and has after.
    cards: Vec<(ObjectId, Option<ObjectId>)>,
    /// The cards an undo can put back; none for a line that never moves any.
    moved: Option<Vec<ObjectId>>,
    lost: Lost,
    to: Vec<Target>,
    /// Written even if nothing changed.
    always: bool,
}

/// Cards that stay where they are, as [`Did::cards`] holds them.
fn same(ids: Vec<ObjectId>) -> Vec<(ObjectId, Option<ObjectId>)> {
    ids.into_iter().map(|id| (id, Some(id))).collect()
}

/// The id each card has after, or had if it is gone.
fn now(cards: &[(ObjectId, Option<ObjectId>)]) -> Vec<ObjectId> {
    let cards = cards.iter();
    cards.map(|(was, now)| now.unwrap_or(*was)).collect()
}

const CARDS: &str = "cards";
const LOST: &str = "lost";
const SHOWN: &str = "shown";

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
    NothingMoved,
    NotInLibrary,
    NothingRevealed,
    NotYourCard,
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
            Refusal::NothingMoved => "that line moved nothing",
            Refusal::NotInLibrary => "that card is not in a library",
            Refusal::NothingRevealed => "nothing is being revealed",
            Refusal::NotYourCard => "that is not yours to show",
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
    /// Where chance has got to.
    chance: u64,
}

impl Table {
    /// A table that starts at `start`, which the first line holds whole. None unless its seats are
    /// two to four, numbered from 0. All chance follows from `seed`.
    pub fn new(start: State, seed: u64) -> Option<Table> {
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
            chance: seed,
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
        let mut chance = self.chance;
        let seq = self.lines.len() as Seq;
        let mut facts = Facts::new();
        let nobody = || Known::Only(Default::default());
        let mut did = Did {
            always: true,
            ..Did::default()
        };
        match action {
            Action::Move(action) => {
                did.name = "move";
                did.cards = action.apply(seat, &mut after, &mut next)?;
                let lost = match action.from {
                    Source::Cards(_) => forget::picked(&self.state, &mut after, seat, &did.cards),
                    Source::Top { .. } => None,
                };
                // A pick from a hand or library is written even if it changed nothing, and
                // moved every card it named, or what an undo says would tell which were picked.
                did.always = lost.is_some();
                did.moved = Some(match lost {
                    Some(_) => now(&did.cards),
                    None => undo::moved(&self.state, &after, &did.cards),
                });
                did.lost = lost.unwrap_or_default();
            }
            Action::Send(action) => {
                did.name = "send";
                did.cards = action.apply(seat, &mut after, &mut next)?;
                let lost = forget::picked(&self.state, &mut after, seat, &did.cards);
                did.lost = lost.unwrap_or_default();
                did.moved = Some(now(&did.cards));
            }
            Action::Undo(action) => {
                did.name = "undo";
                did.moved = Some(action.apply(&self.lines, seat, &mut after, &mut next)?);
                facts.insert(undo::UNDOES.into(), fact(action.line, Known::All));
            }
            Action::Look(action) => {
                did.name = "look";
                did.cards = same(action.apply(seat, &mut after)?);
            }
            Action::Reveal => {
                did.name = "reveal";
                did.cards = same(vec![reveal::turn(seat, &mut after, seq)?]);
            }
            Action::Stop(last) => {
                did.name = "stop";
                did.cards = reveal::stop(last, seat, &mut after, &mut next, &mut chance)?;
                did.moved = Some(now(&did.cards));
            }
            Action::Show(action) => {
                did.name = "show";
                did.cards = same(action.apply(seat, &mut after)?);
                did.to.extend(action.to.map(Target::Player));
                let what = match action.what {
                    Shown::Hand => "hand",
                    Shown::Library => "library",
                    Shown::Cards(_) => "cards",
                };
                facts.insert(SHOWN.into(), fact(what, Known::All));
            }
            Action::Shuffle(whose) => {
                did.name = "shuffle";
                shuffle::apply(whose, &mut after, &mut chance)?;
                did.to.push(Target::Player(whose));
            }
        }
        let sets = self.state.until(&after);
        if sets.is_empty() && !did.always {
            return Ok(Vec::new());
        }
        facts.insert("by".into(), fact(seat, Known::All));
        // Ids of hidden cards, so for the table alone: no seat is sent them.
        if let Some(moved) = did.moved {
            facts.insert(undo::MOVED.into(), fact(moved, nobody()));
        }
        if !did.cards.is_empty() {
            let cards = serde_json::json!(did.cards);
            facts.insert(CARDS.into(), fact(cards, nobody()));
        }
        if !did.lost.is_empty() {
            let lost = serde_json::json!(did.lost);
            facts.insert(LOST.into(), fact(lost, nobody()));
        }
        let line = Line {
            seq,
            what: What::Event(Event {
                name: did.name.into(),
                because: None,
                to: did.to,
                amount: None,
                facts,
                sets,
            }),
        };
        (self.state, self.next, self.chance) = (after, next, chance);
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

    /// The newest line that moved this card and has not been put back; undo lines are passed over,
    /// as are picks this seat could not follow.
    pub fn last_on(&self, seat: Seat, card: ObjectId) -> Result<Option<Seq>, Refusal> {
        visible(&self.state, seat, card)?;
        Ok(undo::last_on(&self.lines, seat, card))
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

/// What a line's fact holds.
fn read<T: DeserializeOwned>(event: &Event, name: &str) -> Option<T> {
    let fact = event.facts.get(name)?;
    serde_json::from_value(fact.value.clone()).ok()
}

/// Shows a card to this seat, or to all; of a face-down one, also what it hides.
fn reveal_to(state: &mut State, id: ObjectId, to: Option<Seat>) {
    let Some(o) = state.objects.get_mut(&id) else {
        return;
    };
    let more = to.map_or(Known::All, |to| Known::Only([to].into()));
    o.seen = union(&o.seen, &more);
    o.card_known = union(&o.card_known, &more);
    if board::face_down(o) {
        for name in [moves::PRINTED, "commander"] {
            if let Some(fact) = o.facts.get_mut(name) {
                fact.known = union(&fact.known, &more);
            }
        }
    }
}

/// Everyone who is in either.
fn union(a: &Known, b: &Known) -> Known {
    match (a, b) {
        (Known::Only(a), Known::Only(b)) => Known::Only(a | b),
        _ => Known::All,
    }
}

fn sees(known: &Known, seat: Seat) -> bool {
    match known {
        Known::All => true,
        Known::Only(seats) => seats.contains(&seat),
    }
}
