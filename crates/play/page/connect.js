// The seat this browser holds, the view the server keeps up to date for it, and what this page has
// asked for that the server has not answered yet.

const key = (join) => `secret:${join}`;
export const keep = (join, secret) => localStorage.setItem(key(join), secret);

// An address whose # part holds a seat's secret gives that seat. The browser remembers it for the
// table and the secret leaves the address, which is then the link that invites.
export function seat() {
  const join = location.pathname.match(/^\/table\/([^/]+)/)?.[1];
  if (!join) return {};
  if (location.hash.length > 1) {
    keep(join, location.hash.slice(1));
    history.replaceState(null, "", location.pathname);
  }
  return { join, secret: localStorage.getItem(key(join)) };
}
// Typed into the tab that already shows the table, it loads nothing by itself.
addEventListener("hashchange", () => location.reload());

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

// Lines that did not undo another, newest last; what `undo the last thing` works back through.
export const log = [];
let socket = null, base = null, seq = 0, asked = 0, on = null;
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

// The latest thing left to chance, until the next one or the next turn.
export let result = null;
const CHANCE = ["die_roll", "coin_flip", "random_card"];
// The line that last took each player out.
export const outs = new Map();

const entry = (line) => {
  if (line.undoes === undefined) log.push(line.seq);
  if (line.event === "out") outs.set(line.player, line.seq);
  if (CHANCE.includes(line.event)) result = line;
  else if (line.turned || (result && line.undoes === result.seq)) result = null;
};

function send(message, wait) {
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
export const ask = (card) => send(() => ({ type: "undo_info", card }), {});

export function connect(join, secret, page) {
  on = page;
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  socket = new WebSocket(`${scheme}://${location.host}/api/tables/${join}/ws?secret=${encodeURIComponent(secret)}`);
  let heard = false;
  socket.onmessage = ({ data }) => {
    const message = JSON.parse(data);
    heard = true;
    if (message.type === "lobby") on.lobby(message);
    else if (message.type === "snapshot") {
      [base, seq] = [message.view, message.seq];
      log.length = 0;
      outs.clear();
      result = null;
      message.log.forEach(entry);
      show({ reset: true });
    } else if (message.type === "update") {
      base = apply(base, message.delta);
      seq = message.seq;
      entry(message.log);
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
    if (!heard) on.say("This table can't be opened from here.");
  };
}
