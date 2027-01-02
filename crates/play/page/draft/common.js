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

// Puts `html` in `into`, keeping the keyboard where it was: elements are known by `data-key`.
export function put(into, html) {
  if (into.painted === html) return;
  const held = into.contains(document.activeElement) ? document.activeElement.dataset.key : undefined;
  into.innerHTML = into.painted = html;
  if (held !== undefined) into.querySelector(`[data-key="${CSS.escape(held)}"]`)?.focus({ preventScroll: true });
}

const RARITY = ["common", "uncommon", "rare", "special", "mythic", "bonus"];
const basic = (card) => /\bBasic\b.*\bLand\b/.test(card.type);

// A pack's picture: the art of its rarest card that is not a basic land, the first listed of those.
export function art(pack) {
  let best = null;
  for (const card of pack.cards) {
    if (card.picture && !basic(card) && (!best || RARITY.indexOf(card.rarity) > RARITY.indexOf(best.rarity))) best = card;
  }
  return best ? picture(best.picture.replace("/normal/", "/art_crop/")) : "";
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
