//! The record of a game of Magic, whichever engine or table it was played at.
//!
//! It says what the game looked like, what happened and what was chosen, never what a card means:
//! results are written down, so a card nobody has seen needs nothing new here. What a new mechanic
//! adds to a card, a player or the game is a [`Fact`], an open-ended name and value.
//!
//! A record is a list of [`Line`]s. The state at any line is the last [`State`] before it with every
//! [`Set`] since applied, and what one player may see of it is [`State::seen_by`].

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Raised when a reader of the last version could misread this one. A new fact, event or kind of
/// choice does not raise it.
pub const VERSION: u32 = 1;

/// A player's place in turn order, from 0.
pub type Seat = u8;
/// An object for as long as it is that object: a card that changes zones is a new one, linked `was`.
pub type ObjectId = u64;
/// A line's place in the record. Notes and answers point at lines by it.
pub type Seq = u64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Line {
    pub seq: Seq,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Header(Header),
    /// The rules text of cards not met before, by the id that [`Card`] uses.
    Cards {
        texts: BTreeMap<String, String>,
    },
    /// The whole state, at the start and wherever a reader may want to begin.
    State(Box<State>),
    Event(Event),
    Choice(Choice),
    Answer(Answer),
    Note(Note),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Header {
    pub version: u32,
    /// What played the game or wrote it down, such as an engine and its build.
    pub source: String,
    pub format: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: Facts,
}

/// Who knows something.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Known {
    #[default]
    All,
    /// Only these players; with none, nobody.
    Only(BTreeSet<Seat>),
}

impl Known {
    fn to(&self, seat: Seat) -> bool {
        match self {
            Known::All => true,
            Known::Only(seats) => seats.contains(&seat),
        }
    }

    fn is_all(&self) -> bool {
        *self == Known::All
    }
}

/// Anything the fixed parts have no place for: `speed` 3, `ring_bearer` true, `chosen_type` "Elf".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fact {
    pub value: Value,
    #[serde(default, skip_serializing_if = "Known::is_all")]
    pub known: Known,
}

pub type Facts = BTreeMap<String, Fact>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Card {
    /// The oracle id, or whatever names the card for the source.
    pub id: String,
    pub name: String,
}

/// What an object is now, with every effect counted in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Looks {
    pub name: String,
    pub mana_cost: String,
    pub colors: BTreeSet<String>,
    /// Supertypes, types and subtypes, in the order of a type line.
    pub types: Vec<String>,
    /// Text, for the values that are not numbers.
    pub power: Option<String>,
    pub toughness: Option<String>,
    /// Every ability it has now, keywords included.
    pub abilities: Vec<String>,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ZoneKind {
    Library,
    Hand,
    Battlefield,
    Graveyard,
    Stack,
    Exile,
    Command,
    /// Outside the game.
    Outside,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Object(ObjectId),
    Player(Seat),
}

/// A tie to something else: `attached_to`, `attacks`, `blocks`, `targets`, `copy_of`, `exiled_by`,
/// `source`, `was`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Link {
    pub name: String,
    pub to: Target,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Object {
    /// `card`, `token`, `copy`, `ability` or `emblem`.
    pub kind: String,
    pub owner: Seat,
    pub controller: Seat,
    pub zone: ZoneKind,
    /// Its place in its zone, from 0 at the bottom, so that a draw moves no other card.
    pub place: u32,
    /// Who sees the object as it looks now.
    #[serde(default)]
    pub seen: Known,
    pub looks: Looks,
    /// The card that it is, which a face-down one keeps from some players.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Card>,
    #[serde(default)]
    pub card_known: Known,
    #[serde(default)]
    pub tapped: bool,
    #[serde(default)]
    pub damage: i32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub counters: BTreeMap<String, i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: Facts,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Player {
    pub name: String,
    pub life: i32,
    #[serde(default)]
    pub out: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub counters: BTreeMap<String, i32>,
    /// Unspent mana by kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mana: BTreeMap<String, i32>,
    /// Commander damage, extra lands, monarch and the like.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: Facts,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Moment {
    pub turn: u32,
    /// Whose turn it is.
    pub active: Option<Seat>,
    pub step: String,
    pub priority: Option<Seat>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct State {
    pub moment: Moment,
    pub players: BTreeMap<Seat, Player>,
    pub objects: BTreeMap<ObjectId, Object>,
    /// Day or night, effects waiting to happen and the like.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: Facts,
}

/// One thing's new state. Whole things, so a reader needs no rules to apply it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Set {
    Moment(Moment),
    Player {
        seat: Seat,
        now: Player,
    },
    Object {
        id: ObjectId,
        now: Box<Object>,
    },
    Gone(ObjectId),
    /// No value takes the fact away.
    Fact {
        name: String,
        now: Option<Fact>,
    },
}

/// Something that happened. `name` and `because` are for the reader; `sets` is what it did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    /// `cast`, `resolve`, `move`, `damage`, `life`, `draw`, `die_roll`, or a name of its own.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<Target>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: Facts,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<Set>,
}

/// The game asks a player something. What was answered is a later line, so reading up to here gives
/// nothing away.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
    pub who: Seat,
    /// `priority`, `attack`, `block`, `target`, `mode`, `mulligan`, `pay`, `order`, or a name of its own.
    pub kind: String,
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<Target>,
    pub options: Vec<Choosable>,
    /// Whether `options` holds everything that was legal.
    pub complete: bool,
    /// How many may be chosen.
    pub least: u32,
    pub most: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Choosable {
    pub id: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub about: Vec<Target>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    pub choice: Seq,
    /// Options by id, in the order chosen.
    pub picked: Vec<u32>,
    /// What an option leaves open: a number, how damage is divided.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: Facts,
}

/// What someone thinks about a line, and no part of the game: an AI's scores, a reviewer's, an error.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Note {
    pub about: Seq,
    pub by: String,
    pub kind: String,
    pub body: Value,
}

impl State {
    pub fn apply(&mut self, set: &Set) {
        match set {
            Set::Moment(now) => self.moment = now.clone(),
            Set::Player { seat, now } => {
                self.players.insert(*seat, now.clone());
            }
            Set::Object { id, now } => {
                self.objects.insert(*id, (**now).clone());
            }
            Set::Gone(id) => {
                self.objects.remove(id);
            }
            Set::Fact { name, now } => {
                match now {
                    Some(fact) => self.facts.insert(name.clone(), fact.clone()),
                    None => self.facts.remove(name),
                };
            }
        }
    }

    /// The changes that make this state into `next`, whatever caused them.
    pub fn until(&self, next: &State) -> Vec<Set> {
        let mut sets = Vec::new();
        if self.moment != next.moment {
            sets.push(Set::Moment(next.moment.clone()));
        }
        for (seat, now) in &next.players {
            if self.players.get(seat) != Some(now) {
                let (seat, now) = (*seat, now.clone());
                sets.push(Set::Player { seat, now });
            }
        }
        let gone = self
            .objects
            .keys()
            .filter(|id| !next.objects.contains_key(id));
        sets.extend(gone.map(|id| Set::Gone(*id)));
        for (id, now) in &next.objects {
            if self.objects.get(id) != Some(now) {
                let (id, now) = (*id, Box::new(now.clone()));
                sets.push(Set::Object { id, now });
            }
        }
        let names: BTreeSet<_> = self.facts.keys().chain(next.facts.keys()).collect();
        for name in names {
            let now = next.facts.get(name);
            if self.facts.get(name) != now {
                let (name, now) = (name.clone(), now.cloned());
                sets.push(Set::Fact { name, now });
            }
        }
        sets
    }

    /// The state just before line `seq`.
    pub fn at(lines: &[Line], seq: Seq) -> Option<State> {
        let mut state = None::<State>;
        for line in lines.iter().take_while(|l| l.seq < seq) {
            match (&line.what, &mut state) {
                (What::State(whole), _) => state = Some((**whole).clone()),
                (What::Event(event), Some(state)) => event.sets.iter().for_each(|s| state.apply(s)),
                _ => {}
            }
        }
        state
    }

    /// What one player may see. It starts empty and takes only what that player is said to know, so
    /// what was forgotten is missing and not given away.
    pub fn seen_by(&self, seat: Seat) -> View {
        let mut view = View {
            you: seat,
            moment: self.moment.clone(),
            players: self.players.clone(),
            objects: BTreeMap::new(),
            unseen: Vec::new(),
            facts: known(&self.facts, seat),
        };
        for player in view.players.values_mut() {
            player.facts = known(&player.facts, seat);
        }
        let mut unseen: BTreeMap<(ZoneKind, Seat), u32> = BTreeMap::new();
        for (id, o) in &self.objects {
            if !o.seen.to(seat) {
                *unseen.entry((o.zone, o.owner)).or_default() += 1;
                continue;
            }
            let shown = |to: &Target| match to {
                Target::Player(_) => true,
                Target::Object(id) => self.objects.get(id).is_some_and(|o| o.seen.to(seat)),
            };
            let seen = Object {
                kind: o.kind.clone(),
                owner: o.owner,
                controller: o.controller,
                zone: o.zone,
                place: o.place,
                // Who else knows is not for this player to learn from the record.
                seen: Known::All,
                looks: o.looks.clone(),
                card: o.card.clone().filter(|_| o.card_known.to(seat)),
                card_known: Known::All,
                tapped: o.tapped,
                damage: o.damage,
                counters: o.counters.clone(),
                links: o.links.iter().filter(|l| shown(&l.to)).cloned().collect(),
                facts: known(&o.facts, seat),
            };
            view.objects.insert(*id, seen);
        }
        let unseen = unseen.into_iter();
        view.unseen = unseen
            .map(|((zone, owner), count)| Unseen { zone, owner, count })
            .collect();
        view
    }
}

/// The facts this player knows.
pub fn known(facts: &Facts, seat: Seat) -> Facts {
    let mine = facts.iter().filter(|(_, f)| f.known.to(seat));
    mine.map(|(name, f)| {
        let (value, known) = (f.value.clone(), Known::All);
        (name.clone(), Fact { value, known })
    })
    .collect()
}

/// The game as one player sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct View {
    pub you: Seat,
    pub moment: Moment,
    pub players: BTreeMap<Seat, Player>,
    pub objects: BTreeMap<ObjectId, Object>,
    /// Cards this player knows only the number of.
    pub unseen: Vec<Unseen>,
    pub facts: Facts,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Unseen {
    pub zone: ZoneKind,
    pub owner: Seat,
    pub count: u32,
}

/// What a record's file is called, for game `i` of a run.
pub fn file(run: &Path, i: u64) -> PathBuf {
    run.join(format!("{i:05}.game.gz"))
}

/// Reads a record. A game that was stopped can end in the middle of a line, or of the compression.
pub fn load(path: &Path) -> Result<Vec<Line>, String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut text = Vec::new();
    let mut zip = flate2::read::GzDecoder::new(std::fs::File::open(path).map_err(err)?);
    match zip.read_to_end(&mut text) {
        Err(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => return Err(err(e)),
        _ => {}
    }
    let mut lines = Vec::new();
    for (i, line) in text.split_inclusive(|b| *b == b'\n').enumerate() {
        match serde_json::from_slice::<Line>(line) {
            Ok(Line {
                what: What::Header(h),
                ..
            }) if h.version > VERSION => {
                return Err(format!(
                    "{}: version {} is newer than this program",
                    path.display(),
                    h.version
                ));
            }
            Ok(read) if read.seq == i as Seq => lines.push(read),
            Ok(read) => return Err(format!("line {i} is numbered {}", read.seq)),
            Err(_) if !line.ends_with(b"\n") => break,
            Err(e) => {
                let start: String = String::from_utf8_lossy(line).chars().take(300).collect();
                return Err(format!("{}: line {i}: {e}: {start}", path.display()));
            }
        }
    }
    Ok(lines)
}

/// Gives a game that was stopped from outside its last line, so that every record says how it ended.
pub fn close(path: &Path, how: &str) -> Result<(), String> {
    let mut lines = if path.exists() {
        load(path)?
    } else {
        Vec::new()
    };
    if ending(&lines).is_some() {
        return Ok(());
    }
    let how = Fact {
        value: how.into(),
        known: Known::All,
    };
    let end = Event {
        name: "end".into(),
        because: None,
        to: Vec::new(),
        amount: None,
        facts: [("how".to_string(), how)].into(),
        sets: Vec::new(),
    };
    lines.push(Line {
        seq: lines.len() as Seq,
        what: What::Event(end),
    });
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut zip = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    for line in &lines {
        let text = serde_json::to_string(line).map_err(|e| e.to_string())?;
        writeln!(zip, "{text}").map_err(|e| e.to_string())?;
    }
    zip.finish().map(drop).map_err(|e| e.to_string())
}

/// The facts of the line that says how the game ended.
pub fn ending(lines: &[Line]) -> Option<&Facts> {
    lines.iter().rev().take(5).find_map(|l| match &l.what {
        What::Event(e) if e.name == "end" => Some(&e.facts),
        _ => None,
    })
}

/// A game being gone through, line by line.
#[derive(Default)]
pub struct Walk {
    /// The game after the line at hand.
    pub state: State,
    /// Every object there was, as it last was.
    pub gone: BTreeMap<ObjectId, Object>,
}

impl Walk {
    pub fn object(&self, id: ObjectId) -> Option<&Object> {
        self.state.objects.get(&id).or_else(|| self.gone.get(&id))
    }

    fn step(&mut self, line: &Line) {
        match &line.what {
            What::State(whole) => self.state = (**whole).clone(),
            What::Event(event) => {
                for set in &event.sets {
                    if let Set::Gone(id) = set {
                        self.gone
                            .extend(self.state.objects.remove(id).map(|o| (*id, o)));
                    }
                    self.state.apply(set);
                }
            }
            _ => {}
        }
    }
}

/// Goes through a game, showing each line with the game as it then is.
pub fn walk<'a>(lines: &'a [Line], mut see: impl FnMut(&Walk, &'a Line)) {
    let mut walk = Walk::default();
    for line in lines {
        walk.step(line);
        see(&walk, line);
    }
}

/// The whole game as each turn began, by turn.
pub fn turns(lines: &[Line]) -> BTreeMap<u32, &State> {
    let mut found = BTreeMap::new();
    for line in lines {
        if let What::State(state) = &line.what {
            found.entry(state.moment.turn).or_insert(&**state);
        }
    }
    found
}

impl Object {
    pub fn is(&self, kind: &str) -> bool {
        self.looks.types.iter().any(|t| t == kind)
    }

    /// The name on the card, or what it looks like when there is none.
    pub fn name(&self) -> &str {
        self.card.as_ref().map_or(&self.looks.name, |c| &c.name)
    }

    /// The power of a creature.
    pub fn power(&self) -> Option<i64> {
        let power = self.looks.power.as_ref().filter(|_| self.is("Creature"))?;
        Some(power.parse().unwrap_or(0))
    }
}

impl State {
    /// What a player has in a zone.
    pub fn zone(&self, seat: Seat, zone: ZoneKind) -> impl Iterator<Item = &Object> {
        let all = self.objects.values();
        all.filter(move |o| o.zone == zone && o.controller == seat)
    }

    /// The power of all of a player's creatures.
    pub fn army(&self, seat: Seat) -> i64 {
        self.zone(seat, ZoneKind::Battlefield)
            .filter_map(Object::power)
            .sum()
    }
}

impl Event {
    /// The player who did it, where an event says so.
    pub fn by(&self) -> Option<Seat> {
        self.facts.get("by")?.value.as_u64().map(|s| s as Seat)
    }

    /// The first player it happened to.
    pub fn player(&self) -> Option<Seat> {
        self.to.iter().find_map(|t| match t {
            Target::Player(seat) => Some(*seat),
            Target::Object(_) => None,
        })
    }

    pub fn source(&self) -> Option<ObjectId> {
        source(self.because.as_ref())
    }
}

impl Choice {
    pub fn source(&self) -> Option<ObjectId> {
        source(self.because.as_ref())
    }

    /// Whether the answer to a yes or no was yes; none for other questions.
    pub fn yes(&self, answer: &Answer) -> Option<bool> {
        let texts: Vec<_> = self.options.iter().map(|o| o.text.as_str()).collect();
        (texts == ["no", "yes"]).then(|| answer.picked == [1])
    }
}

fn source(because: Option<&Target>) -> Option<ObjectId> {
    match because {
        Some(Target::Object(id)) => Some(*id),
        _ => None,
    }
}

/// Builds the state from the changes alone and compares it with each whole state written down. Says how
/// many were compared, and where they first differ.
pub fn check(lines: &[Line]) -> Result<usize, String> {
    let (mut state, mut compared) = (None::<State>, 0);
    for line in lines {
        match (&line.what, &mut state) {
            (What::State(whole), None) => state = Some((**whole).clone()),
            (What::State(whole), Some(built)) => {
                let sets = built.until(whole);
                if let Some(first) = sets.first() {
                    let was = match first {
                        Set::Object { id, .. } | Set::Gone(id) => {
                            format!("{:?}", built.objects.get(id))
                        }
                        Set::Player { seat, .. } => format!("{:?}", built.players.get(seat)),
                        _ => String::new(),
                    };
                    return Err(format!(
                        "line {}: {} differ, first {first:?}\nwas {was}",
                        line.seq,
                        sets.len()
                    ));
                }
                compared += 1;
            }
            (What::Event(event), Some(built)) => event.sets.iter().for_each(|s| built.apply(s)),
            _ => {}
        }
    }
    Ok(compared)
}

/// Compares a state with Forge's own text of the table, which is read from the game by other code: life,
/// and each zone's cards by name, with what is tapped and the order of the libraries. False if there is
/// no text to compare with.
pub fn agrees(state: &State, table: &str) -> Result<bool, String> {
    if !table.starts_with("turn=") {
        return Ok(false);
    }
    let zones = [
        ("library", ZoneKind::Library),
        ("hand", ZoneKind::Hand),
        ("battlefield", ZoneKind::Battlefield),
        ("graveyard", ZoneKind::Graveyard),
        ("exile", ZoneKind::Exile),
    ];
    let get = |key: String| {
        table
            .lines()
            .find_map(|l| l.strip_prefix(&key)?.strip_prefix('='))
    };
    // Forge numbers the players who are still in.
    let left = state.players.iter().filter(|(_, p)| !p.out);
    for (i, (seat, player)) in left.enumerate() {
        let life = get(format!("p{i}life")).unwrap_or_default();
        if life != player.life.to_string() {
            return Err(format!(
                "turn {}: seat {seat} has {} life, Forge says {life}",
                state.moment.turn, player.life
            ));
        }
        for (name, zone) in zones {
            let text = get(format!("p{i}{name}")).unwrap_or_default();
            let mut theirs: Vec<_> = text
                .split(';')
                .filter(|c| !c.is_empty())
                .map(|c| {
                    let name = c.split('|').next().unwrap_or_default();
                    let token = name.starts_with("t:") || name.starts_with("T:");
                    (
                        if token { "token" } else { name }.to_string(),
                        c.contains("|Tapped"),
                    )
                })
                .collect();
            let mut ours: Vec<_> = state
                .objects
                .values()
                .filter(|o| {
                    o.zone == zone
                        && o.controller == *seat
                        && !["effect", "emblem"].contains(&o.kind.as_str())
                })
                .collect();
            ours.sort_by_key(|o| std::cmp::Reverse(o.place));
            let mut ours: Vec<_> = ours
                .iter()
                .map(|o| {
                    let name = if o.kind == "token" {
                        "token".into()
                    } else {
                        o.card
                            .as_ref()
                            .map_or(o.looks.name.clone(), |c| c.name.clone())
                    };
                    (name, o.tapped)
                })
                .collect();
            if zone != ZoneKind::Library {
                theirs.sort();
                ours.sort();
            }
            if theirs != ours {
                return Err(format!(
                    "turn {}: seat {seat} {name}: {ours:?}\nForge says {theirs:?}",
                    state.moment.turn
                ));
            }
        }
    }
    Ok(true)
}

/// Looks for hidden cards in what each player still in the game sees: a name that player can only have from
/// a card they do not know. Also counts the hidden cards, so that none of them is simply missing, and
/// sees to it that players know their own hands. Says how many views were looked at.
pub fn leaks(state: &State) -> Result<usize, String> {
    let mut views = 0;
    for (&seat, _) in state.players.iter().filter(|(_, p)| !p.out) {
        let view = state.seen_by(seat);
        let names = |o: &Object, card: bool| {
            let card = o.card.iter().filter(|_| card).map(|c| c.name.clone());
            card.chain([o.looks.name.clone()]).collect::<Vec<_>>()
        };
        let mut open: BTreeSet<_> = view.objects.values().flat_map(|o| names(o, true)).collect();
        // A basic land is named as its type, and everyone knows the commanders.
        open.extend(view.objects.values().flat_map(|o| o.looks.types.clone()));
        let commanders = state
            .objects
            .values()
            .filter(|o| o.facts.contains_key("commander"));
        open.extend(commanders.flat_map(|o| names(o, true)));
        let text = serde_json::to_string(&view).map_err(|e| e.to_string())?;
        for (id, o) in &state.objects {
            let hidden = match (o.seen.to(seat), o.card_known.to(seat)) {
                (false, _) => names(o, true),
                (true, false) => o.card.iter().map(|c| c.name.clone()).collect(),
                _ => continue,
            };
            for name in hidden
                .iter()
                .filter(|n| !n.is_empty() && !open.contains(*n))
            {
                if text.contains(&serde_json::to_string(name).unwrap_or_default()) {
                    return Err(format!(
                        "turn {}: seat {seat} is shown {name}, object {id}",
                        state.moment.turn
                    ));
                }
            }
            if !o.seen.to(seat) && o.zone == ZoneKind::Hand && o.controller == seat {
                return Err(format!(
                    "turn {}: seat {seat} does not see object {id} in hand",
                    state.moment.turn
                ));
            }
        }
        let unseen: u32 = view.unseen.iter().map(|u| u.count).sum();
        if unseen as usize + view.objects.len() != state.objects.len() {
            return Err(format!(
                "turn {}: seat {seat} misses objects",
                state.moment.turn
            ));
        }
        views += 1;
    }
    Ok(views)
}

/// The JSON Schema of a line, for those who write records in another language.
pub fn json_schema() -> String {
    let schema = schemars::schema_for!(Line);
    serde_json::to_string_pretty(&schema).unwrap_or_default() + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_game_keeps_what_was_written_and_gets_an_end() {
        let path =
            std::env::temp_dir().join(format!("clab-stopped-{}.game.gz", std::process::id()));
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        for seq in 0..3 {
            let note = json!({"about": 0, "by": "x", "kind": "k", "body": seq});
            writeln!(zip, "{}", json!({"seq": seq, "what": {"note": note}})).unwrap();
        }
        write!(zip, "{{\"seq\":3,\"wh").unwrap();
        zip.flush().unwrap();
        // No finish: the compression has no end either.
        std::fs::write(&path, zip.get_ref()).unwrap();
        assert_eq!(load(&path).unwrap().len(), 3);
        close(&path, "time limit").unwrap();
        close(&path, "error").unwrap();
        let lines = load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(lines.len(), 4);
        assert_eq!(ending(&lines).unwrap()["how"].value, "time limit");
    }
    use serde_json::json;

    fn only(seats: &[Seat]) -> Known {
        Known::Only(seats.iter().copied().collect())
    }

    fn object(zone: ZoneKind, owner: Seat, name: &str, seen: Known) -> Object {
        let looks = json!({"name": name});
        let object = json!({"kind": "card", "owner": owner, "controller": owner, "zone": zone,
            "place": 0, "looks": looks, "card": {"id": name, "name": name}, "seen": seen});
        serde_json::from_value(object).unwrap()
    }

    fn game() -> State {
        let mut state = State::default();
        for seat in 0..2 {
            let player = json!({"name": format!("p{seat}"), "life": 40});
            let player = serde_json::from_value(player).unwrap();
            state.players.insert(seat, player);
        }
        let hand = object(ZoneKind::Hand, 0, "Secret Plan", only(&[0]));
        let library = object(ZoneKind::Library, 1, "Hidden Gem", only(&[]));
        let bear = object(ZoneKind::Battlefield, 1, "Bear", Known::All);
        state.objects = [(1, hand), (2, library), (3, bear)].into();
        state
    }

    #[test]
    fn a_view_never_holds_what_its_player_does_not_know() {
        let mut state = game();
        // Face down: everyone sees a 2/2, and only its controller which card it is.
        let mut morph = object(ZoneKind::Battlefield, 0, "", Known::All);
        morph.card = Some(Card {
            id: "x".into(),
            name: "Masked Beast".into(),
        });
        morph.card_known = only(&[0]);
        state.objects.insert(4, morph);
        let to = Target::Object(1);
        let name = "exiled_by".into();
        state.objects.get_mut(&3).unwrap().links = vec![Link { name, to }];
        let value = json!("Red");
        let known = only(&[0]);
        state.facts.insert("bid".into(), Fact { value, known });

        let theirs = state.seen_by(1);
        let text = serde_json::to_string(&theirs).unwrap();
        for secret in ["Secret Plan", "Hidden Gem", "Masked Beast", "Red"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert!(theirs.objects.contains_key(&4) && theirs.objects[&3].links.is_empty());
        assert_eq!(theirs.unseen.len(), 2);

        let own = serde_json::to_string(&state.seen_by(0)).unwrap();
        assert!(own.contains("Secret Plan") && own.contains("Masked Beast"));
        // Not even the owner knows what is in a library.
        assert!(
            !serde_json::to_string(&state.seen_by(1))
                .unwrap()
                .contains("Hidden Gem")
        );
    }

    #[test]
    fn the_state_before_a_line_is_built_from_the_changes() {
        let start = game();
        let mut next = start.clone();
        next.players.get_mut(&1).unwrap().life = 37;
        next.objects.remove(&1);
        next.objects.get_mut(&3).unwrap().tapped = true;
        // A mechanic this file has never heard of.
        let (value, known) = (json!({"depth": 4}), Known::All);
        next.facts.insert("undertow".into(), Fact { value, known });
        let sets = start.until(&next);
        assert_eq!(sets.len(), 4);
        let event = json!({"seq": 1, "what": {"event": {"name": "surge", "sets": sets}}});
        let first = What::State(Box::new(start.clone()));
        let lines = [
            Line {
                seq: 0,
                what: first,
            },
            serde_json::from_value(event).unwrap(),
        ];
        assert_eq!(State::at(&lines, 1), Some(start));
        assert_eq!(State::at(&lines, 2), Some(next));
    }

    #[test]
    fn a_line_survives_being_written_and_read() {
        let choice = json!({"who": 1, "kind": "block", "question": "Who blocks?",
            "options": [{"id": 0, "text": "Bear blocks Elk", "about": [{"object": 3}]}],
            "complete": false, "least": 0, "most": 1});
        let line = json!({"seq": 7, "what": {"choice": choice}});
        let read: Line = serde_json::from_value(line.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), line);
    }

    #[test]
    fn the_written_schema_is_this_one() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/schema/record.schema.json");
        let written = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            written == json_schema(),
            "clab schema > schema/record.schema.json"
        );
    }
}
