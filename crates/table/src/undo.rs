//! Puts a line back, or its part in some of its cards, by making the opposite move. Lines are never
//! rewritten: an undo is a line of its own. `putBack` in `mockup/table.js` is the model, but where it
//! compares snapshots this reads the lines and follows each card through its `was` links.
//!
//! A line says in its `moved` fact which cards it moved or changed, by the ids they had after it.
//! Only those can make a card-level undo be refused. Numeric differences (counters, damage, boost,
//! life, commander damage and tax) are undone as opposite differences, so later changes to the same
//! number stay and do not block it; until-end-of-turn changes are refused once a new turn stands.

use std::collections::{BTreeMap, BTreeSet};

use record::{
    Known, Line, Link, Object, ObjectId, Player, Seat, Seq, Set, State, Target, What, ZoneKind,
};
use serde::{Deserialize, Serialize};

use crate::cards::{self, BACK_FACE, FRESH, NOTE, OTHER_FACE, UNTIL_END_OF_TURN};
use crate::first;
use crate::forget::{Lost, without};
use crate::moves::{PRINTED, renumber, stack_of};
use crate::player::{self, COMMANDER_DAMAGE, COMMANDER_TAX};
use crate::reveal::REVEALED;
use crate::{LOST, Refusal, board, combat, fact, read, sees, union, visible};

/// Which line to put back, and which of its cards: all of them, or those named by the ids they have
/// now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Undo {
    pub line: Seq,
    #[serde(default)]
    pub only: Option<Vec<ObjectId>>,
}

pub(crate) const MOVED: &str = "moved";
pub(crate) const UNDOES: &str = "undoes";

/// A card under every id it has had: the first of them.
type Card = ObjectId;

/// Resolves an object id back to its first id by following `was` links across `lines`.
pub(crate) fn root_of(lines: &[Line], id: ObjectId) -> ObjectId {
    let mut cards = BTreeMap::new();
    for line in lines {
        match &line.what {
            What::State(whole) => {
                for &oid in whole.objects.keys() {
                    cards.entry(oid).or_insert(oid);
                }
            }
            What::Event(event) => {
                for set in &event.sets {
                    if let Set::Object { id: oid, now } = set
                        && !cards.contains_key(oid)
                    {
                        let root = was_of(now).map_or(*oid, |old| *cards.get(&old).unwrap_or(&old));
                        cards.insert(*oid, root);
                    }
                }
            }
            _ => {}
        }
    }
    cards.get(&id).copied().unwrap_or(id)
}

fn is_whole_only_name(name: &str) -> bool {
    matches!(
        name,
        "life"
            | "player_counter"
            | "commander_damage"
            | "commander_tax"
            | "monarch"
            | "tempt"
            | "out"
            | "rename"
            | "next_turn"
            | "die_roll"
            | "coin_flip"
            | "random_card"
    )
}

fn link_of(o: &Object, name: &str) -> Option<Target> {
    o.links
        .iter()
        .find(|l| l.name == name)
        .map(|l| l.to.clone())
}

/// What a line changed on a card.
#[derive(Clone, Debug, Default)]
struct Changed {
    /// Its zone, or whether it is there at all.
    zone: bool,
    controller: bool,
    order: bool,
    tapped: bool,
    face_down: bool,
    back_face: bool,
    set_pt: bool,
    note: bool,
    position: bool,
    /// Who sees it in a library, or whether it is turned over there.
    sight: bool,
    /// Whose library it left, entered or stayed in.
    library: Option<Seat>,
    fresh: bool,
    attached_to: bool,
    attacks: bool,
    blocks: bool,
    markers: BTreeSet<String>,
    /// Markers involved that were until-end-of-turn on either side of the change.
    eot_markers: BTreeSet<String>,
    creature_types: BTreeSet<String>,
    /// Difference in each counter (`after - before`).
    counters: BTreeMap<String, i32>,
    /// Difference in marked damage (`after - before`).
    damage: i32,
    /// Difference in until-end-of-turn boost (`after - before`).
    boost: [i32; 2],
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
        let mut seen_at = [before, after].into_iter().flatten().map(|l| &l.object);
        let library = seen_at
            .find(|o| o.zone == ZoneKind::Library)
            .map(|o| o.owner);
        let (Some(before), Some(after)) = (before, after) else {
            let zone = before.is_some() || after.is_some();
            return Changed {
                zone,
                library,
                ..Changed::default()
            };
        };
        let (b, a) = (&before.object, &after.object);
        // Against the cards in the pile both times, as places shift when others come and go.
        let both = |id: &&ObjectId| before.pile.contains(id) && after.pile.contains(id);

        let bm = cards::folded_markers(b);
        let am = cards::folded_markers(a);
        let mut markers = BTreeSet::new();
        let mut eot_markers = BTreeSet::new();
        for k in bm.keys().chain(am.keys()) {
            let bv = bm.get(k);
            let av = am.get(k);
            if bv != av {
                markers.insert(k.clone());
                if bv.is_some_and(|(_, v)| v == UNTIL_END_OF_TURN)
                    || av.is_some_and(|(_, v)| v == UNTIL_END_OF_TURN)
                {
                    eot_markers.insert(k.clone());
                }
            }
        }

        let bt = cards::creature_types(b);
        let at = cards::creature_types(a);
        let creature_types = bt
            .keys()
            .chain(at.keys())
            .filter(|k| bt.contains_key(*k) != at.contains_key(*k))
            .cloned()
            .collect();

        let mut counters = BTreeMap::new();
        for k in b.counters.keys().chain(a.counters.keys()) {
            let d =
                a.counters.get(k).copied().unwrap_or(0) - b.counters.get(k).copied().unwrap_or(0);
            if d != 0 {
                counters.insert(k.clone(), d);
            }
        }

        let bb = cards::boost(b);
        let ab = cards::boost(a);

        Changed {
            library,
            zone: b.zone != a.zone,
            controller: b.controller != a.controller,
            order: !before
                .below
                .iter()
                .filter(both)
                .eq(after.below.iter().filter(both)),
            tapped: b.tapped != a.tapped,
            face_down: board::face_down(b) != board::face_down(a),
            back_face: cards::back_face(b) != cards::back_face(a),
            set_pt: cards::set_pt(b) != cards::set_pt(a),
            note: cards::note(b) != cards::note(a),
            position: board::position(b) != board::position(a),
            sight: b.zone == ZoneKind::Library
                && a.zone == ZoneKind::Library
                && (b.seen != a.seen || b.facts.get(REVEALED) != a.facts.get(REVEALED)),
            fresh: cards::fresh(b) != cards::fresh(a),
            attached_to: link_of(b, "attached_to") != link_of(a, "attached_to"),
            attacks: link_of(b, "attacks") != link_of(a, "attacks"),
            blocks: link_of(b, "blocks") != link_of(a, "blocks"),
            markers,
            eot_markers,
            creature_types,
            counters,
            damage: a.damage - b.damage,
            boost: [ab[0] - bb[0], ab[1] - bb[1]],
        }
    }

    /// Whether it is somewhere else.
    fn location(&self) -> bool {
        self.zone || self.controller
    }

    fn any(&self) -> bool {
        self.location()
            || self.order
            || self.sight
            || self.tapped
            || self.face_down
            || self.back_face
            || self.set_pt
            || self.note
            || self.position
            || self.fresh
            || self.attached_to
            || self.attacks
            || self.blocks
            || !self.markers.is_empty()
            || !self.creature_types.is_empty()
            || !self.counters.is_empty()
            || self.damage != 0
            || self.boost != [0, 0]
    }
}

/// Accumulated changes to a card after a line, plus whether a standing turn passed since.
#[derive(Clone, Debug, Default)]
struct Since {
    zone: bool,
    controller: bool,
    order: bool,
    tapped: bool,
    face_down: bool,
    back_face: bool,
    set_pt: bool,
    note: bool,
    position: bool,
    fresh: bool,
    attached_to: bool,
    attacks: bool,
    blocks: bool,
    markers: BTreeSet<String>,
    creature_types: BTreeSet<String>,
    damage: bool,
    boost: bool,
    turn_passed: bool,
}

/// What a line changed on a player (`after - before` for numeric fields).
#[derive(Clone, Debug, Default)]
struct PlayerChanged {
    life: i32,
    out: bool,
    name: bool,
    counters: BTreeMap<String, i32>,
    commander_damage: BTreeMap<ObjectId, i32>,
    commander_tax: BTreeMap<ObjectId, i32>,
}

impl PlayerChanged {
    fn between(b: &Player, a: &Player) -> PlayerChanged {
        let mut counters = BTreeMap::new();
        for k in b.counters.keys().chain(a.counters.keys()) {
            let d =
                a.counters.get(k).copied().unwrap_or(0) - b.counters.get(k).copied().unwrap_or(0);
            if d != 0 {
                counters.insert(k.clone(), d);
            }
        }
        let b_cmd = player::read_commander_map(b, COMMANDER_DAMAGE);
        let a_cmd = player::read_commander_map(a, COMMANDER_DAMAGE);
        let mut commander_damage = BTreeMap::new();
        for k in b_cmd.keys().chain(a_cmd.keys()) {
            let d = a_cmd.get(k).copied().unwrap_or(0) - b_cmd.get(k).copied().unwrap_or(0);
            if d != 0 {
                commander_damage.insert(*k, d);
            }
        }
        let b_tax = player::read_commander_map(b, COMMANDER_TAX);
        let a_tax = player::read_commander_map(a, COMMANDER_TAX);
        let mut commander_tax = BTreeMap::new();
        for k in b_tax.keys().chain(a_tax.keys()) {
            let d = a_tax.get(k).copied().unwrap_or(0) - b_tax.get(k).copied().unwrap_or(0);
            if d != 0 {
                commander_tax.insert(*k, d);
            }
        }
        PlayerChanged {
            life: a.life - b.life,
            out: a.out != b.out,
            name: a.name != b.name,
            counters,
            commander_damage,
            commander_tax,
        }
    }

    fn any(&self) -> bool {
        self.life != 0
            || self.out
            || self.name
            || !self.counters.is_empty()
            || !self.commander_damage.is_empty()
            || !self.commander_tax.is_empty()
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
    /// True when the whole line (including player/turn/chance parts) has been put back.
    whole_undone: bool,
    /// Whose library it shuffled, if it is a shuffle: the player the line happened to.
    shuffled: Option<Seat>,
    shuffle: bool,
    /// Whether this line changed `moment` (turn / active seat).
    turn_changed: bool,
    /// Whether this line is a new turn (or an `out` that passed a turn, or an undo of one).
    is_turn: bool,
    /// Whether this line is an `out` event (or an undo of one): best-effort per-card undo.
    is_out: bool,
    /// Player, turn, or chance lines: any seat may undo them, and always whole.
    whole_only: bool,
    moved: BTreeMap<Card, Changed>,
    players: BTreeMap<Seat, PlayerChanged>,
    /// Those of `moved` that have since been put back.
    undone: BTreeSet<Card>,
    /// The cards each seat could no longer tell apart after it.
    lost: BTreeMap<Seat, BTreeSet<Card>>,
}

/// What the lines say happened to each card and player.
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
                    let before_cards: Vec<_> = ids
                        .iter()
                        .map(|id| {
                            let old = look(&state, *id);
                            let old = old.or_else(|| look(&state, *was.get(id)?));
                            (*id, old)
                        })
                        .collect();
                    let before_players = state.players.clone();
                    let before_moment = state.moment.clone();
                    let kept = first::keeping(&state);

                    event.sets.iter().for_each(|s| state.apply(s));

                    for (id, before) in before_cards {
                        let after = look(&state, id);
                        let mut changed = Changed::between(before.as_ref(), after.as_ref());
                        // A card redrawn has been through the library, though it is back in hand.
                        changed.zone |= event.name == "mulligan";
                        done.moved.insert(history.card(id), changed);
                    }
                    let lost: Lost = read(event, LOST).unwrap_or_default();
                    for (seat, ids) in lost {
                        let cards = ids.into_iter().map(|id| history.card(id)).collect();
                        done.lost.insert(seat, cards);
                    }
                    for (seat, after_p) in &state.players {
                        if let Some(before_p) = before_players.get(seat) {
                            let pc = PlayerChanged::between(before_p, after_p);
                            if pc.any() {
                                done.players.insert(*seat, pc);
                            }
                        }
                    }
                    // The line that began the game passed no turn, and putting it back, as taking a
                    // player out can be, does not reopen the opening hands.
                    let began = kept && !first::keeping(&state);
                    done.turn_changed = !began && before_moment != state.moment;
                    done.undoes = event.facts.get(UNDOES).and_then(|f| f.value.as_u64());
                    done.shuffle = matches!(event.name.as_str(), "shuffle" | "mulligan");
                    done.shuffled = event.player().filter(|_| done.shuffle);

                    if let Some(target) = done.undoes.and_then(|t| history.done.get(t as usize)) {
                        done.whole_only = target.whole_only;
                        done.is_turn = target.is_turn;
                        done.is_out = target.is_out;
                    } else {
                        done.whole_only = is_whole_only_name(&event.name);
                        done.is_out = event.name == "out";
                        done.is_turn =
                            event.name == "next_turn" || (done.is_out && done.turn_changed);
                    }
                }
                _ => {}
            }
            history.done.push(done);
        }
        // Latest first, so an undo that was itself undone is known to be before it counts.
        for seq in (0..history.done.len()).rev() {
            let Some(target) = history.done[seq].undoes else {
                continue;
            };
            if history.done[seq].whole_undone {
                continue;
            }
            let stands: Vec<_> = history.done[seq]
                .moved
                .keys()
                .filter(|c| !history.done[seq].undone.contains(c))
                .copied()
                .collect();
            if let Some(target_done) = history.done.get_mut(target as usize) {
                if target_done.whole_only {
                    target_done.whole_undone = true;
                    let all: Vec<_> = target_done.moved.keys().copied().collect();
                    target_done.undone.extend(all);
                } else {
                    target_done.undone.extend(stands);
                    if !target_done.moved.is_empty()
                        && target_done
                            .moved
                            .keys()
                            .all(|c| target_done.undone.contains(c))
                    {
                        target_done.whole_undone = true;
                    }
                }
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

    /// Whether the library a line had this card in has been shuffled since, so that it can never
    /// be put back.
    fn shuffled_since(&self, line: Seq, card: Card) -> bool {
        let changed = self.done[line as usize].moved.get(&card);
        changed.and_then(|c| c.library).is_some_and(|owner| {
            let mut later = self.done[line as usize + 1..].iter();
            later.any(|d| d.shuffled == Some(owner))
        })
    }

    /// What lines after `line` have done to a card and not taken back. A line and its undo, both
    /// after `line`, cancel out; the undo of an earlier line is a change like any other.
    fn since(&self, line: Seq, card: Card) -> Since {
        let mut all = Since::default();
        for done in &self.done[line as usize + 1..] {
            let line_cancelled = done.whole_undone || done.undoes.is_some_and(|n| n >= line);
            if !line_cancelled && done.turn_changed && done.undoes.is_none() {
                all.turn_passed = true;
            }
            let card_cancelled = line_cancelled || done.undone.contains(&card);
            if let Some(c) = done.moved.get(&card).filter(|_| !card_cancelled) {
                all.zone |= c.zone;
                all.controller |= c.controller;
                all.order |= c.order;
                all.tapped |= c.tapped;
                all.face_down |= c.face_down;
                all.back_face |= c.back_face;
                all.set_pt |= c.set_pt;
                all.note |= c.note;
                all.position |= c.position;
                all.fresh |= c.fresh;
                all.attached_to |= c.attached_to;
                all.attacks |= c.attacks;
                all.blocks |= c.blocks;
                all.markers.extend(c.markers.iter().cloned());
                all.creature_types.extend(c.creature_types.iter().cloned());
                all.damage |= c.damage != 0;
                all.boost |= c.boost != [0, 0];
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

/// What a log shows of its lines beside their words.
pub struct Marks<'a> {
    history: History,
    lines: &'a [Line],
}

impl<'a> Marks<'a> {
    pub(crate) fn new(lines: &'a [Line]) -> Marks<'a> {
        Marks {
            history: History::new(lines),
            lines,
        }
    }

    /// The lines that have been put back, all of each.
    pub fn put_back(&self) -> Vec<Seq> {
        let done = self.history.done.iter().enumerate();
        done.filter(|(_, d)| d.whole_undone)
            .map(|(seq, _)| seq as Seq)
            .collect()
    }

    /// The lines that can never be put back.
    pub fn stays(&self) -> Vec<Seq> {
        let lines = self.history.done.iter().zip(self.lines).enumerate();
        lines
            .filter(|(seq, (done, line))| {
                let What::Event(event) = &line.what else {
                    return false;
                };
                // The tests `plan` makes, and a line that changed nothing, such as a die.
                let nothing = !event.facts.contains_key(MOVED)
                    || done.moved.is_empty() && event.sets.is_empty();
                let mut left = done.moved.keys().filter(|c| !done.undone.contains(c));
                done.shuffle
                    || nothing
                    || !done.whole_only
                        && left.any(|c| self.history.shuffled_since(*seq as Seq, *c))
            })
            .map(|(seq, _)| seq as Seq)
            .collect()
    }

    /// The cards line `seq` changed that `seat` saw then and has not lost track of since, by the
    /// ids it left them with.
    pub fn cards(&self, seat: Seat, seq: Seq) -> Vec<ObjectId> {
        let index = usize::try_from(seq).unwrap_or(usize::MAX);
        let Some(What::Event(event)) = self.lines.get(index).map(|l| &l.what) else {
            return Vec::new();
        };
        let mut cards: Vec<ObjectId> = read(event, MOVED).unwrap_or_default();
        if let Some(mut after) = State::at(self.lines, seq) {
            event.sets.iter().for_each(|s| after.apply(s));
            cards.retain(|id| {
                after.objects.get(id).is_some_and(|o| sees(&o.seen, seat))
                    && !self.history.lost(seq, seat, self.history.card(*id))
            });
        }
        cards
    }
}

pub(crate) fn last_on(lines: &[Line], seat: Seat, id: ObjectId) -> Option<Seq> {
    let history = History::new(lines);
    let card = history.card(id);
    let found = history.done.iter().enumerate().rev().find(|(_, d)| {
        let followed = !d.lost.get(&seat).is_some_and(|c| c.contains(&card));
        let moved = d.moved.get(&card).is_some_and(|c| c.any());
        d.undoes.is_none() && !d.whole_undone && moved && !d.undone.contains(&card) && followed
    });
    // A new turn (or an out line) that changed the card ends the search.
    let found = found.filter(|(_, d)| !d.is_turn && !d.is_out);
    found.map(|(seq, _)| seq as Seq)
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

        if done.whole_only {
            if let Some(ids) = &self.only {
                for id in ids {
                    visible(state, seat, *id)?;
                }
                return Err(Refusal::NotMoved);
            }
            if done.whole_undone {
                return Err(Refusal::AlreadyUndone);
            }
            if done.turn_changed
                && (state.moment.turn != after.moment.turn
                    || state.moment.active != after.moment.active)
            {
                return Err(Refusal::LaterTurn);
            }
            for (s, pc) in &done.players {
                if pc.out
                    && state.players.get(s).map(|p| p.out) != after.players.get(s).map(|p| p.out)
                {
                    return Err(Refusal::ChangedAgain);
                }
                let name = |of: &State| of.players.get(s).map(|p| p.name.clone());
                if pc.name && name(state) != name(&after) {
                    return Err(Refusal::ChangedAgain);
                }
            }
            let cards = done.moved.keys().copied().collect();
            return Ok(Plan {
                history,
                line: self.line,
                sets: &event.sets,
                before,
                after,
                cards,
            });
        }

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
            let changed = &done.moved[card];
            let since = history.since(self.line, *card);
            if since.zone || changed.location() && since.controller {
                return Err(Refusal::MovedAgain);
            }
            let battlefield = is.get(card).map(|(_, o)| o.zone) == Some(ZoneKind::Battlefield);
            let marker_conflict = changed.markers.iter().any(|k| since.markers.contains(k))
                || (!changed.eot_markers.is_empty() && since.turn_passed);
            let type_conflict = !changed.creature_types.is_disjoint(&since.creature_types);
            let eot_num_conflict =
                (changed.damage != 0 || changed.boost != [0, 0]) && since.turn_passed;
            let again = changed.tapped && since.tapped
                || changed.face_down && since.face_down
                || changed.back_face && since.back_face
                || changed.set_pt && since.set_pt
                || changed.note && since.note
                || changed.position && since.position
                || changed.fresh && since.fresh
                || changed.attached_to && since.attached_to
                || changed.attacks && since.attacks
                || changed.blocks && since.blocks
                || changed.order && since.order && !battlefield
                || marker_conflict
                || type_conflict
                || eot_num_conflict;
            if !changed.location() && again {
                return Err(Refusal::ChangedAgain);
            }
            if !changed.location()
                && changed.attached_to
                && let Some((_, b)) = was.get(card)
                && let Some(Target::Object(old_host)) = link_of(b, "attached_to")
            {
                let host_card = history.card(old_host);
                if let (Some(&cur_id), Some(&host_id)) =
                    (history.now.get(card), history.now.get(&host_card))
                    && state
                        .objects
                        .get(&host_id)
                        .is_some_and(|o| o.zone == ZoneKind::Battlefield)
                    && cards::would_ring(state, cur_id, host_id)
                {
                    return Err(Refusal::ChangedAgain);
                }
            }
            if history.shuffled_since(self.line, *card) {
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
        let best_effort = done.is_turn || done.is_out;

        // 1. Restore turn moment if changed.
        if done.turn_changed {
            state.moment = self.before.moment.clone();
        }

        // 2. Restore player changes (numeric differences as opposite differences; out as snapshot).
        for (seat, pc) in &done.players {
            let Some(p) = state.players.get_mut(seat) else {
                continue;
            };
            if pc.life != 0 {
                p.life = p.life.saturating_sub(pc.life);
            }
            if pc.out
                && let Some(before_p) = self.before.players.get(seat)
            {
                p.out = before_p.out;
            }
            if pc.name
                && let Some(before_p) = self.before.players.get(seat)
            {
                p.name.clone_from(&before_p.name);
            }
            for (name, delta) in &pc.counters {
                let cur = p.counters.get(name).copied().unwrap_or(0);
                let next_val = cur.saturating_sub(*delta).max(0);
                if next_val == 0 {
                    p.counters.remove(name);
                } else {
                    p.counters.insert(name.clone(), next_val);
                }
            }
            if !pc.commander_damage.is_empty() {
                let mut map = player::read_commander_map(p, COMMANDER_DAMAGE);
                for (root, delta) in &pc.commander_damage {
                    let cur = map.get(root).copied().unwrap_or(0);
                    let next_val = cur.saturating_sub(*delta).max(0);
                    if next_val == 0 {
                        map.remove(root);
                    } else {
                        map.insert(*root, next_val);
                    }
                }
                player::write_commander_map(p, COMMANDER_DAMAGE, map);
            }
            if !pc.commander_tax.is_empty() {
                let mut map = player::read_commander_map(p, COMMANDER_TAX);
                for (root, delta) in &pc.commander_tax {
                    let cur = map.get(root).copied().unwrap_or(0);
                    let next_val = cur.saturating_sub(*delta).max(0);
                    if next_val == 0 {
                        map.remove(root);
                    } else {
                        map.insert(*root, next_val);
                    }
                }
                player::write_commander_map(p, COMMANDER_TAX, map);
            }
        }

        // 3. Restore cards.
        let (was, is) = (history.by_card(&self.before), history.by_card(&self.after));
        let mut ids: BTreeMap<Card, ObjectId> = history.now.clone();
        // Positions to take away, with what they were.
        let mut unplaced = Vec::new();
        // Cards to put into their old piles, with the id each had there.
        let mut back = Vec::new();
        // Same-zone cards whose links need restoring after `back` is placed.
        let mut restore_links = Vec::new();
        // Cards actually put back (for best_effort, skips cards changed since).
        let mut applied_cards = Vec::new();

        for card in &self.cards {
            let id = ids[card];
            let changed = &done.moved[card];
            let since = history.since(self.line, *card);
            let (b, a) = (was.get(card), is.get(card));
            let same_zone = matches!((b, a), (Some((_, b)), Some((_, a))) if b.zone == a.zone);

            if !same_zone {
                if best_effort && since.zone {
                    continue;
                }
                if take(state, id).is_some() {
                    for other in state.objects.values_mut() {
                        other.links.retain(|l| l.to != Target::Object(id));
                    }
                }
                if let Some((old, b)) = b {
                    if !self.seat_available(state, b.owner) {
                        continue;
                    }
                    let b = &self.followed(*card, b);
                    let mut o = returned(b, id, self.knew(lines, *card, b), &self.before, state);
                    if o.zone == ZoneKind::Battlefield && !self.seat_available(state, o.controller)
                    {
                        o.controller = o.owner;
                        o.facts.remove(board::POSITION);
                    }
                    let new = *next;
                    *next += 1;
                    ids.insert(*card, new);
                    back.push((*old, new, o));
                }
                applied_cards.push(*card);
                continue;
            }
            let (Some((old, b)), Some((_, a))) = (b, a) else {
                continue;
            };
            if best_effort && since.zone {
                continue;
            }
            let Some(_) = state.objects.get(&id) else {
                continue;
            };

            let undo_controller = changed.controller
                && !(best_effort
                    && (since.controller || !self.seat_available(state, b.controller)));

            // Lifted while it still has its controller, so the pile it leaves closes up.
            if undo_controller && let Some(o) = take(state, id) {
                state.objects.insert(id, o);
            }
            let Some(o) = state.objects.get_mut(&id) else {
                continue;
            };

            if changed.tapped && !(best_effort && since.tapped) {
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

            let undo_face_down = changed.face_down && !(best_effort && since.face_down);
            let undo_back_face = changed.back_face && !(best_effort && since.back_face);
            let undo_set_pt = changed.set_pt && !(best_effort && since.set_pt);
            if undo_face_down || undo_back_face || undo_set_pt {
                let down = if undo_face_down { b } else { &*o };
                let want_down = down.facts.get(board::FACE_DOWN).map(|f| f.value.clone());
                let want_back = if undo_back_face {
                    cards::back_face(b)
                } else {
                    cards::back_face(o)
                };
                let want_pt = if undo_set_pt {
                    cards::set_pt(b)
                } else {
                    cards::set_pt(o)
                };
                let down_known = if want_down.is_some() {
                    self.knew(lines, *card, &self.followed(*card, b))
                } else {
                    Known::All
                };
                cards::set_appearance(o, want_down, want_back, want_pt, down_known);
            }

            if changed.note && !(best_effort && since.note) {
                match b.facts.get(NOTE) {
                    Some(f) => {
                        o.facts.insert(NOTE.into(), f.clone());
                    }
                    None => {
                        o.facts.remove(NOTE);
                    }
                }
            }

            if changed.fresh && !(best_effort && since.fresh) {
                if cards::fresh(b) {
                    o.facts.insert(FRESH.into(), fact(true, Known::All));
                } else {
                    o.facts.remove(FRESH);
                }
            }

            if !changed.markers.is_empty() {
                let bm = cards::folded_markers(b);
                let mut om = cards::markers(o);
                for k in &changed.markers {
                    if best_effort && since.markers.contains(k) {
                        continue;
                    }
                    cards::take_marker(&mut om, k);
                    if let Some((name, long)) = bm.get(k) {
                        om.insert(name.clone(), long.clone());
                    }
                }
                cards::write_markers(o, om);
            }

            if !changed.creature_types.is_empty() {
                let bt = cards::creature_types(b);
                let mut ot = cards::creature_types(o);
                for k in &changed.creature_types {
                    if best_effort && since.creature_types.contains(k) {
                        continue;
                    }
                    match bt.get(k) {
                        Some(v) => {
                            ot.insert(k.clone(), v.clone());
                        }
                        None => {
                            ot.remove(k);
                        }
                    }
                }
                cards::write_creature_types(o, ot);
            }

            for (k, d) in &changed.counters {
                let cur = o.counters.get(k).copied().unwrap_or(0);
                let next_val = cur.saturating_sub(*d).max(0);
                if next_val == 0 {
                    o.counters.remove(k);
                } else {
                    o.counters.insert(k.clone(), next_val);
                }
            }

            if changed.damage != 0 && !(best_effort && (since.damage || since.turn_passed)) {
                o.damage = o.damage.saturating_sub(changed.damage).max(0);
            }

            if changed.boost != [0, 0] && !(best_effort && (since.boost || since.turn_passed)) {
                let cur = cards::boost(o);
                cards::write_boost(
                    o,
                    [
                        cur[0].saturating_sub(changed.boost[0]),
                        cur[1].saturating_sub(changed.boost[1]),
                    ],
                );
            }

            if undo_controller {
                o.controller = b.controller;
            }

            // Record link restorations to run after `back` cards are inserted.
            let undo_attach = changed.attached_to && !(best_effort && since.attached_to);
            let undo_attack = changed.attacks && !(best_effort && since.attacks);
            let undo_block = changed.blocks && !(best_effort && since.blocks);
            if undo_attach || undo_attack || undo_block {
                restore_links.push((*card, id, undo_attach, undo_attack, undo_block));
            }

            // Its old neighbours are on the board it had then.
            let home = o.controller == b.controller;
            if (changed.position && !(best_effort && since.position)) || undo_controller {
                place(state, id, board::position(b), &mut unplaced);
            }
            if ((changed.order && !(best_effort && since.order)) && home || undo_controller)
                && let Some(o) = take(state, id)
            {
                back.push((*old, id, o));
            }
            applied_cards.push(*card);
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

        // Restore `attached_to` and `attacks` links on same-zone cards before `blocks`.
        for &(card, id, undo_attach, undo_attack, _) in &restore_links {
            let Some((_, b)) = was.get(&card) else {
                continue;
            };
            if undo_attach {
                if let Some(o) = state.objects.get_mut(&id) {
                    o.links.retain(|l| l.name != "attached_to");
                }
                if let Some(to) = link_of(b, "attached_to") {
                    let mapped = match to {
                        Target::Player(s) if self.seat_available(state, s) => {
                            Some(Target::Player(s))
                        }
                        Target::Object(old_to) => {
                            let to_id = ids[&history.card(old_to)];
                            (state
                                .objects
                                .get(&to_id)
                                .is_some_and(|o| o.zone == ZoneKind::Battlefield)
                                && !cards::would_ring(state, id, to_id))
                            .then_some(Target::Object(to_id))
                        }
                        _ => None,
                    };
                    if let Some(to) = mapped
                        && let Some(o) = state.objects.get_mut(&id)
                    {
                        o.links.push(Link {
                            name: "attached_to".into(),
                            to,
                        });
                        o.facts.remove(board::POSITION);
                    }
                }
            }
            if undo_attack {
                if let Some(o) = state.objects.get_mut(&id) {
                    o.links.retain(|l| l.name != "attacks");
                }
                if let Some(to) = link_of(b, "attacks") {
                    let mapped = match to {
                        Target::Player(s) if self.seat_available(state, s) => {
                            Some(Target::Player(s))
                        }
                        Target::Object(old_to) => {
                            let to_id = ids[&history.card(old_to)];
                            state
                                .objects
                                .get(&to_id)
                                .is_some_and(|o| o.zone == ZoneKind::Battlefield)
                                .then_some(Target::Object(to_id))
                        }
                        _ => None,
                    };
                    if let Some(to) = mapped
                        && let Some(o) = state.objects.get_mut(&id)
                    {
                        o.links.push(Link {
                            name: "attacks".into(),
                            to,
                        });
                    }
                }
            }
        }

        // Restore `blocks` links once attackers have their `attacks` links back.
        for &(card, id, _, _, undo_block) in &restore_links {
            if !undo_block {
                continue;
            }
            let Some((_, b)) = was.get(&card) else {
                continue;
            };
            if let Some(o) = state.objects.get_mut(&id) {
                o.links.retain(|l| l.name != "blocks");
            }
            if let Some(Target::Object(old_to)) = link_of(b, "blocks") {
                let to_id = ids[&history.card(old_to)];
                if state
                    .objects
                    .get(&to_id)
                    .is_some_and(|o| o.zone == ZoneKind::Battlefield && combat::is_attacking(o))
                    && let Some(o) = state.objects.get_mut(&id)
                {
                    o.links.push(Link {
                        name: "blocks".into(),
                        to: Target::Object(to_id),
                    });
                }
            }
        }

        let tied = self.tie(state, &ids, &was, &is);
        combat::prune_blocks(state);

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
                    && !board::attached(o)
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
        applied_cards.iter().map(|card| ids[card]).collect()
    }

    /// Whether a player target is available to re-link: still in, or already out before the line.
    fn seat_available(&self, state: &State, seat: Seat) -> bool {
        state
            .players
            .get(&seat)
            .is_some_and(|p| !p.out || self.before.players.get(&seat).is_some_and(|bp| bp.out))
    }

    /// Whether a card the line did not put back now still lies where it did before the line.
    fn stayed(&self, card: Card) -> bool {
        let done = &self.history.done[self.line as usize];
        let by_line = done.moved.get(&card);
        let since = self.history.since(self.line, card);
        !by_line.is_some_and(|c| (c.location() || c.order) && !done.undone.contains(&card))
            && !since.zone
            && !since.controller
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
        // Pass 1: non-block links (attached_to, attacks, etc.), then Pass 2: blocks.
        for blocks_pass in [false, true] {
            for (from, (_, b)) in was {
                for link in b.links.iter().filter(|l| l.name != "was") {
                    if (link.name == "blocks") != blocks_pass {
                        continue;
                    }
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
                    let ours = self.cards.contains(from)
                        || self.cards.contains(&to)
                        || (blocks_pass && tied.contains(&to));
                    if kept || !ours || !there(state, from) || !there(state, &to) {
                        continue;
                    }
                    let since = history.since(self.line, *from);
                    if (link.name == "attached_to" && since.attached_to)
                        || (link.name == "attacks" && since.attacks)
                        || (link.name == "blocks" && since.blocks)
                    {
                        continue;
                    }
                    let from_id = ids[from];
                    let to_id = ids[&to];
                    if link.name == "attached_to" && cards::would_ring(state, from_id, to_id) {
                        continue;
                    }
                    if link.name == "blocks"
                        && !state.objects.get(&to_id).is_some_and(combat::is_attacking)
                    {
                        continue;
                    }
                    let new = Link {
                        name: link.name.clone(),
                        to: Target::Object(to_id),
                    };
                    let Some(o) = state.objects.get_mut(&from_id) else {
                        continue;
                    };
                    let taken = |l: &Link| {
                        *l == new
                            || (matches!(l.name.as_str(), "attached_to" | "attacks" | "blocks")
                                && l.name == new.name)
                    };
                    if !o.links.iter().any(taken) {
                        let attach = new.name == "attached_to";
                        o.links.push(new);
                        if attach {
                            o.facts.remove(board::POSITION);
                        }
                        tied.insert(*from);
                    }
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
fn returned(
    before: &Object,
    from: ObjectId,
    known: Known,
    before_state: &State,
    state: &State,
) -> Object {
    let mut o = before.clone();
    o.links.retain(|l| match l.to {
        Target::Player(s) => state
            .players
            .get(&s)
            .is_some_and(|p| !p.out || before_state.players.get(&s).is_some_and(|bp| bp.out)),
        Target::Object(_) => false,
    });
    o.links.push(Link {
        name: "was".into(),
        to: Target::Object(from),
    });
    // What hides a face-down card is hidden from the same players as which card it is.
    if board::face_down(&o) {
        for name in [PRINTED, "commander", OTHER_FACE, BACK_FACE] {
            if let Some(fact) = o.facts.get_mut(name) {
                fact.known = known.clone();
            }
        }
    } else if matches!(o.zone, ZoneKind::Library | ZoneKind::Hand)
        && let Some(fact) = o.facts.get_mut(OTHER_FACE)
    {
        fact.known = known.clone();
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
            other: false,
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
