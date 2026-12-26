import { useEffect, useRef, useState, type FormEvent } from 'react';
import { isNameTaken, NAME_TAKEN, suggestName, type CuDevice, type CuDevicesApi, type FoundPhone } from '../cu-devices';
import { isMac } from '../platform';
import { useWindowSeen } from '../window';

export interface AddPhoneProps {
  devices: CuDevice[];
  api: CuDevicesApi;
  onOpenLink: (url: string) => void;
  onClose: () => void;
  /** The list of devices has changed. */
  onChanged: () => Promise<void>;
  /** Not when the person has left this page in the meantime, or is typing the name of another phone here. */
  onAdded: (id: string) => void;
}

const LOOK_AGAIN_MS = 2000;
const ADB_PAGE = 'https://developer.android.com/tools/releases/platform-tools';

/** Where Rust looks for adb (`usual_sdk` in adb.rs). */
function sdkFolder(): string {
  if (isMac()) return '~/Library/Android/sdk';
  return navigator.userAgent.includes('Windows') ? '%LOCALAPPDATA%\\Android\\Sdk' : '~/Android/Sdk';
}

const textOf = (err: unknown) => (err instanceof Error ? err.message : String(err));

export function AddPhone({ devices, api, onOpenLink, onClose, onChanged, onAdded }: AddPhoneProps) {
  const seen = useWindowSeen();
  const isOpen = useRef(false);
  const [found, setFound] = useState<Awaited<ReturnType<CuDevicesApi['findPhones']>> | null>(null);
  const [findError, setFindError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** Null until it is known. */
  const [agreed, setAgreed] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  /** What was typed, by serial. */
  const [names, setNames] = useState<Record<string, string>>({});
  const taken = devices.map((d) => d.name);

  useEffect(() => {
    api.phoneConsent().then(setAgreed, (err) => setError(textOf(err)));
  }, [api]);

  useEffect(() => {
    isOpen.current = true;
    return () => void (isOpen.current = false);
  }, []);

  useEffect(() => {
    if (!seen) return;
    let left = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    async function look() {
      const next = await api.findPhones().catch(textOf);
      if (left) return;
      if (typeof next === 'string') {
        setFindError(next);
      } else {
        setFound(next);
        setFindError(null);
      }
      // After the answer, which can take 5 seconds.
      timer = setTimeout(() => void look(), LOOK_AGAIN_MS);
    }
    void look();
    return () => {
      left = true;
      clearTimeout(timer);
    };
  }, [api, seen]);

  async function attempt(work: () => Promise<void>) {
    setError(null);
    setBusy(true);
    await work().catch((err) => setError(textOf(err)));
    setBusy(false);
  }

  const agree = () =>
    attempt(async () => {
      await api.givePhoneConsent();
      setAgreed(true);
    });

  const add: FoundProps['onAdd'] = (serial, name, form) =>
    attempt(async () => {
      const id = await api.addPhone(serial, name);
      await onChanged();
      const active = document.activeElement;
      const inAnother = active instanceof HTMLInputElement && active.form !== null && active.form !== form;
      if (isOpen.current && !inAnother) onAdded(id);
    });

  const shownError = error ?? findError;
  return (
    <section className="card stack" aria-labelledby="add-phone-title">
      <div className="between">
        <h2 id="add-phone-title" className="device-title">
          Add a phone
        </h2>
        <button type="button" className="btn btn-sm" onClick={onClose}>
          Cancel
        </button>
      </div>
      <ol className="setup-list">
        <li>
          On the phone, open Settings › About phone and tap “Build number” seven times. Then open Developer options and turn on USB
          debugging.
        </li>
        <li>Connect the phone to this computer by cable.</li>
        <li>Tap “Allow” on the phone.</li>
      </ol>
      <p className="muted" style={{ margin: 0 }}>
        An Android emulator that runs on this computer shows here too.
      </p>
      <strong>
        Text and pictures of the phone&apos;s screen, and sound it plays when the agent listens, are sent to the model services
        shown in Settings: Cloudflare and TypeSafe by default.
      </strong>
      {agreed === false ? (
        <label className="row">
          <input type="checkbox" checked={false} disabled={busy} onChange={() => void agree()} />I agree
        </label>
      ) : null}
      {shownError ? (
        <div className="error-banner" role="alert">
          {shownError}
        </div>
      ) : null}

      {found?.adb === false ? (
        <div className="found-phone">
          <strong>Unstuck needs a small program from Google, called adb, to reach a phone.</strong>
          <span>
            Download “SDK Platform-Tools” from <span className="mono cu-text">{ADB_PAGE}</span>, unpack it, and put the folder
            “platform-tools” in <span className="mono cu-text">{sdkFolder()}</span>. This page then finds it by itself.
          </span>
          <div>
            <button type="button" className="btn" onClick={() => onOpenLink(ADB_PAGE)}>
              Open the page
            </button>
          </div>
        </div>
      ) : (
        <>
          <h3 className="card-title">Phones found</h3>
          {found?.phones.length ? null : (
            <p className="muted" role="status" style={{ margin: 0 }}>
              {found ? 'No phone found yet. This list updates by itself.' : 'Looking for phones…'}
            </p>
          )}
          {found?.phones.map((phone, i) => {
            const key = phone.added ? `added-${i}` : phone.serial;
            return (
              <Found
                key={key}
                phone={phone}
                name={names[key] ?? suggestName(phone.model, taken)}
                taken={taken}
                disabled={!agreed || busy}
                onName={(name) => setNames((before) => ({ ...before, [key]: name }))}
                onAdd={add}
              />
            );
          })}
        </>
      )}
    </section>
  );
}

export const NO_PHONES = "This version of Unstuck can't use phones yet.";

/** In place of the steps, which would lead nowhere. */
export function NoPhones({ onClose }: { onClose: () => void }) {
  return (
    <section className="card stack" aria-labelledby="add-phone-title">
      <div className="between">
        <h2 id="add-phone-title" className="device-title">
          Add a phone
        </h2>
        <button type="button" className="btn btn-sm" onClick={onClose}>
          Cancel
        </button>
      </div>
      <span>{NO_PHONES}</span>
    </section>
  );
}

interface FoundProps {
  phone: FoundPhone;
  name: string;
  taken: string[];
  disabled: boolean;
  onName: (name: string) => void;
  onAdd: (serial: string, name: string, form: HTMLFormElement) => Promise<void>;
}

const NEEDS: Record<FoundPhone['state'], string> = {
  ready: 'Ready to add',
  unauthorized: 'Tap Allow on the phone.',
  offline: 'Not ready. Unplug it and connect it again.',
};

function Found({ phone, name, taken, disabled, onName, onAdd }: FoundProps) {
  const isTaken = isNameTaken(name, taken);

  function handleAdd(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    if (!phone.added) void onAdd(phone.serial, name.trim(), e.currentTarget);
  }

  return (
    <div className="found-phone">
      <div className="between">
        <strong className="cu-text">{phone.model}</strong>
        <span className="muted">{phone.added ? 'Added already' : NEEDS[phone.state]}</span>
      </div>
      {!phone.added && phone.state === 'ready' ? (
        <form className="between" onSubmit={handleAdd}>
          <input
            className="input"
            style={{ flex: 1, minWidth: 0 }}
            aria-label={`Name for ${phone.model}`}
            maxLength={64}
            value={name}
            onChange={(e) => onName(e.target.value)}
          />
          <button type="submit" className="btn btn-primary" disabled={disabled || isTaken || !name.trim()}>
            Add
          </button>
        </form>
      ) : null}
      {isTaken && !phone.added && phone.state === 'ready' ? <span role="alert">{NAME_TAKEN}</span> : null}
    </div>
  );
}
