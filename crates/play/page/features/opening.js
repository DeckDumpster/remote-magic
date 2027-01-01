// The start of a game: everyone's rolls, and the winner's choice of who goes first.
import { drawn } from "../lists.js";
import { paint } from "../paint.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc, PLAYER } from "../text.js";

const box = document.querySelector("#opening");

// The winner chooses, and anyone else for a winner who has lost connection. With two seats the
// choice is to play or to draw, said with the winner's name by whoever chooses for them.
function question(view, winner, names) {
  const seats = Object.keys(view.players).map(Number), mine = winner === view.you, name = names[winner];
  if (!mine && !ui.away.has(winner)) return `<p>${name} is choosing who goes first.</p>`;
  const two = seats.length === 2, other = seats.find((s) => s !== winner);
  const choices = two
    ? [[winner, mine ? "Play first" : `${name} plays first`], [other, mine ? "Draw first" : `${name} draws first`]]
    : seats.map((s) => [s, s === view.you ? "You" : names[s]]);
  const ask = mine ? `You won the roll.${two ? "" : " Who goes first?"}` : `${name} has lost connection.${two ? " Choose for them." : " Choose for them who goes first."}`;
  return `<p>${ask}</p><div class="row">${choices.map(([seat, label]) => `<button class="go" data-first="${seat}">${label}</button>`).join("")}</div>`;
}

function write() {
  const { view } = ui, open = view.facts.opening?.value;
  box.hidden = !open || ui.over;
  if (box.hidden) return;
  const { rounds, winner } = open;
  const names = Object.fromEntries(Object.entries(view.players).map(([s, p]) => [s, esc(p.name)]));
  const rolls = Object.keys(names).map(Number).map((seat) => {
    const got = rounds.flatMap((round) => round.filter(([s]) => s === seat).map(([, n]) => `<b>${n}</b>`));
    return `<li class="${seat === winner ? "won" : ""}" data-rolls="${seat}" style="--p:${PLAYER[seat]}"><span>${names[seat]}${seat === view.you ? " (you)" : ""}</span>${got.join("")}</li>`;
  });
  paint(box, `<h2>Rolling for who goes first</h2><ul>${rolls.join("")}</ul>${question(view, winner, names)}`);
}

drawn.push(write);

box.addEventListener("click", (event) => {
  const chosen = event.target.closest("[data-first]");
  // One choice, however often it is clicked.
  if (chosen && event.detail < 2) play.first(Number(chosen.dataset.first));
});
