// A finished draft: every player's deck, the way to the table and the next draft.
import { esc } from "../text.js";
import { hint } from "../hint.js";
import { app, ask, put } from "./common.js";

// How often it is asked whether the draft's table is waiting.
const ASK_EVERY = 2000;

// The draft as last told, how to draw it again, and who a seat is.
let view = null, draw = null, name = null;
// Whether a table waits, unknown until told; the life asked for; and what came of asking for one.
let open = null, life = "20", busy = false, said = "";

const url = (what) => `/api/drafts/${view.draft}${what}`;

async function look() {
  if (!view) return;
  const answer = await ask(url("/table"));
  if (!answer.ok || !view) return;
  const told = await answer.json().catch(() => null);
  if (told && told.open !== open) {
    open = told.open;
    draw();
  }
}

function deck({ seat, cards, list }) {
  const mine = seat === view.you;
  const packs = view.taken.filter((t) => t.seat === seat).map((t) => view.packs.find((p) => p.id === t.pack));
  const lifeBox = mine && open === false ? `<label class="life">Life <input type="number" min="1" max="999" value="${esc(life)}" data-life data-key="life"></label>` : "";
  const table = mine ? `<button type="button" class="go" data-table data-key="table"${busy ? " disabled" : ""}>Take it to the table</button>` : "";
  return `<section class="panel deckc" data-deck="${seat}" style="--p:var(--p${seat})"><h2>${mine ? "Your deck" : `${esc(name(seat))}’s deck`} · ${cards} cards</h2>
    ${packs.map((p) => `<button type="button" data-pack="${p.id}" data-key="pack:${p.id}">${esc(p.name)}</button>`).join("")}
    ${lifeBox}
    <div class="row">${table}<button type="button" data-copy-list="${seat}" data-key="copy:${seat}">Copy the list</button></div>
    ${mine && said ? `<p class="said" role="status">${esc(said)}</p>` : ""}</section>`;
}

// The page of the decks, as `told` has the draft.
export function decks(told, redraw, who) {
  const first = !view;
  [view, draw, name] = [told, redraw, who];
  if (first) {
    look();
    setInterval(look, ASK_EVERY);
  }
  // The host starts the next one; the others follow once there is one.
  const again = view.you === 0 ? `<button type="button" data-again data-key="again">Draft again</button>`
    : view.next ? `<a class="button" href="/draft/${esc(view.next)}" data-key="next">Join the next draft</a>` : "";
  put(app, `<nav><a href="/draft" data-key="back">All drafts</a></nav>
    <div class="top"><h1 class="grow">Ready to play</h1>${again}</div>
    <div class="decks">${view.decks.map(deck).join("")}</div>
    <p>Each player sees this page, and takes their own deck to the table.</p>`);
}

// The draft has gone from under the page.
export function forget() {
  view = null;
}

async function take() {
  busy = true;
  said = "Looking up the cards…";
  draw();
  const answer = await ask(url("/table"), { life: Math.trunc(Number(life)) });
  if (answer.ok) return location.assign((await answer.json()).join_link);
  busy = false;
  said = await answer.text();
  draw();
}

async function again() {
  const answer = await ask(url("/again"), null);
  if (!answer.ok) return hint(await answer.text());
  location.assign(`/draft/${(await answer.json()).draft}`);
}

// A press of one of this page's buttons.
export function pressed(button) {
  const d = button.dataset;
  if (d.table !== undefined) take();
  if (d.again !== undefined) again();
  if (d.copyList !== undefined) {
    const { list } = view.decks.find((deck) => deck.seat === Number(d.copyList));
    navigator.clipboard.writeText(list).then(() => (button.textContent = "Copied"), () => hint("The list could not be copied."));
  }
}

app.addEventListener("input", (event) => {
  if (event.target.dataset.life !== undefined) life = event.target.value;
});
