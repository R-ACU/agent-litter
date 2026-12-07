// Turns the frames written by `cargo test --lib tui` (target/ui-snapshots/*.json)
// into PNGs next to them: one canvas cell per terminal cell, true colors.
// Headless Chromium with the GPU off; no window is ever shown.
// usage: PLAYWRIGHT=<path to the playwright package> node scripts/snapshots.mjs
import { createRequire } from 'node:module';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT || 'playwright');
const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.resolve(here, '..', 'target', 'ui-snapshots');
const files = fs.readdirSync(dir).filter(f => f.endsWith('.json'));

const page_js = `
function draw(frame) {
  const cw = 9, chh = 18, c = document.createElement('canvas');
  c.width = frame.w * cw; c.height = frame.h * chh;
  document.body.append(c);
  const g = c.getContext('2d');
  g.textBaseline = 'middle';
  frame.rows.forEach((row, y) => row.forEach(([s, fg, bg, bold], x) => {
    const X = x * cw, Y = y * chh;
    g.fillStyle = bg; g.fillRect(X, Y, cw, chh);
    if (s === ' ' || s === '') return;
    g.fillStyle = fg;
    if (s === '█') return g.fillRect(X, Y, cw, chh);
    if (s === '▀') return g.fillRect(X, Y, cw, chh / 2);
    if (s === '▄') return g.fillRect(X, Y + chh / 2, cw, chh / 2);
    if (s === '▌') return g.fillRect(X, Y, Math.ceil(cw / 2), chh);
    g.font = (bold ? 'bold ' : '') + "15px 'Cascadia Mono', Consolas, monospace";
    g.fillText(s, X, Y + chh / 2 + 1);
  }));
}`;

const browser = await chromium.launch({ headless: true, args: ['--disable-gpu'] });
try {
  for (const f of files) {
    const frame = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
    const page = await browser.newPage({ viewport: { width: frame.w * 9, height: frame.h * 18 }, deviceScaleFactor: 1 });
    await page.setContent(`<html><body style="margin:0;background:#0c0c0c"><script>${page_js}</script></body></html>`);
    await page.evaluate(async fr => { await document.fonts.load("15px 'Cascadia Mono'"); draw(fr); }, frame);
    const out = path.join(dir, f.replace('.json', '.png'));
    await page.locator('canvas').screenshot({ path: out });
    await page.close();
    console.log(out);
  }
} finally {
  await browser.close();
}
