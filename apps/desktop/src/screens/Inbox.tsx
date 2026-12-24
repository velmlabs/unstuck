import { useState } from 'react';
import type { InboxItem } from '../inbox';
import { errorMessage } from '../state';

export interface InboxProps {
  items: InboxItem[];
  loading: boolean;
  error: string | null;
  onRefresh: () => void | Promise<void>;
  onOpenViewer: (url: string) => void | Promise<void>;
  onOpenInBrowser?: (url: string) => void | Promise<void>;
  /** Ends a takeover or an approval; the agent is told. Not for questions: engines only take an answer to those. */
  onCancel?: (url: string) => Promise<void>;
}

function isQuestion(item: InboxItem): boolean {
  return item.mode === 'question' || item.kind === 'question';
}

function itemBadgeLabel(item: InboxItem): string {
  if (isQuestion(item)) return 'Question';
  if (item.mode === 'approval' || item.kind === 'approval') return 'Approval';
  return 'Takeover';
}

export function Inbox({ items, loading, error, onRefresh, onOpenViewer, onOpenInBrowser, onCancel }: InboxProps) {
  const [actionError, setActionError] = useState<string | null>(null);
  /** The request being cancelled: asked once more first, because the agent stops waiting for good. */
  const [cancel, setCancel] = useState<{ sessionId: string; step: 'ask' | 'sending' | 'done' } | null>(null);

  async function handleCancel(item: InboxItem, send: (url: string) => Promise<void>) {
    setActionError(null);
    setCancel({ sessionId: item.sessionId, step: 'sending' });
    try {
      await send(item.viewerUrl);
      setCancel({ sessionId: item.sessionId, step: 'done' });
      await onRefresh();
    } catch (err) {
      setCancel(null);
      setActionError(errorMessage(err, 'Could not cancel the request'));
    }
  }

  async function handleOpen(opener: (url: string) => void | Promise<void>, url: string) {
    setActionError(null);
    try {
      await opener(url);
    } catch (err) {
      setActionError(errorMessage(err, 'Could not open viewer URL'));
    }
  }

  return (
    <section className="stack" aria-label="Inbox">
      <div className="between">
        <div className="row">
          <h2 style={{ margin: 0 }}>Inbox</h2>
          <span className={`badge ${items.length > 0 ? 'badge-needs_you' : 'badge-offline'}`}>
            {items.length} waiting
          </span>
        </div>
        <button type="button" className="btn" onClick={() => void onRefresh()} disabled={loading}>
          {loading ? 'Refreshing…' : 'Refresh'}
        </button>
      </div>

      {error ? <div className="error-banner">{error}</div> : null}
      {actionError ? <div className="error-banner">{actionError}</div> : null}

      {items.length === 0 ? (
        <div className="card">
          <p className="muted" style={{ margin: 0 }}>
            No pending requests. Live takeovers and ask() questions from all of your agents (including remote servers)
            will appear here.
          </p>
        </div>
      ) : (
        <div className="stack">
          {items.map((item) => (
            <article key={item.sessionId} className="card stack">
              <div className="between">
                <div className="row">
                  <span className="badge badge-needs_you">{itemBadgeLabel(item)}</span>
                  <strong>{item.agentName}</strong>
                  <span className="muted">{item.site}</span>
                </div>
                <div className="row">
                  <button
                    type="button"
                    className="btn btn-primary"
                    onClick={() => void handleOpen(onOpenViewer, item.viewerUrl)}
                  >
                    Open
                  </button>
                  {onOpenInBrowser ? (
                    <button
                      type="button"
                      className="btn"
                      onClick={() => void handleOpen(onOpenInBrowser, item.viewerUrl)}
                    >
                      Open in browser
                    </button>
                  ) : null}
                  {onCancel && !isQuestion(item) ? (
                    <button
                      type="button"
                      className="btn btn-ghost"
                      disabled={cancel !== null && cancel.step !== 'done'}
                      onClick={() => setCancel({ sessionId: item.sessionId, step: 'ask' })}
                    >
                      Cancel
                    </button>
                  ) : null}
                </div>
              </div>
              {onCancel && cancel?.sessionId === item.sessionId ? (
                <div className="between" role="status">
                  <span>
                    {cancel.step === 'done'
                      ? `Cancelled. ${item.agentName} has been told.`
                      : `Cancel this request? ${item.agentName} is told you won't do it and stops waiting.`}
                  </span>
                  {cancel.step === 'done' ? null : (
                    <div className="row">
                      <button
                        type="button"
                        className="btn btn-danger"
                        disabled={cancel.step === 'sending'}
                        onClick={() => void handleCancel(item, onCancel)}
                      >
                        {cancel.step === 'sending' ? 'Cancelling…' : 'Cancel request'}
                      </button>
                      <button
                        type="button"
                        className="btn"
                        disabled={cancel.step === 'sending'}
                        onClick={() => setCancel(null)}
                      >
                        Keep waiting
                      </button>
                    </div>
                  )}
                </div>
              ) : null}
              {item.question ? <p style={{ margin: 0 }}>{item.question}</p> : null}
              <p className="muted" style={{ margin: 0 }}>
                {item.reason}
              </p>
            </article>
          ))}
        </div>
      )}
    </section>
  );
}
