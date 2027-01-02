//! Pack drafts by the thousand, and the rules one at a time.

use std::collections::BTreeSet;

use draft::Seat;
use draft::chance::Chance;
use draft::packs::{By, Draft, EACH, How, Move, Order, Pack, Refusal, Settings};

fn cube(n: usize) -> Vec<Pack> {
    (0..n).map(|i| 100 + i as Pack).collect()
}

fn settings(seats: u8, laid: Option<usize>, by: By, how: How, order: Order) -> Settings {
    Settings {
        seats,
        laid,
        by,
        how,
        order,
    }
}

/// One draft played to its end by chance, with moves that are not allowed tried along the way.
fn play(settings: Settings, size: usize, chance: &mut Chance) {
    let seats = settings.seats;
    let seed = chance.below(1 << 30) as u64;
    let mut draft = Draft::new(settings, cube(size), seed).unwrap();
    let count = settings.laid.unwrap_or(size);
    // The seats fill before the host has chosen, or after.
    let fill_first = chance.below(2) == 0;
    if fill_first {
        draft.fill();
    }
    if draft.view().laid.is_empty() {
        assert_eq!(draft.waiting(), [0]);
        assert!(draft.known_to(1).is_empty());
        assert_eq!(draft.known_to(0), cube(size));
        let mut chosen = cube(size);
        chance.shuffle(&mut chosen);
        chosen.truncate(count);
        draft.apply(0, &Move::Lay(chosen)).unwrap();
    }
    if !fill_first {
        assert!(draft.waiting().is_empty(), "nobody takes before it starts");
        draft.fill();
    }

    let laid = draft.view().laid;
    assert_eq!(laid.len(), count);
    assert!((0..seats).all(|seat| draft.known_to(seat) == laid));

    while !draft.is_over() {
        let waiting = draft.waiting();
        assert!(!waiting.is_empty(), "{settings:?}: nobody can move");
        // Anything that isn't a move of someone waited for changes nothing.
        let before = draft.clone();
        let stray: Seat = chance.below(usize::from(seats)) as Seat;
        let pack = cube(size)[chance.below(size)];
        let taken = draft.view().taken.iter().any(|t| t.pack == pack);
        if !waiting.contains(&stray) || taken || !laid.contains(&pack) {
            assert!(draft.apply(stray, &Move::Take(pack)).is_err());
            assert_eq!(draft, before);
        }
        let seat = waiting[chance.below(waiting.len())];
        let taken: BTreeSet<Pack> = draft.view().taken.iter().map(|t| t.pack).collect();
        let left: Vec<Pack> = laid
            .iter()
            .copied()
            .filter(|p| !taken.contains(p))
            .collect();
        draft
            .apply(seat, &Move::Take(left[chance.below(left.len())]))
            .unwrap();
        assert!(draft.is_sound());
    }

    assert!(draft.waiting().is_empty());
    let taken = draft.view().taken;
    let packs: BTreeSet<Pack> = taken.iter().map(|t| t.pack).collect();
    // Every pack is in one place: one seat's, still on the board, or never laid out.
    assert_eq!(packs.len(), taken.len(), "a pack is in two places");
    assert!(packs.iter().all(|p| laid.contains(p)));
    for seat in 0..seats {
        assert_eq!(taken.iter().filter(|t| t.seat == seat).count(), EACH);
    }
}

#[test]
fn thousands_of_drafts_over_every_setting_end_with_two_packs_each() {
    let mut chance = Chance::new(1);
    for seats in 2..=4u8 {
        for how in [How::Order, How::First, How::Dealt] {
            for order in [Order::Snake, Order::Turns] {
                for by in [By::Random, By::Host] {
                    for _ in 0..200 {
                        let size = usize::from(seats) * EACH + chance.below(9);
                        let spare = size - usize::from(seats) * EACH;
                        let laid = (chance.below(4) > 0)
                            .then(|| usize::from(seats) * EACH + chance.below(spare + 1));
                        play(settings(seats, laid, by, how, order), size, &mut chance);
                    }
                }
            }
        }
    }
}

#[test]
fn settings_that_cannot_give_everyone_two_are_refused_with_a_reason() {
    let new = |seats, laid, size| {
        let settings = settings(seats, laid, By::Random, How::Order, Order::Snake);
        Draft::new(settings, cube(size), 1).unwrap_err()
    };
    assert_eq!(new(1, None, 9), "a draft is for two to four players");
    assert_eq!(new(5, None, 20), "a draft is for two to four players");
    assert_eq!(
        new(3, None, 5),
        "3 players take 2 packs each, so the cube needs at least 6; it has 5"
    );
    assert_eq!(
        new(4, Some(7), 9),
        "4 players take 2 packs each, so lay out at least 8"
    );
    assert_eq!(new(2, Some(10), 9), "the cube has only 9 packs");
}

#[test]
fn turns_snake_or_go_round_from_whoever_the_seed_puts_first() {
    let mut firsts = BTreeSet::new();
    for seed in 0..60 {
        for (order, second) in [(Order::Snake, [2, 1, 0]), (Order::Turns, [0, 1, 2])] {
            let settings = settings(3, None, By::Random, How::Order, order);
            let view = Draft::new(settings, cube(6), seed).unwrap().view();
            let first = view.first;
            let want: Vec<Seat> = [0, 1, 2]
                .into_iter()
                .chain(second)
                .map(|i| (first + i) % 3)
                .collect();
            assert_eq!(view.turns, want);
            firsts.insert(first);
        }
    }
    assert_eq!(firsts, [0, 1, 2].into());
}

#[test]
fn each_refusal_says_why() {
    let order = settings(2, Some(4), By::Host, How::Order, Order::Turns);
    let mut draft = Draft::new(order, cube(6), 3).unwrap();
    assert_eq!(draft.apply(0, &Move::Take(100)), Err(Refusal::NotStarted));
    let lay = |packs: &[Pack]| Move::Lay(packs.to_vec());
    assert_eq!(draft.apply(1, &lay(&cube(4))), Err(Refusal::HostChooses));
    assert_eq!(draft.apply(0, &lay(&cube(3))), Err(Refusal::WrongNumber(4)));
    for wrong in [[100, 101, 102, 102], [100, 101, 102, 999]] {
        assert_eq!(draft.apply(0, &lay(&wrong)), Err(Refusal::NotOfTheCube));
    }
    draft.fill();
    assert_eq!(draft.apply(0, &Move::Take(100)), Err(Refusal::NotChosen));
    draft.apply(0, &lay(&cube(4))).unwrap();
    assert_eq!(draft.apply(0, &lay(&cube(4))), Err(Refusal::AlreadyLaid));
    assert_eq!(draft.apply(0, &Move::Take(105)), Err(Refusal::NotLaid));
    let turn = draft.waiting()[0];
    assert_eq!(
        draft.apply(1 - turn, &Move::Take(100)),
        Err(Refusal::NotYourTurn)
    );
    draft.apply(turn, &Move::Take(100)).unwrap();
    assert_eq!(draft.apply(1 - turn, &Move::Take(100)), Err(Refusal::Taken));

    let first = settings(2, None, By::Random, How::First, Order::Snake);
    let mut draft = Draft::new(first, cube(5), 3).unwrap();
    draft.fill();
    draft.apply(1, &Move::Take(100)).unwrap();
    draft.apply(1, &Move::Take(101)).unwrap();
    assert_eq!(draft.apply(1, &Move::Take(102)), Err(Refusal::HaveEnough));
}

#[test]
fn nothing_is_taken_or_dealt_while_a_seat_is_empty() {
    for how in [How::Order, How::Dealt] {
        let settings = settings(2, Some(4), By::Host, how, Order::Snake);
        let mut draft = Draft::new(settings, cube(5), 3).unwrap();
        draft.fill();
        draft.vacate();
        assert_eq!(draft.waiting(), [0]);
        draft.apply(0, &Move::Lay(cube(4))).unwrap();
        assert!(draft.view().taken.is_empty() && draft.waiting().is_empty());
        assert_eq!(draft.apply(0, &Move::Take(100)), Err(Refusal::SeatEmpty));
        draft.fill();
        assert_eq!(draft.is_over(), how == How::Dealt);
    }
}
