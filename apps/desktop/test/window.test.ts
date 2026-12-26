import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createWindowSeen, listenAs } from '../src/window';

let hidden = false;
const turn = (value: boolean) => {
  hidden = value;
  document.dispatchEvent(new Event('visibilitychange'));
};
const settle = () => new Promise((done) => setTimeout(done));

beforeEach(() => {
  hidden = false;
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden);
});
afterEach(() => vi.restoreAllMocks());

/** Rust, with answers that the test gives when it wants to. */
function rust() {
  const answers: ((seen: boolean) => void)[] = [];
  let tell: (event: { payload: unknown }) => void = () => undefined;
  const invoke = vi.fn(() => new Promise((resolve) => answers.push(resolve)));
  const listen = vi.fn(async (_name: string, handler: typeof tell) => {
    tell = handler;
    return () => undefined;
  });
  return { deps: { invoke, listen } as never, invoke, listen, answers, tell: (payload: unknown) => tell({ payload }) };
}

describe('listenAs', () => {
  it('listens under the label of its window, so that it does not hear what is meant for another', async () => {
    const off = () => undefined;
    const listen = vi.fn(async () => off);
    const handler = () => undefined;
    expect(await listenAs('cu-approve', listen as never)('plan6', handler)).toBe(off);
    expect(listen.mock.calls).toEqual([['plan6', handler, { target: 'cu-approve' }]]);
  });
});

describe('createWindowSeen', () => {
  it('follows the document alone without Rust', () => {
    const seen = createWindowSeen();
    const heard = vi.fn();
    const off = seen.subscribe(heard);
    expect(seen.get()).toBe(true);
    turn(true);
    expect(seen.get()).toBe(false);
    expect(heard).toHaveBeenCalledTimes(1);
    off();
    turn(false);
    expect(seen.get()).toBe(true);
    expect(heard).toHaveBeenCalledTimes(1);
  });

  it('asks Rust when it loads, for a page that loads in a hidden window', async () => {
    const r = rust();
    const seen = createWindowSeen(r.deps);
    await settle();
    expect(r.listen).toHaveBeenCalledWith('window-seen', expect.any(Function));
    expect(r.invoke.mock.calls).toEqual([['window_seen']]);
    r.answers[0]!(false);
    await settle();
    expect(seen.get()).toBe(false);
  });

  it('is seen only when both Rust and the document say so', async () => {
    const r = rust();
    const seen = createWindowSeen(r.deps);
    const heard = vi.fn();
    seen.subscribe(heard);
    await settle();
    r.tell(false);
    expect(seen.get()).toBe(false);
    expect(heard).toHaveBeenCalledTimes(1);
    r.tell(true);
    expect(seen.get()).toBe(true);
    turn(true);
    expect(seen.get()).toBe(false);
    r.tell('something else');
    turn(false);
    expect(seen.get()).toBe(true);
  });

  it('does not let an answer replace what Rust said after the question', async () => {
    const r = rust();
    const seen = createWindowSeen(r.deps);
    await settle();
    r.tell(false);
    r.answers[0]!(true);
    await settle();
    expect(seen.get()).toBe(false);
  });

  it('asks again when the document is shown, in case Rust did not hear of it', async () => {
    const r = rust();
    const seen = createWindowSeen(r.deps);
    await settle();
    r.tell(false);
    turn(true);
    expect(r.invoke).toHaveBeenCalledTimes(1);
    turn(false);
    r.answers[1]!(true);
    await settle();
    expect(seen.get()).toBe(true);
  });

  it('goes on with the document when Rust does not answer', async () => {
    const fail = () => Promise.reject(new Error('not allowed'));
    const seen = createWindowSeen({ invoke: fail, listen: fail } as never);
    await settle();
    expect(seen.get()).toBe(true);
  });
});
