#!/usr/bin/env node
// Release check: makes sure that an installed Unstuck Desktop has the phone driver and the computer-use engine where the
// app looks for them and that this engine works, launches the app, and makes sure it starts its bundled browser engine
// and that keeps running. No keys, no model. Usage: node scripts/release/desktop-smoke.mjs <path to the app executable>
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { PROGRAMS } from './build-computer-use.mjs';
import { isDriver } from './build-driver.mjs';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** `ps -axo pid=,ppid=,command=` output. */
export function parsePs(text) {
  return [...text.matchAll(/^\s*(\d+)\s+(\d+)\s+(.*)$/gm)].map((m) => ({ pid: Number(m[1]), ppid: Number(m[2]), command: m[3] }));
}

/** `Get-CimInstance Win32_Process | ConvertTo-Json` output: an object for one process, an array for more. */
export function parseWindowsProcesses(json) {
  return [JSON.parse(json)].flat().map((p) => ({ pid: p.ProcessId, ppid: p.ParentProcessId, command: p.CommandLine ?? '' }));
}

/* v8 ignore start -- each branch runs on its own OS, in the release workflow */
export function listProcesses() {
  const opts = { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 };
  if (process.platform !== 'win32') return parsePs(execFileSync('ps', ['-axo', 'pid=,ppid=,command='], opts));
  const query = 'Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,CommandLine | ConvertTo-Json -Compress';
  return parseWindowsProcesses(execFileSync('powershell', ['-NoProfile', '-Command', query], opts));
}
/* v8 ignore stop */

/** The engine the app `appPid` started, directly or through a helper process. */
export function findEngine(processes, appPid) {
  const parentOf = new Map(processes.map((p) => [p.pid, p.ppid]));
  const startedByApp = (pid) => {
    const seen = new Set();
    for (let at = parentOf.get(pid); at !== undefined && !seen.has(at); at = parentOf.get(at)) {
      if (at === appPid) return true;
      seen.add(at);
    }
    return false;
  };
  return processes.find((p) => isEngine(p) && startedByApp(p.pid));
}

export const isEngine = (p) => /unstuck-engine\S*"?\s+desktop-host/.test(p.command);

export function kill(pid) {
  try {
    process.kill(pid, 'SIGKILL');
  } catch {
    // already gone
  }
}

/** Where the installed app looks for the phone driver: Tauri's folder for resources (`find_driver` in cu_devices.rs). */
export function driverPath(appPath, platform = process.platform) {
  const folder = { win32: '.', darwin: '../Resources' }[platform] ?? '../lib/Unstuck';
  return path.resolve(path.dirname(appPath), folder, 'driver.jar');
}

/** Where the installed app looks for the computer-use engine, and the engine for its other half: beside the app's own program. */
export function programPaths(appPath, platform = process.platform) {
  return PROGRAMS.map((name) => path.join(path.dirname(appPath), platform === 'win32' ? `${name}.exe` : name));
}

// `plan6` refuses to start without a planner and a list of apps.
const SETTINGS = `
[desktop]
connect = "here"
[planner]
api = "openai"
url = "http://127.0.0.1:9"
model = "none"
key_env = "NO_KEY"
price_in = 1
price_out = 1
[rules]
apps = ["none"]
max_steps = 1
max_dollars = 1
`;

// The words of `plan6-desktop` (computer-use/desktop/driver/src) for a computer that has no apps for it, or doesn't allow it
// yet. Both programs work when they come. None for Windows: that always has a list, also on GitHub's computers.
const NO_APPS = {
  darwin: /did not start: (macOS does not allow it yet\. In System Settings, .*)/,
  linux: /did not start: ((?:there is no X11 desktop here|this desktop runs on Wayland).*)/,
};

/** Has `plan6` start the `plan6-desktop` beside it and list the apps. Returns what came of it. */
export function checkComputerUse(appPath, { timeoutMs = 60_000, platform = process.platform } = {}) {
  const programs = programPaths(appPath);
  for (const file of programs) if (!fs.existsSync(file)) throw new Error(`a computer-use program is not in the installed app: ${file}`);
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'plan6-check-'));
  try {
    const settings = path.join(dir, 'plan6.toml');
    fs.writeFileSync(settings, `runs = ${JSON.stringify(path.join(dir, 'runs'))}\n${SETTINGS}`);
    const run = spawnSync(programs[0], ['--config', settings, 'apps'], { encoding: 'utf8', timeout: timeoutMs, killSignal: 'SIGKILL', stdio: ['ignore', 'pipe', 'pipe'] });
    const apps = (run.stdout ?? '').split('\n').filter((line) => line.trim());
    if (run.status === 0 && apps.length) return `listed ${apps.length} apps`;
    const why = NO_APPS[platform]?.exec(run.stderr ?? '')?.[1];
    if (why) return `listed no apps: ${why.trim()}`;
    const reason = run.error?.message ?? (run.status === 0 ? 'it listed no apps' : `exit code ${run.status ?? run.signal}`);
    throw new Error(`the computer-use engine does not work: ${reason}\n${run.stderr ?? ''}`);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

/** Resolves with the engine's pid once the same engine process has run for `steadyMs`; rejects with the reason if not. */
export async function smoke(appPath, { timeoutMs = 90_000, steadyMs = 10_000, pollMs = 1000 } = {}) {
  const driver = driverPath(appPath);
  if (!isDriver(driver)) throw new Error(`the phone driver is not in the installed app: ${driver}`);
  console.log(`The computer-use engine ${checkComputerUse(appPath)}`);
  let output = '';
  let ended = null;
  const app = spawn(appPath, [], { stdio: ['ignore', 'pipe', 'pipe'] });
  app.stdout.on('data', (d) => (output += d));
  app.stderr.on('data', (d) => (output += d));
  app.on('error', (e) => (ended = e.message));
  app.on('exit', (code, signal) => (ended = `the app exited (${code ?? signal})`));

  const fail = (reason) => new Error(`${reason}\n--- app output ---\n${output.slice(-4000)}`);
  const deadline = Date.now() + timeoutMs;
  let engine;
  let since = 0;
  let everSeen = false;
  try {
    for (;;) {
      await sleep(pollMs);
      if (ended) throw fail(ended);
      const found = findEngine(listProcesses(), app.pid);
      if (found && found.pid !== engine?.pid) since = Date.now();
      engine = found;
      everSeen ||= Boolean(found);
      if (engine && Date.now() - since >= steadyMs) return engine.pid;
      if (Date.now() > deadline) {
        throw fail(everSeen ? `the engine did not keep running for ${steadyMs / 1000}s` : 'the app did not start its engine');
      }
    }
  } finally {
    if (app.pid) kill(app.pid);
    if (engine) kill(engine.pid);
  }
}

/* v8 ignore start -- the entry point; its proof is the release workflow */
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const appPath = process.argv[2];
  if (!appPath) {
    console.error('usage: desktop-smoke.mjs <path to the app executable>');
    process.exit(2);
  }
  try {
    console.log(`OK: ${appPath} has the phone driver and a computer-use engine that works, and started its browser engine (pid ${await smoke(appPath)}), which kept running`);
    process.exit(0);
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
/* v8 ignore stop */
