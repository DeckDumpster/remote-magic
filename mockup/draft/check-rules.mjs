// Plays thousands of drafts at random and checks that nothing is lost, doubled or stuck.
import assert from "node:assert/strict";
import { DATA } from "./data.js";
import { Booster, boosters, build, favourites, lands, most, orderOf, part, shuffle, Solomon } from "./rules.js";
const cube = DATA.cards.cards;
assert.deepEqual(orderOf("snake", 2), [0, 1, 1, 0]);
assert.deepEqual(orderOf("snake", 3, 1), [1, 2, 0, 0, 2, 1]);
assert.deepEqual(orderOf("turns", 3), [0, 1, 2, 0, 1, 2]);
const whole = (taken, n) => { assert.equal(taken.flat().length, n); assert.equal(new Set(taken.flat().map((c) => c.id)).size, n); };
const some = (cards, n) => shuffle(cards).slice(0, n).map((c) => c.id);
for (let n = 0; n < 1000; n++) {
  const packs = boosters(cube, 6), cards = shuffle(packs.flat()).slice(0, 80);
  for (const p of packs) assert.deepEqual([p.length, p.filter((c) => c.rarity === "common").length, p.filter((c) => c.rarity === "uncommon").length], [15, 11, 3]);
  for (const c of cube) assert.ok(packs.flat().filter((x) => x.name === c.name).length <= c.qty, c.name);
  const d = new Solomon(cards, n % 2); let rounds = 0;
  while (!d.over) { const who = d.splitter; d.split(n % 3 ? part(d.cards, d.taken[1 - who]) : some(d.cards, n % 9)); assert.equal(d.turn, 1 - who); d.choose(n % 2); rounds++; }
  assert.equal(rounds, 10); whole(d.taken, 80);
}
for (let n = 0; n < 1000; n++) {
  const seats = 2 + (n % 3), each = 3 + (n % 2), picks = 1 + (n % 2), d = new Booster(boosters(cube, seats * each), seats, picks);
  assert.ok(seats * each <= most(cube));
  while (!d.over) { const seat = d.turn; d.pick(seat, n % 5 ? favourites(d.hands[seat], d.taken[seat], d.need) : some(d.hands[seat], d.need)); }
  whole(d.taken, seats * each * 15);
  for (const hand of d.taken) { assert.equal(hand.length, each * 15); const ids = build(hand), deck = hand.filter((c) => ids.includes(c.id)); assert.equal(deck.length, 23); assert.equal(deck.length + Object.values(lands(deck)).reduce((a, b) => a + b, 0), 40); }
}
console.log("1000 Solomon and 1000 booster drafts: every card accounted for each time, every deck 40");
