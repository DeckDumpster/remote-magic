//! One table's lifecycle: lobby seating, beginning, live actions, clashes, undo queries, ending
//! and per-seat fan-out to one or more browser connections.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use deck::Deck;
use drafts::names::{self, place_name};
use record::{Fact, Header, Known, ObjectId, Seat, Seq, State, Target, VERSION, What};
use table::{
    Action, CardResolution, Change, Combat, Make, Place, PlayerChange, Refusal, Shown, Source,
    Table,
};
use tokio::sync::{mpsc, oneshot};

use crate::identity::Person;
use crate::opening;
use crate::protocol::{EndedBy, LogEntry, SeatPublic, ServerMsg, ViewDelta, refusal_code};
use crate::store::{
    self, DiskHooks, EndStep, FromDraft, Journal, Kept, RemovedBrowser, SeatRecord, SeatsFile,
    finish_ending, write_seats,
};

pub type ClientId = u64;

/// How long a connection goes between one `ping` and the next.
const PING_EVERY: Duration = Duration::from_secs(5);
/// How long one may say nothing before it counts as lost.
const SILENT_FOR: Duration = Duration::from_secs(15);
/// How long a waiting table lasts with nobody having it open, in seconds.
const KEPT_FOR: u64 = 60 * 60;
/// How often the file of one that is open is told so, in seconds: a server that stops counts the
/// hour from within this of stopping.
const NOTED_EVERY: u64 = 60;

struct ClientHandle {
    seat: Seat,
    tx: mpsc::UnboundedSender<String>,
    heard: Duration,
    pinged: Duration,
    /// Dropped with the handle, which ends the connection.
    _open: oneshot::Sender<()>,
}

/// What a connection is given: what to send, and word that the room has let it go.
pub struct Connected {
    pub id: ClientId,
    pub messages: mpsc::UnboundedReceiver<String>,
    pub dropped: oneshot::Receiver<()>,
}

pub enum Phase {
    Lobby,
    Running {
        table: Table,
        journal: Journal,
    },
    Ended {
        final_seq: Seq,
        final_state: State,
        how: String,
        by: EndedBy,
    },
}

pub struct Room {
    pub id: u64,
    pub join_id: String,
    pub dir: PathBuf,
    /// The life every player starts with.
    pub life: i32,
    pub seats: Vec<SeatRecord>,
    pub phase: Phase,
    clients: HashMap<ClientId, ClientHandle>,
    next_client: ClientId,
    /// The seats with no connection, as the connections were last told.
    away: Vec<Seat>,
    /// How many lists each seat has sent, so that only the latest one's lookup is kept.
    lists: HashMap<Seat, u64>,
    /// The number of the latest list sent by any seat, so that none is used twice.
    last_list: u64,
    /// When the table was last known to be open, in the clock's seconds.
    open_at: Option<u64>,
    /// Whether the table is no more: left by all, or not opened for too long.
    gone: bool,
    /// Browsers whose seats were removed while the table waited.
    removed: Vec<RemovedBrowser>,
    /// The draft the table was opened from, if it was.
    draft: Option<FromDraft>,
    hooks: Arc<dyn DiskHooks>,
}

/// The standard record header written at line 0 of every game this server saves.
pub fn record_header() -> Header {
    Header {
        version: VERSION,
        source: format!("remote-magic {}", env!("CARGO_PKG_VERSION")),
        format: "commander".into(),
        facts: [(
            "printed_details".to_string(),
            Fact {
                value: serde_json::Value::Bool(true),
                known: Known::All,
            },
        )]
        .into(),
    }
}

impl Room {
    pub fn new_lobby(dir: PathBuf, file: SeatsFile, hooks: Arc<dyn DiskHooks>) -> Self {
        Self {
            id: file.id,
            join_id: file.join_id,
            life: file.life,
            dir,
            seats: file.seats,
            phase: Phase::Lobby,
            clients: HashMap::new(),
            next_client: 1,
            away: Vec::new(),
            lists: HashMap::new(),
            last_list: 0,
            open_at: file.open_at,
            gone: false,
            removed: file.removed,
            draft: file.draft,
            hooks,
        }
    }

    pub fn new_running(
        dir: PathBuf,
        file: SeatsFile,
        table: Table,
        journal: Journal,
        hooks: Arc<dyn DiskHooks>,
    ) -> Self {
        Self {
            id: file.id,
            join_id: file.join_id,
            life: file.life,
            dir,
            seats: file.seats,
            phase: Phase::Running { table, journal },
            clients: HashMap::new(),
            next_client: 1,
            away: Vec::new(),
            lists: HashMap::new(),
            last_list: 0,
            open_at: file.open_at,
            gone: false,
            removed: file.removed,
            draft: file.draft,
            hooks,
        }
    }

    pub fn is_gone(&self) -> bool {
        self.gone
    }

    pub fn is_started(&self) -> bool {
        !matches!(self.phase, Phase::Lobby)
    }

    pub fn is_ended(&self) -> bool {
        matches!(self.phase, Phase::Ended { .. })
    }

    /// Who ended the game, once it has ended.
    pub fn ended_by(&self) -> Option<&EndedBy> {
        match &self.phase {
            Phase::Ended { by, .. } => Some(by),
            _ => None,
        }
    }

    /// The seats by the names they go by now: once the game has begun, those the game holds.
    pub fn public_seats(&self) -> Vec<SeatPublic> {
        let players = match &self.phase {
            Phase::Lobby => None,
            Phase::Running { table, .. } => Some(&table.state().players),
            Phase::Ended { final_state, .. } => Some(&final_state.players),
        };
        self.seats
            .iter()
            .map(|s| {
                let player = players.and_then(|p| p.get(&s.seat));
                SeatPublic {
                    seat: s.seat,
                    name: player.map_or(&s.name, |p| &p.name).clone(),
                    ready: s.deck.is_some(),
                }
            })
            .collect()
    }

    /// Changes the name of `seat` while the table waits for its game.
    fn rename_in_lobby(&mut self, seat: Seat, name: &str) -> Result<(), (&'static str, String)> {
        let name = name.trim();
        if name.is_empty() {
            let empty = Refusal::EmptyName;
            return Err((refusal_code(empty), empty.to_string()));
        }
        let mut candidate = self.seats.clone();
        if let Some(s) = candidate.iter_mut().find(|s| s.seat == seat) {
            if s.name == name {
                return Ok(());
            }
            s.name = name.to_string();
            s.chosen_name = true;
        }
        self.save_seats(candidate)
            .map_err(|_| ("save_failed", "could not save the action".to_string()))
    }

    /// The seat `person` is in here: with sign-in, the one of the account's seats that this
    /// browser shows.
    pub(crate) fn seat_of(&self, person: &Person) -> Option<Seat> {
        let held = self.seats.iter().find(|s| {
            s.person == person.key
                && person
                    .browser
                    .as_ref()
                    .is_none_or(|b| s.browsers.contains(b))
        });
        held.map(|s| s.seat)
    }

    /// Every seat the account or browser `key` holds here.
    pub fn seats_held(&self, key: &str) -> Vec<Seat> {
        let held = self.seats.iter().filter(|s| s.person == key);
        held.map(|s| s.seat).collect()
    }

    /// The seat that may remove others while the table waits: whoever started it, or else the one
    /// that has sat longest. On a table saved before seats kept their order, all have `seated == 0`,
    /// so the lowest-numbered seat is chosen.
    pub fn remover(&self) -> Option<Seat> {
        self.seats
            .iter()
            .min_by_key(|s| (s.seated, s.seat))
            .map(|s| s.seat)
    }

    /// Whether this browser's seat was removed while the table waited.
    pub(crate) fn was_removed(&self, person: &Person) -> bool {
        self.removed
            .iter()
            .any(|r| r.person == person.key && r.browser == person.browser)
    }

    /// Gives `seat` the name another site knows its player by, unless they have changed it
    /// themselves. A further seat of an account keeps its number after the name.
    pub fn offer_name(&mut self, seat: Seat, name: &str) -> Result<(), (u16, &'static str)> {
        if self.is_started() {
            return Err((409, "the game has already begun"));
        }
        let mut candidate = self.seats.clone();
        let Some(s) = candidate.iter_mut().find(|s| s.seat == seat) else {
            return Ok(());
        };
        if s.chosen_name {
            return Ok(());
        }
        let further = self
            .seats
            .iter()
            .any(|o| o.person == s.person && o.seat < seat);
        let name = if further {
            // The digit of a seat called by its place is not its number.
            let numbered = (s.name != place_name(seat)).then_some(&s.name);
            let number = numbered.and_then(|n| n.rsplit_once(' ')?.1.parse().ok());
            self.numbered(name, number.unwrap_or(2), seat)
        } else {
            name.to_string()
        };
        if s.name == name {
            return Ok(());
        }
        s.name = name;
        self.save_seats(candidate)
    }

    /// Where a seat of the account `person` last opened the table among all such, while the table
    /// still waits.
    pub fn waiting_last(&self, person: &str) -> Option<u64> {
        let held = self.seats.iter().filter(|s| s.person == person);
        let newest = held.map(|s| s.joined).max();
        newest.filter(|_| !self.is_started())
    }

    /// Answers with the seat `person` is in, whatever was asked, as one browser shows one seat.
    /// Else takes them back to their seat `back`, or seats them at the first free one (of 4) while
    /// still in the lobby. Without a name the seat is called by its place.
    pub(crate) fn join(
        &mut self,
        name: Option<String>,
        back: Option<Seat>,
        person: &Person,
        joined: u64,
        now: Duration,
    ) -> Result<Seat, (u16, &'static str)> {
        if let Some(seat) = self.seat_of(person) {
            return Ok(seat);
        }
        let held = self.seats_held(&person.key);
        let mut candidate = self.seats.clone();
        let seat = match back {
            Some(seat) => {
                if !held.contains(&seat) {
                    return Err((403, "that seat isn't yours"));
                }
                let theirs = candidate.iter_mut().find(|s| s.seat == seat);
                if let Some(s) = theirs {
                    s.browsers.extend(person.browser.clone());
                }
                seat
            }
            None => {
                if self.is_started() {
                    return Err((409, "the game has already begun"));
                }
                if self.seats.len() >= 4 {
                    return Err((409, "the table is full"));
                }
                let kept = self.draft.iter().flat_map(|d| &d.players);
                let free = |seat: Seat| self.seats.iter().all(|s| s.seat != seat);
                let theirs = kept
                    .clone()
                    .find(|k| k.person == person.key && free(k.seat));
                if let Some(theirs) = theirs {
                    let seat = theirs.seat;
                    self.sit(&mut candidate, theirs, person, joined);
                    seat
                } else {
                    // A seat kept for a draft's player is nobody else's.
                    let open = |seat: &Seat| free(*seat) && kept.clone().all(|k| k.seat != *seat);
                    let Some(seat) = (0..4).find(open) else {
                        return Err((409, "the table's seats are kept for the draft's players"));
                    };
                    let given = name.is_some();
                    let mut name = name.unwrap_or_else(|| place_name(seat));
                    // One account's seats are told apart by a number.
                    if !held.is_empty() && (given || self.goes_by(&name, seat)) {
                        name = self.numbered(&name, 2, seat);
                    }
                    self.insert_seat(&mut candidate, seat, name, person, joined);
                    seat
                }
            }
        };
        let mut removed = self.removed.clone();
        removed.retain(|r| !(r.person == person.key && r.browser == person.browser));
        self.open_at = Some(now.as_secs());
        self.write_file(candidate.clone(), removed.clone())?;
        self.seats = candidate;
        self.removed = removed;
        self.broadcast_lobby();
        Ok(seat)
    }

    /// Puts a new seat among `seats`, which stay in their order, the order of turns.
    fn insert_seat(
        &self,
        seats: &mut Vec<SeatRecord>,
        seat: Seat,
        name: String,
        person: &Person,
        joined: u64,
    ) {
        let seated = self.seats.iter().map(|s| s.seated).max().unwrap_or(0) + 1;
        let at = seats.partition_point(|s| s.seat < seat);
        seats.insert(
            at,
            SeatRecord {
                seat,
                name,
                person: person.key.clone(),
                browsers: person.browser.clone().into_iter().collect(),
                chosen_name: false,
                joined,
                // No seat's deck sets the life of a draft's table, nor of one joined.
                starter: false,
                seated,
                deck: None,
            },
        );
    }

    /// Puts a draft's player in the seat `kept` for them, with their deck.
    fn sit(&self, seats: &mut Vec<SeatRecord>, kept: &Kept, person: &Person, joined: u64) {
        let mut name = kept.name.clone();
        if self.goes_by(&name, kept.seat) {
            name = self.numbered(&name, 2, kept.seat);
        }
        self.insert_seat(seats, kept.seat, name, person, joined);
        if let Some(s) = seats.iter_mut().find(|s| s.seat == kept.seat) {
            s.deck = Some(kept.deck.clone());
        }
    }

    /// The draft the table was opened from, while it waits for its game.
    pub fn waiting_for_draft(&self) -> Option<&str> {
        let waiting = !self.gone && !self.is_started();
        self.draft
            .as_ref()
            .filter(|_| waiting)
            .map(|d| d.id.as_str())
    }

    /// Seats a draft's player in the seat kept for their seat `drafted` of the draft, with the deck
    /// they drafted there, taking this browser out of any other seat.
    pub(crate) fn take_drafted(
        &mut self,
        drafted: Seat,
        person: &Person,
        joined: u64,
        now: Duration,
    ) -> Result<(), (u16, &'static str)> {
        let kept = self.draft.iter().flat_map(|d| &d.players);
        let Some(kept) = kept
            .into_iter()
            .find(|k| k.seat == drafted && k.person == person.key)
        else {
            return Err((403, "you have no seat in this draft"));
        };
        let mut seats = self.seats.clone();
        for s in seats.iter_mut().filter(|s| s.seat != drafted) {
            s.browsers.retain(|b| person.browser.as_ref() != Some(b));
        }
        match seats.iter_mut().find(|s| s.seat == drafted) {
            Some(s) if s.person != person.key => return Err((409, "that seat is taken")),
            Some(s) => {
                s.deck = Some(kept.deck.clone());
                if let Some(browser) = &person.browser
                    && !s.browsers.contains(browser)
                {
                    s.browsers.push(browser.clone());
                }
            }
            None => self.sit(&mut seats, kept, person, joined),
        }
        let mut removed = self.removed.clone();
        removed.retain(|r| !(r.person == person.key && r.browser == person.browser));
        self.open_at = Some(now.as_secs());
        self.write_file(seats.clone(), removed.clone())?;
        self.seats = seats;
        self.removed = removed;
        // A list still being looked up must not replace the drafted deck.
        self.lists.remove(&drafted);
        self.broadcast_lobby();
        Ok(())
    }

    /// Whether a seat other than `seat` goes by `name`.
    fn goes_by(&self, name: &str, seat: Seat) -> bool {
        let seats = self.public_seats();
        seats.iter().any(|s| s.seat != seat && s.name == name)
    }

    /// `name` with the first number from `from` that no seat but `seat` goes by.
    fn numbered(&self, name: &str, from: u32, seat: Seat) -> String {
        names::numbered(name, from, |name| self.goes_by(name, seat))
    }

    /// Gives `seat` its deck, or takes it away while another is being looked up. `life` is what
    /// that deck starts a table at, which only the starter's does.
    pub fn set_deck(
        &mut self,
        seat: Seat,
        deck: Option<Deck>,
        life: i32,
    ) -> Result<(), (u16, &'static str)> {
        if self.is_started() {
            return Err((409, "the game has already begun"));
        }
        let mut candidate = self.seats.clone();
        let was = self.life;
        if let Some(s) = candidate.iter_mut().find(|s| s.seat == seat) {
            let life = if s.starter { life } else { was };
            if s.deck == deck && life == was {
                return Ok(());
            }
            s.deck = deck;
            self.life = life;
        }
        self.save_seats(candidate).inspect_err(|_| self.life = was)
    }

    /// Frees `seat` while the table waits. Its connections are let go, and with the last seat the
    /// table goes too.
    pub fn leave(&mut self, seat: Seat) -> Result<(), (u16, &'static str)> {
        if self.is_started() {
            return Err((409, "the game has already begun"));
        }
        let mut seats = self.seats.clone();
        seats.retain(|s| s.seat != seat);
        if seats.is_empty() {
            self.remove()?;
        } else {
            self.write(seats.clone())?;
        }
        self.seats = seats;
        self.lists.remove(&seat);
        self.clients.retain(|_, c| c.seat != seat);
        self.broadcast_lobby();
        Ok(())
    }

    /// Frees another player's seat while the table waits, on the starter's word. Its connections
    /// are told and let go, and its browsers are remembered so a disconnected page learns it was
    /// removed rather than that it left.
    pub fn remove_seat(&mut self, by: Seat, target: Seat) -> Result<(), (u16, &'static str)> {
        if self.is_started() {
            return Err((409, "the game has already begun"));
        }
        if self.remover() != Some(by) {
            return Err((403, "you can't remove players from this table"));
        }
        if target == by {
            return Err((400, "you can't remove yourself"));
        }
        let Some(taken) = self.seats.iter().find(|s| s.seat == target) else {
            return Err((404, "no such seat"));
        };
        let mut seats = self.seats.clone();
        seats.retain(|s| s.seat != target);
        let mut removed = self.removed.clone();
        for browser in browsers_of(taken) {
            if !removed.contains(&browser) {
                removed.push(browser);
            }
        }
        self.write_file(seats.clone(), removed.clone())?;
        self.seats = seats;
        self.removed = removed;
        self.lists.remove(&target);
        for client in self.clients.values().filter(|c| c.seat == target) {
            send_msg(&client.tx, &ServerMsg::Removed);
        }
        self.clients.retain(|_, c| c.seat != target);
        self.broadcast_lobby();
        Ok(())
    }

    fn remove(&mut self) -> Result<(), (u16, &'static str)> {
        if store::remove_seats(&self.dir, self.id).is_err() {
            return Err((500, "could not save the table"));
        }
        self.gone = true;
        self.seats.clear();
        Ok(())
    }

    /// Records that a waiting table is open now. A failed write is tried again at the next.
    fn note_open(&mut self, now: Duration) {
        if self.gone || !matches!(self.phase, Phase::Lobby) {
            return;
        }
        self.open_at = Some(now.as_secs());
        let _ = self.write(self.seats.clone());
    }

    /// Drops the seat's deck for a list now being looked up, and numbers that list.
    pub fn new_list(&mut self, seat: Seat) -> Result<u64, (u16, &'static str)> {
        self.set_deck(seat, None, opening::NO_DECK_LIFE)?;
        self.last_list += 1;
        self.lists.insert(seat, self.last_list);
        Ok(self.last_list)
    }

    pub fn is_latest_list(&self, seat: Seat, number: u64) -> bool {
        self.lists.get(&seat) == Some(&number)
    }

    fn write_file(
        &self,
        seats: Vec<SeatRecord>,
        removed: Vec<RemovedBrowser>,
    ) -> Result<(), (u16, &'static str)> {
        let sf = SeatsFile {
            id: self.id,
            join_id: self.join_id.clone(),
            life: self.life,
            seats,
            open_at: self.open_at,
            removed,
            draft: self.draft.clone(),
        };
        write_seats(&self.dir, &sf).map_err(|_| (500, "could not save the table"))
    }

    fn write(&self, seats: Vec<SeatRecord>) -> Result<(), (u16, &'static str)> {
        self.write_file(seats, self.removed.clone())
    }

    fn save_seats(&mut self, seats: Vec<SeatRecord>) -> Result<(), (u16, &'static str)> {
        self.write(seats.clone())?;
        self.seats = seats;
        self.broadcast_lobby();
        Ok(())
    }

    /// Numbers the seats from 0 in their order, as a record has them, where seats that were left
    /// have made gaps.
    fn close_gaps(&mut self) -> Result<(), (u16, &'static str)> {
        let mut seats = self.seats.clone();
        for (number, s) in (0..).zip(&mut seats) {
            s.seat = number;
        }
        if seats == self.seats {
            return Ok(());
        }
        self.write(seats.clone())?;
        for client in self.clients.values_mut() {
            let old = self.seats.iter().position(|s| s.seat == client.seat);
            client.seat = old.map_or(client.seat, |at| seats[at].seat);
        }
        self.lists.clear();
        self.seats = seats;
        self.broadcast_lobby();
        Ok(())
    }

    fn lobby_message(&self, you: Seat) -> ServerMsg {
        let mine = self.seats.iter().find(|s| s.seat == you);
        ServerMsg::Lobby {
            table: self.join_id.clone(),
            life: self.life,
            you,
            yours: mine.and_then(|s| s.deck.as_ref()).map(opening::summary),
            can_remove: self.remover() == Some(you),
            seats: self.public_seats(),
            started: false,
        }
    }

    /// Registers a WebSocket connection for the seat `person` holds, if they still hold one, and
    /// enqueues its initial `lobby` or `snapshot` message atomically under the room lock so no
    /// updates are ever missed or reordered. `opened` numbers this opening of a waiting table.
    pub(crate) fn connect(
        &mut self,
        person: &Person,
        now: Duration,
        opened: u64,
    ) -> Option<Connected> {
        let seat = self.seat_of(person)?;
        if matches!(self.phase, Phase::Lobby) {
            if let Some(s) = self.seats.iter_mut().find(|s| s.seat == seat) {
                s.joined = opened;
            }
            self.note_open(now);
        }
        let client_id = self.next_client;
        self.next_client += 1;
        let (tx, rx) = mpsc::unbounded_channel();
        let initial = match &self.phase {
            Phase::Lobby => vec![self.lobby_message(seat)],
            Phase::Running { table, .. } => vec![snapshot_for(table, seat)],
            Phase::Ended {
                final_seq,
                final_state,
                how,
                by,
            } => vec![
                ServerMsg::Snapshot {
                    seq: *final_seq,
                    view: Box::new(final_state.seen_by(seat)),
                    log: Vec::new(),
                    undone: Vec::new(),
                    stays: Vec::new(),
                },
                ServerMsg::Ended {
                    seq: *final_seq,
                    how: how.clone(),
                    by: by.clone(),
                },
            ],
        };
        for msg in initial {
            send_msg(&tx, &msg);
        }
        let (open, dropped) = oneshot::channel();
        let handle = ClientHandle {
            seat,
            tx,
            heard: now,
            pinged: now,
            _open: open,
        };
        self.clients.insert(client_id, handle);
        if !self.tell_away() {
            self.send_away(client_id);
        }
        Some(Connected {
            id: client_id,
            messages: rx,
            dropped,
        })
    }

    pub fn disconnect(&mut self, client_id: ClientId, now: Duration) {
        if self.clients.remove(&client_id).is_some() && self.clients.is_empty() {
            self.note_open(now);
        }
        self.tell_away();
    }

    /// The seat a connection is for, if the room has not let it go.
    pub fn seat_of_client(&self, client_id: ClientId) -> Option<Seat> {
        self.clients.get(&client_id).map(|c| c.seat)
    }

    /// Notes that a connection has said something.
    pub fn heard(&mut self, client_id: ClientId, now: Duration) {
        if let Some(client) = self.clients.get_mut(&client_id) {
            client.heard = now;
        }
    }

    /// Lets go of every connection that has been silent too long, and pings those due one. A
    /// waiting table that nobody has had open for an hour is removed. Returns whether the table is
    /// no more.
    pub fn tick(&mut self, now: Duration) -> bool {
        if self.gone || self.is_ended() {
            return self.gone;
        }
        let open = !self.clients.is_empty();
        self.clients
            .retain(|_, c| now.saturating_sub(c.heard) < SILENT_FOR);
        for client in self.clients.values_mut() {
            if now.saturating_sub(client.pinged) >= PING_EVERY {
                client.pinged = now;
                send_msg(&client.tx, &ServerMsg::Ping);
            }
        }
        self.tell_away();
        if matches!(self.phase, Phase::Lobby) {
            let seconds = now.as_secs();
            match self.open_at {
                // The last connection has just been let go.
                _ if open && self.clients.is_empty() => self.note_open(now),
                Some(at) if open && seconds < at + NOTED_EVERY => {}
                Some(at) if !open && seconds < at + KEPT_FOR => {}
                Some(_) if !open => {
                    // Tried again at the next tick if the file will not go.
                    let _ = self.remove();
                }
                // Open, or saved before tables were timed, whose hour starts now.
                _ => self.note_open(now),
            }
        }
        self.gone
    }

    fn now_away(&self) -> Vec<Seat> {
        let here: HashSet<Seat> = self.clients.values().map(|c| c.seat).collect();
        let seats = self.seats.iter().map(|s| s.seat);
        seats.filter(|s| !here.contains(s)).collect()
    }

    /// Tells every connection of a running game which seats have none, if that has changed.
    fn tell_away(&mut self) -> bool {
        let away = self.now_away();
        if !matches!(self.phase, Phase::Running { .. }) || away == self.away {
            return false;
        }
        self.away = away;
        for &client_id in self.clients.keys() {
            self.send_away(client_id);
        }
        true
    }

    fn send_away(&self, client_id: ClientId) {
        if matches!(self.phase, Phase::Running { .. }) {
            let seats = self.away.clone();
            self.send_to(client_id, &ServerMsg::Away { seats });
        }
    }

    /// Begins the game from the lobby: every seat rolls for who chooses who goes first, and no card
    /// is dealt until that is chosen. Writes the initial record unit to disk before changing memory.
    pub fn begin(&mut self, seed: u64) -> Result<Seq, (&'static str, &'static str)> {
        if self.is_ended() {
            return Err(("game_ended", "the game has ended"));
        }
        if self.is_started() {
            return Err(("already_started", "the game has already begun"));
        }
        if self.seats.len() < 2 {
            return Err((
                "not_enough_players",
                "at least two players are needed to begin",
            ));
        }
        if self.seats.iter().any(|s| s.deck.is_none()) {
            return Err((
                "not_ready",
                "every player needs a deck before the game begins",
            ));
        }
        if self.close_gaps().is_err() {
            return Err(("save_failed", "could not save the action"));
        }
        let start = opening::state(&self.seats, self.life);
        let Some(table) = Table::open(record_header(), start, seed) else {
            return Err((
                "not_enough_players",
                "at least two players are needed to begin",
            ));
        };
        let journal = match Journal::create(&self.dir, self.id, table.lines(), self.hooks.clone()) {
            Ok(j) => j,
            Err(_) => return Err(("save_failed", "could not save the action")),
        };
        let seq = table.lines().last().map_or(0, |l| l.seq);
        self.phase = Phase::Running { table, journal };
        self.broadcast_snapshots();
        if !self.tell_away() {
            let clients: Vec<ClientId> = self.clients.keys().copied().collect();
            clients.into_iter().for_each(|id| self.send_away(id));
        }
        Ok(seq)
    }

    /// Handles a WebSocket `begin` message.
    pub fn handle_begin(&mut self, client_id: ClientId, seat: Seat, req_id: u64, seed: u64) {
        match self.begin(seed) {
            Ok(seq) => {
                self.send_to(
                    client_id,
                    &ServerMsg::Reply {
                        id: Some(req_id),
                        ok: true,
                        seq: Some(seq),
                        reason: None,
                        message: None,
                        view: None,
                    },
                );
            }
            Err((reason, message)) => {
                self.send_refusal(client_id, seat, Some(req_id), reason, message);
            }
        }
    }

    /// Handles a WebSocket `act` message: resolves own-seat id remaps, checks visibility and
    /// clashes, writes and syncs to disk, commits in memory, broadcasts per-seat deltas, and
    /// replies to the acting connection.
    pub fn handle_act(
        &mut self,
        client_id: ClientId,
        seat: Seat,
        req_id: u64,
        last_seq: Seq,
        action: Action,
    ) {
        // The one action there is before the game: it changes the table, not a record.
        if let (Phase::Lobby, Action::Rename(name)) = (&self.phase, &action) {
            match self.rename_in_lobby(seat, name) {
                Ok(()) => self.send_to(
                    client_id,
                    &ServerMsg::Reply {
                        id: Some(req_id),
                        ok: true,
                        seq: None,
                        reason: None,
                        message: None,
                        view: None,
                    },
                ),
                Err((reason, message)) => {
                    self.send_refusal(client_id, seat, Some(req_id), reason, &message);
                }
            }
            return;
        }
        let Phase::Running { table, journal } = &mut self.phase else {
            let (reason, msg) = if self.is_ended() {
                ("game_ended", "the game has ended")
            } else {
                ("not_started", "the game has not begun yet")
            };
            self.send_refusal(client_id, seat, Some(req_id), reason, msg);
            return;
        };

        let current_seq = table.lines().last().map_or(0, |l| l.seq);
        if last_seq > current_seq {
            self.send_refusal(
                client_id,
                seat,
                Some(req_id),
                "bad_message",
                "could not read that message",
            );
            return;
        }

        // Only the winner of the roll chooses, unless they have lost connection.
        if let Action::First(_) = action
            && let Some(winner) = table.chooser()
            && winner != seat
            && self.clients.values().any(|c| c.seat == winner)
        {
            self.send_refusal(
                client_id,
                seat,
                Some(req_id),
                "not_yours_to_choose",
                "the winner of the roll chooses who goes first",
            );
            return;
        }

        let prepared = match prepare_action(table, seat, last_seq, action) {
            Ok(a) => a,
            Err(PrepError::NoSuchCard) => {
                self.send_refusal(
                    client_id,
                    seat,
                    Some(req_id),
                    refusal_code(Refusal::NoSuchCard),
                    &Refusal::NoSuchCard.to_string(),
                );
                return;
            }
            Err(PrepError::Clash(what)) => {
                self.send_refusal(client_id, seat, Some(req_id), "clash", what);
                return;
            }
            Err(PrepError::Table(r)) => {
                self.send_refusal(
                    client_id,
                    seat,
                    Some(req_id),
                    refusal_code(r),
                    &r.to_string(),
                );
                return;
            }
        };

        let connected_seats: HashSet<Seat> = self.clients.values().map(|c| c.seat).collect();
        let before_views: HashMap<Seat, record::View> = connected_seats
            .iter()
            .map(|&s| (s, table.state().seen_by(s)))
            .collect();

        let outcome = table.act_if_saved(seat, prepared, |added| journal.append_unit(added));
        match outcome {
            Err(_) => {
                self.send_refusal(
                    client_id,
                    seat,
                    Some(req_id),
                    "save_failed",
                    "could not save the action",
                );
            }
            Ok(Err(refusal)) => {
                self.send_refusal(
                    client_id,
                    seat,
                    Some(req_id),
                    refusal_code(refusal),
                    &refusal.to_string(),
                );
            }
            Ok(Ok(added)) => {
                let new_seq = table.lines().last().map_or(0, |l| l.seq);
                if !added.is_empty() {
                    let event_seq = added[0].seq;
                    let marks = table.marks();
                    let (undone, stays) = (marks.put_back(), marks.stays());
                    let mut encoded_per_seat: HashMap<Seat, String> = HashMap::new();
                    for (&s, before) in &before_views {
                        let after = table.state().seen_by(s);
                        let delta = ViewDelta::between(before, &after);
                        let text = table.text_for(s, event_seq).unwrap_or_default();
                        let moves = table.moves_for(s, event_seq);
                        let pointed = table.pointed_for(s, event_seq);
                        let shown = table.shown_for(s, event_seq);
                        let update = ServerMsg::Update {
                            seq: new_seq,
                            delta,
                            log: Box::new(LogEntry {
                                cards: marks.cards(s, event_seq),
                                ..log_entry(table, event_seq, text)
                            }),
                            moves,
                            pointed,
                            shown,
                            undone: undone.clone(),
                            stays: stays.clone(),
                        };
                        if let Ok(json) = serde_json::to_string(&update) {
                            encoded_per_seat.insert(s, json);
                        }
                    }
                    for client in self.clients.values() {
                        if let Some(json) = encoded_per_seat.get(&client.seat) {
                            let _ = client.tx.send(json.clone());
                        }
                    }
                }
                self.send_to(
                    client_id,
                    &ServerMsg::Reply {
                        id: Some(req_id),
                        ok: true,
                        seq: Some(new_seq),
                        reason: None,
                        message: None,
                        view: None,
                    },
                );
            }
        }
    }

    /// Handles a WebSocket `undo_info` query: says which line Undo would put back on `card` and
    /// its text for `seat`, or why it cannot.
    pub fn handle_undo_info(
        &mut self,
        client_id: ClientId,
        seat: Seat,
        req_id: u64,
        card: ObjectId,
    ) {
        let Phase::Running { table, .. } = &self.phase else {
            let (reason, message) = if self.is_ended() {
                ("game_ended", "the game has ended")
            } else {
                ("not_started", "the game has not begun yet")
            };
            self.send_to(
                client_id,
                &ServerMsg::UndoInfo {
                    id: req_id,
                    ok: false,
                    line: None,
                    text: None,
                    reason: Some(reason.into()),
                    message: Some(message.into()),
                },
            );
            return;
        };
        let msg = match table.last_on(seat, card) {
            Err(r) => ServerMsg::UndoInfo {
                id: req_id,
                ok: false,
                line: None,
                text: None,
                reason: Some(refusal_code(r).into()),
                message: Some(r.to_string()),
            },
            Ok(None) => ServerMsg::UndoInfo {
                id: req_id,
                ok: false,
                line: None,
                text: None,
                reason: Some("nothing_to_undo".into()),
                message: Some("nothing to put back on that card".into()),
            },
            Ok(Some(line)) => match table.can_undo(seat, line, Some(vec![card])) {
                Ok(()) => ServerMsg::UndoInfo {
                    id: req_id,
                    ok: true,
                    line: Some(line),
                    text: Some(table.text_for(seat, line).unwrap_or_default()),
                    reason: None,
                    message: None,
                },
                Err(r) => ServerMsg::UndoInfo {
                    id: req_id,
                    ok: false,
                    line: None,
                    text: None,
                    reason: Some(refusal_code(r).into()),
                    message: Some(r.to_string()),
                },
            },
        };
        self.send_to(client_id, &msg);
    }

    /// Handles a WebSocket `end` request: any player still in may end the game, and once none is,
    /// any player.
    pub fn handle_end(
        &mut self,
        client_id: ClientId,
        seat: Seat,
        req_id: u64,
        how: Option<String>,
    ) {
        let Phase::Running { table, journal } = &mut self.phase else {
            let (reason, message) = if self.is_ended() {
                ("game_ended", "the game has ended")
            } else {
                ("not_started", "the game has not begun yet")
            };
            self.send_refusal(client_id, seat, Some(req_id), reason, message);
            return;
        };

        let players = &table.state().players;
        let out = players.get(&seat).is_none_or(|p| p.out);
        if out && players.values().any(|p| !p.out) {
            self.send_refusal(
                client_id,
                seat,
                Some(req_id),
                "not_in_game",
                "a player who is out may not end the game while others play",
            );
            return;
        }
        let name = players
            .get(&seat)
            .map_or_else(String::new, |p| p.name.clone());
        let by = EndedBy { seat, name };

        let how = how
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("finished")
            .to_string();

        // Step 1: append `[State, Event("end")]` unit to the running file and sync.
        let added = match table.end_if_saved(seat, &how, |lines| journal.append_unit(lines)) {
            Ok(added) => added,
            Err(_) => {
                self.send_refusal(
                    client_id,
                    seat,
                    Some(req_id),
                    "save_failed",
                    "could not save the action",
                );
                return;
            }
        };
        let end_seq = added.last().map_or(0, |l| l.seq);
        let dir = journal.dir().to_path_buf();
        let hooks = journal.hooks().clone();
        let lines = table.lines().to_vec();
        let final_state = table.state().clone();

        if hooks.on_end_step(self.id, EndStep::WroteEndLine).is_err() {
            // Simulated kill after writing the end line; do not advance memory or notify.
            return;
        }

        // Steps 2–4: compress to `.tmp`, rename to `.game.gz`, remove `.running` and `.seats.json`.
        if finish_ending(&dir, self.id, &lines, hooks.as_ref()).is_err() {
            // Either a simulated kill or a disk error after the `end` line was synced; the next
            // restart will complete the ending cleanly from the synced `.running` file.
            return;
        }

        self.phase = Phase::Ended {
            final_seq: end_seq,
            final_state,
            how: how.clone(),
            by: by.clone(),
        };

        let ended_msg = ServerMsg::Ended {
            seq: end_seq,
            how,
            by,
        };
        if let Ok(json) = serde_json::to_string(&ended_msg) {
            for client in self.clients.values() {
                let _ = client.tx.send(json.clone());
            }
        }
        self.send_to(
            client_id,
            &ServerMsg::Reply {
                id: Some(req_id),
                ok: true,
                seq: Some(end_seq),
                reason: None,
                message: None,
                view: None,
            },
        );
    }

    /// Refuses an unreadable message in fixed words without changing anything.
    pub fn handle_bad_message(&mut self, client_id: ClientId, seat: Seat, req_id: Option<u64>) {
        self.send_refusal(
            client_id,
            seat,
            req_id,
            "bad_message",
            "could not read that message",
        );
    }

    fn send_refusal(
        &self,
        client_id: ClientId,
        seat: Seat,
        req_id: Option<u64>,
        reason: &str,
        message: &str,
    ) {
        let (seq, view) = match &self.phase {
            Phase::Lobby => (None, None),
            Phase::Running { table, .. } => (
                Some(table.lines().last().map_or(0, |l| l.seq)),
                Some(Box::new(table.state().seen_by(seat))),
            ),
            Phase::Ended {
                final_seq,
                final_state,
                ..
            } => (Some(*final_seq), Some(Box::new(final_state.seen_by(seat)))),
        };
        self.send_to(
            client_id,
            &ServerMsg::Reply {
                id: req_id,
                ok: false,
                seq,
                reason: Some(reason.into()),
                message: Some(message.into()),
                view,
            },
        );
    }

    fn send_to(&self, client_id: ClientId, msg: &ServerMsg) {
        if let Some(client) = self.clients.get(&client_id) {
            send_msg(&client.tx, msg);
        }
    }

    fn broadcast_lobby(&self) {
        for client in self.clients.values() {
            send_msg(&client.tx, &self.lobby_message(client.seat));
        }
    }

    fn broadcast_snapshots(&self) {
        let Phase::Running { table, .. } = &self.phase else {
            return;
        };
        let mut per_seat: HashMap<Seat, String> = HashMap::new();
        for client in self.clients.values() {
            let json = per_seat.entry(client.seat).or_insert_with(|| {
                serde_json::to_string(&snapshot_for(table, client.seat)).unwrap_or_default()
            });
            if !json.is_empty() {
                let _ = client.tx.send(json.clone());
            }
        }
    }
}

/// Line `seq` as the page's log holds it, in the words `text` for one seat.
fn log_entry(table: &Table, seq: Seq, text: String) -> LogEntry {
    let at = usize::try_from(seq).unwrap_or(usize::MAX);
    let event = match table.lines().get(at).map(|line| &line.what) {
        Some(What::Event(event)) => Some(event),
        _ => None,
    };
    let next = table.lines().get(at.saturating_add(1));
    let name = event.map_or_else(String::new, |e| e.name.clone());
    LogEntry {
        seq,
        text,
        by: table.by(seq),
        undoes: table.undoes(seq),
        player: event.filter(|e| e.name == "out").and_then(|e| e.player()),
        event: name,
        turned: next.is_some_and(|line| matches!(line.what, What::State(_))),
        cards: Vec::new(),
    }
}

fn snapshot_for(table: &Table, seat: Seat) -> ServerMsg {
    let seq = table.lines().last().map_or(0, |l| l.seq);
    let marks = table.marks();
    let mut log = Vec::new();
    // The ids that have changed, where the seat may know both: what a page open all along has heard.
    let mut renamed = HashMap::new();
    for line in table.lines() {
        if matches!(line.what, What::Event(_))
            && let Some(text) = table.text_for(seat, line.seq)
        {
            for moved in table.moves_for(seat, line.seq) {
                if let (Some(from), Some(to)) = (moved.from_id, moved.to_id)
                    && from != to
                {
                    renamed.insert(from, to);
                }
            }
            log.push(LogEntry {
                cards: marks.cards(seat, line.seq),
                ..log_entry(table, line.seq, text)
            });
        }
    }
    for id in log.iter_mut().flat_map(|l| &mut l.cards) {
        while let Some(&next) = renamed.get(id) {
            *id = next;
        }
    }
    ServerMsg::Snapshot {
        seq,
        view: Box::new(table.state().seen_by(seat)),
        log,
        undone: marks.put_back(),
        stays: marks.stays(),
    }
}

fn send_msg(tx: &mpsc::UnboundedSender<String>, msg: &ServerMsg) {
    if let Ok(json) = serde_json::to_string(msg) {
        let _ = tx.send(json);
    }
}

fn browsers_of(seat: &SeatRecord) -> Vec<RemovedBrowser> {
    if seat.browsers.is_empty() {
        vec![RemovedBrowser {
            person: seat.person.clone(),
            browser: None,
        }]
    } else {
        seat.browsers
            .iter()
            .map(|browser| RemovedBrowser {
                person: seat.person.clone(),
                browser: Some(browser.clone()),
            })
            .collect()
    }
}

const CARD_CLASH: &str = "another player changed that card";

enum PrepError {
    NoSuchCard,
    Clash(&'static str),
    Table(Refusal),
}

/// Resolves every card id referenced by `action` (remapping own-seat quick-action ids), checks
/// visibility first so hidden/missing cards always get `NoSuchCard`, and detects clashes from
/// other seats' lines after `last_seq`.
fn prepare_action(
    table: &Table,
    seat: Seat,
    last_seq: Seq,
    mut action: Action,
) -> Result<Action, PrepError> {
    let mut clashed = false;

    let mut resolve = |id: &mut ObjectId, check_clash: bool| -> Result<(), PrepError> {
        match table.resolve_for_seat(seat, last_seq, *id) {
            CardResolution::NotVisible => Err(PrepError::NoSuchCard),
            CardResolution::Clashed(cur) => {
                if check_clash {
                    clashed = true;
                }
                *id = cur;
                Ok(())
            }
            CardResolution::Ok(cur) => {
                *id = cur;
                Ok(())
            }
        }
    };

    match &mut action {
        Action::Move(m) => {
            if let Source::Cards(ids) = &mut m.from {
                for id in ids.iter_mut() {
                    resolve(id, true)?;
                }
            }
            if let Place::Spot { others, .. } = &mut m.to.place {
                for (id, _) in others.iter_mut() {
                    resolve(id, false)?;
                }
            }
        }
        Action::Card(cc) => {
            for id in cc.cards.iter_mut() {
                resolve(id, true)?;
            }
            if let Change::Attach(Some(Target::Object(host))) = &mut cc.change {
                resolve(host, true)?;
            }
        }
        Action::Combat(c) => match c {
            Combat::Attack { cards, target } => {
                for id in cards.iter_mut() {
                    resolve(id, true)?;
                }
                if let Target::Object(tid) = target {
                    resolve(tid, true)?;
                }
            }
            Combat::Block { cards, attacker } => {
                for id in cards.iter_mut() {
                    resolve(id, true)?;
                }
                resolve(attacker, true)?;
            }
            Combat::Unblock { cards } | Combat::Withdraw { cards } => {
                for id in cards.iter_mut() {
                    resolve(id, true)?;
                }
            }
            Combat::End => {}
        },
        Action::Point(p) => {
            resolve(&mut p.card, true)?;
            if let Target::Object(at) = &mut p.at {
                resolve(at, true)?;
            }
        }
        Action::Make(m) => {
            if let Make::Copy { of, .. } = m {
                resolve(of, true)?;
            }
        }
        Action::Player(pc) => match pc {
            PlayerChange::CommanderDamage { commander, .. }
                if table::player::is_named(table.state(), *commander) => {}
            PlayerChange::CommanderDamage { commander, .. }
            | PlayerChange::CommanderTax { commander, .. } => {
                // Player changes never clash between seats, but still remap own-seat id changes.
                resolve(commander, false)?;
            }
            PlayerChange::Life { .. } | PlayerChange::Counter { .. } | PlayerChange::Out { .. } => {
            }
        },
        Action::Send(s) => {
            for (id, _) in s.cards.iter_mut() {
                resolve(id, true)?;
            }
        }
        Action::Show(s) => {
            if let Shown::Cards(ids) = &mut s.what {
                for id in ids.iter_mut() {
                    resolve(id, true)?;
                }
            }
        }
        Action::Undo(u) => {
            if let Some(ids) = &mut u.only {
                for id in ids.iter_mut() {
                    resolve(id, true)?;
                }
            } else {
                table
                    .can_undo(seat, u.line, None)
                    .map_err(PrepError::Table)?;
                for cid in table.undo_clash_cards(seat, u.line) {
                    if matches!(
                        table.resolve_for_seat(seat, last_seq, cid),
                        CardResolution::Clashed(_)
                    ) {
                        clashed = true;
                    }
                }
            }
        }
        Action::Slide(s) => {
            for (id, _) in s.cards.iter_mut() {
                resolve(id, true)?;
            }
            for (id, _) in s.others.iter_mut() {
                resolve(id, false)?;
            }
        }
        // Two players passing the same turn for one who is away pass it once.
        Action::NextTurn => {
            let mut later = table.lines().iter().filter(|l| l.seq > last_seq);
            let passed = later.any(|l| {
                matches!(&l.what, What::Event(e) if e.name == "next_turn")
                    && table.by(l.seq) != Some(seat)
            });
            if passed {
                return Err(PrepError::Clash("the turn has already passed"));
            }
        }
        Action::Tidy(_)
        | Action::Rename(_)
        | Action::Chance(_)
        | Action::Look(_)
        | Action::Reveal
        | Action::Mulligan
        | Action::First(_)
        | Action::Keep
        | Action::Stop(_)
        | Action::Shuffle(_) => {}
    }

    if clashed {
        return Err(PrepError::Clash(CARD_CLASH));
    }
    Ok(action)
}

/// Recovery helper used at startup: builds a running room if possible, finishes any pending end, or
/// reports a damaged file without modifying it.
pub fn recover_game(
    dir: &std::path::Path,
    id: u64,
    next_seed: impl FnOnce() -> u64,
    hooks: Arc<dyn DiskHooks>,
) -> Result<Option<Room>, String> {
    let run_path = store::running_path(dir, id);
    let seats_path = store::seats_path(dir, id);
    let gz_path = record::file(dir, id);

    if run_path.exists() {
        let loaded = store::read_running(&run_path)?;
        if loaded.truncated {
            store::truncate_running(&run_path, loaded.valid_len)
                .map_err(|e| format!("{}: {e}", run_path.display()))?;
        }
        if loaded.lines.is_empty() {
            let _ = std::fs::remove_file(&run_path);
            if seats_path.exists() {
                let sf = store::read_seats(dir, id)?;
                return Ok(Some(Room::new_lobby(dir.to_path_buf(), sf, hooks)));
            }
            return Ok(None);
        }
        if record::ending(&loaded.lines).is_some() {
            finish_ending(dir, id, &loaded.lines, hooks.as_ref())
                .map_err(|e| format!("{}: finishing end: {e}", run_path.display()))?;
            return Ok(None);
        }
        let sf = store::read_seats(dir, id)?;
        let table = Table::from_lines(loaded.lines, next_seed())
            .map_err(|e| format!("{}: {e}", run_path.display()))?;
        let journal = Journal::open_existing(dir, id, loaded.valid_len, hooks.clone())
            .map_err(|e| format!("{}: {e}", run_path.display()))?;
        return Ok(Some(Room::new_running(
            dir.to_path_buf(),
            sf,
            table,
            journal,
            hooks,
        )));
    }

    if seats_path.exists() {
        if gz_path.exists() {
            // Crashed between removing `.running` and removing `.seats.json` during end.
            let _ = std::fs::remove_file(&seats_path);
            return Ok(None);
        }
        let sf = store::read_seats(dir, id)?;
        return Ok(Some(Room::new_lobby(dir.to_path_buf(), sf, hooks)));
    }

    Ok(None)
}
