// The mouse: a click opens a card's menu or spreads its pile, shift-click taps, Cmd-click or a box
// picks several, and a drag moves a card between zones, along a board or onto a creature. While
// something is being aimed, a click on a card says which. A finger does what the mouse does.
import { face } from "../card.js";
import { spots } from "../field.js";
import { endMove, moveAlong, raised } from "../hand.js";
import * as motion from "../motion.js";
import * as play from "../play.js";
import { redraw, shut, ui } from "../table.js";
import { tile } from "../tile.js";
import { hit } from "./combat.js";
import { at as menuAt, choose, playing } from "./menu.js";

const $ = (q) => document.querySelector(q), $$ = (q) => [...document.querySelectorAll(q)];
export const SLOP = 6; // how far a press moves before it is a drag
const PEEK = 62; // the height kept at the bottom for the hand
const LIFT = 30; // how far a card held near its top is lifted before it leaves the hand
const PAST = 30; // how far past an end of the hand a card is still held in it: the piles are not far beyond
const WIDE = 1.12;
const table = $("#table"), box = $("#box"), pop = $("#pop");
const idsOf = (el) => el.dataset.ids.split(",").map(Number);

// What is being held: cards, or an empty part of a board for a box.
let held = null;

// Equipment and the like is dropped on a creature to attach it; anything else, on an attacker to
// block it.
const attaches = (c) => c.gear && !c.creature;
function aims(id) {
  const c = play.card(id);
  if (!play.onBoard(id)) return [];
  const others = Object.entries(ui.view.objects).filter(([other, o]) => o.zone === "battlefield" && Number(other) !== id).map(([other]) => play.card(other));
  if (attaches(c)) return others.filter((o) => o.creature && o.id !== c.host).map((o) => o.id);
  return others.filter((o) => o.attacking && o.controller !== c.controller).map((o) => o.id);
}

// Where something dragged can be let go: a pile, a board or your hand.
function dropAt(x, y) {
  const under = document.elementFromPoint(x, y);
  const stack = under?.closest(".pile");
  if (stack) {
    const [zone, seat] = stack.dataset.pile.split(":");
    return { el: stack, zone, seat: Number(seat) };
  }
  const field = under?.closest(".field");
  if (field) return { el: field, zone: "battlefield", seat: Number(field.closest(".seat").dataset.seat) };
  const hand = under?.closest("#hand");
  return hand ? { el: hand, zone: "hand", seat: ui.view.you } : null;
}
const targetAt = (x, y) => document.elementFromPoint(x, y)?.closest(".tile.target");
const clearOver = () => $$("#hand.over,.field.over,.pile.over,.tile.over").forEach((e) => e.classList.remove("over"));

table.addEventListener("pointerdown", (e) => {
  // A second finger is not another hand.
  if (!e.isPrimary || e.button || !ui.view || e.target.closest("button,.pile")) return;
  pop.hidden = true;
  const el = e.target.closest(".tile,.sc") ?? e.target.closest(".slot")?.firstElementChild;
  if (el?.dataset.ids) {
    const all = idsOf(el), picked = all.some((i) => ui.sel.has(i)), r = el.getBoundingClientRect();
    held = { pointer: e.pointerId, el, all, ids: picked ? [...ui.sel] : [all.at(-1)], one: !picked, alone: e.altKey, grab: [e.clientX - r.x - r.width / 2, e.clientY - r.y - r.height / 2], w0: el.matches(".tile") ? el.offsetWidth : 0, x: e.clientX, y: e.clientY, shift: e.shiftKey, add: e.metaKey || e.ctrlKey };
  } else if (e.target.closest(".field")) held = { pointer: e.pointerId, x: e.clientX, y: e.clientY };
});

// The card under the pointer while it is dragged: as it lies on a board, or as it is held in a hand, which is large while
// the hand is raised.
function ghost(look) {
  const id = held.ids[0], c = play.card(id);
  const w = look === "tile" ? held.w0 || [...(spots.get(ui.view.you)?.values() ?? [])][0]?.w || 130 : look === "raised" ? raised().w : 134, h = look === "tile" ? w / WIDE : w * 1.395;
  if (!held.w0 && look !== "raised") held.grab = [0, 0];
  const ids = held.one && !held.alone ? held.all : held.ids;
  document.body.insertAdjacentHTML("beforeend", look === "tile" ? tile(ids, c, { x: 0, y: 0, w, z: 70, cls: "ghost", portraits: ui.portraits, names: ui.names }) : `<div class="hc ghost" style="--hw:${w}px">${face(c)}</div>`);
  held.ghost?.remove();
  Object.assign(held, { look, w, h, ghost: document.body.lastElementChild });
  delete held.ghost.dataset.ids;
}

addEventListener("pointermove", (e) => {
  if (e.pointerId !== held?.pointer) return;
  if (!held.going && Math.hypot(e.clientX - held.x, e.clientY - held.y) < SLOP) return;
  held.going = true;
  if (!held.ids) {
    const left = Math.min(held.x, e.clientX), top = Math.min(held.y, e.clientY);
    box.hidden = false;
    Object.assign(box.style, { left: `${left}px`, top: `${top}px`, width: `${Math.abs(e.clientX - held.x)}px`, height: `${Math.abs(e.clientY - held.y)}px` });
    return;
  }
  if (!held.ids.every((id) => ui.view.objects[id])) return;
  // One of your hand can be moved along it. The hand stays raised until the card is lifted out of it or taken past its
  // end; then it goes down, and shows what it covered.
  const own = held.ids.length === 1 && ui.view.objects[held.ids[0]].zone === "hand";
  if (own && !held.ghost) held.line = Math.min(raised().line, held.y - LIFT);
  const r = $("#hand").getBoundingClientRect();
  held.raised = own && held.line !== undefined && e.clientY > held.line && e.clientX > r.left - PAST && e.clientX < r.right + PAST;
  if (!held.raised) {
    held.line = undefined;
    document.body.classList.add("dragging");
  }
  const look = held.raised ? "raised" : e.clientY > innerHeight - PEEK ? "hand" : "tile";
  if (held.look !== look) ghost(look);
  held.along = own && (held.raised || dropAt(e.clientX, e.clientY)?.zone === "hand");
  if (held.along) moveAlong(held.ids[0], e.clientX - held.grab[0]);
  else endMove(false);
  held.el.style.opacity = held.along ? "" : 0.25;
  held.ghost.style.left = `${e.clientX - held.grab[0] - held.w / 2}px`;
  held.ghost.style.top = `${e.clientY - held.grab[1] - held.h / 2}px`;
  clearOver();
  if (held.raised) return;
  // The table may have been drawn again since the last move.
  const targets = aims(held.ids[0]);
  $$("#table .tile[data-ids]").forEach((t) => t.classList.toggle("target", targets.includes(idsOf(t).at(-1))));
  (targetAt(e.clientX, e.clientY) ?? dropAt(e.clientX, e.clientY)?.el)?.classList.add("over");
});

// Slides cards along their board by what the pointer has moved.
function slide(h, seat, field) {
  const seen = spots.get(seat), r = field.getBoundingClientRect(), sign = seat === ui.view.you ? 1 : -1;
  const dx = (sign * h.dx) / r.width, dy = (sign * h.dy) / r.height;
  const lead = h.all.at(-1), whole = h.one && !h.alone ? h.all : h.ids;
  const ids = whole.filter((id) => seen.has(id) && !play.card(id).attached);
  if (!ids.length) return redraw();
  const goal = new Map(ids.map((id) => {
    const p = seen.get(id);
    return [id, [play.within((p.fx ?? p.x) + dx, 0.02, 0.98), play.within((p.fy ?? p.y) + dy, 0.03, 0.97)]];
  }));
  // Several taken from one spread pile land as a pile, and the rest closes up.
  if (ui.fan.has(lead) && goal.has(lead)) ids.forEach((id) => ui.fan.has(id) && goal.set(id, goal.get(lead)));
  shut();
  motion.dropped({ ids, by: [h.dx, h.dy] });
  // Let go on top of its twin, it joins the pile.
  const like = (a, b) => (a.token || a.land) && JSON.stringify([a.name, a.tapped, a.counters, a.typeKeys, a.owner]) === JSON.stringify([b.name, b.tapped, b.counters, b.typeKeys, b.owner]);
  for (const id of ids) {
    const twin = play.board(seat).find((c) => !goal.has(c.id) && c.at && like(play.card(id), c) && Math.abs(c.at[0] - goal.get(id)[0]) < 0.03 && Math.abs(c.at[1] - goal.get(id)[1]) < 0.08);
    if (twin) goal.set(id, twin.at);
  }
  play.slide(seat, [...goal]);
}

// Where on a board what was dragged was let go, the way that board's own player sees it.
function spotOn(h, e, { el, seat }) {
  const r = el.getBoundingClientRect(), x = (e.clientX - h.grab[0] - r.x) / r.width, y = (e.clientY - h.grab[1] - r.y) / r.height;
  const [u, v] = seat === ui.view.you ? [x, y] : [1 - x, 1 - y];
  return [play.within(u, 0.02, 0.98), play.within(v, 0.03, 0.97)];
}

function drop(h, e, spot, target) {
  const you = ui.view.you;
  if (!h.ids.every((id) => ui.view.objects[id])) return redraw();
  const first = play.card(h.ids[0]), from = ui.view.objects[h.ids[0]].zone;
  // What goes somewhere starts from where it was let go.
  const letGo = (ids) => motion.dropped({ ids, at: [e.clientX - h.grab[0], e.clientY - h.grab[1]], w: h.w, rot: h.w0 && ui.view.objects[h.ids[0]].tapped ? 9 : 0 });
  const ids = h.one && !h.alone ? h.all : h.ids;
  if (target && attaches(first)) {
    letGo(h.ids);
    return play.attach(h.ids, target);
  }
  if (target) {
    shut();
    letGo(ids);
    return play.block(ids, target);
  }
  // A large cast card let go anywhere but a pile or the hand is set aside, on this screen alone.
  if (from === "stack" && (!spot || spot.zone === "battlefield")) {
    const [x, y] = ui.aside.get(first.id) ?? [0, 0];
    ui.aside.set(first.id, [x + e.clientX - h.x, y + e.clientY - h.y]);
    letGo([first.id]);
    return redraw();
  }
  if (!spot) return redraw();
  if (spot.zone === from && spot.seat === first.controller) {
    if (from !== "battlefield") return redraw();
    const blockers = ids.filter((i) => play.card(i).blocking);
    if (blockers.length) {
      shut();
      letGo(blockers);
      return play.unblock(blockers);
    }
    if (first.host !== null) {
      letGo(h.ids);
      return play.takeOff(h.ids, spotOn(h, e, spot));
    }
    return slide({ ...h, dx: e.clientX - h.x, dy: e.clientY - h.y }, spot.seat, spot.el);
  }
  shut();
  redraw();
  const into = (place) => () => {
    letGo(ids);
    play.move(ids, "library", { place });
  };
  if (spot.zone === "library") return choose("Into the library", [["Top", into("top")], ["Bottom", into("bottom")]], [e.clientX, e.clientY]);
  const at = spot.zone === "battlefield" && play.arranged(spot.seat) ? spotOn(h, e, spot) : undefined;
  letGo(ids);
  if (spot.zone === "battlefield" && spot.seat === you && ids.length === 1 && from === "hand") return playing(ids[0], at, [e.clientX, e.clientY]);
  play.move(ids, spot.zone, { seat: spot.seat, at });
}

function click(h) {
  const one = h.all.at(-1), o = ui.view.objects[one];
  if (o && ui.aiming) return hit({ object: one });
  if (!o || o.zone === "stack") return;
  if (h.add && o.zone === "battlefield") {
    const on = ui.sel.has(one);
    if (h.all.length > 1) ui.fan = new Set(h.all);
    for (const id of ui.sel) if (!play.onBoard(id)) ui.sel.delete(id);
    if (on && h.all.length === 1) ui.sel.delete(one);
    else ui.sel.add(one);
  } else if (h.shift && o.zone === "battlefield" && o.controller === ui.view.you) {
    return play.tap(ui.sel.size > 1 && ui.sel.has(one) ? [...ui.sel] : [one]);
  } else {
    const open = ui.sel.size === 1 && h.all.some((i) => ui.sel.has(i));
    if (open) ui.fan.clear();
    else if (h.all.length > 1) ui.fan = new Set(o.zone === "battlefield" ? h.all : []);
    else if (!ui.fan.has(one)) ui.fan.clear();
    ui.sel = new Set(open ? [] : [one]);
    if (o.zone === "hand") {
      const r = h.el.getBoundingClientRect();
      menuAt.hand = r.x + r.width / 2;
    }
  }
  menuAt.card = one;
  redraw();
}

// Puts down whatever is held and leaves the table as it was, but for a card to keep where it is in the hand. Says what
// was held.
export function putDown(keep = false, at) {
  const h = held;
  held = null;
  if (!h) return h;
  endMove(Boolean(keep), at);
  h.ghost?.remove();
  document.body.classList.remove("dragging");
  $$(".target").forEach((t) => t.classList.remove("target"));
  clearOver();
  if (h.el) h.el.style.opacity = "";
  box.hidden = true;
  return h;
}
// The browser has taken the touch for itself.
addEventListener("pointercancel", (e) => e.pointerId === held?.pointer && putDown());

addEventListener("pointerup", (e) => {
  if (e.pointerId !== held?.pointer) return;
  // Look before the menu comes back, or it catches the card.
  const dragged = held.going && held.ids, b = box.getBoundingClientRect();
  const along = dragged && held.along && ui.view.objects[held.ids[0]];
  const target = dragged && !along ? targetAt(e.clientX, e.clientY) : null;
  const spot = dragged ? dropAt(e.clientX, e.clientY) : null;
  // A finger is gone once it lifts; a mouse is still there.
  const h = putDown(along, e.pointerType === "touch" ? undefined : e.clientX);
  if (along) {
    motion.dropped({ ids: h.ids, at: [e.clientX - h.grab[0], e.clientY - h.grab[1]], w: h.w, rot: 0 });
    return redraw();
  }
  if (h.going && !h.ids) {
    shut();
    menuAt.card = null;
    const inside = $$(".field .tile").filter((t) => {
      const r = t.getBoundingClientRect();
      return r.left < b.right && r.right > b.left && r.top < b.bottom && r.bottom > b.top;
    });
    ui.sel = new Set(inside.flatMap(idsOf));
    return redraw();
  }
  if (h.going) return drop(h, e, spot, target && idsOf(target).at(-1));
  if (h.ids) return click(h);
  if (ui.sel.size || ui.fan.size || ui.aiming) {
    ui.aiming = null;
    shut();
    redraw();
  }
});

// A double click plays the card in hand that its first click was on: the hand moves as it opens, so
// the second can find another card under the pointer.
let first;
table.addEventListener("mousedown", (e) => {
  if (e.detail < 2) first = e.target.closest(".slot")?.firstElementChild?.dataset.ids;
});
table.addEventListener("dblclick", (e) => {
  if (!ui.view?.objects[first]) return;
  shut();
  playing(Number(first), undefined, [e.clientX, e.clientY]);
});

addEventListener("click", (e) => {
  // A choice that opened another has already left the page.
  if (!e.target.isConnected) return;
  if (!e.target.closest("#table, #pop, [data-settings]")) pop.hidden = true;
});
