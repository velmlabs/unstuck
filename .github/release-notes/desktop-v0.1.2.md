## Unstuck Desktop 0.1.2

Fixes for the first run after signing in. If you have 0.1.1, the app offers this update by itself.

### Fixed
- **No more "Offline" with 0 profiles after launch.** The engine starts with the app and could report its status before the window was ready, so the window showed Offline and no profiles even while the engine was running. The window now catches up on the engine's latest status and profiles as soon as it opens.
- **Your computer's name.** The desktop is named after your computer (for example "Kresna's MacBook Pro") instead of "My Computer". A desktop already signed in under the default name is renamed in Unstuck Cloud too, so `remoteBrowser({ desktop })` and the dashboard match.
- **Connect snippets** quote the desktop name exactly (an apostrophe was dropped before, so the snippet named a desktop Cloud didn't know).
- **First-run screen** is centered in the window.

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
