//! The table page in a real browser. The browser tests are ignored by a plain `cargo test`;
//! `gate.sh` runs them with `PLAY_CHROMIUM` naming its pinned Chrome.

mod scryfall;
mod support;

use std::collections::BTreeMap;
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
use record::ZoneKind::{Battlefield, Command, Exile, Graveyard, Library};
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
        scryfall: scryfall::saved(&dir.path().join("cards")),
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
        self.browser_keeping("chrome").await
    }

    /// A browser with a folder of its own, so it remembers nothing of another's.
    async fn browser_keeping(&self, folder: &str) -> Browser {
        let chromium = std::env::var("PLAY_CHROMIUM")
            .expect("PLAY_CHROMIUM must name a Chrome binary; gate.sh fetches one");
        let config = BrowserConfig::builder()
            .chrome_executable(chromium)
            .no_sandbox()
            .user_data_dir(self.dir.path().join(folder))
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
    until(&page, &says("The game has already begun.")).await;

    let page = open(&browser, &live.url(&table, 2), size).await;
    until(&page, DRAWN).await;
    let seats = "[...document.querySelectorAll('.seat')].map((s) => +s.dataset.seat)";
    assert_eq!(eval(&page, seats).await, json!([3, 0, 1, 2]));
    // The browser remembers the seat.
    let page = open(&browser, &nobody, size).await;
    until(&page, DRAWN).await;
    assert_eq!(eval(&page, seats).await, json!([3, 0, 1, 2]));
    // The secret has left the address, which is now the link that invites.
    assert_eq!(eval(&page, "location.href").await, json!(nobody));
    let gone = format!("http://{}/table/nowhere", live.addr);
    let stranger = live.browser_keeping("other").await;
    let page = open(&stranger, &gone, size).await;
    until(&page, &says("There is no such table.")).await;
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
      window.__asked++;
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
async fn slow(browser: &Browser, url: &str) -> Page {
    let page = browser.new_page("about:blank").await.unwrap();
    let screen = SetDeviceMetricsOverrideParams::new(SIZE[0], SIZE[1], 1.0, false);
    page.execute(screen).await.unwrap();
    page.evaluate_on_new_document(SLOW).await.unwrap();
    page.goto(url).await.unwrap();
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

/// Reaches for the hand until the card in it holds still under the pointer, and says where.
async fn reach(page: &Page, name: &str) -> Point {
    let low = Point {
        x: f64::from(SIZE[0]) / 2.0,
        y: f64::from(SIZE[1]) - 20.0,
    };
    mouse(page, DispatchMouseEventType::MouseMoved, low, false, 0).await;
    let slot = format!("#hand .slot:has([aria-label=\"{name}\"])");
    let mut was = Point { x: 0.0, y: 0.0 };
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let at = centre(page, &slot).await;
        mouse(page, DispatchMouseEventType::MouseMoved, at, false, 0).await;
        if (at.x - was.x).abs() < 0.5 && (at.y - was.y).abs() < 0.5 {
            return at;
        }
        was = at;
    }
    panic!("{name} never held still");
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
    let page = slow(&browser, &live.url(&table, 0)).await;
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
    click(&page, reach(&page, "Mirror Entity").await, 2).await;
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
    let page = slow(&browser, &live.url(&table, 0)).await;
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
    let page = slow(&browser, &live.url(&table, 0)).await;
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
    let table = live.table(dealt(4, true));
    let page = slow(&browser, &live.url(&table, 0)).await;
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
    let page = slow(&browser, &live.url(&table, 0)).await;
    let other = serve().await;
    let other = other.browser().await;
    let theirs = slow(&other, &live.url(&table, 1)).await;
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
    let page = slow(&browser, &live.url(&table, 0)).await;
    let other = serve().await;
    let other = other.browser().await;
    let theirs = slow(&other, &live.url(&table, 1)).await;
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
    let page = slow(&browser, &live.url(&table, 0)).await;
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
    let from = centre(&page, "#stack .sc").await;
    drag(&page, from, pile("graveyard").await, 0).await;
    assert_eq!(count(&page, "#stack .sc").await, 0);
    assert_eq!(grave().await, two + 1);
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

/// Starts a table at `life` in `ann` and seats `bo` at its link, both waiting.
async fn sit_down(live: &Live, ann: &Browser, bo: &Browser, life: u32) -> (Page, Page) {
    let size = [1440, 800];
    let mine = open(ann, &format!("http://{}/", live.addr), size).await;
    until(&mine, "!!document.querySelector('#lobby [name=who]')").await;
    paste(&mine, "#lobby [name=who]", "Ann").await;
    tap_on(&mine, &format!("#lobby [value=\"{life}\"]")).await;
    tap_on(&mine, "#lobby button.go").await;
    until(&mine, "!!document.querySelector('#lobby .invite input')").await;

    // The address is the link the button copies, and holds no secret.
    let keeping =
        "(() => { navigator.clipboard.writeText = async (text) => (window.__copied = text); })()";
    eval(&mine, keeping).await;
    tap_on(&mine, "#lobby [data-copy]").await;
    until(&mine, "window.__copied === location.href").await;
    assert_eq!(eval(&mine, "location.hash").await, json!(""));
    let link = eval(&mine, "location.href").await;

    let theirs = open(bo, link.as_str().unwrap(), size).await;
    until(&theirs, "!!document.querySelector('#lobby [name=who]')").await;
    paste(&theirs, "#lobby [name=who]", "Bo").await;
    tap_on(&theirs, "#lobby button.go").await;
    until(
        &mine,
        "document.querySelectorAll('#lobby .seats li').length === 2",
    )
    .await;
    until(&theirs, "!!document.querySelector('#lobby textarea')").await;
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

/// Begins, and checks that both see the same table: `life`, seven cards of their own and a count of
/// the other's.
async fn begin_and_compare(mine: &Page, theirs: &Page, life: u32, commanders: u32) {
    until(
        mine,
        "!document.querySelector('#lobby [data-begin]').disabled",
    )
    .await;
    tap_on(mine, "#lobby [data-begin]").await;
    for page in [mine, theirs] {
        until(page, "document.querySelectorAll('#hand .hc').length === 7").await;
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

    let (mine, theirs) = sit_down(&live, &ann, &bo, 40).await;
    // Both wrong lines are named beside their box, and the player is not ready.
    let wrong = "1 Shock\nshock\n1 No Such Card";
    paste(&mine, &format!("{FIRST} textarea"), wrong).await;
    tap_on(&mine, "#lobby [data-use]").await;
    let two = "document.querySelectorAll('#lobby .wrong li').length === 2";
    until(&mine, two).await;
    let said = text(&mine, &format!("{FIRST} .wrong")).await;
    assert!(said.contains("Line 2") && said.contains("Line 3"), "{said}");
    let kept = format!("document.querySelector(`{FIRST} textarea`).value");
    assert_eq!(eval(&mine, &kept).await, json!(wrong));
    let ready = "document.querySelectorAll('#lobby .seats .ready').length";
    assert_eq!(eval(&theirs, ready).await, json!(0));

    send_lists(&mine, &[commander]).await;
    assert_eq!(
        text(&mine, "#lobby .mine").await,
        "Ready: 100 cards. Commander: Vihaan, Goldwaker."
    );
    send_lists(&theirs, &[commander]).await;
    begin_and_compare(&mine, &theirs, 40, 1).await;

    // A mulligan deals seven new cards, and the library holds as many as before.
    let held = eval(&mine, HELD).await;
    let library = "[data-pile=\"library:0\"] b";
    assert_eq!(text(&mine, library).await, "92");
    tap_on(&mine, "#me [data-mulligan]").await;
    until(&mine, &format!("JSON.stringify({HELD}) !== '{held}'")).await;
    assert_eq!(count(&mine, "#hand .hc").await, 7);
    assert_eq!(text(&mine, library).await, "92");
    assert_eq!(text(&theirs, "#opps .backs b").await, "7");

    // Reloading returns to the seat.
    let held = eval(&mine, HELD).await;
    mine.reload().await.unwrap();
    until(&mine, &format!("JSON.stringify({HELD}) === '{held}'")).await;

    let (mine, theirs) = sit_down(&live, &ann, &bo, 20).await;
    send_lists(&mine, &packs).await;
    send_lists(&theirs, &packs).await;
    let both = text(&mine, "#lobby .mine").await;
    let cards: u32 = both.split_whitespace().nth(1).unwrap().parse().unwrap();
    begin_and_compare(&mine, &theirs, 20, 0).await;
    let library = text(&mine, "[data-pile=\"library:0\"] b").await;
    assert_eq!(library, (cards - 7).to_string());
}
