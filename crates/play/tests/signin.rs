//! Sign-in over real TCP against the kit's `FakeProvider`: who may start or join, whose seat is
//! whose, and that requests and sockets from other sites are refused.

use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Command, Stdio};

use async_tungstenite::tokio::connect_async;
use dumpster_kit_oidc::testing::{CLIENT_ID, CLIENT_SECRET, FakeProvider, GROUP, TokenSpec};
use dumpster_kit_oidc::{OidcConfig, SESSION_COOKIE};
use futures_util::StreamExt;
use play::protocol::{CreateTableResp, JoinTableResp, ServerMsg, TableInfoResp};
use play::{Config, Server, SignIn, parse_listen_addr, store};
use serde_json::json;
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tungstenite::client::IntoClientRequest;

struct Site {
    addr: SocketAddr,
    server: Server,
    task: JoinHandle<()>,
    provider: FakeProvider,
    /// The listening socket, held for as long as the site is: each server gets a handle on it, so
    /// nothing else can take the port while one server has stopped and the next has not started.
    port: std::net::TcpListener,
}

impl Site {
    async fn start(dir: &Path) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        port.set_nonblocking(true).unwrap();
        let addr = port.local_addr().unwrap();
        let callback = format!("http://{addr}/auth/callback");
        let provider = FakeProvider::start_with_redirect(&callback).await;
        let config = provider.config();
        Self::serve(dir, port, provider, config).await
    }

    async fn serve(
        dir: &Path,
        port: std::net::TcpListener,
        provider: FakeProvider,
        config: OidcConfig,
    ) -> Self {
        let addr = port.local_addr().unwrap();
        let listener = tokio::net::TcpListener::from_std(port.try_clone().unwrap()).unwrap();
        let sign_in = SignIn::discover(config).await.unwrap();
        let (server, report) = Server::open(Config {
            dir: dir.to_path_buf(),
            seed: Some(1),
            sign_in: Some(sign_in),
            ..Config::default()
        })
        .unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let task = tokio::spawn({
            let server = server.clone();
            async move { server.serve(listener).await.unwrap() }
        });
        Self {
            addr,
            server,
            task,
            provider,
            port,
        }
    }

    /// Stops, and starts again at the same address with the same settings but for `change`.
    async fn restart(self, dir: &Path, change: impl FnOnce(&mut OidcConfig)) -> Self {
        let mut config = self.provider.config();
        change(&mut config);
        self.task.abort();
        let _ = self.task.await;
        Self::serve(dir, self.port, self.provider, config).await
    }

    fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Goes through the sign-in that opening `path` leads to, and gives the callback's answer.
    async fn approve(&self, path: &str, spec: TokenSpec) -> Answer {
        let sent_away = get(self.addr, path, &[]).await;
        assert_eq!(sent_away.status, 303, "{path}");
        let login = get(self.addr, &sent_away.header("location"), &[]).await;
        let authorize = login.header("location");
        let code = self.provider.authorize(&authorize, spec);
        let url = url::Url::parse(&authorize).unwrap();
        let state = url.query_pairs().find(|(name, _)| name == "state");
        let state = state.unwrap().1.into_owned();
        let flow = login.cookie("dk_oidc_flow");
        let back = format!("/auth/callback?code={code}&state={state}");
        get(self.addr, &back, &[("cookie", &flow)]).await
    }

    /// The cookies of a browser that has not been here, signed in as `who`, a member of the group:
    /// the session's and the one that names the browser.
    async fn sign_in(&self, who: &str) -> String {
        let done = self.approve("/", account(who)).await;
        let session = done.cookie(SESSION_COOKIE);
        let page = get(self.addr, "/", &[("cookie", &session)]).await;
        format!("{session}; {}", page.cookie(play::BROWSER_COOKIE))
    }

    /// The status a socket to `table` is refused with, or the socket.
    async fn socket(&self, table: &str, headers: &[(&'static str, &str)]) -> Result<Socket, u16> {
        let url = format!("ws://{}/api/tables/{table}/ws", self.addr);
        let mut request = url.into_client_request().unwrap();
        for (name, value) in headers {
            request.headers_mut().insert(*name, value.parse().unwrap());
        }
        match connect_async(request).await {
            Ok((socket, _)) => Ok(Socket(socket)),
            Err(tungstenite::Error::Http(refused)) => Err(refused.status().as_u16()),
            Err(error) => panic!("{error}"),
        }
    }
}

struct Socket(async_tungstenite::WebSocketStream<async_tungstenite::tokio::ConnectStream>);

impl Socket {
    async fn hear(&mut self) -> (ServerMsg, String) {
        let frame = self.0.next().await.unwrap().unwrap();
        let text = frame.into_text().unwrap().to_string();
        (serde_json::from_str(&text).unwrap(), text)
    }
}

fn account(who: &str) -> TokenSpec {
    TokenSpec {
        sub: format!("account-{who}"),
        email: format!("{who}@private.example"),
        ..TokenSpec::default()
    }
}

struct Answer {
    status: u16,
    headers: ureq::http::HeaderMap,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> String {
        self.headers[name].to_str().unwrap().to_string()
    }

    /// `name=value`, as a browser sends back the cookie this answer set.
    fn cookie(&self, name: &str) -> String {
        let all = self.headers.get_all("set-cookie").iter();
        let mut all = all.map(|value| value.to_str().unwrap().split(';').next().unwrap());
        let found = all.find(|pair| pair.starts_with(&format!("{name}=")));
        found.unwrap_or_else(|| panic!("no {name}")).to_string()
    }
}

/// One request, following no redirect. A `body` makes it a POST.
async fn request(
    addr: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<serde_json::Value>,
) -> Answer {
    let url = format!("http://{addr}{path}");
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    tokio::task::spawn_blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .build()
            .into();
        let mut response = match body {
            Some(body) => {
                let mut request = agent.post(&url).header("content-type", "application/json");
                for (name, value) in &headers {
                    request = request.header(name, value);
                }
                request.send(body.to_string())
            }
            None => {
                let mut request = agent.get(&url);
                for (name, value) in &headers {
                    request = request.header(name, value);
                }
                request.call()
            }
        }
        .unwrap();
        Answer {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.body_mut().read_to_string().unwrap(),
        }
    })
    .await
    .unwrap()
}

async fn get(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> Answer {
    request(addr, path, headers, None).await
}

async fn post(
    addr: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
    body: serde_json::Value,
) -> Answer {
    request(addr, path, headers, Some(body)).await
}

/// Every POST there is, for `table`.
fn posts(table: &str) -> [(String, serde_json::Value); 6] {
    [
        ("/api/tables".into(), json!({ "name": "Eve" })),
        (
            format!("/api/tables/{table}/join"),
            json!({ "name": "Eve" }),
        ),
        (
            format!("/api/tables/{table}/deck"),
            json!({ "lists": [""] }),
        ),
        (format!("/api/tables/{table}/begin"), json!({})),
        (format!("/api/tables/{table}/leave"), json!({})),
        (format!("/api/tables/{table}/remove"), json!({ "seat": 1 })),
    ]
}

async fn create(site: &Site, cookie: &str, name: &str) -> String {
    let body = json!({ "name": name });
    let made = post(site.addr, "/api/tables", &[("cookie", cookie)], body).await;
    assert_eq!(made.status, 201, "{}", made.body);
    serde_json::from_str::<CreateTableResp>(&made.body)
        .unwrap()
        .table
}

async fn info(site: &Site, cookie: &str, table: &str) -> TableInfoResp {
    let path = format!("/api/tables/{table}");
    let answer = get(site.addr, &path, &[("cookie", cookie)]).await;
    serde_json::from_str(&answer.body).unwrap()
}

/// Joins, sends a deck of no cards, and says what was answered.
async fn join(site: &Site, cookie: &str, table: &str, name: &str) -> Vec<String> {
    let headers = [("cookie", cookie)];
    let path = format!("/api/tables/{table}/join");
    let joined = post(site.addr, &path, &headers, json!({ "name": name })).await;
    assert_eq!(joined.status, 200, "{}", joined.body);
    vec![joined.body, deck(site, cookie, table).await]
}

async fn deck(site: &Site, cookie: &str, table: &str) -> String {
    let path = format!("/api/tables/{table}/deck");
    let body = json!({ "lists": [""] });
    let sent = post(site.addr, &path, &[("cookie", cookie)], body).await;
    assert_eq!(sent.status, 200, "{}", sent.body);
    sent.body
}

async fn begin(site: &Site, cookie: &str, table: &str) -> u16 {
    let path = format!("/api/tables/{table}/begin");
    let headers = [("cookie", cookie)];
    post(site.addr, &path, &headers, json!({})).await.status
}

#[tokio::test]
async fn signed_out_and_outside_the_group_are_refused_everything() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    let table = create(&site, &ann, "Ann").await;

    // A table's link leads to sign-in, and from there back to that table.
    let link = format!("/table/{table}");
    let done = site.approve(&link, account("bo")).await;
    assert_eq!(done.header("location"), link);
    let bo = done.cookie(SESSION_COOKIE);
    assert_eq!(get(site.addr, &link, &[("cookie", &bo)]).await.status, 200);

    assert_eq!(get(site.addr, "/", &[]).await.status, 303);
    assert_eq!(get(site.addr, "/page/main.js", &[]).await.status, 303);
    // Receiving a deck needs no session, or what follows the `#` would be lost.
    for path in ["/deck", "/page/open/deck.js", "/page/open/decks.js"] {
        assert_eq!(get(site.addr, path, &[]).await.status, 200, "{path}");
    }
    for (path, body) in posts(&table) {
        assert_eq!(
            post(site.addr, &path, &[], body).await.status,
            401,
            "{path}"
        );
    }
    assert!(matches!(site.socket(&table, &[]).await, Err(303)));

    let spec = TokenSpec {
        groups: vec!["someone-else".into()],
        ..account("cy")
    };
    let denied = site.approve("/", spec).await;
    assert_eq!(denied.status, 403);
    assert!(denied.body.contains("Access denied"), "{}", denied.body);
    let set = denied.headers.get_all("set-cookie");
    let mut set = set.iter().map(|value| value.to_str().unwrap());
    assert!(!set.any(|value| value.starts_with(SESSION_COOKIE)));

    // A session from before the group changed is outside it at once.
    let site = site
        .restart(dir.path(), |config| config.required_group = "others".into())
        .await;
    let headers = [("cookie", ann.as_str())];
    for (path, body) in posts(&table) {
        let answer = post(site.addr, &path, &headers, body).await;
        assert_eq!(answer.status, 403, "{path}");
        assert!(answer.body.contains("Access denied"), "{path}");
    }
    assert!(matches!(site.socket(&table, &headers).await, Err(403)));

    let site = site
        .restart(dir.path(), |config| config.required_group = GROUP.into())
        .await;
    let seats = info(&site, &ann, &table).await.seats;
    assert_eq!(seats.len(), 1, "a refused request changed the table");
}

#[tokio::test]
async fn a_seat_is_its_accounts_alone_and_lasts_a_restart() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    let bo = site.sign_in("bo").await;
    let table = create(&site, &ann, "Ann").await;
    let mut to_ann = vec![deck(&site, &ann, &table).await];
    let to_bo = join(&site, &bo, &table, "Bo").await;

    // The same account in another browser takes a seat of its own, told apart by a number.
    let elsewhere = site.sign_in("ann").await;
    let told = info(&site, &elsewhere, &table).await;
    assert_eq!((told.you, told.held), (None, vec![0]));
    to_ann.extend(join(&site, &elsewhere, &table, "Ann").await);
    let told = info(&site, &ann, &table).await;
    assert_eq!((told.you, told.held), (Some(0), vec![]));
    let names: Vec<_> = told.seats.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Ann", "Bo", "Ann 2"]);

    // A restart in the lobby keeps seat and deck.
    let site = site.restart(dir.path(), |_| {}).await;
    let mut socket = site.socket(&table, &[("cookie", &bo)]).await.ok().unwrap();
    let (message, frame) = socket.hear().await;
    assert!(
        matches!(
            message,
            ServerMsg::Lobby {
                you: 1,
                yours: Some(_),
                ..
            }
        ),
        "{frame}"
    );
    assert_eq!(begin(&site, &ann, &table).await, 200);

    // Someone else, signed in, gets nothing of the running game.
    let cy = site.sign_in("cy").await;
    let headers = [("cookie", cy.as_str())];
    let told = info(&site, &cy, &table).await;
    assert_eq!((told.you, told.held), (None, vec![]));
    assert!(matches!(site.socket(&table, &headers).await, Err(403)));
    let refused = [409, 403, 403, 403, 403];
    for ((path, body), status) in posts(&table).into_iter().skip(1).zip(refused) {
        let answer = post(site.addr, &path, &headers, body).await;
        assert_eq!(answer.status, status, "{path}");
    }

    // A restart in the game keeps each browser its own seat.
    let site = site.restart(dir.path(), |_| {}).await;
    assert_eq!(info(&site, &ann, &table).await.you, Some(0));
    assert_eq!(info(&site, &elsewhere, &table).await.you, Some(2));
    let mut heard = to_bo;
    heard.push(frame);
    for (cookie, seat) in [(&bo, 1u8), (&ann, 0), (&elsewhere, 2)] {
        let socket = site.socket(&table, &[("cookie", cookie)]).await;
        let (message, frame) = socket.ok().unwrap().hear().await;
        assert!(
            matches!(&message, ServerMsg::Snapshot { view, .. } if view.you == seat),
            "{frame}"
        );
        let told = if seat == 1 { &mut heard } else { &mut to_ann };
        told.push(frame);
    }

    // Nobody is told another's account, and the record names neither.
    for (told, other) in [(to_ann.concat(), "bo"), (heard.concat(), "ann")] {
        assert!(!told.contains(&format!("account-{other}")), "{told}");
        assert!(!told.contains(&format!("{other}@private")), "{told}");
    }
    let record = std::fs::read_to_string(store::running_path(dir.path(), 1)).unwrap();
    assert!(!record.contains("account-") && !record.contains("@private"));
    for seat in store::read_seats(dir.path(), 1).unwrap().seats {
        assert!(seat.browsers.iter().all(|b| !record.contains(b)));
    }
    let seats = std::fs::read_to_string(store::seats_path(dir.path(), 1)).unwrap();
    assert!(
        !seats.contains("@private") && !seats.contains("secret"),
        "{seats}"
    );
}

#[tokio::test]
async fn nothing_on_the_way_keeps_a_copy_of_any_answer() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    let table = create(&site, &ann, "Ann").await;

    // The page's files, which a browser may keep and asks about before using, and all else.
    const FILE: &str = "private, no-cache";
    const NEVER: &str = "no-store";

    let signed_in = [("cookie", ann.as_str())];
    for route in Server::route_paths() {
        let file = if route.starts_with("/page/open/") {
            "deck.js"
        } else {
            "main.js"
        };
        let path = route.replace("{join_id}", &table).replace("{*file}", file);
        let kept = if route == "/healthz" || route.starts_with("/api/") {
            NEVER
        } else {
            FILE
        };
        let mut answer = get(site.addr, &path, &signed_in).await;
        if answer.status == 405 {
            answer = post(site.addr, &path, &signed_in, json!({})).await;
        }
        assert_ne!(answer.status, 405, "{route}");
        assert_eq!(answer.header("cache-control"), kept, "{route}");
        if kept == FILE {
            assert_eq!(answer.status, 200, "{route}");
        }

        // Signed out, what is open is as before and the rest is a refusal nobody keeps.
        let mut answer = get(site.addr, &path, &[]).await;
        if answer.status == 405 {
            answer = post(site.addr, &path, &[], json!({})).await;
        }
        let refused = matches!(answer.status, 303 | 401);
        let kept = if refused { NEVER } else { kept };
        assert_eq!(answer.header("cache-control"), kept, "signed out: {route}");
    }

    // Drafting's answers.
    let draft = create_draft(&site, &ann).await;
    for path in ["/api/drafts".to_string(), format!("/api/drafts/{draft}")] {
        let answer = get(site.addr, &path, &signed_in).await;
        assert_eq!(
            (answer.status, answer.header("cache-control")),
            (200, NEVER.into())
        );
    }

    // The sign-in kit's own routes, and what no route answers.
    let others = [
        "/auth/login",
        "/auth/callback",
        "/auth/logout",
        "/signed-out",
        "/page/no-such.js",
        "/no-such",
    ];
    for path in others {
        let answer = get(site.addr, path, &signed_in).await;
        assert_eq!(answer.header("cache-control"), NEVER, "{path}");
    }
    let sent_away = get(site.addr, "/page/main.js", &[]).await;
    assert_eq!(sent_away.status, 303);
    assert_eq!(sent_away.header("cache-control"), NEVER);

    // A file that has not changed is not sent again.
    let first = get(site.addr, "/page/main.js", &signed_in).await;
    let tag = first.header("etag");
    assert!(!first.body.is_empty());
    for held in [tag.clone(), format!("\"old\", W/{tag}")] {
        let headers = [("cookie", ann.as_str()), ("if-none-match", &held)];
        let again = get(site.addr, "/page/main.js", &headers).await;
        assert_eq!((again.status, again.body.as_str()), (304, ""), "{held}");
        assert_eq!(again.header("etag"), tag);
        assert_eq!(again.header("cache-control"), FILE);
    }
    let headers = [("cookie", ann.as_str()), ("if-none-match", "\"old\"")];
    let changed = get(site.addr, "/page/main.js", &headers).await;
    assert_eq!((changed.status, changed.body), (200, first.body));
    let other = get(site.addr, "/page/style.css", &signed_in).await;
    assert_ne!(other.header("etag"), tag);
}

/// What `join` with `body` answers.
async fn ask(site: &Site, cookie: &str, table: &str, body: serde_json::Value) -> Answer {
    let path = format!("/api/tables/{table}/join");
    post(site.addr, &path, &[("cookie", cookie)], body).await
}

/// The seat `join` answers with.
async fn seat(site: &Site, cookie: &str, table: &str, body: serde_json::Value) -> u8 {
    let answer = ask(site, cookie, table, body).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    serde_json::from_str::<JoinTableResp>(&answer.body)
        .unwrap()
        .seat
}

#[tokio::test]
async fn a_browser_shows_one_seat_and_goes_back_only_to_its_accounts_own() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    let bo = site.sign_in("bo").await;
    let table = create(&site, &ann, "Ann").await;
    // A name in use is skipped.
    assert_eq!(
        seat(&site, &bo, &table, json!({ "name": "Ann 2" })).await,
        1
    );
    let second = site.sign_in("ann").await;

    // Before it has chosen, a browser sends no deck, begins nothing and has no socket.
    let headers = [("cookie", second.as_str())];
    for (path, body) in posts(&table).into_iter().skip(2) {
        assert_eq!(post(site.addr, &path, &headers, body).await.status, 403);
    }
    assert!(matches!(site.socket(&table, &headers).await, Err(403)));

    let another = json!({ "name": "Ann" });
    assert_eq!(seat(&site, &second, &table, another.clone()).await, 2);
    assert_eq!(info(&site, &ann, &table).await.seats[2].name, "Ann 3");
    // Another tab has the same cookies, and so the same seat, whatever it asks.
    for body in [another.clone(), json!({ "seat": 0 })] {
        assert_eq!(seat(&site, &second, &table, body).await, 2);
    }
    // Signed in afresh, the browser is still in its seat.
    let session = site.sign_in("ann").await;
    let session = session.split("; ").next().unwrap();
    let again = format!("{session}; {}", second.split("; ").nth(1).unwrap());
    assert_eq!(info(&site, &again, &table).await.you, Some(2));

    // Another account has no seat of Ann's by naming it.
    let cy = site.sign_in("cy").await;
    for wanted in [0, 2, 3] {
        let answer = ask(&site, &cy, &table, json!({ "seat": wanted })).await;
        assert_eq!(answer.status, 403, "{wanted}");
    }

    assert_eq!(seat(&site, &cy, &table, json!({ "name": "Cy" })).await, 3);
    for who in [site.sign_in("ann").await, site.sign_in("dee").await] {
        assert_eq!(ask(&site, &who, &table, another.clone()).await.status, 409);
    }

    // Going back does not put out the browser that had the seat.
    let third = site.sign_in("ann").await;
    assert_eq!(info(&site, &third, &table).await.held, [0, 2]);
    assert_eq!(seat(&site, &third, &table, json!({ "seat": 0 })).await, 0);
    for who in [&ann, &third] {
        assert_eq!(info(&site, who, &table).await.you, Some(0));
    }

    // A table saved before seats had browsers opens, and each browser is a new one to it.
    let path = store::seats_path(dir.path(), 1);
    let saved = std::fs::read_to_string(&path).unwrap();
    let mut saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    for seat in saved["seats"].as_array_mut().unwrap() {
        assert!(seat.as_object_mut().unwrap().remove("browsers").is_some());
    }
    std::fs::write(&path, saved.to_string()).unwrap();
    let site = site.restart(dir.path(), |_| {}).await;
    let told = info(&site, &ann, &table).await;
    assert_eq!((told.you, told.held), (None, vec![0, 2]));
    assert_eq!(seat(&site, &ann, &table, json!({ "seat": 2 })).await, 2);
}

#[tokio::test]
async fn leaving_gives_up_this_browsers_seat_and_no_other_of_the_account() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    let second = site.sign_in("ann").await;
    let table = create(&site, &ann, "Ann").await;
    assert_eq!(seat(&site, &second, &table, json!({})).await, 1);
    let path = format!("/api/tables/{table}/leave");
    let headers = [("cookie", ann.as_str())];
    let left = post(site.addr, &path, &headers, json!({})).await;
    assert_eq!(left.status, 204, "{}", left.body);
    let told = info(&site, &ann, &table).await;
    assert_eq!((told.you, told.held), (None, vec![1]));
    assert_eq!(info(&site, &second, &table).await.you, Some(1));
    // The free seat is taken again before the one that stayed.
    assert_eq!(seat(&site, &ann, &table, json!({})).await, 0);
}

/// A draft for two of a cube of four empty packs.
fn new_draft() -> serde_json::Value {
    let packs: Vec<_> = (1..=4)
        .map(|id| json!({ "id": id, "name": "p", "description": "", "cards": [] }))
        .collect();
    json!({
        "cube": { "id": 1, "name": "c", "order": "rarity", "packs": packs, "cards": [] },
        "settings": { "seats": 2, "by": "random", "how": "order", "order": "snake" },
    })
}

async fn create_draft(site: &Site, cookie: &str) -> String {
    let headers = [("cookie", cookie)];
    let made = post(site.addr, "/api/drafts", &headers, new_draft()).await;
    assert_eq!(made.status, 201, "{}", made.body);
    let made: serde_json::Value = serde_json::from_str(&made.body).unwrap();
    made["draft"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn a_draft_seat_is_its_accounts_and_other_people_and_sites_are_refused() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    let draft = create_draft(&site, &ann).await;
    let path = format!("/api/drafts/{draft}");
    let join = format!("{path}/join");

    assert_eq!(get(site.addr, &path, &[]).await.status, 303);
    let signed_out = post(site.addr, "/api/drafts", &[], new_draft()).await;
    assert_eq!(signed_out.status, 401);
    let elsewhere = [("cookie", ann.as_str()), ("origin", "http://evil.example")];
    let refused = post(site.addr, "/api/drafts", &elsewhere, new_draft()).await;
    assert_eq!(refused.status, 403);
    let refused = post(site.addr, &join, &elsewhere, json!({})).await;
    assert_eq!(refused.status, 403);

    // The account's other browser has no seat until it joins: it goes back, or takes another.
    let second = site.sign_in("ann").await;
    let told = get(site.addr, &path, &[("cookie", &second)]).await;
    let told: serde_json::Value = serde_json::from_str(&told.body).unwrap();
    assert_eq!((&told["you"], &told["held"]), (&json!(null), &json!([0])));
    let another = post(site.addr, &join, &[("cookie", &second)], json!({})).await;
    assert_eq!(another.status, 200, "{}", another.body);
    let another: serde_json::Value = serde_json::from_str(&another.body).unwrap();
    assert_eq!(another["you"], 1);

    let bo = site.sign_in("bo").await;
    let not_theirs = post(site.addr, &join, &[("cookie", &bo)], json!({ "seat": 0 })).await;
    assert_eq!(not_theirs.status, 403);
    // A restart keeps each browser its own seat.
    let site = site.restart(dir.path(), |_| {}).await;
    for (cookie, seat) in [(&ann, 0), (&second, 1)] {
        let seen = get(site.addr, &path, &[("cookie", cookie)]).await;
        let seen: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
        assert_eq!(seen["you"], seat);
        assert!(!seen.to_string().contains("account-"), "{seen}");
    }
}

#[tokio::test]
async fn the_check_fails_on_a_draft_that_cannot_be_read() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    create_draft(&site, &ann).await;
    assert_eq!(get(site.addr, "/healthz", &[]).await.status, 200);
    let damaged = dir.path().join("drafts/00002.json");
    std::fs::write(&damaged, "not a draft").unwrap();

    let config = site.provider.config();
    site.task.abort();
    let _ = site.task.await;
    let listener = tokio::net::TcpListener::from_std(site.port.try_clone().unwrap()).unwrap();
    let (server, report) = Server::open(Config {
        dir: dir.path().to_path_buf(),
        sign_in: Some(SignIn::discover(config).await.unwrap()),
        ..Config::default()
    })
    .unwrap();
    assert_eq!((report.errors.len(), report.loaded_drafts), (1, 1));
    tokio::spawn(server.serve(listener));
    let check = get(site.addr, "/healthz", &[]).await;
    assert_eq!(
        (check.status, check.body.as_str()),
        (503, "a draft can't be read")
    );
    assert_eq!(std::fs::read(&damaged).unwrap(), b"not a draft");
}

#[tokio::test]
async fn with_drafting_off_someone_signed_out_is_told_404_and_not_to_sign_in() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let config = site.provider.config();
    site.task.abort();
    let _ = site.task.await;
    let listener = tokio::net::TcpListener::from_std(site.port.try_clone().unwrap()).unwrap();
    let (server, _) = Server::open(Config {
        dir: dir.path().to_path_buf(),
        sign_in: Some(SignIn::discover(config).await.unwrap()),
        drafting: false,
        ..Config::default()
    })
    .unwrap();
    tokio::spawn(server.serve(listener));
    for path in ["/draft", "/draft/any", "/api/drafts", "/api/drafts/any"] {
        assert_eq!(get(site.addr, path, &[]).await.status, 404, "{path}");
    }
}

/// Every POST and the socket, from elsewhere and then from the site itself, as `who`.
async fn other_sites_are_refused(addr: SocketAddr, own: &str, who: &str, table: &str) {
    for elsewhere in ["http://evil.example", "null"] {
        let headers = [("cookie", who), ("origin", elsewhere)];
        for (path, body) in posts(table) {
            let answer = post(addr, &path, &headers, body).await;
            assert_eq!(answer.status, 403, "{elsewhere} {path}");
        }
        for path in [
            format!("/api/tables/{table}"),
            format!("/api/tables/{table}/ws"),
        ] {
            let answer = get(addr, &path, &headers).await;
            assert_eq!(answer.status, 403, "{elsewhere} {path}");
            assert!(!answer.body.contains("seat"), "{}", answer.body);
        }
    }
    let headers = [("cookie", who), ("origin", own)];
    let seats = get(addr, &format!("/api/tables/{table}"), &headers).await;
    let seats: TableInfoResp = serde_json::from_str(&seats.body).unwrap();
    assert_eq!(seats.seats.len(), 1, "a refused request changed the table");
    // Each is accepted from the site itself; one player is too few to begin.
    for ((path, body), status) in posts(table).into_iter().zip([201, 200, 200, 409]) {
        let answer = post(addr, &path, &headers, body).await;
        assert_eq!(answer.status, status, "{path}: {}", answer.body);
    }
}

#[tokio::test]
async fn requests_and_sockets_from_other_sites_are_refused_with_sign_in() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    let table = create(&site, &ann, "Ann").await;
    other_sites_are_refused(site.addr, &site.origin(), &ann, &table).await;

    let own = [("cookie", ann.as_str()), ("origin", &site.origin())];
    assert!(site.socket(&table, &own).await.is_ok());
    let other = [("cookie", ann.as_str()), ("origin", "http://evil.example")];
    assert!(matches!(site.socket(&table, &other).await, Err(403)));
    // This machine's other names are not the site's address once it has one.
    let local = format!("http://localhost:{}", site.addr.port());
    let headers = [("cookie", ann.as_str()), ("origin", &local)];
    assert!(matches!(site.socket(&table, &headers).await, Err(403)));
}

#[tokio::test]
async fn without_sign_in_a_browser_is_a_person_and_other_sites_are_refused() {
    let dir = TempDir::new().unwrap();
    let (server, _) = Server::open(Config {
        dir: dir.path().to_path_buf(),
        ..Config::default()
    })
    .unwrap();
    let addr = parse_listen_addr("127.0.0.1", 0).unwrap();
    let listener = server.bind(addr).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server.serve(listener));

    // Without sign-in this is not the service the check asks after.
    assert_eq!(get(addr, "/healthz", &[]).await.status, 503);

    // A browser without a cookie is given one that page scripts can't read, and keeps it.
    let page = get(addr, "/", &[]).await;
    let set = page.header("set-cookie");
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax"),
        "{set}"
    );
    let who = page.cookie(play::BROWSER_COOKIE);
    let headers = [("cookie", who.as_str())];
    let page = get(addr, "/", &headers).await;
    assert!(!page.headers.contains_key("set-cookie"));
    assert_eq!(
        get(addr, "/api/me", &headers).await.body,
        r#"{"deckdumpster":null,"table":null,"drafts":0}"#
    );

    let made = post(addr, "/api/tables", &headers, json!({})).await;
    let table: CreateTableResp = serde_json::from_str(&made.body).unwrap();
    let own = format!("http://localhost:{}", addr.port());
    other_sites_are_refused(addr, &own, &who, &table.table).await;
}

#[tokio::test]
async fn only_with_sign_in_may_it_listen_beyond_this_machine() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let anywhere = parse_listen_addr("0.0.0.0", 0).unwrap();
    assert!(site.server.bind(anywhere).await.is_ok());
}

/// The binary with these `PLAY_OIDC_*` settings and no others, on every address.
fn play(dir: &Path, settings: &[(&str, &str)]) -> Command {
    // CI names the release build it is about to deploy.
    let binary = std::env::var_os("PLAY_BINARY");
    let mut command = Command::new(binary.unwrap_or_else(|| env!("CARGO_BIN_EXE_play").into()));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("PLAY_") {
            command.env_remove(name);
        }
    }
    for (name, value) in settings {
        command.env(format!("PLAY_OIDC_{name}"), value);
    }
    command.args(["--addr", "0.0.0.0", "--port", "0", "--dir"]);
    command.arg(dir);
    command
}

#[tokio::test]
async fn the_binary_takes_the_kits_settings_or_says_why_it_will_not_start() {
    let dir = TempDir::new().unwrap();
    let provider = FakeProvider::start().await;
    let key = "ab".repeat(32);
    let settings = |issuer: String| {
        [
            ("ISSUER", issuer),
            ("CLIENT_ID", CLIENT_ID.into()),
            ("CLIENT_SECRET", CLIENT_SECRET.into()),
            ("REDIRECT_URL", "https://play.example/auth/callback".into()),
            ("REQUIRED_GROUP", GROUP.into()),
            ("COOKIE_KEY", key.clone()),
        ]
    };
    let good = settings(provider.issuer.clone());
    let good: Vec<(&str, &str)> = good.iter().map(|(n, v)| (*n, v.as_str())).collect();
    // Nothing listens on port 1.
    let away = settings("http://127.0.0.1:1".into());
    let away: Vec<(&str, &str)> = away.iter().map(|(n, v)| (*n, v.as_str())).collect();

    for (given, said) in [
        (&good[..1], "PLAY_OIDC_CLIENT_ID"),
        (&away[..], "discovery"),
    ] {
        let mut command = play(dir.path(), given);
        let out = tokio::task::spawn_blocking(move || command.output().unwrap());
        let out = out.await.unwrap();
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(said), "{stderr}");
    }

    let mut command = play(dir.path(), &good);
    let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let line = tokio::task::spawn_blocking(move || {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        line
    });
    let line = line.await.unwrap();
    let port = line.split("listening on http://0.0.0.0:").nth(1);
    let port: u16 = port.unwrap().split(' ').next().unwrap().parse().unwrap();
    let check = get(([127, 0, 0, 1], port).into(), "/healthz", &[]).await;

    // Asked to stop, as a deploy asks, it does so itself.
    let stop = format!("kill -TERM {}", child.id());
    let sent = Command::new("sh").args(["-c", &stop]).status().unwrap();
    assert!(sent.success());
    let status = tokio::task::spawn_blocking(move || child.wait().unwrap());
    let status = status.await.unwrap();
    assert!(status.success(), "{status}");
    assert_eq!((check.status, check.body.as_str()), (200, "ok"));
}

#[tokio::test]
async fn the_check_needs_no_account_and_fails_when_games_cannot_be_saved() {
    let dir = TempDir::new().unwrap();
    let games = dir.path().join("games");
    let site = Site::start(&games).await;
    let check = get(site.addr, "/healthz", &[]).await;
    assert_eq!((check.status, check.body.as_str()), (200, "ok"));

    // A file where the folder was: nothing can be written under it, even by root.
    std::fs::remove_dir_all(&games).unwrap();
    std::fs::write(&games, "").unwrap();
    assert_eq!(get(site.addr, "/healthz", &[]).await.status, 503);
}

#[tokio::test]
async fn a_further_seat_called_by_its_place_is_numbered_from_2_when_it_is_named() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let bo = site.sign_in("bo").await;
    let table = create(&site, &bo, "Bo").await;
    let first = site.sign_in("dee").await;
    let second = site.sign_in("dee").await;
    assert_eq!(seat(&site, &first, &table, json!({})).await, 1);
    assert_eq!(seat(&site, &second, &table, json!({})).await, 2);
    assert_eq!(info(&site, &bo, &table).await.seats[2].name, "Player 3");

    let path = format!("/api/tables/{table}/name");
    let headers = [("cookie", second.as_str())];
    let named = post(site.addr, &path, &headers, json!({ "name": "Dee" })).await;
    assert_eq!(named.status, 204, "{}", named.body);
    assert_eq!(info(&site, &bo, &table).await.seats[2].name, "Dee 2");
}

#[tokio::test]
async fn removing_belongs_to_the_starting_seat_not_its_account() {
    let dir = TempDir::new().unwrap();
    let site = Site::start(dir.path()).await;
    let ann = site.sign_in("ann").await;
    let bo = site.sign_in("bo").await;
    let ann_second = site.sign_in("ann").await;
    let table = create(&site, &ann, "Ann").await;
    assert_eq!(seat(&site, &bo, &table, json!({ "name": "Bo" })).await, 1);
    assert_eq!(seat(&site, &ann_second, &table, json!({})).await, 2);

    // A second seat of the same account does not have the right to remove.
    let mut second_ws = site
        .socket(&table, &[("cookie", &ann_second)])
        .await
        .ok()
        .unwrap();
    assert!(matches!(
        second_ws.hear().await.0,
        ServerMsg::Lobby {
            you: 2,
            can_remove: false,
            ..
        }
    ));
    let remove = format!("/api/tables/{table}/remove");
    let refused = post(
        site.addr,
        &remove,
        &[("cookie", &ann_second)],
        json!({ "seat": 1 }),
    )
    .await;
    assert_eq!(refused.status, 403, "{}", refused.body);

    // The starter can remove their own account's other seat; only that browser is marked removed.
    let ok = post(
        site.addr,
        &remove,
        &[("cookie", &ann)],
        json!({ "seat": 2 }),
    )
    .await;
    assert_eq!(ok.status, 204, "{}", ok.body);
    assert!(matches!(second_ws.hear().await.0, ServerMsg::Removed));
    let second_info = info(&site, &ann_second, &table).await;
    assert_eq!(
        (second_info.you, second_info.held, second_info.removed),
        (None, vec![0], true)
    );
    let starter_info = info(&site, &ann, &table).await;
    assert_eq!((starter_info.you, starter_info.removed), (Some(0), false));

    // Starter leaves and sits down again: Bo keeps the right.
    let left = post(
        site.addr,
        &format!("/api/tables/{table}/leave"),
        &[("cookie", &ann)],
        json!({}),
    )
    .await;
    assert_eq!(left.status, 204, "{}", left.body);
    assert_eq!(seat(&site, &ann, &table, json!({})).await, 0);
    assert_eq!(
        post(
            site.addr,
            &remove,
            &[("cookie", &ann)],
            json!({ "seat": 1 }),
        )
        .await
        .status,
        403
    );
    assert_eq!(
        post(site.addr, &remove, &[("cookie", &bo)], json!({ "seat": 0 }),)
            .await
            .status,
        204
    );
}
