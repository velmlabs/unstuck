// Isolated Chrome profile registry stored in <profilesDir>/profiles.json (atomic writes).
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

export interface ProfileEntry {
  id: string;
  name: string;
  isDefault: boolean;
}

export interface ProfileInfo extends ProfileEntry {
  active: boolean;
}

export interface ProfileRegistryOptions {
  isActive?: (id: string) => boolean;
}

export interface ProfileRegistry {
  listProfiles(): ProfileInfo[];
  createProfile(name: string): ProfileEntry;
  renameProfile(id: string, name: string): ProfileEntry;
  wipeProfile(id: string): void;
  deleteProfile(id: string): void;
  resolveProfile(nameOrId?: string): ProfileEntry | null;
  profileDir(id: string): string;
}

const DEFAULT_PROFILE: ProfileEntry = {
  id: 'agent',
  name: 'Agent',
  isDefault: true,
};

const MAX_NAME_LEN = 64;
const REGISTRY_FILE = 'profiles.json';

function normalizeName(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.length === 0) throw new Error('profile name must not be empty');
  if (trimmed.length > MAX_NAME_LEN) throw new Error(`profile name is too long (max ${MAX_NAME_LEN} chars)`);
  return trimmed;
}

function slugify(name: string): string {
  const base = name
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 32);
  return base || 'profile';
}

export function createProfileRegistry(profilesDir: string, opts?: ProfileRegistryOptions): ProfileRegistry {
  const isActive = opts?.isActive ?? (() => false);
  const registryPath = path.join(profilesDir, REGISTRY_FILE);

  const profileDir = (id: string): string => path.join(profilesDir, id);

  const writeAtomic = (entries: ProfileEntry[]): void => {
    fs.mkdirSync(profilesDir, { recursive: true });
    const tmp = path.join(profilesDir, `${REGISTRY_FILE}.${process.pid}.${crypto.randomBytes(6).toString('hex')}.tmp`);
    fs.writeFileSync(tmp, JSON.stringify({ profiles: entries }, null, 2) + '\n', 'utf8');
    fs.renameSync(tmp, registryPath);
  };

  const load = (): ProfileEntry[] => {
    fs.mkdirSync(profilesDir, { recursive: true });
    if (fs.existsSync(registryPath)) {
      try {
        const parsed = JSON.parse(fs.readFileSync(registryPath, 'utf8')) as { profiles?: unknown };
        if (Array.isArray(parsed?.profiles) && parsed.profiles.length > 0) {
          const entries = parsed.profiles.filter(
            (e): e is ProfileEntry =>
              !!e &&
              typeof e === 'object' &&
              typeof (e as ProfileEntry).id === 'string' &&
              typeof (e as ProfileEntry).name === 'string' &&
              typeof (e as ProfileEntry).isDefault === 'boolean',
          );
          if (entries.length > 0) {
            return entries.map((e) => ({ ...e }));
          }
        }
      } catch {
        // Fall through to re-seed default profile on corrupt file.
      }
    }
    const seeded: ProfileEntry[] = [{ ...DEFAULT_PROFILE }];
    fs.mkdirSync(profileDir(DEFAULT_PROFILE.id), { recursive: true });
    writeAtomic(seeded);
    return seeded;
  };

  let entries: ProfileEntry[] = load();

  const findIndex = (id: string): number => {
    const idx = entries.findIndex((e) => e.id === id);
    if (idx === -1) throw new Error(`unknown profile: ${id}`);
    return idx;
  };

  const uniqueId = (name: string): string => {
    const base = slugify(name);
    if (!entries.some((e) => e.id === base)) return base;
    let n = 2;
    while (entries.some((e) => e.id === `${base}-${n}`)) n++;
    return `${base}-${n}`;
  };

  return {
    listProfiles(): ProfileInfo[] {
      return entries.map((e) => ({ ...e, active: isActive(e.id) }));
    },

    createProfile(name: string): ProfileEntry {
      const clean = normalizeName(name);
      const lower = clean.toLowerCase();
      if (entries.some((e) => e.name.toLowerCase() === lower)) {
        throw new Error(`profile "${clean}" already exists`);
      }
      const entry: ProfileEntry = { id: uniqueId(clean), name: clean, isDefault: false };
      fs.mkdirSync(profileDir(entry.id), { recursive: true });
      entries = [...entries, entry];
      writeAtomic(entries);
      return { ...entry };
    },

    renameProfile(id: string, name: string): ProfileEntry {
      const idx = findIndex(id);
      const clean = normalizeName(name);
      const lower = clean.toLowerCase();
      if (entries.some((e, i) => i !== idx && e.name.toLowerCase() === lower)) {
        throw new Error(`profile "${clean}" already exists`);
      }
      const updated: ProfileEntry = { ...entries[idx]!, name: clean };
      entries = entries.map((e, i) => (i === idx ? updated : e));
      writeAtomic(entries);
      return { ...updated };
    },

    wipeProfile(id: string): void {
      findIndex(id);
      if (isActive(id)) throw new Error(`cannot wipe active profile: ${id}`);
      const dir = profileDir(id);
      fs.rmSync(dir, { recursive: true, force: true });
      fs.mkdirSync(dir, { recursive: true });
    },

    deleteProfile(id: string): void {
      const idx = findIndex(id);
      if (entries[idx]!.isDefault) throw new Error('cannot delete default profile');
      if (isActive(id)) throw new Error(`cannot delete active profile: ${id}`);
      entries = entries.filter((_, i) => i !== idx);
      writeAtomic(entries);
      fs.rmSync(profileDir(id), { recursive: true, force: true });
    },

    resolveProfile(nameOrId?: string): ProfileEntry | null {
      if (nameOrId === undefined) {
        const def = entries.find((e) => e.isDefault) ?? entries[0];
        return def ? { ...def } : null;
      }
      const needle = nameOrId.trim().toLowerCase();
      if (!needle) return null;
      const byId = entries.find((e) => e.id.toLowerCase() === needle);
      if (byId) return { ...byId };
      const byName = entries.find((e) => e.name.toLowerCase() === needle);
      return byName ? { ...byName } : null;
    },

    profileDir,
  };
}
