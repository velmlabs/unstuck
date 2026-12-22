## Unstuck Desktop 0.1.1

Automatic updates, and fixes found while preparing the launch.

### New
- **Automatic updates.** From this version the app checks for signed updates and installs them itself. Updates are verified with Unstuck's update key before they run. **If you have 0.1.0, install 0.1.1 by hand once**: 0.1.0 was built without an update key, so it can't update itself.

### Fixed
- **Downloads stay in the app's own folder.** Files a page downloads while an agent drives it are saved inside the app's data folder, never in your Downloads folder.
- **Plain wording when you're needed.** The Needs you window and its notification say what to do ("Verify you're human", "Approve a sign-in") instead of the check's internal name.
- **Connect snippet.** The CLI line in Quick connect is the real command: `npx -y @velmlabs/unstuck-engine desktop connect --desktop "<name>"`.
- **Approval window** no longer shows a doubled "……" before a key hint.
- **SHA256SUMS.txt** lists only the files attached to the release.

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
