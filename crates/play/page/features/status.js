// What makes a player the monarch, has the Ring tempt them or gives them the city's blessing: from their portrait's menu
// and from the menu of a card that says so. And the card the monarch draws as they pass the turn.
import { hint } from "../hint.js";
import { menu } from "../lists.js";
import * as play from "../play.js";
import { BLESSING, MONARCH, RING } from "../status.js";
import { ui } from "../table.js";
import { aim } from "./combat.js";

const has = (seat, name) => ui.view.players[seat].counters?.[name] ?? 0;

// Its bearer is chosen among that player's creatures, where there is more than one.
export function tempt(seat) {
  const all = play.board(seat).filter((c) => c.creature);
  if (all.length < 2) return play.tempt(seat, all[0]?.id ?? null);
  aim("bearer", [], "Click the creature that bears the Ring.");
  ui.aiming.seat = seat;
}
export function bearer(id) {
  const { seat } = ui.aiming, c = id !== undefined && play.onBoard(id) && play.card(id);
  if (!c || !c.creature || c.controller !== seat) return hint("Click a creature of the player the Ring tempts.");
  play.tempt(seat, id);
  return true;
}

// Each by the name a card's text is known to give it by.
const ACTS = {
  monarch: { says: (seat) => (has(seat, MONARCH) ? "No longer the monarch" : "Become the monarch"), run: (seat) => play.monarch(has(seat, MONARCH) ? null : seat) },
  ring: { says: () => "The Ring tempts you", run: tempt },
  blessing: { says: (seat) => (has(seat, BLESSING) ? "Lose the city's blessing" : "City's blessing"), run: (seat) => play.blessing(seat, !has(seat, BLESSING)) },
};
const SHORT = { monarch: MONARCH, ring: RING, blessing: BLESSING };
export const given = Object.keys(ACTS);
export const says = (name, seat) => ACTS[name].says(seat);
export const give = (name, seat) => ACTS[name].run(seat);
// What a card still has to give you: you are not made the monarch twice.
export const offers = (c) => c.gives.filter((name) => name === "ring" || !has(ui.view.you, SHORT[name]));

menu.splice(menu.findIndex((m) => m.name === "ability") + 1, 0, ...given.map((name) => ({
  name,
  offer: ({ ids, out }) => out && ids.length === 1 && offers(play.card(ids[0])).includes(name) && `<button data-do="${name}">${says(name, ui.view.you)}</button>`,
  run: () => give(name, ui.view.you),
})));
