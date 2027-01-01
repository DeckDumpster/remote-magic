//! Scryfall's collection endpoint, answered from the saved cards. `crates/play` tests use it too.

use serde_json::{Value, json};

/// The endpoint's answer to these identifiers.
pub fn answer(identifiers: &[Value]) -> String {
    let cards: Vec<Value> = serde_json::from_str(include_str!("../answers.json")).unwrap();
    let (mut data, mut not_found) = (Vec::new(), Vec::new());
    for wanted in identifiers {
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
    json!({"data": data, "not_found": not_found}).to_string()
}
