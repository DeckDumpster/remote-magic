// Your hand: two layouts for one row, tucked below the edge, and the same arc raised and enlarged
// when you reach for it, with the card you reached for still under the pointer.
import { arrange, arranged, arrived } from "./arrange.js";
import { face, pile } from "./card.js";
import { esc } from "./text.js";
import { paint } from "./paint.js";

// Places the raised row, wider than the screen may be, for one card: its middle stands where it does in the tucked row, so
// every card can be reached and the middle one is in the middle. The row moves only on going on to another card, as far
// from the middle on either side, and past halfway to the next, so that a pointer resting on the line moves nothing.
// Worked from the tucked places: the slots may already be on their way.
const hand = document.querySelector("#hand"), REACH = 0.625, SLACK = 4;
let over, left, right;
// A card just let go, which stays the one pointed at, wherever on it the pointer is, until the pointer goes on.
let put;
function rest() {
  put?.classList.remove("put");
  put = undefined;
}
const px = (slot, name) => parseFloat(slot.style.getPropertyValue(name));
const middle = (slot) => px(slot, "--l0") + px(hand.lastElementChild, "--w0") / 2;
const nearest = (slots, x) => slots.reduce((a, b) => (Math.abs(x - middle(b)) < Math.abs(x - middle(a)) ? b : a));
const inHand = (x) => x - hand.getBoundingClientRect().left;
const leaves = (x) => x - middle(over) < left || x - middle(over) > right;
// Makes `slot` the card the row stands for, until the pointer, now at `x`, is out of its reach.
function stand(slot, x) {
  if (over !== slot) over?.classList.remove("over");
  if (put !== slot) rest();
  over = slot;
  over.classList.add("over");
  const at = x - middle(over), reach = px(hand.firstElementChild, "--w0") * REACH;
  left = Math.min(-reach, at - SLACK);
  right = Math.max(reach, at + SLACK);
  place();
}
function place() {
  hand.shift = middle(over) - px(hand.lastElementChild, "--w1") / 2 - px(over, "--l1");
  hand.style.setProperty("--shift", `${hand.shift}px`);
}
function follow(event) {
  if (document.body.classList.contains("dragging") || moving) return;
  const slots = [...hand.children], x = inHand(event.clientX);
  if (!slots.length) return;
  // Reached for, it is the card seen under the pointer, which may be near its edge; going along, the nearest.
  if (!slots.includes(over)) stand(slots.findLast((s) => px(s, "--l0") <= x) ?? slots[0], x);
  else if (!leaves(x)) place();
  // From a card just let go, to the one beside it.
  else if (put) stand(slots[slots.indexOf(over) + (x - middle(over) < left ? -1 : 1)] ?? over, x);
  else stand(nearest(slots, x), x);
}
hand.addEventListener("pointerenter", follow);
hand.addEventListener("pointermove", follow);
function leave() {
  if (moving) return;
  rest();
  over?.classList.remove("over");
  over = undefined;
}
hand.addEventListener("pointerleave", leave);
// A browser says nothing of leaving if the pointer goes before it has seen the hand drawn again under it.
addEventListener("pointermove", (e) => hand.contains(e.target) || leave());

// A card moved along the hand: its id, and the order the hand would have if it were let go now. Its place is a gap that
// goes with it, and the row stands for that place as it does for a card pointed at.
let moving = null, last;
const known = () => [...hand.slots.keys()].filter((key) => typeof key === "number");
// The card `id` is held with its middle at `clientX`.
export function moveAlong(id, clientX) {
  if (!hand.slots?.has(id)) return;
  const x = inHand(clientX), slot = hand.slots.get(id);
  rest();
  moving ??= { id, ids: known() };
  slot.classList.add("held");
  // Come back into the hand, or gone far since the last move, the row may stand for another card: then the gap goes
  // straight to the place pointed at.
  if (over === slot && !leaves(x)) return;
  const ids = moving.ids, slots = [...hand.children], from = ids.indexOf(id);
  const to = Math.min(slots.indexOf(nearest(slots, x)), ids.length - 1);
  if (to !== from) {
    ids.splice(to, 0, ...ids.splice(from, 1));
    // Only the card held moves in the page: one taken out and put back would jump to its place.
    hand.insertBefore(slot, slots[to < from ? to : to + 1] ?? null);
    drawHand(...last);
  }
  stand(slot, x);
}
// The card is let go: where it is, or to go back to where it was. `at` is where a pointer that stays is then.
export function endMove(keep, at) {
  if (!moving) return;
  const { id, ids } = moving, slot = hand.slots.get(id), [view] = last;
  moving = null;
  slot?.classList.remove("held");
  if (keep) {
    if (slot && at !== undefined) {
      // As far to go on outwards from here as from the middle of a card, and back across it as from any card.
      const from = inHand(at) - middle(slot), reach = px(hand.firstElementChild, "--w0") * REACH;
      put = slot;
      slot.classList.add("put");
      [left, right] = [Math.min(0, from) - reach, Math.max(0, from) + reach];
    }
    return arrange(view.you, ids);
  }
  if (slot) {
    const was = arranged(pile(view, "hand", view.you), view.you).findIndex((c) => c?.id === id);
    slot.remove();
    hand.insertBefore(slot, hand.children[was] ?? null);
  }
  drawHand(...last);
}
// How large the card pointed at is, and the height above which one held is no longer in the hand.
export const raised = () => ({ w: hand.big * 1.14, line: innerHeight - hand.big * 1.395 * 0.74 });

export function drawHand(view, W) {
  last = [view, W];
  // The opening hand lies in the middle of the table until the game begins.
  const el = document.querySelector("#hand"), hand = view.facts.first_hands ? [] : arranged(pile(view, "hand", view.you), view.you, moving?.ids), n = hand.length, c = (n - 1) / 2;
  const hw = 134, big = Math.min(230, innerHeight * 0.27), s = big / hw, room = el.clientWidth;
  const g0 = Math.min(hw * 0.8, (room - hw) / Math.max(1, n - 1)), a = (room - g0 * (n - 1) - hw) / 2;
  const grow = big * 0.14, g1 = n < 3 ? g0 * s : Math.min(g0 * s, (W - 40 - big - grow * 2 - big * 1.026) / (n - 1.9));
  const b = (W - g1 * (n - 1) - big) / 2 - el.offsetLeft, push = Math.max(0, big * 1.14 - g1) * 0.45;
  el.style.cssText = `--hw:${hw}px;--s:${s};--push:${push}px;--down:${big * 1.395 * 0.26}px;--tall:${big * 1.395 + 14}px;--shift:${el.shift ?? 0}px`;
  // Where the top of the card pointed at comes to, once it has lifted (see style.css).
  el.opened = innerHeight - big * 1.395 * 1.14 - 10;
  el.big = big;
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
  // While a card is held, what comes to the hand or leaves it does so in the order being made.
  if (moving) moving.ids = known();
  else arrived(view.you, known());
}
