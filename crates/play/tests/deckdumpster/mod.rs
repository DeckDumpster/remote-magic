//! A stand-in deckdumpster at an origin of its own: its sign-in, and the decks of whoever is signed
//! in there, as the contract gives them.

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
            _ => return StatusCode::NOT_FOUND.into_response(),
        };
        Json(json!({ "name": "A deck", "list": list })).into_response()
    })
}
