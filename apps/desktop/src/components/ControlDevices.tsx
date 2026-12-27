import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import type { ControlDevice, ControlDevicesApi, OnlyKeyed } from '../control-devices';

export interface ControlDevicesProps {
  devices: ControlDevicesApi;
  onCopy: (text: string) => Promise<void> | void;
  /** The device is out: whatever else names it can go too. */
  onRemoved: (id: string) => void;
}

const KINDS = { phone: 'Phone', agent: 'Agent' };

const textOf = (err: unknown) => (err instanceof Error ? err.message : String(err));

/** The devices with a key, on this computer only: the same with or without an account. */
export function ControlDevices({ devices, onCopy, onRemoved }: ControlDevicesProps) {
  const [list, setList] = useState<ControlDevice[] | null>(null);
  const [listError, setListError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [name, setName] = useState('');
  const [busy, setBusy] = useState(false);
  /** Holds a key: only here, and gone with this component. */
  const [newLine, setNewLine] = useState<string | null>(null);
  const [removing, setRemoving] = useState<ControlDevice | null>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const removeButton = useRef<HTMLButtonElement | null>(null);

  const newest = useRef(0);
  const refresh = useCallback(async () => {
    const mine = ++newest.current;
    try {
      const next = await devices.list();
      if (mine !== newest.current) return;
      setList(next);
      setListError(null);
    } catch (err) {
      if (mine === newest.current) setListError(textOf(err));
    }
  }, [devices]);

  // Listen first, so nothing between the two is missed.
  useEffect(() => {
    let left = false;
    let off: (() => void) | undefined;
    void devices
      .onChange(() => void refresh())
      .then((stop) => {
        if (left) stop();
        else off = stop;
      })
      .catch(() => undefined)
      .then(refresh);
    return () => {
      left = true;
      off?.();
    };
  }, [devices, refresh]);

  const hadLine = useRef(false);
  useEffect(() => {
    if (hadLine.current && newLine === null) nameInput.current?.focus();
    hadLine.current = newLine !== null;
  }, [newLine]);

  async function handleAdd(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      const { line } = await devices.addAgent(name.trim());
      setNewLine(line);
      setName('');
    } catch (err) {
      setError(textOf(err));
    } finally {
      setBusy(false);
    }
    await refresh();
  }

  async function handleRemove({ id }: ControlDevice) {
    setError(null);
    setBusy(true);
    await devices.remove(id).catch((err) => setError(textOf(err)));
    onRemoved(id);
    await refresh();
    setBusy(false);
    setRemoving(null);
    title.current?.focus();
  }

  function keep() {
    if (busy) return;
    setRemoving(null);
    removeButton.current?.focus();
  }

  const shownError = error ?? listError;
  return (
    <section className="card stack" aria-labelledby="control-devices-title">
      <div>
        <h2 id="control-devices-title" ref={title} tabIndex={-1} className="card-title" style={{ outline: 'none' }}>
          Who may control this computer
        </h2>
        <p className="card-subtitle">The cloud passes these connections along but cannot read or change them.</p>
      </div>

      {shownError ? (
        <div className="error-banner" role="alert">
          {shownError}
        </div>
      ) : null}

      {newLine !== null ? (
        <NewLine line={newLine} onCopy={onCopy} onDone={() => setNewLine(null)} />
      ) : (
        <form className="row" onSubmit={(e) => void handleAdd(e)}>
          <input
            ref={nameInput}
            className="input"
            aria-label="Name of the agent"
            placeholder="Name (e.g. Posting agent)"
            maxLength={64}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <button type="submit" className="btn btn-primary" disabled={busy || !name.trim()}>
            Add an agent
          </button>
        </form>
      )}

      {list?.length === 0 ? (
        <p className="muted" style={{ margin: 0 }}>
          No device has a key yet.
        </p>
      ) : null}
      {list?.length ? (
        <table className="table">
          <thead>
            <tr>
              <th>Device</th>
              <th>Type</th>
              <th>Four words</th>
              <th>Last used</th>
              <th>Actions</th>
            </tr>
          </thead>
          <tbody>
            {list.map((device) => (
              <tr key={device.id}>
                <td className="cu-text">{device.name}</td>
                <td>{device.kind ? KINDS[device.kind] : 'Unknown'}</td>
                <td>{device.words ?? <span className="muted">Not accepted now: its key could not be read.</span>}</td>
                <td>
                  {device.connected ? (
                    <span className="badge badge-agent">Connected now</span>
                  ) : device.lastUsedAt === null ? (
                    'Never'
                  ) : (
                    new Date(device.lastUsedAt).toLocaleString()
                  )}
                </td>
                <td>
                  <button
                    type="button"
                    className="btn btn-danger"
                    aria-label={`Remove ${device.name}`}
                    onClick={(e) => {
                      removeButton.current = e.currentTarget;
                      setRemoving(device);
                    }}
                  >
                    Remove
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : null}

      <p className="muted" style={{ margin: 0 }}>
        If you lose a device, remove it here. Removing it in the web dashboard is not enough.
      </p>
      <OnlyKeyedSwitch devices={devices} />

      {removing ? (
        <div className="modal-backdrop" onKeyDown={(e) => (e.key === 'Escape' ? keep() : undefined)}>
          <div className="card stack modal-card" role="dialog" aria-modal="true" aria-labelledby="control-remove-title">
            <h2 id="control-remove-title" className="cu-text" style={{ margin: 0 }}>
              Remove {removing.name}?
            </h2>
            <p className="muted" style={{ margin: 0 }}>
              It can no longer control this computer, and an open connection ends at once. What you always allowed it is
              forgotten.
            </p>
            <div className="row" style={{ justifyContent: 'flex-end' }}>
              <button type="button" className="btn" autoFocus onClick={keep}>
                Cancel
              </button>
              <button type="button" className="btn btn-danger" disabled={busy} onClick={() => void handleRemove(removing)}>
                Confirm remove
              </button>
            </div>
          </div>
        </div>
      ) : null}
    </section>
  );
}

function NewLine({ line, onCopy, onDone }: { line: string; onCopy: ControlDevicesProps['onCopy']; onDone: () => void }) {
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const title = useRef<HTMLHeadingElement>(null);
  useEffect(() => title.current?.focus(), []);

  async function handleCopy() {
    setError(null);
    try {
      await onCopy(line);
      setCopied(true);
    } catch (err) {
      setError(textOf(err));
    }
  }

  return (
    <div className="stack" role="group" aria-labelledby="control-line-title">
      <h3 id="control-line-title" ref={title} tabIndex={-1} style={{ margin: 0, fontSize: 'inherit', outline: 'none' }}>
        Copy this line now. It is shown only once.
      </h3>
      {error ? (
        <div className="error-banner" role="alert">
          {error}
        </div>
      ) : null}
      <div className="between">
        <pre className="code-block" style={{ flex: 1 }}>
          {line}
        </pre>
        <button type="button" className="btn" onClick={() => void handleCopy()}>
          {copied ? 'Copied' : 'Copy'}
        </button>
      </div>
      <div className="between">
        <span className="muted">
          Set it as <span className="mono">UNSTUCK_DEVICE_KEY</span> where your agent runs.
        </span>
        <button type="button" className="btn btn-primary" onClick={onDone}>
          Done
        </button>
      </div>
    </div>
  );
}

/** Shows what Rust enforces, also after a change that could not be saved. */
export function OnlyKeyedSwitch({ devices }: { devices: ControlDevicesApi }) {
  const [state, setState] = useState<OnlyKeyed | null>(null);
  const [error, setError] = useState<string | null>(null);

  const read = useCallback(async () => {
    try {
      setState(await devices.onlyKeyed());
    } catch (err) {
      setState(null);
      setError(textOf(err));
    }
  }, [devices]);

  useEffect(() => void read(), [read]);

  async function change(next: boolean) {
    setError(null);
    setState({ on: next, afterDamage: false });
    await devices.setOnlyKeyed(next).catch((err) => setError(textOf(err)));
    await read();
  }

  return (
    <>
      <label className="row">
        <input type="checkbox" checked={state?.on === true} disabled={state === null} onChange={(e) => void change(e.target.checked)} />
        <span>Only accept agents with a device key</span>
      </label>
      {state?.afterDamage ? (
        <p className="muted" style={{ margin: 0 }}>
          Turned on because the settings file was damaged. Your other settings are back to their defaults.
        </p>
      ) : null}
      {error ? (
        <div className="error-banner" role="alert">
          {error}
        </div>
      ) : null}
    </>
  );
}
