// Stands in for page/connect.js: no server, one page, other players scripted. It answers what this
// round of the mock-up needs, and does anything else the way the page guesses it will look.
import { CARDS } from "./cards.js";

export const log = [], undone = new Set(), stays = new Set(), outs = new Map();
export const result = null;
const renamed = new Map();
export const now = (id) => (renamed.has(id) ? now(renamed.get(id)) : id);

const params = new URLSearchParams(location.search), scene = params.get("scene") ?? "start", seats = Number(params.get("seats") ?? 2);
const NAMES = ["Ann", "Bo", "Cy", "Dee"];
const DECK = ["Plains 294", "Plains 295", "Plains 296", "Mountain 303", "Mountain 304", "Plains 295", "Mountain 303", "Plains 294", "Freya Crescent 138", "Freya Crescent 138", "Rosa, Resolute White Mage 555", "Cloud, Planet's Champion 552", "Adelbert Steiner 422", "Dragoon's Lance 17", "Machinist's Arsenal 23", "Machinist's Arsenal 23", "Samurai's Katana 154", "White Mage's Staff 42", "White Auracite 41", "Fate of the Sun-Cryst 19"];

let next = 1, on = null, seq = 0;
const places = {};
const object = (key, zone, owner, more = {}) => {
  const c = CARDS[key], spot = `${zone}:${owner}`, { facts, ...rest } = more;
  places[spot] = (places[spot] ?? -1) + 1;
  const looks = { name: c.name, types: c.types, mana_cost: c.mana_cost, colors: c.colors, abilities: c.abilities, power: c.power, toughness: c.toughness };
  return [next++, { kind: "card", card: { name: c.name }, zone, owner, controller: owner, place: places[spot], looks, counters: {}, damage: 0, tapped: false, links: [], facts: { pictures: { value: { art: c.art, image: c.image } }, makes: { value: c.makes }, ...facts }, ...rest }];
};

const seated = Array.from({ length: seats }, (_, s) => s);
const base = {
  you: 0,
  moment: { turn: 0, active: null },
  players: Object.fromEntries(seated.map((s) => [s, { name: NAMES[s], life: 20, counters: {}, facts: {}, out: false }])),
  objects: {}, facts: {},
  unseen: seated.flatMap((s) => [{ zone: "library", owner: s, count: 53 }, ...(s ? [{ zone: "hand", owner: s, count: 7 }] : [])]),
};
const put = (...args) => {
  const [id, o] = object(...args);
  base.objects[id] = o;
  return id;
};
const hand = (keys) => keys.forEach((key) => put(key, "hand", 0));
const FIRST = ["Plains 294", "Freya Crescent 138", "Machinist's Arsenal 23", "Plains 296", "Rosa, Resolute White Mage 555", "Mountain 303", "Samurai's Katana 154"];

function deal() {
  for (const [id, o] of Object.entries(base.objects)) if (o.zone === "hand" && o.owner === 0) delete base.objects[id];
  places["hand:0"] = -1;
  const left = [...DECK];
  hand(Array.from({ length: 7 }, () => left.splice(Math.floor(Math.random() * left.length), 1)[0]));
}

function firstHands() {
  base.moment = { turn: 1, active: 0 };
  base.facts.first_hands = { value: { kept: [], mulligans: {} } };
}

if (scene === "start") base.facts.opening = { value: { rounds: [seated.map((s) => [s, 17 - 4 * s])], winner: 0 } };
if (["hand", "waiting"].includes(scene)) {
  hand(FIRST);
  firstHands();
  if (scene === "waiting") Object.assign(base.facts.first_hands.value, { kept: [0, ...seated.slice(2)], mulligans: { 1: 1 } });
}
if (scene === "board") {
  hand(["Samurai's Katana 154", "Rosa, Resolute White Mage 555", "Dragoon's Lance 17", "Plains 295", "White Mage's Staff 42"]);
  ["Plains 294", "Plains 295", "Plains 296", "Mountain 303", "Mountain 304"].forEach((key) => put(key, "battlefield", 0));
  put("Machinist's Arsenal 23", "battlefield", 0, { damage: 4, facts: { boost: { value: [1, 2] } } });
  put("Freya Crescent 138", "battlefield", 0, { damage: 1, facts: { boost: { value: [1, 2] }, markers: { value: { "Protection from red": "turn" } } } });
  put("Adelbert Steiner 422", "battlefield", 0, { facts: { markers: { value: { Lifelink: "lasting", Goaded: "lasting" } } } });
  base.unseen[0].count = 47;
  for (const s of seated.slice(1)) put("Swamp 300", "battlefield", s);
  if (seats > 2) for (const s of seated.slice(2)) ["Swamp 301", "Cloud, Planet's Champion 552"].forEach((key) => put(key, "battlefield", s));
  base.moment = { turn: 5, active: 0 };
}

const write = (by, text, event) => log.push({ seq: ++seq, by, text, event });
const show = (news) => on.show(structuredClone(base), news);
const later = (ms, run) => setTimeout(run, ms * Number(params.get("pace") ?? 1));

// Once every player has kept a hand the game begins.
function kept(seat) {
  const hands = base.facts.first_hands?.value;
  if (!hands || hands.kept.includes(seat)) return;
  hands.kept.push(seat);
  write(seat, `${seat ? NAMES[seat] : "You"} kept the hand`, "keep");
  if (hands.kept.length === seats) {
    delete base.facts.first_hands;
  }
  show({ by: seat });
}
// The others: the first takes one mulligan, and each keeps some seconds later.
function others() {
  later(3000, () => {
    const hands = base.facts.first_hands?.value;
    if (!hands) return;
    hands.mulligans[1] = 1;
    write(1, `${NAMES[1]} took a mulligan`, "mulligan");
    show({ by: 1 });
  });
  seated.slice(1).forEach((s) => later(5000 + 1500 * s, () => kept(s)));
}

export async function act(action, guess) {
  const asked = typeof action === "function" ? null : action;
  if (asked?.first !== undefined) {
    delete base.facts.opening;
    firstHands();
    base.moment.active = asked.first;
    hand(FIRST);
    others();
  } else if (asked === "mulligan") {
    deal();
    const hands = base.facts.first_hands.value;
    hands.mulligans[0] = (hands.mulligans[0] ?? 0) + 1;
    hands.kept = hands.kept.filter((s) => s !== 0);
    write(0, "You took a mulligan", "mulligan");
  } else if (asked === "keep") {
    kept(0);
    return { ok: true };
  } else if (!guess) {
    on.hint("This mock-up does not do that.");
    return { ok: false };
  }
  guess?.(base, now);
  if (guess) show({ by: 0, mine: true });
  else show({ by: 0 });
  if (typeof action === "function") action();
  return { ok: true };
}

export const ask = async () => ({ ok: false });
export const begin = async () => ({ ok: true });
export const end = async () => ({ ok: false });
export function connect(_, page) {
  on = page;
  show({ reset: true });
}
