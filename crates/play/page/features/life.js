// A player's life menu, opened from their portrait, and the − and + beside it. It stays open for
// life, their counters and commander damage.
import { who } from "../card.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc } from "../text.js";
import { STATUSES, told } from "../status.js";
import { openPop, repaint, stepper } from "./menu.js";
import { give, given, says } from "./status.js";

const $ = (q) => document.querySelector(q);
// Offered for every player, whether they have any or not.
const OFFERED = ["poison", "energy"];

function html(seat) {
  const p = ui.view.players[seat], counters = p.counters ?? {}, damage = p.facts?.commander_damage?.value ?? {};
  const names = [...OFFERED, ...Object.keys(counters).filter((name) => !OFFERED.includes(name) && !STATUSES.includes(name))];
  const commanders = Object.entries(ui.view.facts.commanders?.value ?? {}).filter(([id, c]) => c.owner !== seat || damage[id]);
  const rows = commanders.map(([id, c]) => `<div class="row"><em>Damage from ${esc(c.name)}: ${damage[id] ?? 0} of 21 (life changes too)</em>${[-1, 1, 5].map((n) => `<button data-do="damage" data-id="${id}" data-v="${n}">${n < 0 ? "−" : "+"}${Math.abs(n)}</button>`).join("")}</div>`);
  return `<h4>${esc(who(ui.view, seat))}: ${p.life} life</h4>
    <div class="row">${[-5, -1, 1, 5].map((n) => `<button data-do="life" data-v="${n}">${n < 0 ? "−" : "+"}${Math.abs(n)}</button>`).join("")}</div>
    <div class="row"><input id="by" placeholder="-12" aria-label="Change life by"><button data-do="by" data-enter>Change</button></div>
    <div class="row"><em>Counters</em>${names.map((name) => stepper("counter", name, Object.hasOwn(counters, name) ? counters[name] : 0, `data-name="${esc(name)}"`)).join("")}<input id="counter" placeholder="other counter" aria-label="Counter name"><button data-do="named" data-enter>Add</button></div>
    <div class="row"><em>Status${counters["The Ring"] ? `. ${esc(told("The Ring", counters["The Ring"]))}` : ""}</em>${given.map((name) => `<button data-do="status" data-name="${name}">${esc(says(name, seat))}</button>`).join("")}</div>
    ${rows.join("")}<div class="row"><button data-do="${p.out ? "back" : "out"}">${p.out ? "Back in the game" : "Out of the game"}</button></div>`;
}

function run(seat, chosen) {
  const by = Number(chosen.dataset.v);
  const typed = (id) => {
    const input = $(id), value = input.value.trim();
    input.value = "";
    return value;
  };
  const acts = {
    life: () => play.life(seat, by),
    by: () => play.life(seat, Math.trunc(Number(typed("#by").replace("−", "-"))) || 0),
    counter: () => play.playerCounter(seat, chosen.dataset.name, by),
    named: () => {
      const name = typed("#counter");
      if (name) play.playerCounter(seat, name, 1);
    },
    status: () => give(chosen.dataset.name, seat),
    damage: () => play.commanderDamage(seat, Number(chosen.dataset.id), by),
    out: () => play.out(seat),
    back: () => play.backIn(seat),
  };
  acts[chosen.dataset.do]();
}

function lifeMenu(seat, spot) {
  openPop(
    html(seat),
    spot,
    (event, close) => {
      const chosen = event.target.closest("[data-do]");
      if (!chosen) return;
      if (chosen.dataset.name === "ring" || chosen.dataset.do === "out" || chosen.dataset.do === "back") close();
      run(seat, chosen);
    },
    () => repaint(html(seat)),
  );
}

// While something is aimed, a click on a portrait says whom (combat.js).
addEventListener("click", (event) => {
  if (!ui.view || ui.aiming) return;
  const quick = event.target.closest("[data-quick]"), face = event.target.closest("#table .face");
  if (quick) {
    const [seat, by] = quick.dataset.quick.split(":").map(Number);
    play.life(seat, by);
  } else if (face) lifeMenu(Number(face.dataset.face), [event.clientX, event.clientY]);
});
