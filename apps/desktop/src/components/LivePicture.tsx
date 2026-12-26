import { useEffect, useRef, useState } from 'react';
import type { CuBridge, CuPicture } from '../computer-use';

export type PictureSource = Pick<CuBridge, 'watch' | 'drawn' | 'onPicture'>;

export interface LivePictureProps {
  /** Must stay the same object between renders: another one starts the picture again. */
  source: PictureSource;
  /** False when the device is offline. */
  live: boolean;
  viewOnly?: boolean;
  /** The name of the device. */
  label: string;
}

/** Shows what is on the screen of a device. The device sends pictures only while this is on the screen. */
export function LivePicture({ source, live, viewOnly, label }: LivePictureProps) {
  const [picture, setPicture] = useState<CuPicture | null>(null);
  const img = useRef<HTMLImageElement>(null);

  useEffect(() => {
    let newest = 0;
    let watching = false;
    const unlisten = source.onPicture((next) => {
      // The engine counts from 1 again after each `watch`.
      if (next.n <= newest && next.n !== 1) return;
      newest = next.n;
      setPicture(next);
    });
    const watch = (on: boolean) => {
      if (on === watching) return;
      watching = on;
      // An engine that isn't running is asked by the bridge when it runs.
      source.watch(on).catch(() => undefined);
    };
    const follow = () => watch(!document.hidden);
    follow();
    document.addEventListener('visibilitychange', follow);
    return () => {
      document.removeEventListener('visibilitychange', follow);
      unlisten();
      watch(false);
    };
  }, [source]);

  // Not with `src` in the markup: React leaves it alone when two pictures are the same, and the second gets no receipt.
  useEffect(() => {
    const el = img.current;
    if (!el || !picture) return;
    el.onload = el.onerror = () => void source.drawn(picture.n).catch(() => undefined);
    el.src = `data:image/jpeg;base64,${picture.jpeg}`;
  }, [source, picture]);

  let note: string | null = null;
  if (!live) note = 'Not connected';
  else if (!picture) note = 'Waiting for the picture…';

  return (
    <div className={live ? 'live-picture' : 'live-picture live-picture-off'}>
      {picture ? <img ref={img} alt={label} width={picture.w} height={picture.h} /> : null}
      {note ? (
        <span className="live-picture-note" role="status">
          {note}
        </span>
      ) : null}
      {viewOnly ? <span className="badge">View only</span> : null}
    </div>
  );
}
