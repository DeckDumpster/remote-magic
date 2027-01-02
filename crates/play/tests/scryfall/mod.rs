//! A Scryfall that answers from the saved cards, at once and without the network.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use deck::{Clock, Request, Scryfall, Sender};
use serde_json::Value;

#[path = "../../../deck/tests/support/mod.rs"]
pub mod saved_cards;

/// Answers from the saved cards, but is out of reach for a list that asks for "Unreachable Card",
/// or for a card by a number that says it is unreachable.
struct Saved;

impl Sender for Saved {
    fn send(&self, request: &Request) -> std::io::Result<(u16, String)> {
        if request.body.to_lowercase().contains("unreachable") {
            return Err(std::io::Error::other("out of reach"));
        }
        let body: Value = serde_json::from_str(&request.body)?;
        let identifiers = body["identifiers"].as_array().unwrap();
        Ok((200, saved_cards::answer(identifiers)))
    }
}

impl Clock for Saved {
    fn now(&self) -> Duration {
        Duration::ZERO
    }

    fn sleep(&self, _: Duration) {}
}

pub fn saved(dir: &Path) -> Option<Arc<Scryfall>> {
    Some(Arc::new(Scryfall::with(Saved, Saved, dir)))
}
