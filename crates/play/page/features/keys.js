// The keys. Those that work on cards take the ones picked, or else the one on a board under the
// pointer. Keys 1, 2, 3 are in zoom.js, and Escape falls to it when there is nothing here to clear.
import { hint } from "../hint.js";
import { keys } from "../lists.js";
import * as play from "../play.js";
import { redraw, shut, ui } from "../table.js";
import { passTurn } from "./menu.js";

let mouse = null;
addEventListener("pointermove", (event) => (mouse = [event.clientX, event.clientY]));

function chosen() {
  if (ui.sel.size) return [...ui.sel];
  const tile = mouse && document.elementFromPoint(...mouse)?.closest(".tile");
  return tile ? [Number(tile.dataset.ids.split(",").at(-1))] : [];
}

const add = (key, says, run) =>
  keys.push({
    key,
    says,
    run: (event) => {
      if (!ui.view || event.ctrlKey || event.metaKey || event.altKey) return;
      event.preventDefault();
      run();
      return true;
    },
  });
const onCards = (key, says, run) =>
  add(key, says, () => {
    const ids = chosen();
    if (ids.length) run(ids);
    else hint("Point at a card, or select some.");
  });

add("d", "Draw a card", () => play.draw());
add("u", "Untap your cards", play.untapAll);
add("y", "Tidy your cards", play.tidy);
add("n", "Next turn, or pass that of a player who has lost connection", () => {
  const r = document.querySelector("#turn")?.getBoundingClientRect();
  passTurn(r ? [r.left, r.bottom] : [0, 0]);
});
add("z", "Undo", () => (ui.sel.size ? play.undo([...ui.sel]) : play.undoLast()));
onCards("t", "Tap or untap", (ids) => play.tap(ids.filter(play.onBoard)));
const counter = (ids) => play.count(ids.filter(play.onBoard), 1);
onCards("+", "Add a +1/+1 counter", counter);
// "+" without Shift.
onCards("=", "Add a +1/+1 counter", counter);
onCards("-", "Take off a +1/+1 counter", (ids) => play.count(ids.filter(play.onBoard), -1));
onCards("g", "To the graveyard", (ids) => play.move(ids, "graveyard"));
onCards("e", "To exile", (ids) => play.move(ids, "exile"));
onCards("h", "To hand", (ids) => play.move(ids, "hand"));

keys.push({
  key: "Escape",
  says: "Close or let go",
  run: () => {
    const pop = document.querySelector("#pop");
    if (pop.hidden && !ui.sel.size && !ui.fan.size && !ui.aiming) return false;
    // A box left holding the typing after its menu has gone would take the next key.
    if (pop.contains(document.activeElement)) document.activeElement.blur();
    pop.hidden = true;
    ui.aiming = null;
    shut();
    redraw();
    return true;
  },
});
