//! A line in words, as one seat may read it. It is worked out from the lines up to that one, so the
//! words for an old line never change. A card the seat does not know is "a card"; no id is given,
//! and no place in a library but its top and bottom.

use record::{Event, Object, ObjectId, Seat, Seq, State, What, ZoneKind};

use crate::forget::Lost;
use crate::moves::{PRINTED, stack_of};
use crate::undo::MOVED;
use crate::{CARDS, LOST, SHOWN, Table, read, sees};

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
            other => format!("{who}: {other}"),
        }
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
            record::Target::Object(was) if l.name == "was" => Some(was),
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
