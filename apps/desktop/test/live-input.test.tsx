import { act, useRef } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { toDevice, useLiveInput, type LiveInput, type LiveInputOptions } from '../src/live-input';

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;
let sent: LiveInput[];
let left: number;
let box = { left: 100, top: 50, width: 360, height: 640 };

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'requestAnimationFrame', 'cancelAnimationFrame', 'performance'] });
  container = document.createElement('div');
  document.body.appendChild(container);
  root = createRoot(container);
  sent = [];
  left = 0;
  box = { left: 100, top: 50, width: 360, height: 640 };
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function Screen(options: Partial<LiveInputOptions>) {
  const surface = useRef<HTMLDivElement>(null);
  useLiveInput(surface, {
    enabled: true,
    size: { w: 720, h: 1280 },
    kind: null,
    send: (m) => void sent.push(m),
    onLeave: () => void (left += 1),
    ...options,
  });
  return (
    <div ref={surface} data-surface>
      <form>
        <input />
      </form>
    </div>
  );
}

const show = async (options: Partial<LiveInputOptions> = {}) => {
  await act(async () => root.render(<Screen {...options} />));
  surface().getBoundingClientRect = () => box as DOMRect;
};
const surface = () => container.querySelector<HTMLElement>('[data-surface]')!;
const input = () => container.querySelector('input')!;
const frame = () => vi.advanceTimersByTime(20);
const pointer = (type: string, x: number, y: number, more: MouseEventInit & { pointerId?: number } = {}) => {
  const event = new MouseEvent(type, { clientX: x, clientY: y, bubbles: type !== 'pointerleave', cancelable: true, buttons: type === 'pointermove' ? 1 : 0, ...more });
  if (more.pointerId !== undefined) Object.defineProperty(event, 'pointerId', { value: more.pointerId });
  surface().dispatchEvent(event);
  return event;
};
const wheel = (x: number, y: number, deltaX: number, deltaY: number) => {
  const event = new WheelEvent('wheel', { clientX: x, clientY: y, deltaX, deltaY, bubbles: true, cancelable: true });
  surface().dispatchEvent(event);
  return event;
};
const key = (type: 'keydown' | 'keyup', name: string, more: KeyboardEventInit & { altGraph?: boolean } = {}) => {
  const event = new KeyboardEvent(type, { key: name, code: `Key-${name}`, bubbles: true, cancelable: true, modifierAltGraph: more.altGraph, ...more });
  input().dispatchEvent(event);
  return event;
};
const press = (name: string, more: KeyboardEventInit = {}) => {
  key('keydown', name, more);
  key('keyup', name, more);
};
const mouse = (action: 'down' | 'move' | 'up', x: number, y: number) => ({ t: 'mouse', action, x, y, button: 'left' });
const insert = (inputType: string, data: string) =>
  input().dispatchEvent(new InputEvent('beforeinput', { inputType, data, bubbles: true, cancelable: true }));
const compositionEnd = (data: string) => input().dispatchEvent(new CompositionEvent('compositionend', { data, bubbles: true }));
const typed = () => sent.flatMap((m) => (m.t === 'text' ? [m.text] : m.t === 'key' && m.action === 'down' ? [m.text ?? m.key] : []));

describe('toDevice', () => {
  const upright = { w: 720, h: 1280 };
  it.each([
    ['half as big', { left: 100, top: 50, width: 360, height: 640 }, upright, { x: 280, y: 370 }, { x: 360, y: 640 }],
    ['bigger', { left: 0, top: 0, width: 1440, height: 2560 }, upright, { x: 1000, y: 100 }, { x: 500, y: 50 }],
    ['a crooked scale', { left: 10.5, top: 20.25, width: 300, height: 533.33 }, upright, { x: 160.5, y: 286.92 }, { x: 360, y: 640 }],
    ['sideways', { left: 100, top: 50, width: 640, height: 360 }, { w: 1280, h: 720 }, { x: 730, y: 60 }, { x: 1260, y: 20 }],
    ['the first corner', { left: 100, top: 50, width: 360, height: 640 }, upright, { x: 100, y: 50 }, { x: 0, y: 0 }],
  ])('finds the spot on a picture that is %s', (_what, at, size, point, expected) => {
    const found = toDevice(point, at, size)!;
    expect(found.x).toBeCloseTo(expected.x, 0);
    expect(found.y).toBeCloseTo(expected.y, 0);
  });

  it('is null outside the picture and for a picture without a size', () => {
    for (const point of [{ x: 99, y: 60 }, { x: 461, y: 60 }, { x: 110, y: 49 }, { x: 110, y: 691 }, { x: Number.NaN, y: 60 }]) {
      expect(toDevice(point, box, upright)).toBeNull();
    }
    expect(toDevice({ x: 100, y: 50 }, { ...box, width: 0 }, upright)).toBeNull();
  });
});

describe('useLiveInput with the mouse', () => {
  it('sends a click where it landed, also after the phone was turned', async () => {
    await show();
    pointer('pointerdown', 280, 370);
    pointer('pointerup', 280, 370);
    expect(sent).toEqual([mouse('down', 360, 640), mouse('up', 360, 640)]);
    expect(document.activeElement).toBe(input());

    sent.length = 0;
    await show({ size: { w: 1280, h: 720 } });
    box = { left: 100, top: 50, width: 640, height: 360 };
    pointer('pointerdown', 420, 230);
    pointer('pointerup', 420, 230);
    expect(sent).toEqual([mouse('down', 640, 360), mouse('up', 640, 360)]);
  });

  it('sends moves only with the button down, at most one for each frame', async () => {
    await show();
    pointer('pointermove', 200, 200);
    frame();
    expect(sent).toEqual([]);
    pointer('pointerdown', 200, 200);
    for (const x of [210, 220, 230]) pointer('pointermove', x, 200);
    expect(sent).toHaveLength(1);
    frame();
    frame();
    expect(sent.slice(1)).toEqual([mouse('move', 260, 300)]);
    pointer('pointermove', 240, 200);
    // Where it was let go, although no frame came in between.
    pointer('pointerup', 250, 200);
    frame();
    expect(sent.slice(2)).toEqual([mouse('move', 300, 300), mouse('up', 300, 300)]);
  });

  it('takes only the main button, and only on the picture', async () => {
    await show();
    pointer('pointerdown', 200, 200, { button: 2 });
    pointer('pointerdown', 99, 200);
    pointer('pointerup', 200, 200);
    expect(sent).toEqual([]);
    for (const type of ['contextmenu', 'mousedown', 'dragstart']) {
      expect(surface().dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true })), type).toBe(false);
    }
  });

  it.each([
    ['leaves the picture', () => pointer('pointerleave', 90, 200), 0],
    ['is outside it before that is said', () => pointer('pointermove', 90, 200), 0],
    ['is taken away', () => pointer('pointercancel', 100, 200), 0],
    ['is elsewhere because the window lost the focus', () => window.dispatchEvent(new Event('blur')), 200],
  ])('lets the button go when the pointer %s', async (_what, happen, x) => {
    await show();
    pointer('pointerdown', 200, 200);
    happen();
    expect(sent.at(-1)).toEqual(mouse('up', x, 300));
    const count = sent.length;
    pointer('pointerup', 200, 200);
    frame();
    expect(sent).toHaveLength(count);
  });

  it.each([
    ['input stops', () => show({ enabled: false })],
    ['the phone is turned', () => show({ size: { w: 1280, h: 720 } })],
    ['the picture is gone', () => act(async () => root.render(null))],
  ])('lets the button and keys go when %s', async (_what, stop) => {
    await show();
    pointer('pointerdown', 200, 200);
    key('keydown', 'a');
    pointer('pointermove', 210, 200);
    sent.length = 0;
    await stop();
    expect(sent).toEqual([mouse('move', 220, 300), mouse('up', 220, 300), { t: 'key', action: 'up', key: 'a', modifiers: 0 }]);
    frame();
    expect(sent).toHaveLength(3);
  });

  it('follows one pointer only', async () => {
    await show();
    pointer('pointerdown', 200, 200, { pointerId: 1 });
    pointer('pointerdown', 300, 300, { pointerId: 2 });
    pointer('pointermove', 300, 310, { pointerId: 2 });
    pointer('pointerleave', 90, 310, { pointerId: 2 });
    pointer('pointerup', 300, 310, { pointerId: 2 });
    frame();
    expect(sent).toEqual([mouse('down', 200, 300)]);
    pointer('pointerup', 200, 200, { pointerId: 1 });
    expect(sent.slice(1)).toEqual([mouse('up', 200, 300)]);
  });

  it('lets the button go when a move says that it is up', async () => {
    await show();
    pointer('pointerdown', 200, 200);
    pointer('pointermove', 210, 200);
    // It was let go where nobody could hear it. The right one is still down.
    pointer('pointermove', 300, 300, { buttons: 2 });
    expect(sent.slice(1)).toEqual([mouse('move', 220, 300), mouse('up', 220, 300)]);
  });

  it('sends a move and the wheel before what is typed after them', async () => {
    await show();
    pointer('pointerdown', 200, 200);
    pointer('pointermove', 210, 200);
    key('keydown', 'a');
    wheel(280, 370, 0, 10);
    insert('insertFromPaste', 'b');
    expect(sent.slice(1).map((m) => (m.t === 'mouse' ? m.action : m.t))).toEqual(['move', 'key', 'wheel', 'text']);
    frame();
    expect(sent).toHaveLength(5);
  });

  it('scrolls by what the picture is smaller than the phone, once for each frame, and keeps the page still', async () => {
    await show();
    expect(wheel(280, 370, 0, 10).defaultPrevented).toBe(true);
    wheel(280, 370, 5, 20);
    expect(sent).toEqual([]);
    frame();
    expect(sent).toEqual([{ t: 'wheel', x: 360, y: 640, dx: 10, dy: 60 }]);
    expect(wheel(50, 370, 0, 10).defaultPrevented).toBe(false);
    frame();
    expect(sent).toHaveLength(1);
  });

  it('sends nothing while it is not enabled or there is no picture yet', async () => {
    await show({ enabled: false });
    pointer('pointerdown', 200, 200);
    press('a');
    await show({ size: null });
    pointer('pointerdown', 200, 200);
    wheel(200, 200, 0, 1);
    frame();
    expect(sent).toEqual([]);
  });
});

describe('useLiveInput with the keyboard', () => {
  it('sends each sign once, with its modifiers, and keeps none', async () => {
    await show();
    input().focus();
    press('a');
    press('A', { shiftKey: true });
    press('é');
    press('@', { altKey: true });
    press('Enter');
    press('Backspace');
    press('a', { ctrlKey: true });
    expect(sent.filter((m) => m.t === 'key' && m.action === 'down')).toEqual([
      { t: 'key', action: 'down', key: 'a', text: 'a', modifiers: 0 },
      { t: 'key', action: 'down', key: 'A', text: 'A', modifiers: 8 },
      { t: 'key', action: 'down', key: 'é', text: 'é', modifiers: 0 },
      { t: 'key', action: 'down', key: '@', text: '@', modifiers: 1 },
      { t: 'key', action: 'down', key: 'Enter', text: '\r', modifiers: 0 },
      { t: 'key', action: 'down', key: 'Backspace', modifiers: 0 },
      { t: 'key', action: 'down', key: 'a', modifiers: 2 },
    ]);
    expect(input().value).toMatch(/^\u200b+$/);
  });

  it('sends what an input method wrote once, when it is done', async () => {
    await show();
    key('keydown', 'n', { isComposing: true });
    insert('insertCompositionText', 'に');
    expect(sent).toEqual([]);
    compositionEnd('日本');
    expect(typed()).toEqual(['日本']);
    // Safari says it twice.
    insert('insertFromComposition', '語');
    compositionEnd('語');
    expect(typed()).toEqual(['日本', '語']);
  });

  it('leaves an accent key to the system, which then writes the letter', async () => {
    await show();
    expect(key('keydown', 'Dead').defaultPrevented).toBe(false);
    expect(sent).toEqual([]);
    compositionEnd('é');
    expect(typed()).toEqual(['é']);
  });

  it('writes a sign made with AltGr, which looks like Ctrl and Alt on Windows', async () => {
    await show();
    expect(key('keydown', '@', { ctrlKey: true, altKey: true, altGraph: true }).defaultPrevented).toBe(true);
    expect(sent).toEqual([{ t: 'text', text: '@' }]);
  });

  it.each(['ctrlKey', 'metaKey'])('copies and cuts on the phone with %s, and pastes from this computer', async (modifier) => {
    await show();
    const modifiers = modifier === 'ctrlKey' ? 2 : 4;
    for (const name of ['c', 'X']) {
      sent.length = 0;
      expect(key('keydown', name, { [modifier]: true }).defaultPrevented).toBe(true);
      key('keydown', name, { [modifier]: true, repeat: true });
      key('keyup', name, { [modifier]: true });
      expect(sent).toEqual([
        { t: 'key', action: 'down', key: name, modifiers },
        { t: 'key', action: 'up', key: name, modifiers },
      ]);
    }
    sent.length = 0;
    expect(key('keydown', 'v', { [modifier]: true }).defaultPrevented).toBe(false);
    expect(sent).toEqual([]);
  });

  it('leaves shortcuts of a Mac that no phone knows to the Mac', async () => {
    await show();
    expect(key('keydown', 'q', { metaKey: true }).defaultPrevented).toBe(false);
    expect(sent).toEqual([]);
    expect(key('keydown', 'a', { metaKey: true }).defaultPrevented).toBe(true);
    expect(sent).toHaveLength(1);
  });

  it('sends a long text in parts that Rust takes, without cutting a sign in two', async () => {
    await show();
    insert('insertFromPaste', '😀'.repeat(4001));
    expect(typed()).toEqual(['😀'.repeat(4000), '😀']);
  });

  it('lets a key go when the keyboard is somewhere else', async () => {
    await show();
    input().focus();
    key('keydown', 'ArrowDown');
    input().blur();
    expect(sent.at(-1)).toEqual({ t: 'key', action: 'up', key: 'ArrowDown', modifiers: 0 });
    window.dispatchEvent(new Event('blur'));
    expect(sent).toHaveLength(2);
  });

  it('keeps Tab, until Escape is pressed twice', async () => {
    await show();
    input().focus();
    expect(key('keydown', 'Tab').defaultPrevented).toBe(true);
    key('keyup', 'Tab');
    expect(typed()).toEqual(['Tab']);
    sent.length = 0;
    press('Escape');
    expect(key('keydown', 'Escape', { repeat: true }).defaultPrevented).toBe(true);
    expect(left).toBe(0);
    press('Escape');
    expect(left).toBe(1);
    expect(document.activeElement).not.toBe(input());
    vi.advanceTimersByTime(1000);
    expect(sent).toEqual([]);
  });

  it('sends a single Escape to the phone, in order with what follows', async () => {
    await show();
    const escape = [
      { t: 'key', action: 'down', key: 'Escape', modifiers: 0 },
      { t: 'key', action: 'up', key: 'Escape', modifiers: 0 },
    ];
    press('Escape');
    vi.advanceTimersByTime(500);
    expect(sent).toEqual(escape);
    press('Escape');
    key('keydown', 'a');
    expect(sent.slice(2, 5)).toEqual([...escape, { t: 'key', action: 'down', key: 'a', text: 'a', modifiers: 0 }]);
    vi.advanceTimersByTime(500);
    expect(sent).toHaveLength(5);
    expect(left).toBe(0);
    // One that belongs to an input method is not for the phone.
    key('keydown', 'Escape', { isComposing: true });
    vi.advanceTimersByTime(500);
    expect(sent).toHaveLength(5);
  });

  it('hides what is typed for a password from the system too', async () => {
    await show();
    expect(input().type).toBe('text');
    expect(input().getAttribute('autocomplete')).toBe('off');
    await show({ kind: 'password' });
    expect(input().type).toBe('password');
    press('s');
    insert('insertFromPaste', 'secret');
    expect(typed()).toEqual(['s', 'secret']);
    expect(container.innerHTML + input().value).not.toContain('secret');
    await show({ kind: 'otp' });
    insert('insertFromPaste', '123');
    expect(typed().slice(2)).toEqual(['1', '2', '3']);
    await show({ enabled: false });
    expect(input().value).toMatch(/^\u200b*$/);
  });
});
