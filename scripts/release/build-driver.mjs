#!/usr/bin/env node
// Builds driver.jar, the program that the computer-use engine puts on an Android phone, with
// computer-use/android/driver/build.sh. It is the same file for every system. Needs bash, curl and a JDK (11 or newer);
// build.sh downloads its two other tools itself, in fixed versions, and git ignores what it writes.
// Usage: node scripts/release/build-driver.mjs <where to put driver.jar>
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const DRIVER_DIR = path.resolve(import.meta.dirname, '../../computer-use/android/driver');

/** Whether `file` is a jar with a program for Android in it. */
export function isDriver(file) {
  if (!fs.existsSync(file)) return false;
  const data = fs.readFileSync(file);
  return data.subarray(0, 2).toString('latin1') === 'PK' && data.includes('classes.dex');
}

/** Builds the driver, unless the one from last time is newer than its sources, and copies it to `out`. */
export function buildDriver({ out, dir = DRIVER_DIR, javac = 'javac', log = console.log }) {
  const jar = path.join(dir, 'bin', 'driver.jar');
  const script = path.join(dir, 'build.sh');
  const sources = fs.readdirSync(path.join(dir, 'src'), { recursive: true }).map((f) => path.join(dir, 'src', f));
  const changed = Math.max(...[script, ...sources].map((f) => fs.statSync(f).mtimeMs));
  if (!isDriver(jar) || fs.statSync(jar).mtimeMs < changed) {
    try {
      execFileSync(javac, ['-version'], { stdio: 'pipe' });
    } catch {
      throw new Error('The phone driver (driver.jar) needs a JDK 11 or newer to build. Install one, for example from https://adoptium.net, so that `javac` works.');
    }
    // build.sh can end well without having built anything: an older file must not pass for a new one.
    fs.rmSync(jar, { force: true });
    try {
      execFileSync('bash', [script], { stdio: 'inherit' });
    } catch (e) {
      throw new Error(`${script} failed (${e.message}). It needs bash, curl and, the first time, the internet.`);
    }
    if (!isDriver(jar)) throw new Error(`${script} left no usable driver.jar`);
  }
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.copyFileSync(jar, out);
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
