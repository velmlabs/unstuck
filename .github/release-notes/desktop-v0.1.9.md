## Unstuck Desktop 0.1.9

Requests in the Inbox open again, and you can cancel them.

**If you have 0.1.6 or later, this version arrives by itself.** Unstuck downloads it in the background and shows **Restart to update**. If you have 0.1.5 or earlier, install it by hand once, over the old one: your browser profiles are kept.

### New
- **Cancel** in the Inbox, for takeovers and approvals: your agent is told right away that you won't do it, instead of waiting until the request expires. It gets the status `cancelled`, so what it does next is up to your agent.

### Fixed
- **Open** and **Open in browser** in the Inbox showed *"This link is not valid"* for every takeover, question and approval. They open the request now.
- *"… wants to use …"* no longer stays in the main window after you answer the request, it times out or the agent leaves, so **Review** no longer opens an empty window.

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
