import { act, StrictMode } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { LivePicture, type PictureSource } from '../src/components/LivePicture';
import { WindowSeenContext } from '../src/window';

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

type Picture = Parameters<Parameters<PictureSource['onPicture']>[0]>[0];

let container: HTMLDivElement;
let root: Root;
let hidden = false;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
  hidden = false;
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function fakeSource() {
  const listeners = new Set<(p: Picture) => void>();
  const source = {
    watch: vi.fn(async (_on: boolean) => undefined),
    drawn: vi.fn(async (_n: number) => undefined),
    renewPicture: vi.fn(async () => undefined),
    onEvent: () => () => undefined,
    onPicture: (cb: (p: Picture) => void) => {
      listeners.add(cb);
      return () => void listeners.delete(cb);
    },
  } satisfies PictureSource;
  const send = (n: number, jpeg = `jpeg${n}`) => act(async () => listeners.forEach((cb) => cb({ n, w: 1280, h: 800, jpeg })));
  return { source, listeners, send, watched: () => source.watch.mock.calls.map(([on]) => on), drawn: () => source.drawn.mock.calls.map(([n]) => n) };
}

let badge: string | null = null;
const setBadge = (next: string | null) => void (badge = next);
const show = (source: PictureSource, live = true, working = false) =>
  act(async () => root.render(<LivePicture source={source} live={live} working={working} viewOnly label="This computer" onBadge={setBadge} />));
const img = () => container.querySelector('img');
const isOld = () => container.querySelector('.live-picture-old') !== null;
const happens = (event: 'load' | 'error') => act(async () => void img()!.dispatchEvent(new Event(event)));
const setHidden = (value: boolean) =>
  act(async () => {
    hidden = value;
    document.dispatchEvent(new Event('visibilitychange'));
  });

describe('LivePicture', () => {
  it('watches from when it is there until it is gone', async () => {
    const f = fakeSource();
    await show(f.source);
    await show(f.source);
    expect(f.watched()).toEqual([true]);
    expect(container.textContent).toContain('Waiting for the picture…');
    expect(container.textContent).toContain('View only');
    await act(async () => root.render(null));
    expect(f.watched()).toEqual([true, false]);
    expect(f.listeners.size).toBe(0);
  });

  it('still watches when React runs its effects twice', async () => {
    const f = fakeSource();
    await act(async () =>
      root.render(
        <StrictMode>
          <LivePicture source={f.source} live working={false} label="Phone" onBadge={setBadge} />
        </StrictMode>,
      ),
    );
    expect(f.watched()).toEqual([true, false, true]);
    expect(f.listeners.size).toBe(1);
    expect(container.textContent).not.toContain('View only');
    await f.send(1);
    await happens('load');
    expect(new Set(f.drawn())).toEqual(new Set([1]));
  });

  it('does not watch while the window is hidden', async () => {
    const f = fakeSource();
    await show(f.source);
    await setHidden(true);
    await setHidden(true);
    expect(f.watched()).toEqual([true, false]);
    await setHidden(false);
    expect(f.watched()).toEqual([true, false, true]);
    await setHidden(true);
    await act(async () => root.render(null));
    expect(f.watched()).toEqual([true, false, true, false]);
  });

  it('starts to watch when a window that was hidden is shown', async () => {
    hidden = true;
    const f = fakeSource();
    await show(f.source);
    expect(f.watched()).toEqual([]);
    await setHidden(false);
    expect(f.watched()).toEqual([true]);
  });

  it('says that a picture was drawn only when the window has shown it', async () => {
    const f = fakeSource();
    await show(f.source);
    await f.send(1);
    expect(img()!.getAttribute('src')).toBe('data:image/jpeg;base64,jpeg1');
    expect(img()!.alt).toBe('This computer');
    expect(f.drawn()).toEqual([]);
    await happens('load');
    expect(container.textContent).not.toContain('Waiting');
    expect(f.drawn()).toEqual([1]);
    // A picture that can't be read must not hold up the next ones.
    await f.send(2);
    await happens('error');
    expect(f.drawn()).toEqual([1, 2]);
  });

  it('loads a picture that looks the same as the last one, so that it is answered too', async () => {
    const f = fakeSource();
    await show(f.source);
    await f.send(1, 'same');
    await happens('load');
    const src = vi.spyOn(HTMLImageElement.prototype, 'src', 'set');
    await f.send(2, 'same');
    expect(src).toHaveBeenCalledWith('data:image/jpeg;base64,same');
    await happens('load');
    expect(f.drawn()).toEqual([1, 2]);
  });

  it('dims the last picture while the device is offline, and until the next one is shown', async () => {
    const f = fakeSource();
    await show(f.source);
    await f.send(1);
    await happens('load');
    expect(isOld()).toBe(false);
    await show(f.source, false);
    expect(isOld()).toBe(true);
    expect(img()).not.toBeNull();
    expect(container.textContent).toContain('Not connected');
    await show(f.source);
    expect(isOld()).toBe(true);
    expect(container.textContent).toContain('Waiting for the picture…');
    await f.send(2);
    expect(isOld()).toBe(true);
    await happens('load');
    expect(isOld()).toBe(false);
    expect(container.querySelector('[role="status"]')).toBeNull();
    expect(badge).toBe('Live');
    expect(f.watched()).toEqual([true]);
    await act(async () => root.render(null));
    expect(badge).toBeNull();
  });

  it('dims a picture that no other follows, before the device says that it is offline', async () => {
    vi.useFakeTimers();
    const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
    const f = fakeSource();
    await show(f.source);
    await f.send(1);
    await happens('load');
    // A screen on which nothing moves is sent again every 5 seconds.
    for (const n of [2, 3, 4]) {
      await wait(6000);
      await f.send(n);
      await happens('load');
    }
    await wait(14_000);
    expect(isOld()).toBe(false);
    await wait(1000);
    expect(isOld()).toBe(true);
    expect(container.textContent).toContain('Waiting for the picture…');
    await f.send(5);
    await happens('load');
    expect(isOld()).toBe(false);
  });

  it('keeps the picture as it is during a goal, however long the next one takes', async () => {
    vi.useFakeTimers();
    const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
    const f = fakeSource();
    await show(f.source, true, true);
    expect([badge, container.textContent]).toEqual([null, 'Waiting for the picture…View only']);
    await f.send(1);
    await happens('load');
    await wait(14_999);
    expect(badge).toBe('Live');
    await wait(180_000);
    expect([badge, isOld(), container.textContent]).toEqual(['Last picture', false, 'View only']);
    await show(f.source, false, true);
    expect([badge, isOld()]).toEqual([null, true]);
    // The engine starts again for the goal.
    expect(container.textContent).toContain('Getting ready…');
    await show(f.source);
    expect([badge, isOld()]).toEqual([null, true]);
  });

  it('dims the last picture after the window was hidden, until the next one is shown', async () => {
    const f = fakeSource();
    await show(f.source);
    await f.send(1);
    await happens('load');
    await f.send(2);
    await setHidden(true);
    // Still loading when the pictures stopped.
    await happens('load');
    await f.send(3);
    expect(isOld()).toBe(true);
    await setHidden(false);
    expect(isOld()).toBe(true);
    await f.send(1);
    await happens('error');
    expect(isOld()).toBe(true);
    await f.send(2);
    await happens('load');
    expect(isOld()).toBe(false);
    expect(f.drawn()).toEqual([1, 1, 2]);
  });

  it('does not watch while Rust says that the window cannot be seen', async () => {
    const f = fakeSource();
    let seen = true;
    let tell = () => undefined as void;
    const windowSeen = { get: () => seen, subscribe: (cb: () => void) => ((tell = cb), () => undefined) };
    await act(async () =>
      root.render(
        <WindowSeenContext.Provider value={windowSeen}>
          <LivePicture source={f.source} live working={false} label="Phone" onBadge={setBadge} />
        </WindowSeenContext.Provider>,
      ),
    );
    const change = (value: boolean) => act(async () => ((seen = value), tell()));
    await change(false);
    expect(document.hidden).toBe(false);
    expect(f.watched()).toEqual([true, false]);
    await change(true);
    expect(f.watched()).toEqual([true, false, true]);
  });

  it('does not wait for a picture from a device that is offline', async () => {
    await show(fakeSource().source, false);
    expect(container.textContent).toContain('Not connected');
    expect(container.textContent).not.toContain('Waiting');
  });

  it('goes on when the engine is not running', async () => {
    const f = fakeSource();
    f.source.watch.mockRejectedValue(new Error('computer use is not running'));
    f.source.drawn.mockRejectedValue(new Error('computer use is not running'));
    await show(f.source);
    await f.send(1);
    await happens('load');
    expect(img()).not.toBeNull();
    await act(async () => root.render(null));
    expect(f.watched()).toEqual([true, false]);
  });
});
