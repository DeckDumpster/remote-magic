//! Booster and pick-2 drafts by the thousand, hidden-card checks, visit bounds, and refusals.

use std::collections::{BTreeMap, BTreeSet};

use draft::Seat;
use draft::booster::{
    BOOSTER_SIZE, COMMONS, CardId, Draft, Entry, Move, Rarity, Refusal, Settings, UNCOMMONS,
    max_boosters,
};
use draft::chance::Chance;

/// A cube with `commons`, `uncommons`, `rares`, `mythics` single-copy entries (or spread across
/// entries with varying copy counts).
fn pool(commons: u32, uncommons: u32, rares: u32, mythics: u32) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut next = 0usize;
    let mut add = |rarity: Rarity, mut count: u32| {
        let mut copies = 1u32;
        while count > 0 {
            let take = copies.min(count);
            entries.push(Entry {
                card: next,
                rarity,
                copies: take,
            });
            next += 1;
            count -= take;
            copies = (copies % 3) + 1;
        }
    };
    add(Rarity::Common, commons);
    add(Rarity::Uncommon, uncommons);
    add(Rarity::Rare, rares);
    add(Rarity::Mythic, mythics);
    entries
}

fn rarity_of(entries: &[Entry], card: usize) -> Rarity {
    entries[card].rarity
}

/// Checks every seat's view so no seat is ever shown a card outside its front booster and its own
/// taken pile before the draft ends, and that its round/waiting counts stay consistent.
fn check_views(draft: &Draft, seats: u8, entries: &[Entry]) {
    let over = draft.is_over();
    let mut seen_front_ids = BTreeSet::new();
    let mut all_taken_ids = BTreeSet::new();
    for seat in 0..seats {
        let view = draft.view(seat);
        assert_eq!(view.over, over);
        if !over {
            assert!(
                view.pools.is_empty(),
                "seat {seat} saw pools before the draft was over"
            );
        }
        // Every card taken by a seat is unique across all seats.
        for card in &view.taken {
            assert!(
                all_taken_ids.insert(card.id),
                "card {} in two seats' taken piles",
                card.id
            );
        }
        // No card can be at the front of two seats' queues at once.
        for card in &view.booster {
            assert!(seen_front_ids.insert(card.id));
            assert!(card.card < entries.len());
        }
        // No booster is shown when queued == 0, and one is shown when queued > 0.
        assert_eq!(view.booster.is_empty(), view.queued == 0);
        assert_eq!(view.progress[usize::from(seat)].waiting, view.queued);
        assert_eq!(view.progress[usize::from(seat)].taken, view.taken.len());
    }
    // No card in any seat's front booster has already been taken by any seat.
    assert!(seen_front_ids.is_disjoint(&all_taken_ids));
}

/// Plays one draft to its end with seats acting in random order, checking booster composition,
/// card conservation, hidden views, and invalid moves at every step.
fn play(settings: Settings, entries: &[Entry], seed: u64, chance: &mut Chance) {
    let seats = settings.seats;
    let each = usize::from(settings.boosters);
    let mut draft = Draft::new(settings, entries, seed).unwrap();

    // Before seats fill, nobody sees any booster and nobody can pick.
    for seat in 0..seats {
        let view = draft.view(seat);
        assert!(view.booster.is_empty());
        assert_eq!(view.queued, 0);
        assert_eq!(
            draft.apply(seat, &Move::Pick(vec![0])),
            Err(Refusal::NotStarted)
        );
    }
    draft.fill();

    // Track every freshly opened booster (15 cards) to check composition: 11C, 3U, 1R/M.
    let mut checked_openings = 0usize;
    let mut seen_opening_round = vec![0u8; usize::from(seats)];
    let mut check_opening = |draft: &Draft, seat: Seat| {
        let view = draft.view(seat);
        let s = usize::from(seat);
        if !view.booster.is_empty() && view.pick == 1 && seen_opening_round[s] == view.round {
            seen_opening_round[s] += 1;
            checked_openings += 1;
            assert_eq!(view.booster.len(), BOOSTER_SIZE);
            let count = |r| {
                view.booster
                    .iter()
                    .filter(|c| rarity_of(entries, c.card) == r)
                    .count()
            };
            assert_eq!(count(Rarity::Common), COMMONS);
            assert_eq!(count(Rarity::Uncommon), UNCOMMONS);
            assert_eq!(count(Rarity::Rare) + count(Rarity::Mythic), 1);
        }
    };

    while !draft.is_over() {
        check_views(&draft, seats, entries);
        for seat in 0..seats {
            check_opening(&draft, seat);
        }

        let waiting = draft.waiting();
        assert!(!waiting.is_empty(), "{settings:?}: stuck before end");

        // Try a stray illegal move and ensure nothing changes and no card leaks.
        let before = draft.clone();
        let stray = chance.below(usize::from(seats)) as Seat;
        let stray_view = draft.view(stray);
        if stray_view.booster.is_empty() {
            let err = draft.apply(stray, &Move::Pick(vec![0])).unwrap_err();
            assert!(matches!(err, Refusal::NoBooster | Refusal::Done));
        } else {
            // Try picking a card id outside the booster.
            let outside = (seats as u32 * settings.boosters as u32 * BOOSTER_SIZE as u32) + 5;
            let mut bad = vec![outside; stray_view.need];
            if stray_view.need == 2 {
                bad[0] = stray_view.booster[0].id;
            }
            assert_eq!(
                draft.apply(stray, &Move::Pick(bad)),
                Err(Refusal::NotInBooster)
            );
            // Try picking a duplicate card id when 2 are needed.
            if stray_view.need == 2 {
                let dup = stray_view.booster[0].id;
                assert_eq!(
                    draft.apply(stray, &Move::Pick(vec![dup, dup])),
                    Err(Refusal::NotInBooster)
                );
            }
        }
        assert_eq!(draft, before);

        // Pick from a random waiting seat, possibly taking several waiting boosters in a row to
        // simulate players coming and going at different times.
        let seat = waiting[chance.below(waiting.len())];
        let burst = 1 + chance.below(3);
        for _ in 0..burst {
            check_opening(&draft, seat);
            let view = draft.view(seat);
            if view.booster.is_empty() {
                break;
            }
            // Check later-round boosters don't appear before this round is finished.
            let before_round = view.round;
            let mut ids: Vec<CardId> = view.booster.iter().map(|c| c.id).collect();
            chance.shuffle(&mut ids);
            ids.truncate(view.need);
            draft.apply(seat, &Move::Pick(ids)).unwrap();
            assert!(draft.is_sound(entries.len()));
            check_views(&draft, seats, entries);
            // Once the last card of a booster is picked, the seat moves to the next round.
            if view.booster.len() == view.need {
                assert_eq!(draft.view(seat).round, before_round + 1);
            } else {
                assert_eq!(draft.view(seat).round, before_round);
            }
        }
    }

    assert_eq!(checked_openings, usize::from(seats) * each);
    assert!(draft.waiting().is_empty());
    check_views(&draft, seats, entries);

    // Every card is in one place, equal numbers per seat, and cube copy counts respected.
    let final_view = draft.view(0);
    assert_eq!(final_view.pools.len(), usize::from(seats));
    let mut all_ids = BTreeSet::new();
    let mut copies_used: BTreeMap<usize, u32> = BTreeMap::new();
    for seat in 0..seats {
        let pool = &final_view.pools[usize::from(seat)];
        assert_eq!(pool.len(), each * BOOSTER_SIZE);
        assert_eq!(draft.view(seat).taken, *pool);
        assert_eq!(draft.view(seat).pools, final_view.pools);
        for card in pool {
            assert!(all_ids.insert(card.id), "card in two places");
            *copies_used.entry(card.card).or_default() += 1;
        }
    }
    assert_eq!(all_ids.len(), usize::from(seats) * each * BOOSTER_SIZE);
    for (card, used) in copies_used {
        assert!(
            used <= entries[card].copies,
            "dealt more copies than cube holds"
        );
    }
}

#[test]
fn thousands_of_random_drafts_across_seats_kinds_and_boosters() {
    let entries = pool(260, 80, 22, 6);
    let mut chance = Chance::new(1);
    for seats in 2..=4u8 {
        for picks in [1u8, 2] {
            for boosters in 3..=5u8 {
                let settings = Settings {
                    seats,
                    boosters,
                    picks,
                };
                for _ in 0..150 {
                    let seed = chance.below(1 << 30) as u64;
                    play(settings, &entries, seed, &mut chance);
                }
            }
        }
    }
}

#[test]
fn two_players_never_there_together_need_at_most_twelve_visits_in_pick_two() {
    let entries = pool(100, 30, 10, 4);
    let settings = Settings {
        seats: 2,
        boosters: 3,
        picks: 2,
    };
    let mut draft = Draft::new(settings, &entries, 7).unwrap();
    draft.fill();

    let mut visits = [0usize; 2];
    let mut current: Seat = 0;
    while !draft.is_over() {
        assert!(
            draft.waiting_boosters(current) > 0,
            "seat {current} expected a waiting booster"
        );
        visits[usize::from(current)] += 1;
        // Take every pick that waits during this visit.
        loop {
            let view = draft.view(current);
            if view.booster.is_empty() {
                break;
            }
            let ids: Vec<CardId> = view.booster.iter().take(view.need).map(|c| c.id).collect();
            draft.apply(current, &Move::Pick(ids)).unwrap();
        }
        current = 1 - current;
    }
    assert!(
        visits[0] <= 12 && visits[1] <= 12,
        "visits were {visits:?}, expected at most 12 each"
    );
}

#[test]
fn short_cubes_are_refused_with_the_right_number_and_exact_cubes_deal_in_full() {
    let settings = Settings {
        seats: 2,
        boosters: 3,
        picks: 2,
    };
    // Short of commons (65 / 11 = 5).
    assert_eq!(
        Draft::new(settings, &pool(65, 30, 10, 2), 1).unwrap_err(),
        "that's 6 boosters, and the cube makes 5"
    );
    // Short of uncommons (100 / 11 = 9, 17 / 3 = 5).
    assert_eq!(
        Draft::new(settings, &pool(100, 17, 10, 2), 1).unwrap_err(),
        "that's 6 boosters, and the cube makes 5"
    );
    // Short of rares and mythics combined (3 + 2 = 5).
    assert_eq!(
        Draft::new(settings, &pool(100, 30, 3, 2), 1).unwrap_err(),
        "that's 6 boosters, and the cube makes 5"
    );
    // Short with 0 mythics and 5 rares.
    assert_eq!(
        Draft::new(settings, &pool(100, 30, 5, 0), 1).unwrap_err(),
        "that's 6 boosters, and the cube makes 5"
    );

    // Exact cubes deal in full — including all rares, all mythics, or mixed.
    for (rares, mythics) in [(6, 0), (0, 6), (5, 1), (1, 5)] {
        let entries = pool(66, 18, rares, mythics);
        assert_eq!(max_boosters(&entries), 6);
        let mut draft = Draft::new(settings, &entries, 42).unwrap();
        let mut chance = Chance::new(99);
        play(settings, &entries, 42, &mut chance);
        draft.fill();
        assert!(draft.is_sound(entries.len()));
    }

    // Invalid seat/booster/pick counts.
    assert_eq!(
        Draft::new(
            Settings {
                seats: 1,
                boosters: 3,
                picks: 1
            },
            &pool(100, 30, 10, 2),
            1
        )
        .unwrap_err(),
        "a draft is for two to four players"
    );
    assert_eq!(
        Draft::new(
            Settings {
                seats: 2,
                boosters: 2,
                picks: 1
            },
            &pool(100, 30, 10, 2),
            1
        )
        .unwrap_err(),
        "each player opens 3 to 5 boosters"
    );
    assert_eq!(
        Draft::new(
            Settings {
                seats: 2,
                boosters: 6,
                picks: 1
            },
            &pool(200, 60, 20, 4),
            1
        )
        .unwrap_err(),
        "each player opens 3 to 5 boosters"
    );
}

#[test]
fn same_seed_makes_the_same_boosters_and_vacating_keeps_boosters_for_the_next_player() {
    let entries = pool(100, 30, 10, 4);
    let settings = Settings {
        seats: 2,
        boosters: 3,
        picks: 1,
    };
    let mut a = Draft::new(settings, &entries, 12345).unwrap();
    let mut b = Draft::new(settings, &entries, 12345).unwrap();
    assert_eq!(a, b);
    a.fill();
    b.fill();
    assert_eq!(a.view(0).booster, b.view(0).booster);
    assert_eq!(a.view(1).booster, b.view(1).booster);

    // Seat 0 picks once (passing to seat 1), then seat 1 is vacated before moving.
    let pick0 = a.view(0).booster[0].id;
    let seat1_first = a.view(1).booster.clone();
    a.apply(0, &Move::Pick(vec![pick0])).unwrap();
    assert!(a.has_moved(0));
    assert!(!a.has_moved(1));
    assert_eq!(a.waiting_boosters(1), 2);

    a.vacate();
    assert!(a.waiting().is_empty());
    assert_eq!(a.waiting_boosters(0), 0);
    assert_eq!(a.waiting_boosters(1), 0);
    assert_eq!(a.apply(0, &Move::Pick(vec![0])), Err(Refusal::SeatEmpty));

    // When seat 1 is refilled, the newcomer gets seat 1's boosters (its own + the passed one).
    a.fill();
    assert_eq!(a.waiting_boosters(1), 2);
    assert_eq!(a.view(1).booster, seat1_first);
}

#[test]
fn later_round_boosters_wait_unseen_until_the_player_finishes_their_round() {
    let entries = pool(100, 30, 10, 4);
    let settings = Settings {
        seats: 2,
        boosters: 3,
        picks: 2,
    };
    let mut draft = Draft::new(settings, &entries, 11).unwrap();
    draft.fill();

    // Alternate picks until seat 1 finishes round 0 and picks from round 1 while seat 0 still has
    // 1 card left in round 0.
    let pick_all = |draft: &mut Draft, seat: Seat| loop {
        let view = draft.view(seat);
        if view.booster.is_empty() {
            break;
        }
        let ids: Vec<CardId> = view.booster.iter().take(view.need).map(|c| c.id).collect();
        draft.apply(seat, &Move::Pick(ids)).unwrap();
    };
    for _ in 0..4 {
        pick_all(&mut draft, 0);
        pick_all(&mut draft, 1);
    }
    // After 4 visits each, seat 1 finished round 0 and passed a round-1 booster to seat 0,
    // while seat 0 still has the 1-card booster of round 0.
    let view0 = draft.view(0);
    assert_eq!(view0.round, 0);
    assert_eq!(view0.queued, 1);
    assert_eq!(view0.booster.len(), 1);
    assert_eq!(draft.view(1).round, 1);
    assert_eq!(draft.view(1).queued, 0);

    // Finishing round 0 opens seat 0's round-1 booster and exposes the passed one behind it.
    let last = view0.booster[0].id;
    draft.apply(0, &Move::Pick(vec![last])).unwrap();
    let next0 = draft.view(0);
    assert_eq!(next0.round, 1);
    assert_eq!(next0.pick, 1);
    assert_eq!(next0.queued, 2);
    assert_eq!(next0.booster.len(), BOOSTER_SIZE);
}

#[test]
fn boosters_pass_left_right_left_across_rounds() {
    let entries = pool(120, 36, 12, 4);
    let settings = Settings {
        seats: 3,
        boosters: 3,
        picks: 2,
    };
    let mut draft = Draft::new(settings, &entries, 5).unwrap();
    draft.fill();

    // Round 0 passes left (0 -> 1), Round 1 passes right (0 -> 2), Round 2 passes left (0 -> 1).
    for (round, expected_next) in [(0u8, 1u8), (1, 2), (2, 1)] {
        assert_eq!(draft.view(0).round, round);
        assert_eq!(draft.view(0).pass_to, expected_next);
        let opened: BTreeSet<CardId> = draft.view(0).booster.iter().map(|c| c.id).collect();
        let picked: Vec<CardId> = draft.view(0).booster.iter().take(2).map(|c| c.id).collect();
        draft.apply(0, &Move::Pick(picked.clone())).unwrap();
        // `expected_next` picks from its own booster, then receives seat 0's remaining 13 cards.
        let own: Vec<CardId> = draft
            .view(expected_next)
            .booster
            .iter()
            .take(2)
            .map(|c| c.id)
            .collect();
        draft.apply(expected_next, &Move::Pick(own)).unwrap();
        let passed: BTreeSet<CardId> = draft
            .view(expected_next)
            .booster
            .iter()
            .map(|c| c.id)
            .collect();
        let mut expected_passed = opened;
        for id in picked {
            expected_passed.remove(&id);
        }
        assert_eq!(passed, expected_passed, "round {round} pass direction");
        // Finish this round for all 3 seats before checking the next round.
        while (0..3).any(|s| draft.view(s).round == round) {
            for s in 0..3 {
                let v = draft.view(s);
                if v.round == round && !v.booster.is_empty() {
                    let ids: Vec<CardId> = v.booster.iter().take(v.need).map(|c| c.id).collect();
                    draft.apply(s, &Move::Pick(ids)).unwrap();
                }
            }
        }
    }
}
