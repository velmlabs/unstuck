import { useEffect, useRef, useState, type ReactNode } from 'react';
import { ScrollBox } from '../components/ScrollBox';
import { StartedBy } from '../components/StartedBy';
import { HERE, isMost, MOST_A_DAY, type CuBridge, type CuHub } from '../computer-use';
import { detailsInOurWords, hasHiddenText, HIDDEN_TEXTS, inOurWords, isAboutHiddenTexts, lookYourself, useCuAnswer, useCuQuestion, type CuWindows, type ShownQuestion } from '../cu-question';

export interface CuApproveProps {
  hub: CuHub;
  windows: CuWindows;
}

/** The window that asks before the agent does something on this computer. */
export function CuApprove({ hub, windows }: CuApproveProps) {
  const shown = useCuQuestion('cu-approve', hub, windows);
  if (!shown) return <p className="muted">No open question.</p>;
  return <Question key={shown.serial} bridge={hub.device(shown.device)} {...shown} />;
}

/** What the engine takes when nobody says how often a day. */
const DAILY = 20;

/** A source for `<img>`, only for what is a JPEG or PNG in base64. */
function pictureSource(picture: string | undefined): string | null {
  if (!picture || !/^[A-Za-z0-9+/]+={0,2}$/.test(picture)) return null;
  if (picture.startsWith('/9j/')) return `data:image/jpeg;base64,${picture}`;
  if (picture.startsWith('iVBORw0KGgo')) return `data:image/png;base64,${picture}`;
  return null;
}

const COPIED = 'What was copied, and other text';

/** The details up to a label of the engine, and the texts after it. The engine indents all texts, so none of them can begin with its label. */
function splitAt(name: string, details: string): [string, string | null] {
  const label = `\n${name}:\n`;
  const at = details.indexOf(label);
  return at < 0 ? [details, null] : [details.slice(0, at), details.slice(at + label.length).replace(/^ {2}/gm, '')];
}

function useSecondsLeft(askedAt: number, seconds: number): number {
  const end = askedAt + seconds * 1000;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  return Math.max(0, Math.ceil((end - now) / 1000));
}

type Asked = Omit<ShownQuestion<'cu-approve'>, 'serial'>;

function Question(props: { bridge: CuBridge } & Asked) {
  const { deviceName, startedBy, askedAt, question, ended } = props;
  const left = useSecondsLeft(askedAt, question.seconds);
  const [always, setAlways] = useState(false);
  const over = ended ?? (left <= 0 ? 'Time is up.' : null);
  const time = over ? (
    <strong role="status">{over}</strong>
  ) : (
    <span className="muted tabular">
      {Math.floor(left / 60)}:{String(Math.floor(left % 60)).padStart(2, '0')} left
    </span>
  );

  const step = { ...props, over: over !== null, time };

  return (
    <div className="cu-question">
      <div className="between">
        <span className="muted cu-text">{deviceName}</span>
        <StartedBy name={startedBy} />
      </div>
      {isAboutHiddenTexts(question) ? (
        <HiddenTexts {...step} />
      ) : always && question.always ? (
        <Always {...step} text={question.always.text} onBack={() => setAlways(false)} />
      ) : (
        <Once {...step} onAlways={() => setAlways(true)} />
      )}
    </div>
  );
}

interface StepProps extends Asked {
  bridge: CuBridge;
  /** It can't be answered any more. */
  over: boolean;
  /** The time that is left, or how it ended. */
  time: ReactNode;
}

/** A key pressed for something else must not allow anything, so the focus starts away from the buttons. */
function useHeading() {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  return heading;
}

function Failed({ error }: { error: string | null }) {
  return error ? (
    <div className="error-banner" role="alert">
      {error}
    </div>
  ) : null;
}

function Once({ bridge, device, question, over, time, onAlways }: StepProps & { onAlways: () => void }) {
  const heading = useHeading();
  const { ready, sent, error, answer } = useCuAnswer(bridge);
  const [isTall, setIsTall] = useState(false);
  const disabled = !ready || sent || over;
  const picture = pictureSource(question.picture);
  const [details, copied] = splitAt(COPIED, question.details);
  const image = picture ? (
    <img
      src={picture}
      alt="The screen the agent sees"
      // The button in question can be at the bottom of it.
      className={isTall ? 'cu-question-tall' : ''}
      onLoad={({ currentTarget: img }) => setIsTall(img.naturalHeight > img.naturalWidth)}
    />
  ) : null;
  const why = <pre className="code-block">{detailsInOurWords(details)}</pre>;
  const decide = (decision: 'once' | 'deny') => void answer(() => bridge.approve(question.id, decision));

  return (
    <>
      <h1 ref={heading} tabIndex={-1}>
        {inOurWords(question.text)}
      </h1>
      {hasHiddenText(question.details) ? (
        <p role="note">
          <strong>{lookYourself(device !== HERE, picture !== null)}</strong>
        </p>
      ) : null}
      <ScrollBox className="cu-question-body stack" tabIndex={0} role="group" aria-label="Details">
        {copied === null ? (
          <>
            {image}
            {why}
          </>
        ) : (
          <>
            <section aria-label={COPIED} className="stack">
              <h2>{COPIED}</h2>
              <ScrollBox className="cu-copied" tabIndex={0} role="group" aria-label="The text">
                <pre className="code-block">{copied}</pre>
              </ScrollBox>
            </section>
            {why}
            {image}
          </>
        )}
      </ScrollBox>
      <Failed error={error} />
      <div className="between">
        <div className="row">
          <button type="button" className="btn btn-primary" disabled={disabled} onClick={() => decide('once')}>
            Allow once
          </button>
          {question.always ? (
            <button type="button" className="btn" disabled={disabled} onClick={onAlways}>
              Always allow…
            </button>
          ) : null}
          <button type="button" className="btn" disabled={disabled} onClick={() => decide('deny')}>
            Don&apos;t allow
          </button>
        </div>
        {time}
      </div>
    </>
  );
}

/** The engine's own explanation names itself and its answers, so this one is ours. Only here are the texts shown. */
function HiddenTexts({ bridge, device, question, over, time }: StepProps) {
  const heading = useHeading();
  const { ready, sent, error, answer } = useCuAnswer(bridge);
  const disabled = !ready || sent || over;
  const [about, texts] = splitAt('Text on the screen', question.details);
  const tooLong = Number(/Not in this list and still hidden: (\d+) with a text that is too long to show here\s*$/.exec(about)?.[1] ?? 0);
  const isNone = texts === null ? tooLong > 0 : texts.trim() === '';
  // Words that are not known here are shown as they are, without taking any out.
  const app = texts === null && !isNone ? undefined : /^.*\nin (.+)/.exec(about)?.[1];
  const decide = (decision: 'once' | 'deny') => void answer(() => bridge.approve(question.id, decision));

  return (
    <>
      <h1 ref={heading} tabIndex={-1}>
        {HIDDEN_TEXTS.heading}
      </h1>
      <ScrollBox className="cu-question-body stack" tabIndex={0} role="group" aria-label="Details">
        <span className="cu-text">
          {HIDDEN_TEXTS.why[0]}
          <bdi>{app ?? 'an app'}</bdi>
          {HIDDEN_TEXTS.why[1]} {isNone ? HIDDEN_TEXTS.none : HIDDEN_TEXTS.look}
        </span>
        {isNone ? null : (
          <>
            <section aria-label={HIDDEN_TEXTS.list} className="stack">
              <h2>{HIDDEN_TEXTS.list}</h2>
              <ScrollBox className="cu-copied cu-copied-list" tabIndex={0} role="group" aria-label="The texts">
                <pre className="code-block">{texts ?? question.details}</pre>
              </ScrollBox>
              {tooLong > 0 ? <span>{HIDDEN_TEXTS.tooLong(tooLong)}</span> : null}
            </section>
            <span>
              <strong>Show them:</strong> {HIDDEN_TEXTS.ifYes(device !== HERE)}
            </span>
          </>
        )}
        <span>
          <strong>Keep them hidden:</strong> {HIDDEN_TEXTS.ifNo}
        </span>
        <span>
          <strong>No answer:</strong> {HIDDEN_TEXTS.ifNothing}
        </span>
      </ScrollBox>
      <Failed error={error} />
      <div className="between">
        <div className="row">
          {isNone ? null : (
            <button type="button" className="btn" disabled={disabled} onClick={() => decide('once')}>
              {HIDDEN_TEXTS.yes}
            </button>
          )}
          <button type="button" className="btn btn-primary" disabled={disabled} onClick={() => decide('deny')}>
            {HIDDEN_TEXTS.no}
          </button>
        </div>
        {time}
      </div>
    </>
  );
}

/** The second step: what exactly is allowed for good, and how often. Nothing is stored before its button is pressed. */
function Always({ bridge, startedBy, question, text, over, time, onBack }: StepProps & { text: string; onBack: () => void }) {
  const heading = useHeading();
  const { ready, sent, error, answer } = useCuAnswer(bridge, 'This could not be allowed for good. Try it again, or go back and allow it once.');
  const [typed, setTyped] = useState(String(DAILY));
  const most = /^\d+$/.test(typed.trim()) ? Number(typed) : undefined;
  const isRight = isMost(most);

  return (
    <>
      <h1 ref={heading} tabIndex={-1}>
        {startedBy === null ? (
          'Always allow in your own goals:'
        ) : (
          <>
            Always allow <bdi>{startedBy}</bdi> to:
          </>
        )}
      </h1>
      <div className="cu-question-body stack">
        {/* Names in it can come from the screen: the box shows where our own words end. */}
        <pre className="code-block">{text}</pre>
        <label className="row">
          At most
          <input
            className="input times-a-day"
            aria-label="Times a day"
            aria-invalid={!isRight}
            inputMode="numeric"
            value={typed}
            disabled={sent || over}
            onChange={(e) => setTyped(e.target.value)}
          />
          times a day
        </label>
        {isRight ? null : <span role="alert">This has to be a number from 1 to {MOST_A_DAY}.</span>}
        <span className="muted">It is then done on this device without asking you. You can take it back under Devices.</span>
      </div>
      <Failed error={error} />
      <div className="between">
        <div className="row">
          <button
            type="button"
            className="btn btn-primary"
            disabled={!ready || sent || over || !isRight}
            onClick={() => void answer(() => bridge.approve(question.id, 'always', most!))}
          >
            Always allow
          </button>
          <button type="button" className="btn" disabled={!ready || sent || over} onClick={onBack}>
            Back
          </button>
        </div>
        {time}
      </div>
    </>
  );
}
