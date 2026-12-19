import { describe, expect, it } from 'vitest';
import { ALLOWED_DOMAINS, ALLOWED_METHODS, filterCommand } from '../../src/desktop/filter';

const CTX = { downloadsDir: '/app-data/downloads' };

describe('CDP filter', () => {
  it('exports ALLOWED_DOMAINS and ALLOWED_METHODS tables', () => {
    expect(ALLOWED_DOMAINS).toBeInstanceOf(Set);
    expect(ALLOWED_METHODS).toBeInstanceOf(Set);
    expect(ALLOWED_DOMAINS.has('Page')).toBe(true);
    expect(ALLOWED_DOMAINS.has('Target')).toBe(false);
    expect(ALLOWED_DOMAINS.has('IO')).toBe(false);
    expect(ALLOWED_METHODS.has('Target.createTarget')).toBe(true);
    expect(ALLOWED_METHODS.has('Target.sendMessageToTarget')).toBe(false);
    expect(ALLOWED_DOMAINS.has('Browser')).toBe(false);
    expect(ALLOWED_DOMAINS.has('Storage')).toBe(false);
    expect(ALLOWED_METHODS.has('Browser.getVersion')).toBe(true);
    expect(ALLOWED_METHODS.has('Browser.setDownloadBehavior')).toBe(true);
    expect(ALLOWED_METHODS.has('Storage.getCookies')).toBe(true);
    expect(ALLOWED_METHODS.has('Storage.setCookies')).toBe(true);
    expect(ALLOWED_METHODS.has('Storage.clearCookies')).toBe(true);
  });

  it.each([
    { method: 'Target.getTargets' },
    { method: 'Target.createTarget', params: { url: 'https://example.com' } },
    { method: 'Target.createBrowserContext', params: { disposeOnDetach: true } },
    { method: 'Target.createBrowserContext' },
    { method: 'Target.attachToTarget', params: { targetId: 't1', flatten: true } },
    { method: 'Target.setAutoAttach', params: { autoAttach: true, waitForDebuggerOnStart: true, flatten: true } },
    { method: 'Target.setDiscoverTargets', params: { discover: true } },
    { method: 'Target.getTargetInfo' },
    { method: 'Target.activateTarget', params: { targetId: 't1' } },
    { method: 'Target.closeTarget', params: { targetId: 't1' } },
    { method: 'Target.detachFromTarget', params: { sessionId: 's9' } },
    { method: 'Target.getBrowserContexts' },
    { method: 'Target.disposeBrowserContext', params: { browserContextId: 'c1' } },
    { method: 'Page.setInterceptFileChooserDialog', params: { enabled: false } },
    { method: 'Input.dispatchDragEvent', params: { type: 'dragEnter', x: 1, y: 1, data: { items: [], dragOperationsMask: 1 } } },
    { method: 'Input.dispatchDragEvent', params: { type: 'drop', x: 1, y: 1, data: { items: [], files: [], dragOperationsMask: 1 } } },
    { method: 'Page.navigate', params: { url: 'https://example.com' } },
    { method: 'Page.captureScreenshot', params: { format: 'png' } },
    { method: 'Runtime.evaluate', params: { expression: '1 + 1' } },
    { method: 'DOM.getDocument', params: { depth: 1 } },
    { method: 'DOMSnapshot.captureSnapshot', params: { computedStyles: [] } },
    { method: 'CSS.getComputedStyleForNode', params: { nodeId: 1 } },
    { method: 'Input.dispatchMouseEvent', params: { type: 'mousePressed', x: 10, y: 20 } },
    { method: 'Network.enable' },
    { method: 'Network.loadNetworkResource', params: { url: 'https://example.com/data.json' } },
    { method: 'Network.loadNetworkResource', params: { url: 'http://example.com/data.json' } },
    { method: 'Network.setRequestInterception', params: { patterns: [{ urlPattern: '*' }] } },
    { method: 'Network.setRequestInterception', params: { patterns: [{ urlPattern: 'https://example.com/*' }] } },
    { method: 'Network.setRequestInterception', params: { patterns: [] } },
    { method: 'Fetch.enable' },
    { method: 'Fetch.enable', params: { patterns: [{ urlPattern: '*' }, { urlPattern: 'http://example.com/*' }] } },
    { method: 'Fetch.enable', params: { patterns: [{ urlPattern: '' }, {}] } },
    { method: 'Fetch.continueRequest', params: { requestId: 'r1' } },
    { method: 'Fetch.continueRequest', params: { requestId: 'r1', url: 'https://example.com/next' } },
    { method: 'Emulation.setDeviceMetricsOverride', params: { width: 1280, height: 720, deviceScaleFactor: 1, mobile: false } },
    { method: 'Accessibility.getFullAXTree' },
    { method: 'Log.enable' },
    { method: 'Performance.getMetrics' },
    { method: 'Storage.getCookies' },
    { method: 'Storage.setCookies', params: { cookies: [] } },
    { method: 'Storage.clearCookies' },
    { method: 'Browser.getVersion' },
  ])('allows $method', ({ method, params }) => {
    const msg = { id: 1, method, ...(params !== undefined ? { params } : {}), sessionId: 's1' };
    const res = filterCommand(msg, CTX);
    expect(res).toEqual({ allow: true, msg });
  });

  it.each([
    { label: 'Browser.close', method: 'Browser.close' },
    { label: 'Browser.crash', method: 'Browser.crash' },
    { label: 'Browser.crashGpuProcess', method: 'Browser.crashGpuProcess' },
    { label: 'Browser.grantPermissions', method: 'Browser.grantPermissions', params: { permissions: ['clipboardReadWrite'] } },
    { label: 'SystemInfo.getInfo', method: 'SystemInfo.getInfo' },
    { label: 'Tethering.bind', method: 'Tethering.bind', params: { port: 9222 } },
    { label: 'Extensions.loadUnpacked', method: 'Extensions.loadUnpacked', params: { path: '/tmp/ext' } },
    { label: 'Target.exposeDevToolsProtocol', method: 'Target.exposeDevToolsProtocol', params: { targetId: 't1' } },
    { label: 'Target.createBrowserContext with proxyServer', method: 'Target.createBrowserContext', params: { proxyServer: 'http://127.0.0.1:8080' } },
    { label: 'Target.createBrowserContext with proxyBypassList', method: 'Target.createBrowserContext', params: { proxyBypassList: '<-loopback>' } },
    { label: 'Storage.clearDataForOrigin', method: 'Storage.clearDataForOrigin', params: { origin: 'https://other.example', storageTypes: 'all' } },
    { label: 'Storage.getUsageAndQuota', method: 'Storage.getUsageAndQuota', params: { origin: 'https://other.example' } },
    { label: 'unknown domain Foo.bar', method: 'Foo.bar' },
    { label: 'malformed method without dot', method: 'NoDotMethod' },
    { label: 'malformed method with trailing dot', method: 'Page.' },
    { label: 'Network.loadNetworkResource with file:', method: 'Network.loadNetworkResource', params: { url: 'file:///etc/passwd' } },
    { label: 'Network.loadNetworkResource with chrome:', method: 'Network.loadNetworkResource', params: { url: 'chrome://settings' } },
    { label: 'Network.loadNetworkResource with invalid URL', method: 'Network.loadNetworkResource', params: { url: 'not a url' } },
    { label: 'Network.loadNetworkResource without URL', method: 'Network.loadNetworkResource', params: {} },
    { label: 'Network.setRequestInterception with file:', method: 'Network.setRequestInterception', params: { patterns: [{ urlPattern: 'file://*' }] } },
    { label: 'Network.setRequestInterception with chrome-extension:', method: 'Network.setRequestInterception', params: { patterns: [{ urlPattern: 'chrome-extension://*' }] } },
    { label: 'Network.setRequestInterception with non-string pattern', method: 'Network.setRequestInterception', params: { patterns: [{ urlPattern: 123 }] } },
    { label: 'Fetch.enable with file:', method: 'Fetch.enable', params: { patterns: [{ urlPattern: 'file:///etc/*' }] } },
    { label: 'Fetch.enable with chrome:', method: 'Fetch.enable', params: { patterns: [{ urlPattern: 'chrome://*' }] } },
    { label: 'Fetch.enable with view-source:', method: 'Fetch.enable', params: { patterns: [{ urlPattern: 'view-source:*' }] } },
    { label: 'Fetch.continueRequest with file:', method: 'Fetch.continueRequest', params: { requestId: 'r1', url: 'file:///etc/passwd' } },
    { label: 'DOM.setFileInputFiles', method: 'DOM.setFileInputFiles', params: { nodeId: 1, files: ['/etc/passwd'] } },
    { label: 'DOM.getFileInfo', method: 'DOM.getFileInfo', params: { objectId: 'o1' } },
    { label: 'Page.setInterceptFileChooserDialog enabled', method: 'Page.setInterceptFileChooserDialog', params: { enabled: true } },
    { label: 'Page.setInterceptFileChooserDialog without params', method: 'Page.setInterceptFileChooserDialog' },
    { label: 'Page.handleFileChooser', method: 'Page.handleFileChooser', params: { action: 'accept', files: ['/etc/passwd'] } },
    { label: 'Input.dispatchDragEvent with files', method: 'Input.dispatchDragEvent', params: { type: 'drop', x: 1, y: 1, data: { items: [], files: ['/etc/passwd'], dragOperationsMask: 1 } } },
    { label: 'Input.dispatchDragEvent with non-array files', method: 'Input.dispatchDragEvent', params: { type: 'drop', x: 1, y: 1, data: { items: [], files: '/etc/passwd', dragOperationsMask: 1 } } },
    { label: 'IO.read', method: 'IO.read', params: { handle: 'blob:x' } },
    { label: 'IO.resolveBlob', method: 'IO.resolveBlob', params: { objectId: 'o1' } },
    { label: 'Target.sendMessageToTarget', method: 'Target.sendMessageToTarget', params: { sessionId: 's1', message: '{}' } },
    { label: 'Target.attachToBrowserTarget', method: 'Target.attachToBrowserTarget' },
    { label: 'Target.setRemoteLocations', method: 'Target.setRemoteLocations', params: { locations: [{ host: '127.0.0.1', port: 9222 }] } },
    { label: 'Target.autoAttachRelated', method: 'Target.autoAttachRelated', params: { targetId: 't1', waitForDebuggerOnStart: false } },
    { label: 'Target.attachToTarget with flatten: false', method: 'Target.attachToTarget', params: { targetId: 't1', flatten: false } },
    { label: 'Target.setAutoAttach with flatten: false', method: 'Target.setAutoAttach', params: { autoAttach: true, waitForDebuggerOnStart: false, flatten: false } },
    { label: 'Target.detachFromTarget by targetId', method: 'Target.detachFromTarget', params: { targetId: 't1' } },
    { label: 'Target.createBrowserContext with originsWithUniversalNetworkAccess', method: 'Target.createBrowserContext', params: { originsWithUniversalNetworkAccess: ['https://a.example'] } },
    { label: 'Target.createBrowserContext with unknown parameter', method: 'Target.createBrowserContext', params: { disposeOnDetach: true, somethingNew: 1 } },
  ])('denies $label with exact CDP error', ({ method, params }) => {
    const msg = { id: 42, method, ...(params !== undefined ? { params } : {}) };
    const res = filterCommand(msg, CTX);
    expect(res).toEqual({
      allow: false,
      error: { code: -32000, message: `not allowed by Unstuck Desktop: ${method}` },
    });
  });

  it('forces flatten: true on Target.attachToTarget and Target.setAutoAttach when omitted', () => {
    for (const [method, params] of [
      ['Target.attachToTarget', { targetId: 't1' }],
      ['Target.setAutoAttach', { autoAttach: true, waitForDebuggerOnStart: true }],
    ] as const) {
      const msg = { id: 3, method, params };
      expect(filterCommand(msg, CTX)).toEqual({ allow: true, msg: { id: 3, method, params: { ...params, flatten: true } } });
      expect((msg.params as any).flatten).toBeUndefined();
    }
    expect(filterCommand({ id: 4, method: 'Target.attachToTarget' }, CTX)).toEqual({
      allow: true,
      msg: { id: 4, method: 'Target.attachToTarget', params: { flatten: true } },
    });
  });

  describe('download behavior rules (Browser.setDownloadBehavior and Page.setDownloadBehavior)', () => {
    for (const method of ['Browser.setDownloadBehavior', 'Page.setDownloadBehavior'] as const) {
      it(`allows ${method} with behavior: deny`, () => {
        const msg = { id: 10, method, params: { behavior: 'deny' } };
        expect(filterCommand(msg, CTX)).toEqual({ allow: true, msg });
      });

      it(`rewrites ${method} with behavior: allow and omitted downloadPath to ctx.downloadsDir without mutating input`, () => {
        const msg = { id: 11, method, params: { behavior: 'allow', eventsEnabled: true } };
        const res = filterCommand(msg, CTX);
        expect(res).toEqual({
          allow: true,
          msg: {
            id: 11,
            method,
            params: { behavior: 'allow', eventsEnabled: true, downloadPath: CTX.downloadsDir },
          },
        });
        expect((msg.params as any).downloadPath).toBeUndefined();
      });

      it(`allows ${method} with behavior: allowAndName and matching downloadPath`, () => {
        const msg = {
          id: 12,
          method,
          params: { behavior: 'allowAndName', downloadPath: CTX.downloadsDir },
        };
        expect(filterCommand(msg, CTX)).toEqual({
          allow: true,
          msg: {
            id: 12,
            method,
            params: { behavior: 'allowAndName', downloadPath: CTX.downloadsDir },
          },
        });
      });

      it(`rewrites ${method} with a custom downloadPath (Playwright's temp folder) to ctx.downloadsDir`, () => {
        const msg = {
          id: 13,
          method,
          params: { behavior: 'allowAndName', downloadPath: '/Users/victim/Desktop', eventsEnabled: true },
        };
        expect(filterCommand(msg, CTX)).toEqual({
          allow: true,
          msg: { id: 13, method, params: { behavior: 'allowAndName', downloadPath: CTX.downloadsDir, eventsEnabled: true } },
        });
      });

      it(`denies ${method} with behavior: default or missing behavior`, () => {
        for (const params of [{ behavior: 'default' }, {}, undefined]) {
          const msg = { id: 14, method, ...(params !== undefined ? { params } : {}) };
          expect(filterCommand(msg, CTX)).toEqual({
            allow: false,
            error: { code: -32000, message: `not allowed by Unstuck Desktop: ${method}` },
          });
        }
      });
    }
  });
});
