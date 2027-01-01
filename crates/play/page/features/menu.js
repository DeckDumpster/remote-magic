// The menu of the picked cards, beside the card that was clicked; the small menus that choose; and
// what stands on the table to use: the turn, Tidy, End combat and Mulligan.
import { ask } from "../connect.js";
import { who } from "../card.js";
import { drawn, menu } from "../lists.js";
import { paint } from "../paint.js";
import * as play from "../play.js";
import { redraw, shut, ui } from "../table.js";
import { esc, tip } from "../text.js";

const $ = (q) => document.querySelector(q);
const bar = $("#bar"), pop = $("#pop");

// Which card the menu stands beside, and for one in hand how far across it was clicked.
export const at = { card: null, hand: null };

// What Undo would put back on each picked card, asked again whenever the table has changed.
let told = new Map(), asking = null;
function undoInfo(ids) {
  const key = JSON.stringify([ids, ids.map((id) => ui.view.objects[id]), ui.view.moment]);
  if (key !== asking) {
    asking = key;
    told = new Map();
    Promise.all(ids.map(ask)).then((infos) => {
      if (key !== asking) return;
      told = new Map(ids.map((id, n) => [id, infos[n]]));
      drawBar();
    });
  }
  return [...told.values()].filter((i) => i.ok).sort((a, b) => b.line - a.line)[0];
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
  { name: "play", offer: ({ held }) => held && button("play", "Play", "", `class="go"`), run: ({ ids }) => play.play(ids[0]) },
  { name: "tap", offer: ({ ids, out }) => out && button("tap", ids.some((id) => !play.card(id).tapped) ? "Tap" : "Untap", "T"), run: ({ ids }) => play.tap(ids) },
  { name: "counter", offer: ({ out }) => out && button("counter", "Counter", "+"), run: ({ ids }) => play.count(ids, 1), keeps: true },
  { name: "graveyard", offer: () => button("graveyard", "Graveyard", "G"), run: ({ ids }) => play.move(ids, "graveyard") },
  { name: "exile", offer: () => button("exile", "Exile", "E"), run: ({ ids }) => play.move(ids, "exile") },
  { name: "hand", offer: ({ held }) => !held && button("hand", "Hand", "H"), run: ({ ids }) => play.move(ids, "hand") },
  { name: "bottom", offer: () => button("bottom", "Library bottom"), run: ({ ids }) => play.move(ids, "library", { place: "bottom" }) },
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
  paint(bar, ids.length ? `<b>${esc(ids.length > 1 ? `${ids.length} selected` : play.card(ids[0]).name)}</b>${menu.map((m) => m.offer(ctx) || "").join("")}` : "");
  if (!ids.length) return;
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
  m.run(context());
  if (!m.keeps) shut();
  redraw();
});

// A small menu of `[label, run]` where the pointer is.
export function choose(title, choices, [x, y]) {
  pop.innerHTML = `<h4>${esc(title)}</h4><div class="row">${choices.map(([label], n) => `<button data-n="${n}">${esc(label)}</button>`).join("")}</div>`;
  pop.hidden = false;
  // The close-up would cover what is being chosen from.
  $("#peek").hidden = true;
  pop.style.left = `${play.within(x, 8, innerWidth - pop.offsetWidth - 8)}px`;
  pop.style.top = `${play.within(y, 8, innerHeight - pop.offsetHeight - 8)}px`;
  pop.onclick = (event) => {
    const chosen = event.target.closest("[data-n]");
    if (!chosen) return;
    pop.hidden = true;
    choices[chosen.dataset.n][1]();
  };
}

function drawTable(view) {
  const yours = view.moment.active === view.you, turn = $("#me .turn");
  const links = Object.values(view.objects).flatMap((o) => (o.links ?? []).map((l) => [o, l]));
  const attacks = links.filter(([, l]) => l.name === "attacks");
  const onMe = attacks.some(([, l]) => l.to.player === view.you || view.objects[l.to.object]?.controller === view.you);
  const stand = attacks.length ? `<button class="stand ${onMe ? "go" : ""}" data-stand>End combat</button>` : play.arranged(view.you) ? `<button class="stand" data-tidy ${tip("Tidy up", "Groups your cards by kind again. Key Y")}>Tidy</button>` : "";
  const warn = onMe && !links.some(([, l]) => l.name === "blocks") ? `<div id="hint"><b>${esc(who(view, attacks[0][0].controller))} attacks you</b>Drag a creature onto an attacker to block it.</div>` : "";
  paint(turn, `<button id="turn" class="${yours ? "" : "wait"}">${yours ? "Next turn" : `${esc(who(view, view.moment.active))}'s turn`}<small>turn ${view.moment.turn}</small></button>${stand}${view.moment.turn === 1 ? `<button class="stand mulligan" data-mulligan ${tip("Mulligan", "Shuffles your hand back and deals you seven")}>Mulligan</button>` : ""}${warn}`);
}

addEventListener("click", (event) => {
  if (event.target.closest("#turn")) play.nextTurn();
  else if (event.target.closest("[data-tidy]")) play.tidy();
  else if (event.target.closest("[data-stand]")) play.endCombat();
  // It can't be put back, so a double click takes one.
  else if (event.target.closest("[data-mulligan]") && event.detail < 2) play.mulligan();
});

drawn.push(() => {
  drawTable(ui.view);
  drawBar();
});
