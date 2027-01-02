// The pictures of keywords and markers, and what icons say on pointing.
const svg = (d) => `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg>`;

export const KEYWORDS = ["Flying", "First strike", "Double strike", "Trample", "Deathtouch", "Lifelink", "Menace", "Vigilance", "Haste", "Reach", "Hexproof", "Indestructible", "Ward"];

export const ICON = Object.fromEntries(Object.entries({
  Flying: "M3 17C5 9 12 5 21 5c-1 3-3 5-6 6 1 1 1 1 2 1-2 3-5 4-8 4 0 1 1 1 1 2-3 1-5 0-7-1Z",
  Trample: "M4 20 10 4l4 9 3-5 4 12M7 20h11", Deathtouch: "M12 3a8 8 0 0 0-5 14v4h10v-4a8 8 0 0 0-5-14ZM9 11v1M15 11v1M12 17v4",
  Lifelink: "M12 20C5 15 3 12 3 8.5a4.5 4.5 0 0 1 9-1 4.5 4.5 0 0 1 9 1c0 3.5-2 6.500-9 11.500Z",
  "First strike": "M20 4 9 15M20 4h-5M20 4v5M5 13l6 6M8 16l-4 4", "Double strike": "M20 4 5 19M4 4l15 15M3 15l6 6M15 21l6-6",
  Menace: "M3 7c3 6 6 6 9 2 3 4 6 4 9-2-1 9-4 13-9 13S4 16 3 7Z", Vigilance: "M2 12c5-8 15-8 20 0-5 8-15 8-20 0ZM12 9v6M9 12h6",
  Haste: "M13 2 5 13h6l-2 9 10-13h-7Z", Reach: "M12 2v20M3 7l18 10M21 7 3 17M7 4.500 12 8l5-3.500M7 19.500 12 16l5 3.500",
  Hexproof: "M12 3 4 6v6c0 5 4 8 8 9 4-1 8-4 8-9V6Z", Indestructible: "M12 2 3 7v10l9 5 9-5V7ZM12 7v10M8 9.500v5M16 9.500v5",
  Ward: "M12 2 21 12 12 22 3 12ZM12 8v5M12 16v.1", "Can't block": "M12 4 5 7v5c0 4 4 7 7 8M14 19c3-2 5-4 5-7V7l-3-1M3 21 21 3",
  "Doesn't untap": "M6 11V8a6 6 0 0 1 12 0v3M4 11h16v10H4ZM12 15v3", fresh: "M12 12a2 2 0 1 1 3 1c-1 3-7 3-8-1-1-6 8-9 12-4 4 8-5 15-13 11",
}).map(([k, d]) => [k, svg(d)]));

// What a player can give a card by picture: any other name is shown as words.
export const MARKS = Object.keys(ICON).filter((name) => name !== "fresh");

export const TIPS = {
  Flying: "Only creatures with flying or reach can block it", "First strike": "Deals its combat damage first", "Double strike": "Deals combat damage first, and again with the others", Trample: "Damage beyond what its blockers need goes through to the player",
  Deathtouch: "Any damage it deals to a creature destroys it", Lifelink: "Its damage also gains its controller that much life", Menace: "Takes two or more creatures to block", Vigilance: "Attacks without tapping", Haste: "Can attack and tap the turn it arrives",
  Reach: "Can block creatures with flying", Hexproof: "Opponents can't target it", Indestructible: "Damage and destroy effects don't destroy it", Ward: "Opponents pay extra to target it", "Can't block": "This creature can't block", "Doesn't untap": "Stays tapped when everything else untaps",
  fresh: "Arrived this turn: it can't attack or use tap abilities yet", "+1/+1": "Each adds 1 power and 1 toughness", "−1/−1": "Each takes away 1 power and 1 toughness", "+1/+0": "Each adds 1 power", "+0/+1": "Each adds 1 toughness", charge: "Used by the card's own abilities", shield: "Prevents the next damage or destruction, then comes off", stun: "Takes one off instead of untapping",
};
export const meaning = (name) => (Object.hasOwn(TIPS, name) ? TIPS[name] : "");
