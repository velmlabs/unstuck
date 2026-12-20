import { act, type ReactElement } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ProfileCookies } from '../src/components/ProfileCookies';
import { Browsers } from '../src/screens/Browsers';
import type { SidecarProfileSiteInfo } from '../src/bridge';

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root | null = null;

beforeEach(() => {
  container = document.createElement('div');
  document.body.appendChild(container);
});

afterEach(() => {
  if (root) {
    act(() => {
      root?.unmount();
    });
    root = null;
  }
  container.remove();
  vi.restoreAllMocks();
});

async function render(el: ReactElement): Promise<void> {
  root = createRoot(container);
  await act(async () => {
    root!.render(el);
  });
}

async function click(el: Element | null): Promise<void> {
  expect(el).not.toBeNull();
  await act(async () => {
    (el as HTMLElement).click();
  });
}

function findButton(label: string | RegExp): HTMLButtonElement | null {
  const buttons = Array.from(container.querySelectorAll('button'));
  return (
    buttons.find((b) => {
      const text = b.textContent?.trim() ?? '';
      return typeof label === 'string' ? text === label : label.test(text);
    }) ?? null
  );
}

describe('ProfileCookies component', () => {
  it('renders loading and empty states cleanly', async () => {
    const onRefresh = vi.fn();
    const onClearSite = vi.fn();

    await render(
      <ProfileCookies
        profileId="work"
        profileName="Work"
        sites={undefined}
        loading
        onRefresh={onRefresh}
        onClearSite={onClearSite}
      />,
    );
    expect(container.textContent).toContain('Work');
    expect(container.textContent).toContain('Loading sites');

    await act(async () => {
      root!.render(
        <ProfileCookies
          profileId="work"
          profileName="Work"
          sites={[]}
          loading={false}
          onRefresh={onRefresh}
          onClearSite={onClearSite}
        />,
      );
    });
    expect(container.textContent).toContain('No stored site sessions');
  });

  it('renders domain list with cookie counts, Refresh, and per-domain Clear action', async () => {
    const onRefresh = vi.fn();
    const onClearSite = vi.fn();
    const sites: SidecarProfileSiteInfo[] = [
      { domain: 'github.com', cookieCount: 4 },
      { domain: 'linear.app', cookieCount: 1 },
    ];

    await render(
      <ProfileCookies
        profileId="work"
        profileName="Work"
        sites={sites}
        loading={false}
        onRefresh={onRefresh}
        onClearSite={onClearSite}
      />,
    );

    expect(container.textContent).toContain('github.com');
    expect(container.textContent).toContain('4 cookies');
    expect(container.textContent).toContain('linear.app');
    expect(container.textContent).toContain('1 cookie');

    await click(findButton('Refresh'));
    expect(onRefresh).toHaveBeenCalledWith('work');

    const clearGithub = container.querySelector('button[aria-label="Clear github.com"]');
    await click(clearGithub);
    expect(onClearSite).toHaveBeenCalledWith('work', 'github.com');
    expect(onClearSite).toHaveBeenCalledTimes(1);
  });
});

describe('Browsers screen cookie & site-session inspector', () => {
  it('toggles Sites panel, sends profile_sites, refreshes, and sends profile_clear_site for one domain', async () => {
    const onSend = vi.fn();
    const onOpenBrowser = vi.fn();
    const onStopAgent = vi.fn();
    const profiles = [
      { id: 'agent', name: 'Agent', isDefault: true, active: false },
      { id: 'work', name: 'Work', isDefault: false, active: true },
    ];

    await render(
      <Browsers
        profiles={profiles}
        agent={null}
        profileSitesById={{
          agent: [
            { domain: 'github.com', cookieCount: 3 },
            { domain: 'stripe.com', cookieCount: 2 },
          ],
        }}
        onSend={onSend}
        onOpenBrowser={onOpenBrowser}
        onStopAgent={onStopAgent}
      />,
    );

    expect(container.textContent).not.toContain('github.com');

    // Open Sites panel for the first profile (agent)
    await click(findButton('Sites'));
    expect(onSend).toHaveBeenCalledWith({ t: 'profile_sites', id: 'agent' });
    expect(container.textContent).toContain('github.com');
    expect(container.textContent).toContain('3 cookies');
    expect(container.textContent).toContain('stripe.com');

    // Refresh
    onSend.mockClear();
    await click(findButton('Refresh'));
    expect(onSend).toHaveBeenCalledWith({ t: 'profile_sites', id: 'agent' });

    // Clear a single domain
    onSend.mockClear();
    const clearStripe = container.querySelector('button[aria-label="Clear stripe.com"]');
    await click(clearStripe);
    expect(onSend).toHaveBeenCalledWith({ t: 'profile_clear_site', id: 'agent', domain: 'stripe.com' });

    // Toggle closed
    await click(findButton('Hide sites'));
    expect(container.textContent).not.toContain('github.com');
  });

  it('displays an error banner if profile_create fails', async () => {
    const onSend = vi.fn().mockImplementation(async (cmd: { t: string }) => {
      if (cmd.t === 'profile_create') {
        throw new Error('sidecar process is not running');
      }
    });

    await render(
      <Browsers
        profiles={[]}
        agent={null}
        onSend={onSend}
        onOpenBrowser={vi.fn()}
        onStopAgent={vi.fn()}
      />,
    );

    const input = container.querySelector('input[placeholder="New profile name"]') as HTMLInputElement;
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
      setter?.call(input, 'My Browser');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await click(findButton('Create profile'));

    const alert = container.querySelector('[role="alert"]');
    expect(alert?.textContent).toContain('sidecar process is not running');
  });
});
