// Takes the pictures the issues show, tries each part once, and reports any error on the page.
// Usage: node shots.mjs PLAYWRIGHT_PACKAGE_JSON OUT_DIR; needs the server from README.md.
import { createRequire } from "node:module";
import { join } from "node:path";
const { chromium } = createRequire(process.argv[2])("playwright-core");
const out = process.argv[3], browser = await chromium.launch({ channel: "chrome" });
const context = await browser.newContext({ viewport: { width: 1288, height: 713 } });
context.setDefaultTimeout(8000);

const drawn = async (page) => {
  await page.waitForSelector(".tile, .fc, [data-first]");
  await page.waitForFunction(() => [...document.images].every((i) => i.complete), null, { timeout: 15000 });
  await page.waitForTimeout(400);
};
const open = async (query, size) => {
  const page = await context.newPage();
  if (size) await page.setViewportSize(size);
  page.on("pageerror", (e) => console.log(query, "ERROR", e.message));
  page.on("console", (m) => m.type() === "error" && console.log(query, m.text()));
  await page.goto(`http://localhost:8091/table.html?${query}`, { waitUntil: "domcontentloaded" });
  await drawn(page);
  return page;
};
const shot = (page, name) => page.screenshot({ path: join(out, `${name}.jpg`), type: "jpeg", quality: 82 });
const still = async (query, name, size) => shot(await open(query, size), name);

async function pointing() {
  const page = await open("scene=hand");
  await page.hover(".fc:nth-child(6)");
  await page.waitForTimeout(300);
  await shot(page, "opening-hand-pointing");
}

// Reaching for the hand, in the middle and at its end, and letting it go.
async function reach() {
  const page = await open("scene=board"), slot = (n) => page.locator("#hand .slot").nth(n);
  const box = (n) => page.locator("#hand .hc").nth(n).evaluate((e) => { const r = e.getBoundingClientRect(); return { top: Math.round(r.top), bottom: Math.round(r.bottom), rotate: getComputedStyle(e).rotate }; });
  const shut = await box(0);
  await slot(2).hover();
  await page.waitForTimeout(450);
  console.log("pointed at:", await box(2), "| at the end:", await box(0), "of 713");
  await shot(page, "hand-raised");
  await slot(0).hover();
  await page.waitForTimeout(450);
  await shot(page, "hand-raised-end");
  await page.mouse.move(300, 200);
  await page.waitForTimeout(450);
  console.log("put back as it was:", JSON.stringify(shut) === JSON.stringify(await box(0)));
}

// The whole way through: roll, mulligan, keep, and the cards in the hand once the other has kept.
async function start() {
  const page = await open("scene=start&pace=0.3");
  await page.click("[data-first='0']");
  const ids = () => page.locator(".fc").evaluateAll((all) => all.map((e) => e.dataset.ids).join());
  await page.waitForSelector(".fc");
  const before = await ids();
  await page.click("[data-mulligan]");
  console.log("mulligan changed the hand:", before !== (await ids()), "| small hand hidden:", (await page.locator("#hand .hc").count()) === 0);
  await page.click("[data-keep-hand]");
  await page.waitForSelector("#firsthand", { state: "hidden" });
  await page.waitForTimeout(1400);
  console.log("in hand once begun:", await page.locator("#hand .hc").count(), "| mulligan offered:", await page.locator("[data-mulligan]").count());
  await shot(page, "game-begun");
}

async function menu() {
  const page = await open("scene=board");
  const middle = (q) => page.locator(q).evaluateAll((all) => { const r = all.map((e) => e.getBoundingClientRect()); return Math.round((Math.min(...r.map((b) => b.left)) + Math.max(...r.map((b) => b.right))) / 2); });
  console.log("middles of 1288:", { theirHand: await middle("#opps .back"), theirLand: await middle("#opps .tile"), myHand: await middle("#hand .hc") }, "| piles:", (await page.locator("#me .qty").allTextContents()).join());
  await page.locator('#me .tile[aria-label="Freya Crescent"]').click({ button: "right", position: { x: 20, y: 60 } });
  await page.fill("#effect", "Can't be countered");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(200);
  console.log("on the card:", await page.locator('#me .tile[aria-label="Freya Crescent"] .effects').textContent());
  await shot(page, "effect-by-name");
}

async function spread() {
  const page = await open("scene=board");
  await page.locator('#me .tile[aria-label="Plains"]').click({ position: { x: 20, y: 40 } });
  await page.waitForTimeout(400);
  console.log("Plains once spread:", await page.locator('#me .tile[aria-label="Plains"]').count());
  await shot(page, "plains-spread");
}

const ran = await Promise.allSettled([
  still("scene=hand", "opening-hand"), still("scene=waiting", "opening-hand-waiting"), still("scene=hand&seats=4", "opening-hand-four"), still("scene=hand", "opening-hand-large", { width: 1920, height: 1000 }),
  still("scene=board", "board"), still("scene=board&seats=3", "board-three"), still("scene=board&seats=4", "board-four"),
  pointing(), start(), menu(), spread(), reach(),
]);
for (const r of ran) if (r.status === "rejected") console.log("FAILED", r.reason.message.slice(0, 400));
await browser.close();
process.exit(ran.some((r) => r.status === "rejected") ? 1 : 0);
