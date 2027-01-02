//! Drafting over real TCP and WebSocket sockets without sign-in, where each browser is a person.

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
        let url = format!("ws://{}/api/drafts/{draft}/ws", self.addr);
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
    let under = ["join", "leave", "free", "move", "ws"].map(|what| format!("/{draft}/{what}"));
    for rest in [String::new(), one].into_iter().chain(under) {
        let path = format!("/api/drafts{rest}");
        assert_eq!(live.get("ann", &path).await.0, 404, "{path}");
        assert_eq!(live.post("ann", &path, json!({})).await.0, 404, "{path}");
    }
    assert_eq!(files(dir.path()), before);
    // Tables go on as before.
    let (status, said) = live.post("ann", "/api/tables", json!({ "life": 40 })).await;
    assert_eq!(status, 201, "{said}");
    live.stop().await;
}
