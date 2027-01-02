//! Player changes: life, counters, commander damage per commander, commander tax, and going out.

use std::collections::{BTreeMap, BTreeSet};

use record::{Known, ObjectId, Player, Seat, State, Target, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::moves::{renumber, stack_of};
use crate::{Refusal, board, cards, combat, fact, sees, turn, visible};

pub const COMMANDER_DAMAGE: &str = "commander_damage";
pub const COMMANDER_TAX: &str = "commander_tax";
/// The game's fact naming each commander: `{"<root id>": {"name": name, "owner": seat}}`.
pub const COMMANDERS: &str = "commanders";

/// Commander damage and tax are kept by a commander's first id, which alone does not say which
/// card that is. Names those that everyone knows as the game starts.
pub(crate) fn name_commanders(state: &mut State) {
    let named: serde_json::Map<String, serde_json::Value> = state
        .objects
        .iter()
        .filter(|(_, o)| o.facts.contains_key("commander") && o.card_known == Known::All)
        .map(|(id, o)| {
            let named = serde_json::json!({ "name": o.name(), "owner": o.owner });
            (id.to_string(), named)
        })
        .collect();
    if !named.is_empty() {
        let named = fact(serde_json::Value::Object(named), Known::All);
        state.facts.insert(COMMANDERS.into(), named);
    }
}

/// What a player is or has, kept as a counter of this name: of the first, one player at a time.
pub const MONARCH: &str = "Monarch";
pub const BLESSING: &str = "City's blessing";
/// How often the Ring has tempted a player, up to four times.
pub const RING: &str = "The Ring";
/// The marker of the creature that bears a player's Ring.
pub const BEARER: &str = "Ring-bearer";

/// Makes `seat` the monarch, or nobody.
fn crown(state: &mut State, seat: Option<Seat>) {
    for (s, player) in &mut state.players {
        if Some(*s) == seat {
            player.counters.insert(MONARCH.into(), 1);
        } else {
            player.counters.remove(MONARCH);
        }
    }
}

/// Whether the game's fact names a commander by this id.
pub fn is_named(state: &State, id: ObjectId) -> bool {
    let named = state.facts.get(COMMANDERS);
    named.is_some_and(|f| f.value.get(id.to_string()).is_some())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerChange {
    Life {
        seat: Seat,
        delta: i32,
    },
    Counter {
        seat: Seat,
        name: String,
        delta: i32,
    },
    CommanderDamage {
        seat: Seat,
        commander: ObjectId,
        delta: i32,
    },
    CommanderTax {
        commander: ObjectId,
        delta: i32,
    },
    /// The one monarch, or none.
    Monarch {
        seat: Option<Seat>,
    },
    /// The Ring tempts a player, and this creature of theirs, if they have one, bears it.
    Tempt {
        seat: Seat,
        bearer: Option<ObjectId>,
    },
    Out {
        seat: Seat,
    },
}

/// Reads a map of `<commander root id> -> amount` stored in a player fact.
pub(crate) fn read_commander_map(player: &Player, key: &str) -> BTreeMap<ObjectId, i32> {
    let Some(map) = player.facts.get(key).and_then(|f| f.value.as_object()) else {
        return BTreeMap::new();
    };
    map.iter()
        .filter_map(|(k, v)| Some((k.parse::<ObjectId>().ok()?, v.as_i64()? as i32)))
        .collect()
}

pub(crate) fn write_commander_map(player: &mut Player, key: &str, map: BTreeMap<ObjectId, i32>) {
    let map: serde_json::Map<String, serde_json::Value> = map
        .into_iter()
        .filter(|(_, v)| *v > 0)
        .map(|(k, v)| (k.to_string(), v.into()))
        .collect();
    if map.is_empty() {
        player.facts.remove(key);
    } else {
        player
            .facts
            .insert(key.into(), fact(serde_json::Value::Object(map), Known::All));
    }
}

pub fn commander_damage(player: &Player, root: ObjectId) -> i32 {
    read_commander_map(player, COMMANDER_DAMAGE)
        .get(&root)
        .copied()
        .unwrap_or(0)
}

pub fn commander_tax(player: &Player, root: ObjectId) -> i32 {
    read_commander_map(player, COMMANDER_TAX)
        .get(&root)
        .copied()
        .unwrap_or(0)
}

const ALL_ZONES: [ZoneKind; 7] = [
    ZoneKind::Library,
    ZoneKind::Hand,
    ZoneKind::Battlefield,
    ZoneKind::Graveyard,
    ZoneKind::Stack,
    ZoneKind::Exile,
    ZoneKind::Command,
];

impl PlayerChange {
    pub(crate) fn event_name(&self) -> &'static str {
        match self {
            PlayerChange::Life { .. } => "life",
            PlayerChange::Counter { .. } => "player_counter",
            PlayerChange::CommanderDamage { .. } => "commander_damage",
            PlayerChange::CommanderTax { .. } => "commander_tax",
            PlayerChange::Monarch { .. } => "monarch",
            PlayerChange::Tempt { .. } => "tempt",
            PlayerChange::Out { .. } => "out",
        }
    }

    /// The commander it is about, if any.
    pub(crate) fn commander(&self) -> Option<ObjectId> {
        match self {
            PlayerChange::CommanderDamage { commander, .. }
            | PlayerChange::CommanderTax { commander, .. } => Some(*commander),
            _ => None,
        }
    }

    /// Applies the player change. Returns `(target_seat, turn_passed)`.
    pub(crate) fn apply(
        &self,
        by: Seat,
        state: &mut State,
        root_of: impl Fn(ObjectId) -> ObjectId,
    ) -> Result<(Seat, bool), Refusal> {
        match self {
            PlayerChange::Life { seat, delta } => {
                let player = state.players.get_mut(seat).ok_or(Refusal::NoSuchSeat)?;
                player.life = player.life.saturating_add(*delta);
                Ok((*seat, false))
            }
            PlayerChange::Counter { seat, name, delta } => {
                let player = state.players.get_mut(seat).ok_or(Refusal::NoSuchSeat)?;
                let cur = player.counters.get(name).copied().unwrap_or(0);
                let next = cur.saturating_add(*delta).max(0);
                if next == 0 {
                    player.counters.remove(name);
                } else {
                    player.counters.insert(name.clone(), next);
                }
                Ok((*seat, false))
            }
            PlayerChange::CommanderDamage {
                seat,
                commander,
                delta,
            } => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
                // The id the game names a commander by is everyone's, wherever the card has gone.
                if !is_named(state, *commander) {
                    let card = visible(state, by, *commander)?;
                    if !card
                        .facts
                        .get("commander")
                        .is_some_and(|f| sees(&f.known, by))
                    {
                        return Err(Refusal::NotACommander);
                    }
                }
                let root = root_of(*commander);
                let player = state.players.get_mut(seat).unwrap();
                let mut map = read_commander_map(player, COMMANDER_DAMAGE);
                let old = map.get(&root).copied().unwrap_or(0);
                let next = old.saturating_add(*delta).max(0);
                let actual = next - old;
                if next == 0 {
                    map.remove(&root);
                } else {
                    map.insert(root, next);
                }
                write_commander_map(player, COMMANDER_DAMAGE, map);
                player.life = player.life.saturating_sub(actual);
                Ok((*seat, false))
            }
            PlayerChange::CommanderTax { commander, delta } => {
                let card = visible(state, by, *commander)?;
                if !card
                    .facts
                    .get("commander")
                    .is_some_and(|f| sees(&f.known, by))
                {
                    return Err(Refusal::NotACommander);
                }
                let owner = card.owner;
                let root = root_of(*commander);
                let player = state.players.get_mut(&owner).ok_or(Refusal::NoSuchSeat)?;
                let mut map = read_commander_map(player, COMMANDER_TAX);
                let old = map.get(&root).copied().unwrap_or(0);
                let next = old.saturating_add(*delta).max(0);
                if next == 0 {
                    map.remove(&root);
                } else {
                    map.insert(root, next);
                }
                write_commander_map(player, COMMANDER_TAX, map);
                Ok((owner, false))
            }
            PlayerChange::Monarch { seat } => {
                if seat.is_some_and(|s| state.players.get(&s).is_none_or(|p| p.out)) {
                    return Err(Refusal::NoSuchSeat);
                }
                let was = state.players.iter();
                let was = was.filter(|(_, p)| p.counters.contains_key(MONARCH));
                let was = was.map(|(s, _)| *s).next();
                crown(state, *seat);
                Ok((seat.or(was).unwrap_or(by), false))
            }
            PlayerChange::Tempt { seat, bearer } => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
                if let Some(id) = bearer {
                    let card = visible(state, by, *id)?;
                    if card.zone != ZoneKind::Battlefield || card.controller != *seat {
                        return Err(Refusal::WrongZone);
                    }
                    for o in state.objects.values_mut() {
                        if o.controller == *seat && cards::has_marker(o, BEARER) {
                            cards::unmark(o, BEARER);
                        }
                    }
                    if let Some(o) = state.objects.get_mut(id) {
                        let mut marks = cards::markers(o);
                        marks.insert(BEARER.into(), cards::LASTING.into());
                        cards::write_markers(o, marks);
                    }
                }
                let player = state.players.get_mut(seat).ok_or(Refusal::NoSuchSeat)?;
                let times = player.counters.entry(RING.into()).or_insert(0);
                *times = (*times + 1).min(4);
                Ok((*seat, false))
            }
            PlayerChange::Out { seat } => {
                let player = state.players.get_mut(seat).ok_or(Refusal::NoSuchSeat)?;
                if player.out {
                    return Ok((*seat, false));
                }
                player.out = true;

                let owned: BTreeSet<ObjectId> = state
                    .objects
                    .iter()
                    .filter(|(_, o)| o.owner == *seat)
                    .map(|(id, _)| *id)
                    .collect();
                for id in &owned {
                    state.objects.remove(id);
                }

                // Untie links to the out player and to any of their gone objects.
                for o in state.objects.values_mut() {
                    o.links.retain(|l| match l.to {
                        Target::Object(id) => !owned.contains(&id),
                        Target::Player(s) if s == *seat => {
                            l.name != "attacks" && l.name != "attached_to"
                        }
                        _ => true,
                    });
                }
                // Blocks on any attack that ended also end.
                combat::prune_blocks(state);

                // Cards they had taken go back to their owner's battlefield as the same objects.
                let mut taken: Vec<(u32, ObjectId)> = state
                    .objects
                    .iter()
                    .filter(|(_, o)| o.controller == *seat)
                    .map(|(id, o)| (o.place, *id))
                    .collect();
                taken.sort_unstable();
                for (_, id) in taken {
                    let (owner, zone) = {
                        let o = &state.objects[&id];
                        (o.owner, o.zone)
                    };
                    if zone == ZoneKind::Battlefield {
                        let mut pile = stack_of(state, ZoneKind::Battlefield, owner);
                        let o = state.objects.get_mut(&id).unwrap();
                        o.controller = owner;
                        o.facts.remove(board::POSITION);
                        pile.push(id);
                        renumber(state, &pile);
                    } else if let Some(o) = state.objects.get_mut(&id) {
                        o.controller = owner;
                    }
                }

                // Renumber every pile so no gaps remain anywhere.
                let seats: Vec<Seat> = state.players.keys().copied().collect();
                for zone in ALL_ZONES {
                    if zone == ZoneKind::Stack {
                        let pile = stack_of(state, zone, 0);
                        renumber(state, &pile);
                    } else {
                        for s in &seats {
                            let pile = stack_of(state, zone, *s);
                            renumber(state, &pile);
                        }
                    }
                }
                board::settle(state);

                let passed = if state.moment.active == Some(*seat) {
                    turn::advance(state).is_some()
                } else {
                    false
                };
                // The crown goes to whoever's turn it is.
                let was = &state.players[seat].counters;
                if was.contains_key(MONARCH) {
                    let active = state.moment.active.filter(|s| !state.players[s].out);
                    crown(state, active);
                }
                Ok((*seat, passed))
            }
        }
    }
}
