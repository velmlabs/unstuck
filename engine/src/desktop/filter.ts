// Default-deny CDP command filter for Unstuck Desktop.
// Domains that only act inside the agent's pages are allowed as a whole, minus methods that read local files
// (DOM.setFileInputFiles, file choosers, drag-and-drop of files) or reach outside the filter. Target, Browser and
// Storage are method allow-lists: a Target method can open another session or a raw message channel, so new ones are
// refused until reviewed. URL-bearing commands (Page.navigate, Target.createTarget, Fetch.continueRequest,
// Network.loadNetworkResource) are also checked for private hosts asynchronously by the desktop proxy.

export interface CdpCommand {
  id: number;
  method: string;
  params?: any;
  sessionId?: string;
}

export interface FilterContext {
  downloadsDir: string;
}

export type FilterResult<T extends CdpCommand = CdpCommand> =
  | { allow: true; msg: T }
  | { allow: false; error: { code: -32000; message: string } };

export const ALLOWED_DOMAINS: ReadonlySet<string> = new Set([
  'Page',
  'Runtime',
  'DOM',
  'DOMSnapshot',
  'CSS',
  'Input',
  'Network',
  'Fetch',
  'Emulation',
  'Accessibility',
  'Log',
  'Performance',
]);

export const ALLOWED_METHODS: ReadonlySet<string> = new Set([
  // Target: tabs and flat sessions only. No sendMessageToTarget (a raw, unfiltered channel), attachToBrowserTarget,
  // setRemoteLocations, exposeDevToolsProtocol or autoAttachRelated.
  'Target.activateTarget',
  'Target.attachToTarget',
  'Target.closeTarget',
  'Target.createBrowserContext',
  'Target.createTarget',
  'Target.detachFromTarget',
  'Target.disposeBrowserContext',
  'Target.getBrowserContexts',
  'Target.getTargetInfo',
  'Target.getTargets',
  'Target.setAutoAttach',
  'Target.setDiscoverTargets',
  'Storage.getCookies',
  'Storage.setCookies',
  'Storage.clearCookies',
  'Browser.getVersion',
  'Browser.setDownloadBehavior',
]);

/** Methods of allowed domains that hand local files to a page (or announce one), refused outright. */
export const DENIED_METHODS: ReadonlySet<string> = new Set(['DOM.setFileInputFiles', 'DOM.getFileInfo', 'Page.handleFileChooser']);

/** The only Target.createBrowserContext parameter allowed (no proxy, no universal network access origins). */
const BROWSER_CONTEXT_PARAMS: ReadonlySet<string> = new Set(['disposeOnDetach']);

function deny(method: string): { allow: false; error: { code: -32000; message: string } } {
  return {
    allow: false,
    error: { code: -32000, message: `not allowed by Unstuck Desktop: ${method}` },
  };
}

function isHttpUrl(url: unknown): boolean {
  if (typeof url !== 'string') return false;
  try {
    const parsed = new URL(url);
    return parsed.protocol === 'http:' || parsed.protocol === 'https:';
  } catch {
    return false;
  }
}

const SCHEME_RE = /^([a-zA-Z][a-zA-Z0-9+.-]*):/;

function isBlockedUrlPattern(pattern: unknown): boolean {
  if (pattern === undefined || pattern === '') return false;
  if (typeof pattern !== 'string') return true;
  const match = SCHEME_RE.exec(pattern.trim());
  if (!match) return false;
  const scheme = match[1]!.toLowerCase();
  return scheme !== 'http' && scheme !== 'https';
}

function hasBlockedPattern(patterns: unknown): boolean {
  if (!Array.isArray(patterns)) return false;
  return patterns.some((p) => isBlockedUrlPattern(p?.urlPattern));
}

export function filterCommand<T extends CdpCommand>(msg: T, ctx: FilterContext): FilterResult<T> {
  const { method, params } = msg;
  const dot = method.indexOf('.');
  if (dot <= 0 || dot === method.length - 1) return deny(method);

  const domain = method.slice(0, dot);
  if (!ALLOWED_METHODS.has(method) && !ALLOWED_DOMAINS.has(domain)) {
    return deny(method);
  }
  if (DENIED_METHODS.has(method)) return deny(method);

  if (method === 'Target.createBrowserContext') {
    if (Object.keys(params ?? {}).some((k) => !BROWSER_CONTEXT_PARAMS.has(k))) return deny(method);
    return { allow: true, msg };
  }

  if (method === 'Target.attachToTarget' || method === 'Target.setAutoAttach') {
    // Without flatten the agent would get a sendMessageToTarget-style session the filter cannot see into.
    if (params?.flatten === false) return deny(method);
    return { allow: true, msg: { ...msg, params: { ...params, flatten: true } } };
  }

  if (method === 'Target.detachFromTarget') {
    if (typeof params?.sessionId !== 'string') return deny(method);
    return { allow: true, msg };
  }

  if (method === 'Page.setInterceptFileChooserDialog') {
    return params?.enabled === false ? { allow: true, msg } : deny(method);
  }

  if (method === 'Input.dispatchDragEvent') {
    const files = params?.data?.files;
    if (files !== undefined && (!Array.isArray(files) || files.length > 0)) return deny(method);
    return { allow: true, msg };
  }

  if (method === 'Browser.setDownloadBehavior' || method === 'Page.setDownloadBehavior') {
    const behavior = params?.behavior;
    if (behavior === 'deny') {
      return { allow: true, msg };
    }
    if (behavior === 'allow' || behavior === 'allowAndName') {
      if (params.downloadPath !== undefined && params.downloadPath !== ctx.downloadsDir) {
        return deny(method);
      }
      return {
        allow: true,
        msg: { ...msg, params: { ...params, downloadPath: ctx.downloadsDir } },
      };
    }
    return deny(method);
  }

  if (method === 'Network.loadNetworkResource') {
    if (!isHttpUrl(params?.url)) {
      return deny(method);
    }
    return { allow: true, msg };
  }

  if (method === 'Network.setRequestInterception' || method === 'Fetch.enable') {
    if (hasBlockedPattern(params?.patterns)) {
      return deny(method);
    }
    return { allow: true, msg };
  }

  if (method === 'Fetch.continueRequest' && params?.url !== undefined) {
    if (!isHttpUrl(params.url)) {
      return deny(method);
    }
    return { allow: true, msg };
  }

  return { allow: true, msg };
}
