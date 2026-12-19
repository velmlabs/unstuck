import { describe, it, expect } from 'vitest';
import { alertKindOf, PROTOCOL_MINOR, Methods } from '../src';

describe('guard and rpc additions', () => {
  it('maps check kinds to alert kinds', () => {
    expect(['challenge', 'approval', 'login', '2fa', 'ask'].map((k) => alertKindOf(k as never))).toEqual(['challenge', 'approval', 'login', 'login', 'other']);
  });
  it('minor 4: ask methods (minor 2), guard.detect (minor 3), desktop.connect (minor 4)', () => {
    expect(PROTOCOL_MINOR).toBe(4);
    expect(Methods.ask).toBe('ask');
    expect(Methods.askLink).toBe('ask.link');
    expect(Methods.guardDetect).toBe('guard.detect');
    expect(Methods.desktopConnect).toBe('desktop.connect');
  });
});
