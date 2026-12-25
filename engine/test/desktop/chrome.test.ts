import { EventEmitter } from 'node:events';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { PassThrough } from 'node:stream';
import type { ChildProcess, SpawnOptions } from 'node:child_process';
import { describe, expect, it, vi } from 'vitest';
import { spawn } from 'node:child_process';
import { closeLeftoverChrome, findDesktopBrowser, launchDesktopChrome, launchOrdinaryChrome } from '../../src/desktop/chrome';

function makeFakeProc(pid: number | null = 4242) {
  const proc = new EventEmitter() as ChildProcess & {
    kill: ReturnType<typeof vi.fn>;
    exitCode: number | null;
    signalCode: NodeJS.Signals | null;
    pid: number | undefined;
    stdio: [null, null, PassThrough, PassThrough, PassThrough];
    stderr: PassThrough;
  };
  const stderr = new PassThrough();
  const fd3 = new PassThrough();
  const fd4 = new PassThrough();
  proc.pid = pid ?? undefined;
  proc.exitCode = null;
  proc.signalCode = null;
  proc.stderr = stderr;
  proc.stdio = [null, null, stderr, fd3, fd4];
  proc.kill = vi.fn((sig?: NodeJS.Signals) => {
    proc.signalCode = sig ?? 'SIGTERM';
    proc.emit('exit', null, proc.signalCode);
    return true;
  });
  return { proc, fd3, fd4 };
}

describe('findDesktopBrowser', () => {
  it('finds Chrome stable on darwin and never returns Edge', () => {
    const macChrome = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
    const userChrome = '/Users/alice/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
    const macEdge = '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge';

    expect(findDesktopBrowser('darwin', { HOME: '/Users/alice' }, (p) => p === macChrome)).toEqual({
      path: macChrome,
      kind: 'chrome',
    });
    expect(findDesktopBrowser('darwin', { HOME: '/Users/alice' }, (p) => p === userChrome)).toEqual({
      path: userChrome,
      kind: 'chrome',
    });
    expect(findDesktopBrowser('darwin', { HOME: '/Users/alice' }, (p) => p === macEdge)).toBeNull();
  });

  it('finds Chrome stable on linux and never returns Edge', () => {
    expect(findDesktopBrowser('linux', {}, (p) => p === '/usr/bin/google-chrome-stable')).toEqual({
      path: '/usr/bin/google-chrome-stable',
      kind: 'chrome',
    });
    expect(findDesktopBrowser('linux', {}, (p) => p === '/usr/bin/google-chrome')).toEqual({
      path: '/usr/bin/google-chrome',
      kind: 'chrome',
    });
    expect(findDesktopBrowser('linux', {}, (p) => p === '/opt/google/chrome/google-chrome')).toEqual({
      path: '/opt/google/chrome/google-chrome',
      kind: 'chrome',
    });
    expect(findDesktopBrowser('linux', {}, (p) => p === '/usr/bin/microsoft-edge')).toBeNull();
  });

  it('finds Chrome or falls back to Edge on win32', () => {
    const env = {
      PROGRAMFILES: 'C:\\Program Files',
      'PROGRAMFILES(X86)': 'C:\\Program Files (x86)',
      LOCALAPPDATA: 'C:\\Users\\alice\\AppData\\Local',
    };
    const chromePath = 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe';
    const edgePath = 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';

    expect(findDesktopBrowser('win32', env, (p) => p === chromePath || p === edgePath)).toEqual({
      path: chromePath,
      kind: 'chrome',
    });
    expect(findDesktopBrowser('win32', env, (p) => p === edgePath)).toEqual({
      path: edgePath,
      kind: 'edge',
    });
    // Works with empty env using default Program Files paths and USERPROFILE fallback
    expect(findDesktopBrowser('win32', { USERPROFILE: 'C:\\Users\\bob' }, (p) => p === edgePath)).toEqual({
      path: edgePath,
      kind: 'edge',
    });
  });

  it('returns null when no browser exists or platform is unsupported', () => {
    expect(findDesktopBrowser('darwin', {}, () => false)).toBeNull();
    expect(findDesktopBrowser('linux', {}, () => false)).toBeNull();
    expect(findDesktopBrowser('win32', {}, () => false)).toBeNull();
    expect(findDesktopBrowser('freebsd', {}, () => true)).toBeNull();
  });

  it('honors CHROME_PATH when set and present', () => {
    expect(findDesktopBrowser('linux', { CHROME_PATH: '/custom/chrome' }, (p) => p === '/custom/chrome')).toEqual({
      path: '/custom/chrome',
      kind: 'chrome',
    });
  });

  it('can be called with default arguments', () => {
    const res = findDesktopBrowser();
    expect(res === null || typeof res.path === 'string').toBe(true);
  });
});

describe('launchDesktopChrome', () => {
  it('passes the exact headful pipe args and stdio fds 3/4 on POSIX', async () => {
    const { proc, fd3, fd4 } = makeFakeProc(9001);
    const calls: Array<{ cmd: string; args: readonly string[]; opts: SpawnOptions }> = [];
    const fakeSpawn = vi.fn((cmd: string, args: readonly string[], opts: SpawnOptions) => {
      calls.push({ cmd, args, opts });
      if (cmd === '/usr/bin/osascript') {
        const asker = new EventEmitter();
        queueMicrotask(() => asker.emit('exit', 1));
        return asker;
      }
      return proc;
    });
    const killProcess = vi.fn((pid: number, sig: NodeJS.Signals) => {
      expect(pid).toBe(9001);
      proc.signalCode = sig;
      proc.emit('exit', null, sig);
    });

    const launched = await launchDesktopChrome({
      browserPath: '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
      profileDir: '/tmp/agent-profile',
      downloadsDir: '/tmp/agent-downloads',
      spawn: fakeSpawn as unknown as typeof import('node:child_process').spawn,
      platform: 'darwin',
      env: {},
      stopGraceMs: 10,
      killProcess,
    });

    expect(launched.pid).toBe(9001);
    expect(calls).toHaveLength(1);
    expect(calls[0]!.cmd).toBe('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome');
    expect(calls[0]!.args).toEqual([
      '--remote-debugging-pipe',
      '--user-data-dir=/tmp/agent-profile',
      '--no-first-run',
      '--no-default-browser-check',
      '--start-minimized',
    ]);
    expect(calls[0]!.opts.stdio).toEqual(['ignore', 'ignore', 'pipe', 'pipe', 'pipe']);
    expect(calls[0]!.opts.detached).toBe(true);

    // PipeCdp is wired to fd 3 (write) and fd 4 (read)
    const sent: Buffer[] = [];
    fd3.on('data', (c: Buffer) => sent.push(c));
    launched.cdp.send({ id: 1, method: 'Browser.getVersion' });
    expect(Buffer.concat(sent).toString('utf8')).toBe('{"id":1,"method":"Browser.getVersion"}\0');

    const msgs: unknown[] = [];
    launched.cdp.onMessage((m) => msgs.push(m));
    fd4.write('{"id":1,"result":{"product":"Chrome"}}\0');
    expect(msgs).toEqual([{ id: 1, result: { product: 'Chrome' } }]);

    // Quits like the Dock does; a signal only when that fails, as here.
    await launched.close();
    expect(calls[1]!.args.at(-1)).toContain('ProcessIdentifier(9001).terminate');
    expect(killProcess).toHaveBeenCalledWith(9001, 'SIGTERM');

    // Calling close() a second time is a no-op
    await launched.close();
    expect(killProcess).toHaveBeenCalledTimes(1);
  });

  it('adds --headless=new when UNSTUCK_DESKTOP_HEADLESS=1', async () => {
    const { proc } = makeFakeProc(9002);
    const fakeSpawn = vi.fn(() => proc);

    const launched = await launchDesktopChrome({
      browserPath: '/usr/bin/google-chrome',
      profileDir: '/tmp/p',
      downloadsDir: '/tmp/d',
      spawn: fakeSpawn as unknown as typeof import('node:child_process').spawn,
      platform: 'linux',
      env: { UNSTUCK_DESKTOP_HEADLESS: '1' },
      stopGraceMs: 10,
      killProcess: () => {
        proc.signalCode = 'SIGTERM';
        proc.emit('exit', null, 'SIGTERM');
      },
    });

    const args = (fakeSpawn.mock.calls[0] as unknown[])[1] as string[];
    expect(args).toContain('--headless=new');
    await launched.close();
  });

  it('escalates to SIGKILL after grace period and falls back to proc.kill if group kill fails', async () => {
    const { proc } = makeFakeProc(9003);
    const killProcess = vi.fn((_pid: number, sig: NodeJS.Signals) => {
      if (sig === 'SIGTERM') {
        throw new Error('ESRCH');
      }
      proc.signalCode = sig;
      proc.emit('exit', null, sig);
    });
    // Override proc.kill so SIGTERM does not immediately exit, forcing SIGKILL escalation
    proc.kill = vi.fn((sig?: NodeJS.Signals) => {
      if (sig === 'SIGKILL') {
        proc.signalCode = 'SIGKILL';
        proc.emit('exit', null, 'SIGKILL');
      }
      return true;
    });

    const launched = await launchDesktopChrome({
      browserPath: '/usr/bin/google-chrome',
      profileDir: '/tmp/p',
      downloadsDir: '/tmp/d',
      spawn: (() => proc) as unknown as typeof import('node:child_process').spawn,
      platform: 'linux',
      env: {},
      stopGraceMs: 20,
      killProcess,
    });

    await launched.close();
    expect(killProcess).toHaveBeenCalledWith(9003, 'SIGTERM');
    expect(proc.kill).toHaveBeenCalledWith('SIGTERM');
    expect(killProcess).toHaveBeenCalledWith(-9003, 'SIGKILL');
  });

  it('uses windowsHide and kills process tree with taskkill on win32', async () => {
    const { proc, fd3 } = makeFakeProc(7777);
    const killerProc = new EventEmitter() as ChildProcess;
    const spawnCalls: Array<{ cmd: string; args: readonly string[]; opts: SpawnOptions }> = [];
    const fakeSpawn = vi.fn((cmd: string, args: readonly string[], opts: SpawnOptions) => {
      spawnCalls.push({ cmd, args, opts });
      if (cmd === 'taskkill') {
        queueMicrotask(() => {
          killerProc.emit('exit', 0, null);
          proc.exitCode = 1;
          proc.emit('exit', 1, null);
        });
        return killerProc;
      }
      return proc;
    });

    const launched = await launchDesktopChrome({
      browserPath: 'C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe',
      profileDir: 'C:\\profile',
      downloadsDir: 'C:\\downloads',
      spawn: fakeSpawn as unknown as typeof import('node:child_process').spawn,
      platform: 'win32',
      env: {},
      stopGraceMs: 10,
    });

    expect(spawnCalls[0]!.opts.windowsHide).toBe(true);
    expect(spawnCalls[0]!.opts.detached).toBe(false);

    const asked: string[] = [];
    fd3.on('data', (c: Buffer) => asked.push(c.toString('utf8')));
    await launched.close();
    // Chrome is asked to close first, so it can save the newest sign-ins; the kill is the fallback.
    expect(asked.join('')).toContain('Browser.close');
    expect(spawnCalls[1]!.cmd).toBe('taskkill');
    expect(spawnCalls[1]!.args).toEqual(['/PID', '7777', '/T', '/F']);
    expect(spawnCalls[1]!.opts.windowsHide).toBe(true);
  });

  it('falls back to proc.kill on win32 if taskkill errors', async () => {
    const { proc } = makeFakeProc(7778);
    const killerProc = new EventEmitter() as ChildProcess;
    const fakeSpawn = vi.fn((cmd: string) => {
      if (cmd === 'taskkill') {
        queueMicrotask(() => killerProc.emit('error', new Error('ENOENT')));
        return killerProc;
      }
      return proc;
    });

    const launched = await launchDesktopChrome({
      browserPath: 'C:\\chrome.exe',
      profileDir: 'C:\\profile',
      downloadsDir: 'C:\\downloads',
      spawn: fakeSpawn as unknown as typeof import('node:child_process').spawn,
      platform: 'win32',
      env: {},
      stopGraceMs: 10,
    });

    await launched.close();
    expect(proc.kill).toHaveBeenCalled();
  });

  it('falls back to proc.kill on win32 if taskkill exits non-zero while proc is still running', async () => {
    const { proc } = makeFakeProc(7779);
    const killerProc = new EventEmitter() as ChildProcess;
    const fakeSpawn = vi.fn((cmd: string) => {
      if (cmd === 'taskkill') {
        queueMicrotask(() => killerProc.emit('exit', 1, null));
        return killerProc;
      }
      return proc;
    });

    const launched = await launchDesktopChrome({
      browserPath: 'C:\\chrome.exe',
      profileDir: 'C:\\profile',
      downloadsDir: 'C:\\downloads',
      spawn: fakeSpawn as unknown as typeof import('node:child_process').spawn,
      platform: 'win32',
      env: {},
      stopGraceMs: 10,
    });

    await launched.close();
    expect(proc.kill).toHaveBeenCalled();
  });

  it('close() resolves immediately if process already exited', async () => {
    const { proc } = makeFakeProc(9004);
    proc.exitCode = 0;
    const killProcess = vi.fn();

    const launched = await launchDesktopChrome({
      browserPath: '/usr/bin/google-chrome',
      profileDir: '/tmp/p',
      downloadsDir: '/tmp/d',
      spawn: (() => proc) as unknown as typeof import('node:child_process').spawn,
      platform: 'linux',
      env: {},
      stopGraceMs: 10,
      killProcess,
    });

    await launched.close();
    expect(killProcess).not.toHaveBeenCalled();
  });

  it('rejects when spawn fails with an error event or fds 3/4 are missing', async () => {
    const { proc: errProc } = makeFakeProc(null);
    await expect(
      launchDesktopChrome({
        browserPath: '/nonexistent/chrome',
        profileDir: '/tmp/p',
        downloadsDir: '/tmp/d',
        spawn: (() => {
          queueMicrotask(() => errProc.emit('error', new Error('ENOENT')));
          return errProc;
        }) as unknown as typeof import('node:child_process').spawn,
        platform: 'linux',
        env: {},
      }),
    ).rejects.toThrow(/ENOENT/);

    const badProc = new EventEmitter() as ChildProcess;
    (badProc as { pid: number }).pid = 1111;
    (badProc as { stdio: unknown[] }).stdio = [null, null, null, null, null];
    await expect(
      launchDesktopChrome({
        browserPath: '/usr/bin/google-chrome',
        profileDir: '/tmp/p',
        downloadsDir: '/tmp/d',
        spawn: (() => badProc) as unknown as typeof import('node:child_process').spawn,
        platform: 'linux',
        env: {},
      }),
    ).rejects.toThrow(/fds 3 and 4/);
  });

  it('communicates over real fds 3/4 with a real child process and kills it on close()', async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'desktop-chrome-test-'));
    const fakeBin = path.join(dir, 'fake-chrome.mjs');
    fs.writeFileSync(
      fakeBin,
      `#!${process.execPath}
import fs from 'node:fs';
const r = fs.createReadStream(null, { fd: 3 });
const w = fs.createWriteStream(null, { fd: 4 });
let buf = '';
r.on('data', (chunk) => {
  buf += chunk.toString('utf8');
  let i;
  while ((i = buf.indexOf('\\0')) !== -1) {
    const msg = JSON.parse(buf.slice(0, i));
    buf = buf.slice(i + 1);
    w.write(JSON.stringify({ id: msg.id, echo: msg.method }) + '\\0');
  }
});
setInterval(() => {}, 10_000);
`,
    );
    fs.chmodSync(fakeBin, 0o755);

    const launched = await launchDesktopChrome({
      browserPath: fakeBin,
      profileDir: path.join(dir, 'profile'),
      downloadsDir: path.join(dir, 'downloads'),
      stopGraceMs: 100,
      env: {},
    });

    try {
      const reply = await new Promise<unknown>((resolve) => {
        launched.cdp.onMessage(resolve);
        launched.cdp.send({ id: 42, method: 'Browser.getVersion' });
      });
      expect(reply).toEqual({ id: 42, echo: 'Browser.getVersion' });
    } finally {
      await launched.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }

    // Verify process is actually gone
    expect(() => process.kill(launched.pid, 0)).toThrow();
  });
});

type Spawn = typeof import('node:child_process').spawn;

describe('restoreTabs', () => {
  it('reopens the previous tabs only when asked', async () => {
    const { proc } = makeFakeProc(9100);
    const fakeSpawn = vi.fn((_cmd: string, _args: string[]) => proc);
    const base = {
      browserPath: '/chrome',
      profileDir: '/tmp/p',
      downloadsDir: '/tmp/d',
      spawn: fakeSpawn as unknown as Spawn,
      platform: 'linux' as const,
      env: {},
    };
    await launchDesktopChrome(base);
    await launchDesktopChrome({ ...base, restoreTabs: true });
    expect(fakeSpawn.mock.calls[0]![1]).not.toContain('--restore-last-session');
    expect(fakeSpawn.mock.calls[1]![1]).toContain('--restore-last-session');
  });
});

describe('launchOrdinaryChrome', () => {
  it('starts Chrome on the profile without remote control, and reports when it exits', async () => {
    const { proc } = makeFakeProc(9200);
    const fakeSpawn = vi.fn((_cmd: string, _args: string[], _opts: SpawnOptions) => proc);
    const killProcess = vi.fn(() => {
      proc.signalCode = 'SIGTERM';
      proc.emit('exit', null, 'SIGTERM');
    });
    const chrome = await launchOrdinaryChrome({
      browserPath: '/chrome',
      profileDir: '/tmp/p',
      restoreTabs: true,
      spawn: fakeSpawn as unknown as Spawn,
      platform: 'linux',
      env: {},
      stopGraceMs: 10,
      killProcess,
    });
    const [cmd, args, opts] = fakeSpawn.mock.calls[0]!;
    expect(cmd).toBe('/chrome');
    expect(args).toEqual(['--user-data-dir=/tmp/p', '--no-first-run', '--no-default-browser-check', '--restore-last-session']);
    expect(opts).toEqual({ stdio: 'ignore', detached: true });

    const onExit = vi.fn();
    chrome.onExit(onExit);
    await chrome.close();
    expect(killProcess).toHaveBeenCalledWith(9200, 'SIGTERM');
    expect(onExit).toHaveBeenCalledTimes(1);
    const late = vi.fn();
    chrome.onExit(late);
    expect(late).toHaveBeenCalledTimes(1);
  });

  it('on win32 asks Chrome to close, and forces it only when it stays open', async () => {
    const { proc } = makeFakeProc(9201);
    const kills: string[][] = [];
    const fakeSpawn = vi.fn((cmd: string, args: string[]) => {
      if (cmd !== 'taskkill') return proc;
      kills.push(args);
      const killer = new EventEmitter();
      queueMicrotask(() => {
        killer.emit('exit', 0);
        if (args.includes('/F')) {
          proc.exitCode = 1;
          proc.emit('exit', 1, null);
        }
      });
      return killer;
    });
    const chrome = await launchOrdinaryChrome({
      browserPath: 'C:\\chrome.exe',
      profileDir: 'C:\\p',
      spawn: fakeSpawn as unknown as Spawn,
      platform: 'win32',
      env: { UNSTUCK_DESKTOP_HEADLESS: '1' },
      stopGraceMs: 10,
    });
    expect(fakeSpawn.mock.calls[0]![1]).toContain('--headless=new');
    await chrome.close();
    expect(kills).toEqual([['/PID', '9201'], ['/PID', '9201', '/T', '/F']]);
  });

  it('on win32 does not force Chrome when it closes by itself', async () => {
    const { proc } = makeFakeProc(9202);
    const kills: string[][] = [];
    const fakeSpawn = vi.fn((cmd: string, args: string[]) => {
      if (cmd !== 'taskkill') return proc;
      kills.push(args);
      const killer = new EventEmitter();
      queueMicrotask(() => {
        killer.emit('exit', 0);
        proc.exitCode = 0;
        proc.emit('exit', 0, null);
      });
      return killer;
    });
    const chrome = await launchOrdinaryChrome({
      browserPath: 'C:\\chrome.exe',
      profileDir: 'C:\\p',
      spawn: fakeSpawn as unknown as Spawn,
      platform: 'win32',
      env: {},
    });
    await chrome.close();
    expect(kills).toEqual([['/PID', '9202']]);
  });

  it('on macOS quits that Chrome like the Dock does, and signals it only when that fails', async () => {
    for (const [code, signals] of [[0, 0], [1, 1]] as const) {
      const { proc } = makeFakeProc(9203);
      const fakeSpawn = vi.fn((cmd: string, _args: string[]) => {
        if (cmd !== '/usr/bin/osascript') return proc;
        const asker = new EventEmitter();
        queueMicrotask(() => {
          asker.emit('exit', code);
          if (code === 0) {
            proc.exitCode = 0;
            proc.emit('exit', 0, null);
          }
        });
        return asker;
      });
      const killProcess = vi.fn(() => {
        proc.signalCode = 'SIGTERM';
        proc.emit('exit', null, 'SIGTERM');
      });
      const chrome = await launchOrdinaryChrome({
        browserPath: '/chrome',
        profileDir: '/tmp/p',
        spawn: fakeSpawn as unknown as Spawn,
        platform: 'darwin',
        env: {},
        killProcess,
      });
      await chrome.close();
      expect(fakeSpawn.mock.calls[1]![1].at(-1)).toContain('ProcessIdentifier(9203).terminate');
      expect(killProcess).toHaveBeenCalledTimes(signals);
    }
  });

  it('stops a controlled Chrome whose pipe is already gone', async () => {
    const { proc, fd3 } = makeFakeProc(9204);
    const killProcess = vi.fn(() => {
      proc.signalCode = 'SIGTERM';
      proc.emit('exit', null, 'SIGTERM');
    });
    const chrome = await launchDesktopChrome({
      browserPath: '/chrome',
      profileDir: '/tmp/p',
      downloadsDir: '/tmp/d',
      spawn: (() => proc) as unknown as Spawn,
      platform: 'linux',
      env: {},
      killProcess,
    });
    fd3.destroy();
    await chrome.close();
    expect(killProcess).toHaveBeenCalledWith(9204, 'SIGTERM');
  });

  it('rejects when Chrome cannot start', async () => {
    await expect(launchOrdinaryChrome({ browserPath: '/nonexistent/chrome', profileDir: '/tmp/p' })).rejects.toThrow(
      /could not start/,
    );
  });
});

describe('closeLeftoverChrome', () => {
  const withDir = async (fn: (dir: string) => Promise<void>) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'leftover-'));
    try {
      await fn(dir);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  };
  const sleeper = (code: string, ...args: string[]) =>
    new Promise<ReturnType<typeof spawn>>((resolve) => {
      const p = spawn(process.execPath, ['-e', `${code};setInterval(()=>{},1e4);console.log('up')`, '--', ...args], {
        stdio: ['ignore', 'pipe', 'ignore'],
      });
      p.stdout!.once('data', () => resolve(p));
    });
  const lock = (dir: string, pid: number) => fs.symlinkSync(`my-mac.local-${pid}`, path.join(dir, 'SingletonLock'));

  it('closes a Chrome an earlier run left open on this profile', () =>
    withDir(async (dir) => {
      const p = await sleeper('', `--user-data-dir=${dir}`);
      lock(dir, p.pid!);
      expect(await closeLeftoverChrome(dir)).toBe(true);
      await vi.waitFor(() => expect(p.signalCode).toBe('SIGTERM'));
    }));

  it('forces one that ignores the request', () =>
    withDir(async (dir) => {
      const p = await sleeper("process.on('SIGTERM',()=>{})", `--user-data-dir=${dir}`);
      lock(dir, p.pid!);
      expect(await closeLeftoverChrome(dir, { graceMs: 100 })).toBe(true);
      await vi.waitFor(() => expect(p.signalCode).toBe('SIGKILL'));
    }));

  it('never touches another program that now has the same process id', () =>
    withDir(async (dir) => {
      const p = await sleeper('', `--user-data-dir=${dir}-other`);
      lock(dir, p.pid!);
      expect(await closeLeftoverChrome(dir)).toBe(false);
      expect(p.signalCode).toBeNull();
      p.kill('SIGKILL');
    }));

  it('does nothing without a lock, with an unreadable one, for a dead process, or on win32', () =>
    withDir(async (dir) => {
      expect(await closeLeftoverChrome(dir)).toBe(false);
      fs.symlinkSync('garbage', path.join(dir, 'SingletonLock'));
      expect(await closeLeftoverChrome(dir)).toBe(false);
      fs.rmSync(path.join(dir, 'SingletonLock'));
      lock(dir, 2 ** 22 + 1);
      expect(await closeLeftoverChrome(dir)).toBe(false);
      expect(await closeLeftoverChrome(dir, { platform: 'win32' })).toBe(false);
    }));
});
