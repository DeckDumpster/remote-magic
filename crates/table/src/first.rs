//! The start of a game: each seat rolls a d20, those tied for highest roll again, and the winner says
//! who goes first. Only then is any card dealt, and turn 1 begins once every player still in has kept
//! an opening hand.

use std::collections::{BTreeMap, BTreeSet};

use record::{Event, Facts, Known, Line, Moment, ObjectId, Seat, Seq, State, Target, What};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::chance::Rng;
use crate::{Refusal, Table, cards, fact, shuffle};

/// The state's fact while who goes first is still to be chosen.
const OPENING: &str = "opening";

/// What that fact holds.
#[derive(Default, Serialize, Deserialize)]
struct Opening {
    /// Each time dice were rolled, what every seat rolling then got.
    rounds: Vec<Vec<(Seat, u32)>>,
    /// Who chooses, once one roll is highest.
    winner: Option<Seat>,
}

/// The state's fact while the opening hands are being kept, known to all.
const HANDS: &str = "first_hands";

/// What that fact holds.
#[derive(Serialize, Deserialize)]
struct Hands {
    /// Who was chosen to go first.
    first: Seat,
    kept: BTreeSet<Seat>,
    mulligans: BTreeMap<Seat, u32>,
}

fn hands(state: &State) -> Option<Hands> {
    let fact = state.facts.get(HANDS)?;
    serde_json::from_value(fact.value.clone()).ok()
}

fn write_hands(state: &mut State, hands: &Hands) {
    let value = json!(hands);
    state.facts.insert(HANDS.into(), fact(value, Known::All));
}

/// Whether the opening hands are still being kept.
pub(crate) fn keeping(state: &State) -> bool {
    state.facts.contains_key(HANDS)
}

fn is_in(state: &State, seat: Seat) -> bool {
    state.players.get(&seat).is_some_and(|p| !p.out)
}

/// Who turn 1 is to be for, while the hands are being kept: the seat chosen, or if that one is out,
/// the next still in.
pub(crate) fn starts(state: &State) -> Option<Seat> {
    let first = hands(state)?.first;
    let seats = state.players.len() as Seat;
    let mut order = (0..seats).map(|n| (first + n) % seats);
    order.find(|&seat| is_in(state, seat))
}

/// The hands being kept, for a seat that still has one to choose about.
fn choosing(seat: Seat, state: &State) -> Result<Hands, Refusal> {
    let hands = hands(state).ok_or(Refusal::GameBegun)?;
    if !is_in(state, seat) {
        return Err(Refusal::OutOfGame);
    }
    Ok(hands)
}

/// Keeps `seat`'s hand. False if it was kept already.
pub(crate) fn keep(seat: Seat, state: &mut State) -> Result<bool, Refusal> {
    let mut hands = choosing(seat, state)?;
    let new = hands.kept.insert(seat);
    write_hands(state, &hands);
    Ok(new)
}

/// Deals `seat` another opening hand, which it has yet to keep. Says the cards' new ids.
pub(crate) fn mulligan(
    seat: Seat,
    state: &mut State,
    next: &mut ObjectId,
    rng: &mut Rng,
) -> Result<Vec<ObjectId>, Refusal> {
    let mut hands = choosing(seat, state)?;
    hands.kept.remove(&seat);
    *hands.mulligans.entry(seat).or_default() += 1;
    write_hands(state, &hands);
    Ok(shuffle::mulligan(seat, state, next, rng))
}

/// Begins turn 1 if every player still in has kept. Says whether it did.
pub(crate) fn begin(state: &mut State) -> bool {
    let Some(first) = starts(state) else {
        return false;
    };
    let waits = hands(state).is_none_or(|hands| {
        let mut seats = state.players.keys();
        seats.any(|&seat| is_in(state, seat) && !hands.kept.contains(&seat))
    });
    if waits {
        return false;
    }
    state.facts.remove(HANDS);
    state.moment.turn = 1;
    state.moment.active = Some(first);
    true
}

fn opening(state: &State) -> Option<Opening> {
    let fact = state.facts.get(OPENING)?;
    serde_json::from_value(fact.value.clone()).ok()
}

/// Whether who goes first is still to be chosen.
pub(crate) fn waiting(state: &State) -> bool {
    state.facts.contains_key(OPENING)
}

/// Makes `first` go first and deals every seat its hand. Says who had the choice.
pub(crate) fn choose(first: Seat, state: &mut State, rng: &mut Rng) -> Result<Seat, Refusal> {
    let winner = opening(state)
        .and_then(|o| o.winner)
        .ok_or(Refusal::AlreadyChosen)?;
    if !state.players.contains_key(&first) {
        return Err(Refusal::NoSuchSeat);
    }
    state.facts.remove(OPENING);
    let hands = Hands {
        first,
        kept: BTreeSet::new(),
        mulligans: BTreeMap::new(),
    };
    write_hands(state, &hands);
    for seat in 0..state.players.len() as Seat {
        shuffle::deal(seat, state, rng);
    }
    Ok(winner)
}

impl Table {
    /// The opening of a game: the dice are rolled for who chooses, and `start` waits, undealt, for
    /// [`Action::First`](crate::Action::First). A header as for [`Table::with_header`].
    pub fn open(header: record::Header, mut start: State, seed: u64) -> Option<Table> {
        start.moment = Moment::default();
        let value = json!(Opening::default());
        start.facts.insert(OPENING.into(), fact(value, Known::All));
        let mut table = Table::with_header(header, start, seed)?;
        table.roll();
        Some(table)
    }

    /// Who is to choose who goes first, if that is still to be done.
    pub fn chooser(&self) -> Option<Seat> {
        opening(&self.state)?.winner
    }

    /// Rolls until one roll is highest, a line for each die.
    fn roll(&mut self) {
        let mut rolled = Opening::default();
        let mut tied: Vec<Seat> = self.state.players.keys().copied().collect();
        while rolled.winner.is_none() {
            let round: Vec<(Seat, u32)> = tied
                .iter()
                .map(|&seat| (seat, 1 + self.rng.under(20) as u32))
                .collect();
            let best = round.iter().map(|(_, n)| *n).max();
            tied = round
                .iter()
                .filter(|(_, n)| Some(*n) == best)
                .map(|(seat, _)| *seat)
                .collect();
            rolled.rounds.push(Vec::new());
            for (at, &(seat, result)) in round.iter().enumerate() {
                if let Some(now) = rolled.rounds.last_mut() {
                    now.push((seat, result));
                }
                if at + 1 == round.len() && tied.len() == 1 {
                    rolled.winner = tied.first().copied();
                }
                self.write_roll(seat, result, &rolled);
            }
        }
    }

    fn write_roll(&mut self, seat: Seat, result: u32, rolled: &Opening) {
        let mut after = self.state.clone();
        let value = json!(rolled);
        after.facts.insert(OPENING.into(), fact(value, Known::All));
        let sets = self.state.until(&after);
        let facts: Facts = [("by".to_string(), fact(seat, Known::All))].into();
        self.lines.push(Line {
            seq: self.lines.len() as Seq,
            what: What::Event(Event {
                name: "opening_roll".into(),
                because: None,
                to: vec![Target::Player(seat)],
                amount: Some(result.into()),
                facts,
                sets,
            }),
        });
        cards::hold_back(&mut after);
        self.state = after;
    }
}
