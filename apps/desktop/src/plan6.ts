// What `plan6 host` says and understands, version 1. Meaning of each message: unstuck-desktop.md (docs/ in the Plan6 repository).
// check.mjs holds these types against a recorded conversation and against fake-plan6.mjs.

export type Plan6State = 'ready' | 'agent' | 'needs_you' | 'offline';
export type Plan6Device = 'android' | 'linux' | 'macos' | 'windows';
export type Plan6Closed = 'answered' | 'resolved' | 'cancelled' | 'timed_out';
export type Plan6ErrorCode = 'busy' | 'bad_message' | 'too_late' | 'device' | 'models' | 'failed';
export type Plan6FieldKind = 'text' | 'email' | 'password' | 'otp';
export interface Plan6Field { x: number; y: number; w: number; h: number; kind: Plan6FieldKind }
export interface Plan6App { name: string; allowed: boolean; commands: boolean }

/** `from` is the id the app gave with the goal, null for the person's own. */
export interface Plan6Permit { id: number; from: string | null; text: string; most: number; today: number }

export type Plan6ToApp =
  | { t: 'status'; protocol: number; state: Plan6State; device: Plan6Device; goal: string | null; paused: boolean; watching: boolean; takeover: boolean }
  | { t: 'approve_request'; id: string; text: string; details: string; seconds: number; picture?: string; always?: { text: string } }
  | { t: 'permits'; permits: Plan6Permit[] }
  | { t: 'needs_you'; id: string; kind: 'question' | 'takeover'; text: string; seconds: number }
  | { t: 'closed'; id: string; how: Plan6Closed }
  | { t: 'activity'; at: number; text: string }
  | { t: 'result'; ok: boolean; confirmed: boolean; cancelled: boolean; text: string; seconds: number; dollars: number }
  | { t: 'apps'; apps: Plan6App[] }
  | { t: 'picture'; n: number; w: number; h: number; jpeg: string }
  | { t: 'fields'; fields: Plan6Field[] }
  | { t: 'focus'; kind: Plan6FieldKind | null; field?: Plan6Field }
  | { t: 'error'; error: Plan6ErrorCode; detail: string };

/** Only Rust sends `quit`. `stop_copy` is for Rust itself: the engine knows nothing of copies. */
export type AppToPlan6 =
  | { t: 'goal'; goal: string; from?: string }
  | { t: 'approve'; id: string; decision: 'once' | 'deny' }
  | { t: 'approve'; id: string; decision: 'always'; most?: number }
  | { t: 'permits' }
  | { t: 'permit_remove'; id: number }
  | { t: 'permits_forget'; from: string }
  | { t: 'needs_you_answer'; id: string; text: string }
  | { t: 'needs_you_answer'; id: string; outcome: 'done' | 'cant_solve' }
  | { t: 'stop_agent' | 'stop_copy' | 'pause' | 'resume' | 'takeover' | 'apps' | 'quit' }
  | { t: 'watch'; on: boolean }
  | { t: 'drawn'; n: number }
  | { t: 'mouse'; action: 'down' | 'up' | 'move'; x: number; y: number; button: 'left' | 'right' | 'middle' | 'none' }
  | { t: 'wheel'; x: number; y: number; dx: number; dy: number }
  | { t: 'key'; action: 'down' | 'up'; key: string; text?: string; modifiers: number }
  | { t: 'text'; text: string };

type Test = (v: unknown) => boolean;
const str: Test = (v) => typeof v === 'string';
const id: Test = (v) => typeof v === 'string' && v.length > 0;
const bool: Test = (v) => typeof v === 'boolean';
const num: Test = (v) => typeof v === 'number' && Number.isFinite(v);
const of = (...l: unknown[]): Test => (v) => l.includes(v);
const or = (...l: Test[]): Test => (v) => l.some((f) => f(v));
const list = (f: Test): Test => (v) => Array.isArray(v) && v.every(f);
const missing: Test = (v) => v === undefined;
const obj = (shape: Record<string, Test>): Test => (v) =>
  !!v && typeof v === 'object' && !Array.isArray(v) && Object.entries(shape).every(([k, f]) => f((v as Record<string, unknown>)[k]));

const kind = of('text', 'email', 'password', 'otp');
const field = obj({ x: num, y: num, w: num, h: num, kind });
const SHAPES: Record<Plan6ToApp['t'], Test> = {
  status: obj({ protocol: num, state: of('ready', 'agent', 'needs_you', 'offline'), device: of('android', 'linux', 'macos', 'windows'), goal: or(str, of(null)), paused: bool, watching: bool, takeover: bool }),
  approve_request: obj({ id, text: str, details: str, seconds: num, picture: or(str, missing), always: or(obj({ text: str }), missing) }),
  permits: obj({ permits: list(obj({ id: num, from: or(str, of(null)), text: str, most: num, today: num })) }),
  needs_you: obj({ id, kind: of('question', 'takeover'), text: str, seconds: num }),
  closed: obj({ id, how: of('answered', 'resolved', 'cancelled', 'timed_out') }),
  activity: obj({ at: num, text: str }),
  result: obj({ ok: bool, confirmed: bool, cancelled: bool, text: str, seconds: num, dollars: num }),
  apps: obj({ apps: list(obj({ name: str, allowed: bool, commands: bool })) }),
  picture: obj({ n: num, w: num, h: num, jpeg: str }),
  fields: obj({ fields: list(field) }),
  focus: obj({ kind: or(kind, of(null)), field: or(field, missing) }),
  error: obj({ error: of('busy', 'bad_message', 'too_late', 'device', 'models', 'failed'), detail: str }),
};

/** False for types this version doesn't know: ignore those, later versions may add some. More fields than these are fine. */
export function isPlan6Event(v: unknown): v is Plan6ToApp {
  const t = (v as { t?: unknown } | null | undefined)?.t;
  return typeof t === 'string' && Object.hasOwn(SHAPES, t) && SHAPES[t as Plan6ToApp['t']](v);
}
