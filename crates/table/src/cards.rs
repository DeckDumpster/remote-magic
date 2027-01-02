//! Changing cards in place: tapping, counters, markers, notes, power and toughness,
//! double-faced cards, face-down/up, control and attachments.

use std::collections::{BTreeMap, BTreeSet};

use record::{Known, Link, Looks, Object, ObjectId, Seat, State, Target, ZoneKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::moves::{PRINTED, renumber, stack_of};
use crate::{Refusal, board, fact, player, sees, visible};

pub const FRESH: &str = "fresh";
pub const MARKERS: &str = "markers";
pub const NOTE: &str = "note";
/// The creature types players have given a card.
pub const CREATURE_TYPES: &str = "creature_types";
pub const BOOST: &str = "boost";
pub const BACK_FACE: &str = "back_face";
pub const OTHER_FACE: &str = "other_face";
pub const PRINTED_PT: &str = "printed_pt";
/// What the page draws of a card: its art and its full picture, then those of its back face:
/// `{"art": address, "image": address, "back_art": address, "back": address}`.
pub const PICTURES: &str = "pictures";
/// The mana a card can make, as colour letters.
pub const MAKES: &str = "makes";

pub const LASTING: &str = "lasting";
pub const UNTIL_END_OF_TURN: &str = "turn";
pub const DOES_NOT_UNTAP: &str = "Doesn't untap";

/// A change to one or several cards. Refused whole if any card cannot be changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CardChange {
    pub cards: Vec<ObjectId>,
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Tap(bool),
    Counter {
        name: String,
        delta: i32,
    },
    /// An ability or effect by any name, with how long it lasts. One name in any capitals is one
    /// marker, which keeps the wording first given.
    Mark {
        name: String,
        until_end_of_turn: bool,
    },
    Unmark {
        name: String,
    },
    /// A creature type, which stays until taken off. One name in any capitals is one type.
    AddType {
        name: String,
    },
    RemoveType {
        name: String,
    },
    Note(Option<String>),
    /// Set power and toughness until cleared; `None` brings back the printed ones.
    SetPt(Option<[String; 2]>),
    /// Until end of turn power and toughness change, sent as differences.
    Boost {
        power: i32,
        toughness: i32,
    },
    /// Until end of turn marked damage, sent as a difference.
    Damage(i32),
    TurnOver,
    FaceDown(bool),
    Control(Seat),
    /// Attach to a card or a player, or `None` to detach.
    Attach(Option<Target>),
    /// Detach, and on an arranged board put it at this spot, as a [`Place::Spot`] has it.
    ///
    /// [`Place::Spot`]: crate::Place::Spot
    TakeOff([f64; 2]),
}

/// Keeps a card's pictures and mana known to exactly those who may know which card it is.
pub(crate) fn hold_back(state: &mut State) {
    for o in state.objects.values_mut() {
        for name in [PICTURES, MAKES] {
            if let Some(fact) = o.facts.get_mut(name) {
                fact.known = o.card_known.clone();
            }
        }
    }
}

/// Zones all seats see.
pub(crate) fn is_open_zone(zone: ZoneKind) -> bool {
    matches!(
        zone,
        ZoneKind::Battlefield
            | ZoneKind::Graveyard
            | ZoneKind::Exile
            | ZoneKind::Command
            | ZoneKind::Stack
    )
}

/// Validates a list of unique, visible cards, and checks a zone predicate on every one.
pub(crate) fn check_cards(
    state: &State,
    by: Seat,
    ids: &[ObjectId],
    zone_ok: impl Fn(ZoneKind) -> bool,
) -> Result<(), Refusal> {
    let mut seen = BTreeSet::new();
    for id in ids {
        let o = visible(state, by, *id)?;
        if !seen.insert(*id) {
            return Err(Refusal::NamedTwice);
        }
        if !zone_ok(o.zone) {
            return Err(Refusal::WrongZone);
        }
    }
    Ok(())
}

/// Reads the marker map on an object: marker name -> `"lasting"` or `"turn"`.
pub fn markers(o: &Object) -> BTreeMap<String, String> {
    o.facts
        .get(MARKERS)
        .and_then(|f| serde_json::from_value(f.value.clone()).ok())
        .unwrap_or_default()
}

/// A card's markers by name in small letters, as one name in any capitals is one marker: the name as
/// given, and how long it lasts.
pub(crate) fn folded_markers(o: &Object) -> BTreeMap<String, (String, String)> {
    markers(o)
        .into_iter()
        .map(|(name, long)| (name.to_lowercase(), (name, long)))
        .collect()
}

/// Takes the marker of this name, in any capitals, off a map.
pub(crate) fn take_marker(map: &mut BTreeMap<String, String>, name: &str) {
    let name = name.to_lowercase();
    map.retain(|given, _| given.to_lowercase() != name);
}

pub(crate) fn write_markers(o: &mut Object, map: BTreeMap<String, String>) {
    if map.is_empty() {
        o.facts.remove(MARKERS);
    } else if let Ok(value) = serde_json::to_value(map) {
        o.facts.insert(MARKERS.into(), fact(value, Known::All));
    }
}

/// Reads the creature types on an object: the name in small letters -> the name as first given.
pub fn creature_types(o: &Object) -> BTreeMap<String, String> {
    o.facts
        .get(CREATURE_TYPES)
        .and_then(|f| serde_json::from_value(f.value.clone()).ok())
        .unwrap_or_default()
}

pub(crate) fn write_creature_types(o: &mut Object, map: BTreeMap<String, String>) {
    if map.is_empty() {
        o.facts.remove(CREATURE_TYPES);
    } else {
        o.facts
            .insert(CREATURE_TYPES.into(), fact(json!(map), Known::All));
    }
}

pub fn has_marker(o: &Object, name: &str) -> bool {
    markers(o).contains_key(name)
}

pub fn note(o: &Object) -> Option<&str> {
    o.facts.get(NOTE)?.value.as_str()
}

pub fn boost(o: &Object) -> [i32; 2] {
    o.facts
        .get(BOOST)
        .and_then(|f| serde_json::from_value(f.value.clone()).ok())
        .unwrap_or([0, 0])
}

pub(crate) fn write_boost(o: &mut Object, value: [i32; 2]) {
    if value == [0, 0] {
        o.facts.remove(BOOST);
    } else {
        o.facts.insert(BOOST.into(), fact(json!(value), Known::All));
    }
}

pub fn back_face(o: &Object) -> bool {
    o.facts.contains_key(BACK_FACE)
}

pub fn fresh(o: &Object) -> bool {
    o.facts.contains_key(FRESH)
}

/// The hand-set power and toughness on an object, if set.
pub fn set_pt(o: &Object) -> Option<[Option<String>; 2]> {
    o.facts
        .contains_key(PRINTED_PT)
        .then(|| [o.looks.power.clone(), o.looks.toughness.clone()])
}

/// Whether attaching `card` to `host` would attach it to itself or form a ring.
pub(crate) fn would_ring(state: &State, card: ObjectId, host: ObjectId) -> bool {
    let mut cur = host;
    let mut visited = BTreeSet::new();
    loop {
        if cur == card {
            return true;
        }
        if !visited.insert(cur) {
            return false;
        }
        let next = state.objects.get(&cur).and_then(|o| {
            o.links.iter().find_map(|l| match l.to {
                Target::Object(id) if l.name == "attached_to" => Some(id),
                _ => None,
            })
        });
        match next {
            Some(next) => cur = next,
            None => return false,
        }
    }
}

/// The true face-up looks of the currently selected face, undoing any hand-set P/T or face-down.
fn current_face_looks(o: &Object) -> Looks {
    if board::face_down(o) {
        return o
            .facts
            .get(PRINTED)
            .and_then(|f| serde_json::from_value(f.value.clone()).ok())
            .unwrap_or_default();
    }
    let mut looks = o.looks.clone();
    if let Some([p, t]) = o
        .facts
        .get(PRINTED_PT)
        .and_then(|f| serde_json::from_value::<[Option<String>; 2]>(f.value.clone()).ok())
    {
        looks.power = p;
        looks.toughness = t;
    }
    looks
}

fn other_face_looks(o: &Object) -> Option<Looks> {
    o.facts
        .get(OTHER_FACE)
        .and_then(|f| serde_json::from_value(f.value.clone()).ok())
}

/// Sets the orthogonal appearance state of a card on the battlefield, keeping `looks`,
/// `face_down`, `printed`, `back_face`, `other_face`, `printed_pt`, `commander` and `card_known`
/// completely consistent and leak-free.
pub(crate) fn set_appearance(
    o: &mut Object,
    // The seat that put it down, if it is to lie face down.
    want_face_down: Option<Value>,
    want_back_face: bool,
    want_set_pt: Option<[Option<String>; 2]>,
    down_known: Known,
) {
    let cur_back = back_face(o);
    let mut cur = current_face_looks(o);
    let mut other = other_face_looks(o);
    if want_back_face != cur_back
        && let Some(other_looks) = other.as_mut()
    {
        std::mem::swap(&mut cur, other_looks);
    }
    let meta_known = if want_face_down.is_some() {
        down_known.clone()
    } else {
        Known::All
    };
    if let Some(putter) = want_face_down {
        if let Ok(val) = serde_json::to_value(&cur) {
            o.facts
                .insert(PRINTED.into(), fact(val, down_known.clone()));
        }
        o.facts
            .insert(board::FACE_DOWN.into(), fact(putter, Known::All));
        o.card_known = down_known;
        o.looks = Looks::default();
    } else {
        o.facts.remove(board::FACE_DOWN);
        o.facts.remove(PRINTED);
        o.card_known = Known::All;
        o.looks = cur;
    }
    if let Some([p, t]) = want_set_pt {
        let base = [o.looks.power.clone(), o.looks.toughness.clone()];
        if let Ok(val) = serde_json::to_value(base) {
            o.facts.insert(PRINTED_PT.into(), fact(val, Known::All));
        }
        o.looks.power = p;
        o.looks.toughness = t;
    } else {
        o.facts.remove(PRINTED_PT);
    }
    if want_back_face {
        o.facts
            .insert(BACK_FACE.into(), fact(true, meta_known.clone()));
    } else {
        o.facts.remove(BACK_FACE);
    }
    if let Some(other_looks) = other
        && let Ok(val) = serde_json::to_value(other_looks)
    {
        o.facts
            .insert(OTHER_FACE.into(), fact(val, meta_known.clone()));
    }
    if let Some(commander) = o.facts.get_mut("commander") {
        commander.known = meta_known;
    }
}

/// Takes a marker off, in whatever capitals it was given.
pub(crate) fn unmark(o: &mut Object, name: &str) {
    let mut map = markers(o);
    take_marker(&mut map, name);
    write_markers(o, map);
}

/// The looks of a card's second spell, if it has one.
pub(crate) fn second_looks(o: &Object) -> Option<Looks> {
    let second = o.facts.get(PICTURES)?.value.get("second")?;
    Looks::deserialize(second.get("looks")?).ok()
}

/// Whether a card has its second spell on the side its first is on, so that it never turns over.
pub(crate) fn one_sided(o: &Object) -> bool {
    let second = o.facts.get(PICTURES).and_then(|f| f.value.get("second"));
    second.is_some_and(|s| s["kind"] != "modal")
}

/// Makes a face-up card its second spell.
pub(crate) fn turn_to_second(o: &mut Object) {
    let Some(second) = second_looks(o) else {
        return;
    };
    if back_face(o) {
        return;
    }
    if !o.facts.contains_key(OTHER_FACE)
        && let Ok(val) = serde_json::to_value(second)
    {
        o.facts.insert(OTHER_FACE.into(), fact(val, Known::All));
    }
    set_appearance(o, None, true, None, Known::All);
}

/// Turns a card face down, hiding which card it is from everyone but `by`.
pub(crate) fn turn_down(card: &mut Object, by: Seat) {
    let want_back = back_face(card);
    let want_pt = set_pt(card);
    let mine = Known::Only([by].into());
    set_appearance(card, Some(by.into()), want_back, want_pt, mine);
}

/// Restores a card's front-face printed looks and other-face looks when changing zones.
pub(crate) fn front_looks(old: &Object) -> (Looks, Option<Looks>) {
    let mut cur = current_face_looks(old);
    let mut other = other_face_looks(old);
    if back_face(old)
        && let Some(other_looks) = other.as_mut()
    {
        std::mem::swap(&mut cur, other_looks);
    }
    (cur, other)
}

impl CardChange {
    pub(crate) fn event_name(&self) -> &'static str {
        match &self.change {
            Change::Tap(true) => "tap",
            Change::Tap(false) => "untap",
            Change::Counter { .. } => "counter",
            Change::Mark { .. } => "mark",
            Change::Unmark { .. } => "unmark",
            Change::AddType { .. } => "add_type",
            Change::RemoveType { .. } => "remove_type",
            Change::Note(_) => "note",
            Change::SetPt(_) => "set_pt",
            Change::Boost { .. } => "boost",
            Change::Damage(_) => "damage",
            Change::TurnOver => "turn_over",
            Change::FaceDown(true) => "face_down",
            Change::FaceDown(false) => "face_up",
            Change::Control(_) => "control",
            Change::Attach(Some(_)) => "attach",
            Change::Attach(None) | Change::TakeOff(_) => "detach",
        }
    }

    /// The difference it sends, if it sends one.
    pub(crate) fn amount(&self) -> Option<i64> {
        match self.change {
            Change::Counter { delta, .. } | Change::Damage(delta) => Some(delta.into()),
            _ => None,
        }
    }

    pub(crate) fn apply(&self, by: Seat, state: &mut State) -> Result<Vec<ObjectId>, Refusal> {
        let open_only = matches!(
            self.change,
            Change::Counter { .. }
                | Change::Mark { .. }
                | Change::Unmark { .. }
                | Change::AddType { .. }
                | Change::RemoveType { .. }
                | Change::Note(_)
        );
        if open_only {
            check_cards(state, by, &self.cards, is_open_zone)?;
        } else {
            check_cards(state, by, &self.cards, |z| z == ZoneKind::Battlefield)?;
        }

        // Validate action-specific preconditions across all cards before changing anything.
        match &self.change {
            Change::TurnOver => {
                for id in &self.cards {
                    if board::face_down(&state.objects[id]) {
                        return Err(Refusal::FaceDown);
                    }
                }
            }
            Change::FaceDown(false) => {
                for id in &self.cards {
                    let o = &state.objects[id];
                    if board::face_down(o) && !sees(&o.card_known, by) {
                        return Err(Refusal::NotKnown);
                    }
                }
            }
            Change::Control(to) => {
                if !state.players.contains_key(to) {
                    return Err(Refusal::NoSuchSeat);
                }
            }
            Change::Attach(Some(Target::Player(seat))) => {
                if !state.players.contains_key(seat) {
                    return Err(Refusal::NoSuchSeat);
                }
            }
            Change::Attach(Some(Target::Object(host))) => {
                let target = visible(state, by, *host)?;
                if target.zone != ZoneKind::Battlefield {
                    return Err(Refusal::WrongZone);
                }
                for id in &self.cards {
                    if would_ring(state, *id, *host) {
                        return Err(Refusal::AttachLoop);
                    }
                }
            }
            Change::TakeOff(at) if !board::on_board(at) => return Err(Refusal::NoSuchSpot),
            _ => {}
        }

        let mut changed = Vec::new();
        for &id in &self.cards {
            let before = state.objects[&id].clone();
            match &self.change {
                Change::Tap(tapped) => {
                    let o = state.objects.get_mut(&id).unwrap();
                    o.tapped = *tapped;
                }
                Change::Counter { name, delta } => {
                    let o = state.objects.get_mut(&id).unwrap();
                    let cur = o.counters.get(name).copied().unwrap_or(0);
                    let next = cur.saturating_add(*delta).max(0);
                    if next == 0 {
                        o.counters.remove(name);
                    } else {
                        o.counters.insert(name.clone(), next);
                    }
                }
                Change::Mark {
                    name,
                    until_end_of_turn,
                } => {
                    let o = state.objects.get_mut(&id).unwrap();
                    let mut map = markers(o);
                    let dur = if *until_end_of_turn {
                        UNTIL_END_OF_TURN
                    } else {
                        LASTING
                    };
                    let low = name.to_lowercase();
                    let given = map.keys().find(|given| given.to_lowercase() == low);
                    let given = given.unwrap_or(name).clone();
                    take_marker(&mut map, name);
                    map.insert(given, dur.into());
                    write_markers(o, map);
                }
                Change::Unmark { name } => {
                    unmark(state.objects.get_mut(&id).unwrap(), name);
                }
                Change::AddType { name } => {
                    let o = state.objects.get_mut(&id).unwrap();
                    let mut map = creature_types(o);
                    map.entry(name.to_lowercase())
                        .or_insert_with(|| name.clone());
                    write_creature_types(o, map);
                }
                Change::RemoveType { name } => {
                    let o = state.objects.get_mut(&id).unwrap();
                    let mut map = creature_types(o);
                    map.remove(&name.to_lowercase());
                    write_creature_types(o, map);
                }
                Change::Note(text) => {
                    let o = state.objects.get_mut(&id).unwrap();
                    match text.as_deref() {
                        Some(text) if !text.is_empty() => {
                            o.facts.insert(NOTE.into(), fact(text, Known::All));
                        }
                        _ => {
                            o.facts.remove(NOTE);
                        }
                    }
                }
                Change::SetPt(pt) => {
                    let o = state.objects.get_mut(&id).unwrap();
                    let down = o.facts.get(board::FACE_DOWN).map(|f| f.value.clone());
                    let back = back_face(o);
                    let known = o.card_known.clone();
                    let want_pt = pt.as_ref().map(|[p, t]| [Some(p.clone()), Some(t.clone())]);
                    set_appearance(o, down, back, want_pt, known);
                }
                Change::Boost { power, toughness } => {
                    let o = state.objects.get_mut(&id).unwrap();
                    let cur = boost(o);
                    let next = [
                        cur[0].saturating_add(*power),
                        cur[1].saturating_add(*toughness),
                    ];
                    write_boost(o, next);
                }
                Change::Damage(delta) => {
                    let o = state.objects.get_mut(&id).unwrap();
                    o.damage = o.damage.saturating_add(*delta).max(0);
                }
                Change::TurnOver => {
                    let o = state.objects.get_mut(&id).unwrap();
                    let want_back = !back_face(o);
                    let want_pt = set_pt(o);
                    set_appearance(o, None, want_back, want_pt, Known::All);
                }
                Change::FaceDown(true) => {
                    let o = state.objects.get_mut(&id).unwrap();
                    if !board::face_down(o) {
                        turn_down(o, by);
                    }
                }
                Change::FaceDown(false) => {
                    let o = state.objects.get_mut(&id).unwrap();
                    if board::face_down(o) {
                        let want_back = back_face(o);
                        let want_pt = set_pt(o);
                        set_appearance(o, None, want_back, want_pt, Known::All);
                    }
                }
                Change::Control(to) => {
                    let cur = state.objects[&id].controller;
                    if cur != *to {
                        let mut left = stack_of(state, ZoneKind::Battlefield, cur);
                        left.retain(|other| *other != id);
                        renumber(state, &left);
                        let mut pile = stack_of(state, ZoneKind::Battlefield, *to);
                        let o = state.objects.get_mut(&id).unwrap();
                        // A Ring-bearer is one only for the player who chose it.
                        if has_marker(o, player::BEARER) {
                            unmark(o, player::BEARER);
                        }
                        o.controller = *to;
                        o.facts.remove(board::POSITION);
                        pile.push(id);
                        renumber(state, &pile);
                    }
                }
                Change::Attach(target) => {
                    let o = state.objects.get_mut(&id).unwrap();
                    o.links.retain(|l| l.name != "attached_to");
                    if let Some(to) = target {
                        o.links.push(Link {
                            name: "attached_to".into(),
                            to: to.clone(),
                        });
                        o.facts.remove(board::POSITION);
                    }
                }
                Change::TakeOff(at) => {
                    let seat = state.objects[&id].controller;
                    let arranged = board::arranged(state, seat);
                    let o = state.objects.get_mut(&id).unwrap();
                    let was = board::attached(o);
                    o.links.retain(|l| l.name != "attached_to");
                    if was && arranged {
                        board::put(state, id, *at);
                    }
                }
            }
            if state.objects[&id] != before {
                changed.push(id);
            }
        }
        if matches!(
            self.change,
            Change::Control(_) | Change::Attach(None) | Change::TakeOff(_)
        ) {
            board::settle(state);
        }
        Ok(changed)
    }
}
