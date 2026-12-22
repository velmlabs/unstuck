## Unstuck Desktop 0.1.3

Fixes the bundled engine sidecar startup (resolving the `Offline` host status and browser profile creation) and eliminates repeated macOS Keychain password prompts. If you have 0.1.2, the app offers this update by itself.

### Fixed
- **Engine sidecar startup & browser profiles.** `tauri-plugin-shell` resolves sidecar names directly alongside the main binary without a `binaries/` prefix, so bundled builds previously failed to spawn `unstuck-engine` (leaving the host `Offline` with `0` profiles and silently failing profile creation). The sidecar now starts reliably on macOS, Windows, and Linux, and the **Browsers & Sessions** screen surfaces errors clearly if a profile action fails.
- **No more repeated macOS Keychain prompts.** All 6 desktop credential fields are now consolidated into a single Keychain entry (`credentials`) and cached in Rust memory for the lifetime of the process, so periodic background inbox polling and Cloud requests no longer re-query macOS Keychain. Existing installs migrate automatically on first launch.

### First-time open (new installs)

These v1 installers are **unsigned** (not Apple-notarized or Windows Authenticode-signed yet). You only need to allow the app once on first launch:

- **macOS:** Drag **Unstuck.app** to **Applications** and open it. When macOS says *"Unstuck" Not Opened*, click **Done** (not **Move to Trash**), go to **System Settings → Privacy & Security**, scroll to **Security**, click **Open Anyway** and confirm. Or, in Terminal, remove the download block for this app only:
  ```sh
  xattr -dr com.apple.quarantine /Applications/Unstuck.app
  ```
- **Windows (SmartScreen):** When Windows Defender SmartScreen appears, click **More info → Run anyway**.

### Verifying downloads (SHA-256)

Every release includes `SHA256SUMS.txt`. Verify your installer before opening it:

- **macOS:**
  ```sh
  shasum -a 256 -c SHA256SUMS.txt --ignore-missing
  ```
- **Windows (PowerShell):**
  ```powershell
  Get-FileHash .\Unstuck_*_x64-setup.exe -Algorithm SHA256
  ```
  Compare the output hash against the matching line in `SHA256SUMS.txt`.

### Updates

When this release was built with updater signing enabled, it includes `desktop-latest.json` and `.sig` files, and the app checks for signed updates. Releases built without the signing key have the updater turned off: download new versions from the Releases page.
