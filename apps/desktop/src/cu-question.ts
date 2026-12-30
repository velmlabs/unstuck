// The question that a window of its own asks for computer use: an approval, or something only the person can do.
import { useEffect, useState } from 'react';
import { startedBy, type CuBridge, type CuHub, type CuState } from './computer-use';
import { isPlan6Event, type Plan6Closed, type Plan6ToApp } from './plan6';

/** The engine calls itself plan6, a name that the person has not seen anywhere else, and a text that it hides "(hidden)". */
export const inOurWords = (text: string) =>
  text.replace(/^Allow plan6 to /, 'Allow the agent to ').replaceAll('"(hidden)"', 'something whose text is hidden');

const WARNING = 'a text on this screen is hidden here, so look at the screen itself before you say yes';

/** Whole lines of the engine about a text that it hides from the agent, and ours for them. */
const ABOUT_HIDDEN = new Map([
  ['the text of this is hidden, so nobody but you can say what it does', 'the text of this is hidden from the agent, so only you can tell what it does'],
  ['a hidden text on this screen may say what this does, and nobody but you can read it', 'a text that is hidden from the agent may say what this does, and only you can read it'],
  [WARNING, 'a text on this screen is hidden from the agent'],
]);

/** The engine indents all texts by two spaces. */
export const detailsInOurWords = (details: string) =>
  inOurWords(details).replace(/^( {2})(.+)$/gm, (line, indent: string, text: string) => (ABOUT_HIDDEN.has(text) ? indent + ABOUT_HIDDEN.get(text)! : line));

export const hasHiddenText = (details: string) => details.split('\n').includes(`  ${WARNING}`);

/** The picture in the question is the one that the agent gets. The live picture is only for the person, so nothing is hidden in it. */
export const lookYourself = (isPhone: boolean, hasPicture: boolean) =>
  `A text on this screen is hidden from the agent${hasPicture ? ', and grey in the picture here' : ''}. You can see it: look at ${
    isPhone ? 'the phone, or at its picture under Devices in the main window' : 'the app itself on this computer'
  }. Allow this only if you know what it does.`;

/** After a restart the engine hides texts by a guess, and asks whether to go on with that. It has no code for this question, only these words. */
export const isAboutHiddenTexts = (question: { text: string }) => question.text === 'Allow plan6 to stop hiding these texts?';

/**
 * All that Unstuck says about it. The guides say the same (docs/computer-use.md). A yes is for exactly the texts in the
 * list, until the engine starts anew on that device. Nothing here may promise more or advise a yes.
 */
export const HIDDEN_TEXTS = {
  /** On the page of the device. */
  asks: (seconds: number) => {
    const minutes = Math.max(1, Math.round(seconds / 60));
    return `may the agent see texts that are hidden now? The goal waits for your answer. Without one it goes on after ${minutes} ${minutes === 1 ? 'minute' : 'minutes'}, and they stay hidden.`;
  },
  heading: 'May the agent see these texts?',
  /** Before and after the name of the app. */
  why: [
    'Something that you had copied and that the agent may not see came up in ',
    '. Since a restart Unstuck can no longer tell which text it was, so it hides all that it could be.',
  ],
  look: 'Look for it in the list before you answer.',
  list: 'Hidden from the agent now',
  /** Only when the engine left some places out. */
  tooLong: (count: number) =>
    count === 1
      ? '1 place with a text of more than 10,000 letters is not in the list. It stays hidden, also after a yes.'
      : `${count} places with a text of more than 10,000 letters are not in the list. They stay hidden, also after a yes.`,
  /** Then a yes would change nothing, so there is none. */
  none: 'No text can be shown here, so they all stay hidden.',
  yes: 'Show them to the agent',
  no: 'Keep them hidden',
  ifYes: (isPhone: boolean) =>
    `the agent sees exactly these texts there, only in your own goals and until ${
      isPhone ? 'Unstuck connects to the phone again' : 'computer use starts again'
    }. Then you can be asked again. Anything else there stays hidden, also what you copied if it is not in the list. If you are not sure, keep them hidden.`,
  ifNo: 'the agent goes on without them, and you are not asked about that place again.',
  ifNothing: 'the goal waits until the time is up. Then it goes on, they stay hidden, and a later goal asks again.',
} as const;

export type CuWindowLabel = 'cu-approve' | 'cu-needs-you';

export interface CuWindows {
  /** With a device, the window shows the question of that one, before others that came first. */
  open(label: CuWindowLabel, device?: string): Promise<void>;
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

interface Asked<L extends CuWindowLabel> {
  device: string;
  deviceName: string;
  /** The device whose goal asks. Null for a goal of the person at this computer. */
  startedBy: string | null;
  /** In milliseconds since 1970. The question may have waited behind another one since. */
  askedAt: number;
  question: Questions[L];
}

export interface ShownQuestion<L extends CuWindowLabel> extends Asked<L> {
  /** Changes with every question. Ids don't: a restarted engine can use them again. */
  serial: number;
  /** How it ended, in words. Null while it is open. */
  ended: string | null;
}

/** What Rust keeps for the window: the event of the engine, with the device it is from. */
function readPrompt<L extends CuWindowLabel>(label: L, prompt: unknown): Asked<L> | null {
  if (!isPlan6Event(prompt) || prompt.t !== QUESTION_TYPE[label]) return null;
  const { device, deviceName, askedAt } = prompt as { device?: unknown; deviceName?: unknown; askedAt?: unknown };
  if (typeof device !== 'string' || typeof deviceName !== 'string' || typeof askedAt !== 'number') return null;
  return { device, deviceName, startedBy: startedBy(prompt) ?? null, askedAt, question: prompt as Questions[L] };
}

/**
 * The question to show in this window. Its words come from Rust; the engine's events only say when to look again.
 * Closes the window when its question is over, unless another one has come by then.
 */
export function useCuQuestion<L extends CuWindowLabel>(label: L, hub: CuHub, windows: CuWindows): ShownQuestion<L> | null {
  const [shown, setShown] = useState<ShownQuestion<L> | null>(null);

  useEffect(() => {
    let current: ShownQuestion<L> | null = null;
    /** The last question of each device that was closed. */
    const lastClosed = new Map<string, string>();
    let closing: ReturnType<typeof setTimeout> | undefined;
    let gone = false;

    // Two devices can use the same id.
    const isSame = (asked: Asked<L> | null, device: string, id: string) => asked?.device === device && asked.question.id === id;

    const show = (next: ShownQuestion<L>) => {
      current = next;
      setShown(next);
    };

    const look = async () => {
      // Undefined when it could not be read, which does not mean that there is none.
      const prompt = await windows.getPrompt(label).catch(() => undefined);
      if (gone) return;
      const asked = readPrompt(label, prompt);
      // Not one that was closed while it was read.
      if (asked && lastClosed.get(asked.device) !== asked.question.id) {
        if (!current || current.ended || !isSame(current, asked.device, asked.question.id)) {
          show({ ...asked, serial: (current?.serial ?? 0) + 1, ended: null });
        }
        return;
      }
      if (current ? current.ended : prompt !== undefined) void windows.close(label);
    };

    const off = hub.onEvent(({ device, event }) => {
      if (event.t === QUESTION_TYPE[label]) {
        clearTimeout(closing);
        lastClosed.delete(device);
        void look();
      } else if (event.t === 'closed') {
        lastClosed.set(device, event.id);
        if (!current || !isSame(current, device, event.id)) return;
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
  }, [label, hub, windows]);

  return shown;
}

/** The window can appear, or change its question, under a click meant for something else. Too soon to be an answer. */
export const ANSWER_AFTER_MS = 800;

/** What the engine says when it does not take an answer. A question that is still open can then be answered again. */
const REFUSALS = ['bad_message', 'too_late'];

/** Sends one answer at a time, not at once after the question appeared, and says why when it did not count. */
export function useCuAnswer(bridge: CuBridge, refused = 'Your answer did not count.') {
  const [ready, setReady] = useState(false);
  const [sent, setSent] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const timer = setTimeout(() => setReady(true), ANSWER_AFTER_MS);
    return () => clearTimeout(timer);
  }, []);

  useEffect(
    () =>
      bridge.onEvent((event) => {
        if (!sent || event.t !== 'error' || !REFUSALS.includes(event.error)) return;
        setSent(false);
        setError(refused);
      }),
    [bridge, sent, refused],
  );

  async function answer(send: () => Promise<void>): Promise<void> {
    if (!ready || sent) return;
    setSent(true);
    setError(null);
    try {
      await send();
    } catch (err) {
      setSent(false);
      setError(`Your answer could not be sent. ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  return { ready, sent, error, answer };
}
