// The token window: your deck's own tokens first, then any other by name, and emblems.
import { drawn, keys } from "../lists.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc, picture } from "../text.js";

const $ = (q) => document.querySelector(q);
const dlg = $("#dlg");
const MANY = [1, 2, 3, 4, 5, 10, 20];
// How many to make, while this window is the dialog.
let many = null;

const counts = () => MANY.map((n) => `<button data-n="${n}" class="${n === many ? "on" : ""}">${n}</button>`).join(" ");

function openTokens() {
  if (ui.over) return;
  const own = ui.view.players[ui.view.you].facts?.tokens?.value ?? [];
  many = 1;
  $("#pop").hidden = true;
  $("#peek").hidden = true;
  const grid = own.map((t) => {
    const pt = t.looks.power != null ? ` ${t.looks.power}/${t.looks.toughness}` : "";
    return `<div class="it"><button data-token="${esc(t.id)}" aria-label="${esc(t.looks.name)}" class="tok" style="${picture(t.pictures.image)}"></button>${esc(t.looks.name + pt)}</div>`;
  });
  dlg.innerHTML = `<div id="tokens"><h3>Make tokens</h3><p>How many? <span id="many">${counts()}</span> Then click one.${own.length ? " These are the ones your deck makes." : ""}</p><div class="grid">${grid.join("")}</div>
    <div class="row"><input id="other" placeholder="Zombie" aria-label="Another token, by name"><button data-other data-enter>Make</button></div>
    <div class="row"><input id="emblem" placeholder="emblem" aria-label="Emblem's name"><input id="text" placeholder="its text" aria-label="Emblem's text"><button data-emblem data-enter>Make emblem</button></div>
    <div class="foot"><button data-cancel>Cancel</button></div></div>`;
  if (!dlg.open) dlg.showModal();
}

dlg.addEventListener("click", (event) => {
  const b = event.target.closest("#tokens button");
  if (!b) return;
  if (b.dataset.n) {
    many = Number(b.dataset.n);
    return ($("#many").innerHTML = counts());
  }
  const named = (id) => $(id).value.trim();
  if (b.dataset.token !== undefined) play.deckToken(b.dataset.token, many);
  else if (b.dataset.other !== undefined) {
    if (!named("#other")) return;
    play.token(named("#other"), many);
  } else if (b.dataset.emblem !== undefined) {
    if (!named("#emblem")) return;
    play.emblem(named("#emblem"), named("#text"));
  }
  dlg.close();
});
dlg.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && event.target.matches("#tokens input")) event.target.closest(".row").querySelector("[data-enter]").click();
});

keys.push({
  key: "k",
  says: "Tokens and emblems",
  run: (event) => {
    if (!ui.view || event.ctrlKey || event.metaKey || event.altKey) return;
    event.preventDefault();
    openTokens();
    return true;
  },
});

drawn.push(() => {
  const side = $("#me section");
  if (!side.querySelector("#make")) side.insertAdjacentHTML("beforeend", `<button id="make" class="stand" data-tip="Tokens and emblems" data-tip2="Key K">Tokens</button>`);
  side.querySelector("#make").hidden = ui.over;
});
addEventListener("click", (event) => {
  if (ui.view && event.target.closest("#make")) openTokens();
});
