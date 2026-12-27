import { useEffect, useRef } from 'react';
import type { CuState } from '../computer-use';

export interface PermitsProps {
  permits: NonNullable<CuState['permits']>;
  onRemove: (id: number) => void;
}

/** What is done on a device without asking. */
export function Permits({ permits, onRemove }: PermitsProps) {
  const section = useRef<HTMLElement>(null);
  const hadFocus = useRef(false);
  const list = 'list' in permits ? permits.list : null;

  // The button that had it may be gone.
  useEffect(() => {
    if (hadFocus.current && (!document.activeElement || document.activeElement === document.body)) section.current?.focus();
    hadFocus.current = false;
  }, [list]);

  return (
    <section className="permits" aria-label="Allowed without asking" tabIndex={-1} ref={section}>
      <strong>Allowed without asking</strong>
      {'missing' in permits ? (
        <span className="muted">
          {permits.missing === 'ended'
            ? "This list can't be shown while computer use is not running."
            : "This list can't be read. Until that is fixed you are asked each time."}
          {permits.detail ? <code className="error-detail">{permits.detail}</code> : null}
        </span>
      ) : null}
      {list?.length === 0 ? <span className="muted">Nothing yet. When you are asked, some questions offer “Always allow”.</span> : null}
      {list?.length ? (
        <ul className="permit-list">
          {list.map(({ id, from, name, text, most, today }) => (
            <li key={id}>
              <strong className="cu-text">{from === null ? 'Your own goals' : (name ?? from)}</strong>
              <span className="muted tabular">
                {today} of {most} today
              </span>
              {/* Names in it can come from the screen, so it has a box of its own. */}
              <code className="cu-text">{text}</code>
              <button
                type="button"
                className="btn btn-sm"
                onClick={() => {
                  hadFocus.current = true;
                  onRemove(id);
                }}
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
