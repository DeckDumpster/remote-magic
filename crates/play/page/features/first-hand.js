// Before the first turn: your opening hand, large, and the choice to keep it or take a mulligan. The
// game begins, and the cards go to where a hand lies, once every player still in has kept.
import { face, pile, who } from "../card.js";
import { drawn } from "../lists.js";
import { lay, paint } from "../paint.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc, PLAYER } from "../text.js";

const box = document.querySelector("#firsthand");
const [title, cards, row] = box.children;
const [buttons, list] = row.children;
const TALL = 1.395, GAP = 12; // a card's shape
// The card pointed at grows at least this much, and room is left at the ends of a row for it.
const LEAST = 1.1;
const SIDE = 132; // what the buttons at the side of the table take, and as much is left at the other

// As large as fits, in one row or in two.
function fit(n, wide, tall) {
  const sizes = [1, 2].map((rows) => {
    const per = Math.ceil(n / rows);
    return [Math.floor(Math.min((wide - GAP * (per - 1)) / (per + LEAST - 1), (tall - GAP * (rows - 1)) / rows / TALL)), per];
  });
  return sizes[1][0] > sizes[0][0] ? sizes[1] : sizes[0];
}

const mulligans = (n) => (n ? `, ${n} mulligan${n === 1 ? "" : "s"}` : "");

function write() {
  const { view } = ui, hands = view.facts.first_hands?.value;
  box.hidden = !hands || ui.over;
  if (box.hidden) {
    lay(buttons, []);
    return lay(cards, []);
  }
  const you = view.you, seats = Object.keys(view.players).map(Number).sort((a, b) => a - b);
  const still = seats.filter((s) => !view.players[s].out), kept = hands.kept.includes(you), playing = still.includes(you);
  // The one chosen goes first, or if that one is out, the next still in.
  const from = seats.indexOf(hands.first), first = [...seats.slice(from), ...seats.slice(0, from)].find((s) => still.includes(s));
  const starts = first === undefined ? "" : first === you ? "You play first" : `${esc(who(view, first))} plays first`;
  paint(title, `${!playing ? "Opening hands" : kept ? "You kept this hand" : "Your opening hand"}<small>${starts}${mulligans(hands.mulligans[you])}</small>`);

  const others = still.filter((s) => s !== you);
  const states = others.map((s) => {
    const done = hands.kept.includes(s);
    return `<li class="${done ? "kept" : ""}" style="--p:${PLAYER[s]}"><b>${esc(who(view, s))}</b> ${done ? "kept" : "is choosing"}${mulligans(hands.mulligans[s])}</li>`;
  });
  const waits = others.filter((s) => !hands.kept.includes(s)).map((s) => esc(who(view, s)));
  const keep = kept ? `<button disabled>Waiting for ${waits.join(" and ")}</button>` : `<button class="go" data-keep>Keep</button>`;
  // Another player's choice must not move or replace a button that is being pressed.
  lay(buttons, playing ? [["mulligan", `<button data-mulligan>Mulligan</button>`], ["keep", keep]] : []);
  paint(list, states.join(""));

  const held = playing ? pile(view, "hand", you) : [];
  const table = box.parentElement.clientWidth, edges = getComputedStyle(box);
  const tall = box.clientHeight - parseFloat(edges.paddingTop) - parseFloat(edges.paddingBottom) - title.offsetHeight - row.offsetHeight - 2 * parseFloat(edges.rowGap);
  const [w, per] = fit(held.length || 1, table - 2 * SIDE, tall), wide = w * per + GAP * (per - 1);
  // The one pointed at grows, up to a comfortable reading size, but not so far as to reach the
  // buttons at the side.
  const grow = Math.max(LEAST, Math.min(1.5, 290 / w, 1 + (2 * ((table - wide) / 2 - SIDE)) / w));
  box.style.cssText = `--cw:${w}px;--row:${wide + 1}px;--grow:${grow}`;
  lay(cards, held.map((c, k) => [c?.id ?? `unseen ${k}`, `<div class="fc ${k < per && per < held.length ? "upper" : ""}" role="img" aria-label="${esc(c?.name ?? "a card you can't see")}"${c ? ` data-ids="${c.id}"` : ""}><div class="in">${face(c)}</div></div>`]));
}

drawn.push(write);

box.addEventListener("click", (event) => {
  // Neither can be undone, so a double click does one.
  if (event.detail > 1) return;
  if (event.target.closest("[data-mulligan]")) play.mulligan();
  else if (event.target.closest("[data-keep]")) play.keep();
});
