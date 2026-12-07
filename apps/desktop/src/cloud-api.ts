// Typed Bearer client for Unstuck Cloud management endpoints.
import { CLOUD_ORIGIN } from './auth';

export type CloudHistoryState = 'running' | 'opened' | 'not_opened';
export type CloudPlan = 'basic' | 'pro' | 'scale';

export interface CloudKeyInfo {
  id: string;
  name: string;
  prefix: string;
  createdAt: number;
  lastUsedAt: number | null;
  revokedAt: number | null;
  canAlert: boolean;
}

export interface CloudHistoryAlert {
  channel: string;
  status: string;
}

export interface CloudHistoryItem {
  sessionId: string;
  openedAt: number;
  keyId: string;
  keyName: string | null;
  state: CloudHistoryState;
  durationMs: number | null;
  charge: 'free' | 'credit' | 'unpaid' | null;
  alerts: CloudHistoryAlert[];
}

export interface CloudHistoryPage {
  takeovers: CloudHistoryItem[];
  next: string | null;
  retentionDays: number;
}

export interface CloudTakeoverStats {
  days: number;
  started: boolean;
  totals: { takeovers: number; opened: number; notOpened: number; running: number };
  medianOpenedMs: number | null;
  daily: { date: string; opened: number; notOpened: number }[];
  byKey: { keyId: string; keyName: string | null; takeovers: number; opened: number }[];
}

export interface CloudRelayUsage {
  bytes: number;
  capBytes: number;
}

export type CloudDeviceKind = 'phone' | 'browser' | 'android' | 'desktop';

export interface CloudDeviceInfo {
  id: string;
  label: string;
  createdAt: number;
  lastSeenAt: number;
  push: boolean;
  telegram: boolean;
  pushSubscribed: boolean;
  telegramLinked: boolean;
  telegramAnyBrowser?: boolean;
  app?: boolean;
  appRegistered?: boolean;
  kind?: CloudDeviceKind;
  platform?: string;
  online?: boolean;
  connectedAgent?: string | null;
}

export interface CloudPairingCode {
  code: string;
  display: string;
  url: string;
  expiresAt: number;
}

export interface CloudDeviceTestResult {
  channel: string;
  status: string;
}

export interface CloudBilling {
  month: string;
  freeUsed: number;
  freeLimit: number;
  credits: number;
  purchases: {
    orderId: string;
    pack: 'p500' | 'p2500';
    credits: number;
    amountCents: number;
    currency: string;
    createdAt: number;
    refundedAt: number | null;
  }[];
  recent: { sessionId: string; openedAt: number; charge: 'free' | 'credit' | 'unpaid' | null; durationMs: number | null }[];
  plan: CloudPlan | null;
  subscriptionStatus: string | null;
  emailsUsed: number;
  emailQuota: number;
  relayUsage?: CloudRelayUsage;
}

export class AuthRevokedError extends Error {
  constructor(message = 'Your session was revoked or expired.') {
    super(message);
    this.name = 'AuthRevokedError';
  }
}

export interface CloudApi {
  getHistoryStats(tzOffsetMinutes?: number): Promise<CloudTakeoverStats>;
  getHistory(q?: { before?: string | null; key?: string; state?: string }): Promise<CloudHistoryPage>;
  listKeys(): Promise<CloudKeyInfo[]>;
  createKey(name: string): Promise<{ id?: string; key: string }>;
  updateKey(id: string, patch: { name?: string; canAlert?: boolean }): Promise<void>;
  revokeKey(id: string): Promise<void>;
  getBilling(): Promise<CloudBilling>;
  startCheckout(pack: 'p500' | 'p2500'): Promise<string>;
  startPlanCheckout(plan: CloudPlan): Promise<string>;
  getPortalUrl(): Promise<string | null>;
  renameSelf(name: string): Promise<{ id: string; name: string }>;
  deleteSelf(desktopToken: string): Promise<void>;
  listDevices(): Promise<CloudDeviceInfo[]>;
  renameDevice(id: string, label: string): Promise<void>;
  deleteDevice(id: string): Promise<void>;
  testDevice(id: string): Promise<CloudDeviceTestResult[]>;
  createPairingCode(): Promise<CloudPairingCode>;
}

export interface CloudApiOptions {
  token: string;
  baseUrl?: string;
  fetchFn?: typeof fetch;
  onUnauthorized?: () => void;
}

export function createCloudApi(opts: CloudApiOptions): CloudApi {
  const baseUrl = (opts.baseUrl ?? CLOUD_ORIGIN).replace(/\/$/, '');
  const fetchFn = opts.fetchFn ?? fetch;

  async function request<T>(path: string, init: RequestInit = {}, overrideToken?: string): Promise<T> {
    const headers = new Headers(init.headers);
    headers.set('authorization', `Bearer ${overrideToken ?? opts.token}`);
    if (init.body && !headers.has('content-type')) {
      headers.set('content-type', 'application/json');
    }

    const res = await fetchFn(`${baseUrl}${path}`, { ...init, headers });
    if (res.status === 401) {
      opts.onUnauthorized?.();
      throw new AuthRevokedError();
    }
    if (res.status === 204) {
      return undefined as T;
    }
    const body = (await res.json().catch(() => null)) as Record<string, unknown> | null;
    if (!res.ok) {
      const msg = typeof body?.error === 'string' ? body.error : `Request failed (${res.status})`;
      throw new Error(msg);
    }
    return body as T;
  }

  return {
    getHistoryStats(tzOffsetMinutes = new Date().getTimezoneOffset()) {
      return request<CloudTakeoverStats>(`/api/v1/history/stats?tz=${encodeURIComponent(String(tzOffsetMinutes))}`);
    },

    getHistory(q = {}) {
      const params = new URLSearchParams();
      if (q.before) params.set('before', q.before);
      if (q.key) params.set('key', q.key);
      if (q.state) params.set('state', q.state);
      const qs = params.toString();
      return request<CloudHistoryPage>(`/api/v1/history${qs ? `?${qs}` : ''}`);
    },

    async listKeys() {
      const res = await request<{ keys: CloudKeyInfo[] }>('/api/v1/keys');
      return res.keys;
    },

    createKey(name: string) {
      return request<{ id?: string; key: string }>('/api/v1/keys', {
        method: 'POST',
        body: JSON.stringify({ name }),
      });
    },

    async updateKey(id: string, patch: { name?: string; canAlert?: boolean }) {
      await request(`/api/v1/keys/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body: JSON.stringify(patch),
      });
    },

    async revokeKey(id: string) {
      await request(`/api/v1/keys/${encodeURIComponent(id)}`, { method: 'DELETE' });
    },

    getBilling() {
      return request<CloudBilling>('/api/v1/billing');
    },

    async startCheckout(pack: 'p500' | 'p2500') {
      const res = await request<{ url?: string }>('/api/v1/billing/checkout', {
        method: 'POST',
        body: JSON.stringify({ pack }),
      });
      if (!res.url) throw new Error('checkout_failed');
      return res.url;
    },

    async startPlanCheckout(plan: CloudPlan) {
      const res = await request<{ url?: string }>('/api/v1/billing/plan-checkout', {
        method: 'POST',
        body: JSON.stringify({ plan }),
      });
      if (!res.url) throw new Error('checkout_failed');
      return res.url;
    },

    async getPortalUrl() {
      const res = await request<{ url?: string } | null>('/api/v1/billing/portal');
      return typeof res?.url === 'string' ? res.url : null;
    },

    renameSelf(name: string) {
      return request<{ id: string; name: string }>('/api/v1/desktop/self', {
        method: 'PATCH',
        body: JSON.stringify({ name }),
      });
    },

    async deleteSelf(desktopToken: string) {
      await request('/api/v1/desktop/self', { method: 'DELETE' }, desktopToken);
    },

    async listDevices() {
      const res = await request<{ devices: CloudDeviceInfo[] }>('/api/v1/devices');
      return res.devices;
    },

    async renameDevice(id: string, label: string) {
      await request(`/api/v1/devices/${encodeURIComponent(id)}`, {
        method: 'PATCH',
        body: JSON.stringify({ label }),
      });
    },

    async deleteDevice(id: string) {
      await request(`/api/v1/devices/${encodeURIComponent(id)}`, { method: 'DELETE' });
    },

    async testDevice(id: string) {
      const res = await request<{ results: CloudDeviceTestResult[] }>(`/api/v1/devices/${encodeURIComponent(id)}/test`, {
        method: 'POST',
      });
      return res.results;
    },

    createPairingCode() {
      return request<CloudPairingCode>('/api/v1/devices/pairing-codes', {
        method: 'POST',
      });
    },
  };
}
