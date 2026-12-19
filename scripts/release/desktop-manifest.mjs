#!/usr/bin/env node
// Generates Tauri's desktop-latest.json updater manifest and SHA256SUMS.txt from built desktop release artifacts,
// and the build-time Tauri config overlay that turns the updater on when a signing public key is available.
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { sha256 } from './manifest.mjs';

export const DESKTOP_PLATFORMS = ['darwin-aarch64', 'darwin-x86_64', 'windows-x86_64'];

/**
 * Where installed apps look for updates: a rolling `desktop-latest` release that the workflow refreshes when a
 * `desktop-v*` release is published (other products' releases on this repo can be "latest", so
 * `releases/latest/download/...` would not be reliable).
 */
export const DESKTOP_UPDATER_ENDPOINT = 'https://github.com/velmlabs/unstuck/releases/download/desktop-latest/desktop-latest.json';

const PUBKEY_RE = /^[A-Za-z0-9+/]+={0,2}$/;

/**
 * Tauri config overlay (`tauri build --config <file>`) that enables the updater plugin and updater artifacts.
 * The committed tauri.conf.json has no updater section, so builds without a key ship with the updater off.
 */
export function buildUpdaterConfig(pubkey, endpoint = DESKTOP_UPDATER_ENDPOINT) {
  const key = String(pubkey ?? '').trim();
  if (!key || !PUBKEY_RE.test(key) || key.length < 40) {
    throw new Error('TAURI_UPDATER_PUBKEY is missing or not a base64 Tauri signing public key');
  }
  return {
    bundle: { createUpdaterArtifacts: true },
    plugins: { updater: { pubkey: key, endpoints: [endpoint] } },
  };
}

const PLATFORM_SET = new Set(DESKTOP_PLATFORMS);
const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;
const CHECKSUM_EXTS = ['.dmg', '.app.tar.gz', '-setup.exe', '.msi']; // what the release attaches (not the engine sidecar)

/** Strips leading `desktop-v` or `v` from a tag/version and validates semver shape. */
export function normalizeVersion(tagOrVersion) {
  const raw = String(tagOrVersion ?? '').trim();
  const stripped = raw.replace(/^(?:desktop-v|v)/, '');
  if (!SEMVER_RE.test(stripped)) {
    throw new Error(`Invalid version: "${raw}"`);
  }
  return stripped;
}

/** Builds Tauri v2's `latest.json` payload for the desktop updater. */
export function buildLatestJson({
  version,
  notes = '',
  pubDate = new Date().toISOString(),
  baseUrl = '',
  platforms,
  requireAll = false,
}) {
  const normalizedVersion = normalizeVersion(version);
  const entries = Object.entries(platforms ?? {});
  if (entries.length === 0) {
    throw new Error('At least one platform is required to build desktop-latest.json');
  }
  const cleanBase = baseUrl.replace(/\/+$/, '');
  const outPlatforms = {};
  const seenBasenames = new Map();
  const seenUrls = new Map();
  for (const [platform, info] of entries) {
    if (!PLATFORM_SET.has(platform)) {
      throw new Error(`Unsupported desktop platform: "${platform}"`);
    }
    const signature = String(info?.signature ?? '').trim();
    if (!signature) {
      throw new Error(`Missing signature for platform "${platform}"`);
    }
    if (info?.file) {
      const basename = path.basename(info.file);
      if (seenBasenames.has(basename)) {
        throw new Error(
          `Duplicate artifact basename "${basename}" shared by platforms "${seenBasenames.get(basename)}" and "${platform}"`,
        );
      }
      seenBasenames.set(basename, platform);
    }
    const url = info.url ?? `${cleanBase}/${encodeURIComponent(path.basename(info.file))}`;
    if (seenUrls.has(url)) {
      throw new Error(`Duplicate updater URL "${url}" shared by platforms "${seenUrls.get(url)}" and "${platform}"`);
    }
    seenUrls.set(url, platform);
    outPlatforms[platform] = { signature, url };
  }
  if (requireAll) {
    const missing = DESKTOP_PLATFORMS.filter((p) => !Object.prototype.hasOwnProperty.call(outPlatforms, p));
    if (missing.length > 0) {
      throw new Error(`Missing required desktop platform(s): ${missing.join(', ')}`);
    }
  }
  return {
    version: normalizedVersion,
    notes: String(notes).trim(),
    pub_date: pubDate,
    platforms: outPlatforms,
  };
}

/** Emits GNU sha256sum lines (`<hex>  <filename>\n`), sorted by filename. */
export function buildSha256Sums(files) {
  if (!files.length) return '';
  const seen = new Set();
  const entries = files.map((file) => {
    const name = path.basename(file);
    if (seen.has(name)) {
      throw new Error(`Duplicate artifact basename in SHA256SUMS: "${name}"`);
    }
    seen.add(name);
    return { name, digest: sha256(file) };
  });
  return (
    entries
      .sort((a, b) => a.name.localeCompare(b.name))
      .map(({ digest, name }) => `${digest}  ${name}`)
      .join('\n') + '\n'
  );
}

function walkFiles(dir) {
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkFiles(full));
    } else if (entry.isFile()) {
      results.push(full);
    }
  }
  return results;
}

function detectPlatformForFile(filePath, artifactsDir) {
  const rel = path.relative(artifactsDir, filePath).replace(/\\/g, '/');
  for (const platform of DESKTOP_PLATFORMS) {
    if (rel.includes(platform)) return platform;
  }
  const name = path.basename(filePath).toLowerCase();
  if (name.endsWith('.app.tar.gz')) {
    if (name.includes('aarch64') || name.includes('arm64')) return 'darwin-aarch64';
    if (name.includes('x64') || name.includes('x86_64')) return 'darwin-x86_64';
  }
  if (name.endsWith('.exe')) return 'windows-x86_64';
  return undefined;
}

/**
 * Scans `artifactsDir` for updater bundles (paired with `.sig`) and downloadable installers for `SHA256SUMS.txt`.
 */
export function discoverArtifacts(artifactsDir) {
  const allFiles = walkFiles(artifactsDir);
  const checksumFiles = allFiles
    .filter((file) => {
      const lower = path.basename(file).toLowerCase();
      return CHECKSUM_EXTS.some((ext) => lower.endsWith(ext));
    })
    .sort((a, b) => path.basename(a).localeCompare(path.basename(b)));

  const platforms = {};
  for (const file of allFiles) {
    if (!file.endsWith('.sig')) continue;
    const bundle = file.slice(0, -4);
    if (!fs.existsSync(bundle)) continue;
    const platform = detectPlatformForFile(bundle, artifactsDir);
    if (!platform) continue;
    platforms[platform] = {
      file: bundle,
      signature: fs.readFileSync(file, 'utf8').trim(),
    };
  }

  return { platforms, checksumFiles };
}

/** Discovers desktop artifacts and writes `desktop-latest.json` and `SHA256SUMS.txt` into `outDir`. */
export function writeDesktopReleaseManifests({
  artifactsDir,
  outDir,
  tag,
  repo = 'velmlabs/unstuck',
  notes,
  notesFile,
  pubDate = new Date().toISOString(),
  requireAll = false,
}) {
  const { platforms, checksumFiles } = discoverArtifacts(artifactsDir);
  const resolvedNotes = notesFile ? fs.readFileSync(notesFile, 'utf8') : (notes ?? '');
  const baseUrl = `https://github.com/${repo}/releases/download/${tag}`;
  // Without signed updater bundles (no signing key configured) only the checksums are written.
  const hasSignatures = Object.keys(platforms).length > 0;
  const latest =
    hasSignatures || requireAll
      ? buildLatestJson({
          version: tag,
          notes: resolvedNotes,
          pubDate,
          baseUrl,
          platforms,
          requireAll,
        })
      : null;
  if (checksumFiles.length === 0) {
    throw new Error(`No installers found in ${artifactsDir}`);
  }
  const sha256sums = buildSha256Sums(checksumFiles);

  fs.mkdirSync(outDir, { recursive: true });
  const latestPath = latest ? path.join(outDir, 'desktop-latest.json') : null;
  const sha256sumsPath = path.join(outDir, 'SHA256SUMS.txt');
  if (latest) fs.writeFileSync(latestPath, JSON.stringify(latest, null, 2) + '\n');
  fs.writeFileSync(sha256sumsPath, sha256sums);

  return { latest, sha256sums, latestPath, sha256sumsPath };
}

/** `updater-config --out <file>`: writes the overlay from TAURI_UPDATER_PUBKEY. */
export function writeUpdaterConfig(argv, env = process.env) {
  const outIdx = argv.indexOf('--out');
  const out = outIdx >= 0 ? argv[outIdx + 1] : undefined;
  if (!out) throw new Error('Usage: desktop-manifest.mjs updater-config --out <file>');
  fs.writeFileSync(out, JSON.stringify(buildUpdaterConfig(env.TAURI_UPDATER_PUBKEY), null, 2) + '\n');
  return out;
}

export function parseCliArgs(argv) {
  const opts = {};
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--artifacts') opts.artifactsDir = argv[++i];
    else if (arg === '--out') opts.outDir = argv[++i];
    else if (arg === '--tag') opts.tag = argv[++i];
    else if (arg === '--repo') opts.repo = argv[++i];
    else if (arg === '--notes-file') opts.notesFile = argv[++i];
    else if (arg === '--pub-date') opts.pubDate = argv[++i];
    else if (arg === '--require-all') opts.requireAll = true;
    else throw new Error(`Unknown argument: ${arg}`);
  }
  if (!opts.artifactsDir || !opts.outDir || !opts.tag) {
    throw new Error(
      'Usage: desktop-manifest.mjs --artifacts <dir> --out <dir> --tag <desktop-vX.Y.Z> [--repo <owner/repo>] [--notes-file <path>] [--pub-date <iso>] [--require-all]',
    );
  }
  return opts;
}

/* v8 ignore next 8 */
if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const [cmd, ...rest] = process.argv.slice(2);
  if (cmd === 'updater-config') writeUpdaterConfig(rest);
  else {
    const { latestPath } = writeDesktopReleaseManifests(parseCliArgs(process.argv.slice(2)));
    if (!latestPath) console.log('No updater signatures found: wrote SHA256SUMS.txt only.');
  }
}
