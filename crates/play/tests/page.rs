//! The table page in a real browser. The browser tests are ignored by a plain `cargo test`;
//! `gate.sh` runs them with `PLAY_CHROMIUM` naming its pinned Chrome.

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::input::{
    DispatchKeyEventParams, DispatchKeyEventType, DispatchMouseEventParams, DispatchMouseEventType,
    MouseButton,
};
use chromiumoxide::layout::Point;
use chromiumoxide::{Browser, BrowserConfig, Page};
use futures_util::StreamExt;
use play::{Config, Server, StartedTable, parse_listen_addr};
use record::ZoneKind::{Battlefield, Command, Exile, Graveyard};
use record::{Known, Link, Seat, State, Target};
use serde_json::{Value, json};
use support::{add, attach, dealt, fact, players};
use table::player::COMMANDER_TAX;
use tempfile::TempDir;

struct Live {
    addr: SocketAddr,
    server: Server,
    dir: TempDir,
}

async fn serve() -> Live {
    let dir = TempDir::new().unwrap();
    let (server, _) = Server::open(Config {
        dir: dir.path().join("games"),
        seed: Some(1),
        ..Config::default()
    })
    .unwrap();
    let listener = Server::bind(parse_listen_addr("127.0.0.1", 0).unwrap())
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

    fn url(&self, table: &StartedTable, seat: Seat) -> String {
        let secret = &table.seats[seat as usize].1;
        format!("http://{}{}#{secret}", self.addr, table.join_link)
    }

    async fn browser(&self) -> Browser {
        let chromium = std::env::var("PLAY_CHROMIUM")
            .expect("PLAY_CHROMIUM must name a Chrome binary; gate.sh fetches one");
        let config = BrowserConfig::builder()
            .chrome_executable(chromium)
            .no_sandbox()
            .user_data_dir(self.dir.path().join("chrome"))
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
}

async fn open(browser: &Browser, url: &str, [width, height]: [u32; 2]) -> Page {
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(width, height, 1.0, false);
    page.execute(screen).await.unwrap();
    page.goto(url).await.unwrap();
    page
}

async fn eval(page: &Page, js: &str) -> Value {
    let result = page.evaluate(js).await.unwrap();
    result.value().cloned().unwrap_or_default()
}

/// Waits until `js` is true.
async fn until(page: &Page, js: &str) {
    let wait = async {
        while eval(page, js).await != json!(true) {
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

/// The middle of the first element `css` finds.
async fn centre(page: &Page, css: &str) -> Point {
    let js = format!(
        r#"(() => {{ const r = document.querySelector(`{css}`).getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()"#
    );
    let [x, y]: [f64; 2] = serde_json::from_value(eval(page, &js).await).unwrap();
    Point { x, y }
}

/// A point of `css` with nothing on it.
async fn bare(page: &Page, css: &str) -> Point {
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
                let page = open(&browser, &live.url(&table, 0), size).await;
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
        let page = open(&browser, &live.url(table, 0), [1440, 800]).await;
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

    let page = open(&browser, &live.url(&arranged, 0), [1440, 800]).await;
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
    let mine = open(&browser, &live.url(&table, 0), size).await;
    until(&mine, DRAWN).await;
    // A browser of its own, as the other player has.
    let other = serve().await;
    let other = other.browser().await;
    let theirs = open(&other, &live.url(&table, 1), size).await;
    until(&theirs, DRAWN).await;
    let mark = "document.querySelectorAll('.tile').forEach((t) => (t.marked = true))";
    eval(&theirs, mark).await;

    let secret = &table.seats[0].1;
    let tap = format!(
        r#"(() => {{
          const s = new WebSocket(`ws://${{location.host}}/api/tables/{join}/ws?secret={secret}`);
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
    let page = open(&browser, &live.url(&table, 0), [1440, 800]).await;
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
    let theirs = open(&browser, &live.url(&table, 1), [1440, 800]).await;
    // Seat 1's own board is empty here.
    until(&theirs, "!!document.querySelector('#opps .tile.down')").await;
    point(&theirs, ".seat[data-seat='0'] .tile.down h6").await;
    until(&theirs, "!document.querySelector('#peek').hidden").await;
    assert_eq!(eval(&theirs, &shown("#peek")).await, json!(""));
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
    let page = open(&browser, &live.url(&table, 0), [1440, 800]).await;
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
/// Whether every card of the opened hand is on the screen and large enough to read.
const OPENED: &str = "[...document.querySelectorAll('#hand .hc')].every((c) => { const r = c.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.width > 190; })";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_full_hand_shows_at_rest_and_opens_to_fit_the_screen() {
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
        let page = open(&browser, &live.url(&table, 0), size).await;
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
        until(&page, OPENED).await;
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

const WIDTHS: &str = "[...document.querySelectorAll('#opps .seat')].map((s) => s.offsetWidth)";
const STRIPS: &str = "[...document.querySelectorAll('#opps .slim')].map((s) => +s.dataset.seat)";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn zooming_in_on_an_opponent_leaves_the_others_as_strips() {
    let live = serve().await;
    let browser = live.browser().await;
    let table = live.table(dealt(4, true));
    // From seat 2 the opponents are 3, 0 and 1, left to right.
    let page = open(&browser, &live.url(&table, 2), [1440, 800]).await;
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
    let secret = &table.seats[1].1;
    let out = format!(
        r#"(() => {{
          const s = new WebSocket(`ws://${{location.host}}/api/tables/{join}/ws?secret={secret}`);
          s.onmessage = ({{ data }}) => {{
            const m = JSON.parse(data);
            if (m.type === 'snapshot') s.send(JSON.stringify({{ type: 'act', id: 1, last_seq: m.seq, action: {{ player: {{ out: {{ seat: 1 }} }} }} }}));
          }};
        }})()"#,
        join = table.join_id
    );
    eval(&page, &out).await;
    strips(json!([])).await;
    press(&page, "3").await;
    assert_eq!(eval(&page, STRIPS).await, json!([]));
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
    until(&page, &says("This browser has no seat at this table.")).await;

    let page = open(&browser, &live.url(&table, 2), size).await;
    until(&page, DRAWN).await;
    let seats = "[...document.querySelectorAll('.seat')].map((s) => +s.dataset.seat)";
    assert_eq!(eval(&page, seats).await, json!([3, 0, 1, 2]));
    // The browser remembers the seat.
    let page = open(&browser, &nobody, size).await;
    until(&page, DRAWN).await;
    assert_eq!(eval(&page, seats).await, json!([3, 0, 1, 2]));

    let body = json!({ "name": "Ann" }).to_string();
    let url = format!("http://{}/api/tables", live.addr);
    let lobby = tokio::task::spawn_blocking(move || {
        let request = ureq::post(url).header("content-type", "application/json");
        request.send(&body).unwrap().body_mut().read_to_string()
    });
    let lobby: Value = serde_json::from_str(&lobby.await.unwrap().unwrap()).unwrap();
    let [link, secret] = ["join_link", "secret"].map(|k| lobby[k].as_str().unwrap());
    let page = open(
        &browser,
        &format!("http://{}{link}#{secret}", live.addr),
        size,
    )
    .await;
    until(&page, &says("The game has not begun yet.")).await;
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
        let mut modules = vec!["main.js".to_string()];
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
