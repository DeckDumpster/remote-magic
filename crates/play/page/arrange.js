// The order each seat of this browser has put its hand in, the table last changed first:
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

// `cards` as they were put, then those since come to the hand, then any this seat can't see yet.
export function arranged(cards, seat, ids = hands().find((h) => h.seat === name(seat))?.ids) {
  if (!ids) return cards;
  const at = (c) => (!c ? Infinity : ids.includes(c.id) ? ids.indexOf(c.id) : ids.length);
  return cards.map((c) => [at(c), c]).sort(([a], [b]) => (a === b ? 0 : a - b)).map(([, c]) => c);
}

export function arrange(seat, ids) {
  const others = hands().filter((h) => h.seat !== name(seat));
  localStorage.setItem(KEY, JSON.stringify([{ seat: name(seat), ids }, ...others].slice(0, MOST)));
}
