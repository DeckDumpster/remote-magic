// What the two drafting pages share.
import { esc, picture } from "../text.js";

export const app = document.querySelector("#app");

// One line over the page, or none.
export function say(text) {
  const line = document.querySelector("#line");
  line.textContent = text;
  line.hidden = !text;
}

export const UNREACHED = "The server can't be reached.";
export const LONG = 15000;

// Asks this server; a `body` makes it a POST. A sign-in that has run out is renewed by loading the
// page again.
export async function ask(url, body) {
  const how = body === undefined ? {} : { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) };
  const answer = await fetch(url, { ...how, signal: AbortSignal.timeout(LONG) }).catch(() => new Response(UNREACHED, { status: 503 }));
  if (answer.status === 401) location.reload();
  return answer;
}

// The name deckdumpster knows the caller by, which a table gives their seat, or none where it does
// not say: the account's name then stands.
export async function player() {
  try {
    const { deckdumpster } = await (await ask("/api/me")).json();
    if (!deckdumpster) return;
    const answer = await fetch(`${deckdumpster}/api/play/decks`, { credentials: "include", signal: AbortSignal.timeout(5000) });
    if (answer.ok) return (await answer.json()).player?.trim() || undefined;
  } catch {}
}

// A browser makes no click of a press whose button is replaced before the release, so what would
// replace the one pressed waits until then.
let down = null, letGo = 0;
const waiting = new Map();

// Puts `html` in `into`, keeping the keyboard where it was, elements being known by `data-key`, and
// each row of columns where it was scrolled to.
export function put(into, html) {
  if (down && into.contains(down)) return void waiting.set(into, html);
  waiting.delete(into);
  paint(into, html);
}

function paint(into, html) {
  if (into.painted === html) return;
  const held = into.contains(document.activeElement) ? document.activeElement.dataset.key : undefined;
  const scrolls = [...into.querySelectorAll(".mine")].map((m) => m.scrollLeft);
  into.innerHTML = into.painted = html;
  into.querySelectorAll(".mine").forEach((m, i) => (m.scrollLeft = scrolls[i] ?? 0));
  if (held !== undefined) into.querySelector(`[data-key="${CSS.escape(held)}"]`)?.focus({ preventScroll: true });
}

function release() {
  clearTimeout(letGo);
  down = null;
  for (const [into, html] of waiting) paint(into, html);
  waiting.clear();
}

addEventListener("pointerdown", (event) => {
  if (!event.isPrimary || event.button !== 0) return;
  clearTimeout(letGo);
  down = event.target.closest?.("button") ?? null;
  if (!down) release();
}, true);
// After the click's own handlers. A finger's click comes a moment after its lift, and some presses
// make none.
addEventListener("click", release);
for (const end of ["pointerup", "pointercancel"]) {
  addEventListener(end, () => down && (letGo = setTimeout(release, 300)), true);
}

const RARITY = ["common", "uncommon", "rare", "special", "mythic", "bonus"];
export const basic = (card) => /\bBasic\b.*\bLand\b/.test(card.type);

// The art of the rarest card in `cards` that is not a basic land, the first listed of those.
export function artCards(cards) {
  let best = null;
  for (const card of cards) {
    if (card.picture && !basic(card) && (!best || RARITY.indexOf(card.rarity) > RARITY.indexOf(best.rarity))) best = card;
  }
  return best ? picture(best.picture.replace("/normal/", "/art_crop/")) : "";
}

// A pack's picture.
export const art = (pack) => artCards(pack.cards);

// How many boosters a cube's loose cards can make: the least of commons / 11, uncommons / 3, and
// rares and mythics together, rounded down, excluding basic lands and other rarities.
export function maxBoosters(cards) {
  let commons = 0, uncommons = 0, rares = 0;
  for (const card of cards) {
    if (!card.deal || basic(card)) continue;
    if (card.rarity === "common") commons += card.deal;
    else if (card.rarity === "uncommon") uncommons += card.deal;
    else if (card.rarity === "rare" || card.rarity === "mythic") rares += card.deal;
  }
  return Math.min(Math.floor(commons / 11), Math.floor(uncommons / 3), rares);
}

export const art_of = (pack) => {
  const style = art(pack);
  return `<i${style ? ` style="${style}"` : ""}></i>`;
};

export const chip = (seat, text, cls = "") => `<span class="chip ${cls}" style="--p:var(--p${seat})">${esc(text)}</span>`;

// Whose pick each pick is, for the two picks each player has.
export function turns(order, seats, first = 0) {
  const row = Array.from({ length: seats }, (_, i) => (first + i) % seats);
  return [...row, ...(order === "snake" ? [...row].reverse() : row)];
}

// A picture that does not come leaves what is under it.
document.addEventListener("error", (event) => event.target.tagName === "IMG" && event.target.remove(), true);
// A page come back to by Back is read again.
addEventListener("pageshow", (event) => event.persisted && location.reload());
