//! The cube as the host's browser reads it from deckdumpster (`docs/drafting.md`). Nothing else is
//! taken, so that nothing else is kept.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Number;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cube {
    pub id: u64,
    pub name: String,
    pub order: String,
    pub packs: Vec<Pack>,
    /// The cards in no pack.
    pub cards: Vec<Card>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub cards: Vec<Card>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub printing: String,
    pub finish: String,
    /// The copies held.
    pub count: u32,
    /// How many of them a draft may deal.
    pub deal: u32,
    pub name: String,
    pub set: String,
    pub number: String,
    pub rarity: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub cost: String,
    pub value: Number,
    pub colors: Vec<String>,
    pub picture: String,
    /// The other face's picture.
    // Said to be `null` where there is none, never left out.
    #[serde(deserialize_with = "Option::deserialize")]
    pub back: Option<String>,
}

impl Cube {
    /// Whether what has the form of a cube also holds together as one.
    pub fn check(&self) -> Result<(), &'static str> {
        let mut ids = HashSet::new();
        if !self.packs.iter().all(|pack| ids.insert(pack.id)) {
            return Err("two packs of the cube have one number");
        }
        let mut cards = self.packs.iter().flat_map(|p| &p.cards).chain(&self.cards);
        if cards.any(|card| card.deal > card.count) {
            return Err("the cube deals more copies of a card than it holds");
        }
        Ok(())
    }
}
