// Per-profile cookie and site-session inspection & single-domain clearing over CDP.
import {
  findDesktopBrowser,
  launchDesktopChrome,
  type DesktopBrowserMatch,
  type LaunchDesktopChromeOptions,
  type LaunchedDesktopChrome,
} from './chrome';
import type { PipeCdp } from './pipe-cdp';

export interface ProfileSiteInfo {
  domain: string;
  cookieCount: number;
}

export interface CookieCdpClient {
  send<T = unknown>(method: string, params?: object): Promise<T>;
}

interface CdpCookie {
  name: string;
  domain: string;
  path?: string;
}

export interface ProfileCdpOptions {
  profileDir: string;
  downloadsDir: string;
  activeCdp?: CookieCdpClient | PipeCdp | null;
  findBrowser?: () => DesktopBrowserMatch | null;
  launchChrome?: (opts: LaunchDesktopChromeOptions) => Promise<LaunchedDesktopChrome>;
}

/** Normalizes a cookie domain by trimming, lowercasing, and stripping leading dots. */
export function normalizeCookieDomain(raw: string): string {
  return raw.trim().toLowerCase().replace(/^\.+/, '');
}

function isPipeCdp(cdp: CookieCdpClient | PipeCdp): cdp is PipeCdp {
  return typeof (cdp as PipeCdp).onMessage === 'function';
}

let nextPipeCdpId = 1_000_000;

function createPipeCdpClient(pipe: PipeCdp): CookieCdpClient {
  return {
    send<T = unknown>(method: string, params?: object): Promise<T> {
      const id = nextPipeCdpId++;
      return new Promise<T>((resolve, reject) => {
        let settled = false;
        let offMsg: (() => void) | undefined;
        let offClose: (() => void) | undefined;
        const cleanup = () => {
          settled = true;
          offMsg?.();
          offClose?.();
        };
        offMsg = pipe.onMessage((msg: any) => {
          if (msg?.id !== id) return;
          cleanup();
          if (msg.error) {
            const err = new Error(msg.error.message ?? JSON.stringify(msg.error)) as Error & { code?: number };
            if (typeof msg.error.code === 'number') {
              err.code = msg.error.code;
            }
            reject(err);
          } else {
            resolve(msg.result as T);
          }
        });
        offClose = pipe.onClose(() => {
          cleanup();
          reject(new Error('PipeCdp closed before response'));
        });
        if (settled) return;
        try {
          pipe.send(params !== undefined ? { id, method, params } : { id, method });
        } catch (err) {
          cleanup();
          reject(err instanceof Error ? err : new Error(String(err)));
        }
      });
    },
  };
}

function toClient(cdp: CookieCdpClient | PipeCdp): CookieCdpClient {
  return isPipeCdp(cdp) ? createPipeCdpClient(cdp) : cdp;
}

/** Lists normalized site domains and cookie counts stored in a browser profile. */
export async function listProfileSites(cdp: CookieCdpClient | PipeCdp): Promise<ProfileSiteInfo[]> {
  const client = toClient(cdp);
  const res = await client.send<{ cookies?: CdpCookie[] }>('Storage.getCookies');
  const counts = new Map<string, number>();
  for (const cookie of res?.cookies ?? []) {
    const domain = normalizeCookieDomain(cookie.domain ?? '');
    if (!domain) continue;
    counts.set(domain, (counts.get(domain) ?? 0) + 1);
  }
  return [...counts.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([domain, cookieCount]) => ({ domain, cookieCount }));
}

function isCdpMethodNotFound(err: unknown): boolean {
  const code = (err as { code?: unknown } | null)?.code;
  if (code === -32601) return true;
  const message = err instanceof Error ? err.message : String(err);
  return message.includes('-32601') || /wasn't found/i.test(message);
}

async function deleteMatchingCookies(client: CookieCdpClient, cookies: CdpCookie[]): Promise<void> {
  for (const cookie of cookies) {
    const params: Record<string, string> = { name: cookie.name, domain: cookie.domain };
    if (cookie.path !== undefined) {
      params.path = cookie.path;
    }
    try {
      await client.send('Network.deleteCookies', params);
    } catch (err) {
      if (isCdpMethodNotFound(err)) {
        break;
      }
      throw err;
    }
  }
}

/** Clears cookies and origin storage for a single domain without affecting other domains. */
export async function clearProfileSite(cdp: CookieCdpClient | PipeCdp, domain: string): Promise<void> {
  const target = normalizeCookieDomain(domain);
  if (!target) {
    throw new Error('domain must not be empty');
  }
  const client = toClient(cdp);
  const res = await client.send<{ cookies?: CdpCookie[] }>('Storage.getCookies');
  const matching = (res?.cookies ?? []).filter((c) => normalizeCookieDomain(c.domain ?? '') === target);
  await deleteMatchingCookies(client, matching);
  await client.send('Storage.clearDataForOrigin', {
    origin: `https://${target}`,
    storageTypes: 'all',
  });
  await client.send('Storage.clearDataForOrigin', {
    origin: `http://${target}`,
    storageTypes: 'all',
  });
}

async function withProfileCdp<T>(opts: ProfileCdpOptions, fn: (cdp: CookieCdpClient) => Promise<T>): Promise<T> {
  if (opts.activeCdp) {
    return fn(toClient(opts.activeCdp));
  }
  const findBrowser = opts.findBrowser ?? findDesktopBrowser;
  const match = findBrowser();
  if (!match) {
    throw new Error('chrome_missing');
  }
  const launchChrome = opts.launchChrome ?? launchDesktopChrome;
  const launched = await launchChrome({
    browserPath: match.path,
    profileDir: opts.profileDir,
    downloadsDir: opts.downloadsDir,
    headless: true,
  });
  try {
    return await fn(toClient(launched.cdp));
  } finally {
    await launched.close().catch(() => {});
  }
}

/** Inspects site sessions for a profile, reusing an active CDP connection or launching headless Chrome temporarily. */
export function inspectProfileSites(opts: ProfileCdpOptions): Promise<ProfileSiteInfo[]> {
  return withProfileCdp(opts, (cdp) => listProfileSites(cdp));
}

/** Clears one site's cookies and origin storage for a profile and returns the updated site list. */
export function clearProfileSiteByPath(opts: ProfileCdpOptions & { domain: string }): Promise<ProfileSiteInfo[]> {
  return withProfileCdp(opts, async (cdp) => {
    await clearProfileSite(cdp, opts.domain);
    return listProfileSites(cdp);
  });
}
