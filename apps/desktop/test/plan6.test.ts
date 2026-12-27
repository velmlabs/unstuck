// @vitest-environment node
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { isPlan6Event, type Plan6ToApp } from '../src/plan6';

/** Both directions of one conversation; `from` says who spoke. */
const recording = readFileSync(new URL('./fixtures/plan6-session.jsonl', import.meta.url), 'utf8')
  .trim()
  .split('\n')
  .map((line) => JSON.parse(line) as { from: string; m: unknown });

const field = { x: 1, y: 2, w: 3, h: 4, kind: 'text' };
const status = { t: 'status', protocol: 1, state: 'ready', device: 'linux', goal: null, paused: false, watching: false, takeover: false };

/** One good message of each type, and changes that each make it bad. */
const cases: Record<Plan6ToApp['t'], { good: object[]; bad: object[] }> = {
  status: {
    good: [status, { ...status, goal: 'share' }],
    bad: [{ protocol: '1' }, { state: 'busy' }, { device: 'ios' }, { goal: 1 }, { paused: 'no' }],
  },
  approve_request: {
    good: [
      { t: 'approve_request', id: 'a', text: 'Send', details: 'all of it', seconds: 60 },
      { t: 'approve_request', id: 'a', text: 'Send', details: 'all of it', seconds: 60, picture: 'abc' },
      { t: 'approve_request', id: 'a', text: 'Save', details: '', seconds: 60, always: { text: 'tap "Save" in notes' } },
    ],
    bad: [{ id: '' }, { id: 1 }, { details: undefined }, { seconds: Number.NaN }, { picture: 1 }, { always: true }, { always: {} }],
  },
  permits: {
    good: [
      { t: 'permits', permits: [{ id: 1, from: 'agent-7', text: 'tap "Save" in notes', most: 5, today: 1 }] },
      { t: 'permits', permits: [{ id: 2, from: null, text: 'tap "Save" in notes', most: 0, today: 0 }] },
      { t: 'permits', permits: [] },
    ],
    bad: [{ permits: {} }, { permits: [{ id: '1' }] }, { permits: [{ id: 1, from: 1, text: 'a', most: 1, today: 0 }] }],
  },
  needs_you: {
    good: [{ t: 'needs_you', id: 'a', kind: 'question', text: 'Which note?', seconds: 600 }],
    bad: [{ kind: 'other' }, { text: 1 }],
  },
  closed: { good: [{ t: 'closed', id: 'a', how: 'answered' }], bad: [{ how: 'gone' }] },
  activity: { good: [{ t: 'activity', at: 1, text: 'Planned' }], bad: [{ at: 'now' }] },
  result: {
    good: [{ t: 'result', ok: true, confirmed: true, cancelled: false, text: 'Done', seconds: 1, dollars: 0 }],
    bad: [{ ok: 1 }, { dollars: Number.POSITIVE_INFINITY }],
  },
  apps: {
    good: [{ t: 'apps', apps: [{ name: 'notes', allowed: true, commands: false }] }],
    bad: [{ apps: 'notes' }, { apps: [null] }, { apps: [[]] }, { apps: [{ name: 'notes' }] }],
  },
  picture: { good: [{ t: 'picture', n: 1, w: 2, h: 3, jpeg: 'abc' }], bad: [{ jpeg: null }] },
  fields: {
    good: [{ t: 'fields', fields: [field] }],
    bad: [{ fields: {} }, { fields: [{ ...field, kind: 'date' }] }],
  },
  focus: {
    good: [
      { t: 'focus', kind: null },
      { t: 'focus', kind: 'otp', field },
    ],
    bad: [{ kind: 'date' }, { field: {} }],
  },
  error: { good: [{ t: 'error', error: 'busy', detail: 'a goal is under way' }], bad: [{ error: 'other' }, { detail: 1 }] },
};

describe('isPlan6Event', () => {
  it('accepts every recorded message that goes to the app', () => {
    const toApp = recording.filter((line) => line.from === 'plan6');
    expect(toApp.length).toBeGreaterThan(0);
    for (const { m } of toApp) expect(isPlan6Event(m), JSON.stringify(m).slice(0, 200)).toBe(true);
  });

  it('refuses a status without its fields', () => {
    expect(isPlan6Event({ t: 'status' })).toBe(false);
  });

  it('refuses a type it does not know, and things that are not messages', () => {
    for (const v of [{ t: 'later_type' }, { t: 'toString' }, { t: 1 }, {}, null, undefined, 'status']) {
      expect(isPlan6Event(v), String(JSON.stringify(v))).toBe(false);
    }
  });

  it('accepts a message with one more field than it knows', () => {
    expect(isPlan6Event({ ...status, later: 'field' })).toBe(true);
  });

  it.each(Object.entries(cases))('checks the fields of %s', (_type, { good, bad }) => {
    for (const m of good) expect(isPlan6Event(m), JSON.stringify(m)).toBe(true);
    for (const change of bad) expect(isPlan6Event({ ...good[0], ...change }), JSON.stringify(change)).toBe(false);
  });
});
