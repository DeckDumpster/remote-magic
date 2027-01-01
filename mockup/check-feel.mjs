// Exercises what check.mjs does not: dragging, the hand, effects, pointing, attaching and damage.
import { createRequire } from "node:module";
import { join } from "node:path";
// Each part has its own page, so they run side by side.
const { chromium } = createRequire(new URL("../../mtg-play/package.json", import.meta.url))("playwright-core");
const dir = process.argv[2] ?? ".", browser = await chromium.launch({ channel: "chrome" }), page = await browser.newPage({ viewport: { width: 1440, height: 800 } });
let bad = 0; const ok = (what, yes) => { console.log(`${yes ? "ok " : "BAD"} ${what}`); if (!yes) bad++; }, shot = (n) => page.screenshot({ path: join(dir, `feel-${n}.png`) });
const watch = (page) => page.setDefaultTimeout(45000) ?? page.on("pageerror", (e) => ok(`page error: ${e.message}`, false)); watch(page);
const slides = async () => { // a card stays where it is put, and nothing else moves
  const page = await browser.newPage({ viewport: { width: 1166, height: 784 } }), shot = (n) => page.screenshot({ path: join(dir, `slide-${n}.png`) }); watch(page);
  await page.goto("http://localhost:8090/?pace=0.15"); await page.click('[data-seats="4"]'); await page.click("#late"); await page.waitForLoadState("networkidle"); await page.waitForTimeout(600); await shot("start");
  const all = () => page.$$eval("#me .tile", (l) => Object.fromEntries(l.map((e) => [e.dataset.ids, [e.offsetLeft, e.offsetTop, e.offsetWidth]]))), el = (n) => page.locator(`#me .tile[aria-label="${n}"]`).first(), ids = (n) => el(n).getAttribute("data-ids");
  for (const [who, n] of [[1, "Cloud"], [2, "Sauron"], [3, "Vito"]]) { const l = await page.$$eval(`#opps .seat:nth-child(${who}) .tile:not(.worn)`, (l) => l.map((e) => { const r = e.getBoundingClientRect(); return [r.x, r.y, r.right, r.bottom, e.matches(".big")]; })), lap = l.some((a, i) => l.some((b, j) => j > i && a[0] < b[2] - 1 && b[0] < a[2] - 1 && a[1] < b[3] - 1 && b[1] < a[3] - 1)), w = Math.min(...l.filter((a) => a[4]).map((a) => a[2] - a[0])); ok(`${n}'s crowded creatures are ${w.toFixed(0)} px wide, none overlapping`, w > 62 && !lap); }
  const drag = async (n, dx, dy) => { const b = await el(n).boundingBox(), x = b.x + b.width / 2, y = b.y + b.height * 0.6; await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x + dx / 2, y + dy / 2, { steps: 3 }); await page.mouse.move(x + dx, y + dy, { steps: 3 }); await page.mouse.up(); await page.mouse.move(583, 20); await page.waitForTimeout(450); };
  const near = (a, b, d = 0) => Math.abs(a - b) <= 2 + d, stay = (a, b, but) => Object.keys(a).filter((k) => !but.includes(k)).every((k) => b[k] && near(a[k][0], b[k][0]) && near(a[k][1], b[k][1]));
  let a = await all(), k = await ids("Sol Ring"); await drag("Sol Ring", -260, -95); let b = await all(); ok("a slid card lands where it was let go", near(b[k][0] - a[k][0], -260) && near(b[k][1] - a[k][1], -95)); ok("no other card moved", stay(a, b, [k]));
  a = b; k = await ids("Swamp"); await drag("Swamp", 40, -110); b = await all(); ok("a pile slides as one", b[k] && near(b[k][0] - a[k][0], 40) && stay(a, b, [k]));
  a = b; await el("Lotho, Corrupt Shirriff").click({ modifiers: ["Meta"] }); await el("Smaug, Wicked Worm").click({ modifiers: ["Meta"] }).catch(() => {}); const picked = (await page.$$eval("#me .tile.sel", (l) => l.map((e) => e.dataset.ids))); await drag("Lotho, Corrupt Shirriff", 12, 40); b = await all(); ok(`${picked.length} selected cards slide together`, picked.length === 2 && picked.every((k) => near(b[k][0] - a[k][0], 12) && near(b[k][1] - a[k][1], 40)) && stay(a, b, picked)); await page.keyboard.press("Escape");
  a = await all(); const slot = page.locator('#hand .slot[data-name="Mirror Entity"]'); await slot.hover(); await page.waitForTimeout(400); await slot.dblclick(); await page.mouse.move(583, 20); await page.waitForTimeout(700); b = await all(); ok("a new card finds a place and disturbs nothing", stay(a, b, []) && Object.keys(b).length === Object.keys(a).length + 1); await shot("arranged");
  await page.click("[data-tidy]"); await page.waitForTimeout(500); ok("Tidy groups them again", await page.locator("[data-tidy]").count() === 0); await shot("tidy"); await page.close();
};
const menus = async () => { // click opens the card's menu, shift-click taps
  const page = await browser.newPage({ viewport: { width: 1166, height: 784 } }), shot = (n) => page.screenshot({ path: join(dir, `menu-${n}.png`) }); watch(page);
  await page.goto("http://localhost:8090/?pace=0.15"); await page.click('[data-seats="4"]'); await page.waitForLoadState("networkidle"); await page.waitForTimeout(600);
  const el = (n) => page.locator(`#me .tile[aria-label="${n}"]`).first(), tapped = (n) => page.evaluate((n) => Object.values(mock.t.s.objs).filter((o) => o.card === n && o.ctrl === 0 && o.tapped).length, n), open = () => page.locator("#bar button").count(), clear = async (n) => { const a = await page.locator("#bar").boundingBox(), b = await el(n).boundingBox(); return a.y + a.height <= b.y + 2 || b.y + b.height <= a.y + 2; };
  await el("Lotho, Corrupt Shirriff").click(); await page.waitForTimeout(400); ok("click opens the menu and taps nothing", await open() > 6 && await tapped("Lotho, Corrupt Shirriff") === 0); ok("the menu leaves the card in view", await clear("Lotho, Corrupt Shirriff")); await shot("card");
  await el("Lotho, Corrupt Shirriff").click(); ok("clicking it again closes the menu", await open() === 0);
  await el("Lotho, Corrupt Shirriff").click({ modifiers: ["Shift"] }); ok("shift-click taps", await tapped("Lotho, Corrupt Shirriff") === 1 && await open() === 0); await page.waitForTimeout(300); await el("Lotho, Corrupt Shirriff").click({ modifiers: ["Shift"] }); ok("and untaps", await tapped("Lotho, Corrupt Shirriff") === 0);
  await el("Swamp").click(); await page.waitForTimeout(200); await page.click('#bar [data-key="t"]'); ok("Tap in a pile's menu taps one and closes", await tapped("Swamp") === 1 && await open() === 0);
  await page.locator('#opps .tile[aria-label="Sol Ring"]').first().click(); await page.waitForTimeout(300); ok("an opponent's card has its menu too", await open() > 6); await shot("theirs"); await page.keyboard.press("Escape");
  const s = page.locator('#hand .slot[data-name="Mirror Entity"]'); await s.hover(); await page.waitForTimeout(500); await s.click(); await page.waitForTimeout(300); await shot("hand"); await page.click("#bar [data-play]"); await page.waitForTimeout(300); ok("a hand card's menu plays it", await el("Mirror Entity").count() === 1 && await open() === 0); await page.close();
};
const piles = async () => { // each card in a pile can be handled by itself
  const page = await browser.newPage({ viewport: { width: 1166, height: 784 } }), shot = (n) => page.screenshot({ path: join(dir, `pile-${n}.png`) }); watch(page);
  await page.goto("http://localhost:8090/?pace=0.15"); await page.click('[data-seats="4"]'); await page.click("#late"); await page.waitForLoadState("networkidle"); await page.waitForTimeout(600);
  const pile = (n) => page.locator(`#me .tile[aria-label="${n}"]:not(.fanned)`).first(), card = (k) => page.locator("#me .tile.fanned").nth(k), at = { position: { x: 12, y: 40 } }, rest = () => page.waitForTimeout(350);
  const ids = (q) => page.$$eval(q, (l) => l.map((e) => e.dataset.ids)), tapped = () => page.evaluate(() => Object.values(mock.t.s.objs).filter((o) => o.card === "Swamp" && o.ctrl === 0 && o.tapped).map((o) => String(o.id))), same = (a, b) => JSON.stringify([...a].sort()) === JSON.stringify([...b].sort());
  await pile("Swamp").click(); await rest(); const all = await ids("#me .tile.fanned"); ok(`a click spreads the pile into ${all.length} cards, one picked`, all.length === 5 && (await ids("#me .tile.fanned.sel")).length === 1); await shot("open");
  await card(1).click(at); await rest(); ok("a click picks that very card", same(await ids("#me .tile.sel"), [all[1]]));
  await card(3).click({ ...at, modifiers: ["Meta"] }); await rest(); ok("Cmd-click adds another", same(await ids("#me .tile.sel"), [all[1], all[3]])); ok("no preview covers the menu", await page.evaluate(() => { const r = document.querySelector("#bar").getBoundingClientRect(); return [0.1, 0.5, 0.9].every((f) => document.elementFromPoint(r.x + r.width * f, r.y + r.height / 2)?.closest("#bar")); })); await shot("two");
  await page.click('#bar [data-key="t"]'); await rest(); ok("Tap taps those two and the pile closes", same(await tapped(), [all[1], all[3]]) && (await ids("#me .tile.fanned")).length === 0); await shot("tapped");
  await pile("Swamp").click(); await rest(); const left = await ids("#me .tile.fanned"); await card(0).click({ ...at, modifiers: ["Shift"] }); await rest(); ok("shift-click taps one and the pile stays spread", (await tapped()).includes(left[0]) && (await ids("#me .tile.fanned")).length === 3); await page.keyboard.press("Escape"); await rest(); ok("Esc closes it", (await ids("#me .tile.fanned")).length === 0);
  await pile("Plains").click(); await rest(); await page.click("#bar [data-all]"); await rest(); ok("All picks the whole pile", (await ids("#me .tile.fanned.sel")).length === 4);
  await card(3).click(at); await rest(); await card(1).click({ ...at, modifiers: ["Meta"] }); await rest(); const two = await ids("#me .tile.sel"), b = await card(1).boundingBox();
  await page.mouse.move(b.x + 12, b.y + 40); await page.mouse.down(); await page.mouse.move(b.x + 40, b.y - 30, { steps: 3 }); await page.mouse.move(b.x + 52, b.y - 70, { steps: 3 }); await page.mouse.up(); await page.mouse.move(583, 20); await page.waitForTimeout(500);
  const plains = await ids('#me .tile[aria-label="Plains"]'); ok("two dragged off land as their own pile", plains.length === 2 && plains.some((x) => same(x.split(","), two))); await shot("split"); await page.keyboard.press("Escape"); await rest();
  await page.locator("#opps .tile:has(.qty)").first().click(); await rest(); ok("an opponent's pile spreads too", await page.locator("#opps .tile.fanned").count() > 1); await shot("theirs"); await page.close();
};
const late = async (seats) => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 800 } }), shot = (n) => page.screenshot({ path: join(dir, `feel-${n}${seats}.png`) }); watch(page);
  await page.goto("http://localhost:8090/?pace=0.15"); await page.click(`[data-seats="${seats}"]`); await page.click("#late"); await page.waitForLoadState("networkidle"); await page.waitForTimeout(600); await shot("crowded");
  const tops = await page.$$eval("#hand .hc", (l) => l.map((e) => innerHeight - e.getBoundingClientRect().top)); ok(`${seats}P: all ${tops.length} cards in hand show at rest (least ${Math.min(...tops).toFixed(0)} px)`, tops.length > 13 && Math.min(...tops) > 30);
  const slots = page.locator("#hand .slot"); await slots.nth(6).hover(); await page.waitForTimeout(400); await slots.nth(4).hover(); await page.waitForTimeout(400); await shot("hand");
  const r = await page.$$eval("#hand .hc", (l) => l.map((e) => { const b = e.getBoundingClientRect(); return [b.left, b.right, b.top, b.width]; })); ok(`${seats}P: the opened hand fits the screen, cards ${r[0][3].toFixed(0)} px wide`, r.every(([a, b, c, w]) => a >= 0 && b <= 1440 && c >= 0 && w > 190));
  await page.mouse.move(720, 370); await page.waitForTimeout(300); ok(`${seats}P: it closes again`, await page.$eval("#hand .hc", (e) => e.getBoundingClientRect().width) < 160);
  await page.locator("#me .ic").first().hover(); await page.waitForTimeout(250); ok(`${seats}P: an icon explains itself`, /\w+ \w+/.test(await page.locator("#tip2").innerText())); await shot("tip");
  ok(`${seats}P: every opponent shows four piles`, await page.locator("#opps .pile").count() === 4 * (seats - 1)); ok(`${seats}P: same lands share a place`, await page.locator('#me .tile[aria-label="Swamp"]').count() === 1);
  if (seats > 2) { await page.keyboard.press("2"); await page.waitForTimeout(500); await shot("zoom"); const w = await page.$$eval("#opps .seat", (l) => l.map((e) => e.offsetWidth)); ok(`zoomed widths ${w}`, w[1] > 1200); ok("the others' boards are put away", await page.locator("#opps .slim .tile").count() === 0); await page.keyboard.press("Escape"); ok("Esc shows everyone", await page.locator("#opps .slim").count() === 0); }
  await page.close();
};
// node check-feel.mjs DIR slides|menus|piles|late|main runs one part.
const only = process.argv[3], part = (n) => !only || only === n, crowded = Promise.all([part("slides") && slides(), part("menus") && menus(), part("piles") && piles(), part("late") && late(2), part("late") && late(4)]);
if (!part("main")) { await crowded; await browser.close(); process.exit(bad ? 1 : 0); }
await page.goto("http://localhost:8090/?pace=0.15"); await page.waitForLoadState("networkidle");
const mine = (n) => page.locator(`#me .tile[aria-label="${n}"]`), hand = (n) => page.locator(`#hand .slot[data-name="${n}"]`), o = (n) => page.evaluate((n) => { const t = mock.t, x = Object.values(t.s.objs).find((x) => x.card === n && x.ctrl === 0); return { ...x, ...t.where(x.id) }; }, n);
const at = async (l) => { const b = await l.boundingBox(); return [b.x + b.width / 2, b.y + Math.min(30, b.height / 2)]; };
await hand("Mirror Entity").hover(); await page.waitForTimeout(350); await page.mouse.move(...(await at(hand("Mirror Entity")))); await page.waitForTimeout(250); await shot("hand");
await page.mouse.down(); await page.mouse.move(700, 600, { steps: 4 }); await page.mouse.move(1150, 560, { steps: 4 }); await shot("drag"); await page.mouse.up(); await page.waitForTimeout(150); await shot("landing"); await page.waitForTimeout(500);
ok("dragging from hand plays it", (await o("Mirror Entity")).zone === "battlefield"); ok("it shows it just arrived", await mine("Mirror Entity").locator(".fresh").count() === 1);
await mine("Nighthawk Scavenger").click({ button: "right" });
for (const a of ["ctr~charge", "boost~0", "boost~0", "dmg"]) await page.click(`#pop [data-do="${a}"][data-v="1"]`);
await page.click('#pop [data-v="Double strike"]'); await page.click("#last"); await page.click('#pop [data-v="Indestructible"]'); await page.keyboard.press("Escape");
await page.mouse.move(720, 400); await mine("Nighthawk Scavenger").hover(); await page.waitForTimeout(500); await shot("effects");
const n = await o("Nighthawk Scavenger"); ok("menu stays open for several changes", n.ctr.charge === 1 && n.boost[0] === 2 && n.dmg === 1 && n.marks.length === 2);
ok("the close-up explains them", /5\/5.*printed 1\+\*\/3.*charge.*1 damage.*Double strike.*Gained: Indestructible/s.test(await page.locator("#peek ul").innerText()));
await page.keyboard.press("p"); await page.locator('#opps .tile[aria-label="Puresteel Paladin"]').click(); await page.waitForTimeout(150); ok("pointing draws an arrow", await page.locator("#arrows path.l").count() === 1); await shot("point");
await hand("Lightning Greaves").hover(); await page.waitForTimeout(350); await hand("Lightning Greaves").dblclick(); await page.mouse.move(720, 390); await page.waitForTimeout(600);
const g = await mine("Lightning Greaves").boundingBox(), l = await mine("Lotho, Corrupt Shirriff").boundingBox();
await page.mouse.move(g.x + 40, g.y + 40); await page.mouse.down(); await page.mouse.move(600, 500, { steps: 3 }); await page.mouse.move(l.x + 60, l.y + 60, { steps: 3 }); await shot("equipping"); await page.mouse.up(); await page.mouse.move(720, 390); await page.waitForTimeout(600); await shot("equipped"); const w = await mine("Lightning Greaves").boundingBox(), v = await mine("Lotho, Corrupt Shirriff").boundingBox(); ok(`it peeks out at the upper right (${(w.x - v.x).toFixed(0)} right, ${(v.y - w.y).toFixed(0)} up)`, w.x > v.x + 10 && w.y < v.y - 10 && w.x < v.x + v.width * 0.4); ok("dragging equipment onto a creature attaches it", (await o("Lightning Greaves")).on === (await o("Lotho, Corrupt Shirriff")).id);
await page.click('[data-pile="graveyard:0"]'); await page.waitForTimeout(200); await shot("grave"); const zone = (n) => page.evaluate((n) => { const t = mock.t, x = Object.values(t.s.objs).find((x) => x.card === n && x.owner === 0), at = t.where(x.id); return [at.zone, t.s.zones[0][at.zone].indexOf(x.id)].join(); }, n);
const inGrave = (n) => page.locator("#dlg .it", { has: page.locator(`[aria-label="${n}"]`) });
await inGrave("Arcane Signet").locator('[data-take="bottom"]').click(); await inGrave("Big Score").locator('[data-take="exile"]').click(); await page.click("#dlg [data-finish]");
ok("graveyard to library bottom and to exile", (await zone("Arcane Signet")) === "library,0" && (await zone("Big Score")).startsWith("exile"));
await page.click('[data-pile="exile:0"]', { button: "right" }); await page.click('#pop [data-v="undo"]'); await page.waitForTimeout(200); ok("undo from a pile's menu puts it back", (await zone("Big Score")).startsWith("graveyard"));
ok("no messages pop up", await page.locator("#ticker").count() === 0);
await page.hover('[data-face="1"]'); await page.click('[data-quick="1:-1"]'); await page.waitForTimeout(200); await shot("life"); ok("life buttons work", await page.evaluate(() => mock.t.s.players[1].life) === 25);
await page.mouse.move(720, 390); await page.keyboard.press("n"); await page.click("[data-stand]", { timeout: 45000 }); await page.waitForFunction(() => mock.t.s.active === 0, null, { timeout: 45000 }); const m = await o("Nighthawk Scavenger");
ok("this turn's effects end, lasting ones stay", m.boost[0] === 0 && m.dmg === 0 && m.marks.length === 1 && m.ctr.charge === 1);
await crowded;
await browser.close(); process.exit(bad ? 1 : 0);
