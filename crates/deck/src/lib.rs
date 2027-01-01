//! From a pasted deck list to cards with pictures, printed details and the tokens they make.
//! Nothing here asks whether a deck is legal.

mod card;
mod list;
mod scryfall;

use std::collections::BTreeSet;
use std::{fmt, io};

use serde::{Deserialize, Serialize};
use serde_json::json;

pub use card::{Card, Side};
pub use list::LineError;
pub use scryfall::{Clock, Request, Scryfall, Sender};

use list::{Line, Section};
use scryfall::Wanted;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deck {
    pub commanders: Vec<Entry>,
    pub cards: Vec<Entry>,
    pub sideboard: Vec<Entry>,
    /// Every token any of those cards makes, each once.
    pub tokens: Vec<Token>,
}

/// So many of one card, as one line of the list said.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub count: u32,
    pub card: Card,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    /// The same for every printing of one token.
    pub id: String,
    #[serde(flatten)]
    pub card: Card,
}

impl Deck {
    /// Both decks as one, as jumpstart packs are played.
    pub fn join(mut self, other: Deck) -> Deck {
        self.commanders.extend(other.commanders);
        self.cards.extend(other.cards);
        self.sideboard.extend(other.sideboard);
        for token in other.tokens {
            if !self.tokens.iter().any(|t| t.id == token.id) {
                self.tokens.push(token);
            }
        }
        self
    }
}

#[derive(Debug)]
pub enum Error {
    /// Every line that is wrong, in the order of the list.
    List(Vec<LineError>),
    /// Scryfall could not be reached, or did not answer as expected.
    Scryfall(String),
    /// What it answered could not be kept.
    Disk(io::Error),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Disk(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::List(lines) => {
                for l in lines {
                    writeln!(f, "line {}: {}: {}", l.line, l.text, l.reason)?;
                }
                Ok(())
            }
            Error::Scryfall(why) => write!(f, "Scryfall: {why}"),
            Error::Disk(why) => write!(f, "keeping cards: {why}"),
        }
    }
}

impl std::error::Error for Error {}

impl Scryfall {
    /// The deck a pasted list describes.
    pub fn deck(&self, list: &str) -> Result<Deck, Error> {
        let (lines, mut wrong) = list::read(list);
        let wanted: Vec<_> = lines.iter().map(wanted).collect();
        let found = self.cards(&wanted)?;

        let mut deck = Deck::default();
        let mut tokens = Vec::new();
        for (line, w) in lines.iter().zip(&wanted) {
            let Some(card) = found.get(&w.key) else {
                wrong.push(line.wrong("no such card".into()));
                continue;
            };
            // A number picks the card by itself, so a slip in either would pass unseen.
            if line.number.is_some() && !card.is_called(&line.name) {
                let is = card.card().name;
                wrong.push(line.wrong(format!("that set and number is {is}")));
                continue;
            }
            tokens.extend(card.tokens().map(|id| Wanted {
                key: format!("id {id}"),
                identifier: json!({ "id": id }),
            }));
            let entries = match line.section {
                Section::Commander => &mut deck.commanders,
                Section::Main => &mut deck.cards,
                Section::Sideboard => &mut deck.sideboard,
            };
            entries.push(Entry {
                count: line.count,
                card: card.card(),
            });
        }
        if !wrong.is_empty() {
            wrong.sort_by_key(|l| l.line);
            return Err(Error::List(wrong));
        }

        let made = self.cards(&tokens)?;
        let mut listed = BTreeSet::new();
        for token in tokens.iter().filter_map(|w| made.get(&w.key)) {
            let id = token.oracle_id.as_ref().unwrap_or(&token.id);
            if listed.insert(id) {
                deck.tokens.push(Token {
                    id: id.clone(),
                    card: token.card(),
                });
            }
        }
        Ok(deck)
    }
}

fn wanted(line: &Line) -> Wanted {
    let name = line.name.to_lowercase();
    let (key, identifier) = match (&line.set, &line.number) {
        (Some(set), Some(number)) => (
            format!("number {set} {number}"),
            json!({ "set": set, "collector_number": number }),
        ),
        (Some(set), None) => (
            format!("set {set} {name}"),
            json!({ "name": name, "set": set }),
        ),
        _ => (format!("name {name}"), json!({ "name": name })),
    };
    Wanted { key, identifier }
}
