## Unstuck Desktop 0.1.5

A setup guide that shows how your agent reaches Chrome on your computer, and far fewer keychain prompts on macOS. Unstuck 0.1.3 and 0.1.4 offer this update by themselves.

### Added
- **Setup guide.** Four short steps with a picture of the whole path: how it works, logging in to your sites in the Agent browser, connecting your agent (it says when the agent is connected), and how you stay in control. New installs start with it; everyone else can open it with **Setup guide** on the Overview.
- The guide says so when Google Chrome isn't installed or didn't open.

### Fixed
- **macOS no longer asks for your keychain password again and again** when updating from 0.1.2 or earlier. Unstuck now leaves the entries of those versions alone, so **you sign in once more**. You can delete the old ones in Keychain Access: search for `sh.unstuck.desktop` and remove every entry whose account isn't `credentials`.
- If you deny access to the keychain, Unstuck stops asking until you reopen it and explains what happened, instead of showing a blank window.

macOS may still ask once after an update, because the app isn't signed with an Apple Developer ID yet. Choose **Always Allow**.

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
