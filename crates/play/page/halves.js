// The half-decks picked at each waiting table, the one open last first:
// `[{ table, halves: [{ id, name, list }] }]`. A half sent by link has no id.
const KEY = "halves";
const MOST = 8;

function tables() {
  try {
    const tables = JSON.parse(localStorage.getItem(KEY));
    return Array.isArray(tables) ? tables : [];
  } catch {
    return [];
  }
}

export const halvesAt = (table) => tables().find((t) => t.table === table)?.halves ?? [];

export function setHalves(table, halves) {
  const others = tables().filter((t) => t.table !== table);
  const all = halves.length ? [{ table, halves }, ...others] : others;
  localStorage.setItem(KEY, JSON.stringify(all.slice(0, MOST)));
}

// Whether two are one deck, which only a name says of a half that has no id.
export const same = (a, b) => (a.id != null && b.id != null ? a.id === b.id : a.name === b.name);

// The halves once `half` is picked from a list: the first, or the second in place of any there was.
export const picking = (halves, half) => (halves.length ? [halves[0], half] : [half]);

// The halves once `half` arrives by link: a second where a first is waiting, and else a first.
export const arriving = (halves, half) => (halves.length === 1 && !same(halves[0], half) ? [halves[0], half] : [half]);

// Those of `decks` that are halves not picked.
export const others = (decks, halves) => decks.filter((d) => d.half === true && !halves.some((h) => same(h, d)));
