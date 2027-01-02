//! End-to-end tests for `crates/play` over real TCP and WebSocket sockets:
//! multi-seat play, lobby & seats, loopback-only reach, clashes & quick actions,
//! reconnects, failed writes, damaged files, kills between any two writes (including
//! inside a two-line `next_turn`, at every step of ending, and real `SIGKILL`),
//! and exhaustive byte-level leak checks on every frame sent to every seat.

mod scryfall;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, BufReader};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_tungstenite::tokio::{ConnectStream, connect_async};
use futures_util::StreamExt;
use play::protocol::{
    ClientMsg, CreateTableResp, DeckSummary, JoinTableResp, ServerMsg, TableInfoResp, WrongLines,
};
use play::store::{self, DiskHooks, EndStep, WritePlan};
use play::{BROWSER_COOKIE, Config, Server, StartedTable, parse_listen_addr};
use record::{
    Card, Known, Looks, Moment, Object, ObjectId, Player, Seat, Seq, State, Target, View, What,
    ZoneKind,
};
use table::{
    Action, CardChange, Chance, Change, Combat, Dest, Last, Look, Make, Move, Place, PlayerChange,
    Send as SendAction, Show, Shown, Source, To, Undo,
};
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tungstenite::Message;
use tungstenite::client::IntoClientRequest;
use tungstenite::handshake::client::Request;

use ZoneKind::{Battlefield, Exile, Graveyard, Hand, Library, Stack};

type WsStream = async_tungstenite::WebSocketStream<ConnectStream>;

fn cookie(token: &str) -> String {
    format!("{BROWSER_COOKIE}={token}")
}

/// A socket to the table at `base`, as the browser holding `token` opens it.
fn ws_request(base: &str, join_id: &str, token: &str) -> Request {
    let url = format!("{base}/api/tables/{join_id}/ws").replacen("http://", "ws://", 1);
    let mut request = url.into_client_request().unwrap();
    let cookie = cookie(token).parse().unwrap();
    request.headers_mut().insert("cookie", cookie);
    request
}

struct LiveServer {
    addr: SocketAddr,
    server: Server,
    task: JoinHandle<()>,
}

impl LiveServer {
    /// Serves with a clock that stands still, so that however slow the machine, no ping comes
    /// between the messages a test compares and no client it leaves idle is let go.
    async fn start(config: Config) -> (Self, play::StartupReport) {
        let clock = Arc::new(Hands::default());
        Self::start_by(Config { clock, ..config }).await
    }

    /// Serves with the clock `config` has.
    async fn start_by(config: Config) -> (Self, play::StartupReport) {
        let (server, report) = Server::open(config).expect("open server");
        let listener = server
            .bind(parse_listen_addr("127.0.0.1", 0).unwrap())
            .await
            .expect("bind");
        let addr = listener.local_addr().unwrap();
        let srv = server.clone();
        let task = tokio::spawn(async move {
            let _ = srv.serve(listener).await;
        });
        (Self { addr, server, task }, report)
    }

    fn ws_url(&self, join_id: &str, token: &str) -> Request {
        ws_request(&format!("http://{}", self.addr), join_id, token)
    }

    fn stop(self) {
        self.task.abort();
    }
}

struct Client {
    ws: WsStream,
    raw_frames: Vec<String>,
    view: Option<View>,
    last_seq: Seq,
    next_id: u64,
    /// The seats last said to have no connection.
    away: Vec<Seat>,
}

impl Client {
    async fn connect(request: Request) -> Self {
        let (ws, _resp) = connect_async(request).await.expect("ws connect");
        Self {
            ws,
            raw_frames: Vec::new(),
            view: None,
            last_seq: 0,
            next_id: 1,
            away: Vec::new(),
        }
    }

    /// The next message of the game itself: pings are answered and news of who is away kept.
    async fn recv(&mut self) -> ServerMsg {
        loop {
            match self.recv_any().await {
                ServerMsg::Ping => self.send_msg(&ClientMsg::Pong).await,
                ServerMsg::Away { seats } => self.away = seats,
                msg => return msg,
            }
        }
    }

    async fn recv_any(&mut self) -> ServerMsg {
        let frame = tokio::time::timeout(Duration::from_secs(5), self.ws.next())
            .await
            .expect("ws recv timeout")
            .expect("ws stream ended")
            .expect("ws frame err");
        let Message::Text(text) = frame else {
            panic!("expected text frame, got {frame:?}");
        };
        let s = text.to_string();
        self.raw_frames.push(s.clone());
        let msg: ServerMsg = serde_json::from_str(&s).expect("parse ServerMsg");
        match &msg {
            ServerMsg::Snapshot { seq, view, .. } => {
                self.last_seq = *seq;
                self.view = Some((**view).clone());
            }
            ServerMsg::Update { seq, delta, .. } => {
                self.last_seq = *seq;
                if let Some(view) = self.view.as_mut() {
                    delta.apply(view);
                }
            }
            ServerMsg::Reply {
                ok: false,
                seq: Some(seq),
                view: Some(view),
                ..
            } => {
                self.last_seq = *seq;
                self.view = Some((**view).clone());
            }
            _ => {}
        }
        msg
    }

    async fn try_recv_none(&mut self) {
        let res = tokio::time::timeout(Duration::from_millis(80), self.recv()).await;
        assert!(res.is_err(), "expected no message, got {res:?}");
    }

    /// Reads until told that exactly `seats` are away.
    async fn told_away(&mut self, seats: &[Seat]) {
        loop {
            if let ServerMsg::Away { seats: told } = self.recv_any().await
                && told == seats
            {
                return;
            }
        }
    }

    /// Answers a ping, and waits until the server has read the answer.
    async fn pong(&mut self) {
        while !matches!(self.recv_any().await, ServerMsg::Ping) {}
        self.send_msg(&ClientMsg::Pong).await;
        self.spoken().await;
    }

    /// Says something, and waits until the server has read it.
    async fn spoken(&mut self) {
        self.send_raw("not a message").await;
        while !matches!(self.recv().await, ServerMsg::Reply { .. }) {}
    }

    async fn send_msg(&mut self, msg: &ClientMsg) {
        let text = serde_json::to_string(msg).unwrap();
        self.ws.send(Message::Text(text.into())).await.unwrap();
    }

    async fn send_raw(&mut self, text: &str) {
        self.ws
            .send(Message::Text(text.to_string().into()))
            .await
            .unwrap();
    }

    async fn send_act(&mut self, last_seq: Seq, action: Action) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send_msg(&ClientMsg::Act {
            id,
            last_seq,
            action,
        })
        .await;
        id
    }

    async fn act_ok(&mut self, action: Action) -> (ServerMsg, ServerMsg) {
        let id = self.send_act(self.last_seq, action).await;
        let mut update = None;
        loop {
            let msg = self.recv().await;
            match &msg {
                ServerMsg::Update { .. } => update = Some(msg),
                ServerMsg::Reply {
                    id: Some(rid), ok, ..
                } if *rid == id => {
                    assert!(*ok, "expected ok reply, got {msg:?}");
                    return (update.unwrap_or_else(|| msg.clone()), msg);
                }
                _ => {}
            }
        }
    }

    async fn wait_reply(&mut self, want_id: u64) -> ServerMsg {
        loop {
            let msg = self.recv().await;
            if let ServerMsg::Reply { id: Some(rid), .. } = &msg
                && *rid == want_id
            {
                return msg;
            }
        }
    }

    async fn close(mut self) {
        let _ = self.ws.close(None).await;
    }
}

/// Each seat keeps its opening hand on its connection, so that turn 1 begins, and then every one of
/// them has heard all of it. Any other connection has one update to hear for each.
async fn keep_all(seats: &mut [&mut Client]) {
    let all = seats.len();
    for seat in seats.iter_mut() {
        seat.act_ok(Action::Keep).await;
    }
    for (at, seat) in seats.iter_mut().enumerate() {
        for _ in at + 1..all {
            assert!(matches!(seat.recv().await, ServerMsg::Update { .. }));
        }
    }
}

fn known_in(zone: ZoneKind, owner: Seat) -> Known {
    match zone {
        Library => Known::Only(BTreeSet::new()),
        Hand => Known::Only([owner].into()),
        _ => Known::All,
    }
}

fn make_game(seats: Seat) -> State {
    let mut state = State::default();
    let names = ["Ann", "Bo", "Cy", "Dee"];
    for seat in 0..seats {
        state.players.insert(
            seat,
            Player {
                name: names[seat as usize].into(),
                life: 40,
                out: false,
                counters: BTreeMap::new(),
                mana: BTreeMap::new(),
                facts: BTreeMap::new(),
            },
        );
    }
    state.moment = Moment {
        turn: 1,
        active: Some(0),
        step: String::new(),
        priority: None,
    };
    state
}

fn add_card(
    state: &mut State,
    owner: Seat,
    zone: ZoneKind,
    name: &str,
    kind: &str,
    id_base: ObjectId,
) -> ObjectId {
    let id = state
        .objects
        .keys()
        .next_back()
        .map_or(id_base, |id| id + 1);
    let place = state
        .objects
        .values()
        .filter(|o| o.zone == zone && (zone == Stack || o.controller == owner))
        .count() as u32;
    let object = Object {
        kind: "card".into(),
        owner,
        controller: owner,
        zone,
        place,
        seen: known_in(zone, owner),
        looks: Looks {
            name: name.into(),
            types: vec![kind.into()],
            power: (kind == "Creature").then(|| "2".into()),
            toughness: (kind == "Creature").then(|| "2".into()),
            ..Looks::default()
        },
        card: Some(Card {
            id: name.into(),
            name: name.into(),
        }),
        card_known: known_in(zone, owner),
        tapped: false,
        damage: 0,
        counters: BTreeMap::new(),
        links: Vec::new(),
        // Said to be for everyone, so the leak search sees that the table holds it back.
        facts: [(
            "pictures".to_string(),
            record::Fact {
                value: serde_json::json!({ "art": format!("/pictures/{name}") }),
                known: Known::All,
            },
        )]
        .into(),
    };
    state.objects.insert(id, object);
    id
}

fn move_cards(ids: &[ObjectId], seat: Seat, zone: ZoneKind, place: Place) -> Action {
    Action::Move(Move {
        from: Source::Cards(ids.to_vec()),
        to: To {
            seat,
            zone,
            place,
            tapped: false,
            face_down: false,
        },
    })
}

fn tap(ids: &[ObjectId], tapped: bool) -> Action {
    Action::Card(CardChange {
        cards: ids.to_vec(),
        change: Change::Tap(tapped),
    })
}

fn counter(ids: &[ObjectId], name: &str, delta: i32) -> Action {
    Action::Card(CardChange {
        cards: ids.to_vec(),
        change: Change::Counter {
            name: name.into(),
            delta,
        },
    })
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

fn create_via_http(base: &str, token: &str, name: &str) -> (u16, String) {
    let body = serde_json::json!({ "name": name }).to_string();
    let mut resp = http_agent()
        .post(&format!("{base}/api/tables"))
        .header("cookie", &cookie(token))
        .header("content-type", "application/json")
        .send(&body)
        .unwrap();
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().unwrap();
    (status, body)
}

fn join_via_http(base: &str, join_id: &str, token: &str, name: &str) -> (u16, String) {
    let body = serde_json::json!({ "name": name }).to_string();
    let mut resp = http_agent()
        .post(&format!("{base}/api/tables/{join_id}/join"))
        .header("cookie", &cookie(token))
        .header("content-type", "application/json")
        .send(&body)
        .unwrap();
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().unwrap();
    (status, body)
}

fn get_via_http(base: &str, path: &str) -> (u16, String) {
    let mut resp = http_agent().get(&format!("{base}{path}")).call().unwrap();
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().unwrap();
    (status, body)
}

fn deck_via_http(base: &str, join_id: &str, token: &str, lists: &[&str]) -> (u16, String) {
    let mut resp = http_agent()
        .post(&format!("{base}/api/tables/{join_id}/deck"))
        .header("cookie", &cookie(token))
        .header("content-type", "application/json")
        .send(&serde_json::json!({ "lists": lists }).to_string())
        .unwrap();
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().unwrap();
    (status, body)
}

fn leave_via_http(base: &str, join_id: &str, token: &str) -> u16 {
    let resp = http_agent()
        .post(&format!("{base}/api/tables/{join_id}/leave"))
        .header("cookie", &cookie(token))
        .send_empty()
        .unwrap();
    resp.status().as_u16()
}

fn remove_via_http(base: &str, join_id: &str, token: &str, seat: Seat) -> u16 {
    let body = serde_json::json!({ "seat": seat }).to_string();
    let resp = http_agent()
        .post(&format!("{base}/api/tables/{join_id}/remove"))
        .header("cookie", &cookie(token))
        .header("content-type", "application/json")
        .send(&body)
        .unwrap();
    resp.status().as_u16()
}

fn info_via_http(base: &str, join_id: &str, token: &str) -> TableInfoResp {
    let mut resp = http_agent()
        .get(&format!("{base}/api/tables/{join_id}"))
        .header("cookie", &cookie(token))
        .call()
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    serde_json::from_str(&resp.body_mut().read_to_string().unwrap()).unwrap()
}

/// The link of the waiting table the browser holding `token` is sent to.
fn waiting_via_http(base: &str, token: &str) -> Option<String> {
    let mut resp = http_agent()
        .get(&format!("{base}/api/me"))
        .header("cookie", &cookie(token))
        .call()
        .unwrap();
    let text = resp.body_mut().read_to_string().unwrap();
    let me: serde_json::Value = serde_json::from_str(&text).unwrap();
    me["table"].as_str().map(str::to_string)
}

/// A waiting table made by the browser holding `token`.
fn waiting_table(base: &str, token: &str) -> String {
    let (status, body) = create_via_http(base, token, token);
    assert_eq!(status, 201, "{body}");
    serde_json::from_str::<CreateTableResp>(&body)
        .unwrap()
        .table
}

/// Gives each seat a deck of no cards, which nothing is looked up for.
async fn ready(base: &str, join_id: &str, tokens: &[String]) {
    let (base, join_id) = (base.to_string(), join_id.to_string());
    let tokens = tokens.to_vec();
    tokio::task::spawn_blocking(move || {
        for token in tokens {
            let (status, body) = deck_via_http(&base, &join_id, &token, &[""]);
            assert_eq!(status, 200, "{body}");
        }
    })
    .await
    .unwrap();
}

fn begin_via_http(base: &str, join_id: &str, token: &str) -> (u16, String) {
    let mut resp = http_agent()
        .post(&format!("{base}/api/tables/{join_id}/begin"))
        .header("cookie", &cookie(token))
        .send_empty()
        .unwrap();
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().unwrap();
    (status, body)
}

/// Searches raw bytes sent to `seat` for any hidden card name (`<...>`) not known to `seat`,
/// any hidden object id (`>= 100_000`) not known to `seat`, any forbidden secret, and any raw
/// record line fields.
fn search_frame_for_leaks(
    known_names: &BTreeSet<String>,
    known_ids: &BTreeSet<ObjectId>,
    all_names: &BTreeSet<String>,
    all_ids: &BTreeSet<ObjectId>,
    forbidden_secrets: &[String],
    seat: Seat,
    frame: &str,
) -> Result<(), String> {
    for secret in forbidden_secrets {
        if frame.contains(secret) {
            return Err(format!("seat {seat} received forbidden secret in {frame}"));
        }
    }
    for raw_field in ["\"card_known\":", "\"what\":", "\"sets\":"] {
        // `card_known` exists inside `record::Object` (always normalized to `"all"` in View),
        // whereas `"what":` and `"sets":` belong only to raw `record::Line`s.
        if raw_field != "\"card_known\":" && frame.contains(raw_field) {
            return Err(format!(
                "seat {seat} received raw record field {raw_field} in {frame}"
            ));
        }
    }
    let mut rest = frame.to_string();
    for name in all_names {
        if rest.contains(name) && !known_names.contains(name) {
            return Err(format!(
                "seat {seat} leaked hidden card name {name}: {frame}"
            ));
        }
        rest = rest.replace(name, "");
    }
    for &id in all_ids {
        if known_ids.contains(&id) {
            continue;
        }
        let needle = id.to_string();
        if contains_number_token(&rest, &needle) {
            return Err(format!("seat {seat} leaked hidden object id {id}: {frame}"));
        }
    }
    Ok(())
}

fn contains_number_token(haystack: &str, digits: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(digits) {
        let abs = start + pos;
        let end = abs + digits.len();
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_digit();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_digit();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

#[tokio::test]
async fn loopback_only_reach_refuses_non_loopback_and_binary_exits() {
    let games = TempDir::new().unwrap();
    let (server, _) = Server::open(Config {
        dir: games.path().into(),
        ..Config::default()
    })
    .unwrap();
    for host in ["127.0.0.1", "::1"] {
        let addr = parse_listen_addr(host, 0).unwrap();
        assert!(play::validate_loopback(addr).is_ok());
    }
    for host in ["0.0.0.0", "::", "192.168.1.5"] {
        let addr = parse_listen_addr(host, 0).unwrap();
        assert!(server.bind(addr).await.is_err(), "{host}");
    }

    let dir = TempDir::new().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_play"))
        .args(["--addr", "0.0.0.0", "--port", "0", "--dir"])
        .arg(dir.path())
        .output()
        .expect("run play binary");
    assert!(
        !out.status.success(),
        "server must refuse to start on 0.0.0.0"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("0.0.0.0"), "stderr: {stderr}");
}

#[tokio::test]
async fn lobby_four_seats_multi_table_multi_tab_secrets_and_restart() {
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(10),
        ..Config::default()
    })
    .await;
    let base = format!("http://{}", live.addr);

    // Placeholder page served at `/`.
    let (status, html) = tokio::task::spawn_blocking({
        let base = base.clone();
        move || get_via_http(&base, "/")
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    assert!(html.contains("remote-magic"));

    // Create table 1.
    let (status, body) = tokio::task::spawn_blocking({
        let base = base.clone();
        move || create_via_http(&base, "ck-alice", "Alice")
    })
    .await
    .unwrap();
    assert_eq!(status, 201);
    let created: CreateTableResp = serde_json::from_str(&body).unwrap();
    assert_eq!(created.seat, 0);
    assert!(!created.started);

    // Join link serves the page.
    let (status, page_html) = tokio::task::spawn_blocking({
        let base = base.clone();
        let link = created.join_link.clone();
        move || get_via_http(&base, &link)
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    assert!(page_html.contains("remote-magic"));

    // A browser with no seat gets none on WS and cannot begin.
    let bad_ws = connect_async(live.ws_url(&created.table, "ck-stranger")).await;
    assert!(bad_ws.is_err(), "a stranger must be rejected on WS");
    let (status, _) = tokio::task::spawn_blocking({
        let base = base.clone();
        let tid = created.table.clone();
        move || begin_via_http(&base, &tid, "ck-stranger")
    })
    .await
    .unwrap();
    assert_eq!(status, 403);

    // Cannot begin with only 1 player seated.
    let (status, _) = tokio::task::spawn_blocking({
        let base = base.clone();
        let tid = created.table.clone();
        move || begin_via_http(&base, &tid, "ck-alice")
    })
    .await
    .unwrap();
    assert_eq!(status, 409);

    // Restart server while table 1 is still in lobby: join link and seat 0 survive!
    live.stop();
    let (live, report) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(20),
        ..Config::default()
    })
    .await;
    assert_eq!(report.loaded_tables, 1);
    assert!(report.errors.is_empty());
    let base = format!("http://{}", live.addr);

    // Seat 0 opens TWO tabs in the lobby.
    let mut tab0a = Client::connect(live.ws_url(&created.table, "ck-alice")).await;
    let mut tab0b = Client::connect(live.ws_url(&created.table, "ck-alice")).await;
    assert!(matches!(
        tab0a.recv().await,
        ServerMsg::Lobby { you: 0, .. }
    ));
    assert!(matches!(
        tab0b.recv().await,
        ServerMsg::Lobby { you: 0, .. }
    ));

    // Seats 1, 2, 3 join in order; 5th player is refused.
    let secrets = ["ck-alice", "ck-bob", "ck-cy", "ck-dee"].map(String::from);
    for (idx, name) in [(1, "Bob"), (2, "Cy"), (3, "Dee")] {
        let (status, body) = tokio::task::spawn_blocking({
            let base = base.clone();
            let tid = created.table.clone();
            let token = secrets[idx as usize].clone();
            move || join_via_http(&base, &tid, &token, name)
        })
        .await
        .unwrap();
        assert_eq!(status, 200);
        let joined: JoinTableResp = serde_json::from_str(&body).unwrap();
        assert_eq!(joined.seat, idx);
        assert!(
            matches!(tab0a.recv().await, ServerMsg::Lobby { seats, .. } if seats.len() == idx as usize + 1)
        );
        assert!(
            matches!(tab0b.recv().await, ServerMsg::Lobby { seats, .. } if seats.len() == idx as usize + 1)
        );
    }
    let (status, _) = tokio::task::spawn_blocking({
        let base = base.clone();
        let tid = created.table.clone();
        move || join_via_http(&base, &tid, "ck-fifth", "Fifth")
    })
    .await
    .unwrap();
    assert_eq!(status, 409, "fifth player must be refused");
    // A seated player who joins again gets their own seat, full as the table is.
    let (status, body) = tokio::task::spawn_blocking({
        let base = base.clone();
        let tid = created.table.clone();
        move || join_via_http(&base, &tid, "ck-cy", "Cy again")
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    let again: JoinTableResp = serde_json::from_str(&body).unwrap();
    assert_eq!((again.seat, again.seats[2].name.as_str()), (2, "Cy"));

    // GET table info never exposes who holds a seat, nor the seats file a cookie.
    let (status, info_body) = tokio::task::spawn_blocking({
        let base = base.clone();
        let tid = created.table.clone();
        move || get_via_http(&base, &format!("/api/tables/{tid}"))
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    let seats_file = std::fs::read_to_string(store::seats_path(dir.path(), 1)).unwrap();
    for s in &secrets {
        assert!(!info_body.contains(s));
        assert!(!seats_file.contains(s), "cookie kept in the seats file");
    }
    let info: TableInfoResp = serde_json::from_str(&info_body).unwrap();
    assert_eq!(info.seats.len(), 4);

    // Connect seats 1, 2, 3.
    let mut c1 = Client::connect(live.ws_url(&created.table, &secrets[1])).await;
    let mut c2 = Client::connect(live.ws_url(&created.table, &secrets[2])).await;
    let mut c3 = Client::connect(live.ws_url(&created.table, &secrets[3])).await;
    for (c, seat) in [(&mut c1, 1), (&mut c2, 2), (&mut c3, 3)] {
        assert!(matches!(c.recv().await, ServerMsg::Lobby { you, .. } if you == seat));
    }

    // Nobody can begin until every seated player has a deck.
    c2.send_msg(&ClientMsg::Begin { id: 98 }).await;
    assert!(matches!(
        c2.recv().await,
        ServerMsg::Reply { ok: false, reason: Some(reason), .. } if reason == "not_ready"
    ));
    ready(&base, &created.table, &secrets).await;
    for c in [&mut tab0a, &mut tab0b, &mut c1, &mut c2, &mut c3] {
        for _ in &secrets {
            assert!(matches!(c.recv().await, ServerMsg::Lobby { .. }));
        }
    }

    // Seat 2 (not creator!) begins the game over WebSocket.
    c2.send_msg(&ClientMsg::Begin { id: 99 }).await;
    for c in [&mut tab0a, &mut tab0b, &mut c1, &mut c2, &mut c3] {
        let msg = c.recv().await;
        match msg {
            ServerMsg::Snapshot { view, log, .. } => {
                assert_eq!(view.players.len(), 4);
                assert!(view.players.values().all(|p| p.life == 20));
                assert!(view.objects.is_empty());
                // The dice are rolled, and nobody goes first yet.
                assert_eq!(view.moment.turn, 0);
                assert_eq!(view.moment.active, None);
                assert!(log.len() >= 4);
                assert!(log.iter().all(|l| l.event == "opening_roll"));
            }
            other => panic!("expected snapshot on begin, got {other:?}"),
        }
    }
    assert!(matches!(
        c2.recv().await,
        ServerMsg::Reply {
            id: Some(99),
            ok: true,
            ..
        }
    ));

    // Second table runs concurrently on the same server.
    let (status, t2_body) = tokio::task::spawn_blocking({
        let base = base.clone();
        move || create_via_http(&base, "ck-solo", "Solo")
    })
    .await
    .unwrap();
    assert_eq!(status, 201);
    let t2: CreateTableResp = serde_json::from_str(&t2_body).unwrap();
    assert_ne!(t2.table, created.table);
    let (status, body) = tokio::task::spawn_blocking({
        let base = base.clone();
        let tid = t2.table.clone();
        move || join_via_http(&base, &tid, "ck-duo", "Duo")
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    let duo: JoinTableResp = serde_json::from_str(&body).unwrap();
    assert_eq!(duo.seat, 1);
    ready(&base, &t2.table, &["ck-solo".into(), "ck-duo".into()]).await;
    let (status, _) = tokio::task::spawn_blocking({
        let base = base.clone();
        let tid = t2.table.clone();
        move || begin_via_http(&base, &tid, "ck-solo")
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    // Joining a started table (even with <4 seats) is refused.
    let (status, _) = tokio::task::spawn_blocking({
        let base = base.clone();
        let tid = t2.table.clone();
        move || join_via_http(&base, &tid, "ck-late", "Latecomer")
    })
    .await
    .unwrap();
    assert_eq!(status, 409, "cannot join after game has begun");

    // Who goes first on table 1.
    let winner = chooser(c1.view.as_ref().unwrap());
    let chosen = match winner {
        0 => &mut tab0a,
        1 => &mut c1,
        2 => &mut c2,
        _ => &mut c3,
    };
    chosen.act_ok(Action::First(winner)).await;
    for (at, c) in [&mut tab0a, &mut tab0b, &mut c1, &mut c2, &mut c3]
        .into_iter()
        .enumerate()
    {
        // The chooser's own connection has had it already.
        if at != [0, 2, 3, 4][usize::from(winner)] {
            assert!(matches!(c.recv().await, ServerMsg::Update { .. }));
        }
    }
    keep_all(&mut [&mut tab0a, &mut c1, &mut c2, &mut c3]).await;
    for _ in 0..4 {
        assert!(matches!(tab0b.recv().await, ServerMsg::Update { .. }));
    }

    // Action on table 1 reaches BOTH of seat 0's tabs and all 3 other seats.
    c1.act_ok(Action::Player(PlayerChange::Life { seat: 1, delta: -3 }))
        .await;
    for c in [&mut tab0a, &mut tab0b, &mut c2, &mut c3] {
        let msg = c.recv().await;
        assert!(matches!(msg, ServerMsg::Update { .. }), "{msg:?}");
        assert_eq!(c.view.as_ref().unwrap().players[&1].life, 17);
    }

    // Secrets never appear in `.running` file or any frame sent to another seat.
    let running_text = std::fs::read_to_string(store::running_path(dir.path(), 1)).unwrap();
    for s in &secrets {
        assert!(!running_text.contains(s), "secret leaked to .running file");
    }
    for (idx, frames) in [
        (0, &tab0a.raw_frames),
        (1, &c1.raw_frames),
        (2, &c2.raw_frames),
        (3, &c3.raw_frames),
    ] {
        let joined = frames.join("\n");
        for (other, s) in secrets.iter().enumerate() {
            assert!(
                !joined.contains(s),
                "seat {idx} frame contained seat {other}'s secret"
            );
        }
    }

    live.stop();
}

#[tokio::test]
async fn clashes_quick_actions_play_then_tap_bad_message_and_undo_info() {
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(42),
        ..Config::default()
    })
    .await;

    let mut start = make_game(2);
    let bear = add_card(&mut start, 0, Battlefield, "Bear", "Creature", 1);
    let aura = add_card(&mut start, 1, Battlefield, "Aura", "Enchantment", 1);
    let hand_card = add_card(&mut start, 0, Hand, "Elf", "Creature", 1);
    let hand_to_lib = add_card(&mut start, 0, Hand, "Spell", "Instant", 1);
    let grave_a = add_card(&mut start, 0, Graveyard, "GraveA", "Creature", 1);
    let grave_b = add_card(&mut start, 0, Graveyard, "GraveB", "Creature", 1);
    let started: StartedTable = live.server.create_started(start).unwrap();

    let mut c0 = Client::connect(live.ws_url(&started.join_id, &started.seats[0].1)).await;
    let mut c1 = Client::connect(live.ws_url(&started.join_id, &started.seats[1].1)).await;
    assert!(matches!(c0.recv().await, ServerMsg::Snapshot { .. }));
    assert!(matches!(c1.recv().await, ServerMsg::Snapshot { .. }));
    let base_seq = c0.last_seq;

    // 1. Two players acting on one card at once (same last_seq): second clashes and gets view!
    c0.act_ok(tap(&[bear], true)).await;
    // c1 has NOT updated its last_seq yet: sends counter on Bear using stale `base_seq`.
    let clash_id = c1.send_act(base_seq, counter(&[bear], "+1/+1", 1)).await;
    let reply = c1.wait_reply(clash_id).await;
    match reply {
        ServerMsg::Reply {
            id: Some(rid),
            ok: false,
            reason: Some(reason),
            view: Some(view),
            ..
        } => {
            assert_eq!(rid, clash_id);
            assert_eq!(reason, "clash");
            assert!(
                view.objects[&bear].tapped,
                "refused page gets refreshed view"
            );
        }
        other => panic!("expected clash reply, got {other:?}"),
    }

    // 2. Counters on the same card DO clash between seats.
    let seq_now = c0.last_seq;
    c0.act_ok(counter(&[bear], "+1/+1", 2)).await;
    let c_clash_id = c1.send_act(seq_now, counter(&[bear], "+1/+1", 3)).await;
    let reply = c1.wait_reply(c_clash_id).await;
    assert!(matches!(
        reply,
        ServerMsg::Reply {
            ok: false,
            reason: Some(ref r),
            ..
        } if r == "clash"
    ));

    // 3. Card an action aims at (attachment's host) clashes when another seat changed it.
    let seq_now = c0.last_seq;
    c0.act_ok(tap(&[bear], false)).await;
    let host_clash = c1
        .send_act(
            seq_now,
            Action::Card(CardChange {
                cards: vec![aura],
                change: Change::Attach(Some(Target::Object(bear))),
            }),
        )
        .await;
    let reply = c1.wait_reply(host_clash).await;
    assert!(matches!(
        reply,
        ServerMsg::Reply {
            ok: false,
            reason: Some(ref r),
            ..
        } if r == "clash"
    ));

    // 4. Pure pile-place shift does NOT clash: c0 moves grave_a out of graveyard, c1 simultaneously
    // puts a counter on grave_b with stale `seq_now` -> succeeds!
    let seq_now = c0.last_seq;
    c0.act_ok(move_cards(&[grave_a], 0, Exile, Place::Top))
        .await;
    let id_gb = c1.send_act(seq_now, counter(&[grave_b], "time", 1)).await;
    let reply = c1.wait_reply(id_gb).await;
    assert!(
        matches!(reply, ServerMsg::Reply { ok: true, .. }),
        "{reply:?}"
    );
    let _ = c0.recv().await; // update for grave_b counter

    // 5. Life changes NEVER clash between seats: both count!
    let seq_now = c0.last_seq;
    c0.act_ok(Action::Player(PlayerChange::Life { seat: 0, delta: -4 }))
        .await;
    let life_id = c1
        .send_act(
            seq_now,
            Action::Player(PlayerChange::Life { seat: 0, delta: -5 }),
        )
        .await;
    let reply = c1.wait_reply(life_id).await;
    assert!(matches!(reply, ServerMsg::Reply { ok: true, .. }));
    let _ = c0.recv().await;
    assert_eq!(c0.view.as_ref().unwrap().players[&0].life, 31);
    assert_eq!(c1.view.as_ref().unwrap().players[&0].life, 31);

    // 6. Five quick counters from one player before hearing back -> all 5 count!
    let quick_seq = c0.last_seq;
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(c0.send_act(quick_seq, counter(&[bear], "+1/+1", 1)).await);
    }
    for id in ids {
        let r = c0.wait_reply(id).await;
        assert!(matches!(r, ServerMsg::Reply { ok: true, .. }), "{r:?}");
    }
    for _ in 0..5 {
        assert!(matches!(c1.recv().await, ServerMsg::Update { .. }));
    }
    assert_eq!(
        c0.view.as_ref().unwrap().objects[&bear].counters["+1/+1"],
        7
    );
    assert_eq!(
        c1.view.as_ref().unwrap().objects[&bear].counters["+1/+1"],
        7
    );

    // 7. A player plays a card and taps it before hearing back (using the OLD hand id!): both count!
    let play_seq = c0.last_seq;
    let play_id = c0
        .send_act(
            play_seq,
            move_cards(&[hand_card], 0, Battlefield, Place::Top),
        )
        .await;
    let tap_id = c0.send_act(play_seq, tap(&[hand_card], true)).await;
    assert!(matches!(
        c0.wait_reply(play_id).await,
        ServerMsg::Reply { ok: true, .. }
    ));
    assert!(matches!(
        c0.wait_reply(tap_id).await,
        ServerMsg::Reply { ok: true, .. }
    ));
    let _ = c1.recv().await;
    let _ = c1.recv().await;
    let elf = c0
        .view
        .as_ref()
        .unwrap()
        .objects
        .iter()
        .find(|(_, o)| o.looks.name == "Elf")
        .map(|(&id, o)| (id, o.clone()))
        .expect("Elf on battlefield");
    assert_eq!(elf.1.zone, Battlefield);
    assert!(elf.1.tapped, "quick tap after play must count");
    assert_ne!(elf.0, hand_card);

    // Moving to a hidden zone (library) does NOT remap old id for a quick tap -> NoSuchCard!
    let hid_seq = c0.last_seq;
    let to_lib_id = c0
        .send_act(hid_seq, move_cards(&[hand_to_lib], 0, Library, Place::Top))
        .await;
    let bad_tap = c0.send_act(hid_seq, tap(&[hand_to_lib], true)).await;
    assert!(matches!(
        c0.wait_reply(to_lib_id).await,
        ServerMsg::Reply { ok: true, .. }
    ));
    let r = c0.wait_reply(bad_tap).await;
    assert!(matches!(
        r,
        ServerMsg::Reply {
            ok: false,
            reason: Some(ref reason),
            ..
        } if reason == "no_such_card"
    ));
    let _ = c1.recv().await;

    // 8. `undo_info` says which line and text Undo would put back on a card, or why not.
    c0.send_msg(&ClientMsg::UndoInfo {
        id: 500,
        card: elf.0,
    })
    .await;
    match c0.recv().await {
        ServerMsg::UndoInfo {
            id: 500,
            ok: true,
            line: Some(_),
            text: Some(text),
            ..
        } => {
            assert!(text.contains("tapped Elf"), "unexpected undo text: {text}");
        }
        other => panic!("expected undo_info ok, got {other:?}"),
    }
    c0.send_msg(&ClientMsg::UndoInfo {
        id: 501,
        card: 99999,
    })
    .await;
    assert!(matches!(
        c0.recv().await,
        ServerMsg::UndoInfo {
            id: 501,
            ok: false,
            reason: Some(ref r),
            ..
        } if r == "no_such_card"
    ));

    // 9. Unreadable message refused in fixed words and changes nothing.
    c0.send_raw("{not valid json").await;
    match c0.recv().await {
        ServerMsg::Reply {
            id: None,
            ok: false,
            reason: Some(reason),
            message: Some(message),
            view: Some(_),
            ..
        } => {
            assert_eq!(reason, "bad_message");
            assert_eq!(message, "could not read that message");
        }
        other => panic!("expected bad_message reply, got {other:?}"),
    }

    live.stop();
}

#[tokio::test]
async fn the_table_and_seat_are_judged_before_the_handshake() {
    let dir = tempfile::tempdir().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().into(),
        seed: Some(1),
        ..Config::default()
    })
    .await;
    let started = live.server.create_started(make_game(2)).unwrap();
    let base = format!("http://{}", live.addr);
    let table = format!("/api/tables/{}/ws", started.join_id);
    // A plain GET, with no upgrade headers.
    for (path, expected) in [
        ("/api/tables/none/ws".to_string(), 404),
        (table.clone(), 403),
    ] {
        let base = base.clone();
        let (status, _) = tokio::task::spawn_blocking(move || get_via_http(&base, &path))
            .await
            .unwrap();
        assert_eq!(status, expected);
    }
    live.stop();
}

#[tokio::test]
async fn reconnect_receives_whole_view_and_whole_log_with_undoes() {
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(7),
        ..Config::default()
    })
    .await;

    let mut start = make_game(2);
    let bear = add_card(&mut start, 0, Battlefield, "Bear", "Creature", 1);
    let started = live.server.create_started(start).unwrap();

    let mut c0 = Client::connect(live.ws_url(&started.join_id, &started.seats[0].1)).await;
    let mut c1 = Client::connect(live.ws_url(&started.join_id, &started.seats[1].1)).await;
    assert!(matches!(c0.recv().await, ServerMsg::Snapshot { .. }));
    assert!(matches!(c1.recv().await, ServerMsg::Snapshot { .. }));

    // Disconnect c1, do actions including an undo, then reconnect c1.
    c1.close().await;
    let (upd_tap, _) = c0.act_ok(tap(&[bear], true)).await;
    let tap_seq = match upd_tap {
        ServerMsg::Update { log, .. } => {
            assert_eq!(log.by, Some(0), "the update says who acted");
            log.seq
        }
        other => panic!("{other:?}"),
    };
    c0.act_ok(counter(&[bear], "+1/+1", 2)).await;
    c0.act_ok(Action::Undo(Undo {
        line: tap_seq,
        only: None,
    }))
    .await;

    let mut c1_re = Client::connect(live.ws_url(&started.join_id, &started.seats[1].1)).await;
    match c1_re.recv().await {
        ServerMsg::Snapshot { seq, view, log, .. } => {
            assert_eq!(seq, c0.last_seq);
            assert!(!view.objects[&bear].tapped);
            assert_eq!(view.objects[&bear].counters["+1/+1"], 2);
            assert_eq!(log.len(), 3);
            assert_eq!(log[0].seq, tap_seq);
            assert_eq!(log[0].by, Some(0));
            assert_eq!(log[0].undoes, None);
            assert_eq!(log[2].undoes, Some(tap_seq));
        }
        other => panic!("expected snapshot on reconnect, got {other:?}"),
    }

    live.stop();
}

#[tokio::test]
async fn a_game_saved_in_turn_1_opens_and_has_no_mulligan() {
    let dir = TempDir::new().unwrap();
    let config = || Config {
        dir: dir.path().to_path_buf(),
        seed: Some(7),
        ..Config::default()
    };
    let (live, _) = LiveServer::start(config()).await;
    // Its state holds nothing of any opening hand, as none did before they were kept.
    let started = live.server.create_started(make_game(2)).unwrap();
    live.stop();
    let (live, _) = LiveServer::start(config()).await;
    let mut c0 = Client::connect(live.ws_url(&started.join_id, &started.seats[0].1)).await;
    assert!(matches!(c0.recv().await, ServerMsg::Snapshot { .. }));
    assert_eq!(c0.view.as_ref().unwrap().moment.turn, 1);
    assert_eq!(refused(&mut c0, Action::Mulligan).await, "game_begun");
    c0.act_ok(Action::NextTurn).await;
    live.stop();
}

struct FailNextWrite {
    armed: AtomicBool,
    plan: Mutex<WritePlan>,
}

impl FailNextWrite {
    fn new(plan: WritePlan) -> Arc<Self> {
        Arc::new(Self {
            armed: AtomicBool::new(true),
            plan: Mutex::new(plan),
        })
    }
}

impl DiskHooks for FailNextWrite {
    fn plan_unit_write(&self, _game_id: u64, _unit_bytes: &[u8]) -> WritePlan {
        if self.armed.swap(false, Ordering::SeqCst) {
            *self.plan.lock().unwrap()
        } else {
            WritePlan::Normal
        }
    }
}

#[tokio::test]
async fn failed_write_leaves_table_unchanged_and_next_action_saves() {
    let dir = TempDir::new().unwrap();
    let hooks = FailNextWrite::new(WritePlan::FailAfterBytes(17));
    // Start with NoopHooks? No, arm AFTER create_started!
    hooks.armed.store(false, Ordering::SeqCst);

    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(11),
        hooks: hooks.clone(),
        ..Config::default()
    })
    .await;

    let mut start = make_game(2);
    let bear = add_card(&mut start, 0, Battlefield, "Bear", "Creature", 1);
    let started = live.server.create_started(start).unwrap();
    let mut c0 = Client::connect(live.ws_url(&started.join_id, &started.seats[0].1)).await;
    let mut c1 = Client::connect(live.ws_url(&started.join_id, &started.seats[1].1)).await;
    assert!(matches!(c0.recv().await, ServerMsg::Snapshot { .. }));
    assert!(matches!(c1.recv().await, ServerMsg::Snapshot { .. }));

    let run_path = store::running_path(dir.path(), started.id);
    let len_before = std::fs::metadata(&run_path).unwrap().len();

    // Arm write failure for next action.
    hooks.armed.store(true, Ordering::SeqCst);
    let fail_id = c0.send_act(c0.last_seq, tap(&[bear], true)).await;
    match c0.wait_reply(fail_id).await {
        ServerMsg::Reply {
            id: Some(rid),
            ok: false,
            reason: Some(reason),
            message: Some(message),
            view: Some(view),
            ..
        } => {
            assert_eq!(rid, fail_id);
            assert_eq!(reason, "save_failed");
            assert_eq!(message, "could not save the action");
            assert!(!view.objects[&bear].tapped, "memory must not have changed");
        }
        other => panic!("expected save_failed reply, got {other:?}"),
    }
    // Other seat saw nothing!
    c1.try_recv_none().await;
    // File was cut back to the last whole action!
    assert_eq!(std::fs::metadata(&run_path).unwrap().len(), len_before);

    // Next action succeeds, saves, and reads back cleanly on restart!
    c0.act_ok(counter(&[bear], "+1/+1", 3)).await;
    assert!(matches!(c1.recv().await, ServerMsg::Update { .. }));
    live.stop();

    let (live2, report) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(12),
        ..Config::default()
    })
    .await;
    assert_eq!(report.loaded_tables, 1);
    assert!(report.errors.is_empty());
    let mut c0_re = Client::connect(live2.ws_url(&started.join_id, &started.seats[0].1)).await;
    match c0_re.recv().await {
        ServerMsg::Snapshot { view, .. } => {
            assert!(!view.objects[&bear].tapped);
            assert_eq!(view.objects[&bear].counters["+1/+1"], 3);
        }
        other => panic!("{other:?}"),
    }
    live2.stop();
}

#[tokio::test]
async fn damaged_running_file_is_left_untouched_and_other_games_start() {
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(50),
        ..Config::default()
    })
    .await;

    let mut s1 = make_game(2);
    let b1 = add_card(&mut s1, 0, Battlefield, "One", "Creature", 1);
    let t1 = live.server.create_started(s1).unwrap();

    let mut s2 = make_game(2);
    let b2 = add_card(&mut s2, 0, Battlefield, "Two", "Creature", 1);
    let t2 = live.server.create_started(s2).unwrap();

    let mut c1 = Client::connect(live.ws_url(&t1.join_id, &t1.seats[0].1)).await;
    assert!(matches!(c1.recv().await, ServerMsg::Snapshot { .. }));
    c1.act_ok(tap(&[b1], true)).await;
    c1.act_ok(counter(&[b1], "+1/+1", 1)).await;

    let mut c2 = Client::connect(live.ws_url(&t2.join_id, &t2.seats[0].1)).await;
    assert!(matches!(c2.recv().await, ServerMsg::Snapshot { .. }));
    c2.act_ok(tap(&[b2], true)).await;
    live.stop();

    // Corrupt a byte inside the first event (not the last action!) of game 1.
    let run1 = store::running_path(dir.path(), t1.id);
    let mut text = std::fs::read_to_string(&run1).unwrap();
    let idx = text.find("\"tap\"").unwrap();
    text.replace_range(idx..idx + 5, "{BAD!");
    std::fs::write(&run1, &text).unwrap();
    let damaged_bytes = std::fs::read(&run1).unwrap();

    let (live2, report) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(51),
        ..Config::default()
    })
    .await;
    assert_eq!(report.errors.len(), 1, "damaged file must be reported");
    assert_eq!(report.loaded_tables, 1, "healthy game must still load");
    assert_eq!(
        std::fs::read(&run1).unwrap(),
        damaged_bytes,
        "damaged file must be left untouched"
    );

    // Healthy game 2 still works!
    let mut c2_re = Client::connect(live2.ws_url(&t2.join_id, &t2.seats[0].1)).await;
    match c2_re.recv().await {
        ServerMsg::Snapshot { view, .. } => assert!(view.objects[&b2].tapped),
        other => panic!("{other:?}"),
    }
    // Next created game takes number 3 (never reuses 1 or 2).
    let t3 = live2.server.create_started(make_game(2)).unwrap();
    assert_eq!(t3.id, 3);
    live2.stop();
}

type CutFn = Box<dyn Fn(&[u8]) -> usize + Send + Sync>;

struct KillAtWrite {
    armed: AtomicBool,
    cut_fn: CutFn,
}

impl DiskHooks for KillAtWrite {
    fn plan_unit_write(&self, _game_id: u64, unit_bytes: &[u8]) -> WritePlan {
        if self.armed.swap(false, Ordering::SeqCst) {
            WritePlan::KillAfterBytes((self.cut_fn)(unit_bytes))
        } else {
            WritePlan::Normal
        }
    }
}

#[tokio::test]
async fn kill_inside_two_line_next_turn_recovers_no_id_reuse_and_new_seed() {
    // Test every cut point inside a two-line `next_turn` unit:
    // 0: mid-line 1, 1: right after line 1 `\n` (between the two lines!),
    // 2: mid-line 2 (`What::State`), 3: right after line 2 `\n` before the blank line.
    let cuts: Vec<(&str, CutFn)> = vec![
        ("mid-line-1", Box::new(|b| 25.min(b.len()))),
        (
            "between-line-1-and-line-2",
            Box::new(|b| b.iter().position(|&c| c == b'\n').unwrap() + 1),
        ),
        (
            "mid-line-2",
            Box::new(|b| {
                let first_nl = b.iter().position(|&c| c == b'\n').unwrap() + 1;
                (first_nl + 30).min(b.len() - 2)
            }),
        ),
        ("before-unit-blank-line", Box::new(|b| b.len() - 1)),
    ];

    for (label, cut_fn) in cuts {
        let dir = TempDir::new().unwrap();
        let hooks = Arc::new(KillAtWrite {
            armed: AtomicBool::new(false),
            cut_fn,
        });
        let (live, _) = LiveServer::start(Config {
            dir: dir.path().to_path_buf(),
            seed: Some(100),
            hooks: hooks.clone(),
            ..Config::default()
        })
        .await;

        let mut start = make_game(2);
        let bear = add_card(&mut start, 0, Battlefield, "Bear", "Creature", 1);
        let started = live.server.create_started(start).unwrap();
        let mut c0 = Client::connect(live.ws_url(&started.join_id, &started.seats[0].1)).await;
        assert!(matches!(c0.recv().await, ServerMsg::Snapshot { .. }));

        // Create a token and destroy it so its id is gone before the restart.
        c0.act_ok(Action::Make(Make::Token {
            seat: 0,
            looks: Looks {
                name: "Goblin".into(),
                types: vec!["Creature".into()],
                ..Looks::default()
            },
            count: 1,
        }))
        .await;
        let gone_token_id = c0
            .view
            .as_ref()
            .unwrap()
            .objects
            .iter()
            .find(|(_, o)| o.looks.name == "Goblin")
            .map(|(&id, _)| id)
            .unwrap();
        c0.act_ok(move_cards(&[gone_token_id], 0, Graveyard, Place::Top))
            .await;
        assert!(
            !c0.view
                .as_ref()
                .unwrap()
                .objects
                .contains_key(&gone_token_id)
        );
        c0.act_ok(tap(&[bear], true)).await;

        // Roll a die before restart.
        let mut rolls_before = Vec::new();
        for _ in 0..5 {
            let (upd, _) = c0
                .act_ok(Action::Chance(Chance::Die { sides: 10_000 }))
                .await;
            if let ServerMsg::Update { log, .. } = upd {
                rolls_before.push(log.text);
            }
        }

        // Now arm kill right inside `NextTurn` (which writes 2 lines)!
        hooks.armed.store(true, Ordering::SeqCst);
        let _ = c0.send_act(c0.last_seq, Action::NextTurn).await;
        let _ = c0.recv().await;
        // Immediately kill server without cleaning up!
        live.stop();

        // Restart with a NEW seed!
        let (live2, report) = LiveServer::start(Config {
            dir: dir.path().to_path_buf(),
            seed: Some(999),
            ..Config::default()
        })
        .await;
        assert!(report.errors.is_empty(), "{label}: {:?}", report.errors);
        assert_eq!(report.loaded_tables, 1, "{label}");

        let mut c0_re = Client::connect(live2.ws_url(&started.join_id, &started.seats[0].1)).await;
        match c0_re.recv().await {
            ServerMsg::Snapshot { view, .. } => {
                assert_eq!(
                    view.moment.turn, 1,
                    "{label}: incomplete next_turn must be cut off"
                );
                assert!(
                    view.objects[&bear].tapped,
                    "{label}: earlier actions survived"
                );
            }
            other => panic!("{label}: {other:?}"),
        }

        // Game continues: NextTurn now succeeds (passes to seat 1, then back to seat 0)!
        c0_re.act_ok(Action::NextTurn).await;
        assert_eq!(c0_re.view.as_ref().unwrap().moment.turn, 2);
        assert_eq!(c0_re.view.as_ref().unwrap().moment.active, Some(1));
        assert!(c0_re.view.as_ref().unwrap().objects[&bear].tapped);
        c0_re.act_ok(Action::NextTurn).await;
        assert_eq!(c0_re.view.as_ref().unwrap().moment.turn, 3);
        assert_eq!(c0_re.view.as_ref().unwrap().moment.active, Some(0));
        assert!(!c0_re.view.as_ref().unwrap().objects[&bear].tapped);

        // Creating a new token must NEVER reuse `gone_token_id`!
        c0_re
            .act_ok(Action::Make(Make::Token {
                seat: 0,
                looks: Looks {
                    name: "NewGoblin".into(),
                    types: vec!["Creature".into()],
                    ..Looks::default()
                },
                count: 1,
            }))
            .await;
        let new_token_id = c0_re
            .view
            .as_ref()
            .unwrap()
            .objects
            .iter()
            .find(|(_, o)| o.looks.name == "NewGoblin")
            .map(|(&id, _)| id)
            .unwrap();
        assert!(
            new_token_id > gone_token_id,
            "{label}: reused gone object id {gone_token_id} -> {new_token_id}"
        );

        // New seed gives different rolls (earlier rolls don't repeat)!
        let mut rolls_after = Vec::new();
        for _ in 0..5 {
            let (upd, _) = c0_re
                .act_ok(Action::Chance(Chance::Die { sides: 10_000 }))
                .await;
            if let ServerMsg::Update { log, .. } = upd {
                rolls_after.push(log.text);
            }
        }
        assert_ne!(
            rolls_before, rolls_after,
            "{label}: rolls repeated after restart"
        );

        // No seed in record!
        let run_text =
            std::fs::read_to_string(store::running_path(dir.path(), started.id)).unwrap();
        assert!(!run_text.contains("seed"));

        live2.stop();
    }
}

struct KillAtEndStep {
    target: EndStep,
}

impl DiskHooks for KillAtEndStep {
    fn on_end_step(&self, _game_id: u64, step: EndStep) -> io::Result<()> {
        if step == self.target {
            Err(io::Error::other("simulated kill during ending"))
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn ending_rules_record_check_and_kill_at_every_step_of_ending() {
    // Part A: normal ending rules and verification.
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(77),
        ..Config::default()
    })
    .await;

    let mut start = make_game(2);
    let bear = add_card(&mut start, 0, Battlefield, "Bear", "Creature", 1);
    let started = live.server.create_started(start).unwrap();
    let mut c0 = Client::connect(live.ws_url(&started.join_id, &started.seats[0].1)).await;
    let mut c1 = Client::connect(live.ws_url(&started.join_id, &started.seats[1].1)).await;
    assert!(matches!(c0.recv().await, ServerMsg::Snapshot { .. }));
    assert!(matches!(c1.recv().await, ServerMsg::Snapshot { .. }));

    // Seat 1 goes out.
    c1.act_ok(Action::Player(PlayerChange::Out { seat: 1 }))
        .await;
    let _ = c0.recv().await;

    // Seat 1, who is out, cannot end the game while seat 0 plays on.
    c1.send_msg(&ClientMsg::End {
        id: 2,
        how: Some("conceded".into()),
    })
    .await;
    assert!(matches!(
        c1.wait_reply(2).await,
        ServerMsg::Reply {
            ok: false,
            reason: Some(ref r),
            ..
        } if r == "not_in_game"
    ));

    // Seat 0 ends the game!
    c0.send_msg(&ClientMsg::End {
        id: 3,
        how: Some("conceded".into()),
    })
    .await;
    assert!(matches!(
        c0.recv().await,
        ServerMsg::Ended { ref how, .. } if how == "conceded"
    ));
    assert!(matches!(
        c0.recv().await,
        ServerMsg::Reply {
            id: Some(3),
            ok: true,
            ..
        }
    ));
    assert!(matches!(
        c1.recv().await,
        ServerMsg::Ended { ref how, ref by, .. }
            if how == "conceded" && by.seat == 0 && by.name == "Ann"
    ));

    // Later actions on open sockets are refused!
    let late = c0.send_act(c0.last_seq, tap(&[bear], true)).await;
    assert!(matches!(
        c0.wait_reply(late).await,
        ServerMsg::Reply {
            ok: false,
            reason: Some(ref r),
            ..
        } if r == "game_ended"
    ));

    // Asking after the table says it has ended, and not only that there is none.
    let (base, path) = (
        format!("http://{}", live.addr),
        format!("/api/tables/{}", started.join_id),
    );
    let (status, body) = tokio::task::spawn_blocking(move || get_via_http(&base, &path))
        .await
        .unwrap();
    assert_eq!(status, 410);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap(),
        serde_json::json!({ "seat": 0, "name": "Ann" })
    );

    // Verify `.game.gz` opens with `record::load`, has our Header, ends with `end` event,
    // passes `record::check` with >= 1 state compared, and running/seats files are gone!
    verify_ended_files(dir.path(), started.id, "conceded");
    live.stop();

    // Part B: Kill at EVERY step of ending, then restart and confirm recovery finishes ending!
    for step in [
        EndStep::WroteEndLine,
        EndStep::DuringGzTmp,
        EndStep::WroteGzTmp,
        EndStep::RenamedGz,
        EndStep::RemovedRunning,
    ] {
        let dir = TempDir::new().unwrap();
        let (live, _) = LiveServer::start(Config {
            dir: dir.path().to_path_buf(),
            seed: Some(88),
            hooks: Arc::new(KillAtEndStep { target: step }),
            ..Config::default()
        })
        .await;

        let mut start = make_game(2);
        add_card(&mut start, 0, Battlefield, "Bear", "Creature", 1);
        let started = live.server.create_started(start).unwrap();
        let mut c0 = Client::connect(live.ws_url(&started.join_id, &started.seats[0].1)).await;
        assert!(matches!(c0.recv().await, ServerMsg::Snapshot { .. }));
        c0.act_ok(Action::Player(PlayerChange::Out { seat: 1 }))
            .await;
        c0.send_msg(&ClientMsg::End {
            id: 10,
            how: Some("won".into()),
        })
        .await;
        // Wait briefly for the hook to abort the end mid-way, then kill the server.
        tokio::time::sleep(Duration::from_millis(50)).await;
        live.stop();

        // Restart cleanly without the kill hook: server finishes ending and does NOT reopen game!
        let (live2, report) = LiveServer::start(Config {
            dir: dir.path().to_path_buf(),
            seed: Some(89),
            ..Config::default()
        })
        .await;
        assert!(report.errors.is_empty(), "{step:?}: {:?}", report.errors);
        assert_eq!(
            report.loaded_tables, 0,
            "{step:?}: ended game must not reopen"
        );
        assert!(
            connect_async(live2.ws_url(&started.join_id, &started.seats[0].1))
                .await
                .is_err(),
            "{step:?}: ended game must not accept connections"
        );
        verify_ended_files(dir.path(), started.id, "won");
        live2.stop();
    }
}

fn verify_ended_files(dir: &Path, id: u64, expected_how: &str) {
    let gz = record::file(dir, id);
    assert!(gz.exists(), "compressed record missing: {}", gz.display());
    assert!(
        !store::running_path(dir, id).exists(),
        "running file must be gone"
    );
    assert!(
        !store::seats_path(dir, id).exists(),
        "seats file must be gone"
    );
    assert!(
        !store::gz_tmp_path(dir, id).exists(),
        "tmp gz file must be gone"
    );
    let lines = record::load(&gz).expect("record::load");
    match &lines[0].what {
        What::Header(h) => {
            assert!(h.source.starts_with("remote-magic"), "header: {h:?}");
            assert_eq!(
                h.facts.get("printed_details").map(|f| &f.value),
                Some(&serde_json::Value::Bool(true))
            );
        }
        other => panic!("expected Header at line 0, got {other:?}"),
    }
    let end_facts = record::ending(&lines).expect("missing end event");
    assert_eq!(
        end_facts.get("how").and_then(|f| f.value.as_str()),
        Some(expected_how)
    );
    assert!(matches!(
        lines.last().map(|l| &l.what),
        Some(What::Event(e)) if e.name == "end"
    ));
    let compared = record::check(&lines).expect("record::check");
    assert!(compared >= 1, "at least one state must be compared");
}

#[tokio::test]
async fn real_process_sigkill_and_restart_loses_nothing() {
    let dir = TempDir::new().unwrap();

    /// Killed however the test ends: one left running holds the test's output open.
    struct Running(std::process::Child);
    impl Drop for Running {
        fn drop(&mut self) {
            self.0.kill().ok();
            self.0.wait().ok();
        }
    }

    fn spawn_bin(dir: &Path) -> (Running, String) {
        let child = Command::new(env!("CARGO_BIN_EXE_play"))
            .args(["--addr", "127.0.0.1", "--port", "0", "--dir"])
            .arg(dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn play");
        let mut child = Running(child);
        let stdout = child.0.stdout.take().unwrap();
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("read listen line");
        let url = line
            .split_whitespace()
            .find(|w| w.starts_with("http://"))
            .expect("listen url")
            .to_string();
        (child, url)
    }

    let (child1, base1) = spawn_bin(dir.path());
    let (status, b0) = tokio::task::spawn_blocking({
        let base = base1.clone();
        move || create_via_http(&base, "ck-alice", "Alice")
    })
    .await
    .unwrap();
    assert_eq!(status, 201);
    let created: CreateTableResp = serde_json::from_str(&b0).unwrap();

    let (status, b1) = tokio::task::spawn_blocking({
        let base = base1.clone();
        let tid = created.table.clone();
        move || join_via_http(&base, &tid, "ck-bob", "Bob")
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    let joined: JoinTableResp = serde_json::from_str(&b1).unwrap();
    assert_eq!(joined.seat, 1);
    let secrets = ["ck-alice", "ck-bob"].map(String::from);
    ready(&base1, &created.table, &secrets).await;

    let (status, _) = tokio::task::spawn_blocking({
        let base = base1.clone();
        let tid = created.table.clone();
        move || begin_via_http(&base, &tid, "ck-alice")
    })
    .await
    .unwrap();
    assert_eq!(status, 200);

    let mut c0 = Client::connect(ws_request(&base1, &created.table, "ck-alice")).await;
    let ServerMsg::Snapshot { log: rolls, .. } = c0.recv().await else {
        panic!("no snapshot");
    };
    // No seed here, so either seat may have won; seat 1 has no connection, so seat 0 may choose.
    c0.act_ok(Action::First(0)).await;
    let mut c1 = Client::connect(ws_request(&base1, &created.table, "ck-bob")).await;
    assert!(matches!(c1.recv().await, ServerMsg::Snapshot { .. }));
    keep_all(&mut [&mut c1, &mut c0]).await;
    c0.act_ok(Action::Player(PlayerChange::Life { seat: 0, delta: -7 }))
        .await;
    c0.act_ok(Action::NextTurn).await;

    // Hard SIGKILL!
    drop(child1);

    // Restart binary on the exact same directory!
    let (_child2, base2) = spawn_bin(dir.path());
    let mut c0_re = Client::connect(ws_request(&base2, &created.table, "ck-alice")).await;
    let mut c1_re = Client::connect(ws_request(&base2, &created.table, "ck-bob")).await;
    match c0_re.recv().await {
        ServerMsg::Snapshot { view, log, .. } => {
            assert_eq!(view.players[&0].life, 13);
            assert_eq!(view.moment.turn, 2);
            // The rolls, the choice, both hands kept, the life and the turn.
            assert_eq!(log.len(), rolls.len() + 5);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(c1_re.recv().await, ServerMsg::Snapshot { .. }));

    // Finish the game on the restarted process and check the compressed record!
    c1_re
        .act_ok(Action::Player(PlayerChange::Out { seat: 1 }))
        .await;
    let _ = c0_re.recv().await;
    c0_re
        .send_msg(&ClientMsg::End {
            id: 50,
            how: Some("win".into()),
        })
        .await;
    assert!(matches!(c0_re.recv().await, ServerMsg::Ended { .. }));
    assert!(matches!(
        c0_re.recv().await,
        ServerMsg::Reply {
            id: Some(50),
            ok: true,
            ..
        }
    ));
    verify_ended_files(dir.path(), 1, "win");
}

#[tokio::test]
async fn a_seat_shown_a_hand_cannot_tell_which_card_left_it_over_ws() {
    let cases = [
        (Library, Place::Top, false),
        (Library, Place::Bottom, false),
        (Hand, Place::Bottom, false),
        (Battlefield, Place::Top, true),
    ];

    for (zone, place, face_down) in cases {
        let mut transcripts = Vec::new();
        for which in [0usize, 1usize] {
            let dir = TempDir::new().unwrap();
            let (live, _) = LiveServer::start(Config {
                dir: dir.path().to_path_buf(),
                seed: Some(300),
                ..Config::default()
            })
            .await;

            let mut start = make_game(3);
            let h0 = add_card(&mut start, 0, Hand, "<100001>", "Land", 100_001);
            let h1 = add_card(&mut start, 0, Hand, "<100002>", "Land", 100_001);
            let hand = [h0, h1];
            let started = live.server.create_started(start).unwrap();

            let mut c0 = Client::connect(live.ws_url(&started.join_id, &started.seats[0].1)).await;
            let mut c1 = Client::connect(live.ws_url(&started.join_id, &started.seats[1].1)).await;
            assert!(matches!(c0.recv().await, ServerMsg::Snapshot { .. }));
            assert!(matches!(c1.recv().await, ServerMsg::Snapshot { .. }));

            // Seat 0 shows hand to seat 1.
            c0.act_ok(Action::Show(Show {
                what: Shown::Hand,
                to: Some(1),
            }))
            .await;
            let _ = c1.recv().await;
            let stale_seq = c1.last_seq;
            let before_count = c1.raw_frames.len();

            // Seat 0 puts `hand[which]` into target zone.
            c0.act_ok(Action::Move(Move {
                from: Source::Cards(vec![hand[which]]),
                to: To {
                    seat: 0,
                    zone,
                    place: place.clone(),
                    tapped: false,
                    face_down,
                },
            }))
            .await;
            let _ = c1.recv().await;

            // Seat 1 probes BOTH old ids with stale `last_seq`, current `last_seq`, and `undo_info`!
            for &probe in &hand {
                let id1 = c1.send_act(stale_seq, tap(&[probe], true)).await;
                let _ = c1.wait_reply(id1).await;
                let id2 = c1.send_act(c1.last_seq, tap(&[probe], true)).await;
                let _ = c1.wait_reply(id2).await;
                let ui = c1.next_id;
                c1.next_id += 1;
                c1.send_msg(&ClientMsg::UndoInfo {
                    id: ui,
                    card: probe,
                })
                .await;
                let _ = c1.recv().await;
            }

            transcripts.push(c1.raw_frames[before_count..].to_vec());
            live.stop();
        }
        assert_eq!(
            transcripts[0], transcripts[1],
            "seat 1 received different bytes for ({zone:?}, {place:?}, face_down={face_down})"
        );
    }
}

#[tokio::test]
async fn every_byte_sent_to_every_seat_is_searched_and_deliberate_leak_fails() {
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(777),
        ..Config::default()
    })
    .await;

    // Build a 4-seat game with unique `<n>` names (distinct from object ids >= 100_000).
    let mut start = make_game(4);
    let mut all_names = BTreeSet::new();
    let mut all_ids = BTreeSet::new();
    let mut next_label = 1u64;
    let mut next_id = 100_001u64;
    let mut add = |st: &mut State, owner: Seat, zone: ZoneKind, kind: &str| {
        let name = format!("<{next_label}>");
        next_label += 1;
        let id = add_card(st, owner, zone, &name, kind, next_id);
        next_id = id + 1;
        all_names.insert(name);
        all_ids.insert(id);
        id
    };

    let mut hands = Vec::new();
    let mut boards = Vec::new();
    for seat in 0..4u8 {
        for _ in 0..4 {
            add(&mut start, seat, Library, "Creature");
        }
        let h1 = add(&mut start, seat, Hand, "Creature");
        let h2 = add(&mut start, seat, Hand, "Instant");
        hands.push([h1, h2]);
        let bf = add(&mut start, seat, Battlefield, "Creature");
        boards.push(bf);
    }

    let started = live.server.create_started(start).unwrap();
    let all_secrets: Vec<String> = started.seats.iter().map(|(_, s)| s.clone()).collect();

    let mut clients = Vec::new();
    for seat in 0..4usize {
        let mut c = Client::connect(live.ws_url(&started.join_id, &started.seats[seat].1)).await;
        assert!(matches!(c.recv().await, ServerMsg::Snapshot { .. }));
        clients.push(c);
    }

    // Track everything each seat has ever been allowed to know (cumulative known names & ids).
    let mut ever_known_names: Vec<BTreeSet<String>> = vec![BTreeSet::new(); 4];
    let mut ever_known_ids: Vec<BTreeSet<ObjectId>> = vec![BTreeSet::new(); 4];
    let record_known = |clients: &[Client],
                        names: &mut [BTreeSet<String>],
                        ids: &mut [BTreeSet<ObjectId>],
                        all_ids: &mut BTreeSet<ObjectId>| {
        for (seat, c) in clients.iter().enumerate() {
            if let Some(view) = &c.view {
                for (&id, o) in &view.objects {
                    ids[seat].insert(id);
                    all_ids.insert(id);
                    if !o.looks.name.is_empty() {
                        names[seat].insert(o.looks.name.clone());
                    }
                    if let Some(card) = &o.card {
                        names[seat].insert(card.name.clone());
                    }
                    if let Some(printed) = o.facts.get("printed")
                        && let Some(n) = printed.value.get("name").and_then(|v| v.as_str())
                    {
                        names[seat].insert(n.to_string());
                    }
                }
            }
        }
    };
    record_known(
        &clients,
        &mut ever_known_names,
        &mut ever_known_ids,
        &mut all_ids,
    );

    // Helper: run an action from `actor`, drain all 4 clients, update known sets, and assert
    // every single raw byte frame sent to every seat passes the leak search!
    let mut checked_frames = [0usize; 4];
    macro_rules! step {
        ($actor:expr, $action:expr) => {{
            let actor: usize = $actor;
            let (upd, _) = clients[actor].act_ok($action).await;
            let changed = matches!(upd, ServerMsg::Update { .. });
            if changed {
                for s in 0..4usize {
                    if s != actor {
                        let m = clients[s].recv().await;
                        assert!(matches!(m, ServerMsg::Update { .. }), "seat {s}: {m:?}");
                    }
                }
            }
            record_known(
        &clients,
        &mut ever_known_names,
        &mut ever_known_ids,
        &mut all_ids,
    );
            // Also register any hidden ids created in `.running` so `all_ids` knows every hidden id!
            let loaded = store::read_running(&store::running_path(dir.path(), started.id)).unwrap();
            for line in &loaded.lines {
                if let What::Event(ev) = &line.what {
                    for s in &ev.sets {
                        if let record::Set::Object { id, .. } = s {
                            all_ids.insert(*id);
                        }
                    }
                }
            }
            for s in 0..4usize {
                while checked_frames[s] < clients[s].raw_frames.len() {
                    let frame = &clients[s].raw_frames[checked_frames[s]];
                    search_frame_for_leaks(
                        &ever_known_names[s],
                        &ever_known_ids[s],
                        &all_names,
                        &all_ids,
                        &all_secrets,
                        s as Seat,
                        frame,
                    )
                    .unwrap_or_else(|e| panic!("LEAK DETECTED: {e}"));
                    checked_frames[s] += 1;
                }
            }
        }};
    }

    // Exercise hidden draws, face-down, look, send, reveal, stop, show, shuffle, combat, counters,
    // copy, undo, next_turn, chance!
    step!(
        0,
        Action::Move(Move {
            from: Source::Top { seat: 0, count: 1 },
            to: To {
                seat: 0,
                zone: Hand,
                place: Place::Top,
                tapped: false,
                face_down: false,
            },
        })
    );
    step!(
        1,
        Action::Move(Move {
            from: Source::Cards(vec![hands[1][0]]),
            to: To {
                seat: 1,
                zone: Battlefield,
                place: Place::Top,
                tapped: false,
                face_down: true,
            },
        })
    );
    step!(2, Action::Look(Look { count: Some(2) }));
    let looked_ids: Vec<ObjectId> = clients[2]
        .view
        .as_ref()
        .unwrap()
        .objects
        .iter()
        .filter(|(_, o)| o.zone == Library && o.owner == 2)
        .map(|(&id, _)| id)
        .collect();
    assert_eq!(looked_ids.len(), 2);
    step!(
        2,
        Action::Send(SendAction {
            cards: vec![(looked_ids[0], Dest::Top), (looked_ids[1], Dest::Bottom)],
        })
    );
    step!(3, Action::Reveal);
    step!(3, Action::Reveal);
    step!(3, Action::Stop(Last::Stack));
    step!(3, Action::Reveal);
    step!(3, Action::Stop(Last::Hand));
    step!(
        0,
        Action::Show(Show {
            what: Shown::Hand,
            to: Some(2)
        })
    );
    // Only seat 2's latest frame carries `shown`; seats 0, 1 and 3 do not.
    assert!(
        clients[2].raw_frames.last().unwrap().contains("\"shown\":"),
        "recipient must receive shown"
    );
    for other in [0, 1, 3] {
        assert!(
            !clients[other]
                .raw_frames
                .last()
                .unwrap()
                .contains("\"shown\":"),
            "seat {other} must not receive shown"
        );
    }
    step!(0, move_cards(&[hands[0][0]], 0, Library, Place::Top));
    step!(1, Action::Shuffle(1));
    step!(
        0,
        Action::Combat(Combat::Attack {
            cards: vec![boards[0]],
            target: Target::Player(1),
        })
    );
    step!(
        1,
        Action::Combat(Combat::Block {
            cards: vec![boards[1]],
            attacker: boards[0],
        })
    );
    step!(0, Action::Combat(Combat::End));
    step!(0, counter(&[boards[0]], "+1/+1", 2));
    step!(
        0,
        Action::Make(Make::Copy {
            seat: 0,
            of: boards[0],
            count: 1,
        })
    );
    step!(
        0,
        Action::Chance(Chance::RandomCard {
            seat: 0,
            zone: Hand
        })
    );
    step!(0, Action::NextTurn);

    // Every client's delta-applied view MUST match a fresh reconnect snapshot!
    for seat in 0..4usize {
        let mut fresh =
            Client::connect(live.ws_url(&started.join_id, &started.seats[seat].1)).await;
        match fresh.recv().await {
            ServerMsg::Snapshot { view, .. } => {
                assert_eq!(
                    clients[seat].view.as_ref(),
                    Some(&*view),
                    "seat {seat} delta drift"
                );
            }
            other => panic!("{other:?}"),
        }
        fresh.close().await;
    }

    // Deliberate leak MUST fail the byte search!
    let seat1_hidden_name = all_names
        .iter()
        .find(|n| !ever_known_names[1].contains(*n))
        .expect("at least one name hidden from seat 1")
        .clone();
    let seat1_hidden_id = *all_ids
        .iter()
        .find(|id| !ever_known_ids[1].contains(*id))
        .expect("at least one id hidden from seat 1");

    let leaked_name_frame =
        format!("{{\"type\":\"update\",\"log\":{{\"text\":\"saw {seat1_hidden_name}\"}}}}");
    assert!(
        search_frame_for_leaks(
            &ever_known_names[1],
            &ever_known_ids[1],
            &all_names,
            &all_ids,
            &all_secrets,
            1,
            &leaked_name_frame,
        )
        .is_err(),
        "search must fail on a card name leaked on purpose"
    );

    let leaked_id_frame =
        format!("{{\"type\":\"update\",\"moves\":[{{\"to_id\":{seat1_hidden_id}}}]}}");
    assert!(
        search_frame_for_leaks(
            &ever_known_names[1],
            &ever_known_ids[1],
            &all_names,
            &all_ids,
            &all_secrets,
            1,
            &leaked_id_frame,
        )
        .is_err(),
        "search must fail on an object id leaked on purpose"
    );

    let leaked_secret_frame = format!("{{\"type\":\"update\",\"x\":\"{}\"}}", all_secrets[0]);
    assert!(
        search_frame_for_leaks(
            &ever_known_names[1],
            &ever_known_ids[1],
            &all_names,
            &all_ids,
            &all_secrets,
            1,
            &leaked_secret_frame,
        )
        .is_err(),
        "search must fail on a cookie leaked on purpose"
    );

    live.stop();
}

/// A clock that stands still until a test moves it.
#[derive(Default)]
struct Hands(Mutex<Duration>);

impl play::Clock for Hands {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}

#[tokio::test]
async fn a_connection_that_goes_silent_is_lost_and_so_is_a_seat_with_none() {
    let dir = TempDir::new().unwrap();
    let hands = Arc::new(Hands::default());
    let (live, _) = LiveServer::start_by(Config {
        dir: dir.path().to_path_buf(),
        clock: hands.clone(),
        ..Config::default()
    })
    .await;
    let table = live.server.create_started(make_game(2)).unwrap();
    let url = |seat: usize| live.ws_url(&table.join_id, &table.seats[seat].1);
    let mut c0 = Client::connect(url(0)).await;
    c0.recv().await;
    c0.told_away(&[1]).await;
    let mut c1 = Client::connect(url(1)).await;
    c1.recv().await;
    c0.told_away(&[]).await;

    // A seat is there while any of its connections is.
    let mut tab = Client::connect(url(1)).await;
    tab.recv().await;
    tab.close().await;
    c0.try_recv_none().await;

    // The server looks at its clock by itself: moving it is all a test does.
    for seconds in [5, 10] {
        *hands.0.lock().unwrap() = Duration::from_secs(seconds);
        c0.pong().await;
    }
    *hands.0.lock().unwrap() = Duration::from_secs(15);
    c0.told_away(&[1]).await;
    // The silent one is closed, not merely forgotten.
    let closed = async {
        while let Some(Ok(frame)) = c1.ws.next().await {
            if matches!(frame, Message::Close(_)) {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), closed)
        .await
        .expect("the silent connection stays open");
}

#[tokio::test]
async fn two_passing_an_absent_players_turn_pass_it_once() {
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        ..Config::default()
    })
    .await;
    let mut state = make_game(3);
    state.moment.active = Some(2);
    let table = live.server.create_started(state).unwrap();
    let url = |seat: usize| live.ws_url(&table.join_id, &table.seats[seat].1);
    let mut c0 = Client::connect(url(0)).await;
    let mut c1 = Client::connect(url(1)).await;
    c0.recv().await;
    c1.recv().await;

    let heard = c1.last_seq;
    c0.act_ok(Action::NextTurn).await;
    let id = c1.send_act(heard, Action::NextTurn).await;
    let reply = c1.wait_reply(id).await;
    assert!(
        matches!(&reply, ServerMsg::Reply { ok: false, reason: Some(r), .. } if r == "clash"),
        "{reply:?}"
    );
    assert_eq!(c1.view.as_ref().unwrap().moment.active, Some(0));
}

#[tokio::test]
async fn a_snapshot_names_a_logged_card_by_the_id_it_has_now() {
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        ..Config::default()
    })
    .await;
    let mut state = make_game(2);
    let bear = add_card(&mut state, 0, Battlefield, "Bear", "Creature", 1);
    let table = live.server.create_started(state).unwrap();
    let url = || live.ws_url(&table.join_id, &table.seats[0].1);
    let mut c0 = Client::connect(url()).await;
    c0.recv().await;
    c0.act_ok(tap(&[bear], true)).await;
    c0.act_ok(move_cards(&[bear], 0, Graveyard, Place::Top))
        .await;
    let now = *c0.view.as_ref().unwrap().objects.keys().max().unwrap();
    assert_ne!(now, bear);

    let mut again = Client::connect(url()).await;
    let ServerMsg::Snapshot { log, .. } = again.recv().await else {
        panic!("no snapshot");
    };
    assert_eq!(log[0].cards, [now]);
}

const COMMANDER: &str = include_str!("../../deck/tests/lists/commander.txt");
const GOBLINS: &str = include_str!("../../deck/tests/lists/goblins.txt");
const SOLDIERS: &str = include_str!("../../deck/tests/lists/soldiers.txt");

/// The names of the cards `seat` holds, as a view of theirs has them.
fn held(view: &View, seat: Seat) -> Vec<String> {
    let cards = view.objects.values();
    let cards = cards.filter(|o| o.zone == Hand && o.owner == seat);
    cards.map(|o| o.name().to_string()).collect()
}

fn unseen(view: &View, seat: Seat, zone: ZoneKind) -> u32 {
    let piles = view.unseen.iter();
    let mine = piles.filter(|u| u.owner == seat && u.zone == zone);
    mine.map(|u| u.count).sum()
}

#[tokio::test]
async fn pasted_lists_become_a_game_that_deals_seven_and_takes_a_mulligan() {
    let dir = TempDir::new().unwrap();
    let cards = TempDir::new().unwrap();
    let config = || Config {
        dir: dir.path().to_path_buf(),
        seed: Some(5),
        scryfall: scryfall::saved(cards.path()),
        ..Config::default()
    };
    let (live, _) = LiveServer::start(config()).await;
    let base = format!("http://{}", live.addr);

    let created = tokio::task::spawn_blocking({
        let base = base.clone();
        move || {
            let post = |body: &str| {
                let mut resp = http_agent()
                    .post(&format!("{base}/api/tables"))
                    .header("cookie", &cookie("ck-ann"))
                    .header("content-type", "application/json")
                    .send(body)
                    .unwrap();
                let text = resp.body_mut().read_to_string().unwrap();
                (resp.status().as_u16(), text)
            };
            let (status, body) = post(r#"{"name":"Ann"}"#);
            assert_eq!(status, 201, "{body}");
            let created: CreateTableResp = serde_json::from_str(&body).unwrap();
            let (status, body) = join_via_http(&base, &created.table, "ck-bo", "Bo");
            assert_eq!(status, 200, "{body}");

            // Every wrong line of either list, by list and number; nothing is kept.
            let bad = ["1 Shock\nnot a card line\n1 No Such Card", "1 Nothing Here"];
            let (status, body) = deck_via_http(&base, &created.table, "ck-ann", &bad);
            assert_eq!(status, 422, "{body}");
            let wrong: WrongLines = serde_json::from_str(&body).unwrap();
            let lines: Vec<_> = wrong.wrong.iter().map(|w| (w.list, w.line)).collect();
            assert_eq!(lines, [(0, 2), (0, 3), (1, 1)]);
            let (_, info) = get_via_http(&base, &format!("/api/tables/{}", created.table));
            let info: TableInfoResp = serde_json::from_str(&info).unwrap();
            assert_eq!(info.life, 20);
            assert!(info.seats.iter().all(|s| !s.ready));

            let unread = ["1 Unreachable Card"];
            let (status, body) = deck_via_http(&base, &created.table, "ck-ann", &unread);
            assert_eq!(status, 502, "{body}");
            assert_eq!(body, "Scryfall can't be reached. Try again.");

            let (status, body) = deck_via_http(&base, &created.table, "ck-ann", &[COMMANDER]);
            assert_eq!(status, 200, "{body}");
            let mine: DeckSummary = serde_json::from_str(&body).unwrap();
            assert_eq!(mine.commanders, ["Vihaan, Goldwaker"]);
            assert_eq!(mine.cards, 100);
            let packs = [GOBLINS, SOLDIERS];
            let (status, body) = deck_via_http(&base, &created.table, "ck-bo", &packs);
            assert_eq!(status, 200, "{body}");
            created
        }
    })
    .await
    .unwrap();

    // A restart before the game begins keeps the seats, the life and the decks.
    live.stop();
    let (live, _) = LiveServer::start(config()).await;
    let mut ann = Client::connect(live.ws_url(&created.table, "ck-ann")).await;
    let mut bo = Client::connect(live.ws_url(&created.table, "ck-bo")).await;
    let ServerMsg::Lobby {
        life, seats, yours, ..
    } = bo.recv().await
    else {
        panic!("no lobby");
    };
    assert_eq!(life, 40);
    assert!(seats.iter().all(|s| s.ready));
    // Two packs of twenty make one deck.
    assert_eq!(yours.unwrap().cards, 40);
    assert!(matches!(ann.recv().await, ServerMsg::Lobby { .. }));
    // Nobody is told another's list.
    assert!(!ann.raw_frames.concat().contains("Krenko"));

    ann.send_msg(&ClientMsg::Begin { id: 1 }).await;
    for client in [&mut ann, &mut bo] {
        assert!(matches!(client.recv().await, ServerMsg::Snapshot { .. }));
    }
    assert!(matches!(
        ann.recv().await,
        ServerMsg::Reply { ok: true, .. }
    ));
    let winner = chooser(ann.view.as_ref().unwrap());
    let (mine, theirs) = match winner {
        0 => (&mut ann, &mut bo),
        _ => (&mut bo, &mut ann),
    };
    mine.act_ok(Action::First(winner)).await;
    assert!(matches!(theirs.recv().await, ServerMsg::Update { .. }));
    let views = [ann.view.clone().unwrap(), bo.view.clone().unwrap()];
    for (seat, view) in views.iter().enumerate() {
        let (seat, other) = (seat as Seat, 1 - seat as Seat);
        assert!(view.players.values().all(|p| p.life == 40));
        assert_eq!(view.moment.turn, 0);
        assert_eq!(held(view, seat).len(), 7);
        assert!(held(view, other).is_empty());
        assert_eq!(unseen(view, other, Hand), 7);
        assert_eq!(unseen(view, 0, Library), 92);
        assert_eq!(unseen(view, 1, Library), 33);
        let commanders = view.objects.values();
        let commanders: Vec<_> = commanders
            .filter(|o| o.zone == ZoneKind::Command)
            .map(|o| (o.owner, o.name()))
            .collect();
        assert_eq!(commanders, [(0, "Vihaan, Goldwaker")]);
        // Each player is told of their own deck's tokens and of no other's.
        assert!(!view.players[&other].facts.contains_key("tokens"));
    }
    assert!(views[0].players[&0].facts.contains_key("tokens"));

    let heard = bo.raw_frames.len();
    ann.act_ok(Action::Mulligan).await;
    assert!(matches!(bo.recv().await, ServerMsg::Update { .. }));
    let mine = ann.view.as_ref().unwrap();
    assert_eq!(held(mine, 0).len(), 7);
    assert_eq!(unseen(mine, 0, Library), 92);
    let told = bo.raw_frames[heard..].concat();
    assert!(told.contains("Ann took a mulligan"), "{told}");
    for name in held(&views[0], 0).into_iter().chain(held(mine, 0)) {
        let mut seen = views[0].objects.values().chain(mine.objects.values());
        let basic = seen.any(|o| o.name() == name && o.looks.types.iter().any(|t| t == "Basic"));
        assert!(basic || !told.contains(&name), "{name}: {told}");
    }
    keep_all(&mut [&mut ann, &mut bo]).await;
    assert_eq!(bo.view.as_ref().unwrap().moment.turn, 1);
    assert_eq!(refused(&mut ann, Action::Mulligan).await, "game_begun");
    live.stop();
}

/// Who the view says is to choose who goes first.
fn chooser(view: &View) -> Seat {
    let winner = &view.facts["opening"].value["winner"];
    serde_json::from_value(winner.clone()).unwrap()
}

const TOKENS_OF: [&str; 4] = ["ck-ann", "ck-bo", "ck-cy", "ck-dee"];

/// A table of `players` with pasted decks, begun and not yet chosen: every seat's connection, each
/// having had its snapshot.
async fn rolled(live: &LiveServer, players: usize) -> (String, Vec<Client>) {
    let base = format!("http://{}", live.addr);
    let join = tokio::task::spawn_blocking(move || {
        let (status, body) = create_via_http(&base, TOKENS_OF[0], "Ann");
        assert_eq!(status, 201, "{body}");
        let created: CreateTableResp = serde_json::from_str(&body).unwrap();
        for (seat, name) in ["Bo", "Cy", "Dee"].iter().enumerate().take(players - 1) {
            let (status, body) = join_via_http(&base, &created.table, TOKENS_OF[seat + 1], name);
            assert_eq!(status, 200, "{body}");
        }
        for token in &TOKENS_OF[..players] {
            let (status, body) = deck_via_http(&base, &created.table, token, &[COMMANDER]);
            assert_eq!(status, 200, "{body}");
        }
        created.table
    })
    .await
    .unwrap();
    let mut clients = Vec::new();
    for token in &TOKENS_OF[..players] {
        let mut client = Client::connect(live.ws_url(&join, token)).await;
        assert!(matches!(client.recv().await, ServerMsg::Lobby { .. }));
        clients.push(client);
    }
    clients[0].send_msg(&ClientMsg::Begin { id: 900 }).await;
    for client in &mut clients {
        assert!(matches!(client.recv().await, ServerMsg::Snapshot { .. }));
    }
    assert!(matches!(
        clients[0].recv().await,
        ServerMsg::Reply { ok: true, .. }
    ));
    (join, clients)
}

/// Sends `action` and says why it was refused.
async fn refused(client: &mut Client, action: Action) -> String {
    let id = client.send_act(client.last_seq, action).await;
    match client.wait_reply(id).await {
        ServerMsg::Reply {
            ok: false,
            reason: Some(reason),
            ..
        } => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// The names of the cards in any library of game 1, but for those everyone sees as commanders.
fn in_libraries(dir: &Path) -> BTreeSet<String> {
    let lines = store::read_running(&store::running_path(dir, 1))
        .unwrap()
        .lines;
    let state = State::at(&lines, lines.len() as Seq).unwrap();
    let named = |zone| {
        let cards = state.objects.values().filter(move |o| o.zone == zone);
        cards.map(|o| o.name().to_string()).collect::<BTreeSet<_>>()
    };
    &named(Library) - &named(ZoneKind::Command)
}

/// Every frame sent before the choice holds no card of any library, so none of any hand to be.
fn no_card_is_told(frames: &[String], hidden: &BTreeSet<String>) {
    assert!(hidden.len() > 40);
    for frame in frames {
        assert!(!frame.contains(r#""zone":"hand""#), "{frame}");
        for name in hidden {
            assert!(!frame.contains(name.as_str()), "{name}: {frame}");
        }
    }
}

fn opening_as_told(client: &Client) -> serde_json::Value {
    client.view.as_ref().unwrap().facts["opening"].value.clone()
}

#[tokio::test]
async fn the_rolls_wait_through_a_reload_and_a_restart_for_the_winner_to_choose() {
    // Two seats, playing first and drawing first; four, naming another player.
    for (players, step) in [(2, 0), (2, 1), (4, 2)] {
        let dir = TempDir::new().unwrap();
        let cards = TempDir::new().unwrap();
        let config = || Config {
            dir: dir.path().to_path_buf(),
            seed: Some(5),
            scryfall: scryfall::saved(cards.path()),
            ..Config::default()
        };
        let (live, _) = LiveServer::start(config()).await;
        let (join, mut clients) = rolled(&live, players).await;
        let hidden = in_libraries(dir.path());
        let winner = chooser(clients[0].view.as_ref().unwrap());
        let asked = opening_as_told(&clients[0]);
        let mine = usize::from(winner);
        let other = (mine + 1) % players;

        let top = Action::Move(Move {
            from: Source::Top {
                seat: winner,
                count: 1,
            },
            to: To {
                seat: winner,
                zone: Hand,
                place: Place::Top,
                tapped: false,
                face_down: false,
            },
        });
        for action in [
            top,
            Action::Mulligan,
            Action::Look(Look { count: None }),
            Action::Shuffle(winner),
            Action::NextTurn,
            Action::Player(PlayerChange::Out { seat: winner }),
            Action::Undo(Undo {
                line: 2,
                only: None,
            }),
        ] {
            let why = refused(&mut clients[mine], action).await;
            assert!(
                ["choose_first", "nothing_moved"].contains(&why.as_str()),
                "{why}"
            );
        }
        let why = refused(&mut clients[other], Action::First(winner)).await;
        assert_eq!(why, "not_yours_to_choose");

        // A reload comes back to the same rolls and the same question, and so does a restart.
        let mut frames = Vec::new();
        let again = Client::connect(live.ws_url(&join, TOKENS_OF[mine])).await;
        let old = std::mem::replace(&mut clients[mine], again);
        frames.extend(old.raw_frames.clone());
        old.close().await;
        assert!(matches!(
            clients[mine].recv().await,
            ServerMsg::Snapshot { .. }
        ));
        assert_eq!(opening_as_told(&clients[mine]), asked);
        frames.extend(clients.iter().flat_map(|c| c.raw_frames.clone()));
        live.stop();
        let (live, _) = LiveServer::start(config()).await;
        let mut clients = Vec::new();
        for token in &TOKENS_OF[..players] {
            let mut client = Client::connect(live.ws_url(&join, token)).await;
            let ServerMsg::Snapshot { log, stays, .. } = client.recv().await else {
                panic!("no snapshot");
            };
            assert_eq!(opening_as_told(&client), asked);
            assert!(log.len() >= players);
            assert!(log.iter().all(|l| stays.contains(&l.seq)));
            clients.push(client);
        }
        frames.extend(clients.iter().flat_map(|c| c.raw_frames.clone()));
        no_card_is_told(&frames, &hidden);

        let first = ((mine + step) % players) as Seat;
        clients[mine].act_ok(Action::First(first)).await;
        for (seat, client) in clients.iter_mut().enumerate() {
            if seat != mine {
                assert!(matches!(client.recv().await, ServerMsg::Update { .. }));
            }
            let view = client.view.as_ref().unwrap();
            assert_eq!(view.moment.turn, 0);
            assert!(!view.facts.contains_key("opening"));
            assert_eq!(held(view, seat as Seat).len(), 7);
        }

        // One takes a mulligan, and another keeps. A restart comes back to the same hands,
        // choices and counts.
        clients[mine].act_ok(Action::Mulligan).await;
        assert!(matches!(
            clients[other].recv().await,
            ServerMsg::Update { .. }
        ));
        clients[other].act_ok(Action::Keep).await;
        assert!(matches!(
            clients[mine].recv().await,
            ServerMsg::Update { .. }
        ));
        let choice = clients[mine].view.as_ref().unwrap().facts["first_hands"]
            .value
            .clone();
        let hands: Vec<_> = (0..)
            .zip(&clients)
            .map(|(seat, c)| held(c.view.as_ref().unwrap(), seat))
            .collect();
        live.stop();
        let (live, _) = LiveServer::start(config()).await;
        let mut clients = Vec::new();
        for (seat, token) in (0..).zip(&TOKENS_OF[..players]) {
            let mut client = Client::connect(live.ws_url(&join, token)).await;
            assert!(matches!(client.recv().await, ServerMsg::Snapshot { .. }));
            let view = client.view.as_ref().unwrap();
            assert_eq!(view.facts["first_hands"].value, choice);
            assert_eq!(held(view, seat), hands[usize::from(seat)]);
            clients.push(client);
        }
        let waiting = clients.iter_mut().enumerate();
        let waiting = waiting.filter_map(|(seat, c)| (seat != other).then_some(c));
        keep_all(&mut waiting.collect::<Vec<_>>()).await;
        for _ in 1..players {
            assert!(matches!(
                clients[other].recv().await,
                ServerMsg::Update { .. }
            ));
        }
        for client in &clients {
            let view = client.view.as_ref().unwrap();
            assert_eq!(view.moment.turn, 1);
            assert_eq!(view.moment.active, Some(first));
            assert!(!view.facts.contains_key("first_hands"));
        }
        let why = refused(&mut clients[mine], Action::First(first)).await;
        assert_eq!(why, "already_chosen");

        // Everyone else leaves, and the game is saved whole.
        for seat in (0..players).filter(|&s| s != mine) {
            let out = Action::Player(PlayerChange::Out { seat: seat as Seat });
            clients[mine].act_ok(out).await;
        }
        let end = ClientMsg::End { id: 901, how: None };
        clients[mine].send_msg(&end).await;
        assert!(matches!(
            clients[mine].wait_reply(901).await,
            ServerMsg::Reply { ok: true, .. }
        ));
        verify_ended_files(dir.path(), 1, "finished");
        let lines = record::load(&record::file(dir.path(), 1)).unwrap();
        let told = lines.iter().filter_map(|l| match &l.what {
            What::Event(e) => Some(e.name.as_str()),
            _ => None,
        });
        let told: Vec<_> = told.collect();
        assert!(told.contains(&"opening_roll") && told.contains(&"first_player"));
        live.stop();
    }
}

#[tokio::test]
async fn anyone_chooses_for_a_winner_who_is_away_and_only_once() {
    let dir = TempDir::new().unwrap();
    let cards = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(5),
        scryfall: scryfall::saved(cards.path()),
        ..Config::default()
    })
    .await;
    let (_, mut clients) = rolled(&live, 3).await;
    let hidden = in_libraries(dir.path());
    let winner = chooser(clients[0].view.as_ref().unwrap());
    let gone = clients.remove(usize::from(winner));
    let mut frames = gone.raw_frames.clone();
    gone.close().await;
    for client in &mut clients {
        client.told_away(&[winner]).await;
        frames.extend(client.raw_frames.clone());
    }
    no_card_is_told(&frames, &hidden);

    // Both choose at once: one counts.
    let mut ids = Vec::new();
    for client in &mut clients {
        ids.push(
            client
                .send_act(client.last_seq, Action::First(winner))
                .await,
        );
    }
    let mut answers = Vec::new();
    for (client, id) in clients.iter_mut().zip(ids) {
        match client.wait_reply(id).await {
            ServerMsg::Reply { ok, reason, .. } => answers.push((ok, reason)),
            other => panic!("{other:?}"),
        }
    }
    answers.sort();
    assert_eq!(
        answers,
        [(false, Some("already_chosen".into())), (true, None)]
    );
    live.stop();
}

/// Holds the first lookup, and no other, until it is let go.
struct Held {
    entered: std::sync::mpsc::Sender<()>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl deck::Sender for Held {
    fn send(&self, request: &deck::Request) -> std::io::Result<(u16, String)> {
        if let Some(release) = self.release.lock().unwrap().take() {
            self.entered.send(()).unwrap();
            release.recv().unwrap();
        }
        let body: serde_json::Value = serde_json::from_str(&request.body)?;
        let identifiers = body["identifiers"].as_array().unwrap();
        Ok((200, scryfall::saved_cards::answer(identifiers)))
    }
}

struct NoWait;

impl deck::Clock for NoWait {
    fn now(&self) -> Duration {
        Duration::ZERO
    }

    fn sleep(&self, _: Duration) {}
}

#[tokio::test]
async fn only_the_last_list_a_seat_sent_makes_it_ready() {
    let dir = TempDir::new().unwrap();
    let cards = TempDir::new().unwrap();
    let (entered, has_entered) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let held = Held {
        entered,
        release: Mutex::new(Some(released)),
    };
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        seed: Some(5),
        scryfall: Some(Arc::new(deck::Scryfall::with(held, NoWait, cards.path()))),
        ..Config::default()
    })
    .await;
    let base = format!("http://{}", live.addr);

    tokio::task::spawn_blocking(move || {
        let mut resp = http_agent()
            .post(&format!("{base}/api/tables"))
            .header("cookie", &cookie("ck-ann"))
            .header("content-type", "application/json")
            .send(r#"{"name":"Ann"}"#)
            .unwrap();
        let text = resp.body_mut().read_to_string().unwrap();
        let ann: CreateTableResp = serde_json::from_str(&text).unwrap();
        join_via_http(&base, &ann.table, "ck-bo", "Bo");
        let send = |lists: &[&str]| deck_via_http(&base, &ann.table, "ck-ann", lists);
        let ready = || {
            let (_, info) = get_via_http(&base, &format!("/api/tables/{}", ann.table));
            let info: TableInfoResp = serde_json::from_str(&info).unwrap();
            info.seats[0].ready
        };

        // A slow lookup that comes back after a newer list was sent is dropped.
        std::thread::scope(|scope| {
            let slow = scope.spawn(|| send(&["1 Shock"]));
            has_entered.recv().unwrap();
            assert_eq!(send(&[""]).0, 200);
            release.send(()).unwrap();
            assert_eq!(slow.join().unwrap().0, 409);
        });
        let (_, body) = send(&[""]);
        let kept: DeckSummary = serde_json::from_str(&body).unwrap();
        assert_eq!(kept.cards, 0);

        // A deck is taken back.
        let taken = http_agent()
            .delete(&format!("{base}/api/tables/{}/deck", ann.table))
            .header("cookie", &cookie("ck-ann"))
            .call()
            .unwrap();
        assert_eq!(taken.status().as_u16(), 204);
        assert!(!ready());
        assert_eq!(send(&[""]).0, 200);

        // A list with a mistake takes the good one before it away.
        assert!(ready());
        assert_eq!(send(&["not a card line"]).0, 422);
        assert!(!ready());
        assert_eq!(begin_via_http(&base, &ann.table, "ck-ann").0, 409);
    })
    .await
    .unwrap();
    live.stop();
}

#[tokio::test]
async fn a_seat_is_named_without_asking_and_the_last_waiting_one_is_told() {
    let dir = TempDir::new().unwrap();
    let cards = TempDir::new().unwrap();
    let config = || Config {
        dir: dir.path().to_path_buf(),
        scryfall: scryfall::saved(cards.path()),
        ..Config::default()
    };
    let (live, _) = LiveServer::start(config()).await;
    let post = |base: &str, path: &str, token: &str, body: &str| {
        let mut resp = http_agent()
            .post(&format!("{base}{path}"))
            .header("cookie", &cookie(token))
            .header("content-type", "application/json")
            .send(body)
            .unwrap();
        let text = resp.body_mut().read_to_string().unwrap();
        (resp.status().as_u16(), text)
    };
    let names = |base: &str, table: &str| {
        let (_, info) = get_via_http(base, &format!("/api/tables/{table}"));
        let info: TableInfoResp = serde_json::from_str(&info).unwrap();
        let names = info.seats.into_iter().map(|s| s.name);
        names.collect::<Vec<_>>()
    };
    let base = format!("http://{}", live.addr);
    let (first, second) = tokio::task::spawn_blocking(move || {
        let create = |token: &str| {
            let (status, body) = post(&base, "/api/tables", token, "{}");
            assert_eq!(status, 201, "{body}");
            serde_json::from_str::<CreateTableResp>(&body)
                .unwrap()
                .table
        };
        let join = |table: &str, token: &str| {
            let path = format!("/api/tables/{table}/join");
            assert_eq!(post(&base, &path, token, "{}").0, 200);
        };
        assert_eq!(waiting_via_http(&base, "ck-bo"), None);
        let (first, second) = (create("ck-ann"), create("ck-cy"));
        join(&second, "ck-bo");
        join(&first, "ck-bo");
        // The one joined last, not the one made last.
        assert_eq!(
            waiting_via_http(&base, "ck-bo"),
            Some(format!("/table/{first}"))
        );
        assert_eq!(names(&base, &first), ["Player 1", "Player 2"]);

        let name = format!("/api/tables/{first}/name");
        assert_eq!(post(&base, &name, "ck-bo", r#"{"name":" Bobby "}"#).0, 204);
        assert_eq!(names(&base, &first), ["Player 1", "Bobby"]);
        assert_eq!(post(&base, &name, "ck-bo", r#"{"name":" "}"#).0, 400);
        assert_eq!(post(&base, &name, "ck-dee", r#"{"name":"Dee"}"#).0, 403);
        (first, second)
    })
    .await
    .unwrap();

    // A name the player changes is theirs from then on.
    let mut bo = Client::connect(live.ws_url(&first, "ck-bo")).await;
    assert!(matches!(bo.recv().await, ServerMsg::Lobby { .. }));
    let id = bo.send_act(0, Action::Rename("Robert".into())).await;
    assert!(matches!(
        bo.wait_reply(id).await,
        ServerMsg::Reply { ok: true, .. }
    ));
    // The one had open last, which need not be the one joined last.
    let other = Client::connect(live.ws_url(&second, "ck-bo")).await;
    let base = format!("http://{}", live.addr);
    let link = format!("/table/{second}");
    tokio::task::spawn_blocking(move || {
        assert_eq!(waiting_via_http(&base, "ck-bo"), Some(link));
    })
    .await
    .unwrap();
    other.close().await;
    live.stop();

    // Both it and which table was had open last outlast a restart.
    let (live, _) = LiveServer::start(config()).await;
    let base = format!("http://{}", live.addr);
    tokio::task::spawn_blocking(move || {
        let name = format!("/api/tables/{first}/name");
        assert_eq!(post(&base, &name, "ck-bo", r#"{"name":"Bobby"}"#).0, 204);
        assert_eq!(names(&base, &first), ["Player 1", "Robert"]);
        assert_eq!(
            waiting_via_http(&base, "ck-bo"),
            Some(format!("/table/{second}"))
        );

        // A game that has begun is not waiting.
        for token in ["ck-ann", "ck-bo"] {
            assert_eq!(deck_via_http(&base, &first, token, &[""]).0, 200);
        }
        assert_eq!(begin_via_http(&base, &first, "ck-ann").0, 200);
        assert_eq!(
            waiting_via_http(&base, "ck-bo"),
            Some(format!("/table/{second}"))
        );
        assert_eq!(post(&base, &name, "ck-bo", r#"{"name":"Bobby"}"#).0, 409);
    })
    .await
    .unwrap();
    live.stop();
}

#[tokio::test]
async fn a_waiting_table_is_left_by_one_and_then_by_all() {
    let dir = TempDir::new().unwrap();
    let (live, _) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        ..Config::default()
    })
    .await;
    let base = format!("http://{}", live.addr);
    let table = {
        let base = base.clone();
        tokio::task::spawn_blocking(move || {
            let table = waiting_table(&base, "ck-ann");
            assert_eq!(join_via_http(&base, &table, "ck-bo", "Bo").0, 200);
            table
        })
        .await
        .unwrap()
    };
    ready(&base, &table, &["ck-bo".into()]).await;
    let mut ann = Client::connect(live.ws_url(&table, "ck-ann")).await;
    ann.recv().await;
    let mut bo = Client::connect(live.ws_url(&table, "ck-bo")).await;
    bo.recv().await;

    // The first seat is left. Its connection is let go, and the other keeps name and deck.
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        assert_eq!(leave_via_http(&at, &join, "ck-stranger"), 403);
        assert_eq!(leave_via_http(&at, &join, "ck-ann"), 204);
        assert_eq!(leave_via_http(&at, &join, "ck-ann"), 403);
        assert_eq!(waiting_via_http(&at, "ck-ann"), None);
    })
    .await
    .unwrap();
    let ServerMsg::Lobby { you, seats, .. } = bo.recv().await else {
        panic!("expected the table as it now waits");
    };
    assert_eq!((you, seats.len()), (1, 1));
    assert_eq!((seats[0].name.as_str(), seats[0].ready), ("Bo", true));
    let closed = async {
        while let Some(Ok(frame)) = ann.ws.next().await {
            if matches!(frame, Message::Close(_)) {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), closed)
        .await
        .expect("the connection of the seat that was left stays open");

    // Another takes the free seat. A later one leaves, so the seats have a gap as the game
    // begins, which numbers them from 0.
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        let (status, body) = join_via_http(&at, &join, "ck-cy", "Cy");
        assert_eq!(status, 200, "{body}");
        let joined: JoinTableResp = serde_json::from_str(&body).unwrap();
        assert_eq!(joined.seat, 0);
        assert_eq!(join_via_http(&at, &join, "ck-dee", "Dee").0, 200);
        assert_eq!(join_via_http(&at, &join, "ck-eve", "Eve").0, 200);
        assert_eq!(leave_via_http(&at, &join, "ck-dee"), 204);
    })
    .await
    .unwrap();
    ready(&base, &table, &["ck-cy".into(), "ck-eve".into()]).await;
    let mut eve = Client::connect(live.ws_url(&table, "ck-eve")).await;
    assert!(matches!(eve.recv().await, ServerMsg::Lobby { you: 3, .. }));
    bo.send_msg(&ClientMsg::Begin { id: 1 }).await;
    // Each connection is told its seat as the game has it.
    for (client, seat, name) in [(&mut bo, 1, "Bo"), (&mut eve, 2, "Eve")] {
        while !matches!(client.recv().await, ServerMsg::Snapshot { .. }) {}
        let view = client.view.as_ref().unwrap();
        assert_eq!(view.you, seat);
        assert_eq!(view.players[&seat].name, name);
        assert_eq!(view.players[&0].name, "Cy");
    }
    // And acts as that seat.
    let id = eve
        .send_act(eve.last_seq, Action::Rename("Evie".into()))
        .await;
    assert!(matches!(
        eve.wait_reply(id).await,
        ServerMsg::Reply { ok: true, .. }
    ));
    assert!(matches!(bo.recv().await, ServerMsg::Reply { .. }));
    while !matches!(bo.recv().await, ServerMsg::Update { .. }) {}
    assert_eq!(bo.view.as_ref().unwrap().players[&2].name, "Evie");

    // A begun game is not left this way. The last to leave a waiting one takes it along.
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        assert_eq!(leave_via_http(&at, &join, "ck-bo"), 409);
        let alone = waiting_table(&at, "ck-ann");
        assert_eq!(leave_via_http(&at, &alone, "ck-ann"), 204);
        assert_eq!(get_via_http(&at, &format!("/api/tables/{alone}")).0, 404);
        assert_eq!(join_via_http(&at, &alone, "ck-bo", "Bo").0, 404);
        assert_eq!(waiting_via_http(&at, "ck-ann"), None);
    })
    .await
    .unwrap();
    assert!(!store::seats_path(dir.path(), 2).exists());
    live.stop();
}

#[tokio::test]
async fn a_table_keeps_the_life_its_starter_left_it_with() {
    let dir = TempDir::new().unwrap();
    let cards = TempDir::new().unwrap();
    let config = || Config {
        dir: dir.path().to_path_buf(),
        scryfall: scryfall::saved(cards.path()),
        ..Config::default()
    };
    let life = |base: &str, table: &str| {
        let (_, info) = get_via_http(base, &format!("/api/tables/{table}"));
        serde_json::from_str::<TableInfoResp>(&info).unwrap().life
    };
    let (live, _) = LiveServer::start(config()).await;
    let base = format!("http://{}", live.addr);
    let table = tokio::task::spawn_blocking(move || {
        let table = waiting_table(&base, "ck-ann");
        assert_eq!(join_via_http(&base, &table, "ck-bo", "Bo").0, 200);
        assert_eq!(life(&base, &table), 20);
        table
    })
    .await
    .unwrap();

    // Who started it outlasts a restart.
    live.stop();
    let (live, _) = LiveServer::start(config()).await;
    let base = format!("http://{}", live.addr);
    tokio::task::spawn_blocking(move || {
        let give = |token| deck_via_http(&base, &table, token, &[COMMANDER, " "]).0;
        assert_eq!(give("ck-bo"), 200);
        assert_eq!(life(&base, &table), 20);
        assert_eq!(give("ck-ann"), 200);
        assert_eq!(life(&base, &table), 40);
        assert_eq!(leave_via_http(&base, &table, "ck-ann"), 204);
        assert_eq!(deck_via_http(&base, &table, "ck-bo", &["1 Shock"]).0, 200);
        assert_eq!(life(&base, &table), 40);
    })
    .await
    .unwrap();
    live.stop();
}

#[tokio::test]
async fn a_waiting_table_not_open_for_an_hour_is_gone() {
    const HOUR: u64 = 3600;
    let dir = TempDir::new().unwrap();
    let hands = Arc::new(Hands::default());
    let at = |seconds| *hands.0.lock().unwrap() = Duration::from_secs(seconds);
    let config = || Config {
        dir: dir.path().to_path_buf(),
        clock: hands.clone(),
        ..Config::default()
    };
    let there = async |live: &LiveServer, table: &str| {
        let base = format!("http://{}", live.addr);
        let path = format!("/api/tables/{table}");
        let got = tokio::task::spawn_blocking(move || get_via_http(&base, &path));
        got.await.unwrap().0 == 200
    };
    at(1000);
    let (live, _) = LiveServer::start_by(config()).await;
    let begun = live.server.create_started(make_game(2)).unwrap().join_id;
    let base = format!("http://{}", live.addr);
    let (unopened, closed, open) = tokio::task::spawn_blocking(move || {
        let table = |token| waiting_table(&base, token);
        (table("ck-ann"), table("ck-bo"), table("ck-cy"))
    })
    .await
    .unwrap();
    let mut left_open = Client::connect(live.ws_url(&open, "ck-cy")).await;
    left_open.recv().await;
    let mut shut = Client::connect(live.ws_url(&closed, "ck-bo")).await;
    shut.recv().await;

    // One is open for half an hour and then closed, one all along.
    let mut now = 1000;
    let mut until = async |end: u64, clients: &mut [&mut Client]| {
        while now < end {
            now = end.min(now + 14);
            at(now);
            live.server.tick().await;
            for client in clients.iter_mut() {
                client.spoken().await;
            }
        }
    };
    until(1000 + HOUR / 2, &mut [&mut shut, &mut left_open]).await;
    shut.close().await;
    // Seen to have gone by the server once it is silent.
    until(1000 + HOUR - 1, &mut [&mut left_open]).await;
    assert!(there(&live, &unopened).await);
    until(1000 + HOUR, &mut [&mut left_open]).await;
    assert!(!there(&live, &unopened).await);
    assert!(there(&live, &closed).await);
    until(1000 + HOUR * 2, &mut [&mut left_open]).await;
    assert!(!there(&live, &closed).await);
    assert!(there(&live, &open).await);

    // The server stops with it open, and is down for less than the hour it has from then.
    let stopped = 1000 + HOUR * 2;
    live.stop();
    at(stopped + HOUR - NOTED);
    let (live, report) = LiveServer::start_by(config()).await;
    assert_eq!(report.loaded_tables, 2);
    assert!(there(&live, &open).await);
    live.stop();
    // Down for the rest of it.
    at(stopped + HOUR);
    let (live, report) = LiveServer::start_by(config()).await;
    assert_eq!(report.loaded_tables, 1);
    assert!(!there(&live, &open).await);

    // A day later the begun game is still there.
    at(stopped + HOUR * 24);
    live.server.tick().await;
    assert!(there(&live, &begun).await);
    live.stop();
    let (live, report) = LiveServer::start_by(config()).await;
    assert_eq!(report.loaded_tables, 1);
    assert!(there(&live, &begun).await);
    live.stop();
}

/// More than the note of an open table is ever behind, at the steps this test takes.
const NOTED: u64 = 120;

#[tokio::test]
async fn a_table_saved_before_they_were_timed_has_its_hour_from_the_first_start() {
    let dir = TempDir::new().unwrap();
    let old = r#"{"id":1,"join_id":"old","seats":[{"seat":0,"name":"Ann","person":"someone"}]}"#;
    std::fs::write(store::seats_path(dir.path(), 1), old).unwrap();
    let hands = Arc::new(Hands::default());
    let start = |seconds| {
        *hands.0.lock().unwrap() = Duration::from_secs(seconds);
        Server::open(Config {
            dir: dir.path().to_path_buf(),
            clock: hands.clone(),
            ..Config::default()
        })
        .unwrap()
        .1
        .loaded_tables
    };
    assert_eq!(start(1_000_000), 1);
    assert_eq!(start(1_000_000 + 3599), 1);
    assert_eq!(start(1_000_000 + 3600), 0);
    assert!(!store::seats_path(dir.path(), 1).exists());
}

#[tokio::test]
async fn starter_removes_seats_and_leaving_hands_the_right_to_the_longest_seated() {
    let dir = TempDir::new().unwrap();
    let config = || Config {
        dir: dir.path().to_path_buf(),
        ..Config::default()
    };
    let (live, _) = LiveServer::start(config()).await;
    let base = format!("http://{}", live.addr);
    let table = {
        let base = base.clone();
        tokio::task::spawn_blocking(move || {
            let table = waiting_table(&base, "ck-ann");
            assert_eq!(join_via_http(&base, &table, "ck-bo", "Bo").0, 200);
            assert_eq!(join_via_http(&base, &table, "ck-cy", "Cy").0, 200);
            table
        })
        .await
        .unwrap()
    };

    let mut ann = Client::connect(live.ws_url(&table, "ck-ann")).await;
    assert!(matches!(
        ann.recv().await,
        ServerMsg::Lobby {
            you: 0,
            can_remove: true,
            ..
        }
    ));
    let mut bo = Client::connect(live.ws_url(&table, "ck-bo")).await;
    assert!(matches!(
        bo.recv().await,
        ServerMsg::Lobby {
            you: 1,
            can_remove: false,
            ..
        }
    ));
    let mut cy = Client::connect(live.ws_url(&table, "ck-cy")).await;
    assert!(matches!(
        cy.recv().await,
        ServerMsg::Lobby {
            you: 2,
            can_remove: false,
            ..
        }
    ));

    // Only the starter may remove another seated player.
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        assert_eq!(remove_via_http(&at, &join, "ck-stranger", 1), 403);
        assert_eq!(remove_via_http(&at, &join, "ck-bo", 2), 403);
        assert_eq!(remove_via_http(&at, &join, "ck-cy", 1), 403);
        assert_eq!(remove_via_http(&at, &join, "ck-ann", 0), 400);
        assert_eq!(remove_via_http(&at, &join, "ck-ann", 3), 404);
        assert_eq!(remove_via_http(&at, &join, "ck-ann", 1), 204);
        let info = info_via_http(&at, &join, "ck-bo");
        assert_eq!((info.you, info.removed), (None, true));
        assert_eq!(waiting_via_http(&at, "ck-bo"), None);
    })
    .await
    .unwrap();

    // The removed seat's connection hears `removed` and closes; others see the seat gone.
    assert!(matches!(bo.recv().await, ServerMsg::Removed));
    let closed = async {
        while let Some(Ok(frame)) = bo.ws.next().await {
            if matches!(frame, Message::Close(_)) {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), closed)
        .await
        .expect("removed seat connection stayed open");
    for (client, expected_can) in [(&mut ann, true), (&mut cy, false)] {
        let ServerMsg::Lobby {
            seats, can_remove, ..
        } = client.recv().await
        else {
            panic!("expected lobby");
        };
        assert_eq!((seats.len(), can_remove), (2, expected_can));
    }

    // Bo opens the link again and takes the free seat 1; `removed` is cleared, and Cy has sat
    // longer than Bo even after Cy reconnects (which renews Cy's `joined`).
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        let (status, body) = join_via_http(&at, &join, "ck-bo", "Bo");
        assert_eq!(status, 200, "{body}");
        let joined: JoinTableResp = serde_json::from_str(&body).unwrap();
        assert_eq!(joined.seat, 1);
        let info = info_via_http(&at, &join, "ck-bo");
        assert_eq!((info.you, info.removed), (Some(1), false));
    })
    .await
    .unwrap();
    let mut bo = Client::connect(live.ws_url(&table, "ck-bo")).await;
    assert!(matches!(
        bo.recv().await,
        ServerMsg::Lobby {
            you: 1,
            can_remove: false,
            ..
        }
    ));
    cy.close().await;
    let mut cy = Client::connect(live.ws_url(&table, "ck-cy")).await;
    assert!(matches!(
        cy.recv().await,
        ServerMsg::Lobby {
            you: 2,
            can_remove: false,
            ..
        }
    ));

    // Starter Ann leaves -> Cy (sat longest) gets the right; Ann rejoining does not get it back.
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        assert_eq!(leave_via_http(&at, &join, "ck-ann"), 204);
    })
    .await
    .unwrap();
    assert!(matches!(
        cy.recv().await,
        ServerMsg::Lobby {
            you: 2,
            can_remove: true,
            ..
        }
    ));
    assert!(matches!(
        bo.recv().await,
        ServerMsg::Lobby {
            you: 1,
            can_remove: false,
            ..
        }
    ));
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        let (status, body) = join_via_http(&at, &join, "ck-ann", "Ann");
        assert_eq!(status, 200, "{body}");
        let joined: JoinTableResp = serde_json::from_str(&body).unwrap();
        assert_eq!(joined.seat, 0);
        assert_eq!(remove_via_http(&at, &join, "ck-ann", 1), 403);
        assert_eq!(remove_via_http(&at, &join, "ck-bo", 0), 403);
    })
    .await
    .unwrap();

    // Who can remove survives a server restart.
    live.stop();
    let (live, report) = LiveServer::start(config()).await;
    assert_eq!(report.loaded_tables, 1);
    let base = format!("http://{}", live.addr);
    let mut cy = Client::connect(live.ws_url(&table, "ck-cy")).await;
    assert!(matches!(
        cy.recv().await,
        ServerMsg::Lobby {
            you: 2,
            can_remove: true,
            ..
        }
    ));
    let mut ann = Client::connect(live.ws_url(&table, "ck-ann")).await;
    assert!(matches!(
        ann.recv().await,
        ServerMsg::Lobby {
            you: 0,
            can_remove: false,
            ..
        }
    ));
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        assert_eq!(remove_via_http(&at, &join, "ck-ann", 1), 403);
        assert_eq!(remove_via_http(&at, &join, "ck-cy", 0), 204);
    })
    .await
    .unwrap();
    assert!(matches!(ann.recv().await, ServerMsg::Removed));

    // Once the game has begun, removing is refused with 409.
    ready(&base, &table, &["ck-bo".into(), "ck-cy".into()]).await;
    let (at, join) = (base.clone(), table.clone());
    tokio::task::spawn_blocking(move || {
        let resp = http_agent()
            .post(&format!("{at}/api/tables/{join}/begin"))
            .header("cookie", &cookie("ck-cy"))
            .send_empty()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(remove_via_http(&at, &join, "ck-cy", 0), 409);
    })
    .await
    .unwrap();
    live.stop();
}

#[tokio::test]
async fn a_waiting_table_saved_before_seat_order_lets_the_lowest_seat_remove() {
    let dir = TempDir::new().unwrap();
    let hash = |token: &str| {
        use sha2::{Digest, Sha256};
        Sha256::digest(token.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let old = serde_json::json!({
        "id": 1,
        "join_id": "legacy",
        "seats": [
            { "seat": 1, "name": "Bo", "person": hash("ck-bo") },
            { "seat": 2, "name": "Cy", "person": hash("ck-cy") }
        ]
    });
    std::fs::write(store::seats_path(dir.path(), 1), old.to_string()).unwrap();

    let (live, report) = LiveServer::start(Config {
        dir: dir.path().to_path_buf(),
        ..Config::default()
    })
    .await;
    assert_eq!(report.loaded_tables, 1);
    let base = format!("http://{}", live.addr);

    let mut bo = Client::connect(live.ws_url("legacy", "ck-bo")).await;
    assert!(matches!(
        bo.recv().await,
        ServerMsg::Lobby {
            you: 1,
            can_remove: true,
            ..
        }
    ));
    let mut cy = Client::connect(live.ws_url("legacy", "ck-cy")).await;
    assert!(matches!(
        cy.recv().await,
        ServerMsg::Lobby {
            you: 2,
            can_remove: false,
            ..
        }
    ));

    // A newcomer taking free seat 0 still does not displace seat 1.
    tokio::task::spawn_blocking(move || {
        let (status, body) = join_via_http(&base, "legacy", "ck-ann", "Ann");
        assert_eq!(status, 200, "{body}");
        assert_eq!(remove_via_http(&base, "legacy", "ck-ann", 2), 403);
        assert_eq!(remove_via_http(&base, "legacy", "ck-cy", 0), 403);
        assert_eq!(remove_via_http(&base, "legacy", "ck-bo", 2), 204);
    })
    .await
    .unwrap();
    assert!(matches!(
        cy.recv().await,
        ServerMsg::Lobby {
            you: 2,
            can_remove: false,
            ..
        }
    ));
    assert!(matches!(cy.recv().await, ServerMsg::Removed));
    live.stop();
}
