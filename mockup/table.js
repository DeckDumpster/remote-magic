// The table: what is where, and how to put any action back. It knows no rules and no page.
export const ZONES = ["library", "hand", "battlefield", "graveyard", "exile", "command"];
const PROPS = ["tapped", "ctrl", "marks", "note", "pt", "on", "down", "face", "attack", "pin", "boost", "fresh", "block"];
const NUMS = ["dmg"];
// A counter that reaches nothing is gone, so a card with none looks the same however it got there.
export const bump = (c, k, d) => { c[k] = (c[k] ?? 0) + d; if (!c[k]) delete c[k]; };
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

export class Table {
  constructor(players) {
    this.s = { objs: {}, zones: players.map(() => Object.fromEntries(ZONES.map((z) => [z, []]))), stack: [], turn: 1, active: 0,
      players: players.map((name) => ({ name, life: 40, poison: 0, cmd: {}, tax: 0, out: false, shuffles: 0 })) };
    this.log = []; this.next = 1;
  }
  add(seat, zone, card, more = {}) {
    const id = this.next++;
    this.s.objs[id] = { id, card, owner: seat, ctrl: seat, tapped: false, ctr: {}, dmg: 0, boost: [0, 0], marks: [], note: "", pt: null, on: null, down: false, face: 0, attack: null, pin: null, fresh: false, block: null, token: false, ...more };
    this.list(this.s, zone, more.ctrl ?? seat).push(id);
    return id;
  }
  list(s, zone, seat) { return zone === "stack" ? s.stack : s.zones[seat][zone]; }
  where(id, s = this.s) {
    if (s.stack.includes(id)) return { zone: "stack", seat: s.objs[id].ctrl };
    for (let seat = 0; seat < s.zones.length; seat++) for (const zone of ZONES) if (s.zones[seat][zone].includes(id)) return { zone, seat };
    return null;
  }
  // Everything that happens goes through here, so everything can be put back.
  act(kind, text, change) {
    const before = structuredClone(this.s);
    change(this.s);
    const line = { seq: this.log.length, kind, text, before, after: structuredClone(this.s), undone: false };
    this.log.push(line);
    return line;
  }
  take(id) {
    const at = this.where(id);
    if (at) { const l = this.list(this.s, at.zone, at.seat); l.splice(l.indexOf(id), 1); }
    return at;
  }
  // A card goes to its owner's zone whoever had it; only the battlefield and the stack keep a controller.
  place(id, zone, { seat, at = "top", tapped = false } = {}) {
    const o = this.s.objs[id], from = this.take(id);
    if (from.zone !== zone) Object.assign(o, { tapped, ctr: {}, dmg: 0, boost: [0, 0], marks: [], note: "", pt: null, on: null, down: false, attack: null, pin: null, block: null, fresh: zone === "battlefield" });
    if (from.zone === "battlefield" && zone !== "battlefield") {
      for (const other of Object.values(this.s.objs)) { if (other.on === id) other.on = null; if (other.block === id) other.block = null; }
      if (o.token) { delete this.s.objs[id]; return; }
    }
    const shared = zone === "battlefield" || zone === "stack";
    o.ctrl = shared ? seat ?? o.ctrl : o.owner;
    if (!shared) o.face = 0;
    const l = this.list(this.s, zone, o.ctrl);
    l.splice(at === "top" ? l.length : at === "bottom" ? 0 : at, 0, id);
  }
  shuffle(seat, random = Math.random) {
    const l = this.s.zones[seat].library;
    for (let i = l.length - 1; i > 0; i--) { const j = Math.floor(random() * (i + 1)); [l[i], l[j]] = [l[j], l[i]]; }
    this.s.players[seat].shuffles++;
  }
  // Makes the opposite of one line, or of its part in the cards `only`, leaving alone what happened since.
  // Returns why not, if it cannot; with `dry` it only answers that.
  putBack(line, nameOf, { only = null, dry = false } = {}) {
    const { before: b, after: a } = line, s = this.s, moved = [], changed = [];
    if (b.players.some((p, i) => p.shuffles !== a.players[i].shuffles)) return "A shuffle can't be put back.";
    const ids = new Set([...Object.keys(b.objs), ...Object.keys(a.objs)].map(Number));
    for (const id of ids) {
      if (only && !only.has(id)) continue;
      const was = b.objs[id] && this.where(id, b), is = a.objs[id] && this.where(id, a);
      const reorder = was && is && same(was, is) && line.touched?.includes(id);
      if (!same(was, is) || reorder) {
        const now = s.objs[id] ? this.where(id) : undefined;
        if (!same(now, is)) return `${nameOf(a.objs[id] ?? b.objs[id])} has moved again since.`;
        for (const w of [was, is]) if (w?.zone === "library" && s.players[w.seat].shuffles !== a.players[w.seat].shuffles) return "That library has been shuffled since.";
        moved.push({ id, was });
      } else if (was && !same(b.objs[id], a.objs[id])) {
        if (!s.objs[id]) return `${nameOf(a.objs[id])} is gone.`;
        for (const p of PROPS) if (!same(b.objs[id][p], a.objs[id][p])) {
          if (!same(s.objs[id][p], a.objs[id][p])) { if (line.kind === "turn") continue; return `${nameOf(a.objs[id])} has changed again since.`; }
          changed.push(() => { s.objs[id][p] = structuredClone(b.objs[id][p]); });
        }
        for (const p of NUMS) { const d = b.objs[id][p] - a.objs[id][p]; if (d) changed.push(() => { s.objs[id][p] += d; }); }
        const B = b.objs[id].ctr, A = a.objs[id].ctr;
        for (const k of new Set([...Object.keys(B), ...Object.keys(A)])) { const d = (B[k] ?? 0) - (A[k] ?? 0); if (d) changed.push(() => bump(s.objs[id].ctr, k, d)); }
      }
    }
    if (!only) b.players.forEach((p, i) => {
      const q = a.players[i], now = s.players[i];
      for (const k of ["life", "poison", "tax"]) if (p[k] !== q[k]) changed.push(() => { now[k] += p[k] - q[k]; });
      for (const k of new Set([...Object.keys(p.cmd), ...Object.keys(q.cmd)])) { const d = (p.cmd[k] ?? 0) - (q.cmd[k] ?? 0); if (d) changed.push(() => { now.cmd[k] = (now.cmd[k] ?? 0) + d; }); }
      if (p.out !== q.out) changed.push(() => { now.out = p.out; });
    });
    if (!only && (b.turn !== a.turn || b.active !== a.active)) {
      if (s.turn !== a.turn || s.active !== a.active) return "Put back the later turns first.";
      changed.push(() => { s.turn = b.turn; s.active = b.active; });
    }
    if (dry) return null;
    const back = this.act("back", `undid: ${line.text}${only ? ` (${[...only].map((id) => nameOf(b.objs[id] ?? a.objs[id])).join(", ")} only)` : ""}`, () => {
      for (const { id } of moved) if (s.objs[id]) this.take(id);
      // In the old order, so each card finds the one it used to lie on.
      const order = (m) => (m.was ? this.list(b, m.was.zone, m.was.seat).indexOf(m.id) : -1);
      const waiting = new Set(moved.map((m) => m.id));
      for (const { id, was } of moved.sort((x, y) => order(x) - order(y))) {
        waiting.delete(id);
        if (!was) { delete s.objs[id]; continue; }
        s.objs[id] = structuredClone(b.objs[id]);
        const old = this.list(b, was.zone, was.seat), now = this.list(s, was.zone, was.seat);
        let i = old.indexOf(id) - 1;
        while (i >= 0 && (waiting.has(old[i]) || !now.includes(old[i]))) i--;
        now.splice(i < 0 ? 0 : now.indexOf(old[i]) + 1, 0, id);
      }
      changed.forEach((f) => f());
    });
    back.touched = only ? [...only] : line.touched;
    if (only) line.part = new Set([...(line.part ?? []), ...only]); else line.undone = true;
    return null;
  }
}
