//! What the server sent a browser, read off the wire, and the search of it for cards that seat did
//! not know at that moment.

use std::collections::{BTreeSet, HashSet};

use play::protocol::ServerMsg;
use record::{Known, Line, Object, ObjectId, Seat, State, Target, View, What};
use serde_json::Value;

/// One thing the server wrote to a browser.
#[derive(Clone, Debug)]
pub enum Told {
    /// An answer to an HTTP request, headers and all.
    Http(String),
    /// One WebSocket message.
    Frame(String),
}

/// The messages in what the server wrote on one connection. What a cut connection left unfinished is
/// searched as it stands.
pub fn messages(mut wrote: &[u8]) -> Vec<Told> {
    let mut told = Vec::new();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    while !wrote.is_empty() {
        let Some(end) = wrote.windows(4).position(|w| w == b"\r\n\r\n") else {
            told.push(Told::Http(text(wrote)));
            break;
        };
        let head = text(&wrote[..end]).to_ascii_lowercase();
        if head.starts_with("http/1.1 101") {
            told.push(Told::Http(text(&wrote[..end])));
            frames(&wrote[end + 4..], &mut told);
            break;
        }
        assert!(!head.contains("transfer-encoding"), "chunked: {head}");
        let length = head.lines().find_map(|l| l.strip_prefix("content-length:"));
        let length: usize = length.map_or(0, |n| n.trim().parse().unwrap());
        let all = wrote.len().min(end + 4 + length);
        told.push(Told::Http(text(&wrote[..all])));
        wrote = &wrote[all..];
    }
    told
}

/// A server's frames, which are not masked.
fn frames(mut wrote: &[u8], told: &mut Vec<Told>) {
    while wrote.len() >= 2 {
        let (kind, short) = (wrote[0] & 0x0f, usize::from(wrote[1] & 0x7f));
        assert_eq!(wrote[0] & 0x80, 0x80, "a message in pieces");
        assert_eq!(wrote[1] & 0x80, 0, "a masked frame from a server");
        let (start, length) = match short {
            126 if wrote.len() >= 4 => (4, usize::from(u16::from_be_bytes([wrote[2], wrote[3]]))),
            127 if wrote.len() >= 10 => {
                let length = u64::from_be_bytes(wrote[2..10].try_into().unwrap());
                (10, usize::try_from(length).unwrap())
            }
            126 | 127 => break,
            short => (2, short),
        };
        let all = wrote.len().min(start + length);
        // Text, and not a close or a ping.
        if kind == 1 {
            let payload = String::from_utf8_lossy(&wrote[start..all]).into_owned();
            told.push(Told::Frame(payload));
        }
        wrote = &wrote[all..];
    }
}

/// `answer` without the handshake's `sec-websocket-accept`. Its value is computed from the
/// browser's random key, so it can hold any short name by chance.
fn without_accept(answer: &str) -> String {
    let (head, body) = answer.split_at(answer.find("\r\n\r\n").unwrap_or(answer.len()));
    let head: Vec<&str> = head
        .split("\r\n")
        .filter(|line| {
            let name = line.split_once(':').map_or("", |(name, _)| name);
            !name.eq_ignore_ascii_case("sec-websocket-accept")
        })
        .collect();
    head.join("\r\n") + body
}

fn sees(known: &Known, seat: Seat) -> bool {
    match known {
        Known::All => true,
        Known::Only(seats) => seats.contains(&seat),
    }
}

/// The names and pictures that say which card `o` is.
fn identity(o: &Object) -> Vec<String> {
    let mut found = vec![o.looks.name.clone()];
    found.extend(o.card.iter().map(|c| c.name.clone()));
    for fact in ["printed", "other_face", "back_face"] {
        let name = o.facts.get(fact).and_then(|f| f.value["name"].as_str());
        found.extend(name.map(str::to_string));
    }
    if let Some(pictures) = o.facts.get("pictures").and_then(|f| f.value.as_object()) {
        found.extend(
            pictures
                .values()
                .filter_map(Value::as_str)
                .map(str::to_string),
        );
    }
    found.retain(|n| !n.is_empty());
    found
}

/// The game as its record has it.
pub struct Truth {
    /// The state after each line, by its number.
    states: Vec<State>,
    /// Every name and picture of a card the game was dealt, longest first.
    cards: Vec<String>,
}

impl Truth {
    pub fn new(lines: &[Line]) -> Self {
        let mut state = State::default();
        let states: Vec<State> = lines
            .iter()
            .map(|line| {
                match &line.what {
                    What::State(whole) => state = (**whole).clone(),
                    What::Event(event) => event.sets.iter().for_each(|set| state.apply(set)),
                    _ => {}
                }
                state.clone()
            })
            .collect();
        let dealt = states.iter().find(|s| !s.objects.is_empty());
        let mut cards: Vec<String> = dealt
            .into_iter()
            .flat_map(|s| s.objects.values())
            .flat_map(identity)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        cards.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        Self { states, cards }
    }

    pub fn states(&self) -> &[State] {
        &self.states
    }

    fn at(&self, seq: u64) -> Result<&State, String> {
        let at = usize::try_from(seq).ok().and_then(|n| self.states.get(n));
        at.ok_or_else(|| format!("no line {seq}"))
    }

    /// Fails if `text` names a card that `seat` can't know from any of `moments`, or from `also`.
    fn names(
        &self,
        seat: Seat,
        text: &str,
        moments: &[&State],
        also: &BTreeSet<String>,
    ) -> Result<(), String> {
        let mut known = also.clone();
        for state in moments {
            for o in state.objects.values() {
                // Everyone knows the commanders, and a basic land is named as its type.
                if o.facts.contains_key("commander")
                    || (sees(&o.seen, seat) && sees(&o.card_known, seat))
                {
                    known.extend(identity(o));
                }
                if sees(&o.seen, seat) {
                    known.extend(o.looks.types.iter().cloned());
                    known.extend((!o.looks.name.is_empty()).then(|| o.looks.name.clone()));
                }
            }
        }
        let mut rest = text.to_string();
        for card in &self.cards {
            if rest.contains(card.as_str()) {
                if !known.contains(card) {
                    return Err(format!("seat {seat} is told {card}: {text}"));
                }
                rest = rest.replace(card.as_str(), "");
            }
        }
        Ok(())
    }

    /// Every id is of a card `seat` saw at one of `moments`.
    fn ids(
        &self,
        seat: Seat,
        ids: impl IntoIterator<Item = ObjectId>,
        moments: &[&State],
    ) -> Result<(), String> {
        for id in ids {
            let saw = |s: &&State| s.objects.get(&id).is_some_and(|o| sees(&o.seen, seat));
            if !moments.iter().any(saw) {
                return Err(format!("seat {seat} is told of object {id}"));
            }
        }
        Ok(())
    }

    /// Every object shown, with its place, looks and facts, is as `seat` may know it at `now`.
    fn objects<'a>(
        &self,
        seat: Seat,
        objects: impl IntoIterator<Item = (&'a ObjectId, &'a Object)>,
        now: &State,
    ) -> Result<(), String> {
        for (id, o) in objects {
            let wrong = |what: &str| Err(format!("seat {seat} is told {what} of object {id}"));
            let Some(real) = now.objects.get(id).filter(|r| sees(&r.seen, seat)) else {
                return wrong("something");
            };
            if o.card.is_some() && (!sees(&real.card_known, seat) || o.card != real.card) {
                return wrong("which card is");
            }
            if (o.zone, o.place) != (real.zone, real.place) || o.looks != real.looks {
                return wrong("the place or looks");
            }
            let may = |name: &String| real.facts.get(name).is_some_and(|f| sees(&f.known, seat));
            if !o.facts.keys().all(may) {
                return wrong("a hidden fact");
            }
            let links = o.links.iter().filter_map(|l| match l.to {
                Target::Object(to) => Some(to),
                Target::Player(_) => None,
            });
            self.ids(seat, links, &[now])?;
        }
        Ok(())
    }

    fn view(&self, seat: Seat, view: &View, now: &State) -> Result<(), String> {
        assert_eq!(view.you, seat, "another seat's view");
        self.objects(seat, &view.objects, now)
    }

    /// Searches one thing sent to `seat`. `unchanging` is what everyone is sent whatever the game.
    pub fn search(
        &self,
        seat: Seat,
        told: &Told,
        unchanging: &BTreeSet<String>,
    ) -> Result<(), String> {
        let none = BTreeSet::new();
        let frame = match told {
            // The lobby's answers name no card but the seat's own commander.
            Told::Http(answer) => {
                let answer = &without_accept(answer);
                let body = answer.split_once("\r\n\r\n").map_or("", |(_, body)| body);
                if unchanging.contains(body) {
                    return Ok(());
                }
                return self.names(seat, answer, &[], &self.commander(seat));
            }
            Told::Frame(frame) => frame,
        };
        let message: ServerMsg =
            serde_json::from_str(frame).map_err(|e| format!("{e}: {frame}"))?;
        match message {
            ServerMsg::Lobby { .. } => self.names(seat, frame, &[], &self.commander(seat)),
            ServerMsg::Snapshot { seq, view, log, .. } => {
                let now = self.at(seq)?;
                self.view(seat, &view, now)?;
                // Each line of the log may name what was known as it was made.
                for entry in &log {
                    let moments = [self.at(entry.seq - 1)?, self.at(entry.seq)?];
                    self.names(seat, &entry.text, &moments, &none)?;
                    self.ids(seat, entry.cards.iter().copied(), &[now])?;
                }
                let mut rest: Value = serde_json::from_str(frame).map_err(|e| e.to_string())?;
                rest["log"] = Value::Null;
                self.names(seat, &rest.to_string(), &[now], &self.own(seat, now))
            }
            ServerMsg::Update {
                seq,
                delta,
                log,
                moves,
                pointed,
                shown,
                ..
            } => {
                let (before, now) = (self.at(log.seq - 1)?, self.at(seq)?);
                let both = [before, now];
                self.objects(seat, &delta.objects, now)?;
                self.ids(seat, delta.gone.iter().copied(), &[before])?;
                self.ids(seat, moves.iter().filter_map(|m| m.from_id), &[before])?;
                self.ids(seat, moves.iter().filter_map(|m| m.to_id), &[now])?;
                self.ids(seat, log.cards.iter().copied(), &both)?;
                if let Some(pointed) = pointed {
                    let at = match pointed.to {
                        Target::Object(at) => Some(at),
                        Target::Player(_) => None,
                    };
                    self.ids(seat, [pointed.from].into_iter().chain(at), &[now])?;
                }
                if let Some(shown) = shown {
                    self.ids(seat, shown.cards, &[now])?;
                }
                self.names(seat, frame, &both, &self.own(seat, now))
            }
            ServerMsg::Reply { seq, view, .. } => {
                let Some((seq, view)) = seq.zip(view) else {
                    return self.names(seat, frame, &[], &none);
                };
                let now = self.at(seq)?;
                self.view(seat, &view, now)?;
                self.names(seat, frame, &[now], &self.own(seat, now))
            }
            ServerMsg::UndoInfo { line, .. } => match line {
                Some(line) => {
                    let moments = [self.at(line - 1)?, self.at(line)?];
                    self.names(seat, frame, &moments, &none)
                }
                None => self.names(seat, frame, &[], &none),
            },
            ServerMsg::Ended { .. }
            | ServerMsg::Away { .. }
            | ServerMsg::Removed
            | ServerMsg::Ping => self.names(seat, frame, &[], &none),
        }
    }

    /// The commander's name and pictures, which are `seat`'s to know before the game begins.
    fn commander(&self, seat: Seat) -> BTreeSet<String> {
        let dealt = self.states.iter().find(|s| !s.objects.is_empty());
        dealt
            .into_iter()
            .flat_map(|s| s.objects.values())
            .filter(|o| o.owner == seat && o.facts.contains_key("commander"))
            .flat_map(identity)
            .collect()
    }

    /// What `seat` is told of its own deck's tokens.
    fn own(&self, seat: Seat, now: &State) -> BTreeSet<String> {
        let tokens = now.players.get(&seat).and_then(|p| p.facts.get("tokens"));
        let tokens = tokens.and_then(|f| f.value.as_array());
        let names = tokens.into_iter().flatten();
        names
            .filter_map(|t| t["looks"]["name"].as_str().map(str::to_string))
            .collect()
    }

    /// The search must fail on each of these, made of something `seat` was really sent.
    pub fn assert_finds_a_leak(&self, seat: Seat, told: &[Told], unchanging: &BTreeSet<String>) {
        // The latest update with a card in another player's library or hand, whose name no card
        // this seat sees shares. Players who are out took theirs with them, so it is not the last.
        let (frame, id, hidden) = told
            .iter()
            .rev()
            .find_map(|t| {
                let Told::Frame(frame) = t else { return None };
                let frame: Value = serde_json::from_str(frame).unwrap();
                let seq = frame["seq"]
                    .as_u64()
                    .filter(|_| frame["type"] == "update")?;
                let now = self.at(seq).unwrap();
                let seen: BTreeSet<String> = now
                    .objects
                    .values()
                    .filter(|o| sees(&o.seen, seat) || o.facts.contains_key("commander"))
                    .flat_map(identity)
                    .collect();
                let (id, hidden) = now.objects.iter().find(|(_, o)| {
                    !sees(&o.seen, seat) && o.owner != seat && !seen.contains(&o.looks.name)
                })?;
                Some((frame, id, hidden))
            })
            .expect("nothing was ever hidden from this seat");

        let mut named = frame.clone();
        named["log"]["text"] = Value::from(format!("saw {}", hidden.looks.name));
        let mut moved = frame.clone();
        moved["moves"] = serde_json::json!([{ "to_id": id,
            "from": { "zone": "library", "seat": hidden.owner },
            "to": { "zone": "hand", "seat": hidden.owner } }]);
        let mut sent = frame.clone();
        sent["delta"]["objects"][id.to_string()] = serde_json::to_value(hidden).unwrap();
        for leaked in [named, moved, sent] {
            let told = Told::Frame(leaked.to_string());
            assert!(
                self.search(seat, &told, unchanging).is_err(),
                "the search let through {leaked}"
            );
        }
    }
}

#[test]
fn only_the_handshakes_accept_value_is_not_searched() {
    let truth = Truth {
        states: Vec::new(),
        cards: vec!["Hex".to_string()],
    };
    let search = |told| truth.search(0, &told, &BTreeSet::new());
    let handshake = |more: &str| {
        Told::Http(format!(
            "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\n\
             sec-websocket-accept: dbomHcHex4+1Z08lqVJtFAru2BE=\r\n{more}"
        ))
    };
    assert_eq!(search(handshake("cache-control: no-store")), Ok(()));
    let found = |told| search(told).is_err_and(|e| e.starts_with("seat 0 is told Hex"));
    assert!(found(handshake("x-card: Hex")));
    let frame = r#"{"type":"ended","seq":1,"how":"Hex","by":{"seat":0,"name":"Ann"}}"#;
    assert!(found(Told::Frame(frame.to_string())));
}
