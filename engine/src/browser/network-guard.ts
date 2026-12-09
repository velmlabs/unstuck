// Keeps the agent's browser off this machine and its networks: a page (or a redirect) can't send it to localhost, an
// intranet host or cloud metadata and hand what it reads to the agent. --allow-private-network turns it off.
import net from 'node:net';
import { lookup as dnsLookup } from 'node:dns/promises';
import type { CdpClient } from '@velmlabs/unstuck-core';

const PRIVATE = new net.BlockList();
for (const [a, p] of [
  ['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8], ['169.254.0.0', 16], ['172.16.0.0', 12], ['192.168.0.0', 16],
  ['192.0.0.0', 24], ['198.18.0.0', 15], ['224.0.0.0', 4], ['240.0.0.0', 4],
] as const) PRIVATE.addSubnet(a, p, 'ipv4');
for (const [a, p] of [['::', 128], ['::1', 128], ['fc00::', 7], ['fe80::', 10], ['ff00::', 8]] as const) PRIVATE.addSubnet(a, p, 'ipv6');

/** Loopback, private, link-local (cloud metadata), carrier-grade NAT, multicast and reserved addresses. */
export function isPrivateAddress(ip: string): boolean {
  const mapped = /^::ffff:(\d+\.\d+\.\d+\.\d+)$/i.exec(ip);
  if (mapped) return PRIVATE.check(mapped[1]!, 'ipv4');
  const family = net.isIP(ip);
  return family === 4 ? PRIVATE.check(ip, 'ipv4') : family === 6 ? PRIVATE.check(ip, 'ipv6') : false;
}

export type Lookup = (host: string) => Promise<{ address: string }[]>;
const defaultLookup: Lookup = (host) => dnsLookup(host, { all: true });

const WEB_SCHEMES = new Set(['http:', 'https:', 'ws:', 'wss:']);

/** Whether a host is (or resolves to) a private address. A name that doesn't resolve is the browser's to fail. */
export async function blockedHost(host: string, lookup: Lookup = defaultLookup): Promise<boolean> {
  const h = host.replace(/^\[|\]$/g, '').toLowerCase();
  if (h === 'localhost' || h.endsWith('.localhost') || h === 'metadata.google.internal') return true;
  if (net.isIP(h)) return isPrivateAddress(h);
  try {
    return (await lookup(h)).some((a) => isPrivateAddress(a.address));
  } catch {
    return false;
  }
}

/** Whether a URL should be refused: malformed URLs, non-web schemes (other than about:blank and data:), or private hosts unless allowPrivate. */
export async function blockedUrl(url: string, o: { allowPrivate: boolean; lookup?: Lookup }): Promise<boolean> {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    return true;
  }
  if (u.protocol === 'data:') return false;
  if (u.protocol === 'about:') return u.pathname !== 'blank';
  if (!WEB_SCHEMES.has(u.protocol)) return true;
  return o.allowPrivate ? false : blockedHost(u.hostname, o.lookup);
}

/**
 * Pauses every request the tab makes (redirects too) and fails the ones bound for a private address or non-web scheme.
 * `onBlock` gets the host (or scheme for hostless URLs), so a failed navigation can say why.
 */
export async function guardNetwork(cdp: CdpClient, o: { isBlocked?: (u: URL) => Promise<boolean>; onBlock: (host: string) => void }): Promise<void> {
  cdp.on('Fetch.requestPaused', (p: { requestId: string; request: { url: string } }) => {
    void (async () => {
      let url: URL | null = null;
      try {
        url = new URL(p.request.url);
      } catch {
        // not a URL we can judge: let the browser handle it
      }
      const block = !url
        ? false
        : o.isBlocked
          ? WEB_SCHEMES.has(url.protocol)
            ? await o.isBlocked(url)
            : await blockedUrl(p.request.url, { allowPrivate: true })
          : await blockedUrl(p.request.url, { allowPrivate: false });
      if (block) {
        o.onBlock(url!.hostname || url!.protocol);
        await cdp.send('Fetch.failRequest', { requestId: p.requestId, errorReason: 'BlockedByClient' }).catch(() => {});
      } else await cdp.send('Fetch.continueRequest', { requestId: p.requestId }).catch(() => {});
    })();
  });
  await cdp.send('Fetch.enable', { patterns: [{ urlPattern: '*', requestStage: 'Request' }] });
}
