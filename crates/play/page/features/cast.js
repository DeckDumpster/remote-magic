// Casting: the large cast card with Point at and Done, casting from the command zone, a graveyard or
// exile, and casting face down.
import { face, pile, who } from "../card.js";
import { drawn, menu } from "../lists.js";
import { paint } from "../paint.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc } from "../text.js";
import { aim } from "./combat.js";
import { choose } from "./menu.js";

const $ = (q) => document.querySelector(q);

menu.splice(menu.findIndex((m) => m.name === "play") + 1, 0, {
  name: "facedown",
  offer: ({ held }) => held && `<button data-do="facedown">Face down</button>`,
  run: ({ ids }) => play.play(ids[0], undefined, true),
});

// From the command zone a commander's tax is offered first, and declining it still casts.
function cast(id) {
  const c = play.card(id);
  if (!c.commander || ui.view.objects[id].zone !== "command") return play.play(id);
  choose(
    `Raise ${c.name}'s tax by 2?`,
    [
      ["Raise it", () => (play.raiseTax(id), play.play(id))],
      ["Leave it", () => play.play(id)],
    ],
    at,
  );
}

// A click on a command zone of yours, or on anyone's graveyard or exile, casts from it.
let at = [0, 0];
addEventListener("click", (event) => {
  const stack = event.target.closest(".pile");
  if (!stack || ui.aiming) return;
  const [zone, seat] = stack.dataset.pile.split(":"), owner = Number(seat);
  if (!["command", "graveyard", "exile"].includes(zone) || (zone === "command" && owner !== ui.view.you)) return;
  const cards = pile(ui.view, zone, owner).filter((c) => c && !c.emblem).reverse();
  if (!cards.length) return;
  at = [event.clientX, event.clientY];
  if (zone === "command" && cards.length === 1) return cast(cards[0].id);
  const whose = owner === ui.view.you ? "your" : `${who(ui.view, owner)}'s`;
  choose(`Cast from ${whose} ${zone === "command" ? "command zone" : zone}`, cards.map((c) => [c.name, () => cast(c.id)]), at);
});

const DONE = [
  ["Exile", "exile"],
  ["Hand", "hand"],
  ["Library top", "library", "top"],
  ["Library bottom", "library", "bottom"],
];
addEventListener("click", (event) => {
  const of = (name) => event.target.closest(`[data-${name}]`)?.dataset[name];
  if (of("pointer")) aim("point", [Number(of("pointer"))], "Click what you mean.");
  else if (of("resolve")) play.move([Number(of("resolve"))], "graveyard");
  else if (of("otherwise")) {
    const id = Number(of("otherwise"));
    choose("Done, and put it in", DONE.map(([label, zone, place]) => [label, () => play.move([id], zone, { place })]), [event.clientX, event.clientY]);
  }
});

drawn.push(() => {
  const stack = $("#stack"), cards = Object.entries(ui.view.objects).filter(([, o]) => o.zone === "stack").sort(([, a], [, b]) => a.place - b.place);
  stack.style.top = `${$("#me section").offsetTop}px`;
  paint(stack, cards.map(([id]) => {
    const c = play.card(id), [x, y] = ui.aside.get(c.id) ?? [0, 0];
    return `<div class="it" style="translate:${x}px ${y}px"><div class="sc" data-ids="${c.id}" role="img" aria-label="${esc(c.name)}">${face(c)}</div><div class="row"><button data-pointer="${c.id}">Point at…</button><button class="go" data-resolve="${c.id}">Done</button><button data-otherwise="${c.id}" aria-label="Done, and put it elsewhere">▾</button></div></div>`;
  }).join(""));
});
