// Cancels a waiting takeover from the Inbox: joins it the way the viewer does (end-to-end encrypted, with the link's
// own secret) and says it won't be done, so the agent gets `cancelled` at once. Works with every engine version.
import { importE2eKey } from '@velmlabs/unstuck-protocol';
import { connect, e2eCodec, type ConnectionHandlers, type ViewerSocket } from '@velmlabs/unstuck-viewer/src/connection';
import { parseFragment, relayFor, sessionIdFromPath } from '@velmlabs/unstuck-viewer/src/url';

/** What the agent gets as the takeover's `detail`. */
export const CANCEL_REASON = 'Cancelled by the person in Unstuck Desktop';
export const CANCEL_TIMEOUT_MS = 15_000;

const OVER = 'This request is already over.';

/** Resolves once the agent's side has ended the takeover as cancelled. */
export async function cancelTakeover(link: string, deps: { connect?: typeof connect } = {}): Promise<void> {
  const url = new URL(link);
  const secret = parseFragment(url.hash);
  const sessionId = sessionIdFromPath(url.pathname);
  if (!secret || 'error' in secret || !sessionId) throw new Error('Could not cancel: the link is not complete.');
  const codec = e2eCodec(await importE2eKey(secret.key), sessionId);

  let sock: ViewerSocket | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    await new Promise<void>((resolve, reject) => {
      const no = (message: string) => reject(new Error(message));
      timer = setTimeout(() => no('Could not cancel: the agent did not answer. Try again.'), CANCEL_TIMEOUT_MS);
      const handlers: ConnectionHandlers = {
        onReady: () => sock?.send({ t: 'cant_solve', reason: CANCEL_REASON }),
        onFrame: () => undefined,
        onState: (status) => {
          if (status === 'cancelled') resolve();
          else if (status !== 'active' && status !== 'waiting') no(OVER);
        },
        onError: (code) => {
          if (code === 'token_used') no("Someone already opened this request. Use Can't solve there, or stop the agent.");
          else if (code === 'expired' || code === 'session_closed') no(OVER);
          else no(`Could not cancel (${code}).`);
        },
        onCodeRequest: () => no("This request needs its 6-digit code. Open it and use Can't solve."),
        onPhase: (phase) => {
          if (phase === 'ended') no(OVER);
        },
      };
      sock = (deps.connect ?? connect)(`${relayFor(url.search, url.origin).ws}/ws/${sessionId}`, secret.token, codec, handlers);
    });
  } finally {
    clearTimeout(timer);
    sock?.close();
  }
}
