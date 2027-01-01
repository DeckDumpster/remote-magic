// Before the game: starting a table, joining one, and getting ready at it.
import { forget, kept } from "./open/decks.js";
import { esc, PLAYER } from "./text.js";

const root = document.querySelector("#lobby");
const $ = (q) => root.querySelector(q);

const open = (html) => {
  root.innerHTML = `<div class="panel">${html}</div>`;
  root.hidden = false;
};
export const close = () => (root.hidden = true);

// Posts `body`, and gives back the answer, or one that says the server could not be reached. A
// sign-in that has run out is renewed by loading the page again.
const post = async (url, body) => {
  const answer = await fetch(url, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  }).catch(() => new Response("The server can't be reached.", { status: 503 }));
  if (answer.status === 401) location.reload();
  return answer;
};

const NAME = `<label>Your name <input name="who" autocomplete="nickname" required></label>`;

// A form that sends what `ask` makes of it, and says why if that is refused. The name starts as the
// account's, where there is one.
function form(ask, seated) {
  const f = $("form");
  fetch("/api/me")
    .then((answer) => answer.json())
    .then(({ name }) => (f.elements.who.value ||= name ?? ""))
    .catch(() => {});
  f.onsubmit = async (event) => {
    event.preventDefault();
    const answer = await ask(new FormData(f));
    if (answer.ok) seated(await answer.json());
    else $(".refused").textContent = await answer.text();
  };
}

export function start() {
  open(`<h1>Start a table</h1><form>${NAME}
    <fieldset><legend>Life</legend>
      <label><input type="radio" name="life" value="40" checked> 40, for Commander</label>
      <label><input type="radio" name="life" value="20"> 20</label>
    </fieldset>
    <button class="go">Start a table</button><p class="refused" role="alert"></p></form>`);
  form(
    (data) => post("/api/tables", { name: data.get("who"), life: Number(data.get("life")) }),
    ({ join_link }) => location.assign(join_link),
  );
}

// At a table's address: takes the seat this browser has here, offers those its account holds, or
// asks for a name, or says in one line why there is no taking a seat.
export async function arrive(join, enter, say) {
  const answer = await fetch(`/api/tables/${join}`).catch(() => null);
  if (!answer?.ok) return say(answer ? "There is no such table." : "The server can't be reached.");
  const { started, seats, life, you, held } = await answer.json();
  if (you !== null) return enter();
  const closed = started ? "The game has already begun." : seats.length >= 4 ? "The table is full." : null;
  const taken = () => {
    close();
    enter();
  };
  const ask = (body) => post(`/api/tables/${join}/join`, body);
  const back = async (seat) => {
    const answer = await ask({ seat });
    if (answer.ok) taken();
    else say(await answer.text());
  };
  const another = (name, button) => `<form>${name}<button class="go">${button}</button><p class="refused" role="alert"></p></form>`;
  if (held.length) {
    // Nothing to choose between.
    if (closed && held.length === 1) return back(held[0]);
    open(`<h1>Your seat</h1><div class="row">${held.map((s) => `<button type="button" data-seat="${s}">Go back to ${esc(seats[s].name)}</button>`).join("")}</div>
      ${closed ? "" : another(NAME, "Play another seat")}`);
    for (const b of root.querySelectorAll("[data-seat]")) b.onclick = () => back(Number(b.dataset.seat));
    if (closed) return;
    // The server numbers it, to tell the two apart.
    $("form").elements.who.value = seats[held[0]].name;
  } else {
    if (closed) return say(closed);
    open(`<h1>Join the table</h1><p>${seats.map((s) => esc(s.name)).join(", ")} at a table of ${life} life.</p>
      ${another(NAME, "Join")}`);
  }
  form((data) => ask({ name: data.get("who") }), taken);
}

// The table as it waits, as the server last told it.
let told = null, looking = false;

const deckBox = (n) => `<div class="list"><textarea aria-label="${n ? "Second deck" : "Your deck"}" placeholder="1 Sol Ring" spellcheck="false"></textarea><ul class="wrong" role="alert"></ul></div>`;

const put = (box, list) => {
  box.querySelector("textarea").value = list;
  box.querySelector("ul").innerHTML = "";
};

// The decks sent to this browser, each a click from a box.
function yourDecks() {
  const decks = kept();
  $(".sent").hidden = !decks.length;
  $(".sent ul").innerHTML = decks.map(({ name }) => `<li><button type="button" data-put>${esc(name)}</button><button type="button" data-remove aria-label="Remove ${esc(name)}">✕</button></li>`).join("");
  root.querySelectorAll(".sent li").forEach((item, i) => {
    item.querySelector("[data-put]").onclick = () => {
      const [first, second] = root.querySelectorAll(".list");
      put(second && first.querySelector("textarea").value.trim() ? second : first, decks[i].list);
    };
    item.querySelector("[data-remove]").onclick = () => {
      forget(decks[i].name);
      yourDecks();
    };
  });
}

// Puts the newest deck in the first box, if that is empty.
function offer() {
  const first = $(".list");
  const [newest] = kept();
  if (newest && !first.querySelector("textarea").value) put(first, newest.list);
}

function build(join, begin) {
  const link = location.origin + location.pathname;
  open(`<h1>Waiting to begin</h1><p class="life"></p>
    <div class="invite"><input readonly aria-label="Link to this table" value="${esc(link)}"><button type="button" data-copy>Copy link</button></div>
    <ul class="seats"></ul>
    <form class="decks"><div class="sent"><h2>Your decks</h2><ul></ul></div><div class="lists">${deckBox(0)}</div>
      <div class="row"><button type="button" data-second>Add a second deck</button><button class="go" data-use>Use this deck</button></div>
      <p class="mine" role="status"></p></form>
    <button type="button" class="go" data-begin>Begin the game</button>`);
  $("[data-copy]").onclick = (event) =>
    navigator.clipboard.writeText(link).then(
      () => (event.target.textContent = "Copied"),
      () => $(".invite input").select(),
    );
  $("[data-second]").onclick = (event) => {
    $(".lists").insertAdjacentHTML("beforeend", deckBox(1));
    $("[data-use]").textContent = "Use these decks";
    event.target.remove();
  };
  $("[data-begin]").onclick = begin;
  yourDecks();
  offer();
  // Another tab has been sent a deck, or has removed one.
  addEventListener("storage", () => {
    yourDecks();
    offer();
  });
  $("form").onsubmit = async (event) => {
    event.preventDefault();
    const boxes = [...root.querySelectorAll(".list")];
    for (const box of boxes) box.querySelector("ul").innerHTML = "";
    looking = true;
    mine("Looking up the cards…");
    const answer = await post(`/api/tables/${join}/deck`, { lists: boxes.map((b) => b.querySelector("textarea").value) });
    looking = false;
    if (answer.ok) return mine(summary(await answer.json()));
    if (answer.status !== 422) return mine(await answer.text());
    const { wrong } = await answer.json();
    for (const w of wrong) boxes[w.list].querySelector("ul").insertAdjacentHTML("beforeend", `<li>Line ${w.line}: <code>${esc(w.text)}</code> — ${esc(w.reason)}</li>`);
    mine("Fix the marked lines and send the deck again.");
  };
}

const summary = ({ cards, commanders }) => `Ready: ${cards} cards. ${commanders.length ? `Commander: ${commanders.join(" and ")}` : "No commander"}.`;

// The line under the boxes, and no second sending while one is looked up.
function mine(text) {
  $(".mine").textContent = text;
  $("[data-use]").disabled = looking;
}

// Your name as the waiting table has it.
export const myName = () => told?.seats[told.you].name ?? "";

export function waiting(message, join, begin) {
  if (!told) build(join, begin);
  const before = told?.yours;
  told = message;
  const { seats, life, you, yours } = message;
  $(".life").textContent = `${life} life each.`;
  $(".seats").innerHTML = seats.map((s) => `<li style="--p:${PLAYER[s.seat]}"><div><b>${esc(s.name)}${s.seat === you ? " (you)" : ""}</b>${s.seat === you ? ` <button type="button" data-settings>Settings</button>` : ""}</div><span class="${s.ready ? "ready" : ""}">${s.ready ? "Ready" : "Not ready"}</span></li>`).join("");
  $("[data-begin]").disabled = seats.length < 2 || !seats.every((s) => s.ready);
  // A failed sending has said why, which another player's news must not write over.
  if (!looking && (yours || before)) mine(yours ? summary(yours) : "");
}
