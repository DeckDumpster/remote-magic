// The Settings menu, on your side of the table and beside your name while the table waits: your
// name, sound, the keys, leaving and ending the game.
import { end } from "../connect.js";
import { drawn, keys } from "../lists.js";
import { leave as leaveTable, myName } from "../lobby.js";
import * as play from "../play.js";
import * as sound from "../sound.js";
import { ui } from "../table.js";
import { esc } from "../text.js";
import { openPop, repaint } from "./menu.js";

const pop = document.querySelector("#pop");
const name = () => (ui.view ? ui.view.players[ui.view.you].name : myName());

const label = (key) => (key === "Escape" ? "Esc" : key.toUpperCase());
// Every key there is, those that do one thing on one line.
function keyList() {
  const lines = new Map();
  for (const { key, says } of keys) lines.set(says, (lines.get(says) ?? new Set()).add(key));
  const rows = [...lines].map(([says, line]) => `<dt>${[...line].map((key) => `<kbd data-key="${esc(key)}">${esc(label(key))}</kbd>`).join("")}</dt><dd>${esc(says)}</dd>`);
  return `<div class="row"><em>Keys. Those for a card take the ones selected, or else the one under the pointer.</em></div><dl class="keys">${rows.join("")}</dl>`;
}

// Leaving is for your own seat while others play on. Anyone still in may end the game, and once
// nobody is, anyone.
function ways() {
  const { players, you } = ui.view;
  const inGame = !players[you].out, others = Object.entries(players).some(([seat, p]) => !p.out && Number(seat) !== you);
  // Until someone goes first, no card or seat can leave the table.
  const leave = inGame && others && !ui.view.facts.opening ? `<button data-do="leave">Leave the game</button>` : "";
  const over = inGame || !others ? `<button data-do="end">End the game</button>` : "";
  return leave || over ? `<div class="row">${leave}${over}</div>` : "";
}

function html() {
  const on = sound.isOn();
  const own = ui.over ? "" : `<div class="row"><em>Your name</em><input id="myname" aria-label="Your name" autocomplete="nickname" value="${esc(name())}"><button data-do="name" data-enter>Change</button></div>`;
  const noise = `<div class="row"><em>Sound</em><button id="sound" data-do="sound" aria-label="Sound is ${on ? "on" : "off"}" aria-pressed="${on}">${on ? "On" : "Off"}</button></div>`;
  // While the table waits there is a seat to give up, and no game to end.
  const out = !ui.view ? `<div class="row"><button data-do="leave">Leave the table</button></div>` : ui.over ? "" : ways();
  return `<h4>Settings</h4>${own}${noise}${keyList()}${out}`;
}

// Asks once before doing `run`.
function sure(spot, title, what, yes, run) {
  openPop(`<h4>${title}</h4><div class="row"><em>${what}</em><button class="go" data-yes>${yes}</button><button data-no>Stay</button></div>`, spot, (click, close) => {
    const chosen = click.target.closest("button");
    if (!chosen) return;
    close();
    if (chosen.dataset.yes !== undefined) run();
  });
}

async function rename() {
  const box = pop.querySelector("#myname");
  const sent = (box.value = box.value.trim());
  await play.setName(sent);
  // What the table now has, which is the old name if this one was refused. Anything typed since it
  // was sent stays.
  const now = pop.querySelector("#myname");
  if (!now) return;
  now.defaultValue = name();
  if (now.value === sent) now.value = now.defaultValue;
}

function open(spot) {
  openPop(
    html(),
    spot,
    (click) => {
      const chosen = click.target.closest("[data-do]")?.dataset.do;
      if (chosen === "name") rename();
      else if (chosen === "sound") {
        sound.toggle();
        repaint(html());
      } else if (chosen === "leave" && !ui.view) sure(spot, "Leave the table?", "Your seat is free for someone else.", "Leave", leaveTable);
      else if (chosen === "leave") sure(spot, "Leave the game?", "Your cards leave the table.", "Leave", play.leave);
      else if (chosen === "end") sure(spot, "End the game?", "It ends for everyone and can't be put back.", "End the game", end);
    },
    () => repaint(html()),
    true,
  );
}

drawn.push(() => {
  const side = document.querySelector("#me section");
  if (!side.querySelector("#settings")) side.insertAdjacentHTML("beforeend", `<button id="settings" class="stand" data-settings>Settings</button>`);
});
addEventListener("click", (event) => {
  const button = event.target.closest("[data-settings]");
  if (!button) return;
  const r = button.getBoundingClientRect();
  // Left of the button, so as not to cover it; the menu is kept inside the window.
  open([r.left - 326, r.top - 200]);
});
