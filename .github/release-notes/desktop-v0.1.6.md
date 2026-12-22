## Unstuck Desktop 0.1.6

Unstuck Desktop now updates itself.

**Install this version by hand, whichever version you have.** Earlier release notes said the app updates itself, but no version before 0.1.6 ever looked for updates. Install it over the old one: your sign-in and browser profiles are kept. Later versions arrive by themselves.

### Added
- **Automatic updates.** Unstuck looks for a new version when it starts and every few hours, downloads it in the background and checks its signature. When it's ready you get a notification and a banner with **Restart to update**. If you choose **Later**, it installs when you quit.
- Unstuck never restarts by itself, and **Restart to update** waits while an agent is connected.
- **Settings** shows your version and has **Check for updates**.

macOS may ask for your keychain password once after an update, because the app isn't signed with an Apple Developer ID yet. Choose **Always Allow**.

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

From this version on, Unstuck updates itself. Every update is checked against Unstuck's update key before it is installed.
