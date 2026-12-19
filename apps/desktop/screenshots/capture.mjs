#!/usr/bin/env node
// Regenerates the Unstuck Desktop screenshots in docs/assets/ from the real app UI (sample data, no Rust or engine):
//   pnpm --filter @velmlabs/unstuck-desktop exec vite --port 1420 &   # serves screenshots/preview.html
//   node apps/desktop/screenshots/capture.mjs
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const out = (name) => path.join(root, 'docs/assets', name);
const base = process.env.PREVIEW_URL ?? 'http://localhost:1420/screenshots/preview.html';

const browser = await chromium.launch();
async function shot(name, query, size, then) {
  const page = await browser.newPage({ viewport: size, deviceScaleFactor: 2, colorScheme: 'dark' });
  await page.goto(`${base}?${query}`);
  await page.waitForTimeout(1200);
  if (then) await then(page);
  await page.waitForTimeout(600);
  await page.screenshot({ path: out(name) });
  await page.close();
  console.log(`docs/assets/${name}`);
}

const hub = { width: 1280, height: 800 };
const nav = (label) => async (page) => page.getByRole('button', { name: label, exact: true }).first().click();
await shot('desktop-overview.png', 'scene=agent', hub);
await shot('desktop-browsers.png', 'scene=agent', hub, nav('Browsers & Sessions'));
await shot('desktop-history.png', 'scene=ready', hub, nav('History'));
await shot('desktop-settings.png', 'scene=ready', hub, nav('Settings'));
await shot('desktop-approve.png', 'scene=agent&window=approve', { width: 440, height: 240 });
await shot('desktop-needs-you.png', 'scene=needs_you&window=needs-you', { width: 420, height: 150 });
await browser.close();
