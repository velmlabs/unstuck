// Finds and launches headful desktop Chrome (or Edge on Windows) with a persistent profile over a CDP pipe.
import { spawn as nodeSpawn, type ChildProcess, type SpawnOptions } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type { Readable, Writable } from 'node:stream';
import { PipeCdp } from './pipe-cdp';

const STOP_GRACE_MS = 3_000;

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

export interface LaunchDesktopChromeOptions {
  browserPath: string;
  profileDir: string;
  downloadsDir: string;
  spawn?: typeof nodeSpawn;
  headless?: boolean;
  env?: Record<string, string | undefined>;
  platform?: NodeJS.Platform;
  stopGraceMs?: number;
  killProcess?: (pid: number, signal: NodeJS.Signals) => void;
}

export interface LaunchedDesktopChrome {
  cdp: PipeCdp;
  pid: number;
  close(): Promise<void>;
}

/** Launches headful Chrome with a persistent profile communicating over CDP fds 3/4. */
export async function launchDesktopChrome(o: LaunchDesktopChromeOptions): Promise<LaunchedDesktopChrome> {
  const spawnImpl = o.spawn ?? nodeSpawn;
  const platform = o.platform ?? process.platform;
  const env = o.env ?? process.env;
  const killProcess = o.killProcess ?? ((pid: number, signal: NodeJS.Signals) => process.kill(pid, signal));
  const graceMs = o.stopGraceMs ?? STOP_GRACE_MS;

  const args = [
    '--remote-debugging-pipe',
    `--user-data-dir=${o.profileDir}`,
    '--no-first-run',
    '--no-default-browser-check',
    '--start-minimized',
  ];
  if (o.headless ?? env.UNSTUCK_DESKTOP_HEADLESS === '1') {
    args.push('--headless=new');
  }

  const spawnOpts: SpawnOptions =
    platform === 'win32'
      ? { stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'], windowsHide: true, detached: false }
      : { stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'], detached: true };

  const proc: ChildProcess = spawnImpl(o.browserPath, args, spawnOpts);
  proc.stderr?.resume();

  const pid = await new Promise<number>((resolve, reject) => {
    if (proc.pid !== undefined) {
      resolve(proc.pid);
      return;
    }
    proc.once('spawn', () => resolve(proc.pid!));
    proc.once('error', (err) => reject(new Error(`could not start ${o.browserPath}: ${err.message}`)));
  });

  const writeStream = proc.stdio[3] as Writable | null | undefined;
  const readStream = proc.stdio[4] as Readable | null | undefined;
  if (!writeStream || !readStream) {
    throw new Error('Chrome did not expose CDP pipe streams on fds 3 and 4');
  }

  const cdp = new PipeCdp(writeStream, readStream);

  let closing: Promise<void> | null = null;
  const signalPosix = (sig: NodeJS.Signals) => {
    try {
      killProcess(-pid, sig);
    } catch {
      try {
        proc.kill(sig);
      } catch {
        // already exited
      }
    }
  };

  const close = (): Promise<void> =>
    (closing ??= (async () => {
      if (proc.exitCode !== null || proc.signalCode !== null) return;
      const exited = new Promise<void>((resolve) => proc.once('exit', () => resolve()));
      if (platform === 'win32') {
        const fallbackKill = () => {
          if (proc.exitCode !== null || proc.signalCode !== null) return;
          try {
            proc.kill();
          } catch {
            // already exited
          }
        };
        const killer = spawnImpl('taskkill', ['/PID', String(pid), '/T', '/F'], {
          stdio: 'ignore',
          windowsHide: true,
        });
        killer.once('error', fallbackKill);
        killer.once('exit', (code) => {
          if (code !== 0) fallbackKill();
        });
        await exited;
      } else {
        signalPosix('SIGTERM');
        const timer = setTimeout(() => signalPosix('SIGKILL'), graceMs);
        await exited;
        clearTimeout(timer);
      }
    })());

  return { cdp, pid, close };
}
