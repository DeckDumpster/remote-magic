// The keys. Those that work on cards take the ones picked, or else the one on a board under the
// pointer. Keys 1, 2, 3 are in zoom.js, and Escape falls to it when there is nothing here to clear.
import { hint } from "../hint.js";
import { keys } from "../lists.js";
import * as play from "../play.js";
import { redraw, shut, ui } from "../table.js";

let mouse = null;
addEventListener("pointermove", (event) => (mouse = [event.clientX, event.clientY]));

function chosen() {
  if (ui.sel.size) return [...ui.sel];
  const tile = mouse && document.elementFromPoint(...mouse)?.closest(".tile");
  return tile ? [Number(tile.dataset.ids.split(",").at(-1))] : [];
}

const add = (key, run) =>
  keys.push({
    key,
    run: (event) => {
      if (!ui.view || event.ctrlKey || event.metaKey || event.altKey) return;
      event.preventDefault();
      run();
      return true;
    },
  });
const onCards = (key, run) =>
  add(key, () => {
    const ids = chosen();
    if (ids.length) run(ids);
    else hint("Point at a card, or select some.");
  });

add("d", () => play.draw());
add("u", play.untapAll);
add("y", play.tidy);
add("n", play.nextTurn);
add("z", () => (ui.sel.size ? play.undo([...ui.sel]) : play.undoLast()));
onCards("t", (ids) => play.tap(ids.filter(play.onBoard)));
onCards("+", (ids) => play.count(ids.filter(play.onBoard), 1));
onCards("-", (ids) => play.count(ids.filter(play.onBoard), -1));
onCards("g", (ids) => play.move(ids, "graveyard"));
onCards("e", (ids) => play.move(ids, "exile"));
onCards("h", (ids) => play.move(ids, "hand"));

keys.push({
  key: "Escape",
  run: () => {
    const pop = document.querySelector("#pop");
    if (pop.hidden && !ui.sel.size && !ui.fan.size && !ui.aiming) return false;
    pop.hidden = true;
    ui.aiming = null;
    shut();
    redraw();
    return true;
  },
});
