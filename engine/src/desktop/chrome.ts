// Finds and launches headful desktop Chrome (or Edge on Windows) with a persistent profile: over a CDP pipe for an
// agent, or as ordinary Chrome (no remote control) for the person.
import { execFile, spawn as nodeSpawn, type ChildProcess, type SpawnOptions } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type { Readable, Writable } from 'node:stream';
import { PipeCdp } from './pipe-cdp';

const STOP_GRACE_MS = 3_000;
/** With the grace period, stays under the 5 seconds the app gives the engine to quit. */
const KILL_AFTER_MS = 1_000;

export interface DesktopBrowserMatch {
  path: string;
  kind: 'chrome' | 'edge';
}

/** Finds Chrome stable per OS; Edge is only considered on win32. */
export function findDesktopBrowser(
  platform: NodeJS.Platform = process.platform,
  env: Record<string, string | undefined> = process.env,
  exists: (p: string) => boolean = fs.existsSync,
): DesktopBrowserMatch | null {
  if (env.CHROME_PATH && exists(env.CHROME_PATH)) {
    return { path: env.CHROME_PATH, kind: 'chrome' };
  }

  if (platform === 'darwin') {
    const home = env.HOME ?? os.homedir();
    const candidates = [
      '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
      path.posix.join(home, 'Applications/Google Chrome.app/Contents/MacOS/Google Chrome'),
    ];
    const found = candidates.find(exists);
    return found ? { path: found, kind: 'chrome' } : null;
  }

  if (platform === 'linux') {
    const candidates = ['/usr/bin/google-chrome-stable', '/usr/bin/google-chrome', '/opt/google/chrome/google-chrome'];
    const found = candidates.find(exists);
    return found ? { path: found, kind: 'chrome' } : null;
  }

  if (platform === 'win32') {
    const w = path.win32;
    const pf = env.PROGRAMFILES ?? 'C:\\Program Files';
    const pf86 = env['PROGRAMFILES(X86)'] ?? 'C:\\Program Files (x86)';
    const local = env.LOCALAPPDATA ?? (env.USERPROFILE ? w.join(env.USERPROFILE, 'AppData', 'Local') : undefined);
    const chromeDirs = [pf, pf86, local].filter((d): d is string => !!d);
    const chromeFound = chromeDirs.map((d) => w.join(d, 'Google', 'Chrome', 'Application', 'chrome.exe')).find(exists);
    if (chromeFound) return { path: chromeFound, kind: 'chrome' };

    const edgeDirs = [pf86, pf, local].filter((d): d is string => !!d);
    const edgeFound = edgeDirs.map((d) => w.join(d, 'Microsoft', 'Edge', 'Application', 'msedge.exe')).find(exists);
    return edgeFound ? { path: edgeFound, kind: 'edge' } : null;
  }

  return null;
}

interface LaunchOptions {
  browserPath: string;
  profileDir: string;
  /** Reopen the tabs of the Chrome that was just closed on this profile. */
  restoreTabs?: boolean;
  spawn?: typeof nodeSpawn;
  headless?: boolean;
  env?: Record<string, string | undefined>;
  platform?: NodeJS.Platform;
  stopGraceMs?: number;
  killProcess?: (pid: number, signal: NodeJS.Signals) => void;
}

export interface LaunchDesktopChromeOptions extends LaunchOptions {
  downloadsDir: string;
}

export type LaunchOrdinaryChromeOptions = LaunchOptions;

export interface LaunchedDesktopChrome {
  cdp: PipeCdp;
  pid: number;
  close(): Promise<void>;
}

export interface OrdinaryChrome {
  pid: number;
  onExit(h: () => void): void;
  close(): Promise<void>;
}

const hasExited = (proc: ChildProcess): boolean => proc.exitCode !== null || proc.signalCode !== null;

function profileArgs(o: LaunchOptions): string[] {
  const args = [`--user-data-dir=${o.profileDir}`, '--no-first-run', '--no-default-browser-check'];
  if (o.restoreTabs) args.push('--restore-last-session');
  if (o.headless ?? (o.env ?? process.env).UNSTUCK_DESKTOP_HEADLESS === '1') args.push('--headless=new');
  return args;
}

async function startChrome(o: LaunchOptions, args: string[], opts: SpawnOptions): Promise<{ proc: ChildProcess; pid: number }> {
  const proc = (o.spawn ?? nodeSpawn)(o.browserPath, args, opts);
  const pid = await new Promise<number>((resolve, reject) => {
    if (proc.pid !== undefined) {
      resolve(proc.pid);
      return;
    }
    proc.once('spawn', () => resolve(proc.pid!));
    proc.once('error', (err) => reject(new Error(`could not start ${o.browserPath}: ${err.message}`)));
  });
  return { proc, pid };
}

/**
 * Closes Chrome: `ask` requests a normal quit, which saves the newest cookies (a signal can lose them). When Chrome is
 * still there after the grace period it is stopped, and then killed with its helpers.
 */
function chromeCloser(o: LaunchOptions, proc: ChildProcess, pid: number, ask: (stop: () => void) => void): () => Promise<void> {
  const spawnImpl = o.spawn ?? nodeSpawn;
  const windows = (o.platform ?? process.platform) === 'win32';
  const killProcess = o.killProcess ?? ((p: number, signal: NodeJS.Signals) => process.kill(p, signal));

  const signal = (target: number, sig: NodeJS.Signals) => {
    if (hasExited(proc)) return;
    try {
      killProcess(target, sig);
    } catch {
      try {
        proc.kill(sig);
      } catch {
        // already exited
      }
    }
  };
  const stop = () => {
    if (!windows) {
      signal(pid, 'SIGTERM');
      return;
    }
    const fallbackKill = () => {
      if (!hasExited(proc)) proc.kill();
    };
    const killer = spawnImpl('taskkill', ['/PID', String(pid), '/T', '/F'], { stdio: 'ignore', windowsHide: true });
    killer.once('error', fallbackKill);
    killer.once('exit', (code) => {
      if (code !== 0) fallbackKill();
    });
  };

  let closing: Promise<void> | null = null;
  return () =>
    (closing ??= (async () => {
      if (hasExited(proc)) return;
      const graceMs = o.stopGraceMs ?? STOP_GRACE_MS;
      const exited = new Promise<void>((resolve) => proc.once('exit', () => resolve()));
      const timers = [setTimeout(stop, graceMs)];
      if (!windows) timers.push(setTimeout(() => signal(-pid, 'SIGKILL'), graceMs + KILL_AFTER_MS));
      ask(stop);
      await exited;
      timers.forEach(clearTimeout);
    })());
}

const macQuitScript = (pid: number): string =>
  `ObjC.import('AppKit'); if (!$.NSRunningApplication.runningApplicationWithProcessIdentifier(${pid}).terminate) throw new Error('not running');`;

/** macOS: the same as Quit in the Dock, for this process. It keeps the tabs; Browser.close closes them first there. */
function quitOnMac(o: LaunchOptions, pid: number, stop: () => void): void {
  const asker = (o.spawn ?? nodeSpawn)('/usr/bin/osascript', ['-l', 'JavaScript', '-e', macQuitScript(pid)], { stdio: 'ignore' });
  asker.once('error', stop);
  asker.once('exit', (code) => {
    if (code !== 0) stop();
  });
}

/** Launches headful Chrome with a persistent profile communicating over CDP fds 3/4. */
export async function launchDesktopChrome(o: LaunchDesktopChromeOptions): Promise<LaunchedDesktopChrome> {
  const platform = o.platform ?? process.platform;
  const { proc, pid } = await startChrome(o, ['--remote-debugging-pipe', ...profileArgs(o), '--start-minimized'], {
    stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'],
    ...(platform === 'win32' ? { windowsHide: true, detached: false } : { detached: true }),
  });
  proc.stderr?.resume();

  const writeStream = proc.stdio[3] as Writable | null | undefined;
  const readStream = proc.stdio[4] as Readable | null | undefined;
  if (!writeStream || !readStream) {
    throw new Error('Chrome did not expose CDP pipe streams on fds 3 and 4');
  }

  const cdp = new PipeCdp(writeStream, readStream);
  const close = chromeCloser(o, proc, pid, (stop) => {
    if (platform === 'darwin') {
      quitOnMac(o, pid, stop);
      return;
    }
    try {
      cdp.send({ id: 0, method: 'Browser.close' });
    } catch {
      stop(); // the pipe is gone
    }
  });
  return { cdp, pid, close };
}

/**
 * Launches the same profile as ordinary Chrome, with no remote control, for the person to use while no agent is
 * connected. When Chrome already has the profile open, it shows a window there and this process exits.
 */
export async function launchOrdinaryChrome(o: LaunchOrdinaryChromeOptions): Promise<OrdinaryChrome> {
  const platform = o.platform ?? process.platform;
  const { proc, pid } = await startChrome(o, profileArgs(o), { stdio: 'ignore', detached: platform !== 'win32' });
  const close = chromeCloser(o, proc, pid, (stop) => {
    if (platform === 'darwin') {
      quitOnMac(o, pid, stop);
    } else if (platform === 'win32') {
      // Without /F, taskkill asks the windows to close (with /T it refuses, as the helpers have none).
      const asker = (o.spawn ?? nodeSpawn)('taskkill', ['/PID', String(pid)], { stdio: 'ignore', windowsHide: true });
      asker.once('error', stop);
    } else {
      stop();
    }
  });
  return {
    pid,
    onExit: (h) => {
      if (hasExited(proc)) h();
      else proc.once('exit', () => h());
    },
    close,
  };
}

/**
 * Closes an ordinary Chrome that an earlier engine run left open on this profile (after a crash): while it runs, a
 * controlled Chrome can't start there. Chrome's own lock names the process; it is only touched when its command line
 * is for this profile. Returns whether one was closed. macOS and Linux only: Windows has no readable lock.
 */
export async function closeLeftoverChrome(
  profileDir: string,
  o: { platform?: NodeJS.Platform; graceMs?: number } = {},
): Promise<boolean> {
  if ((o.platform ?? process.platform) === 'win32') return false;
  let pid: number;
  try {
    pid = Number(/-(\d+)$/.exec(fs.readlinkSync(path.join(profileDir, 'SingletonLock')))?.[1]);
  } catch {
    return false;
  }
  if (!pid) return false;
  const isOurs = () =>
    new Promise<boolean>((resolve) => {
      execFile('ps', ['-ww', '-o', 'command=', '-p', String(pid)], (err, stdout) => {
        resolve(!err && `${stdout.trim()} `.includes(`--user-data-dir=${profileDir} `));
      });
    });
  if (!(await isOurs())) return false;
  try {
    process.kill(pid, 'SIGTERM');
    const deadline = Date.now() + (o.graceMs ?? STOP_GRACE_MS);
    while (await isOurs()) {
      if (Date.now() > deadline) {
        process.kill(pid, 'SIGKILL');
        break;
      }
      await new Promise((r) => setTimeout(r, 50));
    }
  } catch {
    // It exited in between.
  }
  return true;
}
