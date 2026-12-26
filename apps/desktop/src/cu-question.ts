// The question that a window of its own asks for computer use: an approval, or something only the person can do.
import { useEffect, useState } from 'react';
import type { CuBridge, CuState } from './computer-use';
import { isPlan6Event, type Plan6Closed, type Plan6ToApp } from './plan6';

export type CuWindowLabel = 'cu-approve' | 'cu-needs-you';

export interface CuWindows {
  open(label: CuWindowLabel): Promise<void>;
  close(label: CuWindowLabel): Promise<void>;
  /** The question Rust keeps for the window, or null. Rejects when it can't be read. */
  getPrompt(label: CuWindowLabel): Promise<unknown>;
}

const QUESTION_TYPE = { 'cu-approve': 'approve_request', 'cu-needs-you': 'needs_you' } as const;

interface Questions {
  'cu-approve': Extract<Plan6ToApp, { t: 'approve_request' }>;
  'cu-needs-you': Extract<Plan6ToApp, { t: 'needs_you' }>;
}

export function windowOfQuestion(question: NonNullable<CuState['question']>): CuWindowLabel {
  return question.t === 'approve_request' ? 'cu-approve' : 'cu-needs-you';
}

/** How long the window says how a question ended. An answered one goes at once, so that it doesn't cover the app. */
const SHOW_END_MS = 1500;

const HOW_IT_ENDED: Record<Plan6Closed, string> = {
  answered: 'Answered.',
  resolved: 'This is no longer needed.',
  cancelled: 'The question was cancelled.',
  timed_out: 'Time is up.',
};

export interface ShownQuestion<L extends CuWindowLabel> {
  question: Questions[L];
  /** Changes with every question. Ids don't: a restarted engine can use them again. */
  serial: number;
  /** How it ended, in words. Null while it is open. */
  ended: string | null;
}

/**
 * The question to show in this window. Its words come from Rust; the engine's events only say when to look again.
 * Closes the window when its question is over, unless another one has come by then.
 */
export function useCuQuestion<L extends CuWindowLabel>(label: L, bridge: CuBridge, windows: CuWindows): ShownQuestion<L> | null {
  const [shown, setShown] = useState<ShownQuestion<L> | null>(null);

  useEffect(() => {
    let current: ShownQuestion<L> | null = null;
    let lastClosed: string | null = null;
    let closing: ReturnType<typeof setTimeout> | undefined;
    let gone = false;

    const show = (next: ShownQuestion<L>) => {
      current = next;
      setShown(next);
    };

    const look = async () => {
      // Undefined when it could not be read, which does not mean that there is none.
      const prompt = await windows.getPrompt(label).catch(() => undefined);
      if (gone) return;
      if (isPlan6Event(prompt) && prompt.t === QUESTION_TYPE[label]) {
        const question = prompt as Questions[L];
        // Not one that was closed while it was read.
        if (question.id !== lastClosed) {
          if (!current || current.ended || current.question.id !== question.id) {
            show({ question, serial: (current?.serial ?? 0) + 1, ended: null });
          }
          return;
        }
      }
      if (current ? current.ended : prompt !== undefined) void windows.close(label);
    };

    const off = bridge.onEvent((event) => {
      if (event.t === QUESTION_TYPE[label]) {
        clearTimeout(closing);
        lastClosed = null;
        void look();
      } else if (event.t === 'closed') {
        lastClosed = event.id;
        if (current?.question.id !== event.id) return;
        show({ ...current, ended: HOW_IT_ENDED[event.how] });
        closing = setTimeout(() => void look(), event.how === 'answered' ? 0 : SHOW_END_MS);
      }
    });
    void look();
    return () => {
      gone = true;
      clearTimeout(closing);
      off();
    };
  }, [label, bridge, windows]);

  return shown;
}

/** Sends one answer at a time, and says why when it could not be sent. */
export function useCuAnswer() {
  const [sent, setSent] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function answer(send: () => Promise<void>): Promise<void> {
    setSent(true);
    setError(null);
    try {
      await send();
    } catch (err) {
      setSent(false);
      setError(err instanceof Error ? err.message : String(err));
    }
  }

  return { sent, error, answer };
}
