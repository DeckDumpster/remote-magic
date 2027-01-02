// The menu of the picked cards, beside the card that was clicked; the small menus that choose; and
// what stands on the table to use: the turn, Tidy and End combat.
import { ask } from "../connect.js";
import { who } from "../card.js";
import { drawn, menu } from "../lists.js";
import { paint } from "../paint.js";
import * as play from "../play.js";
import { MONARCH } from "../status.js";
import { redraw, shut, ui } from "../table.js";
import { esc, tip } from "../text.js";

const $ = (q) => document.querySelector(q);
const bar = $("#bar"), pop = $("#pop");

// Which card the menu stands beside, and for one in hand how far across it was clicked.
export const at = { card: null, hand: null };

// What Undo would put back on each picked card, asked again whenever the table has changed.
let told = new Map(), asking = null;
export function undoInfo(ids) {
  const key = JSON.stringify([ids, ids.map((id) => ui.view.objects[id]), ui.view.moment]);
  if (key !== asking) {
    asking = key;
    told = new Map();
    Promise.all(ids.map(ask)).then((infos) => {
      if (key !== asking) return;
      // Nothing was answered, so it is asked again at the next draw.
      if (infos.some((i) => i.reason === "lost")) return (asking = null);
      told = new Map(ids.map((id, n) => [id, infos[n]]));
      drawBar();
      if (!pop.hidden) again?.();
    });
  }
  return [...told.values()].filter((i) => i.ok).sort((a, b) => b.line - a.line)[0];
}

// Other seats still in the game, in turn order.
export const rivals = () => ui.others.filter((seat) => !ui.view.players[seat]?.out);

const canShow = (id) => {
  const o = ui.view.objects[id];
  if (!o) return false;
  const putDown = o.facts?.face_down?.value === ui.view.you;
  const known = o.facts?.face_down === undefined || o.card != null;
  return known && (o.owner === ui.view.you || putDown);
};

export function showRow(title, attr) {
  const others = rivals();
  if (!others.length) return "";
  const buttons = [
    ...others.map((seat) => `<button ${attr}="${seat}">${esc(who(ui.view, seat))}</button>`),
    ...(others.length > 1 ? [`<button ${attr}="all">Everyone</button>`] : []),
  ];
  return `<div class="row"><em>${esc(title)}</em>${buttons.join("")}</div>`;
}

// A menu that shows how things stand is drawn again with the table by `again`.
let again = null, spot = [0, 0];
const settle = () => {
  const [x, y] = spot;
  pop.style.left = `${play.within(x, 8, innerWidth - pop.offsetWidth - 8)}px`;
  pop.style.top = `${play.within(y, 8, innerHeight - pop.offsetHeight - 8)}px`;
};

// Opens `#pop` at `[x, y]` with `html` and routes clicks inside it to `onClick`.
export function openPop(html, at, onClick, redo = null, afterEnd = false) {
  // Every other small menu is a choice of something to do to the game.
  if (ui.over && !afterEnd) return;
  [again, spot] = [redo, at];
  pop.innerHTML = pop.painted = html;
  pop.hidden = false;
  // The close-up would cover what is being chosen from.
  $("#peek").hidden = true;
  settle();
  pop.onclick = (event) => onClick(event, () => (pop.hidden = true));
}

// Draws the open menu anew, keeping what has been typed in it and where the typing is.
export function repaint(html) {
  if (pop.painted === html) return;
  const typed = [...pop.querySelectorAll("input:not([type=checkbox])")].filter((i) => i.value !== i.defaultValue).map((i) => [i.id, i.value]);
  const focus = pop.contains(document.activeElement) ? document.activeElement.id : "";
  pop.innerHTML = pop.painted = html;
  for (const [id, value] of typed) {
    const input = pop.querySelector(`#${id}`);
    if (input) input.value = value;
  }
  if (focus) pop.querySelector(`#${focus}`)?.focus();
  settle();
}

// Enter in a field presses the button that goes with it.
pop.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && event.target.matches("input")) event.target.closest(".row").querySelector("[data-enter]")?.click();
});

// A counter's name, its number, and a step each way.
export const stepper = (what, label, n, more = "") => `<span class="stepper">${esc(label)} <b>${n}</b><button data-do="${what}" data-v="-1" ${more} aria-label="${esc(label)} down">−</button><button data-do="${what}" data-v="1" ${more} aria-label="${esc(label)} up">+</button></span>`;

const ready = (c) => c.marks.some(([name]) => name === play.PREPARED);

// Plays a card, asking which of its two spells or sides first, where it has two to choose from. One waiting in exile
// after its adventure is cast as itself, and a prepared creature's spell is never cast from the card.
export function playing(id, at, spot) {
  const { second, name, down } = play.card(id), zone = ui.view.objects[id].zone;
  if (!second || down || second.kind === "prepare" || (zone === "exile" && second.kind === "adventure")) return play.play(id, at);
  choose("Play it as", [[name, () => play.play(id, at)], [second.name, () => play.play(id, at, false, true)]], spot);
}

// What a card's menu offers, in order: each says whether it shows and what it does.
const button = (name, label, key = "", more = "") => `<button data-do="${name}" ${more}>${esc(label)}${key ? `<kbd>${key}</kbd>` : ""}</button>`;
menu.push(
  {
    name: "all",
    offer: ({ ids }) => ui.fan.size > 1 && ids.length < ui.fan.size && ids.every((id) => ui.fan.has(id)) && button("all", `All ${ui.fan.size}`, "", `class="go"`),
    run: () => (ui.sel = new Set(ui.fan)),
    keeps: true,
  },
  { name: "play", offer: ({ held }) => held && button("play", "Play", "", `class="go"`), run: ({ ids }, event) => playing(ids[0], undefined, [event.clientX, event.clientY]) },
  {
    name: "prepared",
    offer: ({ ids, out }) => {
      const c = out && ids.length === 1 && play.card(ids[0]);
      if (c?.second?.kind !== "prepare") return;
      return ready(c) ? button("prepared", `Cast ${c.second.name}`, "", `class="go"`) : button("prepared", "Prepare");
    },
    run: ({ ids }) => (ready(play.card(ids[0])) ? play.copySpell(ids[0], true) : play.mark(ids, play.PREPARED, false)),
  },
  { name: "ability", offer: ({ ids }) => ids.length === 1 && button("ability", "Ability", "I"), run: ({ ids }) => play.ability(ids[0]) },
  { name: "flip", offer: ({ ids, out }) => out && ids.every((id) => play.card(id).twoFaced && !play.card(id).down) && button("flip", "Turn over"), run: ({ ids }) => play.turnOver(ids) },
  { name: "tap", offer: ({ ids, out }) => out && button("tap", ids.some((id) => !play.card(id).tapped) ? "Tap" : "Untap", "T"), run: ({ ids }) => play.tap(ids) },
  { name: "counter", offer: ({ out }) => out && button("counter", "Counter", "+"), run: ({ ids }) => play.count(ids, 1), keeps: true },
  { name: "graveyard", offer: () => button("graveyard", "Graveyard", "G"), run: ({ ids }) => play.move(ids, "graveyard") },
  { name: "exile", offer: () => button("exile", "Exile", "E"), run: ({ ids }) => play.move(ids, "exile") },
  { name: "hand", offer: ({ held }) => !held && button("hand", "Hand", "H"), run: ({ ids }) => play.move(ids, "hand") },
  { name: "bottom", offer: () => button("bottom", "Library bottom"), run: ({ ids }) => play.move(ids, "library", { place: "bottom" }) },
  {
    name: "show",
    offer: ({ ids }) => ids.every(canShow) && rivals().length > 0 && button("show", "Show…"),
    run: ({ ids, held }) => {
      const r = bar.getBoundingClientRect();
      const cardsTitle = held ? "Show this card to" : "Show to";
      const html = `<h4>${esc(ids.length > 1 ? `${ids.length} cards` : play.card(ids[0]).name)}</h4>${showRow(cardsTitle, "data-show-cards")}${held ? showRow("Show your hand to", "data-show-hand") : ""}`;
      openPop(html, [r.left, r.top], (event, close) => {
        const b = event.target.closest("[data-show-cards], [data-show-hand]");
        if (!b) return;
        close();
        if (b.dataset.showHand !== undefined) {
          play.show("hand", b.dataset.showHand === "all" ? null : Number(b.dataset.showHand));
        } else {
          play.show({ cards: ids }, b.dataset.showCards === "all" ? null : Number(b.dataset.showCards));
        }
      });
    },
  },
  {
    name: "undo",
    offer: ({ ids }) => {
      const last = undoInfo(ids);
      return button("undo", "Undo", "", last ? tip("Undo", last.text) : "disabled");
    },
    run: ({ ids }) => play.undo(ids),
  },
);

// The picked cards and what can be told of them at once. A card on the stack has no menu.
function context() {
  const ids = [...ui.sel].filter((id) => ui.view.objects[id] && ui.view.objects[id].zone !== "stack");
  const held = ids.length === 1 && ui.view.objects[ids[0]].zone === "hand";
  return { ids, held, out: ids.length > 0 && ids.every(play.onBoard) };
}

const elementOf = (id) => [...document.querySelectorAll("#table [data-ids]")].find((e) => e.dataset.ids.split(",").includes(String(id)));

function drawBar() {
  const ctx = context(), { ids } = ctx;
  bar.className = ui.aiming ? "aiming" : "";
  if (ui.aiming) {
    paint(bar, `<b>${esc(ui.aiming.text)}</b><button data-cancel>Cancel<kbd>Esc</kbd></button>`);
    bar.style.left = `${play.within(innerWidth / 2 - bar.offsetWidth / 2, 8, innerWidth)}px`;
    bar.style.top = `${$("#me section").offsetTop - bar.offsetHeight / 2}px`;
    return;
  }
  paint(bar, ids.length && !ui.over ? `<b>${esc(ids.length > 1 ? `${ids.length} selected` : play.card(ids[0]).name)}</b>${menu.map((m) => m.offer(ctx) || "").join("")}` : "");
  if (!ids.length || ui.over) return;
  const w = bar.offsetWidth, h = bar.offsetHeight, mid = $("#me section").offsetTop;
  const el = elementOf(ids.includes(at.card) ? at.card : ids[0]);
  let x = innerWidth / 2 - w / 2, y = mid - h / 2;
  if (el) {
    // From the layout, not from where the card is drawn this instant, so the menu holds still while
    // the card turns.
    let bx = 0, by = 0, bw = el.offsetWidth, bh = el.offsetHeight;
    // Above a card in hand as it will stand, not where it is mid-lift: there the menu can come up under
    // the pointer and take the second click of a double click.
    if (el.matches(".hc")) [bx, by, bw, bh] = [at.hand ?? innerWidth / 2, $("#hand").opened, 0, 0];
    else for (let n = el; n && n.id !== "table"; n = n.offsetParent) [bx, by] = [bx + n.offsetLeft, by + n.offsetTop];
    x = bx + bw / 2 - w / 2;
    y = by - h - 14 > 4 ? by - h - 14 : by + bh + 16;
  }
  bar.style.left = `${play.within(x, 8, innerWidth - w - 8)}px`;
  bar.style.top = `${play.within(y, 4, innerHeight - h - 8)}px`;
}

// Choosing closes the menu, except for what often takes several goes.
bar.addEventListener("click", (event) => {
  if (event.target.closest("[data-cancel]")) {
    ui.aiming = null;
    return redraw();
  }
  const chosen = event.target.closest("[data-do]");
  if (!chosen) return;
  const m = menu.find((m) => m.name === chosen.dataset.do);
  m.run(context(), event);
  if (!m.keeps) shut();
  redraw();
});

// A small menu of `[label, run]` where the pointer is.
export function choose(title, choices, spot) {
  openPop(`<h4>${esc(title)}</h4><div class="row">${choices.map(([label], n) => `<button data-n="${n}">${esc(label)}</button>`).join("")}</div>`, spot, (event, close) => {
    const chosen = event.target.closest("[data-n]");
    if (!chosen) return;
    close();
    choices[chosen.dataset.n][1]();
  });
}

// The monarch is offered the card of their end step before the turn passes.
export function passTurn(spot) {
  const { view } = ui, { active } = view.moment;
  if (active !== view.you || !view.players[view.you].counters?.[MONARCH] || view.facts.opening || view.facts.first_hands) return play.nextTurn();
  choose("You are the monarch", [["Draw and pass", () => (play.draw(), play.nextTurn())], ["Only pass", play.nextTurn]], spot);
}

function drawTable(view) {
  const yours = view.moment.active === view.you, turn = $("#turnplace");
  const links = Object.values(view.objects).flatMap((o) => (o.links ?? []).map((l) => [o, l]));
  const attacks = links.filter(([, l]) => l.name === "attacks");
  const onMe = attacks.some(([, l]) => l.to.player === view.you || view.objects[l.to.object]?.controller === view.you);
  const stand = attacks.length ? `<button class="stand ${onMe ? "go" : ""}" data-stand>End combat</button>` : play.arranged(view.you) ? `<button class="stand" data-tidy ${tip("Tidy up", "Groups your cards by kind again. Key Y")}>Tidy</button>` : "";
  const warn = onMe && !links.some(([, l]) => l.name === "blocks") ? `<div id="hint"><b>${esc(who(view, attacks[0][0].controller))} attacks you</b>Drag a creature onto an attacker to block it.</div>` : "";
  const pass = play.passable(), name = esc(who(view, view.moment.active));
  const label = yours ? "Next turn" : pass ? `Pass ${name}'s turn` : `${name}'s turn`;
  const heading = yours ? "Next turn" : pass ? "Pass the turn" : "Their turn";
  const log = `<button class="stand logs" data-log>Log</button>`;
  // Until the game begins there is nothing else to use.
  if (ui.over || view.facts.opening || view.facts.first_hands) return paint(turn, log);
  paint(turn, `<button id="turn" class="${pass ? "pass" : yours ? "" : "wait"}" ${tip(heading, "Key N")}>${label}<small>turn ${view.moment.turn}</small></button>${stand}${log}${warn}`);
}

addEventListener("click", (event) => {
  if (event.target.closest("#turn")) passTurn([event.clientX, event.clientY]);
  else if (event.target.closest("[data-tidy]")) play.tidy();
  else if (event.target.closest("[data-stand]")) play.endCombat();
});

drawn.push(() => {
  drawTable(ui.view);
  drawBar();
  if (!pop.hidden) again?.();
});
