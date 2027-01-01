// The log, opened and closed by its button: newest line first, each with what puts it back, and
// pointing at one lights the cards it changed.
import { log, now, stays, undone } from "../connect.js";
import { drawn } from "../lists.js";
import { paint } from "../paint.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc, PLAYER } from "../text.js";

const side = document.querySelector("#side");
// The line under the pointer.
let pointed = null;

const row = (l) => {
  const back = undone.has(l.seq), cls = `line ${back ? "undone" : ""} ${l.turned ? "turn" : ""}`;
  const button = back || stays.has(l.seq) || ui.over ? "" : `<button data-back="${l.seq}">Undo</button>`;
  return `<div class="${cls}" data-line="${l.seq}" style="--p:${PLAYER[l.by] ?? "var(--line)"}"><span>${esc(l.text)}</span>${button}</div>`;
};

function light() {
  const cards = new Set((log.find((l) => l.seq === pointed)?.cards ?? []).map(now));
  for (const e of document.querySelectorAll("#table [data-ids]")) e.classList.toggle("lit", e.dataset.ids.split(",").some((id) => cards.has(Number(id))));
  // A pile draws no card of its own for most of what it holds, so the pile itself lights.
  const lies = [...cards].map((id) => ui.view?.objects[id]).filter(Boolean).map((o) => `${o.zone}:${o.owner}`);
  for (const e of document.querySelectorAll("#table .pile")) e.classList.toggle("lit", lies.includes(e.dataset.pile));
}

function write() {
  if (!side.hidden) paint(side, log.toReversed().map(row).join("") || "<p>Nothing has happened yet.</p>");
}

drawn.push(() => {
  write();
  light();
});

addEventListener("click", (event) => {
  if (event.target.closest("[data-log]")) {
    side.hidden = !side.hidden;
    pointed = null;
    write();
    light();
    return;
  }
  const back = event.target.closest("[data-back]");
  if (back) play.undoLine(Number(back.dataset.back));
});

addEventListener("pointerover", (event) => {
  const line = event.target.closest?.("[data-line]"), to = line ? Number(line.dataset.line) : null;
  if (to === pointed) return;
  pointed = to;
  light();
});
