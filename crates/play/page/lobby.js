// Before the game: starting a table, joining one, and getting ready at it.
import { hint } from "./hint.js";
import { forget, kept, sent, spent } from "./open/decks.js";
import { esc, PLAYER } from "./text.js";

const root = document.querySelector("#lobby");
const $ = (q) => root.querySelector(q);

const open = (html) => {
  root.innerHTML = `<div class="panel">${html}</div>`;
  root.hidden = false;
};
export const close = () => (root.hidden = true);

// Says in a line why there is no table here, and offers another.
export function gone(line) {
  document.querySelector("#pop").hidden = true;
  open(`<p role="alert">${esc(line)}</p><div class="row"><button type="button" class="go" data-new>Start a new table</button></div>`);
  $("[data-new]").onclick = () => location.assign("/");
}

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

// What the server says of the caller and of itself.
const me = () => fetch("/api/me").then((answer) => answer.json()).catch(() => ({}));

// Asks how much life, and starts the table. Someone who came by Play this deck and has a seat at a
// waiting table goes there instead.
export async function start() {
  if (sent()) {
    const { table } = await me();
    if (table) return location.replace(table);
  }
  open(`<h1>Start a table</h1><p>How much life?</p>
    <div class="row lives"><button type="button" class="go" data-life="20">20</button><button type="button" class="go" data-life="40">40, for Commander</button></div>
    <p class="refused" role="alert"></p>`);
  const lives = root.querySelectorAll("[data-life]");
  const asking = (is) => lives.forEach((b) => (b.disabled = is));
  lives.forEach((button) => {
    button.onclick = async () => {
      asking(true);
      const answer = await post("/api/tables", { life: Number(button.dataset.life) });
      if (answer.ok) return location.assign((await answer.json()).join_link);
      asking(false);
      $(".refused").textContent = await answer.text();
    };
  });
}

// At a table's address: takes the seat this browser has here, or a free one, or offers those its
// account holds, or says in one line why there is no taking a seat. `none` is told that there is no
// table.
export async function arrive(join, enter, say, none) {
  const answer = await fetch(`/api/tables/${join}`).catch(() => null);
  // A table that has ended is as gone as one never heard of.
  if (answer?.status === 404 || answer?.status === 410) return none("There is no such table.");
  if (!answer?.ok) return say("The server can't be reached.");
  const { started, seats, you, held } = await answer.json();
  if (you !== null) return enter();
  const closed = started ? "The game has already begun." : seats.length >= 4 ? "The table is full." : null;
  const take = async (body) => {
    const answer = await post(`/api/tables/${join}/join`, body);
    if (answer.status === 404) return none("There is no such table.");
    if (!answer.ok) return say(await answer.text());
    close();
    enter();
  };
  if (!held.length) return closed ? say(closed) : take({});
  // Nothing to choose between.
  if (closed && held.length === 1) return take({ seat: held[0] });
  open(`<h1>Your seat</h1><div class="row">${held.map((n) => `<button type="button" data-seat="${n}">Go back to ${esc(seats.find((s) => s.seat === n).name)}</button>`).join("")}
    ${closed ? "" : `<button type="button" class="go" data-another>Play another seat</button>`}</div>`);
  for (const b of root.querySelectorAll("[data-seat]")) b.onclick = () => take({ seat: Number(b.dataset.seat) });
  if (!closed) $("[data-another]").onclick = () => take({});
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

// Numbers each choice of a deck, so that only the latest one's answers count.
let choice = 0;
// The deck of deckdumpster's that the seat is ready with.
let picked = null;

// Marks the deck the seat is ready with.
const mark = () => root.querySelectorAll("[data-deck]").forEach((b) => b.setAttribute("aria-pressed", b.dataset.id === picked));

// Gives the seat these lists, and says what came of it. Lines that can't be read are marked beside
// their boxes, which are given the lists first where those did not come from them.
async function give(join, lists, turn, deck = null) {
  const boxes = () => [...root.querySelectorAll(".list")];
  for (const box of boxes()) box.querySelector("ul").innerHTML = "";
  looking = true;
  picked = null;
  mark();
  mine("Looking up the cards…");
  const answer = await post(`/api/tables/${join}/deck`, { lists });
  if (turn !== choice) return;
  looking = false;
  if (answer.ok) {
    picked = deck;
    mark();
    return mine(summary(await answer.json()));
  }
  if (answer.status !== 422) return mine(await answer.text());
  const { wrong } = await answer.json();
  $(".pasting").open = true;
  for (const w of wrong) boxes()[w.list].querySelector("ul").insertAdjacentHTML("beforeend", `<li>Line ${w.line}: <code>${esc(w.text)}</code> — ${esc(w.reason)}</li>`);
  mine("Fix the marked lines and send the deck again.");
}

// A list that was not typed here.
function giveList(join, list, turn, deck) {
  put($(".list"), list);
  return give(join, [list], turn, deck);
}

// The decks of deckdumpster at `address`, read in the browser with the player's own sign-in there.
function theirDecks(join, address) {
  const FILTERED = 8;
  let decks = [], shown = null, latest = 0;

  // What it answers, or null where the player has not signed in there.
  const ask = async (path) => {
    const answer = await fetch(`${address}/api/play/decks${path}`, { credentials: "include", signal: AbortSignal.timeout(15000) });
    if (answer.status === 401) return null;
    if (!answer.ok) throw new Error(answer.status);
    return answer.json();
  };
  const unreachable = "deckdumpster can't be reached.";

  function filter() {
    const sought = $(".filter").value.trim().toLowerCase();
    root.querySelectorAll(".theirs li").forEach((item) => (item.hidden = !item.textContent.toLowerCase().includes(sought)));
  }

  // `given` is the answer, null without a sign-in, or false where there was none.
  function draw(given) {
    const now = JSON.stringify(given);
    if (now === shown) return;
    shown = now;
    decks = given?.decks ?? [];
    const line = given === false ? unreachable : given && !decks.length ? "You have no decks in deckdumpster yet." : "";
    $(".said").textContent = line;
    $("[data-signin]").hidden = given !== null;
    $(".filter").hidden = decks.length <= FILTERED;
    $(".theirs").innerHTML = decks.map(({ id, name, commander }, i) => `<li><button type="button" data-deck="${i}" data-id="${esc(id)}"><b>${esc(name)}</b>${commander ? ` <span>${esc(commander)}</span>` : ""}</button></li>`).join("");
    filter();
    mark();
  }

  async function read() {
    const turn = ++latest;
    let given;
    try {
      given = await ask("");
      if (given && !Array.isArray(given.decks)) given = false;
    } catch {
      given = false;
    }
    if (turn !== latest) return;
    draw(given);
    const player = given?.player?.trim();
    if (player) post(`/api/tables/${join}/name`, { name: player });
  }

  async function use(deck) {
    const turn = ++choice;
    looking = true;
    mine("Looking up the cards…");
    let given = false;
    try {
      given = await ask(`/${encodeURIComponent(deck.id)}`);
    } catch {}
    if (turn !== choice) return;
    if (typeof given?.list === "string") return giveList(join, given.list, turn, String(deck.id));
    looking = false;
    if (given !== null) return mine(unreachable);
    mine(told.yours ? summary(told.yours) : "");
    read();
  }

  $(".pick").hidden = false;
  $(".filter").oninput = filter;
  $(".theirs").onclick = (event) => {
    const button = event.target.closest("[data-deck]");
    if (button) use(decks[button.dataset.deck]);
  };
  $("[data-signin]").onclick = () => window.open(`${address}/auth/login`, "_blank", "noopener");
  // Coming back, as from signing in there.
  const back = () => {
    if (!root.hidden && !document.hidden && $(".theirs")) read();
  };
  addEventListener("focus", back);
  addEventListener("visibilitychange", back);
  read();
}

function build(join, begin) {
  const link = location.origin + location.pathname;
  open(`<h1>Waiting to begin</h1><p class="life"></p>
    <div class="invite"><input readonly aria-label="Link to this table" value="${esc(link)}"><button type="button" data-copy>Copy link</button></div>
    <ul class="seats"></ul>
    <p class="mine" role="status"></p>
    <div class="choose" hidden>
      <section class="pick" hidden><h2>Which deck?</h2>
        <input type="search" class="filter" aria-label="Filter your decks" placeholder="Filter by name or commander" hidden>
        <p class="said" role="status"></p><button type="button" class="go" data-signin hidden>Sign in to deckdumpster</button>
        <ul class="theirs"></ul></section>
      <details class="pasting"><summary>Paste a list</summary>
        <form class="decks"><div class="sent"><h2>Your decks</h2><ul></ul></div><div class="lists">${deckBox(0)}</div>
          <div class="row"><button type="button" data-second>Add a second deck</button><button class="go" data-use>Use this deck</button></div></form></details>
    </div>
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
    if (!$(".sent")) return;
    yourDecks();
    offer();
  });
  $("form").onsubmit = (event) => {
    event.preventDefault();
    give(join, [...root.querySelectorAll(".list textarea")].map((box) => box.value), ++choice);
  };
  me().then(({ deckdumpster }) => {
    $(".choose").hidden = false;
    if (deckdumpster) theirDecks(join, deckdumpster);
    else $(".pasting").open = true;
    const list = sent();
    if (!list) return;
    spent();
    giveList(join, list, ++choice);
  });
}

const summary = ({ cards, commanders }) => `Ready: ${cards} cards. ${commanders.length ? `Commander: ${commanders.join(" and ")}` : "No commander"}.`;

// The line under the boxes, and no second sending while one is looked up.
function mine(text) {
  $(".mine").textContent = text;
  $("[data-use]").disabled = looking;
}

// Your name as the waiting table has it.
export const myName = () => told?.seats.find((s) => s.seat === told.you).name ?? "";

// Gives up your seat at the waiting table, and goes to the start page.
export async function leave() {
  const answer = await post(`/api/tables/${told.table}/leave`, {});
  if (answer.ok) return location.replace("/");
  hint(await answer.text());
}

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
