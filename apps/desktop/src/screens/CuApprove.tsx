import { useEffect, useRef, useState } from 'react';
import type { CuBridge, CuHub } from '../computer-use';
import { useCuAnswer, useCuQuestion, type CuWindows, type ShownQuestion } from '../cu-question';

export interface CuApproveProps {
  hub: CuHub;
  windows: CuWindows;
}

/** The window can appear, or change its question, under a click meant for something else. Too soon to be an answer. */
const ALLOW_AFTER_MS = 800;

/** The window that asks before the agent does something on this computer. */
export function CuApprove({ hub, windows }: CuApproveProps) {
  const shown = useCuQuestion('cu-approve', hub, windows);
  if (!shown) return <p className="muted">No open question.</p>;
  return <Question key={shown.serial} bridge={hub.device(shown.device)} {...shown} />;
}

/** A source for `<img>`, only for what is a JPEG or PNG in base64. */
function pictureSource(picture: string | undefined): string | null {
  if (!picture || !/^[A-Za-z0-9+/]+={0,2}$/.test(picture)) return null;
  if (picture.startsWith('/9j/')) return `data:image/jpeg;base64,${picture}`;
  if (picture.startsWith('iVBORw0KGgo')) return `data:image/png;base64,${picture}`;
  return null;
}

function useSecondsLeft(seconds: number): number {
  const [end] = useState(() => Date.now() + seconds * 1000);
  const [left, setLeft] = useState(seconds);
  useEffect(() => {
    const timer = setInterval(() => setLeft(Math.max(0, Math.ceil((end - Date.now()) / 1000))), 1000);
    return () => clearInterval(timer);
  }, [end]);
  return left;
}

function Question({ bridge, deviceName, question, ended }: { bridge: CuBridge } & Omit<ShownQuestion<'cu-approve'>, 'serial' | 'device'>) {
  const heading = useRef<HTMLHeadingElement>(null);
  const left = useSecondsLeft(question.seconds);
  const [canAllow, setCanAllow] = useState(false);
  const { sent, error, answer } = useCuAnswer();
  const over = ended ?? (left <= 0 ? 'Time is up.' : null);
  const picture = pictureSource(question.picture);

  // A key pressed for something else must not allow anything, so the focus starts away from the buttons.
  useEffect(() => heading.current?.focus(), []);

  useEffect(() => {
    const timer = setTimeout(() => setCanAllow(true), ALLOW_AFTER_MS);
    return () => clearTimeout(timer);
  }, []);

  const decide = (decision: 'once' | 'deny') => {
    if (decision === 'once' && !canAllow) return;
    void answer(() => bridge.approve(question.id, decision));
  };

  return (
    <div className="cu-question">
      <span className="muted cu-text">{deviceName}</span>
      <h1 ref={heading} tabIndex={-1}>
        {question.text}
      </h1>
      <div className="cu-question-body stack" tabIndex={0} role="group" aria-label="Details">
        {picture ? <img src={picture} alt="The screen the agent sees" /> : null}
        <pre className="code-block">{question.details}</pre>
      </div>
      {error ? (
        <div className="error-banner" role="alert">
          Your answer could not be sent. {error}
        </div>
      ) : null}
      <div className="between">
        <div className="row">
          <button type="button" className="btn btn-primary" disabled={!canAllow || sent || over !== null} onClick={() => decide('once')}>
            Allow once
          </button>
          <button type="button" className="btn" disabled={sent || over !== null} onClick={() => decide('deny')}>
            Don&apos;t allow
          </button>
        </div>
        {over ? (
          <strong role="status">{over}</strong>
        ) : (
          <span className="muted tabular">
            {Math.floor(left / 60)}:{String(Math.floor(left % 60)).padStart(2, '0')} left
          </span>
        )}
      </div>
    </div>
  );
}
