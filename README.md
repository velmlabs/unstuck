<p align="center">
  <img src="docs/assets/logo-wordmark.svg" alt="Unstuck" width="240">
</p>

<h3 align="center">Your AI agent hits a CAPTCHA. You tap your phone. It carries on.</h3>

<p align="center">
  <a href="#-quick-start">Quick start</a> · <a href="#-unstuck-desktop">Desktop app</a> · <a href="https://unstuck.sh/docs/">Docs</a> · <a href="https://unstuck.sh">Try it on your phone</a> · <a href="examples">Examples</a> · <a href="https://unstuck.sh/docs/security/">Security</a>
</p>

<p align="center">
  <a href="https://unstuck.sh/docs/"><img src="docs/assets/unstuck-loop.gif" alt="A real takeover: the agent's sign-in stops at a CAPTCHA, a Telegram alert arrives, the person solves it on the live page from their phone and taps Done, and the agent signs in." width="800"></a>
</p>

**Unstuck is human takeover for AI browser agents.** When your agent gets stuck on a CAPTCHA, a login wall, a 2FA prompt or any page that needs a person, Unstuck pauses it, sends someone a link, lets them work the live browser from their phone, and hands control back: same page, same cookies, same session.

<p align="center">
  <img src="docs/assets/strip-1-stuck.png" alt="1. Your agent hits a CAPTCHA: its terminal says a CAPTCHA is in the way; its browser waits on the sign-in page" width="400">
  <img src="docs/assets/strip-2-alert.png" alt="2. You get a Telegram alert: the Unstuck bot's Verify you're human message, with an Open button" width="400">
  <img src="docs/assets/strip-3-live.png" alt="3. You solve it on the live page: the person picks the CAPTCHA tiles on their phone" width="400">
  <img src="docs/assets/strip-4-carries-on.png" alt="4. Your agent carries on: its terminal says resolved after 26 s; its browser is signed in" width="400">
</p>

Real captures from one recorded run on the demo site; the Telegram alert is the bot's real message, redrawn. A person solves every check; the site's terms still apply.

## 🚀 Quick start

```bash
npm install @velmlabs/unstuck playwright     # TypeScript, Node.js 20+
npx playwright install chromium
```

```bash
pip install unstuck playwright               # Python 3.10+
python -m playwright install chromium
```

The Unstuck engine ships inside the package for macOS, Linux and Windows ([requirements](https://unstuck.sh/docs/requirements/)). Add one call where your agent gets stuck:

```ts
import { chromium } from 'playwright';
import { Unstuck } from '@velmlabs/unstuck';

const browser = await chromium.launch();
const page = await browser.newPage();
await page.goto('https://www.google.com/recaptcha/api2/demo'); // a page with a CAPTCHA

const unstuck = new Unstuck({ onLink: ({ url }) => console.log('Open this link:', url) });
const result = await unstuck.takeover(page, { reason: 'Please solve the CAPTCHA' });
if (result.status === 'resolved') {
  // Carry on in the same page, with the same cookies and session.
}
```

<details><summary>The same in Python</summary>

```python
# page: your Playwright page (async API), on the page with the CAPTCHA
async with Unstuck(on_link=lambda link: print("Open this link:", link.url)) as unstuck:
    result = await unstuck.takeover(page, reason="Please solve the CAPTCHA")
if result.status == "resolved":
    ...  # carry on in the same page
```

</details>

Open the printed link, solve the check, tap **Done**. `takeover()` returns `resolved`, `cancelled` (the person tapped **Can't solve**), `timed_out` or `failed`. Rather not call it yourself? [Unstuck Browser](https://unstuck.sh/docs/browser/) wraps your page once and brings a person in only when a check appears.

## 🧩 Works with

| Your stack | Guide | Example |
|---|---|---|
| Playwright (TypeScript, Python) | [Playwright](https://unstuck.sh/docs/playwright/) | [`playwright-ts`](examples/playwright-ts), [`playwright-py`](examples/playwright-py) |
| Puppeteer | [Puppeteer](https://unstuck.sh/docs/puppeteer/) | [`puppeteer`](examples/puppeteer) |
| browser-use, Stagehand | [AI agents](https://unstuck.sh/docs/ai-agents/) | [`browser-use`](examples/browser-use), [`stagehand`](examples/stagehand) |
| Wrap your page once: rescue only when a check appears | [Unstuck Browser](https://unstuck.sh/docs/browser/) | [`browser-playwright-ts`](examples/browser-playwright-ts), [`browser-playwright-py`](examples/browser-playwright-py) |
| Claude Code, Codex, Cursor, Gemini CLI and other agents (MCP) | [Your AI agent](https://unstuck.sh/docs/agents/), [MCP](https://unstuck.sh/docs/mcp/) | [`mcp`](examples/mcp), [`mcp-browser`](examples/mcp-browser) |
| agent-browser and other shell-driven browsers | [agent-browser](https://unstuck.sh/docs/agent-browser/) | [`agent-browser`](examples/agent-browser) |
| Cloudflare Workers, Durable Objects, Agents SDK | [Cloudflare Workers](https://unstuck.sh/docs/cloudflare-workers/) | [`cloudflare-worker`](examples/cloudflare-worker), [`cloudflare-agent`](examples/cloudflare-agent) |
| Any Chromium over CDP, Selenium, hosted browsers | [Any browser](https://unstuck.sh/docs/any-browser/) | [`cdp`](examples/cdp), [`selenium`](examples/selenium) |

**Claude Code in one line:** `claude mcp add unstuck -- npx -y @velmlabs/unstuck-engine --mcp --browser` gives the agent a browser of its own that brings you in at each check. Or install the [plugin and skill](plugins/unstuck) so the agent knows when to ask.

**Shell agents:** `npm install -g @velmlabs/unstuck-engine`, then `unstuck check`, `unstuck rescue` and `unstuck wait "$(… | jq -r .id)"` after each navigation ([agent-browser guide](https://unstuck.sh/docs/agent-browser/)).

## 💻 Unstuck Desktop

**Run your agent's browser where your accounts live.** Your agent runs on a server; your logins, your region and a real Chrome are on your own computer. Unstuck Desktop lends that computer's Chrome to your own agents, from anywhere, with Unstuck built in.

<p align="center">
  <img src="docs/assets/desktop-how-it-works.svg" alt="How Unstuck Desktop works: 1. your agent, anywhere, calls remoteBrowser(); 2. the Unstuck relay passes its browser commands along, encrypted; 3. Unstuck Desktop drives an isolated Chrome profile on your computer, with your logins and region; 4. when a check appears you solve it on the desktop or your phone" width="900">
  <img src="docs/assets/desktop-overview.png" alt="Unstuck Desktop's Overview: the agent tiktok-bot is connected to the Agent profile on seller.tiktokshop.com, with a Stop agent button, 3 browser profiles, 131 takeovers in the last 30 days, recent activity and a quick-connect snippet" width="900">
</p>

```ts
const rb = await unstuck.remoteBrowser({ desktop: 'My MacBook', profile: 'Agent' });
const browser = await chromium.connectOverCDP(rb.wsEndpoint); // Playwright, Puppeteer, browser-use…
```

- **One line for the agent:** `remoteBrowser()` in TypeScript, `remote_browser()` in Python, or `unstuck desktop connect` for any CDP tool (agent-browser, Stagehand). Cloudflare Workers get a Puppeteer transport.
- **Unstuck built in:** every tab is guarded. When a CAPTCHA or a sign-in approval appears, the agent waits, the Desktop window pops up and your phone gets the alert; solve it on whichever is closer.
- **Browser profiles:** separate Chrome profiles for separate jobs. Log in once in the app, and agents pick a profile by name.
- **You stay in charge:** approve each agent the first time it connects (per key and profile), watch it work, stop it from the tray.
- **Locked down:** agents see only their profile. No local files, no `localhost` or home network (unless you allow it), downloads kept in the app's own folder. The connection is encrypted between your agent and the desktop; a relay that only passes data along cannot read it. Give an agent a [device key](https://unstuck.sh/docs/desktop/#device-keys), and Unstuck Cloud cannot read, change or start its connection; it still sees your account, times, sizes and which desktop ([what a device key doesn't hide](https://unstuck.sh/docs/desktop/#what-a-device-key-doesnt-hide)).
- **Your Unstuck in one window:** takeover history, API keys, devices and billing, without the web dashboard.
- **Cloud or self-hosted:** sign in with your Unstuck account, or pair with your own relay (`unstuck-relay desktop add`).

<p align="center">
  <img src="docs/assets/desktop-approve.png" alt="The approval window: Allow agent research-agent (key …R9wz) to use Research? Allow once, Always allow, Deny" width="440">
  <img src="docs/assets/desktop-needs-you.png" alt="The Needs you window: Your agent needs you: Verify you're human on partner.tiktokshop.com, with Done and Can't solve" width="420">
</p>

**Download** for macOS (Apple Silicon, Intel) and Windows from the [Desktop releases](https://github.com/velmlabs/unstuck/releases?q=desktop-v), built from this repository by GitHub Actions ([`apps/desktop`](apps/desktop)). Guide: [Unstuck Desktop](https://unstuck.sh/docs/desktop/).

> **macOS says "Unstuck" Not Opened?** The app isn't signed with an Apple Developer ID yet. Click **Done**, then **System Settings → Privacy & Security → Open Anyway**. Or run `xattr -dr com.apple.quarantine /Applications/Unstuck.app` in Terminal. You only need to do this once per download.

## 📱 How the person gets the link

- **Local, free, no account:** the link opens on the machine your agent runs on (and your local network).
- **Unstuck Cloud:** set `UNSTUCK_API_KEY` (free key at [unstuck.sh](https://unstuck.sh), 100 takeovers and runs a month) and the link opens on any phone, with an alert by Telegram (recommended), phone notification, browser or email ([phone alerts](https://unstuck.sh/docs/alerts/)). Or [self-host the relay](https://unstuck.sh/docs/self-host/).

Beyond CAPTCHAs: [sign-in approvals](https://unstuck.sh/docs/approvals/) finish by themselves once the person approves on their phone, and [questions](https://unstuck.sh/docs/questions/) ask for a decision with no page at all.

## 🔒 Safe to hand to a human

- **End-to-end encrypted:** screen, taps and typing are encrypted between your agent and the phone; the relay passes along data it can't read.
- **Locked to the page:** the tab can't leave the site you handed over, so your browser's other logins stay out of reach.
- **Single-use links:** a one-time token and key in the part of the URL that never reaches a server. One person at a time.
- **Audit log without secrets:** every takeover is logged by state and time; what was typed is never recorded.
- **Open-source viewer:** the page the phone opens is this repository's viewer, served from its own address with published checksums.
- **Time-boxed:** takeovers end on Done, Can't solve or your timeout, and your code always gets a clear status back.

The details (encryption, the viewer's integrity hashes, the 6-digit code, allowed sites): [Security](https://unstuck.sh/docs/security/).

## 🧭 Your goal → start here

| Your goal | Start here |
|---|---|
| A first takeover in two minutes | [Quickstart](https://unstuck.sh/docs/quickstart/) |
| Bring a person in only when a check appears | [Unstuck Browser](https://unstuck.sh/docs/browser/) |
| Give Claude Code or another AI agent a "get a human" tool | [Your AI agent](https://unstuck.sh/docs/agents/) and the [agent skill](https://unstuck.sh/docs/skill/) |
| Drive the browser from the shell | [agent-browser](https://unstuck.sh/docs/agent-browser/) |
| Let remote agents use a browser on your own computer | [Unstuck Desktop](https://unstuck.sh/docs/desktop/) |
| Get alerts on your phone | [Phone alerts](https://unstuck.sh/docs/alerts/) |
| Ask the person a question | [Questions](https://unstuck.sh/docs/questions/) |
| Run inside a Cloudflare Worker | [Cloudflare Workers](https://unstuck.sh/docs/cloudflare-workers/) |
| Know exactly what the person can reach | [Security](https://unstuck.sh/docs/security/) |

## Why I built it

One of my scrapers only collected the newest tech news, and sites kept flagging it as a robot. Solving the CAPTCHA myself was fine; getting to it was the problem. So Unstuck hands me the live page when the crawler hits a check it can't pass: a real person answers it, and the crawler carries on.

## Develop

You need Node.js 22+, pnpm 10, [Bun](https://bun.sh) (to build the engine) and [uv](https://docs.astral.sh/uv/) (for the Python SDK's tests).

```bash
pnpm install
pnpm test
pnpm --filter @velmlabs/unstuck-engine build
pnpm e2e:examples
```

Every package keeps test coverage above 90%. `pnpm e2e:examples` runs each example against a real browser and a simulated person on a phone.

## License

- SDKs, engine, viewer, protocol, MCP server, integrations and `computer-use/`: [Apache-2.0](LICENSE-APACHE). Everything you install from npm or PyPI is Apache-2.0.
- Relay (`relay-core`, `relay-node`, `relay-cloudflare`): [AGPL-3.0](LICENSE-AGPL). It matters only if you run your own relay: if you change it and offer it to others, share your changes.
