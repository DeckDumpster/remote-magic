// The whole table: your board and portrait at the bottom, the others left to right in turn order.
import { portraits as find, read } from "./card.js";
import { field } from "./field.js";
import { hud } from "./hud.js";
import { dress, lay, paint } from "./paint.js";
import { picture } from "./text.js";

const $ = (q) => document.querySelector(q);
const PEEK = 62; // the height kept at the bottom for the hand

// The cards of each seat's board, each with whatever is attached to it, on whichever board it is.
function boards(view) {
  const cards = Object.entries(view.objects).filter(([, o]) => o.zone === "battlefield").map(([id]) => read(view, id));
  cards.sort((a, b) => a.place - b.place || a.id - b.id);
  const ids = new Set(cards.map((c) => c.id)), attached = (c) => ids.has(c.host);
  const wearing = (id) => cards.filter((c) => c.host === id).flatMap((c) => [c, ...wearing(c.id)]);
  const found = {};
  for (const c of cards.filter((c) => !attached(c))) (found[c.controller] ??= []).push(Object.assign(c, { worn: wearing(c.id) }));
  return found;
}

export function draw(view) {
  const seats = Object.keys(view.players).map(Number).sort((a, b) => a - b), you = view.you;
  const others = [...seats.slice(seats.indexOf(you) + 1), ...seats.slice(0, seats.indexOf(you))];
  const table = $("#table"), H = innerHeight, W = table.clientWidth, mid = Math.round(H * (seats.length > 2 ? 0.45 : 0.47)), mh = H - mid;
  const on = boards(view), portraits = find(view);
  const seatClass = (i) => `seat ${view.moment.active === i ? "active" : ""} ${view.players[i].out ? "out" : ""}`;

  const opps = $("#opps"), w = W / others.length;
  if (opps.children.length !== others.length) opps.innerHTML = others.map(() => `<section><div class="field"></div><div class="hud"></div></section>`).join("");
  const places = others.map((i, n) => {
    const section = opps.children[n], [f, h] = section.children, wide = w >= 1000, place = `left:${n * w}px;top:0;width:${w}px;height:${mid}px`;
    section.dataset.seat = i;
    dress(section, `${seatClass(i)} ${wide ? "wide" : ""}`, place);
    dress(f, "field", "top:64px");
    lay(f, field(i, on[i] ?? [], w, mid - 64, { mine: false, portraits }));
    paint(h, hud(view, i, wide ? 66 : 50, portraits));
    return [i, place];
  });

  const me = $("#me");
  if (!me.children.length) me.innerHTML = `<section><div class="field"></div><div class="hud" style="left:14px;bottom:18px"></div></section>`;
  const section = me.firstElementChild, [mf, mhud] = section.children, place = `left:0;right:0;top:${mid}px;height:${mh}px`;
  section.dataset.seat = you;
  dress(section, seatClass(you), place);
  dress(mf, "field", `bottom:${PEEK}px`);
  lay(mf, field(you, on[you] ?? [], W, mh - PEEK, { mine: true, portraits }));
  paint(mhud, hud(view, you, 92, portraits));

  places.push([you, place]);
  paint($("#mats"), places.map(([i, s]) => `<div style="${s}"><div class="mat" style="${picture(portraits[i])}"></div></div>`).join(""));
}
