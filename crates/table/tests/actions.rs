//! Tests for card changes, combat marks, new objects, player changes, turns and chance.

use std::collections::{BTreeMap, BTreeSet};

use record::{
    Card, Fact, Known, Looks, Object, ObjectId, Player, Seat, State, Target, What, ZoneKind,
};
use table::board::{self, FACE_DOWN, POSITION};
use table::cards::{self, BACK_FACE, DOES_NOT_UNTAP, FRESH, OTHER_FACE, PICTURES};
use table::{
    Action, CardChange, Chance, Change, Combat, Make, Move, Place, PlayerChange, Point, Refusal,
    Source, TOKENS, Table, To,
};

use ZoneKind::{Battlefield, Command, Exile, Graveyard, Hand, Library, Stack};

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
        state.players.insert(
            seat,
            Player {
                name: format!("p{seat}"),
                life: 40,
                out: false,
                counters: BTreeMap::new(),
                mana: BTreeMap::new(),
                facts: BTreeMap::new(),
            },
        );
    }
    state.moment.turn = 1;
    state.moment.active = Some(0);
    state
}

fn add(state: &mut State, owner: Seat, zone: ZoneKind, name: &str, kind: &str) -> ObjectId {
    let id = state.objects.keys().next_back().map_or(1, |id| id + 1);
    let place = state
        .objects
        .values()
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
            power: (kind == "Creature").then(|| "2".into()),
            toughness: (kind == "Creature").then(|| "2".into()),
            ..Looks::default()
        },
        card: Some(Card {
            id: format!("id:{name}"),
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

fn add_commander(state: &mut State, owner: Seat, zone: ZoneKind, name: &str) -> ObjectId {
    let id = add(state, owner, zone, name, "Creature");
    state.objects.get_mut(&id).unwrap().facts.insert(
        "commander".into(),
        Fact {
            value: true.into(),
            known: Known::All,
        },
    );
    id
}

fn add_dfc(
    state: &mut State,
    owner: Seat,
    zone: ZoneKind,
    front: &str,
    back: &str,
    front_pt: [&str; 2],
    back_pt: [&str; 2],
) -> ObjectId {
    let id = add(state, owner, zone, front, "Creature");
    let o = state.objects.get_mut(&id).unwrap();
    o.looks.power = Some(front_pt[0].into());
    o.looks.toughness = Some(front_pt[1].into());
    let back_looks = Looks {
        name: back.into(),
        types: vec!["Creature".into()],
        power: Some(back_pt[0].into()),
        toughness: Some(back_pt[1].into()),
        ..Looks::default()
    };
    let known = known_in(zone, owner);
    o.facts.insert(
        OTHER_FACE.into(),
        Fact {
            value: serde_json::to_value(back_looks).unwrap(),
            known,
        },
    );
    id
}

fn act(table: &mut Table, seat: Seat, action: Action) -> u64 {
    let added = table.act(seat, action).unwrap();
    assert!(!added.is_empty(), "expected at least one line");
    let end = table.lines().len() as u64;
    assert_eq!(State::at(table.lines(), end).as_ref(), Some(table.state()));
    record::leaks(table.state()).unwrap();
    added[0].seq
}

fn undo(table: &mut Table, seat: Seat, line: u64, only: Option<Vec<ObjectId>>) {
    assert_eq!(table.can_undo(seat, line, only.clone()), Ok(()));
    table.undo(seat, line, only).unwrap();
    let end = table.lines().len() as u64;
    assert_eq!(State::at(table.lines(), end).as_ref(), Some(table.state()));
    record::leaks(table.state()).unwrap();
}

fn change(ids: &[ObjectId], c: Change) -> Action {
    Action::Card(CardChange {
        cards: ids.to_vec(),
        change: c,
    })
}

fn move_cards(ids: &[ObjectId], seat: Seat, zone: ZoneKind) -> Action {
    Action::Move(Move {
        from: Source::Cards(ids.to_vec()),
        to: To {
            seat,
            zone,
            place: Place::Top,
            tapped: false,
            face_down: false,
            other: false,
        },
    })
}

fn find(table: &Table, name: &str) -> ObjectId {
    table
        .state()
        .objects
        .iter()
        .find(|(_, o)| o.name() == name || o.looks.name == name)
        .map(|(id, _)| *id)
        .unwrap()
}

#[test]
fn two_seats_change_one_counter_and_one_life_total_and_undo_first_leaves_second() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();

    // Two seats both change +1/+1 counters on the same card.
    let c1 = act(
        &mut table,
        0,
        change(
            &[bear],
            Change::Counter {
                name: "+1/+1".into(),
                delta: 2,
            },
        ),
    );
    let c2 = act(
        &mut table,
        1,
        change(
            &[bear],
            Change::Counter {
                name: "+1/+1".into(),
                delta: 3,
            },
        ),
    );
    assert_eq!(table.state().objects[&bear].counters["+1/+1"], 5);

    // Undoing the first leaves the second.
    undo(&mut table, 0, c1, None);
    assert_eq!(table.state().objects[&bear].counters["+1/+1"], 3);
    // Counters stop at zero and disappear.
    act(
        &mut table,
        1,
        change(
            &[bear],
            Change::Counter {
                name: "+1/+1".into(),
                delta: -10,
            },
        ),
    );
    assert!(!table.state().objects[&bear].counters.contains_key("+1/+1"));
    // Second can still be undone cleanly (clamps at 0).
    undo(&mut table, 1, c2, None);
    assert!(!table.state().objects[&bear].counters.contains_key("+1/+1"));

    // Two seats both change seat 0's life total.
    let l1 = act(
        &mut table,
        0,
        Action::Player(PlayerChange::Life { seat: 0, delta: -4 }),
    );
    act(
        &mut table,
        1,
        Action::Player(PlayerChange::Life { seat: 0, delta: -7 }),
    );
    assert_eq!(table.state().players[&0].life, 29);
    // Undoing the first leaves the second.
    undo(&mut table, 1, l1, None);
    assert_eq!(table.state().players[&0].life, 33);

    // Life may go below zero.
    act(
        &mut table,
        0,
        Action::Player(PlayerChange::Life {
            seat: 0,
            delta: -50,
        }),
    );
    assert_eq!(table.state().players[&0].life, -17);
}

#[test]
fn card_changes_zones_and_whole_refusal() {
    let mut start = game(2);
    let bf = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let grave = add(&mut start, 0, Graveyard, "Phoenix", "Creature");
    let exile = add(&mut start, 0, Exile, "Suspender", "Creature");
    let hand = add(&mut start, 0, Hand, "Secret", "Creature");
    let mut table = Table::new(start, 1).unwrap();

    // Counters, markers and notes work in any open zone, not in hand.
    for id in [bf, grave, exile] {
        let l = act(
            &mut table,
            1,
            change(
                &[id],
                Change::Counter {
                    name: "time".into(),
                    delta: 2,
                },
            ),
        );
        assert_eq!(table.state().objects[&id].counters["time"], 2);
        undo(&mut table, 0, l, None);
        assert!(table.state().objects[&id].counters.is_empty());

        let m = act(
            &mut table,
            1,
            change(
                &[id],
                Change::Mark {
                    name: "chosen".into(),
                    until_end_of_turn: false,
                },
            ),
        );
        assert!(cards::has_marker(&table.state().objects[&id], "chosen"));
        undo(&mut table, 1, m, None);
        assert!(!cards::has_marker(&table.state().objects[&id], "chosen"));

        let n = act(
            &mut table,
            1,
            change(&[id], Change::Note(Some("hi".into()))),
        );
        assert_eq!(cards::note(&table.state().objects[&id]), Some("hi"));
        undo(&mut table, 1, n, None);
        assert_eq!(cards::note(&table.state().objects[&id]), None);
    }

    // Refused whole if one card cannot be changed (and seat 1 gets NoSuchCard for seat 0's hand).
    let snapshot = table.state().clone();
    assert_eq!(
        table.act(
            0,
            change(
                &[bf, hand],
                Change::Counter {
                    name: "x".into(),
                    delta: 1,
                },
            ),
        ),
        Err(Refusal::WrongZone)
    );
    assert_eq!(
        table.act(
            1,
            change(
                &[bf, hand],
                Change::Counter {
                    name: "x".into(),
                    delta: 1,
                },
            ),
        ),
        Err(Refusal::NoSuchCard)
    );
    // Tap is battlefield only; refused whole when graveyard card is included.
    assert_eq!(
        table.act(0, change(&[bf, grave], Change::Tap(true))),
        Err(Refusal::WrongZone)
    );
    assert_eq!(table.state(), &snapshot);
}

#[test]
fn a_marker_in_other_capitals_is_the_same_one() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    let give = |name: &str, until_end_of_turn| {
        let name = name.into();
        change(
            &[bear],
            Change::Mark {
                name,
                until_end_of_turn,
            },
        )
    };
    let take = |name: &str| change(&[bear], Change::Unmark { name: name.into() });
    let marks = |table: &Table| -> Vec<(String, String)> {
        let map = cards::markers(&table.state().objects[&bear]);
        map.into_iter().collect()
    };
    let one = |name: &str, long: &str| vec![(name.to_string(), long.to_string())];

    let first = act(&mut table, 0, give("Protection from red", true));
    let kept = act(&mut table, 1, give("protection from RED", false));
    assert_eq!(marks(&table), one("Protection from red", "lasting"));
    assert_eq!(table.can_undo(0, first, None), Err(Refusal::ChangedAgain));

    let off = act(&mut table, 0, take("PROTECTION FROM RED"));
    assert!(marks(&table).is_empty());
    // Given again in other capitals it is still the one that was taken off.
    let again = act(&mut table, 1, give("protection from red", false));
    assert_eq!(table.can_undo(0, off, None), Err(Refusal::ChangedAgain));
    undo(&mut table, 1, again, None);
    undo(&mut table, 0, off, None);
    assert_eq!(marks(&table), one("Protection from red", "lasting"));
    undo(&mut table, 1, kept, None);
    assert_eq!(marks(&table), one("Protection from red", "turn"));
}

#[test]
fn markers_replace_duration_and_clear_on_next_turn() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();

    // Give Flying until end of turn, then replace it with lasting Flying.
    let m1 = act(
        &mut table,
        0,
        change(
            &[bear],
            Change::Mark {
                name: "Flying".into(),
                until_end_of_turn: true,
            },
        ),
    );
    assert_eq!(
        cards::markers(&table.state().objects[&bear])["Flying"],
        "turn"
    );
    let m2 = act(
        &mut table,
        0,
        change(
            &[bear],
            Change::Mark {
                name: "Flying".into(),
                until_end_of_turn: false,
            },
        ),
    );
    assert_eq!(
        cards::markers(&table.state().objects[&bear])["Flying"],
        "lasting"
    );
    // Also add an EoT custom marker and a lasting "Doesn't untap".
    let m3 = act(
        &mut table,
        1,
        change(
            &[bear],
            Change::Mark {
                name: "goaded".into(),
                until_end_of_turn: true,
            },
        ),
    );
    let m4 = act(
        &mut table,
        1,
        change(
            &[bear],
            Change::Mark {
                name: DOES_NOT_UNTAP.into(),
                until_end_of_turn: false,
            },
        ),
    );
    act(&mut table, 0, change(&[bear], Change::Tap(true)));

    // m1 was replaced by m2, so undoing m1 is refused.
    assert_eq!(table.can_undo(0, m1, None), Err(Refusal::ChangedAgain));

    // Next turn clears EoT "goaded", keeps lasting "Flying" and "Doesn't untap".
    let t1 = act(&mut table, 0, Action::NextTurn); // seat 1's turn
    assert!(!cards::has_marker(&table.state().objects[&bear], "goaded"));
    assert!(cards::has_marker(&table.state().objects[&bear], "Flying"));
    assert_eq!(table.can_undo(0, m3, None), Err(Refusal::ChangedAgain));

    // Next turn back to seat 0: bear stays tapped because of "Doesn't untap"!
    let t2 = act(&mut table, 1, Action::NextTurn); // seat 0's turn
    assert!(table.state().objects[&bear].tapped);

    // Undoing lasting marker m4 ("Doesn't untap") still works even after turns passed.
    undo(&mut table, 0, m4, None);
    assert!(!cards::has_marker(
        &table.state().objects[&bear],
        DOES_NOT_UNTAP
    ));
    assert!(cards::has_marker(&table.state().objects[&bear], "Flying"));

    // Cannot undo t1 while t2 stands.
    assert_eq!(table.can_undo(0, t1, None), Err(Refusal::LaterTurn));
    undo(&mut table, 0, t2, None);
    undo(&mut table, 0, t1, None);
    // Now m3 (goaded) is back and can be undone again, and m2 restores EoT Flying.
    assert!(cards::has_marker(&table.state().objects[&bear], "goaded"));
    undo(&mut table, 1, m3, None);
    assert!(!cards::has_marker(&table.state().objects[&bear], "goaded"));
    undo(&mut table, 0, m2, None);
    assert_eq!(
        cards::markers(&table.state().objects[&bear])["Flying"],
        "turn"
    );
}

#[test]
fn set_pt_boost_damage_and_dfc_turn_over() {
    let mut start = game(2);
    let dfc = add_dfc(
        &mut start,
        0,
        Battlefield,
        "Delver",
        "Aberration",
        ["1", "1"],
        ["3", "2"],
    );
    let mut table = Table::new(start, 1).unwrap();

    // Set P/T stays until cleared, which brings printed back.
    let s1 = act(
        &mut table,
        0,
        change(&[dfc], Change::SetPt(Some(["5".into(), "5".into()]))),
    );
    assert_eq!(
        table.state().objects[&dfc].looks.power.as_deref(),
        Some("5")
    );
    assert_eq!(
        table.state().objects[&dfc].looks.toughness.as_deref(),
        Some("5")
    );

    // Turn over keeps the object, counters and set P/T; clearing P/T brings back back-face printed.
    act(
        &mut table,
        0,
        change(
            &[dfc],
            Change::Counter {
                name: "+1/+1".into(),
                delta: 1,
            },
        ),
    );
    let flip = act(&mut table, 0, change(&[dfc], Change::TurnOver));
    assert!(table.state().objects[&dfc].facts.contains_key(BACK_FACE));
    assert_eq!(table.state().objects[&dfc].looks.name, "Aberration");
    assert_eq!(
        table.state().objects[&dfc].looks.power.as_deref(),
        Some("5")
    );
    assert_eq!(table.state().objects[&dfc].counters["+1/+1"], 1);

    // Clearing P/T restores back face's printed 3/2.
    let clr = act(&mut table, 0, change(&[dfc], Change::SetPt(None)));
    assert_eq!(
        table.state().objects[&dfc].looks.power.as_deref(),
        Some("3")
    );
    assert_eq!(
        table.state().objects[&dfc].looks.toughness.as_deref(),
        Some("2")
    );
    undo(&mut table, 0, clr, None);
    assert_eq!(
        table.state().objects[&dfc].looks.power.as_deref(),
        Some("5")
    );
    undo(&mut table, 0, flip, None);
    assert_eq!(table.state().objects[&dfc].looks.name, "Delver");
    undo(&mut table, 0, s1, None);
    assert_eq!(
        table.state().objects[&dfc].looks.power.as_deref(),
        Some("1")
    );
    assert_eq!(
        table.state().objects[&dfc].looks.toughness.as_deref(),
        Some("1")
    );

    // Boost and damage are differences, nothing worked out on looks, cleared on next turn.
    let b1 = act(
        &mut table,
        0,
        change(
            &[dfc],
            Change::Boost {
                power: 2,
                toughness: 0,
            },
        ),
    );
    let b2 = act(
        &mut table,
        1,
        change(
            &[dfc],
            Change::Boost {
                power: 1,
                toughness: 3,
            },
        ),
    );
    assert_eq!(cards::boost(&table.state().objects[&dfc]), [3, 3]);
    assert_eq!(
        table.state().objects[&dfc].looks.power.as_deref(),
        Some("1")
    );
    undo(&mut table, 0, b1, None);
    assert_eq!(cards::boost(&table.state().objects[&dfc]), [1, 3]);

    let d1 = act(&mut table, 0, change(&[dfc], Change::Damage(2)));
    let d2 = act(&mut table, 1, change(&[dfc], Change::Damage(1)));
    assert_eq!(table.state().objects[&dfc].damage, 3);
    undo(&mut table, 0, d1, None);
    assert_eq!(table.state().objects[&dfc].damage, 1);

    // Next turn clears both boost and damage, and blocks undoing them.
    act(&mut table, 0, Action::NextTurn);
    assert_eq!(cards::boost(&table.state().objects[&dfc]), [0, 0]);
    assert_eq!(table.state().objects[&dfc].damage, 0);
    assert_eq!(table.can_undo(0, b2, None), Err(Refusal::ChangedAgain));
    assert_eq!(table.can_undo(0, d2, None), Err(Refusal::ChangedAgain));

    // Leaving the battlefield resets a turned-over DFC back to front face up.
    act(&mut table, 0, change(&[dfc], Change::TurnOver));
    assert_eq!(table.state().objects[&dfc].looks.name, "Aberration");
    act(&mut table, 0, move_cards(&[dfc], 0, Graveyard));
    let in_grave = find(&table, "Delver");
    assert_eq!(table.state().objects[&in_grave].looks.name, "Delver");
    assert!(
        !table.state().objects[&in_grave]
            .facts
            .contains_key(BACK_FACE)
    );
}

#[test]
fn face_down_privacy_copy_and_random_card_never_leak() {
    let mut start = game(2);
    let secret = add(&mut start, 0, Hand, "Secret Morph", "Creature");
    let hand_card = add(&mut start, 0, Hand, "Hidden Ace", "Instant");
    let mut table = Table::new(start, 42).unwrap();

    // Put Secret Morph onto the battlefield face down.
    act(
        &mut table,
        0,
        Action::Move(Move {
            from: Source::Cards(vec![secret]),
            to: To {
                seat: 0,
                zone: Battlefield,
                place: Place::Top,
                tapped: false,
                face_down: true,
                other: false,
            },
        }),
    );
    let morphed = table
        .state()
        .objects
        .iter()
        .find(|(_, o)| o.zone == Battlefield)
        .map(|(id, _)| *id)
        .unwrap();

    // Seat 1 does not know it: cannot turn it up, and refusal says nothing of the card.
    let err = table.act(1, change(&[morphed], Change::FaceDown(false)));
    assert_eq!(err, Err(Refusal::NotKnown));
    assert!(!err.unwrap_err().to_string().contains("Secret Morph"));
    // Turning over a face-down card is refused too.
    assert_eq!(
        table.act(0, change(&[morphed], Change::TurnOver)),
        Err(Refusal::FaceDown)
    );
    assert_eq!(
        table.act(1, change(&[morphed], Change::TurnOver)),
        Err(Refusal::FaceDown)
    );

    // Copy of the face-down card shows and tells nothing of Secret Morph's name or id.
    let copy_line = act(
        &mut table,
        1,
        Action::Make(Make::Copy {
            seat: 1,
            of: morphed,
            count: 2,
        }),
    );
    let view1 = table.state().seen_by(1);
    let text1 = serde_json::to_string(&view1).unwrap();
    assert!(!text1.contains("Secret Morph"), "{text1}");
    assert!(!text1.contains("id:Secret Morph"), "{text1}");
    let copies: Vec<ObjectId> = table
        .state()
        .objects
        .iter()
        .filter(|(_, o)| o.kind == "copy")
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(copies.len(), 2);
    // Copies disappear when leaving the battlefield.
    act(&mut table, 1, move_cards(&[copies[0]], 1, Graveyard));
    assert!(!table.state().objects.contains_key(&copies[0]));
    assert!(table.state().objects.values().all(|o| o.zone != Graveyard));
    // Remaining copy can be undone by partial undo.
    undo(&mut table, 1, copy_line, Some(vec![copies[1]]));
    assert!(!table.state().objects.contains_key(&copies[1]));

    // Random card from seat 0's hand tells seat 0 which card, tells seat 1 neither name nor id.
    let rand_line = act(
        &mut table,
        1,
        Action::Chance(Chance::RandomCard {
            seat: 0,
            zone: Hand,
        }),
    );
    let What::Event(ev) = &table.lines()[rand_line as usize].what else {
        panic!("expected event");
    };
    let for0 = record::known(&ev.facts, 0);
    let for1 = record::known(&ev.facts, 1);
    assert_eq!(
        for0.get("card").and_then(|f| f.value.as_u64()),
        Some(hand_card)
    );
    assert!(!for1.contains_key("card"));
    let ev_text_for_1 = serde_json::to_string(&for1).unwrap();
    assert!(!ev_text_for_1.contains("Hidden Ace"));
    assert!(!ev_text_for_1.contains(&hand_card.to_string()));
    // Card did not move.
    assert_eq!(table.state().objects[&hand_card].zone, Hand);
    // The log names it to seat 0 alone.
    let told = |seat| table.text_for(seat, rand_line).unwrap();
    assert!(told(0).ends_with("hand: Hidden Ace"), "{}", told(0));
    assert!(told(1).ends_with("hand: a card"), "{}", told(1));

    // Seat 0 CAN turn the face-down card face up; undoing does not make seat 1 forget it.
    let up = act(&mut table, 0, change(&[morphed], Change::FaceDown(false)));
    assert!(
        !table.state().objects[&morphed]
            .facts
            .contains_key(FACE_DOWN)
    );
    assert_eq!(table.state().objects[&morphed].looks.name, "Secret Morph");
    undo(&mut table, 0, up, None);
    assert!(
        table.state().objects[&morphed]
            .facts
            .contains_key(FACE_DOWN)
    );
    assert_eq!(table.state().objects[&morphed].card_known, Known::All);
    // Now seat 1 knows it and CAN turn it up.
    act(&mut table, 1, change(&[morphed], Change::FaceDown(false)));
    assert_eq!(table.state().objects[&morphed].looks.name, "Secret Morph");

    // The card says which seat put it down, also after another change to it.
    act(&mut table, 1, change(&[morphed], Change::FaceDown(true)));
    let pt = Some(["5".into(), "4".into()]);
    act(&mut table, 0, change(&[morphed], Change::SetPt(pt)));
    assert_eq!(table.state().objects[&morphed].facts[FACE_DOWN].value, 1);
}

#[test]
fn attach_detach_ring_refusal_and_control() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let sword = add(&mut start, 0, Battlefield, "Sword", "Artifact");
    let aura = add(&mut start, 0, Battlefield, "Aura", "Enchantment");
    let mut table = Table::new(start, 1).unwrap();

    // Arrange board so positions exist.
    act(
        &mut table,
        0,
        Action::Move(Move {
            from: Source::Cards(vec![bear]),
            to: To {
                seat: 0,
                zone: Battlefield,
                place: Place::Spot {
                    at: [0.5, 0.5],
                    others: vec![(sword, [0.2, 0.2]), (aura, [0.8, 0.2])],
                },
                tapped: false,
                face_down: false,
                other: false,
            },
        }),
    );
    assert!(table.state().objects[&sword].facts.contains_key(POSITION));

    // Attach sword to bear: loses position.
    let a1 = act(
        &mut table,
        0,
        change(&[sword], Change::Attach(Some(Target::Object(bear)))),
    );
    assert!(!table.state().objects[&sword].facts.contains_key(POSITION));
    assert!(
        table.state().objects[&sword]
            .links
            .iter()
            .any(|l| l.name == "attached_to" && l.to == Target::Object(bear))
    );

    // Self-attach and ring are refused.
    assert_eq!(
        table.act(
            0,
            change(&[bear], Change::Attach(Some(Target::Object(bear))))
        ),
        Err(Refusal::AttachLoop)
    );
    assert_eq!(
        table.act(
            0,
            change(&[bear], Change::Attach(Some(Target::Object(sword))))
        ),
        Err(Refusal::AttachLoop)
    );

    // Attach aura to a player, then replace tie with sword -> aura -> player (no ring).
    let a2 = act(
        &mut table,
        0,
        change(&[aura], Change::Attach(Some(Target::Player(1)))),
    );
    assert!(!table.state().objects[&aura].facts.contains_key(POSITION));
    let a3 = act(
        &mut table,
        0,
        change(&[sword], Change::Attach(Some(Target::Object(aura)))),
    );
    assert_eq!(
        table.state().objects[&sword]
            .links
            .iter()
            .filter(|l| l.name == "attached_to")
            .count(),
        1
    );

    // Detach sword: gets a free position on the arranged board.
    let d1 = act(&mut table, 0, change(&[sword], Change::Attach(None)));
    assert!(table.state().objects[&sword].facts.contains_key(POSITION));
    assert!(!board::face_down(&table.state().objects[&sword]));

    // Undo detach -> re-attached to aura with no position.
    undo(&mut table, 0, d1, None);
    assert!(!table.state().objects[&sword].facts.contains_key(POSITION));
    undo(&mut table, 0, a3, None);
    undo(&mut table, 0, a2, None);
    undo(&mut table, 0, a1, None);
    assert_eq!(
        board::position(&table.state().objects[&sword]),
        Some([0.2, 0.2])
    );

    // Give control to seat 1 and undo.
    let ctrl = act(&mut table, 0, change(&[bear], Change::Control(1)));
    assert_eq!(table.state().objects[&bear].controller, 1);
    assert!(!table.state().objects[&bear].facts.contains_key(POSITION));
    undo(&mut table, 1, ctrl, None);
    assert_eq!(table.state().objects[&bear].controller, 0);
    assert_eq!(
        board::position(&table.state().objects[&bear]),
        Some([0.5, 0.5])
    );
}

#[test]
fn combat_attack_block_untap_and_end_combat() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let pw = add(&mut start, 1, Battlefield, "Jace", "Planeswalker");
    let wall = add(&mut start, 1, Battlefield, "Wall", "Creature");
    let mut table = Table::new(start, 1).unwrap();

    // Blocking a non-attacker is refused.
    assert_eq!(
        table.act(
            1,
            Action::Combat(Combat::Block {
                cards: vec![wall],
                attacker: bear,
            })
        ),
        Err(Refusal::NotAttacking)
    );

    // Attack a planeswalker taps the attacker.
    let atk = act(
        &mut table,
        0,
        Action::Combat(Combat::Attack {
            cards: vec![bear],
            target: Target::Object(pw),
        }),
    );
    assert!(table.state().objects[&bear].tapped);
    let blk = act(
        &mut table,
        1,
        Action::Combat(Combat::Block {
            cards: vec![wall],
            attacker: bear,
        }),
    );
    assert!(
        table.state().objects[&wall]
            .links
            .iter()
            .any(|l| l.name == "blocks" && l.to == Target::Object(bear))
    );

    // Untapping the attacker leaves it attacking. Taken out of the attack it stays as it is, and the
    // blocks on it go; undoing brings both back.
    let untap = act(&mut table, 0, change(&[bear], Change::Tap(false)));
    assert!(!table.state().objects[&bear].links.is_empty());
    undo(&mut table, 0, untap, None);
    let untap = act(
        &mut table,
        0,
        Action::Combat(Combat::Withdraw { cards: vec![bear] }),
    );
    assert!(table.state().objects[&bear].tapped);
    assert!(table.state().objects[&bear].links.is_empty());
    assert!(table.state().objects[&wall].links.is_empty());
    undo(&mut table, 0, untap, None);
    assert!(table.state().objects[&bear].tapped);
    assert!(
        table.state().objects[&bear]
            .links
            .iter()
            .any(|l| l.name == "attacks" && l.to == Target::Object(pw))
    );
    assert!(
        table.state().objects[&wall]
            .links
            .iter()
            .any(|l| l.name == "blocks" && l.to == Target::Object(bear))
    );

    // A blocker taken out of the block leaves the attack, and undo puts it back.
    let out = act(
        &mut table,
        1,
        Action::Combat(Combat::Unblock { cards: vec![wall] }),
    );
    assert!(table.state().objects[&wall].links.is_empty());
    assert_eq!(
        table.text_for(0, out).unwrap(),
        "p1 took Wall out of the block"
    );
    undo(&mut table, 1, out, None);
    assert!(!table.state().objects[&wall].links.is_empty());

    // Pointing changes nothing, and each seat is told only of what it can see.
    let point = Action::Point(Point {
        card: bear,
        at: Target::Object(wall),
    });
    let was = table.state().clone();
    let lines = table.act(0, point).unwrap();
    assert_eq!(*table.state(), was);
    let told = table.pointed_for(1, lines[0].seq).unwrap();
    assert_eq!(told.to, Target::Object(wall));
    assert_eq!(
        table.can_undo(0, lines[0].seq, None),
        Err(Refusal::NothingMoved)
    );

    // End combat clears attacks and blocks without untapping; undo puts them back.
    let end = act(&mut table, 0, Action::Combat(Combat::End));
    assert!(table.state().objects[&bear].tapped);
    assert!(table.state().objects[&bear].links.is_empty());
    assert!(table.state().objects[&wall].links.is_empty());
    undo(&mut table, 1, end, None);
    assert!(
        table.state().objects[&wall]
            .links
            .iter()
            .any(|l| l.name == "blocks" && l.to == Target::Object(bear))
    );
    undo(&mut table, 1, blk, None);
    undo(&mut table, 0, atk, None);
    assert!(!table.state().objects[&bear].tapped);
    assert!(table.state().objects[&bear].links.is_empty());
}

#[test]
fn tokens_emblems_and_fresh_arrivals() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Hand, "Bear", "Creature");
    let listed = serde_json::json!([{
        "id": "angel",
        "looks": { "name": "Angel", "types": ["Creature"], "power": "4", "toughness": "4" },
        "pictures": { "art": "a", "image": "i" },
    }]);
    let facts = &mut start.players.get_mut(&0).unwrap().facts;
    let value = Fact {
        value: listed,
        known: only(&[0]),
    };
    facts.insert(TOKENS.into(), value);
    let mut table = Table::new(start, 1).unwrap();

    // A token of the seat's own deck arrives with what its list says; no other seat has that list.
    let angel = |seat| {
        Action::Make(Make::DeckToken {
            seat,
            token: "angel".into(),
            count: 1,
        })
    };
    assert_eq!(table.act(1, angel(1)), Err(Refusal::NoSuchToken));
    let angel_line = act(&mut table, 0, angel(0));
    let made = &table.state().objects[&find(&table, "Angel")];
    assert_eq!(made.kind, "token");
    assert_eq!(made.looks.power.as_deref(), Some("4"));
    assert_eq!(made.facts[PICTURES].value["image"], "i");
    assert_eq!(made.facts[PICTURES].known, Known::All);
    assert!(
        !table.state().seen_by(1).players[&0]
            .facts
            .contains_key(TOKENS)
    );
    undo(&mut table, 0, angel_line, None);

    // Arriving on the battlefield marks fresh until controller's next turn begins.
    act(&mut table, 0, move_cards(&[bear], 0, Battlefield));
    let on_bf = find(&table, "Bear");
    assert!(table.state().objects[&on_bf].facts.contains_key(FRESH));

    let tok_line = act(
        &mut table,
        0,
        Action::Make(Make::Token {
            seat: 0,
            looks: Looks {
                name: "Treasure".into(),
                types: vec!["Artifact".into(), "Treasure".into()],
                ..Looks::default()
            },
            count: 3,
        }),
    );
    assert_eq!(
        table
            .state()
            .objects
            .values()
            .filter(|o| o.looks.name == "Treasure" && o.facts.contains_key(FRESH))
            .count(),
        3
    );

    let emb_line = act(
        &mut table,
        1,
        Action::Make(Make::Emblem {
            seat: 1,
            name: "Elspeth".into(),
            text: "Creatures you control get +2/+2".into(),
            count: 2,
        }),
    );
    let emblems: Vec<&Object> = table
        .state()
        .objects
        .values()
        .filter(|o| o.kind == "emblem")
        .collect();
    assert_eq!(emblems.len(), 2);
    assert!(emblems.iter().all(|e| e.zone == Command
        && e.owner == 1
        && e.looks.name == "Elspeth"
        && e.looks.abilities == ["Creatures you control get +2/+2"]));

    // Opponent's turn does NOT clear seat 0's fresh; seat 0's next turn DOES.
    act(&mut table, 0, Action::NextTurn); // seat 1's turn
    assert!(table.state().objects[&on_bf].facts.contains_key(FRESH));
    let turn_seq = act(&mut table, 1, Action::NextTurn); // seat 0's turn
    assert!(!table.state().objects[&on_bf].facts.contains_key(FRESH));
    // `last_on` gives nothing when the newest standing change was a new turn.
    assert_eq!(table.last_on(0, on_bf), Ok(None));
    undo(&mut table, 0, turn_seq, None);
    assert!(table.state().objects[&on_bf].facts.contains_key(FRESH));

    undo(&mut table, 1, emb_line, None);
    assert!(table.state().objects.values().all(|o| o.kind != "emblem"));
    undo(&mut table, 0, tok_line, None);
    assert!(table.state().objects.values().all(|o| o.kind != "token"));
}

#[test]
fn commander_damage_and_tax_persist_across_death_and_recast_for_partners() {
    let mut start = game(2);
    let c1 = add_commander(&mut start, 0, Command, "Thrasios");
    let c2 = add_commander(&mut start, 0, Command, "Tymna");
    let unseen = add_commander(&mut start, 0, Library, "Kraum");
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();

    // Damage is kept by a commander's first id; the game names those everyone knows.
    let view = table.state().seen_by(1);
    let named = &view.facts[table::player::COMMANDERS].value;
    assert_eq!(
        named[c1.to_string()],
        serde_json::json!({ "name": "Thrasios", "owner": 0 })
    );
    assert_eq!(named[c2.to_string()]["name"], "Tymna");
    assert!(named.get(unseen.to_string()).is_none(), "{named}");

    // Non-commander is refused.
    assert_eq!(
        table.act(
            0,
            Action::Player(PlayerChange::CommanderTax {
                commander: bear,
                delta: 2,
            })
        ),
        Err(Refusal::NotACommander)
    );

    // Cast Thrasios, raise tax, deal commander damage.
    act(&mut table, 0, move_cards(&[c1], 0, Battlefield));
    let c1_bf = find(&table, "Thrasios");
    let tax1 = act(
        &mut table,
        0,
        Action::Player(PlayerChange::CommanderTax {
            commander: c1_bf,
            delta: 2,
        }),
    );
    let dmg1 = act(
        &mut table,
        0,
        Action::Player(PlayerChange::CommanderDamage {
            seat: 1,
            commander: c1_bf,
            delta: 5,
        }),
    );
    assert_eq!(table.commander_tax(c1_bf), 2);
    assert_eq!(table.commander_damage(1, c1_bf), 5);
    assert_eq!(table.state().players[&1].life, 35);

    // Partner Tymna has its own damage and tax.
    act(&mut table, 0, move_cards(&[c2], 0, Battlefield));
    let c2_bf = find(&table, "Tymna");
    act(
        &mut table,
        0,
        Action::Player(PlayerChange::CommanderDamage {
            seat: 1,
            commander: c2_bf,
            delta: 3,
        }),
    );
    assert_eq!(table.commander_damage(1, c2_bf), 3);
    assert_eq!(table.commander_damage(1, c1_bf), 5);
    assert_eq!(table.state().players[&1].life, 32);

    // Thrasios dies -> graveyard -> command -> cast again with a brand new id!
    act(&mut table, 0, move_cards(&[c1_bf], 0, Graveyard));
    let c1_gy = find(&table, "Thrasios");
    act(&mut table, 0, move_cards(&[c1_gy], 0, Command));
    let c1_cmd = find(&table, "Thrasios");
    act(&mut table, 0, move_cards(&[c1_cmd], 0, Battlefield));
    let c1_new = find(&table, "Thrasios");
    assert_ne!(c1_new, c1_bf);

    // Tax and commander damage still count on the new id!
    act(
        &mut table,
        0,
        Action::Player(PlayerChange::CommanderTax {
            commander: c1_new,
            delta: 2,
        }),
    );
    act(
        &mut table,
        0,
        Action::Player(PlayerChange::CommanderDamage {
            seat: 1,
            commander: c1_new,
            delta: 4,
        }),
    );
    assert_eq!(table.commander_tax(c1_new), 4);
    assert_eq!(table.commander_damage(1, c1_new), 9);
    assert_eq!(table.commander_damage(1, c2_bf), 3);
    assert_eq!(table.state().players[&1].life, 28);

    // By the id the game names it by, which its card no longer has.
    assert!(!table.state().objects.contains_key(&c1));
    let named = act(
        &mut table,
        1,
        Action::Player(PlayerChange::CommanderDamage {
            seat: 1,
            commander: c1,
            delta: 1,
        }),
    );
    assert_eq!(table.commander_damage(1, c1_new), 10);
    let told = table.text_for(1, named).unwrap();
    assert!(told.contains("from Thrasios:"), "{told}");
    undo(&mut table, 1, named, None);

    // Undoing the first commander damage gives back BOTH commander damage and life!
    undo(&mut table, 1, dmg1, None);
    assert_eq!(table.commander_damage(1, c1_new), 4);
    assert_eq!(table.state().players[&1].life, 33);
    // Undoing the first tax lowers tax by 2, leaving the second.
    undo(&mut table, 0, tax1, None);
    assert_eq!(table.commander_tax(c1_new), 2);
}

#[test]
fn player_counters_and_out_on_own_turn_with_stolen_card_and_attacks_then_undone() {
    let mut start = game(3);
    let p0_bear = add(&mut start, 0, Battlefield, "P0 Bear", "Creature");
    let p0_pw = add(&mut start, 0, Battlefield, "P0 Walker", "Planeswalker");
    let p0_hand = add(&mut start, 0, Hand, "P0 Secret", "Instant");
    let p1_stolen = add(&mut start, 1, Battlefield, "P1 Gem", "Artifact");
    let p1_attacker = add(&mut start, 1, Battlefield, "P1 Knight", "Creature");
    let p2_attacker = add(&mut start, 2, Battlefield, "P2 Dragon", "Creature");
    let p1_tapped = add(&mut start, 1, Battlefield, "P1 Elf", "Creature");
    let mut table = Table::new(start, 1).unwrap();

    // Player counters (poison, energy).
    let psn = act(
        &mut table,
        0,
        Action::Player(PlayerChange::Counter {
            seat: 0,
            name: "poison".into(),
            delta: 3,
        }),
    );
    assert_eq!(table.state().players[&0].counters["poison"], 3);
    undo(&mut table, 1, psn, None);
    assert!(table.state().players[&0].counters.is_empty());

    // Seat 0 steals P1 Gem and puts a counter on it.
    act(&mut table, 0, change(&[p1_stolen], Change::Control(0)));
    act(
        &mut table,
        0,
        change(
            &[p1_stolen],
            Change::Counter {
                name: "charge".into(),
                delta: 2,
            },
        ),
    );
    // Tap P1 Elf so we see turn-pass untap it.
    act(&mut table, 1, change(&[p1_tapped], Change::Tap(true)));
    // P1 Knight attacks seat 0, P2 Dragon attacks P0 Walker, P0 Bear blocks P1 Knight.
    act(
        &mut table,
        1,
        Action::Combat(Combat::Attack {
            cards: vec![p1_attacker],
            target: Target::Player(0),
        }),
    );
    act(
        &mut table,
        2,
        Action::Combat(Combat::Attack {
            cards: vec![p2_attacker],
            target: Target::Object(p0_pw),
        }),
    );
    act(
        &mut table,
        0,
        Action::Combat(Combat::Block {
            cards: vec![p0_bear],
            attacker: p1_attacker,
        }),
    );

    // Seat 0 goes out on seat 0's own turn!
    let out_lines = table
        .act(0, Action::Player(PlayerChange::Out { seat: 0 }))
        .unwrap();
    assert_eq!(out_lines.len(), 2, "event + State line because turn passed");
    assert!(matches!(out_lines[1].what, What::State(_)));
    let out_seq = out_lines[0].seq;

    let st = table.state();
    assert!(st.players[&0].out);
    assert_eq!(st.moment.turn, 2);
    assert_eq!(st.moment.active, Some(1));
    // Everything seat 0 owned is gone in every zone.
    assert!(!st.objects.contains_key(&p0_bear));
    assert!(!st.objects.contains_key(&p0_pw));
    assert!(!st.objects.contains_key(&p0_hand));
    // Stolen card returned to seat 1's battlefield as the SAME object, with its counters!
    assert_eq!(st.objects[&p1_stolen].controller, 1);
    assert_eq!(st.objects[&p1_stolen].counters["charge"], 2);
    // Attacks ended and P1 Elf untapped because turn passed to seat 1.
    assert!(st.objects[&p1_attacker].links.is_empty());
    assert!(st.objects[&p2_attacker].links.is_empty());
    assert!(!st.objects[&p1_tapped].tapped);
    record::leaks(st).unwrap();
    assert!(record::check(table.lines()).unwrap() >= 1);

    // Case A: Undo immediately (by another seat!) -> everything comes back!
    let mut at_once = table.clone();
    undo(&mut at_once, 2, out_seq, None);
    let st = at_once.state();
    assert!(!st.players[&0].out);
    assert_eq!(st.moment.turn, 1);
    assert_eq!(st.moment.active, Some(0));
    assert_eq!(st.objects[&p1_stolen].controller, 0);
    assert_eq!(st.objects[&p1_stolen].counters["charge"], 2);
    assert!(st.objects[&p1_tapped].tapped);
    let new_pw = find(&at_once, "P0 Walker");
    let new_bear = find(&at_once, "P0 Bear");
    let _new_hand = find(&at_once, "P0 Secret");
    assert!(
        st.objects[&p1_attacker]
            .links
            .iter()
            .any(|l| l.name == "attacks" && l.to == Target::Player(0))
    );
    assert!(
        st.objects[&p2_attacker]
            .links
            .iter()
            .any(|l| l.name == "attacks" && l.to == Target::Object(new_pw))
    );
    assert!(
        st.objects[&new_bear]
            .links
            .iter()
            .any(|l| l.name == "blocks" && l.to == Target::Object(p1_attacker))
    );

    // Case B: The returned stolen card moves later -> NEVER keeps seat 0 out!
    act(&mut table, 1, move_cards(&[p1_stolen], 1, Graveyard));
    undo(&mut table, 1, out_seq, None);
    assert!(!table.state().players[&0].out);
    assert_eq!(table.state().moment.turn, 1);
    assert_eq!(table.state().moment.active, Some(0));
    let moved_gem = find(&table, "P1 Gem");
    assert_eq!(table.state().objects[&moved_gem].zone, Graveyard);
    assert_eq!(table.state().objects[&moved_gem].owner, 1);
}

#[test]
fn next_turn_with_one_player_left_and_none_left() {
    let mut table = Table::new(game(2), 1).unwrap();
    act(&mut table, 1, Action::Player(PlayerChange::Out { seat: 1 }));
    // Only seat 0 left: NextTurn comes round to seat 0.
    act(&mut table, 0, Action::NextTurn);
    assert_eq!(table.state().moment.turn, 2);
    assert_eq!(table.state().moment.active, Some(0));
    // Seat 0 goes out too: no players left, so no turn passes.
    let lines = table
        .act(0, Action::Player(PlayerChange::Out { seat: 0 }))
        .unwrap();
    assert_eq!(lines.len(), 1, "no State line when no turn passes");
    assert_eq!(table.state().moment.turn, 2);
    assert!(table.act(0, Action::NextTurn).unwrap().is_empty());
}

#[test]
fn chance_is_seeded_holds_no_seed_in_record_and_can_be_undone() {
    let mut start = game(2);
    add(&mut start, 0, Battlefield, "A", "Creature");
    add(&mut start, 0, Battlefield, "B", "Creature");
    let seed = 0x1234_5678_9abc_def0;

    let run = || {
        let mut t = Table::new(start.clone(), seed).unwrap();
        assert_eq!(
            t.act(0, Action::Chance(Chance::Die { sides: 1 })),
            Err(Refusal::TooFewSides)
        );
        assert_eq!(
            t.act(
                0,
                Action::Chance(Chance::RandomCard {
                    seat: 0,
                    zone: Graveyard
                })
            ),
            Err(Refusal::EmptyZone)
        );
        let d = act(&mut t, 0, Action::Chance(Chance::Die { sides: 20 }));
        let told = t.text_for(1, d).unwrap();
        assert!(told.ends_with("on a 20-sided die"), "{told}");
        let c = act(&mut t, 1, Action::Chance(Chance::Coin));
        let r = act(
            &mut t,
            0,
            Action::Chance(Chance::RandomCard {
                seat: 0,
                zone: Battlefield,
            }),
        );
        // Any seat may undo a chance line; state does not change, line counts as put back.
        let before = t.state().clone();
        undo(&mut t, 1, d, None);
        assert_eq!(t.state(), &before);
        assert_eq!(t.can_undo(1, d, None), Err(Refusal::AlreadyUndone));
        undo(&mut t, 0, c, None);
        undo(&mut t, 1, r, None);
        t
    };

    let t1 = run();
    let t2 = run();
    assert_eq!(t1.lines(), t2.lines(), "same seed repeats exactly");

    let serialized = serde_json::to_string(t1.lines()).unwrap();
    assert!(!serialized.contains(&seed.to_string()));
    assert!(!serialized.contains("seed"));

    // Different seed gives different rolls over several tries.
    let mut results = BTreeSet::new();
    for s in 0..20 {
        let mut t = Table::new(start.clone(), s).unwrap();
        let seq = act(&mut t, 0, Action::Chance(Chance::Die { sides: 1000 }));
        let What::Event(ev) = &t.lines()[seq as usize].what else {
            panic!("expected event");
        };
        results.insert(ev.amount.unwrap());
    }
    assert!(results.len() > 1);
}

#[test]
fn a_card_keeps_its_pictures_and_a_copy_takes_the_face_it_shows() {
    let mut start = game(2);
    let dfc = add_dfc(
        &mut start,
        0,
        Hand,
        "Delver",
        "Aberration",
        ["1", "1"],
        ["3", "2"],
    );
    let pictures = serde_json::json!({
        "art": "front", "image": "front-full", "back_art": "back", "back": "back-full"
    });
    start.objects.get_mut(&dfc).unwrap().facts.insert(
        cards::PICTURES.into(),
        Fact {
            value: pictures.clone(),
            known: Known::All,
        },
    );
    let mut table = Table::new(start, 1).unwrap();
    let told = |table: &Table| {
        let view = table.state().seen_by(1);
        let mut found = view.objects.values();
        found.any(|o| o.facts.contains_key(cards::PICTURES))
    };
    assert!(!told(&table), "a card in another's hand has no picture");
    let sent = serde_json::to_string(&table.state().seen_by(1)).unwrap();
    assert!(!sent.contains("-full"), "{sent}");

    act(&mut table, 0, move_cards(&[dfc], 0, Battlefield));
    let on_board = find(&table, "Delver");
    assert!(told(&table));
    act(&mut table, 0, change(&[on_board], Change::TurnOver));
    let copy = Action::Make(Make::Copy {
        seat: 0,
        of: on_board,
        count: 1,
    });
    act(&mut table, 0, copy);
    let mut copies = table.state().objects.values();
    let copy = copies.find(|o| o.kind == "copy").unwrap();
    let back = serde_json::json!({ "art": "back", "image": "back-full" });
    assert_eq!(copy.facts[cards::PICTURES].value, back);

    act(&mut table, 0, move_cards(&[on_board], 0, Graveyard));
    let mut left = table.state().objects.values();
    let buried = left.find(|o| o.zone == Graveyard).unwrap();
    assert_eq!(buried.facts[cards::PICTURES].value, pictures);
}

#[test]
fn a_log_marks_what_stays_what_was_put_back_and_only_the_cards_a_seat_saw() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    add(&mut start, 0, Library, "A", "Creature");
    let mut t = Table::new(start, 1).unwrap();

    let die = act(&mut t, 0, Action::Chance(Chance::Die { sides: 6 }));
    let tapped = act(&mut t, 0, change(&[bear], Change::Tap(true)));
    let top = Action::Move(Move {
        from: Source::Top { seat: 0, count: 1 },
        to: To {
            seat: 0,
            zone: Hand,
            place: Place::Top,
            tapped: false,
            face_down: false,
            other: false,
        },
    });
    let draw = act(&mut t, 0, top);
    assert_eq!(t.marks().stays(), [die]);
    let shuffle = act(&mut t, 0, Action::Shuffle(0));
    let turn = act(&mut t, 0, Action::NextTurn);

    // The card drawn came out of a library that has been shuffled since.
    let marks = t.marks();
    assert_eq!(marks.stays(), [die, draw, shuffle]);
    assert_eq!(marks.cards(1, tapped), [bear]);
    assert_eq!(marks.cards(0, draw).len(), 1);
    assert_eq!(marks.cards(1, draw), Vec::<ObjectId>::new());
    assert_eq!(marks.put_back(), Vec::<u64>::new());

    undo(&mut t, 1, turn, None);
    undo(&mut t, 0, tapped, None);
    assert_eq!(t.marks().put_back(), [tapped, turn]);
    // Putting the putting back back leaves the line standing again.
    let again = t.lines().last().unwrap().seq;
    undo(&mut t, 0, again, None);
    assert_eq!(t.marks().put_back(), [turn, again]);
}

#[test]
fn a_creature_type_is_one_in_any_capitals_outlasts_the_turn_and_is_undone() {
    let mut start = game(2);
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    let give = |name: &str| change(&[bear], Change::AddType { name: name.into() });
    let take = |name: &str| change(&[bear], Change::RemoveType { name: name.into() });
    let types = |table: &Table| -> Vec<String> {
        let map = cards::creature_types(&table.state().objects[&bear]);
        map.into_values().collect()
    };

    let first = act(&mut table, 0, give("Knight"));
    assert!(table.act(0, give("KNIGHT")).unwrap().is_empty());
    assert_eq!(types(&table), ["Knight"]);
    act(&mut table, 0, Action::NextTurn);
    assert_eq!(types(&table), ["Knight"]);

    let off = act(&mut table, 1, take("knight"));
    assert!(types(&table).is_empty());
    assert_eq!(table.can_undo(0, first, None), Err(Refusal::ChangedAgain));
    undo(&mut table, 1, off, None);
    assert_eq!(types(&table), ["Knight"]);
    undo(&mut table, 0, first, None);
    assert!(types(&table).is_empty());
}

#[test]
fn a_name_is_changed_by_its_own_seat_and_put_back_until_it_changes_again() {
    let mut table = Table::new(game(2), 1).unwrap();
    let name = |table: &Table| table.state().players[&0].name.clone();
    let was = name(&table);

    let refused = table.act(0, Action::Rename("  ".into()));
    assert_eq!(refused.unwrap_err(), Refusal::EmptyName);
    let first = act(&mut table, 0, Action::Rename("  Annie ".into()));
    assert_eq!(name(&table), "Annie");
    let said = |seat, line| table.text_for(seat, line).unwrap();
    assert_eq!(said(0, first), "You changed your name to Annie");
    assert_eq!(said(1, first), format!("{was} changed their name to Annie"));
    let same = table.act(0, Action::Rename("Annie".into()));
    assert!(same.unwrap().is_empty());

    let second = act(&mut table, 0, Action::Rename("Annabel".into()));
    assert_eq!(table.can_undo(1, first, None), Err(Refusal::ChangedAgain));
    // Any seat may put it back, as with a life total.
    undo(&mut table, 1, second, None);
    assert_eq!(name(&table), "Annie");
    undo(&mut table, 0, first, None);
    assert_eq!(name(&table), was);
    // The words of an old line stay as they were.
    assert_eq!(
        table.text_for(1, first).unwrap(),
        format!("{was} changed their name to Annie")
    );
}

#[test]
fn a_vigilant_creature_attacks_untapped() {
    let mut start = game(2);
    let angel = add(&mut start, 0, Battlefield, "Angel", "Creature");
    let bear = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let elf = add(&mut start, 0, Battlefield, "Elf", "Creature");
    let printed = &mut start.objects.get_mut(&angel).unwrap().looks.abilities;
    printed.push("Vigilance".into());
    let mut table = Table::new(start, 1).unwrap();
    let given = Change::Mark {
        name: "vigilance".into(),
        until_end_of_turn: true,
    };
    act(&mut table, 0, change(&[bear], given));
    let attack = Combat::Attack {
        cards: vec![angel, bear, elf],
        target: Target::Player(1),
    };
    let line = act(&mut table, 0, Action::Combat(attack));
    let tapped = |table: &Table, id| table.state().objects[&id].tapped;
    assert!(!tapped(&table, angel) && !tapped(&table, bear) && tapped(&table, elf));
    undo(&mut table, 0, line, None);
    assert!(table.state().objects[&angel].links.is_empty());
}

#[test]
fn what_is_on_the_stack_keeps_its_targets_until_it_leaves() {
    let mut start = game(2);
    let pinger = add(&mut start, 0, Battlefield, "Pinger", "Creature");
    let bear = add(&mut start, 1, Battlefield, "Bear", "Creature");
    let held = add(&mut start, 0, Hand, "Cycler", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    let line = act(&mut table, 0, Action::Make(Make::Ability { of: pinger }));
    assert_eq!(
        table.text_for(1, line).unwrap(),
        "p0 put an ability of Pinger on the stack"
    );
    let on_stack = |table: &Table| {
        let mut all = table.state().objects.iter();
        all.rfind(|(_, o)| o.zone == Stack).map(|(id, _)| *id)
    };
    let ability = on_stack(&table).unwrap();
    let targets = |table: &Table| {
        let links = table.state().objects[&ability].links.iter();
        links.filter(|l| l.name == "targets").count()
    };
    let point = |at| Action::Point(Point { card: ability, at });
    act(&mut table, 0, point(Target::Object(bear)));
    act(&mut table, 0, point(Target::Player(1)));
    assert_eq!(targets(&table), 2);
    // Pointed at again, it is no longer a target; and a card that leaves is none.
    let line = act(&mut table, 0, point(Target::Player(1)));
    assert_eq!(
        table.text_for(1, line).unwrap(),
        "p0 stopped targeting you with Pinger"
    );
    act(&mut table, 1, move_cards(&[bear], 1, Graveyard));
    assert_eq!(targets(&table), 0);
    // Resolved, it is gone.
    act(&mut table, 0, move_cards(&[ability], 0, Graveyard));
    assert!(on_stack(&table).is_none());

    // The other player is not told which card in hand it came from.
    act(&mut table, 0, Action::Make(Make::Ability { of: held }));
    let cycled = on_stack(&table).unwrap();
    assert!(table.state().objects[&cycled].links.is_empty());
}

fn two_spells(state: &mut State, zone: ZoneKind, kind: &str) -> ObjectId {
    let id = add(state, 0, zone, "Rider", "Creature");
    let looks = Looks {
        name: "Swift End".into(),
        types: vec!["Instant".into()],
        ..Looks::default()
    };
    let value = serde_json::json!({ "art": "a", "second": { "kind": kind, "looks": looks } });
    let known = known_in(zone, 0);
    let card = state.objects.get_mut(&id).unwrap();
    card.facts.insert(PICTURES.into(), Fact { value, known });
    id
}

#[test]
fn a_card_is_cast_as_its_second_spell_and_is_itself_again_anywhere_else() {
    let mut start = game(2);
    let rider = two_spells(&mut start, Hand, "adventure");
    let plain = add(&mut start, 0, Battlefield, "Bear", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    let cast = |id, zone| {
        Action::Move(Move {
            from: Source::Cards(vec![id]),
            to: To {
                seat: 0,
                zone,
                place: Place::Top,
                tapped: false,
                face_down: false,
                other: true,
            },
        })
    };
    let line = act(&mut table, 0, cast(rider, Stack));
    let end = find(&table, "Swift End");
    assert_eq!(table.state().objects[&end].looks.types, ["Instant"]);
    undo(&mut table, 0, line, None);
    let back = find(&table, "Rider");
    let o = &table.state().objects[&back];
    assert!(o.zone == Hand && !cards::back_face(o));
    act(&mut table, 0, cast(back, Stack));
    let end = find(&table, "Swift End");
    act(&mut table, 0, move_cards(&[end], 0, Exile));
    let away = find(&table, "Rider");
    let o = &table.state().objects[&away];
    assert!(o.zone == Exile && !o.facts.contains_key(OTHER_FACE) && !cards::back_face(o));
    assert_eq!(
        table.act(
            0,
            Action::Make(Make::Spell {
                of: plain,
                second: true
            })
        ),
        Err(Refusal::NoSecondSpell)
    );
}

#[test]
fn a_prepared_creatures_spell_is_copied_and_it_is_prepared_no_longer() {
    let mut start = game(2);
    let mage = two_spells(&mut start, Battlefield, "prepare");
    let mut table = Table::new(start, 1).unwrap();
    let ready = Change::Mark {
        name: "Prepared".into(),
        until_end_of_turn: false,
    };
    act(&mut table, 0, change(&[mage], ready));
    let line = act(
        &mut table,
        0,
        Action::Make(Make::Spell {
            of: mage,
            second: true,
        }),
    );
    let prepared = |table: &Table| cards::has_marker(&table.state().objects[&mage], "Prepared");
    assert!(!prepared(&table));
    let copy = find(&table, "Swift End");
    assert_eq!(table.state().objects[&copy].zone, Stack);
    undo(&mut table, 0, line, None);
    assert!(prepared(&table) && !table.state().objects.contains_key(&copy));
    act(
        &mut table,
        0,
        Action::Make(Make::Spell {
            of: mage,
            second: true,
        }),
    );
    let copy = find(&table, "Swift End");
    act(&mut table, 0, move_cards(&[copy], 0, Graveyard));
    assert!(
        table
            .state()
            .objects
            .values()
            .all(|o| o.zone == Battlefield)
    );
}

#[test]
fn one_player_is_the_monarch_and_the_crown_passes_on_when_they_leave() {
    let mut table = Table::new(game(3), 1).unwrap();
    let crown = |seat| Action::Player(PlayerChange::Monarch { seat });
    let monarchs = |table: &Table| {
        let all = table.state().players.iter();
        let all = all.filter(|(_, p)| p.counters.contains_key("Monarch"));
        all.map(|(s, _)| *s).collect::<Vec<_>>()
    };
    act(&mut table, 1, crown(Some(1)));
    let taken = act(&mut table, 2, crown(Some(2)));
    assert_eq!(monarchs(&table), [2]);
    assert_eq!(table.text_for(1, taken).unwrap(), "p2 became the monarch");
    undo(&mut table, 0, taken, None);
    assert_eq!(monarchs(&table), [1]);
    let out = act(&mut table, 1, Action::Player(PlayerChange::Out { seat: 1 }));
    assert_eq!(monarchs(&table), [0]);
    undo(&mut table, 0, out, None);
    assert_eq!(monarchs(&table), [1]);
    act(&mut table, 0, crown(None));
    assert!(monarchs(&table).is_empty());
}

#[test]
fn the_ring_tempts_up_to_four_times_and_has_one_bearer() {
    let mut start = game(2);
    let sam = add(&mut start, 0, Battlefield, "Sam", "Creature");
    let bilbo = add(&mut start, 0, Battlefield, "Bilbo", "Creature");
    let gollum = add(&mut start, 1, Battlefield, "Gollum", "Creature");
    let mut table = Table::new(start, 1).unwrap();
    let tempt = |seat, id| {
        let bearer = Some(id);
        Action::Player(PlayerChange::Tempt { seat, bearer })
    };
    let bears = |table: &Table, id| cards::has_marker(&table.state().objects[&id], "Ring-bearer");
    act(&mut table, 1, tempt(1, gollum));
    act(&mut table, 0, tempt(0, sam));
    let line = act(&mut table, 0, tempt(0, bilbo));
    assert_eq!(
        table.text_for(1, line).unwrap(),
        "The Ring tempted p0, 2 of 4; Bilbo bears it"
    );
    assert!(!bears(&table, sam) && bears(&table, bilbo) && bears(&table, gollum));
    undo(&mut table, 0, line, None);
    assert!(bears(&table, sam) && !bears(&table, bilbo));
    assert_eq!(table.state().players[&0].counters["The Ring"], 1);
    for id in [sam, bilbo, sam, bilbo, sam] {
        act(&mut table, 0, tempt(0, id));
    }
    assert_eq!(table.state().players[&0].counters["The Ring"], 4);
    assert_eq!(table.act(0, tempt(0, gollum)), Err(Refusal::WrongZone));
    act(&mut table, 0, change(&[sam], Change::Control(1)));
    assert!(!bears(&table, sam) && bears(&table, gollum));
}
