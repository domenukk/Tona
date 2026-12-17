import { test, expect, type Page, type ConsoleMessage, type Request, type Response } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';

/**
 * M40.9 Optimal End-to-End DAW Closure Playwright Chromium Suite.
 *
 * Verifies against an isolated `tona-server` instance in headless Chromium:
 * 1. `M40.1`: Warm-reload `.wasm` strong `ETag` `304 Not Modified` (`0`-byte body, `no-cache`),
 *    self-hosted boot (`0` `gstatic.com`/`fonts.googleapis.com`), `<= 1` Service Worker, and
 *    HTML5 OS `.wav` `DataTransfer` drag-and-drop onto timeline with `0` `pageerror`/console errors.
 * 2. `M40.4`: Top Bar `Export Studio` modal (`WAV`, `FLAC`, `MIDI`, `ALS`, `Video`, `GIF`,
 *    `"From Script"` default) and `Cmd/Ctrl+K` Command Palette (`Export Video`, `Export Project Bundle`).
 * 3. `M40.6`: Live `TonaWasmDspPluginHost.Host` + `TonbandBridge.postWorkletCommand` custom WASM
 *    stereo DSP execution, Web `Preferences` gating, and Left Browser `kIsWeb` `WASM Audio Plug-In` gating.
 * 4. `M40.7`: Brand-free & jargon-free visible Flutter semantics audit and responsive multi-viewport
 *    (`1440x900`, `1280x720`, `390x844`) non-blank PNG render verification (`> 15_000` bytes).
 */

interface SemanticNode {
  readonly label: string;
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

interface WasmDspLoadResult {
  readonly ok: boolean;
  readonly plugin?: {
    readonly id: string;
    readonly name: string;
    readonly hasInit: boolean;
    readonly hasSetParam: boolean;
  };
  readonly error?: string;
}

interface WasmDspHostInstance {
  loadPluginFromBytes(
    wasmSource: ArrayBuffer | ArrayBufferView,
    options: { readonly id: string; readonly name?: string; readonly sampleRate?: number; readonly maxBlockFrames?: number },
  ): WasmDspLoadResult;
  setParam(id: string, index: number, value: number): boolean;
  setBypassed(id: string, bypassed: boolean): boolean;
  unloadPlugin(id: string): boolean;
  processChain(inL: Float32Array, inR: Float32Array, outL: Float32Array, outR: Float32Array, frames: number): void;
}

interface StudioWindow extends Window {
  __tonaStudioReady?: boolean;
  TonbandBridge?: {
    getLoopState: () => string;
    postWorkletCommand: (msg: Record<string, unknown>, activate?: boolean) => void;
  };
  TonaWasmDspPluginHost?: {
    readonly Host?: new (defaultSampleRate?: number, defaultMaxBlockFrames?: number) => WasmDspHostInstance;
  };
}

interface HealthMonitors {
  readonly consoleErrors: string[];
  readonly pageErrors: string[];
  readonly httpErrors: string[];
  readonly externalCdnRequests: string[];
}

const PORT_BASE = 8247;
const SUITE_VIEWPORT = { width: 1600, height: 1000 } as const;
const DESKTOP_1440_VIEWPORT = { width: 1440, height: 900 } as const;
const COMPACT_1280_VIEWPORT = { width: 1280, height: 720 } as const;
const MOBILE_390_VIEWPORT = { width: 390, height: 844 } as const;
const SERVER_START_TIMEOUT_MS = 15_000;
const BOOT_TIMEOUT_MS = 45_000;
const FIND_NODE_TIMEOUT_MS = 12_000;
const MODAL_DISMISS_TIMEOUT_MS = 6_000;
const SETTLE_MS = 350;
const MIN_SCREENSHOT_PNG_BYTES = 15_000;
const MIN_SCREENSHOT_UNIQUE_COLORS = 48;

const WASM_ASSET_PATHS: readonly string[] = [
  '/pkg/tonband_wasm_bg.wasm',
  '/pkg/tona_studio_wasm_bg.wasm',
];
const EXTERNAL_FONT_OR_CDN_HOSTS: readonly string[] = ['gstatic.com', 'fonts.googleapis.com'];

const BANNED_UI_TRADEMARKS: readonly string[] = [
  ['op', '-1'].join(''),
  ['op', '-xy'].join(''),
  ['ko', '-ii'].join(''),
  ['able', 'ton'].join(''),
  ['bit', 'wig'].join(''),
  ['logic', ' pro'].join(''),
  ['fl', ' studio'].join(''),
  ['pro', ' tools'].join(''),
  ['sky', 'net'].join(''),
  ['rho', 'des'].join(''),
  ['wur', 'litzer'].join(''),
  ['mo', 'og'].join(''),
  ['ro', 'land'].join(''),
];
const BANNED_INTERNAL_JARGON: readonly string[] = ['jj working copy', '.vibe / jj', 'tier 1'];

const REPO_ROOT = path.resolve(__dirname, '..');
const TARGET_DIR = process.env.CARGO_TARGET_DIR ?? path.join(REPO_ROOT, 'target');

let port = PORT_BASE;
let baseUrl = '';
let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

function resolveServerBinary(): string {
  const releaseBin = path.join(TARGET_DIR, 'release', 'tona-server');
  if (fs.existsSync(releaseBin)) return releaseBin;
  const debugBin = path.join(TARGET_DIR, 'debug', 'tona-server');
  if (fs.existsSync(debugBin)) return debugBin;
  throw new Error(`tona-server binary not found at ${releaseBin} or ${debugBin}`);
}

async function waitForHealth(url: string, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${url}/api/health`);
      if (res.ok) return true;
    } catch (err) {
      console.debug('Waiting for tona-server health:', err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  return false;
}

async function startStudioServer(): Promise<void> {
  const binPath = resolveServerBinary();
  tempStorageDir = fs.mkdtempSync(path.join(os.tmpdir(), `e2e_m40_${port}_`));
  serverProcess = spawn(
    binPath,
    ['--host', '127.0.0.1', '--port', String(port), '--storage-dir', tempStorageDir],
    { cwd: REPO_ROOT, stdio: 'ignore', detached: true },
  );
  if (!(await waitForHealth(baseUrl, SERVER_START_TIMEOUT_MS))) {
    throw new Error(`tona-server at ${baseUrl} failed health check within ${SERVER_START_TIMEOUT_MS} ms`);
  }
}

async function enableFlutterSemantics(page: Page): Promise<void> {
  await page.evaluate(() => {
    const fvRoot = document.querySelector('flutter-view')?.shadowRoot;
    const alreadyEnabled =
      document.querySelector('flt-semantics') !== null ||
      (fvRoot !== undefined && fvRoot !== null && fvRoot.querySelector('flt-semantics') !== null);
    if (alreadyEnabled) return;
    const ph =
      document.querySelector('flt-semantics-placeholder') ??
      fvRoot?.querySelector('flt-semantics-placeholder');
    if (ph instanceof HTMLElement) ph.click();
  });
}

async function semanticNodes(page: Page): Promise<SemanticNode[]> {
  return page.evaluate(() => {
    const out: { label: string; x: number; y: number; w: number; h: number }[] = [];
    const roots: Array<Document | ShadowRoot> = [document];
    const fv = document.querySelector('flutter-view');
    if (fv?.shadowRoot) roots.push(fv.shadowRoot);
    const gp = document.querySelector('flt-glass-pane');
    if (gp?.shadowRoot) roots.push(gp.shadowRoot);

    for (const root of roots) {
      for (const el of Array.from(root.querySelectorAll('flt-semantics, input, textarea'))) {
        if (el.id === 'tona-studio-loader') continue;
        const aria = el.getAttribute('aria-label') ?? '';
        const placeholder = el.getAttribute('placeholder') ?? '';
        const hasChildSemantics = el.querySelector('flt-semantics') !== null;
        const text = hasChildSemantics ? '' : (el.textContent ?? '');
        const label = (aria || placeholder || text).trim();
        if (!label) continue;
        const rc = el.getBoundingClientRect();
        if (rc.width < 2 || rc.height < 2) continue;
        out.push({ label, x: rc.x, y: rc.y, w: rc.width, h: rc.height });
      }
    }
    return out;
  });
}

async function findNode(
  page: Page,
  predicate: (n: SemanticNode) => boolean,
  description: string,
  timeoutMs = FIND_NODE_TIMEOUT_MS,
): Promise<SemanticNode> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const nodes = await semanticNodes(page);
    if (nodes.length === 0) {
      await enableFlutterSemantics(page);
    }
    const hit = nodes.find(predicate);
    if (hit) return hit;
    await page.waitForTimeout(150);
  }
  const sample = (await semanticNodes(page))
    .slice(0, 40)
    .map((n) => `${n.label.replace(/\s+/g, ' ')} @(${Math.round(n.x)},${Math.round(n.y)})`)
    .join(' | ');
  throw new Error(`Semantics node not found (${description}). Sample nodes: ${sample}`);
}

async function waitForNodeGone(
  page: Page,
  predicate: (n: SemanticNode) => boolean,
  description: string,
  timeoutMs = MODAL_DISMISS_TIMEOUT_MS,
): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (!(await semanticNodes(page)).some(predicate)) return;
    await page.waitForTimeout(120);
  }
  throw new Error(`Expected semantics node to disappear (${description})`);
}

async function clickCenter(page: Page, node: SemanticNode): Promise<void> {
  await page.mouse.click(node.x + node.w / 2, node.y + node.h / 2);
}

async function waitForStudioReadyState(page: Page): Promise<void> {
  const deadline = Date.now() + BOOT_TIMEOUT_MS;
  let booted = false;
  while (Date.now() < deadline) {
    booted = await page.evaluate(() => {
      const w = window as unknown as StudioWindow;
      if (w.__tonaStudioReady !== true) return false;
      const loader = document.getElementById('tona-studio-loader');
      if (loader) {
        const op = Number.parseFloat(getComputedStyle(loader).opacity || '1');
        if (!loader.classList.contains('tona-loader-hide') && op > 0.05) return false;
      }
      const bridge = w.TonbandBridge;
      if (!bridge) return false;
      try {
        const state = JSON.parse(bridge.getLoopState()) as { hasScriptEvents?: boolean };
        return Boolean(state.hasScriptEvents);
      } catch (err) {
        console.debug('Waiting for TonbandBridge loop state JSON:', err);
        return false;
      }
    });
    if (booted) break;
    await page.waitForTimeout(200);
  }
  expect(
    booted,
    'Studio must emit window.__tonaStudioReady === true, hide #tona-studio-loader, and load WASM script events',
  ).toBe(true);
}

const INITIAL_SECTION_FLAG_PATTERN = /^#(vhs_)?intro$/i;

async function bootStudioAndEnableSemantics(page: Page, targetUrl = baseUrl): Promise<void> {
  await page.goto(targetUrl, { waitUntil: 'domcontentloaded' });
  await waitForStudioReadyState(page);
  await enableFlutterSemantics(page);
  await findNode(
    page,
    (n) => INITIAL_SECTION_FLAG_PATTERN.test(n.label),
    'initial timeline section flag',
  );
}

function attachHealthMonitors(page: Page): HealthMonitors {
  const monitors: HealthMonitors = {
    consoleErrors: [],
    pageErrors: [],
    httpErrors: [],
    externalCdnRequests: [],
  };
  page.on('console', (msg: ConsoleMessage) => {
    if (msg.type() === 'error') monitors.consoleErrors.push(msg.text());
  });
  page.on('pageerror', (err: Error) => {
    monitors.pageErrors.push(err.message);
  });
  page.on('request', (req: Request) => {
    const url = req.url().toLowerCase();
    if (EXTERNAL_FONT_OR_CDN_HOSTS.some((host) => url.includes(host))) {
      monitors.externalCdnRequests.push(req.url());
    }
  });
  page.on('response', (res: Response) => {
    if (res.status() >= 400) monitors.httpErrors.push(`${res.status()} ${res.url()}`);
  });
  return monitors;
}

function assertCleanHealth(monitors: HealthMonitors): void {
  expect(monitors.externalCdnRequests, 'Zero gstatic/googleapis CDN requests allowed').toEqual([]);
  expect(monitors.httpErrors, 'Zero HTTP 4xx/5xx responses allowed').toEqual([]);
  expect(monitors.consoleErrors, 'Zero console errors allowed').toEqual([]);
  expect(monitors.pageErrors, 'Zero uncaught page errors allowed').toEqual([]);
}

function assertSemanticsBrandAndJargonFree(nodes: readonly SemanticNode[], contextLabel: string): void {
  expect(nodes.length, `${contextLabel}: expected non-empty visible semantics tree`).toBeGreaterThan(0);
  const violations: string[] = [];
  for (const node of nodes) {
    const lower = node.label.toLowerCase();
    for (const brand of BANNED_UI_TRADEMARKS) {
      if (lower.includes(brand)) violations.push(`[trademark:${brand}] "${node.label}"`);
    }
    for (const jargon of BANNED_INTERNAL_JARGON) {
      if (lower.includes(jargon)) violations.push(`[jargon:${jargon}] "${node.label}"`);
    }
  }
  expect(
    violations,
    `${contextLabel} must expose zero commercial trademarks or internal jargon labels`,
  ).toEqual([]);
}

/**
 * Encodes a self-contained WebAssembly v1 stereo DSP plug-in (`vibe.wasm.dsp.v1`) exporting
 * `memory`, `init(f32)`, `set_param(i32, f32)`, `get_param_count() -> i32`, and
 * `process(inL, inR, outL, outR, frames)` (`outL = inL * gain`, `outR = inR * gain * 0.5`).
 */
function buildStereoGainWasmPluginBytes(): Uint8Array {
  const uleb128 = (n: number): number[] => {
    const out: number[] = [];
    let v = n >>> 0;
    do {
      let b = v & 0x7f;
      v >>>= 7;
      if (v !== 0) b |= 0x80;
      out.push(b);
    } while (v !== 0);
    return out;
  };
  const f32Le = (val: number): number[] => {
    const buf = new ArrayBuffer(4);
    new DataView(buf).setFloat32(0, val, true);
    return Array.from(new Uint8Array(buf));
  };
  const section = (id: number, payload: readonly number[]): number[] => [
    id,
    ...uleb128(payload.length),
    ...payload,
  ];
  const encStr = (s: string): number[] => {
    const utf8 = Array.from(Buffer.from(s, 'utf8'));
    return [...uleb128(utf8.length), ...utf8];
  };

  const fnInit = [0x00, 0x41, 0x00, 0x43, ...f32Le(0.5), 0x38, 0x02, 0x00, 0x0b];
  const fnSetParam = [0x00, 0x20, 0x00, 0x45, 0x04, 0x40, 0x41, 0x00, 0x20, 0x01, 0x38, 0x02, 0x00, 0x0b, 0x0b];
  const fnParamCount = [0x00, 0x41, 0x01, 0x0b];
  const fnProcess = [
    0x02, 0x02, 0x7f, 0x01, 0x7d, 0x41, 0x00, 0x2a, 0x02, 0x00, 0x21, 0x07, 0x41, 0x00, 0x21, 0x05,
    0x02, 0x40, 0x03, 0x40, 0x20, 0x05, 0x20, 0x04, 0x4f, 0x0d, 0x01, 0x20, 0x05, 0x41, 0x02, 0x74,
    0x21, 0x06, 0x20, 0x02, 0x20, 0x06, 0x6a, 0x20, 0x00, 0x20, 0x06, 0x6a, 0x2a, 0x02, 0x00, 0x20,
    0x07, 0x94, 0x38, 0x02, 0x00, 0x20, 0x03, 0x20, 0x06, 0x6a, 0x20, 0x01, 0x20, 0x06, 0x6a, 0x2a,
    0x02, 0x00, 0x20, 0x07, 0x94, 0x43, ...f32Le(0.5), 0x94, 0x38, 0x02, 0x00, 0x20, 0x05, 0x41, 0x01,
    0x6a, 0x21, 0x05, 0x0c, 0x00, 0x0b, 0x0b, 0x0b,
  ];

  const typeSec = section(1, [
    4, 0x60, 1, 0x7d, 0, 0x60, 2, 0x7f, 0x7d, 0, 0x60, 0, 1, 0x7f, 0x60, 5, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0,
  ]);
  const funcSec = section(3, [4, 0, 1, 2, 3]);
  const memSec = section(5, [1, 0x00, 1]);
  const exportSec = section(7, [
    5,
    ...encStr('memory'), 0x02, 0,
    ...encStr('init'), 0x00, 0,
    ...encStr('set_param'), 0x00, 1,
    ...encStr('get_param_count'), 0x00, 2,
    ...encStr('process'), 0x00, 3,
  ]);
  const bodies = [fnInit, fnSetParam, fnParamCount, fnProcess].flatMap((b) => [...uleb128(b.length), ...b]);
  const codeSec = section(10, [4, ...bodies]);
  return new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, ...typeSec, ...funcSec, ...memSec, ...exportSec, ...codeSec]);
}

async function countPngUniqueColors(page: Page, pngBytes: Buffer): Promise<number> {
  const b64 = pngBytes.toString('base64');
  return page.evaluate(async (encoded) => {
    const bin = atob(encoded);
    const u8 = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i += 1) u8[i] = bin.charCodeAt(i);
    const bmp = await createImageBitmap(new Blob([u8], { type: 'image/png' }));
    const w = Math.min(240, bmp.width);
    const h = Math.min(240, bmp.height);
    const canvas = document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext('2d');
    if (!ctx) {
      bmp.close();
      return 0;
    }
    ctx.drawImage(bmp, 0, 0, w, h);
    bmp.close();
    const data = ctx.getImageData(0, 0, w, h).data;
    const seen = new Set<number>();
    for (let i = 0; i < data.length; i += 4) {
      seen.add((data[i] << 16) | (data[i + 1] << 8) | data[i + 2]);
    }
    return seen.size;
  }, b64);
}

async function verifyNonBlankViewportScreenshot(
  page: Page,
  viewportLabel: string,
  minBytes = MIN_SCREENSHOT_PNG_BYTES,
  minUniqueColors = MIN_SCREENSHOT_UNIQUE_COLORS,
): Promise<void> {
  const deadline = Date.now() + 12_000;
  let lastBytes = 0;
  let lastColors = 0;
  while (Date.now() < deadline) {
    const buffer = await page.screenshot({ type: 'png' });
    lastBytes = buffer.byteLength;
    if (lastBytes > minBytes) {
      lastColors = await countPngUniqueColors(page, buffer);
      if (lastColors >= minUniqueColors) {
        expect(lastBytes, `${viewportLabel} PNG buffer must exceed ${minBytes} bytes`).toBeGreaterThan(minBytes);
        expect(lastColors, `${viewportLabel} PNG must render >= ${minUniqueColors} colors`).toBeGreaterThanOrEqual(
          minUniqueColors,
        );
        return;
      }
    }
    await page.waitForTimeout(250);
  }
  throw new Error(
    `Screenshot at ${viewportLabel} remained blank or undersized (bytes=${lastBytes}, uniqueColors=${lastColors})`,
  );
}

test.use({
  viewport: SUITE_VIEWPORT,
  launchOptions: {
    args: [
      '--disable-dev-shm-usage',
      '--disable-gpu-sandbox',
      '--autoplay-policy=no-user-gesture-required',
      '--enable-webgl',
      '--use-gl=angle',
      '--use-angle=swiftshader',
      '--enable-unsafe-swiftshader',
    ],
  },
});

test.describe('M40.9 Optimal End-to-End DAW Closure Verification', () => {
  test.beforeAll(async ({}, testInfo) => {
    port = PORT_BASE + testInfo.parallelIndex;
    baseUrl = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${port}`;
    if (!process.env.TONA_STUDIO_URL) {
      await startStudioServer();
    }
  });

  test.afterEach(async ({ page }) => {
    try {
      if (!page.isClosed()) {
        await page.goto('about:blank');
      }
    } catch (err) {
      console.debug('Page already closed during teardown:', err);
    }
  });

  test.afterAll(() => {
    if (serverProcess?.pid) {
      try {
        process.kill(-serverProcess.pid, 'SIGTERM');
      } catch (err) {
        console.warn('tona-server process already exited:', err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test('1. M40.1: Warm-reload .wasm ETag 304 Not Modified, self-hosted boot (0 gstatic), single SW, & HTML5 OS .wav drag-and-drop', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    const coldWasmUrls: string[] = [];
    const onColdResponse = (res: Response): void => {
      if (res.url().includes('.wasm')) coldWasmUrls.push(res.url());
    };
    page.on('response', onColdResponse);

    await bootStudioAndEnableSemantics(page);
    page.off('response', onColdResponse);

    const swState = await page.evaluate(async () => {
      if (!('serviceWorker' in navigator)) return { count: 0, urls: [] as string[] };
      const regs = await navigator.serviceWorker.getRegistrations();
      const urls = regs.map(
        (r) => r.active?.scriptURL ?? r.waiting?.scriptURL ?? r.installing?.scriptURL ?? '',
      );
      return { count: regs.length, urls };
    });
    expect(swState.count, 'At most one Service Worker registration may exist').toBeLessThanOrEqual(1);
    expect(swState.urls.some((u) => u.includes('flutter_service_worker.js'))).toBe(false);
    expect(coldWasmUrls.length, 'Cold boot must load .wasm bundles').toBeGreaterThan(0);

    for (const wasmPath of WASM_ASSET_PATHS) {
      const wasmUrl = `${baseUrl}${wasmPath}`;
      const coldRes = await fetch(wasmUrl, { headers: { 'Accept-Encoding': 'gzip' } });
      expect(coldRes.status, `Cold GET ${wasmPath} must return 200 OK`).toBe(200);
      const etag = coldRes.headers.get('etag') ?? '';
      expect(etag.length).toBeGreaterThan(8);
      expect(etag.startsWith('W/'), `${wasmPath} ETag must be strong`).toBe(false);
      expect(etag.startsWith('"') && etag.endsWith('"')).toBe(true);
      expect(coldRes.headers.get('cache-control')).toBe('no-cache');
      expect((await coldRes.arrayBuffer()).byteLength).toBeGreaterThan(1024);

      const warmRes = await fetch(wasmUrl, {
        headers: { 'Accept-Encoding': 'gzip', 'If-None-Match': etag },
      });
      expect(warmRes.status, `Warm conditional GET ${wasmPath} must return 304`).toBe(304);
      expect(warmRes.headers.get('etag')).toBe(etag);
      expect((await warmRes.arrayBuffer()).byteLength).toBe(0);
    }

    const warmReloadWasmStatuses: Array<{ url: string; status: number; fromSw: boolean }> = [];
    const onWarmResponse = (res: Response): void => {
      if (res.url().includes('.wasm')) {
        warmReloadWasmStatuses.push({
          url: res.url(),
          status: res.status(),
          fromSw: res.fromServiceWorker(),
        });
      }
    };
    page.on('response', onWarmResponse);
    await page.reload({ waitUntil: 'domcontentloaded' });
    await waitForStudioReadyState(page);
    await enableFlutterSemantics(page);
    const introFlag = await findNode(
      page,
      (n) => INITIAL_SECTION_FLAG_PATTERN.test(n.label),
      'intro section flag after warm reload',
    );
    page.off('response', onWarmResponse);

    const nonSwNetworkWasm = warmReloadWasmStatuses.filter((r) => !r.fromSw);
    if (nonSwNetworkWasm.length > 0) {
      expect(nonSwNetworkWasm.some((r) => r.status === 304)).toBe(true);
    }

    const dropResult = await page.evaluate(
      ({ clientX, clientY }) => {
        const sampleRate = 24_000;
        const numSamples = 2_400;
        const dataBytes = numSamples * 2;
        const buffer = new ArrayBuffer(44 + dataBytes);
        const view = new DataView(buffer);
        const writeAscii = (offset: number, text: string): void => {
          for (let i = 0; i < text.length; i += 1) view.setUint8(offset + i, text.charCodeAt(i));
        };
        writeAscii(0, 'RIFF');
        view.setUint32(4, 36 + dataBytes, true);
        writeAscii(8, 'WAVE');
        writeAscii(12, 'fmt ');
        view.setUint32(16, 16, true);
        view.setUint16(20, 1, true);
        view.setUint16(22, 1, true);
        view.setUint32(24, sampleRate, true);
        view.setUint32(28, sampleRate * 2, true);
        view.setUint16(32, 2, true);
        view.setUint16(34, 16, true);
        writeAscii(36, 'data');
        view.setUint32(40, dataBytes, true);
        for (let i = 0; i < numSamples; i += 1) {
          const s = Math.sin((2.0 * Math.PI * 440.0 * i) / sampleRate) * 0.45;
          view.setInt16(44 + i * 2, Math.round(s * 32767), true);
        }

        const dt = new DataTransfer();
        dt.items.add(new File([new Uint8Array(buffer)], 'drop_loop.wav', { type: 'audio/wav' }));
        const target =
          document.elementFromPoint(clientX, clientY) ??
          document.querySelector('flutter-view') ??
          document.body;
        const mkDrag = (type: string): DragEvent =>
          new DragEvent(type, { bubbles: true, cancelable: true, clientX, clientY, dataTransfer: dt });
        const dragEnter = mkDrag('dragenter');
        const dragOver = mkDrag('dragover');
        const drop = mkDrag('drop');
        target.dispatchEvent(dragEnter);
        target.dispatchEvent(dragOver);
        target.dispatchEvent(drop);
        return {
          typesArrayCheck: Array.isArray(dt.types),
          fileCount: dt.files.length,
          dragOverDefaultPrevented: dragOver.defaultPrevented,
          dropDefaultPrevented: drop.defaultPrevented,
        };
      },
      { clientX: Math.round(introFlag.x + 72), clientY: Math.round(introFlag.y + 64) },
    );

    expect(dropResult.typesArrayCheck).toBe(true);
    expect(dropResult.fileCount).toBe(1);
    expect(dropResult.dragOverDefaultPrevented).toBe(true);
    expect(dropResult.dropDefaultPrevented).toBe(true);

    await page.waitForTimeout(600);
    assertCleanHealth(monitors);
  });

  test('2. M40.4: First-Class Export Studio Modal ("From Script" default) & Cmd+K Command Palette (Export Video / Export Project Bundle)', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await bootStudioAndEnableSemantics(page);

    const topExportBtn = await findNode(
      page,
      (n) => n.label.includes('Export') && n.y < 52,
      'Top Bar Export button',
    );
    await clickCenter(page, topExportBtn);
    await page.waitForTimeout(SETTLE_MS);

    await findNode(
      page,
      (n) => n.label === 'From Script' || n.label.includes('From Script'),
      'Export Studio "From Script" default video scene option',
    );
    const modalNodes = (await semanticNodes(page)).filter((n) => n.y >= 52);
    const requiredExportFormatChecks: ReadonlyArray<{
      readonly name: string;
      readonly match: (label: string) => boolean;
    }> = [
      { name: 'WAV', match: (l) => l.includes('WAV') },
      { name: 'FLAC', match: (l) => l.includes('FLAC') },
      { name: 'MIDI', match: (l) => l.includes('MIDI') },
      { name: 'ALS', match: (l) => /\.als\b|\bALS\b/i.test(l) },
      { name: 'Video', match: (l) => l.includes('Video') },
      { name: 'GIF', match: (l) => l.includes('GIF') },
    ];
    for (const fmt of requiredExportFormatChecks) {
      expect(
        modalNodes.some((n) => fmt.match(n.label)),
        `Export Studio must expose format option: ${fmt.name}`,
      ).toBe(true);
    }

    await page.keyboard.press('Escape');
    await waitForNodeGone(
      page,
      (n) => n.label.includes('WAV Master'),
      'Export Studio modal dismissed on Escape',
    );
    await page.waitForTimeout(SETTLE_MS);

    await page.keyboard.press('Control+k');
    await page.waitForTimeout(SETTLE_MS);

    await page.keyboard.type('Export', { delay: 20 });
    await page.waitForTimeout(SETTLE_MS);
    await findNode(page, (n) => n.label.includes('Export Video'), 'Palette Export Video under "Export"');
    await findNode(
      page,
      (n) => n.label.includes('Export Project Bundle'),
      'Palette Export Project Bundle under "Export"',
    );

    await page.keyboard.type(' Video', { delay: 20 });
    await page.waitForTimeout(SETTLE_MS);
    await findNode(
      page,
      (n) => n.label.includes('Export Video'),
      'Palette Export Video under "Export Video"',
    );

    await page.keyboard.press('Control+a');
    await page.keyboard.type('Export Project Bundle', { delay: 20 });
    await page.waitForTimeout(SETTLE_MS);
    await findNode(
      page,
      (n) => n.label.includes('Export Project Bundle'),
      'Palette Export Project Bundle under "Export Project Bundle"',
    );

    await page.keyboard.press('Escape');
    await waitForNodeGone(
      page,
      (n) => n.label.includes('Export Project Bundle'),
      'Command Palette dismissed on Escape',
    );

    assertCleanHealth(monitors);
  });

  test('3. M40.6: Web TonaWasmDspPluginHost + TonbandBridge.postWorkletCommand live wiring & kIsWeb native path/VST3 gating', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await bootStudioAndEnableSemantics(page);

    const wasmPluginBytes = Array.from(buildStereoGainWasmPluginBytes());
    const dspHostVerification = await page.evaluate((rawBytes: number[]) => {
      const w = window as unknown as StudioWindow;
      const HostCtor = w.TonaWasmDspPluginHost?.Host;
      const postWorkletCommand = w.TonbandBridge?.postWorkletCommand;
      if (typeof HostCtor !== 'function' || typeof postWorkletCommand !== 'function') {
        return {
          hasHostCtor: typeof HostCtor === 'function',
          hasPostWorkletCommand: typeof postWorkletCommand === 'function',
          loadedOk: false,
          paramUpdated: false,
          outL0: 0,
          outR0: 0,
          outLUpdated: 0,
          outRUpdated: 0,
          bypassSampleL: 0,
          unloadedOk: false,
        };
      }

      const wasmBytes = new Uint8Array(rawBytes);
      const host = new HostCtor(48_000, 128);
      const loadRes = host.loadPluginFromBytes(wasmBytes, {
        id: 'm40_e2e_stereo_gain',
        name: 'M40 E2E Stereo Gain',
        sampleRate: 48_000,
        maxBlockFrames: 128,
      });

      const frames = 128;
      const inL = new Float32Array(frames).fill(0.8);
      const inR = new Float32Array(frames).fill(-0.6);
      const outL = new Float32Array(frames);
      const outR = new Float32Array(frames);

      host.processChain(inL, inR, outL, outR, frames);
      const outL0 = outL[0];
      const outR0 = outR[0];

      const paramUpdated = host.setParam('m40_e2e_stereo_gain', 0, 0.75);
      host.processChain(inL, inR, outL, outR, frames);
      const outLUpdated = outL[0];
      const outRUpdated = outR[0];

      host.setBypassed('m40_e2e_stereo_gain', true);
      host.processChain(inL, inR, outL, outR, frames);
      const bypassSampleL = outL[0];

      postWorkletCommand({
        type: 'load_wasm_plugin',
        id: 'm40_worklet_gain',
        name: 'M40 Worklet Gain',
        wasmBytes,
        sampleRate: 48_000,
      });
      postWorkletCommand({ type: 'unload_wasm_plugin', id: 'm40_worklet_gain' });

      return {
        hasHostCtor: true,
        hasPostWorkletCommand: true,
        loadedOk: loadRes.ok && Boolean(loadRes.plugin?.hasInit && loadRes.plugin?.hasSetParam),
        paramUpdated,
        outL0,
        outR0,
        outLUpdated,
        outRUpdated,
        bypassSampleL,
        unloadedOk: host.unloadPlugin('m40_e2e_stereo_gain'),
      };
    }, wasmPluginBytes);

    expect(dspHostVerification.hasHostCtor).toBe(true);
    expect(dspHostVerification.hasPostWorkletCommand).toBe(true);
    expect(dspHostVerification.loadedOk).toBe(true);
    expect(dspHostVerification.paramUpdated).toBe(true);
    expect(dspHostVerification.outL0).toBeCloseTo(0.4, 5);
    expect(dspHostVerification.outR0).toBeCloseTo(-0.15, 5);
    expect(dspHostVerification.outLUpdated).toBeCloseTo(0.6, 5);
    expect(dspHostVerification.outRUpdated).toBeCloseTo(-0.225, 5);
    expect(dspHostVerification.bypassSampleL).toBeCloseTo(0.8, 5);
    expect(dspHostVerification.unloadedOk).toBe(true);

    const prefsBtn = await findNode(page, (n) => n.label.includes('Preferences') && n.y < 52, 'Preferences button');
    await clickCenter(page, prefsBtn);
    await findNode(page, (n) => n.label.includes('WebAssembly Audio Plug-Ins'), 'WebAssembly Audio Plug-Ins header');
    await findNode(page, (n) => n.label.includes('Load WASM Plug-In'), 'Load WASM Plug-In button');

    const audioTabLabels = (await semanticNodes(page)).map((n) => n.label);
    expect(audioTabLabels.some((l) => l.includes('Plugins & Remote VST'))).toBe(false);
    expect(audioTabLabels.some((l) => l.includes('Audio Driver Backend'))).toBe(false);
    expect(audioTabLabels.some((l) => l.includes('Channel Routing Matrix'))).toBe(false);
    expect(audioTabLabels.some((l) => l.includes('VST3'))).toBe(false);

    const filesAndExportTab = await findNode(page, (n) => n.label.includes('Files & Export'), 'Files & Export tab');
    await clickCenter(page, filesAndExportTab);
    await page.waitForTimeout(SETTLE_MS);

    const workspaceTabLabels = (await semanticNodes(page)).map((n) => n.label);
    expect(workspaceTabLabels.some((l) => l.includes('Storage Path'))).toBe(false);
    expect(workspaceTabLabels.some((l) => l.includes('Default Project Workspace Directory'))).toBe(false);
    expect(workspaceTabLabels.some((l) => l.includes('VST3'))).toBe(false);

    await page.keyboard.press('Escape');
    await waitForNodeGone(page, (n) => n.label.includes('Files & Export'), 'Preferences dismissed');
    await page.waitForTimeout(SETTLE_MS);

    const existingNodes = await semanticNodes(page);
    const browserAlreadyOpen = existingNodes.some((n) => n.label === 'Effects' && n.x < 340 && n.y < 120);
    if (!browserAlreadyOpen) {
      const toggleBrowserBtn = await findNode(page, (n) => n.label.includes('Toggle Browser') && n.y < 52, 'Toggle Browser');
      await clickCenter(page, toggleBrowserBtn);
      await page.waitForTimeout(SETTLE_MS);
    }

    const browserInstrumentNodes = (await semanticNodes(page)).filter((n) => n.x < 340);
    expect(browserInstrumentNodes.some((n) => /\b(VST3|CLAP)\b/.test(n.label))).toBe(false);

    const effectsTab = await findNode(page, (n) => n.label === 'Effects' && n.x < 340 && n.y < 120, 'Effects tab');
    await clickCenter(page, effectsTab);
    await page.waitForTimeout(SETTLE_MS);

    await findNode(page, (n) => n.label.includes('WASM Audio Plug-In') && n.x < 340, 'WASM Audio Plug-In browser item');
    const browserEffectsNodes = (await semanticNodes(page)).filter((n) => n.x < 340);
    expect(browserEffectsNodes.some((n) => /\b(VST3|CLAP)\b/.test(n.label))).toBe(false);

    assertCleanHealth(monitors);
  });

  test('4. M40.7: Brand-free UI semantics audit & responsive multi-viewport (1440x900, 1280x720, 390x844) non-blank verification', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);

    // A. Desktop 1440x900: brand-free & jargon-free semantics, unclipped top bar, & non-blank PNG.
    await page.setViewportSize(DESKTOP_1440_VIEWPORT);
    await bootStudioAndEnableSemantics(page);
    await page.waitForTimeout(SETTLE_MS);

    assertSemanticsBrandAndJargonFree(await semanticNodes(page), 'Studio Shell @ 1440x900');
    await verifyNonBlankViewportScreenshot(page, '1440x900');

    const export1440 = await findNode(page, (n) => n.label.includes('Export') && n.y < 52, 'Export @ 1440x900');
    const prefs1440 = await findNode(page, (n) => n.label.includes('Preferences') && n.y < 52, 'Prefs @ 1440x900');
    expect(export1440.x + export1440.w).toBeLessThanOrEqual(DESKTOP_1440_VIEWPORT.width + 0.5);
    expect(prefs1440.x + prefs1440.w).toBeLessThanOrEqual(DESKTOP_1440_VIEWPORT.width + 0.5);

    await clickCenter(page, prefs1440);
    const themeTab = await findNode(page, (n) => n.label.includes('Theme & Colors'), 'Theme & Colors tab');
    await clickCenter(page, themeTab);
    await page.waitForTimeout(SETTLE_MS);
    assertSemanticsBrandAndJargonFree(await semanticNodes(page), 'Preferences Theme & Colors @ 1440x900');

    const shortcutsTab = await findNode(page, (n) => n.label.includes('Shortcuts'), 'Shortcuts tab');
    await clickCenter(page, shortcutsTab);
    await page.waitForTimeout(SETTLE_MS);
    assertSemanticsBrandAndJargonFree(await semanticNodes(page), 'Preferences Shortcuts @ 1440x900');

    await page.keyboard.press('Escape');
    await waitForNodeGone(page, (n) => n.label.includes('Theme & Colors'), 'Preferences dismissed');
    await page.waitForTimeout(SETTLE_MS);

    // B. Compact Desktop 1280x720: unclipped top bar, brand-free semantics, & non-blank PNG.
    await page.setViewportSize(COMPACT_1280_VIEWPORT);
    await page.waitForTimeout(SETTLE_MS);
    await enableFlutterSemantics(page);

    assertSemanticsBrandAndJargonFree(await semanticNodes(page), 'Studio Shell @ 1280x720');
    const export1280 = await findNode(
      page,
      (n) => n.label.includes('Export') && n.y < 52,
      'Export button @ 1280x720',
    );
    const prefs1280 = await findNode(
      page,
      (n) => n.label.includes('Preferences') && n.y < 52,
      'Preferences button @ 1280x720',
    );
    expect(export1280.x + export1280.w).toBeLessThanOrEqual(COMPACT_1280_VIEWPORT.width + 0.5);
    expect(prefs1280.x + prefs1280.w).toBeLessThanOrEqual(COMPACT_1280_VIEWPORT.width + 0.5);
    await verifyNonBlankViewportScreenshot(page, '1280x720');

    // C. Mobile 390x844: adaptive mobile shell, brand-free semantics, & non-blank PNG (> 15,000 bytes).
    await page.setViewportSize(MOBILE_390_VIEWPORT);
    await page.waitForTimeout(500);
    await enableFlutterSemantics(page);

    const deadlineMobile = Date.now() + FIND_NODE_TIMEOUT_MS;
    let mobileNodes: SemanticNode[] = [];
    while (Date.now() < deadlineMobile) {
      await enableFlutterSemantics(page);
      mobileNodes = await semanticNodes(page);
      if (mobileNodes.length >= 4) break;
      await page.waitForTimeout(150);
    }
    expect(mobileNodes.length).toBeGreaterThanOrEqual(4);
    assertSemanticsBrandAndJargonFree(mobileNodes, 'Mobile Studio Shell @ 390x844');
    await verifyNonBlankViewportScreenshot(page, '390x844');

    assertCleanHealth(monitors);
  });
});
