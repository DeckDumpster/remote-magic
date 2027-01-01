// A player's portrait: life, name, the commander damage and poison taken, and the hand's backs.
import { esc, picture, PLAYER } from "./text.js";

const inHand = (view, seat) =>
  view.unseen.filter((u) => u.zone === "hand" && u.owner === seat).reduce((n, u) => n + u.count, 0) +
  Object.values(view.objects).filter((o) => o.zone === "hand" && o.owner === seat).length;

export function hud(view, seat, size, portraits) {
  const p = view.players[seat], mine = seat === view.you, name = mine ? "You" : p.name;
  // The view does not say which commander an id is of once it has moved, so only the damage shows.
  const hits = Object.values(p.facts?.commander_damage?.value ?? {})
    .map((n) => `<i aria-label="${n} of 21 commander damage">⚔ ${n}</i>`)
    .join("") + (p.counters?.poison ? `<i class="poison" aria-label="${p.counters.poison} of 10 poison">☠ ${p.counters.poison}</i>` : "");
  const hand = mine ? 0 : inHand(view, seat);
  return `<div class="facewrap"><div class="face" role="img" style="--s:${size}px;--p:${PLAYER[seat]};${picture(portraits[seat])}" aria-label="${esc(name)}, ${p.life} life"><span class="lifeN">${p.life}</span></div></div>
    <div class="who">${mine ? "" : `<span>${esc(name)}</span>`}${hits ? `<div class="cmdr">${hits}</div>` : ""}</div>
    ${mine ? "" : `<div class="backs" aria-label="${hand} in hand">${`<div class="back"></div>`.repeat(Math.min(hand, 9))}<b>${hand}</b></div>`}`;
}
