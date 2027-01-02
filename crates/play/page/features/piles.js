// Library and pile browsers, looking at the top cards, revealing until you stop, and live windows
// for cards shown or being revealed by other players.
import { knownFace, pile, read, who } from "../card.js";
import { ask, now } from "../connect.js";
import { hint } from "../hint.js";
import { drawn, keys, shown } from "../lists.js";
import { paint } from "../paint.js";
import * as play from "../play.js";
import { ui } from "../table.js";
import { esc, tip } from "../text.js";
import { castable } from "../hud.js";
import { openPop, playing, showRow } from "./menu.js";

const $ = (q) => document.querySelector(q);
const dlg = $("#dlg"), windows = $("#windows"), pop = $("#pop");

const LABEL = { library: "library", hand: "hand", graveyard: "graveyard", exile: "exile", command: "command zone" };
const LOOK_DEST = [["top", "Top"], ["bottom", "Bottom"], ["hand", "Hand"], ["graveyard", "Grave"], ["exile", "Exile"], ["battlefield", "Play"]];
const TAKE_DEST = [["hand", "Hand"], ["battlefield", "Play"], ["graveyard", "Grave"], ["exile", "Exile"], ["top", "Lib. top"], ["bottom", "Lib. bottom"]];

// Cards currently turned over in `seat`'s library, in the order they were revealed.
const revealedBy = (view, seat) =>
  Object.entries(view.objects)
    .filter(([, o]) => o.zone === "library" && o.owner === seat && o.facts?.revealed?.value !== undefined)
    .map(([id]) => read(view, id))
    .sort((a, b) => a.revealed - b.revealed);

const labelOf = (c) => (c.down ? c.known || "Face down" : c.name);
const matches = (c, q) => !q || labelOf(c).toLowerCase().includes(q) || c.knownTypes.join(" ").toLowerCase().includes(q);
// Once the game is over a card is only looked at.
const cardTile = (c, controls = "") =>
  `<div class="it"><div class="card" role="img" aria-label="${esc(labelOf(c))}">${knownFace(c)}</div>${controls && !ui.over ? `<div class="where">${controls}</div>` : ""}</div>`;

// Cached undo_info answers for cards shown in pile browsers.
const undoCache = new Map();
function undoButton(id) {
  const key = JSON.stringify([ui.view.objects[id], ui.view.moment]);
  const cached = undoCache.get(id);
  if (cached?.key !== key) {
    undoCache.set(id, { key, info: null });
    ask(id).then((info) => {
      if (undoCache.get(id)?.key !== key) return;
      if (info.reason === "lost") return undoCache.delete(id);
      undoCache.set(id, { key, info });
      if (mode?.kind === "browse") paintBrowse();
    });
  }
  const info = undoCache.get(id)?.info;
  return `<button data-undo-card="${id}" ${info?.ok ? tip("Undo", info.text) : "disabled"}>Undo</button>`;
}

// ---- modal dialog: look, browse (graveyard/exile/command/own search), and own reveal ----
let mode = null;

function openDlg(html) {
  pop.hidden = true;
  $("#peek").hidden = true;
  dlg.innerHTML = html;
  if (!dlg.open) dlg.showModal();
}

function closeDlg() {
  mode = null;
  dlg.innerHTML = "";
  if (dlg.open) dlg.close();
}

function renderLook() {
  const { order, to } = mode;
  const items = order
    .map((id, idx) => {
      if (!ui.view.objects[id]) return "";
      const c = read(ui.view, id);
      const buttons =
        LOOK_DEST.map(([dest, label]) => `<button class="${to[id] === dest ? "on" : ""}" data-dest="${dest}" data-i="${id}">${label}</button>`).join("") +
        `<button data-shift="-1" data-i="${id}" aria-label="Move left"${idx === 0 ? " disabled" : ""}>←</button>` +
        `<button data-shift="1" data-i="${id}" aria-label="Move right"${idx === order.length - 1 ? " disabled" : ""}>→</button>`;
      return cardTile(c, buttons);
    })
    .join("");
  openDlg(
    `<h3>Top ${order.length} of your library</h3><p>The leftmost card kept on top is drawn first. Only you see these.</p><div class="grid">${items}</div><div class="foot"><button data-close>Cancel</button><button class="go" data-ok>Done</button></div>`,
  );
}

async function openLook(n) {
  const you = ui.view.you, left = pile(ui.view, "library", you).length, count = Math.min(n, left);
  if (!count) return hint("Your library is empty.");
  const reply = await play.look(count);
  if (!reply.ok) return;
  const ids = pile(ui.view, "library", you).slice(-count).reverse().filter(Boolean).map((c) => c.id);
  if (!ids.length) return;
  mode = { kind: "look", order: ids, to: Object.fromEntries(ids.map((id) => [id, "top"])) };
  renderLook();
}

function browseGrid(zone, seat, q, withUndo) {
  const cards = pile(ui.view, zone, seat).filter(Boolean).toReversed().filter((c) => matches(c, q));
  const dests = TAKE_DEST.filter(([z]) => z !== zone);
  return (
    cards
      .map((c) => {
        const buttons = dests.map(([dest, label]) => `<button data-take="${dest}" data-i="${c.id}">${label}</button>`).join("") + (withUndo ? undoButton(c.id) : "");
        const waits = zone === "exile" && castable(c) ? `<button class="go" data-take="battlefield" data-i="${c.id}">Cast it</button>` : "";
        const ability = zone === "library" ? "" : `<button data-ability="${c.id}">Ability</button>`;
        return cardTile(c, waits + buttons + ability);
      })
      .join("") || "<p>No cards.</p>"
  );
}

function paintBrowse() {
  const grid = dlg.querySelector(".grid");
  if (grid && mode?.kind === "browse") paint(grid, browseGrid(mode.zone, mode.seat, mode.q, !mode.search));
}

function openBrowse(title, zone, seat, search = false) {
  mode = { kind: "browse", title, zone, seat, search, q: "" };
  openDlg(
    `<h3>${esc(title)}</h3><input class="filter" id="q" placeholder="name or type" aria-label="Filter" autofocus><div class="grid"></div><div class="foot">${search ? `<label><input type="checkbox" id="shuf" checked> Shuffle when I close this</label>` : ""}<button class="go" data-finish>Close</button></div>`,
  );
  paintBrowse();
  dlg.querySelector("#q").oninput = (event) => {
    if (mode?.kind !== "browse") return;
    mode.q = event.target.value.toLowerCase();
    paintBrowse();
  };
}

async function openSearch() {
  const you = ui.view.you;
  if (!pile(ui.view, "library", you).length) return hint("Your library is empty.");
  const reply = await play.look(null);
  if (!reply.ok) return;
  openBrowse("Search your library", "library", you, true);
}

function renderOwnReveal(cards) {
  const you = ui.view.you;
  const more = pile(ui.view, "library", you).length > cards.length;
  const items = cards.map((c) => cardTile(c)).join("");
  if (mode?.kind !== "until" || !dlg.open) {
    mode = { kind: "until" };
    openDlg(
      `<h3>Reveal until you stop</h3><p>Everyone sees these. The rest go to the bottom in a random order.</p><div class="grid"></div><div class="foot"><button data-more>Reveal another</button><button class="go" data-keep="play">Play the last one</button><button class="go" data-keep="hand">Last one to hand</button><button data-keep="rest">Keep none</button></div>`,
    );
  }
  paint(dlg.querySelector(".grid"), items);
  dlg.querySelector("[data-more]").disabled = !more;
}

async function openReveal() {
  const you = ui.view.you;
  const current = revealedBy(ui.view, you);
  if (current.length) return renderOwnReveal(current);
  if (!pile(ui.view, "library", you).length) return hint("Your library is empty.");
  await play.reveal();
}

dlg.addEventListener("cancel", (event) => {
  if (mode?.kind === "until") event.preventDefault();
});

dlg.addEventListener("close", () => {
  if (dlg.open) return;
  mode = null;
  dlg.innerHTML = "";
});

dlg.addEventListener("click", (event) => {
  const b = event.target.closest("button");
  if (!b || !mode) return;
  if (b.dataset.close !== undefined) return closeDlg();
  if (mode.kind === "look") {
    if (b.dataset.dest) {
      mode.to[Number(b.dataset.i)] = b.dataset.dest;
      return renderLook();
    }
    if (b.dataset.shift) {
      const id = Number(b.dataset.i), at = mode.order.indexOf(id), to = at + Number(b.dataset.shift);
      if (mode.order[to] !== undefined) [mode.order[at], mode.order[to]] = [mode.order[to], mode.order[at]];
      return renderLook();
    }
    if (b.dataset.ok !== undefined) {
      const sent = mode.order.filter((id) => ui.view.objects[id]?.zone === "library").map((id) => [id, mode.to[id]]);
      closeDlg();
      play.send(sent);
    }
    return;
  }
  if (mode.kind === "browse") {
    if (b.dataset.take) {
      const dest = b.dataset.take, id = Number(b.dataset.i);
      if (mode.zone === "library") play.send([[id, dest]]);
      else if (dest === "battlefield") {
        // The browser would lie over the choice, and over what is cast.
        if (play.card(id).second || castable(play.card(id))) closeDlg();
        playing(id, undefined, [event.clientX, event.clientY]);
      }
      else if (dest === "top" || dest === "bottom") play.move([id], "library", { place: dest });
      else play.move([id], dest);
      return;
    }
    if (b.dataset.ability) {
      closeDlg();
      return play.ability(Number(b.dataset.ability));
    }
    if (b.dataset.undoCard) return play.undo([Number(b.dataset.undoCard)]);
    if (b.dataset.finish !== undefined) {
      const shuf = mode.search && dlg.querySelector("#shuf")?.checked;
      const seat = mode.seat;
      closeDlg();
      if (shuf) play.shuffle(seat);
    }
    return;
  }
  if (mode.kind === "until") {
    if (b.dataset.more !== undefined) return play.reveal();
    if (b.dataset.keep) {
      const keep = b.dataset.keep;
      if (keep === "play") {
        const last = revealedBy(ui.view, ui.view.you).at(-1);
        play.stop(last?.spell ? "stack" : "battlefield");
      } else play.stop(keep);
    }
  }
});

// ---- non-modal live windows: other players' reveals and cards shown to you ----
const wins = new Map(); // key -> { key, kind, seat, cards?, q?, shuf?, first? }
const winEls = new Map(); // key -> HTMLElement
const dismissedReveal = new Map(); // seat -> first revealed seq

function winTitle(win) {
  const name = who(ui.view, win.seat);
  if (win.kind === "reveal") return `${name} is revealing`;
  if (win.kind === "library") return `${name}'s library`;
  if (win.kind === "hand") return `${name}'s hand`;
  return `Shown by ${name}`;
}

function winGrid(win) {
  if (win.kind === "reveal") {
    return revealedBy(ui.view, win.seat).map((c) => cardTile(c)).join("") || "<p>No cards.</p>";
  }
  if (win.kind === "library") {
    return browseGrid("library", win.seat, win.q ?? "", false);
  }
  if (win.kind === "hand") {
    return pile(ui.view, "hand", win.seat).filter(Boolean).map((c) => cardTile(c)).join("") || "<p>No cards.</p>";
  }
  const seen = new Set();
  const cards = (win.cards ?? [])
    .map((id) => now(id))
    .filter((id) => !seen.has(id) && ui.view.objects[id] && seen.add(id))
    .map((id) => read(ui.view, id));
  return cards.map((c) => cardTile(c)).join("") || "<p>No cards.</p>";
}

function renderWindows() {
  for (const [key, el] of winEls) {
    if (!wins.has(key)) {
      el.remove();
      winEls.delete(key);
    }
  }
  for (const [key, win] of wins) {
    let el = winEls.get(key);
    if (!el) {
      el = document.createElement("section");
      el.className = "win";
      el.dataset.win = key;
      el.dataset.kind = win.kind;
      el.dataset.seat = String(win.seat);
      const filter = win.kind === "library" ? `<input class="filter" placeholder="name or type" aria-label="Filter">` : "";
      const shuf = win.kind === "library" ? `<label><input type="checkbox" data-shuf> Shuffle when I close this</label>` : "";
      el.innerHTML = `<h3>${esc(winTitle(win))}</h3>${filter}<div class="grid"></div><div class="foot">${shuf}<button class="go" data-close-win>Close</button></div>`;
      windows.append(el);
      winEls.set(key, el);
    }
    paint(el.querySelector("h3"), esc(winTitle(win)));
    paint(el.querySelector(".grid"), winGrid(win));
    if (ui.over) el.querySelector("[data-shuf]")?.closest("label").remove();
  }
}

function closeWin(key) {
  const win = wins.get(key);
  if (!win) return;
  if (win.kind === "reveal") dismissedReveal.set(win.seat, win.first);
  const shouldShuffle = win.kind === "library" && win.shuf;
  wins.delete(key);
  renderWindows();
  if (shouldShuffle) play.shuffle(win.seat);
}

windows.addEventListener("input", (event) => {
  const input = event.target.closest(".filter");
  if (!input) return;
  const win = wins.get(input.closest(".win").dataset.win);
  if (!win) return;
  win.q = input.value.toLowerCase();
  renderWindows();
});

windows.addEventListener("change", (event) => {
  const check = event.target.closest("[data-shuf]");
  if (!check) return;
  const win = wins.get(check.closest(".win").dataset.win);
  if (win) win.shuf = check.checked;
});

windows.addEventListener("click", (event) => {
  const el = event.target.closest(".win");
  if (!el) return;
  const key = el.dataset.win;
  const b = event.target.closest("button");
  if (!b) return;
  if (b.dataset.closeWin !== undefined) return closeWin(key);
  if (b.dataset.take) play.send([[Number(b.dataset.i), b.dataset.take]]);
});

shown.push((info) => {
  if (!ui.view) return;
  const key = `show:${info.kind}:${info.by}`;
  if (info.kind === "library") {
    if (!wins.has(key)) wins.set(key, { key, kind: "library", seat: info.by, q: "", shuf: false });
  } else if (info.kind === "hand") {
    wins.set(key, { key, kind: "hand", seat: info.by });
  } else {
    wins.set(key, { key, kind: "cards", seat: info.by, cards: [...info.cards] });
  }
  renderWindows();
});

// ---- pile menu and clicks ----
function openLibraryMenu(spot) {
  const you = ui.view.you;
  if (!pile(ui.view, "library", you).length) return hint("Your library is empty.");
  const html =
    `<h4>Your library</h4>` +
    `<div class="row"><button data-lib="draw">Draw</button><button data-lib="draw7">Draw 7</button></div>` +
    `<div class="row"><em>Look at the top</em>${[1, 2, 3, 4, 5, 7].map((n) => `<button data-look="${n}">${n}</button>`).join("")}</div>` +
    `<div class="row"><button data-lib="search">Search</button><button data-lib="until">Reveal until…</button><button data-lib="shuffle">Shuffle</button></div>` +
    showRow("Show to", "data-show-lib");
  openPop(html, spot, (event, close) => {
    const b = event.target.closest("button");
    if (!b) return;
    close();
    if (b.dataset.look) return openLook(Number(b.dataset.look));
    if (b.dataset.showLib !== undefined) {
      return play.show("library", b.dataset.showLib === "all" ? null : Number(b.dataset.showLib));
    }
    const actions = {
      draw: () => play.draw(1),
      draw7: () => play.draw(7),
      search: openSearch,
      until: openReveal,
      shuffle: () => play.shuffle(you),
    };
    actions[b.dataset.lib]?.();
  });
}

addEventListener("click", (event) => {
  if (!ui.view || ui.aiming) return;
  const hand = event.target.closest("[data-hand]");
  if (hand) {
    pop.hidden = true;
    const seat = Number(hand.dataset.hand);
    if (!pile(ui.view, "hand", seat).some(Boolean)) return hint(`Only ${who(ui.view, seat)} can see those.`);
    const key = `show:hand:${seat}`;
    wins.set(key, { key, kind: "hand", seat });
    return renderWindows();
  }
  const stack = event.target.closest(".pile");
  if (!stack) return;
  const [zone, rawSeat] = stack.dataset.pile.split(":"), seat = Number(rawSeat), you = ui.view.you;
  if (zone === "command" && seat === you) return;
  pop.hidden = true;
  if (zone === "library") {
    if (seat === you) return openLibraryMenu([event.clientX, event.clientY]);
    if (!pile(ui.view, "library", seat).some(Boolean)) return hint(`Only ${who(ui.view, seat)} can see those.`);
    const key = `show:library:${seat}`;
    if (!wins.has(key)) wins.set(key, { key, kind: "library", seat, q: "", shuf: false });
    return renderWindows();
  }
  openBrowse(`${who(ui.view, seat)}: ${LABEL[zone]}`, zone, seat);
});

// ---- keys and live sync ----
keys.push({
  key: "l",
  says: "Look at the top two cards of your library",
  run: (event) => {
    if (!ui.view || event.ctrlKey || event.metaKey || event.altKey) return;
    event.preventDefault();
    openLook(2);
    return true;
  },
});

keys.push({
  key: "Escape",
  says: "Close or let go",
  run: () => {
    if (dlg.open) return false;
    const last = [...wins.keys()].at(-1);
    if (!last) return false;
    closeWin(last);
    return true;
  },
});

drawn.push(() => {
  const view = ui.view;
  if (!view) return;
  // Keep your own reveal open across updates and reloads, and close when stopped.
  const own = revealedBy(view, view.you);
  if (own.length && !ui.over) renderOwnReveal(own);
  else if (mode?.kind === "until") closeDlg();
  if (mode?.kind === "browse") paintBrowse();

  // Keep other players' live reveals in sync.
  for (const seat of ui.others) {
    const rev = revealedBy(view, seat);
    const key = `reveal:${seat}`;
    if (rev.length) {
      const first = rev[0].revealed;
      if (dismissedReveal.get(seat) !== first) {
        if (!wins.has(key)) wins.set(key, { key, kind: "reveal", seat, first });
        else wins.get(key).first = first;
      }
    } else {
      dismissedReveal.delete(seat);
      wins.delete(key);
    }
  }
  renderWindows();
});
