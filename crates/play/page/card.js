// One card as the table draws it, read out of a seat's view.
import { BEARER, powers, RING } from "./status.js";
import { esc } from "./text.js";

const fact = (o, name) => o.facts?.[name]?.value;
const link = (o, name) => o.links?.find((l) => l.name === name)?.to;

export const who = (view, seat) => (seat === view.you ? "You" : (view.players[seat]?.name ?? ""));

export function read(view, id) {
  const o = view.objects[id];
  const down = fact(o, "face_down") !== undefined;
  const types = o.looks.types ?? [];
  const pictures = down ? null : fact(o, "pictures");
  const knownPictures = down && o.card ? fact(o, "pictures") : null;
  const knownPrinted = down && o.card ? fact(o, "printed") : null;
  const set = fact(o, "printed_pt"); // what was printed, once power and toughness are set by hand
  const looks = [o.looks.power, o.looks.toughness];
  const base = down && !set ? ["2", "2"] : looks;
  const printed = down ? ["2", "2"] : (set ?? looks);
  const back = fact(o, "back_face"), second = pictures?.second;
  return {
    id: Number(id),
    place: o.place,
    owner: o.owner,
    controller: o.controller,
    token: o.kind === "token",
    emblem: o.kind === "emblem",
    // Of what is on the stack, what is no card.
    ability: o.kind === "ability",
    copied: o.kind === "copy",
    commander: fact(o, "commander") !== undefined,
    planeswalker: !down && types.includes("Planeswalker"),
    down,
    twoFaced: fact(o, "other_face") !== undefined,
    // Its second spell and what kind of card has one, and whether that is what it is now.
    second: second ? { kind: second.kind, name: second.looks.name, types: second.looks.types } : null,
    asSecond: Boolean(back && second),
    // The side not showing, of a card with a picture on each.
    otherFull: pictures?.back ? (back ? pictures.image : pictures.back) : null,
    targets: (o.links ?? []).filter((l) => l.name === "targets").map((l) => l.to),
    source: link(o, "source")?.object ?? null,
    name: down ? "Face down" : o.looks.name || o.card?.name || "",
    types: down ? [] : types,
    land: !down && types.includes("Land"),
    creature: down || types.includes("Creature"),
    // Played, it goes to the stack.
    spell: !down && (types.includes("Instant") || types.includes("Sorcery")),
    // Dropped on a creature, it attaches.
    gear: !down && ["Equipment", "Aura", "Fortification"].some((t) => types.includes(t)),
    colors: o.looks.colors ?? [],
    abilities: o.looks.abilities ?? [],
    makes: down ? [] : (fact(o, "makes") ?? []),
    art: (back && pictures?.back_art) || pictures?.art || null,
    full: (back && pictures?.back) || pictures?.image || null,
    // Which card a face-down one is, for a seat that may know.
    known: down ? (o.card?.name ?? "") : "",
    knownTypes: down ? (knownPrinted?.types ?? []) : types,
    knownFull: (back && knownPictures?.back) || knownPictures?.image || null,
    knownPt: knownPrinted?.power != null ? [knownPrinted.power, knownPrinted.toughness] : null,
    revealed: fact(o, "revealed") ?? null,
    base: base[0] == null ? null : base,
    printed,
    setByHand: set !== undefined,
    boost: fact(o, "boost") ?? [0, 0],
    counters: o.counters ?? {},
    damage: o.damage ?? 0,
    tapped: o.tapped ?? false,
    marks: Object.entries(fact(o, "markers") ?? {}),
    // What the Ring gives it, if it bears it.
    ring: (fact(o, "markers") ?? {})[BEARER] ? powers(view.players[o.controller]?.counters?.[RING] ?? 0) : [],
    // What its text can make of a player.
    gives: pictures?.gives ?? [],
    creatureTypes: Object.values(fact(o, "creature_types") ?? {}),
    // The same markers whatever capitals they were typed in, to tell twins by.
    markKeys: Object.entries(fact(o, "markers") ?? {}).map(([name, lasts]) => [name.toLowerCase(), lasts]).sort(),
    // The same types whatever capitals they were typed in, to tell twins by.
    typeKeys: Object.keys(fact(o, "creature_types") ?? {}).sort(),
    note: fact(o, "note") ?? "",
    fresh: fact(o, "fresh") !== undefined,
    at: fact(o, "position") ?? null,
    host: link(o, "attached_to")?.object ?? null,
    attacking: link(o, "attacks") !== undefined,
    target: link(o, "attacks") ?? null,
    blocking: link(o, "blocks") !== undefined,
    // The attacker it blocks.
    blocks: link(o, "blocks")?.object ?? null,
    // To a card or a player: such a card has no place of its own on a board.
    attached: link(o, "attached_to") !== undefined,
  };
}

// The power and toughness one counter of this name gives, if its name reads as a signed pair such as
// +1/+0. A hyphen is read as a minus sign.
export function gives(name) {
  const found = name.match(/^([+−-]\d+)\s*\/\s*([+−-]\d+)$/);
  return found && found.slice(1).map((n) => Number(n.replace("−", "-")));
}

// What all of a card's counters give together.
const given = (c) =>
  Object.entries(c.counters).reduce((sum, [name, n]) => {
    const each = gives(name);
    return each ? sum.map((x, i) => x + each[i] * n) : sum;
  }, [0, 0]);

export const sign = (n) => (n < 0 ? "−" : "+") + Math.abs(n);

// What counters and this turn's changes add to power and toughness, whether or not the card has any.
export const gained = (c) => given(c).map((n, i) => n + c.boost[i]);

// What the power and toughness come to, from everything the players have put on the card.
export function size(c) {
  if (!c.base) return null;
  const more = gained(c);
  const now = c.base.map((x, i) => (parseInt(x) || 0) + more[i]);
  const printed = c.printed.map((x) => parseInt(x) || 0);
  const plain = !given(c).some(Boolean) && !c.boost[0] && !c.boost[1] && !c.setByHand;
  return { text: plain ? c.base : now, now, way: plain ? 0 : Math.sign(now[0] + now[1] - printed[0] - printed[1]) };
}

// The card itself, large. Its name and numbers lie under its picture, and show where that can't.
export function face(c) {
  if (!c || c.down) return `<div class="b"></div>`;
  const pt = size(c);
  // What is an ability, a copy or a card's second spell says so over the picture, which shows the whole card.
  const says = c.ability ? "Ability" : c.copied && !pt ? "Copy" : c.asSecond && !c.otherFull ? c.types.join(" · ") : "";
  const band = says ? `<div class="band"><b>${esc(c.name)}</b>${esc(says)}</div>` : "";
  return `<b>${esc(c.name)}</b>${pt ? `<i>${esc(pt.text.join("/"))}</i>` : ""}${c.full ? `<img src="${esc(c.full)}" alt="" draggable="false">` : ""}${band}`;
}

// Like `face`, but for a face-down card in a browser or shown window when this seat may know it.
export function knownFace(c) {
  if (!c) return `<div class="b"></div>`;
  if (!c.down) return face(c);
  if (!c.known) return `<div class="b"></div>`;
  return `<b>${esc(c.known)}</b>${c.knownPt ? `<i>${esc(c.knownPt.join("/"))}</i>` : ""}${c.knownFull ? `<img src="${esc(c.knownFull)}" alt="" draggable="false">` : ""}`;
}

// A seat's cards in one zone, from the bottom of the pile up: null where this seat may not know.
export function pile(view, zone, seat) {
  const seen = Object.entries(view.objects).filter(([, o]) => o.zone === zone && o.owner === seat);
  const unseen = view.unseen.filter((u) => u.zone === zone && u.owner === seat).reduce((n, u) => n + u.count, 0);
  const cards = Array(seen.length + unseen).fill(null);
  for (const [id, o] of seen) cards[o.place] = read(view, id);
  return cards;
}

// Everything that is going on with a card, in words: each small badge has its line here.
export function story(view, c) {
  const lines = [], pt = size(c), add = (text, cls = "") => lines.push(`<li class="${cls}">${esc(text)}</li>`);
  const boosted = c.boost.some(Boolean);
  const counted = given(c).some(Boolean);
  if (pt && (pt.way || counted || c.setByHand || c.damage || boosted)) add(`${pt.now.join("/")}${c.printed[0] != null ? ` (printed ${c.printed.join("/")})` : ""}`, "h");
  if (c.known) add(c.known, "h");
  if (c.creatureTypes.length) add(`Creature types: ${c.creatureTypes.join(", ")}`);
  Object.entries(c.counters).forEach(([name, n]) => add(`${n} ${name} counter${n === 1 ? "" : "s"}`));
  if (boosted) add(`${sign(c.boost[0])}/${sign(c.boost[1])}`, "t");
  if (c.setByHand && c.base) add(`Set to ${c.base.join("/")} by hand`);
  if (c.damage) add(`${c.damage} damage this turn`, "r");
  c.marks.forEach(([name, lasts]) => add(lasts === "turn" ? name : `Gained: ${name}`, lasts === "turn" ? "t" : ""));
  c.ring.forEach((power) => add(power));
  for (const [id, o] of Object.entries(view.objects)) if (link(o, "attached_to")?.object === c.id) add(`Wearing ${read(view, id).name}`);
  if (c.target) add(`Attacking ${c.target.player !== undefined ? who(view, c.target.player) : view.objects[c.target.object] ? read(view, c.target.object).name : ""}`, "r");
  if (c.blocking) add("Blocking", "b");
  if (c.fresh) add("Arrived this turn");
  if (c.owner !== c.controller) add(c.owner === view.you ? "You own this" : `${who(view, c.owner)} owns this`);
  if (c.note) add(c.note);
  return lines.join("");
}

// The commander's picture stands for its owner, where this seat may know it.
export function portraits(view) {
  const found = {};
  for (const o of Object.values(view.objects)) {
    const art = fact(o, "commander") !== undefined && fact(o, "face_down") === undefined && fact(o, "pictures")?.art;
    if (art) found[o.owner] ??= art;
  }
  return found;
}
