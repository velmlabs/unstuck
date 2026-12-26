import { describe, it, expect, afterAll, beforeEach } from 'vitest';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { parse } from 'yaml';
import { buildDriver, findBash, isDriver } from './build-driver.mjs';

const root = path.resolve(import.meta.dirname, '../..');
const made = [];
afterAll(() => made.forEach((d) => fs.rmSync(d, { recursive: true, force: true })));

const JAR = 'PK\x03\x04 classes.dex';
let dir;
let out;

/** A driver folder whose build.sh does `body`. */
function driver(body) {
  fs.mkdirSync(path.join(dir, 'src/plan6'), { recursive: true });
  fs.writeFileSync(path.join(dir, 'src/plan6/Driver.java'), 'class Driver {}');
  fs.writeFileSync(path.join(dir, 'build.sh'), `cd "$(dirname "$0")"; mkdir -p bin\necho run >> runs\n${body}\n`);
}
const makes = (text) => `printf '${text}' > bin/driver.jar`;
const GOOD = makes('PK\\003\\004 classes.dex');
const runs = () => fs.readFileSync(path.join(dir, 'runs'), 'utf8').split('\n').length - 1;
const build = (more) => buildDriver({ dir, out, javac: 'true', log: () => {}, ...more });

beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), 'build driver-'));
  out = path.join(dir, 'staged/binaries/driver.jar');
  made.push(dir);
});

describe('buildDriver', () => {
  it('builds the driver and puts it where it is wanted', () => {
    driver(GOOD);
    build();
    expect(fs.readFileSync(out, 'latin1')).toBe(JAR);
  });

  it('builds again only when a source is newer', () => {
    driver(GOOD);
    build();
    build();
    expect(runs()).toBe(1);
    const later = new Date(Date.now() + 5000);
    fs.utimesSync(path.join(dir, 'src/plan6/Driver.java'), later, later);
    build();
    expect(runs()).toBe(2);
  });

  it('says what to install when there is no JDK', () => {
    driver(GOOD);
    expect(() => build({ javac: path.join(dir, 'no-javac') })).toThrow(/JDK 11 or newer/);
    expect(() => build({ javac: 'false' })).toThrow(/JDK 11 or newer/); // a Mac has a javac that only asks for Java
    expect(fs.existsSync(out)).toBe(false);
  });

  it('leaves no older driver behind when it fails, so that a dev build does not use it', () => {
    driver('exit 3');
    fs.mkdirSync(path.dirname(out), { recursive: true });
    fs.writeFileSync(out, JAR);
    expect(() => build()).toThrow(/build\.sh failed/);
    expect(fs.existsSync(out)).toBe(false);
  });

  it('takes the bash of Git on Windows, and says so when there is none', () => {
    const git = path.join(dir, 'Git/mingw64/libexec/git-core');
    const find = () => findBash('win32', () => `${git}\n`);
    expect(find).toThrow(/Git for Windows/);
    expect(() => findBash('win32', () => execFileSync('false'))).toThrow(/Git for Windows/);
    const bash = path.join(dir, 'Git/bin/bash.exe');
    fs.mkdirSync(path.dirname(bash), { recursive: true });
    fs.writeFileSync(bash, '');
    expect(find()).toBe(bash);
    expect(findBash('darwin')).toBe('bash');
    driver(GOOD);
    expect(() => build({ bash: () => findBash('win32', () => 'nowhere') })).toThrow(/^The phone driver .*Git for Windows/);
  });

  it('never passes off an older or a broken driver as the new one', () => {
    driver('exit 0');
    fs.mkdirSync(path.join(dir, 'bin'));
    fs.writeFileSync(path.join(dir, 'bin/driver.jar'), JAR);
    fs.utimesSync(path.join(dir, 'bin/driver.jar'), new Date(0), new Date(0));
    expect(() => build()).toThrow(/no usable driver\.jar/);
    driver(makes('half'));
    expect(() => build()).toThrow(/no usable driver\.jar/);
    driver('exit 3');
    expect(() => build()).toThrow(/build\.sh failed/);
    expect(fs.existsSync(out)).toBe(false);
  });
});

it('knows a driver from something else', () => {
  const file = path.join(dir, 'x.jar');
  expect(isDriver(file)).toBe(false);
  fs.writeFileSync(file, 'PK\x03\x04 other');
  expect(isDriver(file)).toBe(false);
  fs.writeFileSync(file, JAR);
  expect(isDriver(file)).toBe(true);
});

it('runs from the command line', () => {
  const cli = path.join(import.meta.dirname, 'build-driver.mjs');
  expect(() => execFileSync(process.execPath, [cli], { stdio: 'pipe' })).toThrow(/usage/);
});

describe('the desktop release', () => {
  const { jobs } = parse(fs.readFileSync(path.join(root, '.github/workflows/desktop.yml'), 'utf8'));
  const at = (job, text) => jobs[job].steps.findIndex((s) => `${s.name} ${s.uses} ${s.run}`.includes(text));

  it('builds the driver once and stages it before the installers', () => {
    expect(at('engines', 'build-driver.mjs release/engines/driver.jar')).toBeGreaterThan(0);
    expect(at('engines', 'build-driver.mjs')).toBeLessThan(at('engines', 'upload-artifact'));
    const staged = at('build', 'cp release/engines/driver.jar apps/desktop/src-tauri/binaries/driver.jar');
    expect(staged).toBeGreaterThan(at('build', 'download-artifact'));
    expect(staged).toBeLessThan(at('build', 'exec tauri build'));
  });

  it('puts it into every installer under the name that the app looks for', () => {
    const conf = JSON.parse(fs.readFileSync(path.join(root, 'apps/desktop/src-tauri/tauri.conf.json'), 'utf8'));
    expect(conf.bundle.resources).toEqual({ 'binaries/driver.jar': 'driver.jar' });
  });
});
