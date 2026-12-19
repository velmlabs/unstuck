import { useEffect } from 'react';
import type { NeedsYouOutcome, NeedsYouPrompt } from '../bridge';

/** What the person is asked to do, in the same words as the phone alerts. */
const ASK: Record<NeedsYouPrompt['kind'], string> = {
  challenge: "Verify you're human",
  login: 'Log in',
  '2fa': 'Enter a code',
  approval: 'Approve a sign-in',
};

export function needsYouAsk(kind: NeedsYouPrompt['kind']): string {
  return ASK[kind] ?? kind;
}

export interface NeedsYouProps {
  prompt: NeedsYouPrompt;
  onAnswer: (outcome: NeedsYouOutcome) => Promise<void> | void;
  onNotify?: (title: string, body: string) => Promise<void> | void;
}

export function NeedsYou({ prompt, onAnswer, onNotify }: NeedsYouProps) {
  const ask = needsYouAsk(prompt.kind);
  useEffect(() => {
    void onNotify?.('Your agent needs you', `${ask} on ${prompt.site}`);
  }, [ask, prompt.site, onNotify]);

  return (
    <div className="needs-you-banner stack" role="alert" aria-live="assertive">
      <strong>
        Your agent needs you: {ask} on {prompt.site}
      </strong>
      <div className="row">
        <button type="button" className="btn btn-primary" onClick={() => void onAnswer('done')}>
          Done
        </button>
        <button type="button" className="btn" onClick={() => void onAnswer('cant_solve')}>
          Can&apos;t solve
        </button>
      </div>
    </div>
  );
}
