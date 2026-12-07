# Unstuck Desktop

Tauri 2 desktop app (`sh.unstuck.desktop`) that hosts the `unstuck-engine desktop-host` sidecar.

## Architecture

- **Frontend (`src/`)**: React + Vite UI communicating with the Rust backend via `sidecar_send` (commands) and `sidecar` (JSON-lines events).
- **Sidecar (`src-tauri/src/sidecar.rs`)**: Spawns `unstuck-engine desktop-host` with zero secrets in `argv`, streams `start` credentials over `stdin`, parses newline-delimited JSON events across partial reads, restarts with exponential backoff (`1s -> 30s`), and holds a `keepawake` lock while `status.state` is `agent` or `needs_you`.
- **Secrets (`src-tauri/src/secrets.rs`)**: OS keychain storage (`keyring`, service `sh.unstuck.desktop`) for `desktop-token`, `user-session-token`, `private-key-jwk`, `relay-url`, and `mode` (`cloud` | `self-hosted`).
- **External binary**: Place the platform-suffixed engine binary from `release/engines/<platform>` at `src-tauri/binaries/unstuck-engine-<target-triple>` before running `pnpm desktop:build`.

## Development

```bash
# Run frontend unit tests with coverage
pnpm --filter @velmlabs/unstuck-desktop test

# Run Rust unit tests
cd apps/desktop/src-tauri && cargo test

# Start desktop dev shell
pnpm desktop:dev

# Build local bundle
pnpm desktop:build
```
