//! The state a game opens from: each player's life and cards, before anything is shuffled.

use std::collections::BTreeMap;

use deck::{Card, Deck, Side};
use record::{Fact, Facts, Known, Looks, Object, ObjectId, Player, Seat, State, ZoneKind};
use serde_json::{Value, json};
use table::cards::{MAKES, OTHER_FACE, PICTURES};
use table::{DeckToken, TOKENS};

use crate::protocol::DeckSummary;
use crate::store::SeatRecord;

/// Commanders in the command zone, every other card but the sideboard in the library.
pub(crate) fn state(seats: &[SeatRecord], life: i32) -> State {
    let mut state = State::default();
    let mut next: ObjectId = 1;
    for s in seats {
        let deck = s.deck.clone().unwrap_or_default();
        let mut facts = Facts::new();
        if !deck.tokens.is_empty() {
            let known = Known::Only([s.seat].into());
            let listed = deck.tokens.iter().map(|t| DeckToken {
                id: t.id.clone(),
                looks: looks(&t.card),
                pictures: pictures(&t.card),
                makes: t.card.makes.clone(),
            });
            let value = json!(listed.collect::<Vec<_>>());
            facts.insert(TOKENS.into(), Fact { value, known });
        }
        let player = Player {
            name: s.name.clone(),
            life,
            out: false,
            counters: BTreeMap::new(),
            mana: BTreeMap::new(),
            facts,
        };
        state.players.insert(s.seat, player);
        for (zone, entries) in [
            (ZoneKind::Command, &deck.commanders),
            (ZoneKind::Library, &deck.cards),
        ] {
            let cards = entries
                .iter()
                .flat_map(|e| (0..e.count).map(move |_| &e.card));
            for (place, card) in cards.enumerate() {
                let object = object(s.seat, zone, place as u32, card);
                state.objects.insert(next, object);
                next += 1;
            }
        }
    }
    state
}

/// What a player is told of their own deck.
pub(crate) fn summary(deck: &Deck) -> DeckSummary {
    let all = deck.commanders.iter().chain(&deck.cards);
    DeckSummary {
        commanders: deck
            .commanders
            .iter()
            .map(|e| e.card.name.clone())
            .collect(),
        cards: all.fold(0, |sum: u32, e| sum.saturating_add(e.count)),
    }
}

fn object(owner: Seat, zone: ZoneKind, place: u32, card: &Card) -> Object {
    let known = match zone {
        ZoneKind::Library => Known::Only(Default::default()),
        _ => Known::All,
    };
    let mut facts = Facts::new();
    let mut fact = |name: &str, value| {
        let known = known.clone();
        facts.insert(name.into(), Fact { value, known });
    };
    fact(PICTURES, pictures(card));
    if !card.makes.is_empty() {
        fact(MAKES, json!(card.makes));
    }
    if let Some(side) = &card.back_face {
        fact(OTHER_FACE, json!(back_looks(side)));
    }
    if zone == ZoneKind::Command {
        fact("commander", json!(true));
    }
    Object {
        kind: "card".into(),
        owner,
        controller: owner,
        zone,
        place,
        seen: known.clone(),
        looks: looks(card),
        card: Some(record::Card {
            id: card.oracle.clone(),
            name: card.name.clone(),
        }),
        card_known: known,
        tapped: false,
        damage: 0,
        counters: BTreeMap::new(),
        links: Vec::new(),
        facts,
    }
}

/// The art and the full card, then those of the back face.
fn pictures(card: &Card) -> Value {
    let mut pictures = json!({ "art": card.art, "image": card.image });
    if let (Some(art), Some(image)) = (&card.back_art, &card.back) {
        pictures["back_art"] = json!(art);
        pictures["back"] = json!(image);
    }
    // What its text can make of a player, for its menu to offer.
    let text = card.text.to_lowercase();
    let gives = [
        ("monarch", "the monarch"),
        ("ring", "the ring tempts you"),
        ("blessing", "city's blessing"),
    ];
    let gives = gives.iter().filter(|(_, says)| text.contains(says));
    let gives: Vec<_> = gives.map(|(name, _)| name).collect();
    if !gives.is_empty() {
        pictures["gives"] = json!(gives);
    }
    if let Some(second) = &card.second {
        pictures["second"] = json!({ "kind": second.kind, "looks": back_looks(&second.side) });
    }
    pictures
}

/// The front face's looks, with the card's keywords.
fn looks(card: &Card) -> Looks {
    let front = Side {
        name: card.name.clone(),
        type_line: card.type_line.clone(),
        cost: card.cost.clone(),
        pt: card.pt.clone(),
        colors: card.colors.clone(),
    };
    let mut looks = back_looks(&front);
    looks.abilities = card.keywords.clone();
    looks
}

/// A face's looks, by the name and type line of that face alone.
fn back_looks(side: &Side) -> Looks {
    let first = |s: &str| s.split(" // ").next().unwrap_or_default().to_string();
    let types = first(&side.type_line);
    let [power, toughness] = match &side.pt {
        Some([p, t]) => [Some(p.clone()), Some(t.clone())],
        None => [None, None],
    };
    Looks {
        name: first(&side.name),
        mana_cost: first(&side.cost),
        colors: side.colors.iter().cloned().collect(),
        types: types
            .split_whitespace()
            .filter(|word| *word != "—")
            .map(str::to_string)
            .collect(),
        power,
        toughness,
        abilities: Vec::new(),
    }
}
