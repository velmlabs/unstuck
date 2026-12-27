import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { NOT_COPIED, type FilesState } from '../computer-use';
import type { CuStorage as Storage, CuStorageApi, MediaFolder, SharedFolder } from '../cu-devices';
import { ANSWER_AFTER_MS } from '../cu-question';
import { isMac } from '../platform';
import { mayMoveFocus } from '../window';

export interface CuStorageProps {
  /** Of the phone. */
  id: string;
  storage: Storage;
  api: CuStorageApi;
  files: FilesState | null;
  /** Rust refuses every change then, and while files are copied. */
  goalUnderWay: boolean;
  /** Another change of this phone is under way. */
  busy: boolean;
  /** Ends the goal, or a copy without one. */
  onStop: () => Promise<void>;
  /** Asks Rust for the devices again. */
  onChanged: () => Promise<void>;
}

/** What can get the focus, by its `data-focus`. An error is shown beside the one that caused it. */
type Control = 'share' | 'folder' | 'phone' | 'phone-name' | 'copy' | 'add' | 'question';

interface Action {
  on: Control;
  work: () => Promise<unknown>;
  /** What gets the focus when it is done, if not the control itself. */
  next?: Control;
  /** Only when it was not refused, and together with what is stored then. */
  done?: () => void;
  /** Nothing is stored, so there is nothing to read again. */
  onlyLooks?: boolean;
}

/** The folders of a phone: one that is copied both ways, and those that the agent may choose photos and videos from. */
export function CuStorage({ id, storage, api, files, goalUnderWay, busy, onStop, onChanged }: CuStorageProps) {
  const { shared, media } = storage;
  const [working, setWorking] = useState(false);
  const [error, setError] = useState<{ on: Control; text: string } | null>(null);
  /** The folder that is offered first was refused, so there has to be a way to another one. */
  const [refused, setRefused] = useState(false);
  /** The new name of the folder on the phone, while it is typed. */
  const [typed, setTyped] = useState<string | null>(null);
  /** The question before the first media folder is open. */
  const [asking, setAsking] = useState(false);
  /** The media folder that was looked at again. */
  const [checked, setChecked] = useState<string | null>(null);
  const root = useRef<HTMLElement>(null);
  const focus = useRef<Control | null>(null);
  const copiedAt = useRef(-Infinity);

  const isCopying = files?.state === 'copying';
  const isLocked = goalUnderWay || isCopying || busy || working;

  // A disabled control loses the focus, and some are gone afterwards.
  useEffect(() => {
    if (working || !focus.current) return;
    const find = (control: Control) => root.current?.querySelector<HTMLElement>(`[data-focus="${control}"]`);
    if (mayMoveFocus(root.current)) (find(focus.current) ?? find('add'))?.focus();
    focus.current = null;
  }, [working, typed, asking]);

  // A drive may be there again, or gone, since the folders were looked at.
  const endedAt = files && !isCopying ? files.at : null;
  useEffect(() => void onChanged(), [endedAt, onChanged]);

  async function run({ on, work, next = on, done, onlyLooks }: Action) {
    setWorking(true);
    setError(null);
    setChecked(null);
    focus.current = on;
    try {
      await work();
      if (!onlyLooks) await onChanged();
      focus.current = next;
      done?.();
    } catch (err) {
      if (!onlyLooks) await onChanged();
      setError({ on, text: textOf(err) });
      if (on === 'share') setRefused(true);
    }
    setWorking(false);
  }

  function copyNow() {
    copiedAt.current = performance.now();
    void run({ on: 'copy', work: () => api.copyNow(id), onlyLooks: true });
  }

  /** Stop takes the place of "Copy now", where a second click may still land. */
  async function stop() {
    if (performance.now() - copiedAt.current < ANSWER_AFTER_MS) return;
    setError(null);
    await onStop().catch((err) => setError({ on: 'copy', text: textOf(err) }));
  }

  const addMedia = () => run({ on: 'add', work: () => api.addMedia(id) });

  async function addOrAsk() {
    let agreed = false;
    await run({
      on: 'add',
      work: async () => void (agreed = await api.mediaConsent()),
      done: () => {
        setAsking(!agreed);
        if (!agreed) focus.current = 'question';
      },
      onlyLooks: true,
    });
    if (agreed) await addMedia();
  }

  function agree() {
    setAsking(false);
    void run({
      on: 'add',
      work: async () => {
        await api.giveMediaConsent();
        await api.addMedia(id);
      },
    });
  }

  function closeQuestion() {
    focus.current = 'add';
    setAsking(false);
  }

  function closeName() {
    focus.current = 'phone';
    setTyped(null);
  }

  function saveName(e: FormEvent) {
    e.preventDefault();
    void run({ on: 'phone-name', work: () => api.setPhoneFolder(id, typed!.trim()), next: 'phone', done: () => setTyped(null) });
  }

  const errorOf = (...controls: Control[]) => (error && controls.includes(error.on) ? <Refusal>{error.text}</Refusal> : null);
  const chooseShared = () => void run({ on: 'folder', work: () => api.chooseShared(id) });

  let reason = '';
  if (goalUnderWay) reason = 'Wait until the agent is done.';
  else if (isCopying) reason = 'Wait until the files are copied.';

  return (
    <section className="card stack storage" aria-label="Storage" ref={root}>
      <div className="between storage-head">
        <h2>Storage</h2>
        <span className="muted" role="status">
          {reason}
        </span>
      </div>
      <div className="storage-parts">
        <div className="storage-part" role="group" aria-label="Shared folder">
          <label className="row">
            <input
              type="checkbox"
              role="switch"
              data-focus="share"
              checked={shared?.on ?? false}
              disabled={isLocked}
              onChange={(e) => {
                const on = e.target.checked;
                void run({ on: 'share', work: () => api.share(id, on) });
              }}
            />
            <strong>Shared folder</strong>
          </label>
          {errorOf('share')}
          {shared ? (
            <>
              <div className="storage-row storage-place">
                <span className="muted">On this computer</span>
                <Path path={shared.here} />
                <CloudNote folder={shared} uploads />
                <div className="row">
                  <button
                    type="button"
                    className="btn btn-sm"
                    data-focus="folder"
                    aria-label="Change the folder on this computer"
                    disabled={isLocked}
                    onClick={chooseShared}
                  >
                    Change
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={isLocked}
                    onClick={() => void run({ on: 'folder', work: () => api.openShared(id), onlyLooks: true })}
                  >
                    {isMac() ? 'Show in Finder' : 'Open'}
                  </button>
                </div>
                {shared.problem ? <p className="storage-problem">{shared.problem}</p> : null}
                {errorOf('folder')}
              </div>
              {typed === null ? (
                <div className="storage-row storage-place">
                  <span className="muted">On the phone</span>
                  <Path path={shared.on_phone} />
                  <div className="row">
                    <button
                      type="button"
                      className="btn btn-sm"
                      data-focus="phone"
                      aria-label="Change the folder on the phone"
                      disabled={isLocked}
                      onClick={() => setTyped(shared.on_phone)}
                    >
                      Change
                    </button>
                  </div>
                </div>
              ) : (
                <form className="storage-row storage-place" onSubmit={saveName} onKeyDown={(e) => e.key === 'Escape' && closeName()}>
                  <span className="muted">On the phone</span>
                  <input
                    className="input"
                    aria-label="Folder on the phone"
                    data-focus="phone-name"
                    autoFocus
                    spellCheck={false}
                    value={typed}
                    disabled={isLocked}
                    onChange={(e) => setTyped(e.target.value)}
                  />
                  <div className="row">
                    <button type="button" className="btn btn-sm" disabled={working} onClick={closeName}>
                      Cancel
                    </button>
                    <button type="submit" className="btn btn-sm" disabled={isLocked || !typed.trim()}>
                      Save
                    </button>
                  </div>
                  {errorOf('phone-name')}
                </form>
              )}
            </>
          ) : (
            <p className="muted">Files go both ways between a folder on this computer and one on the phone.</p>
          )}
          {!shared && refused ? (
            <div>
              <button type="button" className="btn btn-sm" data-focus="folder" disabled={isLocked} onClick={chooseShared}>
                Choose another folder
              </button>
              {errorOf('folder')}
            </div>
          ) : null}
          {shared?.on ? (
            <div className="storage-row">
              <div className="storage-what">
                <span role="status">{files ? copyText(files, shared) : ''}</span>
                {files?.kept_both ? <span>{count(files.kept_both)} had changed on both sides. Both versions were kept.</span> : null}
              </div>
              <div className="row">
                <button
                  type="button"
                  className="btn btn-sm"
                  data-focus="copy"
                  disabled={!isCopying && isLocked}
                  onClick={isCopying ? () => void stop() : copyNow}
                >
                  {isCopying ? 'Stop' : 'Copy now'}
                </button>
              </div>
              {files?.skipped.length ? <Skipped key={files.at} files={files.skipped} /> : null}
              {errorOf('copy')}
            </div>
          ) : null}
          <p className="muted storage-about">
            Files are copied before and after each goal. Nothing is deleted. Up to 500 MB each.
            <br />
            Every app on the phone that may read its storage can read these files.
          </p>
        </div>

        <div className="storage-part" role="group" aria-label="Media folders">
          <strong>Media folders</strong>
          {media.length ? (
            <ul className="storage-list">
              {media.map((at, index) => (
                <li key={at.folder} className="storage-row">
                  <div className="storage-what">
                    <Path path={at.folder} />
                    <CloudNote folder={at} />
                  </div>
                  <div className="row">
                    {at.problem ? (
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled={isLocked}
                        onClick={() => void run({ on: 'add', work: () => api.checkAgain(id), done: () => setChecked(at.folder) })}
                      >
                        Check again
                      </button>
                    ) : null}
                    <button
                      type="button"
                      className="btn btn-sm"
                      aria-label={`Remove ${at.folder}`}
                      disabled={isLocked}
                      onClick={() => void run({ on: 'add', work: () => api.removeMedia(id, index, at.folder) })}
                    >
                      Remove
                    </button>
                  </div>
                  {at.problem ? <p className="storage-problem">{at.problem}</p> : null}
                </li>
              ))}
            </ul>
          ) : null}
          {asking ? (
            <div
              className="storage-question"
              role="group"
              aria-label="Before you choose a folder"
              data-focus="question"
              tabIndex={-1}
              onKeyDown={(e) => e.key === 'Escape' && closeQuestion()}
            >
              <p>
                The agent may choose photos and videos from this folder. Small versions of the newest 100 go to your AI model. Your
                files are only read.
              </p>
              <div className="row">
                <button type="button" className="btn btn-sm" onClick={closeQuestion}>
                  Cancel
                </button>
                <button type="button" className="btn btn-primary btn-sm" disabled={isLocked} onClick={agree}>
                  Agree and choose
                </button>
              </div>
            </div>
          ) : (
            <div className="row">
              <button type="button" className="btn btn-sm" data-focus="add" disabled={isLocked} onClick={() => void addOrAsk()}>
                Add folder
              </button>
              <span className="muted" role="status">
                {checkedText(checked, media)}
              </span>
            </div>
          )}
          {errorOf('add')}
          {asking ? null : (
            <p className="muted storage-about">
              The agent may choose photos and videos from here. Small versions of the newest 100 go to your AI model. Your files are
              only read.
            </p>
          )}
        </div>
      </div>
    </section>
  );
}

const textOf = (err: unknown) => (err instanceof Error ? err.message : String(err));

function Refusal({ children }: { children: ReactNode }) {
  return (
    <p className="error-banner cu-text storage-error" role="alert">
      {children}
    </p>
  );
}

/** So many characters of a path are always shown at its end, unless its last name is shorter. */
const PATH_END = 20;

/** On one line, cut in the middle where there is no room. */
function Path({ path }: { path: string }) {
  const letters = [...path];
  const lastName = letters.length - Math.max(letters.lastIndexOf('/'), letters.lastIndexOf('\\'));
  const end = letters.length - Math.min(lastName, PATH_END);
  return (
    <span className="storage-path" title={path}>
      <span>{letters.slice(0, end).join('')}</span>
      <span>{letters.slice(end).join('')}</span>
    </span>
  );
}

function CloudNote({ folder: { cloud, cloud_maybe }, uploads = false }: { folder: SharedFolder | MediaFolder; uploads?: boolean }) {
  if (!cloud) return null;
  return (
    <span className="storage-note">
      {cloud_maybe ? 'May be in' : 'In'} {cloud}
      {uploads ? ': what arrives here is uploaded there too.' : '.'}
    </span>
  );
}

const count = (n: number) => `${n} ${n === 1 ? 'file' : 'files'}`;

/** With the day when it was not today. */
function when(at: number): string {
  const date = new Date(at);
  const time = date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  if (date.toDateString() === new Date().toDateString()) return time;
  return `${date.toLocaleDateString([], { day: 'numeric', month: 'short' })}, ${time}`;
}

function copyText({ state, at, to_phone: to, from_phone: from, detail }: FilesState, { problem }: SharedFolder): string {
  if (state === 'copying') return 'Copying files…';
  // The problem is shown beside the folder already.
  if (state === 'failed') return detail === problem ? NOT_COPIED : `${NOT_COPIED} ${detail}`;
  let what = 'nothing was new';
  if (to && from) what = `${count(to)} to the phone, ${from} from it`;
  else if (to) what = `${count(to)} to the phone`;
  else if (from) what = `${count(from)} from the phone`;
  return `Last copied ${when(at)}: ${what}`;
}

function checkedText(checked: string | null, media: MediaFolder[]): string {
  const folder = media.find((at) => at.folder === checked);
  if (!folder) return '';
  return folder.problem ? 'Checked again. The folder still cannot be used.' : 'The folder can be used now.';
}

function Skipped({ files }: { files: string[] }) {
  const [isOpen, setIsOpen] = useState(false);
  // Rust names 100 and counts the others.
  const more = files.length > 100 ? /^and (\d+) more$/.exec(files.at(-1)!) : null;
  const n = more ? files.length - 1 + Number(more[1]) : files.length;
  return (
    <div className="storage-skipped">
      <div className="row">
        <span>
          {count(n)} {n === 1 ? 'was' : 'were'} left out.
        </span>
        <button type="button" className="btn btn-sm" aria-expanded={isOpen} aria-label={isOpen ? 'Hide the files that were left out' : 'Show the files that were left out'} onClick={() => setIsOpen(!isOpen)}>
          {isOpen ? 'Hide' : 'Show'}
        </button>
      </div>
      {isOpen ? (
        <ul tabIndex={0} aria-label="Files that were left out">
          {files.map((file, i) => (
            <li key={i} className="cu-text">
              {file}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
