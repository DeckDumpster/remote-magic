// What a player is or has beside life and counters: the monarch, the city's blessing and the Ring. The table keeps them
// as counters of these names.
import { esc, tip } from "./text.js";

export const MONARCH = "Monarch", BLESSING = "City's blessing", RING = "The Ring", BEARER = "Ring-bearer";
export const STATUSES = [MONARCH, BLESSING, RING];
const POWERS = [
  "It is legendary, and creatures with greater power can't block it.",
  "When it attacks, draw a card, then discard a card.",
  "When a creature blocks it, that creature is sacrificed at end of combat.",
  "When it deals combat damage to a player, each opponent loses 3 life.",
];
// What the Ring gives its bearer after so many temptations.
export const powers = (times) => POWERS.slice(0, times);
const MEANS = {
  [MONARCH]: () => "Draws a card at their end step. Combat damage to them by a creature takes the crown",
  [BLESSING]: () => "For the rest of the game",
  [RING]: (times) => powers(times).join(" "),
};
export const told = (name, n) => (name === RING ? `The Ring: ${n} of 4` : name);

const svg = (d) => `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg>`;
const ICON = { [MONARCH]: svg("M3 8l4.5 4L12 5l4.5 7L21 8l-2 11H5z"), [BLESSING]: svg("M4 21V10l4-4 4 4V6l4-3 4 3v15z"), [RING]: "" };
const CLASS = { [MONARCH]: "monarch", [BLESSING]: "blessing", [RING]: "ring" };
export const badges = (counters) => STATUSES.filter((name) => counters[name]).map((name) => `<i class="status ${CLASS[name]}" data-status="${CLASS[name]}" ${tip(told(name, counters[name]), MEANS[name](counters[name]))}>${ICON[name] || `<u></u>${esc(counters[name])}`}</i>`).join("");
