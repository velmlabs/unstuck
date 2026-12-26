// One agent's try to prove that it holds a device key: hello out, its confirmation in, ours out. Until then the agent
// is nobody, so everything that goes wrong here looks the same to the relay.
import { DESKTOP_LIMITS, type DesktopChannel, type KeyedDevice, type keyedDesktopAccept } from '@velmlabs/unstuck-protocol';

/** Largest first message that is looked at. A confirmation is 47 bytes. */
export const CONFIRM_MAX_BYTES = 64;

/** The same entry of the device list: its key counts too, so a new key under an old id is another device. */
export function sameDevice(a: KeyedDevice, b: KeyedDevice): boolean {
  return a.id === b.id && Buffer.compare(a.key, b.key) === 0;
}

export class KeyedAttempt<D extends KeyedDevice> {
  private checking = false;
  private over = false;
  private readonly timer: ReturnType<typeof setTimeout>;

  /** Sends the hello at once. Then calls either `onDevice` or `onRefused`, once, unless disposed first. */
  constructor(private readonly o: {
    accepted: Awaited<ReturnType<typeof keyedDesktopAccept>>;
    /** The list as it is now: read when the confirmation comes and again once it is checked. */
    devices(): readonly D[];
    send(chunk: Uint8Array): void;
    onDevice(device: D, channel: DesktopChannel): void;
    onRefused(): void;
    confirmMs?: number;
  }) {
    this.timer = setTimeout(() => this.refuse(), o.confirmMs ?? DESKTOP_LIMITS.confirmMs);
    o.send(o.accepted.hello);
  }

  frame(chunk: Uint8Array): void {
    if (this.over) return;
    if (this.checking || chunk.length > CONFIRM_MAX_BYTES) return this.refuse();
    this.checking = true;
    void this.check(chunk);
  }

  dispose(): void {
    this.over = true;
    clearTimeout(this.timer);
  }

  private async check(chunk: Uint8Array): Promise<void> {
    const found = await this.o.accepted.identify(chunk, this.o.devices()).catch(() => null);
    if (this.over) return;
    // The device may have been removed while its key was tried.
    const device = found && this.o.devices().find((d) => sameDevice(d, found.device));
    if (!device) return this.refuse();
    this.dispose();
    this.o.send(found.confirm);
    this.o.onDevice(device, found.channel);
  }

  private refuse(): void {
    this.dispose();
    this.o.onRefused();
  }
}
