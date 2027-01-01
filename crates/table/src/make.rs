//! Making new objects: tokens, copies and emblems, any number at once.

use std::collections::BTreeMap;

use record::{Facts, Known, Looks, Object, ObjectId, Seat, State, ZoneKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cards::{FRESH, MAKES, PICTURES, back_face, is_open_zone};
use crate::moves::{renumber, stack_of};
use crate::{Refusal, board, fact, visible};

/// The player's fact listing the tokens their deck makes, as [`DeckToken`]s.
pub const TOKENS: &str = "tokens";

/// One token a deck makes, with what the page draws of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeckToken {
    pub id: String,
    pub looks: Looks,
    pub pictures: Value,
    #[serde(default)]
    pub makes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Make {
    Token {
        seat: Seat,
        looks: Looks,
        count: u32,
    },
    /// A token of the acting player's deck, by its id in their list.
    DeckToken {
        seat: Seat,
        token: String,
        count: u32,
    },
    Copy {
        seat: Seat,
        of: ObjectId,
        count: u32,
    },
    Emblem {
        seat: Seat,
        name: String,
        text: String,
        count: u32,
    },
}

impl Make {
    pub(crate) fn event_name(&self) -> &'static str {
        match self {
            Make::Token { .. } | Make::DeckToken { .. } => "token",
            Make::Copy { .. } => "copy",
            Make::Emblem { .. } => "emblem",
        }
    }

    pub(crate) fn apply(
        &self,
        by: Seat,
        state: &mut State,
        next: &mut ObjectId,
    ) -> Result<Vec<ObjectId>, Refusal> {
        let mut kept = BTreeMap::new();
        let (seat, zone, kind, looks, card, count) = match self {
            Make::Token { seat, looks, count } => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
                (
                    *seat,
                    ZoneKind::Battlefield,
                    "token",
                    looks.clone(),
                    None,
                    *count,
                )
            }
            Make::DeckToken { seat, token, count } => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
                let listed = state.players.get(&by).and_then(|p| p.facts.get(TOKENS));
                let found = listed
                    .and_then(|f| Vec::<DeckToken>::deserialize(&f.value).ok())
                    .and_then(|list| list.into_iter().find(|t| t.id == *token))
                    .ok_or(Refusal::NoSuchToken)?;
                kept.insert(PICTURES.into(), fact(found.pictures, Known::All));
                if !found.makes.is_empty() {
                    kept.insert(MAKES.into(), fact(found.makes, Known::All));
                }
                (
                    *seat,
                    ZoneKind::Battlefield,
                    "token",
                    found.looks,
                    None,
                    *count,
                )
            }
            Make::Copy { seat, of, count } => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
                let source = visible(state, by, *of)?;
                if !is_open_zone(source.zone) {
                    return Err(Refusal::WrongZone);
                }
                // Takes only the looks of the card (blank if face-down), never its counters,
                // markers, note or ties. A face-down copy never carries the hidden card identity.
                let looks = source.looks.clone();
                let card = (!board::face_down(source))
                    .then(|| source.card.clone())
                    .flatten();
                if !board::face_down(source) {
                    kept = drawn(source);
                }
                (*seat, ZoneKind::Battlefield, "copy", looks, card, *count)
            }
            Make::Emblem {
                seat,
                name,
                text,
                count,
            } => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
                let looks = Looks {
                    name: name.clone(),
                    abilities: if text.is_empty() {
                        Vec::new()
                    } else {
                        vec![text.clone()]
                    },
                    ..Looks::default()
                };
                (*seat, ZoneKind::Command, "emblem", looks, None, *count)
            }
        };

        if count == 0 {
            return Ok(Vec::new());
        }

        let mut pile = stack_of(state, zone, seat);
        let mut created = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let id = *next;
            *next += 1;
            let mut facts = kept.clone();
            if zone == ZoneKind::Battlefield {
                facts.insert(FRESH.into(), fact(true, Known::All));
            }
            let object = Object {
                kind: kind.into(),
                owner: seat,
                controller: seat,
                zone,
                place: 0,
                seen: Known::All,
                looks: looks.clone(),
                card: card.clone(),
                card_known: Known::All,
                tapped: false,
                damage: 0,
                counters: BTreeMap::new(),
                links: Vec::new(),
                facts,
            };
            state.objects.insert(id, object);
            pile.push(id);
            created.push(id);
        }
        renumber(state, &pile);
        if zone == ZoneKind::Battlefield {
            board::settle(state);
        }
        Ok(created)
    }
}

/// The pictures and mana a copy takes from its source: those of the face it shows.
fn drawn(source: &Object) -> Facts {
    let mut kept = Facts::new();
    for name in [PICTURES, MAKES] {
        if let Some(fact) = source.facts.get(name) {
            kept.insert(name.into(), fact.clone());
        }
    }
    if back_face(source)
        && let Some(pictures) = kept.get_mut(PICTURES)
    {
        let mut front = serde_json::Map::new();
        for (face, back) in [("art", "back_art"), ("image", "back")] {
            if let Some(address) = pictures.value.get(back) {
                front.insert(face.into(), address.clone());
            }
        }
        if !front.is_empty() {
            pictures.value = front.into();
        }
    }
    kept
}
