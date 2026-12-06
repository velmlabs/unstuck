// Spike verifying that two separate CDP sessions on the same target can both call Fetch.enable
// and chain Fetch.requestPaused interceptors in real Chrome.
// Run manually with: UNSTUCK_SPIKE=1 pnpm --filter @velmlabs/unstuck-engine test -- desktop/fetch-chain.spike
import fs from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import { findDesktopBrowser, launchDesktopChrome } from '../../src/desktop/chrome';
import { createDesktopProxy } from '../../src/desktop/proxy';

describe('two-session Fetch.enable chaining spike', () => {
  it.skipIf(process.env.UNSTUCK_SPIKE !== '1')(
    'delivers Fetch.requestPaused to both engine and agent sessions on the same target',
    async () => {
      const browser = findDesktopBrowser();
      if (!browser) throw new Error('No desktop Chrome/Edge found for spike');

      const server = http.createServer((_req, res) => {
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end('<h1>spike ok</h1>');
      });
      await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
      const { port } = server.address() as { port: number };
      const url = `http://127.0.0.1:${port}/`;

      const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'unstuck-fetch-spike-'));
      const profileDir = path.join(tmpDir, 'profile');
      const downloadsDir = path.join(tmpDir, 'downloads');
      await fs.mkdir(profileDir, { recursive: true });
      await fs.mkdir(downloadsDir, { recursive: true });

      const launched = await launchDesktopChrome({
        browserPath: browser.path,
        profileDir,
        downloadsDir,
        headless: true,
      });

      try {
        const proxy = createDesktopProxy({
          chrome: launched.cdp,
          downloadsDir,
          allowPrivate: true,
        });

        const seen: string[] = [];
        const { targetId } = await proxy.engine().send<{ targetId: string }>('Target.createTarget', {
          url: 'about:blank',
        });

        // Session 1: engine session
        const engineSession = await proxy.engine().attach(targetId);
        engineSession.on('Fetch.requestPaused', (p: { requestId: string; request: { url: string } }) => {
          if (p.request.url === url) seen.push('engine');
          void engineSession.send('Fetch.continueRequest', { requestId: p.requestId });
        });
        await engineSession.send('Fetch.enable', { patterns: [{ urlPattern: '*', requestStage: 'Request' }] });

        // Session 2: agent session
        const agentReplies = new Map<number, (msg: any) => void>();
        let agentSessionId = '';
        let agentId = 1;
        const sendAgent = (method: string, params?: object, sessionId?: string) =>
          new Promise<any>((resolve) => {
            const id = agentId++;
            agentReplies.set(id, resolve);
            void proxy.fromAgent({ id, method, ...(params ? { params } : {}), ...(sessionId ? { sessionId } : {}) });
          });

        proxy.onToAgent((msg: any) => {
          if (typeof msg.id === 'number') {
            const r = agentReplies.get(msg.id);
            if (r) {
              agentReplies.delete(msg.id);
              r(msg);
            }
          } else if (msg.method === 'Fetch.requestPaused' && msg.sessionId === agentSessionId) {
            if (msg.params?.request?.url === url) seen.push('agent');
            void sendAgent('Fetch.continueRequest', { requestId: msg.params.requestId }, agentSessionId);
          }
        });

        const attachRes = await sendAgent('Target.attachToTarget', { targetId, flatten: true });
        agentSessionId = attachRes.result.sessionId;
        await sendAgent('Fetch.enable', { patterns: [{ urlPattern: '*', requestStage: 'Request' }] }, agentSessionId);

        const navDone = new Promise<void>((resolve) => {
          const unsub = engineSession.on('Page.loadEventFired', () => {
            unsub();
            resolve();
          });
        });
        await engineSession.send('Page.enable');
        await sendAgent('Page.navigate', { url }, agentSessionId);
        await navDone;

        console.log('Fetch.enable two-session chaining order:', seen);
        expect(seen).toHaveLength(2);
        expect(new Set(seen)).toEqual(new Set(['engine', 'agent']));
        proxy.close('desktop_stopped');
      } finally {
        await launched.close();
        server.close();
        await fs.rm(tmpDir, { recursive: true, force: true });
      }
    },
    30_000,
  );
});
