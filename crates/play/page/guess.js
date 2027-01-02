// What an action does to the view, as far as this seat can tell before the server answers. Each is
// safe to do again: it says what should be, and passes over a card that has gone.

const put = (o, name, value) => {
  if (value === undefined) delete o.facts?.[name];
  else (o.facts ??= {})[name] = { value };
};
const pileOf = (view, zone, seat) => Object.values(view.objects).filter((o) => o.zone === zone && o.controller === seat);
const unseen = (view, zone, seat) => view.unseen.find((u) => u.zone === zone && u.owner === seat);
const count = (view, zone, seat) => pileOf(view, zone, seat).length + (unseen(view, zone, seat)?.count ?? 0);
function addUnseen(view, zone, seat, by) {
  const found = unseen(view, zone, seat);
  if (found) found.count += by;
  else view.unseen.push({ zone, owner: seat, count: by });
}
// Lifts a card out of its pile, which closes up.
function lift(view, o) {
  for (const other of pileOf(view, o.zone, o.controller)) if (other.place > o.place) other.place--;
}
// Makes a card its second spell, or itself again.
function turn(o, second) {
  if (second === Boolean(o.facts?.back_face)) return;
  const other = o.facts?.other_face?.value ?? o.facts?.pictures?.value?.second?.looks;
  if (!other) return;
  put(o, "other_face", o.looks);
  o.looks = other;
  put(o, "back_face", second || undefined);
}
const untie = (view, id) => {
  for (const o of Object.values(view.objects)) if (o.links) o.links = o.links.filter((l) => l.to?.object !== id);
};

// `to` is as the action has it; `spots` are where each card lands on an arranged board.
// A card put down face down says who put it there.
export const move = (ids, to, spots = []) => (view, now) => {
  ids.map(now).forEach((id, n) => {
    const o = view.objects[id];
    if (!o) return;
    const shared = to.zone === "battlefield" || to.zone === "stack", seat = shared ? to.seat : o.owner;
    const changed = o.zone !== to.zone;
    if (changed || o.controller !== seat) {
      lift(view, o);
      delete o.facts?.position;
      if (changed) {
        untie(view, id);
        if (o.kind === "ability" || (o.kind !== "card" && (o.zone === "battlefield" || to.zone !== "battlefield"))) return delete view.objects[id];
        turn(o, false);
        Object.assign(o, { tapped: false, damage: 0, counters: {}, links: [] });
        if (to.zone === "battlefield") put(o, "fresh", true);
      }
      if (to.zone === "library") {
        if (to.place === "bottom") for (const other of pileOf(view, "library", o.owner)) other.place++;
        delete view.objects[id];
        return addUnseen(view, "library", o.owner, 1);
      }
      // Out of the count while its new place is found.
      delete view.objects[id];
      o.place = to.place === "bottom" ? 0 : count(view, to.zone, seat);
      if (to.place === "bottom") for (const other of pileOf(view, to.zone, seat)) other.place++;
      Object.assign(o, { zone: to.zone, controller: seat });
      view.objects[id] = o;
    }
    if (spots[n]) put(o, "position", spots[n]);
    if (to.other) turn(o, true);
    if (to.face_down) put(o, "face_down", view.you);
  });
};

// Draws until `left` cards are in your library, each a back until the server says which it is.
export const draw = (left) => (view) => {
  const total = count(view, "library", view.you);
  let by = total - left;
  if (by <= 0) return;
  for (let place = total - 1; by > 0 && place >= 0; place--, by--) {
    const entry = Object.entries(view.objects).find(([, o]) => o.zone === "library" && o.owner === view.you && o.place === place);
    if (entry) {
      const [id, o] = entry;
      o.place = count(view, "hand", view.you);
      o.zone = "hand";
      o.controller = view.you;
      view.objects[id] = o;
    } else {
      const library = unseen(view, "library", view.you);
      if (library && library.count > 0) library.count--;
      addUnseen(view, "hand", view.you, 1);
    }
  }
};

export const send = (cards) => (view, now) => {
  const top = cards.toReversed().filter(([, d]) => d === "top");
  const rest = cards.filter(([, d]) => d !== "top");
  for (const [id, dest] of [...top, ...rest]) {
    const cur = now(id), o = view.objects[cur];
    if (!o || o.zone !== "library") continue;
    if (dest === "top" || dest === "bottom") {
      const total = count(view, "library", o.owner);
      lift(view, o);
      if (dest === "bottom") {
        for (const other of pileOf(view, "library", o.owner)) if (other !== o) other.place++;
        o.place = 0;
      } else o.place = Math.max(0, total - 1);
    } else move([cur], { seat: view.you, zone: dest, place: "top" })(view, now);
  }
};

export const shuffle = (seat) => (view) => {
  let gone = 0;
  for (const [id, o] of Object.entries(view.objects)) {
    if (o.zone === "library" && o.owner === seat) {
      delete view.objects[id];
      gone++;
    }
  }
  if (gone) addUnseen(view, "library", seat, gone);
};

const each = (ids, change) => (view, now) => ids.map(now).forEach((id, n) => view.objects[id] && change(view.objects[id], n, view));

export const tap = (ids, tapped) => each(ids, (o) => (o.tapped = tapped));

// `to` is what each card's counter comes to.
export const counter = (ids, name, to) =>
  each(ids, (o, n) => {
    o.counters = { ...o.counters, [name]: to[n] };
    if (!to[n]) delete o.counters[name];
  });

export const boost = (ids, to) => each(ids, (o, n) => put(o, "boost", to[n][0] || to[n][1] ? to[n] : undefined));

export const damage = (ids, to) => each(ids, (o, n) => (o.damage = to[n]));

// `lasts` is as the view has it, or null to take the marker off. One name in any capitals is one
// marker, which keeps the wording first given, as the table has it.
export const mark = (ids, name, lasts) =>
  each(ids, (o) => {
    const markers = { ...o.facts?.markers?.value };
    const had = Object.keys(markers).filter((given) => given.toLowerCase() === name.toLowerCase());
    for (const given of had) delete markers[given];
    if (lasts) markers[had[0] ?? name] = lasts;
    put(o, "markers", Object.keys(markers).length ? markers : undefined);
  });

// One name in any capitals is one type, as the table has it.
export const creatureType = (ids, name, on) =>
  each(ids, (o) => {
    const types = { ...o.facts?.creature_types?.value };
    if (on) types[name.toLowerCase()] ??= name;
    else delete types[name.toLowerCase()];
    put(o, "creature_types", Object.keys(types).length ? types : undefined);
  });

export const note = (ids, text) => each(ids, (o) => put(o, "note", text || undefined));

export const life = (seat, to) => (view) => (view.players[seat].life = to);

export const playerCounter = (seat, name, to) => (view) => {
  const counters = { ...view.players[seat].counters, [name]: to };
  if (!to) delete counters[name];
  view.players[seat].counters = counters;
};

const loose = (o) => (o.links = (o.links ?? []).filter((l) => l.name !== "attached_to"));

export const attach = (ids, host) => (view, now) =>
  each(ids, (o) => {
    loose(o).push({ name: "attached_to", to: { object: now(host) } });
    delete o.facts?.position;
  })(view, now);

export const takeOff = (ids, at) =>
  each(ids, (o, _, view) => {
    loose(o);
    if (pileOf(view, "battlefield", o.controller).some((c) => c.facts?.position)) put(o, "position", at);
  });

export const slide = (seat, cards, others) => (view, now) => {
  const board = pileOf(view, "battlefield", seat);
  if (!board.some((o) => o.facts?.position)) for (const [id, at] of others) if (view.objects[now(id)]) put(view.objects[now(id)], "position", at);
  for (const [id, at] of cards) {
    const o = view.objects[now(id)];
    if (!o) continue;
    lift(view, o);
    o.place = board.length - 1;
    put(o, "position", at);
  }
};

export const tidy = (seat) => (view) => pileOf(view, "battlefield", seat).forEach((o) => delete o.facts?.position);

export const nextTurn = (turn, active) => (view) => {
  view.moment = { ...view.moment, turn, active };
  for (const o of pileOf(view, "battlefield", active)) if (!o.facts?.markers?.value?.["Doesn't untap"]) o.tapped = false;
};

const unlinked = (o, name) => (o.links = (o.links ?? []).filter((l) => l.name !== name));

const vigilant = (o) => [...(o.looks.abilities ?? []), ...Object.keys(o.facts?.markers?.value ?? {})].some((name) => name.toLowerCase() === "vigilance");

export const attack = (ids, target) =>
  each(ids, (o) => {
    o.tapped ||= !vigilant(o);
    unlinked(o, "attacks").push({ name: "attacks", to: target });
  });

export const block = (ids, attacker) => (view, now) => each(ids, (o) => unlinked(o, "blocks").push({ name: "blocks", to: { object: now(attacker) } }))(view, now);

export const withdraw = (ids) => (view, now) => {
  const out = new Set(ids.map(now));
  for (const [id, o] of Object.entries(view.objects)) {
    if (out.has(Number(id))) unlinked(o, "attacks");
    else o.links = (o.links ?? []).filter((l) => l.name !== "blocks" || !out.has(l.to?.object));
  }
};

// Points something on the stack at a target, or no longer.
export const target = (from, at, on) => (view, now) => {
  const o = view.objects[now(from)], to = at.object === undefined ? at : { object: now(at.object) };
  if (!o) return;
  o.links = (o.links ?? []).filter((l) => l.name !== "targets" || JSON.stringify(l.to) !== JSON.stringify(to));
  if (on) o.links.push({ name: "targets", to });
};

export const unblock = (ids) => each(ids, (o) => unlinked(o, "blocks"));

export const endCombat = () => (view) =>
  Object.values(view.objects).forEach((o) => {
    unlinked(o, "attacks");
    unlinked(o, "blocks");
  });
