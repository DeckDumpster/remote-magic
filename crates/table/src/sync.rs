//! Helpers for a live server sharing a [`Table`] between seats: what moved in a line as one seat
//! may know it, and resolving card ids across a seat's own quick actions while detecting clashes
//! from other seats.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use record::{Object, ObjectId, Seat, Seq, Set, State, Target, What, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::forget::Lost;
use crate::moves::stack_of;
use crate::undo::{MOVED, Marks, UNDOES};
use crate::{CARDS, FROM_TOP, LOST, SHOWN, Table, read, sees};

/// Which kind of thing a `show` line showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowKind {
    Hand,
    Library,
    Cards,
}

/// Cards shown to one seat by a `show` event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardShow {
    pub by: Seat,
    pub kind: ShowKind,
    pub cards: Vec<ObjectId>,
}

/// Which end of a library a card left or reached, when a seat may know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryEdge {
    Top,
    Bottom,
}

/// Whose zone a moved card left or reached, and at most top or bottom for a library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZonePlace {
    pub zone: ZoneKind,
    pub seat: Seat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<LibraryEdge>,
}

/// One card that moved, appeared, or left in a line, with only what one seat may know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardMove {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_id: Option<ObjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_id: Option<ObjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ZonePlace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<ZonePlace>,
}

/// A line that pointed a card at something, both of which one seat can see.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pointed {
    pub from: ObjectId,
    pub to: Target,
}

/// What a card id named by a seat resolves to against lines added since `last_seq`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardResolution {
    /// Not visible to the seat now (left sight, never existed, or seat lost track).
    NotVisible,
    /// Visible to the seat now as this id, and another seat changed it after `last_seq`.
    Clashed(ObjectId),
    /// Visible to the seat now as this id (possibly remapped after the seat's own move), with no
    /// change by any other seat after `last_seq`.
    Ok(ObjectId),
}

impl Table {
    /// If line `seq` is an undo event, the line number it put back.
    pub fn undoes(&self, seq: Seq) -> Option<Seq> {
        let line = self.lines().get(usize::try_from(seq).ok()?)?;
        let What::Event(event) = &line.what else {
            return None;
        };
        event.facts.get(UNDOES)?.value.as_u64()
    }

    /// What a log shows of the lines beside their words, worked out once for any number of them.
    pub fn marks(&self) -> Marks<'_> {
        Marks::new(self.lines())
    }

    /// The seat that made line `seq`, if it is an event a seat made.
    pub fn by(&self, seq: Seq) -> Option<Seat> {
        let line = self.lines().get(usize::try_from(seq).ok()?)?;
        let What::Event(event) = &line.what else {
            return None;
        };
        event.by()
    }

    /// Resolves `id` for `seat`, given the last line `last_seq` the seat's page has heard.
    pub fn resolve_for_seat(&self, seat: Seat, last_seq: Seq, id: ObjectId) -> CardResolution {
        let start = (last_seq as usize).saturating_add(1);
        if start >= self.lines().len() {
            return if self
                .state()
                .objects
                .get(&id)
                .is_some_and(|o| sees(&o.seen, seat))
            {
                CardResolution::Ok(id)
            } else {
                CardResolution::NotVisible
            };
        }
        let mut state = State::at(self.lines(), start as Seq).unwrap_or_default();
        let mut cur = id;
        let mut alive_chain = true;
        let mut other_touched = false;

        for line in &self.lines()[start..] {
            match &line.what {
                What::State(whole) => state = (**whole).clone(),
                What::Event(event) => {
                    let mut after = state.clone();
                    event.sets.iter().for_each(|s| after.apply(s));
                    if alive_chain {
                        let lost: Lost = read(event, LOST).unwrap_or_default();
                        let seat_lost = |oid: ObjectId| {
                            lost.iter().any(|(s, ids)| *s == seat && ids.contains(&oid))
                        };
                        let next_id = event.sets.iter().find_map(|s| match s {
                            Set::Object { id: nid, now } if was_of(now) == Some(cur) => Some(*nid),
                            _ => None,
                        });
                        let moved: Vec<ObjectId> = read(event, MOVED).unwrap_or_default();
                        let bystander_shift =
                            event.name == "out" && only_place_shifted(&state, &after, cur, next_id);
                        let touched = !bystander_shift
                            && (next_id.is_some_and(|nid| moved.contains(&nid))
                                || moved.contains(&cur));
                        if touched && event.by() != Some(seat) {
                            other_touched = true;
                        }
                        if let Some(nid) = next_id {
                            let saw_before =
                                state.objects.get(&cur).is_some_and(|o| sees(&o.seen, seat));
                            let saw_after =
                                after.objects.get(&nid).is_some_and(|o| sees(&o.seen, seat));
                            let followed = !seat_lost(cur) && !seat_lost(nid);
                            if saw_before && saw_after && followed {
                                cur = nid;
                            } else {
                                alive_chain = false;
                            }
                        } else if seat_lost(cur)
                            || event
                                .sets
                                .iter()
                                .any(|s| matches!(s, Set::Gone(g) if *g == cur))
                        {
                            alive_chain = false;
                        }
                    }
                    state = after;
                }
                _ => {}
            }
        }

        if !alive_chain
            || !self
                .state()
                .objects
                .get(&cur)
                .is_some_and(|o| sees(&o.seen, seat))
        {
            return CardResolution::NotVisible;
        }
        if other_touched {
            return CardResolution::Clashed(cur);
        }
        CardResolution::Ok(cur)
    }

    /// Cards moved by `line` that are currently visible to `seat` (for whole-line undo clash checks).
    pub fn undo_clash_cards(&self, seat: Seat, line: Seq) -> Vec<ObjectId> {
        let Some(What::Event(event)) = usize::try_from(line)
            .ok()
            .and_then(|i| self.lines().get(i))
            .map(|l| &l.what)
        else {
            return Vec::new();
        };
        let moved: Vec<ObjectId> = read(event, MOVED).unwrap_or_default();
        if moved.is_empty() {
            return Vec::new();
        }
        let roots: BTreeSet<ObjectId> = moved.into_iter().map(|id| self.card_of(id)).collect();
        self.state()
            .objects
            .iter()
            .filter(|(id, o)| sees(&o.seen, seat) && roots.contains(&self.card_of(**id)))
            .map(|(id, _)| *id)
            .collect()
    }

    /// What line `seq` pointed at what. None for another kind of line, or if `seat` can't see
    /// either end.
    pub fn pointed_for(&self, seat: Seat, seq: Seq) -> Option<Pointed> {
        let line = self.lines().get(usize::try_from(seq).ok()?)?;
        let What::Event(event) = &line.what else {
            return None;
        };
        if event.name != "point" {
            return None;
        }
        let state = State::at(self.lines(), seq)?;
        let cards: Vec<(ObjectId, Option<ObjectId>)> = read(event, CARDS)?;
        let (from, to) = (cards.first()?.0, event.to.first()?.clone());
        let seen = |id: ObjectId| state.objects.get(&id).is_some_and(|o| sees(&o.seen, seat));
        let target = match to {
            Target::Player(_) => true,
            Target::Object(id) => seen(id),
        };
        (state.players.contains_key(&seat) && seen(from) && target).then_some(Pointed { from, to })
    }

    /// Cards that moved, appeared, or left in line `seq`, as `seat` may know them.
    pub fn moves_for(&self, seat: Seat, seq: Seq) -> Vec<CardMove> {
        let Some(line) = usize::try_from(seq).ok().and_then(|i| self.lines().get(i)) else {
            return Vec::new();
        };
        let What::Event(event) = &line.what else {
            return Vec::new();
        };
        let Some(before) = State::at(self.lines(), seq) else {
            return Vec::new();
        };
        let mut after = before.clone();
        event.sets.iter().for_each(|s| after.apply(s));
        if !after.players.contains_key(&seat) {
            return Vec::new();
        }
        let lost: Lost = read(event, LOST).unwrap_or_default();
        let seat_lost =
            |oid: ObjectId| lost.iter().any(|(s, ids)| *s == seat && ids.contains(&oid));

        match event.name.as_str() {
            "move" | "send" => {
                let cards: Vec<(ObjectId, Option<ObjectId>)> =
                    read(event, CARDS).unwrap_or_default();
                let from_top = event.facts.contains_key(FROM_TOP);
                let was_batch: BTreeSet<ObjectId> = cards.iter().map(|(w, _)| *w).collect();
                let now_batch: BTreeSet<ObjectId> = cards.iter().filter_map(|(_, n)| *n).collect();
                let mut out = Vec::new();
                for (was, now) in cards {
                    let b = before.objects.get(&was);
                    let a = now.and_then(|id| after.objects.get(&id));
                    let followed = !seat_lost(was) && !now.is_some_and(seat_lost);
                    let moved = match (b, a) {
                        (Some(b), Some(a)) => {
                            b.zone != a.zone
                                || b.controller != a.controller
                                || (matches!(b.zone, ZoneKind::Library | ZoneKind::Hand)
                                    && (b.place != a.place || !followed))
                        }
                        _ => true,
                    };
                    if !moved {
                        continue;
                    }
                    let saw_before = b.is_some_and(|o| sees(&o.seen, seat));
                    let saw_after = a.is_some_and(|o| sees(&o.seen, seat));
                    let allow_from_edge = followed && (saw_before || from_top);
                    out.push(CardMove {
                        from_id: (saw_before && followed).then_some(was),
                        to_id: now.filter(|_| saw_after),
                        from: b.map(|_| zone_place(&before, was, &was_batch, allow_from_edge)),
                        to: now
                            .filter(|id| after.objects.contains_key(id))
                            .map(|id| zone_place(&after, id, &now_batch, true)),
                    });
                }
                out
            }
            "stop" => {
                let cards: Vec<(ObjectId, Option<ObjectId>)> =
                    read(event, CARDS).unwrap_or_default();
                let was_batch: BTreeSet<ObjectId> = cards.iter().map(|(w, _)| *w).collect();
                let now_batch: BTreeSet<ObjectId> = cards.iter().filter_map(|(_, n)| *n).collect();
                let mut kept = Vec::new();
                let mut bottom = Vec::new();
                for (was, now) in cards {
                    let a = now.and_then(|id| after.objects.get(&id));
                    if a.is_some_and(|o| o.zone == ZoneKind::Library) {
                        bottom.push((was, now));
                    } else {
                        kept.push((was, now));
                    }
                }
                // Deterministic reveal order so the random bottom order is never leaked.
                bottom.sort_by_key(|(was, _)| {
                    Reverse(before.objects.get(was).map_or(0, |o| o.place))
                });
                let mut out = Vec::new();
                for (was, now) in kept.into_iter().chain(bottom) {
                    let b = before.objects.get(&was);
                    let a = now.and_then(|id| after.objects.get(&id));
                    let saw_before = b.is_some_and(|o| sees(&o.seen, seat));
                    let saw_after = a.is_some_and(|o| sees(&o.seen, seat));
                    out.push(CardMove {
                        from_id: saw_before.then_some(was),
                        to_id: now.filter(|_| saw_after),
                        from: b.map(|_| zone_place(&before, was, &was_batch, true)),
                        to: now
                            .filter(|id| after.objects.contains_key(id))
                            .map(|id| zone_place(&after, id, &now_batch, true)),
                    });
                }
                out
            }
            "control" => {
                let cards: Vec<(ObjectId, Option<ObjectId>)> =
                    read(event, CARDS).unwrap_or_default();
                let empty = BTreeSet::new();
                let mut out = Vec::new();
                for (was, now) in cards {
                    let (Some(b), Some((nid, a))) = (
                        before.objects.get(&was),
                        now.and_then(|id| Some((id, after.objects.get(&id)?))),
                    ) else {
                        continue;
                    };
                    if b.controller == a.controller {
                        continue;
                    }
                    let saw_before = sees(&b.seen, seat);
                    let saw_after = sees(&a.seen, seat);
                    out.push(CardMove {
                        from_id: saw_before.then_some(was),
                        to_id: saw_after.then_some(nid),
                        from: Some(zone_place(&before, was, &empty, false)),
                        to: Some(zone_place(&after, nid, &empty, false)),
                    });
                }
                out
            }
            "token" | "copy" | "emblem" => {
                let cards: Vec<(ObjectId, Option<ObjectId>)> =
                    read(event, CARDS).unwrap_or_default();
                let now_batch: BTreeSet<ObjectId> = cards.iter().filter_map(|(_, n)| *n).collect();
                let mut out = Vec::new();
                for (_, now) in cards {
                    let Some(nid) = now else { continue };
                    let Some(a) = after.objects.get(&nid) else {
                        continue;
                    };
                    let saw_after = sees(&a.seen, seat);
                    out.push(CardMove {
                        from_id: None,
                        to_id: saw_after.then_some(nid),
                        from: None,
                        to: Some(zone_place(&after, nid, &now_batch, true)),
                    });
                }
                out
            }
            "out" => {
                let removed: BTreeSet<ObjectId> = before
                    .objects
                    .keys()
                    .copied()
                    .filter(|id| !after.objects.contains_key(id))
                    .collect();
                let empty = BTreeSet::new();
                let mut out = Vec::new();
                for &id in &removed {
                    let b = &before.objects[&id];
                    let saw_before = sees(&b.seen, seat);
                    out.push(CardMove {
                        from_id: saw_before.then_some(id),
                        to_id: None,
                        from: Some(zone_place(&before, id, &removed, saw_before)),
                        to: None,
                    });
                }
                for (&id, a) in &after.objects {
                    if let Some(b) = before.objects.get(&id)
                        && b.controller != a.controller
                    {
                        let saw_before = sees(&b.seen, seat);
                        let saw_after = sees(&a.seen, seat);
                        out.push(CardMove {
                            from_id: saw_before.then_some(id),
                            to_id: saw_after.then_some(id),
                            from: Some(zone_place(&before, id, &empty, false)),
                            to: Some(zone_place(&after, id, &empty, false)),
                        });
                    }
                }
                out
            }
            "undo" => {
                let mut was_to_now: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
                let mut appeared: Vec<ObjectId> = Vec::new();
                for (&nid, a) in &after.objects {
                    if !before.objects.contains_key(&nid) {
                        if let Some(was) = was_of(a)
                            && before.objects.contains_key(&was)
                        {
                            was_to_now.insert(was, nid);
                        } else {
                            appeared.push(nid);
                        }
                    }
                }
                let mut pairs: Vec<(Option<ObjectId>, Option<ObjectId>)> = Vec::new();
                for (&was, &nid) in &was_to_now {
                    pairs.push((Some(was), Some(nid)));
                }
                for &id in before.objects.keys() {
                    if !after.objects.contains_key(&id) && !was_to_now.contains_key(&id) {
                        pairs.push((Some(id), None));
                    }
                }
                for nid in appeared {
                    pairs.push((None, Some(nid)));
                }
                let moved: Vec<ObjectId> = read(event, MOVED).unwrap_or_default();
                for id in moved {
                    if let (Some(b), Some(a)) = (before.objects.get(&id), after.objects.get(&id))
                        && (b.controller != a.controller
                            || (matches!(b.zone, ZoneKind::Library | ZoneKind::Hand)
                                && b.place != a.place))
                    {
                        pairs.push((Some(id), Some(id)));
                    }
                }
                let was_batch: BTreeSet<ObjectId> = pairs.iter().filter_map(|(w, _)| *w).collect();
                let now_batch: BTreeSet<ObjectId> = pairs.iter().filter_map(|(_, n)| *n).collect();
                let mut out = Vec::new();
                for (was, now) in pairs {
                    let b = was.and_then(|id| before.objects.get(&id));
                    let a = now.and_then(|id| after.objects.get(&id));
                    let followed = !was.is_some_and(seat_lost) && !now.is_some_and(seat_lost);
                    let saw_before = b.is_some_and(|o| sees(&o.seen, seat));
                    let saw_after = a.is_some_and(|o| sees(&o.seen, seat));
                    out.push(CardMove {
                        from_id: was.filter(|_| saw_before && followed),
                        to_id: now.filter(|_| saw_after),
                        from: was
                            .map(|id| zone_place(&before, id, &was_batch, saw_before && followed)),
                        to: now.map(|id| zone_place(&after, id, &now_batch, true)),
                    });
                }
                out
            }
            _ => Vec::new(),
        }
    }

    /// Cards shown to `seat` in line `seq`, if `seq` is a `show` event directed at `seat` (or
    /// everyone other than the shower). Never returned to the shower or any seat not named, and
    /// includes only cards `seat` sees after the line.
    pub fn shown_for(&self, seat: Seat, seq: Seq) -> Option<CardShow> {
        let line = self.lines().get(usize::try_from(seq).ok()?)?;
        let What::Event(event) = &line.what else {
            return None;
        };
        if event.name != "show" {
            return None;
        }
        let by = event.by()?;
        if seat == by {
            return None;
        }
        if let Some(to) = event.player()
            && to != seat
        {
            return None;
        }
        let mut after = State::at(self.lines(), seq)?;
        event.sets.iter().for_each(|s| after.apply(s));
        if !after.players.contains_key(&seat) {
            return None;
        }
        let kind = match read::<String>(event, SHOWN).as_deref() {
            Some("hand") => ShowKind::Hand,
            Some("library") => ShowKind::Library,
            _ => ShowKind::Cards,
        };
        let raw: Vec<(ObjectId, Option<ObjectId>)> = read(event, CARDS).unwrap_or_default();
        let cards = raw
            .into_iter()
            .filter_map(|(was, now)| now.or(Some(was)))
            .filter(|id| after.objects.get(id).is_some_and(|o| sees(&o.seen, seat)))
            .collect();
        Some(CardShow { by, kind, cards })
    }
}

fn was_of(o: &Object) -> Option<ObjectId> {
    o.links.iter().find_map(|l| match l.to {
        Target::Object(id) if l.name == "was" => Some(id),
        _ => None,
    })
}

fn only_place_shifted(
    before: &State,
    after: &State,
    cur: ObjectId,
    next_id: Option<ObjectId>,
) -> bool {
    if next_id.is_some() {
        return false;
    }
    let (Some(b), Some(a)) = (before.objects.get(&cur), after.objects.get(&cur)) else {
        return false;
    };
    let mut b_norm = b.clone();
    b_norm.place = a.place;
    b_norm == *a
}

fn zone_place(
    state: &State,
    id: ObjectId,
    batch: &BTreeSet<ObjectId>,
    allow_edge: bool,
) -> ZonePlace {
    let o = &state.objects[&id];
    let seat = if matches!(o.zone, ZoneKind::Battlefield | ZoneKind::Stack) {
        o.controller
    } else {
        o.owner
    };
    let edge = if o.zone == ZoneKind::Library && allow_edge {
        let pile = stack_of(state, ZoneKind::Library, o.owner);
        pile.iter().position(|other| *other == id).and_then(|at| {
            if pile[at + 1..].iter().all(|other| batch.contains(other)) {
                Some(LibraryEdge::Top)
            } else if pile[..at].iter().all(|other| batch.contains(other)) {
                Some(LibraryEdge::Bottom)
            } else {
                None
            }
        })
    } else {
        None
    };
    ZonePlace {
        zone: o.zone,
        seat,
        edge,
    }
}
