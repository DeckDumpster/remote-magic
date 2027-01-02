//! The table's actions, as a caller of the crate sees it. Every table made here is also checked, line by
//! line, against what its lines rebuild.

use std::collections::{BTreeMap, BTreeSet};

use record::{
    Card, Fact, Known, Link, Looks, Object, ObjectId, Player, Seat, State, Target, What, ZoneKind,
};
use table::board::{self, FACE_DOWN, POSITION};
use table::cards::{DOES_NOT_UNTAP, OTHER_FACE};
use table::{
    Action, CardChange, CardShow, Chance, Change, Combat, Dest, Last, Look, Make, Move, Place,
    PlayerChange, Refusal, Send, Show, ShowKind, Shown, Slide, Source, Table, To,
};

use ZoneKind::{Battlefield, Command, Exile, Graveyard, Hand, Library, Stack};
const ZONES: [ZoneKind; 7] = [Library, Hand, Battlefield, Graveyard, Exile, Command, Stack];

fn only(seats: &[Seat]) -> Known {
    Known::Only(seats.iter().copied().collect())
}

fn known_in(zone: ZoneKind, owner: Seat) -> Known {
    match zone {
        Library => only(&[]),
        Hand => only(&[owner]),
        _ => Known::All,
    }
}

fn game(seats: u8) -> State {
    let mut state = State::default();
    for seat in 0..seats {
        let player = Player {
            name: format!("p{seat}"),
            life: 40,
            out: false,
            counters: BTreeMap::new(),
            mana: BTreeMap::new(),
            facts: BTreeMap::new(),
        };
        state.players.insert(seat, player);
    }
    state
}

/// Puts a card on top of a pile and says its id.
fn add(state: &mut State, owner: Seat, zone: ZoneKind, name: &str, kind: &str) -> ObjectId {
    let id = state.objects.keys().next_back().map_or(1, |id| id + 1);
    let place = state.objects.values();
    let place = place
        .filter(|o| o.zone == zone && (zone == Stack || o.controller == owner))
        .count() as u32;
    let object = Object {
        kind: "card".into(),
        owner,
        controller: owner,
        zone,
        place,
        seen: known_in(zone, owner),
        looks: Looks {
            name: name.into(),
            types: vec![kind.into()],
            ..Looks::default()
        },
        card: Some(Card {
            id: name.into(),
            name: name.into(),
        }),
        card_known: known_in(zone, owner),
        tapped: false,
        damage: 0,
        counters: BTreeMap::new(),
        links: Vec::new(),
        facts: BTreeMap::new(),
    };
    state.objects.insert(id, object);
    id
}

fn token(state: &mut State, owner: Seat, name: &str) -> ObjectId {
    let id = add(state, owner, Battlefield, name, "Artifact");
    let o = state.objects.get_mut(&id).unwrap();
    (o.kind, o.card) = ("token".into(), None);
    id
}

fn tie(state: &mut State, from: ObjectId, name: &str, to: ObjectId) {
    let link = Link {
        name: name.into(),
        to: Target::Object(to),
    };
    state.objects.get_mut(&from).unwrap().links.push(link);
}

fn to(seat: Seat, zone: ZoneKind) -> To {
    To {
        seat,
        zone,
        place: Place::Top,
        tapped: false,
        face_down: false,
        other: false,
    }
}

fn cards(ids: &[ObjectId], to: To) -> Action {
    let from = Source::Cards(ids.to_vec());
    Action::Move(Move { from, to })
}

fn top(seat: Seat, count: u32, to: To) -> Action {
    let from = Source::Top { seat, count };
    Action::Move(Move { from, to })
}

fn spot(seat: Seat, at: [f64; 2], others: &[(ObjectId, [f64; 2])]) -> To {
    let others = others.to_vec();
    To {
        place: Place::Spot { at, others },
        ..to(seat, Battlefield)
    }
}

/// Does an action and checks the lines still rebuild the state.
fn act(table: &mut Table, seat: Seat, action: Action) {
    table.act(seat, action).unwrap();
    rebuilds(table);
}

fn rebuilds(table: &Table) {
    let end = table.lines().len() as u64;
    assert_eq!(State::at(table.lines(), end).as_ref(), Some(table.state()));
}

/// A pile's card names from the bottom up.
fn pile(table: &Table, zone: ZoneKind, seat: Seat) -> Vec<String> {
    let all = table.state().objects.values();
    let mut found: Vec<_> = all
        .filter(|o| o.zone == zone && (zone == Stack || o.controller == seat))
        .collect();
    found.sort_by_key(|o| o.place);
    for (place, o) in found.iter().enumerate() {
        assert_eq!(o.place, place as u32, "places in {zone:?} {seat}");
    }
    found.iter().map(|o| o.looks.name.clone()).collect()
}

fn find<'a>(table: &'a Table, name: &str) -> (ObjectId, &'a Object) {
    let mut all = table.state().objects.iter();
    let found = all.find(|(_, o)| o.name() == name || o.looks.name == name);
    found.map(|(id, o)| (*id, o)).unwrap()
}

#[test]
fn two_to_four_seats() {
    for seats in 0..7 {
        let made = Table::new(game(seats), 1).is_some();
        assert_eq!(made, (2..=4).contains(&seats), "{seats}");
    }
}

#[test]
fn every_pair_of_zones() {
    for from in ZONES {
        for into in ZONES {
            let mut start = game(2);
            let id = add(&mut start, 0, from, "Bear", "Creature");
            let o = start.objects.get_mut(&id).unwrap();
            o.counters.insert("+1/+1".into(), 2);
            (o.damage, o.tapped) = (1, true);
            let mut table = Table::new(start, 1).unwrap();
            // From the top of a library, which is how its cards are named.
            let action = if from == Library {
                top(0, 1, to(1, into))
            } else {
                cards(&[id], to(1, into))
            };
            act(&mut table, 0, action);

            let (now, o) = find(&table, "Bear");
            let pair = format!("{from:?} to {into:?}");
            let seat = if matches!(into, Battlefield | Stack) {
                1
            } else {
                0
            };
            assert_eq!((o.zone, o.controller, o.owner), (into, seat, 0), "{pair}");
            assert_eq!(table.state().objects.len(), 1, "{pair}");
            if from == into {
                assert_eq!((now, o.damage, o.tapped), (id, 1, true), "{pair}");
            } else {
                assert_ne!(now, id, "{pair}");
                assert_eq!((o.damage, o.tapped), (0, false), "{pair}");
                assert!(o.counters.is_empty(), "{pair}");
                assert_eq!(o.links[0].to, Target::Object(id), "{pair}");
                assert_eq!(o.links[0].name, "was", "{pair}");
                let known = known_in(into, 0);
                assert_eq!((&o.seen, &o.card_known), (&known, &known), "{pair}");
            }
            record::leaks(table.state()).unwrap();
        }
    }
}

#[test]
fn several_cards_go_one_after_another() {
    let mut start = game(2);
    for name in ["a", "b", "c", "d"] {
        add(&mut start, 0, Library, name, "Land");
    }
    let [x, y] = ["x", "y"].map(|n| add(&mut start, 0, Hand, n, "Land"));
    let mut table = Table::new(start, 1).unwrap();

    // The top two from the top down: d, then c, which ends on top.
    act(&mut table, 1, top(0, 2, to(0, Graveyard)));
    assert_eq!(pile(&table, Graveyard, 0), ["d", "c"]);

    let bottom = To {
        place: Place::Bottom,
        ..to(0, Library)
    };
    act(&mut table, 0, cards(&[x, y], bottom));
    assert_eq!(pile(&table, Library, 0), ["y", "x", "a", "b"]);

    let (d, c) = (find(&table, "d").0, find(&table, "c").0);
    let nth = To {
        place: Place::Nth(1),
        ..to(0, Library)
    };
    act(&mut table, 0, cards(&[d, c], nth));
    assert_eq!(pile(&table, Library, 0), ["y", "c", "d", "x", "a", "b"]);

    // Past the top is the top, and the top of a library can be turned over within it.
    let far = To {
        place: Place::Nth(99),
        ..to(0, Library)
    };
    act(&mut table, 0, top(0, 2, far));
    assert_eq!(pile(&table, Library, 0), ["y", "c", "d", "x", "b", "a"]);
}

#[test]
fn a_line_says_who_did_it() {
    let mut start = game(3);
    let id = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    let lines = table.act(2, cards(&[id], to(0, Graveyard))).unwrap();
    assert_eq!(lines, table.lines()[1..]);
    let What::Event(event) = &lines[0].what else {
        panic!("{lines:?}");
    };
    assert_eq!((event.name.as_str(), event.by()), ("move", Some(2)));
    // Moving a card to where it already is changes nothing.
    let (now, _) = find(&table, "Bear");
    assert!(
        table
            .act(0, cards(&[now], to(0, Graveyard)))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_stolen_card_goes_home() {
    for home in [Library, Hand, Graveyard, Exile, Command] {
        let mut start = game(2);
        let id = add(&mut start, 0, Battlefield, "Bear", "Creature");
        let mut table = Table::new(start, 1).unwrap();
        // Same zone: the same object on another board.
        act(&mut table, 1, cards(&[id], to(1, Battlefield)));
        assert_eq!(table.state().objects[&id].controller, 1);
        act(&mut table, 1, cards(&[id], to(1, home)));
        assert_eq!(pile(&table, home, 0), ["Bear"]);
        assert!(pile(&table, home, 1).is_empty());
    }
}

#[test]
fn a_token_that_leaves_is_gone() {
    let mut start = game(2);
    let id = token(&mut start, 0, "Treasure");
    let sword = add(&mut start, 0, Battlefield, "Sword", "Artifact");
    tie(&mut start, sword, "attached_to", id);
    let mut table = Table::new(start, 1).unwrap();
    act(&mut table, 0, cards(&[id], to(1, Battlefield)));
    assert!(table.state().objects.contains_key(&id));
    act(&mut table, 0, cards(&[id], to(0, Graveyard)));
    assert!(!table.state().objects.contains_key(&id));
    assert!(pile(&table, Graveyard, 0).is_empty());
    assert!(table.state().objects[&sword].links.is_empty());
}

#[test]
fn what_was_attached_stays_behind_untied() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let sword = add(&mut start, 0, Battlefield, "Sword", "Artifact");
    let wall = add(&mut start, 1, Battlefield, "Wall", "Creature");
    tie(&mut start, sword, "attached_to", bear);
    tie(&mut start, wall, "blocks", bear);
    tie(&mut start, bear, "attacks", wall);
    let mut table = Table::new(start, 1).unwrap();

    // Changing boards is not leaving.
    act(&mut table, 0, cards(&[bear], to(1, Battlefield)));
    assert_eq!(table.state().objects[&sword].links.len(), 1);

    act(&mut table, 0, cards(&[bear], to(0, Exile)));
    let state = table.state();
    assert_eq!(state.objects[&sword].zone, Battlefield);
    assert!(state.objects[&sword].links.is_empty());
    assert!(state.objects[&wall].links.is_empty());
    assert_eq!(find(&table, "Bear").1.links.len(), 1, "only `was`");
}

#[test]
fn a_face_down_card_is_known_to_who_put_it_there() {
    let mut start = game(3);
    let id = add(&mut start, 0, Hand, "Secret Beast", "Creature");
    let o = start.objects.get_mut(&id).unwrap();
    let commander = record::Fact {
        value: true.into(),
        known: Known::All,
    };
    o.facts.insert("commander".into(), commander);
    let looks = o.looks.clone();
    let mut table = Table::new(start, 1).unwrap();

    let down = To {
        face_down: true,
        tapped: true,
        ..to(2, Battlefield)
    };
    act(&mut table, 0, cards(&[id], down));
    let (now, o) = table.state().objects.iter().next().unwrap();
    let now = *now;
    assert_eq!((&o.seen, &o.card_known), (&Known::All, &only(&[0])));
    assert!(o.tapped && o.facts.contains_key(FACE_DOWN));
    for seat in [1, 2] {
        let view = table.state().seen_by(seat);
        let text = serde_json::to_string(&view).unwrap();
        assert!(!text.contains("Secret Beast"), "{text}");
        assert!(!text.contains("commander"), "{text}");
    }

    // Another seat slides it: still face down, still the same seat's secret.
    act(&mut table, 1, cards(&[now], to(1, Battlefield)));
    assert_eq!(table.state().objects[&now].card_known, only(&[0]));

    // Turned up by leaving, with its printed looks.
    act(&mut table, 1, cards(&[now], to(1, Graveyard)));
    let (_, o) = find(&table, "Secret Beast");
    assert_eq!((&o.looks, &o.card_known), (&looks, &Known::All));
    assert_eq!(o.facts.keys().collect::<Vec<_>>(), ["commander"]);
    assert_eq!(o.facts["commander"].known, Known::All);

    // Nothing in a hand or library is face down or tapped.
    let (now, _) = find(&table, "Secret Beast");
    let down = To {
        face_down: true,
        tapped: true,
        ..to(0, Hand)
    };
    act(&mut table, 0, cards(&[now], down));
    let (_, o) = find(&table, "Secret Beast");
    assert!(!o.tapped && !o.facts.contains_key(FACE_DOWN));
    assert_eq!((&o.looks, &o.card_known), (&looks, &only(&[0])));
}

#[test]
fn a_refusal_changes_nothing_and_tells_nothing() {
    let mut start = game(2);
    let mine = add(&mut start, 0, Hand, "Mine", "Creature");
    let theirs = add(&mut start, 1, Hand, "Theirs", "Creature");
    let buried = add(&mut start, 0, Library, "Buried", "Creature");
    let mut table = Table::new(start.clone(), 1).unwrap();
    let lines = table.lines().to_vec();
    let grave = || to(0, Graveyard);
    let refused = [
        (0, cards(&[mine, theirs], grave()), Refusal::NoSuchCard),
        (0, cards(&[buried], grave()), Refusal::NoSuchCard),
        (0, cards(&[999], grave()), Refusal::NoSuchCard),
        (0, cards(&[mine, mine], grave()), Refusal::NamedTwice),
        (2, cards(&[mine], grave()), Refusal::NoSuchSeat),
        (0, cards(&[mine], to(2, Graveyard)), Refusal::NoSuchSeat),
        (0, top(2, 1, grave()), Refusal::NoSuchSeat),
        (0, top(0, 2, grave()), Refusal::NotThatMany),
        (
            0,
            cards(&[mine], to(0, ZoneKind::Outside)),
            Refusal::NoSuchZone,
        ),
        (
            0,
            cards(&[mine], spot(0, [1.5, 0.5], &[])),
            Refusal::NoSuchSpot,
        ),
        (
            0,
            cards(&[mine], spot(0, [f64::NAN, 0.5], &[])),
            Refusal::NoSuchSpot,
        ),
        (
            0,
            cards(&[mine], spot(0, [0.5, 0.5], &[(theirs, [0.1, 0.1])])),
            Refusal::NoSuchCard,
        ),
    ];
    for (seat, action, why) in refused {
        assert_eq!(table.act(seat, action.clone()), Err(why), "{action:?}");
        assert_eq!((table.state(), table.lines()), (&start, &lines[..]));
    }
}

fn at(table: &Table, id: ObjectId) -> Option<[f64; 2]> {
    board::position(&table.state().objects[&id])
}

/// Whether two positioned cards cover each other on the fixed board.
fn overlap(table: &Table, a: ObjectId, b: ObjectId) -> bool {
    let [pa, pb] = [a, b].map(|id| at(table, id).unwrap());
    let [sa, sb] = [a, b].map(|id| board::size(&table.state().objects[&id]));
    (0..2).all(|i| (pa[i] - pb[i]).abs() * board::BOARD[i] < (sa[i] + sb[i]) / 2.0)
}

#[test]
fn a_board_is_arranged_once_a_card_is_put_somewhere() {
    let mut start = game(2);
    let [a, b, c] = ["a", "b", "c"].map(|n| add(&mut start, 0, Battlefield, n, "Creature"));
    let d = add(&mut start, 0, Hand, "d", "Creature");
    let e = add(&mut start, 0, Hand, "e", "Creature");
    let mut table = Table::new(start, 1).unwrap();

    act(&mut table, 0, cards(&[d], to(0, Battlefield)));
    assert!(
        table
            .state()
            .objects
            .values()
            .all(|o| !o.facts.contains_key(POSITION))
    );

    // `c` is not said, so the table finds it a place.
    let drawn = [(a, [0.2, 0.3]), (b, [0.4, 0.3])];
    act(&mut table, 0, cards(&[e], spot(0, [0.6, 0.6], &drawn)));
    let (d, _) = find(&table, "d");
    let (e, _) = find(&table, "e");
    assert_eq!(at(&table, a), Some([0.2, 0.3]));
    assert_eq!(at(&table, b), Some([0.4, 0.3]));
    assert_eq!(at(&table, e), Some([0.6, 0.6]));
    for id in [c, d] {
        for other in [a, b, c, d, e] {
            assert!(
                id == other || !overlap(&table, id, other),
                "{id} on {other}"
            );
        }
    }

    // Arranged now: what the page says about the others is not kept.
    act(
        &mut table,
        0,
        cards(&[a], spot(0, [0.9, 0.2], &[(b, [0.1, 0.9])])),
    );
    assert_eq!(at(&table, a), Some([0.9, 0.2]));
    assert_eq!(at(&table, b), Some([0.4, 0.3]));
}

#[test]
fn a_newcomer_finds_a_free_place_the_same_every_time() {
    let run = || {
        let mut start = game(2);
        let first = add(&mut start, 0, Battlefield, "first", "Creature");
        add(&mut start, 0, Battlefield, "Swamp", "Land");
        for n in 0..6 {
            add(&mut start, 1, Library, &format!("bear{n}"), "Creature");
        }
        let swamp = add(&mut start, 0, Hand, "Swamp", "Land");
        let rock = add(&mut start, 0, Hand, "Rock", "Artifact");
        let mut table = Table::new(start, 1).unwrap();
        act(&mut table, 0, cards(&[first], spot(0, [0.5, 0.2], &[])));
        let before = table.state().clone();
        act(&mut table, 1, top(1, 6, to(0, Battlefield)));
        act(&mut table, 0, cards(&[swamp, rock], to(0, Battlefield)));
        for (id, o) in &before.objects {
            if o.zone == Battlefield {
                assert_eq!(table.state().objects[id].facts, o.facts);
            }
        }
        table
    };
    let table = run();
    assert_eq!(table.state(), run().state());

    // The two Swamps share a pile; nothing else touches.
    let board: Vec<_> = table
        .state()
        .objects
        .iter()
        .filter(|(_, o)| o.zone == Battlefield)
        .map(|(id, o)| (*id, o.looks.name.clone()))
        .collect();
    assert_eq!(board.len(), 10);
    for (a, name) in &board {
        for (b, other) in &board {
            if a == b {
                continue;
            }
            if name == "Swamp" && other == "Swamp" {
                assert_eq!(at(&table, *a), at(&table, *b));
            } else {
                assert!(!overlap(&table, *a, *b), "{name} on {other}");
            }
        }
    }
}

#[test]
fn several_cards_put_on_one_spot_fan_out_but_twins_pile() {
    let mut start = game(2);
    let ids = [
        token(&mut start, 0, "Treasure"),
        token(&mut start, 0, "Treasure"),
        token(&mut start, 0, "Food"),
    ];
    let mut table = Table::new(start, 1).unwrap();
    act(&mut table, 0, cards(&ids, spot(0, [0.5, 0.5], &[])));
    assert_eq!(at(&table, ids[0]), Some([0.5, 0.5]));
    assert_eq!(at(&table, ids[1]), Some([0.5, 0.5]));
    assert_eq!(at(&table, ids[2]), Some([0.52, 0.52]));
}

#[test]
fn a_land_played_joins_the_pile_of_its_name_whatever_its_printing() {
    let mut start = game(2);
    let mut printing = |zone, name: &str, picture: &str| {
        let id = add(&mut start, 0, zone, name, "Land");
        let o = start.objects.get_mut(&id).unwrap();
        o.card.as_mut().unwrap().id = picture.into();
        let pictures = Fact {
            value: picture.into(),
            known: o.card_known.clone(),
        };
        o.facts.insert("pictures".into(), pictures);
        id
    };
    let first = printing(Battlefield, "Plains", "one");
    let second = printing(Battlefield, "Plains", "two");
    let third = printing(Hand, "Plains", "three");
    let snow = printing(Hand, "Snow-Covered Plains", "four");
    let mut table = Table::new(start, 1).unwrap();
    let slide = Slide {
        seat: 0,
        cards: vec![(first, [0.3, 0.8]), (second, [0.3, 0.8])],
        others: Vec::new(),
    };
    act(&mut table, 0, Action::Slide(slide));
    act(&mut table, 0, cards(&[third, snow], to(0, Battlefield)));
    let now = |name: &str| {
        let mut all = table.state().objects.iter();
        let found = all.find(|(_, o)| o.zone == Battlefield && o.card.as_ref().unwrap().id == name);
        at(&table, *found.unwrap().0)
    };
    assert_eq!(now("three"), Some([0.3, 0.8]));
    assert_ne!(now("four"), Some([0.3, 0.8]));
}

#[test]
fn an_attachment_taken_off_an_arranged_board_lands_where_it_was_let_go() {
    let mut start = game(2);
    let host = add(&mut start, 0, Battlefield, "Ape", "Creature");
    let sword = add(&mut start, 0, Battlefield, "Sword", "Artifact");
    tie(&mut start, sword, "attached_to", host);
    let mut table = Table::new(start, 1).unwrap();
    let take_off = || {
        Action::Card(CardChange {
            cards: vec![sword],
            change: Change::TakeOff([0.7, 0.2]),
        })
    };
    let mut loose = table.clone();
    act(&mut loose, 0, take_off());
    assert_eq!(at(&loose, sword), None);

    let slide = Slide {
        seat: 0,
        cards: vec![(host, [0.2, 0.3])],
        others: Vec::new(),
    };
    act(&mut table, 0, Action::Slide(slide));
    act(&mut table, 0, take_off());
    assert_eq!(at(&table, sword), Some([0.7, 0.2]));
}

#[test]
fn cards_slid_together_are_one_line_and_so_is_tidying_them() {
    let mut start = game(2);
    let ids: Vec<_> = ["Ape", "Bat", "Cat"]
        .iter()
        .map(|name| add(&mut start, 0, Battlefield, name, "Creature"))
        .collect();
    let [a, b, c] = ids[..] else { unreachable!() };
    let mut table = Table::new(start, 1).unwrap();
    let slide = Slide {
        seat: 0,
        cards: vec![(a, [0.2, 0.3]), (b, [0.4, 0.3])],
        others: vec![(a, [0.9, 0.9]), (c, [0.6, 0.6])],
    };
    // Another seat may slide them too.
    act(&mut table, 1, Action::Slide(slide));
    let spots = |table: &Table| [a, b, c].map(|id| at(table, id));
    let slid = [Some([0.2, 0.3]), Some([0.4, 0.3]), Some([0.6, 0.6])];
    assert_eq!(spots(&table), slid);
    assert_eq!(pile(&table, Battlefield, 0), ["Cat", "Ape", "Bat"]);
    let line = table.lines().len() as u64 - 1;
    assert_eq!(table.text_for(0, line).unwrap(), "p1 slid Ape and Bat");

    act(&mut table, 0, Action::Tidy(0));
    assert_eq!(spots(&table), [None; 3]);
    let tidied = table.lines().len() as u64 - 1;
    assert_eq!(table.text_for(0, tidied).unwrap(), "You tidied your side");
    table.undo(0, tidied, None).unwrap();
    assert_eq!(spots(&table), slid);
    table.undo(0, line, None).unwrap();
    assert_eq!(spots(&table), [None; 3]);
    assert_eq!(pile(&table, Battlefield, 0), ["Ape", "Bat", "Cat"]);
    rebuilds(&table);
}

/// A seeded source of chance, so a run repeats exactly.
struct Dice(u64);

impl Dice {
    fn under(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }

    fn chance(&mut self, of: usize) -> bool {
        self.under(of) == 0
    }

    fn spot(&mut self) -> [f64; 2] {
        [0; 2].map(|_| self.under(101) as f64 / 100.0)
    }
}

fn full_game(seats: Seat) -> State {
    let mut state = game(seats);
    for seat in 0..seats {
        let listed = serde_json::json!([{
            "id": "clue",
            "looks": { "name": "Clue", "types": ["Artifact"] },
            "pictures": { "art": "clue", "image": "clue" },
        }]);
        let fact = record::Fact {
            value: listed,
            known: Known::Only([seat].into()),
        };
        let player = state.players.get_mut(&seat).unwrap();
        player.facts.insert(table::TOKENS.into(), fact);
        for n in 0..12 {
            let kind = if n % 3 == 0 { "Land" } else { "Creature" };
            add(&mut state, seat, Library, &format!("card {seat}.{n}"), kind);
        }
        for n in 0..3 {
            add(
                &mut state,
                seat,
                Hand,
                &format!("held {seat}.{n}"),
                "Artifact",
            );
        }
        let name = format!("commander {seat}");
        let id = add(&mut state, seat, Command, &name, "Creature");
        let fact = record::Fact {
            value: true.into(),
            known: Known::All,
        };
        state
            .objects
            .get_mut(&id)
            .unwrap()
            .facts
            .insert("commander".into(), fact);
        let bear = add(
            &mut state,
            seat,
            Battlefield,
            &format!("bear {seat}"),
            "Creature",
        );
        let back = Looks {
            name: format!("wolf {seat}"),
            types: vec!["Creature".into()],
            power: Some("4".into()),
            toughness: Some("4".into()),
            ..Looks::default()
        };
        state.objects.get_mut(&bear).unwrap().facts.insert(
            OTHER_FACE.into(),
            record::Fact {
                value: serde_json::to_value(back).unwrap(),
                known: Known::All,
            },
        );
        for _ in 0..4 {
            token(&mut state, seat, "Treasure");
        }
        let sword = add(
            &mut state,
            seat,
            Battlefield,
            &format!("sword {seat}"),
            "Artifact",
        );
        tie(&mut state, sword, "attached_to", bear);
    }
    state.moment.turn = 1;
    state.moment.active = Some(0);
    state
}

fn sees(known: &Known, seat: Seat) -> bool {
    match known {
        Known::All => true,
        Known::Only(who) => who.contains(&seat),
    }
}

/// Up to three of these, none twice.
fn some_of(dice: &mut Dice, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut picked = BTreeSet::new();
    for _ in 0..=dice.under(3) {
        if !ids.is_empty() {
            picked.insert(ids[dice.under(ids.len())]);
        }
    }
    picked.into_iter().collect()
}

/// Up to three cards this seat sees, and now and then ones it does not.
fn pick_visible(dice: &mut Dice, state: &State, seat: Seat, only_bf: bool) -> Vec<ObjectId> {
    let all = dice.chance(20);
    let ids: Vec<_> = state
        .objects
        .iter()
        .filter(|(_, o)| (all || sees(&o.seen, seat)) && (!only_bf || o.zone == Battlefield))
        .map(|(id, _)| *id)
        .collect();
    some_of(dice, &ids)
}

fn letters(n: u64) -> String {
    let places = (0..14).map(|place| n / 26u64.pow(place) % 26);
    places.map(|n| char::from(b'a' + n as u8)).collect()
}

/// Any action but an undo.
fn random_action(dice: &mut Dice, state: &State, seats: Seat) -> (Seat, Action) {
    let seat = dice.under(seats as usize) as Seat;
    if state.facts.contains_key("opening") && dice.chance(3) {
        return (seat, Action::First(dice.under(seats as usize) as Seat));
    }
    if state.facts.contains_key("first_hands") && dice.chance(2) {
        let kept = if dice.chance(3) {
            Action::Mulligan
        } else {
            Action::Keep
        };
        return (seat, kept);
    }
    let seen = |zone: Option<ZoneKind>| {
        let all = state.objects.iter();
        all.filter(|(_, o)| sees(&o.seen, seat) && zone.is_none_or(|zone| o.zone == zone))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
    };
    let to = (!dice.chance(3)).then(|| dice.under(seats as usize) as Seat);
    let show = |what| Action::Show(Show { what, to });
    let look = |dice: &mut Dice| {
        let count = (!dice.chance(4)).then(|| dice.under(5) as u32);
        Action::Look(Look { count })
    };
    let mut all = state.objects.iter();
    let blocker = all.find(|(_, o)| o.links.iter().any(|l| l.name == "blocks"));
    let action = match dice.under(32) {
        0 => look(dice),
        1..=3 => {
            let library = seen(Some(Library));
            let dests = [
                Dest::Top,
                Dest::Bottom,
                Dest::Hand,
                Dest::Graveyard,
                Dest::Exile,
                Dest::Battlefield,
            ];
            let cards: Vec<_> = some_of(dice, &library)
                .into_iter()
                .map(|id| (id, dests[dice.under(dests.len())]))
                .collect();
            if cards.is_empty() {
                look(dice)
            } else {
                Action::Send(Send { cards })
            }
        }
        4 => Action::Reveal,
        5 => Action::Stop([Last::Battlefield, Last::Stack, Last::Hand, Last::Rest][dice.under(4)]),
        6 => show(Shown::Hand),
        7 => show(Shown::Library),
        8 => show(Shown::Cards(some_of(dice, &seen(None)))),
        9 if dice.chance(4) => Action::Shuffle(dice.under(seats as usize) as Seat),
        9..=17 => random_move(dice, state, seats, seat),
        18 => random_slide(dice, state, seats, seat),
        19 if dice.chance(2) => Action::Tidy(dice.under(seats as usize) as Seat),
        20 => {
            let card = some_of(dice, &seen(None)).first().copied().unwrap_or(0);
            let open = seen(None);
            let at = if dice.chance(2) || open.is_empty() {
                Target::Player(dice.under(seats as usize) as Seat)
            } else {
                Target::Object(open[dice.under(open.len())])
            };
            Action::Point(table::Point { card, at })
        }
        // Blocks are few and soon gone, so one is often taken out while it lasts.
        22..=27 if blocker.is_some() => Action::Combat(Combat::Unblock {
            cards: blocker.map(|(id, _)| *id).into_iter().collect(),
        }),
        _ => random_change(dice, state, seats, seat),
    };
    (seat, action)
}

/// Any action that changes cards or players, passes the turn or leaves it to chance.
fn random_change(dice: &mut Dice, state: &State, seats: Seat, seat: Seat) -> Action {
    let alive = state.players.values().filter(|p| !p.out).count();
    match dice.under(15) {
        0..=5 => {
            let open_change = dice.under(14);
            let only_bf = (4..12).contains(&open_change);
            let cards = pick_visible(dice, state, seat, only_bf);
            let change = match open_change {
                0 => {
                    let names = ["+1/+1", "-1/-1", "charge", "time"];
                    let delta = [-2, -1, 1, 2][dice.under(4)];
                    Change::Counter {
                        name: names[dice.under(names.len())].into(),
                        delta,
                    }
                }
                1 => {
                    let names = ["Flying", "Haste", DOES_NOT_UNTAP, "goaded", "Goaded"];
                    Change::Mark {
                        name: names[dice.under(names.len())].into(),
                        until_end_of_turn: dice.chance(2),
                    }
                }
                2 => {
                    // A marker some card has, or there would rarely be one to take off.
                    let marked = state
                        .objects
                        .iter()
                        .find_map(|(id, o)| Some((*id, table::cards::markers(o).pop_first()?.0)));
                    let (id, name) = marked.unwrap_or((0, "Flying".into()));
                    return Action::Card(CardChange {
                        cards: vec![id],
                        change: Change::Unmark { name },
                    });
                }
                12 => {
                    let names = ["Knight", "knight", "Zombie"];
                    Change::AddType {
                        name: names[dice.under(names.len())].into(),
                    }
                }
                13 => {
                    // A type some card has, as with markers.
                    let typed = state.objects.iter().find_map(|(id, o)| {
                        Some((*id, table::cards::creature_types(o).pop_first()?.1))
                    });
                    let (id, name) = typed.unwrap_or((0, "Knight".into()));
                    return Action::Card(CardChange {
                        cards: vec![id],
                        change: Change::RemoveType { name },
                    });
                }
                3 => Change::Note(if dice.chance(2) {
                    Some(["copied", "pro red", "kept"][dice.under(3)].into())
                } else {
                    None
                }),
                4 => {
                    // Often one that is tapped, or there would rarely be one to untap.
                    match state.objects.iter().find(|(_, o)| o.tapped) {
                        Some((id, _)) if dice.chance(2) => {
                            return Action::Card(CardChange {
                                cards: vec![*id],
                                change: Change::Tap(false),
                            });
                        }
                        _ => Change::Tap(true),
                    }
                }
                5 => Change::SetPt(if dice.chance(2) {
                    Some(["5".into(), "4".into()])
                } else {
                    None
                }),
                6 => Change::Boost {
                    power: [-1, 1, 2][dice.under(3)],
                    toughness: [-1, 0, 2][dice.under(3)],
                },
                7 => Change::Damage([-2, -1, 1, 3][dice.under(4)]),
                8 => Change::TurnOver,
                9 if dice.chance(2) => Change::FaceDown(true),
                9 => {
                    // A face-down card this seat knows, or there would rarely be one to turn up.
                    let down = state.objects.iter().find(|(_, o)| {
                        o.zone == Battlefield
                            && board::face_down(o)
                            && match &o.card_known {
                                Known::All => true,
                                Known::Only(s) => s.contains(&seat),
                            }
                    });
                    return Action::Card(CardChange {
                        cards: vec![down.map_or(0, |(id, _)| *id)],
                        change: Change::FaceDown(false),
                    });
                }
                10 => Change::Control(dice.under(seats as usize) as Seat),
                _ => {
                    let bf: Vec<_> = state
                        .objects
                        .iter()
                        .filter(|(_, o)| o.zone == Battlefield)
                        .map(|(id, _)| *id)
                        .collect();
                    let target = match dice.under(3) {
                        0 if !bf.is_empty() => Some(Target::Object(bf[dice.under(bf.len())])),
                        1 => Some(Target::Player(dice.under(seats as usize) as Seat)),
                        _ => None,
                    };
                    if target.is_none() {
                        // One that is attached, or there would rarely be one to take off.
                        let worn = state.objects.iter().find(|(_, o)| {
                            o.links.iter().any(|l| l.name == "attached_to") && sees(&o.seen, seat)
                        });
                        let change = match dice.chance(2) {
                            true => Change::TakeOff(dice.spot()),
                            false => Change::Attach(None),
                        };
                        return Action::Card(CardChange {
                            cards: vec![worn.map_or(0, |(id, _)| *id)],
                            change,
                        });
                    }
                    Change::Attach(target)
                }
            };
            Action::Card(CardChange { cards, change })
        }
        6..=7 => {
            let cards = pick_visible(dice, state, seat, true);
            let blocker = state
                .objects
                .iter()
                .find(|(_, o)| o.links.iter().any(|l| l.name == "blocks"))
                .map(|(id, _)| *id);
            let action = if let Some(id) = blocker
                && dice.chance(2)
            {
                Combat::Unblock { cards: vec![id] }
            } else {
                match dice.under(5) {
                    4 => Combat::Withdraw { cards },
                    3 => Combat::Unblock {
                        cards: blocker.map_or(cards, |id| vec![id]),
                    },
                    0 => {
                        let bf: Vec<_> = state
                            .objects
                            .iter()
                            .filter(|(_, o)| o.zone == Battlefield)
                            .map(|(id, _)| *id)
                            .collect();
                        let target = if dice.chance(2) || bf.is_empty() {
                            Target::Player(dice.under(seats as usize) as Seat)
                        } else {
                            Target::Object(bf[dice.under(bf.len())])
                        };
                        Combat::Attack { cards, target }
                    }
                    1 => {
                        let attackers: Vec<_> = state
                            .objects
                            .iter()
                            .filter(|(_, o)| o.links.iter().any(|l| l.name == "attacks"))
                            .map(|(id, _)| *id)
                            .collect();
                        let attacker = if !attackers.is_empty() && !dice.chance(5) {
                            attackers[dice.under(attackers.len())]
                        } else {
                            state.objects.keys().next().copied().unwrap_or(1)
                        };
                        Combat::Block { cards, attacker }
                    }
                    _ => Combat::End,
                }
            };
            Action::Combat(action)
        }
        8..=9 => {
            let target_seat = dice.under(seats as usize) as Seat;
            let action = match dice.under(4) {
                0 => {
                    let name = ["Goblin", "Clue"][dice.under(2)];
                    let count = 1 + dice.under(2) as u32;
                    // The Clue is the one every deck here lists.
                    if name == "Clue" {
                        Make::DeckToken {
                            seat: target_seat,
                            token: "clue".into(),
                            count,
                        }
                    } else {
                        Make::Token {
                            seat: target_seat,
                            looks: Looks {
                                name: name.into(),
                                types: vec!["Creature".into()],
                                ..Looks::default()
                            },
                            count,
                        }
                    }
                }
                1 => {
                    let open: Vec<_> = state
                        .objects
                        .iter()
                        .filter(|(_, o)| !matches!(o.zone, Hand | Library))
                        .map(|(id, _)| *id)
                        .collect();
                    let of = if open.is_empty() {
                        1
                    } else {
                        open[dice.under(open.len())]
                    };
                    Make::Copy {
                        seat: target_seat,
                        of,
                        count: 1,
                    }
                }
                2 => {
                    // Any card at all: one in a hand or face down must stay as unknown as it was.
                    let all: Vec<_> = state.objects.keys().copied().collect();
                    let of = all.get(dice.under(all.len().max(1))).copied().unwrap_or(1);
                    if dice.chance(2) {
                        Make::Ability { of }
                    } else {
                        let second = dice.chance(2);
                        Make::Spell { of, second }
                    }
                }
                _ => Make::Emblem {
                    seat: target_seat,
                    // A name of its own, so that one seen does not give away one hidden. In letters,
                    // as the search takes a number for an id, and read off the dice without a throw.
                    name: format!("Emblem {}", letters(dice.0)),
                    text: "Creatures get +1/+1".into(),
                    count: 1,
                },
            };
            Action::Make(action)
        }
        10..=11 => {
            let target_seat = dice.under(seats as usize) as Seat;
            let commanders: Vec<_> = state
                .objects
                .iter()
                .filter(|(_, o)| o.facts.contains_key("commander"))
                .map(|(id, _)| *id)
                .collect();
            let action = match dice.under(7) {
                0 => PlayerChange::Life {
                    seat: target_seat,
                    delta: [-3, -1, 1, 2][dice.under(4)],
                },
                1 => PlayerChange::Counter {
                    seat: target_seat,
                    name: ["poison", "energy"][dice.under(2)].into(),
                    delta: [-1, 1, 2][dice.under(3)],
                },
                2 if !commanders.is_empty() => PlayerChange::CommanderDamage {
                    seat: target_seat,
                    commander: commanders[dice.under(commanders.len())],
                    delta: [-1, 1, 2][dice.under(3)],
                },
                3 if !commanders.is_empty() => PlayerChange::CommanderTax {
                    commander: commanders[dice.under(commanders.len())],
                    delta: [-2, 2][dice.under(2)],
                },
                5 => PlayerChange::Monarch {
                    seat: (!dice.chance(4)).then_some(target_seat),
                },
                6 => {
                    let mut all = state.objects.iter();
                    let theirs = |o: &Object| o.zone == Battlefield && o.controller == target_seat;
                    let bearer = all.find(|(_, o)| theirs(o)).map(|(id, _)| *id);
                    PlayerChange::Tempt {
                        seat: target_seat,
                        bearer,
                    }
                }
                4 if alive > 1 && dice.chance(4) => PlayerChange::Out { seat: target_seat },
                _ => PlayerChange::Life {
                    seat: target_seat,
                    delta: -1,
                },
            };
            Action::Player(action)
        }
        12 => Action::NextTurn,
        13 => Action::Rename(["Ann", "Bea", "Cy"][dice.under(3)].into()),
        _ => {
            let action = match dice.under(3) {
                0 => Chance::Die {
                    sides: [1, 6, 20][dice.under(3)],
                },
                1 => Chance::Coin,
                _ => Chance::RandomCard {
                    seat: dice.under(seats as usize) as Seat,
                    zone: ZONES[dice.under(ZONES.len())],
                },
            };
            Action::Chance(action)
        }
    }
}

/// Some of one board's cards, each to a spot of its own.
fn random_slide(dice: &mut Dice, state: &State, seats: Seat, seat: Seat) -> Action {
    let whose = dice.under(seats as usize) as Seat;
    let board: Vec<_> = state
        .objects
        .iter()
        .filter(|(_, o)| o.zone == Battlefield && o.controller == whose && sees(&o.seen, seat))
        .filter(|(_, o)| !o.links.iter().any(|l| l.name == "attached_to"))
        .map(|(id, _)| *id)
        .collect();
    let cards: Vec<_> = some_of(dice, &board)
        .into_iter()
        .map(|id| (id, dice.spot()))
        .collect();
    let others = board.iter().map(|id| (*id, dice.spot())).collect();
    Action::Slide(Slide {
        seat: whose,
        cards,
        others,
    })
}

fn random_move(dice: &mut Dice, state: &State, seats: Seat, seat: Seat) -> Action {
    let zone = ZONES[dice.under(ZONES.len())];
    let place = match dice.under(4) {
        0 => Place::Bottom,
        1 => Place::Nth(dice.under(6) as u32),
        2 if zone == Battlefield => {
            let mut others = Vec::new();
            for (id, o) in &state.objects {
                if o.zone == Battlefield && dice.chance(2) {
                    others.push((*id, dice.spot()));
                }
            }
            let at = dice.spot();
            Place::Spot { at, others }
        }
        _ => Place::Top,
    };
    let to = To {
        seat: dice.under(seats as usize) as Seat,
        zone,
        place,
        tapped: dice.chance(4),
        face_down: dice.chance(6),
        other: false,
    };
    // Mostly what the seat can see, with now and then something it can't.
    let from = if dice.chance(3) {
        let seat = dice.under(seats as usize) as Seat;
        let count = dice.under(4) as u32;
        Source::Top { seat, count }
    } else {
        let all = dice.chance(20);
        let ids: Vec<_> = state
            .objects
            .iter()
            .filter(|(_, o)| all || sees(&o.seen, seat))
            .map(|(id, _)| *id)
            .collect();
        Source::Cards(some_of(dice, &ids))
    };
    Action::Move(Move { from, to })
}

#[test]
fn the_lines_rebuild_the_state_after_thousands_of_random_moves() {
    for seats in 2..=4 {
        let mut dice = Dice(seats as u64);
        let start = full_game(seats);
        let mut cards_by_owner: BTreeMap<Seat, usize> = BTreeMap::new();
        for o in start.objects.values().filter(|o| o.kind == "card") {
            *cards_by_owner.entry(o.owner).or_default() += 1;
        }
        let mut table = Table::new(start, 100 + seats as u64).unwrap();
        // The first line holds the start, with what the table adds to it.
        let mut built = table.state().clone();
        let mut done = 0;
        while done < 2500 {
            let (seat, action) = random_action(&mut dice, table.state(), seats);
            let is_out_seat = match &action {
                Action::Player(PlayerChange::Out { seat }) => Some(*seat),
                _ => None,
            };
            let before = table.state().clone();
            let Ok(lines) = table.act(seat, action) else {
                assert_eq!(table.state(), &before);
                continue;
            };
            done += 1;
            for line in lines {
                match line.what {
                    What::Event(event) => event.sets.iter().for_each(|s| built.apply(s)),
                    What::State(whole) => assert_eq!(&*whole, &built, "move {done}"),
                    _ => panic!("{line:?}"),
                }
            }
            assert_eq!(&built, table.state(), "move {done}");
            if let Some(out_seat) = is_out_seat
                && table.state().players[&out_seat].out
                && !before.players[&out_seat].out
            {
                assert!(
                    table
                        .state()
                        .objects
                        .values()
                        .all(|o| o.owner != out_seat && o.controller != out_seat),
                    "out player {out_seat} still has objects right after going out"
                );
            }
            if done % 100 != 0 {
                continue;
            }
            rebuilds(&table);
            record::leaks(table.state()).unwrap();
            let state = table.state();
            for s in 0..seats {
                let now = state
                    .objects
                    .values()
                    .filter(|o| o.kind == "card" && o.owner == s)
                    .count();
                if state.players[&s].out {
                    assert_eq!(now, 0, "out player {s} still owns cards");
                } else {
                    assert_eq!(now, cards_by_owner[&s], "seat {s} cards");
                }
            }
            for zone in ZONES {
                (0..seats).for_each(|s| drop(pile(&table, zone, s)));
            }
            for s in 0..seats {
                let on: Vec<_> = state.zone(s, Battlefield).collect();
                if on.iter().any(|o| o.facts.contains_key(POSITION)) {
                    let loose = on
                        .iter()
                        .filter(|o| !o.links.iter().any(|l| l.name == "attached_to"));
                    assert!(loose.into_iter().all(|o| o.facts.contains_key(POSITION)));
                }
                for o in on {
                    if o.links.iter().any(|l| l.name == "attached_to") {
                        assert!(!o.facts.contains_key(POSITION), "attached has position");
                    }
                    for link in &o.links {
                        if link.name == "blocks" {
                            let Target::Object(atk) = link.to else {
                                panic!("block target must be object");
                            };
                            assert!(
                                state.objects[&atk]
                                    .links
                                    .iter()
                                    .any(|l| l.name == "attacks"),
                                "blocking non-attacker"
                            );
                        }
                    }
                }
            }
        }
        rebuilds(&table);
        let compared = record::check(table.lines()).unwrap();
        assert!(compared > 0, "record::check compared nothing");
    }
}

/// Which card an object is: the first id it had, following `was`.
fn cards_of(table: &Table) -> BTreeMap<ObjectId, ObjectId> {
    let mut found = BTreeMap::new();
    for line in table.lines() {
        let objects: Vec<(ObjectId, &Object)> = match &line.what {
            What::State(whole) => whole.objects.iter().map(|(id, o)| (*id, o)).collect(),
            What::Event(event) => event
                .sets
                .iter()
                .filter_map(|s| match s {
                    record::Set::Object { id, now } => Some((*id, &**now)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        for (id, o) in objects {
            let was = o.links.iter().find_map(|l| match l.to {
                Target::Object(was) if l.name == "was" => Some(was),
                _ => None,
            });
            let card = was.map_or(id, |was| *found.get(&was).unwrap_or(&was));
            found.entry(id).or_insert(card);
        }
    }
    found
}

/// The state by card and not by object: no ids, no `was`, and nothing about who knows which card.
fn by_card(table: &Table) -> BTreeMap<ObjectId, Object> {
    let cards = cards_of(table);
    let objects = table.state().objects.iter();
    objects
        .map(|(id, o)| {
            let mut o = o.clone();
            o.links.retain(|l| l.name != "was");
            for link in &mut o.links {
                if let Target::Object(to) = link.to {
                    link.to = Target::Object(cards[&to]);
                }
            }
            // A card's links have no order.
            o.links.sort_by_key(|l| format!("{l:?}"));
            o.card_known = Known::All;
            o.facts.values_mut().for_each(|f| f.known = Known::All);
            (cards[id], o)
        })
        .collect()
}

fn union(a: &Known, b: &Known) -> Known {
    match (a, b) {
        (Known::Only(a), Known::Only(b)) => Known::Only(a | b),
        _ => Known::All,
    }
}

/// Who knows each card now.
fn knowers(table: &Table) -> BTreeMap<ObjectId, Known> {
    let cards = cards_of(table);
    let objects = table.state().objects.iter();
    objects
        .map(|(id, o)| (cards[id], o.card_known.clone()))
        .collect()
}

/// The cards a line says it moved.
fn moved(table: &Table, line: u64) -> Vec<ObjectId> {
    let What::Event(event) = &table.lines()[line as usize].what else {
        panic!("line {line}");
    };
    let Some(fact) = event.facts.get("moved") else {
        return Vec::new();
    };
    let cards = cards_of(table);
    let ids: Vec<ObjectId> = serde_json::from_value(fact.value.clone()).unwrap();
    ids.iter().map(|id| cards[id]).collect()
}

/// Who can put back a line that `seat` made with `action`.
fn undoer(seat: Seat, action: &Action) -> Seat {
    match action {
        Action::Move(Move {
            from: Source::Top { seat, .. },
            ..
        }) => *seat,
        _ => seat,
    }
}

fn undo(table: &mut Table, seat: Seat, line: u64, only: Option<Vec<ObjectId>>) {
    let can = table.can_undo(seat, line, only.clone());
    let done = table.undo(seat, line, only);
    assert_eq!((can, done.as_ref().err()), (Ok(()), None), "line {line}");
    rebuilds(table);
    record::leaks(table.state()).unwrap();
}

/// A few random actions, so that cards have been looked at, shown and turned over.
fn random_setup(dice: &mut Dice, table: &mut Table, seats: Seat) {
    for _ in 0..dice.under(6) {
        let (seat, action) = random_action(dice, table.state(), seats);
        drop(table.act(seat, action));
    }
}

/// The cards a line left each seat unable to tell apart.
fn lost(table: &Table, line: u64) -> Vec<(Seat, BTreeSet<ObjectId>)> {
    let Some(lost) = event(table, line).facts.get("lost") else {
        return Vec::new();
    };
    let lost: Vec<(Seat, Vec<ObjectId>)> = serde_json::from_value(lost.value.clone()).unwrap();
    let cards = cards_of(table);
    let lost = lost.into_iter();
    lost.map(|(seat, ids)| (seat, ids.iter().map(|id| cards[id]).collect()))
        .collect()
}

/// Takes from these cards the sight a line lost some seats, which an undo does not give back.
fn forgot(table: &Table, line: u64, cards: &mut BTreeMap<ObjectId, Object>) {
    for (seat, lost) in lost(table, line) {
        for card in lost {
            let Some(o) = cards.get_mut(&card) else {
                continue;
            };
            if matches!(o.zone, Hand | Library) {
                let mut seats: BTreeSet<Seat> = match &o.seen {
                    Known::All => table.state().players.keys().copied().collect(),
                    Known::Only(seats) => seats.clone(),
                };
                seats.remove(&seat);
                o.seen = Known::Only(seats);
            }
        }
    }
}

/// A random action that moves cards, done. Says the line it made and who can put it back.
fn random_line(dice: &mut Dice, table: &mut Table, seats: Seat) -> (u64, Seat) {
    loop {
        let (seat, action) = random_action(dice, table.state(), seats);
        let by = undoer(seat, &action);
        let mut tried = table.clone();
        let Ok(lines) = tried.act(seat, action) else {
            continue;
        };
        let lines_first = lines.first().map_or(0, |line| line.seq);
        let moves = lines.iter().any(|line| match &line.what {
            What::Event(event) => event.facts.contains_key("moved"),
            _ => false,
        });
        if moves {
            *table = tried;
            return (lines_first, by);
        }
    }
}

/// Puts one card of a group back, if the line moved several, and then the rest.
fn undo_by_parts(dice: &mut Dice, table: &mut Table, seat: Seat, line: u64) {
    let group = moved(table, line);
    if !group.is_empty() {
        let cards = cards_of(table);
        let mut now = table.state().objects.keys();
        let first = group[dice.under(group.len())];
        if let Some(id) = now.find(|id| cards[id] == first).copied()
            && group.len() > 1
            && table.can_undo(seat, line, Some(vec![id])).is_ok()
        {
            let before = by_card(table);
            undo(table, seat, line, Some(vec![id]));
            let after = by_card(table);
            for other in group.iter().filter(|card| **card != first) {
                let zone =
                    |s: &BTreeMap<ObjectId, Object>| s.get(other).map(|o| (o.zone, o.controller));
                assert_eq!(zone(&before), zone(&after), "line {line}: left alone");
            }
        }
    }
    undo(table, seat, line, None);
}

/// Everything about a card but its place in its pile and, on a board arranged since, its position.
fn assert_card(now: Option<&Object>, expected: Option<&Object>, unplaced: bool, what: &str) {
    let plain = |o: &Object| {
        let mut o = o.clone();
        o.place = 0;
        if unplaced {
            o.facts.remove(POSITION);
        }
        o.links.sort_by_key(|l| format!("{l:?}"));
        o
    };
    assert_eq!(now.map(plain), expected.map(plain), "{what}");
}

#[test]
fn a_line_is_put_back_at_once_and_after_unrelated_ones() {
    for game_number in 0..60 {
        let seats = 2 + (game_number % 3) as Seat;
        let mut dice = Dice(1000 + game_number);
        let mut table = Table::new(full_game(seats), 2000 + game_number).unwrap();
        for step in 0..12 {
            random_setup(&mut dice, &mut table, seats);
            let mut before = by_card(&table);
            let before_players = table.state().players.clone();
            let before_moment = table.state().moment.clone();
            let (line, seat) = random_line(&mut dice, &mut table, seats);
            let what = format!("game {game_number} step {step}");
            let after = by_card(&table);
            forgot(&table, line, &mut before);
            let after_players = table.state().players.clone();
            let after_moment = table.state().moment.clone();

            // At once: as it was. Put that back, and it is as the line left it.
            let mut at_once = table.clone();
            undo_by_parts(&mut dice, &mut at_once, seat, line);
            let back = by_card(&at_once);
            let group = moved(&table, line);
            if group.len() <= 1 {
                assert_eq!(back, before, "{what}");
            } else {
                // A card put back alone may be given a place on a board that is still arranged.
                assert_eq!(back.len(), before.len(), "{what}");
                for (card, o) in &before {
                    let free = !o.facts.contains_key(POSITION);
                    assert_card(back.get(card), Some(o), free, &what);
                    assert_eq!(back[card].place, o.place, "{what}");
                }
            }
            assert_eq!(at_once.state().players, before_players, "{what}");
            assert_eq!(at_once.state().moment, before_moment, "{what}");
            let mut again = table.clone();
            undo(&mut again, seat, line, None);
            let undone = again.lines().len() as u64 - 1;
            undo(&mut again, seat, undone, None);
            assert_eq!(by_card(&again), after, "{what}: undo put back");
            assert_eq!(
                again.state().players,
                after_players,
                "{what}: undo put back"
            );
            assert_eq!(again.state().moment, after_moment, "{what}: undo put back");
            assert_eq!(again.can_undo(seat, line, None), Ok(()), "{what}");

            // Later: after lines that keep away from what this one changed and was tied to.
            let mut related = BTreeSet::new();
            for card in before.keys().chain(after.keys()) {
                let plain = |s: &BTreeMap<ObjectId, Object>| {
                    s.get(card).map(|o| {
                        let mut o = o.clone();
                        o.place = 0;
                        o
                    })
                };
                if plain(&before) != plain(&after) || group.contains(card) {
                    related.insert(*card);
                    let links = before
                        .get(card)
                        .into_iter()
                        .chain(after.get(card))
                        .flat_map(|o| &o.links);
                    related.extend(links.filter_map(|l| match l.to {
                        Target::Object(to) => Some(to),
                        Target::Player(_) => None,
                    }));
                }
            }
            let event_name = match &table.lines()[line as usize].what {
                What::Event(e) => e.name.as_str(),
                _ => "",
            };
            let touches_player_or_turn =
                before_players != after_players || before_moment != after_moment;
            let mut later = table.clone();
            let mut made = 0;
            let mut tries = 0;
            while made < 3 && tries < 60 {
                tries += 1;
                let mut tried = later.clone();
                let (next, _) = random_line(&mut dice, &mut tried, seats);
                let next_name = match &tried.lines()[next as usize].what {
                    What::Event(e) => e.name.as_str(),
                    _ => "",
                };
                if next_name == "next_turn" || next_name == "out" {
                    continue;
                }
                if touches_player_or_turn && tried.state().players != later.state().players {
                    continue;
                }
                let next_moved = moved(&tried, next);
                let tried_cards = by_card(&tried);
                // Keep later lines away from related cards and any cards linked to them.
                let links_related = next_moved.iter().any(|c| {
                    tried_cards.get(c).is_some_and(|o| {
                        o.links
                            .iter()
                            .any(|l| matches!(l.to, Target::Object(to) if related.contains(&to)))
                    })
                });
                // Nor may one leave the undoer unable to tell which card is which.
                let lost = lost(&tried, next);
                let mut blinded = lost.iter().filter(|(who, _)| *who == seat);
                let followed = blinded.all(|(_, cards)| cards.is_disjoint(&related));
                let clean = followed
                    && !links_related
                    && next_moved.iter().all(|c| !related.contains(c))
                    && tried_cards
                        .iter()
                        .filter(|(c, _)| related.contains(c))
                        .all(|(c, o)| {
                            let old = by_card(&later);
                            let strip = |o: &Object| {
                                let mut o = o.clone();
                                o.place = 0;
                                o
                            };
                            old.get(c).map(strip) == Some(strip(o))
                        });
                if clean {
                    later = tried;
                    made += 1;
                }
            }
            let stood = by_card(&later);
            let stood_players = later.state().players.clone();
            let knew = knowers(&later);
            let known_before = knowers(&{
                let mut t = table.clone();
                undo(&mut t, seat, line, None);
                t
            });
            undo(&mut later, seat, line, None);
            let now = by_card(&later);
            let all: BTreeSet<_> = now
                .keys()
                .chain(stood.keys())
                .chain(before.keys())
                .collect();
            for card in all {
                let (b, a, s) = (before.get(card), after.get(card), stood.get(card));
                let zone = |o: Option<&Object>| o.map(|o| o.zone);
                let expected = if zone(b) != zone(a) {
                    b.cloned()
                } else {
                    s.cloned().map(|mut o| {
                        let (Some(b), Some(a)) = (b, a) else {
                            return o;
                        };
                        if b.controller != a.controller {
                            o.controller = b.controller;
                        }
                        if b.tapped != a.tapped {
                            o.tapped = b.tapped;
                        }
                        if b.seen != a.seen {
                            o.seen = b.seen.clone();
                        }
                        if b.damage != a.damage {
                            o.damage = b.damage;
                        }
                        if b.counters != a.counters {
                            o.counters = b.counters.clone();
                        }
                        if b.links != a.links {
                            o.links = b.links.clone();
                        }
                        if b.facts != a.facts || b.looks != a.looks {
                            o.facts = b.facts.clone();
                            o.looks = b.looks.clone();
                        }
                        o
                    })
                };
                // A board arranged since gives a place to a card that had none.
                let free = [b, s]
                    .iter()
                    .any(|o| o.is_none_or(|o| !o.facts.contains_key(POSITION)));
                assert_card(now.get(card), expected.as_ref(), free, &what);
            }
            if touches_player_or_turn {
                assert_eq!(later.state().players, before_players, "{what}");
                assert_eq!(later.state().moment, before_moment, "{what}");
            } else {
                assert_eq!(later.state().players, stood_players, "{what}");
            }
            // The cards the line did not move lie in the order they did.
            let others = |s: &BTreeMap<ObjectId, Object>, zone, seat| {
                let mut pile: Vec<_> = s
                    .iter()
                    .filter(|(c, o)| !related.contains(c) && o.zone == zone && o.controller == seat)
                    .map(|(c, o)| (o.place, *c))
                    .collect();
                pile.sort_unstable();
                pile.into_iter().map(|(_, c)| c).collect::<Vec<_>>()
            };
            for zone in ZONES {
                for s in 0..seats {
                    assert_eq!(others(&now, zone, s), others(&stood, zone, s), "{what}");
                    drop(pile(&later, zone, s));
                }
            }
            // Nobody has forgotten a card, and putting it back showed nobody a new one.
            if event_name != "out" {
                for (card, known) in knowers(&later) {
                    let mut expected = knew.get(&card).cloned();
                    if group.contains(&card) {
                        let had = [expected, known_before.get(&card).cloned()];
                        expected = had.into_iter().flatten().reduce(|a, b| union(&a, &b));
                    }
                    assert_eq!(Some(known), expected, "{what}");
                }
            }
        }
        let _ = record::check(table.lines()).unwrap();
    }
}

#[test]
fn the_slip_to_the_bottom_of_a_library_is_put_back_after_a_draw() {
    let mut start = game(2);
    for name in ["c1", "c2", "c3", "c4"] {
        add(&mut start, 0, Library, name, "Land");
    }
    let slip = add(&mut start, 0, Hand, "slip", "Land");
    let mut table = Table::new(start, 1).unwrap();
    let bottom = To {
        place: Place::Bottom,
        ..to(0, Library)
    };
    act(&mut table, 0, cards(&[slip], bottom));
    act(&mut table, 0, top(0, 1, to(0, Hand)));
    undo(&mut table, 0, 1, None);
    assert_eq!(pile(&table, Library, 0), ["c1", "c2", "c3"]);
    // It was alone in the hand, with nothing to lie on.
    assert_eq!(pile(&table, Hand, 0), ["slip", "c4"]);
}

#[test]
fn a_card_returns_between_its_neighbours_and_nobody_forgets_it() {
    let mut start = game(2);
    for name in ["a", "b", "c", "d"] {
        add(&mut start, 0, Library, name, "Land");
    }
    let mut table = Table::new(start, 1).unwrap();
    act(&mut table, 0, top(0, 2, to(0, Hand)));
    let c = find(&table, "c").0;
    act(&mut table, 0, cards(&[c], to(0, Graveyard)));
    // Line 1 drew d and c; c has since left the hand, d has not.
    let d = find(&table, "d").0;
    undo(&mut table, 0, 1, Some(vec![d]));
    assert_eq!(pile(&table, Library, 0), ["a", "b", "d"]);
    assert_eq!(table.undo(0, 1, None), Err(Refusal::MovedAgain));
    // With c back in hand, undoing the line undoes the rest.
    undo(&mut table, 0, 2, None);
    undo(&mut table, 0, 1, None);
    assert_eq!(pile(&table, Library, 0), ["a", "b", "c", "d"]);
    assert_eq!(table.undo(0, 1, None), Err(Refusal::AlreadyUndone));
    let c = find(&table, "c").1;
    assert_eq!((&c.seen, &c.card_known), (&only(&[]), &Known::All));
    let d = find(&table, "d").1;
    assert_eq!((&d.seen, &d.card_known), (&only(&[]), &only(&[0])));
}

#[test]
fn one_card_of_two_and_attachments_tie_again_in_either_order() {
    for first in ["Bear", "Sword"] {
        let mut start = game(2);
        let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
        let sword = add(&mut start, 0, Battlefield, "Sword", "Artifact");
        tie(&mut start, sword, "attached_to", bear);
        let mut table = Table::new(start, 1).unwrap();
        act(&mut table, 0, cards(&[bear, sword], to(0, Graveyard)));

        let (id, _) = find(&table, first);
        undo(&mut table, 0, 1, Some(vec![id]));
        let second = if first == "Bear" { "Sword" } else { "Bear" };
        assert_eq!(pile(&table, Graveyard, 0), [second]);
        let links = &find(&table, "Sword").1.links;
        assert!(links.iter().all(|l| l.name == "was"), "{links:?}");

        let (id, _) = find(&table, second);
        undo(&mut table, 0, 1, Some(vec![id]));
        let bear = find(&table, "Bear").0;
        let links = &find(&table, "Sword").1.links;
        let tied = Link {
            name: "attached_to".into(),
            to: Target::Object(bear),
        };
        assert!(links.contains(&tied), "{first} first: {links:?}");
    }
}

#[test]
fn a_card_returns_though_its_attachment_has_gone_and_a_token_comes_back() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let sword = add(&mut start, 0, Battlefield, "Sword", "Artifact");
    let treasure = token(&mut start, 0, "Treasure");
    tie(&mut start, sword, "attached_to", bear);
    let mut table = Table::new(start, 1).unwrap();
    act(&mut table, 0, cards(&[bear], to(0, Exile)));
    act(&mut table, 0, cards(&[sword], to(0, Hand)));
    undo(&mut table, 0, 1, None);
    assert_eq!(pile(&table, Battlefield, 0), ["Bear", "Treasure"]);
    assert_eq!(pile(&table, Hand, 0), ["Sword"]);

    act(&mut table, 0, cards(&[treasure], to(0, Graveyard)));
    let line = table.lines().len() as u64 - 1;
    undo(&mut table, 0, line, None);
    assert_eq!(pile(&table, Battlefield, 0), ["Bear", "Treasure"]);
}

#[test]
fn only_the_same_thing_changing_again_is_in_the_way() {
    let mut start = game(2);
    let id = add(&mut start, 0, Hand, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    let tapped = || To {
        tapped: true,
        ..to(0, Battlefield)
    };
    act(&mut table, 0, cards(&[id], to(0, Battlefield))); // 1, play
    let bear = find(&table, "Bear").0;
    assert_eq!(table.last_on(1, bear), Ok(Some(1)));
    act(&mut table, 0, cards(&[bear], tapped())); // 2, tap
    assert_eq!(table.last_on(1, bear), Ok(Some(2)));
    // Played and tapped since: the play can still be put back.
    assert_eq!(table.can_undo(0, 1, None), Ok(()));
    undo(&mut table, 0, 2, None);
    assert!(!table.state().objects[&bear].tapped);
    assert_eq!(table.last_on(0, bear), Ok(Some(1)), "further back");
    // The undo put back, the tap stands again.
    undo(&mut table, 0, 3, None);
    assert!(table.state().objects[&bear].tapped);
    assert_eq!(table.last_on(0, bear), Ok(Some(2)));

    act(&mut table, 0, cards(&[bear], to(1, Battlefield))); // 5, steal
    act(&mut table, 0, cards(&[bear], to(0, Battlefield))); // 6, home
    assert_eq!(table.can_undo(0, 5, None), Err(Refusal::MovedAgain));
    assert_eq!(table.can_undo(0, 2, None), Ok(()), "still tapped");
    act(&mut table, 0, cards(&[bear], to(0, Graveyard))); // 7
    assert_eq!(table.can_undo(0, 2, None), Err(Refusal::MovedAgain));
    assert_eq!(table.can_undo(0, 0, None), Err(Refusal::NoSuchLine));
    assert_eq!(table.can_undo(0, 99, None), Err(Refusal::NoSuchLine));
}

#[test]
fn a_change_made_again_is_in_the_way() {
    let mut start = game(2);
    let id = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    act(
        &mut table,
        0,
        cards(&[id], spot(0, [0.2, 0.2], &[])), // 1
    );
    act(&mut table, 0, cards(&[id], spot(0, [0.8, 0.8], &[]))); // 2
    assert_eq!(table.undo(0, 1, None), Err(Refusal::ChangedAgain));
    undo(&mut table, 0, 2, None);
    assert_eq!(at(&table, id), Some([0.2, 0.2]));
    undo(&mut table, 0, 1, None);
    assert_eq!(at(&table, id), None);
}

#[test]
fn a_refusal_hints_at_no_card_the_seat_does_not_know() {
    let mut start = game(2);
    add(&mut start, 0, Library, "Secret", "Creature");
    let mine = add(&mut start, 1, Hand, "Mine", "Creature");
    let open = add(&mut start, 0, Battlefield, "Open", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    act(&mut table, 0, top(0, 1, to(0, Hand))); // 1, the draw
    let drawn = find(&table, "Secret").0;
    let ask = |table: &Table, only| table.can_undo(1, 1, only);
    assert_eq!(ask(&table, None), Err(Refusal::NotYours));
    assert_eq!(ask(&table, Some(vec![drawn])), Err(Refusal::NoSuchCard));
    assert_eq!(ask(&table, Some(vec![open])), Err(Refusal::NotYours));
    assert_eq!(ask(&table, Some(vec![mine])), Err(Refusal::NotYours));
    assert_eq!(table.last_on(1, drawn), Err(Refusal::NoSuchCard));

    act(&mut table, 0, cards(&[drawn], to(0, Battlefield)));
    let played = find(&table, "Secret").0;
    assert_eq!(ask(&table, None), Err(Refusal::NotYours));
    assert_eq!(ask(&table, Some(vec![played])), Err(Refusal::NotYours));
    assert_eq!(ask(&table, Some(vec![open])), Err(Refusal::NotYours));
    assert_eq!(table.undo(1, 1, None), Err(Refusal::NotYours));
    assert_eq!(table.last_on(1, played), Ok(Some(2)));
    // The play was seen by all, so any seat may put it back; the line says who.
    let lines = table.undo(1, 2, None).unwrap();
    let What::Event(event) = &lines[0].what else {
        panic!("{lines:?}");
    };
    assert_eq!((event.name.as_str(), event.by()), ("undo", Some(1)));
    // The ids of the cards moved go to no seat.
    for seat in 0..2 {
        assert!(!record::known(&event.facts, seat).contains_key("moved"));
    }
}

fn event(table: &Table, line: u64) -> &record::Event {
    let What::Event(event) = &table.lines()[line as usize].what else {
        panic!("line {line}");
    };
    event
}

/// A game to search: no id, card name or player name in it can be mistaken for another.
fn searched_game(seats: Seat) -> State {
    let mut state = full_game(seats);
    for (seat, name) in [(0, "Ann"), (1, "Bo"), (2, "Cy"), (3, "Dee")] {
        if let Some(player) = state.players.get_mut(&seat) {
            player.name = name.into();
        }
    }
    let far = |id: ObjectId| id + 100_000;
    state.objects = std::mem::take(&mut state.objects)
        .into_iter()
        .map(|(id, mut o)| {
            for link in &mut o.links {
                if let Target::Object(to) = &mut link.to {
                    *to = far(*to);
                }
            }
            if o.kind == "card" {
                o.looks.name = format!("<{id}>");
                let name = o.looks.name.clone();
                let art = serde_json::json!({ "art": name });
                for (fact, value) in [("pictures", art), ("makes", serde_json::json!([name]))] {
                    let known = Known::All;
                    o.facts.insert(fact.into(), Fact { value, known });
                }
                o.card = Some(Card {
                    id: name.clone(),
                    name,
                });
            }
            (far(id), o)
        })
        .collect();
    state
}

/// Searches what `seat` was told about a line for cards it does not know, by name, and for any
/// number that is not a count of cards, as an id or a place in a library would be. A line about a
/// number, such as a life total, may say it; there only a number as big as an id is looked for.
fn search(table: &Table, seat: Seat, line: u64, told: &str) -> Result<(), String> {
    let after = State::at(table.lines(), line + 1).unwrap();
    // Nothing is before the first state of a game with a header.
    let before = State::at(table.lines(), line).unwrap_or_else(|| after.clone());
    let known: BTreeSet<&str> = [&before, &after]
        .into_iter()
        .flat_map(|state| state.objects.values())
        .filter(|o| sees(&o.seen, seat) && sees(&o.card_known, seat))
        .map(Object::name)
        .collect();
    // Everyone was told these commanders' names as the game began, wherever the cards are now.
    let commanders = after.facts.get(table::player::COMMANDERS);
    let commanders = commanders.and_then(|f| f.value.as_object());
    let commanders = commanders.into_iter().flat_map(|all| all.values());
    let commanders = commanders.filter_map(|c| c["name"].as_str());
    let known: BTreeSet<&str> = known.into_iter().chain(commanders).collect();
    let mut rest = told.to_string();
    // The line that `search` is asked about may be the whole state after a new turn.
    let numbers = match &table.lines()[line as usize].what {
        What::Event(event) => !matches!(
            event.name.as_str(),
            "move"
                | "send"
                | "look"
                | "reveal"
                | "stop"
                | "show"
                | "shuffle"
                | "mulligan"
                | "undo"
                | "first_player"
        ),
        _ => false,
    };
    let all = before.objects.values().chain(after.objects.values());
    for name in all.map(Object::name).filter(|name| name.starts_with('<')) {
        if rest.contains(name) && !known.contains(name) {
            return Err(format!("line {line}: seat {seat} is told {name}: {told}"));
        }
        rest = rest.replace(name, "");
    }
    let words: Vec<_> = rest.split_whitespace().collect();
    for (i, word) in words.iter().enumerate() {
        let next = words.get(i + 1).copied().unwrap_or_default();
        let count = word
            .parse::<usize>()
            .is_ok_and(|n| n <= after.objects.len());
        let digits = word.split(|c: char| !c.is_ascii_digit());
        let id = digits
            .filter_map(|n| n.parse::<u64>().ok())
            .any(|n| n >= 100_000);
        let allowed = numbers && !id || count && next.starts_with("cards");
        if word.contains(|c: char| c.is_ascii_digit()) && !allowed {
            return Err(format!("line {line}: seat {seat} is told {word}: {told}"));
        }
    }
    Ok(())
}

/// Every seat gets the picture and mana of exactly the cards it may know.
fn pictured(table: &Table) {
    for &seat in table.state().players.keys() {
        for o in table.state().seen_by(seat).objects.values() {
            let mut facts = o.facts.iter();
            let told: BTreeSet<_> = facts
                .by_ref()
                .filter(|(name, _)| ["pictures", "makes"].contains(&name.as_str()))
                .map(|(_, fact)| fact.value.to_string())
                .collect();
            match &o.card {
                Some(card) if card.name.starts_with('<') => {
                    let art = format!(r#"{{"art":"{}"}}"#, card.name);
                    let makes = format!(r#"["{}"]"#, card.name);
                    assert_eq!(told, [art, makes].into(), "seat {seat}: {o:?}");
                }
                // Of what is no card, only the deck's token and its copies have a picture.
                _ => assert!(
                    told.iter().all(|t| t == r#"{"art":"clue","image":"clue"}"#),
                    "seat {seat}: {o:?}"
                ),
            }
        }
    }
}

#[test]
fn random_games_with_every_action_tell_no_seat_a_card_it_does_not_know() {
    let every = [
        "move",
        "send",
        "look",
        "reveal",
        "stop",
        "show",
        "shuffle",
        "mulligan",
        "undo",
        "tap",
        "untap",
        "counter",
        "mark",
        "unmark",
        "note",
        "set_pt",
        "boost",
        "damage",
        "turn_over",
        "face_down",
        "face_up",
        "control",
        "attach",
        "detach",
        "attack",
        "block",
        "unblock",
        "withdraw",
        "end_combat",
        "point",
        "token",
        "copy",
        "ability",
        "copy_spell",
        "emblem",
        "life",
        "player_counter",
        "monarch",
        "tempt",
        "commander_damage",
        "commander_tax",
        "out",
        "next_turn",
        "rename",
        "die_roll",
        "coin_flip",
        "random_card",
        "slide",
        "tidy",
        "opening_roll",
        "first_player",
        "keep",
    ];
    let every: Vec<&str> = every
        .into_iter()
        .chain(["show to one", "show to all", "search"])
        .collect();
    let mut happened = BTreeSet::new();
    // Six games, and then as many more as it takes for every kind of line to have happened.
    for game_number in 0..24 {
        let missing = |name: &&str| !happened.contains(*name);
        if game_number >= 6 && !every.iter().any(missing) {
            break;
        }
        let seats = 2 + (game_number % 3) as Seat;
        let mut dice = Dice(7000 + game_number);
        let mut start = searched_game(seats);
        // Half the games start as a real one does, with the dice and no hand yet.
        let mut table = if game_number < 3 {
            start.objects.retain(|_, o| o.zone != Hand);
            let table = Table::open(header(), start, game_number).unwrap();
            for line in 2..table.lines().len() as u64 {
                happened.insert("opening_roll".to_string());
                for s in 0..seats {
                    search(&table, s, line, &table.text_for(s, line).unwrap()).unwrap();
                }
            }
            table
        } else {
            Table::new(start, game_number).unwrap()
        };
        while table.lines().len() < 200 {
            let last = table.lines().len() as u64 - 1;
            let (seat, action) = if last > 0 && dice.chance(8) {
                let line = 1 + dice.under(last as usize) as u64;
                let line = if dice.chance(2) { last } else { line };
                let only = None;
                // The whole state that follows a new turn is nobody's line.
                match &table.lines()[line as usize].what {
                    What::Event(event) => {
                        let by = event.by().unwrap();
                        (by, Action::Undo(table::Undo { line, only }))
                    }
                    _ => random_action(&mut dice, table.state(), seats),
                }
            } else {
                random_action(&mut dice, table.state(), seats)
            };
            // A send of cards from another's library.
            let searches = match &action {
                Action::Send(send) => send.cards.iter().any(|(id, _)| {
                    table
                        .state()
                        .objects
                        .get(id)
                        .is_some_and(|o| o.owner != seat)
                }),
                _ => false,
            };
            let lines = match table.act(seat, action) {
                Ok(lines) => lines,
                Err(why) => {
                    let why = why.to_string();
                    assert!(!why.contains(['<', '0', '1']), "{why}");
                    continue;
                }
            };
            for line in lines {
                let What::Event(what) = &line.what else {
                    continue;
                };
                happened.insert(what.name.clone());
                if what.name == "show" {
                    let to = if what.to.is_empty() { "all" } else { "one" };
                    happened.insert(format!("show to {to}"));
                }
                if searches {
                    happened.insert("search".into());
                }
                record::leaks(table.state()).unwrap();
                rebuilds(&table);
                pictured(&table);
                for s in 0..seats {
                    let told = table.text_for(s, line.seq).unwrap();
                    search(&table, s, line.seq, &told).unwrap();
                    if let Some(pointed) = table.pointed_for(s, line.seq) {
                        let view = table.state().seen_by(s);
                        assert!(view.objects.contains_key(&pointed.from));
                        if let Target::Object(at) = pointed.to {
                            assert!(view.objects.contains_key(&at));
                        }
                    }
                    if let Some(shown) = table.shown_for(s, line.seq) {
                        assert_ne!(shown.by, s);
                        let view = table.state().seen_by(s);
                        for id in shown.cards {
                            assert!(view.objects.contains_key(&id));
                        }
                    }
                    let other = 1 + dice.under(line.seq as usize) as u64;
                    if let Err(why) = table.can_undo(s, other, None) {
                        search(&table, s, other, &why.to_string()).unwrap();
                    }
                }
            }
        }
    }

    for name in every {
        assert!(happened.contains(name), "no {name}: {happened:?}");
    }
}

#[test]
fn the_search_finds_a_card_leaked_on_purpose() {
    let mut table = Table::new(searched_game(2), 1).unwrap();
    act(&mut table, 0, top(0, 1, to(0, Hand)));
    let theirs = table.text_for(0, 1).unwrap();
    assert!(theirs.contains('<'), "{theirs}");
    search(&table, 0, 1, &theirs).unwrap();
    assert!(search(&table, 1, 1, &theirs).is_err());
    let id = table.state().objects.keys().next_back().unwrap();
    assert!(search(&table, 1, 1, &format!("card {id}")).is_err());
}

/// Seat 0 with a library, from the bottom up, and a hand of two.
fn hidden_game() -> (Table, Vec<ObjectId>, [ObjectId; 2]) {
    let mut start = game(3);
    let library = ["e", "d", "c", "b", "a"].map(|n| add(&mut start, 0, Library, n, "Land"));
    let hand = ["x", "y"].map(|n| add(&mut start, 0, Hand, n, "Land"));
    (Table::new(start, 5).unwrap(), library.to_vec(), hand)
}

fn show(what: Shown, to: Option<Seat>) -> Action {
    Action::Show(Show { what, to })
}

fn look(count: u32) -> Action {
    Action::Look(Look { count: Some(count) })
}

fn send(cards: &[(ObjectId, Dest)]) -> Action {
    let cards = cards.to_vec();
    Action::Send(Send { cards })
}

/// All that a seat can learn from the table.
fn learnt(table: &Table, seat: Seat) -> (record::View, Vec<String>) {
    let mut told = Vec::new();
    let seen = table.state().seen_by(seat);
    for line in 1..table.lines().len() as u64 {
        told.extend(table.text_for(seat, line));
        told.push(format!("{:?}", table.can_undo(seat, line, None)));
        for id in seen.objects.keys() {
            let can = table.can_undo(seat, line, Some(vec![*id]));
            told.push(format!("{id}: {can:?}"));
        }
    }
    for id in seen.objects.keys() {
        told.push(format!("{id}: {:?}", table.last_on(seat, *id)));
    }
    (seen, told)
}

#[test]
fn a_seat_shown_a_hand_cannot_tell_which_card_left_it() {
    for (zone, place) in [
        (Library, Place::Top),
        (Library, Place::Bottom),
        (Hand, Place::Bottom),
    ] {
        let told: Vec<_> = [0, 1]
            .map(|which| {
                let (mut table, _, hand) = hidden_game();
                act(&mut table, 0, show(Shown::Hand, Some(1)));
                let into = To {
                    place: place.clone(),
                    ..to(0, zone)
                };
                act(&mut table, 0, cards(&[hand[which]], into));
                assert!(table.state().seen_by(1).objects.is_empty());
                record::leaks(table.state()).unwrap();
                learnt(&table, 1)
            })
            .into();
        assert_eq!(told[0], told[1], "{zone:?} {place:?}");
    }
}

#[test]
fn a_seat_shown_a_library_cannot_tell_how_its_owner_rearranged_it() {
    for dest in [Dest::Top, Dest::Bottom, Dest::Hand] {
        let told: Vec<_> = [0, 1, 2]
            .map(|which| {
                let (mut table, library, _) = hidden_game();
                act(&mut table, 0, show(Shown::Library, Some(1)));
                act(&mut table, 0, look(3));
                let top = library[library.len() - 1 - which];
                act(&mut table, 0, send(&[(top, dest)]));
                // The two cards it was not looking at are still known.
                assert_eq!(table.state().seen_by(1).objects.len(), 2);
                learnt(&table, 1)
            })
            .into();
        assert_eq!(told[0], told[1], "{dest:?}");
        assert_eq!(told[0], told[2], "{dest:?}");
    }
}

#[test]
fn a_card_seen_to_be_picked_and_kept_apart_is_followed() {
    let (mut table, library, _) = hidden_game();
    act(&mut table, 0, show(Shown::Library, Some(1)));
    // Seat 1 takes `b` to the graveyard, where all can see which it was.
    act(&mut table, 1, send(&[(library[3], Dest::Graveyard)]));
    assert_eq!(table.state().seen_by(1).objects.len(), 5);
    assert_eq!(
        table.text_for(2, 2).unwrap(),
        "p1 moved b to p0's graveyard"
    );
}

#[test]
fn looking_shows_the_looker_and_sending_keeps_the_order_named() {
    let (mut table, l, _) = hidden_game();
    assert_eq!(table.act(0, look(6)), Err(Refusal::NotThatMany));
    act(&mut table, 0, look(4));
    assert_eq!(
        table.text_for(0, 1).unwrap(),
        "You looked at the top 4 cards of your library: a, b, c and d"
    );
    assert_eq!(
        table.text_for(1, 1).unwrap(),
        "p0 looked at the top 4 cards of their library"
    );
    assert_eq!(table.state().seen_by(0).objects.len(), 4 + 2);
    assert!(table.state().seen_by(1).objects.is_empty());
    assert_eq!(table.can_undo(0, 1, None), Err(Refusal::NothingMoved));

    let [d, c, b, a] = [l[1], l[2], l[3], l[4]];
    let sent = [
        (c, Dest::Top),
        (a, Dest::Top),
        (d, Dest::Bottom),
        (b, Dest::Bottom),
    ];
    act(&mut table, 0, send(&sent));
    assert_eq!(pile(&table, Library, 0), ["b", "d", "e", "a", "c"]);
    assert_eq!(
        table.text_for(1, 2).unwrap(),
        "p0 moved 2 cards to the top of their library, and 2 cards to the bottom of their library"
    );
    undo(&mut table, 0, 2, None);
    assert_eq!(pile(&table, Library, 0), ["e", "d", "c", "b", "a"]);
    assert_eq!(table.state().seen_by(0).objects.len(), 4 + 2);

    let refused = [
        (0, send(&[(999, Dest::Hand)]), Refusal::NoSuchCard),
        (1, send(&[(a, Dest::Hand)]), Refusal::NoSuchCard),
        (
            0,
            send(&[(a, Dest::Hand), (a, Dest::Top)]),
            Refusal::NamedTwice,
        ),
    ];
    for (seat, action, why) in refused {
        assert_eq!(table.act(seat, action), Err(why));
    }
}

#[test]
fn reveal_until_stopped_and_put_it_back() {
    for last in [Last::Battlefield, Last::Stack, Last::Hand, Last::Rest] {
        let (mut table, _, _) = hidden_game();
        assert_eq!(
            table.act(0, Action::Stop(last)),
            Err(Refusal::NothingRevealed)
        );
        for _ in 0..3 {
            act(&mut table, 0, Action::Reveal);
        }
        assert_eq!(table.text_for(2, 3).unwrap(), "p0 revealed c");
        assert_eq!(table.state().seen_by(2).objects.len(), 3);
        assert_eq!(table.can_undo(0, 3, None), Err(Refusal::NothingMoved));
        let before = table.state().clone();
        act(&mut table, 0, Action::Stop(last));
        let mut bottom = pile(&table, Library, 0);
        let kept = usize::from(last != Last::Rest);
        bottom.truncate(3 - kept);
        bottom.sort();
        assert_eq!(bottom, ["a", "b", "c"][..3 - kept], "{last:?}");
        if last == Last::Stack {
            assert_eq!(pile(&table, Stack, 0), ["c"]);
        }
        // Only a card kept where all see it is still seen.
        let seen = usize::from(matches!(last, Last::Battlefield | Last::Stack));
        assert_eq!(table.state().seen_by(2).objects.len(), seen, "{last:?}");

        undo(&mut table, 0, 4, None);
        assert_eq!(pile(&table, Library, 0), ["e", "d", "c", "b", "a"]);
        assert_eq!(table.state().seen_by(2).objects.len(), 3);
        // Turned over still, so the next is the one under them.
        act(&mut table, 0, Action::Reveal);
        let text = table.text_for(1, table.lines().len() as u64 - 1);
        assert_eq!(text.unwrap(), "p0 revealed d");
        assert_eq!(before.objects.len(), table.state().objects.len());
    }
}

#[test]
fn only_your_own_is_shown_and_only_to_those_named() {
    let (mut table, library, hand) = hidden_game();
    let refused = [
        (
            1,
            show(Shown::Cards(vec![hand[0]]), None),
            Refusal::NoSuchCard,
        ),
        (
            0,
            show(Shown::Cards(vec![library[0]]), None),
            Refusal::NoSuchCard,
        ),
        (0, show(Shown::Hand, Some(3)), Refusal::NoSuchSeat),
    ];
    for (seat, action, why) in refused {
        assert_eq!(table.act(seat, action), Err(why));
    }
    act(&mut table, 0, show(Shown::Library, Some(1)));
    assert_eq!(table.state().seen_by(1).objects.len(), 5);
    assert_eq!(table.state().seen_by(0).objects.len(), 2, "not its owner");
    assert!(table.state().seen_by(2).objects.is_empty());
    assert_eq!(table.shown_for(0, 1), None);
    assert_eq!(
        table.shown_for(1, 1),
        Some(CardShow {
            by: 0,
            kind: ShowKind::Library,
            cards: library.clone(),
        })
    );
    assert_eq!(table.shown_for(2, 1), None);
    assert_eq!(
        table.text_for(2, 1).unwrap(),
        "p0 showed their library to p1"
    );
    // What another showed you is not yours to show on.
    assert_eq!(
        table.act(1, show(Shown::Cards(vec![library[0]]), None)),
        Err(Refusal::NotYourCard)
    );

    act(&mut table, 0, show(Shown::Cards(vec![hand[0]]), None));
    assert_eq!(table.shown_for(0, 2), None);
    for seat in [1, 2] {
        assert_eq!(
            table.shown_for(seat, 2),
            Some(CardShow {
                by: 0,
                kind: ShowKind::Cards,
                cards: vec![hand[0]],
            })
        );
    }
    assert_eq!(
        table.text_for(2, 2).unwrap(),
        "p0 showed a card to everyone: x"
    );
    assert_eq!(table.state().seen_by(2).objects.len(), 1);
    assert_eq!(table.can_undo(0, 2, None), Err(Refusal::NothingMoved));

    // Seat 0 puts a card face down on seat 1's board, and may show which it is.
    let down = To {
        face_down: true,
        ..to(1, Battlefield)
    };
    act(&mut table, 0, cards(&[hand[1]], down));
    let (&id, _) = table
        .state()
        .objects
        .iter()
        .find(|(_, o)| o.zone == Battlefield)
        .unwrap();
    assert_eq!(
        table.act(1, show(Shown::Cards(vec![id]), None)),
        Err(Refusal::NotYourCard)
    );
    act(&mut table, 0, show(Shown::Cards(vec![id]), Some(2)));
    let view = table.state().seen_by(2);
    assert_eq!(view.objects[&id].card.as_ref().unwrap().name, "y");
    assert!(view.objects[&id].facts.contains_key("printed"));
    assert!(table.state().seen_by(1).objects[&id].card.is_none());
    record::leaks(table.state()).unwrap();
}

#[test]
fn a_shuffle_is_forgotten_by_all_and_repeats_with_its_seed() {
    let shuffled = |seed| {
        let mut start = game(3);
        for n in 0..20 {
            add(&mut start, 0, Library, &format!("card {n}"), "Land");
        }
        let mut table = Table::new(start, seed).unwrap();
        act(&mut table, 0, show(Shown::Library, None));
        // Any seat may.
        act(&mut table, 2, Action::Shuffle(0));
        for seat in 0..3 {
            assert!(table.state().seen_by(seat).objects.is_empty());
        }
        assert_eq!(table.text_for(0, 2).unwrap(), "p2 shuffled your library");
        assert_eq!(table.can_undo(2, 2, None), Err(Refusal::ShuffleStays));
        pile(&table, Library, 0)
    };
    assert_eq!(shuffled(9), shuffled(9));
    assert_ne!(shuffled(9), shuffled(10));
}

/// Two libraries of twenty, and nothing else.
fn libraries() -> State {
    libraries_of(2)
}

fn libraries_of(seats: u8) -> State {
    let mut start = game(seats);
    for seat in 0..Seat::from(seats) {
        for n in 0..20 {
            add(
                &mut start,
                seat,
                Library,
                &format!("card {seat}.{n}"),
                "Land",
            );
        }
    }
    start
}

fn header() -> record::Header {
    record::Header {
        version: record::VERSION,
        source: "test".into(),
        format: "commander".into(),
        facts: Default::default(),
    }
}

/// What the dice said: a list of `[seat, roll]` for each time they were rolled, and who won.
fn rolled(table: &Table) -> (Vec<Vec<(Seat, u32)>>, Seat) {
    let value = &table.state().facts["opening"].value;
    let rounds = serde_json::from_value(value["rounds"].clone()).unwrap();
    (rounds, table.chooser().unwrap())
}

#[test]
fn every_seat_rolls_and_those_tied_for_highest_roll_again() {
    let mut tied_seats = BTreeSet::new();
    for seats in [2, 4] {
        for seed in 0..200 {
            let mut start = game(seats);
            add(&mut start, 0, Library, "card", "Land");
            let table = Table::open(header(), start, seed).unwrap();
            let (rounds, winner) = rolled(&table);
            let mut rolling: Vec<Seat> = (0..seats).collect();
            for round in &rounds {
                let who: Vec<Seat> = round.iter().map(|(seat, _)| *seat).collect();
                assert_eq!(who, rolling, "seed {seed}");
                assert!(round.iter().all(|(_, n)| (1..=20).contains(n)));
                let best = round.iter().map(|(_, n)| *n).max().unwrap();
                rolling = round.iter().filter(|r| r.1 == best).map(|r| r.0).collect();
            }
            assert_eq!(rolling, [winner], "seed {seed}");
            if rounds.len() > 1 {
                tied_seats.insert(seats);
            }

            // A line for each die, which stays, and no card dealt.
            let dice = rounds.iter().map(Vec::len).sum::<usize>();
            assert_eq!(table.lines().len(), 2 + dice);
            let stays = table.marks().stays();
            for line in 2..2 + dice as u64 {
                assert!(stays.contains(&line));
                assert!(table.can_undo(winner, line, None).is_err());
                assert!(table.text_for(0, line).unwrap().contains("rolled"));
            }
            assert_eq!(table.state().moment.turn, 0);
            assert!(table.state().moment.active.is_none());
            assert_eq!(pile(&table, Library, 0).len(), 1);
            rebuilds(&table);
        }
    }
    assert_eq!(tied_seats, [2, 4].into(), "no tie was rolled");
}

#[test]
fn a_name_changes_and_is_put_back_while_the_choice_waits_and_after_it() {
    let mut table = Table::open(header(), libraries(), 1).unwrap();
    let before = table.state().players[&0].name.clone();
    let rename =
        |table: &mut Table, to: &str| table.act(0, Action::Rename(to.into())).unwrap()[0].seq;
    let undo = |line| Action::Undo(table::Undo { line, only: None });
    let first = rename(&mut table, "Annie");
    table.act(0, undo(first)).unwrap();
    assert_eq!(table.state().players[&0].name, before);

    let second = rename(&mut table, "Anouk");
    let winner = table.chooser().unwrap();
    table.act(winner, Action::First(0)).unwrap();
    table.act(1, undo(second)).unwrap();
    assert_eq!(table.state().players[&0].name, before);
    rebuilds(&table);
    record::check(table.lines()).unwrap();
}

#[test]
fn nothing_else_is_done_until_someone_goes_first_and_then_seven_are_dealt() {
    let dealt = |seed, first| {
        let mut table = Table::open(header(), libraries(), seed).unwrap();
        let before = table.lines().len();
        for action in [
            top(0, 1, to(0, Hand)),
            Action::Shuffle(0),
            Action::Mulligan,
            Action::NextTurn,
            Action::Look(Look { count: Some(1) }),
            Action::Player(PlayerChange::Out { seat: 0 }),
        ] {
            assert_eq!(table.act(0, action), Err(Refusal::ChooseFirst));
        }
        assert_eq!(table.act(0, Action::First(2)), Err(Refusal::NoSuchSeat));
        assert_eq!(table.lines().len(), before);

        let winner = table.chooser().unwrap();
        let line = table.act(winner, Action::First(first)).unwrap()[0].seq;
        rebuilds(&table);
        record::leaks(table.state()).unwrap();
        record::check(table.lines()).unwrap();
        assert_eq!(table.chooser(), None);
        assert!(!table.state().facts.contains_key("opening"));
        // The hands are looked at before anyone's turn.
        assert_eq!(table.state().moment.turn, 0);
        assert_eq!(table.state().moment.active, None);
        for seat in 0..2 {
            assert_eq!(pile(&table, Hand, seat).len(), 7);
            assert_eq!(pile(&table, Library, seat).len(), 13);
        }
        assert!(table.marks().stays().contains(&line));
        assert!(table.can_undo(winner, line, None).is_err());
        assert_eq!(
            table.act(winner, Action::First(first)),
            Err(Refusal::AlreadyChosen)
        );
        table
    };
    assert_eq!(dealt(3, 0).state(), dealt(3, 0).state());
    let mut hands = BTreeSet::new();
    for seed in 0..16 {
        let mut held: Vec<_> = dealt(seed, 1)
            .state()
            .zone(0, Hand)
            .map(Object::name)
            .map(str::to_string)
            .collect();
        held.sort();
        hands.insert(held);
    }
    assert!(hands.len() > 1);
}

#[test]
fn the_log_says_what_was_chosen_and_who_chose_for_whom() {
    let said = |seats: Seat, by: fn(Seat) -> Seat, first: fn(Seat) -> Seat| {
        let mut table = Table::open(header(), game(seats), 1).unwrap();
        let winner = table.chooser().unwrap();
        let (by, first) = (by(winner), first(winner));
        let line = table.act(by, Action::First(first)).unwrap()[0].seq;
        let told = table.text_for(by, line).unwrap();
        let other = table.text_for((by + 1) % seats, line).unwrap();
        (told, other, winner, by, first)
    };
    let own = |w| w;
    let next = |w: Seat| (w + 1) % 2;
    let (told, other, winner, ..) = said(2, own, own);
    assert_eq!(told, "You chose to play first");
    assert_eq!(other, format!("p{winner} chose to play first"));
    let (told, ..) = said(2, own, next);
    assert_eq!(told, "You chose to draw first");
    let (told, other, winner, by, _) = said(2, next, own);
    assert_eq!(
        told,
        format!("You chose for p{winner}: p{winner} plays first")
    );
    assert_eq!(other, format!("p{by} chose for you: you play first"));
    let (told, _, winner, ..) = said(2, next, next);
    assert_eq!(
        told,
        format!("You chose for p{winner}: p{winner} draws first")
    );

    let (told, other, winner, _, first) = said(4, own, |w| (w + 1) % 4);
    assert_eq!(told, format!("You chose p{first} to go first"));
    assert_eq!(other, format!("p{winner} chose you to go first"));
    let (told, ..) = said(4, own, own);
    assert_eq!(told, "You chose to go first");
    let (told, _, winner, _, first) = said(4, |w| (w + 1) % 4, |w| (w + 2) % 4);
    assert_eq!(
        told,
        format!("You chose for p{winner}: p{first} goes first")
    );
}

/// A table of `seats` whose winner has chosen `first`: the hands are dealt and none is kept.
fn dealt(seats: u8, first: Seat) -> Table {
    let mut table = Table::open(header(), libraries_of(seats), 5).unwrap();
    let winner = table.chooser().unwrap();
    table.act(winner, Action::First(first)).unwrap();
    table
}

fn hand(table: &Table, seat: Seat) -> Vec<String> {
    let mut held = pile(table, Hand, seat);
    held.sort();
    held
}

fn begun(table: &Table) -> Option<Seat> {
    let moment = &table.state().moment;
    assert_eq!(moment.turn == 1, moment.active.is_some());
    assert_eq!(
        moment.turn == 0,
        table.state().facts.contains_key("first_hands")
    );
    moment.active
}

fn kept(table: &Table) -> serde_json::Value {
    table.state().facts["first_hands"].value.clone()
}

fn out(seat: Seat) -> Action {
    Action::Player(PlayerChange::Out { seat })
}

fn put_back(line: u64) -> Action {
    Action::Undo(table::Undo { line, only: None })
}

#[test]
fn a_mulligan_deals_seven_anew_and_stays() {
    let mut table = dealt(2, 0);
    let held: Vec<_> = table
        .state()
        .objects
        .iter()
        .filter(|(_, o)| o.zone == Hand && o.owner == 0)
        .map(|(id, _)| *id)
        .collect();

    let line = table.act(0, Action::Mulligan).unwrap()[0].seq;
    rebuilds(&table);
    record::leaks(table.state()).unwrap();
    assert_eq!(pile(&table, Hand, 0).len(), 7);
    assert_eq!(pile(&table, Library, 0).len(), 13);
    assert!(
        held.iter()
            .all(|id| !table.state().objects.contains_key(id))
    );
    assert_eq!(table.state().seen_by(1).objects.len(), 7);
    assert_eq!(table.text_for(1, line).unwrap(), "p0 took a mulligan");
    assert!(table.moves_for(1, line).is_empty());
    assert!(table.marks().stays().contains(&line));
    // Not while the hands are kept, nor once the game has begun.
    assert_eq!(table.act(0, put_back(line)), Err(Refusal::ShuffleStays));
    table.act(0, Action::Keep).unwrap();
    table.act(1, Action::Keep).unwrap();
    assert_eq!(table.can_undo(0, line, None), Err(Refusal::ShuffleStays));
}

#[test]
fn turn_1_begins_when_the_last_player_keeps() {
    let mut table = dealt(2, 1);
    for action in [
        top(0, 1, to(0, Hand)),
        Action::Shuffle(0),
        Action::NextTurn,
        Action::Look(Look { count: Some(1) }),
        Action::Player(PlayerChange::Life { seat: 0, delta: -1 }),
    ] {
        assert_eq!(table.act(0, action), Err(Refusal::KeepFirst));
    }
    // A roll stays, and says so itself.
    assert_eq!(table.act(0, put_back(2)), Err(Refusal::NothingMoved));
    assert_eq!(table.act(0, Action::First(0)), Err(Refusal::AlreadyChosen));

    table.act(0, Action::Mulligan).unwrap();
    table.act(0, Action::Mulligan).unwrap();
    let first = table.act(0, Action::Keep).unwrap()[0].seq;
    assert_eq!(table.text_for(1, first).unwrap(), "p0 kept the hand");
    assert_eq!(table.text_for(0, first).unwrap(), "You kept the hand");
    assert!(table.marks().stays().contains(&first));
    assert_eq!(table.act(0, put_back(first)), Err(Refusal::NothingMoved));
    let lines = table.lines().len();
    assert_eq!(table.act(0, Action::Keep), Ok(Vec::new()));
    assert_eq!(table.lines().len(), lines);
    // A mulligan after keeping: the new hand is to be kept again.
    table.act(1, Action::Rename("Bo".into())).unwrap();
    table.act(0, Action::Mulligan).unwrap();
    table.act(1, Action::Keep).unwrap();
    assert_eq!(
        kept(&table),
        serde_json::json!({ "first": 1, "kept": [1], "mulligans": { "0": 3 } })
    );
    assert_eq!(begun(&table), None);
    for seat in 0..2 {
        assert!(
            table
                .state()
                .seen_by(seat)
                .facts
                .contains_key("first_hands")
        );
    }

    let added = table.act(0, Action::Keep).unwrap();
    // The whole state is written as turn 1 begins.
    assert!(matches!(added.last().unwrap().what, What::State(_)));
    assert_eq!(begun(&table), Some(1));
    assert_eq!(table.act(0, Action::Mulligan), Err(Refusal::GameBegun));
    assert_eq!(table.act(0, Action::Keep), Err(Refusal::GameBegun));
    assert!(table.can_undo(0, first, None).is_err());
    rebuilds(&table);
    record::check(table.lines()).unwrap();
}

#[test]
fn a_player_put_back_when_all_are_out_begins_the_game_if_they_had_kept() {
    let mut table = dealt(2, 0);
    table.act(1, Action::Keep).unwrap();
    table.act(1, out(0)).unwrap();
    assert_eq!(begun(&table), Some(1));

    let mut table = dealt(3, 0);
    table.act(1, Action::Keep).unwrap();
    let kept_one = table.act(0, out(1)).unwrap()[0].seq;
    table.act(0, out(0)).unwrap();
    table.act(0, out(2)).unwrap();
    assert_eq!(begun(&table), None);
    table.act(0, put_back(kept_one)).unwrap();
    assert_eq!(begun(&table), Some(1));
    rebuilds(&table);
}

#[test]
fn a_player_taken_out_holds_nobody_up_and_comes_back_to_the_same_hand() {
    let mut table = dealt(4, 2);
    table.act(0, Action::Keep).unwrap();
    table.act(2, Action::Mulligan).unwrap();
    table.act(2, Action::Keep).unwrap();
    let held = hand(&table, 2);
    let choice = kept(&table);

    // The one to go first is taken out, and the next still in goes first instead.
    let taken = table.act(0, out(2)).unwrap()[0].seq;
    assert_eq!(
        table.text_for(0, taken).unwrap(),
        "p2 is out of the game; p3 now goes first"
    );
    assert_eq!(
        table.text_for(3, taken).unwrap(),
        "p2 is out of the game; you now go first"
    );
    assert_eq!(table.act(2, Action::Keep), Err(Refusal::OutOfGame));
    assert_eq!(table.act(2, Action::Mulligan), Err(Refusal::OutOfGame));
    let back = table.act(0, put_back(taken)).unwrap()[0].seq;
    assert_eq!(hand(&table, 2), held);
    assert_eq!(kept(&table), choice);
    // That can be put back too, and again.
    let out_again = table.act(0, put_back(back)).unwrap()[0].seq;
    assert!(table.state().players[&2].out);
    table.act(0, put_back(out_again)).unwrap();
    assert_eq!(hand(&table, 2), held);
    assert_eq!(kept(&table), choice);

    table.act(0, out(2)).unwrap();
    table.act(1, Action::Keep).unwrap();
    assert_eq!(begun(&table), None);
    // The last one still choosing is taken out, so the game begins.
    let last = table.act(1, out(3)).unwrap();
    assert!(matches!(last.last().unwrap().what, What::State(_)));
    assert_eq!(begun(&table), Some(0));

    // Putting that back does not open the hands again.
    table.act(1, put_back(last[0].seq)).unwrap();
    assert_eq!(begun(&table), Some(0));
    assert!(!table.state().players[&3].out);
    assert_eq!(hand(&table, 3).len(), 7);
    rebuilds(&table);
    record::leaks(table.state()).unwrap();
    record::check(table.lines()).unwrap();
}
