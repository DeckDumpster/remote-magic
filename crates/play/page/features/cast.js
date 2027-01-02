// Casting: the large cast card with Point at and Done, casting from the command zone, a graveyard or
// exile, and casting face down.
import { face, pile, who } from "../card.js";
import { drawn, menu } from "../lists.js";
import { paint } from "../paint.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc, picture } from "../text.js";
import { aim } from "./combat.js";
import { choose, playing } from "./menu.js";
import { give, offers, says } from "./status.js";

const $ = (q) => document.querySelector(q);

menu.splice(menu.findIndex((m) => m.name === "play") + 1, 0, {
  name: "facedown",
  offer: ({ held }) => held && `<button data-do="facedown">Face down</button>`,
  run: ({ ids }) => play.play(ids[0], undefined, true),
});

// From the command zone a commander's tax is offered first, and declining it still casts.
function cast(id) {
  const c = play.card(id);
  if (!c.commander || ui.view.objects[id].zone !== "command") return playing(id, undefined, at);
  choose(
    `Raise ${c.name}'s tax by 2?`,
    [
      ["Raise it", () => (play.raiseTax(id), playing(id, undefined, at))],
      ["Leave it", () => playing(id, undefined, at)],
    ],
    at,
  );
}

// A click on your command zone casts from it.
let at = [0, 0];
addEventListener("click", (event) => {
  const stack = event.target.closest(".pile");
  if (!stack || ui.aiming) return;
  const [zone, seat] = stack.dataset.pile.split(":"), owner = Number(seat);
  if (zone !== "command" || owner !== ui.view.you) return;
  const cards = pile(ui.view, zone, owner).filter((c) => c && !c.emblem).reverse();
  if (!cards.length) return;
  at = [event.clientX, event.clientY];
  if (cards.length === 1) return cast(cards[0].id);
  choose("Cast from your command zone", cards.map((c) => [c.name, () => cast(c.id)]), at);
});

const AWAY = [
  ["To graveyard", "graveyard"],
  ["To exile", "exile"],
  ["To hand", "hand"],
  ["Library top", "library", "top"],
  ["Library bottom", "library", "bottom"],
];
addEventListener("click", (event) => {
  const of = (name) => event.target.closest(`[data-${name}]`)?.dataset[name];
  if (of("untarget")) {
    const { id, to } = JSON.parse(of("untarget"));
    play.point(id, to);
  } else if (of("pointer")) aim("point", [Number(of("pointer"))], "Click a target.");
  else if (of("resolve")) play.resolve(Number(of("resolve")));
  else if (of("otherwise")) {
    const id = Number(of("otherwise")), c = play.card(id);
    const away = c.ability || c.copied ? [] : AWAY.map(([label, zone, place]) => [label, () => play.move([id], zone, { place })]);
    const copy = c.ability ? [] : [["Copy it", () => play.copySpell(id)]];
    const gives = offers(c).map((name) => [says(name, ui.view.you), () => give(name, ui.view.you)]);
    choose(c.name, [...gives, ...(c.ability ? [] : [["Onto the battlefield", () => play.move([id], "battlefield")]]), ...away, ...copy], [event.clientX, event.clientY]);
  }
});

// The targets something on the stack has, each to be taken off with a click.
const targets = (c) => {
  const name = (to) => (to.player === undefined ? play.card(to.object).name : who(ui.view, to.player));
  const chips = c.targets.filter((to) => to.player !== undefined || ui.view.objects[to.object]);
  return chips.length ? `<div class="targets">${chips.map((to) => `<button data-untarget="${esc(JSON.stringify({ id: c.id, to }))}" aria-label="Stop targeting ${esc(name(to))}">${esc(name(to))} ×</button>`).join("")}</div>` : "";
};
const DONE = { adventure: "Done: exile", omen: "Done: shuffle in" };

drawn.push(() => {
  const stack = $("#stack"), cards = Object.entries(ui.view.objects).filter(([, o]) => o.zone === "stack").sort(([, a], [, b]) => a.place - b.place);
  stack.style.top = `${$("#me section").offsetTop}px`;
  paint(stack, cards.map(([id]) => {
    const c = play.card(id), [x, y] = ui.aside.get(c.id) ?? [0, 0];
    const done = (c.asSecond && !c.copied && DONE[c.second.kind]) || "Done";
    const more = c.ability && !offers(c).length ? "" : `<button data-otherwise="${c.id}" aria-label="More">▾</button>`;
    return `<div class="it ${c.ability ? "ab" : ""}" style="translate:${x}px ${y}px"><div class="sc" data-ids="${c.id}" role="img" aria-label="${esc(c.name)}">${c.ability ? ability(c) : face(c)}</div>${targets(c)}${ui.over ? "" : `<div class="row"><button data-pointer="${c.id}">Target…</button><button class="go" data-resolve="${c.id}">${done}</button>${more}</div>`}</div>`;
  }).join(""));
});
// An ability is smaller than a spell: the art of its card, and whose it is.
const ability = (c) => `<div class="art" style="${picture(c.art)}"></div><div class="band"><b>${esc(c.name)}</b>Ability · ${esc(who(ui.view, c.controller))}</div>`;
