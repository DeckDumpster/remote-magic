// The decks this browser was sent, newest first: `[{ name, list }]`.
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

export const keep = (name, list) => write([{ name, list }, ...others(name)].slice(0, MOST));
export const forget = (name) => write(others(name));
