//! The boards `mockup/page.js` deals, built as the starting state of a table.

use std::collections::BTreeMap;

use record::{
    Card, Fact, Known, Link, Looks, Object, ObjectId, Player, Seat, State, Target, ZoneKind,
};
use serde_json::{Value, json};
use table::cards::{MAKES, PICTURES};
use table::player::COMMANDER_DAMAGE;

use ZoneKind::{Battlefield, Command, Hand};

fn deal() -> Value {
    serde_json::from_str(include_str!("../../../../mockup/cards.json")).unwrap()
}

fn strings(v: &Value) -> Vec<String> {
    let list = v.as_array().into_iter().flatten();
    list.map(|s| s.as_str().unwrap().to_string()).collect()
}

pub fn fact(value: impl Into<Value>) -> Fact {
    Fact {
        value: value.into(),
        known: Known::All,
    }
}

/// A game with no cards in it.
pub fn players(seats: Seat) -> State {
    let mut state = State::default();
    for (seat, name) in (0..seats).zip(["Ann", "Cloud", "Sauron", "Vito"]) {
        let player = Player {
            name: name.into(),
            life: 40,
            out: false,
            counters: BTreeMap::new(),
            mana: BTreeMap::new(),
            facts: BTreeMap::new(),
        };
        state.players.insert(seat, player);
    }
    state.moment.turn = 7;
    state.moment.active = Some(0);
    state
}

/// Puts a card of the mock-up's, by name or token id, on top of a pile.
pub fn add(state: &mut State, seat: Seat, zone: ZoneKind, name: &str) -> ObjectId {
    let all = deal();
    let token = all["tokens"].get(name);
    let info = token.unwrap_or_else(|| &all["cards"][name]);
    assert!(!info.is_null(), "no card {name}");
    let text = |key: &str| info[key].as_str().unwrap_or_default().to_string();
    let type_line = text("type");
    let front = type_line.split(" // ").next().unwrap();
    let types = front.split_whitespace().filter(|w| *w != "—");
    let pt = |i: usize| info["pt"][i].as_str().map(str::to_string);
    let id = state.objects.keys().next_back().map_or(1, |id| id + 1);
    let place = state.objects.values();
    let place = place
        .filter(|o| o.zone == zone && o.controller == seat)
        .count() as u32;
    let mut facts = BTreeMap::new();
    if !text("art").is_empty() {
        // Nothing answers there, so every card shows as one whose picture failed.
        let (art, image) = (
            format!("/pictures/{name}.jpg"),
            format!("/pictures/full/{name}.jpg"),
        );
        let pictures = json!({ "art": art, "image": image });
        facts.insert(PICTURES.to_string(), fact(pictures));
    }
    if !info["makes"].as_array().unwrap().is_empty() {
        facts.insert(MAKES.to_string(), fact(info["makes"].clone()));
    }
    let known = match zone {
        Hand => Known::Only([seat].into()),
        ZoneKind::Library => Known::Only(Default::default()),
        _ => Known::All,
    };
    let object = Object {
        kind: if token.is_some() { "token" } else { "card" }.into(),
        owner: seat,
        controller: seat,
        zone,
        place,
        seen: known.clone(),
        looks: Looks {
            name: text("name").split(" // ").next().unwrap().into(),
            types: types.map(str::to_string).collect(),
            colors: strings(&info["colors"]).into_iter().collect(),
            power: pt(0),
            toughness: pt(1),
            abilities: strings(&info["keywords"]),
            ..Looks::default()
        },
        card: Some(Card {
            id: name.into(),
            name: name.into(),
        }),
        card_known: known,
        tapped: false,
        damage: 0,
        counters: BTreeMap::new(),
        links: Vec::new(),
        facts,
    };
    state.objects.insert(id, object);
    id
}

pub fn attach(state: &mut State, card: ObjectId, host: ObjectId) {
    let link = Link {
        name: "attached_to".into(),
        to: Target::Object(host),
    };
    state.objects.get_mut(&card).unwrap().links.push(link);
}

fn commander(state: &mut State, seat: Seat, zone: ZoneKind, name: &str) -> ObjectId {
    let id = add(state, seat, zone, name);
    let facts = &mut state.objects.get_mut(&id).unwrap().facts;
    facts.insert("commander".into(), fact(true));
    id
}

/// The table `start` in `mockup/page.js` deals, with its Crowded button on or off.
pub fn dealt(seats: Seat, crowded: bool) -> State {
    let all = deal();
    let cards = &all["cards"];
    let type_of = |name: &str| cards[name]["type"].as_str().unwrap().to_string();
    let mut state = players(seats);
    let more = |names: &[&'static str]| if crowded { names.to_vec() } else { vec![] };
    let mut mine = strings(&all["decks"][0]["cards"]);
    let mut grab = |names: &[&str]| {
        for name in names {
            let at = mine.iter().position(|c| c == name).unwrap();
            mine.remove(at);
        }
    };
    let mut board = vec!["Command Tower", "Nomad Outpost"];
    board.extend(more(&[
        "Battlefield Forge",
        "Isolated Chapel",
        "Godless Shrine",
    ]));
    board.extend([
        "Sol Ring",
        "Captain Lannery Storm",
        "Nighthawk Scavenger",
        "Lotho, Corrupt Shirriff",
    ]);
    grab(&board);
    let hand = [
        "Mount Doom",
        "Mirror Entity",
        "Boros Charm",
        "Deadly Dispute",
        "Lightning Greaves",
        "The Balrog, Durin's Bane",
    ];
    grab(&hand);
    grab(&["Arcane Signet", "Big Score"]);
    for name in &board {
        let id = add(&mut state, 0, Battlefield, name);
        if *name == "Nighthawk Scavenger" {
            let counters = &mut state.objects.get_mut(&id).unwrap().counters;
            counters.insert("+1/+1".into(), 2);
        }
    }
    for name in hand {
        add(&mut state, 0, Hand, name);
    }
    for (land, count) in [
        ("Swamp", if crowded { 5 } else { 3 }),
        ("Plains", if crowded { 4 } else { 2 }),
        ("Mountain", if crowded { 2 } else { 0 }),
    ] {
        for _ in 0..count {
            add(&mut state, 0, Battlefield, land);
        }
    }
    let top = [
        "Mortify",
        "Sundown Pass",
        "Fumigate",
        "Smaug the Magnificent",
    ];
    grab(&top);
    mine.sort_by_key(|c| {
        (c.encode_utf16().count() * 7 + c.encode_utf16().nth(2).unwrap() as usize) % 31
    });
    let mut library: Vec<String> = mine;
    library.extend(top.iter().rev().map(|c| c.to_string()));
    let leader = all["decks"][0]["commander"].as_str().unwrap();
    commander(&mut state, 0, Command, leader);

    for seat in 1..seats {
        let deck = &all["decks"][seat as usize];
        let list = strings(&deck["cards"]);
        let (lands, rest): (Vec<_>, Vec<_>) =
            list.into_iter().partition(|c| type_of(c).contains("Land"));
        let spell = |c: &String| type_of(c).contains("Instant") || type_of(c).contains("Sorcery");
        let permanents: Vec<_> = rest.iter().filter(|c| !spell(c)).collect();
        let basic = |c: &&String| type_of(c).contains("Basic");
        let mut board: Vec<&String> = lands
            .iter()
            .filter(|c| !basic(c))
            .take(if crowded { 5 } else { 2 })
            .collect();
        for (n, land) in lands.iter().filter(basic).take(2).enumerate() {
            board.extend(std::iter::repeat_n(land, if n == 0 { 3 } else { 2 }));
        }
        board.extend(permanents.iter().take(if crowded { 9 } else { 5 }));
        for name in board {
            add(&mut state, seat, Battlefield, name);
        }
        let leader = deck["commander"].as_str().unwrap();
        let zone = if seat == 2 { Command } else { Battlefield };
        let id = commander(&mut state, seat, zone, leader);
        if seat == 1 {
            let facts = &mut state.players.get_mut(&0).unwrap().facts;
            facts.insert(COMMANDER_DAMAGE.into(), fact(json!({ id.to_string(): 7 })));
        }
        for name in lands.iter().skip(5).take(2) {
            add(&mut state, seat, Hand, name);
        }
        for name in permanents.iter().skip(5).take(4) {
            add(&mut state, seat, Hand, name);
        }
    }

    let stolen = add(&mut state, 1, Battlefield, "Danitha Capashen, Paragon");
    state.objects.get_mut(&stolen).unwrap().controller = 0;
    let treasure = strings(&all["decks"][0]["tokens"])
        .into_iter()
        .find(|t| all["tokens"][t]["name"] == "Treasure")
        .unwrap();
    for _ in 0..2 {
        add(&mut state, 0, Battlefield, &treasure);
    }
    let named = |state: &State, name: &str| {
        let mut all = state.objects.iter();
        let found =
            all.find(|(_, o)| o.controller == 1 && o.zone == Battlefield && o.looks.name == name);
        *found.unwrap_or_else(|| panic!("no {name}")).0
    };
    let cloud = named(&state, "Cloud, Ex-SOLDIER");
    let sword = named(&state, "Buster Sword");
    attach(&mut state, sword, cloud);
    let o = state.objects.get_mut(&cloud).unwrap();
    o.looks.power = Some("7".into());
    o.looks.toughness = Some("6".into());
    o.facts.insert("printed_pt".into(), fact(json!(["4", "4"])));

    if crowded {
        for name in library.drain(..9) {
            add(&mut state, 0, Hand, &name);
        }
        let creatures = library.iter().filter(|c| type_of(c).contains("Creature"));
        for name in creatures.take(4) {
            add(&mut state, 0, Battlefield, name);
        }
        state.moment.turn = 14;
    }
    for (seat, life) in [(0, 31), (1, 26), (2, 38), (3, 17)] {
        if let Some(player) = state.players.get_mut(&seat) {
            player.life = life;
        }
    }
    state
}
