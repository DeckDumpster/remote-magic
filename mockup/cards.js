// How a card looks on the table: its frame, its badges and what the close-up says about it.
export const { cards, tokens, decks } = await (await fetch("cards.json")).json();
export const esc = (s) => String(s).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
export const symbol = (s) => `https://svgs.scryfall.io/card-symbols/${s}.svg`;
const svg = (d) => `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg>`;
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
export const KEYWORDS = ["Flying", "First strike", "Double strike", "Trample", "Deathtouch", "Lifelink", "Menace", "Vigilance", "Haste", "Reach", "Hexproof", "Indestructible", "Ward"];
export const MARKS = [...KEYWORDS, "Can't block", "Doesn't untap"];
export const TIPS = {
  Flying: "Only creatures with flying or reach can block it", "First strike": "Deals its combat damage first", "Double strike": "Deals combat damage first, and again with the others", Trample: "Damage beyond what its blockers need goes through to the player",
  Deathtouch: "Any damage it deals to a creature destroys it", Lifelink: "Its damage also gains its controller that much life", Menace: "Takes two or more creatures to block", Vigilance: "Attacks without tapping", Haste: "Can attack and tap the turn it arrives",
  Reach: "Can block creatures with flying", Hexproof: "Opponents can't target it", Indestructible: "Damage and destroy effects don't destroy it", Ward: "Opponents pay extra to target it", "Can't block": "This creature can't block", "Doesn't untap": "Stays tapped when everything else untaps",
  fresh: "Arrived this turn: it can't attack or use tap abilities yet", "+1/+1": "Each adds 1 power and 1 toughness", "−1/−1": "Each takes away 1 power and 1 toughness", charge: "Used by the card's own abilities", shield: "Prevents the next damage or destruction, then comes off", stun: "Takes one off instead of untapping",
};
const tip = (name, text) => `data-tip="${esc(name)}" data-tip2="${esc(text ?? "")}"`;
export const COUNTERS = { "+1/+1": "#5fd38d", "−1/−1": "#c77b6d", charge: "#f0c565", shield: "#8fc7ff", stun: "#c7a2ff" };
const FRAME = { W: ["#f7f0d8", "#cbbd8f"], U: ["#5ba6dd", "#1f5f96"], B: ["#6d6472", "#2b2630"], R: ["#e0745a", "#96321f"], G: ["#5cab77", "#22623d"] };
export const PLAYER = ["#f0c565", "#6fb7ff", "#c26bff", "#ff6f7d"];

export const info = (o) => (o.blank ? { name: o.card, type: "Token", pt: null, keywords: [], image: null, art: null, colors: [], makes: [], text: "" } : tokens[o.card] ?? cards[o.card]);
export const nameOf = (o) => (o.down ? "a face-down card" : info(o).name.split(" // ")[o.face] ?? info(o).name);
export const isLand = (o) => !o.down && /Land/.test(info(o).type.split(" // ")[0]);
export const isCreature = (o) => o.down || /Creature/.test(info(o).type.split(" // ")[o.face] ?? info(o).type);
export const artOf = (o) => (o.down ? null : o.face ? info(o).backArt ?? info(o).art : info(o).art);
export const fullOf = (o) => (o.down ? null : o.face ? info(o).back ?? info(o).image : info(o).image);

// What the power and toughness come to, from everything the players have put on the card.
export function size(o) {
  const printed = o.down ? ["2", "2"] : info(o).pt, base = o.pt ?? printed; if (!base) return null;
  const n = (o.ctr["+1/+1"] ?? 0) - (o.ctr["−1/−1"] ?? 0), v = base.map((x, i) => (parseInt(x) || 0) + n + o.boost[i]), p = (printed ?? base).map((x) => parseInt(x) || 0);
  const plain = !n && !o.boost[0] && !o.boost[1] && !o.pt;
  return { text: plain ? base : v, now: v, way: plain ? 0 : Math.sign(v[0] + v[1] - p[0] - p[1]), printed, n };
}
const frame = (o) => {
  const c = info(o), cols = o.down ? [] : isLand(o) ? c.makes.filter((m) => FRAME[m]) : c.colors;
  if (cols.length === 1) return FRAME[cols[0]];
  if (cols.length === 2) return [FRAME[cols[0]][0], FRAME[cols[1]][1]];
  return cols.length > 2 ? ["#f3d88a", "#a8792c"] : isLand(o) ? ["#b9a995", "#6b5d4d"] : ["#c5ced6", "#6f7c88"];
};
const light = (hex) => { const n = parseInt(hex.slice(1), 16); return (n >> 16) * 0.3 + ((n >> 8) & 255) * 0.59 + (n & 255) * 0.11 > 120; };
export function tile(ids, o, { x, y, w, h, z = 1, sel, commander, cls = "", ping, owner = "", lean, picked = 0 }) {
  const [a, b] = frame(o), pt = size(o), c = info(o), icons = [], coins = Object.entries(o.ctr);
  if (o.fresh && isCreature(o) && !c.keywords.includes("Haste") && !o.marks.some((m) => m.n === "Haste")) icons.push(["fresh", "fresh"]);
  if (isCreature(o) && !o.down) c.keywords.filter((k) => KEYWORDS.includes(k)).forEach((k) => icons.push([k, ""]));
  o.marks.forEach((m) => icons.push([m.n, `${/^(Can|Doe)/.test(m.n) ? "warn" : "got"} ${m.turn ? "turn" : ""}`]));
  const makes = c.makes.length > 3 ? `<i class="any"></i>` : c.makes.map((m) => `<i style="background-image:url(${symbol(m)})"></i>`).join("");
  const hurt = pt && o.dmg ? `<s>${Math.max(0, pt.now[1] - o.dmg)}</s>` : pt?.text[1];
  return `<div class="tile ${o.tapped ? "tapped" : ""} ${o.token ? "token" : ""} ${o.down ? "down" : ""} ${isCreature(o) ? "big" : ""} ${sel ? "sel" : ""} ${o.attack !== null ? "attack" : ""} ${o.block !== null ? "block" : ""} ${ping ? "ping" : ""} ${cls}" data-ids="${ids.join(",")}" role="img" aria-label="${esc(nameOf(o))}" style="left:${x}px;top:${y}px;width:${w}px;height:${h}px;z-index:${z};--z:${z};${lean ? `rotate:9deg;transform-origin:calc(50% - ${lean[0]}px) calc(50% + ${lean[1]}px);` : ""}--w:${w};--k:${w / 120};--a:${a};--b:${b};--t:${light(a) ? "#17130c" : "#fff"};${ping ? `--p:${ping}` : ""}">
    ${ids.length > 2 ? `<div class="deep" style="translate:calc(10px*var(--k)) calc(-10px*var(--k))"></div>` : ""}${ids.length > 1 ? `<div class="deep" style="translate:calc(5px*var(--k)) calc(-5px*var(--k))"></div>` : ""}
    <div class="in"><h6>${esc(o.down ? "Face down" : nameOf(o))}</h6><div class="art" style="${artOf(o) ? `background-image:url('${esc(artOf(o))}')` : ""}"></div></div>
    ${icons.length ? `<div class="rail">${icons.slice(0, 5).map(([k, s]) => `<span class="ic ${s}" ${tip(k === "fresh" ? "Just arrived" : k, (TIPS[k] ?? "") + (/turn/.test(s) ? ". Until end of turn" : /got|warn/.test(s) ? ". Gained, not printed" : ""))}>${ICON[k]}</span>`).join("")}</div>` : ""}
    ${coins.length ? `<div class="coins">${coins.map(([k, n]) => `<span class="coin" ${tip(`${n} ${k} counter${n === 1 ? "" : "s"}`, TIPS[k])} style="--c:${COUNTERS[k] ?? "#ddd"}">${{ "+1/+1": "▲", "−1/−1": "▼", charge: "⚡", shield: "◆" }[k] ?? "✷"}${n}</span>`).join("")}</div>` : ""}
    ${makes && !isCreature(o) ? `<div class="mana">${makes}</div>` : ""}${o.tapped ? `<div class="tapmark" ${tip("Tapped")} style="background-image:url(${symbol("T")})"></div>` : ""}
    ${o.note ? `<div class="note">${esc(o.note)}</div>` : ""}${pt ? `<div class="pt ${pt.way > 0 ? "up" : pt.way < 0 ? "dn" : ""}" ${tip(`${pt.now[0]} power, ${pt.now[1]} toughness`, [pt.way || pt.n || o.pt ? `Printed ${(pt.printed ?? ["–"]).join("/")}` : "", o.dmg ? `${o.dmg} damage this turn` : ""].filter(Boolean).join(". "))}>${pt.text[0]}<u>/</u>${hurt}</div>` : ""}
    ${o.owner !== o.ctrl ? `<div class="from" ${tip(`${owner} owns this`, "It goes to its owner when it leaves")} style="--p:${PLAYER[o.owner]};background-image:url('${esc(commander[o.owner])}')"></div>` : ""}${ids.length > 1 ? `<div class="qty" ${tip(`${ids.length} together`, "Click to spread them out. Shift-click to tap one")}>${picked && picked < ids.length ? `${picked} of ${ids.length}` : `×${ids.length}`}</div>` : ""}</div>`;
}
// Everything that is going on with a card, in words: each small badge has its line here.
export function story(o, who, worn) {
  const l = [], pt = size(o), add = (t, c = "") => l.push(`<li class="${c}">${esc(t)}</li>`), sign = (n) => (n < 0 ? "−" : "+") + Math.abs(n);
  if (pt && (pt.way || pt.n || o.pt || o.dmg || o.boost.some(Boolean))) add(`${pt.now.join("/")}${pt.printed ? ` (printed ${pt.printed.join("/")})` : ""}`, "h");
  Object.entries(o.ctr).forEach(([k, n]) => add(`${n} ${k} counter${n === 1 ? "" : "s"}`));
  if (o.boost.some(Boolean)) add(`${sign(o.boost[0])}/${sign(o.boost[1])}`, "t");
  if (o.pt) add(`Set to ${o.pt.join("/")} by hand`);
  if (o.dmg) add(`${o.dmg} damage this turn`, "r");
  o.marks.forEach((m) => add(m.turn ? m.n : `Gained: ${m.n}`, m.turn ? "t" : ""));
  worn.forEach((x) => add(`Wearing ${nameOf(x)}`));
  if (o.attack !== null) add(`Attacking ${who(o.attack)}`, "r");
  if (o.block !== null) add("Blocking", "b");
  if (o.fresh) add("Arrived this turn");
  if (o.owner !== o.ctrl) add(`${who(o.owner)} owns this`);
  if (o.note) add(o.note);
  return l.join("");
}
