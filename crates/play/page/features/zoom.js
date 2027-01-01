// Zooming in on an opponent, with the others as strips. It changes this screen alone.
import { keys } from "../lists.js";
import { canZoom, redraw, ui } from "../table.js";

const set = (seat) => {
  ui.zoom = seat;
  redraw();
};
const toggle = (seat, was = ui.zoom) => canZoom(seat) && set(was === seat ? null : seat);
const plain = (event) => !event.ctrlKey && !event.metaKey && !event.altKey;

for (const n of [1, 2, 3]) keys.push({ key: String(n), says: "Zoom in on an opponent", run: (event) => plain(event) && toggle(ui.others[n - 1]) });
keys.push({ key: "Escape", says: "Close or let go", run: () => set(null) });

// The zoom before the first click of a double click, which may itself have zoomed.
let before = null;
addEventListener("click", (event) => {
  if (event.detail < 2) before = ui.zoom;
  const to = event.target.closest("[data-zoom]");
  // A portrait in a strip opens its life menu instead.
  if (to && !event.target.closest(".face, [data-quick]")) toggle(Number(to.dataset.zoom));
});
addEventListener("dblclick", (event) => {
  const board = event.target.closest("#opps .field");
  if (board && !event.target.closest(".tile, button")) toggle(Number(board.parentElement.dataset.seat), before);
});
