// Plays the listed turn in a hidden browser, at two and four seats, and takes pictures.
// Usage: node check.mjs [PICTURE_DIR [2x1440]], the second to run one table only; needs the server from README.md and tools/mtg-play's node_modules.
import { createRequire } from "node:module";
import { join } from "node:path";
const { chromium } = createRequire(new URL("../../mtg-play/package.json", import.meta.url))("playwright-core");
const dir = process.argv[2] ?? ".", browser = await chromium.launch({ channel: "chrome" });
let bad = 0;
await Promise.all([[2, 1440, 800], [4, 1440, 800], [4, 1920, 1000], [4, 1166, 784]].filter(([s, w]) => !process.argv[3] || process.argv[3] === `${s}x${w}`).map(async ([seats, width, height]) => {
  const page = await browser.newPage({ viewport: { width, height } }), shot = (n) => page.screenshot({ path: join(dir, `${seats}p-${width}-${n}.png`) });
  page.setDefaultTimeout(45000); page.on("pageerror", (e) => { bad++; console.log("page error:", e.message); });
  await page.goto("http://localhost:8090/?pace=0.15"); await page.click(`[data-seats="${seats}"]`); await page.waitForLoadState("networkidle"); await page.waitForTimeout(200); await shot("start");
  const mine = (n) => page.locator(`#me .tile[aria-label="${n}"]`), hand = (n) => page.locator(`#hand .slot[data-name="${n}"]`);
  const play = async (n) => { await hand(n).hover(); await page.waitForTimeout(350); await hand(n).dblclick(); await page.mouse.move(720, height * 0.46); };
  await page.keyboard.press("d"); await play("Mount Doom");
  await page.click('[data-pile="command:0"]');
  await page.keyboard.press("k"); await page.click('#dlg [data-n="3"]'); await page.click('#dlg [aria-label="Treasure"]');
  await page.waitForTimeout(250); for (let i = 0; i < 2; i++) { await mine("Treasure").first().click({ modifiers: ["Shift"], position: { x: 20, y: 40 } }); await page.waitForTimeout(220); }
  await page.keyboard.press("l"); await shot("scry"); await page.locator('#dlg [data-dest="bottom"]').first().click(); await page.click("#dlg [data-ok]");
  for (const n of ["Nighthawk Scavenger", "Captain Lannery Storm"]) await mine(n).click({ modifiers: ["Meta"], position: { x: 15, y: 40 } });
  await page.keyboard.press("a"); if (seats > 2) { await page.mouse.move(700, 300); await shot("aim"); await page.click('[data-face="2"]'); }
  await page.waitForTimeout(700); await mine("Danitha Capashen, Paragon").click({ button: "right", position: { x: 15, y: 40 } }); await shot("menu"); await page.click('#pop [data-v="graveyard"]');
  await play("Boros Charm"); await page.waitForTimeout(250);
  await page.waitForTimeout(700); await shot("turn"); await mine("Mount Doom").click(); await shot("undo"); await page.click("#bar [data-undo]"); if (await hand("Mount Doom").count() !== 1) { bad++; console.log("undo did not return the land"); } await page.keyboard.press("Escape");
  if (seats > 2) { await page.click('[data-zoom="2"]'); await page.waitForTimeout(250); await shot("big"); }
  await page.click('[data-tab="try"]'); await page.keyboard.press("n");
  await page.waitForFunction(() => Object.values(mock.t.s.objs).some((o) => o.attack === 0), null, { timeout: 45000 }); await page.waitForTimeout(600); await page.click('[data-tab="try"]');
  if (seats > 2) { await page.keyboard.press("Escape"); await page.waitForTimeout(400); }
  const foe = await page.locator('#opps .tile.attack').last().boundingBox(), me = await mine("Vihaan, Goldwaker").boundingBox();
  await shot("attacked"); await page.mouse.move(me.x + 60, me.y + 60); await page.mouse.down(); await page.mouse.move(700, 500, { steps: 3 }); await page.mouse.move(foe.x + foe.width / 2, foe.y + foe.height / 2, { steps: 4 }); await shot("blocking"); await page.mouse.up(); await page.waitForTimeout(700); await shot("blocked");
  await page.click("[data-stand]"); await page.click('[data-tab="try"]');
  await page.waitForFunction(() => mock.t.s.active === 0, null, { timeout: 45000 }); await shot("end");
  const done = await page.locator(".step.done").count(), owner = await page.evaluate(() => Object.values(mock.t.s.objs).filter((o) => o.card.startsWith("Danitha")).some((o) => mock.t.s.zones[1].graveyard.includes(o.id)));
  console.log(`${seats} seats at ${width}: ${done} of 11 steps, stolen card went to its owner: ${owner}, clicks: ${(await page.locator(".step small").allTextContents()).join(" · ")}`);
  if (done !== 11 || !owner) bad++;
  await page.close();
}));
await browser.close(); process.exit(bad ? 1 : 0);
