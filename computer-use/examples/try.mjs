#!/usr/bin/env node
// The smallest app at the other end of `plan6 host`, the same for Android, Linux, macOS and Windows. Needs Node 20, nothing else.
//   node examples/try.mjs <settings.toml>            looks only: lists the apps, saves a picture. Needs no keys
//   node examples/try.mjs <settings.toml> "<goal>"   works on the goal and asks you here. Uses the models, so it needs their keys
// PLAN6_BIN is the program, if it is not target/release/plan6.
import { spawn } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const [settings, goal] = process.argv.slice(2);
if (!settings) { console.error('usage: node examples/try.mjs <settings.toml> ["<goal>"]'); process.exit(2); }
const root = fileURLToPath(new URL('..', import.meta.url));
const bin = process.env.PLAN6_BIN ?? resolve(root, 'target/release', process.platform === 'win32' ? 'plan6.exe' : 'plan6');
// Started in this folder, so that paths in the settings count from here.
const plan6 = spawn(bin, ['--config', resolve(settings), 'host'], { cwd: root, stdio: ['pipe', 'pipe', 'inherit'] });
const say = (m) => plan6.stdin.write(`${JSON.stringify(m)}\n`);
let failed = false, bye = false, began = false, left = 2; // the apps and a picture
const leave = (bad) => { failed ||= bad; bye = true; say({ t: 'quit' }); };
const seen = () => { if (--left === 0) leave(false); };
if (!goal) setTimeout(() => { console.error('no picture or list of apps after a minute'); leave(true); }, 60_000).unref();

// Text from the device can hold signs that steer a terminal.
const plain = (s) => s.replace(/[\u0000-\u0009\u000b-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/g, ' ');
const keys = createInterface({ input: process.stdin });
let question = null;
keys.on('line', (l) => {
  if (!question) return;
  const q = question, t = l.trim(); question = null;
  if (q.t === 'approve_request') say({ t: 'approve', id: q.id, decision: t === 'yes' ? 'once' : 'deny' });
  else if (q.kind === 'question') say(t ? { t: 'needs_you_answer', id: q.id, text: t } : { t: 'needs_you_answer', id: q.id, outcome: 'cant_solve' });
  else say({ t: 'needs_you_answer', id: q.id, outcome: t === 'done' ? 'done' : 'cant_solve' });
});

function hear(m) {
  switch (m.t) {
    case 'status':
      if (m.state !== 'ready' || began) return;
      began = true; console.log(`ready: ${m.device}`);
      if (goal) say({ t: 'goal', goal }); else { say({ t: 'apps' }); say({ t: 'watch', on: true }); }
      return;
    case 'apps': console.log(`apps: ${m.apps.map((a) => plain(a.name) + (a.allowed ? ' (allowed)' : '')).join(', ')}`); return seen();
    case 'picture':
      say({ t: 'drawn', n: m.n }); if (m.n > 1) return;
      writeFileSync('screen.jpg', Buffer.from(m.jpeg, 'base64')); console.log(`picture: screen.jpg, the screen is ${m.w} x ${m.h}`); return seen();
    case 'activity': return console.log(`  ${plain(m.text)}`);
    case 'approve_request': question = m; return console.log(`\n${plain(m.text)}\n${plain(m.details)}\nType yes to allow it once, anything else for no:`);
    case 'needs_you': question = m; return console.log(`\n${plain(m.text)}\n${m.kind === 'question' ? 'Your answer:' : 'Do it on the device, then type done:'}`);
    case 'closed': if (question?.id === m.id) { question = null; console.log(`(no longer needed: ${m.how})`); } return;
    case 'result': console.log(`\n${m.ok ? (m.confirmed ? 'Done' : 'Perhaps done, not confirmed') : 'Not done'}: ${plain(m.text)}\n${m.seconds} s, $${m.dollars}`); return leave(!m.ok);
    case 'error': console.error(`${m.error}: ${plain(m.detail)}`); if (m.error === 'device') leave(true); return;
    default: // later versions may say more
  }
}
process.on('SIGINT', () => { if (bye) process.exit(130); say({ t: 'stop_agent' }); leave(true); });
createInterface({ input: plan6.stdout }).on('line', (l) => hear(JSON.parse(l)));
plan6.stdin.on('error', () => {});
plan6.on('error', (e) => { console.error(`${bin}: ${e.message}. Build it first: cargo build --release`); process.exit(1); });
plan6.on('close', (code) => process.exit(failed || !bye ? code || 1 : 0));
