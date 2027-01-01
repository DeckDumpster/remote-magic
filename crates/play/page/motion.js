// Every change travels from where a card was to where it is, as in mockup/page.js. Each draw is
// compared with the one before it, so what this page has already shown does not play again when the
// server's answer names it anew.
import { read, size, who } from "./card.js";
import { sound } from "./sound.js";
import { PLAYER } from "./text.js";

const PING = 1500; // how long the colour of whoever acted stays on a card
const $ = (q) => document.querySelector(q), $$ = (q) => [...document.querySelectorAll(q)];
const calm = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const clock = () => performance.now();

const middle = (e) => {
  const r = e.getBoundingClientRect();
  return [r.x + r.width / 2, r.y + r.height / 2];
};
const turnOf = (e) => parseFloat(getComputedStyle(e).rotate) || 0;
const scaleOf = (e) => parseFloat(getComputedStyle(e).scale) || 1;
const pose = (e) => ({ el: e, at: middle(e), w: e.offsetWidth * scaleOf(e), width: e.offsetWidth, height: e.offsetHeight, rot: turnOf(e) });

// Every card drawn, as [key, element]: a pile has several, and a card drawn that the server has not
// named yet goes by its turn in the hand.
function drawn() {
  const found = $$("#table [data-ids]").flatMap((e) => e.dataset.ids.split(",").map((id) => [Number(id), e]));
  $$("#hand .hc:not([data-ids])").forEach((e, n) => found.push([`unseen ${n}`, e]));
  return found;
}

const shared = (zone) => zone === "battlefield" || zone === "stack";
const placeOf = (o) => ({ zone: o.zone, seat: shared(o.zone) ? o.controller : o.owner });
const same = (a, b) => a.zone === b.zone && (a.zone === "stack" || a.seat === b.seat);
const unseen = (view, zone, seat) => view.unseen.find((u) => u.zone === zone && u.owner === seat)?.count ?? 0;

// Where something stands that no card is drawn for.
function anchor(view, at) {
  const seat = `.seat[data-seat="${at.seat}"]`;
  const css = at.zone === "stack" ? "#stack" : at.zone === "battlefield" ? `${seat} .field` : at.zone !== "hand" ? `.pile[data-pile="${at.zone}:${at.seat}"]` : at.seat === view.you ? "#hand" : `${seat} .backs`;
  const e = $(css);
  return e && { at: middle(e), w: at.zone === "battlefield" ? 90 : 44, rot: 0 };
}

// Where cards last dragged were let go, for the draw that moves them.
let letGo = null;
export const dropped = (drop) => (letGo = drop);

// Where every card is on the screen now, in flight or not.
export function snapshot() {
  const found = new Map();
  if (!calm()) {
    const poses = new Map();
    for (const [key, e] of drawn()) {
      if (!poses.has(e)) poses.set(e, pose(e));
      found.set(key, poses.get(e));
    }
    for (const id of letGo?.ids ?? []) {
      const was = found.get(id);
      if (was) found.set(id, letGo.by ? { ...was, at: [was.at[0] + letGo.by[0], was.at[1] + letGo.by[1]], dropped: true } : { ...was, at: letGo.at, w: letGo.w, rot: letGo.rot, dropped: true });
    }
  }
  letGo = null;
  return found;
}

// What is in the air, by card, so that drawing its element again does not start it over or stop it.
const flights = new Map();
// Where this page sent a card it can no longer see, for one the server sends back.
const sent = new Map();

// What has gone from one place to another between two views: `was` is its id before and `id` after,
// where it has one this seat may know. `born` are cards that came from nowhere, and `named` the
// cards that were drawn as backs until now.
function travels(was, view, news, renamed) {
  const moves = news.moves ?? [], found = [], born = new Set(), named = new Map();
  const now = (id) => renamed.get(id) ?? id;
  const leaving = new Map(moves.filter((m) => m.from_id !== undefined).map((m) => [m.from_id, m.to]));
  for (const [key, o] of Object.entries(was.objects)) {
    const before = Number(key), id = now(before), n = view.objects[id], from = placeOf(o);
    // A guess takes a card out of the view that goes into a library, as a token ceases to be.
    const to = n ? placeOf(n) : (leaving.get(before) ?? (unseen(view, "library", o.owner) > unseen(was, "library", o.owner) ? { zone: "library", seat: o.owner } : null));
    if (n && same(from, to)) continue;
    found.push({ was: before, id: n ? id : undefined, from, to });
    if (!n && to) sent.set(before, to);
  }
  let backs = unseen(was, "hand", view.you);
  for (const m of moves) {
    // Either the card was there before, and is seen to above, or this page has already moved it.
    if (m.from_id !== undefined || was.objects[m.to_id]) continue;
    if (m.to_id === undefined) {
      if (m.from && m.to && !same(m.from, m.to)) found.push({ from: m.from, to: m.to });
    } else if (!m.from) born.add(m.to_id);
    else if (backs && m.to?.zone === "hand" && m.to.seat === view.you) named.set(m.to_id, `unseen ${unseen(was, "hand", view.you) - backs--}`);
    else found.push({ id: m.to_id, from: m.from, to: m.to });
  }
  const known = new Set(found.map((t) => t.id));
  for (const key of Object.keys(view.objects)) {
    const id = Number(key);
    if (!was.objects[id] && !known.has(id) && !named.has(id) && sent.has(id)) found.push({ id, from: sent.get(id), to: placeOf(view.objects[id]) });
  }
  // A card drawn is a back until the server says which it is, and goes back if refused.
  const more = unseen(view, "hand", view.you) - unseen(was, "hand", view.you);
  const hand = { zone: "hand", seat: view.you }, library = { zone: "library", seat: view.you };
  for (let n = 0; news.mine && n < more; n++) found.push({ key: `unseen ${unseen(was, "hand", view.you) + n}`, from: library, to: hand });
  for (let n = 0; !news.moves && n < -more; n++) found.push({ old: `unseen ${n}`, from: hand, to: library });
  return { found, born, named };
}

function land(e) {
  if (e.isConnected) e.animate([{ boxShadow: "0 0 0 0 #ffe9b0", borderRadius: "10px" }, { boxShadow: "0 0 0 26px #ffe9b000", borderRadius: "10px" }], 380);
  sound("land");
}

// Starts, or picks up on a new element, the flight `f` of the card `key`.
function launch(key, f, e, id = "fly") {
  f.el = e;
  f.anim = e.animate(f.frames, { id, duration: f.duration, easing: "cubic-bezier(.2,.8,.3,1)" });
  f.anim.currentTime = clock() - f.start;
  // One that goes far passes over what is between.
  e.classList.toggle("flying", f.far);
  flights.set(key, f);
  f.anim.finished.then(() => {
    e.classList.remove("flying");
    flights.delete(key);
    if (f.landing) land(e);
  }, () => {});
}

// Flies `e` from where its card was to the pose it is drawn in.
function fly(key, e, from, to, landing) {
  const cs = getComputedStyle(e), base = cs.translate === "none" ? [0, 0] : cs.translate.split(" ").map(parseFloat), own = scaleOf(e);
  const [bx, by = 0] = base, [x, y] = to.at, rot = to.rot, s = Math.min(3, from.w / to.w), far = Math.hypot(from.at[0] - x, from.at[1] - y), still = far < 3;
  if (still && Math.abs(s - 1) < 0.03 && Math.abs((from.rot ?? rot) - rot) < 1) return;
  const start = { translate: `${bx + from.at[0] - x}px ${by + from.at[1] - y}px`, scale: s * own, rotate: `${from.rot ?? 0}deg` };
  const between = landing ? [{ translate: "0 -14px", scale: 1.22, rotate: `${rot}deg`, offset: 0.68, easing: "ease-in" }] : still ? [{ translate: "0 0", rotate: `${rot + (rot ? 5 : -4)}deg`, offset: 0.65 }] : [];
  const frames = [start, ...between, { translate: `${bx}px ${by}px`, scale: own, rotate: `${rot}deg` }];
  // A card in hand turns and grows about its corner, so where it starts is measured and put right.
  const trial = e.animate(frames, { duration: 1 });
  trial.currentTime = 0;
  const at = middle(e);
  trial.cancel();
  start.translate = `${bx + 2 * from.at[0] - x - at[0]}px ${by + 2 * from.at[1] - y - at[1]}px`;
  launch(key, { frames, duration: landing ? 430 : still ? 190 : 270, start: clock(), pose: to, landing, far: far > 60 }, e);
}

const appear = (e) => {
  e.animate([{ scale: 0.2, opacity: 0, filter: "brightness(4)" }, { scale: 1.18, opacity: 1, filter: "brightness(1.6)", offset: 0.65 }, { scale: 1, filter: "brightness(1)" }], { duration: 420, easing: "ease-out" });
  sound("land");
};

// A card that goes somewhere it isn't drawn still has to be seen going: itself if this seat had it
// in front of it, and otherwise a back.
function ghost(t, was, from, to, n) {
  const died = t.from.zone === "battlefield" && (!t.to || t.to.zone === "graveyard");
  sound(died ? "die" : "move");
  if (calm() || !from) return;
  const g = was ? was.el.cloneNode(true) : Object.assign(document.createElement("div"), { className: "back" });
  const w = was?.width || 44, h = was?.height || 62;
  g.classList.remove("sel", "ping", "flying", "target");
  // It left its pile alone.
  g.querySelectorAll(".qty, .deep").forEach((x) => x.remove());
  g.classList.add("gone");
  g.removeAttribute("data-ids");
  g.dataset.from = `${t.from.zone}:${t.from.seat}`;
  g.dataset.to = t.to ? `${t.to.zone}:${t.to.seat}` : "";
  g.style.opacity = "";
  Object.assign(g.style, { left: `${from.at[0] - w / 2}px`, top: `${from.at[1] - h / 2}px`, bottom: "auto", width: `${w}px`, height: `${h}px`, rotate: "none", translate: "none", margin: 0 });
  g.style.setProperty("--hw", `${w}px`);
  $("#fx").append(g);
  const flash = died ? [{ translate: "0 0", scale: 1.08, filter: "brightness(2.4) saturate(0)", offset: 0.28 }, { translate: "0 4px", scale: 0.95, filter: "brightness(.6) saturate(0)", offset: 0.45 }] : [];
  const end = { translate: to ? `${to.at[0] - from.at[0]}px ${to.at[1] - from.at[1]}px` : "0 0", scale: to ? 48 / w : 0.4, opacity: to ? 0.9 : 0, filter: died ? "brightness(.6) saturate(.3)" : "brightness(1)" };
  g.animate([{ translate: "0 0", scale: was ? was.w / w : 1, filter: "brightness(1)" }, ...flash, end], { id: "fly", duration: died ? 620 : 380, delay: n * 45, easing: "ease-in-out", fill: "both" }).finished.then(() => g.remove(), () => g.remove());
}

// ---- whose move it was ----
const pings = new Map(); // by card id: the colour of who touched it, and since when

const lasting = (o) => JSON.stringify({ ...o, place: 0, tapped: false, links: o.links?.filter((l) => l.name !== "was"), facts: { ...o.facts, position: undefined } });
const spot = (o) => JSON.stringify(o.facts?.position?.value ?? null);

// Marks what `news.by` changed. Your own tap, untap, slide and tidy are not marked.
function mark(was, view, news, renamed) {
  if (news.by === undefined || was.moment.turn !== view.moment.turn) return;
  const own = news.mine || (news.by === view.you && !news.undid), colour = PLAYER[news.by], since = clock();
  const before = new Map([...renamed].map(([from, to]) => [to, from]));
  for (const [key, o] of Object.entries(view.objects)) {
    const id = Number(key), a = was.objects[before.get(id) ?? id];
    // A card only slid along, or put somewhere for the first time by being lifted there.
    const slid = a && spot(a) !== spot(o) && (a.facts?.position || o.place > a.place);
    if (a && lasting(a) === lasting(o) && (own || (a.tapped === o.tapped && !slid))) continue;
    pings.set(id, { colour, since });
  }
  setTimeout(showPings, PING + 20);
}

function showPings() {
  for (const [id, p] of pings) if (clock() - p.since >= PING) pings.delete(id);
  for (const e of $$("#table .tile, #table .hc, #table .sc")) {
    const p = e.dataset.ids?.split(",").map((id) => pings.get(Number(id))).find(Boolean);
    if (!p) e.classList.remove("ping");
    else if (!e.classList.contains("ping") || e.dataset.pinged !== String(p.since)) {
      // Off and on again, so that a ring already showing starts over.
      e.classList.remove("ping");
      void e.offsetWidth;
      e.dataset.pinged = p.since;
      e.style.setProperty("--p", p.colour);
      e.style.setProperty("--since", `${p.since - clock()}ms`);
      e.classList.add("ping");
    }
  }
}

// ---- what happens to a card or a player where it is ----
const plus = (d) => (d > 0 ? `+${d}` : d < 0 ? `−${-d}` : "");

function rise(e, text, colour) {
  if (calm() || !e || !text) return;
  const [x, y] = middle(e), f = Object.assign(document.createElement("div"), { className: "float", textContent: text });
  Object.assign(f.style, { left: `${x}px`, top: `${y}px`, color: colour });
  $("#fx").append(f);
  f.animate([{ translate: "-50% -50%", scale: 0.5, opacity: 0 }, { translate: "-50% -110%", scale: 1.25, opacity: 1, offset: 0.2 }, { translate: "-50% -230%", scale: 1, opacity: 0 }], { duration: 1300, easing: "ease-out" }).finished.then(() => f.remove(), () => f.remove());
}

function lives(was, view) {
  for (const [seat, p] of Object.entries(view.players)) {
    const d = p.life - (was.players[seat]?.life ?? p.life);
    if (!d) continue;
    const e = $(`.face[data-face="${seat}"]`);
    sound(d > 0 ? "gain" : "hurt");
    rise(e, plus(d), d > 0 ? "#6fe0a0" : "#ff6a5a");
    if (!calm()) e?.animate(d > 0 ? [{ filter: "brightness(1.8)" }, { filter: "none" }] : [{ translate: "-7px 0", filter: "brightness(1.7) saturate(2)" }, { translate: "6px 0" }, { translate: "-4px 0" }, { translate: "0 0", filter: "none" }], 380);
  }
}

// Changes to the cards that stayed on a board: their numbers, taps, attacks and blocks.
function stayed(was, view, here) {
  const turned = was.moment.turn !== view.moment.turn;
  for (const [id, e] of here) {
    const a = was.objects[id], b = view.objects[id];
    if (!a || b?.zone !== "battlefield" || a.zone !== "battlefield" || JSON.stringify(a) === JSON.stringify(b)) continue;
    const before = read(was, id), after = read(view, id), n = size(after), m = size(before);
    if ((after.attacking && !before.attacking) || (after.blocking && !before.blocking)) {
      sound("hurt");
      const up = after.controller === view.you ? 1 : -1;
      if (!calm()) e.animate([{ translate: "0 0" }, { translate: `0 ${16 * up}px`, offset: 0.35 }, { translate: `0 ${-46 * up}px`, scale: 1.1, offset: 0.65 }, { translate: "0 0" }], { duration: 520, easing: "ease-in-out" });
    }
    if (turned) continue;
    if (n && m && n.now.join() !== m.now.join()) {
      rise(e, `${plus(n.now[0] - m.now[0]) || "+0"}/${plus(n.now[1] - m.now[1]) || "+0"}`, n.now[0] + n.now[1] < m.now[0] + m.now[1] ? "#ff8a7a" : "#7fe6a8");
      sound("gain");
    } else if (after.damage !== before.damage) rise(e, plus(before.damage - after.damage), "#ff6a5a");
    else if (after.tapped !== before.tapped) sound("tap");
  }
}

function banner(was, view) {
  const active = view.moment.active;
  if (was.moment.active === active || calm()) return;
  const b = $("#banner");
  b.textContent = active === view.you ? "Your turn" : `${who(view, active)}'s turn`;
  b.animate([{ opacity: 0, letterSpacing: ".3em" }, { opacity: 1, letterSpacing: ".02em", offset: 0.25 }, { opacity: 1, offset: 0.7 }, { opacity: 0 }], 1150);
}

// Called once `view` is drawn: `old` is the snapshot from before, `was` the view then, if any.
export function play(old, was, view, news) {
  if (!was) {
    for (const f of flights.values()) f.anim.cancel();
    for (const kept of [flights, pings, sent]) kept.clear();
    return;
  }
  const renamed = new Map((news.moves ?? []).filter((m) => m.from_id !== undefined && m.to_id !== undefined && m.from_id !== m.to_id).map((m) => [m.from_id, m.to_id]));
  const { found, born, named } = was === view ? { found: [], born: new Set(), named: new Map() } : travels(was, view, news, renamed);
  // What goes by a new name is the same card, on the screen and in the air.
  for (const map of [old, flights, pings]) {
    for (const [from, to] of [...renamed, ...[...named].map(([id, back]) => [back, id])]) {
      if (!map.has(from)) continue;
      map.set(to, map.get(from));
      map.delete(from);
    }
  }
  const pairs = drawn(), here = new Map(pairs), keys = new Map(), poses = new Map();
  for (const [key, e] of pairs) keys.set(e, [...(keys.get(e) ?? []), key]);
  const arriving = new Map(found.filter((t) => t.id !== undefined || t.key).map((t) => [t.id ?? t.key, t]));
  // Poses are measured with nothing in the air.
  for (const [key, f] of flights) {
    f.anim.cancel();
    f.el.classList.remove("flying");
    const over = clock() - f.start >= f.duration;
    // One whose time is up has landed, though a busy browser may not yet have shown it moving.
    if (over && !old.get(key)?.dropped) old.set(key, f.pose);
    if (over || !here.has(key)) flights.delete(key);
  }
  if (!calm()) for (const e of keys.keys()) poses.set(e, pose(e));
  const carried = new Set();
  for (const [e, ids] of keys) {
    // A pile flies as the card of it that was here already, and any other that joins it flies alone.
    const stays = ids.filter((id) => !arriving.has(id) && old.has(id));
    const key = stays.find((id) => !old.get(id).dropped) ?? stays[0] ?? ids.find((id) => arriving.has(id)) ?? ids[0];
    const t = arriving.get(key), landing = t?.to.zone === "battlefield";
    if (t) carried.add(t);
    if (calm()) {
      if (landing || born.has(key)) sound("land");
      continue;
    }
    const to = poses.get(e), f = flights.get(key);
    if (f && !old.get(key)?.dropped && Math.hypot(f.pose.at[0] - to.at[0], f.pose.at[1] - to.at[1]) < 3 && f.pose.rot === to.rot) {
      launch(key, f, e, "fly-on");
      continue;
    }
    flights.delete(key);
    const from = old.get(key) ?? (t && anchor(view, t.from));
    if (from) fly(key, e, from, to, landing);
    else if (born.has(key)) appear(e);
  }
  let n = 0;
  for (const t of found) {
    if (carried.has(t) || n > 8) continue;
    const had = old.get(t.id ?? t.was ?? t.old);
    const e = here.get(t.id), to = e ? poses.get(e) : t.to && anchor(view, t.to);
    ghost(t, had, had ?? anchor(view, t.from), to, n++);
  }
  if (was !== view) {
    lives(was, view);
    stayed(was, view, new Map(pairs.filter(([id]) => !arriving.has(id))));
    banner(was, view);
    mark(was, view, news, renamed);
  }
  showPings();
}
