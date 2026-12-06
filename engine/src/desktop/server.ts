// Node-only local CDP WebSocket + /json/version HTTP server tunnelling a single tool connection to a DesktopBridge.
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
 * and serves `/json/version` with `webSocketDebuggerUrl`. Accepts one tool connection at a time.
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

  const server = http.createServer((req, res) => {
    const url = new URL(req.url!, 'http://127.0.0.1');
    if (req.method === 'GET' && (url.pathname === '/json/version' || url.pathname === '/json/version/')) {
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
