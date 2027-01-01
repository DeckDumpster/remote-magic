// A card on the table: its frame, its name and picture, and its badges.
import { size } from "./card.js";
import { ICON, KEYWORDS } from "./icons.js";
import { esc, picture, PLAYER } from "./text.js";

const symbol = (s) => `https://svgs.scryfall.io/card-symbols/${encodeURIComponent(s)}.svg`;
const FRAME = { W: ["#f7f0d8", "#cbbd8f"], U: ["#5ba6dd", "#1f5f96"], B: ["#6d6472", "#2b2630"], R: ["#e0745a", "#96321f"], G: ["#5cab77", "#22623d"] };
const COUNTERS = { "+1/+1": ["#5fd38d", "▲"], "−1/−1": ["#c77b6d", "▼"], charge: ["#f0c565", "⚡"], shield: ["#8fc7ff", "◆"], stun: ["#c7a2ff", "✷"] };

const frame = (c) => {
  const colors = (c.down ? [] : c.land ? c.makes : c.colors).filter((m) => FRAME[m]);
  if (colors.length === 1) return FRAME[colors[0]];
  if (colors.length === 2) return [FRAME[colors[0]][0], FRAME[colors[1]][1]];
  return colors.length > 2 ? ["#f3d88a", "#a8792c"] : c.land ? ["#b9a995", "#6b5d4d"] : ["#c5ced6", "#6f7c88"];
};
const light = (hex) => {
  const n = parseInt(hex.slice(1), 16);
  return (n >> 16) * 0.3 + ((n >> 8) & 255) * 0.59 + (n & 255) * 0.11 > 120;
};

function rail(c) {
  const icons = [];
  const haste = c.abilities.includes("Haste") || c.marks.some(([name]) => name === "Haste");
  if (c.fresh && c.creature && !haste) icons.push(["fresh", "fresh"]);
  if (c.creature && !c.down) c.abilities.filter((k) => KEYWORDS.includes(k)).forEach((k) => icons.push([k, ""]));
  c.marks.forEach(([name, lasts]) => icons.push([name, `${/^(Can|Doe)/.test(name) ? "warn" : "got"} ${lasts === "turn" ? "turn" : ""}`]));
  if (!icons.length) return "";
  return `<div class="rail">${icons.slice(0, 5).map(([name, kind]) => `<span class="ic ${kind}" aria-label="${esc(name === "fresh" ? "Just arrived" : name)}">${ICON[name] ?? esc(name.slice(0, 1))}</span>`).join("")}</div>`;
}

// `ids` share this place: one card, or a pile of identical ones.
export function tile(ids, c, { x, y, w, z, cls = "", lean, portraits }) {
  const [a, b] = frame(c), pt = size(c), coins = Object.entries(c.counters);
  const makes = c.makes.length > 3 ? `<i class="any"></i>` : c.makes.map((m) => `<i style="${picture(symbol(m))}"></i>`).join("");
  const hurt = pt && c.damage ? `<s>${Math.max(0, pt.now[1] - c.damage)}</s>` : esc(pt?.text[1] ?? "");
  const classes = ["tile", c.tapped && "tapped", c.token && "token", c.down && "down", c.creature && "big", c.attacking && "attack", c.blocking && "block", cls].filter(Boolean).join(" ");
  const style = `left:${x}px;top:${y}px;width:${w}px;height:${w / 1.12}px;z-index:${z};${lean ? `rotate:9deg;transform-origin:calc(50% - ${lean[0]}px) calc(50% + ${lean[1]}px);` : ""}--w:${w};--k:${w / 120};--a:${a};--b:${b};--t:${light(a) ? "#17130c" : "#fff"}`;
  const deep = [10, 5].filter((_, i) => ids.length > 2 - i).map((by) => `<div class="deep" style="translate:calc(${by}px*var(--k)) calc(-${by}px*var(--k))"></div>`).join("");
  return `<div class="${classes}" data-ids="${ids.join(",")}" role="img" aria-label="${esc(c.name)}" style="${style}">
    ${deep}<div class="in"><h6>${esc(c.name)}</h6><div class="art" style="${picture(c.art)}"></div></div>
    ${rail(c)}${coins.length ? `<div class="coins">${coins.map(([name, n]) => `<span class="coin" aria-label="${esc(`${n} ${name} counter${n === 1 ? "" : "s"}`)}" style="--c:${COUNTERS[name]?.[0] ?? "#ddd"}">${COUNTERS[name]?.[1] ?? "✷"}${n}</span>`).join("")}</div>` : ""}
    ${makes && !c.creature ? `<div class="mana">${makes}</div>` : ""}${c.tapped ? `<div class="tapmark" style="${picture(symbol("T"))}"></div>` : ""}
    ${c.note ? `<div class="note">${esc(c.note)}</div>` : ""}${pt ? `<div class="pt ${pt.way > 0 ? "up" : pt.way < 0 ? "dn" : ""}">${esc(pt.text[0])}<u>/</u>${hurt}</div>` : ""}
    ${c.owner !== c.controller ? `<div class="from" aria-label="owned by another player" style="--p:${PLAYER[c.owner]};${picture(portraits[c.owner])}"></div>` : ""}${ids.length > 1 ? `<div class="qty">×${ids.length}</div>` : ""}</div>`;
}
