import { useEffect, useRef, useState } from 'react';
import type { CuBridge } from '../computer-use';
import { useCuAnswer, useCuQuestion, type CuWindows, type ShownQuestion } from '../cu-question';

export interface CuNeedsYouProps {
  bridge: CuBridge;
  windows: CuWindows;
}

/** The window for what only the person can say or do. */
export function CuNeedsYou({ bridge, windows }: CuNeedsYouProps) {
  const shown = useCuQuestion('cu-needs-you', bridge, windows);
  if (!shown) return <p className="muted">No open question.</p>;
  return <Question key={shown.serial} bridge={bridge} question={shown.question} ended={shown.ended} />;
}

function Question({ bridge, question, ended }: { bridge: CuBridge } & Omit<ShownQuestion<'cu-needs-you'>, 'serial'>) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [text, setText] = useState('');
  const { sent, error, answer } = useCuAnswer();
  const disabled = sent || ended !== null;

  // Not on a button or the text box: the window can appear while the person types somewhere else.
  useEffect(() => heading.current?.focus(), []);

  const reply = (r: Parameters<CuBridge['answer']>[1]) => void answer(() => bridge.answer(question.id, r));

  return (
    <div className="cu-question">
      <h1 ref={heading} tabIndex={-1} className="cu-question-body">
        {question.text}
      </h1>
      {question.kind === 'question' ? (
        <textarea
          className="input"
          aria-label="Your answer"
          rows={3}
          value={text}
          disabled={disabled}
          onChange={(e) => setText(e.target.value)}
        />
      ) : null}
      {error ? (
        <div className="error-banner" role="alert">
          Your answer could not be sent. {error}
        </div>
      ) : null}
      <div className="between">
        {question.kind === 'question' ? (
          <button type="button" className="btn btn-primary" disabled={disabled || !text.trim()} onClick={() => reply({ text: text.trim() })}>
            Send
          </button>
        ) : (
          <div className="row">
            <button type="button" className="btn btn-primary" disabled={disabled} onClick={() => reply({ outcome: 'done' })}>
              Done
            </button>
            <button type="button" className="btn" disabled={disabled} onClick={() => reply({ outcome: 'cant_solve' })}>
              I can&apos;t
            </button>
          </div>
        )}
        {ended ? <strong role="status">{ended}</strong> : null}
      </div>
    </div>
  );
}
