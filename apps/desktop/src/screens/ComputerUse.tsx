import { useState, type FormEvent, type ReactNode } from 'react';
import type { CuBridge, CuState } from '../computer-use';
import type { Plan6State } from '../plan6';
import { isMac } from '../platform';

export interface ComputerUseProps {
  state: CuState;
  bridge: Pick<CuBridge, 'sendGoal' | 'stop' | 'pause' | 'resume'>;
  /** Shows the window of the open question again. */
  onShowQuestion: () => void;
  openExternal?: (url: string) => Promise<void>;
}

const STATE_LABEL: Record<Plan6State, string> = {
  ready: 'Ready',
  agent: 'Working',
  needs_you: 'Needs you',
  offline: 'Offline',
};

export function ComputerUse({ state, bridge, onShowQuestion, openExternal }: ComputerUseProps) {
  const [goal, setGoal] = useState('');
  const [sendError, setSendError] = useState<string | null>(null);
  const { status, question, activity, result, error } = state;
  // A `ready` from before can still arrive after a goal was sent, so the status alone doesn't tell.
  const underWay = state.goalSent || Boolean(status?.goal);
  const canStart = !underWay && status?.state === 'ready' && goal.trim() !== '';

  async function send(action: () => Promise<void>): Promise<boolean> {
    setSendError(null);
    try {
      await action();
      return true;
    } catch (err) {
      setSendError(err instanceof Error ? err.message : String(err));
      return false;
    }
  }

  async function handleStart(e: FormEvent) {
    e.preventDefault();
    if (canStart && (await send(() => bridge.sendGoal(goal.trim())))) setGoal('');
  }

  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>Computer use</h1>

      {sendError ? (
        <div className="error-banner" role="alert">
          {sendError}
        </div>
      ) : null}
      {error ? <CuError error={error} openExternal={openExternal} /> : null}

      {question ? (
        <div className="connect-banner" role="status">
          <span className="cu-text">
            <strong>The agent asks you:</strong> {question.text}
          </span>
          <button type="button" className="btn btn-primary btn-sm" onClick={onShowQuestion}>
            Show question
          </button>
        </div>
      ) : null}

      <section className="card stack">
        <div className="between">
          <h2 style={{ margin: 0, fontSize: 15 }}>This computer</h2>
          {status ? (
            <span className={`badge badge-${status.state}`}>
              <span className={`status-dot status-dot-${status.state}`} aria-hidden="true" />
              {status.paused ? 'Paused' : STATE_LABEL[status.state]}
            </span>
          ) : null}
        </div>
        {status ? null : (
          <p className="muted" style={{ margin: 0 }}>
            Computer use is not running.
          </p>
        )}
        <form className="row" onSubmit={(e) => void handleStart(e)}>
          <input
            className="input"
            style={{ flex: 1 }}
            aria-label="Goal"
            placeholder="What should the agent do?"
            value={goal}
            disabled={underWay}
            onChange={(e) => setGoal(e.target.value)}
          />
          <button type="submit" className="btn btn-primary" disabled={!canStart}>
            Start
          </button>
        </form>
        {underWay ? (
          <div className="between">
            <span className="cu-text">{status?.goal ? `Goal: ${status.goal}` : 'Starting…'}</span>
            <div className="row">
              {status?.paused ? (
                <button type="button" className="btn" onClick={() => void send(() => bridge.resume())}>
                  Resume
                </button>
              ) : (
                <button type="button" className="btn" onClick={() => void send(() => bridge.pause())}>
                  Pause
                </button>
              )}
              <button type="button" className="btn btn-danger" onClick={() => void send(() => bridge.stop())}>
                Stop
              </button>
            </div>
          </div>
        ) : null}
      </section>

      {result ? <Result result={result} /> : null}

      {activity.length > 0 ? (
        <section className="card stack">
          <h2 style={{ margin: 0, fontSize: 15 }}>Activity</h2>
          <ol className="timeline">
            {activity.map((line, i) => (
              <li key={`${line.at}-${i}`} className="timeline-item">
                <span className="cu-text">{line.text}</span>
                <span className="timeline-time">{new Date(line.at).toLocaleTimeString()}</span>
              </li>
            ))}
          </ol>
        </section>
      ) : null}
    </div>
  );
}

// Most goals cost less than a cent.
const DOLLARS = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD', maximumFractionDigits: 4 });

function Result({ result }: { result: NonNullable<CuState['result']> }) {
  const seconds = Math.round(result.seconds);
  let title = 'Not done';
  if (result.cancelled) title = 'Stopped.';
  else if (result.ok) title = result.confirmed ? 'Done' : 'The agent thinks it is done but could not see the result.';
  return (
    <section className="card stack" role="status" data-testid="cu-result">
      <strong>{title}</strong>
      {result.cancelled ? null : <span className="cu-text">{result.text}</span>}
      <span className="muted tabular">
        {seconds} {seconds === 1 ? 'second' : 'seconds'} · {DOLLARS.format(result.dollars)}
      </span>
    </section>
  );
}

function CuError({ error, openExternal }: { error: NonNullable<CuState['error']>; openExternal?: ComputerUseProps['openExternal'] }) {
  let message: ReactNode;
  switch (error.error) {
    case 'device':
      message = isMac() ? (
        <MacPermissions openExternal={openExternal} />
      ) : (
        <strong>The agent can&apos;t see or control this computer.</strong>
      );
      break;
    case 'models':
      message = <strong>Add a model key in the settings of computer use.</strong>;
      break;
    case 'settings':
      message = (
        <>
          <strong>Computer use can&apos;t start.</strong> Correct the settings of computer use.
        </>
      );
      break;
    default:
      message = <strong>Something went wrong.</strong>;
  }
  return (
    <div className="error-banner" role="alert">
      {message}
      {error.detail ? <code className="error-detail">{error.detail}</code> : null}
    </div>
  );
}

const MAC_PERMISSIONS = [
  { name: 'Accessibility', page: 'Privacy_Accessibility' },
  { name: 'Screen Recording', page: 'Privacy_ScreenCapture' },
];

function MacPermissions({ openExternal }: { openExternal?: ComputerUseProps['openExternal'] }) {
  const [failed, setFailed] = useState(false);

  async function open(page: string) {
    setFailed(false);
    try {
      await openExternal?.(`x-apple.systempreferences:com.apple.preference.security?${page}`);
    } catch {
      setFailed(true);
    }
  }

  return (
    <>
      <strong>macOS must let Unstuck see and control this computer.</strong> Allow Unstuck under both Accessibility and Screen
      Recording, then quit Unstuck and open it again.
      <div className="row" style={{ marginTop: 8 }}>
        {MAC_PERMISSIONS.map(({ name, page }) => (
          <button key={page} type="button" className="btn btn-sm" onClick={() => void open(page)}>
            Open {name}
          </button>
        ))}
      </div>
      {failed ? <div>System Settings did not open. Open it yourself and go to Privacy &amp; Security.</div> : null}
    </>
  );
}
