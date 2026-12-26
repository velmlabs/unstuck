// Unstuck Desktop relay wire protocol: host/agent socket control frames, limits, errors, and channel plaintext envelope.
import { Type } from '@sinclair/typebox';
import { Value } from '@sinclair/typebox/value';
import type { DesktopPurpose } from './desktop-keyed';
import type { HumanCheck } from './guard';

export const DESKTOP_SUBPROTOCOL = 'unstuck-desktop.1';
/** Tagged frames, the keyed and purpose hints, and `admitted`. */
export const DESKTOP_SUBPROTOCOL_2 = 'unstuck-desktop.2';
export type DesktopProtocolVersion = 1 | 2;
export const desktopSubprotocol = (v: DesktopProtocolVersion): string => (v === 2 ? DESKTOP_SUBPROTOCOL_2 : DESKTOP_SUBPROTOCOL);
/** The newest version among the offered subprotocols, or null when none is one of ours. */
export function pickDesktopProtocol(offered: string[]): DesktopProtocolVersion | null {
  if (offered.includes(DESKTOP_SUBPROTOCOL_2)) return 2;
  return offered.includes(DESKTOP_SUBPROTOCOL) ? 1 : null;
}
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
  confirmMs: 10_000,
  admitMs: 160_000,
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
  'device_key_not_accepted',
  'desktop_too_old',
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
      /** Version 2 only, as are `purpose` and `channel`. */
      keyed?: boolean;
      purpose?: DesktopPurpose;
      /** Tags this session's binary frames on the host socket (see tagFrame); 1 to 2^32-1. */
      channel?: number;
    }
  | { t: 'agent_gone'; sessionId: string; reason: string }
  | { t: 'ping' };

export type HostToRelay =
  | { t: 'accept'; sessionId: string }
  | { t: 'admitted'; sessionId: string }
  | { t: 'refuse'; sessionId: string; error: DesktopError; detail?: string }
  | { t: 'pong' }
  | { t: 'end'; sessionId: string; error: DesktopError };

export type RelayToDesktopAgent =
  | { t: 'ready' }
  | { t: 'closed'; error: DesktopError; detail?: string };

export type DesktopPlaintext =
  | { k: 'cdp'; m: object }
  | { k: 'rpc'; m: object }
  | { k: 'event'; name: 'human_check'; check: HumanCheck; viewerUrl?: string }
  | { k: 'gate'; state: 'waiting' | 'open' }
  /** Computer use. `m` is checked by parseControllerMessage or parseDesktopMessage, not here. */
  | { k: 'cu'; m: object };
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
      keyed: Type.Optional(Type.Boolean()),
      purpose: Type.Optional(Type.Union([Type.Literal('browser'), Type.Literal('computer-use')])),
      channel: Type.Optional(Type.Integer({ minimum: 1, maximum: 0xffffffff })),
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
  Type.Object({ t: Type.Literal('admitted'), sessionId: NonEmptyId }, strict),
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
  Type.Object({ k: Type.Literal('gate'), state: Type.Union([Type.Literal('waiting'), Type.Literal('open')]) }, strict),
  Type.Object({ k: Type.Literal('cu'), m: JsonObjectSchema }, strict),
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

/** A version 2 binary frame on the host socket: 4 bytes of channel number, big-endian, then the chunk. Throws outside 1 to 2^32-1. */
export function tagFrame(channel: number, chunk: Uint8Array): Uint8Array {
  if (!Number.isInteger(channel) || channel < 1 || channel > 0xffffffff) throw new RangeError('channel must be 1 to 2^32-1');
  const frame = new Uint8Array(4 + chunk.length);
  new DataView(frame.buffer).setUint32(0, channel);
  frame.set(chunk, 4);
  return frame;
}

/** Null for a frame shorter than 5 bytes or with channel 0. The chunk is a view into the frame. */
export function untagFrame(frame: Uint8Array): { channel: number; chunk: Uint8Array } | null {
  if (frame.length < 5) return null;
  const channel = new DataView(frame.buffer, frame.byteOffset).getUint32(0);
  return channel ? { channel, chunk: frame.subarray(4) } : null;
}
