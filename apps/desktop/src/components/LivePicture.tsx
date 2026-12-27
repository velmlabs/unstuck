import { useEffect, useRef, useState, type CSSProperties } from 'react';
import type { CuBridge, CuPicture } from '../computer-use';
import { useLiveInput, type LiveInput } from '../live-input';
import type { Plan6FieldKind } from '../plan6';
import { useWindowFocused, useWindowSeen } from '../window';

export type PictureSource = Pick<CuBridge, 'watch' | 'renewPicture' | 'drawn' | 'onPicture' | 'onEvent'>;

export interface LivePictureProps {
  /** Must stay the same object between renders: another one starts the picture again. */
  source: PictureSource;
  /** False when the device is offline. */
  live: boolean;
  /** A goal is under way. The engine then sends a picture only just before the agent looks. */
  working: boolean;
  viewOnly?: boolean;
  /** Puts the frame of a phone around it, in the shape of the picture. */
  phone?: boolean;
  /** The name of the device. */
  label: string;
  /** Hears what the picture may be called, to show it beside the picture: nothing may cover the screen of a phone. */
  onBadge: (badge: LiveBadge | null) => void;
  /** For a phone that the person can take over. */
  hands?: Hands;
}

export interface Hands {
  /** The engine has given the device to the person. */
  taken: boolean;
  /** The person wants to use it on the picture. */
  wanted: boolean;
  onInput: (input: LiveInput) => void;
  /** Whether the picture takes the mouse and keyboard now. */
  onActive: (active: boolean) => void;
  /** The person wants the keyboard back. */
  onLeave: () => void;
  /** The id of what tells how to leave. */
  hint: string;
}

/** A picture, with its place among all that came here. */
type Shown = CuPicture & { at: number };

export type LiveBadge = 'Live' | 'Last picture';

/**
 * Without a goal the engine sends a picture that stays the same every 5 seconds, and can take 40 to notice that a phone
 * is gone. During a goal the next picture can take minutes, as long as the model thinks, and nothing is wrong.
 */
const TOO_OLD_MS = 15_000;

const outdate = (age: 'new' | 'old' | null) => age && 'old';

/** Shows what is on the screen of a device. The device sends pictures only while this is on the screen. */
export function LivePicture({ source, live, working, viewOnly, phone, label, onBadge, hands }: LivePictureProps) {
  const seen = useWindowSeen();
  const [picture, setPicture] = useState<Shown | null>(null);
  /** The one that is on the screen. The newest may still be loading. */
  const [loaded, setLoaded] = useState<Shown | null>(null);
  const count = useRef(0);
  /** Whether the picture on the screen is from now or from before the pictures stopped. Null until there is one. */
  const [age, setAge] = useState<'new' | 'old' | null>(null);
  const img = useRef<HTMLImageElement>(null);
  const surface = useRef<HTMLDivElement>(null);
  const focused = useWindowFocused();
  /** The last picture from before the person got the device. What they do is for what came after it. */
  const [before, setBefore] = useState(Infinity);
  const [kind, setKind] = useState<Plan6FieldKind | null>(null);

  useEffect(() => {
    if (!seen) return;
    const unlisten = source.onPicture((next) => setPicture({ ...next, at: (count.current += 1) }));
    // An engine that isn't running is asked by the bridge when it runs.
    source.watch(true).catch(() => undefined);
    return () => {
      unlisten();
      source.watch(false).catch(() => undefined);
    };
  }, [source, seen]);

  // Not with `src` in the markup: React leaves it alone when two pictures are the same, and the second gets no receipt.
  useEffect(() => {
    const el = img.current;
    if (!el || !picture) return;
    const drawn = () => void source.drawn(picture.n).catch(() => undefined);
    el.onload = () => {
      setAge('new');
      setLoaded(picture);
      drawn();
    };
    el.onerror = drawn;
    el.src = `data:image/jpeg;base64,${picture.jpeg}`;
  }, [source, picture]);

  useEffect(() => {
    if (seen && live) return;
    setAge(outdate);
    // A picture that is still loading is an old one too.
    if (img.current) img.current.onload = null;
  }, [seen, live]);

  useEffect(() => {
    if (!picture) return;
    const timer = setTimeout(() => setAge(outdate), TOO_OLD_MS);
    return () => clearTimeout(timer);
  }, [picture]);

  const taken = Boolean(hands?.taken);
  useEffect(() => {
    setBefore(taken ? count.current : Infinity);
    // The engine sends one of a screen that stands still only every 5 seconds.
    if (taken) source.renewPicture().catch(() => undefined);
  }, [source, taken]);

  useEffect(() => source.onEvent((e) => e.t === 'focus' && setKind(e.kind)), [source]);

  const wanted = taken && live && Boolean(hands?.wanted);
  const isCurrent = loaded !== null && loaded.at > before && loaded.w === picture?.w && loaded.h === picture.h;
  const active = wanted && seen && focused && age === 'new' && isCurrent;
  const onActive = hands?.onActive;
  useEffect(() => {
    onActive?.(active);
    return () => onActive?.(false);
  }, [active, onActive]);

  useLiveInput(surface, {
    enabled: active,
    size: loaded,
    kind,
    send: (input) => hands?.onInput(input),
    onLeave: () => hands?.onLeave(),
  });

  let note: string | null = null;
  if (!live) note = working ? 'Getting ready…' : 'Not connected';
  else if (age === null || (age === 'old' && !working)) note = 'Waiting for the picture…';

  let badge: LiveBadge | null = null;
  if (!note) badge = age === 'new' ? 'Live' : 'Last picture';
  useEffect(() => {
    onBadge(badge);
    return () => onBadge(null);
  }, [badge, onBadge]);

  let look = phone ? 'live-picture phone-frame' : 'live-picture';
  if (active) look += ' phone-frame-on';
  if (note) look += ' live-picture-old';
  if (picture && picture.w > picture.h) look += ' live-picture-wide';

  const image = picture ? <img ref={img} alt={label} width={picture.w} height={picture.h} /> : null;

  return (
    <div className={look} style={picture ? ({ '--w': picture.w, '--h': picture.h } as CSSProperties) : undefined}>
      {image && hands ? (
        <div className="live-surface" ref={surface}>
          {image}
          {/* Enter in a read-only box would submit it, and load the app anew. */}
          <form onSubmit={(e) => e.preventDefault()}>
            {/* React never reads it: what is typed goes to the phone only. It keeps the focus while the picture is late. */}
            <input aria-label={`Keyboard for ${label}`} aria-describedby={hands.hint} disabled={!wanted} readOnly={!active} />
          </form>
        </div>
      ) : (
        image
      )}
      {note ? (
        <span className="live-picture-note" role="status">
          {note}
        </span>
      ) : null}
      {viewOnly ? <span className="badge">View only</span> : null}
    </div>
  );
}
