import { useCallback, useEffect, useState, type FormEvent } from 'react';
import type { CuState } from '../computer-use';
import {
  accountIdOf,
  isAccountId,
  isMaxDollars,
  isMaxSteps,
  isModelKey,
  offeredApps,
  withAccountId,
  type CuSettings as Settings,
  type CuSettingsApi,
  type ModelRef,
} from '../cu-settings';

/** The settings as Rust has them, and one change at a time. */
export function useCuSettings(api: CuSettingsApi) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** Counts the refused changes: what was typed then makes room for what is stored. */
  const [refused, setRefused] = useState(0);

  const attempt = useCallback(async (work: () => Promise<void>): Promise<boolean> => {
    try {
      await work();
      return true;
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      return false;
    }
  }, []);

  const read = useCallback(() => attempt(async () => setSettings(await api.get())), [api, attempt]);

  useEffect(() => {
    void read();
  }, [read]);

  /** False when it was refused. Reads the settings again either way: an error does not tell what is stored. */
  async function change(work: () => Promise<void>, removes = false): Promise<boolean> {
    setBusy(true);
    setError(null);
    const ok = await attempt(work);
    // There is nothing left to read or to change.
    if (ok && removes) return true;
    await read();
    if (!ok) setRefused((n) => n + 1);
    setBusy(false);
    return ok;
  }

  return { settings, error, busy, refused, change, clearError: () => setError(null) };
}

interface CuSwitchProps {
  /** For a phone, not for this computer. */
  phone: boolean;
  on: boolean;
  disabled: boolean;
  onChange: (on: boolean) => void;
}

export function CuSwitch({ phone, on, disabled, onChange }: CuSwitchProps) {
  return (
    <label className="row">
      <input type="checkbox" role="switch" checked={on} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <strong>{phone ? 'Use this phone' : 'Switch on computer use'}</strong>
    </label>
  );
}

export interface CuSettingsProps {
  phone: boolean;
  settings: Settings;
  api: CuSettingsApi;
  state: CuState;
  /** A goal is under way: Rust refuses every change. */
  goalUnderWay: boolean;
  /** A change is under way. */
  busy: boolean;
  onChange: (work: () => Promise<void>) => Promise<boolean>;
  /** The switch was used, and may not be the same one any more. */
  onSwitched: () => void;
}

export function CuSettings({ phone, settings, api, state, goalUnderWay, busy, onChange, onSwitched }: CuSettingsProps) {
  const locked = goalUnderWay || busy;
  const save = (next: Partial<Settings>) => onChange(() => api.set({ ...settings, ...next }));
  const { planner, quick } = settings;

  return (
    <>
      {goalUnderWay ? (
        <p className="muted" role="status" style={{ margin: 0 }}>
          Stop the current task first. Then you can change the settings.
        </p>
      ) : null}

      <section className="card stack">
        <CuSwitch phone={phone} on={settings.enabled} disabled={locked} onChange={(enabled) => void save({ enabled }).then(onSwitched)} />
      </section>

      <section className="card stack">
        <div>
          <h2 style={{ margin: 0, fontSize: 15 }}>Models</h2>
          <p className="card-subtitle">All your devices share these.</p>
        </div>
        <Model title="Planning" model={planner} disabled={locked} onSave={(url) => save({ planner: { ...planner, url } })} />
        <ModelKey name={planner.key_env} api={api} disabled={locked} onChange={onChange} />
        <Model title="Quick decisions" model={quick} disabled={locked} onSave={(url) => save({ quick: { ...quick, url } })} />
        {quick.key_env === planner.key_env ? null : (
          <ModelKey name={quick.key_env} api={api} disabled={locked} onChange={onChange} />
        )}
      </section>

      <Apps
        state={state}
        ticked={settings.apps}
        disabled={locked}
        onTick={(name, on) => void save({ apps: on ? [...settings.apps, name] : settings.apps.filter((app) => app !== name) })}
      />
      <Limits settings={settings} disabled={locked} onSave={save} />
      <Logs phone={phone} api={api} permits={state.permits} disabled={locked} onChange={onChange} />
    </>
  );
}

interface ModelProps {
  title: string;
  model: ModelRef;
  disabled: boolean;
  onSave: (url: string) => Promise<boolean>;
}

function Model({ title, model, disabled, onSave }: ModelProps) {
  const accountId = accountIdOf(model.url);
  return (
    <>
      <div>
        <strong>{title}</strong>
        <div className="muted cu-text" style={{ fontSize: 12 }}>
          {model.model} at {model.url}
        </div>
      </div>
      {accountId === null ? null : (
        <AccountId stored={accountId} disabled={disabled} onSave={(id) => onSave(withAccountId(model.url, id))} />
      )}
    </>
  );
}

function AccountId({ stored, disabled, onSave }: { stored: string; disabled: boolean; onSave: (id: string) => Promise<boolean> }) {
  const [id, setId] = useState(stored);
  const [wrong, setWrong] = useState(false);

  async function handleSave(e: FormEvent) {
    e.preventDefault();
    const trimmed = id.trim();
    setWrong(!isAccountId(trimmed));
    if (isAccountId(trimmed) && (await onSave(trimmed))) setId(trimmed);
  }

  return (
    <form className="stack" style={{ gap: 4 }} onSubmit={(e) => void handleSave(e)}>
      <span>Cloudflare account ID</span>
      <div className="row">
        <input
          className="input"
          style={{ flex: 1 }}
          aria-label="Cloudflare account ID"
          spellCheck={false}
          value={id}
          disabled={disabled}
          onChange={(e) => setId(e.target.value)}
        />
        <button type="submit" className="btn" disabled={disabled}>
          Save account ID
        </button>
      </div>
      {stored ? null : <span className="muted">This model does not work without it. You find it in your Cloudflare dashboard.</span>}
      {wrong ? <span role="alert">The account ID has 32 characters: digits and the letters a to f.</span> : null}
    </form>
  );
}

interface ModelKeyProps {
  name: string;
  api: CuSettingsApi;
  disabled: boolean;
  onChange: CuSettingsProps['onChange'];
}

function ModelKey({ name, api, disabled, onChange }: ModelKeyProps) {
  const [saved, setSaved] = useState('');
  const [wrong, setWrong] = useState(false);

  const look = useCallback(
    () => api.hasKey(name).then((has) => setSaved(has ? 'Saved' : 'Not set'), () => setSaved('Could not check')),
    [api, name],
  );
  useEffect(() => {
    void look();
  }, [look]);

  async function handleSave(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    // Only the field holds the key, and only until it is sent.
    const field = e.currentTarget.elements.namedItem('key') as HTMLInputElement;
    const value = field.value.trim();
    setWrong(!isModelKey(value));
    if (!isModelKey(value)) return;
    field.value = '';
    await onChange(() => api.setKey(name, value));
    await look();
  }

  return (
    <form className="stack" style={{ gap: 4 }} aria-label={name} onSubmit={(e) => void handleSave(e)}>
      <div className="between">
        <span className="mono">{name}</span>
        <span className="muted">{saved}</span>
      </div>
      <div className="row">
        <input
          className="input"
          style={{ flex: 1 }}
          type="password"
          name="key"
          aria-label={`New value for ${name}`}
          autoComplete="off"
          disabled={disabled}
        />
        <button type="submit" className="btn" disabled={disabled}>
          Save key
        </button>
      </div>
      {wrong ? <span role="alert">A model key has 1 to 512 letters, digits and signs on one line.</span> : null}
    </form>
  );
}

interface AppsProps {
  state: CuState;
  ticked: string[];
  disabled: boolean;
  onTick: (name: string, on: boolean) => void;
}

function Apps({ state, ticked, disabled, onTick }: AppsProps) {
  const apps = offeredApps(state.apps, ticked);
  let missing = 'No apps to show.';
  if (state.appsAsked) missing = 'Looking for apps…';
  else if (state.status?.state !== 'ready') missing = 'The apps show here once the device is ready.';
  return (
    <section className="card stack" aria-label="Apps">
      <h2 style={{ margin: 0, fontSize: 15 }}>Apps the agent may use</h2>
      {state.apps.length > 0 ? null : (
        <p className="muted" style={{ margin: 0 }}>
          {missing}
        </p>
      )}
      <div className="stack" style={{ gap: 8, maxHeight: 280, overflowY: 'auto' }}>
        {apps.map((app) => (
          <label key={app.name} className="row">
            <input type="checkbox" checked={app.ticked} disabled={disabled} onChange={(e) => onTick(app.name, e.target.checked)} />
            <span className="cu-text">{app.name}</span>
            {app.commands ? <span className="muted">Can run commands: every step will ask you.</span> : null}
          </label>
        ))}
      </div>
    </section>
  );
}

interface LimitsProps {
  settings: Settings;
  disabled: boolean;
  onSave: (next: Partial<Settings>) => Promise<boolean>;
}

function Limits({ settings, disabled, onSave }: LimitsProps) {
  const [steps, setSteps] = useState(String(settings.max_steps));
  const [dollars, setDollars] = useState(String(settings.max_dollars));
  const [wrong, setWrong] = useState<string | null>(null);

  function handleSave(e: FormEvent) {
    e.preventDefault();
    if (!isMaxSteps(steps)) return setWrong('The limit for steps must be a whole number from 1.');
    if (!isMaxDollars(dollars)) return setWrong('The limit for dollars must be more than 0.');
    setWrong(null);
    void onSave({ max_steps: Number(steps), max_dollars: Number(dollars) });
  }

  return (
    <section className="card stack">
      <h2 style={{ margin: 0, fontSize: 15 }}>Limits</h2>
      <form className="row" style={{ alignItems: 'flex-end' }} onSubmit={handleSave}>
        <label className="stack" style={{ flex: 1, gap: 4 }}>
          <span>Most steps for each goal</span>
          <input
            className="input"
            aria-label="Most steps for each goal"
            inputMode="numeric"
            value={steps}
            disabled={disabled}
            onChange={(e) => setSteps(e.target.value)}
          />
        </label>
        <label className="stack" style={{ flex: 1, gap: 4 }}>
          <span>Most dollars for each goal</span>
          <input
            className="input"
            aria-label="Most dollars for each goal"
            inputMode="decimal"
            value={dollars}
            disabled={disabled}
            onChange={(e) => setDollars(e.target.value)}
          />
        </label>
        <button type="submit" className="btn" disabled={disabled}>
          Save limits
        </button>
      </form>
      {wrong ? <span role="alert">{wrong}</span> : null}
    </section>
  );
}

interface LogsProps {
  phone: boolean;
  api: CuSettingsApi;
  permits: CuState['permits'];
  disabled: boolean;
  onChange: CuSettingsProps['onChange'];
}

export function Logs({ phone, api, permits, disabled, onChange }: LogsProps) {
  const [folder, setFolder] = useState('');
  const [confirming, setConfirming] = useState(false);
  const [deleted, setDeleted] = useState(false);

  /** Only an empty list that was read says that there is nothing. */
  const noneAllowed = permits !== null && 'list' in permits && permits.list.length === 0;

  useEffect(() => {
    void api.runsFolder().then(setFolder, () => setFolder('The folder could not be read.'));
  }, [api]);

  async function handleDelete() {
    setConfirming(false);
    setDeleted(false);
    setDeleted(await onChange(() => api.deleteRuns()));
  }

  return (
    <section className="card stack">
      <h2 style={{ margin: 0, fontSize: 15 }}>Where logs are kept</h2>
      <p className="muted" style={{ margin: 0 }}>
        The logs of each goal and pictures of the screen stay in this folder until you delete them. What you always allowed
        stays until you remove it.
        {phone ? ' The shared folder, the media folders and their files are not deleted.' : null}
      </p>
      <code className="cu-text">{folder}</code>
      <div className="row">
        <button type="button" className="btn btn-danger" disabled={disabled} onClick={() => setConfirming(true)}>
          Delete logs and pictures
        </button>
        {deleted ? <span role="status">Logs and pictures were deleted.</span> : null}
      </div>

      {confirming ? (
        <div className="modal-backdrop">
          <div className="card stack modal-card" role="dialog" aria-label="Confirm deleting logs and pictures">
            <h2 style={{ margin: 0 }}>Delete logs and pictures?</h2>
            <p className="muted" style={{ margin: 0 }}>
              This deletes them for all goals. You can&apos;t get them back.
            </p>
            {noneAllowed ? null : (
              <p className="muted" style={{ margin: 0 }}>
                What you always allowed stays, and so does the list of its uses, with the texts that were saved or sent that way. To
                delete that too, remove everything under <strong>Allowed without asking</strong> first, then delete again.
              </p>
            )}
            <div className="row" style={{ justifyContent: 'flex-end' }}>
              <button type="button" className="btn" onClick={() => setConfirming(false)}>
                Cancel
              </button>
              <button type="button" className="btn btn-danger" onClick={() => void handleDelete()}>
                Delete
              </button>
            </div>
          </div>
        </div>
      ) : null}
    </section>
  );
}
