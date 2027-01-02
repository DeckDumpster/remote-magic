//! The drafting pages in a real browser, each with a stand-in deckdumpster.

use super::*;

const DESKTOP: [u32; 2] = [1280, 860];
const PHONE: [u32; 2] = [390, 844];

/// Takes a pack the page may take, once its dialog is open.
const TAKE: &str = "#pack [data-take]:not(:disabled)";
const TAKEN: &str = ".board .pack.took";
const OVER: &str = "document.querySelector('.turn')?.textContent === 'Everyone has their packs'";

fn says(css: &str, words: &str) -> String {
    holds(css, words)
}

fn counts(css: &str, n: usize) -> String {
    format!("document.querySelectorAll(`{css}`).length === {n}")
}

fn setting(key: &str, value: &str) -> String {
    format!("#app [data-key=\"{key}:{value}\"]")
}

/// Clicks what `css` finds, scrolled to where a person would see it.
async fn tap(page: &Page, css: &str) {
    until(page, &there(css)).await;
    let js = format!("document.querySelector(`{css}`).scrollIntoView({{ block: 'nearest' }})");
    eval(page, &js).await;
    tap_on(page, css).await;
}

/// A stand-in, a server that reads cubes from it, and `n` browsers, the first signed in there as
/// Ann and the second as Bo.
async fn drafting(n: usize) -> (deckdumpster::StandIn, Live, Vec<Browser>) {
    let dd = deckdumpster::StandIn::start().await;
    let live = serve_with(Some(dd.address.clone())).await;
    let mut browsers = Vec::new();
    for i in 0..n {
        browsers.push(live.browser_keeping(&format!("chrome{i}")).await);
    }
    for (browser, who) in browsers.iter().zip(["ann", "bo"]) {
        sign_in_there(browser, &dd, who).await;
    }
    (dd, live, browsers)
}

/// Starts a draft from `/draft` in `page` with these settings chosen, and gives its link.
async fn start(page: &Page, at: SocketAddr, settings: &[(&str, &str)]) -> String {
    visit(page, format!("http://{at}/draft").as_str()).await;
    until(page, &there(".cube")).await;
    for (key, value) in settings {
        tap(page, &setting(key, value)).await;
    }
    tap(page, "#app [data-start]").await;
    until(page, "location.pathname.length > '/draft/'.length").await;
    until(page, &there(".seats")).await;
    let link = eval(page, "location.href").await;
    link.as_str().unwrap().to_string()
}

/// A draft with a page for each browser, every seat filled.
async fn seated_draft(
    at: SocketAddr,
    browsers: &[Browser],
    settings: &[(&str, &str)],
    size: [u32; 2],
) -> (Vec<Page>, String) {
    let host = open(&browsers[0], &format!("http://{at}/draft"), size).await;
    let link = start(&host, at, settings).await;
    let mut pages = vec![host];
    for browser in &browsers[1..] {
        let page = open(browser, &link, size).await;
        until(&page, &says(".seats", "(you)")).await;
        pages.push(page);
    }
    for page in &pages {
        until(page, &gone(".invite")).await;
    }
    (pages, link)
}

/// Opens the first pack on the board that nobody has, and takes it.
async fn take(page: &Page) {
    tap(page, ".board .pack:not(.took)").await;
    tap(page, TAKE).await;
}

/// Takes `n` more packs, each by whoever may, and gives the seats in the order they took.
async fn take_turns(pages: &[Page], n: usize) -> Vec<usize> {
    let mut took = Vec::new();
    let done = count(&pages[0], TAKEN).await as usize;
    for pick in done..done + n {
        let may =
            "['Your pick', 'Take any pack'].includes(document.querySelector('.turn')?.textContent)";
        let wait = async {
            loop {
                for (seat, page) in pages.iter().enumerate() {
                    if eval(page, may).await == json!(true) {
                        return seat;
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let seat = tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .expect("nobody may take a pack");
        take(&pages[seat]).await;
        took.push(seat);
        for page in pages {
            until(page, &counts(TAKEN, pick + 1)).await;
        }
    }
    took
}

/// The host marks the first `n` packs and lays them out.
async fn lay_out(page: &Page, n: usize) {
    until(page, &says(".turn", &format!("Choose {n} packs"))).await;
    for pack in 1..=n {
        tap(page, &format!(".board [data-pack=\"{pack}\"]")).await;
        tap(page, "#pack [data-mark]").await;
    }
    tap(page, "#app [data-lay-out]:not(:disabled)").await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_whole_draft_each_way_with_two_players_and_with_four() {
    let (_dd, live, browsers) = drafting(4).await;
    let cases: [&[(&str, &str)]; 5] = [
        &[("how", "order"), ("by", "random"), ("order", "snake")],
        &[("how", "order"), ("by", "random"), ("order", "turns")],
        &[("how", "first"), ("by", "random")],
        &[("how", "dealt"), ("by", "random")],
        &[("how", "order"), ("by", "host"), ("order", "snake")],
    ];
    for players in [2, 4] {
        for case in cases {
            let seats = players.to_string();
            let laid = if players == 2 { "5" } else { "9" };
            let mut settings = vec![("seats", seats.as_str()), ("laid", laid)];
            settings.extend(case);
            let by_host = case[1] == ("by", "host");
            let dealt = case[0] == ("how", "dealt");
            let host = open(
                &browsers[0],
                &format!("http://{}/draft", live.addr),
                DESKTOP,
            )
            .await;
            let link = start(&host, live.addr, &settings).await;
            let mut pages = vec![host];
            if by_host {
                lay_out(&pages[0], laid.parse().unwrap()).await;
            }
            for browser in &browsers[1..players] {
                pages.push(open(browser, &link, DESKTOP).await);
            }
            for page in &pages {
                until(page, &counts(".board .pack", laid.parse().unwrap())).await;
                until(page, &gone(".invite")).await;
            }
            if !dealt {
                let took = take_turns(&pages, players * 2).await;
                if case[0] == ("how", "order") {
                    let mut round = took[..players].to_vec();
                    if case[2] == ("order", "snake") {
                        round.reverse();
                    }
                    assert_eq!(took[players..], round, "{case:?}");
                }
            }
            for page in &pages {
                until(page, OVER).await;
                until(page, &counts(".seat .slot.full", players * 2)).await;
                assert_eq!(count(page, TAKEN).await, players as i64 * 2, "{case:?}");
                assert_eq!(count(page, "#app [data-leave], #app [data-free]").await, 0);
            }
            for page in pages {
                page.close().await.unwrap();
            }
        }
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_draft_left_half_way_is_found_again_as_it_stands() {
    let (_dd, live, browsers) = drafting(2).await;
    let settings = [("seats", "2"), ("laid", "7"), ("how", "first")];
    let (mut pages, link) = seated_draft(live.addr, &browsers, &settings, DESKTOP).await;
    take(&pages[0]).await;
    until(&pages[1], &counts(TAKEN, 1)).await;
    let list = format!("http://{}/draft", live.addr);
    visit(&pages[0], list.as_str()).await;
    take(&pages[1]).await;
    until(&pages[1], &counts(TAKEN, 2)).await;

    // Back at the start, the draft is listed as waiting for this player, and the settings are as left.
    let host = open(&browsers[0], &list, DESKTOP).await;
    pages[0].clone().close().await.unwrap();
    until(
        &host,
        &says(".drafts .under", "Sample packs · Ann of Dumpster, Bo"),
    )
    .await;
    until(&host, &says(".drafts .under .mine", "Your move")).await;
    for (key, value) in settings {
        let pressed = format!("{}[aria-pressed=\"true\"]", setting(key, value));
        until(&host, &there(&pressed)).await;
    }
    tap(&host, ".drafts .under").await;
    until(&host, &format!("location.href === `{link}`")).await;
    until(&host, &counts(TAKEN, 2)).await;
    pages[0] = host;
    take_turns(&pages, 2).await;
    visit(&pages[0], list.as_str()).await;
    until(&pages[0], &says(".drafts .under", "Done")).await;
}

/// Keeps `window.deaf` pages from hearing their socket.
const DEAF: &str = "const Real = WebSocket; window.WebSocket = class extends Real { set onmessage(f) { super.onmessage = f && ((e) => { if (!window.deaf) f(e); }); } };";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn of_two_browsers_taking_one_pack_the_second_is_told_it_has_gone() {
    let (_dd, live, browsers) = drafting(2).await;
    let host = open(
        &browsers[0],
        &format!("http://{}/draft", live.addr),
        DESKTOP,
    )
    .await;
    let link = start(&host, live.addr, &[("how", "first")]).await;
    let other = browsers[1].new_page("about:blank").await.unwrap();
    other.evaluate_on_new_document(DEAF).await.unwrap();
    visit(&other, link.as_str()).await;
    until(&host, &gone(".invite")).await;

    // Both have the pack open, and the second has not heard of the first's taking it.
    tap(&other, ".board .pack").await;
    until(&other, &there(TAKE)).await;
    eval(&other, "window.deaf = true").await;
    take(&host).await;
    until(&host, &counts(TAKEN, 1)).await;
    tap(&other, TAKE).await;
    until(&other, &says("#toast", "that pack has been taken")).await;
    assert_eq!(count(&host, ".seat[data-seat=\"1\"] .slot.full").await, 0);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_cube_says_why_it_cannot_be_drafted_and_so_does_a_deckdumpster() {
    let (dd, live, browsers) = drafting(1).await;
    let list = format!("http://{}/draft", live.addr);
    let page = open(&browsers[0], &list, DESKTOP).await;
    // Cubes with no packs are left out, and a picture is of the rarest card that is no basic land.
    until(&page, &counts(".cube", 2)).await;
    let body = eval(&page, "document.querySelector('#app').textContent").await;
    let body = body.as_str().unwrap();
    assert!(
        !body.contains("Booster draft") && !body.contains("Pick-2"),
        "{body}"
    );
    until(&page, &says(".cube", "10 packs of 20")).await;
    let art =
        "document.querySelector('.cube i').style.backgroundImage.includes('art_crop/1-angel')";
    until(&page, art).await;
    tap(&page, &setting("seats", "4")).await;
    tap(&page, &setting("laid", "5")).await;
    until(&page, &says(".refused", "lay out at least 8")).await;
    until(&page, &there("#app [data-start]:disabled")).await;
    tap(&page, &setting("seats", "2")).await;
    tap(&page, &setting("cube", "2")).await;
    until(&page, &says(".refused", "needs at least 4; it has 3")).await;
    until(&page, &there("#app [data-start]:disabled")).await;
    // No number the cube does not have.
    assert_eq!(count(&page, "#app [data-set=\"laid\"]").await, 1);

    // A cube of just as many packs as a number offered is offered once, as all of them.
    let five = browsers[0].new_page("about:blank").await.unwrap();
    let rewrite = "const real = fetch; window.fetch = async (url, how) => { const answer = await real(url, how); if (!String(url).endsWith('/api/play/cubes')) return answer; const cubes = await answer.json(); cubes[0].packs = 5; return new Response(JSON.stringify(cubes)); };";
    five.evaluate_on_new_document(rewrite).await.unwrap();
    visit(&five, list.as_str()).await;
    until(&five, &says("#app [data-set=\"laid\"]", "All 5")).await;
    assert_eq!(count(&five, "#app [data-set=\"laid\"]").await, 1);
    assert_eq!(
        count(&five, "#app [data-set=\"laid\"][aria-pressed=\"true\"]").await,
        1
    );
    five.close().await.unwrap();

    // Signed out, it says so, and reads the cubes once signed in.
    let signed_out = live.browser_keeping("signed-out").await;
    let page = open(&signed_out, &list, DESKTOP).await;
    until(&page, &says(".said", "Sign in to deckdumpster")).await;
    tap(&page, "#app [data-signin]").await;
    dd.signed_in().await;
    page.bring_to_front().await.unwrap();
    until(&page, &there(".cube")).await;

    // An address that answers nothing: its port is held, and each connection closed as it arrives.
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let absent = format!("http://{}", closed.local_addr().unwrap());
    tokio::spawn(async move { while closed.accept().await.is_ok() {} });
    let unreached = "deckdumpster can't be reached.";
    let cases = [
        (Some(absent), None, unreached),
        (Some(dd.address.clone()), Some("broken"), unreached),
        (Some(dd.address.clone()), Some("outsider"), unreached),
        (
            Some(dd.address.clone()),
            Some("new"),
            "You have no cubes in deckdumpster yet.",
        ),
        (
            Some(dd.address.clone()),
            Some("bo"),
            "None of your cubes in deckdumpster has packs.",
        ),
        (None, None, "No deckdumpster is set up here"),
    ];
    for (n, (address, who, line)) in cases.into_iter().enumerate() {
        let live = serve_with(address).await;
        let browser = live.browser().await;
        if let Some(who) = who {
            sign_in_there(&browser, &dd, who).await;
        }
        let page = open(&browser, &format!("http://{}/draft", live.addr), DESKTOP).await;
        until(&page, &says(".said", line)).await;
        assert_eq!(
            count(&page, ".cube, #app [data-start]").await,
            0,
            "case {n}"
        );
    }
}

/// Nothing goes off to the side.
const NARROW: &str = "document.documentElement.scrollWidth <= innerWidth";

/// How many of what `css` finds are wholly in the first screen.
fn on_screen(css: &str) -> String {
    format!(
        "[...document.querySelectorAll(`{css}`)].filter((e) => {{ const r = e.getBoundingClientRect(); return r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth; }}).length"
    )
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_board_fits_a_desktop_and_a_phone() {
    let (_dd, live, browsers) = drafting(4).await;
    for players in [2, 4] {
        let seats = players.to_string();
        let laid = if players == 2 { "5" } else { "9" };
        let settings = [("seats", seats.as_str()), ("laid", laid), ("how", "order")];
        let (pages, _) = seated_draft(live.addr, &browsers[..players], &settings, DESKTOP).await;
        let page = &pages[0];
        eval(page, "scrollTo(0, 0)").await;
        assert_eq!(number(page, &on_screen(".seat")).await, players as i64);
        if players == 2 {
            assert_eq!(number(page, &on_screen(".board .pack")).await, 5);
        }
        let screen = SetDeviceMetricsOverrideParams::new(PHONE[0], PHONE[1], 1.0, false);
        page.execute(screen).await.unwrap();
        until(page, "innerWidth === 390").await;
        eval(page, "scrollTo(0, 0)").await;
        assert_eq!(eval(page, NARROW).await, json!(true));
        let shown = number(page, &on_screen(".board .pack")).await;
        assert!(shown >= 4, "{players} players: {shown} packs");
        tap(page, ".board .pack").await;
        until(page, &there("#pack[open] .card")).await;
        assert_eq!(number(page, &on_screen("#pack .df button")).await, 2);
        assert_eq!(eval(page, NARROW).await, json!(true));
        for page in pages {
            page.close().await.unwrap();
        }
    }
    let page = open(&browsers[0], &format!("http://{}/draft", live.addr), PHONE).await;
    until(&page, &there(".cube")).await;
    until(&page, &there(".drafts .under")).await;
    assert_eq!(eval(&page, NARROW).await, json!(true));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_host_frees_a_seat_for_another_and_a_player_leaves() {
    let (_dd, live, browsers) = drafting(3).await;
    let host = open(
        &browsers[0],
        &format!("http://{}/draft", live.addr),
        DESKTOP,
    )
    .await;
    let link = start(&host, live.addr, &[("seats", "2")]).await;
    // Until the host is joined, the link is there to send.
    until(&host, &there(".invite input")).await;
    let bo = open(&browsers[1], &link, DESKTOP).await;
    // The name deckdumpster gives, as at a table.
    until(&host, &says(".seat[data-seat=\"1\"]", "Bo")).await;

    // Asked once, and saying no changes nothing.
    tap(&host, "#app [data-free=\"1\"]").await;
    tap(&host, "#ask [data-no]").await;
    tap(&host, "#app [data-free=\"1\"]").await;
    tap(&host, "#ask [data-yes]").await;
    until(&bo, &says("[role=alert]", "no longer have a seat")).await;
    until(&host, &says(".seat[data-seat=\"1\"]", "Nobody yet")).await;

    let cy = open(&browsers[2], &link, DESKTOP).await;
    until(&cy, &says(".seat[data-seat=\"1\"]", "(you)")).await;
    until(&host, &says(".seat[data-seat=\"1\"]", "Player 2")).await;
    tap(&cy, "#app [data-leave]").await;
    tap(&cy, "#ask [data-yes]").await;
    until(&cy, "location.pathname === '/draft'").await;
    until(&host, &says(".seat[data-seat=\"1\"]", "Nobody yet")).await;
    until(&host, &there(".invite input")).await;
}

/// The server's clock, stopped at a time the test names.
struct Stopped(Duration);

impl play::Clock for Stopped {
    fn now(&self) -> Duration {
        self.0
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn from_a_week_before_a_draft_is_deleted_its_page_says_when() {
    // 1 December 2026, noon: the draft goes 60 days after, on 30 January.
    const MADE: u64 = 1_796_126_400;
    const DAY: u64 = 86_400;
    let dd = deckdumpster::StandIn::start().await;
    let dir = TempDir::new().unwrap();
    let (server, _) = Server::open(Config {
        dir: dir.path().join("games"),
        seed: Some(1),
        clock: Arc::new(Stopped(Duration::from_secs(MADE))),
        deckdumpster: Some(dd.address.clone()),
        ..Config::default()
    })
    .unwrap();
    let listener = server
        .bind(parse_listen_addr("127.0.0.1", 0).unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server.serve(listener));
    let browser = browser_in(dir.path().join("chrome")).await;
    sign_in_there(&browser, &dd, "ann").await;

    for (days, told) in [(52, false), (54, true)] {
        let page = browser.new_page("about:blank").await.unwrap();
        let today = (MADE + days * DAY) * 1000;
        page.evaluate_on_new_document(format!("window.today = () => {today}"))
            .await
            .unwrap();
        start(&page, addr, &[]).await;
        assert_eq!(
            count(&page, ".soon").await,
            i64::from(told),
            "{days} days on"
        );
        if told {
            until(&page, &says(".soon", "deleted on January 30")).await;
        }
        page.close().await.unwrap();
    }
}

/// A key as a keyboard sends it, which moves the focus and presses buttons.
async fn key(page: &Page, name: &str, code: i64, text: &str) {
    for kind in [DispatchKeyEventType::KeyDown, DispatchKeyEventType::KeyUp] {
        let mut event = DispatchKeyEventParams::builder()
            .r#type(kind.clone())
            .key(name)
            .code(name)
            .windows_virtual_key_code(code);
        if kind == DispatchKeyEventType::KeyDown && !text.is_empty() {
            event = event.text(text);
        }
        page.execute(event.build().unwrap()).await.unwrap();
    }
}

/// Presses Tab until `css` has the focus.
async fn tab_to(page: &Page, css: &str) {
    let there = format!("document.activeElement.matches(`{css}`)");
    for _ in 0..60 {
        if eval(page, &there).await == json!(true) {
            return;
        }
        key(page, "Tab", 9, "").await;
    }
    panic!("never reached {css}");
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_pack_is_taken_by_keyboard_alone_and_by_touch() {
    let (_dd, live, browsers) = drafting(2).await;
    let (pages, _) = seated_draft(live.addr, &browsers, &[("how", "first")], DESKTOP).await;

    let page = &pages[0];
    page.bring_to_front().await.unwrap();
    tab_to(page, ".board .pack").await;
    key(page, "Enter", 13, "\r").await;
    until(page, &there("#pack[open]")).await;
    tab_to(page, TAKE).await;
    key(page, "Enter", 13, "\r").await;
    until(page, &counts(".seat[data-seat=\"0\"] .slot.full", 1)).await;
    // The keyboard is where it was.
    until(page, "document.activeElement.matches('.pack.took')").await;

    let page = &pages[1];
    page.execute(SetTouchEmulationEnabledParams::new(true))
        .await
        .unwrap();
    page.bring_to_front().await.unwrap();
    until(page, &counts(TAKEN, 1)).await;
    for css in [".board .pack:not(.took)", TAKE] {
        until(page, &there(css)).await;
        finger_down(page, centre(page, css).await).await;
        finger_up(page).await;
    }
    until(page, &counts(".seat[data-seat=\"1\"] .slot.full", 1)).await;
}

/// Drafts two packs each and goes on to every player's view of the decks.
async fn to_the_decks(pages: &[Page]) {
    take_turns(pages, pages.len() * 2).await;
    for page in pages {
        until(page, OVER).await;
        tap(page, "#app [data-see]").await;
        until(page, &counts(".deckc", pages.len())).await;
    }
}

/// Every page presses Take it to the table, the first first, and the game is begun at the one
/// table they reach. Gives its address.
async fn play_from_the_decks(pages: &[Page], life: u32) -> String {
    let mut table = None;
    for (seat, page) in pages.iter().enumerate() {
        // The life is asked only of whoever would open the table.
        if seat == 0 {
            until(page, &there(".life input")).await;
            if life != 20 {
                eval(page, "document.querySelector('.life input').select()").await;
                for digit in life.to_string().chars() {
                    key(page, &digit.to_string(), 0, &digit.to_string()).await;
                }
            }
        } else {
            until(page, &gone(".life")).await;
        }
        tap(page, "#app [data-table]").await;
        until(page, "location.pathname.startsWith('/table/')").await;
        let at = eval(page, "location.href").await;
        let at = at.as_str().unwrap().to_string();
        assert_eq!(*table.get_or_insert_with(|| at.clone()), at);
        let mine = format!(".seats li:nth-child({}) b", seat + 1);
        until(page, &says(&format!("#lobby {mine}"), "(you)")).await;
        until(page, &says("#lobby .mine", "Ready: 40 cards")).await;
        until(page, &says("#lobby .life", &format!("{life} life each"))).await;
    }
    let ready = counts("#lobby .seats .ready", pages.len());
    for page in pages {
        until(page, &ready).await;
    }
    tap_on(&pages[0], "#lobby [data-begin]").await;
    for page in pages {
        until(page, "document.querySelector('#lobby').hidden").await;
        until(page, &counts(".seat[data-seat]", pages.len())).await;
    }
    table.unwrap()
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_draft_goes_from_the_last_pick_to_a_game_and_to_another_with_two_and_with_four() {
    let (_dd, live, browsers) = drafting(4).await;
    for (players, life) in [(2, 25), (4, 20)] {
        let seats = players.to_string();
        let laid = if players == 2 { "5" } else { "9" };
        let settings = [("seats", seats.as_str()), ("laid", laid), ("how", "order")];
        let (pages, link) = seated_draft(live.addr, &browsers[..players], &settings, DESKTOP).await;
        to_the_decks(&pages).await;
        // Each sees every deck, and may take only their own to the table.
        for (seat, page) in pages.iter().enumerate() {
            assert_eq!(count(page, ".deckc [data-pack]").await, players as i64 * 2);
            assert_eq!(count(page, "#app [data-table]").await, 1);
            until(
                page,
                &says(&format!("[data-deck=\"{seat}\"]"), "Your deck · 40 cards"),
            )
            .await;
            assert_eq!(count(page, "#app [data-copy-list]").await, players as i64);
        }
        let first = play_from_the_decks(&pages, life).await;
        for page in &pages {
            visit(page, link.as_str()).await;
            tap(page, "#app [data-see]").await;
        }
        let second = play_from_the_decks(&pages, 20).await;
        assert_ne!(first, second);
        for page in pages {
            page.close().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_finished_draft_is_copied_and_started_again_and_fits_a_phone() {
    let (_dd, live, browsers) = drafting(2).await;
    let settings = [("seats", "2"), ("laid", "7"), ("how", "first")];
    let (pages, link) = seated_draft(live.addr, &browsers, &settings, DESKTOP).await;
    to_the_decks(&pages).await;
    let [host, other] = &pages[..] else {
        panic!("two players")
    };

    // A pack's name opens its cards.
    tap(host, ".deckc [data-pack]").await;
    until(host, &there("#pack[open] .card")).await;
    tap(host, "#pack [data-close]").await;

    let keep =
        "navigator.clipboard.writeText = (t) => { window.copied = t; return Promise.resolve(); }";
    eval(host, keep).await;
    tap(host, "#app [data-copy-list=\"1\"]").await;
    until(host, &says("#app [data-copy-list=\"1\"]", "Copied")).await;
    let copied = eval(host, "window.copied").await;
    assert!(copied.as_str().unwrap().contains("(FDN) 740\n"), "{copied}");

    let screen = SetDeviceMetricsOverrideParams::new(PHONE[0], PHONE[1], 1.0, false);
    other.execute(screen).await.unwrap();
    until(other, "innerWidth === 390").await;
    assert_eq!(eval(other, NARROW).await, json!(true));

    assert_eq!(count(other, "#app [data-again]").await, 0);
    tap(host, "#app [data-again]").await;
    until(host, &format!("location.href !== `{link}`")).await;
    until(host, &there(".board .pack")).await;
    let next = eval(host, "location.href").await;
    let next = next.as_str().unwrap();
    tap(other, "#app a[data-key=\"next\"]").await;
    until(other, &format!("location.href === `{next}`")).await;
    for page in [host, other] {
        until(page, &says(".seats", "(you)")).await;
        until(page, &counts(".board .pack", 7)).await;
        until(page, &gone(".invite")).await;
        assert_eq!(count(page, TAKEN).await, 0);
    }
}

/// Presses Save and pull, and gives the link it went to.
async fn hand_over(page: &Page, dd: &deckdumpster::StandIn) -> String {
    tap(page, "#app [data-keep]").await;
    let there = format!(
        "location.origin === `{}` && location.pathname === '/draft'",
        dd.address
    );
    until(page, &there).await;
    let link = eval(page, "location.href").await;
    link.as_str().unwrap().to_string()
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_host_alone_saves_every_deck_in_deckdumpster_with_two_and_with_four() {
    let (dd, live, browsers) = drafting(4).await;
    for players in [2, 4] {
        let seats = players.to_string();
        let laid = if players == 2 { "5" } else { "9" };
        let settings = [("seats", seats.as_str()), ("laid", laid), ("how", "first")];
        let (pages, link) = seated_draft(live.addr, &browsers[..players], &settings, DESKTOP).await;
        to_the_decks(&pages).await;
        let host = &pages[0];
        until(host, &there(".handover")).await;
        until(
            host,
            &says("#app", "Only you see the button to save and pull"),
        )
        .await;
        for page in &pages[1..] {
            let asked =
                "performance.getEntriesByType('resource').some((e) => e.name.endsWith('/table'))";
            until(page, asked).await;
            assert_eq!(count(page, ".handover, [data-keep]").await, 0);
            let told = "document.querySelector('#app').textContent.includes('Only you see')";
            assert_eq!(eval(page, told).await, json!(false));
        }

        // What each deck on the page holds is what the link says it holds.
        let shown = eval(
            host,
            "[...document.querySelectorAll('[data-deck]')].map((d) => ({ seat: Number(d.dataset.deck), packs: [...d.querySelectorAll('[data-pack]')].map((p) => Number(p.dataset.pack)) }))",
        )
        .await;
        let seen = "fetch(`/api/drafts/${location.pathname.split('/')[2]}`).then((a) => a.json())";
        let view = eval(host, seen).await;
        let mut expected = shown.as_array().unwrap().clone();
        for (deck, seat) in expected.iter_mut().zip(view["seats"].as_array().unwrap()) {
            assert_eq!(deck["seat"], seat["seat"]);
            deck["name"] = seat["name"].clone();
            for empty in ["main", "side"] {
                deck[empty] = json!([]);
            }
            deck["basics"] = json!({});
        }

        let sent = requests(host).await;
        let first = hand_over(host, &dd).await;
        let handed = dd.read_draft(&first).unwrap();
        assert_eq!(handed["draft"], view["draft"]);
        assert_eq!(handed["cube"], view["cube"]["id"]);
        assert_eq!(handed["kind"], "packs");
        assert_eq!(handed["players"], json!(expected));
        assert_eq!(handed["players"][0]["name"], "Ann of Dumpster");
        assert_eq!(handed["players"].as_array().unwrap().len(), players);

        // Back is the draft again, and pressed again it hands over the same one.
        eval(host, "setTimeout(() => history.back())").await;
        tap(host, "#app [data-see]").await;
        assert_eq!(hand_over(host, &dd).await, first);

        // No request, to this server or to that one, says what followed the `#`.
        let (_, fragment) = first.split_once('#').unwrap();
        let sent = sent.lock().unwrap().clone();
        let to_there = format!("{}/draft", dd.address);
        assert!(
            sent.iter().any(|r| r["url"] == to_there.as_str()),
            "{sent:?}"
        );
        for request in &sent {
            let all = request.to_string();
            assert!(!all.contains(&fragment[..40]), "{all}");
        }

        visit(host, link.as_str()).await;
        tap(host, "#app [data-see]").await;
        until(host, &there(".handover")).await;
        let screen = SetDeviceMetricsOverrideParams::new(PHONE[0], PHONE[1], 1.0, false);
        host.execute(screen).await.unwrap();
        until(host, "innerWidth === 390").await;
        assert_eq!(eval(host, NARROW).await, json!(true));
        for page in pages {
            page.close().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn with_no_deckdumpster_set_there_is_nothing_to_save_to() {
    let live = serve().await;
    let browsers = [
        live.browser_keeping("host").await,
        live.browser_keeping("friend").await,
    ];
    let front = format!("http://{}/draft", live.addr);
    let host = open(&browsers[0], &front, DESKTOP).await;
    let friend = open(&browsers[1], &front, DESKTOP).await;
    // No cube can be read here, so the draft is handed over by the test.
    let post = |url: &str, body: Value| {
        format!(
            "fetch(`{url}`, {{ method: 'POST', headers: {{ 'content-type': 'application/json' }}, body: JSON.stringify({body}) }}).then((a) => a.json())"
        )
    };
    let packs: Vec<Value> = (1..=4)
        .map(|id| json!({ "id": id, "name": format!("Pack {id}"), "description": "", "cards": [] }))
        .collect();
    let body = json!({
        "cube": { "id": 1, "name": "Empty", "order": "rarity", "packs": packs, "cards": [] },
        "settings": { "seats": 2, "by": "random", "how": "dealt", "order": "snake" },
    });
    let made = eval(&host, &post("/api/drafts", body)).await;
    let draft = made["draft"].as_str().unwrap();
    let joined = eval(
        &friend,
        &post(&format!("/api/drafts/{draft}/join"), json!({})),
    )
    .await;
    assert_eq!(joined["over"], true);

    visit(&host, format!("{front}/{draft}").as_str()).await;
    tap(&host, "#app [data-see]").await;
    until(&host, &counts(".deckc", 2)).await;
    let asked = "performance.getEntriesByType('resource').some((e) => e.name.endsWith('/api/me'))";
    until(&host, asked).await;
    assert_eq!(count(&host, ".handover, [data-keep]").await, 0);
    let told = "document.querySelector('#app').textContent.includes('Only you see')";
    assert_eq!(eval(&host, told).await, json!(false));
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn four_card_decks_fit_in_the_link_and_arrive_whole() {
    let dd = deckdumpster::StandIn::start().await;
    let live = serve().await;
    let browser = live.browser().await;
    let page = open(&browser, &format!("http://{}/draft", live.addr), DESKTOP).await;
    // Forty printings to play and twenty left out, each id as long as a real one.
    let cards = |seat: u32, from: u32, n: u32| -> Vec<Value> {
        let card = |i| json!([format!("{seat:08}-0000-4000-8000-{i:012}"), "nonfoil", 1]);
        (from..from + n).map(card).collect()
    };
    let long = "Zoë 🐉 Ōkami ".repeat(8);
    let names = ["Ann", long.as_str(), "Chloë <b>&?#", "Дмитрий"];
    let players: Vec<Value> = (0..4)
        .map(|seat| {
            json!({
                "seat": seat, "name": names[seat as usize],
                "main": cards(seat, 0, 40), "side": cards(seat, 40, 20),
                "basics": { "W": 9, "U": 8 },
            })
        })
        .collect();
    let draft = json!({
        "draft": "0123456789abcdef0123456789abcdef", "cube": 2, "kind": "quick",
        // The last second of 2027-01-01 in UTC.
        "made": 1_798_847_999, "players": players,
    });
    let js = format!(
        "import('/page/draft/link.js').then((m) => m.link('{}', {draft}))",
        dd.address
    );
    let link = eval(&page, &js).await;
    let handed = dd.read_draft(link.as_str().unwrap()).unwrap();

    let mut expected = draft.clone();
    expected["v"] = json!(1);
    expected["made"] = json!("2027-01-01");
    for player in expected["players"].as_array_mut().unwrap() {
        player["packs"] = json!([]);
    }
    // A name deckdumpster would refuse is cut to what it takes.
    expected["players"][1]["name"] = json!(long.chars().take(60).collect::<String>());
    assert_eq!(handed, expected);

    // And the browser takes it there whole.
    visit(&page, link.as_str().unwrap()).await;
    assert_eq!(eval(&page, "location.href").await, link);
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn the_start_page_leads_to_drafting_with_how_many_wait_unless_it_is_off() {
    let (_dd, live, browsers) = drafting(1).await;
    let front = format!("http://{}/", live.addr);
    let page = open(&browsers[0], &front, DESKTOP).await;
    until(&page, &there("#lobby .drafting a[href=\"/draft\"]")).await;
    assert_eq!(count(&page, "#lobby .drafting b").await, 0);

    // The host of a draft whose packs are to be chosen is waited for.
    start(&page, live.addr, &[("by", "host"), ("laid", "5")]).await;
    visit(&page, front.as_str()).await;
    until(&page, &says("#lobby .drafting", "1 draft waits for you")).await;
    // So is the link on the page that offers a new table.
    visit(&page, format!("{front}?left").as_str()).await;
    until(&page, &there("#lobby [data-new]")).await;
    until(&page, &says("#lobby .drafting", "1 draft waits for you")).await;

    let dir = TempDir::new().unwrap();
    let (server, _) = Server::open(Config {
        dir: dir.path().join("games"),
        seed: Some(1),
        drafting: false,
        ..Config::default()
    })
    .unwrap();
    let listener = server
        .bind(parse_listen_addr("127.0.0.1", 0).unwrap())
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server.serve(listener));
    let page = open(&browsers[0], &format!("http://{addr}/"), DESKTOP).await;
    // The boxes for a deck show once the page has heard of itself, which is when the link would.
    until(&page, &there("#lobby .choose:not([hidden])")).await;
    assert_eq!(count(&page, ".drafting").await, 0);
}

/// A loose-card cube for browser tests, with enough cards for 2..4 players × 3 boosters and both
/// single-faced and double-faced cards across costs and colours.
fn card_cube_json() -> Value {
    let mut cards = Vec::new();
    let mut idx = 0usize;
    let mut push = |rarity: &str, count: usize| {
        for _ in 0..count {
            idx += 1;
            let dfc = idx % 3 == 0;
            let is_land = rarity == "common" && idx % 17 == 0;
            let kind = if is_land {
                "Land"
            } else if dfc {
                "Creature — Human // Creature — Insect"
            } else {
                "Creature — Human"
            };
            let value = if is_land { 0 } else { (idx % 7) as u64 };
            let back = if dfc {
                json!(format!("https://cards.example/back/{idx}.jpg"))
            } else {
                Value::Null
            };
            let colors = if is_land {
                json!([])
            } else {
                let color = ["W", "U", "B", "R", "G"][idx % 5];
                json!([color])
            };
            cards.push(json!({
                "printing": format!("card-{idx}"),
                "finish": "nonfoil",
                "count": 1,
                "deal": 1,
                "name": format!("Card {idx}"),
                "set": "isd",
                "number": idx.to_string(),
                "rarity": rarity,
                "type": kind,
                "cost": format!("{{{value}}}"),
                "value": value,
                "colors": colors,
                "picture": format!("https://cards.example/normal/{idx}.jpg"),
                "back": back,
            }));
        }
    };
    push("common", 140);
    push("uncommon", 40);
    push("rare", 12);
    push("mythic", 4);
    json!({
        "id": 3,
        "name": "Innistrad",
        "order": "rarity",
        "packs": [],
        "cards": cards,
    })
}

/// Starts a booster or pick-2 draft directly via `/api/drafts` from `page` (since both kinds are
/// hidden on `/draft` until #80), visits its page, and returns its link.
async fn start_card_draft(
    page: &Page,
    at: SocketAddr,
    kind: &str,
    seats: u8,
    boosters: u8,
) -> String {
    visit(page, format!("http://{at}/draft").as_str()).await;
    until(page, &there("#app")).await;
    let body = json!({
        "cube": card_cube_json(),
        "kind": kind,
        "settings": { "seats": seats, "boosters": boosters },
        "name": "Ann of Dumpster",
    });
    let js = format!(
        r#"(async () => {{
            const r = await fetch('/api/drafts', {{
                method: 'POST',
                headers: {{ 'content-type': 'application/json' }},
                body: JSON.stringify({body}),
            }});
            if (!r.ok) throw new Error(r.status + ' ' + await r.text());
            return (await r.json()).draft;
        }})()"#
    );
    let draft_id = eval(page, &js).await;
    let link = format!("http://{at}/draft/{}", draft_id.as_str().unwrap());
    visit(page, link.as_str()).await;
    until(page, &there(".seats")).await;
    link
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_pick2_draft_queues_boosters_peeks_both_faces_and_finishes_open() {
    let (_dd, live, browsers) = drafting(2).await;
    let ann = open(
        &browsers[0],
        &format!("http://{}/draft", live.addr),
        DESKTOP,
    )
    .await;
    let link = start_card_draft(&ann, live.addr, "pick2", 2, 3).await;
    let bo = open(&browsers[1], &link, DESKTOP).await;

    // Both seats filled: each sees a 15-card booster and 1 booster waiting.
    for page in [&ann, &bo] {
        until(page, &counts(".cards.open .cardb", 15)).await;
        until(page, &says(".bar2", "Take 2 cards")).await;
        until(page, &says(".bar2", "1 booster waiting")).await;
        until(page, &there("#app [data-pick]:disabled")).await;
    }

    // Even in pick-2 (wider confirm button), all 15 cards and confirm fit on a phone screen.
    bo.execute(SetDeviceMetricsOverrideParams::new(
        PHONE[0], PHONE[1], 1.0, false,
    ))
    .await
    .unwrap();
    until(&bo, "innerWidth === 390").await;
    eval(&bo, "scrollTo(0, 0)").await;
    assert_eq!(eval(&bo, NARROW).await, json!(true));
    assert_eq!(number(&bo, &on_screen(".cards.open .cardb")).await, 15);
    assert_eq!(number(&bo, &on_screen("#app [data-pick]")).await, 1);
    bo.execute(SetDeviceMetricsOverrideParams::new(
        DESKTOP[0], DESKTOP[1], 1.0, false,
    ))
    .await
    .unwrap();
    until(&bo, "innerWidth === 1280").await;

    // Hovering a double-faced card shows both faces large, and clicking still chooses it.
    eval(&ann, "window.peekWait = 50").await;
    point(&ann, ".cards.open .cardb[data-back]").await;
    until(&ann, "!document.querySelector('#peek').hidden").await;
    assert_eq!(count(&ann, "#peek.two .card").await, 2);
    assert_eq!(
        eval(
            &ann,
            "getComputedStyle(document.querySelector('#peek')).pointerEvents"
        )
        .await,
        json!("none")
    );
    tap(&ann, ".cards.open .cardb[data-back]").await;
    until(&ann, "document.querySelector('#peek').hidden").await;
    until(&ann, &counts(".cards.open .cardb.held", 1)).await;

    // Choosing a third card when 2 are already chosen drops the first.
    let first = eval(
        &ann,
        "document.querySelector('.cards.open .cardb.held').dataset.hold",
    )
    .await;
    let first = first.as_str().unwrap().to_string();
    tap(&ann, ".cards.open .cardb:not(.held)").await;
    until(&ann, &counts(".cards.open .cardb.held", 2)).await;
    until(&ann, &says("#app [data-pick]", "Take these (2 of 2)")).await;
    tap(&ann, ".cards.open .cardb:not(.held)").await;
    until(&ann, &counts(".cards.open .cardb.held", 2)).await;
    assert_eq!(
        eval(
            &ann,
            &format!("document.querySelector('.cards.open [data-hold=\"{first}\"]').classList.contains('held')")
        )
        .await,
        json!(false)
    );

    // Confirm pick 1 for Ann: Ann now waits for others while seeing her 2 cards by cost,
    // and Bo now has 2 boosters waiting.
    tap(&ann, "#app [data-pick]:not(:disabled)").await;
    until(&ann, &says(".turn", "Waiting for the others")).await;
    assert_eq!(count(&ann, ".cards.open").await, 0);
    until(&ann, &says("#app", "Your cards, by cost · 2")).await;
    assert_eq!(count(&ann, ".mine .cardb").await, 2);
    until(&bo, &says(".bar2", "2 boosters waiting")).await;

    // Drafts under way shows how many boosters wait for Bo.
    let bo_list = open(
        &browsers[1],
        &format!("http://{}/draft", live.addr),
        DESKTOP,
    )
    .await;
    until(&bo_list, &says(".drafts .under", "Innistrad, Pick-2")).await;
    until(
        &bo_list,
        &says(".drafts .under .mine", "2 boosters waiting"),
    )
    .await;
    bo_list.close().await.unwrap();

    // Finish the rest of the pick-2 draft, alternating players taking all waiting boosters.
    let pick_all = async |page: &Page| loop {
        let has_booster = eval(
            page,
            "document.querySelectorAll('.cards.open .cardb').length",
        )
        .await;
        if has_booster.as_i64().unwrap_or(0) == 0 {
            break;
        }
        let need = eval(
            page,
            "document.querySelector('.turn')?.textContent.includes('2') ? 2 : 1",
        )
        .await
        .as_i64()
        .unwrap();
        let before = eval(
            page,
            "[...document.querySelectorAll('.cards.open .cardb')].map((b) => b.dataset.hold).join(',')",
        )
        .await;
        for _ in 0..need {
            tap(page, ".cards.open .cardb:not(.held)").await;
        }
        tap(page, "#app [data-pick]:not(:disabled)").await;
        until(
            page,
            &format!(
                "[...document.querySelectorAll('.cards.open .cardb')].map((b) => b.dataset.hold).join(',') !== `{}`",
                before.as_str().unwrap()
            ),
        )
        .await;
    };

    let mut turn = 1usize;
    let pages = [&ann, &bo];
    let mut saw_early_finish = false;
    loop {
        if eval(
            &ann,
            "document.querySelector('h1')?.textContent === 'Everyone is done'",
        )
        .await
            == json!(true)
        {
            break;
        }
        pick_all(pages[turn]).await;
        if eval(
            &bo,
            "document.querySelector('.turn')?.textContent === 'You finished drafting'",
        )
        .await
            == json!(true)
        {
            saw_early_finish = true;
            until(&bo, &says("#app", "Waiting for Ann of Dumpster")).await;
            until(&bo, &says("#app", "Your cards, by cost · 45")).await;
            assert_eq!(count(&bo, ".pool").await, 0);
        }
        turn = 1 - turn;
    }
    assert!(saw_early_finish, "Bo should finish before Ann's last pick");

    // Once all are done, everyone sees every player's 45 cards and no Take it to the table button.
    for page in [&ann, &bo] {
        until(page, &says("h1", "Everyone is done")).await;
        until(page, &counts(".pool", 2)).await;
        assert_eq!(count(page, "[data-pool=\"0\"] .cardb").await, 45);
        assert_eq!(count(page, "[data-pool=\"1\"] .cardb").await, 45);
        assert_eq!(count(page, "#app [data-table]").await, 0);
        assert_eq!(eval(page, NARROW).await, json!(true));
    }
}

/// Counts in `window.told` the drafts a page's socket has given it.
const TOLD: &str = "window.told = 0; const Real = WebSocket; window.WebSocket = class extends Real { set onmessage(f) { super.onmessage = f && ((e) => { f(e); if (JSON.parse(e.data).type === 'draft') window.told++; }); } };";

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn a_press_on_a_card_chooses_it_though_the_page_changes_before_the_release() {
    use DispatchMouseEventType::{MouseMoved, MousePressed, MouseReleased};
    let (_dd, live, browsers) = drafting(2).await;
    let ann = browsers[0].new_page("about:blank").await.unwrap();
    ann.evaluate_on_new_document(TOLD).await.unwrap();
    let link = start_card_draft(&ann, live.addr, "pick2", 2, 3).await;
    let bo = open(&browsers[1], &link, DESKTOP).await;
    until(&ann, &says(".bar2", "1 booster waiting")).await;
    until(&bo, &counts(".cards.open .cardb", 15)).await;

    // Its picture goes, as one that does not come does.
    let card = ".cards.open .cardb";
    let picture = format!(
        "document.querySelector(`{card} .card`).appendChild(new Image()).id = 'pressed'"
    );
    eval(&ann, &picture).await;
    let at = centre(&ann, card).await;
    mouse(&ann, MouseMoved, at, false, 0).await;
    mouse(&ann, MousePressed, at, true, 0).await;
    eval(&ann, "document.querySelector('#pressed').remove()").await;
    mouse(&ann, MouseReleased, at, false, 0).await;
    until(&ann, &counts(".cards.open .cardb.held", 1)).await;

    // A friend's pick changes how many boosters wait.
    let at = centre(&ann, ".cards.open .cardb:not(.held)").await;
    mouse(&ann, MouseMoved, at, false, 0).await;
    mouse(&ann, MousePressed, at, true, 0).await;
    let told = number(&ann, "window.told").await;
    tap(&bo, ".cards.open .cardb:not(.held)").await;
    tap(&bo, ".cards.open .cardb:not(.held)").await;
    tap(&bo, "#app [data-pick]:not(:disabled)").await;
    until(&ann, &format!("window.told > {told}")).await;
    mouse(&ann, MouseReleased, at, false, 0).await;
    until(&ann, &counts(".cards.open .cardb.held", 2)).await;
    until(&ann, &says(".bar2", "2 boosters waiting")).await;
}

#[tokio::test]
#[ignore = "needs Chrome: gate.sh runs it"]
async fn on_a_phone_all_fifteen_cards_fit_in_four_columns_with_confirm_in_view_and_touch_hold_peeks()
 {
    let (_dd, live, browsers) = drafting(2).await;
    let ann = open(&browsers[0], &format!("http://{}/draft", live.addr), PHONE).await;
    let link = start_card_draft(&ann, live.addr, "booster", 2, 3).await;
    let bo = open(&browsers[1], &link, PHONE).await;

    until(&ann, &counts(".cards.open .cardb", 15)).await;
    until(&ann, &says(".bar2", "Take 1 card")).await;
    assert_eq!(eval(&ann, NARROW).await, json!(true));

    // Four columns: the first four cards have four distinct x positions, and card 4 aligns with card 0.
    let cols = eval(
        &ann,
        r#"(() => {
            const xs = [...document.querySelectorAll('.cards.open .cardb')].slice(0, 5).map((e) => Math.round(e.getBoundingClientRect().left));
            return new Set(xs.slice(0, 4)).size === 4 && Math.abs(xs[4] - xs[0]) <= 1;
        })()"#,
    )
    .await;
    assert_eq!(cols, json!(true));

    // All 15 cards AND the confirm button are wholly inside the phone screen.
    eval(&ann, "scrollTo(0, 0)").await;
    assert_eq!(number(&ann, &on_screen(".cards.open .cardb")).await, 15);
    assert_eq!(number(&ann, &on_screen("#app [data-pick]")).await, 1);

    // Even when scrolled down, the sticky confirm button stays in view.
    eval(&ann, "scrollTo(0, document.body.scrollHeight)").await;
    assert_eq!(number(&ann, &on_screen("#app [data-pick]")).await, 1);
    eval(&ann, "scrollTo(0, 0)").await;

    // Touch hold on a double-faced card opens both faces large and lifting does NOT choose it;
    // a quick tap DOES choose it.
    ann.execute(SetTouchEmulationEnabledParams::new(true))
        .await
        .unwrap();
    eval(&ann, "window.hold = 80").await;
    let dfc = ".cards.open .cardb[data-back]";
    let at = centre(&ann, dfc).await;
    finger_down(&ann, at).await;
    until(&ann, "!document.querySelector('#peek').hidden").await;
    assert_eq!(count(&ann, "#peek.two .card").await, 2);
    finger_up(&ann).await;
    until(&ann, "document.querySelector('#peek').hidden").await;
    assert_eq!(count(&ann, ".cards.open .cardb.held").await, 0);

    // Quick tap chooses the card and enables Take it.
    eval(&ann, "window.hold = 3600000").await;
    finger_down(&ann, at).await;
    finger_up(&ann).await;
    until(&ann, &counts(".cards.open .cardb.held", 1)).await;
    until(&ann, &there("#app [data-pick]:not(:disabled)")).await;

    // Confirm and check phone layout when waiting for the others.
    let btn = centre(&ann, "#app [data-pick]").await;
    finger_down(&ann, btn).await;
    finger_up(&ann).await;
    until(&ann, &says(".turn", "Waiting for the others")).await;
    assert_eq!(eval(&ann, NARROW).await, json!(true));
    bo.close().await.unwrap();
}
