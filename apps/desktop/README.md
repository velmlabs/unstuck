# Unstuck Desktop

Tauri 2 desktop app (`sh.unstuck.desktop`) that hosts the `unstuck-engine desktop-host` sidecar.

## Architecture

- **Frontend (`src/`)**: React + Vite UI. It never holds a token or the device private key: it talks to Rust through
  a few commands, each allowed only for the window that needs it (`src-tauri/capabilities/*.json`).
- **Auth (`src-tauri/src/auth.rs`, `crypto.rs`)**: Cloud PKCE sign-in, self-hosted relay pairing and sign-out. The
  P-256 device key is generated in Rust; the private JWK goes straight to the secrets store and only the public key is
  sent. The UI makes the PKCE verifier (single-use, bound to the challenge) and gets back only the mode, relay URL and
  desktop id.
- **Cloud (`src-tauri/src/cloud.rs`)**: `cloud_request(method, path, body)` calls an allow-listed route on
  `https://unstuck.sh` (the staging origin only in debug builds, via `UNSTUCK_CLOUD_ORIGIN`) with the user session
  token, no redirects. `inbox_poll` fetches the Inbox with the desktop token and unseals alerts in Rust.
- **Sidecar (`src-tauri/src/sidecar.rs`)**: spawns `unstuck-engine desktop-host` with no secrets in `argv`, sends
  `start` (built from the stored secrets) and `settings` (saved in `host-settings.json`) itself at every start, parses
  JSON lines (lines over 1 MiB are dropped), restarts with backoff (`1s -> 30s`) and keeps the computer awake while an
  agent is connected. `sidecar_send` accepts only: settings/profile/open/stop messages from the main window, `approve`
  from the approve window, `needs_you_answer` from the needs-you window. "Always allow" grants are key id + profile id
  pairs.
- **Device keys (`src-tauri/src/devices.rs`)**: the agents that may control this computer. Each key is made in Rust,
  kept as its own entry in the secrets store and shown to the main window once, as the line `udk_<key id>_<key>`; names
  and dates are in `devices.json`. The engine gets the list over its standard input, never in `argv`. With a key, a
  relay cannot read, change or start the connection; without one, it is encrypted, and a relay that only passes data
  along cannot read it. A key counts only in this app: removing a computer or an API key in the web dashboard does not
  remove it. The list belongs to the computer, so signing in or out leaves it alone.
- **Lifecycle**: closing the main window hides it to the tray; Quit asks the engine to quit, waits up to 5 s, then
  kills it.
- **Secrets (`src-tauri/src/secrets.rs`)**: OS keychain (service `sh.unstuck.desktop`) on Windows and Linux; on macOS
  a file only the person's account can read (`~/Library/Application Support/sh.unstuck.desktop/credentials.json`, mode
  `0600`), because without a Developer ID signature the keychain asks for the password after every update. Read by
  Rust only.
- **External binary**: place the engine from `release/engines/<platform>` at
  `src-tauri/binaries/unstuck-engine-<target-triple>` (`pnpm --filter @velmlabs/unstuck-desktop stage:sidecar`).
- **Phone driver**: `driver.jar`, the program that the computer-use engine puts on an Android phone, goes into the app's
  resources. The same command builds it from `computer-use/android/driver` into `src-tauri/binaries/driver.jar`; that
  needs bash (on Windows that of Git), curl, `sha256sum` and a JDK (11 or newer). `pnpm desktop:dev` goes on without it when it can't be built, and phones are
  then not part of the app; an installer is never built without it. The engine refuses a driver of another version, so both
  builds write beside their files what they were made from (`driver.jar.source`, `plan6.source`). When those differ, an
  installer is not built, and a debug build goes on without phones: run the command again. adb is not shipped. How people use it:
  [docs/computer-use.md](../../docs/computer-use.md).
- **Computer-use engine**: `plan6` and `plan6-desktop` (`computer-use/`, a Cargo workspace of its own) go beside the
  app's program, as external binaries like the engine; the app looks for the first there, and that one for the second.
  The same command builds them (on Linux it needs `libxkbcommon-dev`), with the licence texts of their crates
  (`computer-use-notices.txt`, in the app's resources). A debug build goes on without them, an installer is never built
  without them. `UNSTUCK_PLAN6_BIN` names a `plan6` from elsewhere.

## Development

```bash
pnpm --filter @velmlabs/unstuck-desktop test        # UI unit tests with coverage
cd apps/desktop/src-tauri && cargo test             # Rust unit tests
pnpm desktop:dev                                    # dev shell
pnpm desktop:build                                  # local bundle (updater off)
```

To use the staging Cloud in a debug build, set both `VITE_CLOUD_ORIGIN` (browser sign-in page) and
`UNSTUCK_CLOUD_ORIGIN` (Rust API calls) to `https://unstuck-cloud-staging.zeandcode.workers.dev`.

## Releases

`.github/workflows/desktop.yml` builds macOS arm64 and x64 `.dmg` (ad-hoc signed) and a Windows x64 NSIS `.exe`, with
both engines built from the same commit, and creates a **draft** GitHub release with the installers and
`SHA256SUMS.txt`.

1. Set the version in `src-tauri/tauri.conf.json` (and `Cargo.toml`, `package.json`) and add
   `.github/release-notes/desktop-v<version>.md`.
2. `git tag desktop-v0.1.0 && git push origin desktop-v0.1.0`
3. Review the draft release and publish it.

Before anything is uploaded, each build installs its own `.dmg` or `-setup.exe`, checks that the phone driver is where
the app looks for it and that the computer-use engine works (`plan6` finds `plan6-desktop` and lists the apps, without
keys or a model), launches the app and checks that it starts the browser engine and that keeps running
(`scripts/release/desktop-smoke.mjs`). If not, the build fails and no
release is created.

To try a build without releasing: Actions → *Desktop release* → *Run workflow* (`dry_run` on): the installers are
uploaded as workflow artifacts.

### macOS signing and notarization (one-time owner setup)

Without these secrets the macOS build is ad-hoc signed and users must choose **Open Anyway** once
(System Settings → Privacy & Security), or run `xattr -dr com.apple.quarantine /Applications/Unstuck.app`. With them, the
release workflow signs with your Developer ID, notarizes with Apple and staples the ticket, so the app opens normally:

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | base64 of the exported **Developer ID Application** certificate and key (`.p12`): `base64 -i cert.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | the password you set when exporting the `.p12` |
| `APPLE_SIGNING_IDENTITY` | the certificate's name, e.g. `Developer ID Application: Velm Labs (TEAMID1234)` |
| `APPLE_API_ISSUER` | App Store Connect → Users and Access → Integrations → Issuer ID |
| `APPLE_API_KEY` | that API key's Key ID |
| `APPLE_API_PRIVATE_KEY` | contents of the downloaded `AuthKey_<KeyID>.p8` |

The engine sidecar needs JIT under the hardened runtime; `src-tauri/Entitlements.plist` grants it, and the workflow
checks the signature, the entitlement, the stapled ticket and Gatekeeper (`spctl`) before releasing. `plan6` and
`plan6-desktop` are signed the same way. They need no entitlement, but Tauri has one set for every program in the app.

For using the Mac itself, macOS ties the screen and accessibility permissions to the signature. An ad-hoc signature is
different in every version, so people have to allow both again after each update
([Apple](https://developer.apple.com/forums/thread/795739)). A Developer ID ends that. Phones don't need them.

### Updater (one-time owner setup)

The committed config has no updater key, so builds without one ship with the updater off. To turn it on:

1. `pnpm --filter @velmlabs/unstuck-desktop tauri signer generate -w ~/.tauri/unstuck.key` (keep the private key and
   its password safe; never commit them).
2. Add repository secrets `TAURI_SIGNING_PRIVATE_KEY` (contents of the key file),
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` and `TAURI_UPDATER_PUBKEY` (contents of the `.pub` file).

Releases then also carry signed updater bundles and `desktop-latest.json`; publishing a draft copies that manifest to
the rolling `desktop-latest` release, which installed apps poll.

Installed apps check 10 seconds after they start and every 4 hours (`src-tauri/src/updates.rs`). They download in the
background and install on **Restart to update** or on quit, never while an agent is connected. The release workflow proves
it on every platform: it builds the same app as version 0.0.1, installs it and lets it update itself to the release that
was just built (`scripts/release/desktop-update-check.mjs`), with both engines running. The app stops them first; on
Windows the installer also closes what is left of the computer-use engine (`src-tauri/installer-hooks.nsh`).
