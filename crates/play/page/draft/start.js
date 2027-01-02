// The drafts under way, and starting one from a cube of the caller's in deckdumpster.
import { esc } from "../text.js";
import { hint } from "../hint.js";
import { app, art, ask, chip, LONG, player, put, say, turns } from "./common.js";

const KEY = "draft";
const FIRST = { seats: 2, laid: 5, by: "random", how: "order", order: "snake" };

// The last draft's settings, and its cube.
function kept() {
  try {
    return { ...FIRST, ...JSON.parse(localStorage.getItem(KEY)) };
  } catch {
    return { ...FIRST };
  }
}

const set = kept();
// The caller's drafts; and what deckdumpster gave of their cubes, or a line on why it gave none.
let drafts = [], cubes = null, without = "Reading your cubes…", signIn = false, starting = false;
// By cube id, what its picture and the size of its packs are read from.
const read = new Map();
let address = null;

const EACH = 2;
// How many packs the settings lay out of `cube`: all of them, as null, unless it has more.
const laid = (cube) => (set.laid !== null && set.laid < cube.packs ? set.laid : null);
const chosen = () => cubes?.find((c) => c.id === set.cube) ?? cubes?.[0];

// Why these settings can't give everyone two packs of `cube`.
function wrong(cube) {
  const need = set.seats * EACH, takes = `${set.seats} players take ${EACH} packs each`;
  if (cube.packs < need) return `${takes}, so the cube needs at least ${need}; it has ${cube.packs}.`;
  return (laid(cube) ?? cube.packs) < need ? `${takes}, so lay out at least ${need}.` : "";
}

const title = (d) => `${d.cube} · ${d.seats.map((s) => s.name).join(", ")}`;

// Where a draft stands, and whether it waits for the caller.
function standing(d) {
  if (d.over) return ["Done", false];
  if (d.waiting.some((s) => d.you.includes(s))) return ["Your move", true];
  const names = d.waiting.map((n) => d.seats.find((s) => s.seat === n)?.name).filter(Boolean);
  if (names.length) return [`Waiting for ${names.join(", ")}`, false];
  const more = d.players - d.seats.length;
  return [`Waiting for ${more} more to join`, false];
}

function under() {
  const rows = [...drafts].sort((a, b) => a.over - b.over).map((d) => {
    const [line, mine] = standing(d);
    return `<a class="button under" href="/draft/${esc(d.draft)}" data-key="${esc(d.draft)}"><b>${esc(title(d))}</b><span class="${mine ? "mine" : ""}">${esc(line)}</span></a>`;
  });
  return rows.length ? `<section class="panel setup drafts"><h1>Drafts under way</h1>${rows.join("")}</section>` : "";
}

const seg = (key, value, options) => `<div class="seg">${options.map(([v, label]) => `<button type="button" data-set="${key}" data-value="${esc(JSON.stringify(v))}" data-key="${key}:${v}" aria-pressed="${v === value}">${label}</button>`).join("")}</div>`;

function cover(cube, on) {
  const full = read.get(cube.id);
  const sizes = new Set(full?.packs.map((p) => p.cards.reduce((n, c) => n + c.deal, 0)));
  const style = full?.packs.map(art).find(Boolean);
  const size = sizes.size === 1 ? ` of ${[...sizes][0]}` : "";
  return `<button type="button" class="cube" data-set="cube" data-value="${cube.id}" data-key="cube:${cube.id}" aria-pressed="${on}"><i${style ? ` style="${style}"` : ""}></i><b>${esc(cube.name)}</b><span>${cube.packs} ${cube.packs === 1 ? "pack" : "packs"}${size}</span></button>`;
}

function form() {
  if (!cubes?.length) {
    return `<p class="said" role="status">${esc(without)}</p>${signIn ? `<div class="row"><button type="button" class="go" data-signin data-key="signin">Sign in to deckdumpster</button></div>` : ""}`;
  }
  const cube = chosen(), out = laid(cube), no = wrong(cube);
  const numbers = [5, 7, 9].filter((n) => n < cube.packs).map((n) => [n, n]);
  return `<div class="cubes">${cubes.map((c) => cover(c, c === cube)).join("")}</div>
    <div class="set"><span>Players</span>${seg("seats", set.seats, [[2, "2"], [3, "3"], [4, "4"]])}
      <span>Packs laid out</span>${seg("laid", out, [...numbers, [null, `All ${cube.packs}`]])}
      ${out === null ? "" : `<span>Which ones</span>${seg("by", set.by, [["random", "At random"], ["host", "I choose them"]])}`}
      <span>Taken</span>${seg("how", set.how, [["order", "In turns"], ["first", "Whoever’s first"], ["dealt", "Dealt at random"]])}
      ${set.how === "order" ? `<span>Turns go</span><div class="row">${seg("order", set.order, [["snake", "Snake"], ["turns", "Round and round"]])}<div class="order">${turns(set.order, set.seats).map((s) => chip(s, ["1st", "2nd", "3rd", "4th"][s])).join("")}</div></div>` : ""}</div>
    ${no ? `<p class="refused" role="alert">${esc(no)}</p>` : ""}
    <div class="row"><p class="grow">Each player ends with two packs, shuffled together.</p><button type="button" class="go big" data-start data-key="start"${no || starting ? " disabled" : ""}>Start</button></div>`;
}

const draw = () => put(app, `${under()}<section class="panel setup new"><h1>Start a draft</h1>${form()}</section>`);

// What deckdumpster answers at `path`, null where the caller has not signed in there.
async function theirs(path) {
  const answer = await fetch(`${address}/api/play/cubes${path}`, { credentials: "include", signal: AbortSignal.timeout(LONG) });
  if (answer.status === 401) return null;
  if (!answer.ok) throw new Error(answer.status);
  return answer.json();
}

const UNREACHABLE = "deckdumpster can't be reached.";
const SIGNED_OUT = "Sign in to deckdumpster to draft from your cubes.";

// The cubes that have packs. Their pictures come after.
let latest = 0;
async function readCubes() {
  const turn = ++latest;
  let given;
  try {
    given = await theirs("");
    if (given !== null && !Array.isArray(given)) throw new Error("not a list");
  } catch {
    given = false;
  }
  if (turn !== latest) return;
  signIn = given === null;
  cubes = given ? given.filter((c) => c.packs > 0) : null;
  if (given === false) without = UNREACHABLE;
  else if (given === null) without = SIGNED_OUT;
  else if (!given.length) without = "You have no cubes in deckdumpster yet.";
  else without = "None of your cubes in deckdumpster has packs.";
  draw();
  for (const cube of cubes ?? []) {
    if (read.has(cube.id)) continue;
    theirs(`/${cube.id}`).then((full) => {
      if (!full?.packs) return;
      read.set(cube.id, full);
      draw();
    }).catch(() => {});
  }
}

async function begin() {
  const cube = chosen();
  starting = true;
  draw();
  const settings = { seats: set.seats, laid: laid(cube), by: set.by, how: set.how, order: set.order };
  let full = false;
  // Read again: the cube may have changed since its picture was.
  try {
    full = await theirs(`/${cube.id}`);
  } catch {}
  if (!full) {
    starting = false;
    draw();
    hint(full === null ? SIGNED_OUT : UNREACHABLE);
    return readCubes();
  }
  const answer = await ask("/api/drafts", { cube: full, settings, name: await player() });
  if (answer.ok) {
    localStorage.setItem(KEY, JSON.stringify({ ...set, cube: cube.id }));
    return location.assign(`/draft/${(await answer.json()).draft}`);
  }
  starting = false;
  draw();
  hint(await answer.text());
}

async function readDrafts() {
  const answer = await ask("/api/drafts");
  if (!answer.ok) {
    say(await answer.text());
    return draw();
  }
  say("");
  drafts = await answer.json();
  draw();
}

export async function start() {
  app.onclick = (event) => {
    const button = event.target.closest("button");
    if (!button) return;
    if (button.dataset.set) {
      set[button.dataset.set] = JSON.parse(button.dataset.value);
      draw();
    }
    if (button.dataset.start !== undefined) begin();
    if (button.dataset.signin !== undefined) window.open(`${address}/auth/login`, "_blank", "noopener");
  };
  // The list first, so that it does not push the form down from under a click.
  await readDrafts();
  const me = await ask("/api/me");
  address = (me.ok && (await me.json()).deckdumpster) || null;
  if (!address) {
    without = me.ok ? "No deckdumpster is set up here, so there are no cubes to draft." : await me.text();
    draw();
  } else readCubes();
  // Coming back, as from signing in there or from a draft open in another tab.
  const back = () => {
    if (document.hidden) return;
    readDrafts();
    if (address && !starting) readCubes();
  };
  addEventListener("focus", back);
  addEventListener("visibilitychange", back);
}
