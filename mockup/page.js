import { Table, bump } from "./table.js";
import { cards, tokens, decks, esc, ICON, MARKS, COUNTERS, PLAYER, info, nameOf, isLand, isCreature, fullOf, artOf, tile, story, size } from "./cards.js";

const $ = (q) => document.querySelector(q), $$ = (q) => [...document.querySelectorAll(q)], ME = 0;
const PACE = +(new URLSearchParams(location.search).get("pace") ?? 1);
let t, seats = 2, sel = new Set(), big = 0, tab = null, aiming = null, clicks = 0, steps = [], timers = [], held = null, hover = null, mouse = [0, 0], shown = null, dropped = null, mats = "", late = false, waiting = false;
const face = decks.map((d) => cards[d.commander].art);
const who = (i) => (i === ME ? "You" : t.s.players[i].name), obj = (id) => t.s.objs[id];
const names = (ids) => { const n = {}; ids.forEach((i) => { const k = nameOf(obj(i)); n[k] = (n[k] ?? 0) + 1; }); return Object.entries(n).map(([k, c]) => (c > 1 ? `${c}× ${k}` : k)).join(", "); };
const LABEL = { library: "library", hand: "hand", battlefield: "battlefield", graveyard: "graveyard", exile: "exile", command: "command zone", stack: "stack" };
const count = (ids, kind, by) => (by > 0 || ids.some((i) => obj(i).ctr[kind])) && set(ids, `${by > 0 ? "put a" : "took a"} ${kind} counter ${by > 0 ? "on" : "off"} ${names(ids)}`, (o) => { if (by > 0 || o.ctr[kind]) bump(o.ctr, kind, by); });

// ---- what a player can do ----
function did(kind, text, change, touched) {
  const line = t.act(kind, text, change);
  line.touched = touched ?? [];
  tried(kind, line);
  draw(line);
  return line;
}
// Slides cards on their board. The first slide fixes everything else where it is, so nothing shifts under your hands.
let topmost = 0;
function hold(seat) { t.s.zones[seat].battlefield.forEach((i) => { const p = seen.get(i); if (!obj(i).pin && obj(i).on === null && p?.seat === seat) obj(i).pin = [p.x, p.y, 0]; }); }
function slide(ids, dx, dy, seat, lead) {
  hold(seat); ids = ids.filter((i) => obj(i).on === null && seen.has(i)); const like = (a, b) => (obj(a).token || isLand(obj(a))) && key(obj(a)) === key(obj(b));
  const goal = new Map(ids.map((i) => { const p = seen.get(i); return [i, [Math.max(0.02, Math.min(0.98, (p.fx ?? p.x) + dx)), Math.max(0.03, Math.min(0.97, (p.fy ?? p.y) + dy)), ++topmost]]; }));
  // Several taken from one spread pile land as a pile, and the rest closes up.
  if (fan.has(lead) && goal.has(lead)) ids.forEach((i) => fan.has(i) && goal.set(i, [...goal.get(lead)]));
  shut();
  // Let go on top of its twin, it joins the pile.
  ids.forEach((i) => { const g = goal.get(i), twin = t.s.zones[seat].battlefield.find((j) => !goal.has(j) && obj(j).pin && like(i, j) && Math.abs(obj(j).pin[0] - g[0]) < 0.03 && Math.abs(obj(j).pin[1] - g[1]) < 0.08); if (twin) goal.set(i, [...obj(twin).pin]); });
  did("slide", `You slid ${names(ids)}`, (s) => ids.forEach((i) => { s.objs[i].pin = goal.get(i); }), ids);
}
const tidy = () => did("tidy", "You tidied your side", (s) => s.zones[ME].battlefield.forEach((i) => { s.objs[i].pin = null; }));
function move(ids, zone, opts = {}) {
  ids = ids.filter((i) => obj(i)); if (!ids.length) return;
  const from = t.where(ids[0]), by = opts.by ?? ME, home = ["battlefield", "stack"].includes(zone) ? "" : obj(ids[0]).owner === by ? "" : `${who(obj(ids[0]).owner)}'s `;
  const secret = (from.zone === "library" || from.zone === "hand") && ["library", "hand"].includes(zone);
  const what = secret && by !== ME ? `${ids.length} card${ids.length > 1 ? "s" : ""}` : names(ids);
  const side = zone === "library" ? (opts.at === "bottom" ? "the bottom of " : "the top of ") : "";
  const verb = opts.say ?? (zone === "battlefield" && from.zone === "hand" ? `played ${what}` : `moved ${what} to ${side}${home || "the "}${LABEL[zone]}`);
  const kind = opts.kind ?? (from.zone === "battlefield" && zone === "graveyard" ? (obj(ids[0]).owner === by ? "die" : "die-stolen") : zone === "battlefield" && isLand(obj(ids[0])) ? "land" : "move");
  ids.forEach((i) => sel.delete(i));
  did(kind, `${who(by)} ${verb}`, () => ids.forEach((i, n) => { t.place(i, zone, { seat: opts.seat ?? (from.zone === "battlefield" ? undefined : by), at: opts.at, tapped: opts.tapped }); if (opts.pin && obj(i)) obj(i).pin = [opts.pin[0] + n * 0.02, opts.pin[1] + n * 0.02, ++topmost]; }), ids);
}
function cast(id, by = ME, pin) {
  const o = obj(id), from = t.where(id);
  if (from.zone === "command") {
    const tax = t.s.players[by].tax;
    return did("commander", `${who(by)} cast ${nameOf(o)}${tax ? ` (tax ${tax})` : ""}`, (s) => { t.place(id, "battlefield", { seat: by }); if (pin) s.objs[id].pin = pin; s.players[by].tax += 2; }, [id]);
  }
  if (/Instant|Sorcery/.test(info(o).type.split(" // ")[0])) return move([id], "stack", { by, seat: by, say: `cast ${nameOf(o)}` });
  move([id], "battlefield", { by, seat: by, pin });
}
function drawCards(seat, n = 1) {
  const ids = t.s.zones[seat].library.slice(-n).reverse();
  if (ids.length) did("draw", `${who(seat)} drew ${n > 1 ? `${n} cards` : "a card"}`, () => ids.forEach((i) => t.place(i, "hand")), ids);
}
function tap(ids, kind = "tap") {
  const on = ids.some((i) => !obj(i).tapped);
  did(kind, `${who(ME)} ${on ? "tapped" : "untapped"} ${names(ids)}`, (s) => ids.forEach((i) => { s.objs[i].tapped = on; if (!on) { s.objs[i].attack = null; blocking(i).forEach((b) => { b.block = null; }); } }));
}
const set = (ids, text, f) => did("set", `${who(ME)} ${text}`, (s) => ids.forEach((i) => f(s.objs[i])));
const untap = (seat) => did("untap", `${who(seat)} untapped everything`, (s) => s.zones[seat].battlefield.forEach((i) => { if (!s.objs[i].marks.some((m) => m.n === "Doesn't untap")) s.objs[i].tapped = false; s.objs[i].attack = null; }));
const attack = (ids, at) => did("attack", `${who(ME)} attacked ${who(at)} with ${names(ids)}`, (s) => { ids.forEach((i) => { s.objs[i].tapped = true; s.objs[i].attack = at; }); shut(); }) && rivalBlocks(at);
const whom = (i) => (i === ME ? "you" : who(i));
const fighting = () => Object.values(t.s.objs).filter((o) => o.attack !== null);
const blocking = (id) => Object.values(t.s.objs).filter((o) => o.block === id);
function block(ids, at, by = ME) {
  if (obj(at)?.attack === null || !obj(at)) return say("Drop it on a creature that is attacking.");
  did("block", `${who(by)} blocked ${nameOf(obj(at))} with ${names(ids)}`, (s) => { ids.forEach((i) => { s.objs[i].block = at; s.objs[i].pin = null; sel.delete(i); }); });
}
const standDown = (s) => Object.values(s.objs).forEach((o) => { o.attack = null; o.block = null; });
const stand = () => did("stand", `${who(t.s.active)} ended combat`, standDown);
const shuffle = (seat) => did("shuffle", `${who(seat)} shuffled`, () => t.shuffle(seat));
const rivals = () => t.s.players.map((_, i) => i).filter((i) => i !== ME && !t.s.players[i].out);
function startAttack(ids) { const r = rivals(); if (!ids.length) return say("Select the attackers first: shift-click them."); r.length === 1 ? attack(ids, r[0]) : aim("attack", ids, "Click the player to attack."); }
function makeTokens(key, n, blank) {
  const o = { token: true, blank };
  did("token", `${who(ME)} made ${n}${n > 1 ? "×" : ""} ${blank ? key : tokens[key].name}`, () => { for (let i = 0; i < n; i++) t.add(ME, "battlefield", key, o); });
}
function nextTurn() {
  let to = t.s.active; do to = (to + 1) % t.s.players.length; while (t.s.players[to].out);
  did("turn", `Turn ${t.s.turn + 1}: ${who(to)}`, (s) => {
    s.turn++; s.active = to;
    Object.values(s.objs).forEach((o) => { o.attack = null; o.block = null; o.dmg = 0; o.boost = [0, 0]; o.marks = o.marks.filter((m) => !m.turn); });
    s.zones[to].battlefield.forEach((i) => { s.objs[i].fresh = false; if (!s.objs[i].marks.some((m) => m.n === "Doesn't untap")) s.objs[i].tapped = false; });
  });
  if (to !== ME) rivalTurn(to);
}
// The others play themselves here, just enough to show what you would see.
function rivalTurn(seat) {
  const later = (ms, f) => timers.push(setTimeout(() => { if (t.s.active === seat) f(); }, ms * PACE));
  later(700, () => drawCards(seat));
  later(1500, () => { const c = t.s.zones[seat].hand.find((i) => isLand(obj(i))); if (c) move([c], "battlefield", { by: seat, seat }); });
  later(2400, () => { const c = t.s.zones[seat].hand.find((i) => isCreature(obj(i))); if (c) move([c], "battlefield", { by: seat, seat }); });
  // Cloud attacks you, then waits for your blocks.
  later(3500, () => {
    const c = seat === 1 ? t.s.zones[seat].battlefield.map(obj).filter((o) => isCreature(o) && !o.tapped && !o.fresh).slice(0, 2).map((o) => o.id) : [];
    if (!c.length) return nextTurn();
    waiting = true; did("attack", `${who(seat)} attacked you with ${names(c)}`, (s) => c.forEach((i) => { s.objs[i].tapped = true; s.objs[i].attack = ME; }));
  });
}
function rivalBlocks(seat) {
  timers.push(setTimeout(() => { const a = fighting().find((o) => o.attack === seat), b = t.s.zones[seat].battlefield.map(obj).find((o) => isCreature(o) && !o.tapped && o.block === null); if (t.s.active === ME && a && b && !blocking(a.id).length) block([b.id], a.id, seat); }, 1300 * PACE));
}
function putBack(line, only) {
  const why = t.putBack(line, nameOf, { only });
  if (why) return say(why);
  tried("back", line); draw(t.log.at(-1));
}
// The last thing done to a card this turn, if it can still be undone. A new turn that changed the card ends the search.
const mainly = (l) => (l.touched?.length ? l.touched : [...(l.changed ?? [])]);
function lastOn(id) {
  for (const l of t.log.toReversed()) {
    if (l.kind === "back" || l.undone || l.part?.has(id) || !mainly(l).includes(id)) continue;
    return l.kind === "turn" || t.putBack(l, nameOf, { only: new Set([id]), dry: true }) ? null : l;
  }
  return null;
}
function undo(ids) {
  const lines = new Map(); ids.forEach((i) => { const l = lastOn(i); if (l) lines.set(l, [...(lines.get(l) ?? []), i]); });
  if (!lines.size) return say("Nothing to undo on that card.");
  [...lines].sort(([a], [b]) => b.seq - a.seq).forEach(([l, on]) => putBack(l, !l.part && mainly(l).every((i) => on.includes(i)) ? undefined : new Set(on)));
}
const undoBtn = (ids, attr) => { const l = ids.map(lastOn).filter(Boolean).sort((a, b) => b.seq - a.seq)[0]; return `<button ${attr} ${l ? `data-tip="Undo" data-tip2="${esc(l.text)}"` : "disabled"}>Undo</button>`; };

// ---- the mock-up's own list of things to try ----
const STEPS = [
  ["Draw for the turn", "Press D, or click your library.", (k) => k === "draw"],
  ["Play a land", "Double-click it in your hand, or drag it.", (k) => k === "land"],
  ["Cast Vihaan from the command zone", "Click the pile. The tax goes up by itself.", (k) => k === "commander"],
  ["Make three Treasures", "Press K. They stack.", (k, l) => k === "token" && /made 3× /.test(l.text)],
  ["Tap two Treasures", "Shift-click the pile of them twice.", (k) => k === "tap" && t.log.filter((l) => l.kind === "tap" && /Treasure/.test(l.text) && !l.undone).length >= 2],
  ["Scry 2: one on top, one on the bottom", "Press L.", (k, l) => k === "look" && /bottom/.test(l.text)],
  ["Attack with two creatures", "Cmd-click both, or drag a box around them, then Attack. With more than one opponent, click who. One gets blocked.", (k, l) => k === "attack" && Object.values(l.after.objs).filter((o) => o.attack !== null).length >= 2],
  ["Your stolen creature dies", "The one with Cloud's badge. Point at it and press G: it goes to its owner.", (k) => k === "die-stolen"],
  ["Undo an earlier move on one card", "Click the land you played, then Undo. Later moves stay.", (k, l) => k === "back" && l.seq < t.log.length - 2],
  ["Pass the turn", "Press N.", (k) => k === "turn"],
  ["Block an attacker", "Cloud attacks on its turn. Drag your creature onto the attacker. End combat when you are both done.", (k, l) => k === "block" && l.text.startsWith("You")],
];
function tried(kind, line) {
  STEPS.forEach(([, , test], i) => { if (steps[i] === undefined && test(kind, line)) { steps[i] = clicks; clicks = 0; } });
}

// ---- setting up a game already on turn 7 ----
function start(n, full = late) {
  late = full; waiting = false;
  timers.forEach(clearTimeout); timers = []; seen.clear(); sizes.clear(); seats = n; shut(); steps = []; clicks = 0; big = 0; aiming = null;
  t = new Table(["You", "Cloud", "Sauron", "Vito"].slice(0, n));
  const out = (seat, list) => list.map((c) => t.add(seat, "battlefield", c));
  const mine = [...decks[0].cards], grab = (l) => l.map((c) => { mine.splice(mine.indexOf(c), 1); return c; });
  out(0, grab(["Command Tower", "Nomad Outpost", ...(full ? ["Battlefield Forge", "Isolated Chapel", "Godless Shrine"] : []), "Sol Ring", "Captain Lannery Storm", "Nighthawk Scavenger", "Lotho, Corrupt Shirriff"]));
  grab(["Mount Doom", "Mirror Entity", "Boros Charm", "Deadly Dispute", "Lightning Greaves", "The Balrog, Durin's Bane"]).forEach((c) => t.add(0, "hand", c));
  grab(["Arcane Signet", "Big Score"]).forEach((c) => t.add(0, "graveyard", c));
  out(0, [...Array(full ? 5 : 3).fill("Swamp"), ...Array(full ? 4 : 2).fill("Plains"), ...(full ? ["Mountain", "Mountain"] : [])]);
  const top = grab(["Mortify", "Sundown Pass", "Fumigate", "Smaug the Magnificent"]);
  mine.sort((a, b) => ((a.length * 7 + a.charCodeAt(2)) % 31) - ((b.length * 7 + b.charCodeAt(2)) % 31)).concat(top.reverse()).forEach((c) => t.add(0, "library", c));
  t.add(0, "command", decks[0].commander);
  for (let s = 1; s < n; s++) {
    const d = decks[s], lands = d.cards.filter((c) => /Land/.test(cards[c].type)), rest = d.cards.filter((c) => !lands.includes(c));
    const perm = rest.filter((c) => !/Instant|Sorcery/.test(cards[c].type));
    out(s, [...lands.filter((c) => !/Basic/.test(cards[c].type)).slice(0, full ? 5 : 2), ...lands.filter((c) => /Basic/.test(cards[c].type)).slice(0, 2).flatMap((c, n) => Array(n ? 2 : 3).fill(c)), ...perm.slice(0, full ? 9 : 5)]); t.add(s, s === 2 ? "command" : "battlefield", d.commander);
    [...lands.slice(5, 7), ...perm.slice(5, 9)].forEach((c) => t.add(s, "hand", c));
    rest.filter((c) => !perm.includes(c)).slice(0, 2).forEach((c) => t.add(s, "graveyard", c));
    for (let i = 0; i < 80; i++) t.add(s, "library", d.cards[i % d.cards.length]);
  }
  t.add(1, "battlefield", "Danitha Capashen, Paragon", { ctrl: 0 });
  const treasure = decks[0].tokens.find((k) => tokens[k].name === "Treasure");
  for (let i = 0; i < 2; i++) t.add(0, "battlefield", treasure, { token: true });
  Object.values(t.s.objs).filter((o) => o.card === "Nighthawk Scavenger").forEach((o) => { o.ctr = { "+1/+1": 2 }; });
  const on = Object.values(t.s.objs).filter((o) => o.owner === 1 && t.where(o.id).zone === "battlefield"), cloud = on.find((o) => o.card === "Cloud, Ex-SOLDIER"), sword = on.find((o) => o.card === "Buster Sword");
  sword.on = cloud.id; cloud.pt = ["7", "6"];
  Object.assign(t.s, { turn: 7 }); t.s.players[0].life = 31; t.s.players[1].life = 26; t.s.players[0].cmd = { 1: 7 };
  if (n > 2) t.s.players[2].life = 38; if (n > 3) t.s.players[3].life = 17;
  if (full) { t.s.zones[0].library.slice(0, 9).forEach((i) => t.place(i, "hand")); t.s.zones[0].library.filter((i) => isCreature(obj(i))).slice(0, 4).forEach((i) => { t.place(i, "battlefield"); obj(i).fresh = false; }); t.s.turn = 14; }
  unpeek(); draw();
}

// ---- drawing ----
const key = (o) => JSON.stringify([o.card, o.tapped, o.ctr, o.dmg, o.boost, o.marks, o.note, o.pt, o.down, o.face, o.attack, o.owner]);
const where = new Map(); // the middle of each attacker on the screen, so its blockers can line up with it
const seen = new Map(); // where each card was last drawn on its board: [x, y] as shares of the board, and its width
const sizes = new Map();
const arranged = (seat) => t.s.zones[seat].battlefield.some((i) => obj(i).pin);
const WIDE = 1.12, SMALL = 0.76; // a card's shape, and how big lands and the like are beside creatures
function field(seat, W, H, ping, left = 0, slim = false) {
  if (slim) return [];
  const ids = t.s.zones[seat].battlefield, mine = seat === ME, K = Math.min(1.35, innerHeight / 800), out = [], groups = [], own = arranged(seat);
  const wearing = new Map(); ids.forEach((j) => { const h = obj(j).on; if (h !== null) wearing.set(h, [...(wearing.get(h) ?? []), j]); });
  const none = [], worn = (i) => wearing.get(i) ?? none, on = (i) => obj(i).on !== null && ids.includes(obj(i).on), at = (i) => JSON.stringify(obj(i).pin?.slice(0, 2) ?? null);
  // Identical lands and tokens share one place.
  const can = (i) => (obj(i).token || isLand(obj(i))) && !worn(i).length && obj(i).block === null;
  for (const i of ids.filter((j) => !on(j))) { const g = can(i) && groups.find((x) => can(x[0]) && at(x[0]) === at(i) && fan.has(x[0]) === fan.has(i) && (fan.has(i) || key(obj(x[0])) === key(obj(i)))); g ? g.push(i) : groups.push([i]); }
  const big = (g) => isCreature(obj(g[0])), peek = (n) => Math.min(0.13, 0.3 / (n || 1)), units = (g) => 1 + peek(worn(g[0]).length) * worn(g[0]).length;
  const front = groups.filter(big), lands = groups.filter((g) => isLand(obj(g[0]))), rest = groups.filter((g) => !big(g) && !lands.includes(g));
  const [fl, fr] = mine ? [130, 140] : [10, 10], [bl, br] = mine ? [150, 262] : W >= 1000 ? [150, 262] : [10, 10], FW = W - fl - fr, BW = W - bl - br;
  // Rows of one kind, as even as they can be.
  const rows = (gs, w, room) => {
    if (!gs.length) return []; const gap = w * 0.1, all = gs.reduce((n, g) => n + units(g) * w + gap, -gap);
    for (let n = Math.max(1, Math.ceil(all / room)); ; n++) { const per = Math.ceil(gs.length / n), l = Array.from({ length: Math.ceil(gs.length / per) }, (_, k) => gs.slice(k * per, (k + 1) * per)); if (per === 1 || l.every((r) => r.reduce((m, g) => m + units(g) * w + gap, -gap) <= room)) return l; }
  };
  // The biggest cards that fit: as many rows as it takes, and no empty space while cards are cramped.
  const plan = (w) => {
    const s = w * SMALL, a = rows(front, w, FW), sum = (gs) => gs.reduce((n, g) => n + units(g) * s + s * 0.1, 0), side = sum(lands) + sum(rest) + s * 0.35 <= BW;
    const b = side ? [[...lands, ...(lands.length && rest.length ? [null] : []), ...rest]].filter((r) => r.length) : [...rows(lands, s, BW), ...rows(rest, s, BW)], gap = w * 0.17;
    return { w, s, a, b, gap, tall: a.length * (w / WIDE + gap) + b.length * (s / WIDE + gap) + 16 };
  };
  let p = plan(Math.min(168 * K, W / 3)); while (p.tall > H && p.w > 36) p = plan(p.w - 2);
  // Cards keep their size on a board arranged by hand, until the board itself changes size.
  const was = sizes.get(seat); if (own && was?.W === W && was.H === H) p = plan(was.w);
  sizes.set(seat, { W, H, w: p.w });
  const show = (ids, o, x, y, w, z, cls, lean) => out.push([ids.join(), tile(ids, o, { x, y, w, h: w / WIDE, z, cls, lean, sel: ids.some((i) => sel.has(i)), picked: ids.filter((i) => sel.has(i)).length, commander: face, owner: who(o.owner), ping: ids.some((i) => ping?.has(i)) && PLAYER[ping.by] })]);
  const put = (g, cx, cy, w) => {
    const o = obj(g[0]), h = w / WIDE, step = (o.attack !== null ? 14 : o.block !== null ? 20 : 0) * (mine ? -1 : 1), x = Math.max(4, Math.min(W - w - 4, cx - w / 2)), y = Math.max(2, Math.min(H - h - 2, cy - h / 2));
    g.forEach((i) => seen.set(i, { seat, x: (x + w / 2) / W, y: (y + h / 2) / H, w }));
    if (g.length > 1 && fan.has(g[0])) {
      const [lo, hi] = mine ? [130, W - 140] : [6, W - 6], by = Math.min(w * 0.52, (hi - lo - w) / (g.length - 1)), x0 = Math.max(lo, Math.min(hi - w - by * (g.length - 1), cx - (w + by * (g.length - 1)) / 2));
      g.forEach((i, n) => { const fx = x0 + n * by; Object.assign(seen.get(i), { fx: (fx + w / 2) / W, fy: (y + h / 2) / H }); show([i], obj(i), fx, y, w, 20 + n, "fanned"); if (obj(i).attack !== null) where.set(i, left + fx + w / 2); });
      return;
    }
    show(g, o, x, y + step, w, 4);
    worn(g[0]).forEach((j, n, l) => { const d = (n + 1) * peek(l.length), up = Math.max(d * h * 1.35, 15 * (n + 1)); show([j], obj(j), x + d * w, y + step - up, w, 3 - n, "worn", o.tapped ? [d * w, up] : null); });
    if (o.attack !== null) where.set(o.id, left + x + w / 2);
  };
  const width = (g) => (big(g) ? p.w : p.s), to = (g) => where.get(obj(g[0]).block) - left, foes = groups.filter((g) => where.has(obj(g[0]).block));
  // Beside its attacker's column, next to anyone else blocking the same one.
  const meet = (g) => { const same = foes.filter((f) => obj(f[0]).block === obj(g[0]).block), n = same.indexOf(g) - (same.length - 1) / 2; put(g, to(g) + n * p.w * 1.06, mine ? 30 + p.w / WIDE / 2 : H - 30 - p.w / WIDE / 2, p.w); };
  if (own) {
    // Arranged by hand: every card stays where it was put, and a newcomer finds a free place beside its own kind.
    const taken = groups.filter((g) => obj(g[0]).pin).map((g) => ({ g, x: obj(g[0]).pin[0] * W, y: obj(g[0]).pin[1] * H })), kind = (g) => (big(g) ? 0 : isLand(obj(g[0])) ? 1 : 2);
    for (const g of groups.filter((g) => !obj(g[0]).pin)) {
      const w = width(g), h = w / WIDE, twin = can(g[0]) && taken.find((q) => can(q.g[0]) && obj(q.g[0]).card === obj(g[0]).card), kin = taken.filter((q) => kind(q.g) === kind(g)), back = mine ? H - h : h;
      const goal = kin.length ? [Math.max(...kin.map((q) => q.x)) + w * 1.1, kin.at(-1).y] : [[W / 2, H - back], [W * 0.3, back], [W * 0.65, back]][kind(g)]; let best = [1e9, ...goal];
      if (twin) best = [0, twin.x, twin.y];
      else for (let x = w / 2 + 6; x < W - w / 2 - 6; x += w / 4) for (let y = h / 2 + 4; y < H - h / 2 - 4; y += h / 4) {
        const over = taken.reduce((n, q) => { const v = width(q.g); return n + Math.max(0, (w + v) / 2 + 4 - Math.abs(x - q.x)) * Math.max(0, (h + v / WIDE) / 2 + 4 - Math.abs(y - q.y)); }, mine && y > H - 110 && (x < 140 + w / 2 || x > W - 250 - w / 2) ? w * h : 0) + (mine && x > W - 132 - w / 2 ? w * h : 0);
        const cost = over * 4 + Math.hypot(x - goal[0], (y - goal[1]) * 1.5); if (cost < best[0]) best = [cost, x, y];
      }
      g.forEach((i) => { obj(i).pin = [best[1] / W, best[2] / H, 0]; }); taken.push({ g, x: best[1], y: best[2] });
    }
    // Tapping part of a pile slides that part half out, until it is the same as the rest again.
    const spots = new Map();
    taken.sort((a, b) => (obj(a.g[0]).pin[2] ?? 0) - (obj(b.g[0]).pin[2] ?? 0)).forEach(({ g, x, y }) => { if (foes.includes(g)) return; const k = at(g[0]), n = spots.get(k) ?? 0; spots.set(k, n + 1); put(g, x + n * width(g) * 0.45, y + n * 10, width(g)); });
    foes.forEach(meet); return out;
  }
  const spare = Math.max(0, H - p.tall), fh = p.w / WIDE, sh = p.s / WIDE;
  const line = (gs, w, cy, x0, room) => {
    const gap = w * 0.1, wide = (g) => (g ? units(g) * w : w * 0.25), total = gs.reduce((n, g) => n + wide(g) + gap, -gap), xs = []; let x = x0 + (room - total) / 2;
    gs.forEach((g) => { xs.push(x + w / 2); x += wide(g) + gap; });
    const met = gs.filter((g) => g && foes.includes(g)), slack = Math.max(0, (room - total) / 2), off = met.length ? met.reduce((n, g) => n + to(g) - xs[gs.indexOf(g)], 0) / met.length : 0, shift = Math.max(-slack, Math.min(slack, off));
    gs.forEach((g, n) => g && put(g, xs[n] + shift, cy, w));
  };
  const edge = (v) => (mine ? v : H - v); // measured from the middle of the table
  if (foes.length && p.a.length) { // blockers stand in the front row, each in the free place nearest its attacker
    const len = p.a[0].length, free = front.filter((g) => !foes.includes(g)), head = [...foes.slice(0, len), ...free.splice(0, Math.max(0, len - foes.length))], places = head.map((_, n) => fl + FW / 2 + (n - (head.length - 1) / 2) * p.w * 1.1), order = Array(head.length);
    const met = head.filter((g) => foes.includes(g)).sort((a, b) => to(a) - to(b)); met.forEach((g) => { const n = places.map((_, n) => n).filter((n) => !order[n]).sort((a, b) => Math.abs(places[a] - to(g)) - Math.abs(places[b] - to(g)))[0]; order[n] = g; });
    head.filter((g) => !met.includes(g)).forEach((g) => { order[order.findIndex((x) => !x)] = g; }); const others = [...foes.slice(len), ...free], per = p.a[1]?.length ?? 1; p.a = [order]; while (others.length) p.a.push(others.splice(0, per));
  }
  p.a.forEach((r, n) => line(r, p.w, edge(Math.min(20 + spare * 0.3, 60) + p.gap * 0.5 + fh / 2 + n * (fh + p.gap)), fl, FW));
  p.b.forEach((r, n) => line(r, p.s, edge(H - 10 - Math.min(spare * 0.15, 16) - sh / 2 - n * (sh + p.gap)), bl, BW));
  return out;
}
const EYE = `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5"/></svg>`, BACK = `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 4v5H4M20 9h-5V4M15 20v-5h5M4 15h5v5"/></svg>`;
function hud(seat, s, { big: on = false, many = false } = {}) {
  const p = t.s.players[seat], z = t.s.zones[seat], mine = seat === ME;
  const hits = Object.entries(p.cmd).filter(([, n]) => n).map(([k, n]) => `<i style="--p:${PLAYER[k]}" data-tip="${n} of 21 commander damage" data-tip2="From ${esc(decks[k].commander)}"><b style="background-image:url('${esc(face[k])}')"></b>${n}</i>`).join("") + (p.poison ? `<i style="--p:#7bd66b" data-tip="${p.poison} of 10 poison">☠ ${p.poison}</i>` : "");
  return `<div class="facewrap"><button class="lifeB m" data-quick="${seat}:-1" aria-label="Lose 1 life">−</button><button class="face ${aiming?.mode === "attack" && !mine && !p.out ? "aimable" : ""}" data-face="${seat}" style="--s:${s}px;--p:${PLAYER[seat]};background-image:url('${esc(face[seat])}')" aria-label="${esc(who(seat))}, ${p.life} life"><span class="lifeN">${p.life}</span></button><button class="lifeB p" data-quick="${seat}:1" aria-label="Gain 1 life">+</button></div>
    <div class="who">${mine ? "" : `<span>${esc(who(seat))}</span>`}${many && !mine ? `<button class="zoom icon" data-zoom="${seat}" aria-label="${on ? "Show everyone" : `Zoom in on ${esc(who(seat))}`}" data-tip="${on ? "Show everyone" : `Zoom in on ${esc(who(seat))}`}" data-tip2="Key ${on ? "Esc" : seat}">${on ? BACK : EYE}</button>` : ""}${hits ? `<div class="cmdr">${hits}</div>` : ""}</div>
    ${mine ? "" : `<div class="backs" data-anchor="hand:${seat}" data-tip="${z.hand.length} in hand">${z.hand.slice(-9).map((i) => `<div class="back" data-ids="${i}"></div>`).join("")}<b>${z.hand.length}</b></div>`}`;
}
function pile(seat, zone, label) {
  const l = t.s.zones[seat][zone], top = l.at(-1), tax = t.s.players[seat].tax, at = `${zone}:${seat}`;
  return `<div class="pile ${l.length ? "" : "none"} ${zone === "command" && l.length && seat === ME ? "ready" : ""}" data-pile="${at}" data-drop="${at}" data-anchor="${at}" role="button" aria-label="${esc(who(seat))}: ${label}, ${l.length}"><div class="img" style="${!l.length ? "" : zone === "library" ? "background:var(--back)" : `background-image:url('${esc(artOf(obj(top)) ?? "")}')`}"></div><b>${l.length}</b>${zone === "command" && tax ? `<em>tax ${tax}</em>` : ""}<span>${label}</span></div>`;
}
const piles = (seat) => pile(seat, "command", "command") + pile(seat, "graveyard", "grave") + pile(seat, "exile", "exile") + pile(seat, "library", "library");
const PEEK = 62;
// Only the parts of the table that differ are rebuilt; the rest stay as they are, mid-motion included.
let tableW = 0, handWide = 0;
const paint = (e, html) => { if (e.painted !== html) { e.painted = html; e.innerHTML = html; } };
const mold = document.createElement("template");
function lay(e, list) {
  const old = e.tiles ?? new Map(), now = new Map(list.map(([k, html]) => { let c = old.get(k); if (c?.painted !== html) { mold.innerHTML = html; c = mold.content.firstElementChild; c.painted = html; } return [k, c]; }));
  old.forEach((c, k) => { if (now.get(k) !== c) c.remove(); });
  let n = 0; now.forEach((c) => { if (e.children[n] !== c) e.insertBefore(c, e.children[n] ?? null); n++; }); e.tiles = now;
}
const spots = (s) => { const m = new Map(); s.zones.forEach((z, seat) => Object.entries(z).forEach(([zone, l]) => l.forEach((i) => m.set(i, `${zone}:${seat}`)))); s.stack.forEach((i) => m.set(i, "stack")); return m; };
const dress = (e, cls, css) => { const look = `${cls}|${css}`; if (e.look !== look) { e.look = look; e.className = cls; e.style.cssText = css; } };
function draw(line) {
  const old = snapshot(), H = innerHeight, W = (tableW ||= $("#table").clientWidth), handW = (handWide ||= $("#hand").clientWidth), four = seats > 2, mid = Math.round(H * (four ? 0.45 : 0.47)), others = t.s.players.map((_, i) => i).filter((i) => i !== ME);
  let glow = null;
  if (line) {
    const { before: b, after: a } = line, bs = spots(b), as = spots(a), by = Math.max(0, t.s.players.findIndex((p) => line.text.replace("undid: ", "").startsWith(p.name)));
    line.changed = Object.assign(new Set(Object.keys(a.objs).map(Number).filter((i) => JSON.stringify(b.objs[i]) !== JSON.stringify(a.objs[i]) || bs.get(i) !== as.get(i))), { by }); line.by = by;
    if (by || !["tap", "turn", "untap", "slide", "tidy"].includes(line.kind)) glow = line.changed;
    if (line.kind === "turn") glow = null;
  }
  document.body.style.setProperty("--peek", `${PEEK}px`);
  if (big && (!four || t.s.players[big]?.out)) big = 0;
  const mh = H - mid, SLIM = 104, boards = {}; let x = 0;
  where.clear();
  // A side with blockers is laid out after the attackers it lines up with.
  const box = Object.fromEntries(others.map((i) => { const w = !big ? W / others.length : i === big ? W - SLIM * (others.length - 1) : SLIM, b = { x, w, slim: big && i !== big }; x += w; return [i, b]; })); box[ME] = { x: 0, w: W };
  const late2 = (i) => t.s.zones[i].battlefield.some((j) => obj(j).block !== null);
  Object.keys(box).map(Number).sort((a, b) => late2(a) - late2(b)).forEach((i) => { boards[i] = field(i, box[i].w, i === ME ? mh - PEEK : mid - 64, glow, box[i].x, box[i].slim); });
  const opps = $("#opps");
  if (opps.children.length !== others.length) opps.innerHTML = others.map(() => `<section><div class="field"></div><div class="hud"></div><div class="piles"></div></section>`).join("");
  others.forEach((i, n) => {
    const { x, w, slim } = box[i], [f, h, p] = opps.children[n].children, wide = w >= 1000;
    dress(opps.children[n], `seat ${t.s.active === i ? "active" : ""} ${t.s.players[i].out ? "out" : ""} ${slim ? "slim" : wide ? "wide" : ""}`, `left:${x}px;top:0;width:${w}px;height:${mid}px`);
    f.dataset.drop = f.dataset.anchor = `battlefield:${i}`; dress(f, "field", "top:64px"); lay(f, boards[i]);
    if (slim) f.dataset.zoom = i; else delete f.dataset.zoom;
    dress(h, "hud", ""); paint(h, hud(i, wide ? 66 : 50, { big: big === i, many: four })); paint(p, piles(i));
  });
  const places = [...others.map((i, n) => [i, opps.children[n].look.split("|")[1]]), [ME, `left:0;width:100%;top:${mid}px;height:${mh}px`]], plan = JSON.stringify(places);
  if (plan !== mats) { mats = plan; $("#mats").innerHTML = places.map(([i, s]) => `<div style="${s}"><div class="mat" style="background-image:url('${esc(face[i])}')"></div></div>`).join(""); }
  const me = $("#me");
  if (!me.children.length) me.innerHTML = `<section><div class="field" data-drop="battlefield:0" data-anchor="battlefield:0"></div><div class="hud" style="left:14px;bottom:18px"></div><div></div><div class="piles"></div></section>`;
  const [mf, mhud, mturn, mpiles] = me.firstElementChild.children;
  dress(me.firstElementChild, `seat ${t.s.active === ME ? "active" : ""}`, `left:0;right:0;top:${mid}px;height:${mh}px`); dress(mf, "field", `bottom:${PEEK}px`);
  lay(mf, boards[ME]); paint(mhud, hud(ME, 92));
  const foes = fighting(), onMe = foes.some((o) => o.attack === ME);
  paint(mturn, `<button id="turn" class="${t.s.active === ME ? "" : "wait"}" data-key="n">${t.s.active === ME ? "Next turn" : `${esc(who(t.s.active))}'s turn`}<small>turn ${t.s.turn}</small></button>${foes.length ? `<button class="stand ${onMe ? "go" : ""}" data-stand>End combat</button>` : arranged(ME) ? `<button class="stand" data-tidy data-tip="Tidy up" data-tip2="Groups your cards by kind again. Key Y">Tidy</button>` : ""}${onMe && !foes.some((o) => blocking(o.id).length) ? `<div id="hint"><b>${esc(who(t.s.active))} attacks you</b>Drag a creature onto an attacker to block it.</div>` : ""}`);
  paint(mpiles, piles(ME));
  drawHand(W, handW, H);
  $("#stack").style.top = `${mid}px`;
  paint($("#stack"), t.s.stack.map((i) => `<div class="it"><div class="sc" data-ids="${i}" data-anchor="stack:0" style="background-image:url('${esc(fullOf(obj(i)))}')" role="img" aria-label="${esc(nameOf(obj(i)))}"></div><div class="row"><button data-pointer="${i}">Point at…</button><button class="go" data-resolve="${i}">Done</button></div></div>`).join(""));
  drawBar(mid); drawSide(); arrows(); motion(old, line);
  if (waiting && !fighting().length && t.s.active !== ME) { waiting = false; const at = t.s.active; timers.push(setTimeout(() => { if (t.s.active === at) nextTurn(); }, 1400 * PACE)); }
  if (shown !== null) { const s = shown; obj(s) && elOf(s) ? openPeek(s) : unpeek(); }
}
// Two layouts for one hand: tucked below the edge, and opened out to read when you reach for it.
function drawHand(W, room, H) {
  const el = $("#hand"), hand = t.s.zones[ME].hand, n = hand.length, c = (n - 1) / 2, hw = 134, big = Math.min(230, H * 0.27), s = big / hw, old = el.slots ?? new Map(), now = new Map();
  const g0 = Math.min(hw * 0.8, (room - hw) / Math.max(1, n - 1)), a = (room - g0 * (n - 1) - hw) / 2, grow = big * 0.14, g1 = n < 3 ? big + 8 : Math.min(big + 8, (W - 40 - big - grow * 2 - big * 1.026) / (n - 1.9)), b = (W - g1 * (n - 1) - big) / 2 - el.offsetLeft, push = Math.max(0, big * 1.14 - g1) * 0.45;
  el.style.cssText = `--hw:${hw}px;--s:${s};--push:${push}px;--tall:${big * 1.395 + 14}px;--wide:${g1}px`;
  hand.forEach((i, k) => {
    const e = old.get(i) ?? Object.assign(document.createElement("div"), { className: "slot" }), u = c ? (k - c) / c : 0, name = nameOf(obj(i));
    paint(e, `<div class="hc" data-ids="${i}" style="background-image:url('${esc(fullOf(obj(i)))}')" role="img" aria-label="${esc(name)}"></div>`); e.dataset.name = name;
    const edge = k === n - 1;
    e.style.cssText = `--l0:${a + g0 * k}px;--w0:${edge ? hw : g0}px;--l1:${b + g1 * k}px;--w1:${edge ? big : g1}px;--r:${u * Math.min(7, c * 2.2)}deg;--y:${u * u * Math.min(16, c * 6)}px`; now.set(i, e);
  });
  old.forEach((e, i) => { if (!now.has(i)) e.remove(); });
  let k = 0; now.forEach((e) => { if (el.children[k] !== e) el.insertBefore(e, el.children[k] ?? null); k++; }); el.slots = now;
}
// The menu of whatever is selected, beside the card that was clicked.
let menuOf = null, handSpot = null;
// A pile that was clicked is spread out, so each card in it can be handled by itself.
let fan = new Set();
function shut() { sel.clear(); fan.clear(); }
function drawBar(mid) {
  const bar = $("#bar"), ids = [...sel].filter(obj), b = (k, l) => `<button data-key="${k}">${l}<kbd>${k.toUpperCase()}</kbd></button>`, out = ids.length && ids.every((i) => t.where(i).zone === "battlefield"), held1 = ids.length === 1 && t.where(ids[0]).zone === "hand";
  bar.className = aiming ? "aiming" : "";
  bar.innerHTML = aiming ? `<b>${esc(aiming.text)}</b><button data-key="Escape">Cancel<kbd>Esc</kbd></button>` : ids.length ? `<b>${esc(ids.length > 1 ? `${ids.length} selected` : nameOf(obj(ids[0])))}</b>${fan.size > 1 && ids.every((i) => fan.has(i)) && ids.length < fan.size ? `<button class="go" data-all>All ${fan.size}</button>` : ""}${held1 ? `<button class="go" data-play="${ids[0]}">Play</button>` : ""}${out ? `${b("t", ids.some((i) => !obj(i).tapped) ? "Tap" : "Untap")}${ids.every((i) => isCreature(obj(i)) && t.where(i).seat === ME) ? b("a", "Attack") : ""}${b("+", "Counter")}` : ""}${b("g", "Graveyard")}${b("e", "Exile")}${held1 ? "" : b("h", "Hand")}<button data-low>Library bottom</button>${undoBtn(ids, "data-undo")}<button data-more>More</button>` : "";
  if (!bar.innerHTML) return;
  const w = bar.offsetWidth, h = bar.offsetHeight, el = !aiming && elOf(ids.includes(menuOf) ? menuOf : ids[0]); let x = innerWidth / 2 - w / 2, y = mid - h / 2;
  if (el) {
    // From the layout, not from where the card is drawn this instant, so the menu holds still while the card turns.
    let bx = 0, by = 0, bw = el.offsetWidth, bh = el.offsetHeight; if (el.matches(".hc")) { if (handSpot) [bx, by, bw, bh] = handSpot; } else for (let n = el; n && n.id !== "table"; n = n.offsetParent) { bx += n.offsetLeft; by += n.offsetTop; }
    x = bx + bw / 2 - w / 2; y = by - h - 14 > 4 ? by - h - 14 : by + bh + 16;
  }
  bar.style.left = `${Math.max(8, Math.min(innerWidth - w - 8, x))}px`; bar.style.top = `${Math.max(4, Math.min(innerHeight - h - 8, y))}px`;
}
const row = (l) => `<div class="line ${l.undone ? "undone" : ""} ${l.kind === "turn" ? "turn" : ""}" data-line="${l.seq}" style="--p:${PLAYER[l.by ?? 0]}"><span>${esc(l.text)}</span>${l.undone || l.kind === "shuffle" ? "" : `<button data-back="${l.seq}">Undo</button>`}</div>`;
function drawSide() {
  $("#seats").innerHTML = [2, 3, 4].map((n) => `<button data-seats="${n}" class="${n === seats ? "on" : ""}">${n}P</button>`).join("");
  $$("[data-tab]").forEach((b) => b.classList.toggle("on", b.dataset.tab === tab)); $("#side").hidden = !tab; if (!tab) return;
  $("#side").innerHTML = tab === "log" ? t.log.toReversed().map(row).join("") || `<p class="step">Nothing has happened yet.</p>`
    : tab === "try" ? STEPS.map(([a, b], i) => `<div class="step ${steps[i] !== undefined ? "done" : ""}"><span>${steps[i] !== undefined ? "✓" : i + 1}</span><div>${a}${steps[i] === undefined ? `<p>${b}</p>` : ""}</div>${steps[i] !== undefined ? `<small>${steps[i]} click${steps[i] === 1 ? "" : "s"}</small>` : ""}</div>`).join("")
    : `<div class="keys">${[["Point", "read a card and everything on it"], ["Click", "the card's menu"], ["Shift-click", "tap or untap"], ["Click a pile", "spread it out, so each card can be handled by itself"], ["Cmd-click", "select several; or drag a box"], ["Double-click", "play from hand"], ["Drag", "slide a card or a whole pile anywhere; onto an attacker to block; equipment onto a creature to attach"], ["Alt-drag", "take one card off a pile"], ["Y", "tidy: group your cards by kind again"], ["Right-click", "everything else; on a pile, its top card"], ["D", "draw"], ["L", "look at the top cards"], ["U", "untap all"], ["A", "attack"], ["B", "block: then click the attacker"], ["P", "point at something"], ["1  2  3", "zoom in on a player"], ["K", "make a token"], ["T", "tap"], ["G  E  H", "to graveyard, exile, hand"], ["+  −", "+1/+1 counter"], ["Z", "undo: on the selected cards, or the last thing done"], ["N", "next turn"], ["Esc", "clear"]].map(([k, v]) => `<div>${k.split("  ").map((x) => `<kbd>${x}</kbd>`).join(" ")}</div><div>${v}</div>`).join("")}</div>`;
}

// ---- arrows ----
const mid2 = (e) => { const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; };
const elOf = (id) => $$(`#table [data-ids*="${id}"]`).find((e) => e.dataset.ids.split(",").includes(String(id)));
const edge = (e, to) => { const r = e.getBoundingClientRect(); return [r.x + r.width / 2, to[1] < r.y + r.height / 2 ? r.y + 6 : r.bottom - 6]; };
const short = ([a, b], [c, d], by) => { const n = Math.hypot(c - a, d - b) || 1; return [c - ((c - a) / n) * by, d - ((d - b) / n) * by]; };
const curve = ([a, b], [c, d]) => `M${a} ${b}Q${(a + c) / 2 + (d - b) * 0.12} ${(b + d) / 2 - Math.abs(c - a) * 0.12} ${c} ${d}`;
let pointed = [];
function arrows() {
  const l = [], clash = [];
  Object.values(t.s.objs).forEach((o) => { 
    const face1 = (i) => $(`[data-face="${i}"]`), e = elOf(o.id) ?? face1(o.ctrl);
    if (o.attack !== null && !blocking(o.id).length) { const f = face1(o.attack); if (e && f) { const a = edge(e, mid2(f)); l.push([a, short(a, mid2(f), f.offsetWidth / 2 + 8), "#ff5a4a"]); } }
    if (o.block !== null) { const f = elOf(o.block) ?? face1(obj(o.block)?.ctrl); if (e && f) { const a = edge(e, mid2(f)), b = edge(f, mid2(e)); clash.push([(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]); if (Math.hypot(a[0] - b[0], a[1] - b[1]) > 46) l.push([a, b, "#9cc8ff"]); } }
  });
  pointed = pointed.filter((p) => p.till > Date.now());
  pointed.forEach((p) => { const a = elOf(p.from), b = p.to ? elOf(p.to) : $(`[data-face="${p.face}"]`); if (a && b) l.push([mid2(a), mid2(b), "#4cc9e0"]); });
  if (aiming) aiming.ids.forEach((i) => { const e = elOf(i); if (e) l.push([mid2(e), mouse, aiming.mode === "attack" ? "#ff5a4a" : "#4cc9e0"]); });
  $("#arrows g").innerHTML = [...new Map(l.map((x) => [x.join(), x])).values()].map(([a, b, c]) => `<path class="l" stroke="${c}" d="${curve(a, b)}"/>`).join("") + clash.map(([x, y]) => `<g class="clash" transform="translate(${x} ${y})"><circle r="17"/><path d="M-8-8 7 7M8-8-7 7M3 8l5-5M-3 8l-5-5"/></g>`).join("");
}
function aim(mode, ids, text) { aiming = { mode, ids, text }; draw(); }
function hit(id, seat) {
  const { mode, ids } = aiming;
  if (mode === "attack") { if (seat === undefined || seat === ME) return say("Click an opponent's portrait."); aiming = null; return attack(ids, seat); }
  if (ids.includes(id)) return say("Pick a different card.");
  if (mode === "block" && !(obj(id)?.attack != null)) return say("Click a creature that is attacking.");
  aiming = null; if (mode === "block") return block(ids, id);
  if (mode === "attach") { if (!obj(id)) return draw(); return did("attach", `You attached ${names(ids)} to ${nameOf(obj(id))}`, (s) => ids.forEach((i) => { s.objs[i].on = id; s.objs[i].pin = null; })); }
  pointed.push({ from: ids[0], to: id, face: seat, till: Date.now() + 4000 }); setTimeout(arrows, 4050);
  did("point", `You pointed ${names(ids)} at ${id ? nameOf(obj(id)) : who(seat)}`, () => {}); if (id) elOf(id)?.classList.add("lit");
}

// ---- motion: every change travels from where the card was to where it is ----
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches, turnOf = (e) => parseFloat(getComputedStyle(e).rotate) || 0;
function snapshot() {
  const m = new Map(); if (calm) return m;
  $$("#table [data-ids]").forEach((e) => { const v = { e, at: mid2(e), w: e.matches(".hc") ? e.getBoundingClientRect().width : e.offsetWidth, rot: turnOf(e) }; e.dataset.ids.split(",").forEach((i) => m.set(+i, v)); });
  if (dropped) { dropped.ids.forEach((i) => m.has(i) && m.set(i, dropped.by ? { ...m.get(i), at: [m.get(i).at[0] + dropped.by[0], m.get(i).at[1] + dropped.by[1]] } : { ...m.get(i), at: dropped.at, w: dropped.w, rot: dropped.rot })); dropped = null; }
  return m;
}
const anchor = (at) => { const e = at && $(`[data-anchor="${at.zone}:${at.zone === "stack" ? 0 : at.seat}"]`); return e && { at: mid2(e), w: at.zone === "battlefield" ? 90 : 44 }; };
function fly(e, from, landing, pose) {
  const cs = getComputedStyle(e), base = cs.translate === "none" ? [0, 0] : cs.translate.split(" ").map(parseFloat), own = cs.scale === "none" ? 1 : parseFloat(cs.scale), rest = `${base[0]}px ${base[1] ?? 0}px`;
  const [x, y] = pose.at, dx = from.at[0] - x, dy = from.at[1] - y, rot = pose.rot, s = Math.min(3, from.w / pose.w), far = Math.hypot(dx, dy), still = far < 3;
  if (still && Math.abs(s - 1) < 0.03 && Math.abs((from.rot ?? rot) - rot) < 1) return;
  const z = (e.rest ??= e.style.zIndex), seat = e.closest(".seat");
  if (far > 60) { e.style.zIndex = 40; if (seat) { seat.style.overflow = "visible"; seat.style.zIndex = 3; } }
  const middle = landing ? [{ translate: "0 -14px", scale: 1.22, rotate: `${rot}deg`, offset: 0.68, easing: "ease-in" }] : still ? [{ translate: "0 0", rotate: `${rot + (rot ? 5 : -4)}deg`, offset: 0.65 }] : [];
  e.animate([{ translate: `${base[0] + dx}px ${(base[1] ?? 0) + dy}px`, scale: s * own, rotate: `${from.rot ?? 0}deg` }, ...middle, { translate: rest, scale: own, rotate: `${rot}deg` }], { duration: landing ? 430 : still ? 190 : 270, easing: "cubic-bezier(.2,.8,.3,1)" }).finished.then(() => {
    e.style.zIndex = z; if (seat) { seat.style.overflow = ""; seat.style.zIndex = ""; }
    if (landing && e.isConnected) { e.animate([{ boxShadow: "0 0 0 0 #ffe9b0", borderRadius: "10px" }, { boxShadow: "0 0 0 26px #ffe9b000", borderRadius: "10px" }], 380); sound("land"); }
  }, () => {});
}
function rise(e, text, color) {
  if (!e || !text) return;
  const [x, y] = mid2(e), f = Object.assign(document.createElement("div"), { className: "float", textContent: text });
  Object.assign(f.style, { left: `${x}px`, top: `${y}px`, color }); $("#fx").append(f);
  f.animate([{ translate: "-50% -50%", scale: 0.5, opacity: 0 }, { translate: "-50% -110%", scale: 1.25, opacity: 1, offset: 0.2 }, { translate: "-50% -230%", scale: 1, opacity: 0 }], { duration: 1300, easing: "ease-out" }).finished.then(() => f.remove(), () => f.remove());
}
const plus = (d) => (d > 0 ? `+${d}` : d < 0 ? `−${-d}` : "");
function motion(old, line) {
  if (calm) return;
  const here = new Map($$("#table [data-ids]").flatMap((e) => e.dataset.ids.split(",").map((i) => [+i, e]))), moved = new Set(), done = new Set(), poses = new Map([...new Set(here.values())].map((e) => [e, { at: mid2(e), w: e.offsetWidth, rot: turnOf(e) }]));
  for (const [id, e] of here) {
    const was = line?.before.objs[id] && t.where(id, line.before), is = t.where(id), hop = line && was && (was.zone !== is.zone || was.seat !== is.seat), born = line && !line.before.objs[id];
    if (hop) moved.add(id);
    if (done.has(e)) continue; done.add(e);
    const from = old.get(id) ?? (hop ? anchor(was) : null);
    if (from) fly(e, from, hop && is.zone === "battlefield", poses.get(e));
    else if (born) { e.animate([{ scale: 0.2, opacity: 0, filter: "brightness(4)" }, { scale: 1.18, opacity: 1, filter: "brightness(1.6)", offset: 0.65 }, { scale: 1, filter: "brightness(1)" }], { duration: 420, easing: "ease-out" }); sound("land"); }
  }
  if (!line) return;
  leave(old, line, here);
  line.after.players.forEach((p, i) => {
    const d = p.life - line.before.players[i].life; if (!d) return; const e = $(`[data-face="${i}"]`);
    rise(e, plus(d), d > 0 ? "#6fe0a0" : "#ff6a5a"); sound(d > 0 ? "gain" : "hurt");
    e.animate(d > 0 ? [{ filter: "brightness(1.8)" }, { filter: "none" }] : [{ translate: "-7px 0", filter: "brightness(1.7) saturate(2)" }, { translate: "6px 0" }, { translate: "-4px 0" }, { translate: "0 0", filter: "none" }], 380);
  });
  if (line.kind !== "turn") for (const [id, e] of here) {
    const b = line.before.objs[id], a = line.after.objs[id]; if (!b || !a || moved.has(id)) continue;
    const n = size(a), m = size(b);
    if (n && m && n.now.join() !== m.now.join()) { rise(e, `${plus(n.now[0] - m.now[0]) || "+0"}/${plus(n.now[1] - m.now[1]) || "+0"}`, n.now[0] + n.now[1] < m.now[0] + m.now[1] ? "#ff8a7a" : "#7fe6a8"); sound("gain"); }
    else if (a.dmg !== b.dmg) rise(e, plus(b.dmg - a.dmg), "#ff6a5a");
    else if (a.tapped !== b.tapped) sound("tap");
  }
  if (["attack", "block"].includes(line.kind)) {
    sound("hurt");
    line.changed.forEach((i) => { const up = obj(i)?.ctrl === ME ? 1 : -1; here.get(i)?.animate([{ translate: "0 0" }, { translate: `0 ${16 * up}px`, offset: 0.35 }, { translate: `0 ${-46 * up}px`, scale: 1.1, offset: 0.65 }, { translate: "0 0" }], { duration: 520, easing: "ease-in-out" }); });
  }
  if (line.before.active !== line.after.active) {
    const b = $("#banner"); b.textContent = t.s.active === ME ? "Your turn" : `${who(t.s.active)}'s turn`;
    b.animate([{ opacity: 0, letterSpacing: ".3em" }, { opacity: 1, letterSpacing: ".02em", offset: 0.25 }, { opacity: 1, offset: 0.7 }, { opacity: 0 }], 1150);
  }
}
// A card that goes somewhere it isn't drawn still has to be seen going.
function leave(old, line, here) {
  const gone = new Set(); let n = 0;
  for (const id of Object.keys(line.before.objs).map(Number)) {
    if (here.has(id)) continue;
    const was = t.where(id, line.before), is = obj(id) && t.where(id); if (is && was.zone === is.zone && was.seat === is.seat) continue;
    const a = old.get(id), from = a ?? anchor(was), b = anchor(is ?? was); if (!from || !b || n++ > 8 || gone.has(a?.e)) continue;
    gone.add(a?.e);
    const g = a ? a.e.cloneNode(true) : Object.assign(document.createElement("div"), { className: "back" }), w = a?.e.offsetWidth || 44, h = a?.e.offsetHeight || 62, died = was.zone === "battlefield" && (!is || is.zone === "graveyard");
    g.classList.add("gone"); g.removeAttribute("data-ids"); g.style.opacity = "";
    Object.assign(g.style, { left: `${from.at[0] - w / 2}px`, top: `${from.at[1] - h / 2}px`, width: `${w}px`, height: `${h}px`, margin: 0 }); $("#fx").append(g);
    const flash = died ? [{ translate: "0 0", scale: 1.08, filter: "brightness(2.4) saturate(0)", offset: 0.28 }, { translate: "0 4px", scale: 0.95, filter: "brightness(.6) saturate(0)", offset: 0.45 }] : [];
    g.animate([{ translate: "0 0", scale: a ? a.w / w : 1, filter: "brightness(1)" }, ...flash, { translate: is ? `${b.at[0] - from.at[0]}px ${b.at[1] - from.at[1]}px` : "0 0", scale: is ? 48 / w : 0.4, opacity: is ? 0.9 : 0, filter: died ? "brightness(.6) saturate(.3)" : "brightness(1)" }], { duration: died ? 620 : 380, delay: n * 45, easing: "ease-in-out", fill: "both" }).finished.then(() => g.remove(), () => g.remove());
    sound(died ? "die" : "move");
  }
}
const TONES = { tap: [900, 500, 0.05, "triangle"], land: [170, 60, 0.16, "sine"], move: [500, 260, 0.1, "sine"], die: [220, 50, 0.35, "sawtooth"], hurt: [140, 60, 0.2, "square"], gain: [520, 880, 0.18, "sine"] };
let audio = null; const last = {};
function sound(k) {
  if (!audio || audio.currentTime - (last[k] ?? -1) < 0.06) return;
  const now = (last[k] = audio.currentTime), [a, b, d, type] = TONES[k], o = audio.createOscillator(), g = audio.createGain();
  o.type = type; o.frequency.setValueAtTime(a, now); o.frequency.exponentialRampToValueAtTime(b, now + d);
  g.gain.setValueAtTime(type === "sine" ? 0.16 : 0.05, now); g.gain.exponentialRampToValueAtTime(0.001, now + d);
  o.connect(g).connect(audio.destination); o.start(); o.stop(now + d);
}
let toastTimer; function say(x) { const e = $("#toast"); e.textContent = x; e.classList.add("on"); clearTimeout(toastTimer); toastTimer = setTimeout(() => e.classList.remove("on"), 2600); }

// ---- the close-up ----
let peekTimer;
function unpeek() { clearTimeout(peekTimer); shown = null; hover = null; $("#peek").hidden = true; }
function openPeek(id, el = elOf(id), extra) {
  const o = obj(id); if (!o || !el) return;
  const p = $("#peek"), same = shown === id && !p.hidden, src = fullOf(o), words = extra ?? story(o, who, Object.values(t.s.objs).filter((x) => x.on === id)); shown = id;
  paint(p, `${src ? `<img src="${esc(src)}" alt="">` : `<div class="b"></div>`}${words ? `<ul>${words}</ul>` : ""}`); p.hidden = false; p.style.animation = same ? "none" : "";
  const r = el.getBoundingClientRect(), left = r.right + 266 < innerWidth ? r.right + 14 : r.left - 266;
  p.style.left = `${Math.max(8, left)}px`; p.style.top = `${Math.max(8, Math.min(r.top - 60, innerHeight - p.offsetHeight - 8))}px`;
}
function wantPeek(id, el, extra) {
  if (hover === id) return; hover = id; clearTimeout(peekTimer);
  if (shown !== null) openPeek(id, el, extra); else peekTimer = setTimeout(() => hover === id && !held?.going && $("#pop").hidden && openPeek(id, el.isConnected ? el : undefined, extra), 200);
}

// ---- menus and dialogs ----
let popIds = [], popAt = [0, 0], again = null, lasting = false;
function openPop(html, ids = [], [x, y] = mouse) {
  const p = $("#pop"); popIds = ids; popAt = [x, y]; p.innerHTML = html; p.hidden = false;
  p.style.left = `${Math.min(x, innerWidth - p.offsetWidth - 8)}px`; p.style.top = `${Math.max(8, Math.min(y, innerHeight - p.offsetHeight - 8))}px`;
}
const closePop = () => { $("#pop").hidden = true; again = null; };
const stepper = (act, label, n) => `<span class="stepper">${label} <b>${n}</b><button data-do="${act}" data-v="-1" aria-label="${label} down">−</button><button data-do="${act}" data-v="1" aria-label="${label} up">+</button></span>`;
const btns = (act, list) => list.map(([v, label]) => `<button data-do="${act}" data-v="${esc(v)}">${esc(label)}</button>`).join("");
function cardMenu(ids, spot) {
  ids = ids.filter(obj); if (!ids.length) return;
  const o = obj(ids[0]), at = t.where(o.id), zones = [["hand", "Hand"], ["battlefield", "Battlefield"], ["graveyard", "Graveyard"], ["exile", "Exile"], ["top", "Library top"], ["bottom", "Library bottom"], ["command", "Command"]].filter(([z]) => z !== at.zone);
  openPop(`<h4>${esc(names(ids))}</h4><div class="row">${undoBtn(ids, `data-do="do" data-v="undo"`)}</div>
    <div class="row"><em>Move to${at.zone !== "hand" && o.owner !== ME ? ` (it is ${esc(who(o.owner))}'s card)` : ""}</em>${btns("to", zones)}</div>
    ${at.zone === "battlefield" ? `<div class="row">${btns("do", [["tap", o.tapped ? "Untap" : "Tap"], ["attack", "Attack"], ["block", "Block…"], ["attach", "Attach to…"], ["point", "Point at…"], ["copy", "Copy"], ["down", o.down ? "Turn face up" : "Turn face down"], ...(info(o).back ? [["flip", "Other face"]] : []), ["control", o.ctrl === ME ? "Give away" : "Take control"]])}</div>
    <div class="row"><em>Counters</em>${Object.keys(COUNTERS).map((k) => stepper(`ctr~${k}`, k, o.ctr[k] ?? 0)).join("")}</div>
    <div class="row"><em>Until end of turn</em>${stepper("boost~0", "power", o.boost[0])}${stepper("boost~1", "toughness", o.boost[1])}${stepper("dmg", "damage", o.dmg)}</div>
    <div class="row"><em>Abilities and effects <label class="check"><input type="checkbox" id="last" ${lasting ? "checked" : ""}> keep after this turn</label></em>${MARKS.map((m) => `<button class="mk ${o.marks.some((x) => x.n === m) ? "on" : ""}" data-do="mark" data-v="${esc(m)}">${ICON[m]}${esc(m)}</button>`).join("")}</div>
    <div class="row"><input id="note" placeholder="note" aria-label="Note" value="${esc(o.note)}"><input id="pt" placeholder="5/5" aria-label="Power and toughness" style="width:56px" value="${o.pt ? o.pt.join("/") : ""}">${btns("do", [["write", "Set"]])}</div>` : ""}
    <div class="row"><em>Show to</em>${btns("show", [...rivals().map((i) => [i, who(i)]), ...(rivals().length > 1 ? [["all", "Everyone"]] : [])])}</div>`, ids, spot);
  again = (p) => cardMenu(ids, p);
}
function pileMenu(zone, seat) {
  if (zone === "library" && seat === ME) return openPop(`<h4>Your library</h4><div class="row">${btns("lib", [["draw", "Draw"], ["draw7", "Draw 7"]])}</div><div class="row"><em>Look at the top</em>${btns("look", [1, 2, 3, 4, 5, 7].map((n) => [n, n]))}</div><div class="row">${btns("lib", [["search", "Search"], ["until", "Reveal until…"], ["shuffle", "Shuffle"]])}</div>`);
  if (zone === "library" || zone === "hand") return say(seat === ME ? "Your hand is below." : `Only ${who(seat)} can see those.`);
  browse(`${who(seat)}: ${LABEL[zone]}`, zone, seat);
}
function lifeMenu(seat, spot) {
  const p = t.s.players[seat], others = t.s.players.map((_, i) => i).filter((i) => i !== seat);
  openPop(`<h4>${esc(who(seat))}: ${p.life} life</h4><div class="row">${btns(`life-${seat}`, [[-5, "−5"], [-1, "−1"], [1, "+1"], [5, "+5"]])}</div><div class="row"><input id="by" placeholder="-12" aria-label="Change life by">${btns(`lifeby-${seat}`, [["x", "Change"]])}</div>
    <div class="row"><em>Poison: ${p.poison}</em>${btns(`poison-${seat}`, [[-1, "−1"], [1, "+1"]])}</div>
    ${others.map((i) => `<div class="row"><em>Damage from ${esc(decks[i].commander)}: ${p.cmd[i] ?? 0} of 21 (life changes too)</em>${btns(`cmd-${seat}-${i}`, [[-1, "−1"], [1, "+1"], [5, "+5"]])}</div>`).join("")}<div class="row">${btns(`out-${seat}`, [["x", p.out ? "Back in the game" : "Out of the game"]])}</div>`, [], spot);
  again = (p) => lifeMenu(seat, p);
}
const dlg = $("#dlg");
function openDlg(html) { closePop(); dlg.innerHTML = html; if (!dlg.open) dlg.showModal(); }
function look(n) {
  const ids = t.s.zones[ME].library.slice(-n).reverse(), to = Object.fromEntries(ids.map((i) => [i, "top"])); let order = [...ids];
  const DEST = [["top", "Top"], ["bottom", "Bottom"], ["hand", "Hand"], ["graveyard", "Grave"], ["exile", "Exile"], ["battlefield", "Play"]];
  const show = () => openDlg(`<h3>Top ${ids.length} of your library</h3><p>The leftmost card kept on top is drawn first. Only you see these.</p><div class="grid">${order.map((i) => `<div class="it"><div class="card" style="background-image:url('${esc(fullOf(obj(i)))}')" role="img" aria-label="${esc(nameOf(obj(i)))}"></div><div class="where">${DEST.map(([d, l]) => `<button class="${to[i] === d ? "on" : ""}" data-dest="${d}" data-i="${i}">${l}</button>`).join("")}<button data-shift="-1" data-i="${i}" aria-label="Move left">←</button><button data-shift="1" data-i="${i}" aria-label="Move right">→</button></div></div>`).join("")}</div><div class="foot"><button data-close>Cancel</button><button class="go" data-ok>Done</button></div>`);
  dlg.onclick = (e) => {
    const b = e.target.closest("button"); if (!b) return;
    if (b.dataset.dest) to[b.dataset.i] = b.dataset.dest;
    if (b.dataset.shift) { const a = order.indexOf(+b.dataset.i), z = a + +b.dataset.shift; if (order[z] !== undefined) [order[a], order[z]] = [order[z], order[a]]; }
    if ("ok" in b.dataset) {
      dlg.close(); const count = (d) => order.filter((i) => to[i] === d).length;
      const text = DEST.filter(([d]) => count(d)).map(([d, l]) => `${count(d)} ${{ top: "on top", bottom: "on the bottom", hand: "to hand", graveyard: "to the graveyard", exile: "to exile", battlefield: "played" }[d]}`).join(", ");
      return did("look", `You looked at the top ${ids.length}: ${text}`, () => {
        order.toReversed().filter((i) => to[i] === "top").forEach((i) => t.place(i, "library", { at: "top" }));
        order.filter((i) => to[i] === "bottom").forEach((i) => t.place(i, "library", { at: "bottom" }));
        order.filter((i) => !["top", "bottom"].includes(to[i])).forEach((i) => t.place(i, to[i], { seat: ME }));
      }, ids);
    }
    if (b.dataset.close === undefined) show();
  };
  show();
}
function browse(title, zone, seat, search = false) {
  let q = "", took = 0;
  const grid = () => t.s.zones[seat][zone].toReversed().filter((i) => nameOf(obj(i)).toLowerCase().includes(q) || info(obj(i)).type.toLowerCase().includes(q)).map((i) => `<div class="it"><div class="card" style="background-image:url('${esc(fullOf(obj(i)))}')" role="img" aria-label="${esc(nameOf(obj(i)))}"></div><div class="where">${[["hand", "Hand"], ["battlefield", "Play"], ["graveyard", "Grave"], ["exile", "Exile"], ["top", "Lib. top"], ["bottom", "Lib. bottom"]].filter(([z]) => z !== zone).map(([z, l]) => `<button data-take="${z}" data-i="${i}">${l}</button>`).join("")}${search ? "" : undoBtn([i], `data-undone="${i}"`)}</div></div>`).join("") || "<p>No cards.</p>";
  openDlg(`<h3>${esc(title)}</h3><input id="q" placeholder="name or type" aria-label="Filter" autofocus><div class="grid">${grid()}</div><div class="foot">${search ? `<label><input type="checkbox" id="shuf" checked> Shuffle when I close this</label>` : ""}<button class="go" data-finish>Close</button></div>`);
  $("#q").oninput = (e) => { q = e.target.value.toLowerCase(); dlg.querySelector(".grid").innerHTML = grid(); };
  dlg.onclick = (e) => {
    const b = e.target.closest("button"); if (!b) return;
    if (b.dataset.take) { const z = b.dataset.take, i = +b.dataset.i; took++; const lib = z === "top" || z === "bottom"; move([i], lib ? "library" : z, { at: lib ? z : "top", seat: ME, say: `moved ${nameOf(obj(i))} from the ${LABEL[zone]} ${z === "battlefield" ? "onto the battlefield" : lib ? `to the ${z} of the library` : `to ${LABEL[z]}`}`, kind: "move" }); dlg.querySelector(".grid").innerHTML = grid(); }
    if (b.dataset.undone) { undo([+b.dataset.undone]); dlg.querySelector(".grid").innerHTML = grid(); }
    if (b.dataset.finish !== undefined) { const s = search && $("#shuf").checked; dlg.close(); if (s) shuffle(ME); else if (search && !took) did("search", "You searched your library", () => {}); }
  };
}
function until() {
  const lib = t.s.zones[ME].library, shown = [lib.at(-1)];
  const show = () => openDlg(`<h3>Reveal until you stop</h3><p>Everyone sees these. The rest go to the bottom in a random order.</p><div class="grid">${shown.map((i) => `<div class="it"><div class="card" style="background-image:url('${esc(fullOf(obj(i)))}')" role="img" aria-label="${esc(nameOf(obj(i)))}"></div></div>`).join("")}</div><div class="foot"><button data-more>Reveal another</button><button class="go" data-keep="battlefield">Play the last one</button><button class="go" data-keep="hand">Last one to hand</button><button data-keep="">Keep none</button></div>`);
  dlg.onclick = (e) => {
    const b = e.target.closest("button"); if (!b) return;
    if (b.dataset.more !== undefined) { const n = lib.at(-1 - shown.length); if (n) shown.push(n); return show(); }
    dlg.close(); const keep = b.dataset.keep, last = shown.at(-1);
    did("until", `You revealed ${names(shown)}${keep ? `, and ${keep === "hand" ? "kept" : "played"} ${nameOf(obj(last))}` : ""}`, () => {
      shown.filter((i) => !keep || i !== last).sort(() => Math.random() - 0.5).forEach((i) => t.place(i, "library", { at: "bottom" }));
      if (keep) t.place(last, keep, { seat: ME });
    }, [...shown]);
  };
  show();
}
function tokenDlg() {
  let n = 1;
  const list = decks[ME].tokens.filter((k) => tokens[k]);
  openDlg(`<h3>Make tokens</h3><p>How many? <span id="many"></span> Then click one. These are the ones your deck makes.</p><div class="grid">${list.map((k) => `<div class="it"><button data-tok="${k}" aria-label="${esc(tokens[k].name)}" class="tok" style="background-image:url('${esc(tokens[k].image)}')"></button>${esc(tokens[k].name)}</div>`).join("")}</div><div class="foot"><label>Another: <input id="other" placeholder="Zombie"> <button data-other>Make</button></label><button data-close>Cancel</button></div>`);
  const many = () => { $("#many").innerHTML = [1, 2, 3, 4, 5, 10, 20].map((x) => `<button data-n="${x}" class="${x === n ? "on" : ""}">${x}</button>`).join(" "); }; many();
  dlg.onclick = (e) => {
    const b = e.target.closest("button"); if (!b) return;
    if (b.dataset.n) { n = +b.dataset.n; many(); }
    if (b.dataset.tok) { dlg.close(); makeTokens(b.dataset.tok, n); }
    if (b.dataset.other !== undefined && $("#other").value.trim()) { const x = $("#other").value.trim(); dlg.close(); makeTokens(x, n, true); }
  };
}
dlg.addEventListener("click", (e) => { if (e.target.closest("[data-close]")) dlg.close(); });

$("#pop").addEventListener("click", (e) => {
  const b = e.target.closest("[data-do]"); if (!b) return;
  const [a, x, y] = b.dataset.do.split(/[-~]/), v = b.dataset.v, ids = popIds.filter((i) => obj(i)), kind = b.dataset.do.split("~")[1], spot = popAt;
  const redo = ["ctr", "boost", "dmg", "mark", "life", "poison", "cmd"].includes(a) && again; lasting = $("#last")?.checked ?? lasting;
  if (!redo) closePop();
  const acts = {
    to: () => (v === "top" || v === "bottom" ? move(ids, "library", { at: v }) : move(ids, v, { seat: ME })),
    drop: () => move(ids, "library", { at: v }),
    attack: () => attack(ids, +v),
    ctr: () => count(ids, kind, +v), boost: () => set(ids, `gave ${names(ids)} ${v > 0 ? "+" : "−"}1 ${+x ? "toughness" : "power"} this turn`, (o) => { o.boost[x] += +v; }),
    dmg: () => (v > 0 || obj(ids[0]).dmg) && set(ids, `${v > 0 ? "marked 1 damage on" : "took 1 damage off"} ${names(ids)}`, (o) => { o.dmg = Math.max(0, o.dmg + +v); }),
    mark: () => { const off = obj(ids[0]).marks.some((m) => m.n === v), turn = !lasting; set(ids, off ? `took ${v} off ${names(ids)}` : `gave ${names(ids)} ${v}${turn ? " this turn" : ""}`, (o) => { o.marks = o.marks.filter((m) => m.n !== v); if (!off) o.marks.push({ n: v, turn }); }); },
    show: () => { did("show", `You showed ${names(ids)} to ${v === "all" ? "everyone" : who(+v)}`, () => {}); say(`Shown to ${v === "all" ? "everyone" : who(+v)}`); },
    look: () => look(+v),
    lib: () => ({ draw: () => drawCards(ME), draw7: () => drawCards(ME, 7), search: () => browse("Search your library", "library", ME, true), until, shuffle: () => shuffle(ME) })[v](),
    life: () => life(+x, +v), lifeby: () => life(+x, parseInt($("#by").value) || 0),
    poison: () => did("poison", `${who(+x)}: ${v > 0 ? "+" : ""}${v} poison`, (s) => { s.players[x].poison += +v; }),
    cmd: () => did("cmd", `${who(+x)}: ${v} damage from ${decks[y].commander}`, (s) => { s.players[x].cmd[y] = (s.players[x].cmd[y] ?? 0) + +v; s.players[x].life -= +v; }),
    out: () => did("out", `${who(+x)} ${t.s.players[x].out ? "is back in" : "is out of the game"}`, (s) => { s.players[x].out = !s.players[x].out; }),
    do: () => ({
      undo: () => undo(ids), tap: () => tap(ids), attack: () => startAttack(ids), write: () => { const note = $("#note").value, m = $("#pt").value.match(/^(-?\d+)\/(-?\d+)$/); set(ids, `changed ${names(ids)}`, (o) => { o.note = note; o.pt = m ? [m[1], m[2]] : null; }); },
      attach: () => aim("attach", ids, "Click what to attach it to."), block: () => aim("block", ids, "Click the attacker to block."), point: () => aim("point", ids, "Click what you mean."), flip: () => set(ids, `turned over ${names(ids)}`, (o) => { o.face = 1 - o.face; }), down: () => set(ids, `turned ${names(ids)} ${obj(ids[0]).down ? "face up" : "face down"}`, (o) => { o.down = !o.down; }),
      copy: () => did("copy", `You copied ${names(ids)}`, () => ids.forEach((i) => { const id = t.add(ME, "battlefield", obj(i).card, { note: "copy" }); t.s.objs[id].blank = obj(i).blank; })),
      control: () => { const to = obj(ids[0]).ctrl === ME ? rivals()[0] : ME; did("control", `${names(ids)} now belongs to ${who(to)}'s side`, () => ids.forEach((i) => { t.take(i); t.s.objs[i].ctrl = to; t.s.zones[to].battlefield.push(i); })); },
    })[v](),
  };
  acts[a](); if (redo) redo(spot);
});
const life = (seat, by) => by && did("life", `${who(seat)}: ${by > 0 ? "+" : ""}${by} life`, (s) => { s.players[seat].life += by; });

// ---- mouse and keys ----
addEventListener("pointerdown", () => { clicks++; tip(); }, true);
const clearOver = () => $$(".over").forEach((x) => x.classList.remove("over"));
function tip(e) {
  const b = $("#tip2"); if (!e) { b.hidden = true; b.of = null; return; } if (b.of === e) return; b.of = e;
  b.innerHTML = `<b>${esc(e.dataset.tip)}</b>${e.dataset.tip2 ? esc(e.dataset.tip2) : ""}`; b.hidden = false; const r = e.getBoundingClientRect();
  b.style.left = `${Math.max(8, Math.min(innerWidth - b.offsetWidth - 8, r.x + r.width / 2 - b.offsetWidth / 2))}px`; b.style.top = `${r.y - b.offsetHeight - 9 > 4 ? r.y - b.offsetHeight - 9 : r.bottom + 9}px`;
}
// What a dragged card can be dropped on, besides a place: an attacker to block, or a creature to equip.
function aims(id) {
  const o = obj(id), at = t.where(id); if (at.zone !== "battlefield") return [];
  if (isCreature(o)) return Object.values(t.s.objs).filter((x) => x.attack === ME && o.ctrl === ME).map((x) => x.id);
  return /Equipment|Aura|Fortification/.test(info(o).type) ? t.s.zones.flatMap((z) => z.battlefield).filter((i) => isCreature(obj(i)) && i !== o.on) : [];
}
const onto = (e, x, y) => { const c = document.elementFromPoint(x, y)?.closest(".tile.target"); return c && +c.dataset.ids.split(",").at(-1); };
function pointing(e) {
  const at = (q) => e.target.closest?.(q), card = at(".tile") ?? at(".sc"), pl = at(".pile"), fc = at(".face"), li = (c, x) => `<li class="${c}">${esc(x)}</li>`;
  const hint = at("[data-tip]"); tip(hint); if (card?.dataset.ids && (hint || (sel.size && !aiming && card.dataset.ids.split(",").some((i) => sel.has(+i) || fan.has(+i))))) { unpeek(); hover = +card.dataset.ids.split(",").at(-1); return; }
  if (card?.dataset.ids) return wantPeek(+card.dataset.ids.split(",").at(-1), card);
  if (pl && !pl.dataset.pile.startsWith("library")) {
    const [z, s] = pl.dataset.pile.split(":"), l = t.s.zones[s][z]; if (!l.length) return unpeek();
    return wantPeek(l.at(-1), pl, l.length > 1 ? li("h", `${l.length} cards, newest first`) + l.toReversed().slice(0, 10).map((i) => li("", nameOf(obj(i)))).join("") : "");
  }
  if (fc) {
    const s = +fc.dataset.face, p = t.s.players[s], c = Object.values(t.s.objs).find((o) => o.owner === s && o.card === decks[s].commander);
    if (c) return wantPeek(c.id, fc, li("h", `${who(s)}: ${p.life} life`) + Object.entries(p.cmd).filter(([, n]) => n).map(([k, n]) => li("r", `${n} of 21 from ${decks[k].commander}`)).join("") + (p.poison ? li("r", `${p.poison} of 10 poison`) : "") + li("", `Commander tax ${p.tax}`) + li("", "Click for more"));
  }
  if (hover !== null || shown !== null) unpeek();
}
addEventListener("pointermove", (e) => {
  mouse = [e.clientX, e.clientY]; if (aiming) arrows();
  const at = (q) => e.target.closest?.(q);
  if (!held?.going && $("#pop").hidden && !dlg.open) pointing(e);
  const ln = at("[data-line]"); if (ln || $(".lit")) { $$(".lit").forEach((x) => x.classList.remove("lit")); if (ln) t.log[ln.dataset.line]?.changed?.forEach((i) => elOf(i)?.classList.add("lit")); }
  if (!held) return;
  if (!held.going && Math.hypot(e.clientX - held.x, e.clientY - held.y) < 6) return;
  held.going = true;
  if (held.ids) {
    if (!held.ghost) { unpeek(); tip(); document.body.classList.add("dragging"); held.el.style.opacity = 0.25; aims(held.ids[0]).forEach((i) => elOf(i)?.classList.add("target")); }
    const look = e.clientY > innerHeight - PEEK ? "hand" : "tile";
    if (held.look !== look) {
      held.look = look; held.ghost?.remove(); const o = obj(held.ids[0]), w = look === "tile" ? held.w0 || [...seen.values()].find((p) => p.seat === ME)?.w || 130 : 134, h = look === "tile" ? w / WIDE : 187; held.w = w; held.h = h; if (!held.w0) held.grab = [0, 0];
      document.body.insertAdjacentHTML("beforeend", look === "tile" ? tile(held.one && !held.alone ? held.all : held.ids, o, { x: 0, y: 0, w, h, commander: face, cls: "ghost" }) : `<div class="hc ghost" style="--hw:134px;background-image:url('${esc(fullOf(o) ?? "")}')"></div>`);
      held.ghost = document.body.lastElementChild; held.ghost.removeAttribute("data-ids");
    }
    held.ghost.style.left = `${e.clientX - held.grab[0] - held.w / 2}px`; held.ghost.style.top = `${e.clientY - held.grab[1] - held.h / 2}px`;
    clearOver(); const un = document.elementFromPoint(e.clientX, e.clientY); (un?.closest(".target") ?? un?.closest("[data-drop]"))?.classList.add("over");
  } else {
    const b = $("#box"), l = Math.min(held.x, e.clientX), y = Math.min(held.y, e.clientY); b.hidden = false;
    Object.assign(b.style, { left: `${l}px`, top: `${y}px`, width: `${Math.abs(e.clientX - held.x)}px`, height: `${Math.abs(e.clientY - held.y)}px` });
  }
});
$("#table").addEventListener("pointerdown", (e) => {
  if (e.button || e.target.closest("button,.pile,.line")) return; closePop();
  tip(); const el = e.target.closest(".tile,.sc") ?? e.target.closest(".slot")?.firstElementChild;
  if (el) { const ids = el.dataset.ids.split(",").map(Number), use = ids.some((i) => sel.has(i)) ? [...sel] : [ids.at(-1)], r = el.getBoundingClientRect(); held = { el, ids: use, all: ids, alone: e.altKey, one: !ids.some((i) => sel.has(i)), grab: [e.clientX - r.x - r.width / 2, e.clientY - r.y - r.height / 2], w0: el.matches(".tile") ? el.offsetWidth : 0, x: e.clientX, y: e.clientY, shift: e.shiftKey, add: e.metaKey || e.ctrlKey }; }
  else if (e.target.closest(".field")) held = { x: e.clientX, y: e.clientY };
});
addEventListener("pointerup", (e) => {
  const h = held, target = h?.going && h.ids ? onto(e, e.clientX, e.clientY) : null; held = null;
  // Look before the menu comes back, or it catches the card.
  h?.ghost?.remove(); const under = h?.going && document.elementFromPoint(e.clientX, e.clientY)?.closest("[data-drop]");
  $$(".target").forEach((x) => x.classList.remove("target")); document.body.classList.remove("dragging"); clearOver(); if (!h) return;
  if (h.el) h.el.style.opacity = "";
  if (h.going && !h.ids) {
    const b = $("#box").getBoundingClientRect(); $("#box").hidden = true;
    menuOf = null; fan.clear(); sel = new Set($$(".field .tile").filter((c) => { const r = c.getBoundingClientRect(); return r.left < b.right && r.right > b.left && r.top < b.bottom && r.bottom > b.top; }).flatMap((c) => c.dataset.ids.split(",").map(Number)));
    return draw();
  }
  if (h.going) {
    const spot = under; if (!spot) return draw();
    dropped = { ids: new Set(h.ids), at: [e.clientX - h.grab[0], e.clientY - h.grab[1]], w: h.w, rot: h.w0 && obj(h.ids[0]).tapped ? 9 : 0 };
    const [zone, seat] = spot.dataset.drop.split(":"), from = t.where(h.ids[0]);
    if (target) return isCreature(obj(h.ids[0])) ? block(h.ids.filter((i) => isCreature(obj(i))), target) : did("attach", `You attached ${names(h.ids)} to ${nameOf(obj(target))}`, (s) => h.ids.forEach((i) => { s.objs[i].on = target; s.objs[i].pin = null; }));
    if (zone === from.zone && +seat === from.seat) {
      if (zone !== "battlefield") return draw();
      if (obj(h.ids[0]).block !== null) return did("set", `You took ${names(h.ids)} out of the block`, (s) => h.ids.forEach((i) => { s.objs[i].block = null; }));
      if (obj(h.ids[0]).on !== null) return did("attach", `You took ${names(h.ids)} off ${nameOf(obj(obj(h.ids[0]).on))}`, (s) => h.ids.forEach((i) => { s.objs[i].on = null; }));
      const r = spot.getBoundingClientRect(), ids = h.one && !h.alone ? h.all : h.ids; dropped.ids = new Set(ids); dropped.by = [e.clientX - h.x, e.clientY - h.y];
      return slide(ids, (e.clientX - h.x) / r.width, (e.clientY - h.y) / r.height, +seat, h.all.at(-1));
    }
    if (zone === "library") { draw(); return openPop(`<h4>Into the library</h4><div class="row">${btns("drop", [["top", "Top"], ["bottom", "Bottom"]])}</div>`, h.ids); }
    const r = spot.getBoundingClientRect(), pin = zone === "battlefield" && arranged(+seat) ? [(e.clientX - h.grab[0] - r.x) / r.width, (e.clientY - h.grab[1] - r.y) / r.height, ++topmost] : undefined;
    if (zone === "battlefield" && +seat === ME && h.ids.length === 1 && ["command", "hand"].includes(from.zone)) return cast(h.ids[0], ME, pin);
    return move(h.ids, zone, { seat: +seat, pin });
  }
  if (!h.ids) { if (aiming) { aiming = null; return draw(); } if (sel.size || fan.size) { shut(); draw(); } return; }
  const id = h.ids[0], at = t.where(id);
  if (aiming) return hit(h.all.at(-1));
  if (at.zone === "stack") return;
  const one = h.all.at(-1);
  if (h.add && at.zone === "battlefield") { const on = sel.has(one); if (h.all.length > 1) fan = new Set(h.all); [...sel].filter((i) => !obj(i) || t.where(i).zone !== "battlefield").forEach((i) => sel.delete(i)); on && h.all.length === 1 ? sel.delete(one) : sel.add(one); menuOf = one; unpeek(); return draw(); }
  if (h.shift && at.zone === "battlefield" && at.seat === ME) return tap(sel.size > 1 && sel.has(one) ? [...sel] : [one]);
  const open = sel.size === 1 && h.all.some((i) => sel.has(i)); if (open) fan.clear(); else if (h.all.length > 1) fan = new Set(at.zone === "battlefield" ? h.all : []); else if (!fan.has(one)) fan.clear(); sel = new Set(open ? [] : [one]); menuOf = one; unpeek();
  if (at.zone === "hand") { const r = h.el.getBoundingClientRect(); handSpot = [r.x, r.y, r.width, r.height]; }
  draw();
});
$("#table").addEventListener("dblclick", (e) => { const el = e.target.closest(".slot")?.firstElementChild; if (el && !aiming) cast(+el.dataset.ids); const f = e.target.closest("#opps .field"); if (f && !e.target.closest(".tile") && seats > 2) { const i = +f.dataset.drop.split(":")[1]; big = big === i ? 0 : i; draw(); } });
$("#table").addEventListener("contextmenu", (e) => {
  e.preventDefault(); tip(); const pl = e.target.closest(".pile"), el = e.target.closest(".tile,.sc") ?? e.target.closest(".slot")?.firstElementChild;
  if (pl) { unpeek(); const [z, s] = pl.dataset.pile.split(":"), top = t.s.zones[s][z].at(-1); return z === "library" || !top ? pileMenu(z, +s) : cardMenu([top], mouse); }
  if (!el) return; unpeek();
  const ids = el.dataset.ids.split(",").map(Number); cardMenu(ids.every((i) => sel.has(i)) ? [...sel] : [ids.at(-1)], mouse);
});
document.addEventListener("click", (e) => {
  const d = (k) => e.target.closest(`[data-${k}]`)?.dataset[k]; let v; if (!e.target.isConnected || dlg.contains(e.target) || $("#pop").contains(e.target)) return;
  if (e.target.closest("[data-tidy]")) return tidy();
  if (e.target.closest("[data-stand]")) return stand();
  if ((v = d("seats"))) return start(+v);
  if ((v = d("tab"))) { tab = tab === v ? null : v; return drawSide(); }
  if ((v = d("back"))) return putBack(t.log[v]);
  if ((v = d("resolve"))) return move([+v], "graveyard", { say: `finished ${nameOf(obj(+v))}`, kind: "resolve" });
  if ((v = d("pointer"))) return aim("point", [+v], "Click what you mean.");
  if (e.target.closest("[data-all]")) { sel = new Set([...fan].filter(obj)); return draw(); }
  if ((v = d("play"))) { shut(); return cast(+v); }
  // Choosing from the menu closes it, except for counters, which often go on several at a time.
  if ((v = d("key"))) { const inBar = e.target.closest("#bar"); KEYS[v](); if (inBar && !["+", "a", "Escape"].includes(v)) { shut(); draw(); } return; }
  if (e.target.closest("[data-undo]")) { const ids = [...sel].filter(obj); undo(ids); shut(); return draw(); }
  if (e.target.closest("[data-low]")) return move([...sel].filter(obj), "library", { at: "bottom" });
  if (e.target.closest("[data-more]")) { const ids = [...sel], r = $("#bar").getBoundingClientRect(); shut(); draw(); return cardMenu(ids, [r.x, r.y]); }
  if ((v = d("quick"))) { const [s, n] = v.split(":"); return life(+s, +n); }
  if ((v = d("face"))) { unpeek(); return aiming ? hit(undefined, +v) : lifeMenu(+v, mouse); }
  if ((v = d("zoom"))) { big = big === +v ? 0 : +v; return draw(); }
  if ((v = d("pile"))) { unpeek(); const [z, s] = v.split(":"); return z === "command" && +s === ME && t.s.zones[ME].command.length ? cast(t.s.zones[ME].command.at(-1)) : pileMenu(z, +s); }
  if (!e.target.closest("#table")) closePop();
});
$("#late").onclick = (e) => { start(seats, !late); e.target.classList.toggle("on", late); e.target.setAttribute("aria-pressed", late); };
$("#restart").onclick = () => start(seats);
$("#sound").onclick = (e) => { audio = audio ? null : new AudioContext(); e.target.textContent = audio ? "Sound on" : "Sound off"; e.target.setAttribute("aria-pressed", !!audio); sound("gain"); };
const chosen = () => { const s = [...sel].filter(obj); return s.length ? s : hover !== null && obj(hover) && t.where(hover).zone === "battlefield" ? [hover] : []; };
const onSel = (f) => () => { const c = chosen(); c.length ? f(c) : say("Point at a card, or select some."); };
const KEYS = {
  d: () => drawCards(ME), u: () => untap(ME), k: tokenDlg, l: () => look(2), a: () => startAttack(chosen()), p: onSel((c) => aim("point", c.slice(0, 1), "Click what you mean.")),
  n: () => (t.s.active === ME ? nextTurn() : say(`It is ${who(t.s.active)}'s turn.`)),
  t: onSel((c) => (c = c.filter((i) => t.where(i).zone === "battlefield")).length && tap(c)), g: onSel((c) => move(c, "graveyard")), e: onSel((c) => move(c, "exile")), h: onSel((c) => move(c, "hand")),
  "+": onSel((c) => count(c, "+1/+1", 1)), "-": onSel((c) => count(c, "+1/+1", -1)),
  z: () => { const s = [...sel].filter(obj); if (s.length) return undo(s); const l = t.log.findLast((x) => !x.undone && x.kind !== "back"); l ? putBack(l) : say("Nothing to undo."); },
  y: () => arranged(ME) && tidy(),
  b: onSel((c) => aim("block", c, "Click the attacker to block.")),
  ...Object.fromEntries([1, 2, 3].map((i) => [i, () => { if (seats > 2 && i < seats) { big = big === i ? 0 : i; draw(); } }])),
  Escape: () => { if ($("#pop").hidden && !aiming && !sel.size) big = 0; closePop(); aiming = null; shut(); draw(); },
};
addEventListener("keydown", (e) => {
  if (e.target.matches("input") || dlg.open || e.metaKey || e.ctrlKey || e.altKey) return;
  const k = e.key === "=" ? "+" : e.key.length === 1 ? e.key.toLowerCase() : e.key; if (!KEYS[k]) return;
  clicks++; e.preventDefault(); KEYS[k]();
});
addEventListener("resize", () => { tableW = handWide = 0; draw(); });
start(2);
window.mock = { get t() { return t; } };
