// The decks this browser was sent, newest first: `[{ name, list, half, format }]`.
const KEY = "decks";
const MOST = 8;

export function kept() {
  try {
    const decks = JSON.parse(localStorage.getItem(KEY));
    return Array.isArray(decks) ? decks : [];
  } catch {
    return [];
  }
}

const write = (decks) => localStorage.setItem(KEY, JSON.stringify(decks));
const others = (name) => kept().filter((deck) => deck.name !== name);

export const keep = (deck) => write([deck, ...others(deck.name)].slice(0, MOST));
export const forget = (name) => write(others(name));

// The deck that brought this tab here by Play this deck, until a seat has taken it.
const SENT = "sent";
export const send = (deck) => sessionStorage.setItem(SENT, JSON.stringify(deck));
export function sent() {
  try {
    return JSON.parse(sessionStorage.getItem(SENT));
  } catch {
    return null;
  }
}
export const spent = () => sessionStorage.removeItem(SENT);
