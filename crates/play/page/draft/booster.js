// Booster draft and pick-2: choosing cards from the booster in front of you, your cards by cost,
// waiting for others, and every player's cards once the draft is over.
import { esc } from "../text.js";
import { hint } from "../hint.js";
import { app, ask, put } from "./common.js";
import { hidePeek } from "./peek.js";

const COLS = [
  ["0–1", (c) => Number(c.value) <= 1],
  ["2", (c) => Number(c.value) === 2],
  ["3", (c) => Number(c.value) === 3],
  ["4", (c) => Number(c.value) === 4],
  ["5", (c) => Number(c.value) === 5],
  ["6+", (c) => Number(c.value) >= 6],
];

const isLand = (c) => c.type.split(" // ")[0].includes("Land");
const colour = (c) => (c.colors.length === 1 ? "WUBRG".indexOf(c.colors[0]) : 5 + !c.colors.length);
const many = (n) => (n === 1 ? "1 card" : `${n} cards`);
const waitingText = (n) => (n === 1 ? "1 booster waiting" : `${n} boosters waiting`);
const face = (c) => `<div class="card"><b>${esc(c.name)}</b><img src="${esc(c.picture)}" alt="${esc(c.name)}" loading="lazy"></div>`;
const peekAttrs = (c) => `data-peek="${esc(c.picture)}" data-name="${esc(c.name)}"${c.back ? ` data-back="${esc(c.back)}"` : ""}`;

// Selected card ids in the order they were chosen, so picking one more drops the first.
let chosen = [], boosterKey = "", picking = false;

function columns(cards) {
  const groups = COLS.map(([label, is]) => [label, cards.filter((c) => !isLand(c) && is(c))]);
  const lands = cards.filter(isLand);
  if (lands.length) groups.push(["Lands", lands]);
  return `<div class="mine">${groups.map(([label, list]) => {
    const sorted = [...list].sort((a, b) => colour(a) - colour(b) || a.name.localeCompare(b.name));
    return `<div class="col"><h3>${label} · ${list.length}</h3>${sorted.map((c) => `<button type="button" class="cardb" data-card="${c.id}" ${peekAttrs(c)}>${face(c)}</button>`).join("")}</div>`;
  }).join("")}</div>`;
}

function held(title, cards) {
  return `<h2>${esc(title)} · ${cards.length}</h2>${cards.length ? columns(cards) : "<p>Nothing yet.</p>"}`;
}

function seatBox(view, seat, name, full) {
  const taken = view.seats.find((s) => s.seat === seat);
  const prog = view.progress.find((p) => p.seat === seat);
  const mine = seat === view.you;
  let control = "";
  if (taken && !view.over && prog && prog.taken === 0) {
    if (mine && (seat !== 0 || view.seats.length === 1)) control = `<button type="button" data-leave data-key="leave">Leave</button>`;
    else if (!mine && view.you === 0) control = `<button type="button" data-free="${seat}" data-key="free:${seat}" aria-label="Free ${esc(taken.name)}’s seat">Free</button>`;
  }
  const who = taken ? `${taken.name}${mine ? " (you)" : ""}` : "Nobody yet";
  let status = "Empty seat";
  if (taken && prog) {
    if (!full) status = prog.taken ? `${many(prog.taken)} · Waiting for seats` : "Ready";
    else if (prog.done) status = `${many(prog.taken)} · Done`;
    else if (prog.waiting > 0) status = `${many(prog.taken)} · ${waitingText(prog.waiting)}`;
    else status = `${many(prog.taken)} · Waiting`;
  }
  const now = full && !view.over && Boolean(prog?.waiting);
  return `<div class="seat ${now ? "now" : ""}" data-seat="${seat}" style="--p:var(--p${seat})"><div class="who"><b>${esc(who)}</b>${control}</div><small>${esc(status)}</small></div>`;
}

export function resetBooster() {
  chosen = [];
  boosterKey = "";
  picking = false;
  hidePeek();
}

export function syncBooster(view) {
  const key = view.booster.map((c) => c.id).join(",");
  if (key !== boosterKey) {
    boosterKey = key;
    chosen = [];
    picking = false;
    hidePeek();
  } else {
    const allowed = new Set(view.booster.map((c) => c.id));
    chosen = chosen.filter((id) => allowed.has(id));
  }
}

export function drawBooster(view, name, soon) {
  const scrolls = [...app.querySelectorAll(".mine")].map((m) => m.scrollLeft);
  const full = view.seats.length === view.players;
  const seatsHtml = `<div class="seats">${Array.from({ length: view.players }, (_, s) => seatBox(view, s, name, full)).join("")}</div>`;
  const nav = `<nav><a href="/draft" data-key="back">All drafts</a></nav>`;

  if (view.over) {
    const again = view.you === 0 ? `<button type="button" data-again data-key="again">Draft again</button>`
      : view.next ? `<a class="button" href="/draft/${esc(view.next)}" data-key="next">Join the next draft</a>` : "";
    const pools = view.pools.map((pool) => {
      const title = pool.seat === view.you ? "Your cards, by cost" : `${name(pool.seat)}’s cards, by cost`;
      return `<section class="pool" data-pool="${pool.seat}">${held(title, pool.cards)}</section>`;
    }).join("");
    put(app, `${nav}<div class="top"><h1 class="grow">Everyone is done</h1>${again}</div>${soon()}${pools}`);
  } else if (!full) {
    const more = view.players - view.seats.length;
    const link = location.origin + location.pathname;
    put(app, `${nav}<div class="top"><p class="turn" role="status">Waiting for ${more} more to join</p></div>${soon()}
      <div class="invite"><input readonly aria-label="Link to this draft" data-key="link" value="${esc(link)}"><button type="button" data-copy data-key="copy">Copy link</button></div>
      ${seatsHtml}${view.taken.length ? held("Your cards, by cost", view.taken) : ""}`);
  } else if (view.progress.find((p) => p.seat === view.you)?.done) {
    const still = view.progress.filter((p) => !p.done).map((p) => name(p.seat));
    put(app, `${nav}<div class="top"><p class="turn me" role="status">You finished drafting</p><p class="grow">Waiting for ${esc(still.join(", "))}.</p></div>${soon()}
      ${seatsHtml}${held("Your cards, by cost", view.taken)}`);
  } else if (view.booster.length) {
    const n = view.need;
    const passLine = view.booster.length > n ? `The rest goes to ${name(view.pass_to)}.` : "Last card of the booster.";
    const label = n > 1 ? `Take these (${chosen.length} of ${n})` : "Take it";
    const cards = view.booster.map((c) => {
      const on = chosen.includes(c.id);
      return `<button type="button" class="cardb ${on ? "held" : ""}" data-hold="${c.id}" data-key="card:${c.id}" aria-pressed="${on}" ${peekAttrs(c)}>${face(c)}</button>`;
    }).join("");
    put(app, `${nav}<div class="top bar2"><p class="turn me" role="status">Take ${many(n)}</p>
        <p class="grow">Booster ${view.round + 1} of ${view.settings.boosters}, pick ${view.pick}. ${esc(passLine)} ${waitingText(view.queued)}.</p>
        <button type="button" class="go" data-pick data-key="pick"${chosen.length !== n || picking ? " disabled" : ""}>${label}</button></div>
      ${soon()}<div class="cards open">${cards}</div>${held("Your cards, by cost", view.taken)}${seatsHtml}`);
  } else {
    put(app, `${nav}<div class="top"><p class="turn" role="status">Waiting for the others</p>
        <p class="grow">Booster ${view.round + 1} of ${view.settings.boosters}, pick ${view.pick}. 0 boosters waiting.</p></div>
      ${soon()}${held("Your cards, by cost", view.taken)}${seatsHtml}`);
  }

  app.querySelectorAll(".mine").forEach((m, i) => (m.scrollLeft = scrolls[i] ?? 0));
}

export async function pressBooster(button, view, redraw, move) {
  const d = button.dataset;
  if (d.hold !== undefined) {
    const id = Number(d.hold);
    const at = chosen.indexOf(id);
    if (at >= 0) chosen.splice(at, 1);
    else {
      if (chosen.length >= view.need) chosen.shift();
      chosen.push(id);
    }
    redraw();
    return true;
  }
  if (d.pick !== undefined) {
    if (picking || chosen.length !== view.need) return true;
    picking = true;
    redraw();
    const ok = await move({ pick: [...chosen] });
    if (!ok) {
      picking = false;
      redraw();
    }
    return true;
  }
  if (d.again !== undefined) {
    const answer = await ask(`/api/drafts/${view.draft}/again`, null);
    if (!answer.ok) return hint(await answer.text()), true;
    location.assign(`/draft/${(await answer.json()).draft}`);
    return true;
  }
  return false;
}
