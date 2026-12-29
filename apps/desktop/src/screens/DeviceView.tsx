import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore, type FormEvent, type KeyboardEvent, type ReactNode } from 'react';
import { Agree, WhatIsSent } from '../components/Consent';
import { LivePicture, type LiveBadge } from '../components/LivePicture';
import { Running, timeOf } from '../components/Running';
import { StartedBy } from '../components/StartedBy';
import { startedBy, type CuBridge, type CuState } from '../computer-use';
import { changeDevice, deviceLabel, isNameTaken, NAME_TAKEN, phoneSettingsApi, type CuDevice, type CuDevicesApi } from '../cu-devices';
import type { CuSettingsApi } from '../cu-settings';
import { ANSWER_AFTER_MS, HIDDEN_TEXTS, inOurWords, isAboutHiddenTexts } from '../cu-question';
import { usePhoneLost } from '../phone-lost';
import { isMac } from '../platform';
import { mayMoveFocus, useWindowSeen } from '../window';
import { CuSettings, CuSwitch, Logs, useCuSettings, type CuSettingsProps } from './CuSettings';
import { CuStorage } from './CuStorage';
import { NO_PHONES } from './AddPhone';
import { Permits } from './Permits';
import { DeviceBadge } from './LiveDevices';

export interface DeviceViewProps {
  device: CuDevice;
  otherNames: string[];
  bridge: CuBridge;
  /** Of this computer, with the models that all devices share. */
  settingsApi: CuSettingsApi;
  devicesApi: CuDevicesApi;
  /** Shows the window of the open question again. */
  onShowQuestion: (question: NonNullable<CuState['question']>) => void;
  /** Something about the device may have changed. */
  onChanged: () => Promise<void>;
  onRemoved: () => void;
  /** The goals that are being typed, by device. */
  drafts: Map<string, string>;
}

/** Kept while Unstuck is open. */
const SHOW_PICTURE = 'cu-show-picture';

/** What can get the focus. */
const SETTINGS_BUTTON = '[data-focus="settings"]';
const REMOVE_BUTTON = '[data-focus="remove"]';
const SWITCH = '[role="switch"]';
const GOAL_BOX = 'textarea';
const HANDS_BUTTON = '[data-focus="hands"]';
const PICTURE = '.live-surface input';

const HANDS_HINT = 'phone-hands-hint';
/** What Android has below its screen, as the engine calls it. */
const PHONE_KEYS = [
  ['Back', 'BrowserBack'],
  ['Home', 'BrowserHome'],
] as const;

/** What the person took over the phone for while a goal is under way. */
interface HandsFor {
  /** The goal itself, which is paused for it. */
  goal: boolean;
  /** A question of the agent, by its id. */
  question: string | null;
}
/** After the step itself, which was done. */
const NOT_KEPT = 'It was allowed once, but could not be kept for later. You will be asked again.';

/** The engine begins its details with a small letter and ends them without a period. */
const asSentence = (detail: string) => `${detail.charAt(0).toUpperCase()}${detail.slice(1).replace(/\.$/, '')}.`;

const NO_HANDS: HandsFor = { goal: false, question: null };

/** They only need an app to write in, or none. */
const READY_MADE_GOALS = [
  'Write a note that says hello and save it',
  'Write a shopping list with five things and save it',
  'Tell me what is on the screen',
];

/** One device: what is on its screen, what it does, and its settings. */
export function DeviceView({ device, otherNames, bridge, settingsApi, devicesApi, onShowQuestion, onChanged, onRemoved, drafts }: DeviceViewProps) {
  const state = useSyncExternalStore(bridge.subscribe, bridge.getState);
  const isPhone = device.kind === 'phone';
  const api = useMemo(
    () => (isPhone ? phoneSettingsApi(device.id, settingsApi, devicesApi) : settingsApi),
    [isPhone, device.id, settingsApi, devicesApi],
  );
  const store = useCuSettings(api);
  const { settings, error: settingsError, busy } = store;
  const [view, setView] = useState<'goal' | 'settings'>('goal');
  const [goal, setTyped] = useState(drafts.get(device.id) ?? '');
  const [showPicture, setShowPicture] = useState(() => sessionStorage.getItem(SHOW_PICTURE) === 'yes');
  const [badge, setBadge] = useState<LiveBadge | null>(null);
  /** What gets the focus next, because what had it is gone. */
  const [focus, setFocus] = useState<{ on: string } | null>(null);
  const root = useRef<HTMLElement | null>(null);
  const startedAt = useRef(-Infinity);
  const [sendError, setSendError] = useState<string | null>(null);
  const [hands, setHands] = useState(NO_HANDS);
  /** To what is sent now. `null` until Rust has said it, and it refuses a goal itself. */
  const [agreed, setAgreed] = useState<boolean | null>(null);
  /** Counts what was refused while nobody knew whether the person had agreed. */
  const [refused, setRefused] = useState(0);
  const [isAgreeing, setIsAgreeing] = useState(false);
  /** The picture takes the mouse and keyboard. */
  const [isActive, setIsActive] = useState(false);
  /** A second click of a double click must not undo the first. */
  const handedAt = useRef(-Infinity);
  const { status, question, takeover, activity, result, error } = state;
  // A `ready` from before can still arrive after a goal was sent, so the status alone doesn't tell.
  const underWay = state.goalSent || Boolean(status?.goal);
  const enabled = settings?.enabled ?? device.enabled;
  const isOff = !enabled && !underWay;
  const inSettings = view === 'settings' && settings !== null && (!isOff || isPhone);
  const isReady = status?.state === 'ready';
  const isLive = status !== null && status.state !== 'offline';
  // The engine of a phone that is only unplugged goes on looking for it.
  const isUnplugged = isPhone && status?.state === 'offline' && !underWay && (!error || (error.error === 'device' && !isHiddenLost(error) && !isOtherVersion(error)));
  const canWrite = !underWay && !busy && Boolean(settings?.apps.length);
  const isPaused = Boolean(status?.paused);
  const isTaken = isLive && status.takeover;
  const handsQuestion = question?.t === 'needs_you' && question.kind === 'takeover' ? question.id : null;
  const { answering } = state;
  const wantsHands = answering === null && (takeover !== null || (underWay && (handsQuestion ? hands.question === handsQuestion : hands.goal)));
  const canStart = canWrite && isReady && agreed !== false && takeover === null && !state.takeoverAsked && !state.appsAsked && goal.trim() !== '';

  // At each start of the engine as well. Not during a goal: the engine does one thing at a time.
  const wantsApps = inSettings && isReady && !underWay;
  useEffect(() => {
    if (wantsApps) void send(() => bridge.askApps());
  }, [wantsApps, bridge]);

  // Switching on this computer is a yes too.
  const mustAgree = !isOff && agreed === false;
  const isAsked = state.consentNeeded !== null;
  useEffect(() => {
    if (isOff) return;
    let left = false;
    devicesApi.consent(device.kind).then(
      (yes) => left || setAgreed(yes),
      (err) => left || setSendError(String(err)),
    );
    return () => void (left = true);
  }, [isOff, devicesApi, device.kind, refused, isAsked]);
  const isSettled = isOff || agreed === true;
  useEffect(() => {
    if (isAsked && isSettled) bridge.consentSettled();
  }, [isAsked, isSettled, bridge]);

  useEffect(() => {
    if (focus && mayMoveFocus(root.current)) root.current?.querySelector<HTMLElement>(focus.on)?.focus();
  }, [focus]);

  // The end of a goal or of its pause ends what the person wanted, whoever ended it.
  useEffect(() => {
    if (!underWay) setHands(NO_HANDS);
  }, [underWay]);
  useEffect(() => {
    if (isPaused) return () => setHands((old) => ({ ...old, goal: false }));
  }, [isPaused]);

  // The last list can be from yesterday, and the uses count for each day. One that is missing may be there again.
  const isSeen = useWindowSeen();
  useEffect(() => {
    if (isSeen && bridge.getState().permits) void bridge.askPermits().catch(() => undefined);
  }, [isSeen, bridge]);

  const phoneAnswers = useCallback(() => devicesApi.phoneAnswers(device.id), [devicesApi, device.id]);
  // A copy looks for the phone itself.
  const phoneState = usePhoneLost(bridge, isPhone && (underWay || isTaken) && isLive && isSeen && !inSettings && state.files?.state !== 'copying', phoneAnswers);

  const isIn = isActive && wantsHands;
  /** The picture got the keyboard once. After that the person decides who has it. */
  const hasEntered = useRef(false);
  useEffect(() => {
    if (!wantsHands) hasEntered.current = false;
    if (!isIn || hasEntered.current) return;
    hasEntered.current = true;
    // Whoever writes a goal meanwhile goes on with it.
    if (underWay || !document.activeElement?.matches(GOAL_BOX)) setFocus({ on: PICTURE });
  }, [isIn, wantsHands, underWay]);

  function setGoal(text: string) {
    drafts.set(device.id, text);
    setTyped(text);
  }

  async function change(work: () => Promise<void>): Promise<boolean> {
    const ok = await store.change(work);
    await onChanged();
    return ok;
  }

  function show(next: typeof view) {
    store.clearError();
    setSendError(null);
    setView(next);
  }
  const openSettings = settings && !inSettings && (!isOff || isPhone) ? () => show('settings') : undefined;

  function leaveSettings() {
    show('goal');
    setFocus({ on: SETTINGS_BUTTON });
  }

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

  async function agree() {
    setIsAgreeing(true);
    if (await send(() => devicesApi.giveConsent(device.kind))) {
      setAgreed(true);
      // The box that had it is gone.
      setFocus({ on: GOAL_BOX });
    }
    setIsAgreeing(false);
  }

  async function switchOn() {
    if (settings && (await change(() => api.set({ ...settings, enabled: true })))) {
      setView(settings.apps.length > 0 || isPhone ? 'goal' : 'settings');
      setFocus({ on: SETTINGS_BUTTON });
    }
  }

  function switchPicture(on: boolean) {
    sessionStorage.setItem(SHOW_PICTURE, on ? 'yes' : 'no');
    setShowPicture(on);
  }

  async function handleStart(e: FormEvent) {
    e.preventDefault();
    if (!canStart) return;
    startedAt.current = performance.now();
    // Not on Stop: another press of the same key would end the goal.
    setFocus({ on: GOAL_BOX });
    if (await send(() => bridge.sendGoal(goal.trim()))) setGoal('');
    else if (agreed === null) setRefused((n) => n + 1);
  }

  /** Takes over or gives back. `back` is what stays when that fails. */
  async function hand(next: HandsFor, action: () => Promise<void>, back = () => hands) {
    if (performance.now() - handedAt.current < ANSWER_AFTER_MS) return;
    handedAt.current = performance.now();
    setHands(next);
    if (await send(action)) return;
    handedAt.current = -Infinity;
    setHands(back());
  }

  function handleTakeOver() {
    if (!underWay) void hand(NO_HANDS, () => bridge.takeOver());
    else if (handsQuestion) void hand({ ...hands, question: handsQuestion }, async () => undefined);
    else void hand({ goal: true, question: null }, () => bridge.takeOver());
  }

  function handleGiveBack() {
    void hand(NO_HANDS, () => (takeover === null ? bridge.resume('give back') : bridge.answer(takeover, { outcome: 'done' })));
  }

  /** The agent can ask before it comes to the pause that taking over began. The answer ends that too. */
  function answerHands(id: string, outcome: 'done' | 'cant_solve') {
    let left = hands;
    const action = async () => {
      if (state.pausedByTakeover) {
        await bridge.resume('give back');
        left = { ...hands, goal: false };
      }
      await bridge.answer(id, { outcome });
    };
    void hand(NO_HANDS, action, () => left);
  }

  function pressOnPhone(key: string) {
    for (const action of ['down', 'up'] as const) void bridge.input({ t: 'key', action, key, modifiers: 0 });
  }

  /** Stop takes the place of Start, where a second click may still land. */
  function handleStop() {
    if (performance.now() - startedAt.current >= ANSWER_AFTER_MS) void send(() => bridge.stop());
  }

  async function handleRemove() {
    if (await store.change(() => devicesApi.remove(device.id), true)) return onRemoved();
    // Rust has switched it off.
    await onChanged();
    setFocus({ on: REMOVE_BUTTON });
  }

  /** Enter starts, as in a box of one line. */
  function handleKey(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key !== 'Enter' || e.shiftKey || e.nativeEvent.isComposing) return;
    void handleStart(e);
  }

  const notices = (
    <>
      {sendError ? <Alert>{sendError}</Alert> : null}
      {settingsError ? <Alert>{settingsError}</Alert> : null}
      {error && !isUnplugged ? <CuError error={error} phone={isPhone} onOpenSettings={openSettings} /> : null}
      {result?.hidden && !isHiddenLost(error) ? <HiddenLost says={result.text} hidden={result.hidden} /> : null}
      {state.notKept === null ? null : (
        <Alert>
          <div className="between">
            <span>{NOT_KEPT}</span>
            <button type="button" className="btn btn-sm" onClick={bridge.dismissNotKept}>
              OK
            </button>
          </div>
          {state.notKept ? <code className="error-detail">{state.notKept}</code> : null}
        </Alert>
      )}
      {state.handsNotice !== null || state.typingUnsure ? (
        <Alert>
          <div className="between">
            <span>
              {state.handsNotice === null
                ? 'Some of what you typed or tapped may not have arrived. Check the screen of the phone.'
                : asSentence(state.handsNotice)}
            </span>
            <button type="button" className="btn btn-sm" onClick={bridge.dismissHandsNotice}>
              OK
            </button>
          </div>
        </Alert>
      ) : null}
      {question ? (
        <div className="connect-banner" role="status">
          <span className="cu-text">
            {isAboutHiddenTexts(question) ? (
              <>
                <strong>Unstuck asks you:</strong> {HIDDEN_TEXTS.asks(question.seconds)}
              </>
            ) : (
              <>
                <strong>The agent asks you:</strong> {inOurWords(question.text)}
              </>
            )}
          </span>
          <button type="button" className="btn btn-primary btn-sm" onClick={() => onShowQuestion(question)}>
            Show question
          </button>
        </div>
      ) : null}
    </>
  );

  if (inSettings) {
    return (
      <div className="stack device-settings" ref={(el) => void (root.current = el)}>
        <div className="stack">
          <div className="card stack">
            <div className="between">
              <h2 className="device-title">Settings of {device.name}</h2>
              <button type="button" className="btn btn-sm" autoFocus onClick={leaveSettings}>
                Back
              </button>
            </div>
            {notices}
          </div>
          {isPhone ? (
            <PhoneName
              name={device.name}
              otherNames={otherNames}
              disabled={underWay || busy}
              // The settings are newer than the device while the list of devices is read.
              onSave={(name) => {
                const { apps, max_steps, max_dollars } = settings;
                return change(() => changeDevice(devicesApi, device, { name, enabled, apps, max_steps, max_dollars }));
              }}
            />
          ) : null}
          <CuSettings
            key={store.refused}
            phone={isPhone}
            settings={settings}
            api={api}
            state={state}
            goalUnderWay={underWay}
            busy={busy}
            onChange={change}
            onSwitched={() => setFocus({ on: SWITCH })}
          />
        </div>
        {device.storage ? (
          <CuStorage
            id={device.id}
            storage={device.storage}
            api={devicesApi.storage}
            files={state.files}
            goalUnderWay={underWay}
            busy={busy}
            onStop={underWay ? bridge.stop : bridge.stopCopy}
            onChanged={onChanged}
          />
        ) : null}
        {isPhone ? (
          <RemovePhone
            name={device.name}
            sharedFolder={device.storage?.shared?.here}
            busy={busy}
            onRemove={handleRemove}
          />
        ) : null}
      </div>
    );
  }

  // Known sooner than the picture gets too old.
  const shownBadge = badge && phoneState !== 'ready' ? 'Last picture' : badge;
  let screenTitle: ReactNode = null;
  let screen: ReactNode = null;
  if (isPhone) {
    screenTitle = isIn ? <strong className="phone-control">You control this phone</strong> : <span className="muted">Screen</span>;
    screen = isOff ? (
      <div className="live-picture phone-frame">
        <span className="live-picture-note">Off</span>
      </div>
    ) : (
      <>
        <LivePicture
          source={bridge}
          live={isLive}
          working={underWay && !isTaken}
          phone
          label={device.name}
          onBadge={setBadge}
          hands={{
            taken: isTaken,
            wanted: wantsHands,
            onInput: (input) => void bridge.input(input),
            onActive: setIsActive,
            onLeave: () => setFocus({ on: HANDS_BUTTON }),
            hint: HANDS_HINT,
          }}
        />
        <div className="phone-keys" role="group" aria-label="Keys of the phone">
          {PHONE_KEYS.map(([name, key]) => (
            <button
              key={key}
              type="button"
              className="btn btn-sm"
              disabled={!isIn}
              // The keyboard stays with the picture.
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => pressOnPhone(key)}
            >
              {name}
            </button>
          ))}
        </div>
        <p className="muted phone-hint" id={HANDS_HINT}>
          {wantsHands ? 'Press Escape twice to leave the picture with your keyboard.' : 'Take over to use this phone with your mouse and keyboard.'}
        </p>
      </>
    );
  } else if (!isOff) {
    screenTitle = (
      <label className="row">
        <input type="checkbox" role="switch" checked={showPicture} onChange={(e) => switchPicture(e.target.checked)} />
        Show live picture
      </label>
    );
    if (showPicture) {
      screen = <LivePicture source={bridge} live={isLive} working={underWay} viewOnly label={device.name} onBadge={setBadge} />;
    }
  }

  const settingsButton = openSettings ? (
    <button type="button" className="btn" data-focus="settings" onClick={openSettings}>
      Settings
    </button>
  ) : (
    <span />
  );

  let handsButtons: ReactNode = null;
  if (isPhone && answering !== null && answering === handsQuestion) {
    handsButtons = (
      <button type="button" className="btn btn-primary" disabled>
        Finishing…
      </button>
    );
  } else if (isPhone && (answering !== null || state.resuming === 'give back')) {
    handsButtons = (
      <button type="button" className="btn btn-give-back" disabled>
        Giving back…
      </button>
    );
  } else if (isPhone && wantsHands && handsQuestion) {
    handsButtons = (
      <>
        <button type="button" className="btn" onClick={() => answerHands(handsQuestion, 'cant_solve')}>
          I can&apos;t
        </button>
        <button type="button" className="btn btn-primary" data-focus="hands" onClick={() => answerHands(handsQuestion, 'done')}>
          Done
        </button>
      </>
    );
  } else if (isPhone) {
    handsButtons = (
      <button
        type="button"
        className={wantsHands ? 'btn btn-give-back' : 'btn'}
        data-focus="hands"
        disabled={!isLive || state.resuming !== null}
        onClick={wantsHands ? handleGiveBack : handleTakeOver}
      >
        {wantsHands ? 'Give back' : 'Take over'}
      </button>
    );
  }

  // The engine takes that answer only after all that came before it, and has no way to drop the rest.
  const mustArrive = answering !== null && answering === handsQuestion;

  let work: ReactNode;
  if (isOff) {
    work = isPhone ? (
      <>
        <span>This phone is off. The agent can&apos;t see or use it.</span>
        <div className="between">
          <CuSwitch phone on={false} disabled={busy || !settings} onChange={() => void switchOn()} />
          {settingsButton}
        </div>
      </>
    ) : (
      <FirstRun disabled={busy || !settings} onSwitchOn={switchOn} />
    );
  } else if (!settings && !settingsError && !underWay) {
    work = <p className="muted">Loading…</p>;
  } else {
    work = (
      <>
        {isUnplugged ? (
          <div className="muted">
            {isNotAllowed(error) ? NOT_ALLOWED : 'This phone is not connected. Check its cable and unlock it.'} It comes back by itself.
            {error?.detail && !isNotAllowed(error) ? <code className="error-detail">{error.detail}</code> : null}
          </div>
        ) : null}
        {phoneState === 'ready' ? null : (
          <strong role="status">
            {phoneState === 'unauthorized' ? NOT_ALLOWED : 'The phone does not answer. Trying to connect again.'}
          </strong>
        )}
        {!isLive && !underWay && !isUnplugged && !isOtherVersion(error) ? (
          <div className="between">
            <span className="muted">
              {isPhone ? 'This phone' : 'Computer use'} is not {status ? 'ready' : 'running'}.{isHiddenLost(error) ? null : ' It can take a moment to start.'}
            </span>
            {settings ? (
              <button type="button" className="btn btn-sm" disabled={busy} onClick={() => void change(() => api.set(settings))}>
                Start it again
              </button>
            ) : null}
          </div>
        ) : null}
        {settings?.apps.length === 0 ? <span>Tick an app in Settings first.</span> : null}
        {mustAgree && !underWay ? (
          <div className="stack" role="group" aria-label="What is sent">
            <span>What can be sent has changed. Read it and agree before the next goal.</span>
            <WhatIsSent kind={device.kind} />
            <Agree disabled={isAgreeing} onAgree={() => void agree()} />
          </div>
        ) : null}
        <form className="stack" onSubmit={(e) => void handleStart(e)}>
          {underWay ? <StartedBy name={state.startedBy} /> : null}
          <textarea
            className="input device-goal"
            rows={2}
            aria-label="Goal"
            placeholder={underWay ? 'Starting…' : 'What should the agent do?'}
            value={underWay ? (status?.goal ?? '') : goal}
            readOnly={underWay}
            disabled={!underWay && !canWrite}
            onChange={(e) => setGoal(e.target.value)}
            onKeyDown={handleKey}
          />
          <div className="between">
            {settingsButton}
            <div className="row">
              {handsButtons}
              {underWay ? (
                <>
                  {wantsHands || answering !== null || state.resuming === 'give back' ? null : isPaused ? (
                    <button type="button" className="btn" disabled={state.resuming !== null} onClick={() => void send(() => bridge.resume())}>
                      Resume
                    </button>
                  ) : (
                    <button type="button" className="btn" onClick={() => void send(() => bridge.pause())}>
                      Pause
                    </button>
                  )}
                  <button type="button" className="btn btn-danger" onClick={handleStop}>
                    Stop
                  </button>
                </>
              ) : (
                <button type="submit" className="btn btn-primary" disabled={!canStart}>
                  Start
                </button>
              )}
            </div>
          </div>
        </form>
        {wantsHands && underWay && !handsQuestion ? (
          <span className="muted" role="status">
            {isTaken
              ? 'The agent is paused until you give the phone back.'
              : 'The agent pauses before its next step. Then you control this phone.'}
          </span>
        ) : null}
        {state.stillTyping ? (
          <div className="between">
            <span>
              <strong role="status">Your text is still being typed on the phone.</strong>{' '}
              {state.nothingChanges ? 'Nothing on the screen has changed for a while. ' : null}
              {mustArrive ? 'The agent goes on once all of it has arrived. A long text can take minutes.' : 'If you give back now, the rest of it is lost.'}
            </span>
            {mustArrive ? null : (
              <button type="button" className="btn btn-sm" onClick={() => void send(bridge.giveBackNow)}>
                Give back now
              </button>
            )}
          </div>
        ) : null}
        {state.files?.state === 'copying' ? (
          <div className="between">
            <span>
              <span role="status">Copying files since {timeOf(state.files.at)}…</span> <Running since={state.files.at} />
            </span>
            {underWay ? null : (
              <button type="button" className="btn btn-sm" onClick={() => void send(bridge.stopCopy)}>
                Stop
              </button>
            )}
          </div>
        ) : null}
        {goal === '' && !underWay && isLive && settings?.apps.length ? (
          <div className="ready-goals" role="group" aria-label="Ready-made goals">
            {READY_MADE_GOALS.map((text) => (
              <button key={text} type="button" className="btn btn-sm" disabled={!canWrite} onClick={() => setGoal(text)}>
                {text}
              </button>
            ))}
          </div>
        ) : null}
        {result ? <Result result={result} startedBy={resultStartedBy(state)} /> : null}
        <Activity lines={activity} working={deviceLabel(enabled, state) === 'Working' && state.files?.state !== 'copying' && phoneState === 'ready'} />
        {state.permits ? <Permits permits={state.permits} notRemoved={state.notRemoved} onRemove={(id) => void send(() => bridge.removePermit(id))} /> : null}
      </>
    );
  }

  return (
    <section className={`card device-view${isPhone ? ' device-view-phone' : ''}`} aria-label={device.name} ref={(el) => void (root.current = el)}>
      <div className="device-view-head">
        <h2 className="device-title">{device.name}</h2>
        <DeviceBadge label={deviceLabel(enabled, state)} />
      </div>
      {screenTitle ? (
        <div className="device-view-bar">
          {screenTitle}
          {shownBadge ? <span className={shownBadge === 'Live' ? 'live-badge' : 'live-badge live-badge-old'}>{shownBadge}</span> : null}
        </div>
      ) : null}
      {screen ? <div className="device-view-screen">{screen}</div> : null}
      <div className="device-view-work stack">
        {notices}
        {work}
      </div>
    </section>
  );
}

/** A device that this build has no program for. A phone can be left from another build. */
export function UnavailableDevice({ device, settingsApi, devicesApi, onRemoved }: Pick<DeviceViewProps, 'device' | 'settingsApi' | 'devicesApi' | 'onRemoved'>) {
  const isPhone = device.kind === 'phone';
  return (
    <div className="stack device-settings">
      <section className="card stack" aria-label={device.name}>
        <div className="between">
          <h2 className="device-title">{device.name}</h2>
          <DeviceBadge label="Not available" />
        </div>
        <span>{isPhone ? NO_PHONES : "This version of Unstuck can't use this computer yet."}</span>
      </section>
      {isPhone ? <LeftPhone device={device} settingsApi={settingsApi} devicesApi={devicesApi} onRemoved={onRemoved} /> : null}
    </div>
  );
}

function LeftPhone({ device, settingsApi, devicesApi, onRemoved }: Parameters<typeof UnavailableDevice>[0]) {
  const api = useMemo(() => phoneSettingsApi(device.id, settingsApi, devicesApi), [device.id, settingsApi, devicesApi]);
  const { error, busy, change } = useCuSettings(api);
  return (
    <>
      {error ? <Alert>{error}</Alert> : null}
      <Logs phone api={api} permits={null} disabled={busy} onChange={change} />
      <RemovePhone
        name={device.name}
        sharedFolder={device.storage?.shared?.here}
        busy={busy}
        onRemove={async () => {
          if (await change(() => devicesApi.remove(device.id), true)) onRemoved();
        }}
      />
    </>
  );
}

function Alert({ children }: { children: ReactNode }) {
  return (
    <div className="error-banner" role="alert">
      {children}
    </div>
  );
}

function FirstRun({ disabled, onSwitchOn }: { disabled: boolean; onSwitchOn: () => Promise<void> }) {
  return (
    <>
      <p style={{ margin: 0 }}>
        An agent works in the apps on this computer for you. You give it a goal, see what it does, and can pause or stop it at
        any time. It asks you before it does anything that others will see.
      </p>
      <WhatIsSent kind="here" />
      <CuSwitch phone={false} on={false} disabled={disabled} onChange={() => void onSwitchOn()} />
      <p className="muted" style={{ margin: 0 }}>
        After that you add your model keys and tick the apps that the agent may use.
      </p>
    </>
  );
}

/** The engine doesn't say that it waits for a message, which can take hours, only what it does before and after. */
const QUIET_MS = 60_000;

/** Stays at the newest line, unless the person scrolled up. */
function Activity({ lines, working }: { lines: CuState['activity']; /** The agent itself, so that only it can be what takes long. */ working: boolean }) {
  const [isQuiet, setIsQuiet] = useState(false);
  useEffect(() => {
    if (!working) return;
    const timer = setTimeout(() => setIsQuiet(true), QUIET_MS);
    return () => {
      clearTimeout(timer);
      setIsQuiet(false);
    };
  }, [lines, working]);
  const box = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  useEffect(() => {
    const el = box.current!;
    if (atEnd.current) el.scrollTop = el.scrollHeight;
  }, [lines, isQuiet]);

  return (
    <div
      className="device-activity"
      ref={box}
      tabIndex={0}
      role="group"
      aria-label="Activity"
      onScroll={({ currentTarget: el }) => {
        atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 20;
      }}
    >
      {lines.length === 0 ? <span className="muted">What the agent does shows here.</span> : null}
      <ol className="timeline">
        {lines.map((line, i) => (
          <li key={`${line.at}-${i}`} className="timeline-item">
            <span className="timeline-time">{new Date(line.at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</span>
            <span className="cu-text">{inOurWords(line.text)}</span>
          </li>
        ))}
      </ol>
      {isQuiet ? <p className="muted">Nothing new for a while. The agent may be waiting, for example for an answer in a chat.</p> : null}
    </div>
  );
}

interface PhoneNameProps {
  name: string;
  otherNames: string[];
  disabled: boolean;
  onSave: (name: string) => ReturnType<CuSettingsProps['onChange']>;
}

function PhoneName({ name: stored, otherNames, disabled, onSave }: PhoneNameProps) {
  const [name, setName] = useState(stored);
  const isTaken = isNameTaken(name, otherNames);
  return (
    <form
      className="card stack"
      onSubmit={(e) => {
        e.preventDefault();
        void onSave(name.trim());
      }}
    >
      <h2 style={{ margin: 0, fontSize: 15 }}>Name</h2>
      <div className="row">
        <input
          className="input"
          style={{ flex: 1 }}
          aria-label="Name of the phone"
          maxLength={64}
          value={name}
          disabled={disabled}
          onChange={(e) => setName(e.target.value)}
        />
        <button type="submit" className="btn" disabled={disabled || isTaken || !name.trim()}>
          Save name
        </button>
      </div>
      {isTaken ? <span role="alert">{NAME_TAKEN}</span> : null}
    </form>
  );
}

interface RemovePhoneProps {
  name: string;
  sharedFolder: string | undefined;
  busy: boolean;
  onRemove: () => Promise<void>;
}

function RemovePhone({ name, sharedFolder, busy, onRemove }: RemovePhoneProps) {
  const [asking, setAsking] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const confirm = useRef<HTMLButtonElement>(null);

  function keep() {
    setAsking(false);
    button.current?.focus();
  }

  function handleKey(e: KeyboardEvent) {
    if (e.key === 'Escape') keep();
    if (e.key !== 'Tab') return;
    // The page behind the question is not for now.
    e.preventDefault();
    (document.activeElement === cancel.current ? confirm : cancel).current?.focus();
  }

  return (
    <section className="card between">
      <span className="muted">The agent can no longer use this phone. You can add it again later.</span>
      <button type="button" className="btn btn-danger" data-focus="remove" ref={button} disabled={busy} onClick={() => setAsking(true)}>
        Remove this phone
      </button>
      {asking ? (
        <div
          className="modal-backdrop"
          onKeyDown={handleKey}
          // A click beside the question does not take the focus out of it.
          onMouseDown={(e) => e.target === e.currentTarget && e.preventDefault()}
        >
          <div className="card stack modal-card" role="dialog" tabIndex={-1} aria-modal="true" aria-labelledby="remove-phone-title">
            <h2 id="remove-phone-title" className="cu-text" style={{ margin: 0 }}>
              Remove {name}?
            </h2>
            <p className="muted" style={{ margin: 0 }}>
              Its activity, its pictures and what you always allowed there are deleted on this computer, and a task that is under
              way ends. Your apps and data on the phone stay.
            </p>
            {sharedFolder ? (
              <p className="muted cu-text" style={{ margin: 0 }}>
                The shared folder on this computer stays too: {sharedFolder}
              </p>
            ) : null}
            <div className="row" style={{ justifyContent: 'flex-end' }}>
              <button type="button" className="btn" autoFocus ref={cancel} onClick={keep}>
                Cancel
              </button>
              <button
                type="button"
                className="btn btn-danger"
                ref={confirm}
                onClick={() => {
                  setAsking(false);
                  void onRemove();
                }}
              >
                Remove
              </button>
            </div>
          </div>
        </div>
      ) : null}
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

/** Who started the goal of the result: another goal can have begun since. */
const resultStartedBy = (state: CuState): string | null => {
  const owner = state.result && startedBy(state.result);
  return owner === undefined ? state.startedBy : owner;
};

function Result({ result, startedBy }: { result: NonNullable<CuState['result']>; startedBy: string | null }) {
  const seconds = Math.round(result.seconds);
  let title = 'Not done';
  if (result.cancelled) title = 'Stopped.';
  else if (result.ok) title = result.confirmed ? 'Done' : 'The agent thinks it is done but could not see the result.';
  return (
    <section className="device-result" role="status" data-testid="cu-result">
      <div className="between">
        <strong>{title}</strong>
        <StartedBy name={startedBy} />
      </div>
      {result.cancelled ? null : <span className="cu-text">{inOurWords(result.text)}</span>}
      <span className="muted tabular">
        {seconds} {seconds === 1 ? 'second' : 'seconds'} · {DOLLARS.format(result.dollars)}
      </span>
    </section>
  );
}

interface CuErrorProps {
  error: NonNullable<CuState['error']>;
  phone: boolean;
  onOpenSettings?: () => void;
}

/** The engine has no codes for these, only sentences (computer-use/core/src/told.rs and marks.rs). */
const saysOfDevice = (error: CuState['error'], words: string) => error?.error === 'device' && error.detail.includes(words);

const isNotAllowed = (error: CuState['error']) => saysOfDevice(error, 'the phone has not allowed this computer yet; its owner has to accept that on the phone');
const NOT_ALLOWED = 'This phone has not allowed this computer yet. Unlock the phone and tap Allow on it.';

const HIDDEN_LOST = 'what has to stay hidden on this device cannot be read or stored';
const isHiddenLost = (error: CuState['error']) => saysOfDevice(error, HIDDEN_LOST);

/** Its parts came from two versions of Unstuck, such as when an update was put in while it ran. Nothing is broken or lost. */
const isOtherVersion = (error: CuState['error']) => saysOfDevice(error, 'the driver on the device is of another version than plan6');
const UPDATE = "Quit Unstuck and open it again. If that doesn't help, install the newest version of Unstuck again.";

function HiddenLost({ says, hidden }: { says: string; hidden: NonNullable<CuState['error']>['hidden'] }) {
  const file = hidden?.file;
  const place = file ?? hidden?.folder;
  return (
    <Alert>
      <strong>{asSentence(says.slice(says.indexOf(HIDDEN_LOST)))}</strong>
      {place ? ` It is about ${file ? 'this file' : 'a file in this folder'}:` : null}
      {place ? <code className="error-detail">{place}</code> : null}
      {file ? (
        <>
          You must be able to read and change this file and its folder, and there must be free disk space. If that doesn&apos;t help, a file there is damaged or missing. First remove from your
          apps what you copied and did not allow. Then delete all files in its folder and start again: after that, the agent no longer knows what
          to hide.
        </>
      ) : (
        // Nobody knows that a file is broken: it can also be the folder, or that the driver doesn't take what the engine kept.
        <>
          You must be able to read and change this folder and the files in it, and there must be free disk space. {UPDATE}
        </>
      )}
    </Alert>
  );
}

const MAC_PERMISSIONS: Record<string, string> = { accessibility: 'Accessibility', screen_recording: 'Screen Recording' };
const NO_X11: Record<string, string> = {
  wayland:
    'This desktop runs on Wayland, and the agent needs X11. Sign out, choose a session with X11 or Xorg on the sign-in screen, and sign in again.',
  no_x11: 'Unstuck finds no X11 screen. Start Unstuck in a desktop session with X11.',
};

function CuError({ error, phone, onOpenSettings }: CuErrorProps) {
  if (isHiddenLost(error)) return <HiddenLost says={error.detail} hidden={error.hidden} />;
  if (isOtherVersion(error)) {
    return (
      <Alert>
        <strong>A part of Unstuck is of another version, so the agent can&apos;t use this {phone ? 'phone' : 'computer'}.</strong> {UPDATE}
      </Alert>
    );
  }
  let message: ReactNode;
  const why = error.why ?? [];
  const missing = why.flatMap((name) => MAC_PERMISSIONS[name] ?? []);
  const noX11 = why.map((name) => NO_X11[name]).find(Boolean);
  // What Unstuck found out and the log say more than the engine, which only says that there was an error.
  const detail = missing.length > 0 || noX11 || (phone && isNotAllowed(error)) ? '' : (error.log ?? error.detail);
  switch (error.error) {
    case 'device':
      if (phone) {
        message = <strong>{isNotAllowed(error) ? NOT_ALLOWED : "The phone can't be reached."}</strong>;
        break;
      }
      message = missing.length > 0 ? (
        <>
          <strong>macOS must let Unstuck see and control this computer.</strong> Open System Settings yourself
          and allow Unstuck here, then quit Unstuck and open it again:
          <ul style={{ margin: '6px 0 0', paddingLeft: 18 }}>
            {missing.map((place) => (
              <li key={place}>System Settings › Privacy &amp; Security › {place}</li>
            ))}
          </ul>
        </>
      ) : (
        <>
          <strong>The agent can&apos;t see or control this computer.</strong>
          {noX11 ? ` ${noX11}` : null}
          {error.log ? ' The reason is in the log: open the newest file that has a number as its name, and look for real_error. It is in this folder:' : null}
        </>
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
          <strong>{phone ? 'This phone' : 'Computer use'} can&apos;t start.</strong> Correct its settings. <SettingsButton onClick={onOpenSettings} />
        </>
      );
      break;
    default:
      message = <strong>Something went wrong.</strong>;
  }
  return (
    <Alert>
      {message}
      {detail ? <code className="error-detail">{detail}</code> : null}
    </Alert>
  );
}
