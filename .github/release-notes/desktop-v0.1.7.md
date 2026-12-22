## Unstuck Desktop 0.1.7

Your computers are easier to recognise on the Desktops page.

**If you have 0.1.6, this version arrives by itself.** Unstuck downloads it in the background and shows **Restart to update**. If you have 0.1.5 or earlier, install it by hand once, over the old one: your sign-in and browser profiles are kept.

### Changed
- **The Desktops page shows each computer's system** (macOS, Windows or Linux). Computers that are already signed in report it the next time Unstuck starts.
- **Signing in again keeps your computer's entry** and its name, instead of adding another one. Entries left by earlier versions stay until you remove them on the [Desktops page](https://unstuck.sh/dashboard/desktops).

To recognise your computer, Unstuck makes a random id the first time it runs and sends it to Unstuck Cloud with the name of the system. With your own relay, nothing new is sent.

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

From version 0.1.6 on, Unstuck updates itself. Every update is checked against Unstuck's update key before it is installed.
