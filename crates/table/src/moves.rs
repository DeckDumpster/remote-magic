//! Moves any cards from any zone to any place in another.

use std::collections::BTreeSet;

use record::{Known, Link, Object, ObjectId, Seat, State, Target, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::reveal::REVEALED;
use crate::{Refusal, board, cards, combat, fact, visible};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub from: Source,
    pub to: To,
}

/// Which cards. They are placed one after another in this order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Cards(Vec<ObjectId>),
    /// The top cards of a seat's library, from the top down, which no page can name.
    Top {
        seat: Seat,
        count: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct To {
    /// Whose battlefield, or who controls it on the stack. Every other zone is the owner's.
    pub seat: Seat,
    pub zone: ZoneKind,
    pub place: Place,
    /// Turns it tapped; false leaves it as it is. Nothing in a hand or library is tapped.
    #[serde(default)]
    pub tapped: bool,
    /// Turns it face down; false leaves it as it is. Nothing in a hand or library is face down.
    #[serde(default)]
    pub face_down: bool,
    /// Makes it its second spell, where it has one, on the stack or the battlefield.
    #[serde(default)]
    pub other: bool,
}

/// Where in the zone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Top,
    Bottom,
    /// From 0 at the bottom; past the top is the top.
    Nth(u32),
    /// On the battlefield only, as fractions of the board of `to.seat`, which sees it that way up.
    Spot {
        at: [f64; 2],
        /// Where that board's other cards are drawn now, kept if the board is not yet arranged.
        #[serde(default)]
        others: Vec<(ObjectId, [f64; 2])>,
    },
}

/// How far each further card lands from the spot, unless it joins the pile of the one before.
const STEP: f64 = 0.02;

impl Move {
    pub(crate) fn apply(
        &self,
        by: Seat,
        state: &mut State,
        next: &mut ObjectId,
    ) -> Result<Vec<(ObjectId, Option<ObjectId>)>, Refusal> {
        let to = &self.to;
        if !state.players.contains_key(&to.seat) {
            return Err(Refusal::NoSuchSeat);
        }
        if to.zone == ZoneKind::Outside {
            return Err(Refusal::NoSuchZone);
        }
        let ids = self.cards(by, state)?;
        if let Place::Spot { at, others } = &to.place {
            if to.zone != ZoneKind::Battlefield || !board::on_board(at) {
                return Err(Refusal::NoSuchSpot);
            }
            for (id, at) in others {
                visible(state, by, *id)?;
                if !board::on_board(at) {
                    return Err(Refusal::NoSuchSpot);
                }
            }
        }
        let arranged = board::arranged(state, to.seat);
        let named: Vec<_> = ids
            .iter()
            .map(|id| (*id, place(state, next, by, *id, to)))
            .collect();
        let moved: Vec<_> = named.iter().filter_map(|(_, now)| *now).collect();
        if let Place::Spot { at, others } = &to.place {
            if !arranged {
                board::hold(state, to.seat, others, &moved);
            }
            let (mut spot, mut last) = (*at, None);
            for id in moved {
                if state.objects.get(&id).is_some_and(board::attached) {
                    continue;
                }
                if last.is_some_and(|last| !board::pile(state, last, id)) {
                    spot = spot.map(|v| (v + STEP).min(1.0));
                }
                board::put(state, id, spot);
                last = Some(id);
            }
        }
        board::settle(state);
        Ok(named)
    }

    fn cards(&self, by: Seat, state: &State) -> Result<Vec<ObjectId>, Refusal> {
        match &self.from {
            Source::Cards(ids) => {
                let mut named = BTreeSet::new();
                for id in ids {
                    visible(state, by, *id)?;
                    if !named.insert(id) {
                        return Err(Refusal::NamedTwice);
                    }
                }
                Ok(ids.clone())
            }
            Source::Top { seat, count } => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
                let library = stack_of(state, ZoneKind::Library, *seat);
                let count = *count as usize;
                if count > library.len() {
                    return Err(Refusal::NotThatMany);
                }
                Ok(library.into_iter().rev().take(count).collect())
            }
        }
    }
}

/// The cards of one pile from the bottom up: a seat's zone, or the one stack all seats share.
pub(crate) fn stack_of(state: &State, zone: ZoneKind, seat: Seat) -> Vec<ObjectId> {
    let mut found: Vec<_> = state
        .objects
        .iter()
        .filter(|(_, o)| o.zone == zone && (zone == ZoneKind::Stack || o.controller == seat))
        .map(|(id, o)| (o.place, *id))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, id)| id).collect()
}

pub(crate) fn renumber(state: &mut State, pile: &[ObjectId]) {
    for (place, id) in pile.iter().enumerate() {
        if let Some(o) = state.objects.get_mut(id) {
            o.place = place as u32;
        }
    }
}

/// Moves one card, and says what object it then is; none for a token that is gone.
pub(crate) fn place(
    state: &mut State,
    next: &mut ObjectId,
    by: Seat,
    id: ObjectId,
    to: &To,
) -> Option<ObjectId> {
    let mut card = state.objects.remove(&id)?;
    let mut left = stack_of(state, card.zone, card.controller);
    left.retain(|other| *other != id);
    renumber(state, &left);
    let shared = matches!(to.zone, ZoneKind::Battlefield | ZoneKind::Stack);
    let seat = if shared { to.seat } else { card.owner };
    let mut new = id;
    if card.zone != to.zone {
        // Whatever was tied to it stays where it is, untied.
        for other in state.objects.values_mut() {
            other.links.retain(|l| l.to != Target::Object(id));
        }
        combat::prune_blocks(state);
        // An ability is nowhere but on the stack. A copy of a permanent spell becomes the permanent.
        let gone = match card.kind.as_str() {
            "ability" => true,
            "token" | "copy" if card.zone == ZoneKind::Stack => to.zone != ZoneKind::Battlefield,
            "token" | "copy" => card.zone == ZoneKind::Battlefield,
            _ => false,
        };
        if gone {
            return None;
        }
        new = *next;
        *next += 1;
        card = fresh(card, id, to.zone);
    } else {
        card.facts.remove(REVEALED);
        if card.controller != seat {
            card.facts.remove(board::POSITION);
        }
    }
    card.controller = seat;
    if !matches!(to.zone, ZoneKind::Hand | ZoneKind::Library) {
        card.tapped |= to.tapped;
        if to.face_down && !board::face_down(&card) {
            cards::turn_down(&mut card, by);
        }
    }
    if to.other && shared && !board::face_down(&card) {
        cards::turn_to_second(&mut card);
    }
    let mut pile = stack_of(state, to.zone, seat);
    let index = match to.place {
        Place::Top | Place::Spot { .. } => pile.len(),
        Place::Bottom => 0,
        Place::Nth(n) => pile.len().min(n as usize),
    };
    pile.insert(index, new);
    state.objects.insert(new, card);
    renumber(state, &pile);
    Some(new)
}

/// The new object a card is in the zone it has changed to: front face up, with only what stays with
/// a card.
pub(crate) fn fresh(old: Object, was: ObjectId, zone: ZoneKind) -> Object {
    let known = match zone {
        ZoneKind::Library => Known::Only(BTreeSet::new()),
        ZoneKind::Hand => Known::Only([old.owner].into()),
        _ => Known::All,
    };
    let (looks, other_face) = cards::front_looks(&old);
    let mut facts = std::collections::BTreeMap::new();
    if let Some(commander) = old.facts.get("commander") {
        facts.insert(
            "commander".to_string(),
            fact(commander.value.clone(), Known::All),
        );
    }
    if let Some(other) = other_face.filter(|_| !cards::one_sided(&old))
        && let Ok(val) = serde_json::to_value(other)
    {
        facts.insert(cards::OTHER_FACE.into(), fact(val, known.clone()));
    }
    for name in [cards::PICTURES, cards::MAKES] {
        if let Some(kept) = old.facts.get(name) {
            facts.insert(name.into(), fact(kept.value.clone(), known.clone()));
        }
    }
    if zone == ZoneKind::Battlefield {
        facts.insert(cards::FRESH.into(), fact(true, Known::All));
    }
    Object {
        kind: old.kind,
        owner: old.owner,
        controller: old.owner,
        zone,
        place: 0,
        seen: known.clone(),
        looks,
        card: old.card,
        card_known: known,
        tapped: false,
        damage: 0,
        counters: Default::default(),
        links: vec![Link {
            name: "was".into(),
            to: Target::Object(was),
        }],
        facts,
    }
}

pub(crate) const PRINTED: &str = "printed";
