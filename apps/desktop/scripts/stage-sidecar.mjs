#!/usr/bin/env node
// Stages the compiled `unstuck-engine` binary into `src-tauri/binaries/unstuck-engine-<target-triple>`
// as required by Tauri's `bundle.externalBin` configuration, builds the computer-use engine (`plan6` and
// `plan6-desktop`) into the same folder, and the phone driver into `src-tauri/binaries/driver.jar`
// (`bundle.resources`). With --dev it goes on without one of the last two when that can't be built.
import { execSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildComputerUse } from '../../../scripts/release/build-computer-use.mjs';
import { buildDriver } from '../../../scripts/release/build-driver.mjs';

const desktopDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = path.resolve(desktopDir, '..', '..');

function detectTargetTriple() {
  if (process.env.TAURI_ENV_TARGET_TRIPLE) return process.env.TAURI_ENV_TARGET_TRIPLE;
  const info = execSync('rustc -vV', { encoding: 'utf8' });
  const match = info.match(/^host:\s*(\S+)/m);
  if (!match) throw new Error('Could not determine Rust target triple from `rustc -vV`');
  return match[1];
}

const triple = detectTargetTriple();
const ext = triple.includes('windows') ? '.exe' : '';
const platformKey = `${process.platform}-${process.arch}`;

const candidates = [
  path.join(repoRoot, 'release', 'engines', triple, `unstuck-engine${ext}`),
  path.join(repoRoot, 'release', 'engines', platformKey, `unstuck-engine${ext}`),
  path.join(repoRoot, 'engine', 'dist', `unstuck-engine${ext}`),
];

const source = candidates.find((p) => fs.existsSync(p));
if (!source) {
  console.error(
    `Missing unstuck-engine sidecar binary. Checked:\n${candidates.map((c) => `  - ${c}`).join('\n')}\nBuild it first with: pnpm --filter @velmlabs/unstuck-engine build`,
  );
  process.exit(1);
}

const destDir = path.join(desktopDir, 'src-tauri', 'binaries');
fs.mkdirSync(destDir, { recursive: true });
const dest = path.join(destDir, `unstuck-engine-${triple}${ext}`);
fs.copyFileSync(source, dest);
if (!ext) {
  fs.chmodSync(dest, 0o755);
}
console.log(`staged ${path.relative(repoRoot, source)} -> ${path.relative(repoRoot, dest)}`);

for (const [build, without] of [
  [() => buildComputerUse({ triple, out: destDir }), 'computer use is'],
  [() => buildDriver({ out: path.join(destDir, 'driver.jar') }), 'phones are'],
]) {
  try {
    build();
  } catch (e) {
    console.error(e.message);
    if (!process.argv.includes('--dev')) process.exit(1);
    console.error(`Going on without it: ${without} not part of this build, everything else works.`);
  }
}
