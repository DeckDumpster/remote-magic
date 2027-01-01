// Random play at two to four seats: putting a line back restores what it touched and disturbs nothing else.
import assert from "node:assert/strict";
import { bump, Table, ZONES } from "./table.js";

let seed = 7;
const rnd = () => ((seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff);
const pick = (l) => l[Math.floor(rnd() * l.length)];
const view = (s) => JSON.stringify({ ...s, players: s.players });
let backs = 0, late = 0, refused = 0;
for (let game = 0; game < 300; game++) {
  const t = new Table(Array.from({ length: 2 + (game % 3) }, (_, i) => `p${i}`));
  for (const seat of t.s.players.keys()) for (let i = 0; i < 12; i++) t.add(seat, "library", `c${seat}-${i}`);
  const step = () => {
    const all = Object.keys(t.s.objs).map(Number), id = pick(all), kind = rnd();
    if (kind < 0.7) { const zone = pick(ZONES); const l = t.act("move", "m", () => t.place(id, zone, { seat: Math.floor(rnd() * t.s.players.length), at: pick(["top", "bottom"]) })); l.touched = [id]; return l; }
    if (kind < 0.85) return t.act("tap", "t", (s) => { s.objs[id].tapped = !s.objs[id].tapped; bump(s.objs[id].ctr, pick(["+1/+1", "charge"]), pick([1, 2, -1])); s.objs[id].dmg += 1; });
    if (kind < 0.93) { const a = pick(all); return t.act("block", "b", (s) => { s.objs[id].block = a === id ? null : a; }); }
    return t.act("life", "l", (s) => { pick(s.players).life -= 3; });
  };
  for (let i = 0; i < 25; i++) {
    const was = view(t.s), line = step();
    assert.equal(t.putBack(line, (o) => o.card), null); // at once: exactly as before
    assert.ok(view(t.s) === was, `not restored: ${line.kind}`); backs++;
    const kept = step(), cards = Object.keys(t.s.objs).length;
    for (let j = 0; j < 3; j++) step();
    if (t.putBack(kept, (o) => o.card)) refused++; else late++;
    const held = [...t.s.stack, ...t.s.zones.flatMap((z) => ZONES.flatMap((n) => z[n]))];
    assert.equal(held.length, new Set(held).size); assert.equal(held.length, cards); // no card lost or doubled
  }
}
// Undo on one card of two leaves the other alone.
{
  const t = new Table(["a", "b"]), x = t.add(0, "battlefield", "x"), y = t.add(0, "battlefield", "y"), l = t.act("attack", "l", (s) => { for (const i of [x, y]) { s.objs[i].tapped = true; s.objs[i].attack = 1; } s.players[0].life -= 1; });
  assert.equal(t.putBack(l, String, { only: new Set([x]), dry: true }), null); assert.ok(t.s.objs[x].tapped);
  assert.equal(t.putBack(l, (o) => o.card, { only: new Set([x]) }), null);
  assert.deepEqual([t.s.objs[x].tapped, t.s.objs[x].attack, t.s.objs[y].tapped, t.s.objs[y].attack, t.s.players[0].life], [false, null, true, 1, 39]);
}
// The slip from the design: a card dropped on the bottom, then a draw, then the slip put back.
const t = new Table(["a", "b"]), ids = [1, 2, 3, 4].map((n) => t.add(0, "library", `c${n}`)), h = t.add(0, "hand", "slip");
const slip = t.act("move", "slip", () => t.place(h, "library", { at: "bottom" }));
t.act("draw", "draw", () => t.place(ids[3], "hand"));
assert.equal(t.putBack(slip, String), null);
assert.deepEqual(t.s.zones[0].library, ids.slice(0, 3)); assert.deepEqual([...t.s.zones[0].hand].sort(), [ids[3], h].sort());
console.log(`ok: ${backs} put back at once, ${late} after later moves, ${refused} refused`);
