import { useEffect } from 'react';
import type { NeedsYouOutcome, NeedsYouPrompt } from '../bridge';

export interface NeedsYouProps {
  prompt: NeedsYouPrompt;
  onAnswer: (outcome: NeedsYouOutcome) => Promise<void> | void;
  onNotify?: (title: string, body: string) => Promise<void> | void;
}

export function NeedsYou({ prompt, onAnswer, onNotify }: NeedsYouProps) {
  useEffect(() => {
    void onNotify?.('Your agent needs you', `${prompt.kind} on ${prompt.site}`);
  }, [prompt.kind, prompt.site, onNotify]);

  return (
    <div className="needs-you-banner stack" role="alert" aria-live="assertive">
      <strong>
        Your agent needs you: {prompt.kind} on {prompt.site}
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
