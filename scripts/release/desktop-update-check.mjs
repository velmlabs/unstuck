#!/usr/bin/env node
// Release check: an installed older Unstuck Desktop must update itself to the version that was just built.
//
//   desktop-update-check.mjs config --out <file>    Tauri config for the older version: 0.0.1, looking for updates here.
//                                                   Build it with UNSTUCK_UPDATE_CHECK_BUILD=1, so it doesn't wait for a click.
//   desktop-update-check.mjs run --app <installed 0.0.1 executable> --expected <copy of the released executable>
//                                --bundle <update file> --platform <darwin-aarch64|...> --version <the released version>
import fs from 'node:fs';
import http from 'node:http';
import { spawn } from 'node:child_process';
import { pathToFileURL } from 'node:url';
import { buildLatestJson, buildUpdaterConfig } from './desktop-manifest.mjs';
import { isEngine, kill, listProcesses } from './desktop-smoke.mjs';
import { sha256 } from './manifest.mjs';

export const FEED_PORT = 47831;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** The release's own config, except for an old version number and a local feed. The update key stays the real one. */
export function buildOldVersionConfig(pubkey, port = FEED_PORT) {
  const { plugins } = buildUpdaterConfig(pubkey, `http://127.0.0.1:${port}/desktop-latest.json`);
  return {
    version: '0.0.1',
    bundle: { createUpdaterArtifacts: false },
    plugins: { updater: { ...plugins.updater, dangerousInsecureTransportProtocol: true } },
  };
}

/**
 * Serves the update the way GitHub does: the manifest, and the file it points to. `version` must be the real one: it is
 * part of the signature, and the app refuses an update that claims another.
 */
export function serveUpdate({ bundle, platform, version, port = FEED_PORT }) {
  const signature = fs.readFileSync(`${bundle}.sig`, 'utf8');
  const server = http.createServer((req, res) => {
    if (req.url === '/desktop-latest.json') {
      const url = `http://127.0.0.1:${server.address().port}/bundle`;
      const manifest = buildLatestJson({ version, platforms: { [platform]: { signature, url } } });
      res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(manifest));
    } else if (req.url === '/bundle') {
      res.writeHead(200, { 'content-length': fs.statSync(bundle).size });
      fs.createReadStream(bundle).pipe(res);
    } else res.writeHead(404).end();
  });
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', () => resolve(server));
  });
}

/** Resolves once the updated app's engine has run for `steadyMs`; rejects with the step that did not happen. */
export async function checkUpdate(
  { app: appPath, expected, bundle, platform, version },
  { port = FEED_PORT, timeoutMs = 180_000, steadyMs = 10_000, pollMs = 1000, processes = listProcesses } = {},
) {
  const want = sha256(expected);
  if (sha256(appPath) === want) throw new Error('the installed app is already the new version: nothing to update');
  const server = await serveUpdate({ bundle, platform, version, port });
  const before = new Set(processes().filter(isEngine).map((p) => p.pid));
  let output = '';
  let exited = false;
  let spawnError = null;
  const old = spawn(appPath, [], { stdio: ['ignore', 'pipe', 'pipe'] });
  old.stdout.on('data', (d) => (output += d));
  old.stderr.on('data', (d) => (output += d));
  old.on('error', (e) => (spawnError = e.message));
  old.on('exit', () => {
    exited = true;
    // Everything started from here on belongs to the new version.
    for (const p of processes().filter(isEngine)) if (p.ppid === old.pid) before.add(p.pid);
  });

  const isNew = () => {
    try {
      return sha256(appPath) === want;
    } catch {
      return false; // being replaced right now
    }
  };
  const deadline = Date.now() + timeoutMs;
  let engine;
  let since = 0;
  try {
    for (;;) {
      await sleep(pollMs);
      const updated = exited && isNew();
      const found = updated ? processes().find((p) => isEngine(p) && !before.has(p.pid)) : undefined;
      if (found && found.pid !== engine?.pid) since = Date.now();
      engine = found;
      if (engine && Date.now() - since >= steadyMs) return engine.pid;
      if (spawnError || Date.now() > deadline) {
        const step =
          spawnError ??
          (!exited
            ? 'the old version never closed to update'
            : !updated
              ? 'the old version closed, but the new one was not installed'
              : 'the new version was installed, but it did not open with a running engine');
        throw new Error(`${step}\n--- app output ---\n${output.slice(-4000)}`);
      }
    }
  } finally {
    server.close();
    server.closeAllConnections();
    if (!exited && old.pid) kill(old.pid);
    // The updated app is the engine's parent; stop both.
    for (const p of processes().filter((e) => isEngine(e) && !before.has(e.pid))) {
      if (p.ppid > 1) kill(p.ppid);
      kill(p.pid);
    }
  }
}

export function parseArgs(argv, names) {
  const opts = {};
  for (let i = 0; i < argv.length; i += 2) opts[argv[i].replace(/^--/, '')] = argv[i + 1];
  const missing = names.filter((n) => !opts[n]);
  if (missing.length) throw new Error(`missing --${missing.join(', --')}`);
  return opts;
}

/* v8 ignore start -- the entry point; its proof is the release workflow */
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [cmd, ...rest] = process.argv.slice(2);
  try {
    if (cmd === 'config') {
      const { out } = parseArgs(rest, ['out']);
      fs.writeFileSync(out, JSON.stringify(buildOldVersionConfig(process.env.TAURI_UPDATER_PUBKEY), null, 2) + '\n');
    } else if (cmd === 'run') {
      const pid = await checkUpdate(parseArgs(rest, ['app', 'expected', 'bundle', 'platform', 'version']));
      console.log(`OK: version 0.0.1 updated itself, reopened as the new version and started its engine (pid ${pid})`);
    } else throw new Error('usage: desktop-update-check.mjs config|run ...');
    process.exit(0);
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
/* v8 ignore stop */
