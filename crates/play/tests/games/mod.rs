//! Whole Commander games, from pasted lists to the end, at two seats and at four: each player in a
//! browser of their own, playing through the page with mouse and keys. Every browser reaches the
//! server through a wire that keeps all it is sent, which is searched once the game is over.

mod search;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use play::store;
use record::ZoneKind::{Command, Exile, Graveyard, Hand, Library, Stack};
use record::{Line, Target, What, ZoneKind};
use search::{Told, Truth};
use tokio::runtime::Runtime;

use super::*;

const COMMANDER: &str = include_str!("../../../deck/tests/lists/commander.txt");
const GOBLINS: &str = include_str!("../../../deck/tests/lists/goblins.txt");
const SOLDIERS: &str = include_str!("../../../deck/tests/lists/soldiers.txt");

const NAMES: [&str; 4] = ["Ann", "Bo", "Cy", "Dee"];
/// A land each seat's deck holds several of.
const LAND: [&str; 4] = ["Swamp", "Mountain", "Plains", "Swamp"];
/// A creature each seat puts on the table.
const CREATURE: [&str; 4] = [
    "Nighthawk Scavenger",
    "Goblin Chieftain",
    "Savannah Lions",
    "Mirror Entity",
];

/// A Commander list of `cards`, one of which leads it.
fn led_by(commander: &str, cards: &str) -> String {
    let line = format!("1 {commander}\n");
    assert!(cards.contains(&line), "no {commander}");
    format!("Commander\n{line}\nDeck\n{}", cards.replace(&line, ""))
}

fn list(seat: Seat) -> String {
    match seat {
        1 => led_by("Krenko, Mob Boss", GOBLINS),
        2 => led_by("Captain of the Watch", SOLDIERS),
        _ => COMMANDER.to_string(),
    }
}

/// Stands still, so that no connection is ever silent long enough to be let go.
struct Still;

impl play::Clock for Still {
    fn now(&self) -> Duration {
        Duration::ZERO
    }
}

/// A server on a runtime of its own, so that all of it can be stopped at once, as a kill would.
struct Serving {
    addr: SocketAddr,
    runtime: Option<Runtime>,
}

impl Serving {
    async fn start(dir: &Path, seed: u64) -> Self {
        let (server, report) = Server::open(Config {
            dir: dir.join("games"),
            seed: Some(seed),
            scryfall: scryfall::saved(&dir.join("cards")),
            clock: Arc::new(Still),
            ..Config::default()
        })
        .unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let (bound, addr) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let on = parse_listen_addr("127.0.0.1", 0).unwrap();
            let listener = server.bind(on).await.unwrap();
            bound.send(listener.local_addr().unwrap()).unwrap();
            server.serve(listener).await.unwrap();
        });
        Self {
            addr: addr.await.unwrap(),
            runtime: Some(runtime),
        }
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// What the server answers with that is the same whatever the game: the page and its files.
async fn page_files(addr: SocketAddr) -> BTreeSet<String> {
    let mut paths = vec![
        "/".to_string(),
        "/table/any".into(),
        "/page/features.js".into(),
    ];
    for folder in ["", "features/"] {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("page");
        for entry in std::fs::read_dir(dir.join(folder)).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                let name = entry.file_name().into_string().unwrap();
                paths.push(format!("/page/{folder}{name}"));
            }
        }
    }
    let fetched = tokio::task::spawn_blocking(move || {
        let get = |path: String| {
            let mut answer = ureq::get(format!("http://{addr}{path}")).call().unwrap();
            answer.body_mut().read_to_string().unwrap()
        };
        paths.into_iter().map(get).collect()
    });
    fetched.await.unwrap()
}

/// What a page shows of the table.
const SUMMARY: &str = r##"(() => {
  const all = (css) => [...document.querySelectorAll(css)];
  const tiles = all('#me .tile, #opps .tile').flatMap((t) => t.dataset.ids.split(',').map((id) =>
    [+id, t.getAttribute('aria-label'), ...['tapped', 'worn', 'attack', 'block'].map((c) => t.classList.contains(c)), !!t.querySelector('.from')]));
  const count = (zone, seat) => +document.querySelector(`[data-pile="${zone}:${seat}"] b`)?.textContent;
  const seats = all('.seat[data-seat]').map((s) => {
    const n = s.dataset.seat, backs = s.querySelector('.backs b');
    return [n, [+s.querySelector('.lifeN').textContent, s.classList.contains('out'), s.classList.contains('active'),
      ...['command', 'graveyard', 'exile', 'library'].map((z) => count(z, n)), backs && +backs.textContent]];
  });
  const ids = (css) => all(css).map((c) => +c.dataset.ids).sort((a, b) => a - b);
  return {
    turn: document.querySelector('#turn small')?.textContent,
    tiles: tiles.sort((a, b) => a[0] - b[0]),
    seats: Object.fromEntries(seats),
    hand: ids('#hand .hc'),
    stack: ids('#stack .sc'),
  };
})()"##;

/// What `SUMMARY` should give at `seat`.
fn expected(state: &State, seat: Seat) -> Value {
    let on = |zone: ZoneKind| state.objects.iter().filter(move |(_, o)| o.zone == zone);
    let tiles: Vec<Value> = on(ZoneKind::Battlefield)
        .map(|(id, o)| {
            let linked = |name: &str| o.links.iter().find(|l| l.name == name).map(|l| &l.to);
            let worn = matches!(linked("attached_to"), Some(Target::Object(host))
                if state.objects[host].zone == ZoneKind::Battlefield);
            let name = if o.facts.contains_key("face_down") {
                "Face down"
            } else {
                o.name()
            };
            let (attacks, blocks) = (linked("attacks").is_some(), linked("blocks").is_some());
            let stolen = o.owner != o.controller;
            json!([id, name, o.tapped, worn, attacks, blocks, stolen])
        })
        .collect();
    let seats: serde_json::Map<String, Value> = state
        .players
        .iter()
        .map(|(&s, p)| {
            let held = |zone| on(zone).filter(|(_, o)| o.owner == s).count();
            let shown = json!([
                p.life,
                p.out,
                state.moment.active == Some(s),
                held(Command),
                held(Graveyard),
                held(Exile),
                held(Library),
                (s != seat).then(|| held(Hand)),
            ]);
            (s.to_string(), shown)
        })
        .collect();
    let hand: Vec<_> = on(Hand)
        .filter(|(_, o)| o.owner == seat)
        .map(|(id, _)| id)
        .collect();
    let stack: Vec<_> = on(Stack).map(|(id, _)| id).collect();
    json!({
        "turn": format!("turn {}", state.moment.turn),
        "tiles": tiles,
        "seats": seats,
        "hand": hand,
        "stack": stack,
    })
}

fn tile(seat: Seat, name: &str) -> String {
    format!(".seat[data-seat=\"{seat}\"] .tile[aria-label=\"{name}\"]")
}

/// A table with a game going, and each player's browser, page and wire to the server.
struct Game {
    server: Serving,
    wires: Vec<Proxy>,
    pages: Vec<Page>,
    /// The seats whose wire is cut.
    away: BTreeSet<Seat>,
    unchanging: BTreeSet<String>,
    // Last, so that the browsers stop before their folders go.
    _browsers: Vec<Browser>,
    dir: TempDir,
}

impl Game {
    /// Starts a table at 40 life in the first browser, seats the others at its link, begins once
    /// each has pasted a Commander list, and has the winner of the roll choose.
    async fn start(seats: Seat) -> Self {
        let dir = TempDir::new().unwrap();
        let server = Serving::start(dir.path(), 1).await;
        let unchanging = page_files(server.addr).await;
        let (mut wires, mut browsers, mut pages) = (Vec::new(), Vec::new(), Vec::new());
        for seat in 0..seats {
            wires.push(Proxy::before(server.addr).await);
            let browser = browser_in(dir.path().join(NAMES[usize::from(seat)])).await;
            let page = browser.new_page("about:blank").await.unwrap();
            let screen = SetDeviceMetricsOverrideParams::new(SIZE[0], SIZE[1], 1.0, false);
            page.execute(screen).await.unwrap();
            // The page's clock stands still too: it takes no silence for a lost connection.
            let first = format!("{SLOW}\nwindow.clock = () => 0;");
            page.evaluate_on_new_document(first).await.unwrap();
            browsers.push(browser);
            pages.push(page);
        }

        let ann = &pages[0];
        visit(ann, &format!("http://{}/", wires[0].addr)).await;
        until(ann, &there("#lobby [name=who]")).await;
        paste(ann, "#lobby [name=who]", NAMES[0]).await;
        tap_on(ann, "#lobby [value=\"40\"]").await;
        tap_on(ann, "#lobby button.go").await;
        until(ann, &there("#lobby .invite input")).await;
        let path = eval(ann, "location.pathname").await;
        for seat in 1..usize::from(seats) {
            let link = format!("http://{}{}", wires[seat].addr, path.as_str().unwrap());
            visit(&pages[seat], &link).await;
            until(&pages[seat], &there("#lobby [name=who]")).await;
            paste(&pages[seat], "#lobby [name=who]", NAMES[seat]).await;
            tap_on(&pages[seat], "#lobby button.go").await;
            until(&pages[seat], &there("#lobby textarea")).await;
        }
        for (seat, page) in (0..).zip(&pages) {
            send_lists(page, &[&list(seat)]).await;
        }
        let ready = "document.querySelector('#lobby [data-begin]')?.disabled === false";
        until(&pages[0], ready).await;
        tap_on(&pages[0], "#lobby [data-begin]").await;
        // Whoever wins the roll has Ann go first, which the script of the game counts on.
        let won = winner(&pages[0]).await;
        until(&pages[won], &there("#opening [data-first=\"0\"]")).await;
        tap_on(&pages[won], "#opening [data-first=\"0\"]").await;

        let game = Self {
            server,
            wires,
            pages,
            away: BTreeSet::new(),
            unchanging,
            _browsers: browsers,
            dir,
        };
        for page in &game.pages {
            until(page, "document.querySelectorAll('#hand .hc').length === 7").await;
            until(page, &holds("#me .lifeN", "40")).await;
        }
        game.sync().await;
        game
    }

    fn seats(&self) -> Seat {
        self.pages.len() as Seat
    }

    fn page(&self, seat: Seat) -> &Page {
        &self.pages[usize::from(seat)]
    }

    fn games(&self) -> PathBuf {
        self.dir.path().join("games")
    }

    fn id(&self) -> u64 {
        *store::scan_dir(&self.games())
            .unwrap()
            .0
            .first()
            .expect("no game")
    }

    /// The game as the server has saved it so far.
    fn lines(&self) -> Vec<Line> {
        let running = store::running_path(&self.games(), self.id());
        store::read_running(&running).unwrap().lines
    }

    fn state(&self) -> State {
        Truth::new(&self.lines()).states().last().unwrap().clone()
    }

    /// The names of the cards `seat` owns in `zone`.
    fn names_in(&self, seat: Seat, zone: ZoneKind) -> Vec<String> {
        let state = self.state();
        let cards = state.objects.values();
        cards
            .filter(|o| o.owner == seat && o.zone == zone)
            .map(|o| o.name().to_string())
            .collect()
    }

    fn connected(&self) -> impl Iterator<Item = (Seat, &Page)> {
        (0..)
            .zip(&self.pages)
            .filter(|(seat, _)| !self.away.contains(seat))
    }

    /// Waits until every connected page shows the table as the server has it, each as its seat may
    /// see it.
    async fn sync(&self) {
        let state = self.state();
        for (seat, page) in self.connected() {
            let want = expected(&state, seat);
            let wait = async {
                while eval(page, SUMMARY).await != want {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            if tokio::time::timeout(Duration::from_secs(20), wait)
                .await
                .is_err()
            {
                let shows = eval(page, SUMMARY).await;
                panic!("seat {seat} shows\n{shows}\nnot\n{want}");
            }
        }
    }

    async fn everyone(&self, js: &str) {
        for (_, page) in self.connected() {
            until(page, js).await;
        }
    }

    /// Waits until the server has saved something since it had `before` lines.
    async fn saved(&self, before: usize) {
        let wait = async {
            while self.lines().len() <= before {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .expect("nothing was saved");
    }

    /// Waits until what `seat` just did, with `before` lines saved until then, is saved, answered
    /// and shown to everyone.
    async fn done(&self, seat: Seat, before: usize) {
        self.saved(before).await;
        settled(self.page(seat)).await;
        self.sync().await;
    }

    /// Clicks each of `clicks` in turn, which together do one thing.
    async fn does(&self, seat: Seat, clicks: &[&str]) {
        let before = self.lines().len();
        for css in clicks {
            tap_on(self.page(seat), css).await;
        }
        self.done(seat, before).await;
    }

    /// Presses `key` over what `css` finds, or over nothing.
    async fn key(&self, seat: Seat, css: Option<&str>, key: &str) {
        let before = self.lines().len();
        if let Some(css) = css {
            point(self.page(seat), css).await;
        }
        press(self.page(seat), key).await;
        self.done(seat, before).await;
    }

    async fn drags(&self, seat: Seat, from: &str, to: &str) {
        let before = self.lines().len();
        let page = self.page(seat);
        let (from, to) = (centre(page, from).await, centre(page, to).await);
        drag(page, by(from, 0.0, 8.0), to, 0).await;
        self.done(seat, before).await;
    }

    /// Puts `name` in `seat`'s hand, searching the library for it unless it is there already.
    async fn fetch(&self, seat: Seat, name: &str) {
        if self.names_in(seat, Hand).iter().any(|n| n == name) {
            return;
        }
        let page = self.page(seat);
        let library = format!("[data-pile=\"library:{seat}\"] .img");
        self.does(seat, &[&library, "#pop [data-lib=search]"]).await;
        until(page, &there("#dlg .card")).await;
        type_into(page, "#q", name).await;
        let take = format!("#dlg .it:has([aria-label=\"{name}\"]) [data-take=hand]");
        self.does(seat, &[&take]).await;
        // Closing shuffles.
        self.does(seat, &["#dlg [data-finish]"]).await;
        assert!(
            self.names_in(seat, Hand).iter().any(|n| n == name),
            "no {name}"
        );
    }

    /// Plays or casts `name` from `seat`'s hand with a double click.
    async fn play(&self, seat: Seat, name: &str) {
        self.fetch(seat, name).await;
        let page = self.page(seat);
        let at = reach(page, name).await;
        let before = self.lines().len();
        click(page, at, 2).await;
        self.done(seat, before).await;
    }

    /// Casts an instant or sorcery, which all see on the stack until it is done with.
    async fn cast(&self, seat: Seat, name: &str) {
        self.play(seat, name).await;
        self.everyone(&there(&format!("#stack .sc[aria-label=\"{name}\"]")))
            .await;
        self.does(seat, &["#stack [data-resolve]"]).await;
        assert!(self.names_in(seat, Graveyard).iter().any(|n| n == name));
    }

    async fn make(&self, seat: Seat, token: &str) {
        let page = self.page(seat);
        press(page, "k").await;
        tap_on(page, "#tokens [data-n=\"2\"]").await;
        let button = format!("#tokens [data-token][aria-label=\"{token}\"]");
        self.does(seat, &[&button]).await;
        self.everyone(&there(&tile(seat, token))).await;
    }

    /// The player whose turn it is passes it.
    async fn pass(&self) {
        let now = self.state().moment;
        self.does(now.active.unwrap(), &["#turn"]).await;
        assert_eq!(self.state().moment.turn, now.turn + 1);
    }

    async fn leave(&self, seat: Seat) {
        let leave = ["[data-settings]", "#pop [data-do=leave]", "#pop [data-yes]"];
        self.does(seat, &leave).await;
        self.everyone(&there(&format!(".seat.out[data-seat=\"{seat}\"]")))
            .await;
        self.everyone(&gone(&format!(".seat[data-seat=\"{seat}\"] .tile")))
            .await;
    }

    async fn lands(&self) {
        for _ in 0..self.seats() {
            let seat = self.state().moment.active.unwrap();
            let land = LAND[usize::from(seat)];
            self.play(seat, land).await;
            self.everyone(&there(&tile(seat, land))).await;
            self.pass().await;
        }
    }

    async fn creatures(&self) {
        let before = self.lines().len();
        let command = "[data-pile=\"command:0\"] .img";
        tap_on(self.page(0), command).await;
        tap_on(self.page(0), "#pop [data-n=\"0\"]").await;
        self.done(0, before).await;
        assert!(self.names_in(0, Command).is_empty());
        self.everyone(&holds("[data-pile=\"command:0\"] em", "tax 2"))
            .await;
        for (seat, name) in (0..self.seats()).zip(CREATURE) {
            self.play(seat, name).await;
            self.everyone(&there(&tile(seat, name))).await;
        }
        self.pass().await;
    }

    async fn spells_and_tokens(&self) {
        self.cast(0, "Big Score").await;
        self.make(0, "Treasure").await;
        self.cast(1, "Dragon Fodder").await;
        self.make(1, "Goblin").await;
        self.pass().await;
    }

    async fn equipment(&self) {
        let (greaves, bearer) = ("Lightning Greaves", CREATURE[0]);
        self.play(0, greaves).await;
        self.drags(0, &tile(0, greaves), &tile(0, bearer)).await;
        let worn = format!("{}.worn", tile(0, greaves));
        self.everyone(&there(&worn)).await;
        self.pass().await;
    }

    /// An attack, a block, damage taken by hand, and that put back with a key.
    async fn blocks(&self) {
        let attacker = tile(0, CREATURE[0]);
        if self.seats() == 2 {
            self.key(0, Some(&attacker), "a").await;
        } else {
            point(self.page(0), &attacker).await;
            press(self.page(0), "a").await;
            self.does(0, &[".face[data-face=\"1\"]"]).await;
        }
        self.everyone(&there(&format!("{attacker}.attack"))).await;
        self.drags(1, &tile(1, "Goblin"), &attacker).await;
        self.everyone(&there(&format!("{}.block", tile(1, "Goblin"))))
            .await;
        self.does(1, &["[data-stand]"]).await;
        self.everyone(&gone(".tile.attack, .tile.block, [data-stand]"))
            .await;

        self.does(1, &["[data-quick=\"1:-1\"]"]).await;
        assert_eq!(self.state().players[&1].life, 39);
        self.key(1, None, "z").await;
        assert_eq!(self.state().players[&1].life, 40);
        self.pass().await;
    }

    async fn stolen(&self) {
        let theirs = tile(1, CREATURE[1]);
        right_click(self.page(0), &theirs).await;
        self.does(0, &["#pop [data-do=take]"]).await;
        let mine = format!("{} .from", tile(0, CREATURE[1]));
        self.everyone(&there(&mine)).await;
        self.pass().await;
    }

    /// Both act on the stolen creature before either has heard of the other, and the one refused
    /// is shown the table as it is. Then the one that counted is put back from the log.
    async fn at_once(&self) {
        let (me, them) = (self.page(0), self.page(1));
        let card = tile(0, CREATURE[1]);
        eval(them, "window.__hold = true").await;
        let before = self.lines().len();
        point(me, &card).await;
        press(me, "e").await;
        self.saved(before).await;
        settled(me).await;
        let one = self.lines().len();

        point(them, &card).await;
        press(them, "g").await;
        eval(them, "window.__release()").await;
        until(
            them,
            &holds("#toast.on", "another player changed that card"),
        )
        .await;
        settled(them).await;
        assert_eq!(self.lines().len(), one, "both counted");
        assert!(self.names_in(1, Exile).iter().any(|n| n == CREATURE[1]));
        assert!(!self.names_in(1, Graveyard).iter().any(|n| n == CREATURE[1]));
        self.sync().await;

        tap_on(me, "[data-log]").await;
        self.does(0, &["#side .line:first-child [data-back]"]).await;
        tap_on(me, "[data-log]").await;
        self.everyone(&there(&format!("{card} .from"))).await;
        self.pass().await;
    }

    async fn reconnect(&mut self) {
        self.wires[1].set(Wire::Cut);
        until(self.page(1), LOST).await;
        self.away.insert(1);
        self.everyone(&there(".seat[data-seat=\"1\"] .away")).await;
        // The others play on.
        self.key(0, None, "d").await;
        self.pass().await;

        self.wires[1].set(Wire::Carries);
        until(self.page(1), CAUGHT_UP).await;
        self.away.clear();
        self.sync().await;
        self.everyone(&gone(".away")).await;
    }

    /// The server stops without warning, and another opens the same folder.
    async fn restart(&mut self) {
        let shows = async |game: &Self| {
            let mut all = Vec::new();
            for page in &game.pages {
                all.push(eval(page, SUMMARY).await);
            }
            all
        };
        let before = shows(self).await;
        self.server.runtime.take().unwrap().shutdown_background();
        self.everyone(LOST).await;
        self.server = Serving::start(self.dir.path(), 2).await;
        for wire in &self.wires {
            *wire.to.lock().unwrap() = self.server.addr;
        }
        self.everyone(CAUGHT_UP).await;
        self.sync().await;
        assert_eq!(shows(self).await, before);
    }

    async fn reload(&self) {
        self.page(0).reload().await.unwrap();
        until(self.page(0), DRAWN).await;
        self.sync().await;
    }

    /// A spell, and then every permanent on every board goes, drawn around with one box.
    async fn board_wipe(&self) {
        self.cast(0, "Fumigate").await;
        let page = self.page(0);
        let tiles = "#me .tile, #opps .tile";
        let from = bare(page, "#opps .seat .field").await;
        let corner = "(() => { const r = document.querySelector('#me .field').getBoundingClientRect(); return [r.right - 5, r.bottom - 5]; })()";
        let [x, y]: [f64; 2] = serde_json::from_value(eval(page, corner).await).unwrap();
        drag(page, from, Point { x, y }, 0).await;
        assert_eq!(
            count(page, ".tile.sel").await,
            count(page, tiles).await,
            "not every card was boxed"
        );
        self.key(0, None, "g").await;
        self.everyone(&gone(tiles)).await;
        // The stolen creature went to its owner.
        assert!(self.names_in(1, Graveyard).iter().any(|n| n == CREATURE[1]));
        self.pass().await;
    }

    /// The last one in ends the game from the page, and what was saved and sent is checked.
    async fn end_and_check(self) {
        let id = self.id();
        settings(self.page(0)).await;
        tap_on(self.page(0), "#pop [data-do=end]").await;
        tap_on(self.page(0), "#pop [data-yes]").await;
        for (seat, page) in self.connected() {
            let who = if seat == 0 { "You" } else { NAMES[0] };
            until(page, &ended_by(who)).await;
        }

        let lines = record::load(&record::file(&self.games(), id)).unwrap();
        let turns = record::turns(&lines);
        let last = *turns.keys().next_back().unwrap();
        assert!(last >= 8, "only {last} turns");
        // Turn 0 is the table as it waited for someone to go first.
        assert!(
            turns.keys().copied().eq(0..=last),
            "a turn has no whole state"
        );
        let whole = lines.iter().filter(|l| matches!(l.what, What::State(_)));
        assert_eq!(record::check(&lines), Ok(whole.count() - 1));

        let truth = Truth::new(&lines);
        for (line, state) in lines.iter().zip(truth.states()).skip(1) {
            record::leaks(state).unwrap_or_else(|e| panic!("after line {}: {e}", line.seq));
        }
        for (seat, wire) in (0..).zip(&self.wires) {
            let tapes = wire.tapes.lock().unwrap();
            let told: Vec<Told> = tapes
                .iter()
                .flat_map(|tape| search::messages(&tape.lock().unwrap()))
                .collect();
            let mut kinds = BTreeMap::<String, usize>::new();
            for one in &told {
                truth
                    .search(seat, one, &self.unchanging)
                    .unwrap_or_else(|e| panic!("leak: {e}"));
                if let Told::Frame(frame) = one {
                    let value: Value = serde_json::from_str(frame).unwrap();
                    let refused = value["type"] == "reply" && value["ok"] == false;
                    let kind = if refused {
                        "refusal"
                    } else {
                        value["type"].as_str().unwrap()
                    };
                    *kinds.entry(kind.to_string()).or_default() += 1;
                }
            }
            // The search had the whole game to look through.
            for kind in ["lobby", "snapshot", "update", "ended"] {
                assert!(
                    kinds.contains_key(kind),
                    "seat {seat} kept no {kind}: {kinds:?}"
                );
            }
            // The game's start and the restart, and for the two who lost their page, that too.
            let snapshots = if seat < 2 { 3 } else { 2 };
            assert!(kinds["snapshot"] >= snapshots, "seat {seat}: {kinds:?}");
            assert_eq!(kinds.contains_key("refusal"), seat == 1, "{kinds:?}");
            truth.assert_finds_a_leak(seat, &told, &self.unchanging);
        }
    }
}

/// Everything up to where the games at two and at four part.
async fn played(seats: Seat) -> Game {
    let mut game = Game::start(seats).await;
    game.lands().await;
    game.creatures().await;
    game.spells_and_tokens().await;
    game.equipment().await;
    game.blocks().await;
    game.stolen().await;
    game.at_once().await;
    game.reconnect().await;
    game.restart().await;
    game.reload().await;
    game.board_wipe().await;
    game
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn two_browsers_play_a_whole_commander_game() {
    let game = played(2).await;
    // A player out is the end of it.
    game.leave(1).await;
    game.end_and_check().await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn four_browsers_play_a_whole_commander_game() {
    let game = played(4).await;
    game.leave(3).await;
    // The others play on, once round the table.
    for _ in 0..3 {
        game.pass().await;
        assert_ne!(game.state().moment.active, Some(3));
    }
    game.leave(2).await;
    game.leave(1).await;
    game.end_and_check().await;
}
