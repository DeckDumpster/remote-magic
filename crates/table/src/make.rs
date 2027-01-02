//! Making new objects: tokens, copies and emblems, any number at once.

use std::collections::BTreeMap;

use record::{Facts, Known, Link, Looks, Object, ObjectId, Seat, State, Target, ZoneKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cards::{self, FRESH, MAKES, PICTURES, back_face, is_open_zone};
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
    /// An ability of a card, on the stack.
    Ability { of: ObjectId },
    /// A copy of a card on the stack, or of its `second` spell: of a prepared creature, which is
    /// then no longer prepared.
    Spell {
        of: ObjectId,
        #[serde(default)]
        second: bool,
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
            Make::Ability { .. } => "ability",
            Make::Spell { .. } => "copy_spell",
            Make::Emblem { .. } => "emblem",
        }
    }

    pub(crate) fn apply(
        &self,
        by: Seat,
        state: &mut State,
        next: &mut ObjectId,
    ) -> Result<Vec<ObjectId>, Refusal> {
        match *self {
            Make::Ability { of } => return onto_stack(by, state, next, of, "ability", false),
            Make::Spell { of, second } => return onto_stack(by, state, next, of, "copy", second),
            _ => {}
        }
        let mut kept = BTreeMap::new();
        let (seat, zone, kind, looks, card, count) = match self {
            Make::Ability { .. } | Make::Spell { .. } => return Ok(Vec::new()),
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

/// Puts an ability or a copy of a spell of the acting player on top of the stack.
fn onto_stack(
    by: Seat,
    state: &mut State,
    next: &mut ObjectId,
    of: ObjectId,
    kind: &str,
    second: bool,
) -> Result<Vec<ObjectId>, Refusal> {
    let source = visible(state, by, of)?;
    if source.zone == ZoneKind::Library || board::face_down(source) && kind == "copy" {
        return Err(Refusal::WrongZone);
    }
    let down = board::face_down(source);
    let mut looks = if second {
        cards::second_looks(source).ok_or(Refusal::NoSecondSpell)?
    } else {
        source.looks.clone()
    };
    if kind == "ability" {
        looks = Looks {
            name: looks.name,
            colors: looks.colors,
            ..Looks::default()
        };
    }
    let mut facts = if down { Facts::new() } else { drawn(source) };
    for fact in facts.values_mut() {
        fact.known = Known::All;
    }
    // A card in hand is not named by its id to those who can't see it.
    let links = match source.zone {
        ZoneKind::Hand => Vec::new(),
        _ => vec![Link {
            name: "source".into(),
            to: Target::Object(of),
        }],
    };
    let card = source.card.clone().filter(|_| !down);
    if second && let Some(o) = state.objects.get_mut(&of) {
        cards::unmark(o, PREPARED);
    }
    let mut pile = stack_of(state, ZoneKind::Stack, by);
    let id = *next;
    *next += 1;
    let object = Object {
        kind: kind.into(),
        owner: by,
        controller: by,
        zone: ZoneKind::Stack,
        place: 0,
        seen: Known::All,
        looks,
        card,
        card_known: Known::All,
        tapped: false,
        damage: 0,
        counters: BTreeMap::new(),
        links,
        facts,
    };
    state.objects.insert(id, object);
    pile.push(id);
    renumber(state, &pile);
    Ok(vec![id])
}

/// The marker of a creature whose second spell can be cast.
const PREPARED: &str = "Prepared";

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
