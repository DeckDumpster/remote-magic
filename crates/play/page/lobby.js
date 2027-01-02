// Before the game: starting a table, joining one, and getting ready at it.
import { openPop } from "./features/menu.js";
import { arriving, halvesAt, others, picking, same, setHalves } from "./halves.js";
import { hint } from "./hint.js";
import { forget, kept, sent, spent } from "./open/decks.js";
import { esc, PLAYER } from "./text.js";

const root = document.querySelector("#lobby");
const $ = (q) => root.querySelector(q);

// What Wizards' Fan Content Policy asks to be said, word for word.
const NOTICE = "remote-magic is unofficial Fan Content permitted under the Fan Content Policy. Not approved/endorsed by Wizards. Portions of the materials used are property of Wizards of the Coast. ©Wizards of the Coast LLC.";

const open = (html) => {
  root.innerHTML = `<div class="panel">${html}</div><p class="notice">${NOTICE}</p>`;
  root.hidden = false;
};
export const close = () => {
  if (!root.hidden && document.querySelector("#pop [data-kick-yes]")) document.querySelector("#pop").hidden = true;
  root.hidden = true;
};

// The way to drafting under the panel, with how many drafts wait, where there is drafting.
function drafting({ drafts }) {
  const panel = root.querySelector(".panel");
  if (drafts === undefined || !panel || panel.querySelector(".drafting")) return;
  const waiting = drafts ? ` <b>${drafts} ${drafts === 1 ? "draft waits" : "drafts wait"} for you</b>` : "";
  panel.insertAdjacentHTML("beforeend", `<p class="drafting"><a href="/draft">Drafts</a>${waiting}</p>`);
}

// Says in a line why there is no table here, and offers another.
export function gone(line) {
  if (told) setHalves(told.table, []);
  document.querySelector("#pop").hidden = true;
  open(`<p role="alert">${esc(line)}</p><div class="row"><button type="button" class="go" data-new>Start a new table</button></div>`);
  $("[data-new]").onclick = () => location.assign("/");
  me().then(drafting);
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

// Where leaving a waiting table goes, which opens no new one.
const LEFT = "?left";

// Starts a table and goes to it, leaving nothing for Back to start another from. Someone who came by
// Play this deck and has a seat at a waiting table goes there instead.
export async function start() {
  if (location.search === LEFT) return gone("You left this table.");
  if (sent()) {
    const { table } = await me();
    if (table) return location.replace(table);
  }
  const answer = await post("/api/tables", {});
  if (answer.ok) return location.replace((await answer.json()).join_link);
  gone(await answer.text());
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

const boxes = () => [...root.querySelectorAll(".list")];

// Adds the second deck box, if there is none.
function secondBox() {
  if (boxes().length > 1) return;
  $(".lists").insertAdjacentHTML("beforeend", deckBox(1));
  $("[data-use]").textContent = "Use these decks";
  $("[data-second]").remove();
}

const HALF = " <em>half</em>";

// Where halves are picked from: `theirs`, deckdumpster's decks, or `ours`, the decks kept here
// where no deckdumpster is set. None until the server has said which.
let source = null;

// The decks sent to this browser, each a click from a box. Where halves are picked from them, a
// half is picked instead, and with one picked only the other halves are listed.
function yourDecks(join) {
  const ours = source?.ours;
  const halves = ours ? halvesAt(join) : [];
  const decks = halves.length ? others(kept(), halves) : kept();
  $(".sent").hidden = !decks.length;
  $(".sent ul").innerHTML = decks.map(({ name, half }) => `<li><button type="button" data-put>${esc(name)}${half ? HALF : ""}</button><button type="button" data-remove aria-label="Remove ${esc(name)}">✕</button></li>`).join("");
  root.querySelectorAll(".sent li").forEach((item, i) => {
    item.querySelector("[data-put]").onclick = () => {
      const deck = decks[i];
      if (ours && deck.half) return pickKept(join, deck);
      const [first, second] = boxes();
      put(second && first.querySelector("textarea").value.trim() ? second : first, deck.list);
    };
    item.querySelector("[data-remove]").onclick = () => {
      forget(decks[i].name);
      // The halves there are to pick from may be fewer.
      drawHalves(join);
    };
  });
}

const pickKept = (join, { name, list }) => settle(join, picking(halvesAt(join), { name, list }), ++choice);

// Puts the newest deck in the first box, if that is empty.
function offer() {
  const first = $(".list");
  const [newest] = kept();
  if (newest && !first.querySelector("textarea").value) put(first, newest.list);
}

// The halves picked, what is still wanted, and what is listed to pick it from.
function drawHalves(join) {
  const halves = halvesAt(join);
  // What there is for the second, or nothing while that is not known.
  const pool = halves.length === 1 ? source?.pool(halves) : null;
  const slot = (label, i) => `<div><span>${label}</span><b>${esc(halves[i].name)}</b><button type="button" data-out="${i}" aria-label="Take out ${esc(halves[i].name)}">✕</button></div>`;
  const wanted = () => {
    if (pool && !pool.length) return `<p>There is no other half to pick${source.ours ? ": paste it in the second box" : ""}.</p>`;
    return `<p>Pick another${pool ? `, or <button type="button" data-surprise>Surprise me</button>` : ""}</p>`;
  };
  $(".halves").hidden = !halves.length;
  $(".halves").innerHTML = !halves.length ? "" : slot("First half", 0) + (halves[1] ? slot("Second half", 1) : `<div><span>Second half</span>${wanted()}</div>`);
  for (const b of root.querySelectorAll("[data-out]")) b.onclick = () => takeOut(join, Number(b.dataset.out));
  if (pool?.length) $("[data-surprise]").onclick = () => pool[Math.floor(Math.random() * pool.length)].pick();
  source?.list(halves);
  yourDecks(join);
}

function takeOut(join, i) {
  const halves = halvesAt(join);
  const [out] = halves.splice(i, 1);
  // Its list must not be sent again from a box by mistake.
  for (const box of boxes()) if (box.querySelector("textarea").value === out.list) put(box, "");
  settle(join, halves, ++choice);
}

// Keeps these halves for the table. With two the seat is given both, and with fewer it has no deck.
async function settle(join, halves, turn) {
  setHalves(join, halves);
  picked = null;
  mark();
  drawHalves(join);
  if (halves.length === 2) return give(join, halves.map((h) => h.list), turn);
  looking = true;
  mine("");
  const answer = await fetch(`/api/tables/${join}/deck`, { method: "DELETE" }).catch(() => new Response("The server can't be reached.", { status: 503 }));
  if (answer.status === 401) location.reload();
  if (turn !== choice) return;
  looking = false;
  mine(answer.ok ? "" : await answer.text());
}

// A whole deck, or a pasted list, is taken in place of any halves.
function whole(join) {
  setHalves(join, []);
  drawHalves(join);
}

// The type of each list this page was handed, which holds while the list is unchanged.
const types = new Map();
const plain = (list) => list.replace(/\r\n?/g, "\n");
const typeOf = (list) => types.get(plain(list)) ?? kept().find((deck) => plain(deck.list) === plain(list))?.format;

// Numbers each choice of a deck, so that only the latest one's answers count.
let choice = 0;
// The deck of deckdumpster's that the seat is ready with.
let picked = null;

// Marks the deck the seat is ready with.
const mark = () => root.querySelectorAll("[data-deck]").forEach((b) => b.setAttribute("aria-pressed", b.dataset.id === picked));

// Gives the seat these lists, and says what came of it. Lines that can't be read are marked beside
// their boxes, which are given the lists first where those did not come from them.
async function give(join, lists, turn, deck = null) {
  const [only, more] = lists.filter((list) => list.trim());
  for (const box of boxes()) box.querySelector("ul").innerHTML = "";
  looking = true;
  picked = null;
  mark();
  mine("Looking up the cards…");
  const answer = await post(`/api/tables/${join}/deck`, { lists, format: only && !more ? typeOf(only) : undefined });
  if (turn !== choice) return;
  looking = false;
  if (answer.ok) {
    picked = deck;
    mark();
    const given = await answer.json();
    if (turn === choice) mine(summary(join, given));
    return;
  }
  if (answer.status !== 422) return mine(await answer.text());
  const { wrong } = await answer.json();
  $(".pasting").open = true;
  if (lists.length > 1) secondBox();
  boxes().forEach((box, i) => i < lists.length && put(box, lists[i]));
  for (const w of wrong) boxes()[w.list].querySelector("ul").insertAdjacentHTML("beforeend", `<li>Line ${w.line}: <code>${esc(w.text)}</code> — ${esc(w.reason)}</li>`);
  mine("Fix the marked lines and send the deck again.");
}

// A list that was not typed here.
function giveList(join, list, turn, format, deck) {
  // One without a type must not go by what an earlier one of the same list was.
  types.set(plain(list), format);
  put($(".list"), list);
  return give(join, [list], turn, deck);
}

// The decks of deckdumpster at `address`, read in the browser with the player's own sign-in there.
function theirDecks(join, address) {
  const FILTERED = 8;
  let decks = [], answered = false, shown = null, latest = 0;

  // What it answers, or null where the player has not signed in there.
  const ask = async (path) => {
    const answer = await fetch(`${address}/api/play/decks${path}`, { credentials: "include", signal: AbortSignal.timeout(15000) });
    if (answer.status === 401) return null;
    if (!answer.ok) throw new Error(answer.status);
    return answer.json();
  };
  const unreachable = "deckdumpster can't be reached.";

  // With a half picked, only the other halves are listed.
  function filter() {
    const sought = $(".filter").value.trim().toLowerCase();
    const halves = halvesAt(join);
    const open = halves.length ? others(decks, halves) : decks;
    root.querySelectorAll(".theirs li").forEach((item, i) => {
      const { name, commander } = decks[i];
      item.hidden = !open.includes(decks[i]) || !`${name} ${commander ?? ""}`.toLowerCase().includes(sought);
    });
  }

  // `given` is the answer, null without a sign-in, or false where there was none.
  function draw(given) {
    const now = JSON.stringify(given);
    if (now === shown) return;
    shown = now;
    answered = !!given;
    decks = (given?.decks ?? []).map((deck) => ({ ...deck, id: String(deck.id) }));
    const line = given === false ? unreachable : given && !decks.length ? "You have no decks in deckdumpster yet." : "";
    $(".said").textContent = line;
    $("[data-signin]").hidden = given !== null;
    $(".filter").hidden = decks.length <= FILTERED;
    $(".theirs").innerHTML = decks.map(({ id, name, commander, half }, i) => `<li><button type="button" data-deck="${i}" data-id="${esc(id)}"><b>${esc(name)}</b>${commander ? ` <span>${esc(commander)}</span>` : ""}${half === true ? HALF : ""}</button></li>`).join("");
    drawHalves(join);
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
    if (typeof given?.list === "string") {
      if (given.half === true) return settle(join, picking(halvesAt(join), { id: deck.id, name: deck.name, list: given.list }), turn);
      whole(join);
      return giveList(join, given.list, turn, given.format, deck.id);
    }
    looking = false;
    if (given !== null) return mine(unreachable);
    mine(told.yours ? summary(join, told.yours) : "");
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
  source = {
    pool: (halves) => (answered ? others(decks, halves).map((deck) => ({ pick: () => use(deck) })) : null),
    list: filter,
  };
  read();
}

// Where no deckdumpster is set, the second half is picked from the kept ones or pasted beside the
// first, whose list stands in the first box.
function ourDecks(join) {
  source = {
    ours: true,
    pool: (halves) => others(kept(), halves).map((deck) => ({ pick: () => pickKept(join, deck) })),
    list(halves) {
      $(".pick").hidden = !halves.length;
      if (halves.length !== 1) return;
      secondBox();
      const first = $(".list");
      if (first.querySelector("textarea").value !== halves[0].list) put(first, halves[0].list);
    },
  };
  $(".pasting").open = true;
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
        <div class="halves" hidden></div>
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
  $("[data-second]").onclick = secondBox;
  $("[data-begin]").onclick = begin;
  $(".seats").onclick = (event) => {
    const button = event.target.closest("[data-kick]");
    if (!button || !told?.can_remove) return;
    const seat = told.seats.find((s) => s.seat === Number(button.dataset.kick));
    if (seat) confirmRemove(button, seat);
  };
  yourDecks(join);
  offer();
  // Another tab has been sent a deck, has removed one, or has picked a half.
  addEventListener("storage", ({ key }) => {
    if (!$(".sent")) return;
    drawHalves(join);
    offer();
    if (key === "halves" && !looking) mine(told.yours ? summary(join, told.yours) : "");
  });
  $("form").onsubmit = (event) => {
    event.preventDefault();
    const lists = boxes().map((box) => box.querySelector("textarea").value);
    const [half, second] = halvesAt(join);
    // A half waiting beside an empty box is still only a half.
    if (source?.ours && half && !second && lists[0] === half.list && !lists[1]?.trim()) return mine("Paste the second half, or pick one.");
    whole(join);
    give(join, lists, ++choice);
  };
  me().then((told) => {
    const { deckdumpster } = told;
    drafting(told);
    $(".choose").hidden = false;
    if (deckdumpster) theirDecks(join, deckdumpster);
    else ourDecks(join);
    drawHalves(join);
    const deck = sent();
    spent();
    if (deck?.half) return settle(join, arriving(halvesAt(join), { name: deck.name, list: deck.list }), ++choice);
    if (deck) {
      whole(join);
      return giveList(join, deck.list, ++choice, deck.format);
    }
    // A reload may have cut short what the halves ask of the seat.
    const halves = halvesAt(join);
    if (halves.length && (halves.length === 2) !== !!told.yours) settle(join, halves, ++choice);
  });
}

// What the seat is ready with, naming the halves where it is two.
function summary(join, { cards, commanders }) {
  const halves = halvesAt(join);
  const named = halves.length === 2 ? `${halves.map((h) => h.name).join(" and ")}, ` : "";
  return `Ready: ${named}${cards} cards. ${commanders.length ? `Commander: ${commanders.join(" and ")}` : "No commander"}.`;
}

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
  if (answer.ok) {
    setHalves(told.table, []);
    return location.replace(`/${LEFT}`);
  }
  hint(await answer.text());
}

// Removes another player's seat from the waiting table.
async function remove(seat) {
  const answer = await post(`/api/tables/${told.table}/remove`, { seat });
  if (!answer.ok) hint(await answer.text());
}

// Asks once before removing `seat`.
function confirmRemove(button, seat) {
  const r = button.getBoundingClientRect();
  openPop(
    `<h4>Remove ${esc(seat.name)}?</h4><div class="row"><em>Their seat is free for someone else.</em><button type="button" class="go" data-yes data-kick-yes="${seat.seat}">Remove</button><button type="button" data-no>Cancel</button></div>`,
    [r.left, r.bottom + 6],
    (click, close) => {
      const chosen = click.target.closest("button");
      if (!chosen) return;
      close();
      if (chosen.dataset.yes !== undefined) remove(seat.seat);
    },
  );
}

export function waiting(message, join, begin) {
  if (!told) build(join, begin);
  const before = told?.yours;
  told = message;
  const { seats, life, you, yours, can_remove } = message;
  $(".life").textContent = `${life} life each.`;
  $(".seats").innerHTML = seats
    .map((s) => {
      const control =
        s.seat === you
          ? ` <button type="button" data-settings>Settings</button>`
          : can_remove
            ? ` <button type="button" data-kick="${s.seat}" aria-label="Remove ${esc(s.name)}">Remove</button>`
            : "";
      return `<li style="--p:${PLAYER[s.seat]}"><div><b>${esc(s.name)}${s.seat === you ? " (you)" : ""}</b>${control}</div><span class="${s.ready ? "ready" : ""}">${s.ready ? "Ready" : "Not ready"}</span></li>`;
    })
    .join("");
  const asking = document.querySelector("#pop [data-kick-yes]");
  if (asking && (!can_remove || !seats.some((s) => s.seat === Number(asking.dataset.kickYes)))) {
    document.querySelector("#pop").hidden = true;
  }
  $("[data-begin]").disabled = seats.length < 2 || !seats.every((s) => s.ready);
  // A failed sending has said why, which another player's news must not write over.
  if (!looking && (yours || before)) mine(yours ? summary(join, yours) : "");
}
