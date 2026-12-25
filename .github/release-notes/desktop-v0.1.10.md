## Unstuck Desktop 0.1.10

The Agent browser you open yourself is now ordinary Chrome.

**If you have 0.1.6 or later, this version arrives by itself.** Unstuck downloads it in the background and shows **Restart to update**. If you have 0.1.5 or earlier, install it by hand once, over the old one: your browser profiles are kept.

### New
- **Open** and **Open the Agent browser** start ordinary Chrome, without remote control. Chrome tells every site when it is under remote control, and some sites then ask for more checks or refuse the sign-in. Now you sign in, and do a check by hand, without that.
- When an agent connects, Unstuck closes that window and opens it again under remote control, with the same tabs and sign-ins. **Finish what you are typing first:** text you haven't sent can be lost. On Windows, sites that sign you out whenever Chrome closes also ask you to sign in again.
- After an agent has finished, its window stays under remote control until you click **Open** again.

Sites can still see remote control while an agent is connected, and can still ask for a check then.

### Fixed
- Sign-ins made just before Chrome closed could be lost. Chrome now saves them first.

On a Mac, if you update from 0.1.7 or earlier, you sign in once more: since 0.1.8 your sign-in is kept in a file only your Mac account can read instead of the keychain. From 0.1.8, you stay signed in.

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
