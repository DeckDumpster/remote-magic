// The draft mock-up: setting up, drafting packs or cards, building, and the pull list. All of it lives in this page.
import { DATA } from "./data.js";
import { BASICS, Booster, boosters, build, EACH, favourites, lands, most, orderOf, part, shuffle, Solomon, worthOf } from "./rules.js";

const app = document.querySelector("#app"), dlg = document.querySelector("#dlg"), peek = document.querySelector("#peek"), toast = document.querySelector("#toast"), mock = document.querySelector("#mock");
const PACKS = DATA.packs.packs;
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
const art = (img) => img.replace("/normal/", "/art_crop/");
const back = (img) => img.replace("/front/", "/back/");
const fresh = () => ({ at: "setup", cube: "packs", seats: 2, out: 5, by: "random", how: "order", order: "snake", way: "solomon", each: 3, picks: 1, finished: new Set(), owner: {}, log: "", ticks: new Set(), putback: false, sort: "number", who: "all" });
let S = fresh(), timers = [], playAll = false, parked = [];
// Drafting alone against bots: what the cube's boosters give each player, by how many players there are. Four would get too few.
const ALONE = { 2: { bots: 2, each: 3 }, 3: { bots: 1, each: 3 } };
const own = () => S.cube === "cards" && S.way === "quick";
const WAYS = { solomon: "Solomon", booster: "Booster draft", pick2: "Pick-2", quick: "Quick draft" };
// Booster draft takes one card at a time and pick-2 takes two; a quick draft takes either.
const taking = () => (S.way === "pick2" ? 2 : own() ? S.picks : 1);
const later = (ms, run) => timers.push(setTimeout(run, ms));
const still = () => { timers.forEach(clearTimeout); timers = []; };
const name = (seat) => (seat === 0 ? "You" : S.seats === 2 ? "Friend" : `Friend ${seat}`);
const whose = (seat) => (seat === 0 ? "Your" : `${name(seat)}’s`);
const chip = (seat, cls = "", text = name(seat)) => `<span class="chip ${cls}" style="--p:var(--p${seat})">${esc(text)}</span>`;
const say = (text) => { toast.textContent = text; toast.classList.add("on"); clearTimeout(say.t); say.t = setTimeout(() => toast.classList.remove("on"), 3200); };
const face = (card, qty = 1) => `<div class="card"><b>${esc(card.name)}</b><img src="${card.img}" alt="${esc(card.name)}" loading="lazy">${qty > 1 ? `<em>×${qty}</em>` : ""}</div>`;
const KINDS = ["Creature", "Planeswalker", "Instant", "Sorcery", "Artifact", "Enchantment", "Land"];
const kind = (card) => KINDS.find((k) => card.type.split(" // ")[0].includes(k)) ?? "Other";
const plural = { Sorcery: "Sorceries" };
const total = (cards) => cards.reduce((n, c) => n + (c.qty ?? 1), 0);
const byKind = (cards, draw) => KINDS.map((k) => [k, cards.filter((c) => kind(c) === k)]).filter(([, list]) => list.length)
  .map(([k, list]) => `<h3>${plural[k] ?? `${k}s`} · ${total(list)}</h3>${draw(list)}`).join("");
const seg = (key, options) => `<div class="seg">${options.map(([value, label, off]) => `<button data-set="${key}" data-value="${value}" aria-pressed="${String(S[key]) === String(value)}"${off ? ` disabled title="${off}"` : ""}>${label}</button>`).join("")}</div>`;

// ---- setting up
function wrong() {
  if (S.cube === "cards") { if (own()) return ALONE[S.seats] ? "" : "A quick draft is for two or three: four would get too few cards each. Pass boosters instead."; const n = S.seats * S.each, can = most(DATA.cards.cards); return S.way !== "solomon" && n > can ? `That’s ${n} boosters, and the cube makes ${can}.` : ""; }
  const need = S.seats * EACH, laid = S.out === "all" ? PACKS.length : Number(S.out);
  return laid < need ? `${S.seats} players take ${EACH} packs each, so lay out at least ${need}.` : "";
}
function setup() {
  const packs = S.cube === "packs", no = wrong();
  const cover = (key, img, title, text) => `<button class="cube" data-set="cube" data-value="${key}" aria-pressed="${S.cube === key}"><i style="background-image:url(${art(img)})"></i><b>${esc(title)}</b><span>${text}</span></button>`;
  const rows = packs
    ? `<span>Players</span>${seg("seats", [[2, "2"], [3, "3"], [4, "4"]])}
       <span>Packs laid out</span>${seg("out", [[5, "5"], [7, "7"], [9, "9"], ["all", `All ${PACKS.length}`]])}
       ${S.out === "all" ? "" : `<span>Which ones</span>${seg("by", [["random", "At random"], ["host", "I choose them"]])}`}
       <span>Taken</span>${seg("how", [["order", "In turns"], ["free", "Whoever’s first"], ["dealt", "Dealt at random"]])}
       ${S.how === "order" ? `<span>Turns go</span><div class="row">${seg("order", [["snake", "Snake"], ["turns", "Round and round"]])}<div class="order">${orderOf(S.order, S.seats).map((s) => `<span class="chip" style="--p:var(--p${s})">${["1st", "2nd", "3rd", "4th"][s]}</span>`).join("")}</div></div>` : ""}`
    : `<span>Draft</span>${seg("way", Object.entries(WAYS))}${S.way === "solomon"
      ? `<span>Players</span><p>2</p><span>Cards</span><p>80, in ten rounds of 8. One of you makes two piles, the other takes one.</p>`
      : own() ? `<span>Players</span>${seg("seats", [[2, "2"], [3, "3"]])}<span>Cards taken each time</span>${seg("picks", [[1, "1"], [2, "2"]])}${ALONE[S.seats] ? `<span>How it goes</span><p>Each of you drafts alone, whenever you like, against ${ALONE[S.seats].bots === 1 ? "a bot" : `${ALONE[S.seats].bots} bots`}, from ${ALONE[S.seats].each} boosters a seat. Then you play each other. No card of your cube is in two drafts.</p>` : ""}`
      : `<span>Players</span>${seg("seats", [[2, "2"], [3, "3"], [4, "4"]])}<span>Boosters each</span>${seg("each", [[3, "3"], [4, "4"], [5, "5"]])}<span>How it goes</span><p>Take ${taking() === 1 ? "one card" : "two cards"}, pass the rest. Only the players, no bots.</p>`}`;
  const under = parked.map((d, i) => { const [line, mine] = standing(d); return `<button class="under" data-resume="${i}"><b>${esc(title(d))}</b><span class="${mine ? "mine-now" : ""}">${line}</span></button>`; }).join("");
  app.innerHTML = `${under ? `<section class="panel setup"><h1>Drafts under way</h1>${under}</section>` : ""}<section class="panel setup"><h1>Start a draft</h1>
    <div class="cubes">${cover("packs", PACKS[4].face, DATA.packs.name, `${PACKS.length} packs of 20`)}${cover("cards", DATA.cards.cards.find((c) => c.name.startsWith("Bloodline Keeper")).img, DATA.cards.name, `${total(DATA.cards.cards)} cards`)}</div>
    <div class="set">${rows}</div>${no ? `<p class="refused" role="alert">${no}</p>` : ""}
    <div class="row"><p class="grow">${packs ? "Each player ends with two packs, shuffled together." : "Each player builds 40 cards from what they take."}</p><button class="go big" data-do="start"${no ? " disabled" : ""}>Start</button></div></section>`;
}

// Where a draft stands, and whether it waits for you.
function standing(d) {
  const keep = S; S = d;
  const pick = d.at === "board" ? turn() : d.at === "solomon" || d.at === "booster" ? d.d.turn : 0;
  const line = d.at === "done" ? (waiting().length ? `Your deck is saved. Waiting for ${waiting().map((s) => name(s).toLowerCase()).join(", ")}` : "Everyone is done") : d.at === "build" ? "Build your deck" : own() ? `Booster ${d.d.round + 1} of ${d.d.rounds}, pick ${d.d.pickNo}. Nobody is waiting for you` : pick === 0 || pick === null ? "Your move" : `Waiting for ${name(pick).toLowerCase()}`;
  S = keep; return [line, d.at !== "done" && (pick === 0 || pick === null)];
}
// ---- drafting packs
const sizeOut = () => (S.out === "all" ? PACKS.length : Number(S.out));
function startPacks() {
  S.owner = {}; S.pick = 0; S.log = "";
  S.first = Math.floor(Math.random() * S.seats); S.turns = orderOf(S.order, S.seats, S.first);
  if (S.out !== "all" && S.by === "host") { S.laid = []; S.at = "lay"; return draw(); }
  S.laid = S.out === "all" ? PACKS : shuffle(PACKS).slice(0, sizeOut());
  begin();
}
function begin() {
  S.at = "board";
  if (S.how === "dealt") shuffle(S.laid).slice(0, S.seats * EACH).forEach((pack, i) => (S.owner[pack.id] = i % S.seats));
  draw(); friends();
}
const has = (seat) => PACKS.filter((p) => S.owner[p.id] === seat);
const finished = () => Object.keys(S.owner).length === S.seats * EACH;
const turn = () => (S.how === "order" && !finished() ? S.turns[S.pick] : null);
// The seat this page would take a pack for, or null when it may not take one.
const taker = () => (finished() ? null : S.how === "order" ? (turn() === 0 || playAll ? turn() : null) : has(0).length < EACH ? 0 : playAll ? [1, 2, 3].find((s) => s < S.seats && has(s).length < EACH) : null);
function takePack(id, seat) {
  if (S.owner[id] !== undefined || finished() || has(seat).length >= EACH) return;
  S.owner[id] = seat; S.pick++;
  const pack = PACKS.find((p) => p.id === id);
  S.log = `${name(seat)} took ${pack.name}`;
  if (dlg.open && dlg.dataset.pack) openPack(Number(dlg.dataset.pack));
  draw(); friends();
}
const left = () => S.laid.filter((p) => S.owner[p.id] === undefined);
function friends() {
  still(); if (S.at !== "board" || finished() || playAll) return;
  const seat = S.how === "order" ? turn() : shuffle([1, 2, 3].filter((s) => s < S.seats && has(s).length < EACH))[0];
  if (!seat) return;
  later(S.how === "order" ? 1500 : 3500 + Math.random() * 3500, () => takePack(shuffle(left())[0].id, seat));
}
const packTile = (pack) => {
  const seat = S.owner[pack.id], taken = seat !== undefined;
  return `<button class="pack ${taken ? "took" : ""} ${S.at === "lay" && S.laid.includes(pack) ? "chosen" : ""}" data-pack="${pack.id}"${taken ? ` style="--p:var(--p${seat})"` : ""}><i style="background-image:url(${art(pack.face)})"></i>${taken ? `<em>${name(seat)}</em>` : ""}<b>${esc(pack.name)}</b><span>${esc(pack.text)}</span></button>`;
};
function lay() {
  const n = sizeOut(), more = n - S.laid.length;
  app.innerHTML = `<div class="top"><div class="turn me">Choose ${n} packs to lay out</div><p class="grow">${more ? `${more} more` : "That’s all of them"}. Open a pack to see its cards.</p><button class="go" data-do="laid"${more ? " disabled" : ""}>Lay them out</button></div><div class="board">${PACKS.map(packTile).join("")}</div>`;
}
function board() {
  const now = turn(), done = finished();
  const line = done ? "Everyone has their packs" : now === null ? (taker() === null ? "Waiting for the others" : `Take any pack${taker() ? `, for ${name(taker())}` : ""}`) : now === 0 ? "Your pick" : playAll ? `Pick for ${name(now)}` : `${name(now)} is picking…`;
  app.innerHTML = `<div class="top"><div class="turn ${taker() !== null || done ? "me" : ""}" role="status">${line}</div>
      <div class="order grow">${S.how === "order" ? S.turns.map((s, i) => chip(s, i < S.pick ? "done" : i === S.pick ? "now" : "")).join("") : ""}</div>
      <p>${esc(done ? "" : S.log)}</p>${done ? `<button class="go big" data-do="finish">See the decks</button>` : ""}</div>
    <div class="seats">${seatsRow()}</div><div class="board">${S.laid.map(packTile).join("")}</div>`;
}
const seatsRow = () => Array.from({ length: S.seats }, (_, s) => `<div class="seat ${turn() === s ? "now" : ""}" style="--p:var(--p${s})"><b>${name(s)}</b>${Array.from({ length: EACH }, (_, i) => { const p = has(s)[i]; return `<div class="slot ${p ? "full" : ""}">${p ? esc(p.name) : "A pack"}</div>`; }).join("")}</div>`).join("");
function openPack(id) {
  const pack = PACKS.find((p) => p.id === id), seat = S.owner[id], laying = S.at === "lay", chosen = laying && S.laid.includes(pack);
  const act = laying ? `<button class="go" data-lay="${id}"${!chosen && S.laid.length >= sizeOut() ? " disabled" : ""}>${chosen ? "Put it back" : "Lay this one out"}</button>`
    : seat !== undefined ? chip(seat, "", `${name(seat)} ${seat ? "has" : "have"} this pack`)
    : S.at !== "board" ? "" : `<button class="go" data-take="${id}"${taker() === null ? " disabled" : ""}>${taker() === null ? "Not your pick yet" : taker() ? `Take it for ${name(taker())}` : "Take this pack"}</button>`;
  const top = dlg.querySelector(".db")?.scrollTop ?? 0, same = dlg.dataset.pack === String(id);
  dlg.dataset.pack = id;
  dlg.innerHTML = `<div class="dh"><h1>${esc(pack.name)}</h1><p>${esc(pack.text)}</p></div><div class="db">${byKind(pack.cards, (list) => `<div class="cards">${list.sort((a, b) => a.cmc - b.cmc).map((c) => face(c, c.qty)).join("")}</div>`)}</div><div class="df"><button data-do="close">Close</button>${act}</div>`;
  if (!dlg.open) dlg.showModal();
  dlg.querySelector(".db").scrollTop = same ? top : 0;
}

// ---- drafting cards
function startCards() {
  const first = Math.floor(Math.random() * 2);
  if (S.way === "solomon") S.seats = 2;
  S.held = new Set(); S.log = "";
  if (own()) {
    const { bots, each } = ALONE[S.seats], size = (bots + 1) * each, all = boosters(DATA.cards.cards, size * S.seats);
    playAll = false; S.shares = Array.from({ length: S.seats }, (_, s) => all.slice(s * size, (s + 1) * size));
    S.d = new Booster(S.shares[0], bots + 1, taking()); S.at = "booster";
    return draw();
  }
  S.d = S.way === "solomon" ? new Solomon(shuffle(boosters(DATA.cards.cards, 6).flat()).slice(0, 80), first) : new Booster(boosters(DATA.cards.cards, S.seats * S.each), S.seats, taking());
  S.at = S.way === "solomon" ? "solomon" : "booster"; S.log = ""; S.held = new Set();
  draw(); friendCards();
}
const drafted = () => { S.held = new Set(); if (S.d.over) return toBuild(); draw(); friendCards(); };
const many = (n) => (n === 1 ? "1 card" : `${n} cards`);
function choose(pile) {
  const d = S.d, who = d.turn;
  S.log = `${name(who)} took ${many(d.piles[pile].length)}, ${name(d.splitter).toLowerCase()} got ${d.piles[1 - pile].length}`;
  d.choose(pile); drafted();
}
// One move of a friend's seat.
function friendMove(seat) {
  const d = S.d, have = d.taken[seat];
  if (S.at === "booster") return d.pick(seat, favourites(d.hands[seat], have, d.need));
  if (!d.piles) return d.split(part(d.cards, d.taken[1 - seat]));
  S.log = ""; const pile = worthOf(d.piles[0], have) >= worthOf(d.piles[1], have) ? 0 : 1;
  S.log = `${name(seat)} took ${many(d.piles[pile].length)}, ${name(d.splitter).toLowerCase()} got ${d.piles[1 - pile].length}`;
  d.choose(pile);
}
function friendCards() {
  still(); if (!["solomon", "booster"].includes(S.at) || playAll || S.d.turn === 0) return;
  later(own() ? 0 : S.at === "solomon" ? 1800 : 500, () => { friendMove(S.d.turn); drafted(); });
}
const COLS = [["0–1", (c) => c.cmc <= 1], ["2", (c) => c.cmc === 2], ["3", (c) => c.cmc === 3], ["4", (c) => c.cmc === 4], ["5", (c) => c.cmc === 5], ["6+", (c) => c.cmc >= 6]];
const colour = (c) => (c.colors.length === 1 ? "WUBRG".indexOf(c.colors[0]) : 5 + !c.colors.length);
const columns = (cards) => `<div class="mine">${COLS.map(([label, is]) => { const list = cards.filter((c) => is(c) && kind(c) !== "Land"); return [label, list]; }).concat([["Lands", cards.filter((c) => kind(c) === "Land")]])
  .filter(([label, list]) => list.length || label !== "Lands").map(([label, list]) => `<div class="col"><h3>${label} · ${list.length}</h3>${list.sort((a, b) => colour(a) - colour(b)).map((c) => `<button class="cardb" data-card="${c.id}">${face(c)}</button>`).join("")}</div>`).join("")}</div>`;
const pickable = (c, attr, cls = "") => `<button class="cardb ${cls}" ${attr}="${c.id}" data-peek="${esc(c.img)}"${c.two ? " data-two" : ""}>${face(c)}</button>`;
const held = (seat, whole) => `<h2>${whose(seat)} cards, by cost · ${S.d.taken[seat].length}</h2>${S.d.taken[seat].length ? columns(S.d.taken[seat]) : `<p>${whole ?? "Nothing yet."}</p>`}`;
function solomon() {
  const d = S.d, me = d.turn === 0 || playAll, splitting = !d.piles, other = name(1 - d.turn);
  const piles = d.piles ?? [d.cards.filter((c) => !S.held.has(c.id)), d.cards.filter((c) => S.held.has(c.id))];
  const line = splitting ? (me ? `${d.turn ? `${name(d.turn)}: make` : "Make"} two piles` : `${name(d.turn)} is making two piles…`) : me ? `${d.turn ? `${name(d.turn)}: take` : "Take"} a pile` : `${name(d.turn)} is choosing a pile…`;
  const hide = splitting && !me;
  const pile = (cards, i) => `<section class="pile ${me && !splitting ? "at" : ""}"><h2>Pile ${i + 1}<span>${many(cards.length)}</span></h2><div class="fan">${cards.map((c) => (splitting ? pickable(c, "data-move") : `<div class="cardb" data-peek="${esc(c.img)}"${c.two ? " data-two" : ""}>${face(c)}</div>`)).join("")}</div>${me && !splitting ? `<div class="row"><button class="go" data-choose="${i}">Take pile ${i + 1}</button></div>` : ""}</section>`;
  app.innerHTML = `<div class="top"><div class="turn ${me ? "me" : ""}" role="status">${line}</div><p class="say grow">${esc(S.log)}</p><p>Round ${d.round + 1} of ${d.rounds}</p>${splitting && me ? `<button class="go" data-do="offer">Offer these piles</button>` : ""}</div>
    ${splitting && me ? `<p class="how">Click a card to move it to the other pile. ${esc(other)} ${other === "You" ? "take" : "takes"} whichever pile they like, and the other is ${d.turn ? `${name(d.turn).toLowerCase()}’s` : "yours"}.</p>` : ""}
    ${hide ? `<section class="pile one"><div class="fan">${d.cards.map((c) => `<div class="cardb" data-peek="${esc(c.img)}"${c.two ? " data-two" : ""}>${face(c)}</div>`).join("")}</div></section>` : `<div class="piles">${piles.map(pile).join("")}</div>`}
    ${held(0)}${held(1)}`.replace("whichever pile they like", other === "You" ? "whichever pile you like" : "whichever pile they like");
}
function booster() {
  const d = S.d, view = playAll ? d.turn : 0, waiting = Boolean(d.chosen[view]), hand = d.hands[view], n = d.need, next = (view + (d.round % 2 ? d.seats - 1 : 1)) % d.seats, to = own() ? (d.seats === 2 ? "the bot" : `bot ${next}`) : name(next).toLowerCase();
  app.innerHTML = `<div class="top bar2"><div class="turn ${waiting ? "" : "me"}" role="status">${waiting ? "Waiting for the others" : `${view ? `${name(view)}: take` : "Take"} ${many(n)}`}</div><p class="grow">Booster ${d.round + 1} of ${d.rounds}, pick ${d.pickNo}. The rest goes to ${esc(to)}.${own() ? " Take as long as you like." : ""}</p><button class="go" data-do="pick"${waiting || S.held.size !== n ? " disabled" : ""}>${n > 1 ? `Take these (${S.held.size} of ${n})` : "Take it"}</button></div>
    <div class="cards open">${hand.map((c) => pickable(c, "data-hold", S.held.has(c.id) ? "held" : "")).join("")}</div>${held(view)}`;
}

// ---- building
function toBuild() {
  still(); peek.hidden = true;
  S.at = "build"; S.main = new Set(S.d.taken[0].map((c) => c.id)); S.basics = Object.fromEntries(Object.keys(BASICS).map((c) => [c, 0])); S.own = false;
  const pools = own() ? S.shares.slice(1).map((share) => {
    const d = new Booster(share, ALONE[S.seats].bots + 1, taking());
    while (!d.over) d.pick(d.turn, favourites(d.hands[d.turn], d.taken[d.turn], d.need));
    return d.taken[0];
  }) : S.d.taken.slice(1);
  S.friends = pools.map((all) => { const ids = build(all), main = all.filter((c) => ids.includes(c.id)); return { main, side: all.filter((c) => !ids.includes(c.id)), basics: lands(main) }; });
  draw(); scrollTo(0, 0);
}
function builder() {
  const all = S.d.taken[0], main = all.filter((c) => S.main.has(c.id)), side = all.filter((c) => !S.main.has(c.id));
  if (!S.own) S.basics = lands(main);
  const land = Object.values(S.basics).reduce((a, b) => a + b, 0), n = main.length + land;
  const note = n >= 40 && land ? "" : main.length > 40 || !land ? `Cut to about 23 cards: click the ones you don’t want.` : `${40 - n} short of 40`;
  app.innerHTML = `<div class="buildbar row"><div class="count ${n === 40 && land ? "ok" : ""}">${n} cards</div><p>${main.length} drafted + ${land} basic lands${note ? `. ${note}` : ""}</p>
      <div class="lands grow">${Object.entries(BASICS).map(([c, title]) => `<div class="land"><img src="https://svgs.scryfall.io/card-symbols/${c}.svg" alt="${title}"><button data-land="${c}" data-by="-1" aria-label="One fewer ${title}">−</button><b>${S.basics[c]}</b><button data-land="${c}" data-by="1" aria-label="One more ${title}">+</button></div>`).join("")}${S.own ? `<button data-do="auto">Work out lands</button>` : ""}</div>
      <button class="go" data-do="built"${n < 40 || !land ? " disabled" : ""}>Done</button></div>
    <h2>In your deck · ${main.length}</h2>${columns(main)}<h2>Left out · ${side.length}</h2><div class="side">${side.length ? columns(side) : "<p>Click a card in your deck to leave it out. Click it again to bring it back.</p>"}</div>`;
}

// ---- finished: what was saved, and the pull list
const waiting = () => (own() && S.friends ? S.friends.map((_, i) => i + 1).filter((s) => !S.finished.has(s)) : []);
function decks() {
  if (S.cube === "packs") return Array.from({ length: S.seats }, (_, s) => ({ seat: s, packs: has(s), main: has(s).flatMap((p) => p.cards), side: [], basics: {} }));
  const all = S.d.taken[0];
  return [{ seat: 0, main: all.filter((c) => S.main.has(c.id)), side: all.filter((c) => !S.main.has(c.id)), basics: S.basics }, ...S.friends.map((f, i) => ({ seat: i + 1, ...f }))].filter((d) => !waiting().includes(d.seat));
}
const basicsOf = (deck) => Object.entries(deck.basics).filter(([, n]) => n).map(([c, n]) => [BASICS[c], n]);
const size = (deck) => total(deck.main) + basicsOf(deck).reduce((n, [, k]) => n + k, 0);
const title = (d = S) => (d.cube === "packs" ? `${DATA.packs.name} draft` : `${DATA.cards.name}, ${WAYS[d.way]}`);
function done() {
  app.innerHTML = `<div class="top"><h1 class="grow">${waiting().length ? "Your deck is ready" : "Ready to play"}</h1><button data-do="again">Draft again</button></div>
    <div class="panel handover"><div class="grow"><b>${S.kept?.size ? `Saved to deckdumpster: ${decks().every((d) => S.kept.has(d.seat)) ? "every deck so far" : "not all of it yet"}` : "Keep these decks"}</b><p>Save them in your deckdumpster and see which cards to pull for a game in person.</p></div><button class="go" data-do="pull">${decks().every((d) => S.kept?.has(d.seat)) ? "See the pull list" : "Save and pull"}</button></div>
    <div class="decks">${decks().map((d) => `<section class="panel deckc" style="--p:var(--p${d.seat})"><h2>${whose(d.seat)} deck · ${size(d)} cards</h2>
      ${d.packs ? d.packs.map((p) => `<button data-pack="${p.id}">${esc(p.name)}</button>`).join("") : `<p>${d.main.length} drafted, ${basicsOf(d).map(([n, k]) => `${k} ${n}`).join(", ")}</p>`}
      <div class="row">${d.seat === 0 ? `<button class="go" data-do="table">Take it to the table</button>` : ""}<button data-copy="${d.seat}">Copy the list</button></div></section>`).join("")}${waiting().map((s) => `<section class="panel deckc" style="--p:var(--p${s})"><h2>${whose(s)} deck</h2><p>Still drafting. It shows here when they finish.</p></section>`).join("")}</div>
    ${S.seats > 1 ? `<p>Each player sees this page, and takes their own deck to the table. Only you see the button to save and pull, because it’s your cube.</p>` : ""}`;
}
const listOf = (d) => { const counts = new Map(); d.main.forEach((c) => counts.set(c.name, (counts.get(c.name) ?? 0) + (c.qty ?? 1))); basicsOf(d).forEach(([n, k]) => counts.set(n, (counts.get(n) ?? 0) + k)); return [...counts].map(([n, k]) => `${k} ${n.split(" // ")[0]}`).join("\n"); };
const RARITIES = [["common", "Commons"], ["uncommon", "Uncommons"], ["rare", "Rares"], ["mythic", "Mythics"]];
function pullRows() {
  const shown = decks().filter((d) => S.who === "all" || d.seat === Number(S.who));
  if (S.cube === "packs") return shown.flatMap((d) => d.packs.map((p) => ({ key: `p${p.id}`, pack: p, seats: [[d.seat, 1]], n: 1 })));
  const rows = new Map();
  for (const d of shown) for (const c of [...d.main, ...(S.sides ? d.side : [])]) {
    const row = rows.get(c.name) ?? rows.set(c.name, { key: c.name, card: c, per: new Map(), n: 0 }).get(c.name);
    row.per.set(d.seat, (row.per.get(d.seat) ?? 0) + 1); row.n++;
  }
  return [...rows.values()].map((r) => ({ ...r, seats: [...r.per] })).sort((a, b) => (S.sort === "name" ? a.card.name.localeCompare(b.card.name) : a.card.number.localeCompare(b.card.number, "en", { numeric: true })));
}
// What deckdumpster shows first: the decks it was given and does not have yet.
function keep() {
  const fresh = decks().filter((d) => !S.kept?.has(d.seat));
  app.innerHTML = `<div class="crumb"><b>Decks</b> / <b>Drafts</b></div><h1>Save this draft</h1><p>${esc(title())}. ${S.kept?.size ? "Already saved decks stay as they are." : "The cards stay in your cube."}</p>
    <ul class="pull keep">${fresh.map((d) => `<li><div><span class="nm">${whose(d.seat)} deck<small>${d.packs ? d.packs.map((k) => esc(k.name)).join(" + ") : `${d.main.length} drafted, ${d.side.length} left out`}</small></span><b>${size(d)} cards</b></div></li>`).join("")}</ul>
    <div class="row"><span class="grow"></span><button data-do="back">Not now</button><button class="go" data-do="save">${fresh.length === 1 ? "Save 1 deck" : `Save ${fresh.length} decks`}</button></div>`;
}
function pull() {
  const rows = pullRows(), packs = S.cube === "packs", ticked = rows.filter((r) => S.ticks.has(r.key)).reduce((n, r) => n + r.n, 0), all = rows.reduce((n, r) => n + r.n, 0), unit = packs ? "packs" : "cards";
  const to = (r) => (S.putback ? (r.n > 1 ? `<span class="no">×${r.n}</span>` : "") : r.seats.map(([s, n]) => chip(s, "", n > 1 || r.n > 1 ? `${name(s)} ×${n}` : name(s))).join(""));
  const row = (r) => `<li><label><input type="checkbox" data-tick="${esc(r.key)}"${S.ticks.has(r.key) ? " checked" : ""}>${packs ? `<i style="background-image:url(${art(r.pack.face)})"></i><span class="nm">${esc(r.pack.name)}<small>20 cards</small></span>` : `<span class="no">${esc(r.card.number)}</span><span class="nm" data-peek="${esc(r.card.img)}"${r.card.two ? " data-two" : ""}>${esc(r.card.name)}<small>${esc(r.card.type.split(" // ")[0])}</small></span>`}<span class="to">${to(r)}</span></label></li>`;
  const ul = (list) => `<ul class="pull ${packs ? "packpull" : ""}">${list.map(row).join("")}</ul>`;
  const groups = packs || S.sort === "name" ? ul(rows) : RARITIES.map(([rarity, label]) => [label, rows.filter((r) => r.card.rarity === rarity)]).filter(([, l]) => l.length).map(([label, l]) => `<h2>${label}<span>${l.reduce((n, r) => n + r.n, 0)}</span></h2>${ul(l)}`).join("");
  const basics = packs || S.putback ? [] : decks().filter((d) => S.who === "all" || d.seat === Number(S.who)).map((d) => `<li><label><input type="checkbox" data-tick="b${d.seat}"${S.ticks.has(`b${d.seat}`) ? " checked" : ""}><span class="no"></span><span class="nm">${basicsOf(d).map(([n, k]) => `${k} ${n}`).join(", ")}</span><span class="to">${chip(d.seat)}</span></label></li>`);
  app.innerHTML = `<div class="crumb"><b>Decks</b> / <b>Drafts</b> / ${esc(title())}</div>
    <div class="row"><h1 class="grow">${S.putback ? "Put back" : "Pull list"}</h1>${seg("putback", [[false, "Pull"], [true, "Put back"]])}</div>
    <p>${S.putback ? `Everything from this draft, in the order your cube is kept.` : packs ? "Take these packs out of the cube. Each player shuffles their two together." : "Go through the cube once. Each line says whose pile the card goes to."}</p>
    <div class="tools"><div class="row">${seg("who", [["all", "All decks"], ...decks().map((d) => [d.seat, d.seat ? whose(d.seat) : "Yours"])])}${packs ? "" : seg("sort", [["number", "As it’s kept"], ["name", "Name"]])}<span class="grow"></span><b>${ticked} of ${all} ${unit}</b></div><div class="bar"><i style="width:${all ? (100 * ticked) / all : 0}%"></i></div></div>
    ${waiting().length ? `<p class="how2">${waiting().map(name).join(" and ")} ${waiting().length > 1 ? "haven’t" : "hasn’t"} finished drafting. Save the draft again then to add their cards.</p>` : ""}${groups}${basics.length ? `<h2>Basic lands, not from the cube</h2><ul class="pull">${basics.join("")}</ul>` : ""}
    <div class="row">${packs ? "" : `<button data-do="sides">${S.sides ? "Hide the cards left out" : "Add the cards left out"}</button>`}<span class="grow"></span><button data-do="back">Back to the draft</button></div>`;
}

// ---- drawing, and what a click does
const SCREENS = { setup, lay, board, solomon, booster, build: builder, done, keep, pull };
function draw() {
  const scrolls = [...app.querySelectorAll(".mine")].map((m) => m.scrollLeft);
  document.body.classList.toggle("dd", S.at === "pull" || S.at === "keep"); clearTimeout(resting); peek.hidden = true;
  SCREENS[S.at]();
  app.querySelectorAll(".mine").forEach((m, i) => (m.scrollLeft = scrolls[i] ?? 0));
  const drafting = S.at === "board" && !finished() || S.at === "solomon" || S.at === "booster";
  mock.innerHTML = `<span>Mock-up. ${DATA.note}</span>${drafting && !own() ? `<button data-do="all" aria-pressed="${playAll}">${playAll ? "Let friends pick for themselves" : "Play every seat myself"}</button><button data-do="skip">Finish the draft for me</button>` : drafting ? `<button data-do="skip">Finish the draft for me</button>` : waiting().length && S.at === "done" ? `<button data-do="friend">${name(waiting()[0])} finishes drafting</button>` : S.at === "build" ? `<button data-do="forme">Build it for me</button>` : ""}${["board", "solomon", "booster", "build", "done"].includes(S.at) ? `<button data-do="leave">Leave for now</button>` : ""}${S.at === "setup" ? "" : `<button data-do="over">Start over</button>`}`;
}
const go = (at) => { S.at = at; draw(); scrollTo(0, 0); };
const DO = {
  friend: () => { const s = waiting()[0]; S.finished.add(s); draw(); say(`${name(s)} has finished.`); },
  leave: () => { still(); playAll = false; parked.push(S); S = fresh(); go("setup"); },
  start: () => { scrollTo(0, 0); S.cube === "packs" ? startPacks() : startCards(); },
  laid: begin, close: () => dlg.close(), finish: () => go("done"), offer: () => { S.d.split(S.d.cards.filter((c) => !S.held.has(c.id)).map((c) => c.id)); S.held = new Set(); draw(); friendCards(); },
  pick: () => { const y = scrollY; S.d.pick(playAll ? S.d.turn : 0, [...S.held]); drafted(); if (!S.d.over) scrollTo(0, Math.min(y, 0)); },
  auto: () => { S.own = false; draw(); }, built: () => go("done"), pull: () => { S.kept ??= new Set(); go(decks().every((d) => S.kept.has(d.seat)) ? "pull" : "keep"); }, save: () => { decks().forEach((d) => S.kept.add(d.seat)); go("pull"); }, back: () => go("done"),
  sides: () => { S.sides = !S.sides; draw(); },
  table: () => say("On the real site this opens your table, with this deck in your seat."),
  again: () => { still(); S.finished = new Set(); S.kept = null; S.friends = null; S.ticks = new Set(); S.who = "all"; S.sides = false; go("setup"); },
  over: () => { still(); dlg.close(); S = fresh(); go("setup"); },
  all: () => { playAll = !playAll; still(); draw(); S.at === "board" ? friends() : friendCards(); },
  skip: () => {
    still();
    if (S.at !== "board") { while (!S.d.over) friendMove(S.d.turn); return toBuild(); }
    while (!finished()) { const seat = S.how === "order" ? turn() : [...Array(S.seats).keys()].find((s) => has(s).length < EACH); S.owner[shuffle(left())[0].id] = seat; S.pick++; }
    draw();
  },
  forme: () => { S.main = new Set(build(S.d.taken[0])); S.own = false; draw(); },
};
document.addEventListener("click", async (e) => {
  if (e.target === dlg) return dlg.close();
  const b = e.target.closest("button"); if (!b || b.disabled) return;
  const d = b.dataset;
  if (d.do) return DO[d.do]();
  if (d.set) { S[d.set] = d.value === "true" ? true : d.value === "false" ? false : /^\d+$/.test(d.value) ? Number(d.value) : d.value; if (d.set === "putback") S.ticks = new Set(); return draw(); }
  if (d.resume) { S = parked.splice(Number(d.resume), 1)[0]; go(S.at); return S.at === "board" ? friends() : friendCards(); }
  if (d.pack) return openPack(Number(d.pack));
  if (d.take) { dlg.close(); return takePack(Number(d.take), taker()); }
  if (d.lay) { const p = PACKS.find((x) => x.id === Number(d.lay)); S.laid = S.laid.includes(p) ? S.laid.filter((x) => x !== p) : [...S.laid, p]; dlg.close(); return draw(); }
  if (d.land) { S.own = true; S.basics = { ...S.basics, [d.land]: Math.max(0, S.basics[d.land] + Number(d.by)) }; return draw(); }
  if (d.move || d.hold) { const id = Number(d.move ?? d.hold); if (S.held.has(id)) S.held.delete(id); else { if (d.hold && S.held.size >= S.d.need) S.held.delete([...S.held][0]); S.held.add(id); } return draw(); }
  if (d.choose) return choose(Number(d.choose));
  if (d.card && S.at === "build") { const id = Number(d.card); S.main.has(id) ? S.main.delete(id) : S.main.add(id); return draw(); }
  if (d.copy) { await navigator.clipboard.writeText(listOf(decks()[Number(d.copy)])); say("Copied. It pastes into the table as it is."); }
});
document.addEventListener("change", (e) => { const k = e.target.dataset.tick; if (!k) return; e.target.checked ? S.ticks.add(k) : S.ticks.delete(k); const y = scrollY; draw(); scrollTo(0, y); document.querySelector(`[data-tick="${CSS.escape(k)}"]`)?.focus({ preventScroll: true }); });
dlg.addEventListener("close", () => delete dlg.dataset.pack);
// A card the mouse rests on is shown large, both sides of it if it has two. It waits, so as not to cover cards being sorted.
let resting;
document.addEventListener("mouseover", (e) => {
  clearTimeout(resting); peek.hidden = true;
  const at = e.target.closest?.("[data-peek],.col .cardb"); if (!at || !matchMedia("(hover:hover)").matches) return;
  const card = at.dataset.card ? S.d.taken.flat().find((c) => c.id === Number(at.dataset.card)) : { img: at.dataset.peek, name: "", two: "two" in at.dataset };
  const r = at.getBoundingClientRect(), wide = card.two ? 540 : 270;
  peek.innerHTML = face(card) + (card.two ? face({ ...card, img: back(card.img) }) : "");
  peek.className = card.two ? "two" : ""; resting = setTimeout(() => (peek.hidden = false), 450);
  peek.style.left = `${r.right + 12 + wide < innerWidth ? r.right + 12 : Math.max(8, r.left - wide - 12)}px`;
  peek.style.top = `${Math.max(8, Math.min(innerHeight - 440, r.top - 40))}px`;
});
draw();
