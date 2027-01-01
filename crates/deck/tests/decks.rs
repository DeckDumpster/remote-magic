//! Pasted lists against saved Scryfall answers. No network, and no real time.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fs, io};

use deck::{Clock, Deck, Entry, Error, LineError, Request, Scryfall, Sender};
use serde_json::{Value, json};

const COMMANDER: &str = include_str!("lists/commander.txt");
const GOBLINS: &str = include_str!("lists/goblins.txt");
const SOLDIERS: &str = include_str!("lists/soldiers.txt");

/// A clock that moves only when slept on, and what was sent when.
#[derive(Clone, Default)]
struct Log {
    now: Arc<Mutex<Duration>>,
    sent: Arc<Mutex<Vec<Sent>>>,
}

struct Sent {
    at: Duration,
    headers: Vec<(&'static str, &'static str)>,
    identifiers: Vec<Value>,
}

impl Clock for Log {
    fn now(&self) -> Duration {
        *self.now.lock().unwrap()
    }

    fn sleep(&self, time: Duration) {
        *self.now.lock().unwrap() += time;
    }
}

/// Answers as the collection endpoint does, from the saved cards.
struct Saved(Log);

impl Sender for Saved {
    fn send(&self, request: &Request) -> io::Result<(u16, String)> {
        assert_eq!(request.url, "https://api.scryfall.com/cards/collection");
        let body: Value = serde_json::from_str(&request.body)?;
        let identifiers = body["identifiers"].as_array().unwrap().clone();
        let cards: Vec<Value> = serde_json::from_str(include_str!("answers.json"))?;
        let (mut data, mut not_found) = (Vec::new(), Vec::new());
        for wanted in &identifiers {
            let is = |card: &&Value| {
                // Scryfall finds a name typed without its accent.
                let name = card["name"].as_str().unwrap().to_lowercase();
                let name = name.replace('û', "u");
                let front = name.split(" // ").next().unwrap();
                if let Some(id) = wanted["id"].as_str() {
                    card["id"] == id
                } else if let Some(number) = wanted["collector_number"].as_str() {
                    card["set"] == wanted["set"] && card["collector_number"] == number
                } else {
                    let set = wanted["set"].is_null() || card["set"] == wanted["set"];
                    set && (wanted["name"] == name.as_str() || wanted["name"] == front)
                }
            };
            match cards.iter().find(is) {
                Some(card) => data.push(card.clone()),
                None => not_found.push(wanted.clone()),
            }
        }
        self.0.sent.lock().unwrap().push(Sent {
            at: self.0.now(),
            headers: request.headers.to_vec(),
            identifiers,
        });
        Ok((
            200,
            json!({"data": data, "not_found": not_found}).to_string(),
        ))
    }
}

/// A directory of kept cards, gone when the test is.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("deck-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scryfall(dir: &Dir) -> (Scryfall, Log) {
    let log = Log::default();
    let scryfall = Scryfall::with(Saved(log.clone()), log.clone(), &dir.0);
    (scryfall, log)
}

fn deck(name: &str, list: &str) -> Deck {
    scryfall(&Dir::new(name)).0.deck(list).unwrap()
}

fn count(entries: &[Entry]) -> u32 {
    entries.iter().map(|e| e.count).sum()
}

fn tokens(deck: &Deck) -> Vec<&str> {
    let mut names: Vec<_> = deck.tokens.iter().map(|t| t.card.name.as_str()).collect();
    names.sort();
    names
}

#[test]
fn a_commander_list_of_a_hundred_cards_and_its_several_tokens() {
    let deck = deck("commander", COMMANDER);
    assert_eq!(count(&deck.commanders), 1);
    assert_eq!(deck.commanders[0].card.name, "Vihaan, Goldwaker");
    assert_eq!(count(&deck.cards), 99);
    assert_eq!(
        tokens(&deck),
        [
            "Assassin", "Clue", "Dragon", "Eldrazi", "Food", "Human", "Inkling", "Smaug",
            "Treasure"
        ]
    );
    for token in &deck.tokens {
        assert!(token.card.image.starts_with("https://"), "{token:?}");
    }
}

#[test]
fn two_packs_join_into_one_deck_with_each_token_once() {
    let (goblins, soldiers) = (deck("goblins", GOBLINS), deck("soldiers", SOLDIERS));
    assert_eq!((count(&goblins.cards), count(&soldiers.cards)), (20, 20));
    assert_eq!(tokens(&goblins), ["Goblin"]);
    assert_eq!(tokens(&soldiers), ["Goblin", "Knight Ally", "Soldier"]);

    let joined = goblins.join(soldiers);
    assert_eq!(count(&joined.cards), 40);
    assert_eq!(tokens(&joined), ["Goblin", "Knight Ally", "Soldier"]);
    let loyalty: Vec<_> = joined
        .cards
        .iter()
        .filter_map(|e| Some((e.card.name.as_str(), e.card.loyalty.as_deref()?)))
        .collect();
    assert_eq!(
        loyalty,
        [
            ("Chandra, Torch of Defiance", "4"),
            ("Gideon, Ally of Zendikar", "4")
        ]
    );
}

#[test]
fn cards_of_two_faces_carry_what_the_page_shows() {
    let list = "1 Delver of Secrets\n1 Bonecrusher Giant // Stomp\n1 Valki, God of Lies";
    let deck = deck("faces", list);
    let [delver, giant, valki] = [0, 1, 2].map(|i| &deck.cards[i].card);

    assert_eq!(delver.name, "Delver of Secrets // Insectile Aberration");
    assert_eq!(delver.pt, Some(["1".into(), "1".into()]));
    assert_eq!(delver.cost, "{U}");
    assert!(delver.image.contains("/front/"));
    assert!(delver.back.as_ref().unwrap().contains("/back/"));
    assert!(delver.back_art.is_some());

    // An adventure is one picture with two sets of words.
    assert_eq!(giant.name, "Bonecrusher Giant // Stomp");
    assert!(giant.text.contains("\n//\n"));
    assert_eq!(giant.pt, Some(["4".into(), "3".into()]));
    assert_eq!((&giant.back, &giant.back_art), (&None, &None));

    assert_eq!(valki.loyalty, None);
    assert_eq!(valki.back_loyalty.as_deref(), Some("5"));

    let page = serde_json::to_value(delver).unwrap();
    for field in [
        "name", "type", "cost", "text", "pt", "keywords", "image", "back", "art", "backArt",
        "colors", "makes",
    ] {
        assert!(page.get(field).is_some(), "{field}");
    }
}

#[test]
fn headings_printings_and_marks_are_read() {
    let list = "\u{feff}// Commander\n1x Vihaan, Goldwaker\n\n4X Mountain\n\
                # a note\nSideboard:\n1 Sol Ring (C21) 263 *F*\n2 sol ring (c21)\n\
                Deck\n1 Troll of Khazad-dum";
    let deck = deck("headings", list);
    assert_eq!(count(&deck.commanders), 1);
    assert_eq!(count(&deck.cards), 5);
    assert_eq!(count(&deck.sideboard), 3);
    assert_eq!(deck.sideboard[0].card.name, "Sol Ring");
    assert_eq!(deck.cards[1].card.name, "Troll of Khazad-dûm");
}

#[test]
fn every_wrong_line_is_reported_with_its_number_and_text() {
    let list = "1 Sol Ring\n1 Lightnig Bolt\n\nSol Ring\n0 Shock\n1 Shock (C21) 263";
    let dir = Dir::new("wrong");
    let Err(Error::List(wrong)) = scryfall(&dir).0.deck(list) else {
        panic!("the list was taken");
    };
    let line = |line, text: &str, reason: &str| LineError {
        line,
        text: text.into(),
        reason: reason.into(),
    };
    assert_eq!(
        wrong,
        [
            line(2, "1 Lightnig Bolt", "no such card"),
            line(4, "Sol Ring", "not a count and a card name"),
            line(5, "0 Shock", "not a count and a card name"),
            line(6, "1 Shock (C21) 263", "that set and number is Sol Ring"),
        ]
    );
}

#[test]
fn requests_name_the_program_and_keep_their_distance() {
    let dir = Dir::new("pace");
    let (scryfall, log) = scryfall(&dir);
    // More names than one request may ask for.
    let many: String = (0..80).map(|n| format!("1 Nothing {n}\n")).collect();
    assert!(scryfall.deck(&many).is_err());
    scryfall.deck(GOBLINS).unwrap();

    let sent = log.sent.lock().unwrap();
    let sizes: Vec<_> = sent.iter().map(|s| s.identifiers.len()).collect();
    assert_eq!(sizes, [75, 5, 13, 3]);
    for pair in sent.windows(2) {
        assert_eq!(pair[1].at - pair[0].at, Duration::from_millis(500));
    }
    for request in sent.iter() {
        let agent = request.headers.iter().find(|h| h.0 == "User-Agent");
        assert_eq!(agent.unwrap().1, "remote-magic/0.1.0");
    }
}

#[test]
fn a_list_looked_up_before_asks_for_nothing() {
    let dir = Dir::new("kept");
    let first = scryfall(&dir).0.deck(COMMANDER).unwrap();
    let (again, log) = scryfall(&dir);
    assert_eq!(again.deck(COMMANDER).unwrap(), first);
    assert!(log.sent.lock().unwrap().is_empty());
}
