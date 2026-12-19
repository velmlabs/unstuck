## Unstuck Desktop 0.1.2

Fixes for the first run after signing in. If you have 0.1.1, the app offers this update by itself.

### Fixed
- **No more "Offline" with 0 profiles after launch.** The engine starts with the app and could report its status before the window was ready, so the window showed Offline and no profiles even while the engine was running. The window now catches up on the engine's latest status and profiles as soon as it opens.
- **Your computer's name.** The desktop is named after your computer (for example "Kresna's MacBook Pro") instead of "My Computer". A desktop already signed in under the default name is renamed in Unstuck Cloud too, so `remoteBrowser({ desktop })` and the dashboard match.
- **Connect snippets** quote the desktop name exactly (an apostrophe was dropped before, so the snippet named a desktop Cloud didn't know).
- **First-run screen** is centered in the window.

