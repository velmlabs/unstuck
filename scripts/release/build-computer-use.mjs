#!/usr/bin/env node
// Builds the computer-use engine (computer-use/): `plan6` and `plan6-desktop`, under the names that Tauri's
// `bundle.externalBin` wants, and the notices of the crates that are in them. Needs Rust, and on Linux libxkbcommon-dev.
// Usage: node scripts/release/build-computer-use.mjs <target triple> <folder to put them in>
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { sourceOf } from './computer-use-source.mjs';

const ENGINE_DIR = path.resolve(import.meta.dirname, '../../computer-use');
export const PROGRAMS = ['plan6', 'plan6-desktop'];
export const NOTICES = 'computer-use-notices.txt';
const SOURCE = 'plan6.source';

/** How cargo builds for `triple`. */
export function buildEnv(triple, env = process.env) {
  // Smaller installers. Nothing reads the names of functions in a released program.
  const vars = { ...env, CARGO_PROFILE_RELEASE_STRIP: 'symbols' };
  // As in the app itself (Tauri does it there): nobody has to install Microsoft's Visual C++ files first.
  if (triple.endsWith('windows-msvc')) vars.RUSTFLAGS = `${env.RUSTFLAGS ?? ''} -C target-feature=+crt-static`.trim();
  return vars;
}

/** Whether a program for Windows wants a file of Visual C++ that Windows doesn't have. */
export const needsVisualC = (file) => /(vcruntime|msvcp)\d+[\w-]*\.dll/i.test(fs.readFileSync(file, 'latin1'));

const MIT = `Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
`;

/** Whose the crates are that come without a licence text and without a name, from the LICENSE file of their repository. */
const HOLDERS = { 'https://github.com/xa11y/xa11y': '2025 Stephen Crowe' };

const isLicence = (file) => /^((un)?licen[cs]e|copy(ing|right)|notice)/i.test(path.basename(file)) && !file.endsWith('.rs');

/** The licence texts that a crate comes with, each with what it is for: the crate, or code from others in one of its folders. */
function licenceTexts(crate) {
  const dir = path.dirname(crate.manifest_path);
  const files = fs.readdirSync(dir, { recursive: true }).filter((f) => isLicence(f) && fs.statSync(path.join(dir, f)).isFile());
  const name = `${crate.name} ${crate.version}`;
  const own = `${name} (${crate.license}) ${crate.repository ?? ''}`.trim();
  const isOwn = (file) => path.dirname(file) === '.';
  const texts = files.map((f) => [fs.readFileSync(path.join(dir, f), 'utf8').replaceAll('\r\n', '\n').trim(), isOwn(f) ? own : `${name}: ${f.replaceAll('\\', '/')}`]);
  if (files.some(isOwn)) return texts;
  const holder = HOLDERS[crate.repository] ?? crate.authors.join(', ');
  if (crate.license !== 'MIT' || !holder) throw new Error(`${name} (${crate.license}) comes without its licence text: add it to the notices by hand`);
  return [[`Copyright (c) ${holder}\n\n${MIT.trim()}`, own], ...texts];
}

const LINE = '-'.repeat(80);

/** Rust's own page about its standard library, which is in every Rust program, as text. */
export function rustNotices(sysroot) {
  const file = path.join(sysroot, 'share/doc/rust/COPYRIGHT-library.html');
  if (!fs.existsSync(file)) throw new Error(`the notices of Rust's standard library are not there (${file}): use Rust from rustup`);
  const named = { lt: '<', gt: '>', quot: '"', amp: '&' };
  return fs
    .readFileSync(file, 'utf8')
    .replace(/<head>.*?<\/head>/s, '')
    .replace(/<[^>]+>/g, '')
    .replace(/&(?:#x([\da-f]+)|#(\d+)|(lt|gt|quot|amp));/gi, (_, hex, number, name) => named[name] ?? String.fromCodePoint(hex ? parseInt(hex, 16) : Number(number)))
    .replace(/\s*\n/g, (space) => (space.split('\n').length > 2 ? '\n\n' : '\n'))
    .trim();
}

/** The notices for everything that `cargo metadata` says is linked into the programs, each text once. */
export function notices(metadata) {
  const crates = new Map(metadata.packages.map((p) => [p.id, p]));
  const needs = new Map(metadata.resolve.nodes.map((n) => [n.id, n.deps]));
  const linked = new Set(metadata.workspace_members);
  for (const id of linked) for (const d of needs.get(id)) if (d.dep_kinds.some((k) => k.kind === null)) linked.add(d.pkg);
  const users = new Map();
  for (const crate of [...linked].map((id) => crates.get(id)).filter((c) => c.source)) {
    for (const [text, user] of licenceTexts(crate)) users.set(text, [...(users.get(text) ?? []), user]);
  }
  return `The computer-use engine of Unstuck Desktop (plan6 and plan6-desktop) contains the software below.\n\n${[...users].map(([text, names]) => `${LINE}\n${names.sort().join('\n')}\n${LINE}\n\n${text}\n`).join('\n')}`;
}

/** Builds both programs from this commit and puts them and the notices into `out`. Nothing older stays there when it fails. */
export function buildComputerUse({ triple, out, dir = ENGINE_DIR, source = sourceOf(), cargo = 'cargo', rustc = 'rustc', log = console.log }) {
  const ext = triple.includes('windows') ? '.exe' : '';
  const staged = PROGRAMS.map((name) => path.join(out, `${name}-${triple}${ext}`));
  for (const file of [...staged, path.join(out, NOTICES), path.join(out, SOURCE)]) fs.rmSync(file, { force: true });
  const target = path.join(dir, 'target');
  let metadata;
  let sysroot;
  try {
    execFileSync(cargo, ['build', '--release', '--locked', '--target', triple, '--target-dir', target], { cwd: dir, env: buildEnv(triple), stdio: 'inherit' });
    metadata = execFileSync(cargo, ['metadata', '--format-version', '1', '--locked', '--filter-platform', triple], { cwd: dir, encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 });
    sysroot = execFileSync(rustc, ['--print', 'sysroot'], { cwd: dir, encoding: 'utf8' }).trim();
  } catch (e) {
    throw new Error(`The computer-use engine could not be built (${e.message}). It needs Rust, and on Linux libxkbcommon-dev.`);
  }
  const built = PROGRAMS.map((name) => path.join(target, triple, 'release', name + ext));
  for (const file of built) if (ext && needsVisualC(file)) throw new Error(`${file} needs Visual C++ files that the installer doesn't bring`);
  const text = `${notices(JSON.parse(metadata))}\n${LINE}\nRust's standard library\n${LINE}\n\n${rustNotices(sysroot)}\n`;
  fs.mkdirSync(out, { recursive: true });
  built.forEach((file, i) => {
    fs.copyFileSync(file, staged[i]);
    log(`computer-use engine -> ${staged[i]}`);
  });
  fs.writeFileSync(path.join(out, NOTICES), text);
  fs.writeFileSync(path.join(out, SOURCE), source);
}

/* v8 ignore start -- the entry point; its proof is the release workflow */
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [triple, out] = process.argv.slice(2);
  if (!out) {
    console.error('usage: build-computer-use.mjs <target triple> <folder to put the programs in>');
    process.exit(2);
  }
  try {
    buildComputerUse({ triple, out: path.resolve(out) });
  } catch (e) {
    console.error(`::error::${e.message}`);
    process.exit(1);
  }
}
/* v8 ignore stop */
