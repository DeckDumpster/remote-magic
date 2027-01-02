//! The addresses of drafting. The server that mounts them says who is asking, with a [`Caller`] in
//! each request, and judges where a request comes from and what of an answer may be kept.

use axum::extract::rejection::JsonRejection;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Path, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use draft::Seat;
use draft::{booster, packs};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;

use crate::cube::Cube;
use crate::room::{self, Connected, Move, Refused, Room, StartSettings};
use crate::{Caller, Drafts, Held, names, saved};

/// The routes of drafting. A new draft's body is held to axum's own limit, 2 MB.
pub fn router() -> Router<Drafts> {
    Router::new()
        .route("/api/drafts", post(create).get(list))
        .route("/api/drafts/{draft}", get(show))
        .route("/api/drafts/{draft}/join", post(join))
        .route("/api/drafts/{draft}/leave", post(leave))
        .route("/api/drafts/{draft}/free", post(free))
        .route("/api/drafts/{draft}/move", post(play))
        .route("/api/drafts/{draft}/again", post(again))
        .route("/api/drafts/{draft}/ws", get(socket))
}

impl<S: Send + Sync> FromRequestParts<S> for Caller {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        let caller = parts.extensions.get::<Caller>().cloned();
        caller.ok_or(StatusCode::UNAUTHORIZED)
    }
}

fn refusal((status, said): Refused) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::CONFLICT);
    (status, said).into_response()
}

fn no_draft() -> Refused {
    (404, "no such draft".to_string())
}

fn room<'a>(held: &'a mut Held, id: &str) -> Result<&'a mut Room, Refused> {
    held.rooms.get_mut(id).ok_or_else(no_draft)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DraftKind {
    #[default]
    Packs,
    Booster,
    Pick2,
}

#[derive(Deserialize)]
struct BoosterReq {
    seats: u8,
    boosters: u8,
}

#[derive(Deserialize)]
struct NewDraft {
    cube: Cube,
    #[serde(default)]
    kind: DraftKind,
    settings: serde_json::Value,
    #[serde(default)]
    name: Option<String>,
}

fn parse_settings(kind: DraftKind, raw: serde_json::Value) -> Result<StartSettings, Refused> {
    let bad = |e: serde_json::Error| (422, format!("that is not a cube and its settings: {e}"));
    match kind {
        DraftKind::Packs => Ok(StartSettings::Packs(
            serde_json::from_value::<packs::Settings>(raw).map_err(bad)?,
        )),
        DraftKind::Booster | DraftKind::Pick2 => {
            let req = serde_json::from_value::<BoosterReq>(raw).map_err(bad)?;
            let picks = if matches!(kind, DraftKind::Pick2) {
                2
            } else {
                1
            };
            Ok(StartSettings::Booster(booster::Settings {
                seats: req.seats,
                boosters: req.boosters,
                picks,
            }))
        }
    }
}

async fn create(
    State(drafts): State<Drafts>,
    caller: Caller,
    asked: Result<Json<NewDraft>, JsonRejection>,
) -> Response {
    let Json(asked) = match asked {
        Ok(asked) => asked,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return (rejection.status(), "that cube is too large").into_response();
        }
        Err(rejection) => {
            let said = format!(
                "that is not a cube and its settings: {}",
                rejection.body_text()
            );
            return (rejection.status(), said).into_response();
        }
    };
    let created = || -> Result<Response, Refused> {
        let settings = parse_settings(asked.kind, asked.settings)?;
        asked.cube.check().map_err(|said| (400, said.to_string()))?;
        let name = names::seat_name(asked.name, caller.name.clone())
            .map_err(|said| (400, said.to_string()))?;
        let host = &drafts.inner.host;
        let id = host.token();
        let file = room::start(
            id.clone(),
            asked.cube,
            settings,
            name,
            &caller,
            host.seed(),
            host.now(),
        )?;
        let mut held = drafts.lock();
        let number = held.next;
        saved::write(&drafts.inner.dir, number, &file)
            .map_err(|_| (500, "could not save the draft".to_string()))?;
        held.next += 1;
        let room = Room::new(number, file);
        let answer = (StatusCode::CREATED, Json(room.seen(0))).into_response();
        held.rooms.insert(id, room);
        Ok(answer)
    };
    created().unwrap_or_else(refusal)
}

/// The caller's drafts, the last touched first.
async fn list(State(drafts): State<Drafts>, caller: Caller) -> Response {
    let held = drafts.lock();
    let mut rooms: Vec<&Room> = held.rooms.values().collect();
    rooms.sort_by_key(|room| std::cmp::Reverse((room.file.touched, room.number)));
    let listed: Vec<_> = rooms.iter().filter_map(|r| r.listed(&caller)).collect();
    Json(listed).into_response()
}

async fn show(State(drafts): State<Drafts>, Path(id): Path<String>, caller: Caller) -> Response {
    let mut held = drafts.lock();
    match room(&mut held, &id) {
        Ok(room) => match room.seat_of(&caller) {
            Ok(seat) => Json(room.seen(seat)).into_response(),
            Err(_) => Json(room.door(&caller)).into_response(),
        },
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
struct Join {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    seat: Option<Seat>,
}

async fn join(
    State(drafts): State<Drafts>,
    Path(id): Path<String>,
    caller: Caller,
    Json(asked): Json<Join>,
) -> Response {
    let name = match names::seat_name(asked.name, caller.name.clone()) {
        Ok(name) => name,
        Err(said) => return (StatusCode::BAD_REQUEST, said).into_response(),
    };
    let now = drafts.inner.host.now();
    let mut held = drafts.lock();
    let joined = room(&mut held, &id).and_then(|room| {
        let seat = room.join(&drafts.inner.dir, name, asked.seat, &caller, now)?;
        Ok(Json(room.seen(seat)).into_response())
    });
    joined.unwrap_or_else(refusal)
}

async fn leave(State(drafts): State<Drafts>, Path(id): Path<String>, caller: Caller) -> Response {
    let now = drafts.inner.host.now();
    let mut held = drafts.lock();
    let left = room(&mut held, &id).and_then(|room| {
        let seat = room.seat_of(&caller)?;
        room.leave(&drafts.inner.dir, seat, now)
    });
    match left {
        Ok(gone) => {
            if gone {
                held.rooms.remove(&id);
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(refused) => refusal(refused),
    }
}

#[derive(Deserialize)]
struct Free {
    seat: Seat,
}

async fn free(
    State(drafts): State<Drafts>,
    Path(id): Path<String>,
    caller: Caller,
    Json(asked): Json<Free>,
) -> Response {
    let now = drafts.inner.host.now();
    let mut held = drafts.lock();
    let freed = room(&mut held, &id).and_then(|room| {
        let host = room.seat_of(&caller)?;
        room.free(&drafts.inner.dir, host, asked.seat, now)?;
        Ok(Json(room.seen(host)).into_response())
    });
    freed.unwrap_or_else(refusal)
}

async fn play(
    State(drafts): State<Drafts>,
    Path(id): Path<String>,
    caller: Caller,
    Json(made): Json<Move>,
) -> Response {
    let now = drafts.inner.host.now();
    let mut held = drafts.lock();
    let played = room(&mut held, &id).and_then(|room| {
        let seat = room.seat_of(&caller)?;
        room.play(&drafts.inner.dir, seat, &made, now)?;
        Ok(Json(room.seen(seat)).into_response())
    });
    played.unwrap_or_else(refusal)
}

/// Starts a finished draft again, once: asked again, it answers with the same new one.
async fn again(State(drafts): State<Drafts>, Path(id): Path<String>, caller: Caller) -> Response {
    let host = &drafts.inner.host;
    let (new, seed, now) = (host.token(), host.seed(), host.now());
    let mut held = drafts.lock();
    let mut start = || -> Result<Response, Refused> {
        let old = held.rooms.get(&id).ok_or_else(no_draft)?;
        let file = old.again(new.clone(), &caller, seed, now)?;
        let next = old
            .file
            .next
            .clone()
            .filter(|next| held.rooms.contains_key(next));
        let next = match next {
            Some(next) => next,
            None => {
                let number = held.next;
                saved::write(&drafts.inner.dir, number, &file)
                    .map_err(|_| (500, "could not save the draft".to_string()))?;
                held.next += 1;
                held.rooms.insert(new.clone(), Room::new(number, file));
                room(&mut held, &id)?.lead_to(&drafts.inner.dir, new.clone(), now)?;
                new.clone()
            }
        };
        Ok(Json(serde_json::json!({ "draft": next })).into_response())
    };
    start().unwrap_or_else(refusal)
}

async fn socket(
    State(drafts): State<Drafts>,
    Path(id): Path<String>,
    caller: Caller,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let seat = room(&mut drafts.lock(), &id).and_then(|room| room.seat_of(&caller));
    if let Err(refused) = seat {
        return refusal(refused);
    }
    // Judged last, so that a plain GET still gets the 404 or 403 above.
    match ws {
        Ok(ws) => ws.on_upgrade(move |socket| run_socket(drafts, id, caller, socket)),
        Err(rejection) => rejection.into_response(),
    }
}

async fn run_socket(drafts: Drafts, id: String, caller: Caller, socket: WebSocket) {
    let connected = {
        let now = drafts.inner.host.now();
        let mut held = drafts.lock();
        let client = held.next_client;
        held.next_client += 1;
        // The seat may have been left since the handshake.
        let room = room(&mut held, &id);
        room.and_then(|room| {
            let seat = room.seat_of(&caller)?;
            Ok(room.connect(client, seat, now))
        })
    };
    let Ok(Connected {
        id: client,
        mut messages,
        mut dropped,
    }) = connected
    else {
        return;
    };

    let (mut to, mut from) = socket.split();
    let writer = tokio::spawn(async move {
        while let Some(text) = messages.recv().await {
            if to.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    loop {
        // A silent connection may never end by itself, so the draft's word ends it.
        let frame = tokio::select! {
            frame = from.next() => frame,
            _ = &mut dropped => None,
        };
        let Some(Ok(frame)) = frame else { break };
        if matches!(frame, Message::Close(_)) {
            break;
        }
        // Moves are made by request: anything heard here only says the page is still there.
        let now = drafts.inner.host.now();
        if let Ok(room) = room(&mut drafts.lock(), &id) {
            room.heard(client, now);
        }
    }

    if let Ok(room) = room(&mut drafts.lock(), &id) {
        room.disconnect(client);
    }
    writer.abort();
}
