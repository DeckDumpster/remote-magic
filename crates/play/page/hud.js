// A player's portrait, hand and piles: life, name, the commander damage and poison taken, another
// player's backs, and command, graveyard, exile and library.
import { pile, who } from "./card.js";
import { badges, STATUSES } from "./status.js";
import { esc, picture, PLAYER, tip } from "./text.js";

const svg = (d) => `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg>`;
const OFF = svg("M4 4l16 16M9 7l2-2a4 4 0 0 1 6 6l-2 2M15 17l-2 2a4 4 0 0 1-6-6l2-2");
const EYE = svg("M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5"), BACK = svg("M9 4v5H4M20 9h-5V4M15 20v-5h5M4 15h5v5");

// `zoom` is the button that zooms in on this seat, where there is one: whether it is zoomed, and its key.
// `away` says this player has lost connection, and `over` that nothing can be changed any more.
export function hud(view, seat, size, portraits, zoom, { away, over }) {
  const p = view.players[seat], mine = seat === view.you, name = who(view, seat);
  const commanders = view.facts.commanders?.value ?? {};
  const hits = badges(p.counters ?? {}) + Object.entries(p.facts?.commander_damage?.value ?? {})
    .map(([id, n]) => {
      const from = commanders[id];
      return `<i style="--p:${from ? PLAYER[from.owner] : "var(--line)"}" ${tip(`${n} of 21 commander damage`, from ? `From ${from.name}` : "")}><b style="${from ? picture(portraits[from.owner]) : ""}"></b>${n}</i>`;
    })
    .join("") + Object.entries(p.counters ?? {}).filter(([counter]) => !STATUSES.includes(counter))
    .map(([counter, n]) => (counter === "poison" ? `<i style="--p:#7bd66b" ${tip(`${n} of 10 poison`)}>☠ ${n}</i>` : `<i style="--p:var(--line)" ${tip(`${n} ${counter}`)}>${esc(counter)} ${n}</i>`))
    .join("");
  const label = zoom?.on ? "Show everyone" : `Zoom in on ${name}`;
  const quick = (by, cls, does, sign) => (over ? "" : `<button class="lifeB ${cls}" data-quick="${seat}:${by}" aria-label="${esc(name)} ${does} 1 life">${sign}</button>`);
  return `<div class="facewrap">${quick(-1, "m", "loses", "−")}<div class="face" role="img" data-face="${seat}" style="--s:${size}px;--p:${PLAYER[seat]};${picture(portraits[seat])}" aria-label="${esc(name)}, ${p.life} life"><span class="lifeN">${p.life}</span></div>${away ? `<i class="away" aria-label="${esc(name)} has lost connection" ${tip("Connection lost")}>${OFF}</i>` : ""}${quick(1, "p", "gains", "+")}</div>
    <div class="who">${mine ? "" : `<span>${esc(name)}</span>`}${zoom ? `<button class="zoom icon" data-zoom="${seat}" aria-label="${esc(label)}" ${tip(label, `Key ${zoom.on ? "Esc" : zoom.key}`)}>${zoom.on ? BACK : EYE}</button>` : ""}${hits ? `<div class="cmdr">${hits}</div>` : ""}</div>`;
}

// Another player's hand: backs fanned in from the top of their board, as yours is from the bottom.
export function backs(view, seat) {
  const hand = pile(view, "hand", seat).length, n = Math.min(hand, 9), c = (n - 1) / 2;
  const back = (_, k) => {
    const u = c ? (k - c) / c : 0;
    return `<div class="back" style="--r:${-u * Math.min(7, c * 2.2)}deg;--y:${-u * u * Math.min(8, c * 3)}px"></div>`;
  };
  return `<div class="backs" data-hand="${seat}" ${tip(`${hand} in hand`)}>${Array.from({ length: n }, back).join("")}<b>${hand}</b></div>`;
}

// The card a pile shows: an emblem does not hide what else lies there.
export const topOf = (cards) => cards.findLast((c) => !c?.emblem) ?? cards.at(-1);

// Whether a card in exile waits there after its adventure to be cast.
export const castable = (c) => Boolean(c?.marks.some(([name]) => name === "On an adventure"));

export function piles(view, seat) {
  const taxes = Object.values(view.players[seat].facts?.commander_tax?.value ?? {});
  const one = (zone, label) => {
    const cards = pile(view, zone, seat), top = topOf(cards);
    const shows = zone !== "library" && top && !top.down;
    // Emblems alone have no picture and no back.
    const look = !cards.length || top?.emblem ? "" : shows ? picture(top.art) : "background:var(--back)";
    const tax = zone === "command" && taxes.length ? `<em>tax ${taxes.join(", ")}</em>` : "";
    const waits = zone === "exile" ? cards.filter(castable).length : 0, cast = waits ? `<em class="waits">${waits} to cast</em>` : "";
    return `<div class="pile ${cards.length ? "" : "none"}" data-pile="${zone}:${seat}" aria-label="${esc(who(view, seat))}: ${label}, ${cards.length}"><div class="img" style="${look}"></div><b>${cards.length}</b>${tax}${cast}<span>${label}</span></div>`;
  };
  return one("command", "command") + one("graveyard", "grave") + one("exile", "exile") + one("library", "library");
}
