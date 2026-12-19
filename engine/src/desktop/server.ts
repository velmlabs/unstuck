// Node-only local CDP WebSocket + /json/version HTTP server tunnelling a single tool connection to a DesktopBridge.
//
// Anyone who reaches the WebSocket drives the user's remote browser with their key, so the server only answers its
// owner (a CDP client in this machine's processes that was handed wsEndpoint):
// - Host must be exactly 127.0.0.1:<port> or localhost:<port> (else 403). This stops DNS rebinding: a web page whose
//   hostname now resolves to 127.0.0.1 still sends its own name as Host.
// - WebSocket upgrades carrying an Origin header are refused (403). Browsers always send Origin on a WebSocket; CDP
//   clients (Playwright, Puppeteer, agent-browser, ws) send none.
// - The secret path is never handed out: /json/version and /json/list at the root are 404. Discovery lives under the
//   secret path itself, at <wsEndpoint as http>/json/version, so connectOverCDP('http://127.0.0.1:<port>/devtools/
//   browser/<token>') works (Playwright appends json/version/ to the endpoint path) as does the ws:// endpoint.
import crypto from 'node:crypto';
import http from 'node:http';
import { WebSocket, WebSocketServer } from 'ws';
import type { DesktopBridge } from '@velmlabs/unstuck-core';
import { b64urlEncode, type DesktopError } from '@velmlabs/unstuck-protocol';

export interface LocalDesktopServer {
  readonly wsEndpoint: string;
  close(): Promise<void>;
}

export interface LocalDesktopServerOptions {
  /** Loopback port to bind (default 0 for an ephemeral port). */
  port?: number;
}

/**
 * Starts a loopback-only (127.0.0.1, random or specified port) CDP WebSocket server at `/devtools/browser/<random 16B b64url>`
 * and serves `<that path>/json/version` with `webSocketDebuggerUrl`. Accepts one tool connection at a time, from a
 * client with a loopback Host and no Origin (see the top of this file).
 * When the underlying tunnel closes remotely, closes the tool's socket with code 1011 and reason = DesktopError.
 */
export async function startLocalDesktopServer(
  bridge: DesktopBridge,
  opts?: LocalDesktopServerOptions,
): Promise<LocalDesktopServer> {
  const token = b64urlEncode(crypto.randomBytes(16));
  const wsPath = `/devtools/browser/${token}`;

  let activeSocket: WebSocket | null = null;
  let closed = false;
  let tunnelError: DesktopError | undefined;
  let wsEndpoint = '';

  const wss = new WebSocketServer({ noServer: true });
  let allowedHosts: string[] = [];
  const hostAllowed = (host: string | undefined) => host !== undefined && allowedHosts.includes(host.toLowerCase());

  const server = http.createServer((req, res) => {
    if (!hostAllowed(req.headers.host)) {
      res.writeHead(403);
      res.end();
      return;
    }
    const url = new URL(req.url!, 'http://127.0.0.1');
    if (req.method === 'GET' && (url.pathname === `${wsPath}/json/version` || url.pathname === `${wsPath}/json/version/`)) {
      res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store' });
      res.end(
        JSON.stringify({
          Browser: 'Unstuck Desktop',
          'Protocol-Version': '1.3',
          webSocketDebuggerUrl: wsEndpoint,
        }),
      );
      return;
    }
    res.writeHead(404);
    res.end();
  });

  server.on('upgrade', (req, socket, head) => {
    if (!hostAllowed(req.headers.host) || req.headers.origin !== undefined) {
      socket.write('HTTP/1.1 403 Forbidden\r\n\r\n');
      socket.destroy();
      return;
    }
    const url = new URL(req.url!, 'http://127.0.0.1');
    if (url.pathname !== wsPath) {
      socket.write('HTTP/1.1 404 Not Found\r\n\r\n');
      socket.destroy();
      return;
    }
    if (activeSocket) {
      socket.write('HTTP/1.1 409 Conflict\r\n\r\n');
      socket.destroy();
      return;
    }

    wss.handleUpgrade(req, socket, head, (ws) => {
      ws.on('error', () => {
        if (activeSocket === ws) activeSocket = null;
      });
      if (tunnelError) {
        ws.close(1011, tunnelError);
        return;
      }
      activeSocket = ws;
      ws.on('message', (data) => {
        bridge.sendCdp(data.toString());
      });
      ws.on('close', () => {
        if (activeSocket === ws) activeSocket = null;
      });
    });
  });

  const offCdp = bridge.onCdpMessage((message) => {
    if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
      activeSocket.send(message);
    }
  });

  const offClose = bridge.onClose((error) => {
    if (error) {
      tunnelError = error;
      if (activeSocket && activeSocket.readyState <= WebSocket.OPEN) {
        activeSocket.close(1011, error);
      }
    } else if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
      activeSocket.close(1000, 'closed');
    }
  });

  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(opts?.port ?? 0, '127.0.0.1', () => {
      server.off('error', reject);
      resolve();
    });
  });

  const address = server.address() as { port: number };
  allowedHosts = [`127.0.0.1:${address.port}`, `localhost:${address.port}`];
  wsEndpoint = `ws://127.0.0.1:${address.port}${wsPath}`;

  return {
    wsEndpoint,

    async close(): Promise<void> {
      if (closed) return;
      closed = true;
      offCdp();
      offClose();
      if (activeSocket) {
        try {
          activeSocket.close(1000, 'closed');
        } catch {
          // ignore
        }
        activeSocket = null;
      }
      await new Promise<void>((resolve) => wss.close(() => resolve()));
      await new Promise<void>((resolve) => server.close(() => resolve()));
    },
  };
}
