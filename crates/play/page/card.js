// One card as the table draws it, read out of a seat's view.
const fact = (o, name) => o.facts?.[name]?.value;
const link = (o, name) => o.links?.find((l) => l.name === name)?.to;

export function read(view, id) {
  const o = view.objects[id];
  const down = fact(o, "face_down") !== undefined;
  const types = o.looks.types ?? [];
  const pictures = down ? null : fact(o, "pictures");
  const set = fact(o, "printed_pt"); // what was printed, once power and toughness are set by hand
  const looks = [o.looks.power, o.looks.toughness];
  const base = down && !set ? ["2", "2"] : looks;
  const printed = down ? ["2", "2"] : (set ?? looks);
  return {
    id: Number(id),
    place: o.place,
    owner: o.owner,
    controller: o.controller,
    token: o.kind === "token",
    down,
    name: down ? "Face down" : o.looks.name || o.card?.name || "",
    land: !down && types.includes("Land"),
    creature: down || types.includes("Creature"),
    colors: o.looks.colors ?? [],
    abilities: o.looks.abilities ?? [],
    makes: down ? [] : (fact(o, "makes") ?? []),
    art: (fact(o, "back_face") && pictures?.back_art) || pictures?.art || null,
    base: base[0] == null ? null : base,
    printed,
    setByHand: set !== undefined,
    boost: fact(o, "boost") ?? [0, 0],
    counters: o.counters ?? {},
    damage: o.damage ?? 0,
    tapped: o.tapped ?? false,
    marks: Object.entries(fact(o, "markers") ?? {}),
    note: fact(o, "note") ?? "",
    fresh: fact(o, "fresh") !== undefined,
    at: fact(o, "position") ?? null,
    host: link(o, "attached_to")?.object ?? null,
    attacking: link(o, "attacks") !== undefined,
    blocking: link(o, "blocks") !== undefined,
  };
}

// What the power and toughness come to, from everything the players have put on the card.
export function size(c) {
  if (!c.base) return null;
  const n = (c.counters["+1/+1"] ?? 0) - (c.counters["−1/−1"] ?? 0);
  const now = c.base.map((x, i) => (parseInt(x) || 0) + n + c.boost[i]);
  const printed = c.printed.map((x) => parseInt(x) || 0);
  const plain = !n && !c.boost[0] && !c.boost[1] && !c.setByHand;
  return { text: plain ? c.base : now, now, way: plain ? 0 : Math.sign(now[0] + now[1] - printed[0] - printed[1]) };
}

// The commander's picture stands for its owner, where this seat may know it.
export function portraits(view) {
  const found = {};
  for (const o of Object.values(view.objects)) {
    const art = fact(o, "commander") !== undefined && fact(o, "face_down") === undefined && fact(o, "pictures")?.art;
    if (art) found[o.owner] ??= art;
  }
  return found;
}
