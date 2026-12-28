import { describe, it, expect, afterAll, beforeEach } from 'vitest';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { parse } from 'yaml';
import { NOTICES, PROGRAMS, buildComputerUse, buildEnv, needsVisualC, notices, rustNotices } from './build-computer-use.mjs';

const root = path.resolve(import.meta.dirname, '../..');
const made = [];
afterAll(() => made.forEach((d) => fs.rmSync(d, { recursive: true, force: true })));

let dir;
let out;
beforeEach(() => {
  dir = fs.mkdtempSync(path.join(os.tmpdir(), 'computer use-'));
  out = path.join(dir, 'staged/binaries');
  made.push(dir);
});

/** What `cargo metadata` says about a program of ours and these crates. */
function metadata(...crates) {
  const packages = crates.map(({ files = {}, kind = null, ...c }) => {
    const folder = path.join(dir, 'crates', c.name);
    fs.mkdirSync(path.join(folder, 'licenses'), { recursive: true }); // some crates have a folder of that name
    for (const [name, text] of Object.entries(files)) {
      fs.mkdirSync(path.dirname(path.join(folder, name)), { recursive: true });
      fs.writeFileSync(path.join(folder, name), text);
    }
    return { id: c.name, version: '1.0.0', source: 'registry', authors: [], manifest_path: path.join(folder, 'Cargo.toml'), kind, ...c };
  });
  const deps = packages.map((p) => ({ pkg: p.id, dep_kinds: [{ kind: p.kind }] }));
  return {
    packages: [{ id: 'ours', name: 'plan6', source: null }, ...packages],
    workspace_members: ['ours'],
    resolve: { nodes: [{ id: 'ours', deps }, ...packages.map((p) => ({ id: p.id, deps: [] }))] },
  };
}

describe('notices', () => {
  it('has each licence text once, with the crates that use it, and no crate that is only for building', () => {
    const text = notices(
      metadata(
        { name: 'b', license: 'MIT', files: { 'LICENSE-MIT': 'Same text\r\n' }, repository: 'https://b' },
        { name: 'a', license: 'MIT', files: { LICENSE: 'Same text' } },
        { name: 'c', license: 'Apache-2.0', files: { COPYING: 'Other text', NOTICE: 'Notice of c', 'src.rs': 'code' } },
        { name: 'builder', license: 'GPL-3.0', kind: 'build' },
      ),
    );
    expect(text.match(/Same text/g)).toHaveLength(1);
    expect(text).toContain('a 1.0.0 (MIT)\nb 1.0.0 (MIT) https://b\n');
    expect(text).toContain('Other text');
    expect(text).toContain('Notice of c');
    expect(text).not.toMatch(/builder|code|plan6 1/);
  });

  it('has the texts of code from others inside a crate, and still needs its own', () => {
    const files = { 'third_party/fiat/LICENSE': 'Fiat text', 'src/spin/LICENSE-MIT': 'Spin text', 'src/license.rs': 'code', 'src/copying.rs': 'code', 'src/LicenseProtection/mod.rs': 'code' };
    const text = notices(metadata({ name: 'ring', license: 'ISC', files: { ...files, LICENSE: 'Ring text' } }));
    expect(text).toContain('ring 1.0.0 (ISC)\n');
    expect(text).toMatch(/ring 1\.0\.0: third_party\/fiat\/LICENSE\n-+\n\nFiat text/);
    expect(text).toMatch(/ring 1\.0\.0: src\/spin\/LICENSE-MIT\n-+\n\nSpin text/);
    expect(text).not.toContain('code');
    expect(notices(metadata({ name: 'own', license: 'MIT', authors: ['Ann'], files }))).toMatch(/\(c\) Ann[\s\S]*Fiat text/);
    expect(() => notices(metadata({ name: 'none', license: 'ISC', files }))).toThrow(/none 1\.0\.0 \(ISC\) comes without/);
  });

  it('writes the MIT text for a crate without one, and stops when it does not know the licence or whose it is', () => {
    const bare = (more) => notices(metadata({ name: 'bare', license: 'MIT', ...more }));
    expect(bare({ authors: ['Ann', 'Bo'] })).toMatch(/Copyright \(c\) Ann, Bo\n\nPermission is hereby granted/);
    expect(bare({ repository: 'https://github.com/xa11y/xa11y' })).toContain('Copyright (c) 2025 Stephen Crowe\n');
    expect(() => bare()).toThrow(/bare 1\.0\.0 \(MIT\) comes without/);
    expect(() => bare({ license: 'MPL-2.0' })).toThrow(/bare 1\.0\.0 \(MPL-2\.0\) comes without its licence text/);
  });
});

describe('rustNotices', () => {
  const sysroot = () => path.join(dir, 'rust');
  it("reads Rust's own page about its standard library as text", () => {
    fs.mkdirSync(path.join(sysroot(), 'share/doc/rust'), { recursive: true });
    fs.writeFileSync(path.join(sysroot(), 'share/doc/rust/COPYRIGHT-library.html'), '<html><head>\n<title>T</title></head>\n<h1>Rust</h1>\n\n\n\n<p><b>By:</b> A &lt;a@b&gt; &amp;amp; &quot;B&#39;s&quot; &#x2F;</p>\r\n');
    expect(rustNotices(sysroot())).toBe('Rust\n\nBy: A <a@b> &amp; "B\'s" /');
  });
  it('stops without it', () => expect(() => rustNotices(sysroot())).toThrow(/standard library.*rustup/));
});

describe('buildEnv', () => {
  it('puts the Visual C++ files into the programs for Windows, and only there', () => {
    expect(buildEnv('x86_64-pc-windows-msvc', { A: '1' })).toMatchObject({ A: '1', RUSTFLAGS: '-C target-feature=+crt-static' });
    expect(buildEnv('x86_64-pc-windows-msvc', { RUSTFLAGS: '-D warnings' }).RUSTFLAGS).toBe('-D warnings -C target-feature=+crt-static');
    expect(buildEnv('aarch64-apple-darwin', {})).toEqual({ CARGO_PROFILE_RELEASE_STRIP: 'symbols' });
  });
});

it.each([
  ['KERNEL32.dll api-ms-win-crt-heap-l1-1-0.dll', false],
  ['KERNEL32.dll\0VCRUNTIME140.dll\0', true],
  ['VCRUNTIME140_1.dll', true],
  ['MSVCP140.dll', true],
])('knows whether %s is of Visual C++', (text, needs) => {
  const file = path.join(dir, 'x.exe');
  fs.writeFileSync(file, text);
  expect(needsVisualC(file)).toBe(needs);
});

describe.skipIf(process.platform === 'win32')('buildComputerUse', () => {
  const LINUX = 'x86_64-unknown-linux-gnu';
  const staged = (triple = LINUX, ext = '') => PROGRAMS.map((p) => path.join(out, `${p}-${triple}${ext}`));
  /** A cargo that does `body` for `build` and knows no crates. `$5` is the triple, `$7` the folder. */
  function cargo(body) {
    const file = path.join(dir, 'cargo');
    fs.writeFileSync(path.join(dir, 'metadata.json'), JSON.stringify(metadata()));
    fs.writeFileSync(file, `#!/bin/sh\nif [ "$1" = metadata ]; then cat '${dir}/metadata.json'; exit; fi\n${body}\n`, { mode: 0o755 });
    return file;
  }
  /** A rustc that knows where it is. */
  function rustc() {
    const file = path.join(dir, 'rustc');
    fs.mkdirSync(path.join(dir, 'share/doc/rust'), { recursive: true });
    fs.writeFileSync(path.join(dir, 'share/doc/rust/COPYRIGHT-library.html'), '<p>The Rust Project</p>');
    fs.writeFileSync(file, `#!/bin/sh\n[ "$*" = "--print sysroot" ] && echo '${dir}'\n`, { mode: 0o755 });
    return file;
  }
  const makes = (text, ext = '') => `mkdir -p "$7/$5/release"; for p in plan6 plan6-desktop; do printf '${text}' > "$7/$5/release/$p${ext}"; done`;
  const build = (body, more) => buildComputerUse({ dir, out, source: 'one', cargo: cargo(body), rustc: rustc(), triple: LINUX, log: () => {}, ...more });

  it('puts both programs where Tauri looks for them, with their notices', () => {
    build(`[ "$1 $2 $3 $4" = "build --release --locked --target" ] || exit 9\n${makes('new')}`);
    for (const file of staged()) expect(fs.readFileSync(file, 'utf8')).toBe('new');
    expect(fs.readFileSync(path.join(out, 'plan6.source'), 'utf8')).toBe('one');
    expect(fs.readFileSync(path.join(out, NOTICES), 'utf8')).toMatch(/plan6-desktop[\s\S]*Rust's standard library[\s\S]*The Rust Project/);
  });

  it('leaves no older programs behind when it fails', () => {
    build(makes('old'));
    expect(() => build('exit 3')).toThrow(/could not be built.*libxkbcommon-dev/);
    expect(fs.readdirSync(out)).toEqual([]);
  });

  it('refuses a program for Windows that needs Visual C++', () => {
    const triple = 'x86_64-pc-windows-msvc';
    build(makes('fine', '.exe'), { triple });
    for (const file of staged(triple, '.exe')) expect(fs.existsSync(file)).toBe(true);
    expect(() => build(makes('VCRUNTIME140.dll', '.exe'), { triple })).toThrow(/needs Visual C\+\+/);
    expect(fs.readdirSync(out)).toEqual([]);
  });
});

it('runs from the command line', () => {
  const cli = path.join(import.meta.dirname, 'build-computer-use.mjs');
  expect(() => execFileSync(process.execPath, [cli], { stdio: 'pipe' })).toThrow(/usage/);
});

describe('the desktop release', () => {
  const { jobs } = parse(fs.readFileSync(path.join(root, '.github/workflows/desktop.yml'), 'utf8'));
  const { steps } = jobs.build;
  const at = (text) => steps.findIndex((s) => `${s.name} ${s.run}`.includes(text));
  const conf = JSON.parse(fs.readFileSync(path.join(root, 'apps/desktop/src-tauri/tauri.conf.json'), 'utf8'));

  it('builds the engine for each system before the installer, with the Rust that it is tested with', () => {
    const step = steps[at('build-computer-use.mjs "$TRIPLE" apps/desktop/src-tauri/binaries')];
    const tested = fs.readFileSync(path.join(root, '.github/workflows/computer-use.yml'), 'utf8').match(/toolchain install (\S+)/)[1];
    expect(step.env.RUSTUP_TOOLCHAIN).toBe(tested);
    expect(step.if).toBeUndefined();
    expect(steps.indexOf(step)).toBeLessThan(at('exec tauri build'));
  });

  it('checks the signature of both programs on a Mac', () => {
    expect(steps[at('Verify macOS code signature')].run).toContain(`for program in ${PROGRAMS.join(' ')}; do`);
  });

  it('puts the programs beside the app, and the notices into its resources', () => {
    expect(conf.bundle.externalBin).toEqual(['unstuck-engine', ...PROGRAMS].map((p) => `binaries/${p}`));
    expect(conf.bundle.resources[`binaries/${NOTICES}`]).toBe(NOTICES);
  });

  it('closes both programs before the Windows installer replaces them', () => {
    const hooks = fs.readFileSync(path.join(root, 'apps/desktop/src-tauri', conf.bundle.windows.nsis.installerHooks), 'utf8');
    for (const p of PROGRAMS) expect(hooks).toContain(`!insertmacro CLOSE_PROGRAM "$INSTDIR\\${p}.exe"`);
  });
});
