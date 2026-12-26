import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import {
  CU_ERRORS,
  THIS_COMPUTER,
  parseControllerMessage,
  parseDesktopMessage,
  parseDesktopPlaintext,
  type DesktopPlaintext,
} from '../src';

type From = 'controller' | 'desktop';
interface Fixture {
  valid: { from: From; m: { t: string } }[];
  invalid: { from: From; why: string; m: unknown }[];
}
// The desktop's Rust tests read the same file and must agree with it line by line.
const fixture = JSON.parse(readFileSync(new URL('./fixtures/computer-use-messages.json', import.meta.url), 'utf8')) as Fixture;
const parse = { controller: parseControllerMessage, desktop: parseDesktopMessage };

describe('computer-use messages', () => {
  it('names this computer and the errors', () => {
    expect(THIS_COMPUTER).toBe('this-computer');
    expect(CU_ERRORS).toEqual([
      'busy',
      'off',
      'not_yours',
      'unknown_device',
      'no_credits',
      'cloud_unreachable',
      'too_late',
      'bad_message',
    ]);
  });

  it('has a valid example of every message', () => {
    const seen = (from: From) => [...new Set(fixture.valid.filter((l) => l.from === from).map((l) => l.m.t))].sort();
    expect(seen('controller')).toEqual(['answer', 'approve', 'apps', 'goal', 'pause', 'resume', 'stop']);
    expect(seen('desktop')).toEqual(['activity', 'apps', 'question', 'question_closed', 'refused', 'result', 'status']);
  });

  it.each(fixture.valid.map((l, i) => [i, l.from, l.m.t, l] as const))('valid %i: %s %s', (_i, _from, _t, line) => {
    expect(parse[line.from](line.m)).toEqual(line.m);
  });

  it.each(fixture.invalid.map((l, i) => [i, l.from, l.why, l] as const))('invalid %i: %s, %s', (_i, _from, _why, line) => {
    expect(parse[line.from](line.m)).toBeNull();
  });

  // Not in the fixture: a lone surrogate is not text Rust can hold, so its JSON reader would reject the whole file.
  it('refuses half of a surrogate pair', () => {
    const goal = { t: 'goal', device: THIS_COMPUTER, id: 'goal-0001', goal: 'a\ud800b' };
    expect(parseControllerMessage(goal)).toBeNull();
  });

  it.each([undefined, NaN])('refuses a non-object: %s', (v) => {
    expect(parseControllerMessage(v)).toBeNull();
    expect(parseDesktopMessage(v)).toBeNull();
  });

  it.each([NaN, Infinity])('refuses a non-finite time: %s', (at) => {
    expect(parseDesktopMessage({ t: 'activity', device: THIS_COMPUTER, goal: 'goal-0001', at, text: 'x' })).toBeNull();
  });
});

describe('a computer-use message in the channel envelope', () => {
  it('passes any object through, unchecked', () => {
    const plain: DesktopPlaintext = { k: 'cu', m: { t: 'quit', anything: 1 } };
    expect(parseDesktopPlaintext(JSON.stringify(plain))).toEqual(plain);
  });

  it.each(['{"k":"cu"}', '{"k":"cu","m":null}', '{"k":"cu","m":"apps"}', '{"k":"cu","m":[]}', '{"k":"cu","m":{},"x":1}'])(
    'refuses %s',
    (raw) => {
      expect(parseDesktopPlaintext(raw)).toBeNull();
    },
  );
});
