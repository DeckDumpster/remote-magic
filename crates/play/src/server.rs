//! Axum HTTP router, WebSocket lifecycle, where it may listen, and multi-table registry.

use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Request, State as AxumState};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, any, get, post};
use axum::{Json, Router};
use deck::{Deck, Scryfall};
use drafts::names::{place_name, seat_name};
use drafts::{Caller, Drafts, Finished};
use dumpster_kit_oidc::Oidc;
use futures_util::{SinkExt, StreamExt};
use record::{Seat, State};
use sha2::{Digest, Sha256};
use table::Table;
use tokio::net::TcpListener;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use tokio::task::JoinSet;

use crate::identity::{self, Own, Person, SignIn};
use crate::opening;
use crate::protocol::{
    BeginTableResp, ClientMsg, CreateTableReq, CreateTableResp, DeckReq, DraftTableOpen,
    DraftTableReq, DraftTableResp, JoinTableReq, JoinTableResp, MeResp, NameReq, RemoveSeatReq,
    TableInfoResp, WrongLine, WrongLines,
};
use crate::room::{Connected, Room, record_header, recover_game};
use crate::seed::SeedSource;
use crate::store::{
    DiskHooks, FromDraft, Journal, Kept, NoopHooks, SeatRecord, SeatsFile, clean_tmp_files,
    commander_life, scan_dir, write_seats,
};

// `FILES`: every file in `page/`, by name.
include!(concat!(env!("OUT_DIR"), "/page.rs"));

/// Time since the Unix epoch, never going backwards while one server runs. It tells how long a
/// connection has been silent and, across restarts, how long a waiting table has not been open.
pub trait Clock: Send + Sync {
    fn now(&self) -> Duration;
}

/// The machine's own clock: its date when made, and from then on its steady one.
pub struct SystemClock(Duration, Instant);

impl Default for SystemClock {
    fn default() -> Self {
        let date = SystemTime::now().duration_since(UNIX_EPOCH);
        Self(date.unwrap_or_default(), Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0 + self.1.elapsed()
    }
}

/// Server configuration.
pub struct Config {
    /// Folder holding running games, who holds their seats and finished `.game.gz` records.
    pub dir: PathBuf,
    /// Optional fixed seed for reproducible tests; `None` uses OS randomness.
    pub seed: Option<u64>,
    /// Optional disk fault/kill hooks for tests.
    pub hooks: Arc<dyn DiskHooks>,
    /// Looks cards up; `None` asks Scryfall and keeps its answers in `dir`.
    pub scryfall: Option<Arc<Scryfall>>,
    pub clock: Arc<dyn Clock>,
    /// Who may play. `None` is no sign-in: this machine only, and each browser is one person.
    pub sign_in: Option<SignIn>,
    /// The address of the deckdumpster the page reads a player's decks from, without a `/` at its
    /// end.
    pub deckdumpster: Option<String>,
    /// Whether there is drafting. Without it its addresses are `404` and its files are left alone.
    pub drafting: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dir: PathBuf::from(".runtime"),
            seed: None,
            hooks: Arc::new(NoopHooks),
            scryfall: None,
            clock: Arc::new(SystemClock::default()),
            sign_in: None,
            deckdumpster: None,
            drafting: true,
        }
    }
}

/// Errors reported during startup recovery (damaged files left untouched).
#[derive(Clone, Debug, Default)]
pub struct StartupReport {
    pub loaded_tables: usize,
    pub loaded_drafts: usize,
    pub errors: Vec<String>,
}

/// Result of starting a table directly from an in-memory [`record::State`].
#[derive(Clone, Debug)]
pub struct StartedTable {
    pub id: u64,
    pub join_id: String,
    pub join_link: String,
    /// Each seat's [`BROWSER_COOKIE`](crate::BROWSER_COOKIE), which holds it where there is no
    /// sign-in.
    pub seats: Vec<(Seat, String)>,
}

/// Validates that `addr` is on this machine only (`127.0.0.1` or `::1` / loopback).
pub fn validate_loopback(addr: SocketAddr) -> Result<SocketAddr, String> {
    if !addr.ip().is_loopback() {
        return Err(format!(
            "refusing to listen on {}: only loopback addresses (127.0.0.1 or ::1) are allowed",
            addr.ip()
        ));
    }
    Ok(addr)
}

/// Parses a host string and port into an address to listen on.
pub fn parse_listen_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
    let ip: IpAddr = host
        .parse()
        .map_err(|_| format!("invalid listen address: {host}"))?;
    Ok(SocketAddr::new(ip, port))
}

pub fn default_addr(port: u16) -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)
}

/// Shared state of a running server instance.
#[derive(Clone)]
pub struct Server {
    inner: Arc<ServerInner>,
}

struct ServerInner {
    dir: PathBuf,
    tables: Mutex<HashMap<String, Arc<AsyncMutex<Room>>>>,
    next_game_id: AtomicU64,
    rng: Arc<Mutex<SeedSource>>,
    hooks: Arc<dyn DiskHooks>,
    scryfall: Arc<Scryfall>,
    clock: Arc<dyn Clock>,
    sign_in: Option<SignIn>,
    deckdumpster: Option<String>,
    /// The number the next taking of a seat gets.
    next_join: AtomicU64,
    /// `None` where drafting is off.
    drafts: Option<Drafts>,
    /// Held while a draft's table is opened, so that two asking at once get one.
    opening: AsyncMutex<()>,
}

/// The server's clock and chance, as the drafts have them.
struct DraftHost {
    clock: Arc<dyn Clock>,
    rng: Arc<Mutex<SeedSource>>,
}

impl drafts::Host for DraftHost {
    fn now(&self) -> Duration {
        self.clock.now()
    }

    fn seed(&self) -> u64 {
        self.rng.lock().unwrap().next_u64()
    }

    fn token(&self) -> String {
        self.rng.lock().unwrap().hex_token(16)
    }
}

impl Server {
    /// Opens `config.dir`, recovers every intact running or lobby game, finishes any interrupted
    /// endings, and leaves any damaged files untouched (reporting them in [`StartupReport`]).
    pub fn open(config: Config) -> Result<(Self, StartupReport), String> {
        fs::create_dir_all(&config.dir).map_err(|e| format!("{}: {e}", config.dir.display()))?;
        let (ids, next_id) =
            scan_dir(&config.dir).map_err(|e| format!("{}: {e}", config.dir.display()))?;

        let mut rng = SeedSource::from_option(config.seed);
        let mut tables = HashMap::new();
        let mut report = StartupReport::default();
        let mut next_join = 1;

        for id in ids {
            match recover_game(&config.dir, id, || rng.next_u64(), config.hooks.clone()) {
                Ok(Some(mut room)) => {
                    // A table left waiting too long while the server was down goes now.
                    if room.tick(config.clock.now()) {
                        continue;
                    }
                    let last = room.seats.iter().map(|s| s.joined + 1).max();
                    next_join = next_join.max(last.unwrap_or(0));
                    tables.insert(room.join_id.clone(), Arc::new(AsyncMutex::new(room)));
                    report.loaded_tables += 1;
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!("play: skipping damaged game {id:05}: {err}");
                    report.errors.push(err);
                }
            }
        }
        let _ = clean_tmp_files(&config.dir);

        let scryfall = config.scryfall;
        let scryfall =
            scryfall.unwrap_or_else(|| Arc::new(Scryfall::new(config.dir.join("cards"))));
        let rng = Arc::new(Mutex::new(rng));
        let drafts = config.drafting.then(|| {
            let host = DraftHost {
                clock: config.clock.clone(),
                rng: rng.clone(),
            };
            Drafts::open(config.dir.clone(), Arc::new(host))
        });
        if let Some(drafts) = &drafts {
            for err in drafts.errors() {
                eprintln!("play: skipping damaged draft: {err}");
                report.errors.push(err.clone());
            }
            report.loaded_drafts = drafts.count();
        }

        let server = Self {
            inner: Arc::new(ServerInner {
                dir: config.dir,
                tables: Mutex::new(tables),
                next_game_id: AtomicU64::new(next_id),
                rng,
                hooks: config.hooks,
                scryfall,
                clock: config.clock,
                sign_in: config.sign_in,
                deckdumpster: config.deckdumpster,
                next_join: AtomicU64::new(next_join),
                drafts,
                opening: AsyncMutex::new(()),
            }),
        };
        Ok((server, report))
    }

    /// Creates a table already started from `state` (for tests now and issue 10 later).
    pub fn create_started(&self, state: State) -> Result<StartedTable, String> {
        let seed = self.next_seed();
        let table = Table::with_header(record_header(), state, seed)
            .ok_or_else(|| "state must have 2 to 4 seats numbered from 0".to_string())?;
        let id = self.inner.next_game_id.fetch_add(1, Ordering::SeqCst);
        let join_id = self.next_token(16);
        let mut seats = Vec::with_capacity(table.state().players.len());
        let mut tokens = Vec::with_capacity(table.state().players.len());
        for (&seat, player) in &table.state().players {
            let token = self.next_token(32);
            seats.push(SeatRecord {
                seat,
                name: player.name.clone(),
                person: Person::browser(&token).key,
                browsers: Vec::new(),
                chosen_name: false,
                joined: self.next_join(),
                starter: false,
                seated: u64::from(seat) + 1,
                deck: None,
            });
            tokens.push((seat, token));
        }
        let sf = SeatsFile {
            id,
            join_id: join_id.clone(),
            life: commander_life(),
            seats,
            open_at: None,
            removed: Vec::new(),
            draft: None,
        };
        write_seats(&self.inner.dir, &sf).map_err(|e| e.to_string())?;
        let journal = Journal::create(&self.inner.dir, id, table.lines(), self.inner.hooks.clone())
            .map_err(|e| e.to_string())?;
        let room = Room::new_running(
            self.inner.dir.clone(),
            sf,
            table,
            journal,
            self.inner.hooks.clone(),
        );
        self.inner
            .tables
            .lock()
            .unwrap()
            .insert(join_id.clone(), Arc::new(AsyncMutex::new(room)));
        Ok(StartedTable {
            id,
            join_link: format!("/table/{join_id}"),
            join_id,
            seats: tokens,
        })
    }

    /// The path of every route the server has but drafting's and the sign-in kit's own.
    pub fn route_paths() -> impl Iterator<Item = &'static str> {
        let all = account_routes().into_iter().chain(open_routes());
        all.map(|(path, _)| path)
    }

    /// The routes, refusing any site but `own`.
    fn router(&self, own: Own) -> Router {
        let mut routes = mounted(account_routes());
        if self.inner.drafts.is_some() {
            routes = routes.merge(mounted(draft_pages()));
        }
        let routes = routes.with_state(self.clone());
        let routes = match &self.inner.drafts {
            Some(drafts) => {
                let table = get(draft_table_open).post(take_to_table);
                let tables = Router::new().route("/api/drafts/{draft}/table", table);
                let routes = routes.merge(tables.with_state(self.clone()));
                let drafting = drafts::router().with_state(drafts.clone());
                routes.merge(drafting.layer(middleware::map_request(as_caller)))
            }
            None => routes,
        };
        let sign_in = self.inner.sign_in.is_some();
        let server = self.clone();
        let routes = routes.layer(middleware::from_fn(move |req: Request, next: Next| {
            let server = server.clone();
            async move { identity::identify(sign_in, || server.next_token(32), req, next).await }
        }));
        // The last layer added is the first a request meets.
        let routes = match &self.inner.sign_in {
            Some(SignIn { oidc, .. }) => routes
                .layer(middleware::from_fn_with_state(oidc.clone(), Oidc::layer))
                .merge(oidc.router()),
            None => routes,
        };
        let own = Arc::new(own);
        // Added after the layers, so that neither needs an account: a check, and receiving a deck,
        // where being sent to sign in would lose what follows the `#`.
        let mut open = mounted(open_routes()).with_state(self.clone());
        // Where drafting is off its addresses are missing to everyone, signed in or not.
        if self.inner.drafts.is_none() {
            let missing = any(|| async { StatusCode::NOT_FOUND });
            for (path, _) in draft_pages() {
                open = open.route(path, missing.clone());
            }
            open = open
                .route("/api/drafts", missing.clone())
                .route("/api/drafts/{*rest}", missing);
        }
        routes
            .layer(middleware::from_fn_with_state(own, identity::own_site))
            .merge(open)
            .layer(middleware::map_response(unkept))
    }

    /// Binds a TCP listener on `addr`. Without sign-in it must be on this machine.
    pub async fn bind(&self, addr: SocketAddr) -> Result<TcpListener, String> {
        if self.inner.sign_in.is_none() {
            validate_loopback(addr)?;
        }
        TcpListener::bind(addr)
            .await
            .map_err(|e| format!("bind {addr}: {e}"))
    }

    /// Serves HTTP and WebSocket connections on `listener` until shutdown.
    pub async fn serve(self, listener: TcpListener) -> Result<(), String> {
        let server = self.clone();
        // Held here, so that it stops with this future however that ends.
        let mut ticking = JoinSet::new();
        ticking.spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(1));
            loop {
                every.tick().await;
                server.tick().await;
            }
        });
        let own = match &self.inner.sign_in {
            Some(sign_in) => Own::Site(sign_in.origin.clone()),
            None => Own::Machine {
                port: listener.local_addr().map_err(|e| e.to_string())?.port(),
            },
        };
        let served = axum::serve(listener, self.router(own)).await;
        served.map_err(|e| e.to_string())
    }

    /// Pings each connection that is due, lets go of those silent too long and of waiting tables
    /// nobody has had open for an hour, by the clock. A serving server does this every second.
    pub async fn tick(&self) {
        if let Some(drafts) = &self.inner.drafts {
            drafts.tick();
        }
        let rooms: Vec<_> = self
            .inner
            .tables
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect();
        for room in rooms {
            let mut room = room.lock().await;
            if room.tick(self.inner.clock.now()) {
                self.forget(&room.join_id);
            }
        }
    }

    fn next_seed(&self) -> u64 {
        self.inner.rng.lock().unwrap().next_u64()
    }

    fn next_join(&self) -> u64 {
        self.inner.next_join.fetch_add(1, Ordering::SeqCst)
    }

    /// The link of the waiting table `person` had open last, of those they have a seat at.
    async fn waiting_table(&self, person: &str) -> Option<String> {
        let rooms: Vec<_> = self
            .inner
            .tables
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect();
        let mut last = None;
        for room in rooms {
            let room = room.lock().await;
            if let Some(joined) = room.waiting_last(person) {
                // Seats saved before they were numbered go by their table's number.
                last = last.max(Some((joined, room.id, room.join_id.clone())));
            }
        }
        last.map(|(.., join_id)| format!("/table/{join_id}"))
    }

    fn next_token(&self, bytes: usize) -> String {
        self.inner.rng.lock().unwrap().hex_token(bytes)
    }

    fn get_room(&self, join_id: &str) -> Option<Arc<AsyncMutex<Room>>> {
        self.inner.tables.lock().unwrap().get(join_id).cloned()
    }

    /// The table, locked, if it is still there once the lock is had.
    async fn lock_room(&self, join_id: &str) -> Option<OwnedMutexGuard<Room>> {
        let room = self.get_room(join_id)?.lock_owned().await;
        (!room.is_gone()).then_some(room)
    }

    fn keep(&self, room: Room) {
        self.inner
            .tables
            .lock()
            .unwrap()
            .insert(room.join_id.clone(), Arc::new(AsyncMutex::new(room)));
    }

    /// The table of the draft `draft` that waits for its game, locked.
    async fn draft_table(&self, draft: &str) -> Option<OwnedMutexGuard<Room>> {
        let rooms: Vec<_> = self
            .inner
            .tables
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect();
        for room in rooms {
            let room = room.lock_owned().await;
            if room.waiting_for_draft() == Some(draft) {
                return Some(room);
            }
        }
        None
    }

    fn forget(&self, join_id: &str) {
        self.inner.tables.lock().unwrap().remove(join_id);
    }
}

type Route = (&'static str, MethodRouter<Server>);

/// The routes that need an account where there is sign-in.
fn account_routes() -> Vec<Route> {
    vec![
        ("/", get(serve_page)),
        ("/table/{join_id}", get(serve_page)),
        ("/page/{*file}", get(serve_file)),
        ("/api/me", get(me)),
        ("/api/tables", post(create_table)),
        ("/api/tables/{join_id}", get(get_table)),
        ("/api/tables/{join_id}/join", post(join_table)),
        ("/api/tables/{join_id}/leave", post(leave_table)),
        ("/api/tables/{join_id}/remove", post(remove_seat)),
        ("/api/tables/{join_id}/name", post(offer_name)),
        (
            "/api/tables/{join_id}/deck",
            post(set_deck).delete(drop_deck),
        ),
        ("/api/tables/{join_id}/begin", post(begin_table)),
        ("/api/tables/{join_id}/ws", get(ws_table)),
    ]
}

/// Drafting's pages, which need an account too and are missing where drafting is off.
fn draft_pages() -> Vec<Route> {
    vec![
        ("/draft", get(serve_draft)),
        ("/draft/{draft}", get(serve_draft)),
    ]
}

/// The routes that never need one.
fn open_routes() -> Vec<Route> {
    vec![
        ("/healthz", get(healthz)),
        ("/deck", get(serve_deck)),
        ("/page/open/{*file}", get(serve_open_file)),
    ]
}

fn mounted(routes: Vec<Route>) -> Router<Server> {
    let routes = routes.into_iter();
    routes.fold(Router::new(), |router, (path, to)| router.route(path, to))
}

/// Tells the drafts who is asking.
async fn as_caller(mut req: Request) -> Request {
    if let Some(person) = req.extensions().get::<Person>().cloned() {
        req.extensions_mut().insert(caller(person));
    }
    req
}

/// `person`, as the drafts know who is asking.
fn caller(person: Person) -> Caller {
    Caller {
        key: person.key,
        browser: person.browser,
        name: person.name,
    }
}

/// Says that an answer is not to be kept by anyone, unless it says what may be: only a file of the
/// page does.
async fn unkept(mut response: Response) -> Response {
    let never = HeaderValue::from_static("no-store");
    let headers = response.headers_mut();
    headers.entry(header::CACHE_CONTROL).or_insert(never);
    response
}

/// Answers 200 only when the service can play: sign-in is set up, games can be saved and every
/// draft's file was read. It does not ask Scryfall, and names no game and no player.
async fn healthz(AxumState(server): AxumState<Server>) -> (StatusCode, &'static str) {
    if server.inner.sign_in.is_none() {
        return (StatusCode::SERVICE_UNAVAILABLE, "no sign-in");
    }
    // A `.tmp` name, so that one left behind is cleared at the next start.
    let probe = server.inner.dir.join("healthz.tmp");
    if fs::write(&probe, "ok").is_err() {
        return (StatusCode::SERVICE_UNAVAILABLE, "games cannot be saved");
    }
    let _ = fs::remove_file(probe);
    let drafts = server.inner.drafts.as_ref();
    if drafts.is_some_and(|drafts| !drafts.errors().is_empty()) {
        return (StatusCode::SERVICE_UNAVAILABLE, "a draft can't be read");
    }
    (StatusCode::OK, "ok")
}

async fn me(AxumState(server): AxumState<Server>, person: Person) -> Json<MeResp> {
    Json(MeResp {
        deckdumpster: server.inner.deckdumpster.clone(),
        table: server.waiting_table(&person.key).await,
        drafts: server
            .inner
            .drafts
            .as_ref()
            .map(|drafts| drafts.waiting_for(&person.key)),
    })
}

async fn serve_page(asked: HeaderMap) -> Response {
    page_file("index.html", &asked)
}

async fn serve_file(AxumPath(file): AxumPath<String>, asked: HeaderMap) -> Response {
    page_file(&file, &asked)
}

async fn serve_draft(asked: HeaderMap) -> Response {
    page_file("draft/index.html", &asked)
}

async fn serve_deck(asked: HeaderMap) -> Response {
    page_file("open/deck.html", &asked)
}

/// A file of `page/open/`, which holds nothing private.
async fn serve_open_file(AxumPath(file): AxumPath<String>, asked: HeaderMap) -> Response {
    page_file(&format!("open/{file}"), &asked)
}

/// A file of the page, which a browser may keep but asks about before each use, and which nothing
/// on the way keeps. `asked` are the request's headers: a file the browser already has is not sent.
fn page_file(name: &str, asked: &HeaderMap) -> Response {
    let Some((_, text)) = FILES.iter().find(|(file, _)| *file == name) else {
        return (StatusCode::NOT_FOUND, "no such file").into_response();
    };
    let hash = Sha256::digest(text.as_bytes());
    let hex: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    let tag = format!("\"{hex}\"");
    let kept = [
        (header::CACHE_CONTROL, "private, no-cache".to_string()),
        (header::ETAG, tag.clone()),
    ];
    // Something on the way may have marked the tag weak (`W/`), which still names this text.
    let mut held = asked.get_all(header::IF_NONE_MATCH).iter();
    let held = held.any(|value| {
        value.to_str().is_ok_and(|value| {
            let mut tags = value.split(',').map(str::trim);
            tags.any(|held| held.strip_prefix("W/").unwrap_or(held) == tag)
        })
    });
    if held {
        return (StatusCode::NOT_MODIFIED, kept).into_response();
    }
    let kind = match name.rsplit_once('.') {
        Some((_, "js")) => "text/javascript",
        Some((_, "css")) => "text/css",
        _ => "text/html",
    };
    let kind = format!("{kind}; charset=utf-8");
    (kept, [(header::CONTENT_TYPE, kind)], *text).into_response()
}

async fn create_table(
    AxumState(server): AxumState<Server>,
    person: Person,
    Json(req): Json<CreateTableReq>,
) -> Response {
    let name = match seat_name(req.name, person.name.clone()) {
        Ok(name) => name.unwrap_or_else(|| place_name(0)),
        Err(said) => return (StatusCode::BAD_REQUEST, said).into_response(),
    };
    let id = server.inner.next_game_id.fetch_add(1, Ordering::SeqCst);
    let join_id = server.next_token(16);
    let seat_rec = SeatRecord {
        seat: 0,
        name,
        person: person.key,
        browsers: person.browser.into_iter().collect(),
        chosen_name: false,
        joined: server.next_join(),
        starter: true,
        seated: 1,
        deck: None,
    };
    let sf = SeatsFile {
        id,
        join_id: join_id.clone(),
        life: opening::NO_DECK_LIFE,
        seats: vec![seat_rec],
        open_at: Some(server.inner.clock.now().as_secs()),
        removed: Vec::new(),
        draft: None,
    };
    if write_seats(&server.inner.dir, &sf).is_err() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not save the table",
        )
            .into_response();
    }
    let room = Room::new_lobby(server.inner.dir.clone(), sf, server.inner.hooks.clone());
    let seats = room.public_seats();
    server.keep(room);

    let resp = CreateTableResp {
        join_link: format!("/table/{join_id}"),
        table: join_id,
        seat: 0,
        seats,
        started: false,
    };
    (StatusCode::CREATED, Json(resp)).into_response()
}

async fn get_table(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
) -> Response {
    let Some(room) = server.lock_room(&join_id).await else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    if let Some(by) = room.ended_by() {
        // Told apart from a table that is only missing, so that a page may say it has ended, and
        // who ended it.
        return (StatusCode::GONE, Json(by)).into_response();
    }
    let you = room.seat_of(&person);
    let removed = you.is_none() && room.was_removed(&person);
    Json(TableInfoResp {
        table: room.join_id.clone(),
        life: room.life,
        seats: room.public_seats(),
        started: room.is_started(),
        you,
        held: match you {
            Some(_) => Vec::new(),
            None => room.seats_held(&person.key),
        },
        removed,
    })
    .into_response()
}

async fn join_table(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
    Json(req): Json<JoinTableReq>,
) -> Response {
    let name = match seat_name(req.name, person.name.clone()) {
        Ok(name) => name,
        Err(said) => return (StatusCode::BAD_REQUEST, said).into_response(),
    };
    let Some(mut room) = server.lock_room(&join_id).await else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    if room.is_ended() {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    }
    let now = server.inner.clock.now();
    match room.join(name, req.seat, &person, server.next_join(), now) {
        Ok(seat) => {
            let resp = JoinTableResp {
                join_link: format!("/table/{}", room.join_id),
                table: room.join_id.clone(),
                seat,
                seats: room.public_seats(),
                started: room.is_started(),
            };
            (StatusCode::OK, Json(resp)).into_response()
        }
        Err(refused) => refusal(refused),
    }
}

/// Frees the caller's seat at a waiting table.
async fn leave_table(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
) -> Response {
    let Some(mut room) = server.lock_room(&join_id).await else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    let Some(seat) = room.seat_of(&person) else {
        return no_seat();
    };
    if let Err(refused) = room.leave(seat) {
        return refusal(refused);
    }
    if room.is_gone() {
        server.forget(&room.join_id);
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Removes another player's seat from a waiting table, on the starter's word.
async fn remove_seat(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
    Json(req): Json<RemoveSeatReq>,
) -> Response {
    let Some(mut room) = server.lock_room(&join_id).await else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    let Some(seat) = room.seat_of(&person) else {
        return no_seat();
    };
    match room.remove_seat(seat, req.seat) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

async fn offer_name(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
    Json(req): Json<NameReq>,
) -> Response {
    let name = req.name.trim();
    if name.is_empty() {
        return (StatusCode::BAD_REQUEST, "name must not be empty").into_response();
    }
    let Some(mut room) = server.lock_room(&join_id).await else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    let Some(seat) = room.seat_of(&person) else {
        return no_seat();
    };
    match room.offer_name(seat, name) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

/// Looks up a seated player's lists and, if every line of them is read, makes them that player's
/// deck. Until then the player has none.
async fn set_deck(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
    Json(req): Json<DeckReq>,
) -> Response {
    let Some(room) = server.get_room(&join_id) else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    if !(1..=2).contains(&req.lists.len()) {
        return (StatusCode::BAD_REQUEST, "paste one or two decks").into_response();
    }
    let (seat, number) = {
        let mut room = room.lock().await;
        if room.is_gone() {
            return (StatusCode::NOT_FOUND, "no such table").into_response();
        }
        let Some(seat) = room.seat_of(&person) else {
            return no_seat();
        };
        match room.new_list(seat) {
            Ok(number) => (seat, number),
            Err(refused) => return refusal(refused),
        }
    };
    // An empty second box is no second list.
    let lists = req.lists.iter().filter(|l| !l.trim().is_empty()).count();
    let scryfall = server.inner.scryfall.clone();
    let read = tokio::task::spawn_blocking(move || read_lists(&scryfall, &req.lists)).await;
    let deck = match read {
        Ok(Ok(deck)) => deck,
        Ok(Err(response)) => return *response,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let summary = opening::summary(&deck);
    let mut room = room.lock().await;
    if !room.is_latest_list(seat, number) {
        return (StatusCode::CONFLICT, "a newer list was sent").into_response();
    }
    let life = opening::life(&deck, lists, req.format.as_deref());
    match room.set_deck(seat, Some(deck), life) {
        Ok(()) => Json(summary).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// Takes the caller's deck back from their seat, along with any list still being looked up.
async fn drop_deck(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
) -> Response {
    let Some(mut room) = server.lock_room(&join_id).await else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    let Some(seat) = room.seat_of(&person) else {
        return no_seat();
    };
    match room.new_list(seat) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

/// The lists as one deck, or the answer that says what is wrong with any of them.
fn read_lists(scryfall: &Scryfall, lists: &[String]) -> Result<Deck, Box<Response>> {
    let mut deck = Deck::default();
    let mut wrong = Vec::new();
    for (list, text) in lists.iter().enumerate() {
        match scryfall.deck(text) {
            Ok(read) => deck = deck.join(read),
            Err(deck::Error::List(lines)) => {
                wrong.extend(lines.into_iter().map(|l| WrongLine {
                    list,
                    line: l.line,
                    text: l.text,
                    reason: l.reason,
                }));
            }
            Err(error) => return Err(Box::new(no_lookup(&error))),
        }
    }
    if wrong.is_empty() {
        return Ok(deck);
    }
    let body = Json(WrongLines { wrong });
    Err(Box::new(
        (StatusCode::UNPROCESSABLE_ENTITY, body).into_response(),
    ))
}

/// The answer where the cards could not be looked up or kept.
fn no_lookup(error: &deck::Error) -> Response {
    eprintln!("play: reading a deck: {error}");
    match error {
        deck::Error::Scryfall(_) => (
            StatusCode::BAD_GATEWAY,
            "Scryfall can't be reached. Try again.",
        ),
        _ => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not keep the cards",
        ),
    }
    .into_response()
}

/// The draft `draft` as `person` may take it to a table.
fn finished(server: &Server, draft: &str, person: &Person) -> Result<Finished, Box<Response>> {
    let Some(drafts) = &server.inner.drafts else {
        return Err(Box::new(StatusCode::NOT_FOUND.into_response()));
    };
    let caller = caller(person.clone());
    drafts.finished(draft, &caller).map_err(|(code, said)| {
        let status = StatusCode::from_u16(code).unwrap_or(StatusCode::CONFLICT);
        Box::new((status, said).into_response())
    })
}

async fn draft_table_open(
    AxumState(server): AxumState<Server>,
    AxumPath(draft): AxumPath<String>,
    person: Person,
) -> Response {
    if let Err(refused) = finished(&server, &draft, &person) {
        return *refused;
    }
    let open = server.draft_table(&draft).await.is_some();
    Json(DraftTableOpen { open }).into_response()
}

/// Seats the caller, with the deck they drafted, at the draft's table, which is opened if none
/// waits for its game.
async fn take_to_table(
    AxumState(server): AxumState<Server>,
    AxumPath(draft): AxumPath<String>,
    person: Person,
    Json(req): Json<DraftTableReq>,
) -> Response {
    let finished = match finished(&server, &draft, &person) {
        Ok(finished) => finished,
        Err(refused) => return *refused,
    };
    // Only opening a table needs the lock, and looks again once it has it, so that two asking at
    // once get one.
    let mut waiting = server.draft_table(&draft).await;
    let _opening = match waiting {
        Some(_) => None,
        None => {
            let lock = server.inner.opening.lock().await;
            waiting = server.draft_table(&draft).await;
            Some(lock)
        }
    };
    let now = server.inner.clock.now();
    let joined = server.next_join();
    let join_id = match waiting {
        Some(mut room) => {
            if let Err(refused) = room.take_drafted(finished.you, &person, joined, now) {
                return refusal(refused);
            }
            room.join_id.clone()
        }
        None => {
            // A life counts only here, where it opens a table.
            let life = req.life.unwrap_or(opening::NO_DECK_LIFE);
            if !(1..=999).contains(&life) {
                return (StatusCode::BAD_REQUEST, "choose a life from 1 to 999").into_response();
            }
            let mut room = match open_draft_table(&server, &draft, &finished, life).await {
                Ok(room) => room,
                Err(refused) => return *refused,
            };
            // Kept only once its first seat is saved, so that a failure leaves no table behind.
            if let Err(refused) = room.take_drafted(finished.you, &person, joined, now) {
                return refusal(refused);
            }
            let join_id = room.join_id.clone();
            server.keep(room);
            join_id
        }
    };
    let join_link = format!("/table/{join_id}");
    Json(DraftTableResp { join_link }).into_response()
}

/// A new table for the draft's players, with every deck looked up and no seat taken yet.
async fn open_draft_table(
    server: &Server,
    draft: &str,
    finished: &Finished,
    life: i32,
) -> Result<Room, Box<Response>> {
    let scryfall = server.inner.scryfall.clone();
    let players = finished.players.clone();
    let read = tokio::task::spawn_blocking(move || {
        let kept = players.into_iter().map(|p| {
            let deck = scryfall.deck(&p.list)?;
            Ok(Kept {
                seat: p.seat,
                name: p.name,
                person: p.person,
                deck,
            })
        });
        kept.collect::<Result<Vec<_>, deck::Error>>()
    });
    let players = match read.await {
        Ok(Ok(players)) => players,
        Ok(Err(deck::Error::List(lines))) => {
            let lines: Vec<_> = lines.into_iter().map(|l| l.text).collect();
            let said = format!("These cards can't be looked up: {}", lines.join(", "));
            return Err(Box::new((StatusCode::BAD_GATEWAY, said).into_response()));
        }
        Ok(Err(error)) => return Err(Box::new(no_lookup(&error))),
        Err(_) => return Err(Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response())),
    };
    let sf = SeatsFile {
        id: server.inner.next_game_id.fetch_add(1, Ordering::SeqCst),
        join_id: server.next_token(16),
        life,
        seats: Vec::new(),
        open_at: Some(server.inner.clock.now().as_secs()),
        removed: Vec::new(),
        draft: Some(FromDraft {
            id: draft.to_string(),
            players,
        }),
    };
    let hooks = server.inner.hooks.clone();
    Ok(Room::new_lobby(server.inner.dir.clone(), sf, hooks))
}

fn no_seat() -> Response {
    (StatusCode::FORBIDDEN, "you have no seat at this table").into_response()
}

fn refusal((code, message): (u16, &'static str)) -> Response {
    let status = StatusCode::from_u16(code).unwrap_or(StatusCode::CONFLICT);
    (status, message).into_response()
}

async fn begin_table(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
) -> Response {
    let seed = server.next_seed();
    let Some(mut room) = server.lock_room(&join_id).await else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    if room.is_ended() {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    }
    if room.seat_of(&person).is_none() {
        return no_seat();
    }
    match room.begin(seed) {
        Ok(_) => (StatusCode::OK, Json(BeginTableResp { started: true })).into_response(),
        Err(("save_failed", msg)) => (StatusCode::INTERNAL_SERVER_ERROR, msg).into_response(),
        Err((_, msg)) => (StatusCode::CONFLICT, msg).into_response(),
    }
}

async fn ws_table(
    AxumState(server): AxumState<Server>,
    AxumPath(join_id): AxumPath<String>,
    person: Person,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Some(room) = server.get_room(&join_id) else {
        return (StatusCode::NOT_FOUND, "no such table").into_response();
    };
    let seat = {
        let room = room.lock().await;
        if room.is_ended() || room.is_gone() {
            return (StatusCode::NOT_FOUND, "no such table").into_response();
        }
        room.seat_of(&person)
    };
    if seat.is_none() {
        return no_seat();
    }
    // Judged last, so that a plain GET still gets the 404 or 403 above.
    match ws {
        Ok(ws) => ws.on_upgrade(move |socket| run_socket(server, room, person, socket)),
        Err(rejection) => rejection.into_response(),
    }
}

async fn run_socket(
    server: Server,
    room: Arc<AsyncMutex<Room>>,
    person: Person,
    socket: WebSocket,
) {
    let connected = {
        let mut guard = room.lock().await;
        guard.connect(&person, server.inner.clock.now(), server.next_join())
    };
    // The seat may have been left since the handshake.
    let Some(Connected {
        id: client_id,
        messages: mut rx,
        mut dropped,
    }) = connected
    else {
        return;
    };

    let (mut ws_tx, mut ws_rx) = socket.split();
    let writer = tokio::spawn(async move {
        while let Some(text) = rx.recv().await {
            if ws_tx.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
        let _ = ws_tx.close().await;
    });

    let mut let_go = false;
    loop {
        // A silent connection may never end by itself, so the room's word ends it.
        let frame = tokio::select! {
            frame = ws_rx.next() => frame,
            _ = &mut dropped => {
                let_go = true;
                None
            }
        };
        let Some(frame) = frame else { break };
        if frame.is_ok() {
            let now = server.inner.clock.now();
            room.lock().await.heard(client_id, now);
        }
        match frame {
            Ok(Message::Text(text)) => {
                handle_text_frame(&server, &room, client_id, text.as_str()).await;
            }
            Ok(Message::Binary(_)) => {
                let mut guard = room.lock().await;
                if let Some(seat) = guard.seat_of_client(client_id) {
                    guard.handle_bad_message(client_id, seat, None);
                }
            }
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            Ok(Message::Close(_)) | Err(_) => break,
        }
    }

    {
        let mut guard = room.lock().await;
        guard.disconnect(client_id, server.inner.clock.now());
    }
    if let_go {
        let abort = writer.abort_handle();
        if tokio::time::timeout(Duration::from_secs(1), writer)
            .await
            .is_err()
        {
            abort.abort();
        }
    } else {
        writer.abort();
    }
}

async fn handle_text_frame(
    server: &Server,
    room: &Arc<AsyncMutex<Room>>,
    client_id: u64,
    text: &str,
) {
    let parsed: Result<ClientMsg, _> = serde_json::from_str(text);
    let mut guard = room.lock().await;
    // The seat as the room now numbers it; a connection it has let go is not listened to.
    let Some(seat) = guard.seat_of_client(client_id) else {
        return;
    };
    match parsed {
        Ok(ClientMsg::Begin { id }) => {
            guard.handle_begin(client_id, seat, id, server.next_seed());
        }
        Ok(ClientMsg::Act {
            id,
            last_seq,
            action,
        }) => guard.handle_act(client_id, seat, id, last_seq, action),
        Ok(ClientMsg::UndoInfo { id, card }) => {
            guard.handle_undo_info(client_id, seat, id, card);
        }
        Ok(ClientMsg::End { id, how }) => guard.handle_end(client_id, seat, id, how),
        // Hearing it was the point.
        Ok(ClientMsg::Pong) => {}
        Err(_) => {
            // If it was valid JSON with a numeric `id`, preserve `id` in the refusal.
            let id = serde_json::from_str::<serde_json::Value>(text)
                .ok()
                .and_then(|v| v.get("id")?.as_u64());
            guard.handle_bad_message(client_id, seat, id);
        }
    }
}
