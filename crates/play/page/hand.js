// Your hand: two layouts for one row, tucked below the edge, and the same arc raised and enlarged
// when you reach for it, with the card you reached for still under the pointer.
import { face, pile } from "./card.js";
import { esc } from "./text.js";
import { paint } from "./paint.js";

// Places the raised row, wider than the screen may be, for the card whose place in the tucked row the pointer is over: that
// card stands where it does in the tucked row, so every card can be reached and the middle one is in the middle. The row
// moves only on going on to another card, and a few pixels past the line, so that a hand resting on it moves nothing.
// Worked from the tucked places: the slots may already be on their way.
const hand = document.querySelector("#hand"), SLACK = 4;
let over;
function follow(event) {
  if (document.body.classList.contains("dragging")) return;
  const px = (slot, name) => parseFloat(slot.style.getPropertyValue(name)), slots = [...hand.children];
  if (!slots.length) return;
  const x = event.clientX - hand.getBoundingClientRect().left;
  const still = slots.includes(over) && x >= px(over, "--l0") - SLACK && x <= px(over, "--l0") + px(over, "--w0") + SLACK;
  if (!still) over = slots.findLast((s) => px(s, "--l0") <= x) ?? slots[0];
  const [l0, w0, l1, w1] = ["--l0", "--w0", "--l1", "--w1"].map((name) => px(over, name)), last = slots.at(-1);
  // In a large hand little of each card shows: what shows of this one must still reach past the pointer.
  hand.shift = Math.max(l0 - (px(last, "--w1") - px(last, "--w0")) / 2, l0 + w0 + SLACK + 1 - w1) - l1;
  hand.style.setProperty("--shift", `${hand.shift}px`);
}
hand.addEventListener("pointerenter", follow);
hand.addEventListener("pointermove", follow);
hand.addEventListener("pointerleave", () => (over = undefined));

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
