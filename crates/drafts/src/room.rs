//! One draft: its seats, its moves, and what each connection is sent.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use draft::Seat;
use draft::booster;
use draft::packs;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::cube::{self, Card, Cube, Pack};
use crate::saved::{self, File, SeatRecord};
use crate::{Caller, Drafter, Finished, KEPT_FOR, names};

/// How long a connection goes between one `ping` and the next.
const PING_EVERY: Duration = Duration::from_secs(5);
/// How long one may say nothing before it counts as lost.
const SILENT_FOR: Duration = Duration::from_secs(15);

/// A refusal: the status and what a person is told.
pub(crate) type Refused = (u16, String);

fn refused<T>(status: u16, said: &str) -> Result<T, Refused> {
    Err((status, said.to_string()))
}

pub(crate) enum StartSettings {
    Packs(packs::Settings),
    Booster(booster::Settings),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Move {
    Lay(Vec<packs::Pack>),
    Take(packs::Pack),
    Pick(Vec<booster::CardId>),
}

struct Client {
    seat: Seat,
    tx: mpsc::UnboundedSender<String>,
    heard: Duration,
    pinged: Duration,
    /// Dropped with the client, which ends the connection.
    _open: oneshot::Sender<()>,
}

/// What a connection is given: what to send, and word that the draft has let it go.
pub(crate) struct Connected {
    pub id: u64,
    pub messages: mpsc::UnboundedReceiver<String>,
    pub dropped: oneshot::Receiver<()>,
}

#[derive(Clone, Serialize)]
pub(crate) struct Public {
    pub seat: Seat,
    pub name: String,
}

#[derive(Serialize)]
struct CubeName<'a> {
    id: u64,
    name: &'a str,
    order: &'a str,
}

/// A seat's deck, once a pack draft is over.
#[derive(Serialize)]
pub(crate) struct Deck {
    seat: Seat,
    cards: u32,
    list: String,
}

/// One card as a booster or pick-2 seat sees it: only its face, never how many the cube holds.
#[derive(Serialize)]
struct DraftCard<'a> {
    id: booster::CardId,
    name: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    cost: &'a str,
    value: &'a serde_json::Number,
    colors: &'a [String],
    rarity: &'a str,
    picture: &'a str,
    back: Option<&'a str>,
}

#[derive(Serialize)]
struct SeatPool<'a> {
    seat: Seat,
    cards: Vec<DraftCard<'a>>,
}

#[derive(Serialize)]
struct PacksSeen<'a> {
    /// The packs the seat may know of.
    packs: Vec<&'a Pack>,
    /// Every deck, once the draft is over.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    decks: Vec<Deck>,
    #[serde(flatten)]
    rules: packs::View,
}

#[derive(Serialize)]
struct BoosterSeen<'a> {
    settings: booster::Settings,
    round: u8,
    pick: u8,
    need: usize,
    pass_to: Seat,
    queued: usize,
    booster: Vec<DraftCard<'a>>,
    taken: Vec<DraftCard<'a>>,
    progress: Vec<booster::SeatProgress>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pools: Vec<SeatPool<'a>>,
    over: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum RulesSeen<'a> {
    Packs(PacksSeen<'a>),
    Booster(BoosterSeen<'a>),
}

/// What a seat is sent of its draft.
#[derive(Serialize)]
pub(crate) struct Seen<'a> {
    draft: &'a str,
    kind: &'static str,
    cube: CubeName<'a>,
    you: Seat,
    seats: Vec<Public>,
    players: u8,
    started: bool,
    /// Whose move the draft waits for.
    waiting: Vec<Seat>,
    deleted_at: u64,
    /// When the draft was started, for the host of a finished one, whose link to deckdumpster
    /// says the day.
    #[serde(skip_serializing_if = "Option::is_none")]
    made: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<&'a str>,
    #[serde(flatten)]
    body: RulesSeen<'a>,
}

/// What someone with no seat is told: only what joining needs.
#[derive(Serialize)]
pub(crate) struct Door<'a> {
    draft: &'a str,
    seats: Vec<Public>,
    players: u8,
    started: bool,
    you: Option<Seat>,
    /// The seats the caller's account holds, while this browser has none of them.
    held: Vec<Seat>,
}

/// One of the caller's drafts, as their list has it.
#[derive(Serialize)]
pub(crate) struct Listed {
    draft: String,
    kind: &'static str,
    cube: String,
    seats: Vec<Public>,
    players: u8,
    /// The seats the caller holds.
    you: Vec<Seat>,
    started: bool,
    waiting: Vec<Seat>,
    /// For booster and pick-2 drafts, how many boosters wait for the caller.
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting_boosters: Option<usize>,
    over: bool,
    deleted_at: u64,
}

pub(crate) struct Room {
    pub number: u64,
    pub file: File,
    clients: HashMap<u64, Client>,
}

fn public(file: &File) -> Vec<Public> {
    let seats = file.seats.iter().map(|s| Public {
        seat: s.seat,
        name: s.name.clone(),
    });
    seats.collect()
}

fn is_full(file: &File) -> bool {
    file.seats.len() == usize::from(file.draft.players())
}

/// The seat this browser shows.
fn seat_of(file: &File, caller: &Caller) -> Option<Seat> {
    let held = file.seats.iter().find(|s| {
        s.person == caller.key
            && caller
                .browser
                .as_ref()
                .is_none_or(|b| s.browsers.contains(b))
    });
    held.map(|s| s.seat)
}

/// Every seat the account or browser `key` holds.
fn seats_held(file: &File, key: &str) -> Vec<Seat> {
    let held = file.seats.iter().filter(|s| s.person == key);
    held.map(|s| s.seat).collect()
}

/// The list of the packs `seat` has, and how many cards it asks for.
fn deck_of(file: &File, draft: &packs::Draft, seat: Seat) -> (u32, String) {
    let taken = draft.view().taken;
    let mine = taken.iter().filter(|t| t.seat == seat);
    let packs = mine.filter_map(|t| file.cube.packs.iter().find(|p| p.id == t.pack));
    cube::list(&packs.collect::<Vec<_>>())
}

fn decks(file: &File, draft: &packs::Draft) -> Vec<Deck> {
    if !draft.is_over() {
        return Vec::new();
    }
    let decks = file.seats.iter().map(|s| {
        let (cards, list) = deck_of(file, draft, s.seat);
        Deck {
            seat: s.seat,
            cards,
            list,
        }
    });
    decks.collect()
}

fn draft_card<'a>(cards: &'a [Card], dealt: booster::Card) -> DraftCard<'a> {
    let card = &cards[dealt.card];
    DraftCard {
        id: dealt.id,
        name: &card.name,
        kind: &card.kind,
        cost: &card.cost,
        value: &card.value,
        colors: &card.colors,
        rarity: &card.rarity,
        picture: &card.picture,
        back: card.back.as_deref(),
    }
}

fn seen(file: &File, you: Seat) -> Seen<'_> {
    let body = match &file.draft {
        saved::Draft::Packs(draft) => {
            let known = draft.known_to(you);
            let packs = file.cube.packs.iter().filter(|p| known.contains(&p.id));
            RulesSeen::Packs(PacksSeen {
                packs: packs.collect(),
                decks: decks(file, draft),
                rules: draft.view(),
            })
        }
        saved::Draft::Booster(draft) => {
            let view = draft.view(you);
            let cards = &file.cube.cards;
            let map =
                |list: Vec<booster::Card>| list.into_iter().map(|c| draft_card(cards, c)).collect();
            let pools = view
                .pools
                .into_iter()
                .enumerate()
                .map(|(seat, pool)| SeatPool {
                    seat: seat as Seat,
                    cards: map(pool),
                })
                .collect();
            RulesSeen::Booster(BoosterSeen {
                settings: view.settings,
                round: view.round,
                pick: view.pick,
                need: view.need,
                pass_to: view.pass_to,
                queued: view.queued,
                booster: map(view.booster),
                taken: map(view.taken),
                progress: view.progress,
                pools,
                over: view.over,
            })
        }
    };
    Seen {
        draft: &file.id,
        kind: file.draft.kind_name(),
        cube: CubeName {
            id: file.cube.id,
            name: &file.cube.name,
            order: &file.cube.order,
        },
        you,
        seats: public(file),
        players: file.draft.players(),
        started: file.draft.is_started(),
        waiting: file.draft.waiting(),
        deleted_at: file.touched + KEPT_FOR,
        made: (you == 0 && file.draft.is_over()).then_some(file.made),
        next: file.next.as_deref(),
        body,
    }
}

fn message(file: &File, seat: Seat) -> String {
    #[derive(Serialize)]
    #[serde(tag = "type", rename = "draft")]
    struct Message<'a> {
        #[serde(flatten)]
        seen: Seen<'a>,
    }
    let seen = seen(file, seat);
    serde_json::to_string(&Message { seen }).expect("a draft is JSON")
}

/// A new draft's file, with the caller its host.
pub(crate) fn start(
    id: String,
    cube: Cube,
    settings: StartSettings,
    name: Option<String>,
    caller: &Caller,
    seed: u64,
    now: Duration,
) -> Result<File, Refused> {
    let draft = match settings {
        StartSettings::Packs(settings) => {
            let packs = cube.packs.iter().map(|p| p.id).collect();
            let draft = packs::Draft::new(settings, packs, seed).map_err(|said| (400, said))?;
            saved::Draft::Packs(draft)
        }
        StartSettings::Booster(settings) => {
            let pool = cube.booster_pool();
            let draft = booster::Draft::new(settings, &pool, seed).map_err(|said| (400, said))?;
            saved::Draft::Booster(draft)
        }
    };
    let host = SeatRecord {
        seat: 0,
        name: name.unwrap_or_else(|| names::place_name(0)),
        person: caller.key.clone(),
        browsers: caller.browser.clone().into_iter().collect(),
    };
    Ok(File {
        version: saved::VERSION,
        id,
        touched: now.as_secs(),
        made: now.as_secs(),
        cube,
        seats: vec![host],
        draft,
        next: None,
    })
}

impl Room {
    pub fn new(number: u64, mut file: File) -> Self {
        // The nearest an older file comes to the day it was started; the next save keeps it.
        if file.made == 0 {
            file.made = file.touched;
        }
        Self {
            number,
            file,
            clients: HashMap::new(),
        }
    }

    pub fn seat_of(&self, caller: &Caller) -> Result<Seat, Refused> {
        match seat_of(&self.file, caller) {
            Some(seat) => Ok(seat),
            None => refused(403, "you have no seat in this draft"),
        }
    }

    /// Whether the draft waits for a seat of the account or browser `key`.
    pub fn waits_for(&self, key: &str) -> bool {
        let waiting = self.file.draft.waiting();
        seats_held(&self.file, key)
            .iter()
            .any(|seat| waiting.contains(seat))
    }

    /// Every player's deck, for the caller who has a seat, once the draft is over.
    pub fn finished(&self, caller: &Caller) -> Result<Finished, Refused> {
        let you = self.seat_of(caller)?;
        if !self.file.draft.is_over() {
            return refused(409, "the draft is not over");
        }
        let saved::Draft::Packs(draft) = &self.file.draft else {
            return refused(409, "this draft has no built decks yet");
        };
        let players = self.file.seats.iter().map(|s| Drafter {
            seat: s.seat,
            name: s.name.clone(),
            person: s.person.clone(),
            list: deck_of(&self.file, draft, s.seat).1,
        });
        Ok(Finished {
            you,
            players: players.collect(),
        })
    }

    /// A new draft from this finished one, on the host's word: its cube and settings, and every
    /// player's seat held for them.
    pub fn again(
        &self,
        id: String,
        caller: &Caller,
        seed: u64,
        now: Duration,
    ) -> Result<File, Refused> {
        if self.seat_of(caller)? != 0 {
            return refused(403, "only the host can start it again");
        }
        if !self.file.draft.is_over() {
            return refused(409, "the draft is not over");
        }
        let mut draft = match &self.file.draft {
            saved::Draft::Packs(was) => {
                let packs = self.file.cube.packs.iter().map(|p| p.id).collect();
                let draft =
                    packs::Draft::new(was.settings(), packs, seed).map_err(|said| (400, said))?;
                saved::Draft::Packs(draft)
            }
            saved::Draft::Booster(was) => {
                let pool = self.file.cube.booster_pool();
                let draft =
                    booster::Draft::new(was.settings(), &pool, seed).map_err(|said| (400, said))?;
                saved::Draft::Booster(draft)
            }
        };
        draft.fill();
        let seats = self.file.seats.iter().map(|s| SeatRecord {
            // Each other player's browser is new to the draft until they come to it.
            browsers: caller
                .browser
                .iter()
                .filter(|_| s.seat == 0)
                .cloned()
                .collect(),
            ..s.clone()
        });
        Ok(File {
            version: saved::VERSION,
            id,
            touched: now.as_secs(),
            made: now.as_secs(),
            cube: self.file.cube.clone(),
            seats: seats.collect(),
            draft,
            next: None,
        })
    }

    /// Keeps the id of the draft started again from this one.
    pub fn lead_to(&mut self, dir: &Path, next: String, now: Duration) -> Result<(), Refused> {
        let mut file = self.file.clone();
        file.next = Some(next);
        self.save(dir, file, now)
    }

    pub fn seen(&self, seat: Seat) -> Seen<'_> {
        seen(&self.file, seat)
    }

    pub fn door(&self, caller: &Caller) -> Door<'_> {
        Door {
            draft: &self.file.id,
            seats: public(&self.file),
            players: self.file.draft.players(),
            started: self.file.draft.is_started(),
            you: None,
            held: seats_held(&self.file, &caller.key),
        }
    }

    pub fn listed(&self, caller: &Caller) -> Option<Listed> {
        let you = seats_held(&self.file, &caller.key);
        let waiting_boosters = match &self.file.draft {
            saved::Draft::Packs(_) => None,
            saved::Draft::Booster(draft) => {
                Some(you.iter().map(|&seat| draft.waiting_boosters(seat)).sum())
            }
        };
        (!you.is_empty()).then(|| Listed {
            draft: self.file.id.clone(),
            kind: self.file.draft.kind_name(),
            cube: self.file.cube.name.clone(),
            seats: public(&self.file),
            players: self.file.draft.players(),
            you,
            started: self.file.draft.is_started(),
            waiting: self.file.draft.waiting(),
            waiting_boosters,
            over: self.file.draft.is_over(),
            deleted_at: self.file.touched + KEPT_FOR,
        })
    }

    /// Saves `next` as the draft, and only then holds it and tells every connection.
    fn save(&mut self, dir: &Path, mut next: File, now: Duration) -> Result<(), Refused> {
        next.touched = now.as_secs();
        if saved::write(dir, self.number, &next).is_err() {
            return refused(500, "could not save the draft");
        }
        self.file = next;
        // A seat given up is let go of before anyone is told, so that it is not.
        let seats = &self.file.seats;
        self.clients
            .retain(|_, c| seats.iter().any(|s| s.seat == c.seat));
        for client in self.clients.values() {
            let _ = client.tx.send(message(&self.file, client.seat));
        }
        Ok(())
    }

    /// Answers with the seat this browser shows, if it has one. Else takes the caller back to their
    /// seat `back`, or seats them at the first free one.
    pub fn join(
        &mut self,
        dir: &Path,
        name: Option<String>,
        back: Option<Seat>,
        caller: &Caller,
        now: Duration,
    ) -> Result<Seat, Refused> {
        if let Some(seat) = seat_of(&self.file, caller) {
            return Ok(seat);
        }
        let held = seats_held(&self.file, &caller.key);
        let mut next = self.file.clone();
        let seat = match back {
            Some(seat) => {
                if !held.contains(&seat) {
                    return refused(403, "that seat isn't yours");
                }
                if let Some(s) = next.seats.iter_mut().find(|s| s.seat == seat) {
                    s.browsers.extend(caller.browser.clone());
                }
                seat
            }
            None => {
                if is_full(&next) {
                    return refused(409, "the draft is full");
                }
                let mut seat: Seat = 0;
                while next.seats.iter().any(|s| s.seat == seat) {
                    seat += 1;
                }
                let taken = |name: &str| next.seats.iter().any(|s| s.name == name);
                let given = name.is_some();
                let mut name = name.unwrap_or_else(|| names::place_name(seat));
                // One account's seats are told apart by a number.
                if !held.is_empty() && (given || taken(&name)) {
                    name = names::numbered(&name, 2, taken);
                }
                let at = next.seats.partition_point(|s| s.seat < seat);
                let record = SeatRecord {
                    seat,
                    name,
                    person: caller.key.clone(),
                    browsers: caller.browser.clone().into_iter().collect(),
                };
                next.seats.insert(at, record);
                if is_full(&next) {
                    next.draft.fill();
                }
                seat
            }
        };
        self.save(dir, next, now)?;
        Ok(seat)
    }

    /// Whether `seat` may be given up: only while it has made no move.
    fn may_vacate(&self, seat: Seat) -> Result<(), Refused> {
        if self.file.draft.is_over() {
            return refused(409, "the draft is over");
        }
        if self.file.draft.has_moved(seat) {
            return refused(409, "that seat has made a move");
        }
        Ok(())
    }

    fn vacate(&mut self, dir: &Path, seat: Seat, now: Duration) -> Result<(), Refused> {
        let mut next = self.file.clone();
        next.seats.retain(|s| s.seat != seat);
        next.draft.vacate();
        self.save(dir, next, now)
    }

    /// Gives up the caller's seat. Returns whether the draft went with it.
    pub fn leave(&mut self, dir: &Path, seat: Seat, now: Duration) -> Result<bool, Refused> {
        self.may_vacate(seat)?;
        if seat != 0 {
            self.vacate(dir, seat, now)?;
            return Ok(false);
        }
        if self.file.seats.len() > 1 {
            return refused(409, "the host can't leave while others have a seat");
        }
        if saved::remove(dir, self.number).is_err() {
            return refused(500, "could not save the draft");
        }
        Ok(true)
    }

    /// The host's freeing of another's seat.
    pub fn free(
        &mut self,
        dir: &Path,
        host: Seat,
        seat: Seat,
        now: Duration,
    ) -> Result<(), Refused> {
        if host != 0 {
            return refused(403, "only the host can free a seat");
        }
        if seat == 0 {
            return refused(409, "the host's seat can't be freed");
        }
        if !self.file.seats.iter().any(|s| s.seat == seat) {
            return refused(404, "nobody has that seat");
        }
        self.may_vacate(seat)?;
        self.vacate(dir, seat, now)
    }

    pub fn play(
        &mut self,
        dir: &Path,
        seat: Seat,
        made: &Move,
        now: Duration,
    ) -> Result<(), Refused> {
        let mut next = self.file.clone();
        let applied = match (&mut next.draft, made) {
            (saved::Draft::Packs(draft), Move::Lay(packs)) => draft
                .apply(seat, &packs::Move::Lay(packs.clone()))
                .map_err(|why| (409, why.to_string())),
            (saved::Draft::Packs(draft), Move::Take(pack)) => draft
                .apply(seat, &packs::Move::Take(*pack))
                .map_err(|why| (409, why.to_string())),
            (saved::Draft::Booster(draft), Move::Pick(ids)) => draft
                .apply(seat, &booster::Move::Pick(ids.clone()))
                .map_err(|why| (409, why.to_string())),
            _ => return refused(400, "that move is not for this draft"),
        };
        applied?;
        self.save(dir, next, now)
    }

    /// Registers a connection for `seat` and sends it the draft as it stands.
    pub fn connect(&mut self, id: u64, seat: Seat, now: Duration) -> Connected {
        let (tx, messages) = mpsc::unbounded_channel();
        let (open, dropped) = oneshot::channel();
        let _ = tx.send(message(&self.file, seat));
        let client = Client {
            seat,
            tx,
            heard: now,
            pinged: now,
            _open: open,
        };
        self.clients.insert(id, client);
        Connected {
            id,
            messages,
            dropped,
        }
    }

    pub fn heard(&mut self, client: u64, now: Duration) {
        if let Some(client) = self.clients.get_mut(&client) {
            client.heard = now;
        }
    }

    pub fn disconnect(&mut self, client: u64) {
        self.clients.remove(&client);
    }

    /// Lets go of every connection that has been silent too long, and pings those due one.
    pub fn tick(&mut self, now: Duration) {
        self.clients
            .retain(|_, c| now.saturating_sub(c.heard) < SILENT_FOR);
        for client in self.clients.values_mut() {
            if now.saturating_sub(client.pinged) >= PING_EVERY {
                client.pinged = now;
                let _ = client.tx.send(r#"{"type":"ping"}"#.to_string());
            }
        }
    }
}
