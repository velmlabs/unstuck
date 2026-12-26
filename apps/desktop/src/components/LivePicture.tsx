import { useEffect, useRef, useState, type CSSProperties } from 'react';
import type { CuBridge, CuPicture } from '../computer-use';
import { useWindowSeen } from '../window';

export type PictureSource = Pick<CuBridge, 'watch' | 'drawn' | 'onPicture'>;

export interface LivePictureProps {
  /** Must stay the same object between renders: another one starts the picture again. */
  source: PictureSource;
  /** False when the device is offline. */
  live: boolean;
  viewOnly?: boolean;
  /** Puts the frame of a phone around it, in the shape of the picture. */
  phone?: boolean;
  /** The name of the device. */
  label: string;
}

/** The engine sends a picture that stays the same every 5 seconds. It can take 40 to notice that a phone is gone. */
const TOO_OLD_MS = 15_000;

/** Shows what is on the screen of a device. The device sends pictures only while this is on the screen. */
export function LivePicture({ source, live, viewOnly, phone, label }: LivePictureProps) {
  const seen = useWindowSeen();
  const [picture, setPicture] = useState<CuPicture | null>(null);
  /** The picture on the screen is from now, not from before the pictures stopped. */
  const [fresh, setFresh] = useState(false);
  const img = useRef<HTMLImageElement>(null);

  useEffect(() => {
    if (!seen) return;
    const unlisten = source.onPicture(setPicture);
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
      setFresh(true);
      drawn();
    };
    el.onerror = drawn;
    el.src = `data:image/jpeg;base64,${picture.jpeg}`;
  }, [source, picture]);

  useEffect(() => {
    if (seen && live) return;
    setFresh(false);
    // A picture that is still loading is an old one too.
    if (img.current) img.current.onload = null;
  }, [seen, live]);

  useEffect(() => {
    if (!picture) return;
    const timer = setTimeout(() => setFresh(false), TOO_OLD_MS);
    return () => clearTimeout(timer);
  }, [picture]);

  let note: string | null = null;
  if (!live) note = 'Not connected';
  else if (!fresh) note = 'Waiting for the picture…';

  let look = phone ? 'live-picture phone-frame' : 'live-picture';
  if (note) look += ' live-picture-old';
  if (picture && picture.w > picture.h) look += ' live-picture-wide';

  return (
    <div className={look} style={picture ? ({ '--w': picture.w, '--h': picture.h } as CSSProperties) : undefined}>
      {picture ? <img ref={img} alt={label} width={picture.w} height={picture.h} /> : null}
      {note ? (
        <span className="live-picture-note" role="status">
          {note}
        </span>
      ) : (
        <span className="live-badge">Live</span>
      )}
      {viewOnly ? <span className="badge">View only</span> : null}
    </div>
  );
}
