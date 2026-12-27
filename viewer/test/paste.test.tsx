import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { screen, fireEvent, act, cleanup } from '@testing-library/preact';
import { PASTE_BLOCKED, PASTE_EMPTY, PASTE_NOTE_MS } from '../src/App';
import { textMessages } from '../src/bridge';
import { HINT_SEEN_KEY } from '../src/tips';
import { fakeApp } from './bridge-helpers';

let readText: ReturnType<typeof vi.fn>;
const clipboard = (value: unknown) => Object.defineProperty(navigator, 'clipboard', { value, configurable: true });
const paste = () => screen.getByRole('button', { name: 'Paste' });
const click = () => act(async () => void fireEvent.click(paste()));

beforeEach(() => {
  localStorage.clear();
  localStorage.setItem(HINT_SEEN_KEY, '1');
  readText = vi.fn();
  clipboard({ readText });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  clipboard(undefined);
});

describe('Paste button', () => {
  it('sends the clipboard to the page as one text message, line breaks intact', async () => {
    const app = fakeApp();
    app.ready();
    readText.mockResolvedValue('Dear team,\r\n\r\nHello.\rBye');
    await click();
    expect(app.sent).toEqual([{ t: 'text', text: 'Dear team,\n\nHello.\nBye' }]);
    expect(screen.queryByTestId('paste-note')).toBeNull();
  });

  it('is there only once connected, and only where the clipboard can be read', () => {
    const app = fakeApp();
    expect(screen.queryByRole('button', { name: 'Paste' })).toBeNull();
    app.ready();
    expect(paste()).toBeTruthy();
    cleanup();
    clipboard(undefined); // plain http, or a browser without readText
    fakeApp().ready();
    expect(screen.queryByRole('button', { name: 'Paste' })).toBeNull();
  });

  it('leaves the focus where it is, so the phone keyboard stays open', () => {
    fakeApp().ready();
    expect(fireEvent.mouseDown(paste())).toBe(false); // default prevented
    expect(fireEvent.mouseDown(screen.getByRole('button', { name: 'Help' }))).toBe(true);
  });

  it('says why nothing was pasted, for a moment', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const app = fakeApp();
    app.ready();
    readText.mockRejectedValueOnce(new DOMException('no', 'NotAllowedError'));
    await click();
    expect(screen.getByTestId('paste-note').textContent).toBe(PASTE_BLOCKED);
    readText.mockResolvedValueOnce('');
    await click();
    expect(screen.getByTestId('paste-note').textContent).toBe(PASTE_EMPTY);
    act(() => void vi.advanceTimersByTime(PASTE_NOTE_MS));
    expect(screen.queryByTestId('paste-note')).toBeNull();
    expect(app.sent).toEqual([]);
  });

  it('drops the text when the connection went away while the person was confirming', async () => {
    const app = fakeApp();
    app.ready();
    let allow!: (text: string) => void;
    readText.mockReturnValue(new Promise<string>((r) => (allow = r)));
    await click();
    act(() => app.h().onPhase('reconnecting'));
    await act(async () => allow('late'));
    expect(app.sent).toEqual([]);
  });
});

describe('textMessages', () => {
  it('types a short code key by key in a code field, and sends anything else in one piece', () => {
    expect(textMessages('1a', 'otp')).toEqual([
      { t: 'key', action: 'down', key: '1', code: 'Digit1', modifiers: 0, text: '1' },
      { t: 'key', action: 'up', key: '1', code: 'Digit1', modifiers: 0 },
      { t: 'key', action: 'down', key: 'a', code: 'KeyA', modifiers: 0, text: 'a' },
      { t: 'key', action: 'up', key: 'a', code: 'KeyA', modifiers: 0 },
    ]);
    expect(textMessages('12 34', 'otp')).toEqual([{ t: 'text', text: '12 34' }]);
    expect(textMessages('1234', 'text')).toEqual([{ t: 'text', text: '1234' }]);
  });
});
