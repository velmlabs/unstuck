## Unstuck Desktop 0.1.0

First desktop release of Unstuck for macOS (Apple Silicon and Intel) and Windows (x64). Bundles the `unstuck-engine` sidecar, system tray, and native takeover and approval prompts.

### Downloads
- **macOS (Apple Silicon):** `Unstuck_*_aarch64.dmg`
- **macOS (Intel):** `Unstuck_*_x64.dmg`
- **Windows (x64):** `Unstuck_*_x64-setup.exe` (NSIS installer)

### First-time open (unsigned v1 builds)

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
