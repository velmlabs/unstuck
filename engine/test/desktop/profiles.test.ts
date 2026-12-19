import { describe, it, expect, beforeEach, afterEach } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createProfileRegistry } from '../../src/desktop/profiles';

describe('createProfileRegistry', () => {
  let root: string;

  beforeEach(() => {
    root = fs.mkdtempSync(path.join(os.tmpdir(), 'unstuck-profiles-'));
  });

  afterEach(() => {
    fs.rmSync(root, { recursive: true, force: true });
  });

  it('seeds a default Agent profile on first run and persists profiles.json', () => {
    const reg = createProfileRegistry(root);
    const list = reg.listProfiles();
    expect(list).toEqual([{ id: 'agent', name: 'Agent', isDefault: true, active: false }]);
    expect(fs.existsSync(path.join(root, 'profiles.json'))).toBe(true);
    expect(fs.existsSync(path.join(root, 'agent'))).toBe(true);

    // Reloading from disk keeps the seeded profile without duplicating.
    const reg2 = createProfileRegistry(root);
    expect(reg2.listProfiles()).toEqual([{ id: 'agent', name: 'Agent', isDefault: true, active: false }]);
  });

  it('creates, renames, resolves (case-insensitively), wipes, and deletes profiles', () => {
    const reg = createProfileRegistry(root);
    const work = reg.createProfile('Work Account');
    expect(work).toMatchObject({ name: 'Work Account', isDefault: false });
    expect(work.id).toMatch(/^[a-z0-9_-]+$/);
    expect(fs.existsSync(reg.profileDir(work.id))).toBe(true);

    // Case-insensitive lookup by name and id, default when omitted
    expect(reg.resolveProfile()).toMatchObject({ id: 'agent', isDefault: true });
    expect(reg.resolveProfile('AGENT')).toMatchObject({ id: 'agent' });
    expect(reg.resolveProfile('work account')).toMatchObject({ id: work.id });
    expect(reg.resolveProfile(work.id.toUpperCase())).toMatchObject({ id: work.id });
    expect(reg.resolveProfile('nonexistent')).toBeNull();
    expect(reg.resolveProfile('')).toBeNull();

    // Rename
    const renamed = reg.renameProfile(work.id, 'Client A');
    expect(renamed.name).toBe('Client A');
    expect(reg.resolveProfile('client a')).toMatchObject({ id: work.id, name: 'Client A' });
    expect(reg.resolveProfile('work account')).toBeNull();

    // Wipe clears files in profile dir while keeping the entry
    const cookieFile = path.join(reg.profileDir(work.id), 'Cookies');
    fs.writeFileSync(cookieFile, 'secret-cookie');
    expect(fs.existsSync(cookieFile)).toBe(true);
    reg.wipeProfile(work.id);
    expect(fs.existsSync(cookieFile)).toBe(false);
    expect(fs.existsSync(reg.profileDir(work.id))).toBe(true);
    expect(reg.listProfiles().some((p) => p.id === work.id)).toBe(true);

    // Delete removes entry and directory
    reg.deleteProfile(work.id);
    expect(reg.listProfiles().some((p) => p.id === work.id)).toBe(false);
    expect(fs.existsSync(reg.profileDir(work.id))).toBe(false);
  });

  it('refuses deleting default profile, wiping or deleting active profile, and invalid names', () => {
    const active = new Set<string>();
    const reg = createProfileRegistry(root, { isActive: (id) => active.has(id) });
    const work = reg.createProfile('Work');

    // Cannot delete default
    expect(() => reg.deleteProfile('agent')).toThrow(/default/i);

    // Active profile cannot be wiped or deleted
    active.add(work.id);
    expect(reg.listProfiles().find((p) => p.id === work.id)?.active).toBe(true);
    expect(() => reg.wipeProfile(work.id)).toThrow(/active/i);
    expect(() => reg.deleteProfile(work.id)).toThrow(/active/i);

    // Inactive again -> wipe & delete succeed
    active.delete(work.id);
    reg.wipeProfile(work.id);
    reg.deleteProfile(work.id);

    // Validation & unknown errors
    expect(() => reg.createProfile('   ')).toThrow(/empty/i);
    expect(() => reg.createProfile('x'.repeat(65))).toThrow(/long/i);
    expect(() => reg.createProfile('agent')).toThrow(/exists/i);
    expect(() => reg.renameProfile('missing', 'New')).toThrow(/unknown/i);
    expect(() => reg.renameProfile('agent', '   ')).toThrow(/empty/i);
    expect(() => reg.wipeProfile('missing')).toThrow(/unknown/i);
    expect(() => reg.deleteProfile('missing')).toThrow(/unknown/i);
  });

  it('disambiguates colliding slug ids and handles symbol-only names', () => {
    const reg = createProfileRegistry(root);
    const p1 = reg.createProfile('Dev Ops');
    const p2 = reg.createProfile('Dev-Ops');
    expect(p1.id).toBe('dev-ops');
    expect(p2.id).toBe('dev-ops-2');

    const sym = reg.createProfile('!!!');
    expect(sym.id).toBe('profile');

    // Renaming to another profile's name fails, renaming to own name (different case) succeeds
    expect(() => reg.renameProfile(p2.id, 'dev ops')).toThrow(/exists/i);
    expect(reg.renameProfile(p1.id, 'DEV OPS').name).toBe('DEV OPS');
  });

  it('writes profiles.json atomically without leaving temp files behind', () => {
    const reg = createProfileRegistry(root);
    reg.createProfile('Personal');
    const files = fs.readdirSync(root);
    expect(files.filter((f) => f.includes('.tmp'))).toEqual([]);
  });
});
