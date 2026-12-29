#!/usr/bin/env node
// Stands in for `plan6 host`: the same messages without a device, models or keys. For building and testing the app only.
//   node fake-plan6.mjs [--config file] host        PLAN6_FAKE_MS=300 is the pause between steps
// What it does depends on words in the goal:
//   "ask"         asks a question first             "help"       needs the person on the device
//   "unsure"      ends without having seen it done  "models"     no key for the model
//   "permission"  the device can't be reached       "crash"      ends by itself, with a reason on stderr
//   "save"        asks for something that can be allowed for good, unless that was done before for the same `from`
//   "guess"       asks before its plan whether the agent may see texts that are hidden by a guess
//   "late"        says only after a stop what it did and asks, as messages that were on their way; plan6 itself stops at once
//   anything else: plans, asks for approval, finishes
import { createInterface } from 'node:readline';

if (process.argv.at(-1) !== 'host') { console.error('usage: fake-plan6.mjs [--config file] host'); process.exit(2); }
const STEP = Number(process.env.PLAN6_FAKE_MS ?? 300);
const PICTURE = '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAP//////////////////////////////////////////////////////////////////////////////////////wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==';
const device = { darwin: 'macos', win32: 'windows' }[process.platform] ?? 'linux';
const now = { state: 'offline', goal: null, paused: false, watching: false, takeover: false };
let busy = true, stopped = false, asked = 0, open = null, told = '', sent = 0, resume = null, streaming = null;
const permits = []; let lastPermit = 0; // gone when this ends; plan6 keeps them in a file

const say = (m) => process.stdout.write(`${JSON.stringify(m)}\n`);
const error = (code, detail) => say({ t: 'error', error: code, detail });
const status = (change = {}) => {
  Object.assign(now, change);
  const m = { t: 'status', protocol: 1, state: now.state, device, goal: now.goal, paused: now.paused, watching: now.watching, takeover: now.takeover || now.paused };
  if (JSON.stringify(m) !== told) { told = JSON.stringify(m); say(m); }
};
const activity = (text) => say({ t: 'activity', at: Date.now(), text });
const wait = () => new Promise((r) => setTimeout(r, STEP));
const step = async () => { await wait(); while (now.paused && !stopped) await new Promise((r) => (resume = r)); if (stopped) throw new Error('stopped'); };

/** Puts a question and waits. Like plan6, the question comes before the status that goes with it. */
function ask(m) {
  const id = `fake-${++asked}`;
  say({ ...m, id, seconds: 600 });
  return new Promise((done) => {
    open = { id, m, end(how, answer) { open = null; say({ t: 'closed', id, how }); status({ state: now.goal ? 'agent' : 'ready', takeover: false }); done(answer); } };
    status({ state: 'needs_you', takeover: m.kind === 'takeover' });
  });
}
const result = (ok, text, more = {}) => { busy = false; now.goal = null; say({ t: 'result', ok, confirmed: ok, cancelled: false, text, seconds: 1, dollars: 0, ...more }); };

async function goal(text, from) {
  const has = (w) => text.toLowerCase().includes(w);
  if (has('permission')) {
    error('device', 'System Settings > Privacy & Security > Accessibility: switch on the app that starts plan6, then start it again');
    result(false, 'the device cannot be reached'); return status({ state: 'offline' });
  }
  status({ state: 'agent', goal: text });
  if (has('models')) { error('models', 'CLOUDFLARE_API_TOKEN is not set'); result(false, 'CLOUDFLARE_API_TOKEN is not set'); return status({ state: 'ready' }); }
  activity(`Goal: ${text}`);
  try {
    if (has('guess')) {
      activity('Asks you: stop hiding these texts');
      const yes = await ask({ t: 'approve_request', text: 'Allow plan6 to stop hiding these texts?', details: 'The agent wants to stop hiding these texts\nin notes\n\nWhy you are asked:\n  you once copied something that came up there, and plan6 cannot tell any more which text it was\n\nText on the screen:\n  PIN 4711\n  Buy milk\n' });
      if (stopped) throw new Error('stopped');
      if (yes) activity('You allowed: stop hiding these texts');
      await step(); activity('Planned 1 step'); result(true, 'Done.'); return status({ state: 'ready' });
    }
    // What was on its way when the stop came: the app must not count or show it as something new.
    if (has('late')) await new Promise((stop) => { resume = stop; });
    await (has('late') ? wait() : step()); activity('Planned 2 steps');
    if (has('late')) { activity('Did: open notes'); await Promise.all([ask({ t: 'approve_request', text: 'Allow plan6 to tap "Send"?', details: '' }), wait().then(() => open?.end('cancelled', null))]); throw new Error('stopped'); }
    await step(); if (has('crash')) { console.error('plan6: made up failure'); process.exit(1); }
    activity('Did: open notes');
    if (has('ask')) { const a = await ask({ t: 'needs_you', kind: 'question', text: 'Which note do you mean?' }); if (stopped || a === null) throw new Error('stopped'); activity(`Your answer: ${a}`); }
    if (has('help')) { const a = await ask({ t: 'needs_you', kind: 'takeover', text: 'Please sign in, then press Done.' }); if (stopped || a === null) throw new Error('stopped'); }
    if (has('save')) {
      const line = 'tap "Save" in notes, whatever text is there'; const p = permits.find((x) => x.from === from && x.text === line && x.today < x.most);
      await step(); let yes = true;
      if (p) { p.today++; activity('By your standing permission: tap "Save"'); }
      else { activity('Asks you: tap "Save"'); yes = await ask({ t: 'approve_request', text: 'Allow plan6 to tap "Save"?', picture: PICTURE, details: 'The agent wants to tap "Save"\nin notes\n\nWhy you are asked:\n  the planning model marked it\n\nText on the screen:\n  Text: Buy milk\n', always: { text: line } }); }
      if (stopped) throw new Error('stopped');
      if (typeof yes === 'object') { const old = permits.find((x) => x.from === from && x.text === line); if (old) old.most = yes.most; else permits.push({ id: ++lastPermit, from, text: line, most: yes.most, today: 0 }); }
      if (!yes) result(false, 'you did not allow it: tap "Save"'); else { if (!p) activity('You allowed: tap "Save"'); await step(); activity('Did: tap "Save"'); result(true, 'The note was saved.'); }
      return status({ state: 'ready' });
    }
    await step(); activity('Asks you: tap "Send"');
    const yes = await ask({ t: 'approve_request', text: 'Allow plan6 to tap "Send"?', picture: PICTURE,
      details: 'The agent wants to tap "Send"\nin notes\n\nWhy you are asked:\n  "Send" contains "send"\n\nText on the screen:\n  Email address: rina@example.com\n  Text: <b>not HTML</b> <img src=x onerror=alert(1)>\n' });
    if (stopped) throw new Error('stopped');
    if (!yes) result(false, 'you did not allow it: tap "Send"');
    else { activity('You allowed: tap "Send"'); await step(); activity('Did: tap "Send" (approved by the owner)'); result(true, 'The note was shared.', { confirmed: !has('unsure') }); }
  } catch { result(false, 'stopped by the owner', { cancelled: stopped }); }
  status({ state: 'ready' });
}

const answer = (id, kinds, how, value) => (open?.id === id && kinds.includes(open.m.kind ?? 'approval') ? open.end(how, value) : error('too_late', 'that question is not open'));
const begin = (work) => { if (busy) return error('busy', 'something else is still going on'); busy = true; stopped = false; void work(); };
const whose = (f) => typeof f === 'string' && [...f].length >= 1 && [...f].length <= 64;
const list = () => say({ t: 'permits', permits });
const forget = (f) => { for (let k = permits.length - 1; k >= 0; k--) if (f(permits[k])) permits.splice(k, 1); list(); };
function take(m) {
  switch (m?.t) {
    case 'goal': return typeof m.goal === 'string' && m.goal.trim() ? (m.from == null || whose(m.from) ? begin(() => goal(m.goal.trim(), m.from ?? null)) : error('bad_message', 'from must have 1 to 64 characters')) : error('bad_message', 'the goal is empty');
    case 'permits': return list();
    case 'permit_remove': return forget((x) => String(x.id) === String(m.id));
    case 'permits_forget': return whose(m.from) ? forget((x) => x.from === m.from) : error('bad_message', 'from must have 1 to 64 characters');
    case 'approve':
      if (m.decision === 'always' && open?.id === m.id) {
        const most = m.most ?? 20; if (!open.m.always) return error('bad_message', 'this can only be allowed once');
        return Number.isInteger(most) && most >= 1 && most <= 200 ? answer(m.id, ['approval'], 'answered', { most }) : error('bad_message', 'most must be a whole number from 1 to 200');
      }
      if (m.decision === 'always') return error('too_late', 'that question is not open');
      return ['once', 'deny'].includes(m.decision) ? answer(m.id, ['approval'], 'answered', m.decision === 'once') : error('bad_message', 'decision must be once, always or deny');
    case 'needs_you_answer':
      if (typeof m.text === 'string' && m.text && !m.outcome) return answer(m.id, ['question'], 'answered', m.text);
      if (m.outcome === 'done') return answer(m.id, ['takeover'], 'resolved', true);
      if (m.outcome === 'cant_solve') return answer(m.id, ['question', 'takeover'], 'cancelled', null);
      return error('bad_message', 'outcome must be done or cant_solve, or text must be given');
    case 'takeover': return begin(async () => { await ask({ t: 'needs_you', kind: 'takeover', text: 'You asked for it.' }); busy = false; status({ state: 'ready' }); });
    case 'apps': return begin(async () => { busy = false; say({ t: 'apps', apps: [{ name: 'Notes', allowed: true, commands: false }, { name: 'Terminal', allowed: false, commands: true }] }); });
    case 'stop_agent': if (busy) { stopped = true; open?.end('cancelled', null); resume?.(); } return;
    case 'pause': return status({ paused: true });
    case 'resume': status({ paused: false }); return resume?.();
    case 'watch': {
      clearInterval(streaming); sent = 0; status({ watching: m.on === true });
      const show = () => say({ t: 'picture', n: ++sent, w: 1280, h: 800, jpeg: PICTURE });
      if (m.on) { show(); say({ t: 'fields', fields: [{ x: 349, y: 53, w: 544, h: 34, kind: 'text' }] }); say({ t: 'focus', kind: null }); streaming = setInterval(show, 1000); }
      return;
    }
    case 'drawn': case 'mouse': case 'wheel': case 'key': case 'text': return;
    case 'quit': return process.exit(0);
    default: return error('bad_message', 'unknown or incomplete message');
  }
}
createInterface({ input: process.stdin }).on('line', (l) => { if (!l.trim()) return; let m; try { m = JSON.parse(l); } catch { return error('bad_message', 'that is not JSON'); } take(m); }).on('close', () => process.exit(0));
busy = false; status({ state: 'ready' });
