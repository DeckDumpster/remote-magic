// The longer card menu: right-click on a card or a pile's top card, or More in the short menu. It
// works on anyone's cards and on all those picked at once, showing the first one's numbers, and
// stays open for what often takes several goes.
import { gives, pile, who } from "../card.js";
import { now } from "../connect.js";
import { hint } from "../hint.js";
import { topOf } from "../hud.js";
import { ICON, MARKS } from "../icons.js";
import { menu } from "../lists.js";
import * as play from "../play.js";
import { redraw, shut, ui } from "../table.js";
import { COUNTERS } from "../tile.js";
import { esc, tip } from "../text.js";
import { aim } from "./combat.js";
import { choose, openPop, repaint, rivals, stepper, undoInfo } from "./menu.js";

const $ = (q) => document.querySelector(q);
const pop = $("#pop");
const ZONES = [["hand", "Hand"], ["battlefield", "Battlefield"], ["graveyard", "Graveyard"], ["exile", "Exile"], ["top", "Library top"], ["bottom", "Library bottom"], ["command", "Command"]];
// Whether an ability now given stays after this turn.
let lasting = false;

const button = (what, label, value = "", more = "") => `<button data-do="${what}" data-v="${esc(value)}" ${more}>${esc(label)}</button>`;

function title(ids) {
  const found = new Map();
  for (const id of ids) found.set(play.card(id).name, (found.get(play.card(id).name) ?? 0) + 1);
  return [...found].map(([name, n]) => (n > 1 ? `${n}× ${name}` : name)).join(", ");
}

function onBattlefield(c) {
  const others = rivals(), mine = c.controller === ui.view.you;
  const usual = Object.keys(COUNTERS), names = [...usual, ...Object.keys(c.counters).filter((name) => !usual.includes(name))];
  const pt = c.setByHand && c.base ? c.base.join("/") : "";
  return `<div class="row">${button("tap", c.tapped ? "Untap" : "Tap")}${button("attach", "Attach to…")}${button("copy", "Copy")}${button("down", c.down ? "Turn face up" : "Turn face down")}${c.twoFaced && !c.down ? button("flip", "Other face") : ""}${mine ? (others.length ? button("give", "Give away") : "") : button("take", "Take control")}</div>
    <div class="row"><em>Counters</em>${names.map((name) => stepper("counter", name, Object.hasOwn(c.counters, name) ? c.counters[name] : 0, `data-name="${esc(name)}"`)).join("")}<input id="counter" placeholder="other counter" aria-label="Counter name">${button("named", "Add", "", "data-enter")}</div>
    <div class="row"><em>Until end of turn</em>${stepper("power", "power", c.boost[0])}${stepper("toughness", "toughness", c.boost[1])}${stepper("damage", "damage", c.damage)}</div>
    <div class="row"><em>Abilities and effects <label class="check"><input type="checkbox" id="last" ${lasting ? "checked" : ""}> keep after this turn</label></em>${MARKS.map((m) => `<button class="mk ${c.marks.some(([name]) => name === m) ? "on" : ""}" data-do="mark" data-v="${esc(m)}">${ICON[m]}${esc(m)}</button>`).join("")}${c.marks.filter(([name]) => !MARKS.includes(name)).map(([name]) => `<button class="mk type on" data-do="unmark" data-v="${esc(name)}" ${tip(name, "Click to take it off")}>${esc(name)}</button>`).join("")}<input id="effect" placeholder="any other, by name" aria-label="Ability or effect">${button("effect", "Add", "", "data-enter")}</div>
    <div class="row"><em>Creature types</em>${c.creatureTypes.map((type) => `<button class="mk type on" data-do="untype" data-v="${esc(type)}" ${tip(type, "Click to take it off")}>${esc(type)}</button>`).join("")}<input id="type" placeholder="creature type" aria-label="Creature type">${button("typed", "Add", "", "data-enter")}</div>
    <div class="row"><input id="note" placeholder="note" aria-label="Note" value="${esc(c.note)}"><input id="pt" placeholder="5/5" aria-label="Power and toughness" value="${esc(pt)}">${button("write", "Set", "", "data-enter")}</div>`;
}

function html(ids) {
  const c = play.card(ids[0]), zone = ui.view.objects[ids[0]].zone, last = undoInfo(ids);
  const whose = zone !== "hand" && c.owner !== ui.view.you ? ` (it is ${who(ui.view, c.owner)}'s card)` : "";
  return `<h4>${esc(title(ids))}</h4><div class="row">${button("undo", "Undo", "", last ? tip("Undo", last.text) : "disabled")}</div>
    <div class="row"><em>Move to${esc(whose)}</em>${ZONES.filter(([z]) => z !== zone).map(([z, label]) => button("to", label, z)).join("")}</div>
    ${zone === "battlefield" ? onBattlefield(c) : ""}`;
}

// Writes the note and the power and toughness, where either was changed.
function write(ids, c) {
  const note = $("#note"), pt = $("#pt");
  const [text, numbers] = [note.value.trim(), pt.value.trim()];
  const found = numbers.match(/^(-?\d+|\*)\s*\/\s*(-?\d+|\*)$/);
  if (numbers && !found) return hint("Power and toughness look like 5/5.");
  const was = pt.defaultValue;
  [note.value, pt.value] = [note.defaultValue, pt.defaultValue];
  if (text !== c.note) play.note(ids, text);
  if (numbers !== was) play.setPt(ids, found ? [found[1], found[2]] : null);
}

function run(ids, chosen, spot) {
  const first = play.card(ids[0]), on = ids.filter(play.onBoard), by = Number(chosen.dataset.v), what = chosen.dataset.do;
  const acts = {
    undo: () => play.undo(ids),
    to: () => {
      const to = chosen.dataset.v;
      if (to === "top" || to === "bottom") play.move(ids, "library", { place: to });
      else play.move(ids, to);
    },
    tap: () => play.tap(on, !first.tapped),
    attach: () => aim("attach", on, "Click what to attach it to."),
    copy: () => play.copy(on),
    down: () => play.faceDown(on, !first.down),
    flip: () => play.turnOver(on),
    take: () => play.control(on, ui.view.you),
    give: () => {
      const others = rivals();
      if (others.length === 1) return play.control(on, others[0]);
      choose("Give to", others.map((seat) => [who(ui.view, seat), () => play.control(on.map(now), seat)]), spot);
    },
    counter: () => play.count(on, by, chosen.dataset.name),
    named: () => {
      const input = $("#counter"), typed = input.value.trim();
      input.value = "";
      // A hyphen and the minus sign are the same counter.
      const name = gives(typed) ? typed.replace(/\s/g, "").replaceAll("-", "−") : typed;
      if (name) play.count(on, 1, name);
    },
    effect: () => {
      const input = $("#effect"), typed = input.value.trim();
      input.value = "";
      // One with a picture is that one, in whatever capitals it was typed.
      const name = MARKS.find((mark) => mark.toLowerCase() === typed.toLowerCase()) ?? typed;
      if (name) play.mark(on, name, !lasting);
    },
    unmark: () => play.unmark(on, chosen.dataset.v),
    typed: () => {
      const input = $("#type"), name = input.value.trim();
      input.value = "";
      if (name) play.addType(on, name);
    },
    untype: () => play.removeType(on, chosen.dataset.v),
    power: () => play.boost(on, by, 0),
    toughness: () => play.boost(on, 0, by),
    damage: () => play.damage(on, by),
    mark: () => (first.marks.some(([name]) => name === chosen.dataset.v) ? play.unmark(on, chosen.dataset.v) : play.mark(on, chosen.dataset.v, !lasting)),
    write: () => write(on, first),
  };
  acts[what]();
}

// What is done in the menu and leaves it open.
const STAYS = ["counter", "named", "power", "toughness", "damage", "mark", "effect", "unmark", "typed", "untype", "write"];

export function cardMenu(picked, spot) {
  let ids = picked.filter((id) => ui.view.objects[id]);
  if (!ids.length) return;
  const still = () => (ids = ids.map(now).filter((id) => ui.view.objects[id]));
  shut();
  redraw();
  openPop(
    html(ids),
    spot,
    (event, close) => {
      // Returning nothing: a handler that returns false would undo the tick.
      if (event.target.id === "last") {
        lasting = event.target.checked;
        return;
      }
      const chosen = event.target.closest("[data-do]");
      if (!chosen || chosen.disabled || !still().length) return;
      if (!STAYS.includes(chosen.dataset.do)) close();
      run(ids, chosen, spot);
    },
    () => (still().length ? repaint(html(ids)) : (pop.hidden = true)),
  );
}

menu.push({
  name: "more",
  offer: () => `<button data-do="more">More</button>`,
  run: ({ ids }) => {
    const r = $("#bar").getBoundingClientRect();
    cardMenu(ids, [r.left, r.top]);
  },
});

$("#table").addEventListener("contextmenu", (event) => {
  event.preventDefault();
  // A long press is a finger reading a card, which point.js answers.
  if (!ui.view || ui.aiming || event.pointerType === "touch") return;
  const spot = [event.clientX, event.clientY], stack = event.target.closest(".pile");
  if (stack) {
    const [zone, seat] = stack.dataset.pile.split(":"), top = topOf(pile(ui.view, zone, Number(seat)));
    // A library, and a pile with nothing to show, open as they do on a click.
    if (zone === "library" || !top) return stack.click();
    return cardMenu([top.id], spot);
  }
  const el = event.target.closest(".tile, .sc") ?? event.target.closest(".slot")?.firstElementChild;
  if (!el?.dataset.ids) return;
  const ids = el.dataset.ids.split(",").map(Number);
  cardMenu(ids.every((id) => ui.sel.has(id)) ? [...ui.sel] : [ids.at(-1)], spot);
});
