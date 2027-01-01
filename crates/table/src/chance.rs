//! Seeded chance: rolling a die, flipping a coin, and picking a random card in a zone.

use record::{Facts, Known, Seat, State, Target, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::moves::stack_of;
use crate::{Refusal, fact};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Chance {
    Die { sides: u32 },
    Coin,
    RandomCard { seat: Seat, zone: ZoneKind },
}

/// SplitMix64 generator seeded on the table; never written to the record.
#[derive(Clone, Debug)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform integer in `0..n`. Panics if `n == 0`.
    pub(crate) fn under(&mut self, n: u64) -> u64 {
        debug_assert!(n > 0);
        let bound = u64::MAX - (u64::MAX % n);
        loop {
            let v = self.next_u64();
            if v < bound {
                return v % n;
            }
        }
    }
}

pub(crate) struct Roll {
    pub name: &'static str,
    pub to: Vec<Target>,
    pub amount: Option<i64>,
    pub facts: Facts,
}

fn zone_name(zone: ZoneKind) -> &'static str {
    match zone {
        ZoneKind::Library => "library",
        ZoneKind::Hand => "hand",
        ZoneKind::Battlefield => "battlefield",
        ZoneKind::Graveyard => "graveyard",
        ZoneKind::Stack => "stack",
        ZoneKind::Exile => "exile",
        ZoneKind::Command => "command",
        ZoneKind::Outside => "outside",
    }
}

impl Chance {
    pub(crate) fn apply(&self, state: &State, rng: &mut Rng) -> Result<Roll, Refusal> {
        match self {
            Chance::Die { sides } => {
                if *sides < 2 {
                    return Err(Refusal::TooFewSides);
                }
                let result = 1 + rng.under(*sides as u64) as u32;
                let mut facts = Facts::new();
                facts.insert("sides".into(), fact(*sides, Known::All));
                facts.insert("result".into(), fact(result, Known::All));
                Ok(Roll {
                    name: "die_roll",
                    to: Vec::new(),
                    amount: Some(result as i64),
                    facts,
                })
            }
            Chance::Coin => {
                let side = if rng.under(2) == 0 { "heads" } else { "tails" };
                let mut facts = Facts::new();
                facts.insert("result".into(), fact(side, Known::All));
                Ok(Roll {
                    name: "coin_flip",
                    to: Vec::new(),
                    amount: None,
                    facts,
                })
            }
            Chance::RandomCard { seat, zone } => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
                if *zone == ZoneKind::Outside {
                    return Err(Refusal::NoSuchZone);
                }
                let pile = stack_of(state, *zone, *seat);
                if pile.is_empty() {
                    return Err(Refusal::EmptyZone);
                }
                let id = pile[rng.under(pile.len() as u64) as usize];
                let seen = state.objects[&id].seen.clone();
                let mut facts = Facts::new();
                facts.insert("zone".into(), fact(zone_name(*zone), Known::All));
                // Only seats that can see this card learn which card was picked.
                facts.insert("card".into(), fact(id, seen));
                Ok(Roll {
                    name: "random_card",
                    to: vec![Target::Player(*seat)],
                    amount: None,
                    facts,
                })
            }
        }
    }
}
