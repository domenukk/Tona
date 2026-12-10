import { test, expect } from '@playwright/test';
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as http from 'node:http';
import * as os from 'node:os';
import * as path from 'node:path';

const REPO_ROOT = path.resolve(__dirname, '..');

const MIME_BY_EXT: Readonly<Record<string, string>> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'application/javascript; charset=utf-8',
  '.mjs': 'application/javascript; charset=utf-8',
  '.wasm': 'application/wasm',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
  '.ttf': 'font/ttf',
  '.otf': 'font/otf',
  '.woff2': 'font/woff2',
  '.wav': 'audio/wav',
  '.frag': 'text/plain; charset=utf-8',
};

interface RecordedRequest {
  readonly url: string;
  readonly status: number;
  readonly bytes: number;
}

interface HeaderlessPagesServer {
  readonly baseUrl: string;
  requests(): readonly RecordedRequest[];
  resetRequests(): void;
  close(): Promise<void>;
}

/**
 * Starts a plain static HTTP server matching GitHub Pages Project Pages (`/<prefix>/`):
 * - Intentionally omits `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy` headers.
 * - Sends `ETag` + `Cache-Control: public, max-age=600` matching GitHub Pages Fastly CDN.
 * - Serves `<siteDir>/404.html` with status 404 on unknown routes under `/<prefix>/`.
 */
async function startHeaderlessPagesServer(
  siteDir: string,
  mountPrefix: string,
): Promise<HeaderlessPagesServer> {
  const normalizedPrefix = mountPrefix.endsWith('/') ? mountPrefix : `${mountPrefix}/`;
  const resolvedSite = path.resolve(siteDir);
  const recorded: RecordedRequest[] = [];

  const server = http.createServer((req, res) => {
    const fullUrl = req.url ?? '/';
    const rawUrl = fullUrl.split('?')[0]?.split('#')[0] ?? '/';
    const pathname = decodeURIComponent(rawUrl);

    if (pathname === normalizedPrefix.slice(0, -1)) {
      res.writeHead(301, { Location: normalizedPrefix });
      res.end();
      return;
    }

    if (!pathname.startsWith(normalizedPrefix)) {
      res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
      res.end('Outside Pages mount prefix');
      return;
    }

    const relReq = pathname.slice(normalizedPrefix.length);
    const candidateRel = relReq === '' || relReq.endsWith('/') ? `${relReq}index.html` : relReq;
    const target = path.resolve(resolvedSite, candidateRel);

    if (target.startsWith(resolvedSite) && fs.existsSync(target) && fs.statSync(target).isFile()) {
      const stat = fs.statSync(target);
      const etag = `"${stat.size}-${Math.trunc(stat.mtimeMs)}"`;
      if (req.headers['if-none-match'] === etag) {
        recorded.push({ url: fullUrl, status: 304, bytes: 0 });
        res.writeHead(304, { ETag: etag, 'Cache-Control': 'public, max-age=600' });
        res.end();
        return;
      }
      const ext = path.extname(target).toLowerCase();
      const mime = MIME_BY_EXT[ext] ?? 'application/octet-stream';
      recorded.push({ url: fullUrl, status: 200, bytes: stat.size });
      res.writeHead(200, {
        'Content-Type': mime,
        'Cache-Control': 'public, max-age=600',
        ETag: etag,
      });
      fs.createReadStream(target).pipe(res);
      return;
    }

    const fallback404 = path.join(resolvedSite, '404.html');
    if (fs.existsSync(fallback404)) {
      const stat = fs.statSync(fallback404);
      recorded.push({ url: fullUrl, status: 404, bytes: stat.size });
      res.writeHead(404, {
        'Content-Type': 'text/html; charset=utf-8',
        'Cache-Control': 'no-cache',
      });
      fs.createReadStream(fallback404).pipe(res);
      return;
    }

    recorded.push({ url: fullUrl, status: 404, bytes: 0 });
    res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
    res.end('Not found');
  });

  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => resolve());
  });

  const addr = server.address();
  if (!addr || typeof addr === 'string') {
    throw new Error('Failed to resolve bound TCP port for headerless Pages server');
  }

  return {
    baseUrl: `http://127.0.0.1:${addr.port}${normalizedPrefix}`,
    requests: () => [...recorded],
    resetRequests: () => {
      recorded.length = 0;
    },
    close: () =>
      new Promise<void>((resolve) => {
        server.close(() => resolve());
      }),
  };
}

async function evaluateAcrossReload<T>(
  page: import('@playwright/test').Page,
  fn: () => T,
  pendingValue: T,
): Promise<T> {
  try {
    return await page.evaluate(fn);
  } catch (err) {
    const msg = String(err instanceof Error ? err.message : err);
    if (msg.includes('Execution context was destroyed') || msg.includes('Target closed')) {
      return pendingValue;
    }
    throw err;
  }
}

test.describe('GitHub Pages Headerless SPA Verification (`tonarack` standalone + `tondaw`)', () => {
  test.setTimeout(150_000);

  test('1. Standalone TonaRack boots DesktopWorker + AudioWorklet, transfers 0 B of WASM on warm reload, and handles cold 404 deep-links', async ({
    browser,
  }) => {
    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'tonarack-pages-e2e-'));
    const siteDir = path.join(tmpRoot, 'site');
    let server: HeaderlessPagesServer | null = null;

    try {
      execFileSync(
        'python3',
        [
          '-B',
          'scripts/build_static_site.py',
          '--mode',
          'tonarack',
          '--base-href',
          '/tonarack-pages/',
          '--output',
          siteDir,
        ],
        { cwd: REPO_ROOT, stdio: 'pipe' },
      );

      server = await startHeaderlessPagesServer(siteDir, '/tonarack-pages/');

      const rawProbe = await fetch(server.baseUrl);
      expect(rawProbe.status).toBe(200);
      expect(rawProbe.headers.get('cross-origin-opener-policy')).toBeNull();
      expect(rawProbe.headers.get('cross-origin-embedder-policy')).toBeNull();

      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const page = await context.newPage();
      const fatalErrors: string[] = [];
      const workerPoolWarnings: string[] = [];
      const consoleLines: string[] = [];
      const missingAssetUrls: string[] = [];

      page.on('pageerror', (err) => {
        const msg = String(err.message || err);
        if (!msg.includes('Using exceptions for control flow')) {
          fatalErrors.push(msg);
        }
      });
      page.on('console', (msg) => {
        const text = msg.text();
        consoleLines.push(text);
        if (/Worker pool init timed out|Audio worker pool init fallback/i.test(text)) {
          workerPoolWarnings.push(text);
        }
      });
      page.on('response', (resp) => {
        if (resp.status() === 404 && !resp.url().endsWith('/jam/deep-link')) {
          missingAssetUrls.push(resp.url());
        }
      });

      await page.goto(server.baseUrl, { waitUntil: 'domcontentloaded' });

      await expect
        .poll(
          async () =>
            evaluateAcrossReload(
              page,
              () => {
                const win = window as unknown as { __tonarackWorkerPoolReady?: boolean };
                const overlay = document.getElementById('loading-overlay');
                const canvas = document.getElementById('tonarack-canvas');
                return {
                  isolated: window.crossOriginIsolated,
                  hasSab: typeof SharedArrayBuffer === 'function',
                  workerPoolReady: Boolean(win.__tonarackWorkerPoolReady),
                  overlayHidden: Boolean(overlay?.classList.contains('hidden')),
                  canvasReady:
                    canvas instanceof HTMLCanvasElement &&
                    canvas.getBoundingClientRect().width >= 400,
                };
              },
              {
                isolated: false,
                hasSab: false,
                workerPoolReady: false,
                overlayHidden: false,
                canvasReady: false,
              },
            ),
          { timeout: 45_000 },
        )
        .toEqual({
          isolated: true,
          hasSab: true,
          workerPoolReady: true,
          overlayHidden: true,
          canvasReady: true,
        });

      expect(
        consoleLines.some((line) =>
          line.includes('Started off-main-thread AudioWorklet + Web Worker audio engine'),
        ),
      ).toBe(true);
      const swControllerUrl = await page.evaluate(
        () => navigator.serviceWorker?.controller?.scriptURL ?? '',
      );
      expect(swControllerUrl.endsWith('/sw.js?coi=1')).toBe(true);
      expect(server.requests().filter((r) => r.status === 404)).toEqual([]);
      expect(workerPoolWarnings).toEqual([]);
      expect(fatalErrors).toEqual([]);
      expect(missingAssetUrls).toEqual([]);

      // Warm reload MUST serve tonarack_bg.wasm from CacheStorage with 0 network bytes transferred!
      server.resetRequests();
      await page.reload({ waitUntil: 'domcontentloaded' });
      await expect
        .poll(
          async () =>
            evaluateAcrossReload(
              page,
              () => ({
                isolated: window.crossOriginIsolated,
                overlayHidden: Boolean(
                  document.getElementById('loading-overlay')?.classList.contains('hidden'),
                ),
              }),
              { isolated: false, overlayHidden: false },
            ),
          { timeout: 30_000 },
        )
        .toEqual({ isolated: true, overlayHidden: true });

      const warmWasmBytes = server
        .requests()
        .filter((r) => r.url.includes('tonarack_bg.wasm'))
        .reduce((acc, r) => acc + r.bytes, 0);
      expect(warmWasmBytes).toBe(0);
      await context.close();

      // Fresh browser context cold direct visit to a 404 SPA deep-link!
      const coldDeepCtx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const coldDeepPage = await coldDeepCtx.newPage();
      await coldDeepPage.goto(`${server.baseUrl}jam/deep-link`, { waitUntil: 'domcontentloaded' });
      await expect
        .poll(
          async () =>
            evaluateAcrossReload(
              coldDeepPage,
              () => {
                const win = window as unknown as { __tonarackWorkerPoolReady?: boolean };
                return {
                  isolated: window.crossOriginIsolated,
                  workerPoolReady: Boolean(win.__tonarackWorkerPoolReady),
                  overlayHidden: Boolean(
                    document.getElementById('loading-overlay')?.classList.contains('hidden'),
                  ),
                };
              },
              { isolated: false, workerPoolReady: false, overlayHidden: false },
            ),
          { timeout: 45_000 },
        )
        .toEqual({ isolated: true, workerPoolReady: true, overlayHidden: true });
      await coldDeepCtx.close();
    } finally {
      if (server) await server.close();
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
  });

  test('2. Tondaw + TonaRack combined Pages bundle has zero pre-reload WASM double-fetch and isolates embedded `modular_synth.html?embed=1` iframe', async ({
    browser,
  }) => {
    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'tondaw-pages-e2e-'));
    const siteDir = path.join(tmpRoot, 'site');
    let server: HeaderlessPagesServer | null = null;

    try {
      execFileSync(
        'python3',
        [
          '-B',
          'scripts/build_static_site.py',
          '--mode',
          'tondaw',
          '--base-href',
          '/tondaw-pages/',
          '--output',
          siteDir,
        ],
        { cwd: REPO_ROOT, stdio: 'pipe' },
      );

      server = await startHeaderlessPagesServer(siteDir, '/tondaw-pages/');

      const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
      const page = await context.newPage();
      const fatalErrors: string[] = [];

      page.on('pageerror', (err) => {
        const msg = String(err.message || err);
        if (!msg.includes('Using exceptions for control flow')) {
          fatalErrors.push(msg);
        }
      });

      await page.goto(server.baseUrl, { waitUntil: 'domcontentloaded' });

      await expect
        .poll(
          async () =>
            evaluateAcrossReload(
              page,
              () => {
                const loader = document.getElementById('tona-studio-loader');
                const loaderHidden = loader
                  ? Number.parseFloat(getComputedStyle(loader).opacity || '1') <= 0.05
                  : true;
                const win = window as unknown as {
                  TonbandBridge?: { getLoopState?: () => string };
                };
                return {
                  isolated: window.crossOriginIsolated,
                  hasSab: typeof SharedArrayBuffer === 'function',
                  loaderHidden,
                  bridgeReady: typeof win.TonbandBridge?.getLoopState === 'function',
                };
              },
              {
                isolated: false,
                hasSab: false,
                loaderHidden: false,
                bridgeReady: false,
              },
            ),
          { timeout: 45_000 },
        )
        .toEqual({
          isolated: true,
          hasSab: true,
          loaderHidden: true,
          bridgeReady: true,
        });

      // Verify main.dart.wasm and tona_studio_wasm_bg.wasm were fetched with 200 OK AT MOST ONCE on cold boot!
      await expect
        .poll(
          () => ({
            mainDart200Count: server!
              .requests()
              .filter((r) => r.status === 200 && r.url.split('?')[0].endsWith('/main.dart.wasm'))
              .length,
            studioWasm200Count: server!
              .requests()
              .filter((r) =>
                r.status === 200 && r.url.split('?')[0].endsWith('/pkg/tona_studio_wasm_bg.wasm'),
              ).length,
          }),
          { timeout: 15_000 },
        )
        .toEqual({ mainDart200Count: 1, studioWasm200Count: 1 });

      // Verify an embedded TonaRack iframe (`modular_synth.html?embed=1`) inherits crossOriginIsolated + Rayon worker pool!
      await page.evaluate(() => {
        const iframe = document.createElement('iframe');
        iframe.id = 'test-tonarack-embed';
        iframe.src = 'modular_synth.html?embed=1';
        iframe.allow = 'autoplay; midi; clipboard-read; clipboard-write; cross-origin-isolated';
        iframe.style.width = '640px';
        iframe.style.height = '480px';
        document.body.appendChild(iframe);
      });

      await expect
        .poll(
          async () =>
            evaluateAcrossReload(
              page,
              () => {
                const iframe = document.getElementById('test-tonarack-embed');
                if (!(iframe instanceof HTMLIFrameElement) || !iframe.contentWindow) {
                  return { iframeIsolated: false, workerPoolReady: false, overlayHidden: false };
                }
                const childWin = iframe.contentWindow as Window & {
                  __tonarackWorkerPoolReady?: boolean;
                };
                const childDoc = iframe.contentDocument;
                return {
                  iframeIsolated: childWin.crossOriginIsolated,
                  workerPoolReady: Boolean(childWin.__tonarackWorkerPoolReady),
                  overlayHidden: Boolean(
                    childDoc?.getElementById('loading-overlay')?.classList.contains('hidden'),
                  ),
                };
              },
              { iframeIsolated: false, workerPoolReady: false, overlayHidden: false },
            ),
          { timeout: 45_000 },
        )
        .toEqual({
          iframeIsolated: true,
          workerPoolReady: true,
          overlayHidden: true,
        });

      expect(fatalErrors).toEqual([]);
      await context.close();
    } finally {
      if (server) await server.close();
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
  });
});
