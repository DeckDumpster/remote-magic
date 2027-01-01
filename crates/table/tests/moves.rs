//! Moving cards, as a caller of the crate sees it. Every table made here is also checked, line by
//! line, against what its lines rebuild.

use std::collections::{BTreeMap, BTreeSet};

use record::{
    Card, Known, Link, Looks, Object, ObjectId, Player, Seat, State, Target, What, ZoneKind,
};
use table::board::{self, FACE_DOWN, POSITION};
use table::{Action, Move, Place, Refusal, Source, Table, To};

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
        let made = Table::new(game(seats)).is_some();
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
            let mut table = Table::new(start).unwrap();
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
    let mut table = Table::new(start).unwrap();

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
    let mut table = Table::new(start).unwrap();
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
        let mut table = Table::new(start).unwrap();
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
    let mut table = Table::new(start).unwrap();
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
    let mut table = Table::new(start).unwrap();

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
    let mut table = Table::new(start).unwrap();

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
    let mut table = Table::new(start.clone()).unwrap();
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
    let mut table = Table::new(start).unwrap();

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
        let mut table = Table::new(start).unwrap();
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
    let mut table = Table::new(start).unwrap();
    act(&mut table, 0, cards(&ids, spot(0, [0.5, 0.5], &[])));
    assert_eq!(at(&table, ids[0]), Some([0.5, 0.5]));
    assert_eq!(at(&table, ids[1]), Some([0.5, 0.5]));
    assert_eq!(at(&table, ids[2]), Some([0.52, 0.52]));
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
    state
}

fn random_action(dice: &mut Dice, state: &State, seats: Seat) -> (Seat, Action) {
    let seat = dice.under(seats as usize) as Seat;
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
    };
    // Mostly what the seat can see, with now and then something it can't.
    let from = if dice.chance(3) {
        let seat = dice.under(seats as usize) as Seat;
        let count = dice.under(4) as u32;
        Source::Top { seat, count }
    } else {
        let sees = |o: &Object| match &o.seen {
            Known::All => true,
            Known::Only(who) => who.contains(&seat),
        };
        let all = dice.chance(20);
        let ids: Vec<_> = state
            .objects
            .iter()
            .filter(|(_, o)| all || sees(o))
            .collect();
        let mut picked = BTreeSet::new();
        for _ in 0..=dice.under(3) {
            if !ids.is_empty() {
                picked.insert(*ids[dice.under(ids.len())].0);
            }
        }
        Source::Cards(picked.into_iter().collect())
    };
    (seat, Action::Move(Move { from, to }))
}

#[test]
fn the_lines_rebuild_the_state_after_thousands_of_random_moves() {
    for seats in 2..=4 {
        let mut dice = Dice(seats as u64);
        let start = full_game(seats);
        let cards = start.objects.values().filter(|o| o.kind == "card").count();
        let mut table = Table::new(start.clone()).unwrap();
        let mut built = start;
        let mut done = 0;
        while done < 3000 {
            let (seat, action) = random_action(&mut dice, table.state(), seats);
            let before = table.state().clone();
            let Ok(lines) = table.act(seat, action) else {
                assert_eq!(table.state(), &before);
                continue;
            };
            done += 1;
            for line in lines {
                let What::Event(event) = line.what else {
                    panic!("{line:?}");
                };
                event.sets.iter().for_each(|s| built.apply(s));
            }
            assert_eq!(&built, table.state(), "move {done}");
            if done % 100 != 0 {
                continue;
            }
            rebuilds(&table);
            record::leaks(table.state()).unwrap();
            let state = table.state();
            let now = state.objects.values().filter(|o| o.kind == "card").count();
            assert_eq!(now, cards);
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
            }
        }
        rebuilds(&table);
    }
}
