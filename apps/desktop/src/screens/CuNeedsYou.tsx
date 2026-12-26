import { useEffect, useRef, useState } from 'react';
import { StartedBy } from '../components/StartedBy';
import type { CuBridge, CuHub } from '../computer-use';
import { useCuAnswer, useCuQuestion, type CuWindows, type ShownQuestion } from '../cu-question';

export interface CuNeedsYouProps {
  hub: CuHub;
  windows: CuWindows;
}

/** The window for what only the person can say or do. */
export function CuNeedsYou({ hub, windows }: CuNeedsYouProps) {
  const shown = useCuQuestion('cu-needs-you', hub, windows);
  if (!shown) return <p className="muted">No open question.</p>;
  return <Question key={shown.serial} bridge={hub.device(shown.device)} {...shown} />;
}

function Question({ bridge, deviceName, startedBy, question, ended }: { bridge: CuBridge } & Omit<ShownQuestion<'cu-needs-you'>, 'serial' | 'device'>) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [text, setText] = useState('');
  const { ready, sent, error, answer } = useCuAnswer();
  const disabled = sent || ended !== null;

  // Not on a button or the text box: the window can appear while the person types somewhere else.
  useEffect(() => heading.current?.focus(), []);

  const reply = (r: Parameters<CuBridge['answer']>[1]) => void answer(() => bridge.answer(question.id, r));

  return (
    <div className="cu-question">
      <div className="between">
        <span className="muted cu-text">{deviceName}</span>
        <StartedBy name={startedBy} />
      </div>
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
          <button type="button" className="btn btn-primary" disabled={!ready || disabled || !text.trim()} onClick={() => reply({ text: text.trim() })}>
            Send
          </button>
        ) : (
          <div className="row">
            <button type="button" className="btn btn-primary" disabled={!ready || disabled} onClick={() => reply({ outcome: 'done' })}>
              Done
            </button>
            <button type="button" className="btn" disabled={!ready || disabled} onClick={() => reply({ outcome: 'cant_solve' })}>
              I can&apos;t
            </button>
          </div>
        )}
        {ended ? <strong role="status">{ended}</strong> : null}
      </div>
    </div>
  );
}
