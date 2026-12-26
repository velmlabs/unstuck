import { describe, it, expect, afterAll, beforeEach } from 'vitest';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { checkComputerUse, driverPath, findEngine, parsePs, parseWindowsProcesses, programPaths, smoke } from './desktop-smoke.mjs';

const base = fs.mkdtempSync(path.join(os.tmpdir(), 'desktop-smoke-'));
const dir = path.join(base, 'bin'); // the phone driver goes beside it, as in an installed app
fs.mkdirSync(dir);
afterAll(() => fs.rmSync(base, { recursive: true, force: true }));

/** An executable stand-in for the app or the engine. */
function script(name, body) {
  const file = path.join(dir, name);
  fs.writeFileSync(file, `#!/bin/sh\n${body}\n`, { mode: 0o755 });
  return file;
}
const isAlive = (pid) => {
  try {
    // A killed child can stay as a zombie until its new parent reaps it.
    return !execFileSync('ps', ['-o', 'stat=', '-p', String(pid)], { encoding: 'utf8' }).trim().startsWith('Z');
  } catch {
    return false;
  }
};

describe('process lists', () => {
  it('reads ps output', () => {
    expect(parsePs('    1     0 /sbin/init\n  42     1 /Apps/Unstuck.app/Contents/MacOS/unstuck-engine desktop-host\n\n')).toEqual([
      { pid: 1, ppid: 0, command: '/sbin/init' },
      { pid: 42, ppid: 1, command: '/Apps/Unstuck.app/Contents/MacOS/unstuck-engine desktop-host' },
    ]);
  });

  it('reads the Windows process list, one process or many, with and without a command line', () => {
    const one = { ProcessId: 5, ParentProcessId: 4, CommandLine: null };
    expect(parseWindowsProcesses(JSON.stringify(one))).toEqual([{ pid: 5, ppid: 4, command: '' }]);
    expect(parseWindowsProcesses(JSON.stringify([one, { ProcessId: 6, ParentProcessId: 5, CommandLine: 'x' }]))).toHaveLength(2);
  });

  it("finds only the app's own engine", () => {
    const engine = { pid: 12, ppid: 11, command: 'C:\\Unstuck\\unstuck-engine.exe desktop-host' };
    const helper = { pid: 11, ppid: 10, command: 'helper' };
    const other = { pid: 20, ppid: 1, command: 'unstuck-engine desktop-host' };
    const version = { pid: 13, ppid: 10, command: 'unstuck-engine --version' };
    expect(findEngine([other, version, helper, engine], 10)).toEqual(engine);
    expect(findEngine([other, version], 10)).toBeUndefined();
  });
});

// `plan6` starts the `plan6-desktop` beside it, as the real one does.
const PLAN6 = `[ "$1 $3" = "--config apps" ] && grep -q '^connect = "here"' "$2" || exit 9
why=$("$(dirname "$0")/plan6-desktop") && echo Notes && exit 0
echo "plan6: the driver did not start: \${why:-no answer}" >&2; exit 2`;
function computerUse() {
  script('plan6', PLAN6);
  script('plan6-desktop', 'exit 0');
}

describe('the computer-use engine in the installed app', () => {
  const app = path.join(dir, 'app');
  const check = (more) => () => checkComputerUse(app, more);
  beforeEach(computerUse);

  it('is beside the app', () => {
    expect(programPaths('/usr/bin/unstuck-desktop', 'linux')).toEqual(['/usr/bin/plan6', '/usr/bin/plan6-desktop']);
    expect(programPaths('/Unstuck/unstuck-desktop.exe', 'win32')).toEqual(['/Unstuck/plan6.exe', '/Unstuck/plan6-desktop.exe']);
  });

  it('passes when it lists the apps', () => {
    for (const platform of ['linux', 'darwin']) expect(check({ platform })()).toBe('listed 1 apps');
  });

  const NO_SCREEN = 'there is no X11 desktop here (DISPLAY is not set). With Wayland, choose';
  const WAYLAND = 'this desktop runs on Wayland, which does not say where windows are.';
  const MAC = 'macOS does not allow it yet. In System Settings, Privacy & Security, switch on the app you started plan6 from';
  it.each([
    ['linux', NO_SCREEN, true],
    ['linux', WAYLAND, true],
    ['linux', 'cannot reach the desktop: refused', false],
    ['linux', MAC, false],
    ['darwin', MAC, true],
    ['darwin', NO_SCREEN, false],
    ['win32', 'cannot reach the desktop', false],
    ['win32', MAC, false],
  ])('on %s, "%s" is fine: %s', (platform, why, fine) => {
    script('plan6-desktop', `echo "${why}"; exit 1`);
    if (fine) expect(check({ platform })()).toBe(`listed no apps: ${why}`);
    else expect(check({ platform })).toThrow(/does not work/);
  });

  it('fails when the list is empty', () => {
    script('plan6', 'exit 0');
    expect(check()).toThrow(/does not work: it listed no apps/);
  });

  it.each(['plan6', 'plan6-desktop'])('fails without %s, or with a broken one', (name) => {
    fs.writeFileSync(path.join(dir, name), 'junk');
    expect(check()).toThrow(/does not work/);
    fs.rmSync(path.join(dir, name));
    expect(check()).toThrow(new RegExp(`not in the installed app: .*${name}$`));
  });

  it('fails when it says nothing, or never ends', () => {
    script('plan6-desktop', 'exit 1');
    expect(check()).toThrow(/no answer/);
    script('plan6', 'exec sleep 30');
    expect(check({ timeoutMs: 300 })).toThrow(/ETIMEDOUT/);
  });
});

describe('smoke', () => {
  const fast = { timeoutMs: 4000, steadyMs: 600, pollMs: 100 };
  const jar = driverPath(path.join(dir, 'app'));
  beforeEach(() => {
    fs.mkdirSync(path.dirname(jar), { recursive: true });
    fs.writeFileSync(jar, 'PK\x03\x04 classes.dex');
    computerUse();
  });

  it('knows where each installer puts the phone driver', () => {
    const at = (app, platform) => path.relative('/', driverPath(app, platform)).replaceAll('\\', '/');
    expect(at('/Applications/Unstuck.app/Contents/MacOS/unstuck-desktop', 'darwin')).toBe('Applications/Unstuck.app/Contents/Resources/driver.jar');
    expect(at('/Unstuck/unstuck-desktop.exe', 'win32')).toBe('Unstuck/driver.jar');
    expect(at('/usr/bin/unstuck-desktop', 'linux')).toBe('usr/lib/Unstuck/driver.jar');
  });

  it('fails when the phone driver is missing or is something else', async () => {
    const app = script('good-app', `"${dir}/unstuck-engine" desktop-host &\nwait`);
    fs.writeFileSync(jar, 'no');
    await expect(smoke(app, fast)).rejects.toThrow(/phone driver .*driver\.jar/);
    fs.rmSync(jar);
    await expect(smoke(app, fast)).rejects.toThrow(/phone driver .*driver\.jar/);
  });

  it('fails when a computer-use program is missing', async () => {
    const app = script('good-app', `"${dir}/unstuck-engine" desktop-host &\nwait`);
    fs.rmSync(path.join(dir, 'plan6-desktop'));
    await expect(smoke(app, fast)).rejects.toThrow(/computer-use program .*plan6-desktop/);
  });

  it('passes when the engine keeps running, then stops the app and the engine', async () => {
    script('unstuck-engine', 'while :; do sleep 0.1; done');
    const app = script('good-app', `"${dir}/unstuck-engine" desktop-host &\nwait`);
    const pid = await smoke(app, fast);
    expect(pid).toBeGreaterThan(0);
    await expect.poll(() => isAlive(pid)).toBe(false);
  });

  it('fails when the app never starts the engine, and shows what the app printed', async () => {
    const app = script('no-engine-app', 'echo "no such file" >&2\nwhile :; do sleep 0.1; done');
    await expect(smoke(app, { ...fast, timeoutMs: 800 })).rejects.toThrow(/did not start[^]*no such file/);
  });

  it('fails when the engine keeps crashing', async () => {
    script('unstuck-engine', 'sleep 0.3');
    const app = script('crashy-app', `while :; do "${dir}/unstuck-engine" desktop-host; done`);
    await expect(smoke(app, { ...fast, timeoutMs: 2000 })).rejects.toThrow(/did not keep running/);
  });

  it('fails when the app exits or cannot be launched', async () => {
    await expect(smoke(script('dead-app', 'exit 3'), fast)).rejects.toThrow(/app exited \(3\)/);
    await expect(smoke(path.join(dir, 'missing'), fast)).rejects.toThrow(/ENOENT/);
  });

  it('runs from the command line', () => {
    const cli = path.join(import.meta.dirname, 'desktop-smoke.mjs');
    expect(() => execFileSync(process.execPath, [cli], { stdio: 'pipe' })).toThrow(/usage/);
  });
});

it('the desktop release checks every installer before it is uploaded', () => {
  const workflow = fs.readFileSync(path.join(import.meta.dirname, '../../.github/workflows/desktop.yml'), 'utf8');
  const uploaded = workflow.indexOf('name: desktop-${{ matrix.updater_target }}');
  for (const step of ['Check the installed app starts its engine (macOS)', 'Check the installed app starts its engine (Windows)']) {
    expect(workflow.indexOf(step), step).toBeGreaterThan(0);
    expect(workflow.indexOf(step), step).toBeLessThan(uploaded);
  }
});
