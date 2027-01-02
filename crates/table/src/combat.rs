//! Combat marks: attacking a player or planeswalker, blocking an attacker or no longer blocking,
//! leaving the attack, and ending combat.

use record::{Link, Object, ObjectId, Seat, State, Target, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::cards::{self, check_cards};
use crate::{Refusal, visible};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Combat {
    Attack {
        cards: Vec<ObjectId>,
        target: Target,
    },
    Block {
        cards: Vec<ObjectId>,
        attacker: ObjectId,
    },
    /// Takes these cards out of whatever they block.
    Unblock {
        cards: Vec<ObjectId>,
    },
    /// Takes these cards out of their attack, tapped or untapped as they are.
    Withdraw {
        cards: Vec<ObjectId>,
    },
    End,
}

const VIGILANCE: &str = "Vigilance";

/// Whether it attacks without tapping: by what is printed or what it was given. A face-down card
/// has nothing printed to show.
fn vigilant(o: &Object) -> bool {
    let markers = cards::markers(o);
    let mut all = o.looks.abilities.iter().chain(markers.keys());
    all.any(|name| name.eq_ignore_ascii_case(VIGILANCE))
}

pub(crate) fn is_attacking(o: &Object) -> bool {
    o.links.iter().any(|l| l.name == "attacks")
}

/// Removes `attacks` from `attacker` and any `blocks` links pointing at it.
pub(crate) fn end_attack(state: &mut State, attacker: ObjectId) {
    let was = state.objects.get_mut(&attacker).is_some_and(|o| {
        let had = is_attacking(o);
        o.links.retain(|l| l.name != "attacks");
        had
    });
    if was {
        for other in state.objects.values_mut() {
            other
                .links
                .retain(|l| !(l.name == "blocks" && l.to == Target::Object(attacker)));
        }
    }
}

/// Removes any `blocks` link pointing at an object that is no longer attacking.
pub(crate) fn prune_blocks(state: &mut State) {
    let attackers: Vec<ObjectId> = state
        .objects
        .iter()
        .filter(|(_, o)| is_attacking(o))
        .map(|(id, _)| *id)
        .collect();
    for o in state.objects.values_mut() {
        o.links.retain(|l| {
            if l.name != "blocks" {
                return true;
            }
            matches!(l.to, Target::Object(id) if attackers.contains(&id))
        });
    }
}

/// Clears every attack and block mark, tapping or untapping nothing.
pub(crate) fn clear_all(state: &mut State) -> Vec<ObjectId> {
    let mut changed = Vec::new();
    for (&id, o) in &mut state.objects {
        let before = o.links.len();
        o.links
            .retain(|l| l.name != "attacks" && l.name != "blocks");
        if o.links.len() != before {
            changed.push(id);
        }
    }
    changed
}

impl Combat {
    pub(crate) fn event_name(&self) -> &'static str {
        match self {
            Combat::Attack { .. } => "attack",
            Combat::Block { .. } => "block",
            Combat::Unblock { .. } => "unblock",
            Combat::Withdraw { .. } => "withdraw",
            Combat::End => "end_combat",
        }
    }

    pub(crate) fn apply(&self, by: Seat, state: &mut State) -> Result<Vec<ObjectId>, Refusal> {
        match self {
            Combat::Attack { cards, target } => {
                check_cards(state, by, cards, |z| z == ZoneKind::Battlefield)?;
                match target {
                    Target::Player(seat) => {
                        if !state.players.contains_key(seat) {
                            return Err(Refusal::NoSuchSeat);
                        }
                    }
                    Target::Object(id) => {
                        let o = visible(state, by, *id)?;
                        if o.zone != ZoneKind::Battlefield {
                            return Err(Refusal::WrongZone);
                        }
                    }
                }
                let mut changed = Vec::new();
                for &id in cards {
                    let o = state.objects.get_mut(&id).unwrap();
                    let before = o.clone();
                    o.tapped |= !vigilant(o);
                    o.links.retain(|l| l.name != "attacks");
                    o.links.push(Link {
                        name: "attacks".into(),
                        to: target.clone(),
                    });
                    if *o != before {
                        changed.push(id);
                    }
                }
                Ok(changed)
            }
            Combat::Block { cards, attacker } => {
                check_cards(state, by, cards, |z| z == ZoneKind::Battlefield)?;
                let target = visible(state, by, *attacker)?;
                if target.zone != ZoneKind::Battlefield {
                    return Err(Refusal::WrongZone);
                }
                if !is_attacking(target) {
                    return Err(Refusal::NotAttacking);
                }
                let mut changed = Vec::new();
                for &id in cards {
                    let o = state.objects.get_mut(&id).unwrap();
                    let before = o.clone();
                    o.links.retain(|l| l.name != "blocks");
                    o.links.push(Link {
                        name: "blocks".into(),
                        to: Target::Object(*attacker),
                    });
                    if *o != before {
                        changed.push(id);
                    }
                }
                Ok(changed)
            }
            Combat::Unblock { cards } => {
                check_cards(state, by, cards, |z| z == ZoneKind::Battlefield)?;
                let mut changed = Vec::new();
                for &id in cards {
                    let o = state.objects.get_mut(&id).unwrap();
                    let before = o.links.len();
                    o.links.retain(|l| l.name != "blocks");
                    if o.links.len() != before {
                        changed.push(id);
                    }
                }
                Ok(changed)
            }
            Combat::Withdraw { cards } => {
                check_cards(state, by, cards, |z| z == ZoneKind::Battlefield)?;
                let was = state.clone();
                for &id in cards {
                    end_attack(state, id);
                }
                let changed = state.objects.iter();
                let changed = changed.filter(|(id, o)| was.objects.get(id) != Some(o));
                Ok(changed.map(|(id, _)| *id).collect())
            }
            Combat::End => Ok(clear_all(state)),
        }
    }
}
