// Turns the frames written by `cargo test --lib demo_video_frames -- --ignored`
// (target/demo-frames/frame-*.json) into 1920 px wide PNGs and an MP4.
// Headless Chromium, GPU off, no window. Needs ffmpeg on PATH.
// usage: PLAYWRIGHT=<path to the playwright package> node scripts/demo-video.mjs [out.mp4]
import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT || 'playwright');
const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.resolve(here, '..', 'target', 'demo-frames');
const pngDir = path.join(dir, 'png');
const out = path.resolve(process.argv[2] || path.join(dir, 'agent-litter-demo.mp4'));
fs.rmSync(pngDir, { recursive: true, force: true });
fs.mkdirSync(pngDir, { recursive: true });
const files = fs.readdirSync(dir).filter((f) => f.endsWith('.json')).sort();

// 16 x 32 pixels per cell: 120 x 36 cells become 1920 x 1152.
const page_js = `
const CW = 16, CH = 32;
const c = document.createElement('canvas');
document.body.append(c);
const g = c.getContext('2d');
function line(x, y, w, h) { g.fillRect(Math.round(x), Math.round(y), Math.round(w), Math.round(h)); }
function corner(X, Y, s) {
  // Rounded box corners as quarter circles, joined to the cell edges.
  const mx = X + CW / 2, my = Y + CH / 2, r = CW / 2, t = 2;
  g.lineWidth = t; g.strokeStyle = g.fillStyle; g.beginPath();
  if (s === '╭') { g.moveTo(mx, Y + CH); g.lineTo(mx, my + r); g.arc(mx + r, my + r, r, Math.PI, 1.5 * Math.PI); g.lineTo(X + CW, my); }
  if (s === '╮') { g.moveTo(X, my); g.lineTo(mx - r, my); g.arc(mx - r, my + r, r, 1.5 * Math.PI, 2 * Math.PI); g.lineTo(mx, Y + CH); }
  if (s === '╰') { g.moveTo(mx, Y); g.lineTo(mx, my - r); g.arc(mx + r, my - r, r, Math.PI, 0.5 * Math.PI, true); g.lineTo(X + CW, my); }
  if (s === '╯') { g.moveTo(X, my); g.lineTo(mx - r, my); g.arc(mx - r, my - r, r, 0.5 * Math.PI, 0, true); g.lineTo(mx, Y); }
  g.stroke();
}
function draw(frame) {
  c.width = frame.w * CW; c.height = frame.h * CH;
  g.textBaseline = 'middle';
  frame.rows.forEach((row, y) => row.forEach(([s, fg, bg, bold], x) => {
    const X = x * CW, Y = y * CH;
    g.fillStyle = bg; g.fillRect(X, Y, CW, CH);
    if (s === ' ' || s === '') return;
    g.fillStyle = fg;
    switch (s) {
      case '█': return line(X, Y, CW, CH);
      case '▀': return line(X, Y, CW, CH / 2);
      case '▄': return line(X, Y + CH / 2, CW, CH / 2);
      case '▌': return line(X, Y, CW / 2, CH);
      case '─': return line(X, Y + CH / 2 - 1, CW, 2);
      case '│': return line(X + CW / 2 - 1, Y, 2, CH);
      case '┃': return line(X + CW / 2 - 2, Y, 4, CH);
      case '╭': case '╮': case '╰': case '╯': return corner(X, Y, s);
    }
    g.font = (bold ? 'bold ' : '') + "27px 'Cascadia Mono', Consolas, monospace";
    g.fillText(s, X, Y + CH / 2 + 1);
  }));
  return c.toDataURL('image/png');
}`;

const browser = await chromium.launch({ headless: true, args: ['--disable-gpu'] });
try {
  const page = await browser.newPage({ viewport: { width: 1920, height: 1152 }, deviceScaleFactor: 1 });
  await page.setContent(`<html><body style="margin:0;background:#0c0c0c"><script>${page_js}</script></body></html>`);
  await page.evaluate(async () => { await document.fonts.load("27px 'Cascadia Mono'"); await document.fonts.load("bold 27px 'Cascadia Mono'"); });
  for (const [i, f] of files.entries()) {
    const frame = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
    const url = await page.evaluate((fr) => draw(fr), frame);
    fs.writeFileSync(path.join(pngDir, `frame-${String(i).padStart(4, '0')}.png`), Buffer.from(url.split(',')[1], 'base64'));
  }
} finally {
  await browser.close();
}
execFileSync('ffmpeg', ['-y', '-loglevel', 'error', '-framerate', '30', '-i', path.join(pngDir, 'frame-%04d.png'),
  '-c:v', 'libx264', '-preset', 'slow', '-crf', '20', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', '-an', out], { stdio: 'inherit' });
console.log(out);
