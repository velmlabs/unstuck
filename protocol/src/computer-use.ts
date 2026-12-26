// Computer-use messages between a controller (an agent or a phone) and Unstuck Desktop. They travel as { k: 'cu', m }.
import { Type } from '@sinclair/typebox';
import { Value } from '@sinclair/typebox/value';

/** The only device a message can name today. */
export const THIS_COMPUTER = 'this-computer';
export const CU_ERRORS = ['busy', 'off', 'not_yours', 'unknown_device', 'no_credits', 'cloud_unreachable', 'too_late', 'bad_message'] as const;
export type CuError = (typeof CU_ERRORS)[number];
/** What the desktop can say, and any other word: a newer desktop can have more. */
type OrLater<T extends string> = T | (string & {});
export type CuState = 'off' | 'offline' | 'ready' | 'working' | 'waiting' | 'busy';

/** `id` names a goal: made by the controller, 8 to 64 of [A-Za-z0-9_-]. `question` names a question. */
export type ControllerMessage = { device: string } & (
  | { t: 'goal'; id: string; goal: string }
  | { t: 'stop' | 'pause' | 'resume'; id: string }
  | { t: 'apps' }
  | { t: 'approve'; question: string; decision: 'once' | 'deny' }
  | { t: 'answer'; question: string; text: string }
  | { t: 'answer'; question: string; outcome: 'done' | 'cant_solve' }
);

export type DesktopMessage = { device: string } & (
  | { t: 'status'; state: OrLater<CuState>; paused: boolean; goal: { id: string; mine: boolean; text?: string } | null }
  | { t: 'activity'; goal: string; at: number; text: string }
  | { t: 'result'; goal: string; ok: boolean; confirmed: boolean; cancelled: boolean; text: string; seconds: number }
  | { t: 'apps'; apps: { name: string; allowed: boolean; commands: boolean }[] }
  | {
      t: 'question';
      question: string;
      kind: 'approval' | 'question' | 'takeover';
      text: string;
      details?: string;
      seconds: number;
      picture?: string;
    }
  | { t: 'question_closed'; question: string; how: 'answered' | 'resolved' | 'cancelled' | 'timed_out' }
  | { t: 'refused'; what: ControllerMessage['t']; id?: string; error: OrLater<CuError> }
);

const oneOf = <T extends string>(...values: T[]) => Type.Union(values.map((v) => Type.Literal(v)));
/** 1 to `max` Unicode code points, none of them half of a surrogate pair, so every language counts the same. */
const chars = (max: number) => new RegExp(`^\\P{Cs}{1,${max}}$`, 'u');
const DEVICE = chars(128);
/** TypeBox counts UTF-16 units, so the lengths of a controller's strings are checked here instead. */
// Every new free string field of a controller message must be listed here, or it has no limit.
const CONTROLLER_LENGTHS: Record<string, RegExp> = { device: DEVICE, goal: chars(4000), question: chars(128), text: chars(4000) };

// Controller messages are strict: they come from outside and make the desktop act.
const sent = <P extends Parameters<typeof Type.Object>[0]>(properties: P) =>
  Type.Object({ device: Type.String(), ...properties }, { additionalProperties: false });
const GoalId = Type.String({ pattern: '^[A-Za-z0-9_-]{8,64}$' });
const Text = Type.String();
/** From the desktop: one of a list that can grow. */
const Word = Type.String({ minLength: 1, maxLength: 128 });

const ControllerSchema = Type.Union([
  sent({ t: Type.Literal('goal'), id: GoalId, goal: Text }),
  sent({ t: oneOf('stop', 'pause', 'resume'), id: GoalId }),
  sent({ t: Type.Literal('apps') }),
  sent({ t: Type.Literal('approve'), question: Text, decision: oneOf('once', 'deny') }),
  sent({ t: Type.Literal('answer'), question: Text, text: Text }),
  sent({ t: Type.Literal('answer'), question: Text, outcome: oneOf('done', 'cant_solve') }),
]);

// Desktop messages allow extra fields, so a newer desktop can say more to an older controller.
const told = <P extends Parameters<typeof Type.Object>[0]>(properties: P) => Type.Object({ device: Type.String(), ...properties });

const DesktopSchema = Type.Union([
  told({
    t: Type.Literal('status'),
    state: Word,
    paused: Type.Boolean(),
    goal: Type.Union([Type.Object({ id: Text, mine: Type.Boolean(), text: Type.Optional(Text) }), Type.Null()]),
  }),
  told({ t: Type.Literal('activity'), goal: Text, at: Type.Number(), text: Text }),
  told({
    t: Type.Literal('result'),
    goal: Text,
    ok: Type.Boolean(),
    confirmed: Type.Boolean(),
    cancelled: Type.Boolean(),
    text: Text,
    seconds: Type.Number(),
  }),
  told({
    t: Type.Literal('apps'),
    apps: Type.Array(Type.Object({ name: Text, allowed: Type.Boolean(), commands: Type.Boolean() })),
  }),
  told({
    t: Type.Literal('question'),
    question: Text,
    kind: oneOf('approval', 'question', 'takeover'),
    text: Text,
    details: Type.Optional(Text),
    seconds: Type.Number(),
    picture: Type.Optional(Text),
  }),
  told({ t: Type.Literal('question_closed'), question: Text, how: oneOf('answered', 'resolved', 'cancelled', 'timed_out') }),
  told({
    t: Type.Literal('refused'),
    what: oneOf('goal', 'stop', 'pause', 'resume', 'apps', 'approve', 'answer'),
    id: Type.Optional(Text),
    error: Word,
  }),
]);

/** Whether `device` is a known one is decided later (error `unknown_device`). */
export function parseControllerMessage(v: unknown): ControllerMessage | null {
  if (!Value.Check(ControllerSchema, v)) return null;
  const fits = Object.entries(v).every(([key, value]) => CONTROLLER_LENGTHS[key]?.test(value as string) ?? true);
  return fits ? (v as ControllerMessage) : null;
}

export function parseDesktopMessage(v: unknown): DesktopMessage | null {
  return Value.Check(DesktopSchema, v) && DEVICE.test(v.device) ? (v as DesktopMessage) : null;
}
