import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type FormEvent, type ReactNode } from 'react';
import { notCopied, type FilesState } from '../computer-use';
import type { CuStorage as Storage, CuStorageApi, MediaFolder, SharedFolder } from '../cu-devices';
import { Running, timeOf } from '../components/Running';
import { ANSWER_AFTER_MS } from '../cu-question';
import { isMac } from '../platform';
import { storageStore, type StoragePart } from '../storage-work';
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

/** Rust says these while something is under way. */
const BUSY = 'Wait until the agent is done.';
const COPYING = 'Wait until the files are copied.';

/** Before a copy Rust looks at the folders, which can take this long when a disk does not answer. */
const NO_WORD_MS = 20_000;

interface Action {
  /** An error is shown beside it. */
  on: StoragePart;
  work: () => Promise<unknown>;
  /** What gets the focus afterwards, by its `data-focus`: the first of them that is there and can have it. */
  focus: string[];
  /** The same when it was refused. */
  refusedFocus?: string[];
  /** Only when it was not refused, and together with what is stored then. */
  done?: () => void;
  /** Nothing is stored, so there is nothing to read again. */
  onlyLooks?: boolean;
}

/** The guides say it in the same words. When more is sent, `MEDIA_CONSENT_VERSION` has to be one more. */
const MEDIA_TEXT =
  'The agent may choose photos and videos from your media folders. When a goal needs one, small versions of the newest 100, with their names and dates, are sent to Cloudflare. So are larger versions of those that could fit, and of a video several moments. The name, the date and a description of what is chosen are sent to Cloudflare and TypeSafe. Your files are only read. Cloudflare and TypeSafe are the model services by default; Settings shows yours.';

/** The folders of a phone: one that is copied both ways, and those that the agent may choose photos and videos from. */
export function CuStorage({ id, storage, api, files, goalUnderWay, busy, onStop, onChanged }: CuStorageProps) {
  const { shared, media } = storage;
  const store = storageStore(api, id);
  const { working, error, refused, checked, asked } = useSyncExternalStore(store.subscribe, store.get);
  /** The new name of the folder on the phone, while it is typed. */
  const [typed, setTyped] = useState<string | null>(null);
  /** The question before the first media folder is open. */
  const [asking, setAsking] = useState(false);
  const root = useRef<HTMLElement>(null);
  const focus = useRef<string[]>([]);
  const copiedAt = useRef(-Infinity);
  /** When "Copy now" took the place of Stop, or Stop was pressed. */
  const stoppedAt = useRef(-Infinity);

  const isCopying = files?.state === 'copying';
  const isAsked = asked !== null && asked.before === files;
  const isLocked = goalUnderWay || isCopying || isAsked || busy || working;

  // A disabled control loses the focus, and some are gone afterwards.
  useEffect(() => {
    if (working || !focus.current.length) return;
    const all = [...root.current!.querySelectorAll<HTMLElement>('[data-focus]')];
    const wanted = [...focus.current, 'add'].map((name) => all.find((el) => el.dataset.focus === name && !el.matches(':disabled')));
    if (mayMoveFocus(root.current)) wanted.find(Boolean)?.focus();
    focus.current = [];
  }, [working, typed, asking]);

  // A drive may be there again, or gone, since the folders were looked at.
  const endedAt = files && !isCopying ? files.at : null;
  useEffect(() => {
    store.refresh = onChanged;
    return () => void (store.refresh = null);
  }, [store, onChanged]);
  useEffect(() => void onChanged(), [endedAt, onChanged]);

  // What had to be waited for is over.
  const isFree = !goalUnderWay && !isCopying;
  useEffect(() => {
    const text = store.get().error?.text;
    if (isFree && (text === BUSY || text === COPYING)) store.set({ error: null });
  }, [store, isFree, endedAt]);

  useLayoutEffect(() => {
    if (!isCopying) return;
    return () => {
      stoppedAt.current = performance.now();
      if (store.get().error?.on === 'copy') store.set({ error: null });
    };
  }, [store, isCopying]);

  // An error that was read does not come back with the page.
  useEffect(
    () => () => {
      if (!store.get().working) store.set({ error: null, checked: null });
    },
    [store],
  );

  useEffect(() => {
    if (!isAsked) return;
    const timer = setTimeout(() => store.set({ asked: null }), NO_WORD_MS);
    return () => clearTimeout(timer);
  }, [store, isAsked, asked]);

  async function run({ on, work, focus: next, refusedFocus = next, done, onlyLooks }: Action) {
    store.set({ working: true, error: null, checked: null });
    let error: string | null = null;
    try {
      await work();
    } catch (err) {
      error = textOf(err);
    }
    if (!onlyLooks) await store.refresh?.();
    focus.current = error === null ? next : refusedFocus;
    if (error === null) done?.();
    else store.set({ error: { on, text: error }, ...(on === 'share' && { refused: true }) });
    store.set({ working: false });
  }

  function copyNow() {
    // The second click of a double click on Stop.
    if (performance.now() - stoppedAt.current < ANSWER_AFTER_MS) return;
    copiedAt.current = performance.now();
    store.set({ asked: { before: files } });
    const work = () =>
      api.copyNow(id).catch((err) => {
        store.set({ asked: null });
        throw err;
      });
    void run({ on: 'copy', work, focus: ['copy'], onlyLooks: true });
  }

  /** Stop takes the place of "Copy now", where a second click may still land. */
  async function stop() {
    if (performance.now() - copiedAt.current < ANSWER_AFTER_MS) return;
    stoppedAt.current = performance.now();
    store.set({ error: null });
    await onStop().catch((err) => store.set({ error: { on: 'copy', text: textOf(err) } }));
  }

  const addMedia = () => run({ on: 'add', work: () => api.addMedia(id), focus: ['add'] });

  async function addOrAsk() {
    let agreed = false;
    await run({
      on: 'add',
      work: async () => void (agreed = await api.mediaConsent()),
      focus: ['question'],
      done: () => setAsking(!agreed),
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
      focus: ['add'],
    });
  }

  function closeQuestion() {
    focus.current = ['add'];
    setAsking(false);
  }

  function closeName() {
    focus.current = ['phone'];
    setTyped(null);
  }

  function saveName(e: FormEvent) {
    e.preventDefault();
    void run({
      on: 'phone-name',
      work: () => api.setPhoneFolder(id, typed!.trim()),
      focus: ['phone'],
      refusedFocus: ['phone-name'],
      done: () => setTyped(null),
    });
  }

  const checkAgain = (folder: string) =>
    run({
      on: { media: folder },
      work: () => api.checkAgain(id),
      focus: [`check ${folder}`, `remove ${folder}`],
      done: () => store.set({ checked: folder }),
    });

  function removeMedia(index: number) {
    const near = [media[index], media[index + 1], media[index - 1]].flatMap((at) => (at ? [`remove ${at.folder}`] : []));
    const { folder } = media[index]!;
    void run({ on: { media: folder }, work: () => api.removeMedia(id, index, folder), focus: near });
  }

  /** A folder that is not in the list any more has no other place than that of the list. */
  const isListed = (part: StoragePart) => typeof part === 'object' && media.some((at) => at.folder === part.media);
  const errorOf = (part: string) => {
    if (!error) return null;
    const on = typeof error.on === 'string' ? error.on : isListed(error.on) ? `media ${error.on.media}` : 'add';
    return on === part ? <Refusal>{error.text}</Refusal> : null;
  };
  const chooseShared = () => void run({ on: 'folder', work: () => api.chooseShared(id), focus: ['folder'] });

  let reason = '';
  if (goalUnderWay) reason = BUSY;
  else if (isCopying) reason = COPYING;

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
                void run({ on: 'share', work: () => api.share(id, on), focus: ['share'] });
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
                    data-focus="open"
                    disabled={isLocked}
                    onClick={() => void run({ on: 'folder', work: () => api.openShared(id), focus: ['open'], onlyLooks: true })}
                  >
                    {isMac() ? 'Show in Finder' : 'Open'}
                  </button>
                </div>
                {shared.problem ? <p className="storage-problem cu-text">{shared.problem}</p> : null}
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
                <span className="cu-text" role="status">
                  {isAsked ? 'Looking at the folders…' : files ? copyText(files, shared) : ''}
                </span>
                {isCopying ? <Running since={files.at} /> : null}
                {files?.kept_both ? <span>{count(files.kept_both)} {files.kept_both === 1 ? 'was' : 'were'} different on each side. Both versions were kept.</span> : null}
                {files?.may_return ? <span>Files you deleted on one side may come back once.</span> : null}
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
                    <span className="storage-note" role="status">
                      {checked === at.folder ? checkedText(at) : ''}
                    </span>
                  </div>
                  <div className="row">
                    {at.problem ? (
                      <button
                        type="button"
                        className="btn btn-sm"
                        data-focus={`check ${at.folder}`}
                        aria-label={`Check again: ${at.folder}`}
                        disabled={isLocked}
                        onClick={() => void checkAgain(at.folder)}
                      >
                        Check again
                      </button>
                    ) : null}
                    <button
                      type="button"
                      className="btn btn-sm"
                      data-focus={`remove ${at.folder}`}
                      aria-label={`Remove ${at.folder}`}
                      disabled={isLocked}
                      onClick={() => removeMedia(index)}
                    >
                      Remove
                    </button>
                  </div>
                  {at.problem ? <p className="storage-problem cu-text">{at.problem}</p> : null}
                  {errorOf(`media ${at.folder}`)}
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
              <p>{MEDIA_TEXT}</p>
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
            <div>
              <button type="button" className="btn btn-sm" data-focus="add" disabled={isLocked} onClick={() => void addOrAsk()}>
                Add folder
              </button>
            </div>
          )}
          {errorOf('add')}
          {asking ? null : (
            <p className="muted storage-about">{MEDIA_TEXT}</p>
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
  const time = timeOf(at);
  if (date.toDateString() === new Date().toDateString()) return time;
  return `${date.toLocaleDateString([], { day: 'numeric', month: 'short' })}, ${time}`;
}

function copyText({ state, at, to_phone: to, from_phone: from, kept_both: both, skipped, detail }: FilesState, { problem }: SharedFolder): string {
  if (state === 'copying') return `Copying files since ${timeOf(at)}…`;
  // The problem is shown beside the folder already.
  if (state === 'failed') return notCopied(detail === problem ? '' : detail);
  let what = skipped.length > 0 ? 'no file was copied' : 'nothing was new';
  if (to && from) what = `${count(to)} to the phone, ${from} from it`;
  else if (to) what = `${count(to)} to the phone`;
  else if (from) what = `${count(from)} from the phone`;
  // It has a line of its own.
  else if (both) return `Last copied ${when(at)}`;
  return `Last copied ${when(at)}: ${what}`;
}

const checkedText = ({ problem }: MediaFolder) =>
  problem ? 'Checked again. The folder still cannot be used.' : 'The folder can be used now.';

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
