import { useEffect, useState, type FormEvent, type ReactNode } from 'react';
import { LivePicture, type PictureSource } from '../components/LivePicture';
import type { CuBridge, CuState } from '../computer-use';
import type { CuSettingsApi } from '../cu-settings';
import type { Plan6State } from '../plan6';
import { isMac } from '../platform';
import { CuSettings, CuSwitch, useCuSettings } from './CuSettings';

export interface ComputerUseProps {
  state: CuState;
  bridge: Pick<CuBridge, 'sendGoal' | 'stop' | 'pause' | 'resume' | 'askApps'> & PictureSource;
  settingsApi: CuSettingsApi;
  /** Shows the window of the open question again. */
  onShowQuestion: () => void;
}

const STATE_LABEL: Record<Plan6State, string> = {
  ready: 'Ready',
  agent: 'Working',
  needs_you: 'Needs you',
  offline: 'Offline',
};

/** Kept while Unstuck is open. */
const SHOW_PICTURE = 'cu-show-picture';

/** They only need an app to write in, or none. */
const READY_MADE_GOALS = [
  'Write a note that says hello and save it',
  'Write a shopping list with five things and save it',
  'Tell me what is on the screen',
];

export function ComputerUse({ state, bridge, settingsApi, onShowQuestion }: ComputerUseProps) {
  const [view, setView] = useState<'goal' | 'settings'>('goal');
  const { settings, error: settingsError, busy, refused, change, clearError } = useCuSettings(settingsApi);
  const [goal, setGoal] = useState('');
  const [showPicture, setShowPicture] = useState(() => sessionStorage.getItem(SHOW_PICTURE) === 'yes');
  const [sendError, setSendError] = useState<string | null>(null);
  const { status, question, activity, result, error } = state;
  // A `ready` from before can still arrive after a goal was sent, so the status alone doesn't tell.
  const underWay = state.goalSent || Boolean(status?.goal);
  const isOff = settings !== null && !settings.enabled && !underWay;
  const inSettings = view === 'settings' && settings !== null && !isOff;
  const isReady = status?.state === 'ready';
  const isDown = !underWay && (!status || status.state === 'offline');
  const canWrite = !underWay && !busy && Boolean(settings?.apps.length);
  const canStart = canWrite && isReady && !state.appsAsked && goal.trim() !== '';

  // At each start of the engine as well. Not during a goal: the engine does one thing at a time.
  const wantsApps = inSettings && isReady && !underWay;
  useEffect(() => {
    if (wantsApps) void send(() => bridge.askApps());
  }, [wantsApps, bridge]);

  function show(next: typeof view) {
    clearError();
    setSendError(null);
    setView(next);
  }
  const openSettings = settings && !inSettings ? () => show('settings') : undefined;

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

  function switchPicture(on: boolean) {
    sessionStorage.setItem(SHOW_PICTURE, on ? 'yes' : 'no');
    setShowPicture(on);
  }

  async function handleStart(e: FormEvent) {
    e.preventDefault();
    if (canStart && (await send(() => bridge.sendGoal(goal.trim())))) setGoal('');
  }

  const problems = (
    <>
      {sendError ? (
        <div className="error-banner" role="alert">
          {sendError}
        </div>
      ) : null}
      {settingsError ? (
        <div className="error-banner" role="alert">
          {settingsError}
        </div>
      ) : null}
    </>
  );

  if (!settings && !settingsError && !underWay) return <p className="muted">Loading…</p>;

  if (isOff) {
    return (
      <div className="stack">
        <h1 style={{ margin: 0 }}>Computer use</h1>
        {problems}
        <FirstRun
          disabled={busy}
          onSwitchOn={async () => {
            if (await change(() => settingsApi.set({ ...settings, enabled: true }))) {
              setView(settings.apps.length > 0 ? 'goal' : 'settings');
            }
          }}
        />
      </div>
    );
  }

  const notices = (
    <>
      {error ? <CuError error={error} onOpenSettings={openSettings} /> : null}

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
    </>
  );

  if (inSettings) {
    return (
      <div className="stack">
        <div className="between">
          <h1 style={{ margin: 0 }}>Settings of computer use</h1>
          <button type="button" className="btn btn-sm" onClick={() => show('goal')}>
            Back
          </button>
        </div>
        {problems}
        {notices}
        <CuSettings
          key={refused}
          settings={settings}
          api={settingsApi}
          state={state}
          goalUnderWay={underWay}
          busy={busy}
          onChange={change}
        />
      </div>
    );
  }

  return (
    <div className="stack">
      <div className="between">
        <h1 style={{ margin: 0 }}>Computer use</h1>
        <SettingsButton onClick={openSettings} />
      </div>

      {problems}
      {notices}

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
        {isDown ? (
          <div className="between">
            <span className="muted">
              {status ? 'Computer use is not ready.' : 'Computer use is not running.'} It can take a moment to start.
            </span>
            {settings ? (
              <button type="button" className="btn btn-sm" disabled={busy} onClick={() => void change(() => settingsApi.set(settings))}>
                Start it again
              </button>
            ) : null}
          </div>
        ) : null}
        {settings?.apps.length === 0 ? <span>Tick an app in Settings first.</span> : null}
        <form className="row" onSubmit={(e) => void handleStart(e)}>
          <input
            className="input"
            style={{ flex: 1 }}
            aria-label="Goal"
            placeholder="What should the agent do?"
            value={goal}
            disabled={!canWrite}
            onChange={(e) => setGoal(e.target.value)}
          />
          <button type="submit" className="btn btn-primary" disabled={!canStart}>
            Start
          </button>
        </form>
        {goal === '' && !underWay ? (
          <div className="row" role="group" aria-label="Ready-made goals">
            {READY_MADE_GOALS.map((text) => (
              <button key={text} type="button" className="btn btn-sm" disabled={!canWrite} onClick={() => setGoal(text)}>
                {text}
              </button>
            ))}
          </div>
        ) : null}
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
        <label className="row">
          <input type="checkbox" role="switch" checked={showPicture} onChange={(e) => switchPicture(e.target.checked)} />
          Show live picture
        </label>
        {showPicture ? (
          <LivePicture source={bridge} live={status !== null && status.state !== 'offline'} viewOnly label="This computer" />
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

function FirstRun({ disabled, onSwitchOn }: { disabled: boolean; onSwitchOn: () => Promise<void> }) {
  return (
    <section className="card stack">
      <p style={{ margin: 0 }}>
        An agent works in the apps on this computer for you. You give it a goal, see what it does, and can pause or stop it at
        any time. It asks you before it does anything that others will see.
      </p>
      <strong>Text and pictures of your screen are sent to the model service you choose.</strong>
      <CuSwitch on={false} disabled={disabled} onChange={() => void onSwitchOn()} />
      <p className="muted" style={{ margin: 0 }}>
        After that you add your model keys and tick the apps that the agent may use. Some copies of Unstuck come without the
        program that computer use needs. It can&apos;t be switched on there.
      </p>
    </section>
  );
}

function SettingsButton({ onClick }: { onClick?: () => void }) {
  return onClick ? (
    <button type="button" className="btn btn-sm" onClick={onClick}>
      Open settings
    </button>
  ) : null;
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

function CuError({ error, onOpenSettings }: { error: NonNullable<CuState['error']>; onOpenSettings?: () => void }) {
  let message: ReactNode;
  switch (error.error) {
    case 'device':
      message = isMac() ? (
        <>
          <strong>macOS must let Unstuck see and control this computer.</strong> Open System Settings yourself and allow Unstuck
          in both places, then quit Unstuck and open it again:
          <ul style={{ margin: '6px 0 0', paddingLeft: 18 }}>
            <li>System Settings › Privacy &amp; Security › Accessibility</li>
            <li>System Settings › Privacy &amp; Security › Screen Recording</li>
          </ul>
        </>
      ) : (
        <strong>The agent can&apos;t see or control this computer.</strong>
      );
      break;
    case 'models':
      message = (
        <>
          <strong>Add a model key.</strong> <SettingsButton onClick={onOpenSettings} />
        </>
      );
      break;
    case 'settings':
      message = (
        <>
          <strong>Computer use can&apos;t start.</strong> Correct its settings. <SettingsButton onClick={onOpenSettings} />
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
