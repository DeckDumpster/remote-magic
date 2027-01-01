// A die, a coin and a random card, and the latest of them where everyone sees it.
import { pile, who } from "../card.js";
import { result } from "../connect.js";
import { hint } from "../hint.js";
import { drawn } from "../lists.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc } from "../text.js";
import { openPop, repaint } from "./menu.js";

const $ = (q) => document.querySelector(q);
const PILES = [["hand", "hand"], ["graveyard", "graveyard"], ["exile", "exile"], ["library", "library"], ["command", "command zone"]];

function html() {
  const seats = Object.keys(ui.view.players).map(Number).filter((seat) => !ui.view.players[seat].out);
  const rows = seats.map((seat) => {
    const buttons = PILES.filter(([zone]) => pile(ui.view, zone, seat).length).map(([zone, label]) => `<button data-do="random" data-seat="${seat}" data-zone="${zone}">${label}</button>`);
    const whose = seat === ui.view.you ? "your" : `${who(ui.view, seat)}'s`;
    return buttons.length ? `<div class="row"><em>A random card from ${esc(whose)}</em>${buttons.join("")}</div>` : "";
  });
  return `<h4>Chance</h4><div class="row"><input id="sides" type="number" min="2" value="20" aria-label="Sides of the die"><button data-do="die" data-enter>Roll</button><button data-do="coin">Flip a coin</button></div>${rows.join("")}`;
}

function run(chosen) {
  if (chosen.dataset.do === "coin") return play.chance("coin");
  if (chosen.dataset.do === "random") return play.chance({ random_card: { seat: Number(chosen.dataset.seat), zone: chosen.dataset.zone } });
  const sides = Number($("#sides").value);
  if (!Number.isInteger(sides) || sides < 2 || sides > 1e9) return hint("A die needs at least two sides.");
  play.chance({ die: { sides } });
}

drawn.push(() => {
  const side = $("#me section");
  if (!side.querySelector("#chance")) side.insertAdjacentHTML("beforeend", `<button id="chance" class="stand">Chance</button>`);
  side.querySelector("#chance").hidden = ui.over;
  const shown = $("#result");
  shown.hidden = !result;
  shown.textContent = result?.text ?? "";
  shown.style.top = `${side.offsetTop}px`;
});
addEventListener("click", (event) => {
  if (!ui.view || !event.target.closest("#chance")) return;
  openPop(
    html(),
    [event.clientX, event.clientY],
    (click, close) => {
      const chosen = click.target.closest("[data-do]");
      if (!chosen) return;
      run(chosen);
      close();
    },
    () => repaint(html()),
  );
});
