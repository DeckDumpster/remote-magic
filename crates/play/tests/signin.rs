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
use play::protocol::{CreateTableResp, ServerMsg, TableInfoResp};
use play::{Config, Server, SignIn, parse_listen_addr, store};
use serde_json::json;
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tungstenite::client::IntoClientRequest;

struct Site {
    addr: SocketAddr,
    /// Kept open across a restart, so that nothing else can take the port meanwhile.
    listener: std::net::TcpListener,
    server: Server,
    task: JoinHandle<()>,
    provider: FakeProvider,
}

impl Site {
    async fn start(dir: &Path) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let callback = format!("http://{addr}/auth/callback");
        let provider = FakeProvider::start_with_redirect(&callback).await;
        let config = provider.config();
        Self::serve(dir, listener, provider, config).await
    }

    async fn serve(
        dir: &Path,
        listener: std::net::TcpListener,
        provider: FakeProvider,
        config: OidcConfig,
    ) -> Self {
        let addr = listener.local_addr().unwrap();
        let sign_in = SignIn::discover(config).await.unwrap();
        let (server, report) = Server::open(Config {
            dir: dir.to_path_buf(),
            seed: Some(1),
            sign_in: Some(sign_in),
            ..Config::default()
        })
        .unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let serving = tokio::net::TcpListener::from_std(listener.try_clone().unwrap()).unwrap();
        let task = tokio::spawn({
            let server = server.clone();
            async move { server.serve(serving).await.unwrap() }
        });
        Self {
            addr,
            listener,
            server,
            task,
            provider,
        }
    }

    /// Stops, and starts again at the same address with the same settings but for `change`.
    async fn restart(self, dir: &Path, change: impl FnOnce(&mut OidcConfig)) -> Self {
        let mut config = self.provider.config();
        change(&mut config);
        self.task.abort();
        let _ = self.task.await;
        Self::serve(dir, self.listener, self.provider, config).await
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

    /// The session cookie of `who`, a member of the group.
    async fn sign_in(&self, who: &str) -> String {
        let done = self.approve("/", account(who)).await;
        done.cookie(SESSION_COOKIE)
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
fn posts(table: &str) -> [(String, serde_json::Value); 4] {
    [
        ("/api/tables".into(), json!({ "name": "Eve", "life": 40 })),
        (
            format!("/api/tables/{table}/join"),
            json!({ "name": "Eve" }),
        ),
        (
            format!("/api/tables/{table}/deck"),
            json!({ "lists": [""] }),
        ),
        (format!("/api/tables/{table}/begin"), json!({})),
    ]
}

async fn create(site: &Site, cookie: &str, name: &str) -> String {
    let body = json!({ "name": name, "life": 40 });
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

    // The same account in another browser has the same seat, not a second one.
    let elsewhere = site.sign_in("ann").await;
    assert_eq!(info(&site, &elsewhere, &table).await.you, Some(0));
    let path = format!("/api/tables/{table}/join");
    let again = post(
        site.addr,
        &path,
        &[("cookie", &elsewhere)],
        json!({ "name": "Ann again" }),
    )
    .await;
    assert_eq!(again.status, 200);
    assert_eq!(info(&site, &ann, &table).await.seats.len(), 2);
    to_ann.push(again.body);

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
    assert_eq!(info(&site, &cy, &table).await.you, None);
    assert!(matches!(site.socket(&table, &headers).await, Err(403)));
    let refused = [409, 403, 403];
    for ((path, body), status) in posts(&table).into_iter().skip(1).zip(refused) {
        let answer = post(site.addr, &path, &headers, body).await;
        assert_eq!(answer.status, status, "{path}");
    }

    // A restart in the game keeps the seat, for the full table's own players too.
    let site = site.restart(dir.path(), |_| {}).await;
    assert_eq!(info(&site, &elsewhere, &table).await.you, Some(0));
    let mut heard = to_bo;
    heard.push(frame);
    for (cookie, seat, told) in [(&bo, 1u8, &mut heard), (&ann, 0u8, &mut to_ann)] {
        let socket = site.socket(&table, &[("cookie", cookie)]).await;
        let (message, frame) = socket.ok().unwrap().hear().await;
        assert!(
            matches!(&message, ServerMsg::Snapshot { view, .. } if view.you == seat),
            "{frame}"
        );
        told.push(frame);
    }

    // Nobody is told another's account, and the record names neither.
    for (told, other) in [(to_ann.concat(), "bo"), (heard.concat(), "ann")] {
        assert!(!told.contains(&format!("account-{other}")), "{told}");
        assert!(!told.contains(&format!("{other}@private")), "{told}");
    }
    let record = std::fs::read_to_string(store::running_path(dir.path(), 1)).unwrap();
    assert!(!record.contains("account-") && !record.contains("@private"));
    let seats = std::fs::read_to_string(store::seats_path(dir.path(), 1)).unwrap();
    assert!(
        !seats.contains("@private") && !seats.contains("secret"),
        "{seats}"
    );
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
        r#"{"deckdumpster":null,"table":null}"#
    );

    let made = post(addr, "/api/tables", &headers, json!({ "life": 40 })).await;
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
