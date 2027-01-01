//! Scryfall's collection endpoint, asked no faster than it allows, and what it answered, on disk.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use serde_json::{Value, json};

use crate::Error;
use crate::card::Answer;

const URL: &str = "https://api.scryfall.com/cards/collection";
const AGENT: &str = concat!("remote-magic/", env!("CARGO_PKG_VERSION"));
/// Two requests a second, Scryfall's limit for this endpoint.
const GAP: Duration = Duration::from_millis(500);
/// The most one request may ask for.
const MOST: usize = 75;

pub struct Request {
    pub url: &'static str,
    pub headers: [(&'static str, &'static str); 3],
    /// JSON.
    pub body: String,
}

pub trait Sender: Send + Sync {
    /// Posts it, and gives back the status and the body.
    fn send(&self, request: &Request) -> io::Result<(u16, String)>;
}

pub trait Clock: Send + Sync {
    /// The time since any fixed moment.
    fn now(&self) -> Duration;
    fn sleep(&self, time: Duration);
}

struct Http(ureq::Agent);

impl Sender for Http {
    fn send(&self, request: &Request) -> io::Result<(u16, String)> {
        let mut post = self.0.post(request.url);
        for (name, value) in request.headers {
            post = post.header(name, value);
        }
        let mut answer = post.send(&request.body).map_err(io::Error::other)?;
        let body = answer.body_mut().read_to_string();
        Ok((answer.status().as_u16(), body.map_err(io::Error::other)?))
    }
}

struct Wall(Instant);

impl Clock for Wall {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&self, time: Duration) {
        thread::sleep(time);
    }
}

/// Looks cards up. One of these keeps to the rate limit, so a server shares one.
pub struct Scryfall {
    sender: Box<dyn Sender>,
    clock: Box<dyn Clock>,
    dir: PathBuf,
    /// When the last request went.
    last: Mutex<Option<Duration>>,
}

/// One thing asked for: the name it is kept under on disk, and how Scryfall is asked.
pub(crate) struct Wanted {
    pub key: String,
    pub identifier: Value,
}

impl Scryfall {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Self::with(Http(config.into()), Wall(Instant::now()), dir)
    }

    pub fn with(
        sender: impl Sender + 'static,
        clock: impl Clock + 'static,
        dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            sender: Box::new(sender),
            clock: Box::new(clock),
            dir: dir.into(),
            last: Mutex::new(None),
        }
    }

    /// The cards asked for, by key, from disk or else from Scryfall. What it has not got is absent.
    pub(crate) fn cards(&self, wanted: &[Wanted]) -> Result<BTreeMap<String, Answer>, Error> {
        let mut cards = BTreeMap::new();
        let mut asked = BTreeSet::new();
        let mut ask = Vec::new();
        for w in wanted {
            let kept = fs::read(self.path(&w.key)).ok();
            match kept.and_then(|b| serde_json::from_slice(&b).ok()) {
                Some(card) => {
                    cards.insert(w.key.clone(), card);
                }
                None if asked.insert(&w.key) => ask.push(w),
                None => {}
            }
        }
        for batch in ask.chunks(MOST) {
            let identifiers: Vec<_> = batch.iter().map(|w| &w.identifier).collect();
            let mut answer = self.post(json!({ "identifiers": identifiers }).to_string())?;
            let (Value::Array(data), Value::Array(missing)) =
                (answer["data"].take(), answer["not_found"].take())
            else {
                return Err(Error::Scryfall("an answer without cards".into()));
            };
            // The cards come in the order asked, with those it has not got left out.
            let found: Vec<_> = batch
                .iter()
                .filter(|w| !missing.contains(&w.identifier))
                .collect();
            if found.len() != data.len() {
                return Err(Error::Scryfall("cards that were not asked for".into()));
            }
            for (w, value) in found.into_iter().zip(data) {
                self.keep(&w.key, &value)?;
                let card = serde_json::from_value(value)
                    .map_err(|e| Error::Scryfall(format!("a card it could not read: {e}")))?;
                cards.insert(w.key.clone(), card);
            }
        }
        Ok(cards)
    }

    fn post(&self, body: String) -> Result<Value, Error> {
        let request = Request {
            url: URL,
            headers: [
                ("User-Agent", AGENT),
                ("Accept", "application/json"),
                ("Content-Type", "application/json"),
            ],
            body,
        };
        // Held while sending, so that two lookups at once still take turns.
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(then) = *last {
            let wait = (then + GAP).saturating_sub(self.clock.now());
            if !wait.is_zero() {
                self.clock.sleep(wait);
            }
        }
        let sent = self.sender.send(&request);
        *last = Some(self.clock.now());
        let (status, body) = sent.map_err(|e| Error::Scryfall(e.to_string()))?;
        if status != 200 {
            return Err(Error::Scryfall(format!("status {status}")));
        }
        serde_json::from_str(&body).map_err(|e| Error::Scryfall(e.to_string()))
    }

    fn path(&self, key: &str) -> PathBuf {
        let mut name = String::new();
        for byte in key.bytes() {
            match byte {
                b'a'..=b'z' | b'0'..=b'9' | b'-' => name.push(byte.into()),
                b' ' => name.push('+'),
                _ => name.push_str(&format!("%{byte:02x}")),
            }
        }
        self.dir.join(name + ".json")
    }

    /// Written aside and renamed, so that a stop partway leaves no half a card.
    fn keep(&self, key: &str, card: &Value) -> Result<(), Error> {
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let write = WRITES.fetch_add(1, Ordering::Relaxed);
        let aside = self
            .dir
            .join(format!("{}-{write}.part", std::process::id()));
        fs::create_dir_all(&self.dir)?;
        fs::write(&aside, card.to_string())?;
        fs::rename(&aside, self.path(key))?;
        Ok(())
    }
}
