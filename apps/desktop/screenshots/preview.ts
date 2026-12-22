// README screenshots: runs the real app UI in a plain browser with Tauri's mock IPC and sample data (no Rust, no
// engine, no Cloud). Dev only: served by `vite` at /screenshots/preview.html and driven by screenshots/capture.mjs.
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';

const now = Date.now();
const min = 60_000;
const day = 86_400_000;
const keys = [
  { id: 'k1', name: 'tiktok-bot', prefix: 'uk_live_Tk4p', createdAt: now - 20 * day, lastUsedAt: now - 3 * min, revokedAt: null, canAlert: true },
  { id: 'k2', name: 'research-agent', prefix: 'uk_live_R9wz', createdAt: now - 41 * day, lastUsedAt: now - 2 * 3600_000, revokedAt: null, canAlert: true },
  { id: 'k3', name: 'ci-checkout', prefix: 'uk_live_Cq2m', createdAt: now - 70 * day, lastUsedAt: now - 5 * day, revokedAt: null, canAlert: false },
];
const daily = Array.from({ length: 30 }, (_, i) => {
  const d = new Date(now - (29 - i) * day);
  const opened = [2, 3, 1, 4, 2, 5, 3, 2, 6, 4, 3, 5, 2, 4, 7, 3, 5, 4, 6, 3, 2, 5, 6, 4, 8, 5, 4, 6, 7, 5][i]!;
  return { date: d.toISOString().slice(0, 10), opened, notOpened: i % 6 === 0 ? 1 : 0 };
});
const opened = daily.reduce((n, d) => n + d.opened, 0);
const notOpened = daily.reduce((n, d) => n + d.notOpened, 0);
const history = [
  ['s1', 4 * min, 'k1', 'opened', 41_000, 'free', 'telegram'],
  ['s2', 52 * min, 'k2', 'opened', 18_000, 'free', 'push'],
  ['s3', 3 * 3600_000, 'k1', 'opened', 63_000, 'free', 'app'],
  ['s4', 7 * 3600_000, 'k3', 'not_opened', null, null, 'email'],
  ['s5', 26 * 3600_000, 'k2', 'opened', 27_000, 'free', 'telegram'],
].map(([sessionId, ago, keyId, state, durationMs, charge, channel]) => ({
  sessionId,
  openedAt: now - (ago as number),
  keyId,
  keyName: keys.find((k) => k.id === keyId)!.name,
  state,
  durationMs,
  charge,
  alerts: [{ channel, status: 'sent' }],
}));

const cloud: Record<string, unknown> = {
  'GET /api/v1/history/stats': {
    days: 30,
    started: true,
    totals: { takeovers: opened + notOpened, opened, notOpened, running: 0 },
    medianOpenedMs: 34_000,
    daily,
    byKey: [
      { keyId: 'k1', keyName: 'tiktok-bot', takeovers: 61, opened: 59 },
      { keyId: 'k2', keyName: 'research-agent', takeovers: 44, opened: 42 },
      { keyId: 'k3', keyName: 'ci-checkout', takeovers: 25, opened: 24 },
    ],
  },
  'GET /api/v1/history': { takeovers: history, next: null, retentionDays: 30 },
  'GET /api/v1/keys': keys,
  'GET /api/v1/billing': {
    month: new Date(now).toISOString().slice(0, 7),
    freeUsed: 100,
    freeLimit: 100,
    credits: 412,
    purchases: [],
    recent: [],
    plan: 'pro',
    subscriptionStatus: 'active',
    emailsUsed: 12,
    emailQuota: 500,
    relayUsage: { bytes: 7.4 * 1024 ** 3, capBytes: 50 * 1024 ** 3 },
  },
  'GET /api/v1/devices': [
    { id: 'd1', label: 'Pixel 9', createdAt: now - 30 * day, lastSeenAt: now - 2 * min, push: false, telegram: false, pushSubscribed: false, telegramLinked: false, app: true, appRegistered: true, kind: 'android' },
    { id: 'd2', label: 'Telegram', createdAt: now - 60 * day, lastSeenAt: now - 9 * min, push: false, telegram: true, pushSubscribed: false, telegramLinked: true, kind: 'phone' },
    { id: 'd3', label: "Kresna's MacBook", createdAt: now - 5 * day, lastSeenAt: now, push: false, telegram: false, pushSubscribed: false, telegramLinked: false, kind: 'desktop', platform: 'macos', online: true, connectedAgent: 'tiktok-bot' },
  ],
};

const params = new URLSearchParams(location.search);
const scene = params.get('scene') ?? 'agent';
const kind = params.get('window') ?? 'main';
mockWindows(kind === 'main' ? 'main' : kind);
localStorage.setItem(
  'unstuck.desktop.settings.v1',
  JSON.stringify({
    computerName: 'Studio Mac',
    startAtLogin: true,
    askEveryConnect: false,
    allowPrivate: false,
    allowedKeys: [{ keyId: 'k1', profileId: 'p1', keyName: 'tiktok-bot', keyHint: '…Tk4p', profileName: 'Agent' }],
    firstRunDone: scene !== 'firstrun',
  }),
);

const profiles = [
  { id: 'p1', name: 'Agent', isDefault: true, active: scene !== 'ready' },
  { id: 'p2', name: 'TikTok Shop', isDefault: false, active: false },
  { id: 'p3', name: 'Research', isDefault: false, active: false },
];
const agent = {
  keyName: 'tiktok-bot',
  profileId: 'p1',
  profileName: 'Agent',
  site: 'seller.tiktokshop.com',
  tabs: [
    { id: 't1', title: 'TikTok Shop Seller Center', url: 'https://seller.tiktokshop.com/homepage' },
    { id: 't2', title: 'Orders · TikTok Shop', url: 'https://seller.tiktokshop.com/order' },
  ],
};

mockIPC(
  (cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case 'auth_status':
        return { mode: 'cloud', relayUrl: 'wss://relay.unstuck.sh', desktopId: 'd3' };
      case 'cloud_request': {
        const key = `${a.method} ${String(a.path).split('?')[0]}`;
        return key in cloud ? { status: 200, body: cloud[key] } : { status: 404, body: { error: 'not_found' } };
      }
      case 'update_status':
        return scene === 'update' ? { current: '0.1.6', state: 'ready', version: '0.1.7' } : { current: '0.1.6', state: 'latest' };
      case 'inbox_poll':
        return { status: 200, items: [], rejectedCount: 0 };
      case 'window_get_prompt':
        if (kind === 'approve') return { sessionId: 's9', keyId: 'k2', keyName: 'research-agent', keyHint: '…R9wz', profileId: 'p3', profileName: 'Research' };
        if (kind === 'needs-you') return { site: 'partner.tiktokshop.com', kind: 'challenge' };
        return null;
      default:
        return null;
    }
  },
  { shouldMockEvents: true },
);

// The engine's events, as the sidecar would send them once the app has started.
const sidecar = (payload: unknown) => void emit('sidecar', payload);
setTimeout(() => {
  sidecar({ t: 'profiles', profiles });
  if (scene === 'agent') sidecar({ t: 'status', state: 'agent', agent });
  else if (scene === 'needs_you') sidecar({ t: 'status', state: 'needs_you', agent: { ...agent, site: 'partner.tiktokshop.com' } });
  else sidecar({ t: 'status', state: 'ready' });
  for (const [ago, text] of [
    [1, 'tiktok-bot connected to Agent'],
    [3, 'Human check solved on partner.tiktokshop.com'],
    [9, 'research-agent connected to Research'],
  ] as const) {
    sidecar({ t: 'activity', at: now - ago * min, text });
  }
}, 300);

await import('../src/main.tsx');
