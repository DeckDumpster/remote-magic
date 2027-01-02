//! A stand-in deckdumpster at an origin of its own: its sign-in, and the decks and cubes of whoever
//! is signed in there, as the contract gives them.

use axum::Json;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

/// A deck name that would run a script if it were taken for HTML.
pub const HTML: &str = "<img src=x onerror=\"window.__ran=1\">";
/// A list with a line that is no card.
pub const BAD: &str = "1 Shock\n1 No Such Card";

pub struct StandIn {
    pub address: String,
    logins: watch::Receiver<usize>,
}

impl StandIn {
    pub async fn start() -> Self {
        let (logins, seen) = watch::channel(0);
        let routes = Router::new()
            .route("/auth/login", get(login))
            .route("/api/play/decks", get(decks))
            .route("/api/play/decks/{id}", get(deck))
            .route("/api/play/cubes", get(cubes))
            .route("/api/play/cubes/{id}", get(cube))
            .with_state(logins);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        Self {
            address,
            logins: seen,
        }
    }

    /// Waits for someone to have signed in through the button, which names nobody.
    pub async fn signed_in(&self) {
        let mut logins = self.logins.clone();
        let wait = logins.wait_for(|n| *n > 0);
        let waited = tokio::time::timeout(std::time::Duration::from_secs(20), wait).await;
        waited.expect("nobody signed in").unwrap();
    }
}

#[derive(serde::Deserialize)]
struct Login {
    who: Option<String>,
}

async fn login(State(logins): State<watch::Sender<usize>>, Query(login): Query<Login>) -> Response {
    let who = match login.who {
        Some(who) => who,
        None => {
            logins.send_modify(|n| *n += 1);
            "ann".into()
        }
    };
    let cookie = format!("dumpster={who}; Path=/; SameSite=Lax");
    ([(header::SET_COOKIE, cookie)], Html("<p>Signed in</p>")).into_response()
}

/// Answers `with` what is given to whoever is signed in, and lets the asking page read it.
fn answer(headers: &HeaderMap, with: impl FnOnce(&str) -> Response) -> Response {
    let cookies = headers.get(header::COOKIE).and_then(|c| c.to_str().ok());
    let who = cookies
        .into_iter()
        .flat_map(|c| c.split(';'))
        .find_map(|pair| pair.trim().strip_prefix("dumpster="));
    let mut response = match who {
        None => StatusCode::UNAUTHORIZED.into_response(),
        Some("outsider") => StatusCode::FORBIDDEN.into_response(),
        Some(who) => with(who),
    };
    if let Some(origin) = headers.get(header::ORIGIN) {
        let allowed = response.headers_mut();
        allowed.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
        let yes = HeaderValue::from_static("true");
        allowed.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, yes);
    }
    response
}

fn listed(id: u32, name: &str, commander: Option<&str>) -> Value {
    json!({ "id": id, "name": name, "commander": commander, "cards": 100 })
}

/// A half-deck, as listed by a deckdumpster that marks them.
fn half(id: u32, name: &str) -> Value {
    let mut deck = listed(id, name, None);
    deck["half"] = json!(true);
    deck
}

async fn decks(headers: HeaderMap) -> Response {
    answer(&headers, |who| {
        let (player, decks) = match who {
            "ann" => {
                let mut decks = vec![
                    listed(1, HTML, Some("Vihaan, Goldwaker")),
                    listed(2, "Shocks", None),
                    listed(4, "Mistyped", None),
                ];
                // Enough to want filtering.
                decks.extend((10..18).map(|n| listed(n, &format!("Spare {n}"), None)));
                (Some("Ann of Dumpster"), decks)
            }
            "bo" => (Some("Bo"), vec![listed(3, "Three Shocks", None)]),
            "jo" => {
                let mut whole = listed(23, "Whole", None);
                whole["half"] = json!(false);
                let halves = [(20, "Goblins"), (21, "Soldiers"), (22, "Shock")];
                let mut decks: Vec<_> = halves.map(|(id, name)| half(id, name)).into();
                decks.push(whole);
                (None, decks)
            }
            _ => (None, Vec::new()),
        };
        Json(json!({ "player": player, "decks": decks })).into_response()
    })
}

async fn deck(Path(id): Path<u32>, headers: HeaderMap) -> Response {
    answer(&headers, |_| {
        let list = match id {
            1 => include_str!("../../../deck/tests/lists/commander.txt"),
            2 => "2 Shock",
            3 => "3 Shock",
            4 => BAD,
            20 => include_str!("../../../deck/tests/lists/goblins.txt"),
            21 => include_str!("../../../deck/tests/lists/soldiers.txt"),
            22 => "1 Shock",
            23 => "2 Shock",
            _ => return StatusCode::NOT_FOUND.into_response(),
        };
        let mut deck = json!({ "name": "A deck", "list": list });
        // The types of those a deckdumpster that gives one gives.
        if let Some(format) = [(2, "brawl"), (3, "commander")].iter().find(|f| f.0 == id) {
            deck["format"] = json!(format.1);
        }
        if id >= 20 {
            deck["half"] = json!(id != 23);
        }
        Json(deck).into_response()
    })
}

/// The cubes, by id: its name, how many packs it has and how many cards it holds in none.
const CUBES: [(u64, &str, u64, u64); 3] = [
    (1, "Sample packs", 10, 0),
    (2, "Small", 3, 0),
    (3, "Singles", 0, 300),
];

async fn cubes(headers: HeaderMap) -> Response {
    answer(&headers, |who| {
        let cubes: &[_] = match who {
            "ann" => &CUBES,
            // Nothing to draft packs from.
            "bo" => &CUBES[2..],
            "broken" => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            _ => &[],
        };
        let listed = cubes.iter().map(|&(id, name, packs, cards)| {
            json!({ "id": id, "name": name, "packs": packs, "cards": cards })
        });
        Json(listed.collect::<Vec<_>>()).into_response()
    })
}

/// A card of a pack, which is one of the saved cards, and whose picture is named for its place in
/// the pack and is nowhere to be had.
fn card(pack: u64, name: &str, rarity: &str, kind: &str, copies: u32) -> Value {
    let (card, set, number) = match name {
        "plains" => ("Plains", "mdd", "292"),
        "squire" => ("Youthful Knight", "eld", "37"),
        "angel" => ("Serra Angel", "fdn", "740"),
        "demon" => ("Curse-Marred Demon", "fra", "79"),
        _ => ("Delver of Secrets // Insectile Aberration", "inr", "60"),
    };
    json!({
        "printing": format!("{pack}-{name}"), "finish": "nonfoil", "count": copies,
        "deal": copies, "name": card, "set": set, "number": number,
        "rarity": rarity, "type": kind, "cost": "{W}", "value": 1, "colors": ["W"],
        "picture": format!("https://cards.example/normal/{pack}-{name}.jpg"), "back": null,
    })
}

async fn cube(Path(id): Path<u64>, headers: HeaderMap) -> Response {
    answer(&headers, |_| {
        let Some(&(_, name, packs, _)) = CUBES.iter().find(|c| c.0 == id) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let packs: Vec<_> = (1..=packs)
            .map(|n| {
                let cards = [
                    card(n, "plains", "mythic", "Basic Land — Plains", 8),
                    card(n, "squire", "common", "Creature — Human", 9),
                    card(n, "angel", "rare", "Creature — Angel", 1),
                    card(n, "demon", "rare", "Creature — Demon", 1),
                    card(n, "smite", "uncommon", "Instant", 1),
                ];
                json!({
                    "id": n, "name": format!("Pack {n} <b>"),
                    "description": "Twelve cards led by an angel, and eight Plains to go with them.",
                    "cards": cards,
                })
            })
            .collect();
        Json(json!({ "id": id, "name": name, "order": "rarity", "packs": packs, "cards": [] }))
            .into_response()
    })
}
