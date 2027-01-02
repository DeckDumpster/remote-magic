// The whole table: your board, portrait, piles and hand at the bottom, the others left to right in
// turn order.
import { portraits as find, read, who } from "./card.js";
import { field } from "./field.js";
import { drawHand } from "./hand.js";
import { backs, hud, piles } from "./hud.js";
import { drawn } from "./lists.js";
import * as motion from "./motion.js";
import { dress, lay, paint } from "./paint.js";
import { picture } from "./text.js";

const $ = (q) => document.querySelector(q);
const PEEK = 62; // the height kept at the bottom for the hand
const SLIM = 104; // the width of an opponent's strip while another is zoomed in on

// What this screen alone is showing: the latest view, the opponents from left to right, and the one
// zoomed in on, if any.
// The cards picked, the pile spread out, and what the last draw worked out that dragging needs.
// What is being aimed, the arrows of pointing until they fade, and how far each large cast card has
// been dragged aside.
export const ui = { view: null, others: [], zoom: null, sel: new Set(), fan: new Set(), portraits: {}, names: {}, aiming: null, pointed: [], aside: new Map(), away: new Set(), over: false };
export const shut = () => {
  ui.sel.clear();
  ui.fan.clear();
};
// A card of this seat's that changed zones stays picked under its new id.
export function rename(from, to) {
  for (const set of [ui.sel, ui.fan]) if (set.delete(from)) set.add(to);
}
export const redraw = () => ui.view && draw(ui.view);
export const canZoom = (seat) => ui.others.length > 1 && ui.others.includes(seat) && !ui.view.players[seat].out;

// The cards of each seat's board, each with whatever is attached to it, on whichever board it is.
function boards(view) {
  const cards = Object.entries(view.objects).filter(([, o]) => o.zone === "battlefield").map(([id]) => read(view, id));
  cards.sort((a, b) => a.place - b.place || a.id - b.id);
  const ids = new Set(cards.map((c) => c.id)), attached = (c) => ids.has(c.host);
  const wearing = (id) => cards.filter((c) => c.host === id).flatMap((c) => [c, ...wearing(c.id)]);
  const blocked = new Set(cards.map((c) => c.blocks));
  for (const c of cards) c.blocked = blocked.has(c.id);
  const found = {};
  for (const c of cards.filter((c) => !attached(c))) (found[c.controller] ??= []).push(Object.assign(c, { worn: wearing(c.id) }));
  return found;
}

export function draw(view, news = {}) {
  const was = news.reset ? null : ui.view, before = motion.snapshot();
  ui.view = view;
  const seats = Object.keys(view.players).map(Number).sort((a, b) => a - b), you = view.you;
  const others = [...seats.slice(seats.indexOf(you) + 1), ...seats.slice(0, seats.indexOf(you))];
  const table = $("#table"), H = innerHeight, W = table.clientWidth, mid = Math.round(H * (seats.length > 2 ? 0.45 : 0.47)), mh = H - mid;
  ui.others = others;
  if (ui.zoom !== null && !canZoom(ui.zoom)) ui.zoom = null;
  document.body.style.setProperty("--peek", `${PEEK}px`);
  const on = boards(view), portraits = find(view);
  const names = { you, ...Object.fromEntries(seats.map((i) => [i, who(view, i)])) };
  Object.assign(ui, { portraits, names });
  for (const set of [ui.sel, ui.fan]) for (const id of set) if (!view.objects[id]) set.delete(id);
  const seatClass = (i) => `seat ${view.moment.active === i ? "active" : ""} ${view.players[i].out ? "out" : ""}`;

  const spans = {};
  let left = 0;
  for (const i of others) {
    const slim = ui.zoom !== null && ui.zoom !== i;
    const w = ui.zoom === null ? W / others.length : slim ? SLIM : W - SLIM * (others.length - 1);
    spans[i] = { x: left, w, slim };
    left += w;
  }
  // A board with blockers is laid out after the attackers they line up with, whose places `where`
  // gathers.
  const where = new Map(), laid = {}, late = (i) => (on[i] ?? []).some((c) => c.blocking);
  for (const i of [...others, you].sort((a, b) => late(a) - late(b))) {
    const mine = i === you, { x, w, slim } = mine ? { x: 0, w: W } : spans[i];
    laid[i] = slim ? [] : field(i, on[i] ?? [], w, mine ? mh - PEEK : mid - 64, { mine, portraits, names, sel: ui.sel, fan: ui.fan, where, left: x });
  }

  const opps = $("#opps");
  if (opps.children.length !== others.length) opps.innerHTML = others.map(() => `<section><div class="field"></div><div class="hud"></div><div class="piles"></div><div class="top-hand"></div></section>`).join("");
  const places = others.map((i, n) => {
    const section = opps.children[n], [f, h, p, b] = section.children;
    const { x, w, slim } = spans[i];
    const wide = w >= 1000, place = `left:${x}px;top:0;width:${w}px;height:${mid}px`;
    section.dataset.seat = i;
    if (slim) section.dataset.zoom = i;
    else delete section.dataset.zoom;
    dress(section, `${seatClass(i)} ${slim ? "slim" : wide ? "wide" : ""}`, place);
    dress(f, "field", "top:64px");
    lay(f, laid[i]);
    const portrait = hud(view, i, wide ? 92 : 50, portraits, canZoom(i) ? { on: ui.zoom === i, key: n + 1 } : null, { away: ui.away.has(i), over: ui.over }), fan = backs(view, i);
    // A strip stacks the hand under the name; a board has it in the middle of its top edge.
    paint(h, portrait + (slim ? fan : ""));
    paint(b, slim ? "" : fan);
    paint(p, piles(view, i));
    return [i, place];
  });

  const me = $("#me");
  if (!me.children.length) me.innerHTML = `<section><div class="field"></div><div class="hud" style="left:14px;bottom:18px"></div><div id="turnplace"></div><div class="piles"></div></section>`;
  const section = me.firstElementChild, [mf, mhud, , mpiles] = section.children, place = `left:0;right:0;top:${mid}px;height:${mh}px`;
  section.dataset.seat = you;
  dress(section, seatClass(you), place);
  dress(mf, "field", `bottom:${PEEK}px`);
  lay(mf, laid[you]);
  paint(mhud, hud(view, you, 92, portraits, null, { over: ui.over }));
  paint(mpiles, piles(view, you));

  places.push([you, place]);
  paint($("#mats"), places.map(([i, s]) => `<div style="${s}"><div class="mat" style="${picture(portraits[i])}"></div></div>`).join(""));
  drawHand(view, W);
  drawn.forEach((after) => after());
  motion.play(before, was, view, news);
}
