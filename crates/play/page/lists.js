// What each feature adds to, from its own file in features/, so that none edits another's.
export const menu = []; // what a card's menu offers
export const keys = []; // { key, says, run(event) }: `says` is what the Settings menu lists it as
export const drawn = []; // run after every draw
export const shown = []; // run when the server sends shown cards

// Keys that stand for another: "=" is "+" without Shift.
export const same = { "=": "+" };

// A key goes to each in turn until one says it has dealt with it. Letters go by either case.
addEventListener("keydown", (event) => {
  if (document.querySelector("dialog[open]")) return;
  if (event.key !== "Escape" && event.target.matches?.("input, textarea")) return;
  const key = same[event.key] ?? (event.key.length === 1 ? event.key.toLowerCase() : event.key);
  keys.some((k) => k.key === key && k.run(event) === true);
});
