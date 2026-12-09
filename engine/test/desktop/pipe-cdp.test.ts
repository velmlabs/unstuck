import { PassThrough } from 'node:stream';
import { describe, expect, it, vi } from 'vitest';
import { PipeCdp } from '../../src/desktop/pipe-cdp';

describe('PipeCdp', () => {
  it('writes NUL-delimited JSON on send()', () => {
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const chunks: Buffer[] = [];
    toChrome.on('data', (c: Buffer) => chunks.push(c));

    const cdp = new PipeCdp(toChrome, fromChrome);
    cdp.send({ id: 1, method: 'Browser.getVersion' });
    cdp.send({ id: 2, method: 'Target.getTargets', params: {} });

    expect(Buffer.concat(chunks).toString('utf8')).toBe(
      '{"id":1,"method":"Browser.getVersion"}\0{"id":2,"method":"Target.getTargets","params":{}}\0',
    );
  });

  it('splits messages on NUL across partial reads, multiple messages per chunk, and multi-byte UTF-8', () => {
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const cdp = new PipeCdp(toChrome, fromChrome);

    const received: unknown[] = [];
    const unsub = cdp.onMessage((msg) => received.push(msg));

    // Split a single message across 3 chunks, splitting a multi-byte UTF-8 emoji across chunks
    const full = Buffer.from('{"id":1,"result":{"text":"hello 🚀"}}\0{"id":2,"result":{"ok":true}}\0', 'utf8');
    const emojiStart = full.indexOf(0xf0); // first byte of 🚀 (4 bytes)
    fromChrome.write(full.subarray(0, emojiStart + 2));
    expect(received).toEqual([]);
    fromChrome.write(full.subarray(emojiStart + 2, emojiStart + 10));
    fromChrome.write(full.subarray(emojiStart + 10));

    expect(received).toEqual([
      { id: 1, result: { text: 'hello 🚀' } },
      { id: 2, result: { ok: true } },
    ]);

    // Unsubscribe stops further deliveries
    unsub();
    fromChrome.write('{"id":3}\0');
    expect(received).toHaveLength(2);
  });

  it('ignores empty frames and malformed JSON without breaking subsequent messages', () => {
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const cdp = new PipeCdp(toChrome, fromChrome);

    const received: unknown[] = [];
    cdp.onMessage((msg) => received.push(msg));

    fromChrome.write('\0\0not-json\0{"id":9,"ok":true}\0');
    expect(received).toEqual([{ id: 9, ok: true }]);
  });

  it('fires onClose once when read or write stream closes, supports unsubscribe, and rejects send after close', async () => {
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const cdp = new PipeCdp(toChrome, fromChrome);

    const onClose1 = vi.fn();
    const onClose2 = vi.fn();
    cdp.onClose(onClose1);
    const unsub2 = cdp.onClose(onClose2);
    unsub2();

    fromChrome.end();
    fromChrome.destroy();
    toChrome.destroy();
    await new Promise((r) => setImmediate(r));

    expect(onClose1).toHaveBeenCalledTimes(1);
    expect(onClose2).not.toHaveBeenCalled();

    // Registering onClose after already closed invokes handler immediately
    const late = vi.fn();
    const lateUnsub = cdp.onClose(late);
    expect(late).toHaveBeenCalledTimes(1);
    lateUnsub();

    expect(() => cdp.send({ id: 1 })).toThrow(/closed/i);
  });

  it('fires onClose on stream error', () => {
    const toChrome = new PassThrough();
    const fromChrome = new PassThrough();
    const cdp = new PipeCdp(toChrome, fromChrome);

    const onClose = vi.fn();
    cdp.onClose(onClose);

    fromChrome.emit('error', new Error('broken pipe'));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
