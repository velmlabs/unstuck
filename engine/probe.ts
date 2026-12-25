// Temporary: compares ways to switch Chrome on real machines. Removed in the next commit.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { findDesktopBrowser, launchDesktopChrome, launchOrdinaryChrome } from './src/desktop/chrome';
const exe = findDesktopBrowser()!.path;
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
async function run(name: string, o: { min: boolean; normal?: boolean; inspect?: boolean }) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'probe-'));
  let step = 1, first = true; const seen: string[] = [];
  const srv = http.createServer((q, r) => {
    const u = new URL(q.url!, 'http://x');
    if (u.pathname === '/seen') seen.push(`${step}:${u.search}`);
    if (u.pathname !== '/page') return void r.end();
    seen.push(`${step}:GET`);
    if (first) r.setHeader('set-cookie', ['a=1', 'b=1; max-age=9999']);
    first = false; r.setHeader('content-type', 'text/html');
    r.end('<script>fetch("/seen?w="+navigator.webdriver+"&c="+document.cookie+"&v="+document.visibilityState)</script>');
  });
  await new Promise<void>((r) => srv.listen(0, '127.0.0.1', r));
  const url = `http://127.0.0.1:${(srv.address() as any).port}/page`;
  const base = { browserPath: exe, profileDir: path.join(tmp, 'p') };
  const sp = (extra: string[]) => ((c: string, a: string[], opt: object) => spawn(c, c === exe ? [...a.filter((x) => o.min || x !== '--start-minimized'), ...extra] : a, opt)) as typeof spawn;
  const cdp = (chrome: any) => { let id = 100; return (method: string, params = {}) => new Promise<any>((res) => { const i = id++; const off = chrome.cdp.onMessage((m: any) => { if (m.id === i) { off(); res(m.result ?? m.error); } }); chrome.cdp.send({ id: i, method, params }); setTimeout(() => res('timeout'), 4000); }); };
  const windows = async (chrome: any) => { const s = cdp(chrome); const t = await s('Target.getTargets'); const out = []; for (const x of t.targetInfos ?? []) if (x.type === 'page' || x.type === 'tab') out.push([x.type, x.url, (await s('Browser.getWindowForTarget', { targetId: x.targetId }))]); return out; };
  try {
    let t: number; const times: number[] = [];
    const c1 = await launchOrdinaryChrome({ ...base, spawn: sp([url]) }); await wait(6000); t = Date.now(); await c1.close(); times.push(Date.now() - t);
    step = 2; const c2 = await launchDesktopChrome({ ...base, downloadsDir: tmp, restoreTabs: true, spawn: sp([]) }); await wait(6000);
    const w2 = await windows(c2);
    if (o.normal) for (const [, , w] of w2 as any) if (w?.windowId) await cdp(c2)('Browser.setWindowBounds', { windowId: w.windowId, bounds: { windowState: 'normal' } });
    if (o.normal) await wait(3000);
    t = Date.now(); await c2.close(); times.push(Date.now() - t);
    step = 3; const files = fs.readdirSync(path.join(tmp, 'p', 'Default', 'Sessions')).join(',');
    if (o.inspect) { const c3 = await launchDesktopChrome({ ...base, downloadsDir: tmp, restoreTabs: true, spawn: sp([]) }); await wait(6000); console.log(name, 'windows in step 3', JSON.stringify(await windows(c3))); await c3.close(); }
    else { const c3 = await launchOrdinaryChrome({ ...base, restoreTabs: true, spawn: sp([]) }); await wait(7000); await c3.close(); }
    console.log('PROBE', name, JSON.stringify({ seen, times, w2, files }));
  } catch (e) { console.log('PROBE', name, 'failed', String(e), seen); } finally { srv.close(); }
}
await Promise.race([wait(170_000), (async () => {
  await run('current', { min: true }); await run('inspect', { min: true, inspect: true });
  await run('not-minimized', { min: false }); await run('normal-before-close', { min: true, normal: true });
})()]);
process.exit(0);
