#!/usr/bin/env node
// Runs the agent-litter binary for this computer. On the first run it
// downloads the binary from the matching GitHub release, checks it against
// the release's SHA256SUMS and keeps it in the user's cache folder.
'use strict';

const { spawn } = require('node:child_process');
const crypto = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const VERSION = require('../package.json').version;
const REPO = 'R-ACU/agent-litter';
const INSTEAD = `You can download it from https://github.com/${REPO}/releases or build it with Rust:\n  cargo install --git https://github.com/${REPO}`;

const TARGETS = {
  'win32-x64': 'x86_64-pc-windows-msvc',
  'darwin-x64': 'x86_64-apple-darwin',
  'darwin-arm64': 'aarch64-apple-darwin',
  'linux-x64': 'x86_64-unknown-linux-musl',
  'linux-arm64': 'aarch64-unknown-linux-musl',
};

// Sets the exit code instead of exiting at once: exiting while a download is
// still closing trips an assertion in Node on Windows.
function fail(message) {
  process.stderr.write(`agent-litter: ${message}\n`);
  process.exitCode = 1;
}

function cacheDir() {
  if (process.env.AGENT_LITTER_CACHE) return path.join(process.env.AGENT_LITTER_CACHE, VERSION);
  const home = os.homedir();
  if (process.platform === 'win32') {
    return path.join(process.env.LOCALAPPDATA || path.join(home, 'AppData', 'Local'), 'agent-litter', VERSION);
  }
  if (process.platform === 'darwin') return path.join(home, 'Library', 'Caches', 'agent-litter', VERSION);
  return path.join(process.env.XDG_CACHE_HOME || path.join(home, '.cache'), 'agent-litter', VERSION);
}

async function download(url) {
  const res = await fetch(url, { redirect: 'follow', headers: { 'User-Agent': 'agent-litter-npm' } });
  if (!res.ok) throw new Error(`${res.status} ${res.statusText} for ${url}`);
  return Buffer.from(await res.arrayBuffer());
}

async function ensureBinary(target) {
  const exe = process.platform === 'win32' ? '.exe' : '';
  const asset = `agent-litter-${target}${exe}`;
  const dir = cacheDir();
  const bin = path.join(dir, `agent-litter${exe}`);
  if (fs.existsSync(bin)) return bin;

  // AGENT_LITTER_DOWNLOAD_BASE points at a mirror holding the same files.
  const base = process.env.AGENT_LITTER_DOWNLOAD_BASE || `https://github.com/${REPO}/releases/download/v${VERSION}`;
  process.stderr.write(`agent-litter: downloading version ${VERSION} for ${target} (only the first time)...\n`);
  const sums = (await download(`${base}/SHA256SUMS`)).toString('utf8');
  const line = sums.split(/\r?\n/).find((l) => (l.trim().split(/\s+/)[1] || '').replace(/^\*/, '') === asset);
  if (!line) throw new Error(`the release has no checksum for ${asset}`);
  const expected = line.trim().split(/\s+/)[0].toLowerCase();
  const data = await download(`${base}/${asset}`);
  const actual = crypto.createHash('sha256').update(data).digest('hex');
  if (actual !== expected) throw new Error(`the download does not match its checksum (expected ${expected}, got ${actual}). Nothing was saved.`);

  fs.mkdirSync(dir, { recursive: true });
  const tmp = `${bin}.${process.pid}.tmp`;
  fs.writeFileSync(tmp, data, { mode: 0o755 });
  fs.renameSync(tmp, bin);
  return bin;
}

async function main() {
  const target = TARGETS[`${process.platform}-${process.arch}`];
  if (!target) {
    fail(`there is no ready-made binary for ${process.platform} ${process.arch} yet.\n${INSTEAD}`);
    return;
  }
  let bin;
  try {
    bin = await ensureBinary(target);
  } catch (e) {
    fail(`could not get the binary: ${e.message}\n${INSTEAD}`);
    return;
  }
  const child = spawn(bin, process.argv.slice(2), { stdio: 'inherit' });
  // Ctrl-C reaches the child too; it decides when to stop, we follow.
  const ignore = () => {};
  for (const sig of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.on(sig, ignore);
  child.on('error', (e) => fail(`could not start ${bin}: ${e.message}`));
  child.on('exit', (code, signal) => {
    if (signal) {
      process.removeListener(signal, ignore);
      process.kill(process.pid, signal);
    } else {
      process.exitCode = code ?? 1;
    }
  });
}

main();
