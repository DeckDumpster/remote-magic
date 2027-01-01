// Before the first turn: your opening hand, large, and the choice to keep it or take a mulligan. The
// game begins, and the cards go to where a hand lies, once every player has kept one.
import { face, pile, who } from "../card.js";
import { drawn } from "../lists.js";
import { paint } from "../paint.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc, PLAYER } from "../text.js";

const box = document.querySelector("#firsthand");
const TALL = 1.395, GAP = 12, FULL = 252; // a card's shape, and the width it is printed at on pointing

// As large as fits, in one row or in two.
function fit(n) {
  const wide = document.querySelector("#table").clientWidth - 48, tall = innerHeight - 142;
  const sizes = [1, 2].map((rows) => {
    const per = Math.ceil(n / rows);
    return [Math.floor(Math.min(FULL, (wide - GAP * (per - 1)) / per, ((tall - GAP * (rows - 1)) / rows) / TALL)), per];
  });
  return sizes[1][0] > sizes[0][0] ? sizes[1] : sizes[0];
}

const mulligans = (n) => (n ? `, ${n} mulligan${n === 1 ? "" : "s"}` : "");

function write() {
  const { view } = ui, hands = view.facts.first_hands?.value;
  box.hidden = !hands || ui.over;
  if (box.hidden) return paint(box, "");
  const you = view.you, cards = pile(view, "hand", you), [w, per] = fit(cards.length || 1);
  const kept = hands.kept.includes(you), first = view.moment.active;
  const seats = Object.keys(view.players).map(Number).filter((s) => !view.players[s].out);
  box.style.cssText = `--cw:${w}px;--row:${w * per + GAP * (per - 1) + 1}px;--grow:${Math.max(1.06, Math.min(1.5, 290 / w))}`;
  const states = seats.filter((s) => s !== you).map((s) => {
    const done = hands.kept.includes(s);
    return `<li class="${done ? "kept" : ""}" style="--p:${PLAYER[s]}"><b>${esc(who(view, s))}</b> ${done ? "kept" : "is choosing"}${mulligans(hands.mulligans[s])}</li>`;
  });
  const waits = seats.filter((s) => !hands.kept.includes(s)).map((s) => esc(who(view, s)));
  paint(box, `<h2>${kept ? "You kept this hand" : "Your opening hand"}<small>${first === you ? "You play first" : `${esc(who(view, first))} plays first`}${mulligans(hands.mulligans[you])}</small></h2>
    <div class="cards">${cards.map((c, k) => `<div class="fc ${k < per && per < cards.length ? "upper" : ""}" role="img" aria-label="${esc(c?.name ?? "a card you can't see")}"${c ? ` data-ids="${c.id}"` : ""}><div class="in">${face(c)}</div></div>`).join("")}</div>
    <div class="row"><button data-mulligan>Mulligan</button>${kept ? `<button disabled>Waiting for ${waits.join(" and ")}</button>` : `<button class="go" data-keep-hand>Keep</button>`}<ul>${states.join("")}</ul></div>`);
}

drawn.push(write);

box.addEventListener("click", (event) => {
  // Neither can be put back, so a double click does one.
  if (event.detail > 1) return;
  if (event.target.closest("[data-mulligan]")) play.mulligan();
  else if (event.target.closest("[data-keep-hand]")) play.keep();
});
