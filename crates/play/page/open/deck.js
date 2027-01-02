// At `/deck`: keeps the deck named after the `#`, which the browser sends to no server, and goes on
// to the table.
import { keep, send } from "./decks.js";

// The most characters of each, once decoded.
const MOST = { name: 200, list: 32000 };
const DAMAGED = "This link is damaged, so no deck was kept.";

// What is wrong with the link, or nothing once its deck is kept.
function receive(fragment) {
  let given;
  try {
    given = new Map(fragment.split("&").map((pair) => {
      const [key, ...value] = pair.split("=");
      return [key, decodeURIComponent(value.join("="))];
    }));
  } catch {
    return DAMAGED;
  }
  const name = given.get("name"), list = given.get("list");
  if (!name?.trim() || !list?.trim()) return DAMAGED;
  if ([...name].length > MOST.name || [...list].length > MOST.list) return "This deck is too long to keep, so no deck was kept.";
  try {
    const deck = { name, list, half: given.get("half") === "1", format: given.get("format") || undefined };
    keep(deck);
    send(deck);
  } catch {
    return "This browser would not keep the deck.";
  }
}

const wrong = receive(location.hash.slice(1));
if (wrong) {
  document.querySelector("[role=status]").textContent = wrong;
  document.querySelector("#on").hidden = false;
} else {
  // The next request says where it came from, which must not be the deck.
  history.replaceState(null, "", location.pathname);
  location.replace("/");
}
