//! Wire messages for HTTP and WebSocket communication, and per-seat view diffs.

use std::collections::{BTreeMap, BTreeSet};

use record::{Fact, Moment, Object, ObjectId, Player, Seat, Seq, Unseen, View};
use serde::{Deserialize, Serialize};
use table::{Action, CardMove, Refusal};

/// Public information about a seated player (never includes the seat's secret).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatPublic {
    pub seat: Seat,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateTableReq {
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateTableResp {
    pub table: String,
    pub join_link: String,
    pub seat: Seat,
    pub secret: String,
    pub seats: Vec<SeatPublic>,
    pub started: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinTableReq {
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinTableResp {
    pub table: String,
    pub join_link: String,
    pub seat: Seat,
    pub secret: String,
    pub seats: Vec<SeatPublic>,
    pub started: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TableInfoResp {
    pub table: String,
    pub seats: Vec<SeatPublic>,
    pub started: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BeginTableReq {
    #[serde(default)]
    pub secret: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BeginTableResp {
    pub started: bool,
}

/// One log entry as seen by a seat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub seq: Seq,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<Seq>,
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
}

/// Messages sent by the server over the WebSocket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Lobby {
        table: String,
        you: Seat,
        seats: Vec<SeatPublic>,
        started: bool,
    },
    Snapshot {
        seq: Seq,
        view: Box<View>,
        log: Vec<LogEntry>,
    },
    Update {
        seq: Seq,
        delta: ViewDelta,
        log: LogEntry,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        moves: Vec<CardMove>,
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
    },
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
    }
}
