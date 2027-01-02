//! Booster draft and pick-2: boosters of 15 cards are dealt from the cube's loose cards and
//! passed left, right, left. Passed boosters queue per player and per round.

use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::Seat;
use crate::chance::Chance;

/// How many cards make a booster.
pub const BOOSTER_SIZE: usize = 15;
/// How many commons are in each booster.
pub const COMMONS: usize = 11;
/// How many uncommons are in each booster.
pub const UNCOMMONS: usize = 3;

/// One dealt copy of a card in this draft, opaque to every seat.
pub type CardId = u32;

/// The four rarities dealt into boosters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rarity {
    Common,
    Uncommon,
    Rare,
    Mythic,
}

/// One card of the cube that may be dealt into boosters, by its place in `cube.cards`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub card: usize,
    pub rarity: Rarity,
    pub copies: u32,
}

/// One dealt card: its unique id in this draft, and its place in `cube.cards`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: CardId,
    pub card: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub seats: u8,
    pub boosters: u8,
    /// 1 for booster draft, 2 for pick-2.
    pub picks: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Move {
    Pick(Vec<CardId>),
}

/// Why a move is not made. It says nothing of any card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Over,
    NotStarted,
    SeatEmpty,
    Done,
    NoBooster,
    WrongNumber(usize),
    NotInBooster,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Over => f.write_str("the draft is over"),
            Self::NotStarted => f.write_str("the draft has not started"),
            Self::SeatEmpty => f.write_str("waiting for every seat to be filled"),
            Self::Done => f.write_str("you have made your last pick"),
            Self::NoBooster => f.write_str("no booster is waiting for you"),
            Self::WrongNumber(1) => f.write_str("choose 1 card"),
            Self::WrongNumber(n) => write!(f, "choose {n} cards"),
            Self::NotInBooster => f.write_str("choose cards from the booster in front of you"),
        }
    }
}

/// What every seat may know of one seat's standing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SeatProgress {
    pub seat: Seat,
    pub taken: usize,
    pub waiting: usize,
    pub done: bool,
}

/// What one seat may see of the draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub settings: Settings,
    /// The seat's current round, from 0 (`settings.boosters` once it is done).
    pub round: u8,
    /// 1-indexed pick within `round`, or 0 when the seat is done.
    pub pick: u8,
    /// How many cards to take from the booster in front of this seat, or 0 when none waits.
    pub need: usize,
    /// Who the rest of a booster in `round` goes to.
    pub pass_to: Seat,
    /// How many boosters are waiting for this seat in its current round.
    pub queued: usize,
    /// The booster at the front of this seat's queue for its current round.
    pub booster: Vec<Card>,
    /// The cards this seat has taken so far.
    pub taken: Vec<Card>,
    pub progress: Vec<SeatProgress>,
    /// Every seat's taken cards, only once the draft is over for everyone.
    pub pools: Vec<Vec<Card>>,
    pub over: bool,
}

/// How many boosters `pool` can make: the least of commons / 11, uncommons / 3, and rares and
/// mythics together, rounded down.
pub fn max_boosters(pool: &[Entry]) -> usize {
    let (mut commons, mut uncommons, mut rares) = (0usize, 0usize, 0usize);
    for entry in pool {
        let n = entry.copies as usize;
        match entry.rarity {
            Rarity::Common => commons = commons.saturating_add(n),
            Rarity::Uncommon => uncommons = uncommons.saturating_add(n),
            Rarity::Rare | Rarity::Mythic => rares = rares.saturating_add(n),
        }
    }
    (commons / COMMONS).min(uncommons / UNCOMMONS).min(rares)
}

/// A booster or pick-2 draft as it stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    settings: Settings,
    /// Whether every seat has been filled once.
    started: bool,
    /// Whether every seat is filled now.
    full: bool,
    /// By seat, then by round: the boosters queued for that seat in that round. Each seat's own
    /// unopened booster for a round sits at the front, so passed boosters of that round queue
    /// behind it in arrival order and stay unseen until the seat enters that round.
    queues: Vec<Vec<VecDeque<Vec<Card>>>>,
    /// Each seat's current round, from 0 (`settings.boosters` once it is done).
    rounds: Vec<u8>,
    /// Picks completed by each seat in its current round.
    picks: Vec<u8>,
    /// Cards taken by each seat, in pick order.
    taken: Vec<Vec<Card>>,
}

impl Draft {
    /// Deals `settings.seats * settings.boosters` boosters from `pool` using `seed`, or says why
    /// these settings can't be dealt.
    pub fn new(settings: Settings, pool: &[Entry], seed: u64) -> Result<Self, String> {
        let seats = usize::from(settings.seats);
        if !(2..=4).contains(&seats) {
            return Err("a draft is for two to four players".into());
        }
        let each = usize::from(settings.boosters);
        if !(3..=5).contains(&each) {
            return Err("each player opens 3 to 5 boosters".into());
        }
        if !matches!(settings.picks, 1 | 2) {
            return Err("each pick takes one or two cards".into());
        }
        let need = seats * each;
        let can = max_boosters(pool);
        if need > can {
            return Err(format!("that's {need} boosters, and the cube makes {can}"));
        }

        let mut commons = Vec::new();
        let mut uncommons = Vec::new();
        let mut rares = Vec::new();
        let mut mythics = Vec::new();
        for entry in pool {
            let copies = entry.copies as usize;
            let into = match entry.rarity {
                Rarity::Common => &mut commons,
                Rarity::Uncommon => &mut uncommons,
                Rarity::Rare => &mut rares,
                Rarity::Mythic => &mut mythics,
            };
            into.extend(std::iter::repeat_n(entry.card, copies));
        }

        let mut chance = Chance::new(seed);
        chance.shuffle(&mut commons);
        chance.shuffle(&mut uncommons);
        chance.shuffle(&mut rares);
        chance.shuffle(&mut mythics);

        // Shuffled opaque ids so no card's id reveals its booster or rarity slot.
        let mut ids: Vec<CardId> = (0..(need * BOOSTER_SIZE) as CardId).collect();
        chance.shuffle(&mut ids);

        let mut queues = vec![vec![VecDeque::new(); each]; seats];
        for round in 0..each {
            for seat in queues.iter_mut() {
                let want_mythic = chance.below(8) == 0;
                let top = if want_mythic {
                    mythics.pop().or_else(|| rares.pop())
                } else {
                    rares.pop().or_else(|| mythics.pop())
                }
                .expect("rares and mythics cover every booster");

                let mut booster = Vec::with_capacity(BOOSTER_SIZE);
                let mut push = |card: usize| {
                    booster.push(Card {
                        id: ids.pop().expect("an id for every card"),
                        card,
                    });
                };
                push(top);
                for _ in 0..UNCOMMONS {
                    push(uncommons.pop().expect("uncommons cover every booster"));
                }
                for _ in 0..COMMONS {
                    push(commons.pop().expect("commons cover every booster"));
                }
                seat[round].push_back(booster);
            }
        }

        Ok(Self {
            settings,
            started: false,
            full: false,
            queues,
            rounds: vec![0; seats],
            picks: vec![0; seats],
            taken: vec![Vec::new(); seats],
        })
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Says that every seat is filled, which the first time starts the draft.
    pub fn fill(&mut self) {
        self.started = true;
        self.full = true;
    }

    /// Says that a seat has been given up. The draft waits until it is filled again.
    pub fn vacate(&mut self) {
        self.full = false;
    }

    pub fn is_over(&self) -> bool {
        self.rounds.iter().all(|&r| r >= self.settings.boosters)
    }

    /// Whether `seat` has made a pick.
    pub fn has_moved(&self, seat: Seat) -> bool {
        self.taken
            .get(usize::from(seat))
            .is_some_and(|cards| !cards.is_empty())
    }

    /// Who `seat` passes the rest of a booster to in `round`: left, right, left.
    pub fn pass_to(&self, seat: Seat, round: u8) -> Seat {
        let seats = self.settings.seats;
        if round.is_multiple_of(2) {
            (seat + 1) % seats
        } else {
            (seat + seats - 1) % seats
        }
    }

    /// How many boosters wait for `seat` in its current round (0 when waiting for seats or done).
    pub fn waiting_boosters(&self, seat: Seat) -> usize {
        if !self.started || !self.full {
            return 0;
        }
        let s = usize::from(seat);
        let Some(&round) = self.rounds.get(s) else {
            return 0;
        };
        if round >= self.settings.boosters {
            return 0;
        }
        self.queues[s][usize::from(round)].len()
    }

    /// Every seat that has a booster waiting to pick from.
    pub fn waiting(&self) -> Vec<Seat> {
        if !self.started || !self.full || self.is_over() {
            return Vec::new();
        }
        (0..self.settings.seats)
            .filter(|&seat| self.waiting_boosters(seat) > 0)
            .collect()
    }

    /// Makes `seat`'s move, or says why not and changes nothing.
    pub fn apply(&mut self, seat: Seat, made: &Move) -> Result<(), Refusal> {
        let Move::Pick(ids) = made;
        if self.is_over() {
            return Err(Refusal::Over);
        }
        if !self.started {
            return Err(Refusal::NotStarted);
        }
        if !self.full {
            return Err(Refusal::SeatEmpty);
        }
        let s = usize::from(seat);
        if s >= self.queues.len() {
            return Err(Refusal::NoBooster);
        }
        let round = self.rounds[s];
        if round >= self.settings.boosters {
            return Err(Refusal::Done);
        }
        let Some(front) = self.queues[s][usize::from(round)].front() else {
            return Err(Refusal::NoBooster);
        };
        let need = usize::from(self.settings.picks).min(front.len());
        if ids.len() != need {
            return Err(Refusal::WrongNumber(need));
        }
        let mut chosen = BTreeSet::new();
        if !ids
            .iter()
            .all(|id| chosen.insert(*id) && front.iter().any(|c| c.id == *id))
        {
            return Err(Refusal::NotInBooster);
        }

        let front = self.queues[s][usize::from(round)]
            .pop_front()
            .expect("checked above");
        let mut rest = Vec::with_capacity(front.len() - need);
        for card in front {
            if chosen.contains(&card.id) {
                self.taken[s].push(card);
            } else {
                rest.push(card);
            }
        }
        if rest.is_empty() {
            self.rounds[s] += 1;
            self.picks[s] = 0;
        } else {
            let next = usize::from(self.pass_to(seat, round));
            self.queues[next][usize::from(round)].push_back(rest);
            self.picks[s] += 1;
        }
        Ok(())
    }

    /// What `seat` may see of the draft.
    pub fn view(&self, seat: Seat) -> View {
        let s = usize::from(seat);
        let round = self.rounds[s];
        let done = round >= self.settings.boosters;
        let active = self.started && self.full && !done;
        let booster = if active {
            self.queues[s][usize::from(round)]
                .front()
                .cloned()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let need = usize::from(self.settings.picks).min(booster.len());
        let queued = self.waiting_boosters(seat);
        let pick = if done { 0 } else { self.picks[s] + 1 };
        let pass_to = if done {
            seat
        } else {
            self.pass_to(seat, round)
        };
        let progress = (0..self.settings.seats)
            .map(|i| SeatProgress {
                seat: i,
                taken: self.taken[usize::from(i)].len(),
                waiting: self.waiting_boosters(i),
                done: self.rounds[usize::from(i)] >= self.settings.boosters,
            })
            .collect();
        let over = self.is_over();
        let pools = if over { self.taken.clone() } else { Vec::new() };
        View {
            settings: self.settings,
            round,
            pick,
            need,
            pass_to,
            queued,
            booster,
            taken: self.taken[s].clone(),
            progress,
            pools,
            over,
        }
    }

    /// Whether a state read from somewhere is one these rules can go on from.
    pub fn is_sound(&self, cube_cards: usize) -> bool {
        let seats = usize::from(self.settings.seats);
        let each = usize::from(self.settings.boosters);
        if !(2..=4).contains(&seats)
            || !(3..=5).contains(&each)
            || !matches!(self.settings.picks, 1 | 2)
        {
            return false;
        }
        if self.queues.len() != seats
            || self.rounds.len() != seats
            || self.picks.len() != seats
            || self.taken.len() != seats
            || self.queues.iter().any(|q| q.len() != each)
            || self.rounds.iter().any(|&r| r > self.settings.boosters)
            || self.taken.iter().any(|t| t.len() > each * BOOSTER_SIZE)
        {
            return false;
        }
        let mut ids = BTreeSet::new();
        let mut total = 0usize;
        for card in self
            .queues
            .iter()
            .flat_map(|q| q.iter())
            .flat_map(|r| r.iter())
            .flat_map(|b| b.iter())
            .chain(self.taken.iter().flat_map(|t| t.iter()))
        {
            if card.card >= cube_cards || !ids.insert(card.id) {
                return false;
            }
            total += 1;
        }
        total == seats * each * BOOSTER_SIZE
    }
}
