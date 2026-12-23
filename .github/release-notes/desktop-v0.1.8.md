## Unstuck Desktop 0.1.8

On a Mac, updates no longer ask for your keychain password.

**If you have 0.1.6 or later, this version arrives by itself.** Unstuck downloads it in the background and shows **Restart to update**. If you have 0.1.5 or earlier, install it by hand once, over the old one: your browser profiles are kept.

### Changed
- **macOS: you sign in once more after this update**, and later updates keep you signed in without a password prompt. Until you sign in, your agents can't reach this computer.
- **macOS: your sign-in is kept in a file only your Mac account can read**, instead of the keychain: `~/Library/Application Support/sh.unstuck.desktop/credentials.json`. Other people who use the Mac can't read it, but programs running under your account can. The app isn't signed with an Apple Developer ID yet, so the keychain treated every new version as a different app. We plan to return to the keychain once it is signed.
- Windows is unchanged.

If this computer was signed in with 0.1.7, it keeps its entry and name on the [Desktops page](https://unstuck.sh/dashboard/desktops). Using **Sign out** in Settings removes the entry; signing in after that adds a new one.

The old keychain entry isn't used any more. To delete it, open Keychain Access, search for `sh.unstuck.desktop` and remove what it finds.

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
