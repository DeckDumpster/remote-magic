//! The table page in a real browser. The browser tests are ignored by a plain `cargo test`;
//! `gate.sh` runs them with `PLAY_CHROMIUM` naming its pinned Chrome.

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::{Browser, BrowserConfig, Page};
use futures_util::StreamExt;
use play::{Config, Server, StartedTable, parse_listen_addr};
use record::{Link, Seat, State, Target, ZoneKind::Battlefield};
use serde_json::{Value, json};
use support::{add, attach, dealt, fact, players};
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
                let file = import.split('"').nth(1).unwrap().trim_start_matches("./");
                if !modules.iter().any(|m| m == file) {
                    modules.push(file.to_string());
                }
            }
            next += 1;
        }
        modules.len()
    });
    assert!(checked.await.unwrap() > 5);
}
