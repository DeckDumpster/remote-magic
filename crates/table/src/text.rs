//! A line in words, as one seat may read it. It is worked out from the lines up to that one, so the
//! words for an old line never change. A card the seat does not know is "a card"; no id is given,
//! and no place in a library but its top and bottom.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use record::{Event, Object, ObjectId, Player, Seat, Seq, State, Target, What, ZoneKind};

use crate::cards::{self, UNTIL_END_OF_TURN};
use crate::first;
use crate::forget::Lost;
use crate::moves::{PRINTED, stack_of};
use crate::undo::MOVED;
use crate::{CARDS, LOST, SHOWN, Table, player, point, read, sees};

impl Table {
    /// Line `seq` for `seat`. None for a line that is not an event, or a seat there is not.
    pub fn text_for(&self, seat: Seat, seq: Seq) -> Option<String> {
        let line = self.lines().get(usize::try_from(seq).ok()?)?;
        let What::Event(event) = &line.what else {
            return None;
        };
        let before = State::at(self.lines(), seq)?;
        let mut after = before.clone();
        event.sets.iter().for_each(|s| after.apply(s));
        after.players.contains_key(&seat).then(|| {
            let words = Words {
                seat,
                event,
                before,
                after,
            };
            words.line()
        })
    }
}

struct Words<'a> {
    seat: Seat,
    event: &'a Event,
    before: State,
    after: State,
}

/// A card a line is about: its id before and after.
type Sent = (ObjectId, Option<ObjectId>);

impl Words<'_> {
    fn line(&self) -> String {
        let by = self.event.by();
        let who = match by {
            Some(by) if by == self.seat => "You".into(),
            Some(by) => self.name(by),
            None => "The table".into(),
        };
        let cards: Vec<Sent> = read(self.event, CARDS).unwrap_or_default();
        match self.event.name.as_str() {
            "move" | "send" => format!("{who} moved {}", self.moves(&cards, "")),
            "stop" => {
                let moves = self.moves(&cards, " at random");
                format!("{who} stopped revealing and moved {moves}")
            }
            "undo" => {
                let moved: Vec<ObjectId> = read(self.event, MOVED).unwrap_or_default();
                let moved: Vec<_> = moved.into_iter().map(|id| self.came(id)).collect();
                if moved.is_empty() {
                    format!("{who} put a line back")
                } else {
                    format!("{who} put back {}", self.moves(&moved, ""))
                }
            }
            "look" => {
                let what = match cards.len() {
                    0 => "no cards".into(),
                    1 => "the top card".into(),
                    n => format!("the top {n} cards"),
                };
                let whose = self.whose(by.unwrap_or(self.seat));
                format!(
                    "{who} looked at {what} of {whose} library{}",
                    self.named(&cards)
                )
            }
            "reveal" => {
                let names = cards.iter().map(|card| self.card(*card)).collect();
                format!("{who} revealed {}", list(names))
            }
            "show" => {
                let whose = self.whose(by.unwrap_or(self.seat));
                let what = match read::<String>(self.event, SHOWN).as_deref() {
                    Some("hand") => format!("{whose} hand"),
                    Some("library") => format!("{whose} library"),
                    _ => count(cards.len()),
                };
                let to = match self.event.player() {
                    None => "everyone".into(),
                    Some(to) if to == self.seat => "you".into(),
                    Some(to) => self.name(to),
                };
                format!("{who} showed {what} to {to}{}", self.named(&cards))
            }
            "shuffle" => {
                let whose = self.event.player().unwrap_or(self.seat);
                let whose = self.whose(whose);
                format!("{who} shuffled {whose} library")
            }
            "mulligan" => format!("{who} took a mulligan"),
            "keep" => format!("{who} kept the hand"),
            "slide" => format!("{who} slid {}", self.names(&cards)),
            "tidy" => {
                let whose = self.whose(self.event.player().unwrap_or(self.seat));
                format!("{who} tidied {whose} side")
            }
            "tap" => format!("{who} tapped {}", self.names(&cards)),
            "untap" => format!("{who} untapped {}", self.names(&cards)),
            "counter" => {
                let (name, delta) = self.counted(&cards);
                let (did, on) = if delta < 0 {
                    ("took", "off")
                } else {
                    ("put", "on")
                };
                let n = delta.unsigned_abs();
                format!("{who} {did} {n} {name} {on} {}", self.names(&cards))
            }
            "mark" => {
                let (name, duration) = self.marker(&cards);
                let until = if duration == UNTIL_END_OF_TURN {
                    " until end of turn"
                } else {
                    ""
                };
                format!("{who} marked {} {name}{until}", self.names(&cards))
            }
            "unmark" => {
                let (name, _) = self.marker(&cards);
                format!("{who} took {name} off {}", self.names(&cards))
            }
            "add_type" => {
                let name = self.creature_type(&cards);
                format!(
                    "{who} added the creature type {name} to {}",
                    self.names(&cards)
                )
            }
            "remove_type" => {
                let name = self.creature_type(&cards);
                format!(
                    "{who} took the creature type {name} off {}",
                    self.names(&cards)
                )
            }
            "note" => {
                let first = self.first(&self.after, &cards);
                match first.and_then(cards::note) {
                    Some(note) => {
                        format!(
                            "{who} noted \u{201c}{note}\u{201d} on {}",
                            self.names(&cards)
                        )
                    }
                    None => format!("{who} removed the note from {}", self.names(&cards)),
                }
            }
            "set_pt" => {
                let set = self.first(&self.after, &cards).and_then(cards::set_pt);
                match set {
                    Some([power, toughness]) => format!(
                        "{who} set {} to {}/{}",
                        self.names(&cards),
                        power.unwrap_or_default(),
                        toughness.unwrap_or_default()
                    ),
                    None => format!(
                        "{who} cleared the set power and toughness of {}",
                        self.names(&cards)
                    ),
                }
            }
            "boost" => {
                let boost = |state| self.first(state, &cards).map_or([0, 0], cards::boost);
                let [was, now] = [boost(&self.before), boost(&self.after)];
                format!(
                    "{who} gave {} {:+}/{:+} until end of turn",
                    self.names(&cards),
                    now[0].saturating_sub(was[0]),
                    now[1].saturating_sub(was[1])
                )
            }
            "damage" => {
                let damage = |state| self.first(state, &cards).map_or(0, |o| o.damage);
                let delta = damage(&self.after).saturating_sub(damage(&self.before));
                let (did, on) = if delta < 0 {
                    ("removed", "from")
                } else {
                    ("marked", "on")
                };
                let n = delta.unsigned_abs();
                format!("{who} {did} {n} damage {on} {}", self.names(&cards))
            }
            "turn_over" => format!("{who} turned over {}", self.names(&cards)),
            "face_down" => format!("{who} turned {} face down", self.names(&cards)),
            "face_up" => format!("{who} turned {} face up", self.names(&cards)),
            "control" => {
                let to = self.first(&self.after, &cards).map(|o| o.controller);
                let to = self.player(to.unwrap_or(self.seat));
                format!("{who} gave control of {} to {to}", self.names(&cards))
            }
            "attach" => {
                let to = self.link(&cards, "attached_to");
                format!("{who} attached {} to {to}", self.names(&cards))
            }
            "detach" => format!("{who} detached {}", self.names(&cards)),
            "attack" => {
                let target = self.link(&cards, "attacks");
                format!("{who} attacked {target} with {}", self.names(&cards))
            }
            "block" => {
                let target = self.link(&cards, "blocks");
                format!("{who} blocked {target} with {}", self.names(&cards))
            }
            "unblock" => format!("{who} took {} out of the block", self.names(&cards)),
            "withdraw" => format!("{who} took {} out of the attack", self.names(&cards)),
            "end_combat" => format!("{who} ended combat"),
            "point" => {
                let at = match self.event.to.first() {
                    Some(Target::Player(seat)) => self.player(*seat),
                    Some(Target::Object(id)) => self.names(&[(*id, Some(*id))]),
                    None => "nothing".into(),
                };
                let names = self.names(&cards);
                let targets = |state| {
                    let links = self.first(state, &cards).map(|o| o.links.iter());
                    links.map_or(0, |all| all.filter(|l| l.name == point::TARGETS).count())
                };
                match targets(&self.after).cmp(&targets(&self.before)) {
                    Ordering::Greater => format!("{who} targeted {at} with {names}"),
                    Ordering::Less => format!("{who} stopped targeting {at} with {names}"),
                    Ordering::Equal => format!("{who} pointed {names} at {at}"),
                }
            }
            "token" => format!("{who} made tokens: {}", self.names(&cards)),
            "ability" => format!(
                "{who} put an ability of {} on the stack",
                self.names(&cards)
            ),
            "copy_spell" => format!("{who} put a copy of {} on the stack", self.names(&cards)),
            "copy" => format!("{who} made copies: {}", self.names(&cards)),
            "emblem" => format!("{who} made emblems: {}", self.names(&cards)),
            "life" => {
                let (seat, life) = self.target(|p| p.life);
                let whose = self.whose(seat);
                format!("{who} changed {whose} life from {} to {}", life[0], life[1])
            }
            "player_counter" => {
                let (seat, _) = self.target(|_| 0);
                let counters = |state: &State| state.players.get(&seat).map(|p| p.counters.clone());
                let was = counters(&self.before).unwrap_or_default();
                let now = counters(&self.after).unwrap_or_default();
                let (name, was, now) = changed(&was, &now);
                if name == player::BLESSING {
                    let whom = self.player(seat);
                    return match now {
                        0 => format!("{who} took the city's blessing from {whom}"),
                        _ => format!("{who} gave the city's blessing to {whom}"),
                    };
                }
                let whose = self.whose(seat);
                format!("{who} changed {whose} {name} from {was} to {now}")
            }
            "monarch" => {
                let seat = self.event.player().unwrap_or(self.seat);
                let crowned = |state: &State| {
                    let p = state.players.get(&seat);
                    p.is_some_and(|p| p.counters.contains_key(player::MONARCH))
                };
                match (crowned(&self.after), self.event.by() == Some(seat)) {
                    (false, _) => format!("{who} put the crown away"),
                    (true, true) => format!("{who} became the monarch"),
                    (true, false) => format!("{who} made {} the monarch", self.player(seat)),
                }
            }
            "tempt" => {
                let seat = self.event.player().unwrap_or(self.seat);
                let p = self.after.players.get(&seat);
                let times = p.and_then(|p| p.counters.get(player::RING)).copied();
                let bears =
                    |o: &&Object| o.controller == seat && cards::has_marker(o, player::BEARER);
                let bearer = self.after.objects.values().find(bears);
                let bearer =
                    bearer.map_or(String::new(), |o| format!("; {} bears it", o.looks.name));
                let times = times.unwrap_or_default();
                format!(
                    "The Ring tempted {}, {times} of 4{bearer}",
                    self.player(seat)
                )
            }
            "commander_damage" => {
                let (seat, life) = self.target(|p| p.life);
                let whose = self.whose(seat);
                // By the id the game names it by, the card may be gone.
                let named = cards.first().and_then(|(id, _)| {
                    let all = self.before.facts.get(player::COMMANDERS)?;
                    all.value[id.to_string()]["name"].as_str()
                });
                let from = named.map_or_else(|| self.names(&cards), str::to_string);
                format!(
                    "{who} changed {whose} commander damage from {from}: life {} to {}",
                    life[0], life[1]
                )
            }
            "commander_tax" => {
                let (seat, _) = self.target(|_| 0);
                let tax = |state: &State| {
                    let taxes = state.players.get(&seat)?;
                    let taxes = player::read_commander_map(taxes, player::COMMANDER_TAX);
                    Some(taxes.values().sum::<i32>())
                };
                let delta = tax(&self.after)
                    .unwrap_or(0)
                    .saturating_sub(tax(&self.before).unwrap_or(0));
                let did = if delta < 0 { "lowered" } else { "raised" };
                let n = delta.unsigned_abs();
                format!("{who} {did} the tax on {} by {n}", self.names(&cards))
            }
            "out" => {
                let out = self.event.player().unwrap_or(self.seat);
                let told = if out == self.seat {
                    "You are out of the game".into()
                } else {
                    format!("{} is out of the game", self.name(out))
                };
                // Who was to go first may be the one taken out, before the game began.
                let first = match first::starts(&self.after) {
                    None => self.after.moment.active.filter(|_| self.began()),
                    first => first,
                };
                match first {
                    Some(first) if first::starts(&self.before) == Some(out) && first != out => {
                        let s = if first == self.seat { "" } else { "es" };
                        format!("{told}; {} now go{s} first", self.player(first))
                    }
                    _ => told,
                }
            }
            "rename" => {
                let seat = self.event.player().unwrap_or(self.seat);
                let now = self.name(seat);
                if seat == self.seat {
                    format!("You changed your name to {now}")
                } else {
                    let was = self.before.players.get(&seat);
                    let was = was.map_or("", |p| p.name.as_str());
                    format!("{was} changed their name to {now}")
                }
            }
            "next_turn" => {
                let to = self.player(self.event.player().unwrap_or(self.seat));
                let turn = self.after.moment.turn;
                format!("{who} passed the turn to {to}: turn {turn}")
            }
            "opening_roll" => {
                let result = self.event.amount.unwrap_or_default();
                format!("{who} rolled {result} for who goes first")
            }
            "first_player" => self.first_player(&who),
            "die_roll" => {
                let sides = read::<u32>(self.event, "sides").unwrap_or_default();
                let result = self.event.amount.unwrap_or_default();
                format!("{who} rolled {result} on a {sides}-sided die")
            }
            "coin_flip" => {
                let result = read::<String>(self.event, "result").unwrap_or_default();
                format!("{who} flipped a coin: {result}")
            }
            "random_card" => {
                let whose = self.whose(self.event.player().unwrap_or(self.seat));
                let zone = read::<String>(self.event, "zone").unwrap_or_default();
                let card = read::<ObjectId>(self.event, "card").map(|id| (id, Some(id)));
                let card = list(vec![card.and_then(|card| self.card(card))]);
                format!("{who} picked at random from {whose} {zone}: {card}")
            }
            other => format!("{who}: {other}"),
        }
    }

    /// Whether this line began the game.
    fn began(&self) -> bool {
        first::keeping(&self.before) && !first::keeping(&self.after)
    }

    /// What was chosen, and for whom if the winner of the roll did not choose it.
    fn first_player(&self, who: &str) -> String {
        let first = self.event.player().unwrap_or(self.seat);
        let winner = read::<Seat>(self.event, "winner").unwrap_or(first);
        let chose_own = self.event.by() == Some(winner);
        let goes = |what: &str, seat: Seat| {
            let s = if seat == self.seat { "" } else { "s" };
            format!("{} {what}{s} first", self.player(seat))
        };
        // With two seats the winner says whether to play or to draw.
        let result = match self.after.players.len() {
            2 if first == winner => goes("play", winner),
            2 => goes("draw", winner),
            _ if first == self.seat => "you go first".into(),
            _ => format!("{} goes first", self.name(first)),
        };
        if !chose_own {
            let winner = self.player(winner);
            return format!("{who} chose for {winner}: {result}");
        }
        match self.after.players.len() {
            2 if first == winner => format!("{who} chose to play first"),
            2 => format!("{who} chose to draw first"),
            _ if first == winner => format!("{who} chose to go first"),
            _ => format!("{who} chose {} to go first", self.player(first)),
        }
    }

    /// The cards by name, then how many are not known.
    fn names(&self, cards: &[Sent]) -> String {
        list(cards.iter().map(|card| self.card(*card)).collect())
    }

    /// A seat as the one something is done to.
    fn player(&self, seat: Seat) -> String {
        if seat == self.seat {
            "you".into()
        } else {
            self.name(seat)
        }
    }

    /// The first card of a line, as it is in `state`.
    fn first<'a>(&self, state: &'a State, cards: &[Sent]) -> Option<&'a Object> {
        let (was, now) = *cards.first()?;
        state.objects.get(&now.unwrap_or(was))
    }

    /// What the first card of a line is linked to by `name` after it, in words.
    fn link(&self, cards: &[Sent], name: &str) -> String {
        let links = self.first(&self.after, cards).map(|o| &o.links);
        let to = links.into_iter().flatten().find(|l| l.name == name);
        match to.map(|l| &l.to) {
            Some(Target::Player(seat)) => self.player(*seat),
            Some(Target::Object(id)) => self.names(&[(*id, Some(*id))]),
            None => "nothing".into(),
        }
    }

    /// The counter a line changed on its first card, and by how much.
    fn counted(&self, cards: &[Sent]) -> (String, i32) {
        let counters = |state| {
            let o = self.first(state, cards);
            o.map(|o| o.counters.clone()).unwrap_or_default()
        };
        let (name, was, now) = changed(&counters(&self.before), &counters(&self.after));
        (name, now.saturating_sub(was))
    }

    /// The marker a line changed on its first card, and how long it lasts or lasted.
    fn marker(&self, cards: &[Sent]) -> (String, String) {
        let markers = |state| {
            let o = self.first(state, cards);
            o.map(cards::markers).unwrap_or_default()
        };
        let (was, now) = (markers(&self.before), markers(&self.after));
        let set = now.iter().find(|(name, long)| was.get(*name) != Some(long));
        if let Some((name, long)) = set {
            return (name.clone(), long.clone());
        }
        let gone = was.into_iter().find(|(name, _)| !now.contains_key(name));
        gone.unwrap_or_default()
    }

    /// The creature type a line gave or took off its first card.
    fn creature_type(&self, cards: &[Sent]) -> String {
        let types = |state| {
            let o = self.first(state, cards);
            o.map(cards::creature_types).unwrap_or_default()
        };
        let (was, now) = (types(&self.before), types(&self.after));
        let added = now.iter().find(|(key, _)| !was.contains_key(*key));
        let gone = || was.iter().find(|(key, _)| !now.contains_key(*key));
        added
            .or_else(gone)
            .map(|(_, name)| name.clone())
            .unwrap_or_default()
    }

    /// The player a line is about, and a number of theirs before and after it.
    fn target(&self, number: impl Fn(&Player) -> i32) -> (Seat, [i32; 2]) {
        let seat = self.event.player().unwrap_or(self.seat);
        let of = |state: &State| state.players.get(&seat).map_or(0, &number);
        (seat, [of(&self.before), of(&self.after)])
    }

    fn name(&self, seat: Seat) -> String {
        let player = self.after.players.get(&seat);
        player.map_or_else(String::new, |p| p.name.clone())
    }

    /// Whose something is, said to this seat.
    fn whose(&self, seat: Seat) -> String {
        if seat == self.seat {
            "your".into()
        } else if Some(seat) == self.event.by() {
            "their".into()
        } else {
            format!("{}'s", self.name(seat))
        }
    }

    /// The id a card had before, for one known by the id it has after.
    fn came(&self, id: ObjectId) -> Sent {
        if self.before.objects.contains_key(&id) {
            return (id, Some(id));
        }
        let links = self.after.objects.get(&id).map(|o| &o.links);
        let was = links.into_iter().flatten().find_map(|l| match l.to {
            Target::Object(was) if l.name == "was" => Some(was),
            _ => None,
        });
        (was.unwrap_or(id), Some(id))
    }

    /// The card's name if this seat sees it after the line, or saw it before and saw it go.
    fn card(&self, (was, now): Sent) -> Option<String> {
        let lost: Lost = read(self.event, LOST).unwrap_or_default();
        let followed = !lost
            .iter()
            .any(|(seat, ids)| *seat == self.seat && now.is_some_and(|id| ids.contains(&id)));
        let known = |o: &&Object| sees(&o.card_known, self.seat) && sees(&o.seen, self.seat);
        let after = now.and_then(|id| self.after.objects.get(&id));
        let before = self.before.objects.get(&was).filter(|_| followed);
        let o = after.filter(known).or(before.filter(known))?;
        let name = match o.facts.get(PRINTED) {
            Some(printed) if o.name().is_empty() => printed.value["name"].as_str()?,
            // Of a card with two spells, the one it is now; a copy or an ability has its own name.
            _ if o.kind != "card" || cards::back_face(o) && cards::one_sided(o) => &o.looks.name,
            _ => o.name(),
        };
        (!name.is_empty()).then(|| name.to_string())
    }

    /// The cards by name after a colon, or nothing if the seat knows none of them.
    fn named(&self, cards: &[Sent]) -> String {
        let names: Vec<_> = cards.iter().map(|card| self.card(*card)).collect();
        if names.iter().all(Option::is_none) {
            return String::new();
        }
        format!(": {}", list(names))
    }

    /// Where each card went, those that went to one place together.
    fn moves(&self, cards: &[Sent], library: &str) -> String {
        let mut places: Vec<(String, Vec<Option<String>>)> = Vec::new();
        for card in cards {
            let to = self.destination(card.1, cards, library);
            let name = self.card(*card);
            match places.iter_mut().find(|(place, _)| *place == to) {
                Some((_, names)) => names.push(name),
                None => places.push((to, vec![name])),
            }
        }
        if places.is_empty() {
            return "no cards".into();
        }
        let places = places.into_iter();
        let places: Vec<_> = places
            .map(|(to, names)| format!("{} {to}", list(names)))
            .collect();
        places.join(", and ")
    }

    fn destination(&self, now: Option<ObjectId>, cards: &[Sent], library: &str) -> String {
        let Some((id, o)) = now.and_then(|id| Some((id, self.after.objects.get(&id)?))) else {
            return "off the table".into();
        };
        let owner = self.whose(o.owner);
        match o.zone {
            ZoneKind::Library => {
                let pile = stack_of(&self.after, o.zone, o.controller);
                let at = pile.iter().position(|other| *other == id).unwrap_or(0);
                let ours = |other: &ObjectId| cards.iter().any(|(_, now)| *now == Some(*other));
                if pile[at + 1..].iter().all(ours) {
                    format!("to the top of {owner} library{library}")
                } else if pile[..at].iter().all(ours) {
                    format!("to the bottom of {owner} library{library}")
                } else {
                    format!("into {owner} library")
                }
            }
            ZoneKind::Hand => format!("to {owner} hand"),
            ZoneKind::Graveyard => format!("to {owner} graveyard"),
            ZoneKind::Command => format!("to {owner} command zone"),
            ZoneKind::Exile => "to exile".into(),
            ZoneKind::Stack => "to the stack".into(),
            ZoneKind::Outside => "out of the game".into(),
            ZoneKind::Battlefield if Some(o.controller) == self.event.by() => {
                "onto the battlefield".into()
            }
            ZoneKind::Battlefield => {
                let whose = self.whose(o.controller);
                format!("onto {whose} side of the battlefield")
            }
        }
    }
}

/// The first counter that differs, and what it was and is.
fn changed(was: &BTreeMap<String, i32>, now: &BTreeMap<String, i32>) -> (String, i32, i32) {
    let of = |map: &BTreeMap<String, i32>, name| map.get(name).copied().unwrap_or(0);
    let mut names = was.keys().chain(now.keys());
    let name = names.find(|name| of(was, *name) != of(now, *name));
    name.map_or_else(Default::default, |name| {
        (name.clone(), of(was, name), of(now, name))
    })
}

fn count(n: usize) -> String {
    if n == 1 {
        "a card".into()
    } else {
        format!("{n} cards")
    }
}

/// The names known, then how many cards are not.
fn list(names: Vec<Option<String>>) -> String {
    let unknown = names.iter().filter(|name| name.is_none()).count();
    let mut all: Vec<String> = names.into_iter().flatten().collect();
    if unknown > 0 || all.is_empty() {
        all.push(count(unknown));
    }
    let last = all.pop().unwrap_or_default();
    if all.is_empty() {
        last
    } else {
        format!("{} and {last}", all.join(", "))
    }
}
