// What a player does to the table: each sends its action and shows it at once.
import { pile, read, who } from "./card.js";
import { act, ask, log, now, outs } from "./connect.js";
import { spots } from "./field.js";
import * as guess from "./guess.js";
import { hint } from "./hint.js";
import { BLESSING } from "./status.js";
import { ui } from "./table.js";

export const ADVENTURE = "On an adventure", PREPARED = "Prepared";
export const card = (id) => read(ui.view, id);
export const onBoard = (id) => ui.view.objects[id]?.zone === "battlefield";
export const board = (seat) => Object.entries(ui.view.objects).filter(([, o]) => o.zone === "battlefield" && o.controller === seat).map(([id]) => card(id));
export const arranged = (seat) => board(seat).some((c) => c.at);
export const within = (v, lo, hi) => Math.max(lo, Math.min(hi, v));

// Moves cards into a zone, to `at` on an arranged board if one is named, each further one a step on.
export function move(ids, zone, { seat = ui.view.you, place = "top", at, down = false, other = false } = {}) {
  if (!ids.length) return;
  const spot = zone === "battlefield" && at, to = { seat, zone, place: spot ? { spot: { at, others: [] } } : place, face_down: down, other };
  // Each further card lands a step on, unless it joins the pile of the one before, as the table has it.
  let next = spot, last = null;
  const each = spot ? ids.map((id) => {
    const c = card(id);
    if (last && !((c.land || c.token) && last.name === c.name)) next = next.map((v) => Math.min(1, v + 0.02));
    last = c;
    return next;
  }) : [];
  for (const id of ids) ui.sel.delete(id);
  act({ move: { from: { cards: ids }, to } }, guess.move(ids, to, each));
}

// Plays or casts a card: an instant or sorcery to the stack, unless face down. On an arranged board it
// is shown first, and the place it finds is sent.
// `other` plays its second spell or side.
export function play(id, at, down = false, other = false) {
  const c = card(id), you = ui.view.you, types = other ? c.second.types : c.types;
  const zone = !down && types.some((t) => t === "Instant" || t === "Sorcery") ? "stack" : "battlefield";
  if (zone === "stack" || at || !arranged(you)) return move([id], zone, { at, down, other });
  const to = { seat: you, zone, place: "top", face_down: down, other };
  let found = null;
  ui.sel.delete(id);
  act(
    () => {
      const spot = spots.get(you)?.get(now(id));
      if (spot) found = [within(spot.x, 0, 1), within(spot.y, 0, 1)];
      return { move: { from: { cards: [id] }, to: found ? { ...to, place: { spot: { at: found, others: [] } } } : to } };
    },
    (view, renamed) => guess.move([id], to, [found])(view, renamed),
  );
}

export function draw(n = 1) {
  const you = ui.view.you, left = pile(ui.view, "library", you).length, count = Math.min(n, left);
  if (!count) return;
  act({ move: { from: { top: { seat: you, count } }, to: { seat: you, zone: "hand", place: "top" } } }, guess.draw(left - count));
}

export const look = (count = null) => act({ look: { count } });

export const send = (cards) => (cards.length ? act({ send: { cards } }, guess.send(cards)) : Promise.resolve({ ok: true }));

export const reveal = () => act("reveal");

export const stop = (last) => act({ stop: last });

export const shuffle = (seat = ui.view.you) => act({ shuffle: seat }, guess.shuffle(seat));

export const show = (what, to = null) => act({ show: { what, to } });

export function tap(ids, tapped = ids.some((id) => !card(id).tapped)) {
  if (ids.length) act({ card: { cards: ids, change: { tap: tapped } } }, guess.tap(ids, tapped));
}

export function untapAll() {
  tap(board(ui.view.you).filter((c) => c.tapped && !c.marks.some(([name]) => name === "Doesn't untap")).map((c) => c.id), false);
}

export function count(ids, by, name = "+1/+1") {
  const has = (id) => card(id).counters[name] ?? 0;
  const on = by > 0 ? ids : ids.filter(has);
  if (on.length) act({ card: { cards: on, change: { counter: { name, delta: by } } } }, guess.counter(on, name, on.map((id) => has(id) + by)));
}

const change = (cards, what, guessed) => {
  if (cards.length) act({ card: { cards, change: what } }, guessed);
};

// Until end of turn: power and toughness, and damage.
export function boost(ids, power, toughness) {
  const to = ids.map((id) => [card(id).boost[0] + power, card(id).boost[1] + toughness]);
  change(ids, { boost: { power, toughness } }, guess.boost(ids, to));
}

export function damage(ids, by) {
  const on = by > 0 ? ids : ids.filter((id) => card(id).damage);
  change(on, { damage: by }, guess.damage(on, on.map((id) => card(id).damage + by)));
}

export function mark(ids, name, until_end_of_turn) {
  change(ids, { mark: { name, until_end_of_turn } }, guess.mark(ids, name, until_end_of_turn ? "turn" : "lasting"));
}

export function unmark(ids, name) {
  change(ids, { unmark: { name } }, guess.mark(ids, name, null));
}

export const hasType = (id, name) => card(id).creatureTypes.some((type) => type.toLowerCase() === name.toLowerCase());

// Creature types, given to those without and taken off those with.
export function addType(ids, name) {
  const on = ids.filter((id) => !hasType(id, name));
  change(on, { add_type: { name } }, guess.creatureType(on, name, true));
}

export function removeType(ids, name) {
  const on = ids.filter((id) => hasType(id, name));
  change(on, { remove_type: { name } }, guess.creatureType(on, name, false));
}

export function note(ids, text) {
  change(ids, { note: text || null }, guess.note(ids, text));
}

export function setPt(ids, pt) {
  change(ids, { set_pt: pt });
}

export function turnOver(ids) {
  change(ids, "turn_over");
}

export function faceDown(ids, down) {
  change(ids.filter((id) => card(id).down !== down), { face_down: down });
}

export function control(ids, seat) {
  change(ids.filter((id) => card(id).controller !== seat), { control: seat });
}

export function copy(ids) {
  for (const of of ids) act({ make: { copy: { seat: ui.view.you, of, count: 1 } } });
}

// `token` is the id one of your deck's has in your list, or a plain one's name.
export function deckToken(token, count) {
  act({ make: { deck_token: { seat: ui.view.you, token, count } } });
}

export function token(name, count) {
  const looks = { name, mana_cost: "", colors: [], types: [], power: null, toughness: null, abilities: [] };
  act({ make: { token: { seat: ui.view.you, looks, count } } });
}

export function emblem(name, text) {
  act({ make: { emblem: { seat: ui.view.you, name, text, count: 1 } } });
}

export function life(seat, delta) {
  if (delta) act({ player: { life: { seat, delta } } }, guess.life(seat, ui.view.players[seat].life + delta));
}

export function playerCounter(seat, name, delta) {
  const to = (ui.view.players[seat].counters?.[name] ?? 0) + delta;
  if (to >= 0) act({ player: { counter: { seat, name, delta } } }, guess.playerCounter(seat, name, to));
}

// `commander` is the id the game names it by.
export function commanderDamage(seat, commander, delta) {
  if (delta < 0 && !ui.view.players[seat].facts?.commander_damage?.value?.[commander]) return;
  act({ player: { commander_damage: { seat, commander, delta } } });
}

// The one monarch, or nobody.
export const monarch = (seat) => act({ player: { monarch: { seat } } });
export const tempt = (seat, bearer = null) => act({ player: { tempt: { seat, bearer } } });
export const blessing = (seat, has) => act({ player: { counter: { seat, name: BLESSING, delta: has ? 1 : -1 } } });

export const out = (seat) => act({ player: { out: { seat } } });

// Puts back the line that took a player out.
export function backIn(seat) {
  if (outs.has(seat)) act({ undo: { line: outs.get(seat) } });
}

export const chance = (what) => act({ chance: what });

// Takes cards off what they are attached to; on an arranged board each lands at `at`.
export function takeOff(ids, at) {
  act({ card: { cards: ids, change: { take_off: at } } }, guess.takeOff(ids, at));
}

export function attach(ids, host) {
  act({ card: { cards: ids, change: { attach: { object: host } } } }, guess.attach(ids, host));
}

// `cards` are [id, spot] on the board of `seat`.
export function slide(seat, cards) {
  const moving = new Set(cards.map(([id]) => id)), seen = spots.get(seat);
  const others = arranged(seat) ? [] : board(seat).filter((c) => !moving.has(c.id) && !c.attached && seen.has(c.id)).map((c) => [c.id, [seen.get(c.id).x, seen.get(c.id).y].map((v) => within(v, 0, 1))]);
  act({ slide: { seat, cards, others } }, guess.slide(seat, cards, others));
}

export function tidy() {
  const you = ui.view.you;
  if (arranged(you)) act({ tidy: you }, guess.tidy(you));
}

// Says who goes first. The cards are the server's to deal.
export function first(seat) {
  act({ first: seat });
}

// Nothing of it can be guessed.
export function mulligan() {
  act("mulligan");
}

// Keeps your opening hand.
export function keep() {
  act("keep");
}

// `target` is a player or a planeswalker, as the action has it.
export function attack(ids, target) {
  if (ids.length) act({ combat: { attack: { cards: ids, target } } }, guess.attack(ids, target));
}

export function block(ids, attacker) {
  if (ids.length) act({ combat: { block: { cards: ids, attacker } } }, guess.block(ids, attacker));
}

export function unblock(ids) {
  act({ combat: { unblock: { cards: ids } } }, guess.unblock(ids));
}

// Out of the attack, and still tapped if attacking tapped it.
export function withdraw(ids) {
  act({ combat: { withdraw: { cards: ids } } }, guess.withdraw(ids));
}

export function endCombat() {
  act({ combat: "end" }, guess.endCombat());
}

// What is on the stack keeps a target it is pointed at, until pointed at it again.
export function point(from, at) {
  const c = card(from), same = (to) => JSON.stringify(to) === JSON.stringify(at);
  act({ point: { card: from, at } }, ui.view.objects[from].zone === "stack" ? guess.target(from, at, !c.targets.some(same)) : undefined);
}

export const ability = (of) => act({ make: { ability: { of } } });

// A copy of a spell, or of the second spell of a prepared creature.
export const copySpell = (of, second = false) => act({ make: { spell: { of, second } } });

// Puts away what has resolved: an adventure waits in exile for its card to be cast, and an omen is shuffled in.
export function resolve(id) {
  const c = card(id), kind = c.asSecond && !c.copied && c.second.kind;
  if (kind === "omen") {
    move([id], "library");
    return shuffle(c.owner);
  }
  if (kind !== "adventure") return move([id], "graveyard");
  move([id], "exile");
  act(() => ({ card: { cards: [now(id)], change: { mark: { name: ADVENTURE, until_end_of_turn: false } } } }));
}

export function raiseTax(commander) {
  act({ player: { commander_tax: { commander, delta: 2 } } });
}

// Whether this seat may pass the turn of a player who has lost connection.
export const passable = () => {
  const { view } = ui, { active } = view.moment;
  return active !== view.you && ui.away.has(active) && !view.players[view.you].out;
};

export function nextTurn() {
  const { view } = ui, { active, turn } = view.moment;
  if (view.facts.opening) return hint("Who goes first has not been chosen yet.");
  if (view.facts.first_hands) return hint("Not everyone has kept a hand yet.");
  if (active !== view.you && !passable()) return hint(`It is ${who(view, active)}'s turn.`);
  const seats = Object.keys(view.players).map(Number).sort((a, b) => a - b), from = seats.indexOf(active);
  const next = [...seats.slice(from + 1), ...seats.slice(0, from + 1)].find((s) => !view.players[s].out);
  act("next_turn", guess.nextTurn(turn + 1, next));
}

// Leaves the game, for this seat alone.
export function leave() {
  act({ player: { out: { seat: ui.view.you } } });
}

// Changes your own name, at the table or while it waits for the game.
export const setName = (name) => act({ rename: name });

// Puts back a whole line of the log.
export const undoLine = (line) => act({ undo: { line } });

// Puts back the last thing done to each of these cards, newest first.
export async function undo(ids) {
  const infos = await Promise.all(ids.map(ask)), lines = new Map();
  if (infos.some((info) => info.reason === "lost")) return hint("Not while the connection is lost.");
  infos.forEach((info, n) => info.ok && lines.set(info.line, [...(lines.get(info.line) ?? []), now(ids[n])]));
  if (!lines.size) return hint("Nothing to undo on that card.");
  for (const [line, only] of [...lines].sort(([a], [b]) => b - a)) act({ undo: { line, only } });
}

// Lines with nothing left to put back.
const spent = new Set();
// Puts back the newest line not yet put back, whoever made it.
export async function undoLast() {
  const quiet = ["already_undone", "nothing_moved"];
  for (const { seq: line, undoes } of log.toReversed()) {
    // Only lines that did not undo another.
    if (undoes !== undefined || spent.has(line)) continue;
    const reply = await act({ undo: { line } }, undefined, quiet);
    if (reply.ok || quiet.includes(reply.reason)) spent.add(line);
    if (!quiet.includes(reply.reason)) return;
  }
  hint("Nothing to undo.");
}
