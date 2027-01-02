//! The pack draft: packs of a cube are laid out, and each seat ends with two of them.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::Seat;
use crate::chance::Chance;

/// A pack, by the number its cube gives it.
pub type Pack = u64;

/// How many packs each player ends with.
pub const EACH: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub seats: u8,
    /// How many packs are laid out; `None` is all the cube has.
    #[serde(default)]
    pub laid: Option<usize>,
    pub by: By,
    pub how: How,
    /// Which way turns go, where packs are taken in turns.
    pub order: Order,
}

/// Who says which packs are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Random,
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// In turns.
    Order,
    /// First come, first served.
    First,
    Dealt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// Turns round at the end of every round.
    Snake,
    /// Round and round.
    Turns,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Move {
    /// The host's choice of the packs to lay out.
    Lay(Vec<Pack>),
    Take(Pack),
}

/// Why a move is not made. It says nothing of any pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Over,
    Taken,
    NotStarted,
    SeatEmpty,
    NotChosen,
    NotLaid,
    NotYourTurn,
    HaveEnough,
    HostChooses,
    AlreadyLaid,
    WrongNumber(usize),
    NotOfTheCube,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Over => f.write_str("the draft is over"),
            Self::Taken => f.write_str("that pack has been taken"),
            Self::NotStarted => f.write_str("the draft has not started"),
            Self::SeatEmpty => f.write_str("waiting for every seat to be filled"),
            Self::NotChosen => f.write_str("the host has not chosen the packs"),
            Self::NotLaid => f.write_str("that pack is not laid out"),
            Self::NotYourTurn => f.write_str("it is not your turn"),
            Self::HaveEnough => write!(f, "you have your {EACH} packs"),
            Self::HostChooses => f.write_str("only the host chooses the packs"),
            Self::AlreadyLaid => f.write_str("the packs are already laid out"),
            Self::WrongNumber(n) => write!(f, "lay out {n} packs"),
            Self::NotOfTheCube => f.write_str("lay out packs of this cube, each once"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Taken {
    pub pack: Pack,
    pub seat: Seat,
}

/// A pack draft as it stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    settings: Settings,
    /// Every pack of the cube, in its order.
    cube: Vec<Pack>,
    /// Those on the board, in the cube's order; none until the host has chosen.
    laid: Vec<Pack>,
    /// Who goes first.
    first: Seat,
    /// Whether every seat has been filled once.
    started: bool,
    /// Whether every seat is filled now.
    full: bool,
    taken: Vec<Taken>,
    /// What the deal is drawn from. No seat is told it.
    seed: u64,
}

/// What a seat may see.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct View {
    pub settings: Settings,
    pub first: Seat,
    /// The packs on the board.
    pub laid: Vec<Pack>,
    /// Whose each pick is, where packs are taken in turns.
    pub turns: Vec<Seat>,
    pub taken: Vec<Taken>,
    pub over: bool,
}

/// Whose pick each pick is.
fn turns(order: Order, seats: u8, first: Seat) -> Vec<Seat> {
    let row: Vec<Seat> = (0..seats).map(|i| (first + i) % seats).collect();
    let mut all = Vec::new();
    for round in 0..EACH {
        if order == Order::Snake && round % 2 == 1 {
            all.extend(row.iter().rev());
        } else {
            all.extend(&row);
        }
    }
    all
}

impl Draft {
    /// A draft of the packs `cube`, or why these settings can't give everyone two.
    pub fn new(settings: Settings, cube: Vec<Pack>, seed: u64) -> Result<Self, String> {
        let seats = usize::from(settings.seats);
        if !(2..=4).contains(&seats) {
            return Err("a draft is for two to four players".into());
        }
        let need = seats * EACH;
        let takes = format!("{seats} players take {EACH} packs each");
        if cube.len() < need {
            let has = cube.len();
            return Err(format!(
                "{takes}, so the cube needs at least {need}; it has {has}"
            ));
        }
        let count = settings.laid.unwrap_or(cube.len());
        if count < need {
            return Err(format!("{takes}, so lay out at least {need}"));
        }
        if count > cube.len() {
            return Err(format!("the cube has only {} packs", cube.len()));
        }
        let mut chance = Chance::new(seed);
        let first = chance.below(seats) as Seat;
        // With every pack laid out there is nothing to choose.
        let laid = if count == cube.len() {
            cube.clone()
        } else if settings.by == By::Random {
            let mut at: Vec<usize> = (0..cube.len()).collect();
            chance.shuffle(&mut at);
            at.truncate(count);
            at.sort_unstable();
            at.into_iter().map(|i| cube[i]).collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            settings,
            cube,
            laid,
            first,
            started: false,
            full: false,
            taken: Vec::new(),
            seed: chance.below(usize::MAX) as u64,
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
        self.deal();
    }

    /// Says that a seat has been given up. The draft waits until it is filled again.
    pub fn vacate(&mut self) {
        self.full = false;
    }

    pub fn is_over(&self) -> bool {
        self.taken.len() == usize::from(self.settings.seats) * EACH
    }

    /// Whether `seat` has a pack.
    pub fn has_moved(&self, seat: Seat) -> bool {
        self.has(seat) > 0
    }

    fn has(&self, seat: Seat) -> usize {
        self.taken.iter().filter(|t| t.seat == seat).count()
    }

    fn deal(&mut self) {
        let dealt = self.settings.how == How::Dealt;
        if !dealt || !self.full || self.laid.is_empty() || !self.taken.is_empty() {
            return;
        }
        let mut packs = self.laid.clone();
        Chance::new(self.seed).shuffle(&mut packs);
        let seats = self.settings.seats;
        let to = (0..seats).cycle().take(usize::from(seats) * EACH);
        self.taken = to
            .zip(packs)
            .map(|(seat, pack)| Taken { pack, seat })
            .collect();
    }

    /// Who can move now: the host while there are packs to choose, and after that, while every
    /// seat is filled, whoever may take a pack. Nobody once it is over.
    pub fn waiting(&self) -> Vec<Seat> {
        if self.is_over() {
            return Vec::new();
        }
        if self.laid.is_empty() {
            return vec![0];
        }
        if !self.full {
            return Vec::new();
        }
        match self.settings.how {
            How::Order => {
                let turns = turns(self.settings.order, self.settings.seats, self.first);
                turns.get(self.taken.len()).copied().into_iter().collect()
            }
            How::First => (0..self.settings.seats)
                .filter(|&seat| self.has(seat) < EACH)
                .collect(),
            How::Dealt => Vec::new(),
        }
    }

    /// Makes `seat`'s move, or says why not and changes nothing.
    pub fn apply(&mut self, seat: Seat, made: &Move) -> Result<(), Refusal> {
        match made {
            Move::Lay(packs) => self.lay(seat, packs),
            Move::Take(pack) => self.take(seat, *pack),
        }
    }

    fn lay(&mut self, seat: Seat, packs: &[Pack]) -> Result<(), Refusal> {
        if seat != 0 {
            return Err(Refusal::HostChooses);
        }
        if !self.laid.is_empty() {
            return Err(Refusal::AlreadyLaid);
        }
        let count = self.settings.laid.unwrap_or(self.cube.len());
        if packs.len() != count {
            return Err(Refusal::WrongNumber(count));
        }
        let chosen: BTreeSet<Pack> = packs.iter().copied().collect();
        let laid = self.cube.iter().copied().filter(|p| chosen.contains(p));
        let laid: Vec<Pack> = laid.collect();
        if laid.len() != count {
            return Err(Refusal::NotOfTheCube);
        }
        self.laid = laid;
        self.deal();
        Ok(())
    }

    fn take(&mut self, seat: Seat, pack: Pack) -> Result<(), Refusal> {
        // Before all else, so that the second of two taking one pack is told so.
        if self.taken.iter().any(|t| t.pack == pack) {
            return Err(Refusal::Taken);
        }
        if self.is_over() {
            return Err(Refusal::Over);
        }
        if !self.started {
            return Err(Refusal::NotStarted);
        }
        if !self.full {
            return Err(Refusal::SeatEmpty);
        }
        if self.laid.is_empty() {
            return Err(Refusal::NotChosen);
        }
        if !self.laid.contains(&pack) {
            return Err(Refusal::NotLaid);
        }
        if !self.waiting().contains(&seat) {
            return Err(match self.settings.how {
                How::First if seat < self.settings.seats => Refusal::HaveEnough,
                _ => Refusal::NotYourTurn,
            });
        }
        self.taken.push(Taken { pack, seat });
        Ok(())
    }

    /// The packs `seat` may know of: those on the board, and until the host has chosen them, the
    /// host alone the cube's.
    pub fn known_to(&self, seat: Seat) -> &[Pack] {
        match (self.laid.is_empty(), seat) {
            (false, _) => &self.laid,
            (true, 0) => &self.cube,
            (true, _) => &[],
        }
    }

    /// What every seat is told. The packs it may know of are [`known_to`](Self::known_to).
    pub fn view(&self) -> View {
        let turns = match self.settings.how {
            How::Order => turns(self.settings.order, self.settings.seats, self.first),
            _ => Vec::new(),
        };
        View {
            settings: self.settings,
            first: self.first,
            laid: self.laid.clone(),
            turns,
            taken: self.taken.clone(),
            over: self.is_over(),
        }
    }

    /// Whether a state read from somewhere is one these rules can go on from.
    pub fn is_sound(&self) -> bool {
        let seats = self.settings.seats;
        let mut taken = BTreeSet::new();
        (2..=4).contains(&seats)
            && self.first < seats
            && self.laid.iter().all(|p| self.cube.contains(p))
            && self
                .taken
                .iter()
                .all(|t| t.seat < seats && self.laid.contains(&t.pack) && taken.insert(t.pack))
            && (0..seats).all(|seat| self.has(seat) <= EACH)
    }
}
