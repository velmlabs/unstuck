import { afterEach, describe, expect, it, vi } from 'vitest';
import { createKeyedController, exportDevicePublicKey, keyedDesktopAccept, newDeviceKeyPair, type DesktopChannel } from '@velmlabs/unstuck-protocol';
import { CONFIRM_MAX_BYTES, KeyedAttempt } from '../../src/desktop/keyed-attempt';

const KEY = new Uint8Array(32).fill(7);
const OTHER = new Uint8Array(32).fill(9);
const ctx = { sessionId: 's1', purpose: 'browser' as const };
interface Device { id: string; key: Uint8Array; name: string }
const posting: Device = { id: 'ab2c3d4e', key: KEY, name: 'Posting agent' };
const other: Device = { id: 'zz2c3d4e', key: OTHER, name: 'Other' };

afterEach(() => void vi.useRealTimers());

async function setup(first: Device[], opts: { confirmMs?: number; accepted?: Partial<Awaited<ReturnType<typeof keyedDesktopAccept>>> } = {}) {
  const pair = await newDeviceKeyPair();
  const desktopPublicKey = await exportDevicePublicKey(pair.publicKey);
  const controller = await createKeyedController();
  const accepted = await keyedDesktopAccept({ desktopPrivateKey: pair.privateKey, desktopPublicKey, controllerPublicKey: controller.publicKey, ctx });
  const list = { devices: first };
  const sent: Uint8Array[] = [];
  const onDevice = vi.fn<(d: Device, channel: DesktopChannel) => void>();
  const onRefused = vi.fn();
  const attempt = new KeyedAttempt<Device>({
    accepted: { ...accepted, ...opts.accepted },
    devices: () => list.devices,
    send: (chunk) => void sent.push(chunk),
    onDevice,
    onRefused,
    ...(opts.confirmMs !== undefined ? { confirmMs: opts.confirmMs } : {}),
  });
  const finish = (deviceKey: Uint8Array) => controller.finish({ desktopPublicKey, hello: sent[0]!, deviceKey, ctx });
  return { attempt, list, sent, onDevice, onRefused, finish };
}

describe('KeyedAttempt', () => {
  it('sends the hello, finds the device by its key, and confirms before handing it over', async () => {
    const t = await setup([other, posting]);
    expect(t.sent).toHaveLength(1);
    const { confirm, checkDesktop } = await t.finish(KEY);
    expect(confirm.length).toBeLessThanOrEqual(CONFIRM_MAX_BYTES);
    t.onDevice.mockImplementation(() => expect(t.sent).toHaveLength(2));
    t.attempt.frame(confirm);
    await vi.waitFor(() => expect(t.onDevice).toHaveBeenCalledTimes(1));
    expect(t.onDevice.mock.calls[0]![0]).toBe(posting);
    expect(await checkDesktop(t.sent[1]!)).toBe(true);
    expect(t.onRefused).not.toHaveBeenCalled();
  });

  it('refuses an unknown key and an empty list, once, and sends nothing more', async () => {
    for (const devices of [[other], []]) {
      const t = await setup(devices);
      const { confirm } = await t.finish(KEY);
      t.attempt.frame(confirm);
      await vi.waitFor(() => expect(t.onRefused).toHaveBeenCalledTimes(1));
      t.attempt.frame(confirm);
      expect(t.onRefused).toHaveBeenCalledTimes(1);
      expect(t.onDevice).not.toHaveBeenCalled();
      expect(t.sent).toHaveLength(1);
    }
  });

  it('refuses a first message larger than a confirmation without trying it', async () => {
    const identify = vi.fn();
    const t = await setup([posting], { accepted: { identify } });
    t.attempt.frame(new Uint8Array(CONFIRM_MAX_BYTES + 1));
    expect(t.onRefused).toHaveBeenCalledTimes(1);
    expect(identify).not.toHaveBeenCalled();
  });

  it('refuses when a second message comes while the first is being checked', async () => {
    const t = await setup([posting]);
    const { confirm } = await t.finish(KEY);
    t.attempt.frame(confirm);
    t.attempt.frame(confirm);
    expect(t.onRefused).toHaveBeenCalledTimes(1);
    await new Promise((r) => setTimeout(r, 30));
    expect(t.onDevice).not.toHaveBeenCalled();
    expect(t.sent).toHaveLength(1);
  });

  it('refuses a device that was removed, or got another key, while its message was being checked', async () => {
    for (const later of [[], [{ ...posting, key: OTHER }], [{ ...posting, id: 'cc2c3d4e' }]]) {
      const t = await setup([posting]);
      const { confirm } = await t.finish(KEY);
      t.attempt.frame(confirm);
      t.list.devices = later;
      await vi.waitFor(() => expect(t.onRefused).toHaveBeenCalledTimes(1));
      expect(t.onDevice).not.toHaveBeenCalled();
      expect(t.sent).toHaveLength(1);
    }
  });

  it('hands over the entry as the list has it after the check', async () => {
    const t = await setup([posting]);
    const { confirm } = await t.finish(KEY);
    t.attempt.frame(confirm);
    t.list.devices = [{ ...posting, key: KEY.slice(), name: 'Renamed' }];
    await vi.waitFor(() => expect(t.onDevice).toHaveBeenCalledTimes(1));
    expect(t.onDevice.mock.calls[0]![0].name).toBe('Renamed');
  });

  it('refuses when nothing came in time: 10 s, or confirmMs', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const byDefault = await setup([posting]);
    const short = await setup([posting], { confirmMs: 50 });
    vi.advanceTimersByTime(50);
    expect(short.onRefused).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(9_949);
    expect(byDefault.onRefused).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(byDefault.onRefused).toHaveBeenCalledTimes(1);
  });

  it('refuses when the check itself fails', async () => {
    const t = await setup([posting], { accepted: { identify: async () => Promise.reject(new Error('no')) } });
    t.attempt.frame(new Uint8Array(47));
    await vi.waitFor(() => expect(t.onRefused).toHaveBeenCalledTimes(1));
  });

  it('calls nothing after dispose', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    const t = await setup([posting]);
    const { confirm } = await t.finish(KEY);
    t.attempt.frame(confirm);
    t.attempt.dispose();
    t.attempt.frame(confirm);
    vi.advanceTimersByTime(20_000);
    await new Promise((r) => setImmediate(() => setImmediate(r)));
    expect(t.onDevice).not.toHaveBeenCalled();
    expect(t.onRefused).not.toHaveBeenCalled();
    expect(t.sent).toHaveLength(1);
  });
});
