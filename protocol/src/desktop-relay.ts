// Unstuck Desktop relay wire protocol: host/agent socket control frames, limits, errors, and channel plaintext envelope.
import { Type } from '@sinclair/typebox';
import { Value } from '@sinclair/typebox/value';
import type { HumanCheck } from './guard';

export const DESKTOP_SUBPROTOCOL = 'unstuck-desktop.1';
export const DESKTOP_TOKEN_PREFIX = 'dtok.';
export const DESKTOP_SECRET_PREFIX = 'dsec.';

export const DESKTOP_LIMITS = {
  chunkMax: 262144 + 64,
  idleMs: 600_000,
  heartbeatMs: 30_000,
  graceMs: 30_000,
  bytesPerWindow: 64 * 1024 * 1024,
  byteWindowMs: 10_000,
  approvalMs: 120_000,
} as const;

export const DESKTOP_ERRORS = [
  'desktop_offline',
  'desktop_busy',
  'desktop_denied',
  'desktop_not_approved',
  'desktop_stopped',
  'desktop_required',
  'relay_quota_exceeded',
  'chrome_missing',
] as const;
export type DesktopError = (typeof DESKTOP_ERRORS)[number];

export type RelayToHost =
  | {
      t: 'agent';
      sessionId: string;
      /** Stable id of the agent's key (Cloud api_keys.id, relay-node key hash); "Always allow" is stored per keyId + profile. */
      keyId: string;
      keyName: string;
      keyHint: string;
      agentPublicKey: string;
      credential: string;
      profile?: string;
    }
  | { t: 'agent_gone'; sessionId: string; reason: string }
  | { t: 'ping' };

export type HostToRelay =
  | { t: 'accept'; sessionId: string }
  | { t: 'refuse'; sessionId: string; error: DesktopError; detail?: string }
  | { t: 'pong' }
  | { t: 'end'; sessionId: string; error: DesktopError };

export type RelayToDesktopAgent =
  | { t: 'ready' }
  | { t: 'closed'; error: DesktopError; detail?: string };

export type DesktopPlaintext =
  | { k: 'cdp'; m: object }
  | { k: 'rpc'; m: object }
  | { k: 'event'; name: 'human_check'; check: HumanCheck; viewerUrl?: string };
export type DesktopChannelMessage = DesktopPlaintext;

const strict = { additionalProperties: false } as const;
const NonEmptyId = Type.String({ minLength: 1, maxLength: 128 });
const DesktopErrorSchema = Type.Union(DESKTOP_ERRORS.map((e) => Type.Literal(e)));
const JsonObjectSchema = Type.Record(Type.String(), Type.Unknown());

const HumanCheckSchema = Type.Object(
  {
    kind: Type.Union([
      Type.Literal('challenge'),
      Type.Literal('approval'),
      Type.Literal('login'),
      Type.Literal('2fa'),
      Type.Literal('ask'),
    ]),
    vendor: Type.Optional(
      Type.Union([
        Type.Literal('cloudflare'),
        Type.Literal('recaptcha'),
        Type.Literal('hcaptcha'),
        Type.Literal('generic'),
      ]),
    ),
    ruleId: Type.String(),
    evidence: Type.Array(Type.String()),
    url: Type.String(),
    site: Type.String(),
  },
  strict,
);

const RelayToHostSchema = Type.Union([
  Type.Object(
    {
      t: Type.Literal('agent'),
      sessionId: NonEmptyId,
      keyId: NonEmptyId,
      keyName: Type.String({ maxLength: 256 }),
      keyHint: Type.String({ maxLength: 64 }),
      agentPublicKey: Type.String({ minLength: 1, maxLength: 256 }),
      credential: Type.String({ minLength: 1, maxLength: 256 }),
      profile: Type.Optional(Type.String({ maxLength: 128 })),
    },
    strict,
  ),
  Type.Object(
    {
      t: Type.Literal('agent_gone'),
      sessionId: NonEmptyId,
      reason: Type.String({ maxLength: 512 }),
    },
    strict,
  ),
  Type.Object({ t: Type.Literal('ping') }, strict),
]);

const HostToRelaySchema = Type.Union([
  Type.Object({ t: Type.Literal('accept'), sessionId: NonEmptyId }, strict),
  Type.Object(
    {
      t: Type.Literal('refuse'),
      sessionId: NonEmptyId,
      error: DesktopErrorSchema,
      detail: Type.Optional(Type.String({ maxLength: 512 })),
    },
    strict,
  ),
  Type.Object({ t: Type.Literal('pong') }, strict),
  Type.Object(
    {
      t: Type.Literal('end'),
      sessionId: NonEmptyId,
      error: DesktopErrorSchema,
    },
    strict,
  ),
]);

const RelayToDesktopAgentSchema = Type.Union([
  Type.Object({ t: Type.Literal('ready') }, strict),
  Type.Object(
    {
      t: Type.Literal('closed'),
      error: DesktopErrorSchema,
      detail: Type.Optional(Type.String({ maxLength: 512 })),
    },
    strict,
  ),
]);

const DesktopPlaintextSchema = Type.Union([
  Type.Object({ k: Type.Literal('cdp'), m: JsonObjectSchema }, strict),
  Type.Object({ k: Type.Literal('rpc'), m: JsonObjectSchema }, strict),
  Type.Object(
    {
      k: Type.Literal('event'),
      name: Type.Literal('human_check'),
      check: HumanCheckSchema,
      viewerUrl: Type.Optional(Type.String()),
    },
    strict,
  ),
]);

function parse<T>(schema: Parameters<typeof Value.Check>[0], raw: string): T | null {
  let v: unknown;
  try {
    v = JSON.parse(raw);
  } catch {
    return null;
  }
  return Value.Check(schema, v) ? (v as T) : null;
}

export const parseRelayToHost = (raw: string) => parse<RelayToHost>(RelayToHostSchema, raw);
export const parseHostToRelay = (raw: string) => parse<HostToRelay>(HostToRelaySchema, raw);
export const parseRelayToDesktopAgent = (raw: string) => parse<RelayToDesktopAgent>(RelayToDesktopAgentSchema, raw);
export const parseDesktopPlaintext = (raw: string) => parse<DesktopPlaintext>(DesktopPlaintextSchema, raw);
