// The connection for this player's seat, the view the server keeps up to date for it, and what this page has
// asked for that the server has not answered yet.

// A view with what an update says has changed. The one drawn before stays as it was, to be compared.
function apply(was, delta) {
  const view = { ...was, players: { ...was.players }, objects: { ...was.objects }, facts: { ...was.facts } };
  if (delta.moment) view.moment = delta.moment;
  Object.assign(view.players, delta.players);
  for (const id of delta.gone ?? []) delete view.objects[id];
  Object.assign(view.objects, delta.objects);
  if (delta.unseen) view.unseen = delta.unseen;
  for (const [name, fact] of Object.entries(delta.facts ?? {})) {
    if (fact) view.facts[name] = fact;
    else delete view.facts[name];
  }
  return view;
}

// The log, newest last, and the lines in it that have been put back.
export const log = [], undone = new Set(), stays = new Set();
let socket = null, base = null, seq = 0, asked = 0, on = null;
// Whether the server can be told anything, and whether the game is over.
let up = false, over = false;
// By request id: what a sent action should show before the answer, and who waits for the answer.
const waiting = new Map();
// A card that changed zones has a new id, and what is still waiting goes by the old one.
const renamed = new Map();
export const now = (id) => (renamed.has(id) ? now(renamed.get(id)) : id);

// The server's view with this page's unanswered actions done to it. Each says what should be, not
// what to add, so doing one again to a view that already has it changes nothing. `news` says what
// brought the change, for the page to show it moving.
function show(news) {
  const guesses = [...waiting.values()].filter((w) => w.guess);
  let view = base;
  if (guesses.length) {
    view = structuredClone(base);
    for (const w of guesses) w.guess(view, now);
  }
  if (view) on.show(view, news);
}

// Which lines have been put back, and which never can be.
function marked(message) {
  for (const [set, lines] of [[undone, message.undone], [stays, message.stays]]) {
    set.clear();
    for (const line of lines ?? []) set.add(line);
  }
}

// Why nothing can be changed just now, if it can't.
const stopped = () => (over ? "The game has ended." : up ? null : "Not while the connection is lost.");

// The latest thing left to chance, until the next one or the next turn.
export let result = null;
const CHANCE = ["die_roll", "coin_flip", "random_card"];
// The line that last took each player out.
export const outs = new Map();

const entry = (line) => {
  log.push(line);
  if (line.event === "out") outs.set(line.player, line.seq);
  if (CHANCE.includes(line.event)) result = line;
  else if (line.turned || (result && line.undoes === result.seq)) result = null;
};

function send(message, wait) {
  const why = stopped();
  if (why) {
    if (!wait.silent) {
      on.hint(why);
      // Whatever was let go goes back where it was.
      show();
    }
    return Promise.resolve({ ok: false, reason: "lost" });
  }
  const id = ++asked;
  return new Promise((answer) => {
    waiting.set(id, { ...wait, answer });
    // The action may be worked out from the table as it will look.
    if (wait.guess) show({ by: base.you, mine: true });
    socket.send(JSON.stringify({ ...message(), id }));
  });
}

// Does `action`, showing at once what `guess` does to the view. `action` may be a function, asked
// once the guess is on the screen. Gives the server's reply; a refusal is said unless `quiet` holds
// its reason.
export const act = (action, guess, quiet = []) =>
  send(() => ({ type: "act", last_seq: seq, action: typeof action === "function" ? action() : action }), { guess, quiet });

// Begins the game from the lobby.
export const begin = () => send(() => ({ type: "begin" }), { quiet: [] });

// What Undo would put back on a card.
export const ask = (card) => send(() => ({ type: "undo_info", card }), { silent: true });

// Ends the game for everyone.
export const end = () => send(() => ({ type: "end" }), { quiet: [] });

// A connection that has said nothing for this long is lost: the server pings more often than that.
const SILENT = 15000, RETRY = 1000;
// A test sets `window.clock` to pass the time itself.
const time = () => window.clock?.() ?? performance.now();
let heardAt = 0;

export function connect(join, page) {
  on = page;
  open(join);
  setInterval(() => {
    if (!over && socket && time() - heardAt > SILENT) lost(join);
  }, 500);
}

// Whether any connection here has carried anything.
let reached = false;

// Gives up on the connection, and on what it had not answered, and tries another.
function lost(join) {
  socket.onmessage = socket.onclose = null;
  socket.close();
  socket = null;
  up = false;
  if (!reached) return on.say("This table can't be opened from here.");
  on.say("Connection lost. Trying again…");
  const unanswered = [...waiting.values()];
  waiting.clear();
  for (const wait of unanswered) wait.answer({ ok: false, reason: "lost" });
  show();
  setTimeout(() => retry(join), RETRY);
}

// A table that has ended is gone, which only asking by HTTP can tell. A game the server does not have
// may yet come back, as a damaged one does once it is repaired, so that is not taken for an ending.
// A table that was still waiting does not, and a seat left there is not taken again.
async function retry(join) {
  const answer = await fetch(`/api/tables/${join}`, { signal: AbortSignal.timeout(SILENT) }).catch(() => null);
  if (answer?.status === 410) return finish(await answer.json().catch(() => null));
  if (answer?.ok) {
    const table = await answer.json().catch(() => null);
    if (table?.you === null) {
      over = true;
      return on.gone(table.removed ? "You were removed from this table." : "You left this table.");
    }
    return open(join);
  }
  if (answer?.status === 404) {
    if (!base) {
      over = true;
      return on.gone("There is no such table.");
    }
    on.say("The server doesn't have this table. Trying again…");
  }
  setTimeout(() => retry(join), RETRY);
}

// `by` is the seat that ended the game and its name, where the server still has them.
function finish(by) {
  over = true;
  up = false;
  const who = by && (by.seat === base?.you ? "You" : by.name);
  on.say(who ? `The game has ended. ${who} ended it.` : "The game has ended.");
  on.ended();
}

// The server's view of a game, or of the table waiting for one, is what catches a page up.
function caughtUp() {
  up = true;
  on.say("");
}

function open(join) {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  socket = new WebSocket(`${scheme}://${location.host}/api/tables/${join}/ws`);
  heardAt = time();
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    heardAt = time();
    reached = true;
    if (message.type === "ping") socket.send(JSON.stringify({ type: "pong" }));
    else if (message.type === "away") on.away(message.seats);
    else if (message.type === "ended") finish(message.by);
    else if (message.type === "removed") {
      over = true;
      up = false;
      socket.onmessage = socket.onclose = null;
      socket.close();
      socket = null;
      const unanswered = [...waiting.values()];
      waiting.clear();
      for (const wait of unanswered) wait.answer({ ok: false, reason: "lost" });
      on.gone("You were removed from this table.");
    } else if (message.type === "lobby") {
      caughtUp();
      on.lobby(message);
    } else if (message.type === "snapshot") {
      [base, seq] = [message.view, message.seq];
      log.length = 0;
      outs.clear();
      result = null;
      message.log.forEach(entry);
      marked(message);
      caughtUp();
      show({ reset: true });
    } else if (message.type === "update") {
      base = apply(base, message.delta);
      seq = message.seq;
      entry(message.log);
      marked(message);
      for (const { from_id, to_id } of message.moves ?? []) {
        if (from_id === undefined || to_id === undefined || from_id === to_id) continue;
        renamed.set(from_id, to_id);
        on.renamed(from_id, to_id);
      }
      show({ by: message.log.by, moves: message.moves ?? [], undid: message.log.undoes !== undefined });
      if (message.pointed) on.pointed(message.pointed);
      if (message.shown) on.shown?.(message.shown);
    } else {
      const wait = waiting.get(message.id);
      waiting.delete(message.id);
      if (message.type === "reply" && message.ok) seq = Math.max(seq, message.seq ?? 0);
      else if (message.type === "reply") {
        if (message.view) [base, seq] = [message.view, message.seq];
        if (!wait?.quiet.includes(message.reason)) on.hint(message.message);
      }
      if (message.type === "reply") show();
      wait?.answer(message);
    }
  };
  socket.onclose = () => {
    if (!over) lost(join);
  };
}
