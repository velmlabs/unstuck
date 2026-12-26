# @velmlabs/unstuck-relay

Self-hosted Unstuck relay for Node and Docker (AGPL-3.0). Your agents and the humans who help them both connect *out* to it; it pairs them and forwards bytes it can't read, because everything is end-to-end encrypted between the agent's engine and the human's browser.

## Run with Docker

```bash
docker run -p 8787:8787 -e UNSTUCK_AGENT_KEYS=change-me ghcr.io/velmlabs/unstuck-relay:latest
```

`ghcr.io/velmlabs/unstuck-relay` is published for `linux/amd64` and `linux/arm64` on every release, tagged with its version and `latest`, with signed build provenance (`gh attestation verify oci://ghcr.io/velmlabs/unstuck-relay:latest --owner velmlabs`). To build it yourself, from the repository root: `docker build -f relay-node/Dockerfile -t unstuck-relay .`

Put it behind HTTPS (any reverse proxy; with Caddy, `reverse_proxy 127.0.0.1:8787`). HTTPS is required: phones only allow the Web Crypto API that decrypts the screen on `https://` pages. Then point agents at it:

```bash
UNSTUCK_RELAY_URL=wss://relay.example.com UNSTUCK_AGENT_KEY=change-me python my_agent.py
```

When you upgrade, update your relay before your engines: approvals, questions and device keys need a relay at least as new as the engine.

## Run with Node

Node.js 22 or later, from the repository root:

```bash
pnpm install
pnpm --filter @velmlabs/unstuck-viewer build
pnpm --filter @velmlabs/unstuck-relay bundle     # the whole relay in one file: relay-node/dist/relay.mjs
UNSTUCK_AGENT_KEYS=change-me UNSTUCK_VIEWER_DIR=viewer/dist node relay-node/dist/relay.mjs
```

Full guide: [unstuck.sh/docs/self-host](https://unstuck.sh/docs/self-host/).

## Environment

| Variable | Meaning |
|---|---|
| `UNSTUCK_AGENT_KEYS` | Comma-separated keys allowed to register takeovers and connect to desktops. Supports optional `name:key` entries (plain keys display as `key …<last4>`). Required unless open mode. |
| `UNSTUCK_RELAY_OPEN=1` | Accept any agent for takeovers. **Local testing only**; it warns at start and on every agent connection, and **never** opens desktops (`403 desktops need UNSTUCK_AGENT_KEYS`). |
| `UNSTUCK_DATA_DIR` | Directory where paired desktop state (`desktops.json`) is stored. Defaults to `/data` in the Docker image. |
| `UNSTUCK_PUBLIC_URL` | Public URL of this relay (e.g. `https://relay.example.com`) shown in pairing instructions and returned by desktop connect. |
| `PORT` | Port (default 8787), or `--port`. `--host` sets the bind address (default `0.0.0.0`). |
| `UNSTUCK_TRUST_PROXY=1` | Take client IPs from `X-Forwarded-For`. Only behind a proxy you control. The value is how many proxies you trust (usually `1`): the client is that many entries from the right, so entries a client adds on the left are ignored. |
| `UNSTUCK_HSTS=1` | Send `Strict-Transport-Security: max-age=31536000`. Only when clients reach the relay over https (e.g. behind a TLS proxy). |

## Desktops

Mount `/data` (or set `UNSTUCK_DATA_DIR`) and configure `UNSTUCK_AGENT_KEYS` to pair [Unstuck Desktop](https://unstuck.sh/docs/desktop/) hosts with your self-hosted relay:

```bash
docker run -d --name unstuck-relay -p 8787:8787 \
  -v unstuck-relay-data:/data \
  -e UNSTUCK_AGENT_KEYS="ci:change-me" \
  -e UNSTUCK_PUBLIC_URL="https://relay.example.com" \
  ghcr.io/velmlabs/unstuck-relay:latest

# Generate a 10-minute single-use pairing code:
docker exec unstuck-relay node relay.mjs desktop add "Work Mac"

# List or remove paired desktops:
docker exec unstuck-relay node relay.mjs desktop list
docker exec unstuck-relay node relay.mjs desktop remove "Work Mac"
```

Pairing codes are stored as HMAC-SHA-256 hashes with a random per-store salt, and desktop tokens as SHA-256 hashes, in `$UNSTUCK_DATA_DIR/desktops.json`. The CLI and the running relay share that file safely (every change is made under `desktops.json.lock`). `desktop remove` also disconnects the desktop and its agent from a running relay within about 5 seconds.

Agents authenticate with `Authorization: Bearer <key>` against `GET /v1/desktops` and `POST /v1/desktops/:id/connect`; these routes and `POST /v1/desktop/pair` share the per-IP limit on failed authentications (10 a minute) with takeover agent keys. The connect secret works for one session: an agent that drops can re-attach with it within the 30-second grace period. The session's takeover credential is sent to the desktop only, and is valid from the moment the desktop accepts (with a device key: lets the agent in) until the session closes.

The connection between an agent and a desktop is encrypted; a relay that only passes data along cannot read it. With a [device key](https://unstuck.sh/docs/desktop/#device-keys), made on the desktop and copied to the agent, a relay cannot read, change or start the connection either. It still sees times, sizes, which desktop, which agent key and which browser profile. Device keys need a relay version that has them (relay protocol `unstuck-desktop.2`); with an older one the agent stops with "this desktop (or relay) is too old for device keys". Agents without a device key work with either.

Embedders can end a desktop's connections with `relay.closeDesktop(desktopId, 'agent' | 'all', error)`. Each forwarded direction is limited to 64 MiB per 10 seconds; `desktop_usage` events report forwarded bytes every 64 MiB and at close (sum those; `desktop_session_closed` carries the same bytes as totals).

## What it keeps

Takeovers keep nothing on disk: each takeover lives in memory for at most its expiry (capped at 1 hour) plus a 60-second grace, and a sweep every 60 seconds removes anything older. When `UNSTUCK_DATA_DIR` is set, only paired desktop metadata and hashes of tokens/codes are written to `desktops.json`. Usage events (`session_opened`, `takeover_opened`, `session_closed`, `desktop_online`, `desktop_session_opened`, `desktop_usage`, `desktop_session_closed`, …) are printed as JSON lines on stderr.

## Embedding

```ts
import { createNodeRelay } from '@velmlabs/unstuck-relay';
import { createKeyAuthorizer } from '@velmlabs/unstuck-relay-core';

await createNodeRelay({ port: 8787, viewerDir, authorize: createKeyAuthorizer({ keys: ['…'] }), onEvent: console.log });
```
