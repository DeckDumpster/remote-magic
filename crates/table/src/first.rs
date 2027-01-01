//! The start of a game: each seat rolls a d20, those tied for highest roll again, and the winner says
//! who goes first. Only then is any card dealt.

use record::{Event, Facts, Known, Line, Moment, Seat, Seq, State, Target, What};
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

fn opening(state: &State) -> Option<Opening> {
    let fact = state.facts.get(OPENING)?;
    serde_json::from_value(fact.value.clone()).ok()
}

/// Whether nothing but the choice can be done yet.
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
    state.moment.turn = 1;
    state.moment.active = Some(first);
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
