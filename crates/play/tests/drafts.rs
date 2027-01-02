//! Drafting over real TCP and WebSocket sockets without sign-in, where each browser is a person.

mod scryfall;

use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_tungstenite::tokio::{ConnectStream, connect_async};
use futures_util::StreamExt;
use play::{BROWSER_COOKIE, Config, Server, StartupReport, parse_listen_addr};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tungstenite::client::IntoClientRequest;

const DAY: u64 = 86_400;

/// A clock the test moves, and how many servers have started by it.
#[derive(Default)]
struct Hands(Mutex<Duration>, AtomicU64);

impl Hands {
    fn pass(&self, seconds: u64) {
        *self.0.lock().unwrap() += Duration::from_secs(seconds);
    }
}

impl play::Clock for Hands {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}

struct Live {
    addr: SocketAddr,
    server: Server,
    task: JoinHandle<()>,
    report: StartupReport,
}

impl Live {
    async fn start(dir: &Path, clock: &Arc<Hands>, drafting: bool) -> Self {
        let (server, report) = Server::open(Config {
            dir: dir.to_path_buf(),
            // Each start draws its own, so that no two drafts get one link.
            seed: Some(clock.1.fetch_add(1, Ordering::SeqCst)),
            clock: clock.clone(),
            scryfall: scryfall::saved(&dir.join("cards")),
            drafting,
            ..Config::default()
        })
        .unwrap();
        let listener = server
            .bind(parse_listen_addr("127.0.0.1", 0).unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn({
            let server = server.clone();
            async move { server.serve(listener).await.unwrap() }
        });
        Self {
            addr,
            server,
            task,
            report,
        }
    }

    async fn stop(self) {
        self.task.abort();
        let _ = self.task.await;
    }

    /// One request as the browser `who`; a `body` makes it a POST.
    async fn ask(&self, who: &str, path: &str, body: Option<String>) -> (u16, String) {
        let url = format!("http://{}{path}", self.addr);
        let cookie = format!("{BROWSER_COOKIE}={who}");
        tokio::task::spawn_blocking(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into();
            let mut response = match body {
                Some(body) => agent
                    .post(&url)
                    .header("cookie", &cookie)
                    .header("content-type", "application/json")
                    .send(body),
                None => agent.get(&url).header("cookie", &cookie).call(),
            }
            .unwrap();
            let status = response.status().as_u16();
            (status, response.body_mut().read_to_string().unwrap())
        })
        .await
        .unwrap()
    }

    async fn get(&self, who: &str, path: &str) -> (u16, String) {
        self.ask(who, path, None).await
    }

    async fn post(&self, who: &str, path: &str, body: Value) -> (u16, String) {
        self.ask(who, path, Some(body.to_string())).await
    }

    /// `who`'s view of the draft.
    async fn see(&self, who: &str, draft: &str) -> Value {
        let (status, said) = self.get(who, &format!("/api/drafts/{draft}")).await;
        assert_eq!(status, 200, "{said}");
        serde_json::from_str(&said).unwrap()
    }

    /// Makes a draft of a cube of `packs` packs as `who`, and gives its id.
    async fn create(&self, who: &str, packs: u64, settings: Value) -> String {
        let body = json!({ "cube": cube(packs), "settings": settings, "name": who });
        let (status, said) = self.post(who, "/api/drafts", body).await;
        assert_eq!(status, 201, "{said}");
        let made: Value = serde_json::from_str(&said).unwrap();
        made["draft"].as_str().unwrap().to_string()
    }

    async fn join(&self, who: &str, draft: &str) -> (u16, String) {
        let path = format!("/api/drafts/{draft}/join");
        self.post(who, &path, json!({ "name": who })).await
    }

    async fn make(&self, who: &str, draft: &str, made: Value) -> (u16, String) {
        self.post(who, &format!("/api/drafts/{draft}/move"), made)
            .await
    }

    async fn socket(&self, who: &str, draft: &str) -> Result<Socket, u16> {
        self.socket_at(who, &format!("/api/drafts/{draft}/ws"))
            .await
    }

    async fn socket_at(&self, who: &str, path: &str) -> Result<Socket, u16> {
        let url = format!("ws://{}{path}", self.addr);
        let mut request = url.into_client_request().unwrap();
        let cookie = format!("{BROWSER_COOKIE}={who}").parse().unwrap();
        request.headers_mut().insert("cookie", cookie);
        match connect_async(request).await {
            Ok((socket, _)) => Ok(Socket(socket)),
            Err(tungstenite::Error::Http(refused)) => Err(refused.status().as_u16()),
            Err(error) => panic!("{error}"),
        }
    }
}

struct Socket(async_tungstenite::WebSocketStream<ConnectStream>);

impl Socket {
    /// The next message, or `None` once the server has closed.
    async fn hear(&mut self) -> Option<(Value, String)> {
        let frame = tokio::time::timeout(Duration::from_secs(5), self.0.next())
            .await
            .expect("ws recv timeout")?;
        let text = frame.ok()?.into_text().ok()?.to_string();
        let value = serde_json::from_str(&text).ok()?;
        Some((value, text))
    }
}

fn pack_name(id: u64) -> String {
    format!("Secret pack <{id}>")
}

fn cube(packs: u64) -> Value {
    let card = |name: &str| {
        json!({
            "printing": name, "finish": "nonfoil", "count": 1, "deal": 1, "name": name,
            "set": "isd", "number": "1", "rarity": "common", "type": "Creature", "cost": "{W}",
            "value": 1, "colors": ["W"], "picture": "https://cards.example/a.jpg", "back": null,
        })
    };
    let packs: Vec<Value> = (1..=packs)
        .map(|id| {
            let cards = [card(&format!("Card of <{id}>"))];
            json!({ "id": id, "name": pack_name(id), "description": "", "cards": cards })
        })
        .collect();
    json!({ "id": 2, "name": "Cube", "order": "rarity", "packs": packs,
        "cards": [card("A loose card")] })
}

fn settings(seats: u8, laid: Option<u64>, by: &str, how: &str) -> Value {
    json!({ "seats": seats, "laid": laid, "by": by, "how": how, "order": "snake" })
}

fn ids(list: &Value) -> Vec<u64> {
    let list = list.as_array().unwrap();
    list.iter().map(|v| v.as_u64().unwrap()).collect()
}

/// The first pack on the board that nobody has.
fn free_pack(view: &Value) -> u64 {
    let taken = view["taken"].as_array().unwrap();
    let laid = ids(&view["laid"]);
    let free = laid
        .into_iter()
        .find(|p| taken.iter().all(|t| t["pack"] != *p));
    free.unwrap()
}

/// Whose of `players`, in seat order, the move is.
fn mover<'a>(view: &Value, players: &[&'a str]) -> &'a str {
    players[ids(&view["waiting"])[0] as usize]
}

#[tokio::test]
async fn friends_join_by_link_hear_each_move_and_the_second_to_take_a_pack_is_told_so() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    let draft = live
        .create("ann", 5, settings(2, None, "random", "first"))
        .await;
    let path = format!("/api/drafts/{draft}");

    // Without a seat there is only what joining needs: no cube, no packs, no moves.
    let (status, door) = live.get("bo", &path).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&door).unwrap(),
        json!({ "draft": draft, "seats": [{ "seat": 0, "name": "ann" }], "players": 2,
            "started": false, "you": null, "held": [] })
    );
    let take = json!({ "take": 1 });
    let (status, said) = live.make("bo", &draft, take.clone()).await;
    assert_eq!(status, 403, "{said}");
    assert!(matches!(live.socket("bo", &draft).await, Err(403)));
    let (status, said) = live.make("ann", &draft, take.clone()).await;
    assert_eq!((status, &*said), (409, "the draft has not started"));

    let mut ann = live.socket("ann", &draft).await.ok().unwrap();
    let (first, _) = ann.hear().await.unwrap();
    assert_eq!(
        (&first["type"], &first["started"]),
        (&json!("draft"), &json!(false))
    );

    assert_eq!(live.join("bo", &draft).await.0, 200);
    let (joined, _) = ann.hear().await.unwrap();
    assert_eq!(joined["started"], true);
    assert_eq!(joined["waiting"], json!([0, 1]));
    let (status, said) = live.join("cy", &draft).await;
    assert_eq!((status, &*said), (409, "the draft is full"));

    // Both take pack 1 at once.
    let (one, two) = tokio::join!(
        live.make("ann", &draft, take.clone()),
        live.make("bo", &draft, take.clone())
    );
    let mut answers = [one.0, two.0];
    answers.sort();
    assert_eq!(answers, [200, 409]);
    let told = if one.0 == 409 { one.1 } else { two.1 };
    assert_eq!(told, "that pack has been taken");
    let (moved, _) = ann.hear().await.unwrap();
    assert_eq!(moved["taken"].as_array().unwrap().len(), 1);

    // Each list has the caller's drafts alone, and whose move each waits for.
    let (_, list) = live.get("ann", "/api/drafts").await;
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["draft"], draft.as_str());
    assert_eq!(list[0]["waiting"], json!([0, 1]));
    assert_eq!(list[0]["you"], json!([0]));
    assert_eq!(live.get("cy", "/api/drafts").await.1, "[]");
    assert_eq!(live.get("ann", "/api/drafts/nothing").await.0, 404);
    for page in ["/draft".to_string(), format!("/draft/{draft}")] {
        let (status, said) = live.get("ann", &page).await;
        assert!(
            said.contains("src=\"/page/draft/main.js\""),
            "{status} {said}"
        );
    }
}

#[tokio::test]
async fn a_restart_after_every_move_leaves_the_draft_as_it_was() {
    let players = ["ann", "bo", "cy", "di"];
    for (seats, by, how) in [
        (2, "host", "order"),
        (4, "random", "first"),
        (3, "host", "dealt"),
    ] {
        let dir = TempDir::new().unwrap();
        let clock = Arc::new(Hands::default());
        let mut live = Live::start(dir.path(), &clock, true).await;
        let laid = u64::from(seats) * 2 + 1;
        let draft = live
            .create("ann", laid + 2, settings(seats, Some(laid), by, how))
            .await;
        let players = &players[..usize::from(seats)];
        let mut step = 0;
        loop {
            // Every seat's view, and the list, are the same after a restart.
            let mut before = Vec::new();
            for who in players {
                before.push(live.get(who, &format!("/api/drafts/{draft}")).await);
                before.push(live.get(who, "/api/drafts").await);
            }
            live.stop().await;
            live = Live::start(dir.path(), &clock, true).await;
            assert!(live.report.errors.is_empty(), "{:?}", live.report.errors);
            for who in players {
                let after = [
                    live.get(who, &format!("/api/drafts/{draft}")).await,
                    live.get(who, "/api/drafts").await,
                ];
                assert_eq!(after.as_slice(), &before[..2], "{how} step {step}: {who}");
                before.drain(..2);
            }

            let view = live.see("ann", &draft).await;
            if view["over"] == true {
                break;
            }
            let (status, said) = if step == 0 && by == "host" {
                let chosen: Vec<u64> = (1..=laid).collect();
                live.make("ann", &draft, json!({ "lay": chosen })).await
            } else if view["started"] == false {
                let next = view["seats"].as_array().unwrap().len();
                live.join(players[next], &draft).await
            } else {
                let take = json!({ "take": free_pack(&view) });
                live.make(mover(&view, players), &draft, take).await
            };
            assert_eq!(status, 200, "{said}");
            step += 1;
        }
        live.stop().await;
    }
}

#[tokio::test]
async fn only_the_host_is_ever_sent_a_pack_that_was_not_laid_out() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    let draft = live
        .create("ann", 7, settings(2, Some(4), "host", "order"))
        .await;
    let mut heard = vec![live.get("bo", &format!("/api/drafts/{draft}")).await.1];
    heard.push(live.join("bo", &draft).await.1);
    let mut bo = live.socket("bo", &draft).await.ok().unwrap();
    heard.push(bo.hear().await.unwrap().1);

    // Until the host has chosen, the host alone sees the cube's packs.
    let host = live.see("ann", &draft).await;
    assert_eq!(host["packs"].as_array().unwrap().len(), 7);
    assert_eq!(host["waiting"], json!([0]));
    assert_eq!(live.see("bo", &draft).await["packs"], json!([]));
    for made in [json!({ "lay": [1, 2, 3, 4] }), json!({ "take": 5 })] {
        let (status, said) = live.make("bo", &draft, made).await;
        assert_eq!(status, 409, "{said}");
        heard.push(said);
    }

    let (status, said) = live
        .make("ann", &draft, json!({ "lay": [1, 2, 3, 4] }))
        .await;
    assert_eq!(status, 200, "{said}");
    heard.push(bo.hear().await.unwrap().1);
    for pack in [5, 99] {
        let (status, said) = live.make("bo", &draft, json!({ "take": pack })).await;
        assert_eq!(status, 409);
        heard.push(said);
    }
    heard.push(live.get("bo", "/api/drafts").await.1);
    let view = live.see("bo", &draft).await;
    assert_eq!(view["packs"].as_array().unwrap().len(), 4);

    let all = heard.join("\n");
    assert!(all.contains(&pack_name(4)));
    for unlaid in [5, 6, 7] {
        assert!(!all.contains(&pack_name(unlaid)), "{unlaid}");
        assert!(!all.contains(&format!("Card of <{unlaid}>")), "{unlaid}");
    }
    assert!(
        !all.contains("A loose card") && !all.contains("seed"),
        "{all}"
    );
    live.stop().await;
}

#[tokio::test]
async fn a_draft_connection_is_pinged_and_one_that_goes_silent_is_closed() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    let draft = live
        .create("ann", 4, settings(2, None, "random", "order"))
        .await;
    assert_eq!(live.join("bo", &draft).await.0, 200);
    let mut ann = live.socket("ann", &draft).await.ok().unwrap();
    let mut bo = live.socket("bo", &draft).await.ok().unwrap();
    ann.hear().await.unwrap();
    bo.hear().await.unwrap();

    // Ann answers each ping and Bo says nothing. The server looks at its clock by itself.
    for _ in 0..2 {
        clock.pass(5);
        assert_eq!(ann.hear().await.unwrap().0, json!({ "type": "ping" }));
        let pong = tungstenite::Message::text(r#"{"type":"pong"}"#);
        ann.0.send(pong).await.unwrap();
    }
    clock.pass(5);
    assert_eq!(ann.hear().await.unwrap().0["type"], "ping");
    while bo.hear().await.is_some() {}
    live.stop().await;
}

#[tokio::test]
async fn a_seat_is_left_or_freed_only_before_it_has_moved() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    let draft = live
        .create("ann", 6, settings(3, None, "random", "order"))
        .await;
    let leave = format!("/api/drafts/{draft}/leave");
    let free = format!("/api/drafts/{draft}/free");
    for who in ["bo", "cy"] {
        assert_eq!(live.join(who, &draft).await.0, 200);
    }
    let seats = ["ann", "bo", "cy"];
    let view = live.see("ann", &draft).await;
    let first = ids(&view["waiting"])[0] as usize;
    let take = json!({ "take": free_pack(&view) });
    assert_eq!(live.make(seats[first], &draft, take).await.0, 200);

    let (status, said) = live.post("ann", &leave, json!({})).await;
    let host_moved = first == 0;
    let why = if host_moved {
        "that seat has made a move"
    } else {
        "the host can't leave while others have a seat"
    };
    assert_eq!((status, &*said), (409, why));
    assert_eq!(live.post("bo", &free, json!({ "seat": 2 })).await.0, 403);
    assert_eq!(live.post("ann", &free, json!({ "seat": 0 })).await.0, 409);
    if !host_moved {
        let (status, said) = live.post("ann", &free, json!({ "seat": first })).await;
        assert_eq!((status, &*said), (409, "that seat has made a move"));
    }

    // One who has not moved is freed once the draft has started, and it waits.
    let idle = if first == 2 { 1 } else { 2 };
    let mut freed = live.socket(seats[idle], &draft).await.ok().unwrap();
    freed.hear().await.unwrap();
    // A freeing that can't be saved changes nothing: the seat is still sent to.
    let in_the_way = dir.path().join("drafts/00001.json.tmp");
    fs::create_dir(&in_the_way).unwrap();
    let (status, said) = live.post("ann", &free, json!({ "seat": idle })).await;
    assert_eq!(status, 500, "{said}");
    fs::remove_dir(&in_the_way).unwrap();
    clock.pass(5);
    assert_eq!(freed.hear().await.unwrap().0["type"], "ping");
    let (status, said) = live.post("ann", &free, json!({ "seat": idle })).await;
    assert_eq!(status, 200, "{said}");
    assert!(freed.hear().await.is_none(), "the freed seat is let go");
    let view = live.see("ann", &draft).await;
    assert_eq!(view["waiting"], json!([]));
    assert_eq!(view["started"], true);
    let next = usize::try_from(view["turns"][1].as_u64().unwrap()).unwrap();
    if next != idle {
        let take = json!({ "take": free_pack(&view) });
        let (status, said) = live.make(seats[next], &draft, take).await;
        assert_eq!(
            (status, &*said),
            (409, "waiting for every seat to be filled")
        );
    }
    // Whoever joins takes that place.
    assert_eq!(live.join("di", &draft).await.0, 200);
    assert_eq!(live.see("di", &draft).await["you"], idle);
    assert_eq!(live.see("ann", &draft).await["waiting"], json!([next]));

    // A dealt draft is over as soon as it starts, so nobody leaves it.
    let dealt = live
        .create("ann", 4, settings(2, None, "random", "dealt"))
        .await;
    assert_eq!(live.join("bo", &dealt).await.0, 200);
    let view = live.see("bo", &dealt).await;
    assert_eq!(
        (&view["over"], &view["waiting"]),
        (&json!(true), &json!([]))
    );
    assert_eq!(view["taken"].as_array().unwrap().len(), 4);
    let leave = format!("/api/drafts/{dealt}/leave");
    let (status, said) = live.post("bo", &leave, json!({})).await;
    assert_eq!((status, &*said), (409, "the draft is over"));

    // A host alone takes the draft along.
    let alone = live
        .create("ann", 4, settings(2, None, "random", "order"))
        .await;
    let leave = format!("/api/drafts/{alone}/leave");
    assert_eq!(live.post("ann", &leave, json!({})).await.0, 204);
    assert_eq!(
        live.get("ann", &format!("/api/drafts/{alone}")).await.0,
        404
    );
    assert_eq!(fs::read_dir(dir.path().join("drafts")).unwrap().count(), 2);
    live.stop().await;
}

#[tokio::test]
async fn only_a_cube_of_the_form_and_settings_that_give_two_each_are_taken() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    let good = settings(2, None, "random", "order");
    let mut extra = cube(4);
    extra["packs"][0]["cards"][0]["paid"] = json!("4.50");
    let mut missing = cube(4);
    missing.as_object_mut().unwrap().remove("order");
    let mut unsaid = cube(4);
    unsaid["cards"][0].as_object_mut().unwrap().remove("back");
    let mut twice = cube(4);
    twice["packs"][1]["id"] = json!(1);
    let mut over = cube(4);
    over["cards"][0]["deal"] = json!(2);
    let mut large = cube(4);
    large["name"] = json!("x".repeat(2 * 1024 * 1024));
    let refused = [
        (extra, &good, 422, "not a cube"),
        (missing, &good, 422, "not a cube"),
        (unsaid, &good, 422, "missing field `back`"),
        (twice, &good, 400, "one number"),
        (over, &good, 400, "more copies"),
        (large, &good, 413, "too large"),
        (cube(3), &good, 400, "the cube needs at least 4; it has 3"),
    ];
    for (cube, settings, status, why) in refused {
        let body = json!({ "cube": cube, "settings": settings });
        let (got, said) = live.post("ann", "/api/drafts", body).await;
        assert_eq!(got, status, "{said}");
        assert!(said.contains(why), "{said}");
    }
    assert_eq!(live.get("ann", "/api/drafts").await.1, "[]");

    // A save that fails changes nothing, and nobody is told of the move.
    let draft = live.create("ann", 4, good).await;
    assert_eq!(live.join("bo", &draft).await.0, 200);
    let mut ann = live.socket("ann", &draft).await.ok().unwrap();
    ann.hear().await.unwrap();
    let blocked = dir.path().join("drafts/00001.json.tmp");
    fs::create_dir(&blocked).unwrap();
    let view = live.see("ann", &draft).await;
    let who = mover(&view, &["ann", "bo"]);
    let take = json!({ "take": 1 });
    let (status, said) = live.make(who, &draft, take.clone()).await;
    assert_eq!((status, &*said), (500, "could not save the draft"));
    assert_eq!(live.see("ann", &draft).await, view);
    fs::remove_dir(blocked).unwrap();
    assert_eq!(live.make(who, &draft, take).await.0, 200);
    let (heard, _) = ann.hear().await.unwrap();
    assert_eq!(heard["taken"].as_array().unwrap().len(), 1);
    live.stop().await;
}

/// Every draft file, by name.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let entries = fs::read_dir(dir.join("drafts")).unwrap();
    entries
        .map(|e| {
            let e = e.unwrap();
            let name = e.file_name().into_string().unwrap();
            (name, fs::read(e.path()).unwrap())
        })
        .collect()
}

#[tokio::test]
async fn a_draft_goes_after_60_days_untouched_and_a_file_that_cannot_be_read_never() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    clock.pass(1_000 * DAY);
    let live = Live::start(dir.path(), &clock, true).await;
    let good = settings(2, None, "random", "order");
    let first = live.create("ann", 4, good.clone()).await;
    let second = live.create("ann", 4, good.clone()).await;
    assert_eq!(live.see("ann", &first).await["deleted_at"], 1_060 * DAY);
    live.stop().await;

    let garbled = dir.path().join("drafts/00007.json");
    fs::write(&garbled, "not a draft").unwrap();
    let newer = dir.path().join("drafts/00008.json");
    fs::write(&newer, r#"{"version":2,"something":"else"}"#).unwrap();
    let live = Live::start(dir.path(), &clock, true).await;
    let errors = &live.report.errors;
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[1].contains("version 2 is newer than this program"));
    assert_eq!(live.report.loaded_drafts, 2);
    // A new draft takes none of their numbers.
    live.create("ann", 4, good).await;
    assert!(files(dir.path()).contains_key("00009.json"));

    // Reading does not count; joining does.
    clock.pass(59 * DAY);
    live.see("ann", &first).await;
    assert_eq!(live.join("bo", &second).await.0, 200);
    let mut ann = live.socket("ann", &first).await.ok().unwrap();
    ann.hear().await.unwrap();
    clock.pass(DAY - 1);
    live.server.tick().await;
    live.see("ann", &first).await;
    clock.pass(1);
    live.server.tick().await;
    assert_eq!(
        live.get("ann", &format!("/api/drafts/{first}")).await.0,
        404
    );
    live.see("ann", &second).await;
    assert!(!files(dir.path()).contains_key("00001.json"));
    live.stop().await;

    // One that ran out while no server ran goes at the next start.
    clock.pass(100 * DAY);
    let live = Live::start(dir.path(), &clock, true).await;
    assert_eq!(live.report.loaded_drafts, 0);
    let left = files(dir.path());
    assert_eq!(
        left.keys().collect::<Vec<_>>(),
        ["00007.json", "00008.json"]
    );
    assert_eq!(left["00007.json"], b"not a draft");
    live.stop().await;
}

#[tokio::test]
async fn with_drafting_off_every_address_is_404_and_its_files_are_left_alone() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    let draft = live
        .create("ann", 4, settings(2, None, "random", "order"))
        .await;
    live.stop().await;
    fs::write(dir.path().join("drafts/00002.json"), "not a draft").unwrap();
    let before = files(dir.path());

    clock.pass(90 * DAY);
    let live = Live::start(dir.path(), &clock, false).await;
    assert!(live.report.errors.is_empty(), "{:?}", live.report.errors);
    live.server.tick().await;
    for page in ["/draft".to_string(), format!("/draft/{draft}")] {
        assert_eq!(live.get("ann", &page).await.0, 404, "{page}");
    }
    let one = format!("/{draft}");
    let under = ["join", "leave", "free", "move", "ws", "table", "again"];
    let under = under.map(|what| format!("/{draft}/{what}"));
    for rest in [String::new(), one].into_iter().chain(under) {
        let path = format!("/api/drafts{rest}");
        assert_eq!(live.get("ann", &path).await.0, 404, "{path}");
        assert_eq!(live.post("ann", &path, json!({})).await.0, 404, "{path}");
    }
    assert_eq!(files(dir.path()), before);
    // Nothing is said of drafts.
    assert_eq!(
        live.get("ann", "/api/me").await.1,
        r#"{"deckdumpster":null,"table":null}"#
    );
    // Tables go on as before.
    let (status, said) = live.post("ann", "/api/tables", json!({ "life": 40 })).await;
    assert_eq!(status, 201, "{said}");
    live.stop().await;
}

/// The saved cards, each of which the stand-in Scryfall answers for.
fn saved_cards() -> Vec<Value> {
    serde_json::from_str(include_str!("../../deck/tests/answers.json")).unwrap()
}

/// The card of its own of the pack at `n` of [`real_cube`].
fn own(n: usize) -> Value {
    let creature = |c: &Value| {
        let kind = c["type_line"].as_str().unwrap();
        kind.starts_with("Creature") && c.get("image_uris").is_some()
    };
    saved_cards().into_iter().filter(creature).nth(n).unwrap()
}

fn plains() -> Value {
    let is = |c: &Value| c["type_line"] == "Basic Land \u{2014} Plains";
    saved_cards().into_iter().find(is).unwrap()
}

/// A card with a picture on each side.
fn two_faced() -> Value {
    let is = |c: &Value| !c["card_faces"][0]["image_uris"].is_null();
    saved_cards().into_iter().find(is).unwrap()
}

/// A cube of saved cards: each pack has its own card, two Plains, and a card of two faces held
/// twice and dealt once.
fn real_cube(packs: usize) -> Value {
    let card = |saved: Value, count: u32, deal: u32| {
        json!({
            "printing": saved["id"], "finish": "nonfoil", "count": count, "deal": deal,
            "name": saved["name"], "set": saved["set"], "number": saved["collector_number"],
            "rarity": "common",
            "type": "Creature", "cost": "", "value": 1, "colors": [],
            "picture": "https://cards.example/a.jpg", "back": null,
        })
    };
    let packs: Vec<Value> = (0..packs)
        .map(|n| {
            let cards = [
                card(own(n), 1, 1),
                card(plains(), 2, 2),
                card(two_faced(), 1, 1),
                card(two_faced(), 1, 0),
            ];
            json!({ "id": n + 1, "name": pack_name(n as u64 + 1), "description": "", "cards": cards })
        })
        .collect();
    json!({ "id": 2, "name": "Cube", "order": "rarity", "packs": packs, "cards": [] })
}

/// The picture of a saved card's front, which tells its printing.
fn picture(card: &Value) -> String {
    let pictures = match card.get("image_uris") {
        Some(pictures) => pictures,
        None => &card["card_faces"][0]["image_uris"],
    };
    pictures["normal"].as_str().unwrap().to_string()
}

impl Live {
    /// A draft of [`real_cube`] dealt to `players`, which is over once the last has joined.
    async fn dealt(&self, players: &[&str]) -> String {
        let settings = settings(players.len() as u8, None, "random", "dealt");
        let body = json!({ "cube": real_cube(players.len() * 2), "settings": settings,
            "name": players[0] });
        let (status, said) = self.post(players[0], "/api/drafts", body).await;
        assert_eq!(status, 201, "{said}");
        let made: Value = serde_json::from_str(&said).unwrap();
        let draft = made["draft"].as_str().unwrap().to_string();
        for who in &players[1..] {
            assert_eq!(self.join(who, &draft).await.0, 200);
        }
        draft
    }

    /// Takes the draft to the table as `who`, and gives the table's id.
    async fn take_to_table(&self, who: &str, draft: &str, life: Option<i32>) -> String {
        let path = format!("/api/drafts/{draft}/table");
        let (status, said) = self.post(who, &path, json!({ "life": life })).await;
        assert_eq!(status, 200, "{said}");
        let told: Value = serde_json::from_str(&said).unwrap();
        let link = told["join_link"].as_str().unwrap();
        link.strip_prefix("/table/").unwrap().to_string()
    }

    async fn open_table(&self, who: &str, draft: &str) -> bool {
        let (status, said) = self.get(who, &format!("/api/drafts/{draft}/table")).await;
        assert_eq!(status, 200, "{said}");
        serde_json::from_str::<Value>(&said).unwrap()["open"] == true
    }

    /// What `who` is first sent at a waiting table.
    async fn lobby(&self, who: &str, table: &str) -> Value {
        let path = format!("/api/tables/{table}/ws");
        let mut socket = self.socket_at(who, &path).await.ok().unwrap();
        socket.hear().await.unwrap().0
    }
}

/// The seats of the table `join_id`, as its file in `dir` has them.
fn table_seats(dir: &Path, join_id: &str) -> Vec<Value> {
    let files = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    let mut files = files.filter(|p| p.to_str().is_some_and(|p| p.ends_with(".seats.json")));
    let found = files.find_map(|path| {
        let file: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        (file["join_id"] == join_id).then(|| file["seats"].as_array().unwrap().clone())
    });
    found.unwrap()
}

/// The pictures of a seat's cards, each as often as the deck has it, sorted.
fn pictured(seat: &Value) -> Vec<String> {
    let entries = seat["deck"]["cards"].as_array().unwrap().iter();
    let mut pictures: Vec<String> = entries
        .flat_map(|e| {
            let image = e["card"]["image"].as_str().unwrap().to_string();
            std::iter::repeat_n(image, e["count"].as_u64().unwrap() as usize)
        })
        .collect();
    pictures.sort();
    pictures
}

/// What `seat` of the dealt draft as `view` has it should hold.
fn drafted(view: &Value, seat: u64) -> Vec<String> {
    let taken = view["taken"].as_array().unwrap().iter();
    let mut pictures: Vec<String> = taken
        .filter(|t| t["seat"] == seat)
        .flat_map(|t| {
            let own = own(t["pack"].as_u64().unwrap() as usize - 1);
            [own, plains(), plains(), two_faced()].map(|card| picture(&card))
        })
        .collect();
    pictures.sort();
    pictures
}

#[tokio::test]
async fn a_finished_draft_goes_to_one_table_with_each_players_deck_in_their_seat() {
    let players = ["ann", "bo", "cy", "di"];
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    let draft = live.dealt(&players).await;
    let view = live.see("ann", &draft).await;
    let decks = view["decks"].as_array().unwrap();
    assert_eq!(decks.len(), 4);
    assert!(decks.iter().all(|d| d["cards"] == 8), "{decks:?}");
    let path = format!("/api/drafts/{draft}/table");
    assert_eq!(live.post("eve", &path, json!({})).await.0, 403);
    assert_eq!(live.get("eve", &path).await.0, 403);
    assert!(!live.open_table("ann", &draft).await);

    // Bo already sits at a table of their own.
    let (status, said) = live.post("bo", "/api/tables", json!({})).await;
    assert_eq!(status, 201, "{said}");
    let other: Value = serde_json::from_str(&said).unwrap();
    let other = other["table"].as_str().unwrap().to_string();

    // Two at once get one table.
    let (one, two) = tokio::join!(
        live.take_to_table("ann", &draft, Some(30)),
        live.take_to_table("bo", &draft, Some(30))
    );
    assert_eq!(one, two);
    let table = one;
    assert!(live.open_table("di", &draft).await);
    assert_eq!(table_seats(dir.path(), &other).len(), 1);
    // The life is chosen by whoever opens it, and a later choice counts for nothing.
    assert_eq!(live.take_to_table("cy", &draft, Some(99)).await, table);

    // The last seat is kept for Di, who comes by the link alone.
    let join = format!("/api/tables/{table}/join");
    let (status, said) = live.post("eve", &join, json!({})).await;
    assert_eq!(status, 409, "{said}");
    assert_eq!(live.post("di", &join, json!({})).await.0, 200);
    let seats = table_seats(dir.path(), &table);
    for (seat, (who, held)) in players.iter().zip(&seats).enumerate() {
        assert_eq!(held["seat"], seat);
        assert_eq!(held["name"], *who);
        assert_eq!(pictured(held), drafted(&view, seat as u64), "{who}");
        // The card of two faces has its back too.
        let back = &two_faced()["card_faces"][1]["image_uris"]["normal"];
        let cards = held["deck"]["cards"].as_array().unwrap();
        assert!(cards.iter().any(|e| e["card"]["back"] == *back), "{who}");
        let lobby = live.lobby(who, &table).await;
        assert_eq!(lobby["you"], seat);
        assert_eq!(lobby["life"], 30);
        assert_eq!(lobby["yours"], json!({ "commanders": [], "cards": 8 }));
    }

    // A deck given later, even one with a commander, leaves the life chosen.
    let deck = format!("/api/tables/{table}/deck");
    let list = json!({ "lists": ["Commander\n1 Krenko, Mob Boss\nDeck\n1 Plains"] });
    assert_eq!(live.post("ann", &deck, list).await.0, 200);
    assert_eq!(live.lobby("ann", &table).await["life"], 30);
    // Pressing again gives the seat its drafted deck back.
    assert_eq!(live.take_to_table("ann", &draft, None).await, table);
    assert_eq!(live.lobby("ann", &table).await["yours"]["cards"], 8);

    // It waits through a restart, and the game begins.
    live.stop().await;
    let live = Live::start(dir.path(), &clock, true).await;
    assert_eq!(live.take_to_table("cy", &draft, None).await, table);
    let begin = format!("/api/tables/{table}/begin");
    let (status, said) = live.post("ann", &begin, json!({})).await;
    assert_eq!(status, 200, "{said}");

    // Then another table is opened, for everyone, at 20 where none is chosen.
    assert!(!live.open_table("ann", &draft).await);
    let second = live.take_to_table("di", &draft, None).await;
    assert_ne!(second, table);
    for who in &players[..3] {
        assert_eq!(live.take_to_table(who, &draft, None).await, second);
    }
    assert_eq!(live.lobby("di", &second).await["life"], 20);
    let begin = format!("/api/tables/{second}/begin");
    assert_eq!(live.post("ann", &begin, json!({})).await.0, 200);
    live.stop().await;
}

#[tokio::test]
async fn a_table_that_has_gone_is_opened_anew_and_a_copied_list_gives_the_same_deck() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;

    // Not before the draft is over, and not for a life nobody starts at.
    let under_way = live
        .create("ann", 4, settings(2, None, "random", "order"))
        .await;
    let path = format!("/api/drafts/{under_way}/table");
    assert_eq!(live.post("ann", &path, json!({})).await.0, 409);
    let draft = live.dealt(&["ann", "bo"]).await;
    let path = format!("/api/drafts/{draft}/table");
    assert_eq!(live.post("ann", &path, json!({ "life": 0 })).await.0, 400);

    let table = live.take_to_table("ann", &draft, None).await;
    assert_eq!(live.take_to_table("bo", &draft, Some(0)).await, table);
    let leave = format!("/api/tables/{table}/leave");
    assert_eq!(live.post("bo", &leave, json!({})).await.0, 204);
    let leave = format!("/api/tables/{table}/leave");
    assert_eq!(live.post("ann", &leave, json!({})).await.0, 204);
    assert!(!live.open_table("ann", &draft).await);
    let next = live.take_to_table("bo", &draft, None).await;
    assert_ne!(next, table);

    // The list to copy, put in the deck box of any table, is the deck itself.
    let view = live.see("bo", &draft).await;
    let list = view["decks"][1]["list"].as_str().unwrap();
    assert!(list.contains("2 Plains (MDD) 292\n"), "{list}");
    assert!(list.contains("1 Delver of Secrets (INR) 60\n"), "{list}");
    let (_, said) = live.post("cy", "/api/tables", json!({})).await;
    let pasted: Value = serde_json::from_str(&said).unwrap();
    let pasted = pasted["table"].as_str().unwrap().to_string();
    let deck = format!("/api/tables/{pasted}/deck");
    let (status, said) = live.post("cy", &deck, json!({ "lists": [list] })).await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(
        table_seats(dir.path(), &pasted)[0]["deck"],
        table_seats(dir.path(), &next)[0]["deck"]
    );

    // Cards that can't be looked up say so, and no table is left behind.
    let mut cube = real_cube(4);
    for pack in cube["packs"].as_array_mut().unwrap() {
        pack["cards"][0]["number"] = json!("unreachable");
    }
    let body = json!({ "cube": cube, "settings": settings(2, None, "random", "dealt") });
    let (_, said) = live.post("ann", "/api/drafts", body).await;
    let made: Value = serde_json::from_str(&said).unwrap();
    let lost = made["draft"].as_str().unwrap().to_string();
    assert_eq!(live.join("bo", &lost).await.0, 200);
    let path = format!("/api/drafts/{lost}/table");
    for _ in 0..2 {
        let (status, said) = live.post("ann", &path, json!({})).await;
        assert_eq!(
            (status, &*said),
            (502, "Scryfall can't be reached. Try again.")
        );
        assert!(!live.open_table("ann", &lost).await);
    }
    live.stop().await;
}

#[tokio::test]
async fn the_host_starts_a_finished_draft_again_with_everyones_seat_held() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    clock.pass(3 * DAY);
    let draft = live
        .create("ann", 5, settings(2, None, "random", "first"))
        .await;
    assert_eq!(live.join("bo", &draft).await.0, 200);
    clock.pass(DAY);
    let waiting = async |who: &str| {
        let (_, said) = live.get(who, "/api/me").await;
        serde_json::from_str::<Value>(&said).unwrap()["drafts"].clone()
    };
    assert_eq!(waiting("ann").await, 1);
    assert_eq!(waiting("eve").await, 0);
    let again = format!("/api/drafts/{draft}/again");
    assert_eq!(live.post("ann", &again, json!({})).await.0, 409);
    for who in ["ann", "bo", "ann", "bo"] {
        let view = live.see(who, &draft).await;
        assert_eq!(view.get("made"), None);
        let take = json!({ "take": free_pack(&view) });
        assert_eq!(live.make(who, &draft, take).await.0, 200);
    }
    // Finished drafts are not counted.
    assert_eq!(waiting("ann").await, 0);
    // The host alone is told when it was started, which later days do not change.
    clock.pass(DAY);
    assert_eq!(live.see("ann", &draft).await["made"], 3 * DAY);
    assert_eq!(live.see("bo", &draft).await.get("made"), None);

    assert_eq!(live.post("bo", &again, json!({})).await.0, 403);
    let (status, said) = live.post("ann", &again, json!({})).await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(live.post("ann", &again, json!({})).await.1, said);
    let next = serde_json::from_str::<Value>(&said).unwrap()["draft"]
        .as_str()
        .unwrap()
        .to_string();
    let (old, new) = (live.see("bo", &draft).await, live.see("bo", &next).await);
    assert_eq!(old["next"], next.as_str());
    for same in ["settings", "cube", "seats", "you"] {
        assert_eq!(new[same], old[same], "{same}");
    }
    assert_eq!(
        (&new["taken"], &new["waiting"]),
        (&json!([]), &json!([0, 1]))
    );
    assert_eq!(waiting("bo").await, 1);
    // The new one is a draft of its own day.
    for who in ["ann", "bo", "ann", "bo"] {
        let view = live.see(who, &next).await;
        let take = json!({ "take": free_pack(&view) });
        assert_eq!(live.make(who, &next, take).await.0, 200);
    }
    assert_eq!(live.see("ann", &next).await["made"], 5 * DAY);
    // A draft saved before the day was kept has the day it was last touched.
    live.stop().await;
    for entry in fs::read_dir(dir.path().join("drafts")).unwrap() {
        let path = entry.unwrap().path();
        let mut file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let touched = file["touched"].clone();
        file.as_object_mut().unwrap().remove("made").unwrap();
        fs::write(&path, file.to_string()).unwrap();
        assert_eq!(touched, 5 * DAY, "the old one was led to the new one then");
    }
    let live = Live::start(dir.path(), &clock, true).await;
    clock.pass(DAY);
    assert_eq!(live.see("ann", &draft).await["made"], 5 * DAY);
    let again = format!("/api/drafts/{next}/again");
    let (status, said) = live.post("ann", &again, json!({})).await;
    assert_eq!(status, 200, "{said}");
    let next = serde_json::from_str::<Value>(&said).unwrap()["draft"]
        .as_str()
        .unwrap()
        .to_string();
    // A seat nobody takes up is freed, as in any draft.
    let free = format!("/api/drafts/{next}/free");
    assert_eq!(live.post("ann", &free, json!({ "seat": 1 })).await.0, 200);
    live.stop().await;
}

/// A loose-card cube with uniquely tagged cards, plus cards that must never be dealt: cards inside
/// packs, basic lands, other rarities, and `deal: 0` copies. Returns `(cube, all_tags)`.
fn loose_cube(
    commons: usize,
    uncommons: usize,
    rares: usize,
    mythics: usize,
) -> (Value, Vec<String>) {
    let mut cards = Vec::new();
    let mut tags = Vec::new();
    let mut idx = 0usize;
    let mut push = |rarity: &str, kind: &str, count: u32, deal: u32, n: usize| {
        for _ in 0..n {
            idx += 1;
            let tag = format!("LooseCard<{idx}>");
            tags.push(tag.clone());
            let back = if idx % 7 == 0 {
                json!(format!("https://cards.example/back/{idx}.jpg"))
            } else {
                Value::Null
            };
            let color = ["W", "U", "B", "R", "G"][idx % 5];
            cards.push(json!({
                "printing": format!("p-{idx}"),
                "finish": "nonfoil",
                "count": count,
                "deal": deal,
                "name": tag,
                "set": "isd",
                "number": idx.to_string(),
                "rarity": rarity,
                "type": kind,
                "cost": format!("{{{}}}", (idx % 6) + 1),
                "value": (idx % 6) + 1,
                "colors": [color],
                "picture": format!("https://cards.example/normal/{idx}.jpg"),
                "back": back,
            }));
        }
    };
    push("common", "Creature — Human", 1, 1, commons);
    push("uncommon", "Instant", 1, 1, uncommons);
    push("rare", "Sorcery", 1, 1, rares);
    push("mythic", "Planeswalker", 1, 1, mythics);
    // Cards that must never be dealt or counted toward booster capacity.
    push("common", "Basic Land — Plains", 10, 10, 2);
    push("common", "Basic Snow Land — Island", 5, 5, 1);
    push("special", "Artifact", 5, 5, 2);
    push("bonus", "Enchantment", 5, 5, 2);
    push("common", "Creature", 2, 0, 2);

    let pack_tag = "PackOnlyCard<9999>".to_string();
    tags.push(pack_tag.clone());
    let pack_card = json!({
        "printing": "pack-only", "finish": "nonfoil", "count": 4, "deal": 4,
        "name": pack_tag, "set": "isd", "number": "999", "rarity": "common",
        "type": "Creature", "cost": "{W}", "value": 1, "colors": ["W"],
        "picture": "https://cards.example/normal/pack.jpg", "back": null,
    });
    let cube = json!({
        "id": 9,
        "name": "Innistrad",
        "order": "rarity",
        "packs": [{ "id": 1, "name": "Ignored pack", "description": "", "cards": [pack_card] }],
        "cards": cards,
    });
    (cube, tags)
}

/// Checks that `raw` (an HTTP answer or WebSocket frame sent to a seat) mentions no card outside
/// `allowed`, and never mentions `"seed"` or `"PackOnlyCard"`.
fn assert_no_leak(raw: &str, all_tags: &[String], allowed: &std::collections::BTreeSet<String>) {
    assert!(!raw.contains("\"seed\""), "leaked seed: {raw}");
    for tag in all_tags {
        if !allowed.contains(tag) {
            assert!(
                !raw.contains(tag),
                "leaked forbidden card {tag} in message: {raw}"
            );
        }
    }
}

fn allowed_in_view(view: &Value) -> std::collections::BTreeSet<String> {
    let mut allowed = std::collections::BTreeSet::new();
    for key in ["booster", "taken"] {
        if let Some(list) = view[key].as_array() {
            for card in list {
                if let Some(name) = card["name"].as_str() {
                    allowed.insert(name.to_string());
                }
            }
        }
    }
    allowed
}

#[tokio::test]
async fn booster_and_pick2_drafts_never_leak_cards_and_finish_with_open_pools() {
    for (kind, seats, boosters, picks) in [("booster", 3u8, 3u8, 1usize), ("pick2", 2, 3, 2)] {
        let dir = TempDir::new().unwrap();
        let clock = Arc::new(Hands::default());
        let live = Live::start(dir.path(), &clock, true).await;
        let players = &["ann", "bo", "cy"][..usize::from(seats)];
        let need_boosters = usize::from(seats) * usize::from(boosters);
        let (cube, tags) = loose_cube(
            need_boosters * 11 + 5,
            need_boosters * 3 + 2,
            need_boosters,
            2,
        );

        let body = json!({
            "cube": cube,
            "kind": kind,
            "settings": { "seats": seats, "boosters": boosters },
            "name": players[0],
        });
        let (status, created) = live.post(players[0], "/api/drafts", body).await;
        assert_eq!(status, 201, "{created}");
        // Before seats fill, no card is sent to anyone.
        assert_no_leak(&created, &tags, &Default::default());
        let draft = serde_json::from_str::<Value>(&created).unwrap()["draft"]
            .as_str()
            .unwrap()
            .to_string();

        // Door response to an outsider mentions no cards.
        let (_, door) = live.get(players[1], &format!("/api/drafts/{draft}")).await;
        assert_no_leak(&door, &tags, &Default::default());

        let mut sockets = vec![live.socket(players[0], &draft).await.ok().unwrap()];
        let (_, first_ws) = sockets[0].hear().await.unwrap();
        assert_no_leak(&first_ws, &tags, &Default::default());

        for who in &players[1..] {
            let (status, joined) = live.join(who, &draft).await;
            assert_eq!(status, 200, "{joined}");
            let v: Value = serde_json::from_str(&joined).unwrap();
            assert_no_leak(&joined, &tags, &allowed_in_view(&v));
            sockets.push(live.socket(who, &draft).await.ok().unwrap());
            let (ws_v, ws_raw) = sockets.last_mut().unwrap().hear().await.unwrap();
            assert_no_leak(&ws_raw, &tags, &allowed_in_view(&ws_v));
            // Drain updates on earlier sockets and check every one for leaks.
            let len = sockets.len();
            for s in &mut sockets[..len - 1] {
                let (v, raw) = s.hear().await.unwrap();
                assert_no_leak(&raw, &tags, &allowed_in_view(&v));
            }
        }

        // Wrong kind of move, or guessing another seat's card id, is refused without leaking.
        let bo_view = live.see(players[1], &draft).await;
        let bo_card_id = bo_view["booster"][0]["id"].as_u64().unwrap();
        for (made, expected_status) in [
            (json!({ "take": 1 }), 400),
            (json!({ "pick": vec![bo_card_id; picks] }), 409),
            (json!({ "pick": [] }), 409),
        ] {
            let (status, said) = live.make(players[0], &draft, made).await;
            assert_eq!(status, expected_status, "{said}");
            assert_no_leak(&said, &tags, &Default::default());
        }

        // Play the whole draft out, checking every HTTP answer and every WebSocket push for leaks.
        let mut step = 0usize;
        loop {
            let mut over = true;
            let mut picked_any = false;
            for seat in 0..usize::from(seats) {
                let idx = (seat + step) % usize::from(seats);
                let who = players[idx];
                let (status, raw) = live.get(who, &format!("/api/drafts/{draft}")).await;
                assert_eq!(status, 200);
                let view: Value = serde_json::from_str(&raw).unwrap();
                if view["over"] == true {
                    continue;
                }
                over = false;
                assert_no_leak(&raw, &tags, &allowed_in_view(&view));
                assert!(view["pools"].is_null());

                // Check Drafts under way reports the exact waiting booster count.
                let (_, listed_raw) = live.get(who, "/api/drafts").await;
                assert_no_leak(&listed_raw, &tags, &Default::default());
                let listed: Value = serde_json::from_str(&listed_raw).unwrap();
                assert_eq!(listed[0]["waiting_boosters"], view["queued"]);
                assert_eq!(listed[0]["kind"], kind);

                let booster = view["booster"].as_array().unwrap();
                if booster.is_empty() {
                    continue;
                }
                let need = view["need"].as_u64().unwrap() as usize;
                let ids: Vec<u64> = booster
                    .iter()
                    .take(need)
                    .map(|c| c["id"].as_u64().unwrap())
                    .collect();
                let (status, reply) = live.make(who, &draft, json!({ "pick": ids })).await;
                assert_eq!(status, 200, "{reply}");
                let reply_v: Value = serde_json::from_str(&reply).unwrap();
                if reply_v["over"] != true {
                    assert_no_leak(&reply, &tags, &allowed_in_view(&reply_v));
                }
                for sock in &mut sockets {
                    let (v, raw) = sock.hear().await.unwrap();
                    if v["over"] != true {
                        assert_no_leak(&raw, &tags, &allowed_in_view(&v));
                    }
                }
                picked_any = true;
                break;
            }
            if over {
                break;
            }
            assert!(picked_any, "draft stuck at step {step}");
            step += 1;
        }

        // Once over, everyone sees every player's cards, table opening is refused, and Draft again works.
        for who in players {
            let view = live.see(who, &draft).await;
            assert_eq!(view["over"], true);
            let pools = view["pools"].as_array().unwrap();
            assert_eq!(pools.len(), usize::from(seats));
            for pool in pools {
                let cards = pool["cards"].as_array().unwrap();
                assert_eq!(cards.len(), usize::from(boosters) * 15);
                for card in cards {
                    let name = card["name"].as_str().unwrap();
                    assert!(!name.contains("PackOnlyCard"));
                    let kind_str = card["type"].as_str().unwrap();
                    assert!(!kind_str.contains("Basic"));
                    let rarity = card["rarity"].as_str().unwrap();
                    assert!(matches!(rarity, "common" | "uncommon" | "rare" | "mythic"));
                }
            }
        }
        assert_eq!(
            live.post(players[0], &format!("/api/drafts/{draft}/table"), json!({}))
                .await
                .0,
            409
        );
        let (status, said) = live
            .post(players[0], &format!("/api/drafts/{draft}/again"), json!({}))
            .await;
        assert_eq!(status, 200, "{said}");
        let next = serde_json::from_str::<Value>(&said).unwrap()["draft"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(live.see(players[0], &next).await["kind"], kind);
        live.stop().await;
    }
}

#[tokio::test]
async fn short_loose_cubes_are_refused_and_exact_cubes_and_same_seed_work() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;

    // Short of commons, uncommons, or rares+mythics (basic lands & other rarities don't count).
    for (c, u, r, m, can) in [(65, 30, 10, 2, 5), (100, 17, 10, 2, 5), (100, 30, 3, 2, 5)] {
        let (cube, _) = loose_cube(c, u, r, m);
        let body = json!({
            "cube": cube,
            "kind": "pick2",
            "settings": { "seats": 2, "boosters": 3 },
        });
        let (status, said) = live.post("ann", "/api/drafts", body).await;
        assert_eq!(
            (status, said.as_str()),
            (
                400,
                format!("that's 6 boosters, and the cube makes {can}").as_str()
            )
        );
    }

    // Exact cube (66C, 18U, 5R, 1M) deals in full.
    let (exact, _) = loose_cube(66, 18, 5, 1);
    let body = json!({
        "cube": exact,
        "kind": "booster",
        "settings": { "seats": 2, "boosters": 3 },
        "name": "ann",
    });
    let (status, said) = live.post("ann", "/api/drafts", body).await;
    assert_eq!(status, 201, "{said}");
    live.stop().await;

    // Same seed on two fresh servers makes the exact same boosters.
    let mut opened = Vec::new();
    for _ in 0..2 {
        let dir = TempDir::new().unwrap();
        let clock = Arc::new(Hands::default());
        let live = Live::start(dir.path(), &clock, true).await;
        let (cube, _) = loose_cube(100, 30, 10, 4);
        let body = json!({
            "cube": cube,
            "kind": "pick2",
            "settings": { "seats": 2, "boosters": 3 },
            "name": "ann",
        });
        let (status, said) = live.post("ann", "/api/drafts", body).await;
        assert_eq!(status, 201, "{said}");
        let id = serde_json::from_str::<Value>(&said).unwrap()["draft"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(live.join("bo", &id).await.0, 200);
        opened.push((
            live.see("ann", &id).await["booster"].clone(),
            live.see("bo", &id).await["booster"].clone(),
        ));
        live.stop().await;
    }
    assert_eq!(opened[0], opened[1]);
}

#[tokio::test]
async fn booster_draft_restarts_after_every_move_and_pick2_takes_at_most_twelve_visits() {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let mut live = Live::start(dir.path(), &clock, true).await;
    let (cube, _) = loose_cube(80, 25, 8, 2);
    let body = json!({
        "cube": cube,
        "kind": "pick2",
        "settings": { "seats": 2, "boosters": 3 },
        "name": "ann",
    });
    let (status, said) = live.post("ann", "/api/drafts", body).await;
    assert_eq!(status, 201, "{said}");
    let draft = serde_json::from_str::<Value>(&said).unwrap()["draft"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(live.join("bo", &draft).await.0, 200);

    let players = ["ann", "bo"];
    let mut visits = [0usize; 2];
    let mut turn = 0usize;

    loop {
        if live.see("ann", &draft).await["over"] == true {
            break;
        }
        visits[turn] += 1;
        let who = players[turn];
        loop {
            let before = [
                live.get("ann", &format!("/api/drafts/{draft}")).await,
                live.get("bo", &format!("/api/drafts/{draft}")).await,
                live.get("ann", "/api/drafts").await,
                live.get("bo", "/api/drafts").await,
            ];
            live.stop().await;
            live = Live::start(dir.path(), &clock, true).await;
            assert!(live.report.errors.is_empty(), "{:?}", live.report.errors);
            let after = [
                live.get("ann", &format!("/api/drafts/{draft}")).await,
                live.get("bo", &format!("/api/drafts/{draft}")).await,
                live.get("ann", "/api/drafts").await,
                live.get("bo", "/api/drafts").await,
            ];
            assert_eq!(after, before);

            let view = live.see(who, &draft).await;
            let booster = view["booster"].as_array().unwrap();
            if booster.is_empty() {
                break;
            }
            let need = view["need"].as_u64().unwrap() as usize;
            let ids: Vec<u64> = booster
                .iter()
                .take(need)
                .map(|c| c["id"].as_u64().unwrap())
                .collect();
            let (status, said) = live.make(who, &draft, json!({ "pick": ids })).await;
            assert_eq!(status, 200, "{said}");
        }
        turn = 1 - turn;
    }
    assert!(
        visits[0] <= 12 && visits[1] <= 12,
        "visits were {visits:?}, expected at most 12 each"
    );
    live.stop().await;
}

#[tokio::test]
async fn freeing_a_seat_in_a_booster_draft_pauses_picking_and_hands_its_boosters_to_the_next_player()
 {
    let dir = TempDir::new().unwrap();
    let clock = Arc::new(Hands::default());
    let live = Live::start(dir.path(), &clock, true).await;
    let (cube, _) = loose_cube(80, 25, 8, 2);
    let body = json!({
        "cube": cube,
        "kind": "booster",
        "settings": { "seats": 2, "boosters": 3 },
        "name": "ann",
    });
    let (status, said) = live.post("ann", "/api/drafts", body).await;
    assert_eq!(status, 201, "{said}");
    let draft = serde_json::from_str::<Value>(&said).unwrap()["draft"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(live.join("bo", &draft).await.0, 200);

    // Ann picks 1 card (passing to Bo); Bo has not moved yet.
    let ann_view = live.see("ann", &draft).await;
    let bo_first_booster = live.see("bo", &draft).await["booster"].clone();
    let pick = ann_view["booster"][0]["id"].as_u64().unwrap();
    assert_eq!(
        live.make("ann", &draft, json!({ "pick": [pick] })).await.0,
        200
    );
    assert_eq!(live.see("bo", &draft).await["queued"], 2);

    // Host frees Bo's seat. Nobody can pick while it is empty.
    let free = format!("/api/drafts/{draft}/free");
    assert_eq!(live.post("ann", &free, json!({ "seat": 1 })).await.0, 200);
    let paused = live.see("ann", &draft).await;
    assert_eq!(paused["queued"], 0);
    assert_eq!(paused["booster"], json!([]));
    assert_eq!(paused["waiting"], json!([]));
    let (status, said) = live.make("ann", &draft, json!({ "pick": [pick] })).await;
    assert_eq!(
        (status, said.as_str()),
        (409, "waiting for every seat to be filled")
    );

    // Cy takes the freed seat and gets Bo's boosters (the initial one and the passed one).
    assert_eq!(live.join("cy", &draft).await.0, 200);
    let cy_view = live.see("cy", &draft).await;
    assert_eq!(cy_view["you"], 1);
    assert_eq!(cy_view["queued"], 2);
    assert_eq!(cy_view["booster"], bo_first_booster);
    live.stop().await;
}
