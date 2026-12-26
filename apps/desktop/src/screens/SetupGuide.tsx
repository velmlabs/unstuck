import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { AuthMode } from '../auth';
import type { SidecarAgentInfo, SidecarErrorState } from '../bridge';
import { AgentName } from '../components/AgentName';
import { OnlyKeyedSwitch } from '../components/ControlDevices';
import { SetupScene, type SetupFocus } from '../components/SetupScene';
import type { ControlDevicesApi } from '../control-devices';
import { buildConnectSnippet } from '../state';

export interface SetupGuideProps {
  computerName: string;
  mode: AuthMode;
  /** The connected agent: shown live on the connect step. */
  agent: SidecarAgentInfo | null;
  /** The engine's last error; the guide explains the ones about opening Chrome. */
  error: SidecarErrorState | null;
  /** Shown above the steps, e.g. when the engine is not running. */
  notice?: ReactNode;
  controlDevices?: ControlDevicesApi;
  onOpenAgentBrowser: () => Promise<void>;
  onCopy: (text: string) => Promise<void> | void;
  onOpenKeys: () => void;
  onDone: () => void;
}

const STEPS: { name: string; title: string; focus: SetupFocus }[] = [
  { name: 'How it works', title: 'Your agent uses Chrome on this computer', focus: 'all' },
  { name: 'Your browser', title: 'Log in to the sites your agent needs', focus: 'browser' },
  { name: 'Connect', title: 'Connect your agent', focus: 'connect' },
  { name: 'Control', title: 'You stay in control', focus: 'control' },
];

export function SetupGuide({
  computerName,
  mode,
  agent,
  error,
  notice,
  controlDevices,
  onOpenAgentBrowser,
  onCopy,
  onOpenKeys,
  onDone,
}: SetupGuideProps) {
  const [step, setStep] = useState(0);
  const { title, focus } = STEPS[step]!;
  const relay = mode === 'cloud' ? 'Unstuck Cloud' : 'your relay';
  const last = step === STEPS.length - 1;

  // Move the keyboard and screen readers to each new step, but don't steal focus when the guide opens.
  const heading = useRef<HTMLHeadingElement>(null);
  const shown = useRef(0);
  useEffect(() => {
    if (shown.current !== step) heading.current?.focus();
    shown.current = step;
  }, [step]);

  return (
    <div className="onboarding-page">
      <main className="onboarding-card">
        <div className="card stack setup-guide">
          <ol className="setup-steps">
            {STEPS.map((s, i) => (
              <li key={s.name} className={i < step ? 'done' : undefined} aria-current={i === step ? 'step' : undefined}>
                <span className="setup-step-number">{i + 1}</span>
                {s.name}
              </li>
            ))}
          </ol>
          {notice}
          <SetupScene focus={focus} relay={relay} computerName={computerName} live={agent !== null} />
          <h1 ref={heading} tabIndex={-1}>
            {title}
          </h1>
          <div className="setup-body stack">
            {step === 0 ? <HowItWorks relay={relay} computerName={computerName} /> : null}
            {step === 1 ? <YourBrowser error={error} onOpen={onOpenAgentBrowser} /> : null}
            {step === 2 ? (
              <Connect computerName={computerName} agent={agent} onCopy={onCopy} onOpenKeys={mode === 'cloud' ? onOpenKeys : null} />
            ) : null}
            {step === 3 ? <Control cloud={mode === 'cloud'} controlDevices={controlDevices} /> : null}
          </div>
          <div className="between">
            {step > 0 ? (
              <button type="button" className="btn" onClick={() => setStep(step - 1)}>
                Back
              </button>
            ) : (
              <span />
            )}
            <div className="row">
              {last ? null : (
                <button type="button" className="btn btn-ghost" onClick={onDone}>
                  Skip
                </button>
              )}
              <button type="button" className="btn btn-primary" onClick={last ? onDone : () => setStep(step + 1)}>
                {last ? 'Finish' : 'Next'}
              </button>
            </div>
          </div>
        </div>
      </main>
    </div>
  );
}

function HowItWorks({ relay, computerName }: { relay: string; computerName: string }) {
  return (
    <ul className="setup-list">
      <li>
        Your agent asks for a browser by this computer&apos;s name, <strong>{computerName}</strong>.
      </li>
      <li>
        {relay === 'your relay' ? 'Your relay' : relay} passes the commands on. They&apos;re encrypted between your agent and this app, so
        the relay can&apos;t read them.
      </li>
      <li>Unstuck opens a separate Chrome window here and your agent works in it. Your own Chrome isn&apos;t used.</li>
    </ul>
  );
}

function YourBrowser({ error, onOpen }: { error: SidecarErrorState | null; onOpen: () => Promise<void> }) {
  const [opening, setOpening] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  async function open() {
    setFailed(null);
    setOpening(true);
    try {
      await onOpen();
    } catch (err) {
      setOpening(false);
      setFailed(`Chrome didn't open: ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  const chrome = error?.error === 'chrome_missing' ? error : null;
  const problem = chrome
    ? chrome.detail
      ? `Chrome didn't open: ${chrome.detail}`
      : "Google Chrome isn't installed. Install it from google.com/chrome, then try again."
    : failed;
  return (
    <>
      <p>
        The <strong>Agent browser</strong> is a Chrome profile just for your agents, with its own logins and history. Open it and sign in
        to the sites they should use, as you normally would. The logins stay on this computer.
      </p>
      {problem ? (
        <div className="error-banner" role="alert">
          {problem}
        </div>
      ) : null}
      <div className="row">
        <button type="button" className="btn btn-primary" onClick={() => void open()}>
          Open the Agent browser
        </button>
        {opening && !problem ? <span className="muted">Chrome is opening. Log in there, then come back.</span> : null}
      </div>
    </>
  );
}

function Connect({
  computerName,
  agent,
  onCopy,
  onOpenKeys,
}: {
  computerName: string;
  agent: SidecarAgentInfo | null;
  onCopy: SetupGuideProps['onCopy'];
  onOpenKeys: (() => void) | null;
}) {
  const [tab, setTab] = useState<'js' | 'cli'>('js');
  const [copied, setCopied] = useState(false);
  const code = buildConnectSnippet(computerName)[tab];
  return (
    <>
      <p>Add this to your agent. It finds this computer by name.</p>
      <div className="between">
        <div className="seg-tabs" role="tablist" aria-label="Connect snippet format">
          {(['js', 'cli'] as const).map((t) => (
            <button
              key={t}
              type="button"
              role="tab"
              aria-selected={tab === t}
              className={`seg-tab${tab === t ? ' active' : ''}`}
              onClick={() => {
                setTab(t);
                setCopied(false);
              }}
            >
              {t === 'js' ? 'TypeScript / JS' : 'Command line'}
            </button>
          ))}
        </div>
        <button
          type="button"
          className="btn btn-sm"
          onClick={async () => {
            await onCopy(code);
            setCopied(true);
          }}
        >
          {copied ? 'Copied' : 'Copy'}
        </button>
      </div>
      <pre className="code-block">{code}</pre>
      {onOpenKeys ? (
        <p className="muted">
          Your agent needs an Unstuck API key in <span className="mono">UNSTUCK_API_KEY</span>.{' '}
          <button type="button" className="btn btn-ghost btn-sm" onClick={onOpenKeys}>
            Open API Keys
          </button>
        </p>
      ) : null}
      <div className="setup-live" role="status">
        <span className={`status-dot status-dot-${agent ? 'agent' : 'offline'}`} aria-hidden="true" />
        {agent ? (
          <span>
            <AgentName agent={agent} /> is connected to {agent.profileName}.
          </span>
        ) : (
          'Waiting for your agent. You can also connect it later.'
        )}
      </div>
    </>
  );
}

function Control({ cloud, controlDevices }: { cloud: boolean; controlDevices?: ControlDevicesApi }) {
  return (
    <>
      <ul className="setup-list">
        <li>
          <strong>You approve each agent.</strong> When a new one connects, choose Allow once, Always allow or Deny.
        </li>
        <li>
          <strong>You solve what it can&apos;t.</strong> When a CAPTCHA or sign-in check appears, the agent waits and a window pops up here
          {cloud ? ', with an alert on your phone if you paired one' : ''}.
        </li>
        <li>
          <strong>You can stop it any time</strong> with Stop agent, here or in the tray menu. Agents can only connect while Unstuck is
          running.
        </li>
      </ul>
      {controlDevices ? (
        <div>
          <OnlyKeyedSwitch devices={controlDevices} />
          <div className="muted" style={{ fontSize: 12 }}>
            Leave it off for now if your agent has no key. You make keys in Devices.
          </div>
        </div>
      ) : null}
    </>
  );
}
