// A card on the table: its frame, its name and picture, and its badges.
import { gained, gives, sign, size } from "./card.js";
import { ICON, KEYWORDS, MARKS, meaning } from "./icons.js";
import { BEARER } from "./status.js";
import { esc, picture, PLAYER, symbol, tip } from "./text.js";

const FRAME = { W: ["#f7f0d8", "#cbbd8f", "white"], U: ["#5ba6dd", "#1f5f96", "blue"], B: ["#6d6472", "#2b2630", "black"], R: ["#e0745a", "#96321f", "red"], G: ["#5cab77", "#22623d", "green"] };
export const COUNTERS = { "+1/+1": ["#5fd38d", "▲"], "−1/−1": ["#c77b6d", "▼"], "+1/+0": ["#b5d95a", "◣"], "+0/+1": ["#5fd0c4", "◢"], charge: ["#f0c565", "⚡"], shield: ["#8fc7ff", "◆"], stun: ["#c7a2ff", "✷"], loyalty: ["#e8dcc0", "⬟"] };

// A counter of any other name is drawn plain.
const drawnAs = (name) => (Object.hasOwn(COUNTERS, name) ? COUNTERS[name] : ["#ddd", "✷"]);

const frame = (c) => {
  const colors = (c.down ? [] : c.land ? c.makes : c.colors).filter((m) => FRAME[m]);
  if (colors.length === 1) return FRAME[colors[0]];
  if (colors.length === 2) return [FRAME[colors[0]][0], FRAME[colors[1]][1]];
  return colors.length > 2 ? ["#f3d88a", "#a8792c"] : c.land ? ["#b9a995", "#6b5d4d"] : ["#c5ced6", "#6f7c88"];
};
const mana = (m) => (m === "C" ? "colorless" : (FRAME[m]?.[2] ?? m));
const light = (hex) => {
  const n = parseInt(hex.slice(1), 16);
  return (n >> 16) * 0.3 + ((n >> 8) & 255) * 0.59 + (n & 255) * 0.11 > 120;
};

function rail(c) {
  const icons = [];
  const haste = c.abilities.includes("Haste") || c.marks.some(([name]) => name === "Haste");
  if (c.fresh && c.creature && !haste) icons.push(["fresh", "fresh"]);
  if (c.creature && !c.down) c.abilities.filter((k) => KEYWORDS.includes(k)).forEach((k) => icons.push([k, ""]));
  c.marks.filter(([name]) => MARKS.includes(name)).forEach(([name, lasts]) => icons.push([name, `${/^(Can|Doe)/.test(name) ? "warn" : "got"} ${lasts === "turn" ? "turn" : ""}`]));
  if (!icons.length) return "";
  const says = (name, kind) => {
    const text = meaning(name), more = /turn/.test(kind) ? ". Until end of turn" : /got|warn/.test(kind) ? ". Gained, not printed" : "";
    return tip(name === "fresh" ? "Just arrived" : name, text && text + more);
  };
  return `<div class="rail">${icons.slice(0, 5).map(([name, kind]) => `<span class="ic ${kind}" ${says(name, kind)}>${ICON[name]}</span>`).join("")}</div>`;
}

// An ability or effect with no picture is a word on the card, outlined if it ends with the turn.
function effects(c) {
  const named = c.marks.filter(([name]) => !MARKS.includes(name));
  if (!named.length) return "";
  const lasts = named.map(([name, long]) => name === BEARER && c.ring.length ? c.ring.join(" ") : `${name}: ${long === "turn" ? "until end of turn" : "until taken off"}`);
  const words = named.map(([name, long]) => `<span ${name === "Prepared" || name === BEARER ? `class="ready"` : long === "turn" ? `class="brief"` : ""}>${esc(name)}</span>`);
  return `<div class="effects" ${tip(named.map(([name]) => name).join(", "), lasts.join(". "))}>${words.join(" · ")}</div>`;
}

// What the numbers at the corner come to, and why.
function ptTip(c, pt) {
  const changed = pt.way || Object.keys(c.counters).some(gives) || c.setByHand;
  const why = [changed ? `Printed ${c.printed[0] != null ? c.printed.join("/") : "–"}` : "", c.damage ? `${c.damage} damage this turn` : ""];
  return tip(`${pt.now[0]} power, ${pt.now[1]} toughness`, why.filter(Boolean).join(". "));
}

// A card with no power and toughness shows what it was given by itself: none is made up for it.
// Its damage is a mark of its own, which leaves its word out where the card is too narrow for both.
function alone(c, w) {
  const [p, t] = gained(c), way = Math.sign(p + t);
  const box = p || t ? `<div class="pt ${way > 0 ? "up" : way < 0 ? "dn" : ""}" ${tip(`${sign(p)} power, ${sign(t)} toughness`, "Given to it. It has none of its own")}>${sign(p)}<u>/</u>${sign(t)}</div>` : "";
  const wound = c.damage ? `<div class="dmg" ${tip(`${c.damage} damage this turn`)}>${c.damage}${w < 80 ? "" : "<small>dmg</small>"}</div>` : "";
  return box + wound;
}

// `ids` share this place: one card, or a pile of identical ones.
export function tile(ids, c, { x, y, w, z, cls = "", lean, portraits, names, sel }) {
  const picked = sel ? ids.filter((i) => sel.has(i)).length : 0;
  const [a, b] = frame(c), pt = size(c), coins = Object.entries(c.counters);
  const making = tip(`Makes ${c.makes.map(mana).join(" or ")} mana`);
  const makes = c.makes.length > 3 ? `<i class="any" ${making}></i>` : c.makes.map((m) => `<i style="${picture(symbol(m))}" ${tip(`Makes ${mana(m)} mana`)}></i>`).join("");
  const given = effects(c);
  const hurt = pt && c.damage ? `<s>${Math.max(0, pt.now[1] - c.damage)}</s>` : esc(pt?.text[1] ?? "");
  const classes = ["tile", c.tapped && "tapped", c.token && "token", c.down && "down", c.creature && "big", c.attacking && "attack", c.blocking && "block", picked && "sel", cls].filter(Boolean).join(" ");
  const style = `left:${x}px;top:${y}px;width:${w}px;height:${w / 1.12}px;z-index:${z};--z:${z};${lean ? `rotate:9deg;transform-origin:calc(50% - ${lean[0]}px) calc(50% + ${lean[1]}px);` : ""}--w:${w};--k:${w / 120};--a:${a};--b:${b};--t:${light(a) ? "#17130c" : "#fff"}`;
  const deep = [10, 5].filter((_, i) => ids.length > 2 - i).map((by) => `<div class="deep" style="translate:calc(${by}px*var(--k)) calc(-${by}px*var(--k))"></div>`).join("");
  return `<div class="${classes}" data-ids="${ids.join(",")}" role="img" aria-label="${esc(c.name)}" style="${style}">
    ${deep}<div class="in"><h6>${esc(c.name)}</h6><div class="art" style="${picture(c.art)}"></div></div>
    ${rail(c)}${coins.length ? `<div class="coins">${coins.map(([name, n]) => `<span class="coin" ${tip(`${n} ${name} counter${n === 1 ? "" : "s"}`, meaning(name))} style="--c:${drawnAs(name)[0]}">${drawnAs(name)[1]}${n}</span>`).join("")}</div>` : ""}
    ${makes && !c.creature ? `<div class="mana">${makes}</div>` : ""}${c.tapped ? `<div class="tapmark" ${tip("Tapped")} style="${picture(symbol("T"))}"></div>` : ""}
    ${given || c.creatureTypes.length || c.note ? `<div class="words">${given}${c.creatureTypes.length ? `<div class="types" ${tip(c.creatureTypes.join(", "), c.creatureTypes.length > 1 ? "Creature types" : "Creature type")}>${esc(c.creatureTypes.join(" · "))}</div>` : ""}${c.note ? `<div class="note">${esc(c.note)}</div>` : ""}</div>` : ""}${pt ? `<div class="pt ${pt.way > 0 ? "up" : pt.way < 0 ? "dn" : ""}" ${ptTip(c, pt)}>${esc(pt.text[0])}<u>/</u>${hurt}</div>` : alone(c, w)}
    ${c.owner !== c.controller ? `<div class="from" ${tip(`${names[c.owner]} own${c.owner === names.you ? "" : "s"} this`, "It goes to its owner when it leaves")} style="--p:${PLAYER[c.owner]};${picture(portraits[c.owner])}"></div>` : ""}${ids.length > 1 ? `<div class="qty" ${tip(`${ids.length} together`, "Click to spread them out. Shift-click to tap one")}>${picked && picked < ids.length ? `${picked} of ${ids.length}` : `×${ids.length}`}</div>` : ""}</div>`;
}
