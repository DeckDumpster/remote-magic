// What each feature adds to, from its own file in features/, so that none edits another's.
export const menu = []; // what a card's menu offers
export const keys = []; // { key, run(event) }
export const drawn = []; // run after every draw
export const drops = []; // where something dragged can be let go

addEventListener("keydown", (event) => keys.find((k) => k.key === event.key)?.run(event));
