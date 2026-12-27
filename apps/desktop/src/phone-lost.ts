import { useEffect, useState } from 'react';
import type { CuBridge } from './computer-use';

/** The engine sends a picture that stays the same every 5 seconds, so after this long something can be wrong. */
const SILENT_MS = 8000;
/** While the phone is there it is asked less and less, up to this. */
const MOST_MS = 60_000;
/** While it is gone. */
const GONE_MS = 3000;

/**
 * Whether the phone is gone while the engine still tries to reach it, which that says only at the end. Asks `answers` only
 * when no picture has come for a while. `on` has to be false while nobody watches, since no pictures come then.
 */
export function usePhoneLost(source: Pick<CuBridge, 'onPicture'>, on: boolean, answers: () => Promise<boolean>): boolean {
  const [isLost, setIsLost] = useState(false);
  useEffect(() => {
    if (!on) return;
    let timer: ReturnType<typeof setTimeout>;
    let pause = SILENT_MS;
    /** Counts pictures: one that came after the question is the better answer. */
    let count = 0;
    const askIn = (ms: number) => {
      clearTimeout(timer);
      timer = setTimeout(() => void ask(), ms);
    };
    async function ask(): Promise<void> {
      const before = count;
      const isThere = await answers().catch(() => true);
      if (before !== count) return;
      setIsLost(!isThere);
      if (isThere) pause = Math.min(pause * 2, MOST_MS);
      askIn(isThere ? pause : GONE_MS);
    }
    const start = () => {
      count += 1;
      pause = SILENT_MS;
      setIsLost(false);
      askIn(pause);
    };
    start();
    const unlisten = source.onPicture(start);
    return () => {
      count += 1;
      clearTimeout(timer);
      unlisten();
      setIsLost(false);
    };
  }, [source, on, answers]);
  return isLost;
}
