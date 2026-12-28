#!/usr/bin/env node
// Builds driver.jar, the program that the computer-use engine puts on an Android phone, with
// computer-use/android/driver/build.sh. It is the same file for every system. Needs bash, curl and a JDK (11 or newer);
// build.sh downloads its two other tools itself, in fixed versions, and git ignores what it writes.
// Usage: node scripts/release/build-driver.mjs <where to put driver.jar>
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { sourceOf } from './computer-use-source.mjs';

const DRIVER_DIR = path.resolve(import.meta.dirname, '../../computer-use/android/driver');

/** Whether `file` is a jar with a program for Android in it. */
export function isDriver(file) {
  if (!fs.existsSync(file)) return false;
  const data = fs.readFileSync(file);
  return data.subarray(0, 2).toString('latin1') === 'PK' && data.includes('classes.dex');
}

/** The program to run build.sh with. On Windows a plain `bash` can be that of WSL, which has other tools and paths. */
export function findBash(platform = process.platform, gitPath = () => execFileSync('git', ['--exec-path'], { encoding: 'utf8' })) {
  if (platform !== 'win32') return 'bash';
  try {
    // <Git>/mingw64/libexec/git-core
    const bash = path.join(gitPath().trim(), '../../../bin/bash.exe');
    if (fs.existsSync(bash)) return bash;
  } catch {
    // no Git
  }
  throw new Error('The phone driver (driver.jar) needs the bash of Git for Windows to build. Install it from https://gitforwindows.org.');
}

/** Builds the driver, unless the one from last time was made from the same `source`, and copies it to `out`. No older one stays there when it fails. */
export function buildDriver({ out, dir = DRIVER_DIR, source = sourceOf(), javac = 'javac', bash = findBash, log = console.log }) {
  for (const file of [out, `${out}.source`]) fs.rmSync(file, { force: true });
  const jar = path.join(dir, 'bin', 'driver.jar');
  const script = path.join(dir, 'build.sh');
  // Not by the times of the files: a copy of a newer version can bring older ones.
  const madeFrom = `${jar}.source`;
  if (!isDriver(jar) || !fs.existsSync(madeFrom) || fs.readFileSync(madeFrom, 'utf8') !== source) {
    try {
      execFileSync(javac, ['-version'], { stdio: 'pipe' });
    } catch {
      throw new Error('The phone driver (driver.jar) needs a JDK 11 or newer to build. Install one, for example from https://adoptium.net, so that `javac` works.');
    }
    const program = bash();
    // build.sh can end well without having built anything: an older file must not pass for a new one.
    for (const file of [jar, madeFrom]) fs.rmSync(file, { force: true });
    try {
      // By its name alone: build.sh looks for its folder in the path, and does not expect that of Windows.
      execFileSync(program, ['build.sh'], { cwd: dir, stdio: 'inherit' });
    } catch (e) {
      throw new Error(`${script} failed (${e.message}). It needs bash, curl, sha256sum and, the first time, the internet.`);
    }
    if (!isDriver(jar)) throw new Error(`${script} left no usable driver.jar`);
    fs.writeFileSync(madeFrom, source);
  }
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.copyFileSync(jar, out);
  fs.copyFileSync(madeFrom, `${out}.source`);
  log(`phone driver -> ${out}`);
}

/* v8 ignore start -- the entry point; its proof is the release workflow */
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const out = process.argv[2];
  if (!out) {
    console.error('usage: build-driver.mjs <where to put driver.jar>');
    process.exit(2);
  }
  try {
    buildDriver({ out: path.resolve(out) });
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
/* v8 ignore stop */
