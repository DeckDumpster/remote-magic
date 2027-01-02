// Attacking, blocking and pointing: what the menu and keys offer, choosing what is meant with a
// click, and the arrows.
import { who } from "../card.js";
import { hint } from "../hint.js";
import { drawn, keys, menu } from "../lists.js";
import * as play from "../play.js";
import { redraw, shut, ui } from "../table.js";
import { esc } from "../text.js";
import "./cast.js";
import { bearer } from "./status.js";
import "./menu.js";

const $ = (q) => document.querySelector(q), $$ = (q) => [...document.querySelectorAll(q)];
const FADE = 4000; // how long a pointing arrow stays

const yours = (ids) => ids.filter((id) => play.onBoard(id) && play.card(id).controller === ui.view.you);
const attackers = () => Object.keys(ui.view.objects).filter(play.onBoard).map(play.card).filter((c) => c.attacking);
const rivals = () => Object.keys(ui.view.players).map(Number).filter((seat) => seat !== ui.view.you && !ui.view.players[seat].out);
const walker = (id) => play.onBoard(id) && play.card(id).planeswalker && rivals().includes(play.card(id).controller);

export function aim(mode, ids, text) {
  ui.aiming = { mode, ids, text };
  shut();
  redraw();
}

// What was clicked while aiming: a card or a player.
export function hit(target) {
  const { mode, ids } = ui.aiming, id = target.object;
  if (mode === "attack") {
    if (id === undefined ? !rivals().includes(target.player) : !walker(id)) return hint("Click an opponent's portrait, or their planeswalker.");
    play.attack(ids, target);
  } else if (mode === "attach") {
    if (id === undefined) return hint("Click the card to attach it to.");
    if (ids.includes(id)) return hint("Pick a different card.");
    play.attach(ids, id);
  } else if (mode === "bearer") {
    if (!bearer(id)) return;
  } else if (mode === "block") {
    if (id === undefined || !play.card(id).attacking) return hint("Click a creature that is attacking.");
    play.block(ids, id);
  } else {
    if (ids.includes(id)) return hint("Pick a different card.");
    play.point(ids[0], target);
  }
  ui.aiming = null;
  redraw();
}

// With one opponent there is no choosing, unless they have a planeswalker.
function startAttack(picked) {
  const ids = yours(picked), seats = rivals();
  if (!ids.length) return hint("Point at a card of yours, or select some.");
  const walkers = Object.keys(ui.view.objects).map(Number).some(walker);
  if (seats.length === 1 && !walkers) {
    shut();
    return play.attack(ids, { player: seats[0] });
  }
  aim("attack", ids, walkers ? "Click the player or planeswalker to attack." : "Click the player to attack.");
}

function startBlock(picked) {
  const ids = yours(picked);
  if (!ids.length) return hint("Point at a card of yours, or select some.");
  aim("block", ids, "Click the attacker to block.");
}

const button = (name, label, key) => `<button data-do="${name}">${label}${key ? `<kbd>${key}</kbd>` : ""}</button>`;
const mine = ({ ids, out }) => out && yours(ids).length === ids.length;
menu.splice(
  menu.findIndex((m) => m.name === "tap") + 1,
  0,
  { name: "attack", offer: (ctx) => mine(ctx) && button("attack", "Attack", "A"), run: ({ ids }) => startAttack(ids), keeps: true },
  { name: "withdraw", offer: ({ ids, out }) => out && ids.every((id) => play.card(id).attacking) && button("withdraw", "Leave combat", ""), run: ({ ids }) => play.withdraw(ids) },
  { name: "block", offer: (ctx) => mine(ctx) && attackers().some((c) => c.controller !== ui.view.you) && button("block", "Block…", "B"), run: ({ ids }) => startBlock(ids), keeps: true },
);

// The card picked, or else the one under the pointer.
let mouse = null;
const chosen = () => {
  if (ui.sel.size) return [...ui.sel];
  const tile = mouse && document.elementFromPoint(...mouse)?.closest(".tile");
  return tile ? [Number(tile.dataset.ids.split(",").at(-1))] : [];
};
for (const [key, says, run] of [["a", "Attack", startAttack], ["b", "Block", startBlock], ["i", "Put an ability on the stack", (ids) => (ids.length === 1 ? play.ability(ids[0]) : hint("Point at the card whose ability it is."))]])
  keys.push({
    key,
    says,
    run: (event) => {
      if (!ui.view || event.ctrlKey || event.metaKey || event.altKey) return;
      run(chosen());
      return true;
    },
  });

// Before anything else that a click on a portrait would do.
addEventListener(
  "click",
  (event) => {
    const face = ui.aiming && event.target.closest(".face");
    if (!face) return;
    event.stopPropagation();
    hit({ player: Number(face.dataset.face) });
  },
  true,
);

// ---- arrows ----
// Where a card comes to rest, though it is still in the air towards there.
const rest = (e) => {
  const flights = e.getAnimations().filter((a) => a.id.startsWith("fly")), was = flights.map((a) => a.currentTime);
  // Just short of the end, so that none counts as finished.
  for (const a of flights) a.currentTime = a.effect.getComputedTiming().endTime - 0.01;
  const r = e.getBoundingClientRect();
  flights.forEach((a, n) => (a.currentTime = was[n]));
  return r;
};
const middle = (e) => {
  const r = rest(e);
  return [r.x + r.width / 2, r.y + r.height / 2];
};
const elementOf = (id) => $$("#table .tile[data-ids], #stack .sc").find((e) => e.dataset.ids.split(",").includes(String(id)));
const portrait = (seat) => $(`#table [data-face="${seat}"]`);
// A card's element, or its controller's portrait while their board is a strip.
const cardEnd = (id) => elementOf(id) ?? (ui.view.objects[id] && portrait(ui.view.objects[id].controller));
const targetEnd = (to) => (to.player === undefined ? elementOf(to.object) : portrait(to.player));
const named = (to) => (to.player === undefined ? to.object : `player:${to.player}`);
const edge = (e, [, y]) => {
  const r = rest(e);
  return [r.x + r.width / 2, y < r.y + r.height / 2 ? r.y + 6 : r.bottom - 6];
};
const short = ([a, b], [c, d], by) => {
  const n = Math.hypot(c - a, d - b) || 1;
  return [c - ((c - a) / n) * by, d - ((d - b) / n) * by];
};
const path = (kind, colour, from, to, [a, b], [c, d]) =>
  `<path class="l" data-kind="${kind}" data-from="${esc(from)}" data-to="${esc(to)}" stroke="${colour}" d="M${a} ${b}Q${(a + c) / 2 + (d - b) * 0.12} ${(b + d) / 2 - Math.abs(c - a) * 0.12} ${c} ${d}"/>`;

function arrows() {
  const out = new Map();
  for (const c of attackers().filter((c) => !blocked(c.id))) {
    const from = cardEnd(c.id), to = targetEnd(c.target);
    if (!from || !to) continue;
    const a = edge(from, middle(to));
    out.set(`${a} ${named(c.target)}`, path("attack", "#ff5a4a", c.id, named(c.target), a, short(a, middle(to), to.offsetWidth / 2 + 8)));
  }
  for (const c of Object.keys(ui.view.objects).filter(play.onBoard).map(play.card).filter((c) => c.blocking)) {
    const from = cardEnd(c.id), to = cardEnd(c.blocks);
    if (!from || !to) continue;
    const a = edge(from, middle(to)), b = edge(to, middle(from));
    const line = Math.hypot(a[0] - b[0], a[1] - b[1]) > 46 ? path("block", "#9cc8ff", c.id, c.blocks, a, b) : "";
    out.set(`block ${c.id}`, `${line}<g class="clash" data-from="${c.id}" data-to="${c.blocks}" transform="translate(${(a[0] + b[0]) / 2} ${(a[1] + b[1]) / 2})"><circle r="17"/><path d="M-8-8 7 7M8-8-7 7M3 8l5-5M-3 8l-5-5"/></g>`);
  }
  for (const [id, o] of Object.entries(ui.view.objects)) {
    if (o.zone !== "stack") continue;
    const c = play.card(id), from = elementOf(id);
    // An ability is joined to the card it is of.
    const of = c.source !== null && elementOf(c.source);
    if (from && of) out.set(`source ${id}`, path("source", "#f0c565", id, c.source, middle(from), middle(of)));
    for (const to of c.targets) {
      const end = targetEnd(to);
      if (from && end) out.set(`target ${id} ${named(to)}`, path("target", "#4cc9e0", id, named(to), middle(from), middle(end)));
    }
  }
  ui.pointed = ui.pointed.filter((p) => p.till > Date.now());
  ui.pointed.forEach((p, n) => {
    const from = elementOf(p.from), to = targetEnd(p.to);
    if (from && to) out.set(`point ${n}`, path("point", "#4cc9e0", p.from, named(p.to), middle(from), middle(to)));
  });
  if (ui.aiming && mouse)
    for (const id of ui.aiming.ids) {
      const from = elementOf(id);
      if (from) out.set(`aim ${id}`, path("aim", ui.aiming.mode === "attack" ? "#ff5a4a" : "#4cc9e0", id, "", middle(from), mouse));
    }
  $("#arrows g").innerHTML = [...out.values()].join("");
}
const blocked = (id) => Object.values(ui.view.objects).some((o) => o.links?.some((l) => l.name === "blocks" && l.to.object === id));

// A card has been pointed at something.
export function pointed({ from, to }) {
  // Something on the stack keeps its arrows.
  if (ui.view.objects[from]?.zone === "stack") return;
  ui.pointed.push({ from, to, till: Date.now() + FADE });
  arrows();
  setTimeout(arrows, FADE + 50);
}

addEventListener("pointermove", (event) => {
  mouse = [event.clientX, event.clientY];
  if (ui.aiming) arrows();
});

drawn.push(() => {
  const mode = ui.aiming?.mode;
  for (const face of $$("#table .face")) face.classList.toggle("aimable", (mode === "attack" && rivals().includes(Number(face.dataset.face))) || mode === "point");
  for (const tile of $$("#table .tile[data-ids]")) {
    const id = Number(tile.dataset.ids.split(",").at(-1));
    tile.classList.toggle("aimable", mode === "point" || (mode === "attack" && walker(id)) || (mode === "bearer" && play.card(id).creature && play.card(id).controller === ui.aiming.seat) || (mode === "block" && play.card(id).attacking) || (mode === "attach" && !ui.aiming.ids.includes(id)));
  }
  arrows();
});
