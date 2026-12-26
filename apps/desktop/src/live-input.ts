// The person's mouse and keyboard on the live picture of a phone, as messages for its engine. The keyboard and the
// places on the picture work as in Unstuck's own viewer.
import { useEffect, useRef, type RefObject } from 'react';
import { attachBridge, configureBridge } from '@velmlabs/unstuck-viewer/src/bridge';
import { modifiersOf } from '@velmlabs/unstuck-viewer/src/keys';
import { clampToPage, toPagePoint, type Point } from '@velmlabs/unstuck-viewer/src/mapping';
import type { AppToPlan6, Plan6FieldKind } from './plan6';

export type LiveInput = Extract<AppToPlan6, { t: 'mouse' | 'wheel' | 'key' | 'text' }>;

/** Of a device's screen, in its own pixels. */
export interface ScreenSize {
  w: number;
  h: number;
}
type Box = Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>;

/** Rust takes no longer text in one message. */
const MAX_TEXT = 4000;
/** A second Escape within this time leaves the picture; after it the first one goes to the phone. */
const ESCAPE_TWICE_MS = 400;
/** The shortcuts that a phone knows. Pasting is not for the phone: it writes what this computer has copied. */
const PHONE_SHORTCUTS = ['a', 'c', 'v', 'x', 'z'];
/** The viewer leaves these to the system, which would copy from the box here. */
const COPY_AND_CUT = ['c', 'x'];

const pageOf = ({ w, h }: ScreenSize) => ({ width: w, height: h });

/** Where on the device's screen a point in the window is. Null outside the picture, which fills `box`. */
export function toDevice(point: Point, box: Box, size: ScreenSize): Point | null {
  return toPagePoint(point, box, pageOf(size));
}

export interface LiveInputOptions {
  enabled: boolean;
  /** Of the picture that is on the screen. Null while there is none. */
  size: ScreenSize | null;
  /** The text box on the phone that has the cursor. */
  kind: Plan6FieldKind | null;
  send: (input: LiveInput) => void;
  /** The person wants the keyboard back. */
  onLeave: () => void;
}

/** `surface` is as big as the picture, and holds a form with the box that gets the keys. */
export function useLiveInput(surface: RefObject<HTMLElement | null>, { enabled, size, kind, send, onLeave }: LiveInputOptions): void {
  const latest = useRef({ kind, send, onLeave });
  useEffect(() => {
    latest.current = { kind, send, onLeave };
  });

  useEffect(() => {
    const input = surface.current?.querySelector('input');
    if (input) configureBridge(input, kind ?? 'text');
  }, [surface, kind, enabled]);

  const { w = 0, h = 0 } = size ?? {};
  useEffect(() => {
    const el = surface.current;
    const input = el?.querySelector('input');
    if (!enabled || !w || !h || !el || !input) return;
    return attach(el, input, {
      size: { w, h },
      kind: () => latest.current.kind,
      send: (m) => latest.current.send(m),
      leave: () => latest.current.onLeave(),
    });
  }, [surface, enabled, w, h]);
}

interface Attached {
  size: ScreenSize;
  kind: () => Plan6FieldKind | null;
  send: (input: LiveInput) => void;
  leave: () => void;
}

/** Returns what ends it. Nothing stays held down on the phone then. */
function attach(el: HTMLElement, input: HTMLInputElement, { size, kind, send, leave }: Attached): () => void {
  /** Where the button is held. */
  let pressed: Point | null = null;
  let pointerId: number | undefined;
  let isMoved = false;
  let wheel: Extract<LiveInput, { t: 'wheel' }> | null = null;
  let frame: number | null = null;
  let escape: ReturnType<typeof setTimeout> | undefined;
  /** The keys that are down, by their place on the keyboard. */
  const held = new Map<string, string>();

  const here = (e: MouseEvent) => ({ x: e.clientX, y: e.clientY });
  const mouse = (action: 'down' | 'move' | 'up', p: Point) => say({ t: 'mouse', action, ...p, button: 'left' });

  function say(m: LiveInput) {
    sendEscape();
    send(m);
  }

  /** What was done with the mouse before it comes first. */
  function type(m: LiveInput) {
    flush();
    say(m);
  }

  function sendEscape() {
    if (escape === undefined) return;
    forgetEscape();
    send({ t: 'key', action: 'down', key: 'Escape', modifiers: 0 });
    send({ t: 'key', action: 'up', key: 'Escape', modifiers: 0 });
  }

  function forgetEscape() {
    clearTimeout(escape);
    escape = undefined;
  }

  /** What has added up since the last frame. */
  function flush() {
    if (frame !== null) cancelAnimationFrame(frame);
    frame = null;
    if (isMoved && pressed) mouse('move', pressed);
    if (wheel) say(wheel);
    isMoved = false;
    wheel = null;
  }

  function flushSoon() {
    frame ??= requestAnimationFrame(flush);
  }

  function moveTo(p: Point) {
    if (!pressed || (p.x === pressed.x && p.y === pressed.y)) return;
    pressed = p;
    isMoved = true;
  }

  function letGo() {
    flush();
    if (pressed) mouse('up', pressed);
    pressed = null;
  }

  function letKeysGo() {
    for (const key of held.values()) type({ t: 'key', action: 'up', key, modifiers: 0 });
    held.clear();
  }

  function stop() {
    letGo();
    letKeysGo();
    sendEscape();
  }

  function handleDown(e: PointerEvent) {
    const p = toDevice(here(e), el.getBoundingClientRect(), size);
    if (e.button !== 0 || pressed || !p) return;
    input.focus({ preventScroll: true });
    flush();
    pressed = p;
    pointerId = e.pointerId;
    mouse('down', p);
  }

  function handleMove(e: PointerEvent) {
    if (!pressed || e.pointerId !== pointerId) return;
    // It came up where nobody could hear it.
    if (!(e.buttons & 1)) return letGo();
    const p = toDevice(here(e), el.getBoundingClientRect(), size);
    if (!p) return handleEnd(e);
    moveTo(p);
    flushSoon();
  }

  /** Also at the edge of the picture: what happens outside is not for the phone. */
  function handleEnd(e: PointerEvent) {
    if (!pressed || e.pointerId !== pointerId) return;
    moveTo(clampToPage(here(e), el.getBoundingClientRect(), pageOf(size)) ?? pressed);
    letGo();
  }

  function handleWheel(e: WheelEvent) {
    const box = el.getBoundingClientRect();
    const p = toDevice(here(e), box, size);
    if (!p) return;
    e.preventDefault();
    const scale = size.w / box.width;
    wheel = { t: 'wheel', ...p, dx: (wheel?.dx ?? 0) + e.deltaX * scale, dy: (wheel?.dy ?? 0) + e.deltaY * scale };
    flushSoon();
  }

  /** Before the viewer's part gets the key. */
  function handleKey(e: KeyboardEvent) {
    const isSign = [...e.key].length === 1;
    if (e.key === 'Escape' && !e.isComposing) {
      e.preventDefault();
      e.stopPropagation();
      if (e.type === 'keydown' && !e.repeat) handleEscape();
    } else if (e.key === 'Dead' || (isSign && e.metaKey && !PHONE_SHORTCUTS.includes(e.key.toLowerCase()))) {
      // The system makes a letter of it, or does something of its own.
      e.stopPropagation();
    } else if (isSign && e.ctrlKey && e.getModifierState('AltGraph')) {
      e.preventDefault();
      e.stopPropagation();
      if (e.type === 'keydown') type({ t: 'text', text: e.key });
    } else if ((e.ctrlKey || e.metaKey) && COPY_AND_CUT.includes(e.key.toLowerCase())) {
      e.preventDefault();
      e.stopPropagation();
      if (e.type !== 'keydown' || e.repeat) return;
      for (const action of ['down', 'up'] as const) type({ t: 'key', action, key: e.key, modifiers: modifiersOf(e) });
    }
  }

  function handleEscape() {
    if (escape === undefined) {
      escape = setTimeout(sendEscape, ESCAPE_TWICE_MS);
      return;
    }
    forgetEscape();
    input.blur();
    leave();
  }

  const detachKeys = attachBridge(input, input.form!, {
    kind,
    send(m) {
      if (m.t === 'text') {
        const signs = [...m.text];
        for (let i = 0; i < signs.length; i += MAX_TEXT) type({ t: 'text', text: signs.slice(i, i + MAX_TEXT).join('') });
      } else if (m.t === 'key') {
        const { code, ...key } = m;
        if (key.action === 'down') held.set(code, key.key);
        else held.delete(code);
        type(key);
      }
    },
  });

  const keepStill = (e: Event) => e.preventDefault();
  const events = new AbortController();
  const { signal } = events;
  el.addEventListener('pointerdown', handleDown, { signal });
  el.addEventListener('pointermove', handleMove, { signal });
  for (const end of ['pointerup', 'pointercancel', 'pointerleave'] as const) el.addEventListener(end, handleEnd, { signal });
  el.addEventListener('wheel', handleWheel, { signal, passive: false });
  // The keyboard stays with the picture, which is not dragged and has no menu.
  for (const type of ['mousedown', 'dragstart', 'contextmenu']) el.addEventListener(type, keepStill, { signal });
  for (const type of ['keydown', 'keyup'] as const) el.addEventListener(type, handleKey, { signal, capture: true });
  input.addEventListener('blur', letKeysGo, { signal });
  window.addEventListener('blur', stop, { signal });

  return () => {
    events.abort();
    detachKeys();
    stop();
    input.value = '';
  };
}
