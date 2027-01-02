// What a draft is, with nothing of the page in it, so that check-rules.mjs can play thousands of them.
export const EACH = 2; // packs to a player
export const shuffle = (list, random = Math.random) => {
  const out = [...list];
  for (let i = out.length - 1; i > 0; i--) { const j = Math.floor(random() * (i + 1)); [out[i], out[j]] = [out[j], out[i]]; }
  return out;
};
// Whose pick each pick is. Snake turns round at the end of every round, turns does not.
export const orderOf = (kind, seats, first = 0) =>
  Array.from({ length: EACH }, (_, round) => {
    const row = Array.from({ length: seats }, (_, i) => (first + i) % seats);
    return kind === "snake" && round % 2 ? row.reverse() : row;
  }).flat();

// Boosters by rarity: 11 commons, 3 uncommons and a rare, a mythic one time in eight. Every card is its own object.
export function boosters(cards, count, random = Math.random) {
  const sheet = (rarity) => shuffle(cards.filter((c) => c.rarity === rarity).flatMap((c) => Array(c.qty).fill(c)), random);
  const sheets = { common: sheet("common"), uncommon: sheet("uncommon"), rare: sheet("rare"), mythic: sheet("mythic") };
  let id = 0;
  return Array.from({ length: count }, () => [...sheets[random() < 1 / 8 ? "mythic" : "rare"].splice(0, 1), ...sheets.uncommon.splice(0, 3), ...sheets.common.splice(0, 11)].map((card) => ({ ...card, qty: 1, id: id++ })));
}
// As many boosters as the cube's commons allow.
export const most = (cards) => Math.floor(cards.filter((c) => c.rarity === "common").reduce((n, c) => n + c.qty, 0) / 11);

// Solomon: one player parts the cards into two piles, the other takes whichever they like, and the first has the rest.
// Then the other way round.
export class Solomon {
  constructor(cards, first = 0, size = 8) {
    this.deck = [...cards]; this.size = size; this.rounds = Math.ceil(cards.length / size); this.round = 0;
    this.taken = [[], []]; this.splitter = first; this.over = false; this.deal();
  }
  deal() {
    this.cards = this.deck.splice(0, this.size); this.piles = null; this.over = !this.cards.length;
  }
  get turn() { return this.piles ? 1 - this.splitter : this.splitter; }
  split(ids) {
    this.piles = [this.cards.filter((c) => ids.includes(c.id)), this.cards.filter((c) => !ids.includes(c.id))];
  }
  choose(pile) {
    this.taken[1 - this.splitter].push(...this.piles[pile]); this.taken[this.splitter].push(...this.piles[1 - pile]);
    this.splitter = 1 - this.splitter; this.round++; this.deal();
  }
}

// Booster draft: everyone takes `picks` cards from the booster in front of them, and then all pass at once, left for
// the first booster, right for the second, and so on.
export class Booster {
  constructor(packs, seats, picks) {
    this.packs = [...packs]; this.seats = seats; this.picks = picks; this.rounds = packs.length / seats; this.round = -1;
    this.taken = Array.from({ length: seats }, () => []); this.over = false; this.open();
  }
  open() {
    this.round++; this.hands = this.packs.splice(0, this.seats); this.pickNo = 1; this.chosen = {}; this.over = !this.hands.length;
  }
  get need() { return Math.min(this.picks, this.hands[0].length); }
  get turn() { return this.hands.findIndex((_, seat) => !this.chosen[seat]); }
  pick(seat, ids) {
    const cards = this.hands[seat].filter((c) => ids.includes(c.id));
    if (cards.length !== this.need || this.chosen[seat]) throw new Error("not a pick this seat can make");
    this.chosen[seat] = cards;
    if (this.turn >= 0) return;
    const by = this.round % 2 ? this.seats - 1 : 1, kept = this.hands.map((hand, s) => hand.filter((c) => !this.chosen[s].includes(c)));
    for (let s = 0; s < this.seats; s++) { this.taken[s].push(...this.chosen[s]); this.hands[(s + by) % this.seats] = kept[s]; }
    this.chosen = {}; this.pickNo++;
    if (!this.hands[0].length) this.open();
  }
}

// How a friend's seat plays in the mock-up: rarer first, and more and more in the colours it has.
const WORTH = { common: 1, uncommon: 1.5, rare: 2.4, mythic: 2.8 };
export const value = (card, have) => WORTH[card.rarity] + (card.colors.length ? card.colors.reduce((n, c) => n + have.filter((h) => h.colors.includes(c)).length, 0) / card.colors.length : have.length / 3) * 0.12;
export const favourites = (cards, have, n) => [...cards].sort((a, b) => value(b, have) - value(a, have)).slice(0, n).map((c) => c.id);
export const worthOf = (cards, have) => cards.reduce((n, c) => n + value(c, have), 0);
export function part(cards, have, random = Math.random) {
  const piles = [[], []];
  for (const card of [...cards].sort((a, b) => value(b, have) - value(a, have))) piles[worthOf(piles[0], have) + random() * 0.8 <= worthOf(piles[1], have) + random() * 0.8 ? 0 : 1].push(card);
  return piles[0].map((c) => c.id);
}

export const BASICS = { W: "Plains", U: "Island", B: "Swamp", R: "Mountain", G: "Forest" };
// Lands for a deck of 40, shared out by the colours of its costs.
export function lands(deck, size = 40) {
  const pips = Object.keys(BASICS).map((c) => [c, deck.reduce((n, card) => n + card.cost.split(c).length - 1, 0)]);
  const all = pips.reduce((n, [, p]) => n + p, 0), want = Math.max(0, size - deck.length);
  if (!all) return Object.fromEntries(pips.map(([c]) => [c, 0]));
  const shares = pips.map(([c, p]) => ({ c, n: Math.floor((want * p) / all), rest: ((want * p) / all) % 1 }));
  let left = want - shares.reduce((n, s) => n + s.n, 0);
  for (const s of [...shares].sort((a, b) => b.rest - a.rest)) if (left-- > 0) s.n++;
  return Object.fromEntries(shares.map((s) => [s.c, s.n]));
}
// A playable deck out of what was drafted, for a friend's seat and for anyone in a hurry: the two deepest colours.
export function build(cards, want = 23) {
  const worth = { common: 1, uncommon: 1.4, rare: 2, mythic: 2.2 };
  const fits = (two) => cards.filter((c) => c.colors.every((x) => two.includes(x)));
  const pairs = Object.keys(BASICS).flatMap((a, i, all) => all.slice(i + 1).map((b) => [a, b]));
  const score = (two) => fits(two).reduce((n, c) => n + worth[c.rarity], 0);
  const best = pairs.sort((a, b) => score(b) - score(a))[0];
  const order = (list) => list.sort((a, b) => worth[b.rarity] + (b.type.includes("Creature") ? 0.5 : 0) - worth[a.rarity] - (a.type.includes("Creature") ? 0.5 : 0) || a.cmc - b.cmc);
  // Too few cards in two colours are made up from the others.
  const inTwo = fits(best);
  return [...order([...inTwo]), ...order(cards.filter((c) => !inTwo.includes(c)))].slice(0, want).map((c) => c.id);
}
