// Your hand: two layouts for one row, tucked below the edge, and the same arc raised and enlarged
// when you reach for it, with the card you reached for still under the pointer.
import { face, pile } from "./card.js";
import { esc } from "./text.js";
import { paint } from "./paint.js";

// Places the raised row, wider than the screen may be, for one card: its middle stands where it does in the tucked row, so
// every card can be reached and the middle one is in the middle. The row moves only on going on to another card, as far
// from the middle on either side, and past halfway to the next, so that a pointer resting on the line moves nothing.
// Worked from the tucked places: the slots may already be on their way.
const hand = document.querySelector("#hand"), REACH = 0.625, SLACK = 4;
let over, left, right;
const px = (slot, name) => parseFloat(slot.style.getPropertyValue(name));
function follow(event) {
  if (document.body.classList.contains("dragging")) return;
  const slots = [...hand.children], last = slots.at(-1);
  if (!last) return;
  const small = px(last, "--w0"), big = px(last, "--w1"), gap = px(slots[0], "--w0");
  const middle = (slot) => px(slot, "--l0") + small / 2, x = event.clientX - hand.getBoundingClientRect().left;
  const known = slots.includes(over), from = known && x - middle(over);
  if (!known || from < left || from > right) {
    // Reached for, it is the card seen under the pointer, which may be near its edge; going along, the nearest.
    const next = known
      ? slots.reduce((a, b) => (Math.abs(x - middle(b)) < Math.abs(x - middle(a)) ? b : a))
      : (slots.findLast((s) => px(s, "--l0") <= x) ?? slots[0]);
    over?.classList.remove("over");
    next.classList.add("over");
    over = next;
    const at = x - middle(over);
    left = Math.min(-gap * REACH, at - SLACK);
    right = Math.max(gap * REACH, at + SLACK);
  }
  hand.shift = middle(over) - big / 2 - px(over, "--l1");
  hand.style.setProperty("--shift", `${hand.shift}px`);
}
hand.addEventListener("pointerenter", follow);
hand.addEventListener("pointermove", follow);
hand.addEventListener("pointerleave", () => {
  over?.classList.remove("over");
  over = undefined;
});

export function drawHand(view, W) {
  // The opening hand lies in the middle of the table until the game begins.
  const el = document.querySelector("#hand"), hand = view.facts.first_hands ? [] : pile(view, "hand", view.you), n = hand.length, c = (n - 1) / 2;
  const hw = 134, big = Math.min(230, innerHeight * 0.27), s = big / hw, room = el.clientWidth;
  const g0 = Math.min(hw * 0.8, (room - hw) / Math.max(1, n - 1)), a = (room - g0 * (n - 1) - hw) / 2;
  const grow = big * 0.14, g1 = n < 3 ? g0 * s : Math.min(g0 * s, (W - 40 - big - grow * 2 - big * 1.026) / (n - 1.9));
  const b = (W - g1 * (n - 1) - big) / 2 - el.offsetLeft, push = Math.max(0, big * 1.14 - g1) * 0.45;
  el.style.cssText = `--hw:${hw}px;--s:${s};--push:${push}px;--down:${big * 1.395 * 0.26}px;--tall:${big * 1.395 + 14}px;--shift:${el.shift ?? 0}px`;
  // Where the top of the card pointed at comes to, once it has lifted (see style.css).
  el.opened = innerHeight - big * 1.395 * 1.14 - 10;
  const old = el.slots ?? new Map(), now = new Map();
  hand.forEach((card, k) => {
    const key = card?.id ?? `unseen ${k}`, u = c ? (k - c) / c : 0, edge = k === n - 1;
    const e = old.get(key) ?? Object.assign(document.createElement("div"), { className: "slot" });
    paint(e, `<div class="hc" role="img" aria-label="${esc(card?.name ?? "a card you can't see")}"${card ? ` data-ids="${card.id}"` : ""}>${face(card)}</div>`);
    e.style.cssText = `--l0:${a + g0 * k}px;--w0:${edge ? hw : g0}px;--l1:${b + g1 * k}px;--w1:${edge ? big : g1}px;--r:${u * Math.min(7, c * 2.2)}deg;--y:${u * u * Math.min(16, c * 6)}px`;
    now.set(key, e);
  });
  old.forEach((e, key) => now.has(key) || e.remove());
  let k = 0;
  now.forEach((e) => {
    if (el.children[k] !== e) el.insertBefore(e, el.children[k] ?? null);
    k++;
  });
  el.slots = now;
}
