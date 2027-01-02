//! The table page in a real browser. The browser tests are ignored by a plain `cargo test`;
//! `gate.sh` runs them with `PLAY_CHROMIUM` naming its pinned Chrome.

mod deckdumpster;
mod draft_page;
mod games;
mod scryfall;
mod support;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::emulation::{
    MediaFeature, SetDeviceMetricsOverrideParams, SetEmulatedMediaParams,
    SetTouchEmulationEnabledParams,
};
use chromiumoxide::cdp::browser_protocol::fetch::{
    EnableParams as FetchEnableParams, EventRequestPaused, FailRequestParams, FulfillRequestParams,
    HeaderEntry, RequestPattern,
};
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchKeyEventParams, DispatchKeyEventType, DispatchMouseEventParams, DispatchMouseEventType,
    DispatchTouchEventParams, DispatchTouchEventType, MouseButton, TouchPoint,
};
use chromiumoxide::cdp::browser_protocol::network::{
    ErrorReason, EventRequestWillBeSent, SetCookieParams,
};
use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotFormat;
use chromiumoxide::layout::Point;
use chromiumoxide::types::{Command as CdpCommand, Method, MethodId};
use chromiumoxide::{Browser, BrowserConfig, Page};
use dumpster_kit_oidc::testing::{FakeProvider, TokenSpec};
use futures_util::StreamExt;
use play::{BROWSER_COOKIE, Config, Server, SignIn, StartedTable, parse_listen_addr};
use record::ZoneKind::{Battlefield, Command, Exile, Graveyard, Hand, Library};
use record::{Fact, Known, Link, ObjectId, Seat, State, Target};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use support::{add, attach, dealt, fact, players};
use table::player::COMMANDER_TAX;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tungstenite::client::IntoClientRequest;

struct Live {
    addr: SocketAddr,
    server: Server,
    dir: TempDir,
}

async fn serve() -> Live {
    serve_with(None).await
}

/// Serves with decks read from the deckdumpster at `deckdumpster`.
async fn serve_with(deckdumpster: Option<String>) -> Live {
    let dir = TempDir::new().unwrap();
    let (server, _) = Server::open(Config {
        dir: dir.path().join("games"),
        seed: Some(1),
        scryfall: scryfall::saved(&dir.path().join("cards")),
        deckdumpster,
        ..Config::default()
    })
    .unwrap();
    let listener = server
        .bind(parse_listen_addr("127.0.0.1", 0).unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server.clone().serve(listener));
    Live { addr, server, dir }
}

impl Live {
    fn table(&self, state: State) -> StartedTable {
        self.server.create_started(state).unwrap()
    }

    /// The table's address, and the cookie that holds `seat` there.
    fn url(&self, table: &StartedTable, seat: Seat) -> Address {
        Address {
            url: format!("http://{}{}", self.addr, table.join_link),
            cookie: Some(table.seats[seat as usize].1.clone()),
        }
    }

    async fn browser(&self) -> Browser {
        self.browser_keeping("chrome").await
    }

    /// A browser with a folder of its own, so it remembers nothing of another's.
    async fn browser_keeping(&self, folder: &str) -> Browser {
        browser_in(self.dir.path().join(folder)).await
    }
}

/// A browser that keeps what it remembers in `folder`.
async fn browser_in(folder: PathBuf) -> Browser {
    let chromium = std::env::var("PLAY_CHROMIUM")
        .expect("PLAY_CHROMIUM must name a Chrome binary; gate.sh fetches one");
    let config = BrowserConfig::builder()
        .chrome_executable(chromium)
        .no_sandbox()
        // Every test starts its own at once, which takes longer than the usual wait.
        .launch_timeout(Duration::from_secs(120))
        .user_data_dir(folder)
        .args([
            "--disable-gpu",
            "--disable-dev-shm-usage",
            "--hide-scrollbars",
            // Card symbols are fetched from Scryfall, and tests never use the network.
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
        ])
        .build()
        .unwrap();
    let (browser, mut handler) = Browser::launch(config).await.unwrap();
    tokio::spawn(async move { while handler.next().await.is_some() {} });
    browser
}

/// Where a page goes, and as whom.
struct Address {
    url: String,
    /// The seat's cookie to put in the browser first; `None` keeps what the browser has.
    cookie: Option<String>,
}

impl From<&str> for Address {
    fn from(url: &str) -> Self {
        Self {
            url: url.to_string(),
            cookie: None,
        }
    }
}

impl From<&String> for Address {
    fn from(url: &String) -> Self {
        url.as_str().into()
    }
}

/// Loads `to`. A browser holds one seat of a table at a time, as it has one cookie: a page already
/// open keeps the seat its socket was opened for.
async fn visit(page: &Page, to: impl Into<Address>) {
    let Address { url, cookie } = to.into();
    if let Some(token) = cookie {
        let mut seat = SetCookieParams::new(BROWSER_COOKIE, token);
        seat.url = Some(url.clone());
        page.execute(seat).await.unwrap();
    }
    page.goto(url).await.unwrap();
}

async fn open(browser: &Browser, url: impl Into<Address>, [width, height]: [u32; 2]) -> Page {
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(width, height, 1.0, false);
    page.execute(screen).await.unwrap();
    visit(&page, url).await;
    page
}

async fn eval(page: &Page, js: &str) -> Value {
    let result = page.evaluate(js).await.unwrap();
    result.value().cloned().unwrap_or_default()
}

/// Waits until `js` is true, also while the page is on its way to another.
async fn until(page: &Page, js: &str) {
    let wait = async {
        let truth = async || page.evaluate(js).await.ok()?.value().cloned();
        while truth().await != Some(json!(true)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    if tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .is_err()
    {
        let body = eval(page, "document.body.innerHTML").await;
        panic!("never: {js}\n{body}");
    }
}

/// Nothing is flying, and no menu is still growing into its place.
const STILL: &str =
    "document.getAnimations().every((a) => !a.id.startsWith('fly') && a.animationName !== 'in')";

/// The middle of the first element `css` finds, once it has landed.
async fn centre(page: &Page, css: &str) -> Point {
    until(page, STILL).await;
    let js = format!(
        r#"(() => {{ const r = document.querySelector(`{css}`).getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()"#
    );
    let [x, y]: [f64; 2] = serde_json::from_value(eval(page, &js).await).unwrap();
    Point { x, y }
}

/// A point of `css` with nothing on it.
async fn bare(page: &Page, css: &str) -> Point {
    until(page, STILL).await;
    let js = format!(
        r#"(() => {{
          const e = document.querySelector(`{css}`), r = e.getBoundingClientRect();
          for (let y = r.y + 5; y < r.bottom; y += 10)
            for (let x = r.x + 5; x < r.right; x += 10) if (document.elementFromPoint(x, y) === e) return [x, y];
        }})()"#
    );
    let [x, y]: [f64; 2] = serde_json::from_value(eval(page, &js).await).unwrap();
    Point { x, y }
}

async fn point(page: &Page, css: &str) {
    let at = centre(page, css).await;
    page.move_mouse(at).await.unwrap();
}

async fn click(page: &Page, at: Point, times: i64) {
    for n in 1..=times {
        nth_click(page, at, n).await;
    }
}

/// One click, the `n`th of those that make up a double click and the like.
async fn nth_click(page: &Page, at: Point, n: i64) {
    for kind in [
        DispatchMouseEventType::MousePressed,
        DispatchMouseEventType::MouseReleased,
    ] {
        let mouse = DispatchMouseEventParams::builder()
            .r#type(kind)
            .x(at.x)
            .y(at.y)
            .button(MouseButton::Left)
            .click_count(n);
        page.execute(mouse.build().unwrap()).await.unwrap();
    }
}

async fn press(page: &Page, key: &str) {
    for kind in [DispatchKeyEventType::KeyDown, DispatchKeyEventType::KeyUp] {
        let event = DispatchKeyEventParams::builder().r#type(kind).key(key);
        page.execute(event.build().unwrap()).await.unwrap();
    }
}

/// The text of what `css` finds, or nothing while it is hidden.
fn shown(css: &str) -> String {
    format!(
        "(document.querySelector(`{css}`)?.closest('[hidden]') ? '' : document.querySelector(`{css}`)?.innerText ?? '')"
    )
}

/// Points at `css` and reads the close-up that opens.
async fn close_up(page: &Page, css: &str, holding: &str) -> String {
    point(page, css).await;
    let words = shown("#peek");
    until(page, &format!("{words}.includes(`{holding}`)")).await;
    let text = eval(page, &words).await.as_str().unwrap().to_string();
    // Away again, so the next one is not mistaken for this.
    page.move_mouse(Point { x: 2.0, y: 2.0 }).await.unwrap();
    until(page, &format!("{words} === ''")).await;
    text
}

/// Points at `css` and reads the tooltip.
async fn meaning(page: &Page, css: &str) -> String {
    point(page, css).await;
    eval(page, &shown("#tip2"))
        .await
        .as_str()
        .unwrap()
        .to_string()
}

/// Opens the Settings menu.
async fn settings(page: &Page) {
    tap_on(page, "[data-settings]").await;
    until(page, &there("#pop #sound")).await;
}

/// What the menu's sound switch says of itself.
async fn sound(page: &Page) -> Value {
    eval(page, "document.querySelector('#sound').ariaLabel").await
}

const DRAWN: &str = "!!document.querySelector('#me .tile')";

/// What is wrong with how the cards lie: pairs that overlap, names and numbers that are covered or
/// off the board, and cards not drawn at all.
const FAULTS: &str = r#"(() => {
  const tiles = [...document.querySelectorAll('.tile:not(.worn)')], faults = [];
  const name = (t) => `${t.closest('.seat').dataset.seat}:${t.getAttribute('aria-label')}`;
  tiles.forEach((a, i) => tiles.slice(i + 1).forEach((b) => {
    const r = a.getBoundingClientRect(), s = b.getBoundingClientRect();
    if (r.left < s.right - 1 && s.left < r.right - 1 && r.top < s.bottom - 1 && s.top < r.bottom - 1) faults.push(`${name(a)} overlaps ${name(b)}`);
  }));
  for (const tile of tiles) {
    const turn = tile.matches('.tapped') ? 9 * Math.PI / 180 : 0;
    for (const e of tile.querySelectorAll('h6, .pt')) {
      const r = e.getBoundingClientRect(), half = e.offsetWidth / 2 - 5;
      for (const dx of [-half, 0, half]) {
        const hit = document.elementFromPoint(r.x + r.width / 2 + dx * Math.cos(turn), r.y + r.height / 2 + dx * Math.sin(turn));
        if (!hit || !e.contains(hit)) { faults.push(`${name(tile)}: ${e.tagName} ${e.textContent} is hidden by ${hit?.className ?? 'the edge'}`); break; }
      }
    }
  }
  return faults;
})()"#;

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn no_cards_overlap_and_every_name_and_number_shows() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut wrong = Vec::new();
    for seats in 2..=4 {
        for crowded in [false, true] {
            let state = dealt(seats, crowded);
            let cards = state.objects.values();
            let cards = cards.filter(|o| o.zone == Battlefield).count();
            let table = live.table(state);
            for size in [[1166, 784], [1440, 800], [1920, 1000]] {
                let what = format!("{seats} seats, crowded {crowded}, {size:?}");
                let page = open(&browser, live.url(&table, 0), size).await;
                until(&page, DRAWN).await;
                let drawn = "[...document.querySelectorAll('.tile')].flatMap((t) => t.dataset.ids.split(',')).length";
                assert_eq!(eval(&page, drawn).await, json!(cards), "{what}");
                for fault in eval(&page, FAULTS).await.as_array().unwrap() {
                    wrong.push(format!("{what}: {fault}"));
                }
                if seats == 4 && crowded && size == [1166, 784] {
                    let narrowest = "Math.min(...[...document.querySelectorAll('#opps .tile.big:not(.worn)')].map((t) => t.offsetWidth))";
                    let narrowest = eval(&page, narrowest).await.as_f64().unwrap();
                    assert!(narrowest >= 62.0, "{what}: a creature {narrowest} px wide");
                }
                page.close().await.unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Where the middle of a card is, as fractions of its board.
async fn middle(page: &Page, seat: Seat, name: &str) -> [f64; 2] {
    let js = format!(
        r#"(() => {{
          const t = document.querySelector('.seat[data-seat="{seat}"] .tile[aria-label="{name}"]'), f = t.parentElement;
          return [(t.offsetLeft + t.offsetWidth / 2) / f.clientWidth, (t.offsetTop + t.offsetHeight / 2) / f.clientHeight];
        }})()"#
    );
    serde_json::from_value(eval(page, &js).await).unwrap()
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn an_opponents_board_is_turned_to_face_you() {
    let live = serve().await;
    let browser = live.browser().await;
    // As its own player sees it: a creature at the front left, a land at the back right.
    let mut state = players(2);
    for seat in 0..2 {
        for name in ["Sol Ring", "Swamp", "Mirror Entity"] {
            add(&mut state, seat, Battlefield, name);
        }
    }
    let loose = live.table(state.clone());
    let spots = [("Mirror Entity", [0.2, 0.25]), ("Swamp", [0.7, 0.8])];
    for o in state.objects.values_mut() {
        let spot = spots.iter().find(|(name, _)| o.looks.name == *name);
        let at = spot.map_or([0.45, 0.8], |(_, at)| *at);
        o.facts.insert("position".into(), fact(json!(at)));
    }
    // A card attached to a player has no position, and finds a free place.
    let curse = add(&mut state, 1, Battlefield, "Arcane Signet");
    let link = Link {
        name: "attached_to".into(),
        to: Target::Player(0),
    };
    state.objects.get_mut(&curse).unwrap().links.push(link);
    let arranged = live.table(state);

    for table in [&loose, &arranged] {
        let page = open(&browser, live.url(table, 0), [1440, 800]).await;
        until(&page, DRAWN).await;
        let (theirs, land) = (
            middle(&page, 1, "Mirror Entity").await,
            middle(&page, 1, "Swamp").await,
        );
        assert!(theirs[1] > land[1], "their front row is nearest the middle");
        let (mine, land) = (
            middle(&page, 0, "Mirror Entity").await,
            middle(&page, 0, "Swamp").await,
        );
        assert!(mine[1] < land[1], "my front row is nearest the middle");
    }

    let page = open(&browser, live.url(&arranged, 0), [1440, 800]).await;
    until(&page, DRAWN).await;
    for (name, [x, y]) in spots {
        let [mine, theirs] = [middle(&page, 0, name).await, middle(&page, 1, name).await];
        assert!((mine[0] - x).abs() < 0.02, "{name} is at {mine:?}");
        assert!(
            (theirs[0] - (1.0 - x)).abs() < 0.02,
            "{name} is at {theirs:?}"
        );
        assert_eq!(mine[1] < 0.5, y < 0.5, "{name} is at {mine:?}");
        assert_eq!(theirs[1] > 0.5, y < 0.5, "{name} is at {theirs:?}");
    }
    assert_eq!(eval(&page, FAULTS).await, json!([]));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_tap_shows_in_the_other_browser_and_nothing_else_is_redrawn() {
    let live = serve().await;
    let browser = live.browser().await;
    let state = dealt(2, false);
    let mut cards = state.objects.iter();
    let (&lotho, _) = cards
        .find(|(_, o)| o.looks.name == "Lotho, Corrupt Shirriff")
        .unwrap();
    let table = live.table(state);
    let size = [1440, 800];
    let mine = open(&browser, live.url(&table, 0), size).await;
    until(&mine, DRAWN).await;
    // A browser of its own, as the other player has.
    let other = serve().await;
    let other = other.browser().await;
    let theirs = open(&other, live.url(&table, 1), size).await;
    until(&theirs, DRAWN).await;
    let mark = "document.querySelectorAll('.tile').forEach((t) => (t.marked = true))";
    eval(&theirs, mark).await;

    let tap = format!(
        r#"(() => {{
          const s = new WebSocket(`ws://${{location.host}}/api/tables/{join}/ws`);
          s.onmessage = ({{ data }}) => {{
            const m = JSON.parse(data);
            if (m.type === 'snapshot') s.send(JSON.stringify({{ type: 'act', id: 1, last_seq: m.seq, action: {{ card: {{ cards: [{lotho}], change: {{ tap: true }} }} }} }}));
          }};
        }})()"#,
        join = table.join_id
    );
    eval(&mine, &tap).await;

    let tapped = format!("!!document.querySelector('.tile.tapped[data-ids=\"{lotho}\"]')");
    until(&theirs, &tapped).await;
    until(&mine, &tapped).await;
    let redrawn = "[...document.querySelectorAll('.tile')].filter((t) => !t.marked).map((t) => t.dataset.ids)";
    assert_eq!(eval(&theirs, redrawn).await, json!([lotho.to_string()]));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_card_shows_all_that_is_going_on_with_it() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    let creature = add(&mut state, 0, Battlefield, "Mirror Entity");
    let sword = add(&mut state, 1, Battlefield, "Buster Sword");
    attach(&mut state, sword, creature);
    let o = state.objects.get_mut(&creature).unwrap();
    o.tapped = true;
    o.damage = 1;
    o.counters.insert("charge".into(), 3);
    o.facts
        .insert("markers".into(), fact(json!({ "Flying": "turn" })));
    o.facts.insert("note".into(), fact("remember"));
    let hidden = add(&mut state, 0, Battlefield, "Sol Ring");
    let o = state.objects.get_mut(&hidden).unwrap();
    o.facts.insert("face_down".into(), fact(0));
    o.looks = Default::default();
    // Only who put it down knows which card it is.
    o.card_known = Known::Only([0].into());
    let stolen = add(&mut state, 1, Battlefield, "Danitha Capashen, Paragon");
    state.objects.get_mut(&stolen).unwrap().controller = 0;
    for _ in 0..3 {
        add(&mut state, 0, Battlefield, "Swamp");
    }
    let table = live.table(state);
    let page = open(&browser, live.url(&table, 0), [1440, 800]).await;
    until(&page, DRAWN).await;
    for part in [
        ".tile.tapped .tapmark",
        ".pt s",
        ".coin",
        ".ic.got.turn",
        ".note",
        ".tile.down .art",
        ".tile.worn[aria-label='Buster Sword']",
        ".from",
        ".qty",
        ".mana i",
    ] {
        let found = format!("!!document.querySelector(\"#me {part}\")");
        assert_eq!(eval(&page, &found).await, json!(true), "{part}");
    }
    let down = "document.querySelector('#me .tile.down').innerHTML.includes('/pictures/')";
    assert_eq!(eval(&page, down).await, json!(false));

    for (part, says) in [
        (".tile.tapped .tapmark", "Tapped"),
        (
            ".coin",
            "3 charge counters\nUsed by the card's own abilities",
        ),
        (
            ".ic.got",
            "Flying\nOnly creatures with flying or reach can block it. Until end of turn",
        ),
        (
            ".tile.tapped .pt",
            "1 power, 1 toughness\n1 damage this turn",
        ),
        (
            ".from",
            "Cloud owns this\nIt goes to its owner when it leaves",
        ),
        (
            ".qty",
            "3 together\nClick to spread them out. Shift-click to tap one",
        ),
        (".mana i", "Makes black mana"),
    ] {
        let found = meaning(&page, &format!("#me {part}")).await;
        assert_eq!(found, says, "{part}");
    }
    // The mark's classes do not make it the place of the turn button.
    assert_eq!(count(&page, "#me .ic.got.turn svg").await, 1);
    assert_eq!(count(&page, "#turn").await, 1);
    assert_eq!(count(&page, "#turnplace > #turn").await, 1);
    assert_eq!(count(&page, ".tile button").await, 0);

    // A line for each thing on it, and its name where its full picture can't be had.
    let full = close_up(&page, "#me .tile.tapped h6", "remember").await;
    for line in [
        "Mirror Entity",
        "3 charge counters",
        "1 damage this turn",
        "Flying",
        "Wearing Buster Sword",
        "remember",
    ] {
        assert!(full.contains(line), "no {line} in {full}");
    }
    let down = close_up(&page, "#me .tile.down h6", "Sol Ring").await;
    assert!(!down.contains("Face down"), "{down}");
    let pictured = "document.querySelector('#peek').innerHTML.includes('/pictures/')";
    assert_eq!(eval(&page, pictured).await, json!(false));
    // Its owner's opponent is not told which card it is.
    let theirs = open(&browser, live.url(&table, 1), [1440, 800]).await;
    // Seat 1's own board is empty here.
    until(&theirs, "!!document.querySelector('#opps .tile.down')").await;
    point(&theirs, ".seat[data-seat='0'] .tile.down h6").await;
    until(&theirs, "!document.querySelector('#peek').hidden").await;
    assert_eq!(eval(&theirs, &shown("#peek")).await, json!(""));

    press(&page, "n").await;
    until(&page, &holds("#turnplace > #turn", "Cloud's turnturn 8")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn portraits_and_piles_open_the_close_up() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = dealt(2, false);
    for name in ["Arcane Signet", "Big Score"] {
        add(&mut state, 0, Graveyard, name);
    }
    let hidden = add(&mut state, 1, Exile, "Sol Ring");
    let o = state.objects.get_mut(&hidden).unwrap();
    o.facts.insert("face_down".into(), fact(1));
    o.looks = Default::default();
    let leader = state
        .objects
        .iter()
        .find_map(|(id, o)| (o.owner == 0 && o.zone == Command).then(|| id.to_string()));
    let taxes = json!({ leader.unwrap(): 2 });
    let facts = &mut state.players.get_mut(&0).unwrap().facts;
    facts.insert(COMMANDER_TAX.into(), fact(taxes));
    let table = live.table(state);
    let page = open(&browser, live.url(&table, 0), [1440, 800]).await;
    until(&page, DRAWN).await;

    let me = close_up(&page, "#me .face", "31 life").await;
    for line in ["You: 31 life", "7 of 21 from Cloud", "Commander tax 2"] {
        assert!(me.contains(line), "no {line} in {me}");
    }
    let hit = meaning(&page, "#me .cmdr i").await;
    assert!(
        hit.starts_with("7 of 21 commander damage\nFrom Cloud"),
        "{hit}"
    );
    let grave = close_up(&page, "#me [data-pile='graveyard:0'] .img", "newest first").await;
    let newest = grave.find("Big Score").unwrap();
    assert!(newest < grave.rfind("Arcane Signet").unwrap(), "{grave}");
    let tax = "document.querySelector('#me [data-pile=\"command:0\"] em').textContent";
    assert_eq!(eval(&page, tax).await, json!("tax 2"));
    // A top card this seat may not know is a back.
    let top = "document.querySelector('[data-pile=\"exile:1\"] .img').style.cssText";
    assert_eq!(eval(&page, top).await, json!("background: var(--back);"));
    let back = meaning(&page, ".seat[data-seat='1'] .backs").await;
    assert!(back.ends_with(" in hand"), "{back}");
}

/// How many cards are in hand, and the least any shows above the bottom edge.
const HAND: &str = "(() => { const all = [...document.querySelectorAll('#hand .hc')]; return [all.length, Math.min(...all.map((c) => innerHeight - c.getBoundingClientRect().top))]; })()";
/// Whether the card pointed at is upright, whole on the screen and large enough to read.
const POINTED: &str = "(() => { const c = document.querySelector('#hand .slot:hover .hc'); if (!c) return false; const r = c.getBoundingClientRect(); return getComputedStyle(c).rotate === '0deg' && r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight && r.width > 190; })()";
/// Nothing of the hand is on its way elsewhere.
const HAND_DONE: &str = "document.getAnimations().every((a) => !a.effect.target.closest('#hand'))";
/// Where every card of the hand is drawn and how far it is tilted.
const ARC: &str = "[...document.querySelectorAll('#hand .hc')].map((c) => { const r = c.getBoundingClientRect(); return [r.x, r.y, r.width, r.height, getComputedStyle(c).rotate]; })";
/// Waits until nothing holds the hand up, and it is back at the bottom edge, covering nothing above.
async fn hand_down(page: &Page) {
    let held_up = "document.querySelector('body:not(.dragging) #hand .slot:hover')";
    until(page, &format!("!{held_up} && {HAND_DONE}")).await;
}
/// Which card of the hand is pointed at, and which is under `at`.
fn under(at: Point) -> String {
    format!(
        "(() => {{ const all = [...document.querySelectorAll('#hand .slot')]; return [all.findIndex((s) => s.matches(':hover')), all.indexOf(document.elementFromPoint({}, {})?.closest('.slot'))]; }})()",
        at.x, at.y
    )
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_full_hand_shows_at_rest_and_rises_to_a_card_that_fits_the_screen() {
    let live = serve().await;
    let browser = live.browser().await;
    for (seats, size) in [
        (2, [1440, 800]),
        (4, [1440, 800]),
        (4, [1166, 784]),
        (4, [1920, 1000]),
    ] {
        let what = format!("{seats} seats at {size:?}");
        let table = live.table(dealt(seats, true));
        let page = open(&browser, live.url(&table, 0), size).await;
        until(&page, DRAWN).await;
        let hand: [f64; 2] = serde_json::from_value(eval(&page, HAND).await).unwrap();
        assert!(hand[0] == 15.0 && hand[1] > 30.0, "{what}: {hand:?}");
        let named = "[...document.querySelectorAll('#hand .hc')].every((c) => c.querySelector('b').textContent)";
        assert_eq!(eval(&page, named).await, json!(true), "{what}");

        // Reach for one near the middle of the row.
        let low = Point {
            x: f64::from(size[0]) / 2.0,
            y: f64::from(size[1]) - 20.0,
        };
        page.move_mouse(low).await.unwrap();
        until(&page, POINTED).await;
        let away = Point {
            x: f64::from(size[0]) / 2.0,
            y: f64::from(size[1]) / 2.0,
        };
        page.move_mouse(away).await.unwrap();
        let closed = "document.querySelector('#hand .hc').getBoundingClientRect().width < 160";
        until(&page, closed).await;

        let opponents = "document.querySelectorAll('#opps .pile').length";
        assert_eq!(
            eval(&page, opponents).await,
            json!(4 * (seats - 1)),
            "{what}"
        );
        let swamps = "document.querySelectorAll('#me .tile[aria-label=\"Swamp\"]').length";
        assert_eq!(eval(&page, swamps).await, json!(1), "{what}");
        page.close().await.unwrap();
    }
}

/// Reaching for each card in turn, near either side of what shows of it.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_hand_rises_as_an_arc_around_the_card_reached_for() {
    const SCREEN: [u32; 2] = [1288, 713];
    let live = serve().await;
    let browser = live.browser().await;
    let away = Point { x: 2.0, y: 2.0 };
    for (cards, calm) in [(1, false), (7, false), (12, false), (7, true)] {
        let mut state = players(2);
        add(&mut state, 0, Battlefield, "Swamp");
        for _ in 0..cards {
            add(&mut state, 0, Hand, "Boros Charm");
        }
        let table = live.table(state);
        let page = open(&browser, live.url(&table, 0), SCREEN).await;
        if calm {
            let less = MediaFeature::new("prefers-reduced-motion", "reduce");
            let media = SetEmulatedMediaParams::builder().feature(less).build();
            page.execute(media).await.unwrap();
        }
        until(&page, DRAWN).await;
        let held = format!("document.querySelectorAll('#hand .hc').length === {cards}");
        until(&page, &held).await;
        until(&page, HAND_DONE).await;
        let rest = eval(&page, ARC).await;

        for card in 0..cards {
            for across in [0.05, 0.95] {
                let what = format!("card {card} of {cards} at {across}, calm {calm}");
                let js = format!(
                    "(() => {{ const r = document.querySelectorAll('#hand .slot')[{card}].getBoundingClientRect(); return [r.x + r.width * {across}, innerHeight - 20]; }})()"
                );
                let [x, y]: [f64; 2] = serde_json::from_value(eval(&page, &js).await).unwrap();
                let at = Point { x, y };
                page.move_mouse(at).await.unwrap();
                if calm {
                    assert_eq!(eval(&page, HAND_DONE).await, json!(true), "{what}");
                }
                until(&page, HAND_DONE).await;
                assert_eq!(eval(&page, &under(at)).await, json!([card, card]), "{what}");
                assert_eq!(eval(&page, POINTED).await, json!(true), "{what}");
                let raised = eval(&page, ARC).await;
                for other in (0..cards).filter(|&other| other != card) {
                    assert_eq!(raised[other][4], rest[other][4], "{what}: {other}");
                }

                page.move_mouse(away).await.unwrap();
                until(&page, HAND_DONE).await;
                assert_eq!(eval(&page, ARC).await, rest, "{what}");
            }
        }

        page.close().await.unwrap();
    }
}

/// For each card of the hand: where what shows of it at rest begins, and the middle of the card,
/// which is where that middle stands when it is the one up.
const TUCKED: &str = "(() => { const h = document.querySelector('#hand'), x = h.getBoundingClientRect().x, all = [...h.children], px = (e, n) => parseFloat(e.style.getPropertyValue(n)); return all.map((e) => [x + px(e, '--l0'), x + px(e, '--l0') + px(all.at(-1), '--w0') / 2]); })()";

/// Moves the pointer along the bottom edge, and says which card is then up and how all are drawn.
async fn along(page: &Page, x: f64, height: u32) -> (usize, Value) {
    let at = Point {
        x,
        y: f64::from(height) - 20.0,
    };
    page.move_mouse(at).await.unwrap();
    let up = "[...document.querySelectorAll('#hand .slot')].findIndex((s) => s.matches(':hover'))";
    let settled = format!(
        "{HAND_DONE} && {up} >= 0 && document.querySelector('#hand .slot:hover.over') !== null"
    );
    until(page, &settled).await;
    let [card, under]: [usize; 2] = serde_json::from_value(eval(page, &under(at)).await).unwrap();
    assert_eq!(card, under, "at {x}");
    assert_eq!(eval(page, POINTED).await, json!(true), "card {card} at {x}");
    (card, eval(page, ARC).await)
}

/// Goes on from `x`, a pixel at a time towards `way`, until another card is up: where, and which.
async fn next_up(page: &Page, mut x: f64, way: f64, height: u32) -> (f64, usize) {
    let (first, _) = along(page, x, height).await;
    for _ in 0..300 {
        x += way;
        let (card, _) = along(page, x, height).await;
        if card != first {
            return (x, card);
        }
    }
    panic!("no card after {first}");
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_raised_hand_moves_with_the_pointer_one_card_at_a_time() {
    let live = serve().await;
    let browser = live.browser().await;
    let away = Point { x: 2.0, y: 2.0 };
    for [width, height] in [[1440, 900], [1180, 820]] {
        for cards in [1, 7, 12] {
            let what = format!("{cards} cards at {width} by {height}");
            let mut state = players(2);
            add(&mut state, 0, Battlefield, "Swamp");
            for _ in 0..cards {
                add(&mut state, 0, Hand, "Boros Charm");
            }
            let table = live.table(state);
            let page = open(&browser, live.url(&table, 0), [width, height]).await;
            // The slide is as for rising; without it there is nothing to wait for at each step.
            let less = MediaFeature::new("prefers-reduced-motion", "reduce");
            let media = SetEmulatedMediaParams::builder().feature(less).build();
            page.execute(media).await.unwrap();
            until(&page, DRAWN).await;
            let held = format!("document.querySelectorAll('#hand .hc').length === {cards}");
            until(&page, &held).await;
            until(&page, HAND_DONE).await;
            let tucked: Vec<[f64; 2]> = serde_json::from_value(eval(&page, TUCKED).await).unwrap();
            let [first, last] = [tucked[0], tucked[cards - 1]];

            // In at one end and along to the other, both ways.
            for (from, to, way) in [(first[0] + 10.0, last[1], 1.0), (last[1], first[1], -1.0)] {
                page.move_mouse(away).await.unwrap();
                hand_down(&page).await;
                let mut x: f64 = from;
                let (mut card, mut drawn) = along(&page, x, height).await;
                let mut seen = vec![card];
                while (to - x) * way > 0.0 {
                    x += 2.0 * way;
                    let (now, now_drawn) = along(&page, x, height).await;
                    if now == card {
                        assert_eq!(now_drawn, drawn, "{what}: card {card} at {x}");
                        continue;
                    }
                    (card, drawn) = (now, now_drawn);
                    seen.push(card);
                    for x in [x - 2.0 * way, x, x - 2.0 * way, x] {
                        let shaken = along(&page, x, height).await;
                        assert_eq!(shaken, (card, drawn.clone()), "{what}: shaken at {x}");
                    }
                }
                let mut each: Vec<usize> = (0..cards).collect();
                if way < 0.0 {
                    each.reverse();
                }
                assert_eq!(seen, each, "{what}");
            }

            // From the middle of a card, the next one is as far to the left as to the right.
            let between = tucked.iter().enumerate().take(cards - 1).skip(1);
            for (card, &[begins, middle]) in between {
                page.move_mouse(away).await.unwrap();
                hand_down(&page).await;
                along(&page, begins + 10.0, height).await;
                // Come to it from the card after, as one going along does.
                let (beyond, after) = next_up(&page, middle, 1.0, height).await;
                let (_, back) = next_up(&page, beyond, -1.0, height).await;
                assert_eq!((after, back), (card + 1, card), "{what}");
                let (right, _) = next_up(&page, middle, 1.0, height).await;
                next_up(&page, right, -1.0, height).await;
                let (left, before) = next_up(&page, middle, -1.0, height).await;
                assert_eq!(before, card - 1, "{what}");
                let [right, left] = [right - middle, middle - left];
                assert!(
                    (right - left).abs() <= 4.0,
                    "{what}: card {card} gives way {left} to the left and {right} to the right"
                );
            }

            if cards % 2 == 1 {
                let half = cards / 2;
                page.move_mouse(away).await.unwrap();
                hand_down(&page).await;
                along(&page, tucked[half][0] + 10.0, height).await;
                let (card, _) = along(&page, tucked[half][1], height).await;
                assert_eq!(card, half, "{what}");
                let middle = "(() => { const r = document.querySelector('#hand .slot:hover .hc').getBoundingClientRect(); return r.x + r.width / 2; })()";
                let middle = eval(&page, middle).await.as_f64().unwrap();
                let off = middle - f64::from(width) / 2.0;
                assert!(off.abs() <= 4.0, "{what}: {off} from the middle");
            }
            if cards == 12 {
                // Clicking a raised card does not take its `.over` away and drop it behind its neighbours.
                let [begins, middle] = tucked[2];
                page.move_mouse(away).await.unwrap();
                hand_down(&page).await;
                along(&page, begins + 10.0, height).await;
                let at = Point {
                    x: middle,
                    y: f64::from(height) - 20.0,
                };
                click_with(&page, at, 0).await;
                assert_eq!(eval(&page, &under(at)).await, json!([2, 2]), "{what}");
                let kept = "!!document.querySelector('#hand .slot:nth-child(3).over')";
                assert_eq!(eval(&page, kept).await, json!(true), "{what}");
            }
            page.close().await.unwrap();
        }
    }
}

const WIDTHS: &str = "[...document.querySelectorAll('#opps .seat')].map((s) => s.offsetWidth)";
const STRIPS: &str = "[...document.querySelectorAll('#opps .slim')].map((s) => +s.dataset.seat)";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn zooming_in_on_an_opponent_leaves_the_others_as_strips() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(dealt(4, true));
    // From seat 2 the opponents are 3, 0 and 1, left to right.
    let page = open(&browser, live.url(&table, 2), [1440, 800]).await;
    until(&page, DRAWN).await;
    let strips =
        async |seats: Value| until(&page, &format!("JSON.stringify({STRIPS}) === '{seats}'")).await;
    let wide = async || {
        let widths: Vec<f64> = serde_json::from_value(eval(&page, WIDTHS).await).unwrap();
        widths.into_iter().fold(0.0, f64::max)
    };

    press(&page, "1").await;
    strips(json!([0, 1])).await;
    assert!(wide().await > 1200.0);
    assert_eq!(
        eval(
            &page,
            "document.querySelectorAll('#opps .slim .tile').length"
        )
        .await,
        json!(0)
    );
    press(&page, "1").await;
    strips(json!([])).await;
    press(&page, "2").await;
    strips(json!([3, 1])).await;
    press(&page, "Escape").await;
    strips(json!([])).await;

    // The button by the name says which key does the same.
    let button = ".seat[data-seat='1'] .zoom";
    assert_eq!(meaning(&page, button).await, "Zoom in on Cloud\nKey 3");
    let at = centre(&page, button).await;
    click(&page, at, 1).await;
    strips(json!([3, 0])).await;
    // A click on a strip moves the zoom there.
    let at = centre(&page, ".seat[data-seat='0'] .field").await;
    click(&page, at, 1).await;
    strips(json!([3, 1])).await;
    press(&page, "Escape").await;
    strips(json!([])).await;

    // A double click on an empty part of a board, and again.
    let board = ".seat[data-seat='0'] .field";
    click(&page, bare(&page, board).await, 2).await;
    strips(json!([3, 1])).await;
    click(&page, bare(&page, board).await, 2).await;
    strips(json!([])).await;

    // It ends when that player goes out.
    press(&page, "3").await;
    strips(json!([3, 0])).await;
    send(
        &live,
        &table,
        1,
        json!({ "player": { "out": { "seat": 1 } } }),
    )
    .await;
    strips(json!([])).await;
    press(&page, "3").await;
    assert_eq!(eval(&page, STRIPS).await, json!([]));
}

/// How far each of a side's middles is from its board's: the hand, its count and the one land.
const OFF_MIDDLE: &str = r#"[...document.querySelectorAll('.seat')].flatMap((s) => {
  const board = s.getBoundingClientRect(), mine = !!s.closest('#me');
  const off = (what, all) => {
    const r = [...all].map((e) => e.getBoundingClientRect());
    const at = (Math.min(...r.map((b) => b.left)) + Math.max(...r.map((b) => b.right))) / 2;
    return [`seat ${s.dataset.seat} ${what}`, at - (board.left + board.width / 2)];
  };
  const hand = mine ? [off('hand', document.querySelectorAll('#hand .hc'))] : [off('hand', s.querySelectorAll('.back')), off('count', s.querySelectorAll('.backs b'))];
  return [...hand, off('land', s.querySelectorAll('.tile'))];
})"#;

/// What of a side's hand, portrait, piles, buttons and cards lies on another of them, or off its board.
const CROWDING: &str = r#"[...document.querySelectorAll('.seat')].flatMap((s) => {
  const board = s.getBoundingClientRect(), mine = !!s.closest('#me'), faults = [];
  const boxes = (css, root = s) => [...root.querySelectorAll(css)].map((e) => [e.className || e.tagName, e.getBoundingClientRect()]);
  const parts = {
    hand: mine ? boxes('.hc', document.querySelector('#hand')) : boxes('.back, .backs b'),
    portrait: boxes('.face, .lifeN, .who > span, .who .zoom'),
    piles: boxes('.pile, .pile b'),
    buttons: boxes('#turn, .stand'),
    cards: boxes('.tile'),
  };
  const names = Object.keys(parts);
  names.forEach((one, i) => {
    for (const [what, r] of parts[one]) {
      if (r.left < board.left - 1 || r.right > board.right + 1) faults.push(`seat ${s.dataset.seat}: ${one} ${what} leaves the board`);
      for (const other of names.slice(i + 1))
        for (const [on, b] of parts[other])
          if (r.left < b.right - .5 && b.left < r.right - .5 && r.top < Math.min(b.bottom, innerHeight) - .5 && b.top < Math.min(r.bottom, innerHeight) - .5)
            faults.push(`seat ${s.dataset.seat}: ${one} ${what} on ${other} ${on}`);
    }
  });
  return faults;
})"#;

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn every_side_has_its_hand_and_cards_in_the_middle_and_nothing_crowds() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut wrong = Vec::new();
    for seats in 2..=4 {
        // One land each, and then a row of lands that no two of share a pile.
        for lands in [1, 12] {
            let mut state = players(seats);
            for seat in 0..seats {
                state.players.get_mut(&seat).unwrap().name = "Alexandrina Whitlock".into();
                for n in 0..lands {
                    let land = add(&mut state, seat, Battlefield, "Swamp");
                    let counters = &mut state.objects.get_mut(&land).unwrap().counters;
                    counters.insert("charge".into(), n + 1);
                }
                for _ in 0..9 {
                    add(&mut state, seat, Hand, "Swamp");
                }
            }
            let table = live.table(state);
            for size in [[1280, 720], [1288, 713], [1512, 840]] {
                let what = format!("{seats} seats, {lands} lands, {size:?}");
                let page = open(&browser, live.url(&table, 0), size).await;
                until(&page, DRAWN).await;
                until(&page, STILL).await;
                for fault in eval(&page, CROWDING).await.as_array().unwrap() {
                    wrong.push(format!("{what}: {fault}"));
                }
                if lands == 1 {
                    let off = eval(&page, OFF_MIDDLE).await;
                    let off: Vec<(String, f64)> = serde_json::from_value(off).unwrap();
                    for (part, by) in off {
                        if by.abs() > 2.0 {
                            wrong.push(format!("{what}: {part} is {by} px off the middle"));
                        }
                    }
                }
                // Zoomed in on one opponent, the others are strips.
                if seats > 2 {
                    press(&page, "1").await;
                    until(&page, "!!document.querySelector('#opps .slim .backs')").await;
                    until(&page, STILL).await;
                    for fault in eval(&page, CROWDING).await.as_array().unwrap() {
                        wrong.push(format!("{what}, zoomed: {fault}"));
                    }
                }
                page.close().await.unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn your_seat_is_at_the_bottom_and_without_one_a_line_says_so() {
    let live = serve().await;
    let browser = live.browser().await;
    let size = [1440, 800];
    let table = live.table(dealt(4, false));
    let says = |text: &str| format!("document.querySelector('#line').textContent === '{text}'");

    let nobody = format!("http://{}{}", live.addr, table.join_link);
    let page = open(&browser, &nobody, size).await;
    until(&page, &says("The game has already begun.")).await;

    let page = open(&browser, live.url(&table, 2), size).await;
    until(&page, DRAWN).await;
    let seats = "[...document.querySelectorAll('.seat')].map((s) => +s.dataset.seat)";
    assert_eq!(eval(&page, seats).await, json!([3, 0, 1, 2]));
    // The browser remembers the seat.
    let page = open(&browser, &nobody, size).await;
    until(&page, DRAWN).await;
    assert_eq!(eval(&page, seats).await, json!([3, 0, 1, 2]));
    // The address stays the link that invites.
    assert_eq!(eval(&page, "location.href").await, json!(nobody));
    let gone = format!("http://{}/table/nowhere", live.addr);
    let stranger = live.browser_keeping("other").await;
    let page = open(&stranger, &gone, size).await;
    until(&page, &holds("#lobby", "There is no such table.")).await;
}

/// Delays every message 150 ms, both ways, and holds back what the server says while told to.
/// `__asked` counts the requests not yet answered.
const SLOW: &str = r#"(() => {
  const Real = WebSocket, held = [];
  window.__asked = 0;
  window.__hold = false;
  window.__release = () => { window.__hold = false; held.splice(0).forEach((f) => f()); };
  window.WebSocket = class extends Real {
    send(data) {
      // A pong is not answered, so it is not waited for.
      if (!data.includes('"pong"')) window.__asked++;
      setTimeout(() => super.send(data), 150);
    }
    set onmessage(f) {
      const hear = (e) => {
        f(e);
        if (['reply', 'undo_info'].includes(JSON.parse(e.data).type)) window.__asked--;
      };
      super.onmessage = (e) => setTimeout(() => (window.__hold ? held.push(() => hear(e)) : hear(e)), 150);
    }
  };
})();"#;

const SIZE: [u32; 2] = [1166, 784];
const ALT: i64 = 1;
const META: i64 = 4;
const SHIFT: i64 = 8;

/// A page whose messages are slow.
async fn slow(browser: &Browser, url: impl Into<Address>) -> Page {
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(SIZE[0], SIZE[1], 1.0, false);
    page.execute(screen).await.unwrap();
    page.evaluate_on_new_document(SLOW).await.unwrap();
    visit(&page, url).await;
    until(&page, DRAWN).await;
    page
}

/// Waits until the server has answered all that was asked of it.
async fn settled(page: &Page) {
    until(page, "window.__asked === 0").await;
}

async fn mouse(page: &Page, kind: DispatchMouseEventType, at: Point, held: bool, modifiers: i64) {
    let mut event = DispatchMouseEventParams::builder()
        .r#type(kind.clone())
        .x(at.x)
        .y(at.y)
        .modifiers(modifiers);
    if held || kind != DispatchMouseEventType::MouseMoved {
        event = event.button(MouseButton::Left).buttons(i64::from(held));
        event = event.click_count(1);
    }
    page.execute(event.build().unwrap()).await.unwrap();
}

async fn click_with(page: &Page, at: Point, modifiers: i64) {
    use DispatchMouseEventType::{MouseMoved, MousePressed, MouseReleased};
    mouse(page, MouseMoved, at, false, modifiers).await;
    mouse(page, MousePressed, at, true, modifiers).await;
    mouse(page, MouseReleased, at, false, modifiers).await;
}

async fn tap_on(page: &Page, css: &str) {
    until(page, &format!("!!document.querySelector(`{css}`)")).await;
    click_with(page, centre(page, css).await, 0).await;
}

async fn drag(page: &Page, from: Point, to: Point, modifiers: i64) {
    use DispatchMouseEventType::{MouseMoved, MousePressed, MouseReleased};
    mouse(page, MouseMoved, from, false, modifiers).await;
    mouse(page, MousePressed, from, true, modifiers).await;
    let half = Point {
        x: (from.x + to.x) / 2.0,
        y: (from.y + to.y) / 2.0,
    };
    mouse(page, MouseMoved, half, true, modifiers).await;
    mouse(page, MouseMoved, to, true, modifiers).await;
    mouse(page, MouseReleased, to, false, modifiers).await;
    // Away, so that no close-up is left open.
    let away = Point { x: 583.0, y: 20.0 };
    mouse(page, MouseMoved, away, false, 0).await;
}

fn by(at: Point, dx: f64, dy: f64) -> Point {
    Point {
        x: at.x + dx,
        y: at.y + dy,
    }
}

fn card(name: &str) -> String {
    format!("#me .tile[aria-label=\"{name}\"]")
}

async fn number(page: &Page, js: &str) -> i64 {
    eval(page, js).await.as_i64().unwrap()
}

async fn count(page: &Page, css: &str) -> i64 {
    number(page, &format!("document.querySelectorAll(`{css}`).length")).await
}

/// The ids of each element `css` finds, as its `data-ids` has them.
async fn ids(page: &Page, css: &str) -> Vec<String> {
    let js = format!("[...document.querySelectorAll(`{css}`)].map((e) => e.dataset.ids)");
    serde_json::from_value(eval(page, &js).await).unwrap()
}

/// A point near the left edge of the `n`th card of a spread pile, clear of the card over it.
async fn fanned(page: &Page, n: usize) -> Point {
    until(page, STILL).await;
    let js = format!(
        "(() => {{ const r = document.querySelectorAll('#me .tile.fanned')[{n}].getBoundingClientRect(); return [r.x + 12, r.y + 40]; }})()"
    );
    let [x, y]: [f64; 2] = serde_json::from_value(eval(page, &js).await).unwrap();
    Point { x, y }
}

type Places = BTreeMap<String, [f64; 2]>;

/// Where each card of your board lies, by its ids.
async fn places(page: &Page) -> Places {
    let js = "Object.fromEntries([...document.querySelectorAll('#me .tile')].map((e) => [e.dataset.ids, [e.offsetLeft, e.offsetTop]]))";
    serde_json::from_value(eval(page, js).await).unwrap()
}

/// Every card that was there, but those named, is where it was.
fn stayed(before: &Places, after: &Places, but: &[&str]) {
    for (card, at) in before {
        if !but.contains(&card.as_str()) {
            let now = after.get(card).unwrap_or_else(|| panic!("no {card}"));
            assert!(
                (now[0] - at[0]).abs() <= 2.0 && (now[1] - at[1]).abs() <= 2.0,
                "{card} moved from {at:?} to {now:?}"
            );
        }
    }
}

fn moved(before: &Places, after: &Places, card: &str, [dx, dy]: [f64; 2]) {
    let (was, now) = (before[card], after[card]);
    assert!(
        (now[0] - was[0] - dx).abs() <= 2.0 && (now[1] - was[1] - dy).abs() <= 2.0,
        "{card} went from {was:?} to {now:?}, not by {dx},{dy}"
    );
}

/// No card of the hand is on its way elsewhere. Asked of the page, not of two positions some time
/// apart: a machine that draws no frame in between leaves a card standing where it set out from.
const HAND_STILL: &str = "document.getAnimations().every((a) => !a.effect.target.matches('.slot'))";

/// Reaches into the hand for a card where it shows at rest, then goes to the middle of it, which is
/// where that middle stands when it is the one up. Says where.
async fn reach(page: &Page, name: &str) -> Point {
    // Away first: going along a raised hand brings up the nearest card, not the one seen.
    let away = Point { x: 583.0, y: 20.0 };
    mouse(page, DispatchMouseEventType::MouseMoved, away, false, 0).await;
    hand_down(page).await;
    let slot = format!("#hand .slot:has([aria-label=\"{name}\"])");
    let nth = format!(
        "[...document.querySelectorAll('#hand .slot')].indexOf(document.querySelector(`{slot}`))"
    );
    let nth = number(page, &nth).await as usize;
    let tucked: Vec<[f64; 2]> = serde_json::from_value(eval(page, TUCKED).await).unwrap();
    let [begins, middle] = tucked[nth];
    let mut at = Point {
        x: begins + 10.0,
        y: f64::from(SIZE[1]) - 20.0,
    };
    let up = format!("!!document.querySelector(`{slot}.over:hover`)");
    for _ in 0..2 {
        mouse(page, DispatchMouseEventType::MouseMoved, at, false, 0).await;
        until(page, &format!("{HAND_STILL} && {up}")).await;
        at = Point {
            x: middle,
            ..centre(page, &slot).await
        };
    }
    mouse(page, DispatchMouseEventType::MouseMoved, at, false, 0).await;
    until(page, &format!("{HAND_STILL} && {up}")).await;
    at
}

/// Drags one of your cards by what is given.
async fn slide(page: &Page, css: &str, dx: f64, dy: f64) {
    let from = by(centre(page, css).await, 0.0, 8.0);
    drag(page, from, by(from, dx, dy), 0).await;
}

/// The `slides` part of `mockup/check-feel.mjs`: a card stays where it is put, and nothing else
/// moves.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_slid_card_stays_where_it_is_put_and_nothing_else_moves() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(dealt(4, true));
    let page = slow(&browser, live.url(&table, 0)).await;
    let one = async |name: &str| ids(&page, &card(name)).await.remove(0);

    let before = places(&page).await;
    let ring = one("Sol Ring").await;
    slide(&page, &card("Sol Ring"), -260.0, -95.0).await;
    let after = places(&page).await;
    moved(&before, &after, &ring, [-260.0, -95.0]);
    stayed(&before, &after, &[&ring]);
    settled(&page).await;
    stayed(&after, &places(&page).await, &[]);

    let before = places(&page).await;
    let swamps = one("Swamp").await;
    slide(&page, &card("Swamp"), 40.0, -110.0).await;
    settled(&page).await;
    let after = places(&page).await;
    moved(&before, &after, &swamps, [40.0, -110.0]);
    stayed(&before, &after, &[&swamps]);

    let before = after;
    for name in ["Lotho, Corrupt Shirriff", "Captain Lannery Storm"] {
        click_with(&page, centre(&page, &card(name)).await, META).await;
    }
    let picked = ids(&page, "#me .tile.sel").await;
    assert_eq!(picked.len(), 2);
    slide(&page, &card("Lotho, Corrupt Shirriff"), 12.0, 40.0).await;
    settled(&page).await;
    let after = places(&page).await;
    for one in &picked {
        moved(&before, &after, one, [12.0, 40.0]);
    }
    stayed(&before, &after, &[&picked[0], &picked[1]]);
    press(&page, "Escape").await;

    let before = after;
    // A double click may come before the card has lifted: held down here, so that it always does.
    let unlifted = "document.head.insertAdjacentHTML('beforeend', '<style>.hc{transition-duration:60s!important}</style>')";
    eval(&page, unlifted).await;
    // A machine that draws no frame for a while: the hand does not move, and then is there at once.
    let stalled = "document.head.insertAdjacentHTML('beforeend', '<style>#hand .slot{transition:left 1s steps(1,end)!important}</style>')";
    eval(&page, stalled).await;
    let at = reach(&page, "Mirror Entity").await;
    let next_frame = "document.getAnimations().filter((a) => a.effect.target.matches('.slot')).forEach((a) => a.finish())";
    eval(&page, next_frame).await;
    click(&page, at, 1).await;
    // Another card has come under the pointer by the second click: the first one's is still played.
    let shifted = "document.querySelector('#hand').style.translate = '-140px 0'";
    eval(&page, shifted).await;
    nth_click(&page, at, 2).await;
    assert_eq!(count(&page, &card("Mirror Entity")).await, 1);
    let shown = places(&page).await;
    stayed(&before, &shown, &[]);
    assert_eq!(shown.len(), before.len() + 1);
    let put = shown[&one("Mirror Entity").await];
    settled(&page).await;
    let after = places(&page).await;
    stayed(&before, &after, &[]);
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(after[&one("Mirror Entity").await], put, "it did not jump");

    tap_on(&page, "[data-tidy]").await;
    settled(&page).await;
    assert_eq!(count(&page, "[data-tidy]").await, 0);

    // An opponent's card slides too, on a board drawn turned.
    let theirs = "#opps .tile[aria-label=\"Sol Ring\"]";
    let seat = format!("document.querySelector(`{theirs}`).closest('.seat').dataset.seat");
    let seat = eval(&page, &seat).await.as_str().unwrap().to_string();
    let was = centre(&page, theirs).await;
    slide(&page, theirs, 30.0, 40.0).await;
    settled(&page).await;
    lands(centre(&page, theirs).await, by(was, 30.0, 40.0));

    // One of yours dropped on their board lands there.
    let mine = card("Nighthawk Scavenger");
    let from = by(centre(&page, &mine).await, 0.0, 8.0);
    let field = format!(".seat[data-seat=\"{seat}\"] .field");
    let to = centre(&page, &field).await;
    drag(&page, from, to, 0).await;
    settled(&page).await;
    let there = format!("{field} .tile[aria-label=\"Nighthawk Scavenger\"]");
    lands(centre(&page, &there).await, by(to, 0.0, -8.0));

    // A card attached to a player stays, and does not get the rest of what is slid refused.
    let mut state = dealt(2, false);
    let curse = add(&mut state, 0, Battlefield, "Arcane Signet");
    let link = Link {
        name: "attached_to".into(),
        to: Target::Player(1),
    };
    state.objects.get_mut(&curse).unwrap().links.push(link);
    let table = live.table(state);
    let page = slow(&browser, live.url(&table, 0)).await;
    let lotho = card("Lotho, Corrupt Shirriff");
    for name in ["Arcane Signet", "Lotho, Corrupt Shirriff"] {
        click_with(&page, centre(&page, &card(name)).await, META).await;
    }
    let was = centre(&page, &lotho).await;
    slide(&page, &lotho, 12.0, 40.0).await;
    settled(&page).await;
    lands(centre(&page, &lotho).await, by(was, 12.0, 40.0));
}

fn lands(at: Point, goal: Point) {
    assert!(
        (at.x - goal.x).abs() <= 3.0 && (at.y - goal.y).abs() <= 3.0,
        "at {},{}, not {},{}",
        at.x,
        at.y,
        goal.x,
        goal.y
    );
}

/// The `menus` part of `mockup/check-feel.mjs`: click opens the card's menu, shift-click taps.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_click_opens_the_menu_and_shift_click_taps() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(dealt(4, false));
    let page = slow(&browser, live.url(&table, 0)).await;
    let lotho = card("Lotho, Corrupt Shirriff");
    let tapped = format!("{lotho}.tapped");
    let open = async || count(&page, "#bar button").await;
    let at = async |css: &str| centre(&page, css).await;

    click_with(&page, at(&lotho).await, 0).await;
    assert!(open().await > 6);
    assert_eq!(count(&page, &tapped).await, 0);
    let clear = format!(
        "(() => {{ const a = document.querySelector('#bar').getBoundingClientRect(), b = document.querySelector(`{lotho}`).getBoundingClientRect(); return a.bottom <= b.top + 2 || b.bottom <= a.top + 2; }})()"
    );
    assert_eq!(
        eval(&page, &clear).await,
        json!(true),
        "the card stays in view"
    );
    // Nothing has been done to it yet.
    settled(&page).await;
    assert_eq!(count(&page, "#bar [data-do=undo]:disabled").await, 1);
    click_with(&page, at(&lotho).await, 0).await;
    assert_eq!(open().await, 0);

    click_with(&page, at(&lotho).await, SHIFT).await;
    assert_eq!(count(&page, &tapped).await, 1);
    assert_eq!(open().await, 0);
    settled(&page).await;
    click_with(&page, at(&lotho).await, SHIFT).await;
    assert_eq!(count(&page, &tapped).await, 0);
    settled(&page).await;

    // Undo says what it would put back, and puts that back.
    click_with(&page, at(&lotho).await, SHIFT).await;
    settled(&page).await;
    click_with(&page, at(&lotho).await, 0).await;
    let undo = "#bar [data-do=undo]";
    until(
        &page,
        &format!("!document.querySelector('{undo}').disabled"),
    )
    .await;
    assert_eq!(
        meaning(&page, undo).await,
        "Undo\nYou tapped Lotho, Corrupt Shirriff"
    );
    tap_on(&page, undo).await;
    until(&page, &format!("!document.querySelector(`{tapped}`)")).await;
    settled(&page).await;

    click_with(&page, at(&card("Swamp")).await, 0).await;
    tap_on(&page, "#bar [data-do=tap]").await;
    assert_eq!(count(&page, &format!("{}.tapped", card("Swamp"))).await, 1);
    assert_eq!(open().await, 0);
    settled(&page).await;

    tap_on(&page, "#opps .tile[aria-label=\"Sol Ring\"]").await;
    assert!(open().await > 6, "an opponent's card has its menu too");
    press(&page, "Escape").await;
    assert_eq!(open().await, 0);

    // Keys work on the card under the pointer.
    point(&page, &lotho).await;
    press(&page, "+").await;
    assert_eq!(count(&page, &format!("{lotho} .coin")).await, 1);
    press(&page, "t").await;
    assert_eq!(count(&page, &tapped).await, 1);
    settled(&page).await;

    let held = reach(&page, "Mirror Entity").await;
    click_with(&page, held, 0).await;
    tap_on(&page, "#bar [data-do=play]").await;
    assert_eq!(count(&page, &card("Mirror Entity")).await, 1);
    assert_eq!(open().await, 0);
    settled(&page).await;

    // The other keys.
    point(&page, &lotho).await;
    press(&page, "-").await;
    assert_eq!(count(&page, &format!("{lotho} .coin")).await, 0);
    press(&page, "u").await;
    assert_eq!(count(&page, &tapped).await, 0);
    settled(&page).await;
    slide(&page, &lotho, 12.0, 40.0).await;
    settled(&page).await;
    assert_eq!(count(&page, "[data-tidy]").await, 1);
    press(&page, "y").await;
    assert_eq!(count(&page, "[data-tidy]").await, 0);
    settled(&page).await;
    let sol = card("Sol Ring");
    let captain = card("Captain Lannery Storm");
    for (css, key, pile) in [
        (&sol, "h", "hand"),
        (&lotho, "g", "graveyard"),
        (&captain, "e", "exile"),
    ] {
        point(&page, css).await;
        press(&page, key).await;
        assert_eq!(count(&page, css).await, 0, "{key}");
        settled(&page).await;
        let holds = match pile {
            "hand" => "#hand [aria-label=\"Sol Ring\"]".to_string(),
            _ => format!("#me .pile[data-pile^={pile}]:not(.none)"),
        };
        assert_eq!(count(&page, &holds).await, 1, "{key}");
    }
}

/// The `piles` part of `mockup/check-feel.mjs`: each card in a pile can be handled by itself.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn each_card_of_a_spread_pile_is_handled_by_itself() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = dealt(4, true);
    // No two basic lands are of one printing.
    for (id, o) in &mut state.objects {
        if ["Swamp", "Plains"].contains(&o.looks.name.as_str()) {
            let art = format!("/pictures/{id}.jpg");
            o.facts
                .insert("pictures".into(), fact(json!({ "art": art })));
        }
    }
    let table = live.table(state);
    let page = slow(&browser, live.url(&table, 0)).await;
    let pile = |name: &str| format!("{}:not(.fanned):not(.tapped)", card(name));
    let at = async |css: &str| centre(&page, css).await;
    let sorted = async |css: &str| {
        let mut all = ids(&page, css).await;
        all.sort();
        all
    };
    let tapped = async || {
        let all = sorted(&format!("{}.tapped", card("Swamp"))).await;
        let mut all: Vec<String> = all
            .iter()
            .flat_map(|ids| ids.split(','))
            .map(str::to_string)
            .collect();
        all.sort();
        all
    };

    click_with(&page, at(&pile("Swamp")).await, 0).await;
    let all = ids(&page, "#me .tile.fanned").await;
    assert_eq!(all.len(), 5);
    assert_eq!(count(&page, "#me .tile.fanned.sel").await, 1);
    let own = "[...document.querySelectorAll('#me .tile.fanned')].every((t) => t.querySelector('.art').style.cssText.includes(`/pictures/${t.dataset.ids}.jpg`))";
    assert_eq!(eval(&page, own).await, json!(true), "each its own picture");

    click_with(&page, fanned(&page, 1).await, 0).await;
    assert_eq!(ids(&page, "#me .tile.sel").await, [all[1].clone()]);
    click_with(&page, fanned(&page, 3).await, META).await;
    assert_eq!(
        ids(&page, "#me .tile.sel").await,
        [all[1].clone(), all[3].clone()]
    );
    let clear = "(() => { const r = document.querySelector('#bar').getBoundingClientRect(); return [0.1, 0.5, 0.9].every((f) => !!document.elementFromPoint(r.x + r.width * f, r.y + r.height / 2)?.closest('#bar')); })()";
    assert_eq!(
        eval(&page, clear).await,
        json!(true),
        "no preview covers it"
    );

    tap_on(&page, "#bar [data-do=tap]").await;
    let mut two = vec![all[1].clone(), all[3].clone()];
    two.sort();
    assert_eq!(tapped().await, two);
    assert_eq!(count(&page, "#me .tile.fanned").await, 0);
    settled(&page).await;

    click_with(&page, at(&pile("Swamp")).await, 0).await;
    let left = ids(&page, "#me .tile.fanned").await;
    click_with(&page, fanned(&page, 0).await, SHIFT).await;
    assert!(tapped().await.contains(&left[0]));
    assert_eq!(count(&page, "#me .tile.fanned").await, 3);
    press(&page, "Escape").await;
    assert_eq!(count(&page, "#me .tile.fanned").await, 0);
    settled(&page).await;

    // One tapped parts from the rest, and untapped is back with them.
    let parted = format!("{}.tapped", card("Plains"));
    click_with(&page, at(&pile("Plains")).await, SHIFT).await;
    settled(&page).await;
    assert_eq!(count(&page, &card("Plains")).await, 2);
    click_with(&page, at(&parted).await, SHIFT).await;
    settled(&page).await;
    assert_eq!(count(&page, &card("Plains")).await, 1);

    click_with(&page, at(&pile("Plains")).await, 0).await;
    tap_on(&page, "#bar [data-do=all]").await;
    assert_eq!(count(&page, "#me .tile.fanned.sel").await, 4);
    click_with(&page, fanned(&page, 3).await, 0).await;
    click_with(&page, fanned(&page, 1).await, META).await;
    let two = sorted("#me .tile.sel").await;
    let from = fanned(&page, 1).await;
    drag(&page, from, by(from, 52.0, -70.0), 0).await;
    settled(&page).await;
    let plains = ids(&page, &card("Plains")).await;
    assert_eq!(plains.len(), 2, "two dragged off land as their own pile");
    assert!(
        plains.iter().any(|pile| {
            let mut pile: Vec<&str> = pile.split(',').collect();
            pile.sort();
            pile == two
        }),
        "{plains:?} has no {two:?}"
    );
    press(&page, "Escape").await;

    tap_on(&page, "#opps .tile:has(.qty)").await;
    assert!(count(&page, "#opps .tile.fanned").await > 1);
}

/// A second browser, in the other seat, sees the same table, turned.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_second_seat_sees_the_same_arrangement() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(dealt(2, false));
    let page = slow(&browser, live.url(&table, 0)).await;
    let other = serve().await;
    let other = other.browser().await;
    let theirs = slow(&other, live.url(&table, 1)).await;
    let there = |name: &str| format!(".seat[data-seat=\"0\"] .tile[aria-label=\"{name}\"]");
    let turned = async |name: &str| {
        let wait = async {
            loop {
                let mine = middle(&page, 0, name).await;
                let seen = middle(&theirs, 0, name).await;
                if (mine[0] + seen[0] - 1.0).abs() < 0.02 && (mine[1] + seen[1] - 1.0).abs() < 0.02
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .unwrap_or_else(|_| panic!("{name} lies elsewhere in the other seat"));
    };

    slide(&page, &card("Sol Ring"), -100.0, -80.0).await;
    settled(&page).await;
    turned("Sol Ring").await;

    // Alt takes one card off a pile.
    let from = centre(&page, &card("Plains")).await;
    drag(&page, from, by(from, 60.0, -100.0), ALT).await;
    settled(&page).await;
    assert_eq!(count(&page, &card("Plains")).await, 2);
    let two = format!(
        "document.querySelectorAll(`{}`).length === 2",
        there("Plains")
    );
    until(&theirs, &two).await;

    let held = reach(&page, "Lightning Greaves").await;
    click(&page, held, 2).await;
    settled(&page).await;
    let from = centre(&page, &card("Lightning Greaves")).await;
    let host = centre(&page, &card("Lotho, Corrupt Shirriff")).await;
    drag(&page, from, host, 0).await;
    let worn = "#me .tile.worn[aria-label=\"Lightning Greaves\"]";
    assert_eq!(count(&page, worn).await, 1);
    settled(&page).await;
    let worn = format!(
        "!!document.querySelector(`{}.worn`)",
        there("Lightning Greaves")
    );
    until(&theirs, &worn).await;

    // Dragged to an open place on an arranged board, it comes off and lands there.
    let from = centre(&page, "#me .tile.worn h6").await;
    let open = bare(&page, "#me .field").await;
    let lands = by(open, 60.0, 60.0);
    drag(&page, from, lands, 0).await;
    assert_eq!(count(&page, "#me .tile.worn").await, 0);
    let came = places(&page).await;
    settled(&page).await;
    stayed(&came, &places(&page).await, &[]);
    turned("Lightning Greaves").await;
    let from = centre(&page, &card("Lightning Greaves")).await;
    let host = centre(&page, &card("Lotho, Corrupt Shirriff")).await;
    drag(&page, from, host, 0).await;
    settled(&page).await;

    tap_on(&page, "[data-tidy]").await;
    settled(&page).await;
    let one = format!(
        "document.querySelectorAll(`{}`).length === 1",
        there("Plains")
    );
    until(&theirs, &one).await;
    assert_eq!(count(&page, &card("Plains")).await, 1);

    // Off a loose board too.
    let from = centre(&page, "#me .tile.worn h6").await;
    let open = bare(&page, "#me .field").await;
    drag(&page, from, open, 0).await;
    assert_eq!(count(&page, "#me .tile.worn").await, 0);
    settled(&page).await;
}

/// What a move does shows before the server answers, and is taken back if it refuses.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_move_shows_at_once_and_goes_back_if_refused() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(dealt(2, false));
    let page = watching(&browser, live.url(&table, 0), false).await;
    let other = serve().await;
    let other = other.browser().await;
    let theirs = slow(&other, live.url(&table, 1)).await;
    let lotho = card("Lotho, Corrupt Shirriff");
    let hold = async || {
        eval(&page, "window.__hold = true").await;
    };
    let release = async || {
        eval(&page, "window.__release()").await;
        settled(&page).await;
    };

    hold().await;
    click_with(&page, centre(&page, &card("Sol Ring")).await, SHIFT).await;
    assert_eq!(
        count(&page, &format!("{}.tapped", card("Sol Ring"))).await,
        1
    );
    let before = places(&page).await;
    let ring = ids(&page, &card("Sol Ring")).await.remove(0);
    slide(&page, &card("Sol Ring"), -100.0, -80.0).await;
    let slid = places(&page).await;
    moved(&before, &slid, &ring, [-100.0, -80.0]);
    click(&page, reach(&page, "Mirror Entity").await, 2).await;
    assert_eq!(count(&page, &card("Mirror Entity")).await, 1);
    let played = places(&page).await;
    release().await;
    stayed(&slid, &places(&page).await, &[]);
    assert_eq!(places(&page).await.len(), played.len());

    // The other seat taps a card this one has not heard of yet.
    hold().await;
    tap_on(
        &theirs,
        ".seat[data-seat=\"0\"] .tile[aria-label=\"Lotho, Corrupt Shirriff\"]",
    )
    .await;
    tap_on(&theirs, "#bar [data-do=tap]").await;
    settled(&theirs).await;
    click_with(&page, centre(&page, &lotho).await, 0).await;
    tap_on(&page, "#bar [data-do=graveyard]").await;
    assert_eq!(count(&page, &lotho).await, 0);
    release().await;
    assert_eq!(count(&page, &format!("{lotho}.tapped")).await, 1);
    assert_eq!(
        eval(&page, &shown("#toast.on")).await,
        json!("another player changed that card")
    );
    // And is seen going back.
    let back = |m: &Moved| m.label == "Lotho, Corrupt Shirriff" && !m.cls.contains("gone");
    let back = flight(&page, "it travels back", back).await;
    near("back to", back.to, centre(&page, &lotho).await);
}

/// A box, the library, the stack, the piles, the keys and the turn.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn cards_are_picked_with_a_box_drawn_and_dragged_between_zones() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = dealt(2, false);
    for _ in 0..10 {
        add(&mut state, 0, Library, "Swamp");
    }
    let table = live.table(state);
    // The other player is at the table, so their turn is not this one's to pass.
    let _theirs = seated(&browser, live.url(&table, 1)).await;
    let page = slow(&browser, live.url(&table, 0)).await;
    let held = async || count(&page, "#hand .hc").await;
    let grave = async || {
        number(
            &page,
            "+document.querySelector('[data-pile=\"graveyard:0\"] b').textContent",
        )
        .await
    };
    let pile = async |zone: &str| centre(&page, &format!("[data-pile=\"{zone}:0\"] .img")).await;

    let from = bare(&page, "#me .field").await;
    let corner = "(() => { const r = document.querySelector('#me .field').getBoundingClientRect(); return [r.right - 5, r.bottom - 5]; })()";
    let [x, y]: [f64; 2] = serde_json::from_value(eval(&page, corner).await).unwrap();
    drag(&page, from, Point { x, y }, 0).await;
    assert_eq!(
        count(&page, "#me .tile.sel").await,
        count(&page, "#me .tile").await
    );
    press(&page, "Escape").await;
    assert_eq!(count(&page, ".tile.sel").await, 0);

    // A drawn card is a back until the server says which it is.
    let six = held().await;
    eval(&page, "window.__hold = true").await;
    press(&page, "d").await;
    assert_eq!(held().await, six + 1);
    assert_eq!(count(&page, "#hand .hc .b").await, 1);
    eval(&page, "window.__release()").await;
    settled(&page).await;
    assert_eq!(held().await, six + 1);
    assert_eq!(count(&page, "#hand .hc .b").await, 0);
    click_with(&page, pile("library").await, 0).await;
    tap_on(&page, "#pop button:nth-child(2)").await;
    settled(&page).await;
    assert_eq!(held().await, six + 8);

    let two = grave().await;
    let charm = reach(&page, "Boros Charm").await;
    click(&page, charm, 2).await;
    assert_eq!(count(&page, "#stack .sc").await, 1);
    settled(&page).await;
    // Hold the hand's slots where they stood while raised, so a fast drag to a pile passes through them.
    let stall = "document.head.insertAdjacentHTML('beforeend', '<style id=\"stall\">#hand .slot{transition:left 60s steps(1,end)!important}</style>')";
    eval(&page, stall).await;
    let from = centre(&page, "#stack .sc").await;
    drag(&page, from, pile("graveyard").await, 0).await;
    assert_eq!(count(&page, "#stack .sc").await, 0);
    assert_eq!(grave().await, two + 1);
    eval(&page, "document.querySelector('#stall').remove()").await;
    settled(&page).await;

    let ring = card("Sol Ring");
    let from = centre(&page, &ring).await;
    drag(&page, from, pile("library").await, 0).await;
    tap_on(&page, "#pop button:nth-child(2)").await;
    assert_eq!(count(&page, &ring).await, 0);
    settled(&page).await;
    // With nothing picked, Z puts back the newest line, then the one before it.
    press(&page, "z").await;
    until(&page, &format!("!!document.querySelector(`{ring}`)")).await;
    settled(&page).await;
    press(&page, "z").await;
    until(
        &page,
        &format!(
            "{} === {two}",
            "+document.querySelector('[data-pile=\"graveyard:0\"] b').textContent"
        ),
    )
    .await;
    settled(&page).await;

    let turn = shown("#turn");
    tap_on(&page, "#turn").await;
    assert_eq!(eval(&page, &turn).await, json!("Cloud's turn\nturn 8"));
    settled(&page).await;
    press(&page, "n").await;
    assert_eq!(
        eval(&page, &shown("#toast.on")).await,
        json!("It is Cloud's turn.")
    );
    assert_eq!(eval(&page, &turn).await, json!("Cloud's turn\nturn 8"));
}

/// Notes, as each animation is made, where on the screen it starts and ends and how long it is set
/// to take, and what is heard. Nothing is timed.
const RECORD: &str = r#"(() => {
  window.__moves = [];
  window.__heard = [];
  const real = Element.prototype.animate;
  const middle = (e) => { const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; };
  Element.prototype.animate = function (frames, options) {
    const a = real.call(this, frames, options);
    // A trial has no duration to speak of.
    if (options.duration === 1) return a;
    if (window.__freeze && options.id === 'fly') a.pause();
    const t = a.effect.getTiming(), was = a.currentTime ?? 0;
    a.currentTime = t.delay;
    const from = middle(this);
    a.currentTime = t.delay + t.duration - 0.01;
    const to = middle(this);
    a.currentTime = was;
    window.__moves.push({
      id: a.id, from, to, duration: t.duration,
      cls: this.getAttribute('class') ?? '', label: this.getAttribute('aria-label') ?? '', text: this.textContent.trim(),
      face: this.dataset.face ?? '',
    });
    return a;
  };
  window.__told = [];
  const Socket = WebSocket;
  window.WebSocket = class extends Socket {
    constructor(url) {
      super(url);
      this.addEventListener('message', (e) => window.__told.push(e.data));
    }
  };
  // A sound is known by the pitch it starts at.
  const quiet = () => ({ connect: (to) => to, start() {}, stop() {}, gain: { setValueAtTime() {}, exponentialRampToValueAtTime() {} } });
  window.AudioContext = class {
    clock = 0;
    get currentTime() { return (this.clock += 1); }
    createOscillator() { return { ...quiet(), frequency: { setValueAtTime: (v) => window.__heard.push(v), exponentialRampToValueAtTime() {} } }; }
    createGain() { return quiet(); }
  };
})();"#;

/// A slow page that records what moves, asking for less motion if `calm`.
async fn watching(browser: &Browser, url: impl Into<Address>, calm: bool) -> Page {
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(SIZE[0], SIZE[1], 1.0, false);
    page.execute(screen).await.unwrap();
    if calm {
        let less = MediaFeature::new("prefers-reduced-motion", "reduce");
        let media = SetEmulatedMediaParams::builder().feature(less).build();
        page.execute(media).await.unwrap();
    }
    page.evaluate_on_new_document(SLOW).await.unwrap();
    page.evaluate_on_new_document(RECORD).await.unwrap();
    visit(&page, url).await;
    until(&page, DRAWN).await;
    page
}

#[derive(Debug, Deserialize)]
struct Moved {
    id: String,
    from: [f64; 2],
    to: [f64; 2],
    duration: f64,
    cls: String,
    label: String,
    text: String,
    face: String,
}

async fn moves(page: &Page) -> Vec<Moved> {
    serde_json::from_value(eval(page, "window.__moves").await).unwrap()
}

/// Forgets what has moved and been heard so far.
async fn forget(page: &Page) {
    until(page, STILL).await;
    eval(page, "(window.__moves = [], window.__heard = [])").await;
}

/// Waits for the one flight that `is` picks out.
async fn flight(page: &Page, what: &str, is: impl Fn(&Moved) -> bool) -> Moved {
    let wait = async {
        loop {
            let mut found = moves(page).await;
            found.retain(|m| m.id == "fly" && is(m));
            if !found.is_empty() {
                assert_eq!(found.len(), 1, "{what}: {found:?}");
                return found.remove(0);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .unwrap_or_else(|_| panic!("{what}: nothing flew"))
}

fn near(what: &str, [x, y]: [f64; 2], goal: Point) {
    assert!(
        (x - goal.x).abs() <= 6.0 && (y - goal.y).abs() <= 6.0,
        "{what}: at {x},{y}, not {},{}",
        goal.x,
        goal.y
    );
}

/// A socket of its own for a seat, and what the server shows it as it connects.
async fn connect(
    live: &Live,
    table: &StartedTable,
    seat: Seat,
) -> (
    async_tungstenite::WebSocketStream<async_tungstenite::tokio::ConnectStream>,
    Value,
) {
    let url = format!("ws://{}/api/tables/{}/ws", live.addr, table.join_id);
    let mut request = url.into_client_request().unwrap();
    let cookie = format!("{BROWSER_COOKIE}={}", table.seats[seat as usize].1);
    let headers = request.headers_mut();
    headers.insert("cookie", cookie.parse().unwrap());
    let (mut socket, _) = async_tungstenite::tokio::connect_async(request)
        .await
        .unwrap();
    let text = socket.next().await.unwrap().unwrap().into_text().unwrap();
    (socket, serde_json::from_str(&text).unwrap())
}

/// Sends `action` for a seat over a socket of its own, as something the page has no control for.
async fn send(live: &Live, table: &StartedTable, seat: Seat, action: Value) {
    let (mut socket, shown) = connect(live, table, seat).await;
    let act = json!({ "type": "act", "id": 1, "last_seq": shown["seq"], "action": action });
    socket.send(act.to_string().into()).await.unwrap();
    // Until the server has answered, so that the socket is not closed before it acts.
    loop {
        let text = socket.next().await.unwrap().unwrap().into_text().unwrap();
        if serde_json::from_str::<Value>(&text).unwrap()["type"] == "reply" {
            break;
        }
    }
}

/// What the server shows a seat as it connects.
async fn view_of(live: &Live, table: &StartedTable, seat: Seat) -> Value {
    connect(live, table, seat).await.1
}

fn id_of(state: &State, seat: Seat, name: &str) -> record::ObjectId {
    let mut all = state.objects.iter();
    let found = all.find(|(_, o)| o.controller == seat && o.looks.name == name);
    *found.unwrap().0
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_draw_a_cast_and_a_death_fly_from_place_to_place_in_both_browsers() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = dealt(2, false);
    for _ in 0..3 {
        add(&mut state, 0, Library, "Swamp");
    }
    let table = live.table(state);
    let mine = watching(&browser, live.url(&table, 0), false).await;
    let other = serve().await;
    let other = other.browser().await;
    let theirs = watching(&other, live.url(&table, 1), false).await;
    // Opening the page plays nothing.
    for page in [&mine, &theirs] {
        assert_eq!(eval(page, "window.__moves.length").await, json!(0));
    }
    let library = "[data-pile=\"library:0\"]";
    let grave = "[data-pile=\"graveyard:0\"]";
    let backs = ".seat[data-seat=\"0\"] .backs";

    // A draw: from the library to the hand, which in the other browser is that player's backs.
    // Held at its start, as by a browser too busy to paint, until the answer has come.
    eval(&mine, "window.__freeze = true").await;
    press(&mine, "d").await;
    let drawn = flight(&mine, "my draw", |m| m.cls.starts_with("hc")).await;
    settled(&mine).await;
    eval(&mine, "window.__freeze = false").await;
    near("draw from", drawn.from, centre(&mine, library).await);
    let last = "#hand .slot:last-child .hc";
    near("draw to", drawn.to, centre(&mine, last).await);
    assert_eq!(drawn.duration, 270.0);
    // The answer brought the card's id, and the draw did not play again.
    flight(&mine, "only one draw", |m| m.cls.starts_with("hc")).await;
    let seen = flight(&theirs, "their draw", |m| m.cls.contains("back gone")).await;
    near("seen draw from", seen.from, centre(&theirs, library).await);
    near("seen draw to", seen.to, centre(&theirs, backs).await);
    assert_eq!(seen.duration, 380.0);

    // A cast: from the hand to where the card then lies.
    for page in [&mine, &theirs] {
        forget(page).await;
    }
    let held = reach(&mine, "Mirror Entity").await;
    let from = centre(&mine, "#hand .hc[aria-label=\"Mirror Entity\"]").await;
    eval(&mine, "window.__hold = true").await;
    click(&mine, held, 2).await;
    let entity = |m: &Moved| m.label == "Mirror Entity" && m.cls.contains("tile");
    let cast = flight(&mine, "my cast", entity).await;
    near("cast from", cast.from, from);
    near(
        "cast to",
        cast.to,
        centre(&mine, &card("Mirror Entity")).await,
    );
    assert_eq!(cast.duration, 430.0);
    eval(&mine, "window.__release()").await;
    settled(&mine).await;
    flight(&mine, "not played twice", entity).await;
    let seen = flight(&theirs, "their cast", entity).await;
    near("seen cast from", seen.from, centre(&theirs, backs).await);
    let there = ".seat[data-seat=\"0\"] .tile[aria-label=\"Mirror Entity\"]";
    near("seen cast to", seen.to, centre(&theirs, there).await);

    // A spell goes to the stack.
    for page in [&mine, &theirs] {
        forget(page).await;
    }
    click(&mine, reach(&mine, "Boros Charm").await, 2).await;
    let spell = |m: &Moved| m.cls.starts_with("sc");
    let cast = flight(&mine, "my spell", spell).await;
    near("spell to", cast.to, centre(&mine, "#stack .sc").await);
    let seen = flight(&theirs, "their spell", spell).await;
    near("seen spell from", seen.from, centre(&theirs, backs).await);
    near(
        "seen spell to",
        seen.to,
        centre(&theirs, "#stack .sc").await,
    );
    settled(&mine).await;

    // A creature dying: from its place on the board to its owner's graveyard.
    for page in [&mine, &theirs] {
        forget(page).await;
    }
    let lotho = "Lotho, Corrupt Shirriff";
    let was = centre(&mine, &card(lotho)).await;
    let there = format!(".seat[data-seat=\"0\"] .tile[aria-label=\"{lotho}\"]");
    let seen_was = centre(&theirs, &there).await;
    point(&mine, &card(lotho)).await;
    press(&mine, "g").await;
    let dies = |m: &Moved| m.label == lotho && m.cls.contains("gone");
    for (page, was, what) in [(&mine, was, "my death"), (&theirs, seen_was, "their death")] {
        let died = flight(page, what, dies).await;
        near(what, died.from, was);
        near(what, died.to, centre(page, grave).await);
        assert_eq!(died.duration, 620.0, "{what}");
    }
    settled(&mine).await;
    flight(&mine, "it died once", dies).await;

    // A dragged card starts from where it was let go.
    forget(&mine).await;
    let from = centre(&mine, &card("Sol Ring")).await;
    let to = centre(&mine, grave).await;
    drag(&mine, from, to, 0).await;
    let ring = |m: &Moved| m.label == "Sol Ring" && m.cls.contains("gone");
    let dropped = flight(&mine, "a drop", ring).await;
    near("dropped from", dropped.from, to);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_hidden_card_flies_from_the_backs_and_is_not_named() {
    let live = serve().await;
    let browser = live.browser().await;
    let state = dealt(2, false);
    // One of seat 1's that no other card shares a name with.
    let all: Vec<_> = state.objects.values().collect();
    let alone = |name: &str| all.iter().filter(|o| o.looks.name == name).count() == 1;
    let hidden = all
        .iter()
        .find(|o| o.zone == record::ZoneKind::Hand && o.controller == 1 && alone(&o.looks.name));
    let name = hidden.unwrap().looks.name.clone();
    let id = id_of(&state, 1, &name);
    let table = live.table(state);
    let mine = watching(&browser, live.url(&table, 0), false).await;
    let other = serve().await;
    let other = other.browser().await;
    let theirs = watching(&other, live.url(&table, 1), false).await;
    let hc = centre(&theirs, &format!("#hand .hc[aria-label=\"{name}\"]")).await;
    let play = json!({ "move": { "from": { "cards": [id] }, "to": { "seat": 1, "zone": "battlefield", "place": "top", "face_down": true } } });
    send(&live, &table, 1, play).await;

    let down = |m: &Moved| m.label == "Face down";
    let seen = flight(&mine, "seen face down", down).await;
    // Its colour marks it.
    let colour = "document.querySelector('.tile.down.ping')?.style.getPropertyValue('--p')";
    assert_eq!(eval(&mine, colour).await, json!("#6fb7ff"));
    let backs = ".seat[data-seat=\"1\"] .backs";
    let tile = ".seat[data-seat=\"1\"] .tile.down";
    near("hidden from", seen.from, centre(&mine, backs).await);
    near("hidden to", seen.to, centre(&mine, tile).await);
    let own = flight(&theirs, "put face down", down).await;
    near("own from", own.from, hc);
    near("own to", own.to, centre(&theirs, "#me .tile.down").await);
    // Nothing the other seat received or drew names it.
    let told = "document.body.innerHTML + window.__told.join() + JSON.stringify(window.__moves)";
    let told = eval(&mine, told).await.as_str().unwrap().to_string();
    assert!(!told.contains(&name), "{name} is named");
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn life_rises_the_actor_is_marked_and_sound_can_be_switched_on() {
    let live = serve().await;
    let browser = live.browser().await;
    let state = dealt(2, false);
    let sol = id_of(&state, 0, "Sol Ring");
    let table = live.table(state);
    let mine = watching(&browser, live.url(&table, 0), false).await;
    let other = serve().await;
    let other = other.browser().await;
    let theirs = watching(&other, live.url(&table, 1), false).await;
    let there = ".seat[data-seat=\"0\"] .tile[aria-label=\"Sol Ring\"]";
    let marked = |css: &str| {
        format!("(document.querySelector(`{css}.ping`)?.style.getPropertyValue('--p') ?? '')")
    };
    let heard = "window.__heard";

    // Off each time the page opens.
    settings(&mine).await;
    assert_eq!(sound(&mine).await, "Sound is off");
    press(&mine, "Escape").await;
    send(
        &live,
        &table,
        1,
        json!({ "player": { "life": { "seat": 1, "delta": -3 } } }),
    )
    .await;
    let float = |m: &Moved| m.cls == "float";
    until(&mine, "window.__moves.some((m) => m.cls === 'float')").await;
    let rose = moves(&mine).await.into_iter().find(float).unwrap();
    assert_eq!((rose.text.as_str(), rose.duration), ("−3", 1300.0));
    assert!(rose.to[1] < rose.from[1], "it rises");
    let shook = moves(&mine).await;
    assert!(shook.iter().any(|m| m.face == "1" && m.duration == 380.0));
    assert_eq!(eval(&mine, heard).await, json!([]));

    settings(&mine).await;
    tap_on(&mine, "#sound").await;
    assert_eq!(sound(&mine).await, "Sound is on");
    press(&mine, "Escape").await;
    forget(&mine).await;
    send(
        &live,
        &table,
        1,
        json!({ "player": { "life": { "seat": 0, "delta": 2 } } }),
    )
    .await;
    until(&mine, "window.__heard.includes(520)").await;

    // Your own tap is not marked for you, and is for the other player.
    forget(&mine).await;
    click_with(&mine, centre(&mine, &card("Sol Ring")).await, SHIFT).await;
    assert_eq!(eval(&mine, heard).await, json!([900]));
    let theirs_marked = marked(there);
    until(&theirs, &format!("{theirs_marked} === '#f0c565'")).await;
    settled(&mine).await;
    assert_eq!(eval(&mine, &marked(&card("Sol Ring"))).await, json!(""));

    // What another does is marked in their colour, even a tap.
    let untap = json!({ "card": { "cards": [sol], "change": { "tap": false } } });
    send(&live, &table, 1, untap).await;
    let sol_ring = marked(&card("Sol Ring"));
    until(&mine, &format!("{sol_ring} === '#6fb7ff'")).await;
    // A counter of your own is marked for you too, and in the other browser.
    point(&mine, &card("Sol Ring")).await;
    press(&mine, "+").await;
    assert_eq!(eval(&mine, &sol_ring).await, json!("#f0c565"));
    until(&theirs, &format!("{theirs_marked} === '#f0c565'")).await;
    settled(&mine).await;

    settings(&mine).await;
    tap_on(&mine, "#sound").await;
    press(&mine, "Escape").await;
    forget(&mine).await;
    press(&mine, "t").await;
    assert_eq!(eval(&mine, heard).await, json!([]));
    settled(&mine).await;

    // A card still in the air can be acted on: this one is held where it is halfway over.
    let cast = id_of(&dealt(2, false), 0, "Mirror Entity");
    eval(&mine, "window.__freeze = true").await;
    let to = json!({ "seat": 0, "zone": "battlefield", "place": "top" });
    send(
        &live,
        &table,
        0,
        json!({ "move": { "from": { "cards": [cast] }, "to": to } }),
    )
    .await;
    let flying = "#me .tile.flying[aria-label=\"Mirror Entity\"]";
    until(&mine, &format!("!!document.querySelector(`{flying}`)")).await;
    let halfway = format!(
        "(() => {{ document.getAnimations().filter((a) => a.id === 'fly').forEach((a) => (a.currentTime = 200)); const r = document.querySelector(`{flying}`).getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()"
    );
    let [x, y]: [f64; 2] = serde_json::from_value(eval(&mine, &halfway).await).unwrap();
    click_with(&mine, Point { x, y }, SHIFT).await;
    assert_eq!(
        count(&mine, &format!("{}.tapped", card("Mirror Entity"))).await,
        1
    );
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn asked_for_less_motion_nothing_flies() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(dealt(2, false));
    let page = watching(&browser, live.url(&table, 0), true).await;
    settings(&page).await;
    tap_on(&page, "#sound").await;
    press(&page, "Escape").await;
    forget(&page).await;
    click(&page, reach(&page, "Mirror Entity").await, 2).await;
    assert_eq!(count(&page, &card("Mirror Entity")).await, 1);
    // Landing is still heard.
    assert_eq!(eval(&page, "window.__heard").await, json!([170]));
    settled(&page).await;
    point(&page, &card("Lotho, Corrupt Shirriff")).await;
    press(&page, "g").await;
    settled(&page).await;
    send(
        &live,
        &table,
        1,
        json!({ "player": { "life": { "seat": 0, "delta": -3 } } }),
    )
    .await;
    until(&page, "window.__heard.includes(140)").await;
    send(&live, &table, 1, json!("next_turn")).await;
    until(
        &page,
        "document.querySelector('#turn').textContent.includes('turn 8')",
    )
    .await;
    assert_eq!(eval(&page, "window.__moves").await, json!([]));
    assert_eq!(count(&page, "#fx *").await, 0);

    // The colour still shows, and does not move.
    let sol = id_of(&dealt(2, false), 0, "Sol Ring");
    let tap = json!({ "card": { "cards": [sol], "change": { "tap": true } } });
    send(&live, &table, 1, tap).await;
    let ring = format!("{}.ping.tapped", card("Sol Ring"));
    until(&page, &format!("!!document.querySelector(`{ring}`)")).await;
    let still =
        format!("getComputedStyle(document.querySelector(`{ring} .in`), '::after').animationName");
    assert_eq!(eval(&page, &still).await, json!("none"));
}

/// A page of one seat that keeps all that it is sent.
async fn listening(browser: &Browser, url: impl Into<Address>) -> Page {
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(SIZE[0], SIZE[1], 1.0, false);
    page.execute(screen).await.unwrap();
    let keep = r#"window.__heard = ''; window.WebSocket = class extends WebSocket {
      set onmessage(f) { super.onmessage = (e) => { window.__heard += e.data; f(e); }; }
    };"#;
    page.evaluate_on_new_document(format!("{SLOW}{keep}"))
        .await
        .unwrap();
    visit(&page, url).await;
    until(&page, DRAWN).await;
    page
}

/// Both browsers of a table, the first in front.
async fn pair(live: &Live, browser: &Browser, state: State, other: Seat) -> (Page, Page) {
    let table = live.table(state);
    let theirs = listening(browser, live.url(&table, other)).await;
    let mine = listening(browser, live.url(&table, 0)).await;
    (mine, theirs)
}

fn there(css: &str) -> String {
    format!("!!document.querySelector(`{css}`)")
}

fn gone(css: &str) -> String {
    format!("!document.querySelector(`{css}`)")
}

fn on(seat: Seat, name: &str) -> String {
    format!(".seat[data-seat=\"{seat}\"] .tile[aria-label=\"{name}\"]")
}

async fn object(page: &Page, css: &str) -> String {
    until(page, &there(css)).await;
    ids(page, css).await.remove(0)
}

async fn choose(page: &Page, label: &str) {
    let find = format!(
        "[...document.querySelectorAll('#pop button')].findIndex((b) => b.textContent === `{label}`)"
    );
    until(
        page,
        &format!("!document.querySelector('#pop').hidden && {find} >= 0"),
    )
    .await;
    let n = number(page, &find).await + 1;
    tap_on(page, &format!("#pop button:nth-child({n})")).await;
}

async fn pick(page: &Page, css: &str) {
    until(page, &there(css)).await;
    click_with(page, centre(page, css).await, 0).await;
}

async fn cast_from_hand(page: &Page, name: &str) {
    let held = reach(page, name).await;
    click(page, held, 2).await;
    until(page, &there(&format!("#stack .sc[aria-label=\"{name}\"]"))).await;
    settled(page).await;
}

/// Casting: the large card, Point at in both browsers, Done and its menu, and dragging it aside.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_cast_card_points_in_every_browser_and_done_puts_it_away() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    add(&mut state, 0, Battlefield, "Sol Ring");
    add(&mut state, 1, Battlefield, "Cloud, Ex-SOLDIER");
    add(&mut state, 0, record::ZoneKind::Hand, "Boros Charm");
    add(&mut state, 0, record::ZoneKind::Hand, "Mortify");
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    mine.bring_to_front().await.unwrap();

    cast_from_hand(&mine, "Boros Charm").await;
    let spell = object(&mine, "#stack .sc").await;
    until(&theirs, &there("#stack .sc[aria-label=\"Boros Charm\"]")).await;
    let cloud = object(&mine, &on(1, "Cloud, Ex-SOLDIER")).await;

    tap_on(&mine, "#stack [data-pointer]").await;
    tap_on(&mine, &on(1, "Cloud, Ex-SOLDIER")).await;
    let arrow = |to: &str| {
        format!("#arrows path[data-kind=point][data-from=\"{spell}\"][data-to=\"{to}\"]")
    };
    for page in [&mine, &theirs] {
        until(page, &there(&arrow(&cloud))).await;
    }
    tap_on(&mine, "#stack [data-pointer]").await;
    tap_on(&mine, "#opps .face[data-face=\"1\"]").await;
    for page in [&mine, &theirs] {
        until(page, &there(&arrow("player:1"))).await;
    }
    // Arrows of pointing fade by themselves.
    for page in [&mine, &theirs] {
        until(page, &gone("#arrows path[data-kind=point]")).await;
    }

    // Dragged aside, on this screen alone.
    let was = centre(&mine, "#stack .sc").await;
    let there_was = centre(&theirs, "#stack .sc").await;
    drag(&mine, was, by(was, -300.0, 150.0), 0).await;
    lands(centre(&mine, "#stack .sc").await, by(was, -300.0, 150.0));
    lands(centre(&theirs, "#stack .sc").await, there_was);
    assert_eq!(count(&mine, "#stack .sc").await, 1);

    tap_on(&mine, "#stack [data-resolve]").await;
    for page in [&mine, &theirs] {
        until(page, &gone("#stack .sc")).await;
        until(
            page,
            &there("[data-pile=\"graveyard:0\"][aria-label$=\"grave, 1\"]"),
        )
        .await;
    }
    settled(&mine).await;

    cast_from_hand(&mine, "Mortify").await;
    tap_on(&mine, "#stack [data-otherwise]").await;
    let offered = eval(
        &mine,
        "[...document.querySelectorAll('#pop button')].map((b) => b.textContent)",
    )
    .await;
    assert_eq!(
        offered,
        json!(["Exile", "Hand", "Library top", "Library bottom"])
    );
    choose(&mine, "Exile").await;
    for page in [&mine, &theirs] {
        until(
            page,
            &there("[data-pile=\"exile:0\"][aria-label$=\"exile, 1\"]"),
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn cards_are_cast_from_the_command_zone_a_graveyard_and_exile() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    add(&mut state, 0, Battlefield, "Sol Ring");
    add(&mut state, 1, Battlefield, "Sol Ring");
    let leader = add(&mut state, 0, Command, "Captain Lannery Storm");
    let facts = &mut state.objects.get_mut(&leader).unwrap().facts;
    facts.insert("commander".into(), fact(true));
    add(&mut state, 0, Graveyard, "Mortify");
    add(&mut state, 0, Exile, "Lotho, Corrupt Shirriff");
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    mine.bring_to_front().await.unwrap();
    let captain = card("Captain Lannery Storm");
    let tax = "[data-pile=\"command:0\"] em";

    pick(&mine, "[data-pile=\"command:0\"]").await;
    choose(&mine, "Raise it").await;
    until(&theirs, &there(&on(0, "Captain Lannery Storm"))).await;
    until(&theirs, &there(tax)).await;
    settled(&mine).await;

    // Back to the command zone, and cast again leaving the tax as it is.
    let from = centre(&mine, &captain).await;
    let zone = centre(&mine, "[data-pile=\"command:0\"] .img").await;
    drag(&mine, from, zone, 0).await;
    settled(&mine).await;
    pick(&mine, "[data-pile=\"command:0\"]").await;
    choose(&mine, "Leave it").await;
    until(&theirs, &there(&on(0, "Captain Lannery Storm"))).await;
    settled(&mine).await;
    for page in [&mine, &theirs] {
        assert_eq!(eval(page, &shown(tax)).await, json!("tax 2"));
    }

    pick(&mine, "[data-pile=\"graveyard:0\"]").await;
    tap_on(
        &mine,
        "#dlg .it:has([aria-label=\"Mortify\"]) [data-take=\"battlefield\"]",
    )
    .await;
    tap_on(&mine, "#dlg [data-finish]").await;
    until(&theirs, &there("#stack .sc[aria-label=\"Mortify\"]")).await;
    settled(&mine).await;
    pick(&mine, "[data-pile=\"exile:0\"]").await;
    tap_on(
        &mine,
        "#dlg .it:has([aria-label=\"Lotho, Corrupt Shirriff\"]) [data-take=\"battlefield\"]",
    )
    .await;
    tap_on(&mine, "#dlg [data-finish]").await;
    until(&theirs, &there(&on(0, "Lotho, Corrupt Shirriff"))).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_card_cast_face_down_never_reaches_the_other_browser() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    add(&mut state, 0, Battlefield, "Sol Ring");
    add(&mut state, 1, Battlefield, "Sol Ring");
    add(&mut state, 0, record::ZoneKind::Hand, "Boros Charm");
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    mine.bring_to_front().await.unwrap();

    let held = reach(&mine, "Boros Charm").await;
    click_with(&mine, held, 0).await;
    tap_on(&mine, "#bar [data-do=facedown]").await;
    let down = card("Face down");
    let id = {
        settled(&mine).await;
        object(&mine, &down).await
    };
    until(&theirs, &there(&on(0, "Face down"))).await;
    // Attacking with it and pointing at it say no more.
    pick(&mine, &down).await;
    tap_on(&mine, "#bar [data-do=attack]").await;
    until(&theirs, &there("#arrows path[data-kind=attack]")).await;
    assert!(!id.is_empty());
    for js in ["window.__heard", "document.documentElement.outerHTML"] {
        assert_eq!(
            eval(&theirs, &format!("{js}.includes('Boros Charm')")).await,
            json!(false),
            "{js}"
        );
    }
    assert_eq!(
        eval(
            &theirs,
            "window.__heard.includes('attacked you with a card')"
        )
        .await,
        json!(true)
    );
}

/// How far the end of the arrow `css` finds is from the middle of what `to` finds.
async fn short_of(page: &Page, css: &str, to: &str) -> f64 {
    let js = format!(
        "(() => {{ const n = document.querySelector(`{css}`).getAttribute('d').split(/[^\\d.-]+/).filter(Boolean).map(Number).slice(-2), r = document.querySelector(`{to}`).getBoundingClientRect(); return Math.hypot(n[0] - r.x - r.width / 2, n[1] - r.y - r.height / 2); }})()"
    );
    eval(page, &js).await.as_f64().unwrap()
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_planeswalker_is_attacked_and_one_opponent_is_attacked_at_once() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    add(&mut state, 0, Battlefield, "Captain Lannery Storm");
    add(&mut state, 1, Battlefield, "Sol Ring");
    let (mine, theirs) = pair(&live, &browser, state.clone(), 1).await;
    mine.bring_to_front().await.unwrap();
    let captain = card("Captain Lannery Storm");
    pick(&mine, &captain).await;
    tap_on(&mine, "#bar [data-do=attack]").await;
    until(
        &theirs,
        &there("#arrows path[data-kind=attack][data-to=\"player:1\"]"),
    )
    .await;

    // With a planeswalker to choose, the player clicks which.
    let walker = add(&mut state, 1, Battlefield, "Mirror Entity");
    let looks = &mut state.objects.get_mut(&walker).unwrap().looks;
    looks.types = vec!["Planeswalker".into()];
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    mine.bring_to_front().await.unwrap();
    pick(&mine, &captain).await;
    tap_on(&mine, "#bar [data-do=attack]").await;
    assert_eq!(count(&mine, "#bar [data-cancel]").await, 1);
    let target = on(1, "Mirror Entity");
    tap_on(&mine, &target).await;
    let id = object(&mine, &target).await;
    let arrow = format!("#arrows path[data-kind=attack][data-to=\"{id}\"]");
    for page in [&mine, &theirs] {
        until(page, &there(&arrow)).await;
        let width = number(
            page,
            &format!("document.querySelector(`{target}`).offsetWidth"),
        )
        .await;
        assert!(short_of(page, &arrow, &target).await < width as f64);
    }
    tap_on(&mine, "[data-stand]").await;
    for page in [&mine, &theirs] {
        until(page, &gone("#arrows g > *")).await;
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_vigilant_attacker_stays_upright_and_an_attacker_can_leave_combat() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    let captain = add(&mut state, 0, Battlefield, "Captain Lannery Storm");
    let looks = &mut state.objects.get_mut(&captain).unwrap().looks;
    looks.abilities = vec!["Vigilance".into()];
    add(&mut state, 0, Battlefield, "Nighthawk Scavenger");
    add(&mut state, 1, Battlefield, "Mirror Entity");
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    mine.bring_to_front().await.unwrap();
    let vigilant = on(0, "Captain Lannery Storm");
    let other = on(0, "Nighthawk Scavenger");
    let clash = "#arrows .clash";

    // One attack with both.
    pick(&mine, &vigilant).await;
    let at = centre(&mine, &other).await;
    click_with(&mine, at, 4).await;
    tap_on(&mine, "#bar [data-do=attack]").await;
    for page in [&mine, &theirs] {
        until(page, &there(&format!("{other}.attack.tapped"))).await;
        until(page, &there(&format!("{vigilant}.attack:not(.tapped)"))).await;
    }
    settled(&mine).await;

    for state in [":not(.tapped)", ".tapped"] {
        pick(&mine, &other).await;
        tap_on(&mine, "#bar [data-do=tap]").await;
        for page in [&mine, &theirs] {
            until(page, &there(&format!("{other}.attack{state}"))).await;
        }
        settled(&mine).await;
    }

    theirs.bring_to_front().await.unwrap();
    pick(&theirs, &on(1, "Mirror Entity")).await;
    tap_on(&theirs, "#bar [data-do=block]").await;
    tap_on(&theirs, &other).await;
    for page in [&theirs, &mine] {
        until(page, &there(clash)).await;
    }

    mine.bring_to_front().await.unwrap();
    pick(&mine, &other).await;
    tap_on(&mine, "#bar [data-do=withdraw]").await;
    for page in [&mine, &theirs] {
        until(page, &gone(clash)).await;
        until(page, &there(&format!("{other}.tapped:not(.attack)"))).await;
        until(page, &there(&format!("{vigilant}.attack"))).await;
    }
    settled(&mine).await;

    pick(&mine, &other).await;
    tap_on(&mine, "#bar [data-do=undo]:not(:disabled)").await;
    for page in [&mine, &theirs] {
        until(page, &there(clash)).await;
        until(page, &there(&format!("{other}.attack.tapped"))).await;
        until(page, &there(&format!("{vigilant}.attack"))).await;
    }
}

/// Four seats: attacks on two players at once, two creatures blocking one, and End combat.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn two_players_are_attacked_and_two_creatures_block_one() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(4);
    add(&mut state, 0, Battlefield, "Captain Lannery Storm");
    add(&mut state, 0, Battlefield, "Nighthawk Scavenger");
    for name in [
        "Cloud, Ex-SOLDIER",
        "Mirror Entity",
        "Lotho, Corrupt Shirriff",
    ] {
        add(&mut state, 1, Battlefield, name);
    }
    add(&mut state, 2, Battlefield, "Sol Ring");
    add(&mut state, 3, Battlefield, "Sol Ring");
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    mine.bring_to_front().await.unwrap();

    for (name, seat) in [("Captain Lannery Storm", 1), ("Nighthawk Scavenger", 2)] {
        pick(&mine, &card(name)).await;
        tap_on(&mine, "#bar [data-do=attack]").await;
        tap_on(&mine, &format!("#opps .face[data-face=\"{seat}\"]")).await;
        settled(&mine).await;
    }
    let captain = object(&mine, &card("Captain Lannery Storm")).await;
    for page in [&mine, &theirs] {
        for seat in [1, 2] {
            until(
                page,
                &there(&format!(
                    "#arrows path[data-kind=attack][data-to=\"player:{seat}\"]"
                )),
            )
            .await;
        }
    }

    theirs.bring_to_front().await.unwrap();
    assert_eq!(count(&theirs, "#hint").await, 1);
    let attacker = on(0, "Captain Lannery Storm");
    for name in ["Cloud, Ex-SOLDIER", "Mirror Entity"] {
        let from = centre(&theirs, &card(name)).await;
        let to = centre(&theirs, &attacker).await;
        drag(&theirs, from, to, 0).await;
        settled(&theirs).await;
    }
    let clashes = format!("#arrows .clash[data-to=\"{captain}\"]");
    for page in [&mine, &theirs] {
        until(
            page,
            &format!("document.querySelectorAll(`{clashes}`).length === 2"),
        )
        .await;
        // Blocked, it is no longer aimed at the player.
        until(page, &gone("#arrows path[data-to=\"player:1\"]")).await;
    }
    // Each blocker stands across from its attacker.
    let width = number(
        &theirs,
        &format!("document.querySelector(`{attacker}`).offsetWidth"),
    )
    .await as f64;
    for name in ["Cloud, Ex-SOLDIER", "Mirror Entity"] {
        let off = centre(&theirs, &card(name)).await.x - centre(&theirs, &attacker).await.x;
        assert!(off.abs() < width * 1.6, "{name} is {off} from the attacker");
    }

    // From the menu, and out of the block by dragging back.
    let lotho = card("Lotho, Corrupt Shirriff");
    pick(&theirs, &lotho).await;
    tap_on(&theirs, "#bar [data-do=block]").await;
    tap_on(&theirs, &attacker).await;
    until(
        &theirs,
        &format!("document.querySelectorAll(`{clashes}`).length === 3"),
    )
    .await;
    settled(&theirs).await;
    let from = centre(&theirs, &lotho).await;
    let board = bare(&theirs, "#me .field").await;
    drag(&theirs, from, board, 0).await;
    settled(&theirs).await;
    for page in [&theirs, &mine] {
        until(
            page,
            &format!("document.querySelectorAll(`{clashes}`).length === 2"),
        )
        .await;
    }

    tap_on(&theirs, "[data-stand]").await;
    for page in [&theirs, &mine] {
        until(
            page,
            &gone("#arrows g > *, .tile.attack, .tile.block, [data-stand]"),
        )
        .await;
    }
}

#[tokio::test]
async fn the_page_and_every_module_it_imports_are_served() {
    let live = serve().await;
    let addr = live.addr;
    let checked = tokio::task::spawn_blocking(move || {
        let get = |path: &str| {
            let mut resp = ureq::get(format!("http://{addr}{path}")).call().unwrap();
            let kind = resp.headers()["content-type"].to_str().unwrap().to_string();
            (kind, resp.body_mut().read_to_string().unwrap())
        };
        let (_, html) = get("/table/anything");
        assert!(html.contains("src=\"/page/main.js\""), "{html}");
        let (_, html) = get("/draft");
        assert!(html.contains("src=\"/page/draft/main.js\""), "{html}");
        let mut modules = vec!["main.js".to_string(), "draft/main.js".to_string()];
        let mut next = 0;
        while next < modules.len() {
            let (kind, text) = get(&format!("/page/{}", modules[next]));
            assert!(kind.starts_with("text/javascript"), "{kind}");
            for import in text.lines().filter(|l| l.starts_with("import ")) {
                // An import is relative to the module it is in.
                let named = import.split('"').nth(1).unwrap();
                let mut path: Vec<&str> = modules[next].split('/').collect();
                path.pop();
                for part in named.split('/') {
                    match part {
                        "." => {}
                        ".." => assert!(path.pop().is_some(), "{named} leaves the page"),
                        part => path.push(part),
                    }
                }
                let file = path.join("/");
                if !modules.contains(&file) {
                    modules.push(file);
                }
            }
            next += 1;
        }
        modules.len()
    });
    assert!(checked.await.unwrap() > 5);
}

/// Puts `text` in a field, as pasting does.
async fn paste(page: &Page, css: &str, text: &str) {
    let js = format!("document.querySelector(`{css}`).value = {}", json!(text));
    eval(page, &js).await;
}

async fn text(page: &Page, css: &str) -> String {
    let js = shown(css);
    eval(page, &js).await.as_str().unwrap().to_string()
}

const HELD: &str = "[...document.querySelectorAll('#hand .hc')].map((c) => c.dataset.ids)";
const FIRST: &str = "#lobby .list:nth-child(1)";

/// Pasting is there to be used.
const PASTING: &str = "!!document.querySelector('#lobby textarea')?.checkVisibility()";

/// Names the seat `page` holds, as deckdumpster's name for its player does.
async fn call(page: &Page, name: &str) {
    let js = format!(
        "fetch(location.pathname.replace('/table/', '/api/tables/') + '/name', {{ method: 'POST', headers: {{ 'content-type': 'application/json' }}, body: JSON.stringify({{ name: {} }}) }}).then((a) => a.status)",
        json!(name)
    );
    assert_eq!(eval(page, &js).await, json!(204));
    until(page, &holds("#lobby .seats", name)).await;
}

/// Gives the link of the table `page` has just started, once it waits.
async fn start_table(page: &Page) -> String {
    until(page, PASTING).await;
    eval(page, "location.href")
        .await
        .as_str()
        .unwrap()
        .to_string()
}

/// Starts a table in `ann` and seats `bo` at its link, both waiting.
async fn sit_down(at: SocketAddr, ann: &Browser, bo: &Browser) -> (Page, Page) {
    let size = [1440, 800];
    let mine = open(ann, &format!("http://{at}/"), size).await;
    start_table(&mine).await;
    call(&mine, "Ann").await;

    // The address is the link the button copies, and holds no secret.
    let keeping =
        "(() => { navigator.clipboard.writeText = async (text) => (window.__copied = text); })()";
    eval(&mine, keeping).await;
    tap_on(&mine, "#lobby [data-copy]").await;
    until(&mine, "window.__copied === location.href").await;
    assert_eq!(eval(&mine, "location.hash").await, json!(""));
    let link = eval(&mine, "location.href").await;

    // Opening the link is taking a seat: nothing is asked.
    let theirs = open(bo, link.as_str().unwrap(), size).await;
    until(&theirs, PASTING).await;
    call(&theirs, "Bo").await;
    until(
        &mine,
        "document.querySelectorAll('#lobby .seats li').length === 2",
    )
    .await;
    (mine, theirs)
}

/// Sends the lists in `page`, and waits to be ready.
async fn send_lists(page: &Page, lists: &[&str]) {
    if lists.len() == 2 {
        tap_on(page, "#lobby [data-second]").await;
    }
    for (n, list) in lists.iter().enumerate() {
        let css = format!("#lobby .list:nth-child({}) textarea", n + 1);
        paste(page, &css, list).await;
    }
    tap_on(page, "#lobby [data-use]").await;
    let ready = "document.querySelector('#lobby .mine').textContent.startsWith('Ready')";
    until(page, ready).await;
}

/// Rolls are on the table: the winner, by seat, once `page` shows them.
async fn winner(page: &Page) -> usize {
    until(page, "!!document.querySelector('#opening li.won')").await;
    number(
        page,
        "+document.querySelector('#opening li.won').dataset.rolls",
    )
    .await as usize
}

/// Begins, and checks that both see the same table: `life`, seven cards of their own and a count of
/// the other's.
async fn begin_and_compare(mine: &Page, theirs: &Page, life: u32, commanders: u32) {
    until(
        mine,
        "!document.querySelector('#lobby [data-begin]').disabled",
    )
    .await;
    tap_on(mine, "#lobby [data-begin]").await;
    // Both see the rolls, and only the winner has buttons. No hand is there before the choice.
    let pages = [mine, theirs];
    let won = winner(mine).await;
    assert_eq!(winner(theirs).await, won);
    for (seat, page) in pages.into_iter().enumerate() {
        assert_eq!(count(page, "#opening li").await, 2);
        assert_eq!(count(page, "#hand .hc").await, 0);
        let buttons = count(page, "#opening [data-first]").await;
        assert_eq!(buttons, if seat == won { 2 } else { 0 });
    }
    let said = text(pages[won], "#opening .row").await;
    assert!(
        said.contains("Play first") && said.contains("Draw first"),
        "{said}"
    );
    let choosing = text(pages[1 - won], "#opening p").await;
    assert!(
        choosing.ends_with("is choosing who goes first."),
        "{choosing}"
    );
    tap_on(pages[won], &format!("#opening [data-first=\"{won}\"]")).await;
    for page in pages {
        until(page, HANDS_DEALT).await;
    }
    for page in pages {
        tap_on(page, KEEP).await;
    }
    for page in pages {
        until(page, "document.querySelectorAll('#hand .hc').length === 7").await;
        assert_eq!(
            eval(page, "document.querySelector('#opening').hidden").await,
            json!(true)
        );
        assert_eq!(
            eval(page, "document.querySelector('#lobby').hidden").await,
            json!(true)
        );
        for seat in 0..2 {
            let seat = format!(".seat[data-seat=\"{seat}\"]");
            assert_eq!(
                text(page, &format!("{seat} .lifeN")).await,
                life.to_string()
            );
        }
        assert_eq!(text(page, "#opps .backs b").await, "7");
        let command = "[data-pile=\"command:0\"] b";
        assert_eq!(text(page, command).await, commanders.to_string());
    }
    for pile in ["library:0", "library:1", "command:1"] {
        let css = format!("[data-pile=\"{pile}\"] b");
        assert_eq!(text(mine, &css).await, text(theirs, &css).await, "{pile}");
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn two_browsers_start_a_game_from_pasted_lists() {
    let commander = include_str!("../../deck/tests/lists/commander.txt");
    let packs = [
        include_str!("../../deck/tests/lists/goblins.txt"),
        include_str!("../../deck/tests/lists/soldiers.txt"),
    ];
    let live = serve().await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;

    let (mine, theirs) = sit_down(live.addr, &ann, &bo).await;
    // No deckdumpster is set, so its part is not there.
    let picking = "document.querySelector('#lobby .pick').checkVisibility()";
    assert_eq!(eval(&mine, picking).await, json!(false));
    // A CSV's wrong rows are named by their lines. Its columns are found by their headers.
    let csv = "Zone,Finish,Name,Edition,Collector Number,Count\n\
        commander,foil,\"Vihaan, Goldwaker\",,,1\n\
        mainboard,normal,\"Kongming, \"\"Sleeping Dragon\"\"\",,,1\n\
        mainboard,normal,Shock,,,2\n\
        sideboard,normal,\"Krenko, Mob Boss\",,,1\n";
    paste(&mine, &format!("{FIRST} textarea"), csv).await;
    tap_on(&mine, "#lobby [data-use]").await;
    until(&mine, &holds("#lobby .wrong", "Line 3")).await;
    assert_eq!(count(&mine, "#lobby .wrong li").await, 1);
    let mended: Vec<_> = csv.lines().filter(|l| !l.contains("Kongming")).collect();
    paste(&mine, &format!("{FIRST} textarea"), &mended.join("\n")).await;
    tap_on(&mine, "#lobby [data-use]").await;
    let three = "Ready: 3 cards. Commander: Vihaan, Goldwaker.";
    until(&mine, &holds("#lobby .mine", three)).await;
    // Both wrong lines are named beside their box, and the player is not ready.
    let wrong = "1 Shock\nshock\n1 No Such Card";
    paste(&mine, &format!("{FIRST} textarea"), wrong).await;
    tap_on(&mine, "#lobby [data-use]").await;
    let two = "document.querySelectorAll('#lobby .wrong li').length === 2";
    until(&mine, two).await;
    let ready = "document.querySelectorAll('#lobby .seats .ready').length";
    until(&theirs, &format!("{ready} === 0")).await;
    let said = text(&mine, &format!("{FIRST} .wrong")).await;
    assert!(said.contains("Line 2") && said.contains("Line 3"), "{said}");
    let kept = format!("document.querySelector(`{FIRST} textarea`).value");
    assert_eq!(eval(&mine, &kept).await, json!(wrong));

    // With Scryfall out of reach the page says so and keeps what was pasted.
    let unread = "1 Unreachable Card";
    paste(&mine, &format!("{FIRST} textarea"), unread).await;
    tap_on(&mine, "#lobby [data-use]").await;
    let away =
        "document.querySelector('#lobby').textContent.includes(\"Scryfall can't be reached\")";
    until(&mine, away).await;
    assert_eq!(eval(&mine, &kept).await, json!(unread));

    send_lists(&mine, &[commander]).await;
    assert_eq!(
        text(&mine, "#lobby .mine").await,
        "Ready: 100 cards. Commander: Vihaan, Goldwaker."
    );
    send_lists(&theirs, &[commander]).await;
    begin_and_compare(&mine, &theirs, 40, 1).await;

    assert_eq!(text(&mine, "[data-pile=\"library:0\"] b").await, "92");

    // Reloading returns to the seat.
    let held = eval(&mine, HELD).await;
    mine.reload().await.unwrap();
    until(&mine, &format!("JSON.stringify({HELD}) === '{held}'")).await;

    let (mine, theirs) = sit_down(live.addr, &ann, &bo).await;
    send_lists(&mine, &packs).await;
    send_lists(&theirs, &packs).await;
    // Two packs of twenty make one deck.
    assert_eq!(
        text(&mine, "#lobby .mine").await,
        "Ready: 40 cards. No commander."
    );
    begin_and_compare(&mine, &theirs, 20, 0).await;
    let library = text(&mine, "[data-pile=\"library:0\"] b").await;
    assert_eq!(library, "33");
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn four_browsers_roll_and_the_winner_names_another_player() {
    let commander = include_str!("../../deck/tests/lists/commander.txt");
    let live = serve().await;
    let browsers = [
        live.browser().await,
        live.browser_keeping("bo").await,
        live.browser_keeping("cy").await,
        live.browser_keeping("dee").await,
    ];
    let (mine, theirs) = sit_down(live.addr, &browsers[0], &browsers[1]).await;
    let link = eval(&mine, "location.href").await;
    let mut pages = vec![mine, theirs];
    for browser in &browsers[2..] {
        let page = open(browser, link.as_str().unwrap(), [1440, 800]).await;
        until(&page, PASTING).await;
        pages.push(page);
    }
    for page in &pages {
        send_lists(page, &[commander]).await;
    }
    let all = "!document.querySelector('#lobby [data-begin]').disabled && document.querySelectorAll('#lobby .seats .ready').length === 4";
    until(&pages[0], all).await;
    tap_on(&pages[0], "#lobby [data-begin]").await;
    let won = winner(&pages[0]).await;
    for (seat, page) in pages.iter().enumerate() {
        assert_eq!(winner(page).await, won);
        assert_eq!(count(page, "#opening li").await, 4);
        assert_eq!(count(page, "#hand .hc").await, 0);
        let buttons = count(page, "#opening [data-first]").await;
        assert_eq!(buttons, if seat == won { 4 } else { 0 });
        // Nothing else stands there to be used, but the log and Settings.
        let usable = "[...document.querySelectorAll('#turn, #me .stand:not([data-log], [data-settings]), .lifeB')].filter((e) => e.offsetParent).length";
        assert_eq!(number(page, usable).await, 0);
    }
    // The menu changes a name and ends the game before anyone has gone first, but nobody leaves.
    pages[0].bring_to_front().await.unwrap();
    settings(&pages[0]).await;
    assert_eq!(count(&pages[0], "#pop [data-do=leave]").await, 0);
    assert_eq!(count(&pages[0], "#pop [data-do=end]").await, 1);
    call_yourself(&pages[0], "Annie").await;
    until(&pages[1], &holds("#opening li[data-rolls=\"0\"]", "Annie")).await;
    press(&pages[0], "Escape").await;
    pages[won].bring_to_front().await.unwrap();
    let first = (won + 1) % 4;
    tap_on(&pages[won], &format!("#opening [data-first=\"{first}\"]")).await;
    for page in &pages {
        until(page, HANDS_DEALT).await;
        // Every player's life can be reached, and nothing else but the log and Settings.
        let covered = "[...document.querySelectorAll('#table .face')].filter((e) => { const r = e.getBoundingClientRect(); return !e.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)); }).length";
        until(page, STILL).await;
        assert_eq!(number(page, covered).await, 0);
    }

    // The one to go first is taken out, from their life, and the next goes first instead.
    let [next, third, last] = [1, 2, 3].map(|n| (first + n) % 4);
    let page = &pages[next];
    page.bring_to_front().await.unwrap();
    tap_on(page, &format!(".face[data-face=\"{first}\"]")).await;
    tap_on(page, "#pop [data-do=out]").await;
    until(page, &holds("#firsthand h2", "You play first")).await;
    // Another's keep neither moves nor replaces a button, so that a press on one is not lost,
    // however long the names.
    for seat in [third, last] {
        let page = &pages[seat];
        page.bring_to_front().await.unwrap();
        settings(page).await;
        let name = format!("{seat} who has a very long name indeed, and then some more of it");
        call_yourself(page, &name).await;
        press(page, "Escape").await;
    }
    for seat in [next, third] {
        let renamed = if seat == third { last } else { third };
        let said = format!("{renamed} who has");
        until(&pages[seat], &holds("#firsthand .row ul", &said)).await;
        let one_line = "new Set([...document.querySelectorAll('#firsthand li')].map((e) => e.offsetTop)).size === 1";
        until(&pages[seat], one_line).await;
    }
    for (seat, watching, button) in [
        (next, third, KEEP),
        (third, next, "#firsthand [data-mulligan]"),
    ] {
        let (page, other) = (&pages[seat], &pages[watching]);
        until(other, STILL).await;
        let place =
            format!("JSON.stringify(document.querySelector(`{button}`).getBoundingClientRect())");
        let held = format!("(window.__button = document.querySelector(`{button}`), {place})");
        let was = eval(other, &held).await;
        page.bring_to_front().await.unwrap();
        tap_on(page, KEEP).await;
        until(page, &holds("#firsthand .row", "Waiting for")).await;
        until(other, &there("#firsthand li.kept")).await;
        let same = format!("window.__button === document.querySelector(`{button}`)");
        assert_eq!(eval(other, &same).await, json!(true));
        assert_eq!(eval(other, &place).await, was);
    }

    // The last one still choosing leaves, so the game begins.
    let page = &pages[last];
    page.bring_to_front().await.unwrap();
    settings(page).await;
    tap_on(page, "#pop [data-do=leave]").await;
    tap_on(page, "#pop [data-yes]").await;
    for seat in [next, third] {
        let page = &pages[seat];
        until(page, "document.querySelectorAll('#hand .hc').length === 7").await;
        let active = format!(".seat.active[data-seat=\"{next}\"]");
        until(page, &there(&active)).await;
        until(page, &holds("#turn", "turn 1")).await;
    }
}

/// Seven cards lie in the middle, and none where a hand is held.
const HANDS_DEALT: &str = "document.querySelectorAll('#firsthand .fc').length === 7 && !document.querySelector('#hand .hc')";
const KEEP: &str = "#firsthand [data-keep]";
/// The ids of the opening hand on show.
const OPENING: &str =
    "[...document.querySelectorAll('#firsthand .fc')].map((e) => e.dataset.ids).join()";

/// Every card of the opening hand is on the screen, clear of the buttons, the words over it and the
/// players.
const FITS: &str = r##"(() => {
  const all = (q) => [...document.querySelectorAll(q)].filter((e) => e.getClientRects().length).map((e) => e.getBoundingClientRect());
  const meet = (a, b) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
  const cards = all("#firsthand .fc"), buttons = all("#firsthand button, #settings, .stand[data-log]");
  const clear = [...buttons, ...all("#firsthand h2, #table .face")];
  const on = (c) => c.left >= 0 && c.top >= 0 && c.right <= innerWidth && c.bottom <= innerHeight;
  return cards.length === 7 && buttons.length === 4 && cards.every((c) => on(c) && !clear.some((o) => meet(c, o)))
    && !buttons.some((b) => all("#table .face, #table .pile").some((o) => meet(b, o)));
})()"##;

/// The card pointed at has grown, and still leaves the buttons clear.
const GROWN_CLEAR: &str = r##"(() => {
  const grown = document.querySelector("#firsthand .fc:hover .in");
  if (!grown || document.getAnimations().some((a) => a.transitionProperty === "scale")) return false;
  const c = grown.getBoundingClientRect();
  return c.width > grown.parentElement.offsetWidth * 1.05 && [...document.querySelectorAll("#firsthand button, #settings, .stand[data-log]")]
    .every((e) => { const o = e.getBoundingClientRect(); return !(c.left < o.right && o.left < c.right && c.top < o.bottom && o.top < c.bottom); });
})()"##;

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn each_keeps_an_opening_hand_before_turn_1() {
    let commander = include_str!("../../deck/tests/lists/commander.txt");
    let live = serve().await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;
    let (mine, theirs) = sit_down(live.addr, &ann, &bo).await;
    send_lists(&mine, &[commander]).await;
    send_lists(&theirs, &[commander]).await;
    let pages = [&mine, &theirs];
    tap_on(&mine, "#lobby [data-begin]").await;
    let won = winner(&mine).await;
    until(pages[won], &there("#opening [data-first=\"0\"]")).await;
    tap_on(pages[won], "#opening [data-first=\"0\"]").await;
    for page in pages {
        until(page, HANDS_DEALT).await;
    }
    assert_eq!(count(&mine, "#turn, #me [data-mulligan]").await, 0);

    // The cards fit, and the one pointed at grows away from the buttons.
    mine.bring_to_front().await.unwrap();
    for [width, height] in [[1288, 713], [1512, 840], [1920, 1000], [1280, 1024]] {
        let screen = SetDeviceMetricsOverrideParams::new(width, height, 1.0, false);
        mine.execute(screen).await.unwrap();
        until(&mine, &format!("innerWidth === {width} && {FITS}")).await;
        for at in [1, 7] {
            point(&mine, &format!("#firsthand .fc:nth-child({at})")).await;
            until(&mine, GROWN_CLEAR).await;
        }
    }

    // Nothing else is done before the game begins.
    press(&mine, "d").await;
    until(&mine, &holds("#toast.on", "not everyone has kept")).await;

    // Two mulligans, each of seven new cards, and the second click of a double click takes none.
    let button = "#firsthand [data-mulligan]";
    for taken in 1..=2 {
        let held = eval(&mine, OPENING).await;
        tap_on(&mine, button).await;
        until(&mine, &format!("{OPENING} !== {held}")).await;
        let said = format!("{taken} mulligan");
        until(&mine, &holds("#firsthand h2", &said)).await;
    }
    let counted = "window.__sent = 0; const send = WebSocket.prototype.send; WebSocket.prototype.send = function (data) { if (!data.includes('\"pong\"')) window.__sent++; send.call(this, data); };";
    eval(&mine, counted).await;
    let at = centre(&mine, button).await;
    nth_click(&mine, at, 2).await;
    assert_eq!(number(&mine, "window.__sent").await, 0);
    tap_on(&mine, KEEP).await;
    until(&mine, &holds("#firsthand .row", "Waiting for")).await;

    // The other sees that, and the count, and no card of it.
    until(&theirs, &holds("#firsthand li.kept", "kept, 2 mulligans")).await;
    let held = eval(&mine, OPENING).await;
    for id in held.as_str().unwrap().split(',') {
        let drawn = format!("[data-ids~=\"{id}\"]");
        assert_eq!(count(&theirs, &drawn).await, 0);
    }

    // A reload in the middle comes back to the same hand and the same choice.
    mine.reload().await.unwrap();
    until(&mine, &format!("{OPENING} === {held}")).await;
    until(&mine, &holds("#firsthand .row", "Waiting for")).await;
    until(&mine, &holds("#firsthand h2", "2 mulligans")).await;

    // A mulligan after keeping: the hand is to be kept again.
    tap_on(&mine, button).await;
    until(&mine, &there(KEEP)).await;
    until(&theirs, &holds("#firsthand li", "is choosing, 3 mulligans")).await;
    tap_on(&mine, KEEP).await;
    until(&mine, &holds("#firsthand .row", "Waiting for")).await;
    assert_eq!(count(&mine, "#hand .hc").await, 0);

    theirs.bring_to_front().await.unwrap();
    // The cards travel from the middle of the table down into the hand.
    eval(&theirs, "const real = Element.prototype.animate; window.__flew = new Set(); Element.prototype.animate = function (frames, how) { if (how.id === 'fly' && this.matches('#hand .hc')) window.__flew.add(this.dataset.ids); return real.call(this, frames, how); };").await;
    tap_on(&theirs, KEEP).await;
    until(&theirs, "window.__flew.size === 7").await;
    for page in pages {
        until(page, "document.querySelectorAll('#hand .hc').length === 7").await;
        until(page, &holds("#turn", "turn 1")).await;
        assert_eq!(count(page, "#firsthand .fc").await, 0);
        assert_eq!(count(page, "[data-mulligan]").await, 0);
    }
    eval(
        &theirs,
        "import('/page/play.js').then((play) => play.mulligan())",
    )
    .await;
    until(&theirs, &holds("#toast.on", "the game has begun")).await;
}

/// Records every incoming WebSocket text frame in `window.__frames` and tracks unanswered sends.
const WATCH: &str = r#"(() => {
  const Real = WebSocket;
  window.__frames = [];
  window.__asked = 0;
  window.WebSocket = class extends Real {
    send(data) {
      // A pong is not answered, so it is not waited for.
      if (!data.includes('"pong"')) window.__asked++;
      super.send(data);
    }
    set onmessage(f) {
      super.onmessage = (e) => {
        window.__frames.push(e.data);
        f(e);
        if (['reply', 'undo_info'].includes(JSON.parse(e.data).type)) window.__asked--;
      };
    }
  };
})();"#;

async fn watched(browser: &Browser, url: impl Into<Address>) -> Page {
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(SIZE[0], SIZE[1], 1.0, false);
    page.execute(screen).await.unwrap();
    page.evaluate_on_new_document(WATCH).await.unwrap();
    visit(&page, url).await;
    until(&page, "!!document.querySelector('#me .piles')").await;
    page
}

/// Shifts all object ids up by `base` so hidden object ids cannot collide with small counts.
fn rebase_ids(state: &mut State, base: ObjectId) {
    state.objects = std::mem::take(&mut state.objects)
        .into_iter()
        .map(|(id, mut o)| {
            for link in &mut o.links {
                if let Target::Object(to) = &mut link.to {
                    *to += base;
                }
            }
            (id + base, o)
        })
        .collect();
}

/// Checks that `page` was never sent (nor drew) the name, picture, or object id of any hidden card.
async fn assert_no_leaks(page: &Page, hidden: &[(ObjectId, &str)]) {
    let frames = eval(page, "window.__frames.join('\\n')")
        .await
        .as_str()
        .unwrap()
        .to_string();
    let dom = eval(page, "document.body.innerHTML")
        .await
        .as_str()
        .unwrap()
        .to_string();
    for &(id, name) in hidden {
        assert!(
            !frames.contains(name),
            "leaked card name/picture {name} in WS frames: {frames}"
        );
        assert!(
            !dom.contains(name),
            "leaked card name/picture {name} in DOM: {dom}"
        );
        let id_str = id.to_string();
        assert!(
            !frames.contains(&id_str),
            "leaked object id {id} ({name}) in WS frames: {frames}"
        );
        assert!(
            !dom.contains(&id_str),
            "leaked object id {id} ({name}) in DOM: {dom}"
        );
    }
}

async fn type_into(page: &Page, css: &str, text: &str) {
    tap_on(page, css).await;
    for ch in text.chars() {
        let s = ch.to_string();
        let down = DispatchKeyEventParams::builder()
            .r#type(DispatchKeyEventType::RawKeyDown)
            .key(&s)
            .build()
            .unwrap();
        let ch_ev = DispatchKeyEventParams::builder()
            .r#type(DispatchKeyEventType::Char)
            .key(&s)
            .text(&s)
            .build()
            .unwrap();
        let up = DispatchKeyEventParams::builder()
            .r#type(DispatchKeyEventType::KeyUp)
            .key(&s)
            .build()
            .unwrap();
        page.execute(down).await.unwrap();
        page.execute(ch_ev).await.unwrap();
        page.execute(up).await.unwrap();
    }
    assert_eq!(
        eval(page, &format!("document.querySelector(`{css}`).value")).await,
        json!(text)
    );
}

async fn pile_count(page: &Page, zone: &str, seat: Seat) -> i64 {
    number(
        page,
        &format!("+document.querySelector('[data-pile=\"{zone}:{seat}\"] b').textContent"),
    )
    .await
}

/// Scry, surveil, mill, and searching your own library, with a second browser checked for leaks.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn scry_surveil_mill_and_search_keep_hidden_cards_from_the_other_browser() {
    let live = serve().await;
    let browser = live.browser().await;
    let other_live = serve().await;
    let other_browser = other_live.browser().await;

    let mut state = players(2);
    // Library from bottom (index 0) to top (last added):
    // bottom..top: Swamp, Sol Ring, Arcane Signet, Fumigate, Mortify, Big Score, Sundown Pass, Boros Charm
    let lib_names = [
        "Swamp",
        "Sol Ring",
        "Arcane Signet",
        "Fumigate",
        "Mortify",
        "Big Score",
        "Sundown Pass",
        "Boros Charm",
    ];
    let mut ids_by_name = BTreeMap::new();
    for name in lib_names {
        let id = add(&mut state, 0, Library, name);
        ids_by_name.insert(name, id + 100_000);
    }
    add(&mut state, 0, Battlefield, "Lotho, Corrupt Shirriff");
    add(&mut state, 1, Battlefield, "Plains");
    rebase_ids(&mut state, 100_000);

    let table = live.table(state);
    let me = watched(&browser, live.url(&table, 0)).await;
    let theirs = watched(&other_browser, live.url(&table, 1)).await;

    // 1. Scry 2 with L: top two are Boros Charm (top) and Sundown Pass (second).
    // First test Cancel leaves cards where they are.
    press(&me, "l").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 2").await;
    tap_on(&me, "#dlg [data-close]").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    settled(&me).await;

    // Now Scry 2 for real: put Boros Charm on bottom, keep Sundown Pass on top.
    press(&me, "l").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 2").await;
    tap_on(
        &me,
        "#dlg .it:has([aria-label='Boros Charm']) [data-dest='bottom']",
    )
    .await;
    tap_on(&me, "#dlg [data-ok]").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    settled(&me).await;

    // Draw 1 -> must draw Sundown Pass!
    press(&me, "d").await;
    settled(&me).await;
    until(
        &me,
        "!!document.querySelector('#hand [aria-label=\"Sundown Pass\"]')",
    )
    .await;
    until(
        &theirs,
        "+document.querySelector('[data-pile=\"library:0\"] b').textContent === 7",
    )
    .await;
    // Nothing in library or hand leaked to the second browser!
    assert_no_leaks(
        &theirs,
        &lib_names
            .iter()
            .map(|&n| (ids_by_name[n], n))
            .collect::<Vec<_>>(),
    )
    .await;

    // 2. Surveil 2 via library menu -> Look at the top 2: Big Score (top), Mortify (second).
    // Put Big Score to Grave, keep Mortify on Top.
    tap_on(&me, "[data-pile='library:0'] .img").await;
    tap_on(&me, "#pop [data-look='2']").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 2").await;
    tap_on(
        &me,
        "#dlg .it:has([aria-label='Big Score']) [data-dest='graveyard']",
    )
    .await;
    tap_on(&me, "#dlg [data-ok]").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    settled(&me).await;
    assert_eq!(pile_count(&me, "graveyard", 0).await, 1);
    until(
        &theirs,
        "+document.querySelector('[data-pile=\"graveyard:0\"] b').textContent === 1",
    )
    .await;
    // Mortify (kept on top) and the other hidden cards still never leaked!
    assert_no_leaks(
        &theirs,
        &[
            "Swamp",
            "Sol Ring",
            "Arcane Signet",
            "Fumigate",
            "Mortify",
            "Sundown Pass",
            "Boros Charm",
        ]
        .iter()
        .map(|&n| (ids_by_name[n], n))
        .collect::<Vec<_>>(),
    )
    .await;

    // 3. Mill 3 via library menu -> Look at the top 3: Mortify, Fumigate, Arcane Signet.
    tap_on(&me, "[data-pile='library:0'] .img").await;
    tap_on(&me, "#pop [data-look='3']").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 3").await;
    for name in ["Mortify", "Fumigate", "Arcane Signet"] {
        tap_on(
            &me,
            &format!("#dlg .it:has([aria-label='{name}']) [data-dest='graveyard']"),
        )
        .await;
    }
    tap_on(&me, "#dlg [data-ok]").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    settled(&me).await;
    assert_eq!(pile_count(&me, "graveyard", 0).await, 4);
    assert_eq!(pile_count(&me, "library", 0).await, 3);
    until(
        &theirs,
        "+document.querySelector('[data-pile=\"graveyard:0\"] b').textContent === 4 && +document.querySelector('[data-pile=\"library:0\"] b').textContent === 3",
    )
    .await;

    // Look at more cards than are left (5 when only 3 remain) shows those 3.
    tap_on(&me, "[data-pile='library:0'] .img").await;
    tap_on(&me, "#pop [data-look='5']").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 3").await;
    tap_on(&me, "#dlg [data-close]").await;
    until(&me, "!document.querySelector('#dlg').open").await;

    // 4. Search your library: filter by "land" (letters include l, d -> must NOT trigger hotkeys!),
    // take Swamp to hand, close with default "Shuffle when I close this" checked.
    tap_on(&me, "[data-pile='library:0'] .img").await;
    tap_on(&me, "#pop [data-lib='search']").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 3").await;
    type_into(&me, "#dlg #q", "land").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 1").await;
    tap_on(&me, "#dlg .it:has([aria-label='Swamp']) [data-take='hand']").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 0").await;
    tap_on(&me, "#dlg [data-finish]").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    settled(&me).await;
    until(
        &me,
        "!!document.querySelector('#hand [aria-label=\"Swamp\"]')",
    )
    .await;
    assert_eq!(pile_count(&me, "library", 0).await, 2);
    until(
        &theirs,
        "+document.querySelector('[data-pile=\"library:0\"] b').textContent === 2",
    )
    .await;
    // The searched-to-hand Swamp and remaining library cards (Sol Ring, Boros Charm) never leaked!
    assert_no_leaks(
        &theirs,
        &["Swamp", "Sol Ring", "Sundown Pass", "Boros Charm"]
            .iter()
            .map(|&n| (ids_by_name[n], n))
            .collect::<Vec<_>>(),
    )
    .await;
}

/// Cascade / Reveal until: second browser sees each card live before the reveal ends,
/// survives reload for the revealer, and "Play the last one" puts spells on the stack and
/// permanents on the battlefield.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn cascade_reveals_live_to_others_survives_reload_and_casts_spells_to_stack() {
    let live = serve().await;
    let browser = live.browser().await;
    let other_live = serve().await;
    let other_browser = other_live.browser().await;

    let mut state = players(2);
    // Bottom to top: Swamp (unrevealed secret), Sol Ring, Boros Charm, Plains
    let secret_id = add(&mut state, 0, Library, "Swamp") + 100_000;
    add(&mut state, 0, Library, "Sol Ring");
    add(&mut state, 0, Library, "Boros Charm");
    add(&mut state, 0, Library, "Plains");
    add(&mut state, 0, Battlefield, "Lotho, Corrupt Shirriff");
    add(&mut state, 1, Battlefield, "Mountain");
    rebase_ids(&mut state, 100_000);

    let table = live.table(state);
    let me = watched(&browser, live.url(&table, 0)).await;
    let theirs = watched(&other_browser, live.url(&table, 1)).await;

    // Start reveal -> turns over top card (Plains).
    tap_on(&me, "[data-pile='library:0'] .img").await;
    tap_on(&me, "#pop [data-lib='until']").await;
    until(
        &me,
        "!!document.querySelector('#dlg [aria-label=\"Plains\"]')",
    )
    .await;
    // Second browser sees Plains live BEFORE reveal ends!
    until(
        &theirs,
        "!!document.querySelector('#windows .win[data-kind=\"reveal\"] [aria-label=\"Plains\"]')",
    )
    .await;

    // Reveal another -> turns over Boros Charm (Instant).
    tap_on(&me, "#dlg [data-more]").await;
    until(
        &me,
        "!!document.querySelector('#dlg [aria-label=\"Boros Charm\"]')",
    )
    .await;
    // Second browser sees BOTH cards live before reveal ends!
    until(
        &theirs,
        "document.querySelectorAll('#windows .win[data-kind=\"reveal\"] .card').length === 2 && !!document.querySelector('#windows .win[data-kind=\"reveal\"] [aria-label=\"Boros Charm\"]')",
    )
    .await;
    // Unrevealed Swamp deeper in library must NOT have leaked!
    assert_no_leaks(&theirs, &[(secret_id, "Swamp")]).await;

    // Reload the revealer's page -> reveal dialog is STILL there with both cards!
    me.reload().await.unwrap();
    until(
        &me,
        "document.querySelector('#dlg').open && document.querySelectorAll('#dlg .card').length === 2",
    )
    .await;

    // "Play the last one" on Instant (Boros Charm) -> goes to the STACK!
    tap_on(&me, "#dlg [data-keep='play']").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    until(
        &me,
        "!!document.querySelector('#stack .sc[aria-label=\"Boros Charm\"]')",
    )
    .await;
    // Second browser's reveal window closes automatically and sees Boros Charm on the stack.
    until(
        &theirs,
        "!document.querySelector('#windows .win[data-kind=\"reveal\"]') && !!document.querySelector('#stack .sc[aria-label=\"Boros Charm\"]')",
    )
    .await;
    assert_eq!(pile_count(&me, "library", 0).await, 3);
    assert_no_leaks(&theirs, &[(secret_id, "Swamp")]).await;

    // Reveal again -> top card is Sol Ring (Artifact, non-spell) -> "Play the last one" puts it on the battlefield!
    tap_on(&me, "[data-pile='library:0'] .img").await;
    tap_on(&me, "#pop [data-lib='until']").await;
    until(
        &me,
        "!!document.querySelector('#dlg [aria-label=\"Sol Ring\"]')",
    )
    .await;
    tap_on(&me, "#dlg [data-keep='play']").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    until(
        &me,
        "!!document.querySelector('#me .tile[aria-label=\"Sol Ring\"]')",
    )
    .await;
    until(
        &theirs,
        "!!document.querySelector('#opps .tile[aria-label=\"Sol Ring\"]')",
    )
    .await;
}

/// Digging through graveyard and exile to every destination, face-down privacy in exile,
/// undo from browse, and opening another player's command zone.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn digging_through_graveyard_exile_and_other_command_zones_covers_every_destination() {
    let live = serve().await;
    let browser = live.browser().await;
    let other_live = serve().await;
    let other_browser = other_live.browser().await;

    let mut state = players(2);
    for name in [
        "Arcane Signet",
        "Sol Ring",
        "Big Score",
        "Mortify",
        "Fumigate",
    ] {
        add(&mut state, 0, Graveyard, name);
    }
    for name in [
        "Swamp",
        "Plains",
        "Mountain",
        "Mirror Entity",
        "Boros Charm",
    ] {
        add(&mut state, 0, Exile, name);
    }
    // A face-down card in seat 0's exile, known only to seat 0.
    let secret_exile = add(&mut state, 0, Exile, "Deadly Dispute");
    {
        let o = state.objects.get_mut(&secret_exile).unwrap();
        o.facts.insert("face_down".into(), fact(0));
        o.looks = Default::default();
        o.card_known = Known::Only([0].into());
    }
    add(&mut state, 0, Command, "Vihaan, Goldwaker");
    add(&mut state, 1, Command, "Cloud, Ex-SOLDIER");
    add(&mut state, 0, Battlefield, "Lotho, Corrupt Shirriff");
    add(&mut state, 1, Battlefield, "Nomad Outpost");
    rebase_ids(&mut state, 100_000);

    let table = live.table(state);
    let me = watched(&browser, live.url(&table, 0)).await;
    let theirs = watched(&other_browser, live.url(&table, 1)).await;

    // 1. Dig through graveyard to all 5 destinations: hand, battlefield, exile, lib top, lib bottom.
    tap_on(&me, "[data-pile='graveyard:0'] .img").await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 5").await;
    for (name, dest) in [
        ("Arcane Signet", "hand"),
        ("Sol Ring", "battlefield"),
        ("Big Score", "exile"),
        ("Mortify", "top"),
        ("Fumigate", "bottom"),
    ] {
        tap_on(
            &me,
            &format!("#dlg .it:has([aria-label='{name}']) [data-take='{dest}']"),
        )
        .await;
    }
    until(&me, "document.querySelectorAll('#dlg .card').length === 0").await;
    tap_on(&me, "#dlg [data-finish]").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    settled(&me).await;

    assert_eq!(pile_count(&me, "graveyard", 0).await, 0);
    assert_eq!(pile_count(&me, "library", 0).await, 2);
    until(
        &me,
        "!!document.querySelector('#hand [aria-label=\"Arcane Signet\"]')",
    )
    .await;
    until(
        &me,
        "!!document.querySelector('#me .tile[aria-label=\"Sol Ring\"]')",
    )
    .await;
    // Top of library is Mortify: drawing gets Mortify, leaving Fumigate on bottom.
    press(&me, "d").await;
    settled(&me).await;
    until(
        &me,
        "!!document.querySelector('#hand [aria-label=\"Mortify\"]')",
    )
    .await;

    // 2. Dig through exile to all 5 destinations: hand, battlefield, graveyard, lib top, lib bottom.
    // Also verify Undo in exile returns Big Score to graveyard!
    tap_on(&me, "[data-pile='exile:0'] .img").await;
    // 5 original + 1 face-down + Big Score = 7 cards.
    until(&me, "document.querySelectorAll('#dlg .card').length === 7").await;
    // Owner sees their own face-down card's name.
    assert_eq!(
        count(&me, "#dlg .card[aria-label='Deadly Dispute']").await,
        1
    );
    // Undo on Big Score puts it back in graveyard!
    until(
        &me,
        "!document.querySelector('#dlg .it:has([aria-label=\"Big Score\"]) [data-undo-card]').disabled",
    )
    .await;
    tap_on(
        &me,
        "#dlg .it:has([aria-label='Big Score']) [data-undo-card]",
    )
    .await;
    until(&me, "document.querySelectorAll('#dlg .card').length === 6").await;
    assert_eq!(pile_count(&me, "graveyard", 0).await, 1);

    for (name, dest) in [
        ("Swamp", "hand"),
        ("Mirror Entity", "battlefield"),
        ("Plains", "graveyard"),
        ("Mountain", "top"),
        ("Boros Charm", "bottom"),
    ] {
        tap_on(
            &me,
            &format!("#dlg .it:has([aria-label='{name}']) [data-take='{dest}']"),
        )
        .await;
    }
    until(&me, "document.querySelectorAll('#dlg .card').length === 1").await;
    tap_on(&me, "#dlg [data-finish]").await;
    until(&me, "!document.querySelector('#dlg').open").await;
    settled(&me).await;

    assert_eq!(pile_count(&me, "graveyard", 0).await, 2);
    assert_eq!(pile_count(&me, "exile", 0).await, 1);
    until(
        &me,
        "!!document.querySelector('#hand [aria-label=\"Swamp\"]')",
    )
    .await;
    until(
        &me,
        "!!document.querySelector('#me .tile[aria-label=\"Mirror Entity\"]')",
    )
    .await;

    // 3. Second browser opens seat 0's exile -> sees face-down card as a back (.b), ZERO leak!
    tap_on(&theirs, "[data-pile='exile:0'] .img").await;
    until(
        &theirs,
        "document.querySelectorAll('#dlg .card .b').length === 1",
    )
    .await;
    tap_on(&theirs, "#dlg [data-finish]").await;
    until(&theirs, "!document.querySelector('#dlg').open").await;
    // In exile (an open zone), the object id is visible for the card back, but its card name,
    // picture, and card id must never be sent or drawn.
    let frames = eval(&theirs, "window.__frames.join('\\n')")
        .await
        .as_str()
        .unwrap()
        .to_string();
    let dom = eval(&theirs, "document.body.innerHTML")
        .await
        .as_str()
        .unwrap()
        .to_string();
    assert!(!frames.contains("Deadly Dispute"), "{frames}");
    assert!(!dom.contains("Deadly Dispute"), "{dom}");

    // 4. Clicking another player's command zone opens it; clicking your own casts rather than
    // opening the browser.
    tap_on(&me, "[data-pile='command:0'] .img").await;
    assert_eq!(
        eval(&me, "document.querySelector('#dlg').open").await,
        json!(false)
    );
    tap_on(&me, "[data-pile='command:1'] .img").await;
    until(
        &me,
        "!!document.querySelector('#dlg [aria-label=\"Cloud, Ex-SOLDIER\"]')",
    )
    .await;
    tap_on(&me, "#dlg [data-finish]").await;
}

/// Showing cards to one player or everyone at a 3-player table, reopening known cards after
/// closing, and searching a library shown to you (taking a card and shuffling).
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn showing_opens_live_for_recipients_alone_and_lets_them_search_a_shown_library() {
    let live = serve().await;
    let b0 = live.browser().await;
    let l1 = serve().await;
    let b1 = l1.browser().await;
    let l2 = serve().await;
    let b2 = l2.browser().await;

    let mut state = players(3);
    let hand_a = add(&mut state, 0, Hand, "Boros Charm") + 100_000;
    let hand_b = add(&mut state, 0, Hand, "Deadly Dispute") + 100_000;
    let lib_a = add(&mut state, 0, Library, "Sol Ring") + 100_000;
    let lib_b = add(&mut state, 0, Library, "Arcane Signet") + 100_000;
    let lib_c = add(&mut state, 0, Library, "Swamp") + 100_000;
    add(&mut state, 0, Battlefield, "Lotho, Corrupt Shirriff");
    add(&mut state, 1, Battlefield, "Plains");
    add(&mut state, 2, Battlefield, "Mountain");
    rebase_ids(&mut state, 100_000);

    let table = live.table(state);
    let ann = watched(&b0, live.url(&table, 0)).await;
    let cloud = watched(&b1, live.url(&table, 1)).await;
    let sauron = watched(&b2, live.url(&table, 2)).await;

    // 1. Ann shows ONE card in hand (Boros Charm) to Cloud (seat 1) ONLY.
    let charm = reach(&ann, "Boros Charm").await;
    click_with(&ann, charm, 0).await;
    tap_on(&ann, "#bar [data-do='show']").await;
    tap_on(&ann, "#pop [data-show-cards='1']").await;
    settled(&ann).await;

    // Cloud's window opens live without reload; Sauron gets no window and ZERO leak!
    until(
        &cloud,
        "!!document.querySelector('#windows .win[data-kind=\"cards\"] [aria-label=\"Boros Charm\"]')",
    )
    .await;
    assert_eq!(count(&sauron, "#windows .win").await, 0);
    assert_no_leaks(
        &sauron,
        &[
            (hand_a, "Boros Charm"),
            (hand_b, "Deadly Dispute"),
            (lib_a, "Sol Ring"),
            (lib_b, "Arcane Signet"),
            (lib_c, "Swamp"),
        ],
    )
    .await;
    // Cloud was only shown Boros Charm, NOT Deadly Dispute!
    assert_no_leaks(&cloud, &[(hand_b, "Deadly Dispute")]).await;

    // Cloud closes their window; clicking Ann's hand reopens what Cloud still knows there.
    tap_on(&cloud, "#windows .win [data-close-win]").await;
    until(
        &cloud,
        "document.querySelectorAll('#windows .win').length === 0",
    )
    .await;
    tap_on(&cloud, "[data-hand='0']").await;
    until(
        &cloud,
        "!!document.querySelector('#windows .win[data-kind=\"hand\"] [aria-label=\"Boros Charm\"]')",
    )
    .await;
    tap_on(&cloud, "#windows .win [data-close-win]").await;

    // Sauron knows nothing in Ann's hand -> clicking Ann's hand gives the hint.
    tap_on(&sauron, "[data-hand='0']").await;
    until(
        &sauron,
        "document.querySelector('#toast.on')?.textContent === 'Only Ann can see those.'",
    )
    .await;

    // 2. Ann shows her whole library to Cloud ONLY -> Cloud searches it, takes cards, and shuffles!
    tap_on(&ann, "[data-pile='library:0'] .img").await;
    tap_on(&ann, "#pop [data-show-lib='1']").await;
    settled(&ann).await;
    until(
        &cloud,
        "document.querySelectorAll('#windows .win[data-kind=\"library\"] .card').length === 3",
    )
    .await;
    // Sauron still has NO window and ZERO leak of Ann's library!
    assert_eq!(count(&sauron, "#windows .win").await, 0);
    assert_no_leaks(
        &sauron,
        &[
            (lib_a, "Sol Ring"),
            (lib_b, "Arcane Signet"),
            (lib_c, "Swamp"),
        ],
    )
    .await;

    // Cloud closes WITHOUT shuffling, then clicks Ann's library -> reopens the known cards!
    tap_on(
        &cloud,
        "#windows .win[data-kind='library'] [data-close-win]",
    )
    .await;
    until(
        &cloud,
        "document.querySelectorAll('#windows .win').length === 0",
    )
    .await;
    tap_on(&cloud, "[data-pile='library:0'] .img").await;
    until(
        &cloud,
        "document.querySelectorAll('#windows .win[data-kind=\"library\"] .card').length === 3",
    )
    .await;

    // Cloud filters Ann's library, plays Sol Ring onto Cloud's board, sends Arcane Signet to Ann's
    // graveyard, checks "Shuffle when I close this", and closes!
    type_into(&cloud, "#windows .win .filter", "artifact").await;
    until(
        &cloud,
        "document.querySelectorAll('#windows .win .card').length === 2",
    )
    .await;
    tap_on(
        &cloud,
        "#windows .win .it:has([aria-label='Sol Ring']) [data-take='battlefield']",
    )
    .await;
    tap_on(
        &cloud,
        "#windows .win .it:has([aria-label='Arcane Signet']) [data-take='graveyard']",
    )
    .await;
    tap_on(&cloud, "#windows .win [data-shuf]").await;
    tap_on(&cloud, "#windows .win [data-close-win]").await;
    settled(&cloud).await;

    // Sol Ring is on Cloud's board; Arcane Signet is in Ann's graveyard; Ann's library has 1 card.
    until(
        &cloud,
        "!!document.querySelector('#me .tile[aria-label=\"Sol Ring\"]')",
    )
    .await;
    until(
        &ann,
        "!!document.querySelector('#opps .tile[aria-label=\"Sol Ring\"]')",
    )
    .await;
    until(
        &ann,
        "+document.querySelector('[data-pile=\"graveyard:0\"] b').textContent === 1 && +document.querySelector('[data-pile=\"library:0\"] b').textContent === 1",
    )
    .await;
    // After shuffling, Cloud no longer knows Ann's remaining library card (Swamp).
    tap_on(&cloud, "[data-pile='library:0'] .img").await;
    until(
        &cloud,
        "document.querySelector('#toast.on')?.textContent === 'Only Ann can see those.'",
    )
    .await;
    // Sauron NEVER saw Swamp!
    assert_no_leaks(&sauron, &[(lib_c, "Swamp")]).await;

    // 3. Ann shows her whole hand to Everyone -> opens live for BOTH Cloud and Sauron;
    // closing Cloud's window leaves Sauron's open and lets Cloud keep playing!
    let dispute = reach(&ann, "Deadly Dispute").await;
    click_with(&ann, dispute, 0).await;
    tap_on(&ann, "#bar [data-do='show']").await;
    tap_on(&ann, "#pop [data-show-hand='all']").await;
    settled(&ann).await;
    for viewer in [&cloud, &sauron] {
        until(
            viewer,
            "document.querySelectorAll('#windows .win[data-kind=\"hand\"] .card').length === 2",
        )
        .await;
    }
    tap_on(&cloud, "#windows .win[data-kind='hand'] [data-close-win]").await;
    until(
        &cloud,
        "document.querySelectorAll('#windows .win').length === 0",
    )
    .await;
    // Sauron's window is still open!
    assert_eq!(
        count(&sauron, "#windows .win[data-kind='hand'] .card").await,
        2
    );
    // Sauron can still tap a card on the table while the shown window is open!
    click_with(&sauron, centre(&sauron, &card("Mountain")).await, SHIFT).await;
    settled(&sauron).await;
    until(
        &sauron,
        "!!document.querySelector('#me .tile.tapped[aria-label=\"Mountain\"]')",
    )
    .await;
}

// ---- counters, markers, tokens, life and dice ----

async fn right_click(page: &Page, css: &str) {
    until(page, &there(css)).await;
    let at = centre(page, css).await;
    for kind in [
        DispatchMouseEventType::MousePressed,
        DispatchMouseEventType::MouseReleased,
    ] {
        let mouse = DispatchMouseEventParams::builder()
            .r#type(kind)
            .x(at.x)
            .y(at.y)
            .button(MouseButton::Right)
            .click_count(1);
        page.execute(mouse.build().unwrap()).await.unwrap();
    }
}

/// Clicks in the open menu or dialog, and waits for the server's answer.
async fn does(page: &Page, css: &str) {
    tap_on(page, css).await;
    settled(page).await;
}

async fn says(page: &Page, css: &str, words: &str) {
    let text = shown(css);
    until(page, &format!("{text}.includes({})", json!(words))).await;
}

const LANNERY: &str = "Captain Lannery Storm";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_card_menu_stays_open_for_counters_and_effects_until_end_of_turn_go() {
    let live = serve().await;
    let browser = live.browser().await;
    let (mine, theirs) = pair(&live, &browser, dealt(2, false), 1).await;
    let (own, other) = (card(LANNERY), on(0, LANNERY));

    right_click(&mine, &own).await;
    let step = |what: &str| format!("#pop [data-do=\"{what}\"][data-v=\"1\"]");
    let counter = |name: &str| format!("{}[data-name=\"{name}\"]", step("counter"));
    for name in ["+1/+1", "+1/+1", "loyalty"] {
        does(&mine, &counter(name)).await;
    }
    type_into(&mine, "#pop #counter", "quest").await;
    does(&mine, "#pop [data-do=\"named\"]").await;
    does(&mine, &counter("quest")).await;
    for what in ["power", "toughness", "damage"] {
        does(&mine, &step(what)).await;
    }
    does(&mine, "#pop [data-v=\"Trample\"]").await;
    does(&mine, "#pop #last").await;
    does(&mine, "#pop [data-v=\"Vigilance\"]").await;
    assert_eq!(
        eval(&mine, "document.querySelector('#pop').hidden").await,
        json!(false)
    );

    let has = |tip: &str| there(&format!("{other} [data-tip=\"{tip}\"]"));
    for tip in [
        "2 +1/+1 counters",
        "1 loyalty counter",
        "2 quest counters",
        "Trample",
        "Vigilance",
    ] {
        until(&theirs, &has(tip)).await;
    }
    // Printed 2/2, two +1/+1 counters, +1/+1 for the turn and one damage.
    says(&theirs, &format!("{other} .pt"), "5/4").await;

    // A note, and power and toughness set by hand, then the latter cleared.
    type_into(&mine, "#pop #note", "goaded").await;
    type_into(&mine, "#pop #pt", "7/7").await;
    does(&mine, "#pop [data-do=\"write\"]").await;
    says(&theirs, &format!("{other} .note"), "goaded").await;
    says(&theirs, &format!("{other} .pt"), "10/9").await;
    press(&mine, "Escape").await;

    // More, in the short menu, opens it too. The mouse first leaves the hand, which is open under
    // where the menu was.
    let away = Point { x: 2.0, y: 2.0 };
    mouse(&mine, DispatchMouseEventType::MouseMoved, away, false, 0).await;
    until(&mine, HAND_STILL).await;
    tap_on(&mine, &own).await;
    does(&mine, "#bar [data-do=\"more\"]").await;
    until(&mine, &there("#pop [data-do=\"write\"]")).await;
    press(&mine, "Escape").await;

    press(&mine, "n").await;
    until(&theirs, &gone(&format!("{other} [data-tip=\"Trample\"]"))).await;
    for tip in [
        "2 +1/+1 counters",
        "1 loyalty counter",
        "2 quest counters",
        "Vigilance",
    ] {
        until(&theirs, &has(tip)).await;
    }
    // The set 7/7 and the counters stay; the turn's +1/+1 and the damage are gone.
    says(&theirs, &format!("{other} .pt"), "9/9").await;
    assert_eq!(count(&theirs, &format!("{other} .pt s")).await, 0);
}

/// The mana symbols and damage marks that something else covers.
const COVERED: &str = r#"[...document.querySelectorAll('.mana i, .dmg')].filter((e) => {
  const r = e.getBoundingClientRect();
  return !e.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
}).length"#;

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_card_with_no_power_and_toughness_shows_what_it_is_given() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    for name in ["Buster Sword", "Swamp", LANNERY] {
        add(&mut state, 0, Battlefield, name);
    }
    add(&mut state, 1, Battlefield, "Sol Ring");
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    let [sword, swamp, creature] = ["Buster Sword", "Swamp", LANNERY].map(|name| on(0, name));
    let step = |what: &str, by: i32| format!("#pop [data-do=\"{what}\"][data-v=\"{by}\"]");
    let counter = |name: &str| format!("{}[data-name=\"{name}\"]", step("counter", 1));
    until(&theirs, &there(&creature)).await;
    says(&theirs, &format!("{creature} .pt"), "2/2").await;

    for card in [&sword, &swamp, &creature] {
        card_menu(&mine, card).await;
        for what in ["power", "toughness", "toughness", "damage"] {
            does(&mine, &step(what, 1)).await;
        }
        does(&mine, &counter("+1/+1")).await;
        press(&mine, "Escape").await;
    }
    let away = Point { x: 2.0, y: 2.0 };
    mouse(&mine, DispatchMouseEventType::MouseMoved, away, false, 0).await;
    until(&mine, HAND_STILL).await;
    for page in [&mine, &theirs] {
        for card in [&sword, &swamp] {
            says(page, &format!("{card} .pt"), "+2/+3").await;
            says(page, &format!("{card} .dmg"), "1").await;
        }
        says(page, &format!("{creature} .pt"), "4/4").await;
        assert_eq!(count(page, &format!("{creature} .pt s")).await, 1);
        assert_eq!(count(page, &format!("{creature} .dmg")).await, 0);
        assert_eq!(count(page, &format!("{swamp} .mana i")).await, 1);
        assert_eq!(eval(page, COVERED).await, json!(0));
    }
    for (part, said) in [
        (
            ".pt",
            "+2 power, +3 toughness\nGiven to it. It has none of its own",
        ),
        (".dmg", "1 damage this turn"),
        (".mana i", "Makes black mana"),
    ] {
        let found = meaning(&theirs, &format!("{swamp} {part}")).await;
        assert_eq!(found, said, "{part}");
    }

    // The turn's changes and damage end with it, and the counter stays.
    press(&mine, "n").await;
    for card in [&sword, &swamp] {
        says(&theirs, &format!("{card} .pt"), "+1/+1").await;
        assert_eq!(count(&theirs, &format!("{card} .dmg")).await, 0);
    }

    // At +0/+0 nothing shows; a change that differs in sign does.
    card_menu(&mine, &swamp).await;
    does(&mine, &counter("−1/−1")).await;
    until(&theirs, &gone(&format!("{swamp} .pt"))).await;
    does(&mine, &step("power", 1)).await;
    does(&mine, &step("toughness", -1)).await;
    says(&theirs, &format!("{swamp} .pt"), "+1/−1").await;
    press(&mine, "Escape").await;

    // Set by hand, it has the usual box with everything counted in.
    card_menu(&mine, &sword).await;
    does(&mine, &step("power", 1)).await;
    does(&mine, &step("damage", 1)).await;
    type_into(&mine, "#pop #pt", "3/3").await;
    does(&mine, "#pop [data-do=\"write\"]").await;
    // The set 3/3, the +1/+1 counter and +1/+0 for the turn, with one damage.
    says(&theirs, &format!("{sword} .pt"), "5/3").await;
    assert_eq!(count(&theirs, &format!("{sword} .pt")).await, 1);
    assert_eq!(count(&theirs, &format!("{sword} .pt s")).await, 1);
    assert_eq!(count(&theirs, &format!("{sword} .dmg")).await, 0);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_life_menu_changes_life_counters_commander_damage_and_who_is_in() {
    let live = serve().await;
    let browser = live.browser().await;
    let (mine, theirs) = pair(&live, &browser, dealt(2, false), 1).await;
    let face = ".seat[data-seat=\"1\"] .face";
    let life = ".seat[data-seat=\"1\"] .lifeN";
    let by = ".seat[data-seat=\"1\"] .cmdr";

    tap_on(&mine, face).await;
    does(&mine, "#pop [data-do=\"life\"][data-v=\"-5\"]").await;
    let up = |name: &str| format!("#pop [data-do=\"counter\"][data-name=\"{name}\"][data-v=\"1\"]");
    for name in ["energy", "energy", "poison"] {
        does(&mine, &up(name)).await;
    }
    type_into(&mine, "#pop #counter", "experience").await;
    does(&mine, "#pop [data-do=\"named\"]").await;
    does(&mine, "#pop [data-do=\"damage\"][data-v=\"5\"]").await;
    type_into(&mine, "#pop #by", "-2").await;
    does(&mine, "#pop [data-do=\"by\"]").await;
    // From 26: 5, 5 from a commander, and 2.
    says(&theirs, life, "14").await;
    for words in ["energy 2", "experience 1", "☠ 1", "5"] {
        says(&theirs, by, words).await;
    }

    let board = ".seat[data-seat=\"1\"] .tile";
    let cards = count(&theirs, board).await;
    does(&mine, "#pop [data-do=\"out\"]").await;
    until(&theirs, &there(".seat.out[data-seat=\"1\"]")).await;
    until(&theirs, &gone(board)).await;
    tap_on(&mine, face).await;
    does(&mine, "#pop [data-do=\"back\"]").await;
    until(&theirs, &gone(".seat.out")).await;
    until(
        &theirs,
        &format!("document.querySelectorAll(`{board}`).length === {cards}"),
    )
    .await;

    // The − beside a portrait.
    does(&mine, "[data-quick=\"1:-1\"]").await;
    says(&theirs, life, "13").await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn tokens_of_the_deck_and_by_name_and_emblems_show_in_both_browsers() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = dealt(2, false);
    let listed = json!([{
        "id": "angel",
        "looks": { "name": "Angel", "types": ["Creature"], "power": "4", "toughness": "4", "abilities": ["Flying"] },
        "pictures": { "art": "/pictures/angel.jpg", "image": "/pictures/full/angel.jpg" },
    }]);
    let list = Fact {
        value: listed,
        known: Known::Only([0].into()),
    };
    let facts = &mut state.players.get_mut(&0).unwrap().facts;
    facts.insert("tokens".into(), list);
    let (mine, theirs) = pair(&live, &browser, state, 1).await;

    tap_on(&mine, "#make").await;
    tap_on(&mine, "#many [data-n=\"3\"]").await;
    does(&mine, "#tokens [data-token=\"angel\"]").await;
    let angel = on(0, "Angel");
    says(&theirs, &format!("{angel} .qty"), "×3").await;
    says(&theirs, &format!("{angel} .pt"), "4/4").await;
    until(&theirs, &there(&format!("{angel} [data-tip=\"Flying\"]"))).await;
    let art =
        format!("document.querySelector(`{angel} .art`).style.backgroundImage.includes('angel')");
    until(&theirs, &art).await;

    press(&mine, "k").await;
    type_into(&mine, "#tokens #other", "Zombie").await;
    does(&mine, "#tokens [data-other]").await;
    until(&theirs, &there(&on(0, "Zombie"))).await;

    let command = "[data-pile=\"command:0\"]";
    let picture = format!("document.querySelector(`{command} .img`).style.backgroundImage");
    let commander = eval(&theirs, &picture).await;
    press(&mine, "k").await;
    type_into(&mine, "#tokens #emblem", "Elspeth").await;
    type_into(&mine, "#tokens #text", "Creatures get +2/+2").await;
    does(&mine, "#tokens [data-emblem]").await;
    says(&theirs, &format!("{command} b"), "2").await;
    assert_eq!(eval(&theirs, &picture).await, commander);
    theirs.bring_to_front().await.unwrap();
    let read = close_up(&theirs, command, "Emblem").await;
    assert!(read.contains("Elspeth. Creatures get +2/+2"), "{read}");

    // The deck's list is its own player's alone.
    press(&theirs, "k").await;
    until(&theirs, &there("#tokens [data-other]")).await;
    assert_eq!(count(&theirs, "#tokens [data-token]").await, 0);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_die_a_coin_and_a_random_card_are_seen_by_all_until_the_next_turn() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = dealt(2, false);
    rebase_ids(&mut state, 100_000);
    // The hand's cards get names of their own, as a deck across the table may hold the same ones.
    let mut hidden = Vec::new();
    for (id, o) in &mut state.objects {
        if o.zone == Hand && o.owner == 0 {
            let name = format!("Unheard of {}", hidden.len());
            o.looks.name = name.clone();
            o.card = Some(record::Card {
                id: name.clone(),
                name: name.clone(),
            });
            let pictures = json!({ "art": name, "image": name });
            o.facts.insert("pictures".into(), fact(pictures));
            hidden.push((*id, name));
        }
    }
    let (mine, theirs) = pair(&live, &browser, state, 1).await;

    tap_on(&mine, "#chance").await;
    does(&mine, "#pop [data-do=\"die\"]").await;
    says(&mine, "#result", "You rolled").await;
    says(&theirs, "#result", "on a 20-sided die").await;
    tap_on(&mine, "#chance").await;
    does(&mine, "#pop [data-do=\"coin\"]").await;
    says(&theirs, "#result", "flipped a coin").await;
    tap_on(&mine, "#chance").await;
    does(
        &mine,
        "#pop [data-do=\"random\"][data-seat=\"0\"][data-zone=\"hand\"]",
    )
    .await;
    says(&mine, "#result", "at random from your hand").await;
    says(&theirs, "#result", "at random from their hand: a card").await;
    let heard = eval(&theirs, "window.__heard + document.body.innerHTML").await;
    let heard = heard.as_str().unwrap();
    for (id, name) in &hidden {
        assert!(!heard.contains(name.as_str()), "{name}");
        assert!(!heard.contains(&id.to_string()), "{id}");
    }

    press(&mine, "n").await;
    for page in [&mine, &theirs] {
        until(page, "document.querySelector('#result').hidden").await;
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn at_four_seats_a_card_is_given_to_a_chosen_player_and_taken_back() {
    let live = serve().await;
    let browser = live.browser().await;
    let (mine, theirs) = pair(&live, &browser, dealt(4, false), 2).await;

    right_click(&mine, &card("Sol Ring")).await;
    tap_on(&mine, "#pop [data-do=\"give\"]").await;
    choose(&mine, "Sauron").await;
    settled(&mine).await;
    until(&theirs, &there(&on(2, "Sol Ring"))).await;

    right_click(&mine, &on(2, "Sol Ring")).await;
    until(&mine, &there("#pop [data-do=\"take\"]")).await;
    assert_eq!(count(&mine, "#pop [data-do=\"give\"]").await, 0);
    does(&mine, "#pop [data-do=\"take\"]").await;
    until(&theirs, &there(&on(0, "Sol Ring"))).await;
}

const GOBLIN: &str = "0c7f299e-4774-4e8b-bb0e-db27d57d2621";

/// Opens a card's menu and waits for what its Undo would do: the menu is drawn again when that is
/// heard, and a click that straddles the redraw is lost.
async fn card_menu(page: &Page, css: &str) {
    right_click(page, css).await;
    settled(page).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn signed_counters_change_the_numbers_and_creature_types_show_as_words() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    for _ in 0..2 {
        add(&mut state, 0, Battlefield, GOBLIN);
    }
    add(&mut state, 1, Battlefield, "Sol Ring");
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    let goblin = on(0, "Goblin");
    until(&theirs, &there(&goblin)).await;
    assert_eq!(count(&theirs, &goblin).await, 1, "two alike share a pile");

    // One +1/+0 counter: its token leaves the pile and shows 2/1 to both.
    card_menu(&mine, &goblin).await;
    let usual =
        |name: &str| format!("#pop [data-do=\"counter\"][data-v=\"1\"][data-name=\"{name}\"]");
    until(&mine, &there(&usual("+0/+1"))).await;
    does(&mine, &usual("+1/+0")).await;
    let pumped = format!("{goblin}:has([data-tip=\"1 +1/+0 counter\"]) .pt");
    for page in [&mine, &theirs] {
        says(page, &pumped, "2/1").await;
    }
    assert_eq!(count(&theirs, &goblin).await, 2);

    let undo = "#pop [data-do=\"undo\"]:not([disabled])";
    until(&mine, &there(undo)).await;
    does(&mine, undo).await;
    for page in [&mine, &theirs] {
        until(page, &gone(&pumped)).await;
        says(page, &format!("{goblin} .pt"), "1/1").await;
    }
    assert_eq!(count(&theirs, &goblin).await, 1);

    // One of the two becomes a Knight, not kept after this turn: that alone splits the pile.
    let knight = format!("{goblin}:has(.types)");
    card_menu(&mine, &goblin).await;
    type_into(&mine, "#pop #type", "Knight").await;
    does(&mine, "#pop [data-do=\"typed\"]").await;
    says(&theirs, &format!("{knight} .types"), "Knight").await;
    assert_eq!(count(&theirs, &knight).await, 1);
    assert_eq!(count(&theirs, &goblin).await, 2);
    press(&mine, "Escape").await;
    close_up(&mine, &format!("{knight} h6"), "Creature types: Knight").await;

    press(&mine, "n").await;
    says(&theirs, "#turn small", "turn 8").await;
    says(&theirs, &format!("{knight} .types"), "Knight").await;

    card_menu(&mine, &knight).await;
    until(&mine, &there("#pop [data-do=\"untype\"]")).await;
    does(&mine, "#pop [data-do=\"untype\"]").await;
    until(&theirs, &gone(&knight)).await;
    assert_eq!(count(&theirs, &goblin).await, 1);

    // Undo puts it back.
    until(&mine, &there(undo)).await;
    does(&mine, undo).await;
    says(&theirs, &format!("{knight} .types"), "Knight").await;
    press(&mine, "Escape").await;

    // Typed with a hyphen, it is the usual counter.
    card_menu(&mine, &format!("{goblin}:not(:has(.types))")).await;
    does(&mine, &usual("−1/−1")).await;
    type_into(&mine, "#pop #counter", "-1/-1").await;
    does(&mine, "#pop [data-do=\"named\"]").await;
    let shrunk = format!("{goblin}:has([data-tip=\"2 −1/−1 counters\"]) .pt");
    says(&theirs, &shrunk, "-1/-1").await;

    // Any signed pair counts, mixed and of several digits; a name without both signs does not.
    for (typed, kept) in [("+12/-1", "+12/−1"), ("1/1", "1/1")] {
        type_into(&mine, "#pop #counter", typed).await;
        does(&mine, "#pop [data-do=\"named\"]").await;
        let has = format!("{goblin}:has([data-tip=\"1 {kept} counter\"])");
        until(&theirs, &there(&has)).await;
        says(&theirs, &format!("{has} .pt"), "11/-2").await;
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn abilities_and_effects_are_given_by_name_and_show_as_words() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    for _ in 0..2 {
        add(&mut state, 0, Battlefield, GOBLIN);
        add(&mut state, 0, Battlefield, "Plains");
    }
    add(&mut state, 1, Battlefield, "Sol Ring");
    let (mine, theirs) = pair(&live, &browser, state, 1).await;
    let goblin = on(0, "Goblin");
    let words = format!("{goblin}:has(.effects)");
    let line = format!("{words} .effects");
    let brief = format!("{line} .brief");
    let undo = "#pop [data-do=\"undo\"]:not([disabled])";
    let chip = "#pop [data-do=\"unmark\"]";
    let give = async |name: &str| {
        type_into(&mine, "#pop #effect", name).await;
        does(&mine, "#pop [data-do=\"effect\"]").await;
    };
    until(&theirs, &there(&goblin)).await;
    assert_eq!(count(&theirs, &goblin).await, 1, "two alike share a pile");

    // Until end of turn: words on one of the two, outlined, for both players.
    card_menu(&mine, &goblin).await;
    give("  Protection from red  ").await;
    for page in [&mine, &theirs] {
        says(page, &line, "Protection from red").await;
        until(page, &there(&brief)).await;
        assert_eq!(count(page, &goblin).await, 2, "they differ in it");
    }
    assert_eq!(count(&theirs, &words).await, 1);
    let tip = format!("document.querySelector(`{line}`).dataset.tip2");
    assert_eq!(
        eval(&theirs, &tip).await,
        json!("Protection from red: until end of turn")
    );

    // Undo takes it off.
    until(&mine, &there(undo)).await;
    does(&mine, undo).await;
    until(&theirs, &gone(&words)).await;
    assert_eq!(count(&theirs, &goblin).await, 1);
    press(&mine, "Escape").await;

    card_menu(&mine, &goblin).await;
    give("Protection from red").await;
    says(&theirs, &line, "Protection from red").await;
    press(&mine, "Escape").await;
    press(&mine, "n").await;
    says(&theirs, "#turn small", "turn 8").await;
    for page in [&mine, &theirs] {
        until(page, &gone(&words)).await;
        assert_eq!(count(page, &goblin).await, 1);
    }

    // Kept, beside one that ends: only that one is outlined, and the other outlasts the turn.
    card_menu(&mine, &goblin).await;
    does(&mine, "#pop #last").await;
    give("Protection from red").await;
    says(&theirs, &line, "Protection from red").await;
    does(&mine, "#pop #last").await;
    give("<img src=x onerror=alert(1)>").await;
    says(&theirs, &line, "<img src=x onerror=alert(1)>").await;
    assert_eq!(count(&theirs, &brief).await, 1);
    assert_eq!(count(&theirs, ".effects img, #pop img").await, 0);
    assert_eq!(count(&mine, chip).await, 2);
    press(&mine, "Escape").await;
    press(&theirs, "n").await;
    says(&theirs, "#turn small", "turn 9").await;
    until(&theirs, &gone(&brief)).await;
    says(&theirs, &line, "Protection from red").await;

    // A name with a picture is that one, whatever its capitals, and no word.
    card_menu(&mine, &words).await;
    give("fLYING").await;
    let flying = format!("{words} .ic[data-tip=\"Flying\"] svg");
    until(&theirs, &there(&flying)).await;
    until(
        &mine,
        &there("#pop [data-do=\"mark\"][data-v=\"Flying\"].on"),
    )
    .await;
    assert_eq!(count(&mine, chip).await, 1);

    // In other capitals it is the same one, in the wording first given; a click takes it off.
    give("protection from RED").await;
    until(&theirs, &there(&brief)).await;
    says(&theirs, &line, "Protection from red").await;
    assert_eq!(count(&mine, chip).await, 1);
    does(&mine, chip).await;
    until(&theirs, &gone(&words)).await;
    press(&mine, "Escape").await;

    // Two lands that differ in it leave their pile.
    let plains = on(0, "Plains");
    assert_eq!(count(&theirs, &plains).await, 1);
    card_menu(&mine, &plains).await;
    give("Shroud").await;
    until(&theirs, &there(&format!("{plains} .effects"))).await;
    assert_eq!(count(&theirs, &plains).await, 2);
    press(&mine, "Escape").await;

    // Picked together, one Add gives it to both.
    let bare = format!("{plains}:not(:has(.effects))");
    let named = format!("{plains}:has(.effects)");
    click_with(&mine, centre(&mine, &bare).await, META).await;
    click_with(&mine, centre(&mine, &named).await, META).await;
    card_menu(&mine, &named).await;
    give("Exalted").await;
    until(
        &theirs,
        &format!("[...document.querySelectorAll(`{plains} .effects`)].filter((e) => e.textContent.includes('Exalted')).reduce((n, e) => n + Number(e.closest('.tile').querySelector('.qty')?.textContent.slice(1) ?? 1), 0) === 2"),
    )
    .await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_token_dragged_onto_its_twin_joins_it_only_with_the_same_types() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = players(2);
    let spots = [
        ([0.2, 0.4], Some(json!({ "knight": "Knight" }))),
        ([0.5, 0.4], Some(json!({ "knight": "KNIGHT" }))),
        ([0.8, 0.4], None),
    ];
    let [knight, twin, plain] = spots.map(|(at, types)| {
        let id = add(&mut state, 0, Battlefield, GOBLIN);
        let facts = &mut state.objects.get_mut(&id).unwrap().facts;
        facts.insert("position".into(), fact(json!(at)));
        if let Some(types) = types {
            facts.insert("creature_types".into(), fact(types));
        }
        id
    });
    let table = live.table(state);
    let page = listening(&browser, live.url(&table, 0)).await;
    let tile = |id: ObjectId| format!("#me .tile[data-ids=\"{id}\"]");
    let typed = "#me .tile:has(.types)";
    // A little off the middle of what it is let go on, so that only joining puts it there exactly.
    let onto = async |from: ObjectId, to: &str| {
        let (from, to) = (centre(&page, &tile(from)).await, centre(&page, to).await);
        drag(&page, from, by(to, 20.0, 0.0), 0).await;
        settled(&page).await;
    };

    onto(twin, &tile(knight)).await;
    until(&page, "document.querySelectorAll('#me .tile').length === 2").await;

    onto(plain, typed).await;
    let (pile, loose) = (
        centre(&page, typed).await,
        centre(&page, &tile(plain)).await,
    );
    assert_eq!(count(&page, "#me .tile").await, 2);
    assert!(loose.x - pile.x > 10.0, "{} {}", pile.x, loose.x);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn long_and_many_creature_types_stay_inside_the_card_at_four_seats() {
    let live = serve().await;
    let browser = live.browser().await;
    let long = "Extraordinarily-Long-Winded Brontosaurus Wrangler";
    let mut state = dealt(4, true);
    let types = json!({ "a": long, "b": "Knight", "c": "Wizard" });
    let effects = json!({ long: "turn", "Shroud": "lasting" });
    for o in state.objects.values_mut() {
        if o.zone == Battlefield && o.looks.types.iter().any(|t| t == "Creature") {
            o.facts.insert("creature_types".into(), fact(types.clone()));
            o.facts.insert("markers".into(), fact(effects.clone()));
        }
    }
    let table = live.table(state);
    let page = open(&browser, live.url(&table, 0), SIZE).await;
    until(&page, DRAWN).await;
    let outside = "[...document.querySelectorAll('.types')].filter((e) => { const t = e.closest('.tile'), w = e.parentElement; return w.offsetLeft < 0 || w.offsetTop < t.querySelector('h6').offsetHeight || w.offsetLeft + w.offsetWidth > t.offsetWidth || e.offsetWidth > w.offsetWidth || e.scrollWidth <= e.clientWidth || !e.dataset.tip.endsWith('Knight, Wizard'); }).length";
    assert!(count(&page, ".types").await >= 4);
    assert_eq!(eval(&page, outside).await, json!(0));
    let outside = outside
        .replace(".types", ".effects")
        .replace("Knight, Wizard", "Shroud");
    assert!(count(&page, ".effects").await >= 4);
    assert_eq!(eval(&page, &outside).await, json!(0));
    assert_eq!(eval(&page, FAULTS).await, json!([]));
}

/// What the wire between a browser and the server does.
#[derive(Clone, Copy, PartialEq)]
enum Wire {
    Carries,
    /// Stays open and carries nothing, holding what is sent.
    Silent,
    /// Closes what is open and takes nothing new.
    Cut,
}

/// A wire a test can break, between a browser and the server.
/// What the server wrote on each connection through a wire.
type Tapes = Arc<Mutex<Vec<Arc<Mutex<Vec<u8>>>>>>;

struct Proxy {
    addr: SocketAddr,
    /// All the server has sent, whether or not it was carried on.
    tapes: Tapes,
    wire: watch::Sender<Wire>,
    /// The server behind it.
    to: Arc<Mutex<SocketAddr>>,
}

impl Proxy {
    async fn before(server: SocketAddr) -> Self {
        Self::wired(server, true).await
    }

    /// For a server with sign-in, whose own address is the wire's.
    async fn keeping_origin(server: SocketAddr) -> Self {
        Self::wired(server, false).await
    }

    fn to(&self, server: SocketAddr) {
        *self.to.lock().unwrap() = server;
        self.set(Wire::Carries);
    }

    async fn wired(server: SocketAddr, rename: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (wire, watched) = watch::channel(Wire::Carries);
        let to = Arc::new(Mutex::new(server));
        let upstream = to.clone();
        let tapes = Tapes::default();
        let kept = tapes.clone();
        tokio::spawn(async move {
            loop {
                let (near, _) = listener.accept().await.unwrap();
                if *watched.borrow() == Wire::Cut {
                    continue;
                }
                let (server, watched) = (*upstream.lock().unwrap(), watched.clone());
                let origin = rename.then_some((addr, server));
                let tape = Arc::new(Mutex::new(Vec::new()));
                kept.lock().unwrap().push(tape.clone());
                tokio::spawn(async move {
                    let Ok(far) = TcpStream::connect(server).await else {
                        return;
                    };
                    let ((from_near, to_near), (from_far, to_far)) =
                        (near.into_split(), far.into_split());
                    let mut cut = watched.clone();
                    tokio::select! {
                        () = pump(from_near, to_far, watched.clone(), origin, None) => {}
                        () = pump(from_far, to_near, watched, None, Some(tape)) => {}
                        () = async { drop(cut.wait_for(|w| *w == Wire::Cut).await) } => {}
                    }
                });
            }
        });
        Self {
            addr,
            tapes,
            wire,
            to,
        }
    }

    fn set(&self, wire: Wire) {
        self.wire.send_replace(wire);
    }

    /// The address of a seat's page, by way of this wire.
    fn url(&self, table: &StartedTable, seat: Seat) -> Address {
        Address {
            url: format!("http://{}{}", self.addr, table.join_link),
            cookie: Some(table.seats[seat as usize].1.clone()),
        }
    }
}

/// A new server on the same games, behind the wire, which carries again.
async fn restart(live: &Live, proxy: &Proxy) {
    let (server, report) = Server::open(Config {
        dir: live.dir.path().join("games"),
        scryfall: scryfall::saved(&live.dir.path().join("cards")),
        ..Config::default()
    })
    .unwrap();
    assert_eq!(report.loaded_tables, 1);
    let listener = server
        .bind(parse_listen_addr("127.0.0.1", 0).unwrap())
        .await
        .unwrap();
    proxy.to(listener.local_addr().unwrap());
    tokio::spawn(server.serve(listener));
}

/// Carries bytes one way. Towards the server, `origin` is the wire's address and the server's:
/// the server refuses any origin but its own, so a request through the wire is renamed to it.
async fn pump(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    mut wire: watch::Receiver<Wire>,
    origin: Option<(SocketAddr, SocketAddr)>,
    tape: Option<Arc<Mutex<Vec<u8>>>>,
) {
    let mut bytes = [0; 4096];
    while let Ok(n @ 1..) = from.read(&mut bytes).await {
        let mut sent = bytes[..n].to_vec();
        if let Some(tape) = &tape {
            tape.lock().unwrap().extend_from_slice(&sent);
        }
        if let Some((wire, server)) = origin {
            let line = |addr| format!("Origin: http://{addr}\r\n").into_bytes();
            let (was, is) = (line(wire), line(server));
            if let Some(at) = sent.windows(was.len()).position(|w| w == was) {
                sent.splice(at..at + was.len(), is);
            }
        }
        // What a silent wire held goes on only if it carries again: cut, it is lost.
        let carries = wire
            .wait_for(|w| *w != Wire::Silent)
            .await
            .is_ok_and(|w| *w == Wire::Carries);
        if !carries || to.write_all(&sent).await.is_err() {
            break;
        }
    }
}

const LOST: &str =
    "document.querySelector('#line').textContent === 'Connection lost. Trying again…'";
const CAUGHT_UP: &str = "document.querySelector('#line').hidden";
/// The line that says the game has ended, and who ended it.
fn ended_by(who: &str) -> String {
    format!("document.querySelector('#line').textContent === 'The game has ended. {who} ended it.'")
}

fn holds(css: &str, words: &str) -> String {
    format!("!!document.querySelector(`{css}`)?.textContent.includes(`{words}`)")
}

/// A tab holding a seat until it is closed.
async fn seated(browser: &Browser, url: impl Into<Address>) -> Page {
    let page = open(browser, url, SIZE).await;
    until(&page, DRAWN).await;
    page
}

/// A table of `seats`, each with a creature.
fn creatures(seats: Seat) -> State {
    let mut state = players(seats);
    let names = [
        "Captain Lannery Storm",
        "Nighthawk Scavenger",
        "Mirror Entity",
    ];
    for (seat, name) in (0..seats).zip(names) {
        add(&mut state, seat, Battlefield, name);
    }
    state
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_line_of_the_log_is_put_back_after_a_later_one_in_every_browser() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = dealt(2, false);
    add(&mut state, 0, Library, "Swamp");
    let buried = id_of(&state, 0, "Lotho, Corrupt Shirriff");
    let table = live.table(state);
    let theirs = listening(&browser, live.url(&table, 1)).await;
    let mine = listening(&browser, live.url(&table, 0)).await;
    mine.bring_to_front().await.unwrap();

    let (ring, lotho) = (card("Sol Ring"), card("Lotho, Corrupt Shirriff"));
    for tapped in [&ring, &lotho] {
        click_with(&mine, centre(&mine, tapped).await, SHIFT).await;
        settled(&mine).await;
    }
    let line = |n: u32| format!("#side .line:nth-child({n})");
    for page in [&theirs, &mine] {
        page.bring_to_front().await.unwrap();
        tap_on(page, "[data-log]").await;
        until(page, &holds(&line(1), "tapped Lotho")).await;
        until(page, &holds(&line(2), "tapped Sol Ring")).await;
        // Pointing at a line lights what it changed.
        point(page, &format!("{} span", line(2))).await;
        until(page, &there(".tile.lit[aria-label=\"Sol Ring\"]")).await;
        assert_eq!(count(page, ".tile.lit").await, 1);
    }

    tap_on(&mine, &format!("{} [data-back]", line(2))).await;
    for page in [&mine, &theirs] {
        page.bring_to_front().await.unwrap();
        until(page, &holds(&line(1), "put back")).await;
        until(page, &holds(&format!("{}.undone", line(3)), "Sol Ring")).await;
        assert_eq!(count(page, &format!("{} [data-back]", line(3))).await, 0);
        assert_eq!(
            count(page, ".tile.tapped[aria-label=\"Sol Ring\"]").await,
            0
        );
        until(
            page,
            &there(".tile.tapped[aria-label=\"Lotho, Corrupt Shirriff\"]"),
        )
        .await;
    }

    // A shuffle can never be put back, nor from then on can a draw from the library before it.
    let from = json!({ "top": { "seat": 0, "count": 1 } });
    let to = json!({ "seat": 0, "zone": "hand", "place": "top" });
    send(
        &live,
        &table,
        0,
        json!({ "move": { "from": from, "to": to } }),
    )
    .await;
    until(&mine, &there(&format!("{} [data-back]", line(1)))).await;
    send(&live, &table, 0, json!({ "shuffle": 0 })).await;
    until(&mine, &holds(&line(1), "shuffled")).await;
    for n in [1, 2] {
        assert_eq!(count(&mine, &format!("{} [data-back]", line(n))).await, 0);
    }

    // A card the line put in a pile lights the pile.
    mine.bring_to_front().await.unwrap();
    let from = json!({ "cards": [buried] });
    let to = json!({ "seat": 0, "zone": "graveyard", "place": "top" });
    send(
        &live,
        &table,
        0,
        json!({ "move": { "from": from, "to": to } }),
    )
    .await;
    until(&mine, &holds(&line(1), "graveyard")).await;
    point(&mine, &format!("{} span", line(1))).await;
    until(&mine, &there(".pile.lit[data-pile=\"graveyard:0\"]")).await;

    tap_on(&mine, "[data-log]").await;
    until(&mine, "document.querySelector('#side').hidden").await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_connection_lost_mid_drag_is_said_retried_and_caught_up() {
    use DispatchMouseEventType::{MouseMoved, MousePressed, MouseReleased};
    let live = serve().await;
    let browser = live.browser().await;
    let other = serve().await;
    let other = other.browser().await;
    let table = live.table(dealt(2, false));
    let proxy = Proxy::before(live.addr).await;
    let mine = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(SIZE[0], SIZE[1], 1.0, false);
    mine.execute(screen).await.unwrap();
    // A clock that stands still, so that silence lasts as long as the test says.
    mine.evaluate_on_new_document("window.t = 0; window.clock = () => window.t;")
        .await
        .unwrap();
    // What the page sends, to see that it answers the server's pings: one that did not would be
    // let go as silent.
    let keep = r#"window.sent = ''; const send = WebSocket.prototype.send;
      WebSocket.prototype.send = function (m) { window.sent += m; send.call(this, m); };"#;
    mine.evaluate_on_new_document(keep).await.unwrap();
    visit(&mine, proxy.url(&table, 0)).await;
    until(&mine, DRAWN).await;
    let theirs = seated(&other, live.url(&table, 1)).await;
    until(&theirs, &gone(".away")).await;
    until(&mine, r#"window.sent.includes('"pong"')"#).await;

    let (ring, grave) = (card("Sol Ring"), "#me [data-pile=\"graveyard:0\"]");
    let buried = format!("+document.querySelector(`{grave} b`).textContent");
    let hold = async || {
        let (from, to) = (centre(&mine, &ring).await, centre(&mine, grave).await);
        mouse(&mine, MouseMoved, from, false, 0).await;
        mouse(&mine, MousePressed, from, true, 0).await;
        mouse(&mine, MouseMoved, to, true, 0).await;
        to
    };

    let to = hold().await;
    proxy.set(Wire::Cut);
    until(&mine, LOST).await;
    until(&theirs, &there("#opps .seat[data-seat=\"0\"] .away")).await;
    // The table stays in view, and another player goes on.
    assert_eq!(count(&mine, &ring).await, 1);
    let lose = json!({ "player": { "life": { "seat": 1, "delta": -3 } } });
    send(&live, &table, 1, lose).await;
    until(&theirs, &holds("#me .lifeN", "23")).await;
    mouse(&mine, MouseReleased, to, false, 0).await;
    until(
        &mine,
        &holds("#toast.on", "Not while the connection is lost."),
    )
    .await;
    assert_eq!(count(&mine, &ring).await, 1);
    assert_eq!(number(&mine, &buried).await, 0);

    proxy.set(Wire::Carries);
    until(&mine, CAUGHT_UP).await;
    until(&mine, &holds("#opps .face[data-face=\"1\"] .lifeN", "23")).await;
    tap_on(&mine, "[data-log]").await;
    until(
        &mine,
        &holds("#side .line:first-child", "life from 26 to 23"),
    )
    .await;
    tap_on(&mine, "[data-log]").await;
    until(&theirs, &gone(".away")).await;
    assert_eq!(count(&mine, &ring).await, 1);

    // Silence without a close is a loss too, once the clock says it has lasted.
    proxy.set(Wire::Silent);
    eval(&mine, "window.t += 60000").await;
    until(&mine, LOST).await;
    proxy.set(Wire::Carries);
    until(&mine, CAUGHT_UP).await;

    // An action cut off on its way is neither kept on the screen nor sent again.
    proxy.set(Wire::Silent);
    let tapped = format!("{ring}.tapped");
    click_with(&mine, centre(&mine, &ring).await, SHIFT).await;
    until(&mine, &there(&tapped)).await;
    proxy.set(Wire::Cut);
    until(&mine, LOST).await;
    until(&mine, &gone(&tapped)).await;
    proxy.set(Wire::Carries);
    until(&mine, CAUGHT_UP).await;
    // Something sent again would arrive ahead of this.
    let lotho = card("Lotho, Corrupt Shirriff");
    click_with(&mine, centre(&mine, &lotho).await, SHIFT).await;
    until(
        &theirs,
        &there(".tile.tapped[aria-label=\"Lotho, Corrupt Shirriff\"]"),
    )
    .await;
    assert_eq!(
        count(&theirs, ".tile.tapped[aria-label=\"Sol Ring\"]").await,
        0
    );
    assert_eq!(count(&mine, &tapped).await, 0);

    // The server restarts, and the page finds the new one.
    proxy.set(Wire::Cut);
    until(&mine, LOST).await;
    restart(&live, &proxy).await;
    until(&mine, CAUGHT_UP).await;

    // A drag still held when the connection returns can be finished.
    let to = hold().await;
    proxy.set(Wire::Cut);
    until(&mine, LOST).await;
    proxy.set(Wire::Carries);
    until(&mine, CAUGHT_UP).await;
    mouse(&mine, MouseReleased, to, false, 0).await;
    until(&mine, &format!("{buried} === 1")).await;
    assert_eq!(count(&mine, &ring).await, 0);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn an_absent_players_turn_can_be_passed_and_not_before() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = creatures(2);
    state.moment.active = Some(1);
    let table = live.table(state);
    let theirs = seated(&browser, live.url(&table, 1)).await;
    let mine = seated(&browser, live.url(&table, 0)).await;
    mine.bring_to_front().await.unwrap();

    until(&mine, &gone(".away")).await;
    until(&mine, &holds("#turn", "Cloud's turn")).await;
    assert!(eval(&mine, &holds("#turn", "Pass")).await == json!(false));
    tap_on(&mine, "#turn").await;
    until(&mine, &holds("#toast.on", "It is Cloud's turn.")).await;

    theirs.close().await.unwrap();
    until(&mine, &there("#opps .seat[data-seat=\"1\"] .away")).await;
    until(&mine, &holds("#turn", "Pass Cloud's turn")).await;
    tap_on(&mine, "#turn").await;
    until(&mine, &holds("#turn", "Next turnturn 8")).await;

    let theirs = seated(&browser, live.url(&table, 1)).await;
    until(&theirs, &holds("#turn", "Ann's turnturn 8")).await;
    until(&mine, &gone(".away")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn leaving_mid_combat_takes_the_cards_and_the_attacks_and_the_others_play_on() {
    let live = serve().await;
    let mut state = creatures(3);
    state.moment.active = Some(1);
    let attacks = [
        (id_of(&state, 1, "Nighthawk Scavenger"), 0),
        (id_of(&state, 0, "Captain Lannery Storm"), 1),
    ];
    for (attacker, on) in attacks {
        let link = Link {
            name: "attacks".into(),
            to: Target::Player(on),
        };
        state.objects.get_mut(&attacker).unwrap().links.push(link);
    }
    let table = live.table(state);
    let browser = live.browser().await;
    let mut pages = Vec::new();
    for seat in 0..3 {
        pages.push(seated(&browser, live.url(&table, seat)).await);
    }
    let [ann, cloud, sauron] = &pages[..] else {
        unreachable!()
    };
    for page in &pages {
        until(
            page,
            "document.querySelectorAll('#arrows path[data-kind=attack]').length === 2",
        )
        .await;
    }

    let theirs = ".seat[data-seat=\"1\"] .tile";
    let leave = async || {
        cloud.bring_to_front().await.unwrap();
        settings(cloud).await;
        tap_on(cloud, "#pop [data-do=leave]").await;
        tap_on(cloud, "#pop [data-yes]").await;
        for page in &pages {
            until(page, &gone(theirs)).await;
            until(page, &gone("#arrows g > *, .field .tile.attack")).await;
            until(page, &there(".seat.active[data-seat=\"2\"]")).await;
        }
    };
    leave().await;
    // Watching still, with no way to leave twice, and no ending it for those who play on.
    settings(cloud).await;
    assert_eq!(count(cloud, WAYS).await, 0);
    press(cloud, "Escape").await;
    assert_eq!(count(cloud, ".seat[data-seat=\"0\"] .tile").await, 1);

    // Leaving is a line like any other.
    tap_on(cloud, "[data-log]").await;
    until(cloud, &holds("#side .line:first-child", "out of the game")).await;
    tap_on(cloud, "#side .line:first-child [data-back]").await;
    for page in &pages {
        until(page, &there(theirs)).await;
        until(page, &there(".seat.active[data-seat=\"1\"]")).await;
    }
    tap_on(cloud, "[data-log]").await;
    leave().await;

    sauron.bring_to_front().await.unwrap();
    tap_on(sauron, "#turn").await;
    for page in &pages {
        until(page, &there(".seat.active[data-seat=\"0\"]")).await;
    }
    until(ann, &holds("#turn", "Next turn")).await;

    // The last one in may end the game, and has nobody to leave it to.
    settings(sauron).await;
    tap_on(sauron, "#pop [data-do=leave]").await;
    tap_on(sauron, "#pop [data-yes]").await;
    ann.bring_to_front().await.unwrap();
    settings(ann).await;
    until(ann, &gone("#pop [data-do=leave]")).await;
    assert_eq!(count(ann, "#pop [data-do=end]").await, 1);
    press(ann, "Escape").await;

    // Once nobody is in, anyone may end it.
    let out = json!({ "player": { "out": { "seat": 0 } } });
    send(&live, &table, 0, out).await;
    sauron.bring_to_front().await.unwrap();
    until(sauron, &there(".seat.out[data-seat=\"0\"]")).await;
    settings(sauron).await;
    assert_eq!(count(sauron, WAYS).await, 1);
    tap_on(sauron, "#pop [data-do=end]").await;
    tap_on(sauron, "#pop [data-yes]").await;
    until(sauron, &holds("#line", "You ended it.")).await;
}

const WAYS: &str = "#pop [data-do=leave], #pop [data-do=end]";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_player_ends_the_game_while_both_are_in_and_every_page_says_who() {
    let live = serve().await;
    let browser = live.browser().await;
    let third = serve().await;
    let third = third.browser().await;
    let mut state = creatures(2);
    add(&mut state, 0, Graveyard, "Big Score");
    let table = live.table(state);
    let proxy = Proxy::before(live.addr).await;
    let theirs = seated(&browser, live.url(&table, 1)).await;
    let mine = seated(&browser, live.url(&table, 0)).await;
    // A second screen of theirs, which will miss the ending.
    let missed = seated(&third, proxy.url(&table, 1)).await;

    theirs.bring_to_front().await.unwrap();
    settings(&theirs).await;
    assert_eq!(count(&theirs, WAYS).await, 2);
    press(&theirs, "Escape").await;
    // Something for the log to hold.
    let lose = json!({ "player": { "life": { "seat": 1, "delta": -3 } } });
    send(&live, &table, 1, lose).await;
    until(&missed, &holds("#me .lifeN", "37")).await;

    proxy.set(Wire::Cut);
    until(&missed, LOST).await;
    mine.bring_to_front().await.unwrap();
    settings(&mine).await;
    tap_on(&mine, "#pop [data-do=end]").await;
    let asked = "It ends for everyone and can't be put back.";
    until(&mine, &holds("#pop", asked)).await;
    tap_on(&mine, "#pop [data-yes]").await;
    until(&mine, &ended_by("You")).await;
    proxy.set(Wire::Carries);
    for (page, who) in [(&mine, "You"), (&theirs, "Ann"), (&missed, "Ann")] {
        until(page, &ended_by(who)).await;
        // The table stays, and nothing offers to change it.
        assert_eq!(count(page, ".seat[data-seat=\"0\"] .tile").await, 1);
        let offered = "[...document.querySelectorAll('#turn, [data-quick], #make, #chance')].some((b) => b.checkVisibility())";
        assert_eq!(eval(page, offered).await, json!(false));
        // A pile can still be looked through, and a card picked, with nothing to do to them.
        page.bring_to_front().await.unwrap();
        tap_on(page, "[data-pile='graveyard:0'] .img").await;
        until(page, &there("#dlg .card")).await;
        assert_eq!(count(page, "#dlg .where button").await, 0);
        tap_on(page, "#dlg [data-finish]").await;
        tap_on(page, ".seat[data-seat=\"0\"] .tile").await;
        assert_eq!(count(page, "#bar button").await, 0);
        press(page, "k").await;
        assert_eq!(count(page, "dialog[open]").await, 0);
        // Nor does the log.
        tap_on(page, "[data-log]").await;
        until(page, &there("#side .line")).await;
        assert_eq!(count(page, "#side [data-back]").await, 0);
        tap_on(page, "[data-log]").await;
        // The menu keeps what is this screen's alone.
        settings(page).await;
        assert_eq!(count(page, "#pop .keys").await, 1);
        assert_eq!(count(page, "#myname").await, 0);
        assert_eq!(count(page, WAYS).await, 0);
        press(page, "Escape").await;
    }

    let saved = record::load(&record::file(&live.dir.path().join("games"), table.id)).unwrap();
    let end = record::ending(&saved).unwrap();
    assert_eq!(end["by"].value, json!(0));
    assert!(record::check(&saved).unwrap() >= 1);
}

/// The text of each element `css` finds.
async fn texts(page: &Page, css: &str) -> Vec<String> {
    let js = format!("[...document.querySelectorAll(`{css}`)].map((e) => e.textContent)");
    serde_json::from_value(eval(page, &js).await).unwrap()
}

/// Writes `name` in the open menu and presses Change.
async fn call_yourself(page: &Page, name: &str) {
    paste(page, "#myname", name).await;
    tap_on(page, "#pop [data-do=name]").await;
}

/// The names the server gives for the table `page` is at.
async fn listed(page: &Page) -> Value {
    let js = "fetch(location.pathname.replace('/table/', '/api/tables/')).then((a) => a.json()).then((t) => t.seats.map((s) => s.name))";
    eval(page, js).await
}

fn named(who: &str) -> String {
    format!("document.querySelector('#myname')?.value === '{who}'")
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_name_changed_at_the_table_and_mid_game_reaches_everyone_and_lasts_restarts() {
    let packs = [
        include_str!("../../deck/tests/lists/goblins.txt"),
        include_str!("../../deck/tests/lists/soldiers.txt"),
    ];
    let live = serve().await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;
    let proxy = Proxy::before(live.addr).await;
    let (mine, theirs) = sit_down(proxy.addr, &ann, &bo).await;
    let their_list = "#lobby .seats li b";

    mine.bring_to_front().await.unwrap();
    settings(&mine).await;
    // No game yet, so a seat to leave and nothing to end.
    assert_eq!(texts(&mine, WAYS).await, ["Leave the table"]);
    assert_eq!(count(&mine, "#pop .keys").await, 1);
    call_yourself(&mine, "   ").await;
    until(&mine, &holds("#toast.on", "a name can't be empty")).await;
    until(&mine, &named("Ann")).await;
    call_yourself(&mine, " Annie ").await;
    until(&mine, &holds(their_list, "Annie (you)")).await;
    until(&theirs, &holds(their_list, "Annie")).await;
    assert_eq!(listed(&theirs).await, json!(["Annie", "Bo"]));

    proxy.set(Wire::Cut);
    until(&mine, LOST).await;
    until(&theirs, LOST).await;
    restart(&live, &proxy).await;
    until(&mine, CAUGHT_UP).await;
    until(&theirs, CAUGHT_UP).await;
    theirs.reload().await.unwrap();
    until(&theirs, &holds(their_list, "Annie")).await;
    press(&mine, "Escape").await;

    theirs.bring_to_front().await.unwrap();
    send_lists(&theirs, &[packs[1]]).await;
    mine.bring_to_front().await.unwrap();
    send_lists(&mine, &[packs[0]]).await;
    begin_and_compare(&mine, &theirs, 20, 0).await;
    let (their_view, line) = ("#opps .who", "#side .line span");
    assert!(texts(&theirs, their_view).await[0].contains("Annie"));
    // The log begins with the game: the rolls and the choice, and no line for the lobby's rename.
    tap_on(&theirs, "[data-log]").await;
    let begun = texts(&theirs, line).await;
    assert!(!begun.is_empty() && !begun.iter().any(|l| l.contains("name")));

    settings(&mine).await;
    call_yourself(&mine, "Annabel").await;
    until(&theirs, &holds(their_view, "Annabel")).await;
    until(&theirs, &holds(line, "Annie changed their name to Annabel")).await;
    until(&mine, &named("Annabel")).await;
    assert_eq!(listed(&mine).await, json!(["Annabel", "Bo"]));
    // The same name again says nothing, and an empty one is refused. It is typed before the answer
    // to the first can have come, which must leave it be.
    let again = "document.querySelector('#pop [data-do=name]').click(); document.querySelector('#myname').value = ''";
    eval(&mine, again).await;
    tap_on(&mine, "#pop [data-do=name]").await;
    until(&mine, &holds("#toast.on", "a name can't be empty")).await;
    until(&mine, &named("Annabel")).await;
    press(&mine, "Escape").await;
    assert_eq!(count(&theirs, line).await, begun.len() as i64 + 1);

    tap_on(&mine, "[data-log]").await;
    assert_eq!(
        texts(&mine, line).await[0],
        "You changed your name to Annabel"
    );
    tap_on(&mine, "#side .line:first-child [data-back]").await;
    until(&theirs, &holds(their_view, "Annie")).await;
    tap_on(&mine, "[data-log]").await;
    settings(&mine).await;
    until(&mine, &named("Annie")).await;
    assert_eq!(listed(&mine).await, json!(["Annie", "Bo"]));
    call_yourself(&mine, "Anouk").await;
    until(&theirs, &holds(their_view, "Anouk")).await;

    proxy.set(Wire::Cut);
    until(&mine, LOST).await;
    until(&theirs, LOST).await;
    restart(&live, &proxy).await;
    until(&mine, CAUGHT_UP).await;
    until(&theirs, CAUGHT_UP).await;
    until(&theirs, &holds(their_view, "Anouk")).await;
    assert_eq!(listed(&theirs).await, json!(["Anouk", "Bo"]));
    mine.reload().await.unwrap();
    until(&mine, &there("[data-settings]")).await;
    settings(&mine).await;
    until(&mine, &named("Anouk")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn n_passes_the_turn_and_the_menu_lists_every_key() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(creatures(2));
    let mine = seated(&browser, live.url(&table, 0)).await;
    assert!(meaning(&mine, "#turn").await.contains("Key N"));

    settings(&mine).await;
    // Every key the page answers to, and what it does.
    let every =
        "import('/page/lists.js').then(({ keys }) => [...new Set(keys.map((k) => k.key))].sort())";
    let listed =
        "[...document.querySelectorAll('#pop .keys kbd')].map((k) => k.dataset.key).sort()";
    let keys = eval(&mine, every).await;
    assert!(!keys.as_array().unwrap().is_empty());
    assert_eq!(eval(&mine, listed).await, keys);
    let said = "[...document.querySelectorAll('#pop .keys dd')].every((d) => !['', 'undefined'].includes(d.textContent))";
    assert_eq!(eval(&mine, said).await, json!(true));

    // Typing in the name box is only typing.
    paste(&mine, "#myname", "").await;
    type_into(&mine, "#myname", "Ann n").await;
    assert_eq!(
        text(&mine, "#turn").await.replace('\n', ""),
        "Next turnturn 7"
    );
    press(&mine, "Escape").await;
    until(&mine, "document.querySelector('#pop').hidden").await;
    press(&mine, "n").await;
    // Cloud has no page open, so the button offers to pass that turn too.
    until(&mine, &holds("#turn", "Pass Cloud's turnturn 8")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn at_four_seats_the_settings_menu_fits() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(creatures(4));
    let page = open(&browser, live.url(&table, 0), [1440, 800]).await;
    until(&page, DRAWN).await;
    settings(&page).await;
    // The whole menu is in the window, with nothing of it to scroll to but the keys.
    let fits = "(() => { const pop = document.querySelector('#pop'), r = pop.getBoundingClientRect(); return r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight && pop.scrollHeight <= pop.clientHeight; })()";
    assert_eq!(eval(&page, fits).await, json!(true));
    let reached = "[...document.querySelectorAll('#pop input, #pop button')].every((e) => { const r = e.getBoundingClientRect(); return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2) === e; })";
    assert_eq!(eval(&page, reached).await, json!(true));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_table_left_is_gone_and_play_this_deck_starts_anew() {
    let live = serve().await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;
    let home = format!("http://{}/", live.addr);
    let mine = open(&ann, &home, SIZE).await;
    let link = start_table(&mine).await;
    // Another tab at the same seat, and a friend.
    let tab = open(&ann, link.as_str(), SIZE).await;
    until(&tab, &there("[data-settings]")).await;
    let theirs = open(&bo, link.as_str(), SIZE).await;
    until(&theirs, &holds("#lobby .seats", "Player 2 (you)")).await;

    // Asked once, and then at the start page.
    mine.bring_to_front().await.unwrap();
    settings(&mine).await;
    tap_on(&mine, "#pop [data-do=leave]").await;
    until(&mine, &holds("#pop", "Leave the table?")).await;
    tap_on(&mine, "#pop [data-yes]").await;
    until(&mine, &holds("#lobby", "You left this table.")).await;
    assert_eq!(count(&mine, "#lobby [data-new]").await, 1);
    let waiting = "fetch('/api/me').then((a) => a.json()).then((me) => me.table)";
    assert_eq!(eval(&mine, waiting).await, json!(null));

    // The other tab says so and takes no seat, and the friend sees it free.
    until(&tab, &holds("#lobby", "You left this table.")).await;
    let one = "document.querySelectorAll('#lobby .seats li').length === 1";
    until(&theirs, one).await;
    assert_eq!(listed(&theirs).await, json!(["Player 2"]));
    // The friend leaves too, and the link says there is nothing there.
    theirs.bring_to_front().await.unwrap();
    settings(&theirs).await;
    tap_on(&theirs, "#pop [data-do=leave]").await;
    tap_on(&theirs, "#pop [data-yes]").await;
    until(&theirs, &holds("#lobby", "You left this table.")).await;
    visit(&theirs, link.as_str()).await;
    until(&theirs, &holds("#lobby", "There is no such table.")).await;
    tap_on(&theirs, "#lobby [data-new]").await;
    until(&theirs, PASTING).await;

    // So a new table is where the deck goes.
    mine.bring_to_front().await.unwrap();
    send_deck(&mine, live.addr, "Shocks", "1 Shock").await;
    let new = start_table(&mine).await;
    assert_ne!(new, link);
    until(&mine, &holds("#lobby .mine", "Ready: 1 cards")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_waiting_table_gone_while_the_connection_was_lost_says_so() {
    let live = serve().await;
    let browser = live.browser().await;
    let proxy = Proxy::before(live.addr).await;
    let page = open(&browser, &format!("http://{}/", proxy.addr), SIZE).await;
    start_table(&page).await;

    proxy.set(Wire::Cut);
    until(&page, LOST).await;
    // A server with none of the tables takes the old one's place.
    let other = serve().await;
    *proxy.to.lock().unwrap() = other.addr;
    proxy.set(Wire::Carries);
    until(&page, &holds("#lobby", "There is no such table.")).await;
    assert_eq!(count(&page, "#lobby [data-new]").await, 1);
    until(&page, "document.querySelector('#line').hidden").await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_starter_removes_an_unready_seat_and_begins_and_the_removed_page_stays_out() {
    let packs = [
        include_str!("../../deck/tests/lists/goblins.txt"),
        include_str!("../../deck/tests/lists/soldiers.txt"),
    ];
    let live = serve().await;
    let ann_b = live.browser().await;
    let bo_b = live.browser_keeping("bo").await;
    let cy_b = live.browser_keeping("cy").await;
    let home = format!("http://{}/", live.addr);

    let ann = open(&ann_b, &home, SIZE).await;
    let link = start_table(&ann).await;
    call(&ann, "Ann").await;
    let bo = open(&bo_b, link.as_str(), SIZE).await;
    until(&bo, PASTING).await;
    call(&bo, "Bo").await;
    let cy = open(&cy_b, link.as_str(), SIZE).await;
    until(&cy, PASTING).await;
    call(&cy, "Cy").await;

    until(
        &ann,
        "document.querySelectorAll('#lobby .seats li').length === 3",
    )
    .await;
    send_lists(&ann, &[packs[0]]).await;
    cy.bring_to_front().await.unwrap();
    send_lists(&cy, &[packs[1]]).await;

    // Bo has no deck, so Begin stays off. Only the starter sees Remove, beside every other seat.
    ann.bring_to_front().await.unwrap();
    assert_eq!(
        eval(
            &ann,
            "document.querySelector('#lobby [data-begin]').disabled"
        )
        .await,
        json!(true)
    );
    assert_eq!(count(&ann, "#lobby [data-kick]").await, 2);
    assert_eq!(count(&ann, "#lobby [data-kick=\"0\"]").await, 0);
    assert_eq!(count(&bo, "#lobby [data-kick]").await, 0);
    assert_eq!(count(&cy, "#lobby [data-kick]").await, 0);

    // A non-starter cannot call remove directly either.
    let call_remove = "fetch(location.pathname.replace('/table/', '/api/tables/') + '/remove', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ seat: 1 }) }).then((a) => a.status)";
    assert_eq!(eval(&cy, call_remove).await, json!(403));

    // Removing asks once; cancelling leaves the seat in place.
    tap_on(&ann, "#lobby [data-kick=\"1\"]").await;
    until(&ann, &holds("#pop", "Remove Bo?")).await;
    tap_on(&ann, "#pop [data-no]").await;
    until(&ann, "document.querySelector('#pop').hidden").await;
    assert_eq!(count(&ann, "#lobby .seats li").await, 3);

    // Confirming takes Bo's seat away at once and enables Begin; Bo sees so and stays out.
    tap_on(&ann, "#lobby [data-kick=\"1\"]").await;
    until(&ann, &holds("#pop", "Remove Bo?")).await;
    tap_on(&ann, "#pop [data-yes]").await;
    for page in [&ann, &cy] {
        until(
            page,
            "document.querySelectorAll('#lobby .seats li').length === 2",
        )
        .await;
    }
    until(
        &ann,
        "!document.querySelector('#lobby [data-begin]').disabled",
    )
    .await;
    until(&bo, &holds("#lobby", "You were removed from this table.")).await;
    until(&bo, "document.querySelector('#line').hidden").await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        text(&bo, "#lobby")
            .await
            .contains("You were removed from this table.")
    );
    assert_eq!(count(&ann, "#lobby .seats li").await, 2);

    // Opening the link again takes a free seat (no ban).
    bo.bring_to_front().await.unwrap();
    visit(&bo, link.as_str()).await;
    until(&bo, PASTING).await;
    until(
        &ann,
        "document.querySelectorAll('#lobby .seats li').length === 3",
    )
    .await;
    assert_eq!(
        eval(
            &ann,
            "document.querySelector('#lobby [data-begin]').disabled"
        )
        .await,
        json!(true)
    );

    // Removing again and beginning the game with the two ready seats.
    ann.bring_to_front().await.unwrap();
    tap_on(&ann, "#lobby [data-kick=\"1\"]").await;
    until(&ann, &there("#pop [data-yes]")).await;
    tap_on(&ann, "#pop [data-yes]").await;
    until(&bo, &holds("#lobby", "You were removed from this table.")).await;
    begin_and_compare(&ann, &cy, 20, 0).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_disconnected_page_hears_whether_it_was_removed_or_left() {
    let live = serve().await;
    let proxy = Proxy::before(live.addr).await;
    let ann_b = live.browser().await;
    let bo_b = live.browser_keeping("bo").await;
    let cy_b = live.browser_keeping("cy").await;

    let ann = open(&ann_b, &format!("http://{}/", live.addr), SIZE).await;
    let direct_link = start_table(&ann).await;
    call(&ann, "Ann").await;
    let proxy_link = direct_link.replace(&live.addr.to_string(), &proxy.addr.to_string());

    let bo = open(&bo_b, proxy_link.as_str(), SIZE).await;
    until(&bo, PASTING).await;
    call(&bo, "Bo").await;
    let cy_lost = open(&cy_b, proxy_link.as_str(), SIZE).await;
    until(&cy_lost, PASTING).await;
    call(&cy_lost, "Cy").await;
    // A second tab of Cy's that stays connected directly so Cy can leave while tab 1 is offline.
    let cy_tab = open(&cy_b, direct_link.as_str(), SIZE).await;
    until(&cy_tab, &there("[data-settings]")).await;
    until(
        &ann,
        "document.querySelectorAll('#lobby .seats li').length === 3",
    )
    .await;

    proxy.set(Wire::Cut);
    until(&bo, LOST).await;
    until(&cy_lost, LOST).await;

    // While offline, Bo is removed by Ann and Cy leaves via tab 2.
    ann.bring_to_front().await.unwrap();
    tap_on(&ann, "#lobby [data-kick=\"1\"]").await;
    until(&ann, &there("#pop [data-yes]")).await;
    tap_on(&ann, "#pop [data-yes]").await;
    until(
        &ann,
        "document.querySelectorAll('#lobby .seats li').length === 2",
    )
    .await;

    cy_tab.bring_to_front().await.unwrap();
    settings(&cy_tab).await;
    tap_on(&cy_tab, "#pop [data-do=leave]").await;
    tap_on(&cy_tab, "#pop [data-yes]").await;
    until(&cy_tab, "location.pathname === '/'").await;

    proxy.set(Wire::Carries);
    until(&bo, &holds("#lobby", "You were removed from this table.")).await;
    assert!(!text(&bo, "#lobby").await.contains("You left this table."));
    until(&cy_lost, &holds("#lobby", "You left this table.")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn when_the_starter_leaves_the_longest_seated_player_can_remove_by_touch() {
    let live = serve().await;
    let ann_b = live.browser().await;
    let bo_b = live.browser_keeping("bo").await;
    let cy_b = live.browser_keeping("cy").await;
    let home = format!("http://{}/", live.addr);

    let ann = open(&ann_b, &home, SIZE).await;
    let link = start_table(&ann).await;
    call(&ann, "Ann").await;

    // Bo joins on a touch screen (iPad) before Cy.
    let bo = bo_b.new_page("about:blank").await.unwrap();
    bo.execute(SetDeviceMetricsOverrideParams::new(
        IPAD[0], IPAD[1], 1.0, false,
    ))
    .await
    .unwrap();
    bo.execute(SetTouchEmulationEnabledParams::new(true))
        .await
        .unwrap();
    visit(&bo, link.as_str()).await;
    until(&bo, PASTING).await;
    call(&bo, "Bo").await;

    let cy = open(&cy_b, link.as_str(), SIZE).await;
    until(&cy, PASTING).await;
    call(&cy, "Cy").await;
    until(
        &ann,
        "document.querySelectorAll('#lobby .seats li').length === 3",
    )
    .await;

    // Reloading does not reset how long Bo has sat at the table.
    bo.reload().await.unwrap();
    until(&bo, PASTING).await;
    assert_eq!(count(&bo, "#lobby [data-kick]").await, 0);
    assert_eq!(count(&cy, "#lobby [data-kick]").await, 0);

    // Starter Ann leaves -> Bo (sat longest) gets the control; Cy does not.
    ann.bring_to_front().await.unwrap();
    settings(&ann).await;
    tap_on(&ann, "#pop [data-do=leave]").await;
    tap_on(&ann, "#pop [data-yes]").await;
    until(&ann, "location.pathname === '/'").await;
    until(&bo, &there("#lobby [data-kick=\"2\"]")).await;
    assert_eq!(count(&bo, "#lobby [data-kick]").await, 1);
    assert_eq!(count(&cy, "#lobby [data-kick]").await, 0);

    // Ann sits down again -> does not get the control back.
    visit(&ann, link.as_str()).await;
    until(&ann, PASTING).await;
    until(
        &bo,
        "document.querySelectorAll('#lobby .seats li').length === 3",
    )
    .await;
    assert_eq!(count(&ann, "#lobby [data-kick]").await, 0);
    assert_eq!(count(&bo, "#lobby [data-kick]").await, 2);

    // Bo removes Cy by touch tap (and confirms by touch tap).
    bo.bring_to_front().await.unwrap();
    let kick = centre(&bo, "#lobby [data-kick=\"2\"]").await;
    finger_down(&bo, kick).await;
    finger_up(&bo).await;
    until(&bo, &holds("#pop", "Remove Cy?")).await;
    let yes = centre(&bo, "#pop [data-yes]").await;
    finger_down(&bo, yes).await;
    finger_up(&bo).await;

    until(&cy, &holds("#lobby", "You were removed from this table.")).await;
    until(
        &bo,
        "document.querySelectorAll('#lobby .seats li').length === 2",
    )
    .await;
}

const SECOND: &str = "#lobby .list:nth-child(2)";
const NAMED: &str =
    "[...document.querySelectorAll('#lobby .sent [data-put]')].map((b) => b.textContent)";

/// The link deckdumpster opens, with both values percent-encoded.
fn deck_link(addr: SocketAddr, name: &str, list: &str) -> String {
    let encoded = |text: &str| -> String {
        let bytes = text.bytes().map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        });
        bytes.collect()
    };
    let (name, list) = (encoded(name), encoded(list));
    format!("http://{addr}/deck#name={name}&list={list}")
}

/// Goes to `url` without waiting for it to load, as `/deck` leaves before it has.
async fn follow(page: &Page, url: &str) {
    // `/` is on its way to a new table, unless it says one was left.
    let settled = "location.pathname !== '/' || !!document.querySelector('#lobby [data-new]')";
    until(page, settled).await;
    let js = format!(
        "window.__left = true; setTimeout(() => location.assign({}))",
        json!(url)
    );
    eval(page, &js).await;
    until(page, "!window.__left").await;
}

/// Opens a deck's link, and waits to have been taken on to the table.
async fn send_deck(page: &Page, addr: SocketAddr, name: &str, list: &str) {
    follow(page, &deck_link(addr, name, list)).await;
    // On to a new table, or to the one where a seat is waiting.
    let on = "location.pathname !== '/deck' && !!document.querySelector('#lobby textarea')";
    until(page, on).await;
}

fn boxed(list: &str) -> String {
    format!("document.querySelector(`{list} textarea`)?.value")
}

async fn assert_ready(page: &Page, cards: &str) {
    tap_on(page, "#lobby [data-use]").await;
    let ready = format!("Ready: {cards}");
    until(page, &holds("#lobby .mine", &ready)).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn play_this_deck_makes_a_seat_ready_at_a_new_table_a_friends_or_your_own() {
    let commander = include_str!("../../deck/tests/lists/commander.txt");
    let live = serve().await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;
    let home = format!("http://{}/", live.addr);
    let mine = open(&ann, &home, SIZE).await;
    let theirs = open(&bo, &home, SIZE).await;

    // With no seat waiting, a new table at once, and ready.
    send_deck(&mine, live.addr, "Vihaan", commander).await;
    let link = start_table(&mine).await;
    until(&mine, &holds("#lobby .mine", "Ready: 100 cards")).await;
    assert_eq!(eval(&mine, &boxed(FIRST)).await, json!(commander));

    // At a friend's table, a deck sent before waits in the box.
    send_deck(&theirs, live.addr, "Vihaan", commander).await;
    visit(&theirs, &link).await;
    until(&theirs, PASTING).await;
    assert_ready(&theirs, "100 cards").await;
    until(&theirs, &holds("#lobby .mine", "Ready: 100 cards")).await;

    // With a seat waiting, to that table, with this deck for the one before.
    send_deck(&mine, live.addr, "Shocks", "2 Shock").await;
    assert_eq!(eval(&mine, "location.href").await, json!(link));
    until(&mine, &holds("#lobby .mine", "Ready: 2 cards")).await;
    // Once taken, it is not given again.
    mine.reload().await.unwrap();
    until(&mine, &holds("#lobby .mine", "Ready: 2 cards")).await;
}

/// Waits for `page`'s waiting table to say the game will begin at `life`.
async fn at_life(page: &Page, life: u32) {
    let line = "document.querySelector('#lobby .life')?.textContent";
    until(page, &format!("{line} === '{life} life each.'")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn life_follows_the_type_of_the_starters_deck() {
    let commander = include_str!("../../deck/tests/lists/commander.txt");
    let live = serve().await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;
    let typed = |name: &str, list: &str, format: &str| {
        format!("{}&format={format}", deck_link(live.addr, name, list))
    };
    let send = async |page: &Page, url: String| {
        follow(page, &url).await;
        let on = "location.pathname !== '/deck' && !!document.querySelector('#lobby textarea')";
        until(page, on).await;
    };

    // Each link opens a table at once, and Back from it does not open another.
    let mine = open(&ann, &format!("http://{}/healthz", live.addr), SIZE).await;
    send(&mine, typed("Vihaan", commander, "commander")).await;
    at_life(&mine, 40).await;
    let theirs = open(&bo, &format!("http://{}/healthz", live.addr), SIZE).await;
    send(&theirs, typed("Shocks", "2 Shock", "standard")).await;
    at_life(&theirs, 20).await;
    let table = eval(&theirs, "location.href").await;
    eval(&theirs, "history.back()").await;
    until(&theirs, "location.pathname === '/healthz'").await;
    visit(&theirs, table.as_str().unwrap()).await;

    // A later link to the same table changes it, whatever its cards say.
    mine.bring_to_front().await.unwrap();
    send(&mine, typed("Brawler", "3 Shock", "brawl")).await;
    at_life(&mine, 25).await;
    send_deck(&mine, live.addr, "Untyped", commander).await;
    at_life(&mine, 40).await;
    send_deck(&mine, live.addr, "Plain", "4 Shock").await;
    at_life(&mine, 20).await;

    // A kept deck keeps its type while its list is unchanged.
    tap_on(&mine, "#lobby .sent li:nth-child(3) [data-put]").await;
    assert_ready(&mine, "3 cards").await;
    at_life(&mine, 25).await;
    paste(&mine, &format!("{FIRST} textarea"), "5 Shock").await;
    assert_ready(&mine, "5 cards").await;
    at_life(&mine, 20).await;
    paste(&mine, &format!("{FIRST} textarea"), commander).await;
    assert_ready(&mine, "100 cards").await;
    at_life(&mine, 40).await;
    // Two lists are two half-decks.
    send_lists(&mine, &[commander, "1 Shock"]).await;
    at_life(&mine, 20).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn only_the_starters_deck_sets_the_life_the_game_begins_with() {
    let dd = deckdumpster::StandIn::start().await;
    let live = serve_with(Some(dd.address.clone())).await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;
    sign_in_there(&ann, &dd, "ann").await;
    sign_in_there(&bo, &dd, "bo").await;

    let mine = open(&ann, &format!("http://{}/", live.addr), SIZE).await;
    until(&mine, PICKING).await;
    at_life(&mine, 20).await;
    let link = eval(&mine, "location.href").await;
    let theirs = open(&bo, link.as_str().unwrap(), SIZE).await;
    until(&theirs, PICKING).await;

    // The friend's Commander deck leaves it at 20.
    tap_on(&theirs, &their_deck(3)).await;
    until(&theirs, &holds("#lobby .mine", "Ready: 3 cards")).await;
    at_life(&theirs, 20).await;

    // The starter's sets it, for both, by its type and else by its commander.
    mine.bring_to_front().await.unwrap();
    tap_on(&mine, &their_deck(2)).await;
    for page in [&mine, &theirs] {
        at_life(page, 25).await;
    }
    tap_on(&mine, &their_deck(1)).await;
    until(&mine, &holds("#lobby .mine", "Ready: 100 cards")).await;
    for page in [&mine, &theirs] {
        at_life(page, 40).await;
    }
    // The game begins with what the waiting page last showed.
    tap_on(&mine, "#lobby [data-begin]").await;
    for seat in [0, 1] {
        let css = format!(".seat[data-seat=\"{seat}\"] .lifeN");
        until(&mine, &holds(&css, "40")).await;
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn two_packs_sent_one_after_the_other_fill_both_boxes() {
    let goblins = include_str!("../../deck/tests/lists/goblins.txt");
    let soldiers = include_str!("../../deck/tests/lists/soldiers.txt");
    let live = serve().await;
    let browser = live.browser().await;
    let page = open(&browser, &format!("http://{}/", live.addr), SIZE).await;
    send_deck(&page, live.addr, "Goblins", goblins).await;
    send_deck(&page, live.addr, "Soldiers", soldiers).await;
    start_table(&page).await;
    until(&page, &holds("#lobby .mine", "Ready")).await;

    assert_eq!(eval(&page, &boxed(FIRST)).await, json!(soldiers));
    tap_on(&page, "#lobby [data-second]").await;
    tap_on(&page, "#lobby .sent li:nth-child(2) [data-put]").await;
    assert_eq!(eval(&page, &boxed(FIRST)).await, json!(soldiers));
    assert_eq!(eval(&page, &boxed(SECOND)).await, json!(goblins));
    assert_ready(&page, "40 cards").await;
}

/// Every request `page` makes from now on.
async fn requests(page: &Page) -> Arc<Mutex<Vec<Value>>> {
    let mut events = page
        .event_listener::<EventRequestWillBeSent>()
        .await
        .unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let kept = sent.clone();
    tokio::spawn(async move {
        while let Some(event) = events.next().await {
            let mut request = serde_json::to_value(&event.request).unwrap();
            // The browser keeps what follows the `#` to itself.
            request.as_object_mut().unwrap().remove("urlFragment");
            kept.lock().unwrap().push(request);
        }
    });
    sent
}

/// The provider has no page of its own, so the account is approved by the test.
const AT_PROVIDER: &str = "(location.pathname === '/authorize' || location.protocol === 'chrome-error:') && document.readyState === 'complete'";

/// Approves `who` for the sign-in that `requests` led to, and comes back to the site at `at`.
async fn approve(
    page: &Page,
    at: SocketAddr,
    provider: &FakeProvider,
    requests: &[Value],
    who: TokenSpec,
) {
    let mut urls = requests.iter().map(|r| r["url"].as_str().unwrap());
    let authorize = urls.find(|url| url.contains("/authorize?")).unwrap();
    let code = provider.authorize(authorize, who);
    let url = url::Url::parse(authorize).unwrap();
    let state = url.query_pairs().find(|(name, _)| name == "state").unwrap();
    let back = format!("http://{at}/auth/callback?code={code}&state={}", state.1);
    visit(page, &back).await;
}

/// A page of `browser` that opens `url`, signs in as `who` on the way, and comes back to it.
async fn signed_in(browser: &Browser, url: &str, provider: &FakeProvider, who: &str) -> Page {
    let page = open(browser, "about:blank", SIZE).await;
    page.evaluate_on_new_document(WATCH).await.unwrap();
    let sent = requests(&page).await;
    follow(&page, url).await;
    until(&page, AT_PROVIDER).await;
    let at = url::Url::parse(url).unwrap().socket_addrs(|| None).unwrap()[0];
    let spec = TokenSpec {
        sub: format!("account-{who}"),
        ..TokenSpec::default()
    };
    let requests = sent.lock().unwrap().clone();
    approve(&page, at, provider, &requests, spec).await;
    // The start page goes on to a table at once, perhaps before it is seen at its own address.
    let onward = match url.strip_suffix('/') {
        Some(site) => format!(" || location.href.startsWith(`{site}/table/`)"),
        None => String::new(),
    };
    until(&page, &format!("location.href === `{url}`{onward}")).await;
    page
}

const OFFERED: &str =
    "[...document.querySelectorAll('#lobby [data-seat]')].map((b) => b.textContent)";
const NAMES_HELD: &str =
    "[...document.querySelectorAll('#hand .hc')].map((c) => c.getAttribute('aria-label'))";

/// Plays the first card of the hand, and gives its name.
async fn play_a_card(page: &Page) -> String {
    let held: Vec<String> = serde_json::from_value(eval(page, NAMES_HELD).await).unwrap();
    let at = reach(page, &held[0]).await;
    click(page, at, 2).await;
    until(page, "document.querySelectorAll('#hand .hc').length === 6").await;
    held[0].clone()
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn one_account_takes_two_seats_and_plays_against_itself() {
    let dir = TempDir::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // The site is the wire's address, so that a restart behind it keeps the address.
    let proxy = Proxy::keeping_origin(listener.local_addr().unwrap()).await;
    let callback = format!("http://{}/auth/callback", proxy.addr);
    let provider = FakeProvider::start_with_redirect(&callback).await;
    let sign_in = SignIn::discover(provider.config()).await.unwrap();
    let config = || Config {
        dir: dir.path().join("games"),
        seed: Some(1),
        scryfall: scryfall::saved(&dir.path().join("cards")),
        sign_in: Some(sign_in.clone()),
        ..Config::default()
    };
    let (server, _) = Server::open(config()).unwrap();
    tokio::spawn(server.serve(listener));

    let one = browser_in(dir.path().join("one")).await;
    let two = browser_in(dir.path().join("two")).await;
    let three = browser_in(dir.path().join("three")).await;
    let other = browser_in(dir.path().join("other")).await;

    let home = format!("http://{}/", proxy.addr);
    let mine = signed_in(&one, &home, &provider, "ann").await;
    let link = &start_table(&mine).await;
    call(&mine, "Ann").await;

    // A second browser of the account is asked, and takes a seat of its own.
    let theirs = signed_in(&two, link, &provider, "ann").await;
    until(&theirs, &there("#lobby [data-seat]")).await;
    assert_eq!(eval(&theirs, OFFERED).await, json!(["Go back to Ann"]));
    tap_on(&theirs, "#lobby button.go").await;
    until(&theirs, PASTING).await;
    // The name deckdumpster knows the account by is numbered for its second seat.
    call(&theirs, "Ann").await;
    let seats = "#lobby .seats li b";
    until(&mine, &holds("#lobby .seats", "Ann 2")).await;
    assert_eq!(texts(&mine, seats).await, ["Ann (you)", "Ann 2"]);
    assert_eq!(texts(&theirs, seats).await, ["Ann", "Ann 2 (you)"]);
    // Starter sees Remove beside their own account's second seat; the second seat does not.
    assert_eq!(count(&mine, "#lobby [data-kick]").await, 1);
    assert_eq!(count(&theirs, "#lobby [data-kick]").await, 0);

    let third = signed_in(&three, link, &provider, "ann").await;
    until(&third, &there("#lobby [data-seat]")).await;
    let both = json!(["Go back to Ann", "Go back to Ann 2"]);
    assert_eq!(eval(&third, OFFERED).await, both);
    assert_eq!(count(&third, "#lobby button.go").await, 1);
    mine.bring_to_front().await.unwrap();
    send_lists(&mine, &[include_str!("../../deck/tests/lists/goblins.txt")]).await;
    theirs.bring_to_front().await.unwrap();
    let soldiers = include_str!("../../deck/tests/lists/soldiers.txt");
    send_lists(&theirs, &[soldiers]).await;
    mine.bring_to_front().await.unwrap();
    begin_and_compare(&mine, &theirs, 20, 0).await;

    let pages = [&mine, &theirs];
    let mut played = Vec::new();
    for page in pages {
        page.bring_to_front().await.unwrap();
        played.push(play_a_card(page).await);
    }
    let mut hands = Vec::new();
    for page in pages {
        for name in &played {
            until(page, &holds("body", name)).await;
        }
        hands.push(eval(page, HELD).await);
    }
    // Neither was sent or drew a card of the other's hand. The decks share no name.
    for (page, theirs) in [(&mine, &theirs), (&theirs, &mine)] {
        let mut hidden: Vec<String> =
            serde_json::from_value(eval(theirs, NAMES_HELD).await).unwrap();
        // A land like one played may still be in a hand.
        hidden.retain(|name| !played.contains(name));
        assert!(!hidden.is_empty());
        let seen = "window.__frames.join() + document.body.innerHTML";
        let seen = eval(page, seen).await;
        for name in hidden {
            assert!(!seen.as_str().unwrap().contains(&name), "{name}");
        }
    }

    // A second tab of a browser shows its seat.
    let tab = open(&one, link, SIZE).await;
    until(&tab, &format!("JSON.stringify({HELD}) === '{}'", hands[0])).await;
    tab.close().await.unwrap();

    let reload = async || {
        for (page, hand) in pages.into_iter().zip(&hands) {
            page.bring_to_front().await.unwrap();
            page.reload().await.unwrap();
            until(page, &format!("JSON.stringify({HELD}) === '{hand}'")).await;
        }
    };
    reload().await;
    proxy.set(Wire::Cut);
    for page in pages {
        until(page, LOST).await;
    }
    let (server, report) = Server::open(config()).unwrap();
    assert_eq!(report.loaded_tables, 1);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    proxy.to(listener.local_addr().unwrap());
    tokio::spawn(server.serve(listener));
    for page in pages {
        until(page, CAUGHT_UP).await;
    }
    reload().await;

    // Once it has begun there are only the two to go back to.
    third.bring_to_front().await.unwrap();
    third.reload().await.unwrap();
    until(&third, &there("#lobby [data-seat]")).await;
    assert_eq!(eval(&third, OFFERED).await, both);
    assert_eq!(count(&third, "#lobby [data-another]").await, 0);
    let bo = signed_in(&other, link, &provider, "bo").await;
    until(&bo, &holds("#line", "The game has already begun.")).await;
    assert_eq!(count(&bo, "#lobby [data-seat]").await, 0);

    third.bring_to_front().await.unwrap();
    tap_on(&third, "#lobby [data-seat=\"1\"]").await;
    until(
        &third,
        &format!("JSON.stringify({HELD}) === '{}'", hands[1]),
    )
    .await;
    // The browser that had the seat still does.
    theirs.bring_to_front().await.unwrap();
    theirs.reload().await.unwrap();
    until(
        &theirs,
        &format!("JSON.stringify({HELD}) === '{}'", hands[1]),
    )
    .await;

    // Where the account holds one seat of a begun table there is nothing to ask.
    let (host, guest) = sit_down(proxy.addr, &other, &one).await;
    send_lists(&host, &[include_str!("../../deck/tests/lists/goblins.txt")]).await;
    send_lists(&guest, &[soldiers]).await;
    host.bring_to_front().await.unwrap();
    begin_and_compare(&host, &guest, 20, 0).await;
    let link = eval(&guest, "location.href").await;
    third.bring_to_front().await.unwrap();
    visit(&third, link.as_str().unwrap()).await;
    let hand = eval(&guest, HELD).await;
    until(&third, &format!("JSON.stringify({HELD}) === '{hand}'")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_deck_outlasts_signing_in_and_no_request_holds_its_list() {
    let dir = TempDir::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let provider = FakeProvider::start_with_redirect(&format!("http://{addr}/auth/callback")).await;
    let (server, _) = Server::open(Config {
        dir: dir.path().join("games"),
        sign_in: Some(SignIn::discover(provider.config()).await.unwrap()),
        scryfall: scryfall::saved(&dir.path().join("cards")),
        ..Config::default()
    })
    .unwrap();
    tokio::spawn(server.serve(listener));

    let browser = browser_in(dir.path().join("chrome")).await;
    let page = open(&browser, "about:blank", SIZE).await;
    let sent = requests(&page).await;

    let list = "1 Vihaan, Goldwaker\n99 Mountain";
    follow(&page, &deck_link(addr, "Vihaan", list)).await;
    until(&page, AT_PROVIDER).await;
    let requests: Vec<Value> = sent.lock().unwrap().clone();
    let urls: Vec<&str> = requests
        .iter()
        .map(|r| r["url"].as_str().unwrap())
        .collect();
    for path in ["/deck", "/page/open/deck.js", "/page/open/decks.js"] {
        let url = format!("http://{addr}{path}");
        assert!(urls.contains(&url.as_str()), "{urls:?}");
    }
    for request in &requests {
        let all = request.to_string();
        assert!(!all.contains("Mountain") && !all.contains("list="), "{all}");
    }

    let authorize = urls.iter().find(|url| url.contains("/authorize?")).unwrap();
    let code = provider.authorize(authorize, TokenSpec::default());
    let url = url::Url::parse(authorize).unwrap();
    let state = url.query_pairs().find(|(name, _)| name == "state").unwrap();
    let back = format!("http://{addr}/auth/callback?code={code}&state={}", state.1);
    visit(&page, &back).await;
    start_table(&page).await;
    assert_eq!(eval(&page, &boxed(FIRST)).await, json!(list));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_last_eight_decks_are_kept_and_a_name_is_only_text() {
    let live = serve().await;
    let browser = live.browser().await;
    let page = open(&browser, &format!("http://{}/", live.addr), SIZE).await;
    let html = "<img src=x onerror=\"window.__ran = 1\"> & 100% + more";
    for n in 1..9 {
        send_deck(&page, live.addr, &format!("Deck {n}"), "1 Shock").await;
    }
    send_deck(&page, live.addr, html, "1 Shock").await;
    let link = start_table(&page).await;

    // The ninth drops the oldest.
    let names = json!([
        html, "Deck 8", "Deck 7", "Deck 6", "Deck 5", "Deck 4", "Deck 3", "Deck 2"
    ]);
    assert_eq!(eval(&page, NAMED).await, names);
    assert_eq!(count(&page, "#lobby img").await, 0);
    assert_eq!(eval(&page, "window.__ran ?? 0").await, json!(0));

    // The same name again replaces the earlier one, as the newest.
    send_deck(&page, live.addr, "Deck 5", "2 Shock").await;
    assert_eq!(eval(&page, "location.href").await, json!(link));
    until(&page, &format!("{} === '2 Shock'", boxed(FIRST))).await;
    let names = json!([
        "Deck 5", html, "Deck 8", "Deck 7", "Deck 6", "Deck 4", "Deck 3", "Deck 2"
    ]);
    assert_eq!(eval(&page, NAMED).await, names);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_damaged_or_overlong_link_says_so_and_keeps_nothing() {
    let live = serve().await;
    let browser = live.browser().await;
    let home = format!("http://{}/", live.addr);
    let page = open(&browser, &home, SIZE).await;
    // The most that is taken of each.
    let (name, list) = ("n".repeat(200), "x".repeat(32_000));
    send_deck(&page, live.addr, &name, &list).await;
    let before = eval(&page, "localStorage.getItem('decks')").await;
    assert!(before.as_str().unwrap().contains(&name));

    let deck = format!("http://{}/deck", live.addr);
    let damaged = [
        "",
        "#name=A",
        "#list=1%20Shock",
        "#name=&list=1%20Shock",
        "#name=A&list=",
        "#name=A&list=1%20Shock%2",
        "#name=%FF&list=1%20Shock",
    ];
    let damaged = damaged.map(|fragment| (format!("{deck}{fragment}"), "damaged"));
    let long = [
        deck_link(live.addr, "A", &format!("{list}x")),
        deck_link(live.addr, &format!("{name}n"), "1 Shock"),
    ];
    for (url, said) in damaged.into_iter().chain(long.map(|url| (url, "too long"))) {
        follow(&page, &url).await;
        until(&page, &holds("[role=status]", said)).await;
        assert_eq!(eval(&page, "location.pathname").await, json!("/deck"));
        let after = eval(&page, "localStorage.getItem('decks')").await;
        assert_eq!(after, before, "{said}");
        visit(&page, &home).await;
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_deck_sent_in_another_tab_appears_at_the_waiting_table() {
    let live = serve().await;
    let browser = live.browser().await;
    let home = format!("http://{}/", live.addr);
    let waiting = open(&browser, &home, SIZE).await;
    start_table(&waiting).await;
    assert_eq!(eval(&waiting, NAMED).await, json!([]));
    eval(&waiting, "window.__same = true").await;

    // Not at `/`, which would start a table of its own.
    let other = open(&browser, &format!("{home}healthz"), SIZE).await;
    send_deck(&other, live.addr, "Shocks", "1 Shock").await;
    until(&waiting, &format!("{NAMED}.join() === 'Shocks'")).await;
    // The tab that was sent it has made the seat ready, which this one hears.
    until(&waiting, &holds("#lobby .mine", "Ready: 1 cards")).await;
    assert_eq!(eval(&waiting, &boxed(FIRST)).await, json!("1 Shock"));
    assert_eq!(eval(&waiting, "window.__same").await, json!(true));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_removed_deck_stays_removed() {
    let live = serve().await;
    let browser = live.browser().await;
    let page = open(&browser, &format!("http://{}/", live.addr), SIZE).await;
    send_deck(&page, live.addr, "Old", "1 Shock").await;
    send_deck(&page, live.addr, "New", "2 Shock").await;
    start_table(&page).await;

    tap_on(&page, "#lobby [aria-label=\"Remove Old\"]").await;
    until(&page, &format!("{NAMED}.join() === 'New'")).await;
    page.reload().await.unwrap();
    until(&page, &format!("{NAMED}.join() === 'New'")).await;
}

/// Signs `browser` in to the stand-in deckdumpster as `who`.
async fn sign_in_there(browser: &Browser, there: &deckdumpster::StandIn, who: &str) {
    let url = format!("{}/auth/login?who={who}", there.address);
    let page = open(browser, &url, SIZE).await;
    until(&page, &holds("body", "Signed in")).await;
    page.close().await.unwrap();
}

/// The button for the deck of deckdumpster's with this id.
fn their_deck(id: u32) -> String {
    format!("#lobby [data-id=\"{id}\"]")
}

const PICKING: &str = "!!document.querySelector('#lobby .theirs [data-deck]')";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_friends_link_is_one_click_from_ready_with_a_deck_of_ones_own() {
    let dd = deckdumpster::StandIn::start().await;
    let live = serve_with(Some(dd.address.clone())).await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;
    sign_in_there(&ann, &dd, "ann").await;
    sign_in_there(&bo, &dd, "bo").await;

    // Starting asks nothing.
    let mine = open(&ann, &format!("http://{}/", live.addr), SIZE).await;
    until(&mine, PICKING).await;
    let link = eval(&mine, "location.href").await;
    // Pasting is out of the way.
    assert_eq!(eval(&mine, PASTING).await, json!(false));
    until(&mine, &holds("#lobby .seats", "Ann of Dumpster (you)")).await;

    // A name holding HTML is only text.
    assert!(
        text(&mine, &their_deck(1))
            .await
            .contains(deckdumpster::HTML)
    );
    assert_eq!(count(&mine, "#lobby img").await, 0);
    assert_eq!(eval(&mine, "window.__ran ?? 0").await, json!(0));
    assert!(
        text(&mine, &their_deck(1))
            .await
            .contains("Vihaan, Goldwaker")
    );

    // One click to ready, and another deck takes its place.
    tap_on(&mine, &their_deck(1)).await;
    until(&mine, &holds("#lobby .mine", "Ready: 100 cards")).await;
    // No deck is marked a half, so none asks for another.
    assert_eq!(
        count(&mine, "#lobby .halves div, #lobby .theirs em").await,
        0
    );
    tap_on(&mine, &their_deck(2)).await;
    until(&mine, &holds("#lobby .mine", "Ready: 2 cards")).await;
    let chosen = "[...document.querySelectorAll('#lobby [aria-pressed=true]')].map((b) => b.dataset.id).join()";
    assert_eq!(eval(&mine, chosen).await, json!("2"));

    // The box filters the many.
    paste(&mine, "#lobby .filter", "shock").await;
    eval(
        &mine,
        "document.querySelector('#lobby .filter').dispatchEvent(new Event('input'))",
    )
    .await;
    let left = "[...document.querySelectorAll('#lobby .theirs li')].filter((li) => li.checkVisibility()).length";
    assert_eq!(number(&mine, left).await, 1);

    // The friend arrives, is seated and named, and is one click from ready.
    let theirs = open(&bo, link.as_str().unwrap(), SIZE).await;
    until(&theirs, PICKING).await;
    assert_eq!(
        count(&theirs, "#lobby input:not([readonly], .filter)").await,
        0
    );
    assert_eq!(count(&theirs, "#lobby .theirs li").await, 1);
    tap_on(&theirs, &their_deck(3)).await;
    until(&theirs, &holds("#lobby .mine", "Ready: 3 cards")).await;
    for page in [&mine, &theirs] {
        until(page, &holds("#lobby .seats", "Bo")).await;
        let ready = "document.querySelectorAll('#lobby .seats .ready').length === 2";
        until(page, ready).await;
    }

    // A deck with a line the table can't read is put where it can be mended.
    mine.bring_to_front().await.unwrap();
    paste(&mine, "#lobby .filter", "").await;
    eval(
        &mine,
        "document.querySelector('#lobby .filter').dispatchEvent(new Event('input'))",
    )
    .await;
    tap_on(&mine, &their_deck(4)).await;
    until(&mine, &holds("#lobby .wrong", "Line 2")).await;
    assert_eq!(eval(&mine, &boxed(FIRST)).await, json!(deckdumpster::BAD));
    until(
        &theirs,
        "document.querySelectorAll('#lobby .seats .ready').length === 1",
    )
    .await;

    // A name changed in Settings is not written over.
    settings(&mine).await;
    call_yourself(&mine, "Annie").await;
    until(&mine, &holds("#lobby .seats", "Annie (you)")).await;
    mine.reload().await.unwrap();
    until(&mine, PICKING).await;
    // The name is offered again as the decks are read, and refused quietly.
    tap_on(&mine, &their_deck(2)).await;
    until(&mine, &holds("#lobby .mine", "Ready: 2 cards")).await;
    assert!(text(&mine, "#lobby .seats").await.contains("Annie (you)"));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn signing_in_to_deckdumpster_brings_the_decks_without_a_reload() {
    let dd = deckdumpster::StandIn::start().await;
    let live = serve_with(Some(dd.address.clone())).await;
    let host = live.browser_keeping("other").await;
    let mine = open(&host, &format!("http://{}/", live.addr), SIZE).await;
    until(&mine, &there("#lobby .invite input")).await;
    let link = eval(&mine, "location.href").await;

    // A friend's link, followed by someone not signed in to deckdumpster.
    let browser = live.browser().await;
    let page = open(&browser, link.as_str().unwrap(), SIZE).await;
    let button = "!!document.querySelector('#lobby [data-signin]')?.checkVisibility()";
    until(&page, button).await;
    until(&page, &holds("#lobby .seats", "Player 2")).await;
    eval(&page, "window.__same = true").await;

    tap_on(&page, "#lobby [data-signin]").await;
    dd.signed_in().await;
    page.bring_to_front().await.unwrap();
    until(&page, PICKING).await;
    assert_eq!(eval(&page, "window.__same").await, json!(true));
    assert_eq!(eval(&page, button).await, json!(false));
    until(&page, &holds("#lobby .seats", "Ann of Dumpster")).await;
    tap_on(&page, &their_deck(2)).await;
    until(&page, &holds("#lobby .mine", "Ready: 2 cards")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn without_decks_from_deckdumpster_a_line_says_why_and_pasting_works() {
    let dd = deckdumpster::StandIn::start().await;
    // An address that answers nothing: its port is held, and each connection closed as it arrives.
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gone = format!("http://{}", closed.local_addr().unwrap());
    tokio::spawn(async move { while closed.accept().await.is_ok() {} });
    let cases = [
        (gone, None, "deckdumpster can't be reached."),
        (
            dd.address.clone(),
            Some("outsider"),
            "deckdumpster can't be reached.",
        ),
        (
            dd.address.clone(),
            Some("new"),
            "You have no decks in deckdumpster yet.",
        ),
    ];
    for (n, (address, who, line)) in cases.into_iter().enumerate() {
        let live = serve_with(Some(address)).await;
        let browser = live.browser().await;
        if let Some(who) = who {
            sign_in_there(&browser, &dd, who).await;
        }
        let page = open(&browser, &format!("http://{}/", live.addr), SIZE).await;
        until(&page, &holds("#lobby .said", line)).await;
        tap_on(&page, "#lobby summary").await;
        paste(&page, &format!("{FIRST} textarea"), "1 Shock").await;
        tap_on(&page, "#lobby [data-use]").await;
        until(&page, &holds("#lobby .mine", "Ready: 1 cards")).await;
        assert_eq!(count(&page, "#lobby [data-deck]").await, 0, "case {n}");
    }
}

/// The names of the halves picked, first then second.
const HALVES: &str = "[...document.querySelectorAll('#lobby .halves b')].map((b) => b.textContent)";
/// The decks of deckdumpster's there are to click.
const OPEN_DECKS: &str = "[...document.querySelectorAll('#lobby .theirs [data-deck]')].filter((b) => b.checkVisibility()).map((b) => Number(b.dataset.id))";

/// Waits for these halves to be picked at `page`, and for `ready` seats to be ready.
async fn picked(page: &Page, halves: &[&str], ready: usize) {
    let js = format!(
        "JSON.stringify({HALVES}) === JSON.stringify({}) && document.querySelectorAll('#lobby .seats .ready').length === {ready}",
        json!(halves)
    );
    until(page, &js).await;
}

/// Takes out the first half, at 0, or the second.
async fn take_out(page: &Page, n: usize) {
    tap_on(page, &format!("#lobby [data-out=\"{n}\"]")).await;
}

/// Lets chance give `roll`, and asks to be surprised.
async fn surprise(page: &Page, roll: f64) {
    eval(page, &format!("Math.random = () => {roll}")).await;
    tap_on(page, "#lobby [data-surprise]").await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn two_halves_are_one_deck_and_one_is_none() {
    let dd = deckdumpster::StandIn::start().await;
    let live = serve_with(Some(dd.address.clone())).await;
    let ann = live.browser().await;
    let bo = live.browser_keeping("other").await;
    sign_in_there(&ann, &dd, "jo").await;
    sign_in_there(&bo, &dd, "bo").await;
    let mine = open(&ann, &format!("http://{}/", live.addr), SIZE).await;
    until(&mine, PICKING).await;
    assert_eq!(count(&mine, "#lobby .theirs em").await, 3);

    // A whole deck, then a half: the seat is no longer ready with the old one.
    tap_on(&mine, &their_deck(23)).await;
    until(&mine, &holds("#lobby .mine", "Ready: 2 cards")).await;
    // The whole deck's button is gone once a half is picked.
    tap_on(&mine, &their_deck(20)).await;
    picked(&mine, &["Goblins"], 0).await;
    assert_eq!(eval(&mine, OPEN_DECKS).await, json!([21, 22]));
    assert!(text(&mine, "#lobby .halves").await.contains("Pick another"));

    mine.reload().await.unwrap();
    until(&mine, PICKING).await;
    picked(&mine, &["Goblins"], 0).await;

    // Surprise me gives another half, whichever way chance falls.
    surprise(&mine, 0.0).await;
    picked(&mine, &["Goblins", "Soldiers"], 1).await;
    take_out(&mine, 1).await;
    picked(&mine, &["Goblins"], 0).await;
    surprise(&mine, 0.999).await;
    picked(&mine, &["Goblins", "Shock"], 1).await;

    // Taking out the first leaves the other as the first.
    take_out(&mine, 0).await;
    picked(&mine, &["Shock"], 0).await;
    take_out(&mine, 0).await;
    picked(&mine, &[], 0).await;
    assert_eq!(eval(&mine, OPEN_DECKS).await, json!([20, 21, 22, 23]));
    tap_on(&mine, &their_deck(23)).await;
    until(&mine, &holds("#lobby .mine", "Ready: 2 cards")).await;

    // Another clicked replaces the second, and both are in one library.
    tap_on(&mine, &their_deck(20)).await;
    picked(&mine, &["Goblins"], 0).await;
    tap_on(&mine, &their_deck(22)).await;
    picked(&mine, &["Goblins", "Shock"], 1).await;
    tap_on(&mine, &their_deck(21)).await;
    picked(&mine, &["Goblins", "Soldiers"], 1).await;
    let ready = "Ready: Goblins and Soldiers, 40 cards";
    until(&mine, &holds("#lobby .mine", ready)).await;
    mine.reload().await.unwrap();
    until(&mine, &holds("#lobby .mine", ready)).await;

    let link = eval(&mine, "location.href").await;
    let theirs = open(&bo, link.as_str().unwrap(), SIZE).await;
    until(&theirs, PICKING).await;
    tap_on(&theirs, &their_deck(3)).await;
    picked(&theirs, &[], 2).await;
    mine.bring_to_front().await.unwrap();
    let begin = "document.querySelector('#lobby [data-begin]').disabled === false";
    until(&mine, begin).await;
    tap_on(&mine, "#lobby [data-begin]").await;
    let first = winner(&mine).await;
    let chooser = if first == 0 { &mine } else { &theirs };
    chooser.bring_to_front().await.unwrap();
    tap_on(chooser, "#opening button").await;
    for page in [&theirs, &mine] {
        page.bring_to_front().await.unwrap();
        until(page, &there(KEEP)).await;
        tap_on(page, KEEP).await;
    }
    until(&mine, "document.querySelectorAll('#hand .hc').length === 7").await;
    assert_eq!(pile_count(&mine, "library", 0).await, 33);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn halves_sent_by_link_are_joined_by_another_link_a_kept_one_or_a_paste() {
    let goblins = include_str!("../../deck/tests/lists/goblins.txt");
    let soldiers = include_str!("../../deck/tests/lists/soldiers.txt");
    let live = serve().await;
    let browser = live.browser().await;
    let home = format!("http://{}/", live.addr);
    let half = |name: &str, list: &str| format!("{}&half=1", deck_link(live.addr, name, list));
    let send_half = async |page: &Page, name: &str, list: &str| {
        follow(page, &half(name, list)).await;
        let on = "location.pathname !== '/deck' && !!document.querySelector('#lobby textarea')";
        until(page, on).await;
    };

    // With none waiting it is the first, and there is nothing to be surprised with.
    let page = open(&browser, &home, SIZE).await;
    send_half(&page, "Goblins", goblins).await;
    start_table(&page).await;
    picked(&page, &["Goblins"], 0).await;
    assert!(
        text(&page, "#lobby .halves")
            .await
            .contains("no other half")
    );
    assert_eq!(count(&page, "#lobby [data-surprise]").await, 0);
    assert_eq!(eval(&page, &boxed(FIRST)).await, json!(goblins));
    // Sent again it is still the one.
    send_half(&page, "Goblins", goblins).await;
    picked(&page, &["Goblins"], 0).await;

    // With one waiting, a link opened in another tab brings the second.
    // Not at `/`, which would start a table of its own.
    let other = open(&browser, &format!("{home}healthz"), SIZE).await;
    send_half(&other, "Soldiers", soldiers).await;
    picked(&other, &["Goblins", "Soldiers"], 1).await;
    page.bring_to_front().await.unwrap();
    picked(&page, &["Goblins", "Soldiers"], 1).await;
    let both = "Ready: Goblins and Soldiers, 40 cards";
    until(&page, &holds("#lobby .mine", both)).await;
    other.close().await.unwrap();

    // With two picked, another starts a new pair.
    send_half(&page, "Shock", "1 Shock").await;
    picked(&page, &["Shock"], 0).await;
    // Only the other halves are listed, and a kept one is the second.
    let listed = "[...document.querySelectorAll('#lobby .sent [data-put]')].map((b) => b.firstChild.textContent.trim())";
    assert_eq!(eval(&page, listed).await, json!(["Soldiers", "Goblins"]));
    tap_on(&page, "#lobby .sent li:nth-child(2) [data-put]").await;
    picked(&page, &["Shock", "Goblins"], 1).await;

    // Or it is pasted beside the first, which alone is not sent.
    take_out(&page, 1).await;
    picked(&page, &["Shock"], 0).await;
    // The button waits while the seat's deck is taken back, and is below the fold.
    let use_these = "document.querySelector('#lobby [data-use]')";
    until(&page, &format!("!{use_these}.disabled")).await;
    eval(&page, &format!("{use_these}.scrollIntoView()")).await;
    tap_on(&page, "#lobby [data-use]").await;
    let wanted = "Paste the second half";
    until(&page, &holds("#lobby .mine", wanted)).await;
    paste(&page, &format!("{SECOND} textarea"), "2 Shock").await;
    assert_ready(&page, "3 cards").await;
    picked(&page, &[], 1).await;

    // A whole deck takes the place of a half.
    send_half(&page, "Goblins", goblins).await;
    picked(&page, &["Goblins"], 0).await;
    send_deck(&page, live.addr, "Whole", "2 Shock").await;
    until(&page, &holds("#lobby .mine", "Ready: 2 cards")).await;
    picked(&page, &[], 1).await;
}

/// An iPad held sideways.
const IPAD: [u32; 2] = [1180, 746];

/// The last finger lifting, or the browser taking the touch. Chrome wants the empty list, which
/// chromiumoxide leaves out of its own message.
#[derive(Debug, Serialize)]
struct NoFingers {
    r#type: &'static str,
    #[serde(rename = "touchPoints")]
    fingers: [(); 0],
}

impl Method for NoFingers {
    fn identifier(&self) -> MethodId {
        DispatchTouchEventParams::IDENTIFIER.into()
    }
}

impl CdpCommand for NoFingers {
    type Response = Value;
}

/// One change to the fingers on the screen: `fingers` are all those down after it.
async fn touch(page: &Page, kind: DispatchTouchEventType, fingers: &[Point]) {
    if fingers.is_empty() {
        let none = NoFingers {
            r#type: if kind == DispatchTouchEventType::TouchCancel {
                "touchCancel"
            } else {
                "touchEnd"
            },
            fingers: [],
        };
        page.execute(none).await.unwrap();
        return;
    }
    let points = fingers.iter().enumerate().map(|(n, at)| {
        let mut finger = TouchPoint::new(at.x, at.y);
        finger.id = Some(n as f64);
        finger
    });
    let event = DispatchTouchEventParams::new(kind, points.collect());
    page.execute(event).await.unwrap();
}

async fn finger_down(page: &Page, at: Point) {
    touch(page, DispatchTouchEventType::TouchStart, &[at]).await;
}

async fn finger_to(page: &Page, at: Point) {
    touch(page, DispatchTouchEventType::TouchMove, &[at]).await;
}

async fn finger_up(page: &Page) {
    touch(page, DispatchTouchEventType::TouchEnd, &[]).await;
}

async fn finger_drag(page: &Page, from: Point, to: Point) {
    finger_down(page, from).await;
    finger_to(page, by(from, (to.x - from.x) / 2.0, (to.y - from.y) / 2.0)).await;
    finger_to(page, to).await;
    finger_up(page).await;
}

/// A page on an iPad. A press is never long enough to be a hold until the test says so.
async fn ipad(browser: &Browser, url: impl Into<Address>) -> Page {
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(IPAD[0], IPAD[1], 1.0, false);
    page.execute(screen).await.unwrap();
    page.execute(SetTouchEmulationEnabledParams::new(true))
        .await
        .unwrap();
    visit(&page, url).await;
    until(&page, DRAWN).await;
    eval(&page, "window.hold = 3600000").await;
    page
}

fn in_hand(name: &str) -> String {
    format!("#hand .slot:has([aria-label=\"{name}\"])")
}

/// Nothing is picked up, lit or faded.
const PUT_DOWN: &str = "!document.querySelector('.ghost, .over, .target, body.dragging') && document.querySelector('#box').hidden && [...document.querySelectorAll('#table [data-ids]')].every((e) => !e.style.opacity && !e.parentElement.style.opacity)";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_finger_drags_cards_from_the_hand_and_a_cancelled_touch_changes_nothing() {
    let live = serve().await;
    let browser = live.browser().await;
    let other = live.browser_keeping("other").await;
    let table = live.table(dealt(2, false));
    let theirs = seated(&other, live.url(&table, 1)).await;
    let page = ipad(&browser, live.url(&table, 0)).await;
    let greaves = "Lightning Greaves";
    let grave = "#me [data-pile=\"graveyard:0\"]";
    let buried = format!("+document.querySelector(`{grave} b`).textContent");
    let held = count(&page, "#hand .hc").await;

    // The browser takes the touch back in the middle of a drag, and of a box.
    for from in [in_hand(greaves), card("Sol Ring")] {
        let from = centre(&page, &from).await;
        let to = bare(&page, "#me .field").await;
        finger_down(&page, from).await;
        finger_to(&page, to).await;
        until(&page, &there(".ghost")).await;
        touch(&page, DispatchTouchEventType::TouchCancel, &[]).await;
        until(&page, PUT_DOWN).await;
        hand_down(&page).await;
    }
    let empty = bare(&page, "#me .field").await;
    finger_down(&page, empty).await;
    finger_to(&page, by(empty, 60.0, 30.0)).await;
    until(&page, "!document.querySelector('#box').hidden").await;
    touch(&page, DispatchTouchEventType::TouchCancel, &[]).await;
    until(&page, PUT_DOWN).await;
    assert_eq!(count(&page, "#hand .hc").await, held);
    assert_eq!(count(&page, ".tile.sel").await, 0);

    // The next drag works, and a second finger put down on the way is nothing.
    let from = centre(&page, &in_hand(greaves)).await;
    let to = bare(&page, "#me .field").await;
    finger_down(&page, from).await;
    finger_to(&page, to).await;
    until(&page, &there(".ghost")).await;
    let second = centre(&page, &card("Sol Ring")).await;
    touch(&page, DispatchTouchEventType::TouchStart, &[to, second]).await;
    finger_to(&page, to).await;
    assert_eq!(count(&page, ".ghost").await, 1);
    finger_up(&page).await;
    until(&page, &there(&card(greaves))).await;
    let across = format!("#opps .tile[aria-label=\"{greaves}\"]");
    until(&theirs, &there(&across)).await;

    // To a pile, which the hand covers until it has gone down.
    hand_down(&page).await;
    let to = centre(&page, &format!("{grave} .img")).await;
    let from = centre(&page, &in_hand("Boros Charm")).await;
    finger_down(&page, from).await;
    finger_to(&page, by(from, 0.0, -60.0)).await;
    until(&page, &there(".ghost")).await;
    hand_down(&page).await;
    finger_to(&page, to).await;
    finger_up(&page).await;
    until(&page, &format!("{buried} === 1")).await;
    hand_down(&page).await;

    // Along the board.
    let before = places(&page).await;
    let ring = ids(&page, &card("Sol Ring")).await.remove(0);
    let from = centre(&page, &card("Sol Ring")).await;
    finger_drag(&page, from, by(from, 40.0, -30.0)).await;
    until(&page, STILL).await;
    let after = places(&page).await;
    moved(&before, &after, &ring, [40.0, -30.0]);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_finger_held_on_a_card_shows_it_large_and_a_tap_opens_its_menu() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = dealt(2, false);
    add(&mut state, 0, Graveyard, "Big Score");
    let table = live.table(state);
    let page = ipad(&browser, live.url(&table, 0)).await;
    let words = shown("#peek");
    let closed = format!("{words} === ''");
    let buttons = async || count(&page, "#bar button").await;

    // A short tap opens the menu.
    let ring = card("Sol Ring");
    let at = centre(&page, &ring).await;
    finger_down(&page, at).await;
    finger_up(&page).await;
    until(&page, "!!document.querySelector('#bar button')").await;
    let menu = buttons().await;

    // Held, a card that is picked and has its menu open shows too, and stays picked.
    eval(&page, "delete window.hold").await;
    finger_down(&page, at).await;
    until(&page, &format!("{words}.includes('Sol Ring')")).await;
    // Once it is open the finger may wander, and nothing is dragged.
    finger_to(&page, by(at, 80.0, -60.0)).await;
    assert_eq!(count(&page, ".ghost").await, 0);
    assert_eq!(count(&page, "#peek:not([hidden])").await, 1);
    // The browser's long press opens no card menu.
    let long = format!(
        "document.querySelector(`{ring}`).dispatchEvent(new PointerEvent('contextmenu', {{ bubbles: true, cancelable: true, pointerType: 'touch' }}))"
    );
    assert_eq!(eval(&page, &long).await, json!(false));
    assert_eq!(count(&page, "#pop:not([hidden])").await, 0);
    finger_up(&page).await;
    until(&page, &closed).await;
    assert_eq!(buttons().await, menu);
    press(&page, "Escape").await;
    assert_eq!(buttons().await, 0);

    // A cancelled touch closes it.
    finger_down(&page, centre(&page, &ring).await).await;
    until(&page, &format!("{words}.includes('Sol Ring')")).await;
    touch(&page, DispatchTouchEventType::TouchCancel, &[]).await;
    until(&page, &closed).await;

    // In play, in hand and on top of a pile, lifting does nothing but close it.
    eval(&page, "window.hold = 0").await;
    for (css, name) in [
        (ring.clone(), "Sol Ring"),
        (in_hand("Boros Charm"), "Boros Charm"),
        ("#me [data-pile=\"graveyard:0\"] .img".into(), "Big Score"),
    ] {
        let at = centre(&page, &css).await;
        finger_down(&page, at).await;
        until(&page, &format!("{words}.includes(`{name}`)")).await;
        finger_up(&page).await;
        until(&page, &closed).await;
        assert_eq!(buttons().await, 0, "{name}");
        assert_eq!(count(&page, "#pop:not([hidden])").await, 0, "{name}");
        assert_eq!(count(&page, "dialog[open]").await, 0, "{name}");
        assert_eq!(count(&page, ".tile.sel").await, 0, "{name}");
        // The hand stays up after a finger lifts from it, over the pile, until one goes elsewhere.
        let empty = bare(&page, "#me .field").await;
        finger_down(&page, empty).await;
        finger_up(&page).await;
        hand_down(&page).await;
    }
}

const BACK_SMALL: &str =
    "https://backs.scryfall.io/small/0/a/0aeebaf5-8c7d-4636-9e82-8c27447861f7.jpg";
const BACK_NORMAL: &str =
    "https://backs.scryfall.io/normal/0/a/0aeebaf5-8c7d-4636-9e82-8c27447861f7.jpg";

/// Answers for Scryfall's card backs in `page`, with a plain green picture or, unless `served`,
/// with a failure. Gives the addresses asked for.
async fn stand_in_backs(page: &Page, served: bool) -> Arc<Mutex<Vec<String>>> {
    // <svg xmlns="http://www.w3.org/2000/svg" width="146" height="204"><rect width="146" height="204" fill="#0f0"/></svg>
    const GREEN: &str = "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIxNDYiIGhlaWdodD0iMjA0Ij48cmVjdCB3aWR0aD0iMTQ2IiBoZWlnaHQ9IjIwNCIgZmlsbD0iIzBmMCIvPjwvc3ZnPg==";
    let mut paused = page.event_listener::<EventRequestPaused>().await.unwrap();
    let pattern = RequestPattern {
        url_pattern: Some("https://backs.scryfall.io/*".into()),
        resource_type: None,
        request_stage: None,
    };
    let enable = FetchEnableParams::builder().pattern(pattern).build();
    page.execute(enable).await.unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (kept, page) = (asked.clone(), page.clone());
    tokio::spawn(async move {
        while let Some(event) = paused.next().await {
            kept.lock().unwrap().push(event.request.url.clone());
            let id = event.request_id.clone();
            if served {
                let mut answer = FulfillRequestParams::new(id, 200);
                answer.response_headers =
                    Some(vec![HeaderEntry::new("content-type", "image/svg+xml")]);
                answer.body = Some(GREEN.to_string().into());
                page.execute(answer).await.unwrap();
            } else {
                let answer = FailRequestParams::new(id, ErrorReason::Failed);
                page.execute(answer).await.unwrap();
            }
        }
    });
    asked
}

async fn shot(page: &Page, css: &str) -> Vec<u8> {
    until(page, STILL).await;
    let element = page.find_element(css).await.unwrap();
    element
        .screenshot(CaptureScreenshotFormat::Png)
        .await
        .unwrap()
}

/// How far apart two screenshots of one size are: the mean difference of a colour, out of 255.
/// Their bytes are not compared, as Chrome does not always smooth an edge the same way twice.
async fn difference(page: &Page, a: &[u8], b: &[u8]) -> f64 {
    let js = format!(
        "(async () => {{
          const pixels = async (png) => {{
            const image = await createImageBitmap(new Blob([new Uint8Array(png)]));
            const canvas = new OffscreenCanvas(image.width, image.height).getContext('2d');
            canvas.drawImage(image, 0, 0);
            return canvas.getImageData(0, 0, image.width, image.height).data;
          }};
          const a = await pixels({a:?}), b = await pixels({b:?});
          if (a.length !== b.length) return 255;
          return a.reduce((sum, v, i) => sum + Math.abs(v - b[i]), 0) / (a.length * 3 / 4);
        }})()"
    );
    eval(page, &js).await.as_f64().unwrap()
}

/// The back at `css` asks for `address`, over the drawn one, which is what shows unless the
/// picture was `served`.
async fn assert_back(page: &Page, css: &str, address: &str, served: bool) {
    until(page, &there(css)).await;
    let image = format!("getComputedStyle(document.querySelector(`{css}`)).backgroundImage");
    let image = eval(page, &image).await;
    let image = image.as_str().unwrap();
    let layers = format!("url(\"{address}\"), radial-gradient(");
    assert!(image.starts_with(&layers), "{css}: {image}");

    // The reference has a first layer that paints nothing, as a failed picture does.
    let drawn = "document.head.insertAdjacentHTML('beforeend', '<style id=drawn>*{--back:url(data:,),var(--drawn)!important;--back-large:url(data:,),var(--drawn)!important}.tile.down .art{background:url(data:,),var(--drawn)!important}</style>')";
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        eval(page, drawn).await;
        let reference = shot(page, css).await;
        eval(page, "document.querySelector('#drawn').remove()").await;
        let far = difference(page, &shot(page, css).await, &reference).await;
        // The stand-in is bright green, far from the drawn brown.
        if if served { far > 20.0 } else { far < 2.0 } {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{css}: {far} from the drawn back, with the picture served: {served}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn every_card_back_is_scryfalls_and_the_drawn_one_shows_without_it() {
    let live = serve().await;
    let mut state = dealt(2, false);
    for seat in [0, 1, 0, 1] {
        add(&mut state, seat, Library, "Swamp");
    }
    let hidden = add(&mut state, 1, Battlefield, "Sol Ring");
    let exiled = add(&mut state, 1, Exile, "Sol Ring");
    for id in [hidden, exiled] {
        let o = state.objects.get_mut(&id).unwrap();
        o.facts.insert("face_down".into(), fact(1));
        let secret = json!({ "art": "/pictures/secret.jpg", "image": "/pictures/full/secret.jpg" });
        o.facts.insert("pictures".into(), fact(secret));
        o.looks = Default::default();
        o.card_known = Known::Only([1].into());
    }
    for served in [true, false] {
        let browser = live.browser_keeping(&format!("served-{served}")).await;
        let table = live.table(state.clone());
        let theirs = open(&browser, live.url(&table, 1), [1440, 800]).await;
        until(&theirs, DRAWN).await;
        let page = open(&browser, "about:blank", [1440, 800]).await;
        let asked = stand_in_backs(&page, served).await;
        let sent = requests(&page).await;
        visit(&page, live.url(&table, 0)).await;
        until(&page, DRAWN).await;
        page.bring_to_front().await.unwrap();

        let library = "#me .pile[data-pile=\"library:0\"] .img";
        assert_back(&page, library, BACK_SMALL, served).await;
        let held = ".seat[data-seat=\"1\"] .back";
        assert_back(&page, held, BACK_SMALL, served).await;
        let down = ".seat[data-seat=\"1\"] .tile.down";
        assert_back(&page, &format!("{down} .art"), BACK_NORMAL, served).await;

        // Shown whole.
        point(&page, &format!("{down} h6")).await;
        assert_back(&page, "#peek .full .b", BACK_NORMAL, served).await;
        page.move_mouse(Point { x: 2.0, y: 2.0 }).await.unwrap();

        // A card the other player draws is a back on its way.
        let watch = "window.__moved = []; new MutationObserver((all) => all.forEach((m) => m.addedNodes.forEach((n) => n.classList.contains('back') && window.__moved.push(getComputedStyle(n).backgroundImage)))).observe(document.querySelector('#fx'), { childList: true })";
        eval(&page, watch).await;
        theirs.bring_to_front().await.unwrap();
        press(&theirs, "d").await;
        page.bring_to_front().await.unwrap();
        until(&page, "window.__moved.length > 0").await;
        let moved = eval(&page, "window.__moved[0]").await;
        let layers = format!("url(\"{BACK_SMALL}\"), radial-gradient(");
        assert!(moved.as_str().unwrap().starts_with(&layers), "{moved}");

        // A card this seat can't see, in a pile looked through.
        tap_on(&page, "[data-pile='exile:1'] .img").await;
        assert_back(&page, "#dlg .card .b", BACK_NORMAL, served).await;

        let mut asked = asked.lock().unwrap().clone();
        asked.sort();
        asked.dedup();
        assert_eq!(asked, [BACK_NORMAL, BACK_SMALL]);
        // Nothing this seat asked for says which card lies face down.
        for request in sent.lock().unwrap().iter() {
            let url = request["url"].as_str().unwrap();
            assert!(!url.contains("secret"), "{url}");
        }
    }
}

/// The notice is whole, small, under the panel and on the screen once scrolled to the bottom.
const NOTICE_AT_BOTTOM: &str = "(() => { const lobby = document.querySelector('#lobby'), n = lobby.querySelector('.notice'); lobby.scrollTop = lobby.scrollHeight; const r = n.getBoundingClientRect(), p = lobby.querySelector('.panel').getBoundingClientRect(); return parseFloat(getComputedStyle(n).fontSize) < 14 && r.top >= p.bottom && r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight && innerHeight - r.bottom <= 30; })()";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_start_page_carries_the_fan_content_notice() {
    const NOTICE: &str = "remote-magic is unofficial Fan Content permitted under the Fan Content Policy. Not approved/endorsed by Wizards. Portions of the materials used are property of Wizards of the Coast. ©Wizards of the Coast LLC.";
    assert!(include_str!("../../../README.md").contains(NOTICE));
    let live = serve().await;
    let browser = live.browser().await;
    for size in [[1440, 900], [390, 844]] {
        // `/?left` stays put; `/` goes on to a table that waits.
        for (path, there_yet) in [
            ("?left", "!!document.querySelector('#lobby [data-new]')"),
            ("", PASTING),
        ] {
            let url = format!("http://{}/{path}", live.addr);
            let page = open(&browser, &url, size).await;
            until(&page, there_yet).await;
            until(&page, &holds("#lobby .notice", NOTICE)).await;
            until(&page, NOTICE_AT_BOTTOM).await;
        }
    }
}

const ARRANGED: [&str; 5] = [
    "Mount Doom",
    "Mirror Entity",
    "Boros Charm",
    "Deadly Dispute",
    "Lightning Greaves",
];

/// A hand of five to put in order, and a card to draw.
fn to_arrange() -> State {
    let mut state = players(2);
    add(&mut state, 0, Battlefield, "Swamp");
    add(&mut state, 0, Library, "Sol Ring");
    for name in ARRANGED {
        add(&mut state, 0, Hand, name);
    }
    state
}

/// `ARRANGED` in the order of `at`.
fn in_order(at: &[usize]) -> Vec<String> {
    at.iter().map(|&n| ARRANGED[n].to_string()).collect()
}

async fn hand_of(page: &Page) -> Vec<String> {
    serde_json::from_value(eval(page, NAMES_HELD).await).unwrap()
}

async fn holds_hand(page: &Page, names: &[String]) {
    let names = serde_json::to_string(names).unwrap();
    until(
        page,
        &format!("JSON.stringify({NAMES_HELD}) === JSON.stringify({names})"),
    )
    .await;
}

/// Where the middle of each card of the hand stands, by its place in the row.
async fn middles(page: &Page) -> Vec<f64> {
    let tucked: Vec<[f64; 2]> = serde_json::from_value(eval(page, TUCKED).await).unwrap();
    tucked.into_iter().map(|[_, middle]| middle).collect()
}

/// The one card of the hand that is up, or -1.
const UP: &str = "(() => { const all = [...document.querySelectorAll('#hand .slot')], up = all.filter((s) => getComputedStyle(s).zIndex !== 'auto'); return up.length === 1 ? all.indexOf(up[0]) : -1; })()";
/// Where in the row the gap of the card held is, or -1 without a gap.
const GAP: &str = "(() => { const all = [...document.querySelectorAll('#hand .slot')], at = all.findIndex((s) => s.matches('.held')); return at >= 0 && getComputedStyle(all[at].querySelector('.hc')).opacity === '0' ? at : -1; })()";
/// Nothing is left of a card that was held in the hand.
const LET_GO: &str = "!document.querySelector('.ghost, .held, body.dragging') && [...document.querySelectorAll('#hand .slot')].every((s) => !s.firstElementChild.style.opacity)";

async fn move_held(page: &Page, at: Point) {
    mouse(page, DispatchMouseEventType::MouseMoved, at, true, 0).await;
}

async fn let_go(page: &Page, at: Point) {
    mouse(page, DispatchMouseEventType::MouseReleased, at, false, 0).await;
}

/// Reaches for the `nth` card of the hand `across` pixels into what shows of it, and presses there.
/// Says where, and how far that is from the middle of the card.
async fn take(page: &Page, nth: usize, across: f64) -> (Point, f64) {
    let away = Point { x: 583.0, y: 20.0 };
    mouse(page, DispatchMouseEventType::MouseMoved, away, false, 0).await;
    hand_down(page).await;
    let tucked: Vec<[f64; 2]> = serde_json::from_value(eval(page, TUCKED).await).unwrap();
    let at = Point {
        x: tucked[nth][0] + across,
        y: f64::from(SIZE[1]) - 20.0,
    };
    mouse(page, DispatchMouseEventType::MouseMoved, at, false, 0).await;
    until(page, &format!("{HAND_DONE} && {UP} === {nth}")).await;
    let middle = centre(page, &format!("#hand .slot:nth-child({}) .hc", nth + 1)).await;
    mouse(page, DispatchMouseEventType::MousePressed, at, true, 0).await;
    (at, at.x - middle.x)
}

/// Drags the `from`th card of the hand to the `to`th place, and lets it go there.
async fn rearrange(page: &Page, from: usize, to: usize) {
    let (at, off) = take(page, from, 30.0).await;
    let goal = Point {
        x: middles(page).await[to] + off,
        y: at.y,
    };
    // Past the slop even where it is to stay.
    move_held(page, by(at, 12.0, 0.0)).await;
    move_held(page, goal).await;
    assert_eq!(number(page, GAP).await, to as i64, "{from} to {to}");
    assert_eq!(count(page, ".hc.ghost").await, 1);
    let raised = "!document.querySelector('body.dragging') && document.querySelector('.hc.ghost').offsetWidth > 190";
    assert_eq!(eval(page, raised).await, json!(true), "{from} to {to}");
    let_go(page, goal).await;
    until(page, LET_GO).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_card_dragged_along_the_hand_stays_where_it_is_put_and_only_this_browser_knows() {
    let live = serve().await;
    let browser = live.browser().await;
    let mut state = to_arrange();
    // Added last, so that the hand's ids are those of any other table to arrange.
    add(&mut state, 0, Battlefield, "Plains");
    let table = live.table(state);
    let theirs = view_of(&live, &table, 1).await;
    let page = slow(&browser, live.url(&table, 0)).await;
    holds_hand(&page, &in_order(&[0, 1, 2, 3, 4])).await;
    let sent = requests(&page).await;
    let keep = r#"window.__sent = []; const send = WebSocket.prototype.send;
      WebSocket.prototype.send = function (m) { if (!m.includes('"pong"')) window.__sent.push(m); send.call(this, m); };"#;
    eval(&page, keep).await;

    for (from, to, order) in [
        (0, 4, [1, 2, 3, 4, 0]),
        (4, 0, [0, 1, 2, 3, 4]),
        (1, 2, [0, 2, 1, 3, 4]),
        (2, 2, [0, 2, 1, 3, 4]),
    ] {
        rearrange(&page, from, to).await;
        assert_eq!(hand_of(&page).await, in_order(&order), "{from} to {to}");
    }
    assert_eq!(eval(&page, "window.__sent").await, json!([]));
    // The held card's picture is fetched again, as any card drawn is, and nothing else is.
    for request in sent.lock().unwrap().iter() {
        let picture = request["url"].as_str().unwrap().contains("/pictures/");
        assert!(picture && request["method"] == "GET", "{request}");
    }
    assert_eq!(view_of(&live, &table, 1).await, theirs);

    // While a card is held in the raised hand, what is under it opens no close-up and the action
    // bar stays away.
    click(&page, centre(&page, &card("Swamp")).await, 1).await;
    let bar = "getComputedStyle(document.querySelector('#bar')).display !== 'none'";
    until(&page, bar).await;
    let (at, _) = take(&page, 0, 30.0).await;
    let under = centre(&page, &card("Plains")).await;
    move_held(&page, by(at, 12.0, 0.0)).await;
    move_held(&page, under).await;
    assert_eq!(count(&page, "#hand .held").await, 1);
    // Longer than a close-up waits before it opens.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(count(&page, "#peek:not([hidden])").await, 0);
    assert_eq!(eval(&page, bar).await, json!(false));
    move_held(&page, at).await;
    let_go(&page, at).await;
    until(&page, LET_GO).await;

    // Hands only looked at, however many, do not push out one that was arranged.
    let look = "(async () => { const { arrived } = await import('/page/arrange.js'); for (let seat = 10; seat < 30; seat++) arrived(seat, [seat]); })()";
    eval(&page, look).await;
    visit(&page, live.url(&table, 0)).await;
    until(&page, DRAWN).await;
    holds_hand(&page, &in_order(&[0, 2, 1, 3, 4])).await;
    // Another table's hand, of the same cards, is not put in this one's order.
    let another = live.table(to_arrange());
    visit(&page, live.url(&another, 0)).await;
    until(&page, DRAWN).await;
    holds_hand(&page, &in_order(&[0, 1, 2, 3, 4])).await;
    visit(&page, live.url(&table, 0)).await;
    until(&page, DRAWN).await;
    holds_hand(&page, &in_order(&[0, 2, 1, 3, 4])).await;

    // A drawn card goes to the right end.
    press(&page, "d").await;
    let mut drawn = in_order(&[0, 2, 1, 3, 4]);
    drawn.push("Sol Ring".into());
    holds_hand(&page, &drawn).await;
    settled(&page).await;

    // So does one played and put back, whether by Undo or by hand.
    take(&page, 0, 30.0).await;
    let field = bare(&page, "#me .field").await;
    move_held(&page, field).await;
    let_go(&page, field).await;
    until(&page, &there(&card("Mount Doom"))).await;
    settled(&page).await;
    press(&page, "z").await;
    until(&page, &gone(&card("Mount Doom"))).await;
    drawn.rotate_left(1);
    holds_hand(&page, &drawn).await;
    settled(&page).await;

    take(&page, 1, 30.0).await;
    move_held(&page, field).await;
    let_go(&page, field).await;
    let second = drawn.remove(1);
    until(&page, &there(&card(&second))).await;
    settled(&page).await;
    let from = centre(&page, &card(&second)).await;
    let left = Point {
        x: middles(&page).await[0],
        y: f64::from(SIZE[1]) - 20.0,
    };
    drag(&page, from, left, 0).await;
    settled(&page).await;
    drawn.push(second);
    holds_hand(&page, &drawn).await;
}

/// Taken near either edge and let go off the middle of the gap, the card stays the one that is up.
#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_card_let_go_in_the_hand_is_the_one_up_until_the_pointer_goes_on() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(to_arrange());
    let page = slow(&browser, live.url(&table, 0)).await;
    holds_hand(&page, &in_order(&[0, 1, 2, 3, 4])).await;
    let shows = eval(&page, TUCKED).await;
    let tucked: Vec<[f64; 2]> = serde_json::from_value(shows).unwrap();
    let shown = tucked[1][0] - tucked[0][0];

    for across in [4.0, shown - 4.0] {
        for (aside, way) in [(-25.0, 1.0), (25.0, -1.0), (-25.0, -1.0), (25.0, 1.0)] {
            let what = format!("taken {across} in, let go {aside} aside, going {way}");
            let (at, off) = take(&page, 1, across).await;
            let mut x = middles(&page).await[2] + off + aside;
            let to = |x| Point { x, y: at.y };
            move_held(&page, to(x)).await;
            let_go(&page, to(x)).await;
            assert_eq!(number(&page, UP).await, 2, "{what}");
            for nudge in [4.0, -4.0, 0.0] {
                mouse(
                    &page,
                    DispatchMouseEventType::MouseMoved,
                    to(x + nudge),
                    false,
                    0,
                )
                .await;
                assert_eq!(number(&page, UP).await, 2, "{what}: {nudge}");
            }
            let mut up = 2;
            for _ in 0..100 {
                x += 4.0 * way;
                mouse(&page, DispatchMouseEventType::MouseMoved, to(x), false, 0).await;
                up = number(&page, UP).await;
                if up != 2 {
                    break;
                }
            }
            assert_eq!(up, 2 + way as i64, "{what}");
            // Back where they were, for the next.
            rearrange(&page, 2, 1).await;
        }
    }

    // Gone from the hand without the browser saying so, the pointer reaches for any card afresh.
    eval(&page, "document.querySelector('#hand').addEventListener('pointerleave', (e) => e.stopImmediatePropagation(), true)").await;
    let (at, off) = take(&page, 1, 30.0).await;
    let end = Point {
        x: middles(&page).await[4] + off,
        y: at.y,
    };
    move_held(&page, end).await;
    let_go(&page, end).await;
    let (at, _) = take(&page, 0, 30.0).await;
    let_go(&page, at).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_card_lifted_out_of_the_hand_is_dragged_as_any_other() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(to_arrange());
    let page = slow(&browser, live.url(&table, 0)).await;
    let mut hand = in_order(&[0, 1, 2, 3, 4]);
    holds_hand(&page, &hand).await;

    // Lifted out, and put back in elsewhere.
    let (at, _) = take(&page, 0, 30.0).await;
    move_held(&page, by(at, 0.0, -400.0)).await;
    assert_eq!(count(&page, "body.dragging .ghost").await, 1);
    assert_eq!(count(&page, "#hand .held").await, 0);
    let goal = Point {
        x: middles(&page).await[3],
        y: at.y,
    };
    move_held(&page, goal).await;
    assert_eq!(number(&page, GAP).await, 3);
    let_go(&page, goal).await;
    hand = in_order(&[1, 2, 3, 0, 4]);
    assert_eq!(hand_of(&page).await, hand);

    // Let go nowhere, it goes back.
    let (at, _) = take(&page, 0, 30.0).await;
    move_held(
        &page,
        Point {
            x: middles(&page).await[3],
            y: at.y,
        },
    )
    .await;
    let nowhere = centre(&page, "#me .face").await;
    move_held(&page, nowhere).await;
    let_go(&page, nowhere).await;
    until(&page, LET_GO).await;
    assert_eq!(hand_of(&page).await, hand);
    assert_eq!(number(&page, "window.__asked").await, 0);

    // Straight to the graveyard, along the bottom.
    let (at, _) = take(&page, 0, 30.0).await;
    let grave = centre(&page, "[data-pile=\"graveyard:0\"] .img").await;
    for step in 1..=10 {
        let x = at.x + (grave.x - at.x) * f64::from(step) / 10.0;
        move_held(&page, Point { x, y: at.y }).await;
    }
    move_held(&page, grave).await;
    let_go(&page, grave).await;
    until(&page, LET_GO).await;
    hand.remove(0);
    assert_eq!(hand_of(&page).await, hand);
    settled(&page).await;
    assert_eq!(
        eval(&page, &shown("[data-pile=\"graveyard:0\"] b")).await,
        json!("1")
    );

    // Onto the board.
    take(&page, 2, 30.0).await;
    let field = bare(&page, "#me .field").await;
    move_held(&page, field).await;
    let_go(&page, field).await;
    let played = hand.remove(2);
    until(&page, &there(&card(&played))).await;
    holds_hand(&page, &hand).await;
    settled(&page).await;

    // A card drawn while one is held goes to the right of the others, and one that leaves while it
    // is held leaves nothing behind.
    let (at, off) = take(&page, 0, 30.0).await;
    move_held(&page, by(at, 12.0, 0.0)).await;
    press(&page, "d").await;
    hand.push("Sol Ring".into());
    holds_hand(&page, &hand).await;
    let end = Point {
        x: middles(&page).await[hand.len() - 1] + off,
        y: at.y,
    };
    move_held(&page, end).await;
    let_go(&page, end).await;
    hand.rotate_left(1);
    assert_eq!(hand_of(&page).await, hand);
    settled(&page).await;

    let (at, _) = take(&page, 0, 30.0).await;
    move_held(&page, by(at, 12.0, 0.0)).await;
    let id = object(&page, "#hand .slot:first-child .hc").await;
    let id: u64 = id.parse().unwrap();
    let away = json!({ "move": { "from": { "cards": [id] }, "to": { "seat": 0, "zone": "exile", "place": "top", "face_down": false } } });
    send(&live, &table, 0, away).await;
    hand.remove(0);
    holds_hand(&page, &hand).await;
    let_go(&page, at).await;
    until(&page, LET_GO).await;
    assert_eq!(hand_of(&page).await, hand);
    assert_eq!(count(&page, "#hand .put").await, 0);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_finger_puts_the_hand_in_order_and_a_cancelled_touch_does_not() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(to_arrange());
    let page = ipad(&browser, live.url(&table, 0)).await;
    let mut hand = in_order(&[0, 1, 2, 3, 4]);
    holds_hand(&page, &hand).await;
    for cancel in [true, false] {
        hand_down(&page).await;
        let last = *middles(&page).await.last().unwrap();
        let from = centre(&page, &in_hand(ARRANGED[0])).await;
        finger_down(&page, from).await;
        // How far from the middle of the card it was taken is read off the card held.
        finger_to(&page, by(from, 20.0, 0.0)).await;
        until(&page, &there(".hc.ghost")).await;
        let off = from.x + 20.0 - centre(&page, ".hc.ghost").await.x;
        finger_to(
            &page,
            Point {
                x: last + off,
                y: from.y,
            },
        )
        .await;
        // A touch is heard of after it is sent.
        until(&page, &format!("{GAP} === 4")).await;
        if cancel {
            touch(&page, DispatchTouchEventType::TouchCancel, &[]).await;
        } else {
            finger_up(&page).await;
            hand = in_order(&[1, 2, 3, 4, 0]);
        }
        until(&page, LET_GO).await;
        assert_eq!(hand_of(&page).await, hand);
    }
}
