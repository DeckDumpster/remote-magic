// The order of each hand this browser has shown, by its table and seat, the one last changed first:
// `[{ seat: "<table>:<seat>", ids }]`. It stays in this browser: nobody else is told that a hand was arranged.
const KEY = "hands";
const MOST = 8;

const name = (seat) => `${location.pathname.match(/^\/table\/([^/]+)/)?.[1]}:${seat}`;
function hands() {
  try {
    const hands = JSON.parse(localStorage.getItem(KEY));
    return Array.isArray(hands) ? hands : [];
  } catch {
    return [];
  }
}

const kept = (seat) => hands().find((h) => h.seat === name(seat))?.ids;

// `cards` as they were put, then those since come to the hand, then any this seat can't see yet.
export function arranged(cards, seat, ids = kept(seat)) {
  if (!ids) return cards;
  const at = (c) => (!c ? Infinity : ids.includes(c.id) ? ids.indexOf(c.id) : ids.length);
  return cards.map((c) => [at(c), c]).sort(([a], [b]) => (a === b ? 0 : a - b)).map(([, c]) => c);
}

export function arrange(seat, ids) {
  const others = hands().filter((h) => h.seat !== name(seat));
  localStorage.setItem(KEY, JSON.stringify([{ seat: name(seat), ids }, ...others].slice(0, MOST)));
}

// Notes which of `ids`, the hand as shown, have come to it, so that they stay at its right end: the server may put a card
// that comes back where it was before. Those gone are not forgotten, as one whose move is refused comes back.
export function arrived(seat, ids) {
  const was = kept(seat) ?? [], come = ids.filter((id) => !was.includes(id));
  if (come.length) arrange(seat, [...was, ...come]);
}
