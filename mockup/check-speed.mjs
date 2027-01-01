// What tapping one land costs the page, in its own processor time, so other programs hardly change the answer.
import { createRequire } from "node:module";
const { chromium } = createRequire(new URL("../../mtg-play/package.json", import.meta.url))("playwright-core");
const browser = await chromium.launch({ channel: "chrome" }), N = 10;
await Promise.all([2, 4].map(async (seats) => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 800 } });
  await page.goto("http://localhost:8090/?pace=0.15"); await page.click(`[data-seats="${seats}"]`); await page.waitForLoadState("networkidle");
  await page.hover('#me .tile[aria-label="Command Tower"]'); await page.waitForTimeout(600);
  const cdp = await page.context().newCDPSession(page); await cdp.send("Performance.enable", { timeDomain: "threadTicks" });
  const read = async () => Object.fromEntries((await cdp.send("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
  const run = (tap) => page.evaluate(async ([n, tap]) => { const from = mock.t.log.length; for (let i = 0; i < n; i++) { if (tap) document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "t", bubbles: true })); await new Promise((r) => setTimeout(r, 400)); } return mock.t.log.length - from; }, [N, tap]);
  const a = await read(); await run(false); const b = await read(), did = await run(true), c = await read(); if (did !== N) throw new Error(`only ${did} of ${N} taps happened`);
  const per = (k) => (((c[k] - b[k]) - (b[k] - a[k])) * 1000) / N, idle = ((b.TaskDuration - a.TaskDuration) * 1000) / (N * 0.4);
  console.log(`${seats} seats: one tap ${per("TaskDuration").toFixed(1)} ms with its animation (script ${per("ScriptDuration").toFixed(1)}, style ${per("RecalcStyleDuration").toFixed(1)}, layout ${per("LayoutDuration").toFixed(1)}); layouts ${((c.LayoutCount - b.LayoutCount) / N).toFixed(1)} per tap; idle ${idle.toFixed(0)} ms each second`);
}));
await browser.close();
