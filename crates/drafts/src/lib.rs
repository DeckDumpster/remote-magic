//! Drafts on a server: their files, who holds their seats, and who is told of each move. The rules
//! are `draft`'s; who is asking, and from where, is for the server these routes are mounted in.

pub mod cube;
mod http;
pub mod names;
mod room;
pub mod saved;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use draft::Seat;
pub use http::router;
use room::Room;

/// How long a draft is kept after it was last touched.
pub const KEPT_FOR: u64 = 60 * 86_400;

/// What the server around the drafts gives them: its clock and its chance.
pub trait Host: Send + Sync {
    /// Time since 1970.
    fn now(&self) -> Duration;
    fn seed(&self) -> u64;
    /// A name nobody can guess.
    fn token(&self) -> String;
}

/// Who is asking, which the server says of every request it passes on.
#[derive(Clone, Debug)]
pub struct Caller {
    /// Whose seats are theirs: the account, or without sign-in the browser.
    pub key: String,
    /// With sign-in, which of the account's browsers this is.
    pub browser: Option<String>,
    /// The account's name.
    pub name: Option<String>,
}

/// A finished draft, as a table is opened from it.
#[derive(Clone, Debug)]
pub struct Finished {
    /// The caller's seat.
    pub you: Seat,
    /// In seat order.
    pub players: Vec<Drafter>,
}

#[derive(Clone, Debug)]
pub struct Drafter {
    pub seat: Seat,
    pub name: String,
    /// Who holds the seat, as for a table.
    pub person: String,
    /// Their deck, as a deck box takes it.
    pub list: String,
}

#[derive(Clone)]
pub struct Drafts {
    inner: Arc<Inner>,
}

struct Inner {
    /// The server's data folder.
    dir: PathBuf,
    host: Arc<dyn Host>,
    /// The files that could not be read, which are left as they are.
    errors: Vec<String>,
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    /// By the id its link names.
    rooms: HashMap<String, Room>,
    /// The number of the next draft's file.
    next: u64,
    next_client: u64,
}

impl Drafts {
    /// Reads every draft under `dir` that can be read, and deletes those untouched too long.
    pub fn open(dir: PathBuf, host: Arc<dyn Host>) -> Self {
        let mut held = Held {
            next: 1,
            next_client: 1,
            ..Held::default()
        };
        let mut errors = Vec::new();
        match saved::paths(&dir) {
            Ok(paths) => {
                for (number, path) in paths {
                    held.next = held.next.max(number + 1);
                    match saved::read(&path) {
                        Ok(file) => {
                            let id = file.id.clone();
                            held.rooms.insert(id, Room::new(number, file));
                        }
                        Err(error) => errors.push(error),
                    }
                }
            }
            Err(error) => errors.push(format!("{}: {error}", saved::folder(&dir).display())),
        }
        // What a write that was cut off left behind.
        for entry in fs::read_dir(saved::folder(&dir)).into_iter().flatten() {
            if let Ok(entry) = entry
                && entry.path().extension().is_some_and(|e| e == "tmp")
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        let drafts = Self {
            inner: Arc::new(Inner {
                dir,
                host,
                errors,
                held: Mutex::new(held),
            }),
        };
        drafts.tick();
        drafts
    }

    /// The files that could not be read.
    pub fn errors(&self) -> &[String] {
        &self.inner.errors
    }

    /// How many drafts are held.
    pub fn count(&self) -> usize {
        self.lock().rooms.len()
    }

    /// The draft `id` for `caller`, once it is over; else the status and what a person is told.
    pub fn finished(&self, id: &str, caller: &Caller) -> Result<Finished, (u16, String)> {
        let held = self.lock();
        match held.rooms.get(id) {
            Some(room) => room.finished(caller),
            None => Err((404, "no such draft".to_string())),
        }
    }

    /// How many drafts wait for a move by the account or browser `key`.
    pub fn waiting_for(&self, key: &str) -> usize {
        let held = self.lock();
        held.rooms.values().filter(|r| r.waits_for(key)).count()
    }

    /// Pings each connection that is due, lets go of those silent too long, and deletes the drafts
    /// untouched too long, by the host's clock. A serving server does this every second.
    pub fn tick(&self) {
        let now = self.inner.host.now();
        self.lock().rooms.retain(|_, room| {
            if now.as_secs() >= room.file.touched + KEPT_FOR {
                // Tried again at the next tick if the file will not go.
                return saved::remove(&self.inner.dir, room.number).is_err();
            }
            room.tick(now);
            true
        });
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.inner.held.lock().unwrap()
    }
}
