//! Puts a line back, or its part in some of its cards, by making the opposite move. Lines are never
//! rewritten: an undo is a line of its own. `putBack` in `mockup/table.js` is the model, but where it
//! compares snapshots this reads the lines and follows each card through its `was` links.
//!
//! A line says in its `moved` fact which cards it moved, by the ids they had after it. Only those
//! can make an undo be refused. The others it changed, untied or given a place on a board, are put
//! back where they are still as it left them.

use std::collections::{BTreeMap, BTreeSet};

use record::{Known, Line, Link, Object, ObjectId, Seat, Seq, Set, State, Target, What, ZoneKind};

use crate::forget::{Lost, without};
use crate::moves::{PRINTED, renumber, stack_of};
use crate::reveal::REVEALED;
use crate::{LOST, Refusal, board, read, sees, union, visible};

/// Which line to put back, and which of its cards: all of them, or those named by the ids they have
/// now.
#[derive(Clone, Debug, PartialEq)]
pub struct Undo {
    pub line: Seq,
    pub only: Option<Vec<ObjectId>>,
}

pub(crate) const MOVED: &str = "moved";
pub(crate) const UNDOES: &str = "undoes";

/// A card under every id it has had: the first of them.
type Card = ObjectId;

/// What a line changed on a card.
#[derive(Clone, Copy, Debug, Default)]
struct Changed {
    /// Its zone, or whether it is there at all.
    zone: bool,
    controller: bool,
    order: bool,
    tapped: bool,
    face: bool,
    position: bool,
    /// Who sees it in a library, or whether it is turned over there.
    sight: bool,
}

/// A card and what else was in its pile.
struct Look {
    object: Object,
    below: BTreeSet<ObjectId>,
    pile: BTreeSet<ObjectId>,
}

fn look(state: &State, id: ObjectId) -> Option<Look> {
    let object = state.objects.get(&id)?.clone();
    let pile = stack_of(state, object.zone, object.controller);
    let below = pile.iter().take_while(|other| **other != id).copied();
    Some(Look {
        object,
        below: below.collect(),
        pile: pile.into_iter().collect(),
    })
}

impl Changed {
    fn between(before: Option<&Look>, after: Option<&Look>) -> Changed {
        let (Some(before), Some(after)) = (before, after) else {
            let zone = before.is_some() || after.is_some();
            return Changed {
                zone,
                ..Changed::default()
            };
        };
        let (b, a) = (&before.object, &after.object);
        // Against the cards in the pile both times, as places shift when others come and go.
        let both = |id: &&ObjectId| before.pile.contains(id) && after.pile.contains(id);
        Changed {
            zone: b.zone != a.zone,
            controller: b.controller != a.controller,
            order: !before
                .below
                .iter()
                .filter(both)
                .eq(after.below.iter().filter(both)),
            tapped: b.tapped != a.tapped,
            face: board::face_down(b) != board::face_down(a),
            position: board::position(b) != board::position(a),
            sight: b.zone == ZoneKind::Library
                && a.zone == ZoneKind::Library
                && (b.seen != a.seen || b.facts.get(REVEALED) != a.facts.get(REVEALED)),
        }
    }

    /// Whether it is somewhere else.
    fn location(self) -> bool {
        self.zone || self.controller
    }

    fn any(self) -> bool {
        self.location() || self.order || self.tapped || self.face || self.position || self.sight
    }
}

/// The ids a move's line says it moved: of the cards it named, each that it changed. A move that
/// changed none of them, but only laid out a board, moved the cards it laid out.
pub(crate) fn moved(
    before: &State,
    after: &State,
    named: &[(ObjectId, Option<ObjectId>)],
) -> Vec<ObjectId> {
    let changed = |was: &ObjectId, now: &ObjectId| {
        Changed::between(look(before, *was).as_ref(), look(after, *now).as_ref())
    };
    let found: Vec<_> = named
        .iter()
        .map(|(was, now)| (was, now.as_ref().unwrap_or(was)))
        .filter(|(was, now)| changed(was, now).any())
        .map(|(_, now)| *now)
        .collect();
    if !found.is_empty() {
        return found;
    }
    let all = after.objects.keys();
    all.filter(|id| changed(id, id).position).copied().collect()
}

#[derive(Default)]
struct Done {
    undoes: Option<Seq>,
    /// Whose library it shuffled, if it is a shuffle: the player the line happened to.
    shuffled: Option<Seat>,
    shuffle: bool,
    moved: BTreeMap<Card, Changed>,
    /// Those of `moved` that have since been put back.
    undone: BTreeSet<Card>,
    /// The cards each seat could no longer tell apart after it.
    lost: BTreeMap<Seat, BTreeSet<Card>>,
}

/// What the lines say happened to each card.
struct History {
    cards: BTreeMap<ObjectId, Card>,
    /// The id each card has now, or had last.
    now: BTreeMap<Card, ObjectId>,
    /// By line number.
    done: Vec<Done>,
}

impl History {
    fn new(lines: &[Line]) -> History {
        let mut history = History {
            cards: BTreeMap::new(),
            now: BTreeMap::new(),
            done: Vec::new(),
        };
        let mut state = State::default();
        for line in lines {
            let mut done = Done::default();
            match &line.what {
                What::State(whole) => {
                    state = (**whole).clone();
                    state.objects.keys().for_each(|id| history.meet(*id, None));
                }
                What::Event(event) => {
                    let mut was = BTreeMap::new();
                    for set in &event.sets {
                        if let Set::Object { id, now } = set {
                            let old = was_of(now);
                            history.meet(*id, old);
                            was.extend(old.map(|old| (*id, old)));
                        }
                    }
                    let fact = event.facts.get(MOVED);
                    let ids: Vec<ObjectId> = fact
                        .and_then(|f| serde_json::from_value(f.value.clone()).ok())
                        .unwrap_or_default();
                    let before: Vec<_> = ids
                        .iter()
                        .map(|id| {
                            let old = look(&state, *id);
                            let old = old.or_else(|| look(&state, *was.get(id)?));
                            (*id, old)
                        })
                        .collect();
                    event.sets.iter().for_each(|s| state.apply(s));
                    for (id, before) in before {
                        let after = look(&state, id);
                        let changed = Changed::between(before.as_ref(), after.as_ref());
                        done.moved.insert(history.card(id), changed);
                    }
                    let lost: Lost = read(event, LOST).unwrap_or_default();
                    for (seat, ids) in lost {
                        let cards = ids.into_iter().map(|id| history.card(id)).collect();
                        done.lost.insert(seat, cards);
                    }
                    done.undoes = event.facts.get(UNDOES).and_then(|f| f.value.as_u64());
                    done.shuffle = event.name == "shuffle";
                    done.shuffled = event.player().filter(|_| done.shuffle);
                }
                _ => {}
            }
            history.done.push(done);
        }
        // Latest first, so an undo that was itself undone is known to be before it counts.
        for seq in (0..history.done.len()).rev() {
            let done = &history.done[seq];
            let Some(target) = done.undoes else {
                continue;
            };
            let stands = done.moved.keys().filter(|c| !done.undone.contains(c));
            let stands: Vec<_> = stands.copied().collect();
            if let Some(target) = history.done.get_mut(target as usize) {
                target.undone.extend(stands);
            }
        }
        history
    }

    fn meet(&mut self, id: ObjectId, was: Option<ObjectId>) {
        if !self.cards.contains_key(&id) {
            let card = was.map_or(id, |was| self.card(was));
            self.cards.insert(id, card);
            self.now.insert(card, id);
        }
    }

    fn card(&self, id: ObjectId) -> Card {
        self.cards.get(&id).copied().unwrap_or(id)
    }

    fn by_card<'a>(&self, state: &'a State) -> BTreeMap<Card, (ObjectId, &'a Object)> {
        let all = state.objects.iter();
        all.map(|(id, o)| (self.card(*id), (*id, o))).collect()
    }

    /// Whether a line from `from` on left this seat unable to say which card this is.
    fn lost(&self, from: Seq, seat: Seat, card: Card) -> bool {
        let mut later = self.done.iter().skip(from as usize);
        later.any(|d| d.lost.get(&seat).is_some_and(|c| c.contains(&card)))
    }

    /// What lines after `line` have done to a card and not taken back. A line and its undo, both
    /// after `line`, cancel out; the undo of an earlier line is a change like any other.
    fn since(&self, line: Seq, card: Card) -> Changed {
        let mut all = Changed::default();
        for done in &self.done[line as usize + 1..] {
            let cancelled = done.undone.contains(&card) || done.undoes.is_some_and(|n| n >= line);
            if let Some(c) = done.moved.get(&card).filter(|_| !cancelled) {
                all.zone |= c.zone;
                all.controller |= c.controller;
                all.order |= c.order;
                all.tapped |= c.tapped;
                all.face |= c.face;
                all.position |= c.position;
            }
        }
        all
    }
}

fn was_of(o: &Object) -> Option<ObjectId> {
    o.links.iter().find_map(|l| match l.to {
        Target::Object(id) if l.name == "was" => Some(id),
        _ => None,
    })
}

pub(crate) fn last_on(lines: &[Line], seat: Seat, id: ObjectId) -> Option<Seq> {
    let history = History::new(lines);
    let card = history.card(id);
    let found = history.done.iter().rposition(|d| {
        let followed = !d.lost.get(&seat).is_some_and(|c| c.contains(&card));
        let moved = d.moved.get(&card).is_some_and(|c| c.any());
        d.undoes.is_none() && moved && !d.undone.contains(&card) && followed
    });
    found.map(|seq| seq as Seq)
}

/// An undo that may be made.
struct Plan<'a> {
    history: History,
    line: Seq,
    sets: &'a [Set],
    /// Just before the line, and just after it.
    before: State,
    after: State,
    cards: BTreeSet<Card>,
}

impl Undo {
    pub(crate) fn check(&self, lines: &[Line], state: &State, seat: Seat) -> Result<(), Refusal> {
        self.plan(lines, state, seat).map(drop)
    }

    /// Why not, or what to do. Whether the seat may ask is settled before anything that happened
    /// since is looked at, so that a refusal hints at no card the seat does not know.
    fn plan<'a>(&self, lines: &'a [Line], state: &State, seat: Seat) -> Result<Plan<'a>, Refusal> {
        if !state.players.contains_key(&seat) {
            return Err(Refusal::NoSuchSeat);
        }
        let line = usize::try_from(self.line).ok().and_then(|i| lines.get(i));
        let Some(What::Event(event)) = line.map(|l| &l.what) else {
            return Err(Refusal::NoSuchLine);
        };
        let history = History::new(lines);
        let done = &history.done[self.line as usize];
        if done.shuffle {
            return Err(Refusal::ShuffleStays);
        }
        if !event.facts.contains_key(MOVED) {
            return Err(Refusal::NothingMoved);
        }
        let before = State::at(lines, self.line).ok_or(Refusal::NoSuchLine)?;
        let mut after = before.clone();
        event.sets.iter().for_each(|s| after.apply(s));
        let (was, is) = (history.by_card(&before), history.by_card(&after));
        // A seat that has lost track of a card can't go by having seen it, or the answer would
        // tell it which card was picked.
        let may = |card: &Card| {
            let had = [
                (was.get(card), history.lost(self.line, seat, *card)),
                (is.get(card), history.lost(self.line + 1, seat, *card)),
            ];
            done.moved.contains_key(card)
                && had.into_iter().any(|(had, lost)| {
                    had.is_some_and(|(_, o)| o.owner == seat || !lost && sees(&o.seen, seat))
                })
        };
        let mut cards: BTreeSet<Card> = match &self.only {
            Some(ids) => {
                let mut cards = BTreeSet::new();
                for id in ids {
                    visible(state, seat, *id)?;
                    cards.insert(history.card(*id));
                }
                cards
            }
            None => {
                let all = done.moved.keys();
                all.filter(|c| !done.undone.contains(c)).copied().collect()
            }
        };
        if !cards.iter().all(may) {
            // The same answer whether or not a card named is one that this seat does not know of.
            let open = done.moved.keys().all(may);
            return Err(if open {
                Refusal::NotMoved
            } else {
                Refusal::NotYours
            });
        }
        cards.retain(|c| !done.undone.contains(c));
        if cards.is_empty() {
            return Err(Refusal::AlreadyUndone);
        }
        for card in &cards {
            let changed = done.moved[card];
            let since = history.since(self.line, *card);
            if since.zone || changed.location() && since.controller {
                return Err(Refusal::MovedAgain);
            }
            let battlefield = is.get(card).map(|(_, o)| o.zone) == Some(ZoneKind::Battlefield);
            let again = changed.tapped && since.tapped
                || changed.face && since.face
                || changed.position && since.position
                || changed.order && since.order && !battlefield;
            if !changed.location() && again {
                return Err(Refusal::ChangedAgain);
            }
            let mut libraries = [was.get(card), is.get(card)].into_iter().flatten();
            let shuffled = libraries.any(|(_, o)| {
                let later = &history.done[self.line as usize + 1..];
                o.zone == ZoneKind::Library && later.iter().any(|d| d.shuffled == Some(o.owner))
            });
            if shuffled {
                return Err(Refusal::Shuffled);
            }
        }
        Ok(Plan {
            history,
            line: self.line,
            sets: &event.sets,
            before,
            after,
            cards,
        })
    }

    /// Makes the opposite move in `state` and says the ids of the cards it put back.
    pub(crate) fn apply(
        &self,
        lines: &[Line],
        seat: Seat,
        state: &mut State,
        next: &mut ObjectId,
    ) -> Result<Vec<ObjectId>, Refusal> {
        let plan = self.plan(lines, state, seat)?;
        Ok(plan.apply(lines, state, next))
    }
}

impl Plan<'_> {
    fn apply(&self, lines: &[Line], state: &mut State, next: &mut ObjectId) -> Vec<ObjectId> {
        let history = &self.history;
        let done = &history.done[self.line as usize];
        let (was, is) = (history.by_card(&self.before), history.by_card(&self.after));
        let mut ids: BTreeMap<Card, ObjectId> = history.now.clone();
        // Positions to take away, with what they were.
        let mut unplaced = Vec::new();
        // Cards to put into their old piles, with the id each had there.
        let mut back = Vec::new();

        for card in &self.cards {
            let id = ids[card];
            let (b, a) = (was.get(card), is.get(card));
            let same_zone = matches!((b, a), (Some((_, b)), Some((_, a))) if b.zone == a.zone);
            if !same_zone {
                if take(state, id).is_some() {
                    for other in state.objects.values_mut() {
                        other.links.retain(|l| l.to != Target::Object(id));
                    }
                }
                if let Some((old, b)) = b {
                    let new = *next;
                    *next += 1;
                    ids.insert(*card, new);
                    let b = self.followed(*card, b);
                    back.push((*old, new, returned(&b, id, self.knew(lines, *card, &b))));
                }
                continue;
            }
            let (Some((old, b)), Some((_, a))) = (b, a) else {
                continue;
            };
            let changed = done.moved[card];
            // Lifted while it still has its controller, so the pile it leaves closes up.
            if changed.controller
                && let Some(o) = take(state, id)
            {
                state.objects.insert(id, o);
            }
            let Some(o) = state.objects.get_mut(&id) else {
                continue;
            };
            if changed.tapped {
                o.tapped = b.tapped;
            }
            if changed.sight {
                let b = self.followed(*card, b);
                // As before the line, and also to whoever has been shown it since.
                o.seen = if o.seen == a.seen {
                    b.seen.clone()
                } else {
                    union(&o.seen, &b.seen)
                };
                o.card_known = union(&o.card_known, &self.knew(lines, *card, &b));
                match b.facts.get(REVEALED) {
                    Some(fact) => o.facts.insert(REVEALED.into(), fact.clone()),
                    None => o.facts.remove(REVEALED),
                };
            }
            if changed.face {
                let b = self.followed(*card, b);
                let mut turned = returned(&b, id, self.knew(lines, *card, &b));
                o.looks = std::mem::take(&mut turned.looks);
                o.card_known = turned.card_known;
                for name in [board::FACE_DOWN, PRINTED, "commander"] {
                    match turned.facts.remove(name) {
                        Some(fact) => o.facts.insert(name.into(), fact),
                        None => o.facts.remove(name),
                    };
                }
            }
            if changed.controller {
                o.controller = b.controller;
            }
            // Its old neighbours are on the board it had then.
            let home = o.controller == b.controller;
            if changed.position || changed.controller {
                place(state, id, board::position(b), &mut unplaced);
            }
            if (changed.order && home || changed.controller)
                && let Some(o) = take(state, id)
            {
                back.push((*old, id, o));
            }
        }

        // Bottom first, so each card finds the one it used to lie on.
        back.sort_by_key(|(old, ..)| self.before.objects[old].place);
        for (old, id, o) in back {
            let (zone, seat) = (o.zone, o.controller);
            let mut pile = stack_of(state, zone, seat);
            let was_pile = stack_of(&self.before, zone, seat);
            let under = was_pile.iter().take_while(|other| **other != old);
            let on = under.collect::<Vec<_>>().into_iter().rev().find_map(|n| {
                let card = history.card(*n);
                if !self.cards.contains(&card) && !self.stayed(card) {
                    return None;
                }
                pile.iter().position(|other| Some(other) == ids.get(&card))
            });
            pile.insert(on.map_or(0, |i| i + 1), id);
            state.objects.insert(id, o);
            renumber(state, &pile);
        }

        let tied = self.tie(state, &ids, &was, &is);

        // The cards it only touched, once nothing of the line is left standing.
        let mut all = done.moved.keys();
        let whole = all.all(|c| self.cards.contains(c) || done.undone.contains(c));
        for (card, (_, b)) in &was {
            if done.moved.contains_key(card) || !(whole || tied.contains(card)) {
                continue;
            }
            let (Some((_, a)), Some(id)) = (is.get(card), ids.get(card)) else {
                continue;
            };
            let still = state.objects.get(id).is_some_and(|o| {
                (o.zone, o.controller) == (a.zone, a.controller)
                    && board::position(o) == board::position(a)
            });
            if still && board::position(a) != board::position(b) {
                place(state, *id, board::position(b), &mut unplaced);
            }
        }

        // A card stays where it is if its board is still arranged without it.
        let keep: Vec<_> = unplaced
            .into_iter()
            .filter(|(id, _)| {
                state
                    .objects
                    .get(id)
                    .is_some_and(|o| !board::attached(o) && board::arranged(state, o.controller))
            })
            .collect();
        for (id, at) in keep {
            board::put(state, id, at);
        }
        board::settle(state);
        self.cards.iter().map(|card| ids[card]).collect()
    }

    /// Whether a card the line did not put back now still lies where it did before the line.
    fn stayed(&self, card: Card) -> bool {
        let done = &self.history.done[self.line as usize];
        let by_line = done.moved.get(&card);
        let since = self.history.since(self.line, card);
        !by_line.is_some_and(|c| (c.location() || c.order) && !done.undone.contains(&card))
            && !since.location()
            && !since.order
    }

    /// Ties again what the line untied, where both ends are back. Says which cards it tied.
    fn tie(
        &self,
        state: &mut State,
        ids: &BTreeMap<Card, ObjectId>,
        was: &BTreeMap<Card, (ObjectId, &Object)>,
        is: &BTreeMap<Card, (ObjectId, &Object)>,
    ) -> BTreeSet<Card> {
        let history = &self.history;
        let mut tied = BTreeSet::new();
        let there = |state: &State, card: &Card| {
            let o = ids.get(card).and_then(|id| state.objects.get(id));
            let zone = was.get(card).map(|(_, b)| b.zone);
            o.map(|o| o.zone) == zone
                && (self.cards.contains(card) || !history.since(self.line, *card).zone)
        };
        for (from, (_, b)) in was {
            for link in b.links.iter().filter(|l| l.name != "was") {
                let Target::Object(to) = link.to else {
                    continue;
                };
                let to = history.card(to);
                let kept = is.get(from).is_some_and(|(_, a)| {
                    a.links.iter().any(|l| {
                        l.name == link.name
                            && matches!(l.to, Target::Object(id) if history.card(id) == to)
                    })
                });
                let ours = self.cards.contains(from) || self.cards.contains(&to);
                if kept || !ours || !there(state, from) || !there(state, &to) {
                    continue;
                }
                let new = Link {
                    name: link.name.clone(),
                    to: Target::Object(ids[&to]),
                };
                let Some(o) = state.objects.get_mut(&ids[from]) else {
                    continue;
                };
                let taken = |l: &Link| *l == new || l.name == "attached_to" && l.name == new.name;
                if !o.links.iter().any(taken) {
                    o.links.push(new);
                    tied.insert(*from);
                }
            }
        }
        tied
    }

    /// A card as it was before the line, unseen by the seats the line left unable to tell it:
    /// giving it back to them would say which card was picked.
    fn followed(&self, card: Card, before: &Object) -> Object {
        let mut o = before.clone();
        let done = &self.history.done[self.line as usize];
        for (seat, cards) in &done.lost {
            if cards.contains(&card) {
                o.seen = without(&o.seen, *seat, &self.before);
                o.card_known = without(&o.card_known, *seat, &self.before);
            }
        }
        o
    }

    /// Who knew a card before the line or has seen it since. Undoing makes nobody forget.
    fn knew(&self, lines: &[Line], card: Card, before: &Object) -> Known {
        let later = lines[self.line as usize + 1..].iter();
        let later = later.filter_map(|l| match &l.what {
            What::Event(event) => Some(&event.sets),
            _ => None,
        });
        let since = std::iter::once(self.sets).chain(later.map(Vec::as_slice));
        let since = since.flatten().filter_map(|set| match set {
            Set::Object { id, now } if self.history.card(*id) == card => Some(&now.card_known),
            _ => None,
        });
        let mut all = before.card_known.clone();
        for known in since {
            all = union(&all, known);
        }
        all
    }
}

/// A card as it was, as the new object it is on its return from object `from`.
fn returned(before: &Object, from: ObjectId, known: Known) -> Object {
    let mut o = before.clone();
    o.links.retain(|l| matches!(l.to, Target::Player(_)));
    o.links.push(Link {
        name: "was".into(),
        to: Target::Object(from),
    });
    // What hides a face-down card is hidden from the same players as which card it is.
    if board::face_down(&o) {
        for name in [PRINTED, "commander"] {
            if let Some(fact) = o.facts.get_mut(name) {
                fact.known = known.clone();
            }
        }
    }
    o.card_known = known;
    o
}

/// Lifts a card out of its pile.
fn take(state: &mut State, id: ObjectId) -> Option<Object> {
    let o = state.objects.remove(&id)?;
    let left = stack_of(state, o.zone, o.controller);
    renumber(state, &left);
    Some(o)
}

fn place(
    state: &mut State,
    id: ObjectId,
    at: Option<[f64; 2]>,
    unplaced: &mut Vec<(ObjectId, [f64; 2])>,
) {
    match at {
        Some(at) => board::put(state, id, at),
        None => {
            if let Some(o) = state.objects.get_mut(&id) {
                let had = board::position(o);
                o.facts.remove(board::POSITION);
                unplaced.extend(had.map(|had| (id, had)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use record::{Card as Named, Event, Looks, Player};

    use super::*;
    use crate::{Action, Move, Place, Source, Table, To};

    fn table() -> (Table, ObjectId) {
        let mut start = State::default();
        for seat in 0..2 {
            let player = Player {
                name: format!("p{seat}"),
                life: 40,
                out: false,
                counters: BTreeMap::new(),
                mana: BTreeMap::new(),
                facts: BTreeMap::new(),
            };
            start.players.insert(seat, player);
        }
        let hidden = Known::Only(BTreeSet::new());
        let card = Object {
            kind: "card".into(),
            owner: 0,
            controller: 0,
            zone: ZoneKind::Library,
            place: 0,
            seen: hidden.clone(),
            looks: Looks::default(),
            card: Some(Named {
                id: "bear".into(),
                name: "Bear".into(),
            }),
            card_known: hidden,
            tapped: false,
            damage: 0,
            counters: BTreeMap::new(),
            links: Vec::new(),
            facts: BTreeMap::new(),
        };
        start.objects.insert(1, card);
        (Table::new(start, 1).unwrap(), 1)
    }

    fn shuffle(table: &mut Table, seat: Seat) -> Seq {
        let seq = table.lines.len() as Seq;
        let event = Event {
            name: "shuffle".into(),
            because: None,
            to: vec![Target::Player(seat)],
            amount: None,
            facts: BTreeMap::new(),
            sets: Vec::new(),
        };
        table.lines.push(Line {
            seq,
            what: What::Event(event),
        });
        seq
    }

    #[test]
    fn a_shuffle_stays_and_so_does_what_went_through_that_library() {
        let (mut table, _) = table();
        let to = To {
            seat: 0,
            zone: ZoneKind::Hand,
            place: Place::Top,
            tapped: false,
            face_down: false,
        };
        let from = Source::Top { seat: 0, count: 1 };
        table.act(0, Action::Move(Move { from, to })).unwrap();
        shuffle(&mut table, 1);
        assert_eq!(table.can_undo(0, 1, None), Ok(()), "another's library");
        let line = shuffle(&mut table, 0);
        assert_eq!(table.can_undo(0, 1, None), Err(Refusal::Shuffled));
        assert_eq!(table.undo(0, 1, None), Err(Refusal::Shuffled));
        assert_eq!(table.undo(0, line, None), Err(Refusal::ShuffleStays));
    }
}
