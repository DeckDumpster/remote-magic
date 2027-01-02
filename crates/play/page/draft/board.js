// One draft: joining it, its board of packs, and the connection that keeps both up to date.
import { esc } from "../text.js";
import { hint } from "../hint.js";
import { app, art_of, ask, chip, player, put, say } from "./common.js";
import { drawBooster, pressBooster, resetBooster, syncBooster } from "./booster.js";
import { decks, forget, pressed } from "./done.js";

const dlg = document.querySelector("#pack"), question = document.querySelector("#ask");
const EACH = 2;
const WEEK = 7 * 86400_000;
// A connection that has said nothing for this long is lost: the server pings more often than that.
const SILENT = 15000, RETRY = 1000;
// A test sets `window.today` to move the calendar on.
const today = () => window.today?.() ?? Date.now();

let id, view = null, socket = null, heard = 0;
// The packs the host has marked to lay out, and the pack that is open.
let marked = new Set(), opened = null;
// Whether the finished draft's decks are shown, not its board.
let seeing = false;

const url = (what = "") => `/api/drafts/${id}${what}`;
const name = (seat) => (seat === view.you ? "You" : view.seats.find((s) => s.seat === seat)?.name ?? `Player ${seat + 1}`);
const has = (seat) => view.taken.filter((t) => t.seat === seat).map((t) => view.packs.find((p) => p.id === t.pack));
const full = () => view.seats.length === view.players;
const choosing = () => !view.laid.length;
const mayTake = () => !view.over && full() && view.waiting.includes(view.you);
const wanted = () => view.settings.laid ?? view.packs.length;
// A seat may be given up while it has taken nothing and the draft goes on.
const mayVacate = (seat) => !view.over && !has(seat).length;

const isBooster = () => view && (view.kind === "booster" || view.kind === "pick2");

// Says why there is no draft here, and the way to another.
function gone(line) {
  view = null;
  forget();
  resetBooster();
  dlg.close();
  question.close();
  say("");
  put(app, `<section class="panel setup"><p role="alert">${esc(line)}</p><div class="row"><a class="button" href="/draft">Back to drafts</a></div></section>`);
}

// The line over the board.
function line() {
  if (view.over) return ["Everyone has their packs", true];
  if (choosing()) {
    if (view.you === 0) return [`Choose ${wanted()} packs to lay out`, true];
    return [`${name(0)} is choosing the packs`, false];
  }
  if (!full()) {
    const more = view.players - view.seats.length;
    return [`Waiting for ${more} more to join`, false];
  }
  if (view.settings.how === "first") return mayTake() ? ["Take any pack", true] : ["Waiting for the others", false];
  return mayTake() ? ["Your pick", true] : [`${name(view.waiting[0])} is picking…`, false];
}

function soon() {
  const left = view.deleted_at * 1000 - today();
  if (left > WEEK) return "";
  const day = new Date(view.deleted_at * 1000).toLocaleDateString("en-US", { month: "long", day: "numeric" });
  return `<p class="soon" role="alert">This draft will be deleted on ${day} unless someone joins, leaves or makes a move.</p>`;
}

function seatBox(seat) {
  const taken = view.seats.find((s) => s.seat === seat);
  const mine = seat === view.you;
  let control = "";
  if (taken && mayVacate(seat)) {
    if (mine && (seat !== 0 || view.seats.length === 1)) control = `<button type="button" data-leave data-key="leave">Leave</button>`;
    else if (!mine && view.you === 0) control = `<button type="button" data-free="${seat}" data-key="free:${seat}" aria-label="Free ${esc(taken.name)}’s seat">Free</button>`;
  }
  const slots = Array.from({ length: EACH }, (_, i) => {
    const pack = has(seat)[i];
    return `<div class="slot ${pack ? "full" : ""}">${pack ? esc(pack.name) : "A pack"}</div>`;
  });
  const now = view.settings.how === "order" && !choosing() && full() && view.waiting.includes(seat);
  const who = taken ? `${taken.name}${mine ? " (you)" : ""}` : "Nobody yet";
  return `<div class="seat ${now ? "now" : ""}" data-seat="${seat}" style="--p:var(--p${seat})"><div class="who"><b>${esc(who)}</b>${control}</div>${slots.join("")}</div>`;
}

const owner = (pack) => view.taken.find((t) => t.pack === pack)?.seat;

function tile(pack) {
  const seat = owner(pack.id), taken = seat !== undefined, on = choosing() && marked.has(pack.id);
  return `<button type="button" class="pack ${taken ? "took" : ""} ${on ? "chosen" : ""}" data-pack="${pack.id}" data-key="pack:${pack.id}"${taken ? ` style="--p:var(--p${seat})"` : ""}${choosing() ? ` aria-pressed="${on}"` : ""}>${art_of(pack)}${taken ? `<em>${esc(name(seat))}</em>` : ""}<b>${esc(pack.name)}</b><span>${esc(pack.description)}</span></button>`;
}

function draw() {
  if (isBooster()) return drawBooster(view, name, soon);
  if (seeing && view.over) decks(view, draw, name);
  else board();
  if (!dlg.open) return;
  // The pack that is open may not have been laid out after all.
  if (view.packs.some((p) => p.id === opened)) foot();
  else dlg.close();
}

function board() {
  const [text, mine] = line();
  const order = view.turns.map((s, i) => chip(s, name(s), i < view.taken.length ? "done" : i === view.taken.length && full() && !choosing() ? "now" : "")).join("");
  const last = view.settings.how === "dealt" || view.over ? null : view.taken.at(-1);
  const took = last ? `${name(last.seat)} took ${view.packs.find((p) => p.id === last.pack).name}` : "";
  const lay = choosing() && view.you === 0;
  const more = lay ? wanted() - marked.size : 0;
  const link = location.origin + location.pathname;
  put(app, `<nav><a href="/draft" data-key="back">All drafts</a></nav>
    <div class="top"><p class="turn ${mine ? "me" : ""}" role="status">${esc(text)}</p><div class="order grow">${order}</div>
      ${lay ? `<p>${more ? `${more} more` : "That’s all of them"}. Open a pack to see its cards.</p><button type="button" class="go" data-lay-out data-key="lay"${more ? " disabled" : ""}>Lay them out</button>` : `<p>${esc(took)}</p>`}${view.over ? `<button type="button" class="go big" data-see data-key="see">See the decks</button>` : ""}</div>
    ${soon()}
    ${full() || view.over ? "" : `<div class="invite"><input readonly aria-label="Link to this draft" data-key="link" value="${esc(link)}"><button type="button" data-copy data-key="copy">Copy link</button></div>`}
    <div class="seats">${Array.from({ length: view.players }, (_, s) => seatBox(s)).join("")}</div>
    <div class="board">${view.packs.map(tile).join("")}</div>`);
}

// What can be done with the open pack.
function foot() {
  const seat = owner(opened);
  let act = "";
  if (choosing()) {
    const on = marked.has(opened);
    act = `<button type="button" class="go" data-mark data-key="act"${!on && marked.size >= wanted() ? " disabled" : ""}>${on ? "Put it back" : "Lay this one out"}</button>`;
  } else if (seat !== undefined) act = chip(seat, `${name(seat)} ${seat === view.you ? "have" : "has"} this pack`);
  else if (!view.over) act = `<button type="button" class="go" data-take data-key="act"${mayTake() ? "" : " disabled"}>${mayTake() ? "Take this pack" : "Not your pick yet"}</button>`;
  put(dlg.querySelector(".df"), `<button type="button" data-close data-key="close">Close</button>${act}`);
}

const KINDS = ["Creature", "Planeswalker", "Instant", "Sorcery", "Artifact", "Enchantment", "Land"];
const kind = (card) => KINDS.find((k) => card.type.split(" // ")[0].includes(k)) ?? "Other";
const plural = (k) => (k === "Sorcery" ? "Sorceries" : k === "Other" ? k : `${k}s`);
const face = (card) => `<div class="card"><b>${esc(card.name)}</b><img src="${esc(card.picture)}" alt="${esc(card.name)}" loading="lazy">${card.deal > 1 ? `<em>×${card.deal}</em>` : ""}</div>`;

function open(pack) {
  opened = pack.id;
  // A copy a draft may not deal is the other side of one already shown.
  const cards = pack.cards.filter((c) => c.deal > 0).sort((a, b) => a.value - b.value);
  const groups = [...KINDS, "Other"].map((k) => [k, cards.filter((c) => kind(c) === k)]).filter(([, list]) => list.length);
  dlg.innerHTML = `<div class="dh"><h1 id="packname">${esc(pack.name)}</h1><p>${esc(pack.description)}</p></div>
    <div class="db">${groups.map(([k, list]) => `<h3>${plural(k)} · ${list.reduce((n, c) => n + c.deal, 0)}</h3><div class="cards">${list.map(face).join("")}</div>`).join("")}</div><div class="df"></div>`;
  foot();
  dlg.showModal();
}

// Makes a move; the connection brings what came of it in order, or the answer when offline.
async function move(made) {
  const answer = await ask(url("/move"), made);
  if (!answer.ok) {
    hint(await answer.text());
    return false;
  }
  if (!socket || socket.readyState !== WebSocket.OPEN) {
    const told = await answer.json().catch(() => null);
    if (told && view) show(told);
  }
  return true;
}

// Asks once before doing `yes`.
function confirm(title, text, label, yes) {
  question.innerHTML = `<div class="dh"><h1 id="asked">${esc(title)}</h1><p>${esc(text)}</p></div><div class="df"><button type="button" data-no>Cancel</button><button type="button" class="go" data-yes>${esc(label)}</button></div>`;
  question.onclick = (event) => {
    const button = event.target.closest("button");
    if (!button) return;
    question.close();
    if (button.dataset.yes !== undefined) yes();
  };
  question.showModal();
}

async function leave() {
  const answer = await ask(url("/leave"), null);
  if (answer.ok) return location.replace("/draft");
  hint(await answer.text());
}

async function free(seat) {
  const answer = await ask(url("/free"), { seat });
  if (!answer.ok) hint(await answer.text());
}

function clicks() {
  app.onclick = (event) => {
    const button = event.target.closest("button");
    if (!button || !view) return;
    const d = button.dataset;
    if (d.copy !== undefined) {
      navigator.clipboard.writeText(app.querySelector(".invite input").value).then(() => (button.textContent = "Copied"), () => app.querySelector(".invite input").select());
      return;
    }
    if (d.leave !== undefined) {
      confirm("Leave this draft?", view.seats.length === 1 ? "The draft is deleted." : "Your seat is free for someone else.", "Leave", leave);
      return;
    }
    if (d.free !== undefined) {
      const seat = Number(d.free);
      confirm(`Free ${name(seat)}’s seat?`, "The seat is free for someone else.", "Free", () => free(seat));
      return;
    }
    if (isBooster()) {
      pressBooster(button, view, draw, move);
      return;
    }
    if (d.pack) open(view.packs.find((p) => p.id === Number(d.pack)));
    if (d.see !== undefined) {
      seeing = true;
      draw();
    } else if (seeing) pressed(button);
    if (d.layOut !== undefined) move({ lay: [...marked] });
  };
  dlg.onclick = (event) => {
    const button = event.target.closest("button");
    if (!button || !view) return;
    const d = button.dataset;
    if (d.close !== undefined) dlg.close();
    if (d.take !== undefined) {
      dlg.close();
      move({ take: opened });
    }
    if (d.mark !== undefined) {
      marked.delete(opened) || marked.add(opened);
      dlg.close();
      draw();
    }
  };
  // Back to the pack's tile, which may have been drawn anew meanwhile.
  dlg.onclose = () => app.querySelector(`[data-pack="${opened}"]`)?.focus({ preventScroll: true });
}

function show(next) {
  view = next;
  if (isBooster()) syncBooster(view);
  say("");
  draw();
}

// A connection to the caller's seat, and the next one when it is lost.
function connect() {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  socket = new WebSocket(`${scheme}://${location.host}${url("/ws")}`);
  heard = performance.now();
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    heard = performance.now();
    if (message.type === "ping") socket.send(JSON.stringify({ type: "pong" }));
    else if (message.type === "draft") show(message);
  };
  socket.onclose = lost;
}

function lost() {
  socket.onmessage = socket.onclose = null;
  socket.close();
  socket = null;
  setTimeout(retry, RETRY);
}

// A connection closed may be a seat given up or a draft gone, which asking by HTTP tells.
async function retry() {
  const answer = await ask(url());
  if (answer.status === 404) return gone("There is no such draft.");
  const told = answer.ok ? await answer.json().catch(() => null) : null;
  if (told?.you === null) return gone("You no longer have a seat in this draft.");
  if (told) {
    show(told);
    return connect();
  }
  say("Connection lost. Trying again…");
  setTimeout(retry, RETRY);
}

function enter(told) {
  show(told);
  connect();
}

async function take(body) {
  const answer = await ask(url("/join"), { ...body, name: await player() });
  if (answer.status === 404) return gone("There is no such draft.");
  if (!answer.ok) return gone(await answer.text());
  enter(await answer.json());
}

// Takes the seat this browser has here, or a free one, or offers those its account holds.
export async function draft(given) {
  id = given;
  clicks();
  setInterval(() => socket && performance.now() - heard > SILENT && lost(), 500);
  const answer = await ask(url());
  if (answer.status === 404) return gone("There is no such draft.");
  if (!answer.ok) return say(await answer.text());
  const told = await answer.json();
  if (told.you !== null) return enter(told);
  const closed = told.seats.length >= told.players;
  if (!told.held.length) return closed ? gone("The draft is full.") : take({});
  if (closed && told.held.length === 1) return take({ seat: told.held[0] });
  put(app, `<section class="panel setup"><h1>Your seat</h1><div class="row">${told.held.map((n) => `<button type="button" data-seat="${n}">Go back to ${esc(told.seats.find((s) => s.seat === n).name)}</button>`).join("")}
    ${closed ? "" : `<button type="button" class="go" data-another>Play another seat</button>`}</div></section>`);
  for (const b of app.querySelectorAll("button[data-seat]")) b.onclick = () => take({ seat: Number(b.dataset.seat) });
  const another = app.querySelector("[data-another]");
  if (another) another.onclick = () => take({});
}
