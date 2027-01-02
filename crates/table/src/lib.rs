//! A game of Magic on a table that knows no rules. A [`Table`] holds the state and the record lines
//! that made it; [`Table::act`] is the only way either changes, so the lines always rebuild the state.
//!
//! What the record has no field for is a fact on the object or player: `position` (a spot on its
//! controller's board, as that player sees it), `face_down`, `printed` (the looks a face-down card
//! gets back), `back_face`, `other_face`, `printed_pt`, `markers`, `creature_types`, `note`, `boost`, `fresh`,
//! `commander`, `commander_damage`, `commander_tax`, and on a card turned over in a reveal
//! `revealed`. The value of `face_down` is the seat that put the card down. `pictures` and `makes`
//! come with the starting state and stay with the card, known only to those who may know it.
//!
//! A line says who did it in its `by` fact, which cards it was about in `cards`, which it moved or
//! changed in `moved`, who lost track of which in `lost`, and an undo which line it put back in
//! `undoes`. Of these only `by`, `undoes` and `shown` are for any seat to see, as is what a die,
//! coin or random pick says of itself; [`Table::text_for`] words the rest.

mod arrange;
pub mod board;
pub mod cards;
mod chance;
mod combat;
mod first;
mod forget;
mod look;
mod make;
mod moves;
pub mod player;
mod point;
mod reveal;
mod show;
mod shuffle;
mod sync;
mod text;
mod turn;
mod undo;

use std::fmt;

use record::{
    Event, Fact, Facts, Header, Known, Line, Object, ObjectId, Seat, Seq, Set, State, Target,
    VERSION, What,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use forget::Lost;

pub use arrange::Slide;
pub use cards::{CardChange, Change};
pub use chance::Chance;
pub use combat::Combat;
pub use look::{Dest, Look, Send};
pub use make::{DeckToken, Make, TOKENS};
pub use moves::{Move, Place, Source, To};
pub use player::PlayerChange;
pub use point::Point;
pub use reveal::Last;
pub use show::{Show, Shown};
pub use sync::{CardMove, CardResolution, CardShow, LibraryEdge, Pointed, ShowKind, ZonePlace};
pub use undo::{Marks, Undo};

/// Something a seat does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Move(Move),
    Card(CardChange),
    Combat(Combat),
    Make(Make),
    Player(PlayerChange),
    /// Changes the name of the seat that asks.
    Rename(String),
    NextTurn,
    Chance(Chance),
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
    /// Shuffles your opening hand into your library and deals you seven, before the game begins.
    Mulligan,
    /// Says who goes first, which shuffles the libraries and deals the opening hands. Nothing else
    /// but a change of name can be done in a game from [`Table::open`] until then.
    First(Seat),
    /// Keeps your opening hand. Turn 1 begins when every player still in has; until then only this,
    /// a mulligan, a change of name and taking a player out can be done, and the last two put back.
    Keep,
    Slide(Slide),
    /// Groups the cards of this seat's board by kind again.
    Tidy(Seat),
    Point(Point),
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
    amount: Option<i64>,
    /// Written even if nothing changed.
    always: bool,
    /// The whole state is written after the line.
    whole: bool,
}

impl Did {
    /// For a line about exactly the cards it changed.
    fn changed(&mut self, ids: Vec<ObjectId>) {
        self.cards = same(ids.clone());
        self.moved = Some(ids);
        self.always = false;
    }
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
pub(crate) const FROM_TOP: &str = "from_top";

/// Why an action changed nothing. It is shown to the seat that asked, so it names no card: a card
/// that seat can't see is refused exactly as one that does not exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
    WrongZone,
    NotKnown,
    FaceDown,
    AttachLoop,
    NotAttacking,
    NotACommander,
    TooFewSides,
    EmptyZone,
    LaterTurn,
    NoSuchToken,
    ChooseFirst,
    AlreadyChosen,
    KeepFirst,
    GameBegun,
    OutOfGame,
    EmptyName,
    NoSecondSpell,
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
            Refusal::WrongZone => "that card is not in a zone that allows this",
            Refusal::NotKnown => "you do not know which card that is",
            Refusal::FaceDown => "a face-down card can't be turned over",
            Refusal::AttachLoop => "a card can't be attached to itself or in a ring",
            Refusal::NotAttacking => "that card is not attacking",
            Refusal::NotACommander => "that card is not a commander",
            Refusal::TooFewSides => "a die needs at least two sides",
            Refusal::EmptyZone => "that zone holds no cards",
            Refusal::LaterTurn => "put back the later turns first",
            Refusal::NoSuchToken => "your deck makes no such token",
            Refusal::ChooseFirst => "who goes first has not been chosen yet",
            Refusal::AlreadyChosen => "who goes first has been chosen already",
            Refusal::KeepFirst => "not everyone has kept an opening hand yet",
            Refusal::GameBegun => "the game has begun",
            Refusal::OutOfGame => "you are out of the game",
            Refusal::EmptyName => "a name can't be empty",
            Refusal::NoSecondSpell => "that card has only one spell",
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
    /// Seeded source of chance; never written to any line or refusal.
    rng: chance::Rng,
}

impl Table {
    /// A table that starts at `start`, which the first line holds whole. None unless its seats are
    /// two to four, numbered from 0. All chance follows from `seed`.
    pub fn new(mut start: State, seed: u64) -> Option<Table> {
        valid_seats(&start)?;
        cards::hold_back(&mut start);
        player::name_commanders(&mut start);
        let next = start.objects.keys().next_back().map_or(1, |id| id + 1);
        let what = What::State(Box::new(start.clone()));
        Some(Table {
            state: start,
            lines: vec![Line { seq: 0, what }],
            next,
            rng: chance::Rng::new(seed),
        })
    }

    /// A table with a record [`Header`] at line 0 and `start` at line 1.
    pub fn with_header(header: Header, mut start: State, seed: u64) -> Option<Table> {
        valid_seats(&start)?;
        cards::hold_back(&mut start);
        player::name_commanders(&mut start);
        let next = start.objects.keys().next_back().map_or(1, |id| id + 1);
        let lines = vec![
            Line {
                seq: 0,
                what: What::Header(header),
            },
            Line {
                seq: 1,
                what: What::State(Box::new(start.clone())),
            },
        ];
        Some(Table {
            state: start,
            lines,
            next,
            rng: chance::Rng::new(seed),
        })
    }

    /// Rebuilds a table from saved record lines, continuing chance from `seed` and never reusing
    /// any object id that ever appeared in `lines`.
    pub fn from_lines(lines: Vec<Line>, seed: u64) -> Result<Table, String> {
        if lines.is_empty() {
            return Err("record is empty".into());
        }
        let mut state: Option<State> = None;
        let mut max_id: ObjectId = 0;
        for (i, line) in lines.iter().enumerate() {
            if line.seq != i as Seq {
                return Err(format!("line {i} is numbered {}", line.seq));
            }
            match &line.what {
                What::Header(h) => {
                    if h.version > VERSION {
                        return Err(format!("version {} is newer than this program", h.version));
                    }
                }
                What::State(whole) => {
                    if let Some(&hi) = whole.objects.keys().next_back() {
                        max_id = max_id.max(hi);
                    }
                    state = Some((**whole).clone());
                }
                What::Event(event) => {
                    let s = state
                        .as_mut()
                        .ok_or_else(|| format!("event at line {i} before any state"))?;
                    for set in &event.sets {
                        match set {
                            Set::Object { id, .. } | Set::Gone(id) => max_id = max_id.max(*id),
                            _ => {}
                        }
                        s.apply(set);
                    }
                    if let Some(moved) = read::<Vec<ObjectId>>(event, undo::MOVED) {
                        for id in moved {
                            max_id = max_id.max(id);
                        }
                    }
                    if let Some(cards) = read::<Vec<(ObjectId, Option<ObjectId>)>>(event, CARDS) {
                        for (was, now) in cards {
                            max_id = max_id.max(was);
                            if let Some(now) = now {
                                max_id = max_id.max(now);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let state = state.ok_or_else(|| "record has no state line".to_string())?;
        valid_seats(&state).ok_or_else(|| "record must have 2 to 4 seats from 0".to_string())?;
        Ok(Table {
            state,
            lines,
            next: max_id + 1,
            rng: chance::Rng::new(seed),
        })
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The first object id a card ever had, following its `was` links across zone changes.
    pub fn card_of(&self, id: ObjectId) -> ObjectId {
        undo::root_of(&self.lines, id)
    }

    /// How much commander damage `seat` has taken from `commander` (by any id it has had).
    pub fn commander_damage(&self, seat: Seat, commander: ObjectId) -> i32 {
        let Some(p) = self.state.players.get(&seat) else {
            return 0;
        };
        player::commander_damage(p, self.card_of(commander))
    }

    /// The commander tax accumulated on `commander` (by any id it has had).
    pub fn commander_tax(&self, commander: ObjectId) -> i32 {
        let root = self.card_of(commander);
        let owner = self
            .state
            .objects
            .get(&commander)
            .map(|o| o.owner)
            .or_else(|| {
                self.lines.iter().find_map(|l| match &l.what {
                    What::State(s) => s.objects.get(&root).map(|o| o.owner),
                    What::Event(e) => e.sets.iter().find_map(|s| match s {
                        Set::Object { id, now } if *id == root => Some(now.owner),
                        _ => None,
                    }),
                    _ => None,
                })
            });
        owner
            .and_then(|s| self.state.players.get(&s))
            .map_or(0, |p| player::commander_tax(p, root))
    }

    /// Does `action` for `seat` and returns the lines it added, none if nothing changed. A refused
    /// action changes nothing.
    pub fn act(&mut self, seat: Seat, action: Action) -> Result<Vec<Line>, Refusal> {
        match self.act_if_saved(seat, action, |_| Ok::<(), std::convert::Infallible>(())) {
            Ok(result) => result,
            Err(never) => match never {},
        }
    }

    /// Does `action` for `seat`, calls `save` with the lines to add before mutating the table, and
    /// commits them only if `save` succeeds. A refused action or a failed `save` leaves the table
    /// unchanged.
    pub fn act_if_saved<E>(
        &mut self,
        seat: Seat,
        action: Action,
        save: impl FnOnce(&[Line]) -> Result<(), E>,
    ) -> Result<Result<Vec<Line>, Refusal>, E> {
        if !self.state.players.contains_key(&seat) {
            return Ok(Err(Refusal::NoSuchSeat));
        }
        let mut after = self.state.clone();
        let mut next = self.next;
        let mut rng = self.rng.clone();
        let seq = self.lines.len() as Seq;
        let mut facts = Facts::new();
        let nobody = || Known::Only(Default::default());
        let mut did = Did {
            always: true,
            ..Did::default()
        };
        let result: Result<(), Refusal> = (|| {
            // A name is not the game's, so it changes, and is put back, before the game begins.
            let of_a_name = match &action {
                Action::Rename(_) => true,
                Action::Undo(undo) => self
                    .lines
                    .get(undo.line as usize)
                    .is_some_and(|l| matches!(&l.what, What::Event(e) if e.name == "rename")),
                _ => false,
            };
            if first::waiting(&after) && !of_a_name && !matches!(action, Action::First(_)) {
                return Err(Refusal::ChooseFirst);
            }
            // While the hands are kept, a player can be taken out as well. Any line so far can be
            // asked to be put back: a name or a player is, and the others say why they stay, which
            // lets the Undo key go on past them.
            let of_the_hands = matches!(
                action,
                Action::Keep
                    | Action::Mulligan
                    | Action::First(_)
                    | Action::Undo(_)
                    | Action::Player(PlayerChange::Out { .. })
            );
            if first::keeping(&after) && !of_a_name && !of_the_hands {
                return Err(Refusal::KeepFirst);
            }
            match action {
                Action::Move(action) => {
                    did.name = "move";
                    let from_top = matches!(action.from, Source::Top { .. });
                    did.cards = action.apply(seat, &mut after, &mut next)?;
                    if from_top {
                        facts.insert(FROM_TOP.into(), fact(true, Known::All));
                    }
                    let lost = match action.from {
                        Source::Cards(_) => {
                            forget::picked(&self.state, &mut after, seat, &did.cards)
                        }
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
                    // With everyone out, whoever is put back may have kept already.
                    did.whole = first::begin(&mut after);
                    facts.insert(undo::UNDOES.into(), fact(action.line, Known::All));
                }
                Action::Card(action) => {
                    did.name = action.event_name();
                    did.amount = action.amount();
                    let changed = action.apply(seat, &mut after)?;
                    did.changed(changed);
                }
                Action::Combat(action) => {
                    did.name = action.event_name();
                    let changed = action.apply(seat, &mut after)?;
                    did.changed(changed);
                }
                Action::Make(action) => {
                    did.name = action.event_name();
                    let created = action.apply(seat, &mut after, &mut next)?;
                    did.changed(created);
                    // A prepared creature whose spell was copied is put back with the copy.
                    did.moved = Some(changed_object_ids(&self.state.until(&after)));
                }
                Action::Player(action) => {
                    did.name = action.event_name();
                    let lines = &self.lines;
                    let (target, passed) =
                        action.apply(seat, &mut after, |id| undo::root_of(lines, id))?;
                    did.changed(changed_object_ids(&self.state.until(&after)));
                    did.cards = same(action.commander().into_iter().collect());
                    did.to.push(Target::Player(target));
                    // The player taken out may have been the last one still choosing.
                    let out = matches!(action, PlayerChange::Out { .. });
                    did.whole = passed || out && first::begin(&mut after);
                }
                Action::Rename(name) => {
                    let name = name.trim();
                    if name.is_empty() {
                        return Err(Refusal::EmptyName);
                    }
                    did.name = "rename";
                    if let Some(player) = after.players.get_mut(&seat) {
                        player.name = name.into();
                    }
                    did.changed(Vec::new());
                    did.to.push(Target::Player(seat));
                }
                Action::NextTurn => {
                    let Some(next_seat) = turn::advance(&mut after) else {
                        did.always = false;
                        return Ok(());
                    };
                    did.name = "next_turn";
                    did.changed(changed_object_ids(&self.state.until(&after)));
                    did.cards = Vec::new();
                    did.to.push(Target::Player(next_seat));
                    did.amount = Some(after.moment.turn.into());
                    did.whole = true;
                }
                Action::Chance(action) => {
                    let roll = action.apply(&after, &mut rng)?;
                    did.name = roll.name;
                    did.to = roll.to;
                    did.amount = roll.amount;
                    did.moved = Some(Vec::new());
                    facts = roll.facts;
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
                    did.cards = reveal::stop(last, seat, &mut after, &mut next, &mut rng)?;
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
                    shuffle::apply(whose, &mut after, &mut rng)?;
                    did.to.push(Target::Player(whose));
                }
                Action::Mulligan => {
                    did.name = "mulligan";
                    let renewed = first::mulligan(seat, &mut after, &mut next, &mut rng)?;
                    did.moved = Some(renewed);
                    did.to.push(Target::Player(seat));
                }
                Action::First(first) => {
                    let winner = first::choose(first, &mut after, &mut rng)?;
                    did.name = "first_player";
                    did.to.push(Target::Player(first));
                    facts.insert("winner".into(), fact(winner, Known::All));
                }
                Action::Keep => {
                    did.name = "keep";
                    did.always = first::keep(seat, &mut after)?;
                    did.to.push(Target::Player(seat));
                    did.whole = first::begin(&mut after);
                }
                Action::Slide(action) => {
                    did.name = "slide";
                    did.changed(action.apply(seat, &mut after)?);
                }
                Action::Tidy(whose) => {
                    did.name = "tidy";
                    did.changed(arrange::tidy(whose, &mut after)?);
                    did.cards = Vec::new();
                    did.to.push(Target::Player(whose));
                }
                Action::Point(action) => {
                    action.apply(seat, &mut after)?;
                    did.name = "point";
                    did.cards = same(vec![action.card]);
                    did.to.push(action.at);
                }
            }
            Ok(())
        })();
        if let Err(refusal) = result {
            return Ok(Err(refusal));
        }
        cards::hold_back(&mut after);
        let sets = self.state.until(&after);
        if sets.is_empty() && !did.always {
            return Ok(Ok(Vec::new()));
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
                amount: did.amount,
                facts,
                sets,
            }),
        };
        let mut added = vec![line];
        if did.whole {
            let whole = Line {
                seq: seq + 1,
                what: What::State(Box::new(after.clone())),
            };
            added.push(whole);
        }
        save(&added)?;
        self.lines.extend(added.iter().cloned());
        (self.state, self.next, self.rng) = (after, next, rng);
        Ok(Ok(added))
    }

    /// Appends a final state snapshot and an `end` event line, saying `seat` ended it, if `save`
    /// succeeds.
    pub fn end_if_saved<E>(
        &mut self,
        seat: Seat,
        how: &str,
        save: impl FnOnce(&[Line]) -> Result<(), E>,
    ) -> Result<Vec<Line>, E> {
        let seq = self.lines.len() as Seq;
        let whole = Line {
            seq,
            what: What::State(Box::new(self.state.clone())),
        };
        let end = Line {
            seq: seq + 1,
            what: What::Event(Event {
                name: "end".into(),
                because: None,
                to: Vec::new(),
                amount: None,
                facts: [
                    ("by".to_string(), fact(seat, Known::All)),
                    ("how".to_string(), fact(how, Known::All)),
                ]
                .into(),
                sets: Vec::new(),
            }),
        };
        let added = vec![whole, end];
        save(&added)?;
        self.lines.extend(added.iter().cloned());
        Ok(added)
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

    /// The newest line that moved or changed this card and has not been put back; undo lines are
    /// passed over, as are picks this seat could not follow, and a new turn that changed the card
    /// ends the search.
    pub fn last_on(&self, seat: Seat, card: ObjectId) -> Result<Option<Seq>, Refusal> {
        visible(&self.state, seat, card)?;
        Ok(undo::last_on(&self.lines, seat, card))
    }
}

fn valid_seats(state: &State) -> Option<()> {
    let seats = state.players.len();
    ((2..=4).contains(&seats) && state.players.keys().copied().eq(0..seats as Seat)).then_some(())
}

fn changed_object_ids(sets: &[Set]) -> Vec<ObjectId> {
    sets.iter()
        .filter_map(|s| match s {
            Set::Object { id, .. } | Set::Gone(id) => Some(*id),
            _ => None,
        })
        .collect()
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
    let hidden: &[&str] = if board::face_down(o) {
        &[
            moves::PRINTED,
            "commander",
            cards::OTHER_FACE,
            cards::BACK_FACE,
        ]
    } else {
        &[cards::OTHER_FACE]
    };
    for name in hidden {
        if let Some(fact) = o.facts.get_mut(*name) {
            fact.known = union(&fact.known, &more);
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
