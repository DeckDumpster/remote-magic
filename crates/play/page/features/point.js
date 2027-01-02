// What pointing shows: the full card with everything on it, and what each icon means. A finger held
// still on a card shows the same close-up until it lifts.
import { face, pile, read, story, who } from "../card.js";
import { topOf } from "../hud.js";
import { drawn } from "../lists.js";
import { paint } from "../paint.js";
import { powers, RING, STATUSES, told } from "../status.js";
import { ui } from "../table.js";
import { esc } from "../text.js";
import { putDown, SLOP } from "./pointer.js";

const WAIT = 200; // before the close-up first opens
const HOLD = 450; // how long a finger stays still to open it; a test sets `window.hold`
const peek = document.querySelector("#peek"), hint = document.querySelector("#tip2");
const li = (cls, text) => `<li class="${cls}">${esc(text)}</li>`;
const within = (n, most) => Math.max(8, Math.min(n, most));

// What the close-up would show of the element under the pointer, or under a finger held there, which
// reaches the cards in hand too, and those picked or whose menu is open.
function what(target, finger = false) {
  const view = ui.view, tile = target?.closest(".tile, .sc") ?? (finger ? target?.closest(".slot")?.firstElementChild : null), stack = target?.closest(".pile"), portrait = target?.closest(".face");
  if (!view || document.body.matches(".dragging, :has(.ghost)") || (!finger && !document.querySelector("#pop").hidden) || document.querySelector("dialog[open]")) return null;
  if (tile) {
    // Nor over the cards being picked from, where it would cover the menu.
    const covers = ui.sel.size && tile.dataset.ids.split(",").some((i) => ui.sel.has(Number(i)) || ui.fan.has(Number(i)));
    if (!finger && (covers || target.closest("[data-tip]"))) return null;
    const c = read(view, tile.dataset.ids.split(",").at(-1));
    return { key: `card ${c.id}`, el: tile, card: face(c), other: c.otherFull, lines: story(view, c) };
  }
  if (stack) {
    const [zone, seat] = stack.dataset.pile.split(":"), cards = pile(view, zone, Number(seat));
    if (zone === "library" || !cards.length) return null;
    const names = cards.toReversed().filter((c) => !c?.emblem).slice(0, 10).map((c) => li("", !c || c.down ? "a face-down card" : c.name));
    const emblems = cards.filter((c) => c?.emblem).map((c) => li("h", `Emblem: ${[c.name, ...c.abilities].join(". ")}`));
    const lines = emblems.join("") + (names.length > 1 ? li("h", `${names.length} cards, newest first`) + names.join("") : "");
    const top = topOf(cards);
    return { key: stack.dataset.pile, el: stack, card: top?.emblem ? "" : face(top), lines };
  }
  if (portrait) {
    const seat = Number(portrait.dataset.face), p = view.players[seat], commanders = view.facts.commanders?.value ?? {};
    const found = Object.entries(view.objects).find(([, o]) => o.owner === seat && o.facts?.commander && !o.facts.face_down);
    const hits = Object.entries(p.facts?.commander_damage?.value ?? {}).map(([id, n]) => li("r", `${n} of 21${commanders[id] ? ` from ${commanders[id].name}` : " commander damage"}`));
    const taxes = Object.entries(p.facts?.commander_tax?.value ?? {});
    const tax = taxes.length > 1 ? taxes.map(([id, n]) => li("", `Commander tax ${n}${commanders[id] ? `: ${commanders[id].name}` : ""}`)) : [li("", `Commander tax ${taxes[0]?.[1] ?? 0}`)];
    const lines = li("h", `${who(view, seat)}: ${p.life} life`) + hits.join("") + Object.entries(p.counters ?? {}).map(([name, n]) => li("r", STATUSES.includes(name) ? told(name, n) : name === "poison" ? `${n} of 10 poison` : `${n} ${name}`)).join("") + powers(p.counters?.[RING] ?? 0).map((power) => li("", power)).join("") + tax.join("");
    return { key: `face ${seat}`, el: portrait, card: found ? face(read(view, found[0])) : "", lines };
  }
  return null;
}

function tip(e) {
  hint.hidden = !e;
  if (!e) return;
  paint(hint, `<b>${esc(e.dataset.tip)}</b>${esc(e.dataset.tip2)}`);
  const r = e.getBoundingClientRect(), above = r.y - hint.offsetHeight - 9;
  hint.style.left = `${within(r.x + r.width / 2 - hint.offsetWidth / 2, innerWidth - hint.offsetWidth - 8)}px`;
  hint.style.top = `${above > 4 ? above : r.bottom + 9}px`;
}

function open({ el, card, other, lines }) {
  paint(peek, `${card ? `<div class="sides"><div class="full">${card}</div>${other ? `<div class="full"><img src="${esc(other)}" alt="The other side" draggable="false"></div>` : ""}</div>` : ""}${lines ? `<ul>${lines}</ul>` : ""}`);
  peek.hidden = false;
  const r = el.getBoundingClientRect(), w = peek.offsetWidth + 14, left = r.right + w < innerWidth ? r.right + 14 : r.left - w;
  peek.style.left = `${Math.max(8, left)}px`;
  peek.style.top = `${within(r.top - 60, innerHeight - peek.offsetHeight - 8)}px`;
}

let mouse = null, wanted = null, timer;
const under = () => mouse && document.elementFromPoint(...mouse);
function close() {
  clearTimeout(timer);
  wanted = null;
  peek.hidden = true;
}
function point() {
  const target = under();
  tip(target?.closest("[data-tip]"));
  const found = what(target);
  if (!found) close();
  else if (!peek.hidden) open(found);
  else if (found.key !== wanted) {
    wanted = found.key;
    clearTimeout(timer);
    timer = setTimeout(() => {
      const still = what(under());
      if (still) open(still);
    }, WAIT);
  }
}

addEventListener("pointermove", (event) => {
  if (event.pointerType === "touch") return;
  mouse = [event.clientX, event.clientY];
  point();
});
document.documentElement.addEventListener("pointerleave", (event) => {
  // A finger's close-up closes when it lifts, and another finger's leaving is nothing to it.
  if (event.pointerType === "touch") return;
  mouse = null;
  tip();
  close();
});

// The finger that is down on a card, and whether the last press was held long enough to open the
// close-up: the click that follows such a hold does nothing.
let finger = null, held = false;
function lift() {
  if (!finger) return;
  clearTimeout(finger.timer);
  if (finger.open) peek.hidden = true;
  finger = null;
}
// Opens or redraws the close-up under the finger, and says whether there was one.
function show() {
  const found = finger.on.isConnected && what(finger.on, true);
  if (found) open(found);
  else peek.hidden = true;
  return Boolean(found);
}
addEventListener("pointerdown", (event) => {
  if (!event.isPrimary) return;
  held = false;
  if (event.pointerType !== "touch") return;
  mouse = null;
  tip();
  close();
  lift();
  const on = event.target.closest(".tile, .sc, .pile, .slot");
  if (!on) return;
  finger = { id: event.pointerId, x: event.clientX, y: event.clientY, on };
  finger.timer = setTimeout(() => {
    if (!show()) return;
    finger.open = held = true;
    // It is not a drag any more, and lifting does nothing else.
    putDown();
  }, window.hold ?? HOLD);
});
addEventListener("pointermove", (event) => {
  if (event.pointerId === finger?.id && !finger.open && Math.hypot(event.clientX - finger.x, event.clientY - finger.y) >= SLOP) lift();
});
for (const end of ["pointerup", "pointercancel"]) addEventListener(end, (event) => event.pointerId === finger?.id && lift());
addEventListener("click", (event) => {
  if (held && event.detail) event.stopImmediatePropagation();
}, true);
// What is under a still pointer or finger may change with the table.
drawn.push(() => (finger?.open ? show() : mouse && point()));
