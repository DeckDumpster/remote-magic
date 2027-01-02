//! Wire messages for HTTP and WebSocket communication, and per-seat view diffs.

use std::collections::{BTreeMap, BTreeSet};

use record::{Fact, Moment, Object, ObjectId, Player, Seat, Seq, Unseen, View};
use serde::{Deserialize, Deserializer, Serialize};
use table::{Action, CardMove, CardShow, Pointed, Refusal};

/// Public information about a seated player (never includes who holds the seat).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatPublic {
    pub seat: Seat,
    pub name: String,
    /// Whether their deck has been read.
    pub ready: bool,
}

/// What a player is told of their own deck, and nobody else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckSummary {
    pub commanders: Vec<String>,
    /// Commanders included, sideboard not.
    pub cards: u32,
}

/// One pasted list, or two that are played as one.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeckReq {
    pub lists: Vec<String>,
    /// The deck's type, in deckdumpster's word, where it is known.
    #[serde(default)]
    pub format: Option<String>,
}

/// A line of a pasted list that could not become a card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrongLine {
    /// Which list, from 0.
    pub list: usize,
    /// Its place in that list, from 1.
    pub line: usize,
    pub text: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WrongLines {
    pub wrong: Vec<WrongLine>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateTableReq {
    /// Left out, the seat goes by the account's name, or else by its place.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateTableResp {
    pub table: String,
    pub join_link: String,
    pub seat: Seat,
    pub seats: Vec<SeatPublic>,
    pub started: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinTableReq {
    /// As in [`CreateTableReq`].
    #[serde(default)]
    pub name: Option<String>,
    /// A seat the caller's account already holds, to go back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<Seat>,
}

/// A name another site knows the player by.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NameReq {
    pub name: String,
}

/// A seat to remove from a waiting table.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoveSeatReq {
    pub seat: Seat,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinTableResp {
    pub table: String,
    pub join_link: String,
    pub seat: Seat,
    pub seats: Vec<SeatPublic>,
    pub started: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TableInfoResp {
    pub table: String,
    pub life: i32,
    pub seats: Vec<SeatPublic>,
    pub started: bool,
    /// The caller's own seat, if they have one here.
    pub you: Option<Seat>,
    /// Where this browser has no seat, those the caller's account holds.
    #[serde(default)]
    pub held: Vec<Seat>,
    /// Whether this browser's seat was removed while the table waited.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

/// What the page is told of the caller.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeResp {
    /// The address of the deckdumpster that decks are read from, if one is set.
    pub deckdumpster: Option<String>,
    /// The link of the waiting table the caller had open last, if they have a seat at any.
    pub table: Option<String>,
    /// How many drafts wait for the caller's move; left out where there is no drafting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafts: Option<usize>,
}

/// Taking a finished draft to the table.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DraftTableReq {
    /// The life every player starts with, where this opens a new table.
    #[serde(default)]
    pub life: Option<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DraftTableResp {
    pub join_link: String,
}

/// Whether a table opened from the draft is waiting for its game.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DraftTableOpen {
    pub open: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BeginTableResp {
    pub started: bool,
}

/// Who ended a game.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedBy {
    pub seat: Seat,
    pub name: String,
}

/// One log entry as seen by a seat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub seq: Seq,
    pub text: String,
    /// The seat that acted, for a line a seat made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Seat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<Seq>,
    /// What kind of line it is, as the record names it.
    #[serde(default)]
    pub event: String,
    /// The player an `out` line took out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<Seat>,
    /// Whether a new turn began with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turned: bool,
    /// The cards it changed that this seat may light.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<ObjectId>,
}

/// The diff between two [`record::View`] snapshots for one seat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewDelta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moment: Option<Moment>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub players: BTreeMap<Seat, Player>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub objects: BTreeMap<ObjectId, Object>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<ObjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unseen: Option<Vec<Unseen>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub facts: BTreeMap<String, Option<Fact>>,
}

impl ViewDelta {
    /// Computes the minimal change from `before` to `after` for one seat.
    pub fn between(before: &View, after: &View) -> Self {
        let moment = (before.moment != after.moment).then(|| after.moment.clone());
        let mut players = BTreeMap::new();
        for (&seat, now) in &after.players {
            if before.players.get(&seat) != Some(now) {
                players.insert(seat, now.clone());
            }
        }
        let gone: Vec<ObjectId> = before
            .objects
            .keys()
            .filter(|id| !after.objects.contains_key(id))
            .copied()
            .collect();
        let mut objects = BTreeMap::new();
        for (&id, now) in &after.objects {
            if before.objects.get(&id) != Some(now) {
                objects.insert(id, now.clone());
            }
        }
        let unseen = (before.unseen != after.unseen).then(|| after.unseen.clone());
        let mut facts = BTreeMap::new();
        let names: BTreeSet<&String> = before.facts.keys().chain(after.facts.keys()).collect();
        for name in names {
            let now = after.facts.get(name);
            if before.facts.get(name) != now {
                facts.insert(name.clone(), now.cloned());
            }
        }
        Self {
            moment,
            players,
            objects,
            gone,
            unseen,
            facts,
        }
    }

    /// Applies this delta to a client's view snapshot.
    pub fn apply(&self, view: &mut View) {
        if let Some(moment) = &self.moment {
            view.moment = moment.clone();
        }
        for (&seat, player) in &self.players {
            view.players.insert(seat, player.clone());
        }
        for id in &self.gone {
            view.objects.remove(id);
        }
        for (&id, obj) in &self.objects {
            view.objects.insert(id, obj.clone());
        }
        if let Some(unseen) = &self.unseen {
            view.unseen = unseen.clone();
        }
        for (name, val) in &self.facts {
            match val {
                Some(fact) => {
                    view.facts.insert(name.clone(), fact.clone());
                }
                None => {
                    view.facts.remove(name);
                }
            }
        }
    }
}

/// Messages sent by a browser page over the WebSocket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    Begin {
        id: u64,
    },
    Act {
        id: u64,
        last_seq: Seq,
        action: Action,
    },
    UndoInfo {
        id: u64,
        card: ObjectId,
    },
    End {
        id: u64,
        #[serde(default)]
        how: Option<String>,
    },
    /// Answers a `ping`.
    Pong,
}

/// Messages sent by the server over the WebSocket.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Lobby {
        table: String,
        life: i32,
        you: Seat,
        /// The receiver's own deck, once read.
        yours: Option<DeckSummary>,
        /// Whether this seat may remove other seats while the table waits.
        #[serde(default)]
        can_remove: bool,
        seats: Vec<SeatPublic>,
        started: bool,
    },
    Snapshot {
        seq: Seq,
        view: Box<View>,
        log: Vec<LogEntry>,
        /// The lines that have been put back.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        undone: Vec<Seq>,
        /// The lines that can never be put back.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        stays: Vec<Seq>,
    },
    Update {
        seq: Seq,
        delta: ViewDelta,
        log: Box<LogEntry>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        moves: Vec<CardMove>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pointed: Option<Pointed>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shown: Option<CardShow>,
        /// The lines that have been put back, as they stand after this one.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        undone: Vec<Seq>,
        /// The lines that can never be put back, as they stand after this one.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        stays: Vec<Seq>,
    },
    Reply {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<Seq>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<Box<View>>,
    },
    UndoInfo {
        id: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<Seq>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    Ended {
        seq: Seq,
        how: String,
        by: EndedBy,
    },
    /// The seats with no connection.
    Away {
        seats: Vec<Seat>,
    },
    /// This seat was removed from the waiting table.
    Removed,
    /// Asks for a `pong`, to hear that the connection still carries.
    Ping,
}

// Custom Deserialize avoids serde's internally-tagged `Content` buffer, which rejects integer map
// keys (`BTreeMap<Seat, Player>`, `BTreeMap<ObjectId, Object>`) encoded as JSON strings.
impl<'de> Deserialize<'de> for ServerMsg {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        let value = serde_json::Value::deserialize(deserializer)?;
        let kind = value
            .get("type")
            .and_then(|v| v.as_str())
            .ok_or_else(|| D::Error::missing_field("type"))?
            .to_string();
        match kind.as_str() {
            "lobby" => {
                #[derive(Deserialize)]
                struct Body {
                    table: String,
                    life: i32,
                    you: Seat,
                    yours: Option<DeckSummary>,
                    #[serde(default)]
                    can_remove: bool,
                    seats: Vec<SeatPublic>,
                    started: bool,
                }
                let b: Body = serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(ServerMsg::Lobby {
                    table: b.table,
                    life: b.life,
                    you: b.you,
                    yours: b.yours,
                    can_remove: b.can_remove,
                    seats: b.seats,
                    started: b.started,
                })
            }
            "snapshot" => {
                #[derive(Deserialize)]
                struct Body {
                    seq: Seq,
                    view: Box<View>,
                    log: Vec<LogEntry>,
                    #[serde(default)]
                    undone: Vec<Seq>,
                    #[serde(default)]
                    stays: Vec<Seq>,
                }
                let b: Body = serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(ServerMsg::Snapshot {
                    seq: b.seq,
                    view: b.view,
                    log: b.log,
                    undone: b.undone,
                    stays: b.stays,
                })
            }
            "update" => {
                #[derive(Deserialize)]
                struct Body {
                    seq: Seq,
                    delta: ViewDelta,
                    log: Box<LogEntry>,
                    #[serde(default)]
                    moves: Vec<CardMove>,
                    #[serde(default)]
                    pointed: Option<Pointed>,
                    #[serde(default)]
                    shown: Option<CardShow>,
                    #[serde(default)]
                    undone: Vec<Seq>,
                    #[serde(default)]
                    stays: Vec<Seq>,
                }
                let b: Body = serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(ServerMsg::Update {
                    seq: b.seq,
                    delta: b.delta,
                    log: b.log,
                    moves: b.moves,
                    pointed: b.pointed,
                    shown: b.shown,
                    undone: b.undone,
                    stays: b.stays,
                })
            }
            "reply" => {
                #[derive(Deserialize)]
                struct Body {
                    #[serde(default)]
                    id: Option<u64>,
                    ok: bool,
                    #[serde(default)]
                    seq: Option<Seq>,
                    #[serde(default)]
                    reason: Option<String>,
                    #[serde(default)]
                    message: Option<String>,
                    #[serde(default)]
                    view: Option<Box<View>>,
                }
                let b: Body = serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(ServerMsg::Reply {
                    id: b.id,
                    ok: b.ok,
                    seq: b.seq,
                    reason: b.reason,
                    message: b.message,
                    view: b.view,
                })
            }
            "undo_info" => {
                #[derive(Deserialize)]
                struct Body {
                    id: u64,
                    ok: bool,
                    #[serde(default)]
                    line: Option<Seq>,
                    #[serde(default)]
                    text: Option<String>,
                    #[serde(default)]
                    reason: Option<String>,
                    #[serde(default)]
                    message: Option<String>,
                }
                let b: Body = serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(ServerMsg::UndoInfo {
                    id: b.id,
                    ok: b.ok,
                    line: b.line,
                    text: b.text,
                    reason: b.reason,
                    message: b.message,
                })
            }
            "ended" => {
                #[derive(Deserialize)]
                struct Body {
                    seq: Seq,
                    how: String,
                    by: EndedBy,
                }
                let b: Body = serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(ServerMsg::Ended {
                    seq: b.seq,
                    how: b.how,
                    by: b.by,
                })
            }
            "away" => {
                #[derive(Deserialize)]
                struct Body {
                    seats: Vec<Seat>,
                }
                let b: Body = serde_json::from_value(value).map_err(D::Error::custom)?;
                Ok(ServerMsg::Away { seats: b.seats })
            }
            "removed" => Ok(ServerMsg::Removed),
            "ping" => Ok(ServerMsg::Ping),
            other => Err(D::Error::unknown_variant(
                other,
                &[
                    "lobby",
                    "snapshot",
                    "update",
                    "reply",
                    "undo_info",
                    "ended",
                    "away",
                    "removed",
                    "ping",
                ],
            )),
        }
    }
}

/// Fixed wire code and human message for a table [`Refusal`].
pub fn refusal_code(r: Refusal) -> &'static str {
    match r {
        Refusal::NoSuchCard => "no_such_card",
        Refusal::NoSuchSeat => "no_such_seat",
        Refusal::NotThatMany => "not_that_many",
        Refusal::NamedTwice => "named_twice",
        Refusal::NoSuchZone => "no_such_zone",
        Refusal::NoSuchSpot => "no_such_spot",
        Refusal::NoSuchLine => "no_such_line",
        Refusal::NotMoved => "not_moved",
        Refusal::NotYours => "not_yours",
        Refusal::AlreadyUndone => "already_undone",
        Refusal::MovedAgain => "moved_again",
        Refusal::ChangedAgain => "changed_again",
        Refusal::Shuffled => "shuffled",
        Refusal::ShuffleStays => "shuffle_stays",
        Refusal::NothingMoved => "nothing_moved",
        Refusal::NotInLibrary => "not_in_library",
        Refusal::NothingRevealed => "nothing_revealed",
        Refusal::NotYourCard => "not_your_card",
        Refusal::WrongZone => "wrong_zone",
        Refusal::NotKnown => "not_known",
        Refusal::FaceDown => "face_down",
        Refusal::AttachLoop => "attach_loop",
        Refusal::NotAttacking => "not_attacking",
        Refusal::NotACommander => "not_a_commander",
        Refusal::TooFewSides => "too_few_sides",
        Refusal::EmptyZone => "empty_zone",
        Refusal::LaterTurn => "later_turn",
        Refusal::NoSuchToken => "no_such_token",
        Refusal::ChooseFirst => "choose_first",
        Refusal::AlreadyChosen => "already_chosen",
        Refusal::KeepFirst => "keep_first",
        Refusal::GameBegun => "game_begun",
        Refusal::OutOfGame => "out_of_game",
        Refusal::EmptyName => "empty_name",
    }
}
