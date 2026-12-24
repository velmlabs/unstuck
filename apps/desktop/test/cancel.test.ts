import { describe, expect, it, vi, afterEach } from 'vitest';
import { b64urlEncode, newE2eKey } from '@velmlabs/unstuck-protocol';
import type { ConnectionHandlers } from '@velmlabs/unstuck-viewer/src/connection';
import { CANCEL_REASON, CANCEL_TIMEOUT_MS, cancelTakeover } from '../src/cancel';

const link = (relay = 'wss://relay.unstuck.sh') =>
  `https://view.unstuck.sh/v/0.7.0/s/sess_1?r=${encodeURIComponent(relay)}#t=TOK&k=${b64urlEncode(newE2eKey())}`;

/** Stands in for the viewer's connection; `drive` plays the agent's side. */
function fakeConnect(drive: (h: ConnectionHandlers) => void) {
  const sock = { send: vi.fn(), sendHello: vi.fn(), wake: vi.fn(), ack: vi.fn(), close: vi.fn() };
  const connect = vi.fn((_url: string, _token: string, _codec: unknown, h: ConnectionHandlers) => {
    queueMicrotask(() => drive(h));
    return sock;
  });
  return { sock, connect };
}
const ready = { t: 'ready', reason: '', site: '', expiresAt: 0, resumeKey: 'r' } as const;

afterEach(() => void vi.useRealTimers());

describe('cancelTakeover', () => {
  it('joins with the link, says it will not be done, and waits until the agent has ended it', async () => {
    const { sock, connect } = fakeConnect((h) => {
      h.onReady(ready);
      h.onFrame({} as never);
      h.onPhase('live');
      h.onState('active');
      expect(sock.close).not.toHaveBeenCalled();
      h.onState('cancelled');
    });
    await cancelTakeover(link(), { connect });
    expect(connect.mock.calls[0]!.slice(0, 2)).toEqual(['wss://relay.unstuck.sh/ws/sess_1', 'TOK']);
    expect(sock.send).toHaveBeenCalledWith({ t: 'cant_solve', reason: CANCEL_REASON });
    expect(sock.close).toHaveBeenCalled();
  });

  it.each<[string, (h: ConnectionHandlers) => void, RegExp]>([
    ['someone has it open', (h) => h.onError('token_used', ''), /already opened/],
    ['it needs the 6-digit code', (h) => h.onCodeRequest!(false), /6-digit code/],
    ['it expired', (h) => h.onError('expired', ''), /already over/],
    ['it ended while connecting', (h) => h.onPhase('ended'), /already over/],
    ['it was resolved first', (h) => h.onState('resolved'), /already over/],
    ['anything else goes wrong', (h) => h.onError('token_invalid', ''), /Could not cancel/],
  ])('says so when %s', async (_name, drive, message) => {
    const { sock, connect } = fakeConnect(drive);
    await expect(cancelTakeover(link(), { connect })).rejects.toThrow(message);
    expect(sock.close).toHaveBeenCalled();
  });

  it('gives up when the agent does not answer', async () => {
    vi.useFakeTimers();
    const { sock, connect } = fakeConnect((h) => h.onPhase('reconnecting'));
    const done = expect(cancelTakeover(link(), { connect })).rejects.toThrow(/did not answer/);
    await vi.advanceTimersByTimeAsync(CANCEL_TIMEOUT_MS);
    await done;
    expect(sock.close).toHaveBeenCalled();
  });

  it('refuses an incomplete link without connecting', async () => {
    const { connect } = fakeConnect(() => undefined);
    for (const bad of ['https://view.unstuck.sh/v/0.7.0/s/sess_1', 'https://view.unstuck.sh/s/sess_1#t=a&k=b', link().replace('/s/sess_1', '/')])
      await expect(cancelTakeover(bad, { connect })).rejects.toThrow(/Could not cancel/);
    expect(connect).not.toHaveBeenCalled();
  });
});
