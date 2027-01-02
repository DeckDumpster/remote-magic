// Where each card of one board is drawn. A board has no zones: cards group by kind and use all the
// free space, until one has a position, and from then each stays where it was put.
import { tile } from "./tile.js";

const WIDE = 1.12, SMALL = 0.76; // a card's shape, and how big lands and the like are beside creatures
const sizes = new Map(); // the card size each arranged board was last drawn at
// Where each card of a seat's board was last drawn, by seat and id: its middle as fractions of the
// board the way its own player sees it, and for one in a spread pile also where it is spread to.
export const spots = new Map();

// Lands of one name and identical tokens share one place. A face-down card never piles.
const pilable = (c) => (c.token || c.land) && !c.down && !c.worn.length && !c.blocking && !c.blocked;
const likeness = (c) => JSON.stringify([c.at, c.name, c.token && c.art, c.owner, c.tapped, c.counters, c.damage, c.boost, c.markKeys, c.typeKeys, c.note, c.base, c.target, c.token]);

// This seat's cards on the battlefield as [key, html]. `mine` is the board of the one looking: every
// other is turned to face them, so that its front row is nearest the middle.
// `left` is where the board stands on the screen, and `where` gathers the middle of each attacker.
export function field(seat, cards, W, H, { mine, portraits, names, sel, fan, where, left }) {
  const K = Math.min(1.35, innerHeight / 800), out = [], groups = [];
  const seen = new Map(), at = (c) => JSON.stringify(c.at);
  const owners = (px, py) => (mine ? [px / W, py / H] : [1 - px / W, 1 - py / H]);
  spots.set(seat, seen);
  for (const c of cards) {
    // A spread pile holds all that share its place, whatever has happened to each.
    const g = pilable(c) && groups.find((x) => pilable(x[0]) && at(x[0]) === at(c) && fan.has(x[0].id) === fan.has(c.id) && (fan.has(c.id) || likeness(x[0]) === likeness(c)));
    if (g) g.push(c);
    else groups.push([c]);
  }
  const big = (g) => g[0].creature;
  const peek = (n) => Math.min(0.13, 0.3 / (n || 1)), units = (g) => 1 + peek(g[0].worn.length) * g[0].worn.length;
  const front = groups.filter(big), lands = groups.filter((g) => g[0].land && !big(g)), rest = groups.filter((g) => !big(g) && !g[0].land);
  // The sides are kept clear for what stands there: your portrait, the piles and the turn.
  const [fl, fr] = mine ? [130, 140] : [W >= 1000 ? 140 : 10, 10], [bl, br] = mine || W >= 1000 ? [150, 262] : [10, 10], FW = W - fl - fr, BW = W - bl - br;
  // Rows of one kind, as even as they can be.
  const rows = (gs, w, room) => {
    if (!gs.length) return [];
    const gap = w * 0.1, wide = (r) => r.reduce((m, g) => m + units(g) * w + gap, -gap);
    for (let n = Math.max(1, Math.ceil(wide(gs) / room)); ; n++) {
      const per = Math.ceil(gs.length / n), l = Array.from({ length: Math.ceil(gs.length / per) }, (_, k) => gs.slice(k * per, (k + 1) * per));
      if (per === 1 || l.every((r) => wide(r) <= room)) return l;
    }
  };
  // The biggest cards that fit: as many rows as it takes, and no empty space while cards are cramped.
  const plan = (w) => {
    const s = w * SMALL, a = rows(front, w, FW), sum = (gs) => gs.reduce((n, g) => n + units(g) * s + s * 0.1, 0), side = sum(lands) + sum(rest) + s * 0.35 <= BW;
    const b = side ? [[...lands, ...(lands.length && rest.length ? [null] : []), ...rest]].filter((r) => r.length) : [...rows(lands, s, BW), ...rows(rest, s, BW)], gap = w * 0.17;
    return { w, s, a, b, gap, tall: a.length * (w / WIDE + gap) + b.length * (s / WIDE + gap) + 16 };
  };
  let p = plan(Math.min(168 * K, W / 3));
  while (p.tall > H && p.w > 36) p = plan(p.w - 2);
  const arranged = cards.some((c) => c.at);
  // Cards keep their size on a board arranged by hand, until the board itself changes size.
  const was = sizes.get(seat);
  if (arranged && was?.W === W && was.H === H) p = plan(was.w);
  sizes.set(seat, { W, H, w: p.w });

  const show = (ids, c, place) => out.push([ids.join(), tile(ids, c, { ...place, portraits, names, sel })]);
  const put = (g, cx, cy, w) => {
    const c = g[0], h = w / WIDE, step = (c.attacking ? 14 : c.blocking ? 20 : 0) * (mine ? -1 : 1);
    const x = Math.max(4, Math.min(W - w - 4, cx - w / 2)), y = Math.max(2, Math.min(H - h - 2, cy - h / 2));
    const [sx, sy] = owners(x + w / 2, y + h / 2);
    for (const i of g) seen.set(i.id, { x: sx, y: sy, w });
    if (g.length > 1 && fan.has(c.id)) {
      const [lo, hi] = mine ? [130, W - 140] : [6, W - 6], by = Math.min(w * 0.52, (hi - lo - w) / (g.length - 1));
      const wide = w + by * (g.length - 1), x0 = Math.max(lo, Math.min(hi - wide, cx - wide / 2));
      g.forEach((i, n) => {
        const [fx, fy] = owners(x0 + n * by + w / 2, y + h / 2);
        Object.assign(seen.get(i.id), { fx, fy });
        show([i.id], i, { x: x0 + n * by, y, w, z: 20 + n, cls: "fanned" });
        if (i.attacking) where.set(i.id, left + x0 + n * by + w / 2);
      });
      return;
    }
    show(g.map((i) => i.id), c, { x, y: y + step, w, z: 4 });
    for (const i of g) if (i.attacking) where.set(i.id, left + x + w / 2);
    // Attached cards lie behind their host, peeking out at the upper right.
    c.worn.forEach((worn, n, all) => {
      const d = (n + 1) * peek(all.length), up = Math.max(d * h * 1.35, 15 * (n + 1));
      show([worn.id], worn, { x: x + d * w, y: y + step - up, w, z: 3 - n, cls: "worn", lean: c.tapped ? [d * w, up] : null });
    });
  };
  const width = (g) => (big(g) ? p.w : p.s), kind = (g) => (big(g) ? 0 : g[0].land ? 1 : 2);
  const foes = groups.filter((g) => where.has(g[0].blocks)), to = (g) => where.get(g[0].blocks) - left;
  // Beside its attacker's column, next to anyone else blocking the same one.
  const meet = (g) => {
    const same = foes.filter((f) => f[0].blocks === g[0].blocks), n = same.indexOf(g) - (same.length - 1) / 2;
    const y = 30 + p.w / WIDE / 2;
    put(g, to(g) + n * p.w * 1.06, mine ? y : H - y, p.w);
  };

  if (arranged) {
    // Positions are as the board's own player sees it.
    const spot = ([x, y]) => (mine ? [x * W, y * H] : [(1 - x) * W, (1 - y) * H]);
    const taken = groups.filter((g) => g[0].at).map((g) => [g, ...spot(g[0].at)]);
    // The table places every card but an attached one, so one attached to a player finds its own,
    // as does one just played, before the table has heard where. As `free` in the table does.
    for (const g of groups.filter((g) => !g[0].at)) {
      const w = width(g), h = w / WIDE, twin = pilable(g[0]) && taken.find(([q]) => pilable(q[0]) && likeness({ ...q[0], at: null }) === likeness(g[0]));
      if (twin) {
        taken.push([g, twin[1], twin[2]]);
        continue;
      }
      const kin = taken.filter(([q]) => kind(q) === kind(g)), back = mine ? H - h : h;
      const goal = kin.length ? [Math.max(...kin.map((q) => q[1])) + w * 1.1, kin.at(-1)[2]] : [[W / 2, H - back], [W * 0.3, back], [W * 0.65, back]][kind(g)];
      let best = [Infinity, ...goal];
      for (let x = w / 2 + 6; x < W - w / 2 - 6; x += w / 4)
        for (let y = h / 2 + 4; y < H - h / 2 - 4; y += h / 4) {
          const over = taken.reduce((n, [q, qx, qy]) => n + Math.max(0, (w + width(q)) / 2 + 4 - Math.abs(x - qx)) * Math.max(0, (h + width(q) / WIDE) / 2 + 4 - Math.abs(y - qy)), 0);
          // Clear of the portrait, the piles and the turn, which stand over your own board.
          const covered = mine && ((y > H - 110 && (x < 140 + w / 2 || x > W - 250 - w / 2)) || x > W - 132 - w / 2);
          const cost = over * 4 + (covered ? w * h : 0) + Math.hypot(x - goal[0], (y - goal[1]) * 1.5);
          if (cost < best[0]) best = [cost, x, y];
        }
      taken.push([g, best[1], best[2]]);
    }
    // Tapping part of a pile slides that part half out, until it is the same as the rest again.
    const shared = new Map();
    for (const [g, x, y] of taken) {
      if (foes.includes(g)) continue;
      const k = JSON.stringify(g[0].at ?? g[0].id), n = shared.get(k) ?? 0;
      shared.set(k, n + 1);
      put(g, x + n * width(g) * 0.45, y + n * 10, width(g));
    }
    foes.forEach(meet);
    return out;
  }

  const spare = Math.max(0, H - p.tall), fh = p.w / WIDE, sh = p.s / WIDE;
  // Where a row `total` wide starts: in the middle of the board, moved aside only as far as what
  // stands at the sides of its `room` makes it.
  const ends = (total, x0, room) => [x0, x0 + room - total].sort((a, b) => a - b);
  const starts = (total, x0, room) => {
    const [low, high] = ends(total, x0, room);
    return Math.max(low, Math.min(high, (W - total) / 2));
  };
  const line = (gs, w, cy, x0, room) => {
    const gap = w * 0.1, wide = (g) => (g ? units(g) * w : w * 0.25), total = gs.reduce((n, g) => n + wide(g) + gap, -gap);
    const [low, high] = ends(total, x0, room), start = starts(total, x0, room);
    let x = start;
    const xs = gs.map((g) => {
      const middle = x + w / 2;
      x += wide(g) + gap;
      return middle;
    });
    // A row with blockers shifts towards their attackers, as far as it has room.
    const met = gs.filter((g) => foes.includes(g));
    const off = met.length ? met.reduce((n, g) => n + to(g) - xs[gs.indexOf(g)], 0) / met.length : 0;
    const shift = Math.max(low - start, Math.min(high - start, off));
    gs.forEach((g, n) => g && put(g, xs[n] + shift, cy, w));
  };
  const edge = (v) => (mine ? v : H - v); // measured from the middle of the table
  // Blockers stand in the front row, each in the free place nearest its attacker.
  if (foes.length && p.a.length) {
    const len = p.a[0].length, free = front.filter((g) => !foes.includes(g));
    const head = [...foes.slice(0, len), ...free.splice(0, Math.max(0, len - foes.length))];
    const step = p.w * 1.1, first = starts(head.length * step, fl, FW) + step / 2;
    const places = head.map((_, n) => first + n * step), order = Array(head.length);
    const met = head.filter((g) => foes.includes(g)).sort((a, b) => to(a) - to(b));
    for (const g of met) {
      const [nearest] = places.map((_, n) => n).filter((n) => !order[n]).sort((a, b) => Math.abs(places[a] - to(g)) - Math.abs(places[b] - to(g)));
      order[nearest] = g;
    }
    for (const g of head.filter((g) => !met.includes(g))) order[order.findIndex((x) => !x)] = g;
    const rest = [...foes.slice(len), ...free], per = p.a[1]?.length ?? 1;
    p.a = [order];
    // A blocker that is not a creature stands there too, and not in its own row as well.
    p.b = p.b.map((r) => r.filter((g) => !foes.includes(g)));
    while (rest.length) p.a.push(rest.splice(0, per));
  }
  p.a.forEach((r, n) => line(r, p.w, edge(Math.min(20 + spare * 0.3, 60) + p.gap * 0.5 + fh / 2 + n * (fh + p.gap)), fl, FW));
  p.b.forEach((r, n) => line(r, p.s, edge(H - 10 - Math.min(spare * 0.15, 16) - sh / 2 - n * (sh + p.gap)), bl, BW));
  return out;
}
