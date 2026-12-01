import { test, expect, type Page, type ConsoleMessage, type Request, type Response, type WebSocket as PwWebSocket } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';
import * as zlib from 'zlib';

/**
 * M40.1–M40.8c Comprehensive Workflows & Cross-Track Seams Playwright Chromium E2E Suite.
 * Companion to `e2e/m40_optimal_daw_e2e.spec.ts` covering AI wire DTO, HTML5 `.wav`+`.mid` drop,
 * multi-take comping/CAS/freeze/consolidate/undo/jj/presets, all 8 Export Studio downloads,
 * Piano Roll/EQ/Mixer/Live/QWERTY/Rename+Share, 1280x720 soft-wrap gutter, AudioWorklet WASM DSP, & offline boot.
 */

interface SemanticNode { readonly label: string; readonly x: number; readonly y: number; readonly w: number; readonly h: number; }
interface AudioHealthStats { readonly isPlaying: boolean; readonly currentBeat: number; readonly blocksProcessed: number; readonly nonSilentBlocks: number; readonly scriptReloadCount: number; readonly peakL: number; readonly peakR: number; }
interface CapturedExportArtifact { readonly filename: string; readonly mimeType: string; readonly href: string; readonly bytes: Buffer; }
interface E2eWorkerClient { readonly worker: Worker; readonly audioPort: MessagePort | null; call(req: Record<string, unknown>): Promise<Record<string, unknown>>; close(): void; }
interface HealthMonitors { readonly consoleErrors: string[]; readonly pageErrors: string[]; readonly httpErrors: string[]; readonly sampleHttpErrors: string[]; readonly externalCdnRequests: string[]; }

interface StudioWindow extends Window {
  __tonaStudioReady?: boolean;
  __tonaCapturedDownloads?: Array<{ readonly filename: string; readonly mimeType: string; readonly href: string; readonly bytesPromise: Promise<number[]> }>;
  __tonaDownloadInterceptorInstalled?: boolean;
  __tonaOpenE2eWorker?: (projectId: string, withAudioPort?: boolean) => Promise<E2eWorkerClient>;
  __tonaReadIdbCasBlob?: (sha256: string) => Promise<Uint8Array | null>;
  TonbandBridge?: {
    getLoopState: () => string; getLastLoadedScript: () => string; getAudioHealthStats: () => AudioHealthStats;
    getMessagePort: () => MessagePort | null; postWorkletCommand: (msg: Record<string, unknown>, activate?: boolean) => void; setPlaying: (playing: boolean, bpm?: number) => void;
  };
  TonaWebVideoMuxer?: { buildFragmentGlslFromOptions: (opts: Record<string, unknown>) => string | { readonly glsl: string; readonly isCustomShader: boolean } };
}

const PORT_BASE = 8267, SERVER_START_TIMEOUT_MS = 15_000, BOOT_TIMEOUT_MS = 45_000, FIND_NODE_TIMEOUT_MS = 14_000, DOWNLOAD_TIMEOUT_MS = 60_000, SETTLE_MS = 350;
const SUITE_VIEWPORT = { width: 1600, height: 1000 } as const, COMPACT_1280_VIEWPORT = { width: 1280, height: 720 } as const;
const TRACK_BINDING_PATTERN = /^\s*[a-zA-Z_]\w*\s*=\s*(?!VideoOut\b|Video\b|Bus\b|Master\b)[A-Z]\w*\s*\(/gm;
const EXTERNAL_CDN_HOSTS: readonly string[] = ['gstatic.com', 'fonts.googleapis.com'];
const REPO_ROOT = path.resolve(__dirname, '..'), TARGET_DIR = process.env.CARGO_TARGET_DIR ?? path.join(REPO_ROOT, 'target');
const EXPLICIT_BASE_URL = (process.env.PLAYWRIGHT_BASE_URL ?? process.env.TONA_STUDIO_URL ?? '').trim().replace(/\/+$/, '');

let port = PORT_BASE, baseUrl = EXPLICIT_BASE_URL || 'http://127.0.0.1:3001', serverProcess: ChildProcess | null = null, tempStorageDir = '';

function resolveServerBinary(): string {
  for (const profile of ['release', 'debug']) {
    const candidate = path.join(TARGET_DIR, profile, 'tona-server');
    if (fs.existsSync(candidate)) return candidate;
  }
  throw new Error(`tona-server binary not found in ${TARGET_DIR}`);
}

async function waitForHealth(url: string, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try { if ((await fetch(`${url}/api/health`)).ok) return true; } catch (err) { console.debug('Waiting for health:', err); }
    await new Promise((r) => setTimeout(r, 150));
  }
  return false;
}

async function startIsolatedStudioServer(): Promise<void> {
  tempStorageDir = path.join(TARGET_DIR, `e2e_m40_workflows_${port}_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });
  serverProcess = spawn(resolveServerBinary(), ['--host', '127.0.0.1', '--port', String(port), '--storage-dir', tempStorageDir], { cwd: REPO_ROOT, stdio: 'ignore', detached: true });
  if (!(await waitForHealth(baseUrl, SERVER_START_TIMEOUT_MS))) throw new Error(`tona-server at ${baseUrl} failed health check`);
}

function attachHealthMonitors(page: Page): HealthMonitors {
  const monitors: HealthMonitors = { consoleErrors: [], pageErrors: [], httpErrors: [], sampleHttpErrors: [], externalCdnRequests: [] };
  page.on('console', (msg: ConsoleMessage) => { if (msg.type() === 'error') monitors.consoleErrors.push(msg.text()); });
  page.on('pageerror', (err: Error) => monitors.pageErrors.push(err.message));
  page.on('request', (req: Request) => {
    const lower = req.url().toLowerCase();
    if (EXTERNAL_CDN_HOSTS.some((h) => lower.includes(h))) monitors.externalCdnRequests.push(req.url());
  });
  page.on('response', (res: Response) => {
    if (res.status() >= 400) {
      const entry = `${res.status()} ${res.url()}`;
      monitors.httpErrors.push(entry);
      if (res.url().includes('/samples/')) monitors.sampleHttpErrors.push(entry);
    }
  });
  return monitors;
}

function assertCleanHealth(monitors: HealthMonitors): void {
  expect(monitors.externalCdnRequests, 'Zero gstatic/googleapis CDN requests allowed').toEqual([]);
  expect(monitors.sampleHttpErrors, 'Zero /samples/* HTTP 4xx/5xx responses allowed').toEqual([]);
  expect(monitors.httpErrors, 'Zero HTTP 4xx/5xx responses allowed').toEqual([]);
  expect(monitors.consoleErrors, 'Zero console errors allowed').toEqual([]);
  expect(monitors.pageErrors, 'Zero uncaught page errors allowed').toEqual([]);
}

async function enableFlutterSemantics(page: Page): Promise<void> {
  await page.evaluate(() => {
    const fvRoot = document.querySelector('flutter-view')?.shadowRoot;
    if (document.querySelector('flt-semantics') || fvRoot?.querySelector('flt-semantics')) return;
    const ph = document.querySelector('flt-semantics-placeholder') ?? fvRoot?.querySelector('flt-semantics-placeholder');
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
        const text = el.querySelector('flt-semantics') !== null ? '' : (el.textContent ?? '');
        const label = (aria || placeholder || text).trim();
        if (!label) continue;
        const rc = el.getBoundingClientRect();
        if (rc.width >= 2 && rc.height >= 2) out.push({ label, x: rc.x, y: rc.y, w: rc.width, h: rc.height });
      }
    }
    return out;
  });
}

async function findNode(page: Page, predicate: (n: SemanticNode) => boolean, description: string, timeoutMs = FIND_NODE_TIMEOUT_MS): Promise<SemanticNode> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const nodes = await semanticNodes(page);
    if (nodes.length === 0) await enableFlutterSemantics(page);
    const hit = nodes.find(predicate);
    if (hit) return hit;
    await page.waitForTimeout(150);
  }
  const sample = (await semanticNodes(page)).slice(0, 35).map((n) => `${n.label.replace(/\s+/g, ' ')} @(${Math.round(n.x)},${Math.round(n.y)})`).join(' | ');
  throw new Error(`Semantics node not found (${description}). Sample: ${sample}`);
}

async function clickCenter(page: Page, node: SemanticNode): Promise<void> {
  await page.mouse.click(node.x + node.w / 2, node.y + node.h / 2);
}

async function clickFoundNode(page: Page, predicate: (n: SemanticNode) => boolean, description: string): Promise<SemanticNode> {
  const node = await findNode(page, predicate, description);
  await clickCenter(page, node);
  return node;
}

async function readTrackCount(page: Page): Promise<number> {
  const deadline = Date.now() + FIND_NODE_TIMEOUT_MS;
  while (Date.now() < deadline) {
    const script = await page.evaluate(
      () => (window as unknown as StudioWindow).TonbandBridge?.getLastLoadedScript?.() ?? '',
    );
    const matches = script.match(TRACK_BINDING_PATTERN);
    if (matches && matches.length > 0) return matches.length;
    await page.waitForTimeout(150);
  }
  throw new Error('No declared audio/instrument tracks found in TonbandBridge script');
}

async function waitForTrackCount(page: Page, predicate: (count: number) => boolean, timeoutMs = 10_000): Promise<number> {
  const deadline = Date.now() + timeoutMs;
  let current = await readTrackCount(page);
  while (Date.now() < deadline && !predicate(current)) {
    await page.waitForTimeout(150);
    current = await readTrackCount(page);
  }
  return current;
}

async function waitForStudioReadyState(page: Page): Promise<void> {
  const deadline = Date.now() + BOOT_TIMEOUT_MS;
  let booted = false;
  while (Date.now() < deadline) {
    booted = await page.evaluate(() => {
      const w = window as unknown as StudioWindow;
      if (w.__tonaStudioReady !== true) return false;
      const loader = document.getElementById('tona-studio-loader');
      if (loader && !loader.classList.contains('tona-loader-hide') && Number.parseFloat(getComputedStyle(loader).opacity || '1') > 0.05) return false;
      const bridge = w.TonbandBridge;
      if (!bridge) return false;
      try {
        return Boolean((JSON.parse(bridge.getLoopState()) as { hasScriptEvents?: boolean }).hasScriptEvents);
      } catch (err) {
        console.debug('Waiting for TonbandBridge loop state:', err);
        return false;
      }
    });
    if (booted) break;
    await page.waitForTimeout(200);
  }
  expect(booted, 'Studio must reach __tonaStudioReady with loaded WASM script events').toBe(true);
}

async function bootStudioAndEnableSemantics(page: Page, targetUrl = baseUrl, expectedSection = '#intro'): Promise<SemanticNode> {
  await page.goto(targetUrl, { waitUntil: 'domcontentloaded' });
  await waitForStudioReadyState(page);
  await enableFlutterSemantics(page);
  return findNode(page, (n) => n.label === expectedSection, `timeline section ${expectedSection}`);
}

function buildStereoPcm16WavBytes(sr: number, frames: number, freqL: number, freqR: number): Uint8Array {
  const dataBytes = frames * 4;
  const buf = new ArrayBuffer(44 + dataBytes);
  const v = new DataView(buf);
  const tag = (off: number, s: string): void => { for (let i = 0; i < 4; i += 1) v.setUint8(off + i, s.charCodeAt(i)); };
  tag(0, 'RIFF'); v.setUint32(4, 36 + dataBytes, true); tag(8, 'WAVE');
  tag(12, 'fmt '); v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 2, true);
  v.setUint32(24, sr, true); v.setUint32(28, sr * 4, true); v.setUint16(32, 4, true); v.setUint16(34, 16, true);
  tag(36, 'data'); v.setUint32(40, dataBytes, true);
  for (let i = 0; i < frames; i += 1) {
    v.setInt16(44 + i * 4, Math.round(Math.sin((2 * Math.PI * freqL * i) / sr) * 0.5 * 32767), true);
    v.setInt16(46 + i * 4, Math.round(Math.sin((2 * Math.PI * freqR * i) / sr) * 0.45 * 32767), true);
  }
  return new Uint8Array(buf);
}

function buildMinimalSmfMidiBytes(): Uint8Array {
  const ev = [
    0x00, 0x90, 0x3c, 0x64, 0x78, 0x80, 0x3c, 0x00, 0x00, 0x90, 0x40, 0x60, 0x78, 0x80, 0x40, 0x00,
    0x00, 0x90, 0x43, 0x68, 0x78, 0x80, 0x43, 0x00, 0x00, 0x90, 0x47, 0x62, 0x78, 0x80, 0x47, 0x00,
    0x00, 0xff, 0x2f, 0x00,
  ];
  return new Uint8Array([0x4d, 0x54, 0x68, 0x64, 0, 0, 0, 6, 0, 0, 0, 1, 1, 0xe0, 0x4d, 0x54, 0x72, 0x6b, 0, 0, 0, ev.length, ...ev]);
}

function buildStereoGainWasmPluginBytes(): Uint8Array {
  const uleb = (n: number): number[] => {
    const out: number[] = [];
    let v = n >>> 0;
    do { let b = v & 0x7f; v >>>= 7; if (v !== 0) b |= 0x80; out.push(b); } while (v !== 0);
    return out;
  };
  const f32 = (val: number): number[] => { const b = new ArrayBuffer(4); new DataView(b).setFloat32(0, val, true); return Array.from(new Uint8Array(b)); };
  const sec = (id: number, p: readonly number[]): number[] => [id, ...uleb(p.length), ...p];
  const str = (s: string): number[] => { const u = Array.from(Buffer.from(s, 'utf8')); return [...uleb(u.length), ...u]; };
  const fnInit = [0x00, 0x41, 0x00, 0x43, ...f32(0.5), 0x38, 0x02, 0x00, 0x0b];
  const fnSetParam = [0x00, 0x20, 0x00, 0x45, 0x04, 0x40, 0x41, 0x00, 0x20, 0x01, 0x38, 0x02, 0x00, 0x0b, 0x0b];
  const fnParamCount = [0x00, 0x41, 0x01, 0x0b];
  const fnProcess = [
    0x02, 0x02, 0x7f, 0x01, 0x7d, 0x41, 0x00, 0x2a, 0x02, 0x00, 0x21, 0x07, 0x41, 0x00, 0x21, 0x05,
    0x02, 0x40, 0x03, 0x40, 0x20, 0x05, 0x20, 0x04, 0x4f, 0x0d, 0x01, 0x20, 0x05, 0x41, 0x02, 0x74,
    0x21, 0x06, 0x20, 0x02, 0x20, 0x06, 0x6a, 0x20, 0x00, 0x20, 0x06, 0x6a, 0x2a, 0x02, 0x00, 0x20,
    0x07, 0x94, 0x38, 0x02, 0x00, 0x20, 0x03, 0x20, 0x06, 0x6a, 0x20, 0x01, 0x20, 0x06, 0x6a, 0x2a,
    0x02, 0x00, 0x20, 0x07, 0x94, 0x43, ...f32(0.5), 0x94, 0x38, 0x02, 0x00, 0x20, 0x05, 0x41, 0x01,
    0x6a, 0x21, 0x05, 0x0c, 0x00, 0x0b, 0x0b, 0x0b,
  ];
  const typeSec = sec(1, [4, 0x60, 1, 0x7d, 0, 0x60, 2, 0x7f, 0x7d, 0, 0x60, 0, 1, 0x7f, 0x60, 5, 0x7f, 0x7f, 0x7f, 0x7f, 0x7f, 0]);
  const exportSec = sec(7, [5, ...str('memory'), 2, 0, ...str('init'), 0, 0, ...str('set_param'), 0, 1, ...str('get_param_count'), 0, 2, ...str('process'), 0, 3]);
  const bodies = [fnInit, fnSetParam, fnParamCount, fnProcess].flatMap((b) => [...uleb(b.length), ...b]);
  return new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, ...typeSec, ...sec(3, [4, 0, 1, 2, 3]), ...sec(5, [1, 0, 1]), ...exportSec, ...sec(10, [4, ...bodies])]);
}

function parseZipLocalEntryNames(zipBytes: Buffer): string[] {
  const names: string[] = [];
  let off = 0;
  while (off + 30 <= zipBytes.length && zipBytes.readUInt32LE(off) === 0x04034b50) {
    const compSize = zipBytes.readUInt32LE(off + 18);
    const nameLen = zipBytes.readUInt16LE(off + 26);
    const extraLen = zipBytes.readUInt16LE(off + 28);
    if (off + 30 + nameLen > zipBytes.length) break;
    names.push(zipBytes.subarray(off + 30, off + 30 + nameLen).toString('utf8'));
    off += 30 + nameLen + extraLen + compSize;
  }
  return names;
}

function parseAlsWarpMarkers(xml: string): Array<{ id: number; secTime: number; beatTime: number }> {
  const out: Array<{ id: number; secTime: number; beatTime: number }> = [];
  const re = /<WarpMarker\s+Id="(\d+)"\s+SecTime="([0-9.+-eE]+)"\s+BeatTime="([0-9.+-eE]+)"\s*\/>/g;
  for (let m = re.exec(xml); m !== null; m = re.exec(xml)) {
    out.push({ id: Number(m[1]), secTime: Number(m[2]), beatTime: Number(m[3]) });
  }
  return out;
}

async function seedProjectAndSessionScript(
  page: Page,
  targetBaseUrl: string,
  sessionId: string,
  code: string,
  sampleUpload?: { readonly name: string; readonly wavBytes: Uint8Array },
): Promise<void> {
  await page.goto(targetBaseUrl, { waitUntil: 'domcontentloaded' });
  const wsUrl = `${targetBaseUrl.replace(/^http/, 'ws')}/ws/session/${sessionId}`;
  await page.evaluate(
    async ({ endpoint, sid, nextCode, upload }) => {
      const w = window as unknown as StudioWindow;
      localStorage.setItem(`tona_studio_persisted_code:${sid}`, nextCode);
      localStorage.setItem(`tona_studio_persisted_rev:${sid}`, '5');
      const client = await w.__tonaOpenE2eWorker!(sid);
      if (upload) {
        await client.call({ cmd: 'load_custom_sample_wav', sample_name: upload.name, wav_bytes: new Uint8Array(upload.bytes) });
      }
      await client.call({ cmd: 'load_script', code: nextCode, revision: 5 });
      await client.call({ cmd: 'save_project', code: nextCode, revision: 5 });
      await new Promise((r) => setTimeout(r, 150));
      client.close();
      await new Promise<void>((resolve, reject) => {
        const ws = new WebSocket(endpoint);
        const timer = setTimeout(() => reject(new Error(`WS seed timeout for ${sid}`)), 8_000);
        let sent = false;
        ws.onopen = () => ws.send(JSON.stringify({ type: 'join', peer_id: 'e2e_seed_peer', display_name: 'Seeder', color_hex: '#00E5FF' }));
        ws.onmessage = (ev) => {
          const msg = JSON.parse(String(ev.data)) as { type?: string; session?: { revision?: number; source?: string } };
          if (msg.type === 'session_state' && !sent) {
            sent = true;
            const prev = msg.session?.source ?? '';
            ws.send(JSON.stringify({
              type: 'surgical_edit',
              op: { peer_id: 'e2e_seed_peer', base_revision: msg.session?.revision ?? 1, start_byte: 0, end_byte: new TextEncoder().encode(prev).length, replacement_text: nextCode, description: 'Seed E2E script' },
            }));
          } else if (msg.type === 'edit_applied') {
            clearTimeout(timer);
            ws.close();
            resolve();
          }
        };
        ws.onerror = () => (clearTimeout(timer), reject(new Error(`WS seed error for ${sid}`)));
      });
      if (upload) {
        await fetch(`/api/samples/upload?name=${encodeURIComponent(upload.name)}`, {
          method: 'POST',
          headers: { 'Content-Type': 'audio/wav', 'X-Tona-Session-Id': sid },
          body: new Uint8Array(upload.bytes),
        });
      }
    },
    { endpoint: wsUrl, sid: sessionId, nextCode: code, upload: sampleUpload ? { name: sampleUpload.name, bytes: Array.from(sampleUpload.wavBytes) } : null },
  );
  await page.goto('about:blank');
}

async function installWebDownloadCaptureHook(page: Page): Promise<void> {
  await page.evaluate(() => {
    const w = window as unknown as StudioWindow;
    w.__tonaCapturedDownloads = [];
    if (w.__tonaDownloadInterceptorInstalled) return;
    w.__tonaDownloadInterceptorInstalled = true;
    const blobByUrl = new Map<string, Blob>();
    const origCreateObjectUrl = URL.createObjectURL.bind(URL);
    const origHtmlClick = HTMLElement.prototype.click;
    URL.createObjectURL = (obj: Blob | MediaSource): string => {
      const url = origCreateObjectUrl(obj);
      if (obj instanceof Blob) blobByUrl.set(url, obj);
      return url;
    };
    HTMLElement.prototype.click = function (this: HTMLElement): void {
      if (this instanceof HTMLAnchorElement && this.download && blobByUrl.has(this.href)) {
        const blob = blobByUrl.get(this.href)!;
        (w.__tonaCapturedDownloads ??= []).push({
          filename: this.download,
          mimeType: blob.type,
          href: this.href,
          bytesPromise: blob.arrayBuffer().then((ab) => Array.from(new Uint8Array(ab))),
        });
        return;
      }
      origHtmlClick.call(this);
    };
  });
}

async function clickExportTileAndCaptureArtifact(page: Page, labelNeedle: string | RegExp): Promise<CapturedExportArtifact> {
  const beforeCount = await page.evaluate(() => (window as unknown as StudioWindow).__tonaCapturedDownloads?.length ?? 0);
  const matchesTile = (label: string): boolean =>
    typeof labelNeedle === 'string' ? label.includes(labelNeedle) : labelNeedle.test(label);
  const desc = String(labelNeedle);
  let tile = await findNode(page, (n) => matchesTile(n.label) && n.y >= 52, `Export ${desc}`);
  for (let attempt = 0; attempt < 8 && (tile.y < 180 || tile.y + tile.h > 820); attempt += 1) {
    await page.mouse.move(800, 500);
    await page.mouse.wheel(0, tile.y > 820 ? 320 : -320);
    await page.waitForTimeout(150);
    tile = await findNode(page, (n) => matchesTile(n.label) && n.y >= 52, `Scrolled Export ${desc}`);
  }
  await clickCenter(page, tile);

  const deadline = Date.now() + DOWNLOAD_TIMEOUT_MS;
  while (Date.now() < deadline) {
    const captured = await page.evaluate(async (prevLen) => {
      const list = (window as unknown as StudioWindow).__tonaCapturedDownloads ?? [];
      if (list.length <= prevLen) return null;
      const item = list[list.length - 1];
      return { filename: item.filename, mimeType: item.mimeType, href: item.href, rawBytes: await item.bytesPromise };
    }, beforeCount);
    if (captured) return { filename: captured.filename, mimeType: captured.mimeType, href: captured.href, bytes: Buffer.from(captured.rawBytes) };
    await page.waitForTimeout(120);
  }
  const modalSample = (await semanticNodes(page)).filter((n) => n.y >= 52).map((n) => `${n.label.replace(/\s+/g, ' ')} @y=${Math.round(n.y)}`).join(' | ');
  throw new Error(`Timed out waiting for Export Studio "${labelNeedle}" Blob download. Modal: ${modalSample}`);
}

test.use({
  viewport: SUITE_VIEWPORT,
  launchOptions: {
    args: ['--disable-dev-shm-usage', '--disable-gpu-sandbox', '--autoplay-policy=no-user-gesture-required', '--enable-webgl', '--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader'],
  },
});

test.describe('M40.1–M40.8c Comprehensive Workflows & Cross-Track Seams E2E', () => {
  test.beforeAll(async ({}, testInfo) => {
    if (EXPLICIT_BASE_URL) {
      baseUrl = EXPLICIT_BASE_URL;
      if (!(await waitForHealth(baseUrl, SERVER_START_TIMEOUT_MS))) throw new Error(`Server at ${baseUrl} unhealthy`);
      return;
    }
    port = PORT_BASE + testInfo.parallelIndex;
    baseUrl = `http://127.0.0.1:${port}`;
    await startIsolatedStudioServer();
  });

  test.beforeEach(async ({ page }) => {
    await page.addInitScript(() => {
      const w = window as unknown as StudioWindow;
      w.__tonaOpenE2eWorker = async (projectId: string, withAudioPort = false): Promise<E2eWorkerClient> => {
        const channel = withAudioPort ? new MessageChannel() : null;
        const worker = new Worker('./tona_studio_worker.js');
        let seq = 0;
        await new Promise<void>((resolve, reject) => {
          const t = setTimeout(() => reject(new Error(`Worker init timeout (${projectId})`)), 12_000);
          const onReady = (ev: MessageEvent): void => {
            if (ev.data?.type === 'wasm_ready') (clearTimeout(t), worker.removeEventListener('message', onReady), resolve());
          };
          worker.addEventListener('message', onReady);
          if (channel) (channel.port1.start(), worker.postMessage({ type: 'init', projectId, audioPort: channel.port2 }, [channel.port2]));
          else worker.postMessage({ type: 'init', projectId });
        });
        return {
          worker,
          audioPort: channel ? channel.port1 : null,
          call: (request: Record<string, unknown>): Promise<Record<string, unknown>> => {
            const reqId = `e2e_${projectId}_${(seq += 1)}`;
            return new Promise((resolve, reject) => {
              const t = setTimeout(() => reject(new Error(`Command timeout: ${String(request.cmd)}`)), 15_000);
              const onMsg = (ev: MessageEvent): void => {
                if (ev.data?.type === 'bridge_response' && ev.data?.requestId === reqId) {
                  clearTimeout(t);
                  worker.removeEventListener('message', onMsg);
                  resolve(ev.data.response as Record<string, unknown>);
                }
              };
              worker.addEventListener('message', onMsg);
              worker.postMessage({ type: 'bridge_command', requestId: reqId, request });
            });
          },
          close: (): void => { worker.terminate(); channel?.port1.close(); },
        };
      };
      w.__tonaReadIdbCasBlob = (sha256: string): Promise<Uint8Array | null> =>
        new Promise((resolve) => {
          if (!sha256) return resolve(null);
          const req = indexedDB.open('tona_studio_db', 2);
          req.onsuccess = () => {
            const db = req.result;
            if (!db.objectStoreNames.contains('blobs')) return resolve(null);
            const g = db.transaction('blobs', 'readonly').objectStore('blobs').get(sha256);
            g.onsuccess = () => resolve((g.result?.bytes as Uint8Array | undefined) ?? null);
            g.onerror = () => resolve(null);
          };
          req.onerror = () => resolve(null);
        });
    });
  });

  test.afterEach(async ({ page }) => {
    try { if (!page.isClosed()) await page.goto('about:blank'); } catch (err) { console.debug('Page teardown:', err); }
  });

  test.afterAll(() => {
    if (serverProcess?.pid) {
      try { process.kill(-serverProcess.pid, 'SIGTERM'); } catch (err) { console.warn('tona-server exited:', err); }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) fs.rmSync(tempStorageDir, { recursive: true, force: true });
  });

  test('1. M40.1: AI Co-Producer canonical /api/agent/chat wire DTO, 0 HTTP 400s, & clean inline setup guidance', async ({ page }) => {
    const monitors = attachHealthMonitors(page);
    const sessionId = `m40ai${Date.now().toString(36)}`;
    await bootStudioAndEnableSemantics(page, `${baseUrl}/#s=${sessionId}`);

    await clickFoundNode(page, (n) => n.label.includes('More Controls') && n.y < 52, 'More Controls');
    await clickFoundNode(page, (n) => n.label.includes('AI Co-Producer'), 'AI Co-Producer menu item');
    await page.waitForTimeout(SETTLE_MS);

    const sendBtn = await findNode(page, (n) => n.label === 'Send Prompt' && n.x > 950, 'Send Prompt button');
    await page.mouse.click(sendBtn.x - 100, sendBtn.y + sendBtn.h / 2);
    await page.waitForTimeout(150);

    const promptText = 'Add a warm syncopated bassline in #intro';
    const chatReqPromise = page.waitForRequest((req) => req.url().includes('/api/agent/chat') && req.method() === 'POST', { timeout: 12_000 });
    const chatRespPromise = page.waitForResponse((res) => res.url().includes('/api/agent/chat'), { timeout: 12_000 });
    await page.keyboard.type(promptText, { delay: 15 });
    await clickCenter(page, sendBtn);

    const [chatReq, chatResp] = await Promise.all([chatReqPromise, chatRespPromise]);
    const reqBody = JSON.parse(chatReq.postData() ?? '{}') as Record<string, unknown>;
    expect(typeof reqBody.code === 'string' && reqBody.code.length > 0, 'Must send canonical code field').toBe(true);
    expect(reqBody.prompt).toBe(promptText);
    expect(reqBody.session_id).toBe(sessionId);
    expect(reqBody.mode).toBe('Compose');
    expect('source' in reqBody, 'Must send ZERO legacy source duplicate key').toBe(false);
    expect('session_hash' in reqBody, 'Must send ZERO legacy session_hash duplicate key').toBe(false);
    expect('endpoint_url' in reqBody, 'Unconfigured default must omit endpoint_url').toBe(false);
    expect(reqBody.endpoint_url).not.toBe('http://127.0.0.1:11434');
    expect('model' in reqBody, 'Unconfigured default must omit auto model sentinel').toBe(false);
    expect(reqBody.model).not.toBe('auto');

    expect(chatResp.status(), 'Must return HTTP 200 (zero HTTP 400s)').toBe(200);
    const respJson = (await chatResp.json()) as Record<string, unknown>;
    expect(respJson.status).toBe('config_required');
    expect(respJson.is_error).toBe(false);

    const guidanceNode = await findNode(page, (n) => n.label.includes('Studio Settings') && n.label.includes('AI Co-Producer'), 'Inline AI setup guidance');
    expect(guidanceNode.label).toContain('TONA_LLM_ENDPOINT');
    assertCleanHealth(monitors);
  });

  test('2. M40.1/M40.4/M40.8b/M40.8c: HTML5 OS .wav + .mid drop, non-destructive .mid append, durable CAS reload survival, audible PCM, & 0 /samples/* 404s', async ({ page }) => {
    const monitors = attachHealthMonitors(page);
    const sessionId = `m40drop${Date.now().toString(36)}`;
    const introNode = await bootStudioAndEnableSemantics(page, `${baseUrl}/#s=${sessionId}`);
    const initialTracks = await readTrackCount(page);

    const wavBytes = Array.from(buildStereoPcm16WavBytes(48_000, 12_000, 440.0, 554.37));
    const midiBytes = Array.from(buildMinimalSmfMidiBytes());
    const dropCoords = { clientX: Math.round(introNode.x + 84), clientY: Math.round(introNode.y + 70) };
    const wavDropOk = await page.evaluate(
      ({ clientX, clientY, rawWav }) => {
        const dt = new DataTransfer();
        dt.items.add(new File([new Uint8Array(rawWav)], 'custom_drop_loop.wav', { type: 'audio/wav' }));
        const target = document.elementFromPoint(clientX, clientY) ?? document.querySelector('flutter-view') ?? document.body;
        const mk = (type: string): DragEvent => new DragEvent(type, { bubbles: true, cancelable: true, clientX, clientY, dataTransfer: dt });
        target.dispatchEvent(mk('dragenter'));
        const over = mk('dragover');
        const drop = mk('drop');
        target.dispatchEvent(over);
        target.dispatchEvent(drop);
        return over.defaultPrevented && drop.defaultPrevented;
      },
      { ...dropCoords, rawWav: wavBytes },
    );
    expect(wavDropOk, 'HTML5 .wav dragover + drop must be handled').toBe(true);
    expect(await waitForTrackCount(page, (c) => c >= initialTracks + 1, 12_000)).toBeGreaterThanOrEqual(initialTracks + 1);

    const introAfterWav = await findNode(page, (n) => n.label === '#intro', 'timeline #intro after wav drop');
    const midDropCoords = { clientX: Math.round(introAfterWav.x + 84), clientY: Math.round(introAfterWav.y + 90) };
    const midDropOk = await page.evaluate(
      ({ clientX, clientY, rawMid }) => {
        const dt = new DataTransfer();
        dt.items.add(new File([new Uint8Array(rawMid)], 'hook_append.mid', { type: 'audio/midi' }));
        const target = document.elementFromPoint(clientX, clientY) ?? document.querySelector('flutter-view') ?? document.body;
        const mk = (type: string): DragEvent => new DragEvent(type, { bubbles: true, cancelable: true, clientX, clientY, dataTransfer: dt });
        target.dispatchEvent(mk('dragenter'));
        const over = mk('dragover');
        const drop = mk('drop');
        target.dispatchEvent(over);
        target.dispatchEvent(drop);
        return over.defaultPrevented && drop.defaultPrevented;
      },
      { ...midDropCoords, rawMid: midiBytes },
    );
    expect(midDropOk, 'HTML5 .mid dragover + drop must be handled').toBe(true);

    const postDropTracks = await waitForTrackCount(page, (c) => c >= initialTracks + 2, 14_000);
    expect(postDropTracks, 'Starter tracks + dropped .wav + appended .mid tracks must exist').toBeGreaterThanOrEqual(initialTracks + 2);

    await page.keyboard.press('Control+s');
    await page.waitForTimeout(700);
    const preReloadScript = await page.evaluate(() => (window as unknown as StudioWindow).TonbandBridge?.getLastLoadedScript() ?? '');
    expect(preReloadScript).toContain('custom_drop_loop.wav');
    expect(preReloadScript).toContain('#intro');

    await page.reload({ waitUntil: 'domcontentloaded' });
    await waitForStudioReadyState(page);
    await enableFlutterSemantics(page);
    await findNode(page, (n) => n.label === '#intro', '#intro surviving .wav + .mid drop reload');

    const reloadCheck = await page.evaluate(async (sid) => {
      const w = window as unknown as StudioWindow;
      const loadedScript = w.TonbandBridge?.getLastLoadedScript() ?? '';
      const blobCount = await new Promise<number>((resolve) => {
        const req = indexedDB.open('tona_studio_db', 2);
        req.onsuccess = () => {
          const db = req.result;
          if (!db.objectStoreNames.contains('blobs')) return resolve(0);
          const c = db.transaction('blobs', 'readonly').objectStore('blobs').count();
          c.onsuccess = () => resolve(c.result);
          c.onerror = () => resolve(0);
        };
        req.onerror = () => resolve(0);
      });
      const client = await w.__tonaOpenE2eWorker!(sid);
      const renderResp = await client.call({ cmd: 'render_offline_audio', track_id: 'custom_drop_loop', duration_seconds: 2.5, sample_rate: 48_000, bit_depth: 16 });
      client.close();
      const left = renderResp.left instanceof Float32Array ? renderResp.left : new Float32Array(0);
      let peak = 0;
      let energy = 0;
      for (let i = 0; i < left.length; i += 1) {
        if (Math.abs(left[i]) > peak) peak = Math.abs(left[i]);
        energy += left[i] * left[i];
      }
      return { loadedScript, blobCount, renderStatus: String(renderResp.status ?? ''), peak, energy };
    }, sessionId);

    expect(reloadCheck.loadedScript).toContain('custom_drop_loop.wav');
    expect(reloadCheck.blobCount).toBeGreaterThan(0);
    expect(reloadCheck.renderStatus).toBe('offline_audio_rendered');
    expect(reloadCheck.peak).toBeGreaterThan(0.05);
    expect(reloadCheck.energy).toBeGreaterThan(1e-3);
    expect(await readTrackCount(page)).toBeGreaterThanOrEqual(initialTracks + 2);
    assertCleanHealth(monitors);
  });

  test('3. M40.1–M40.3/M40.8b/M40.8c: Multi-take -> sample_cas_refs -> comp -> reload, Bounce, Freeze/Unfreeze CAS eviction, Consolidate (Ctrl+J), baseline Ctrl+Z, & jj + global presets', async ({ page }) => {
    const monitors = attachHealthMonitors(page);
    const sessionId = `m40cas${Date.now().toString(36)}`;
    await bootStudioAndEnableSemantics(page, `${baseUrl}/#s=${sessionId}`);

    const baselineTracks = await readTrackCount(page);
    expect(baselineTracks).toBeGreaterThan(0);
    await page.mouse.move(96, 360);
    await page.mouse.wheel(0, 260);
    await page.waitForTimeout(SETTLE_MS);

    await clickFoundNode(page, (n) => n.label.endsWith('+ Add Track') && n.y < 720, '+ Add Track');
    expect(await waitForTrackCount(page, (c) => c === baselineTracks + 1)).toBe(baselineTracks + 1);
    for (let press = 1; press <= 4; press += 1) {
      await page.keyboard.press('Control+z');
      const count =
        press === 1
          ? await waitForTrackCount(page, (c) => c === baselineTracks)
          : (await page.waitForTimeout(250), await readTrackCount(page));
      expect(count, `Ctrl+Z #${press} must stop at baseline (> 0 tracks)`).toBe(baselineTracks);
    }
    await page.keyboard.press('Control+j');
    await page.waitForTimeout(SETTLE_MS);

    const partAWav = Array.from(buildStereoPcm16WavBytes(48_000, 24_000, 392.0, 493.88));
    const partBWav = Array.from(buildStereoPcm16WavBytes(48_000, 24_000, 523.25, 659.25));
    const workerProjId = `m40_full_cas_${Date.now().toString(36)}`;

    const phase1 = await page.evaluate(
      async ({ pid, wavA, wavB }) => {
        const w = window as unknown as StudioWindow;
        const client = await w.__tonaOpenE2eWorker!(pid, true);
        await client.call({ cmd: 'load_custom_sample_wav', sample_name: 'samples/part_a.wav', wav_bytes: new Uint8Array(wavA) });
        await client.call({ cmd: 'load_custom_sample_wav', sample_name: 'samples/part_b.wav', wav_bytes: new Uint8Array(wavB) });
        await client.call({
          cmd: 'load_script',
          code: 'bpm: 120\nlead = PolySynth(waveform: #saw, cutoff: 1800hz)\npad = Saw(cutoff: 1500hz).reverb(decay: 0.82, mix: 0.35)\nvox = Audio(in: 1)\ngtr = Audio()\n#verse 2bars {\n    lead [C4 E4 G4 B4]\n    pad [C3 _ G3 _]\n}\nsong {\n    #verse\n    gtr 1 "samples/part_a.wav" dur: 1beat fade_out: 0.25beats name: "part_a"\n    gtr 1.3 "samples/part_b.wav" dur: 1beat fade_in: 0.25beats name: "part_b"\n}\n',
        });

        const streamTake = async (takeName: string, freqHz: number): Promise<Record<string, unknown>> => {
          const frames = 12_000;
          const pcmL = new Float32Array(frames);
          const pcmR = new Float32Array(frames);
          for (let i = 0; i < frames; i += 1) {
            pcmL[i] = Math.sin((2.0 * Math.PI * freqHz * i) / 48_000) * 0.55;
            pcmR[i] = Math.sin((2.0 * Math.PI * freqHz * 1.25 * i) / 48_000) * 0.45;
          }
          const done = new Promise<Record<string, unknown>>((resolve, reject) => {
            const t = setTimeout(() => reject(new Error(`Take commit timeout: ${takeName}`)), 10_000);
            const onTake = (ev: MessageEvent): void => {
              if (ev.data?.type === 'server_envelope' && ev.data?.takePath) {
                clearTimeout(t);
                client.worker.removeEventListener('message', onTake);
                resolve(ev.data as Record<string, unknown>);
              }
            };
            client.worker.addEventListener('message', onTake);
          });
          client.audioPort!.postMessage({ type: 'take_recording_chunk', trackId: 'vox', takeName, frames, sampleRate: 48_000, pcmLeft: pcmL, pcmRight: pcmR });
          client.audioPort!.postMessage({ type: 'take_recording_stopped', trackId: 'vox', takeName, startBeat: 0.0, endBeat: 2.0, sampleRate: 48_000, chunked: true });
          return done;
        };

        const take1Commit = await streamTake('audio/rec/vox_take1.wav', 330.0);
        const take2Commit = await streamTake('audio/rec/vox_take2.wav', 440.0);
        await new Promise((r) => setTimeout(r, 150));

        const compResp = await client.call({
          cmd: 'dispatch_studio_event',
          event: {
            event_kind: 'render_comp_takes',
            track_id: 'vox',
            crossfade_ms: 5.0,
            segments: [
              { take_path: 'audio/rec/vox_take1.wav', start_beat: 0.0, end_beat: 0.5, source_offset_beats: 0.0 },
              { take_path: 'audio/rec/vox_take2.wav', start_beat: 0.5, end_beat: 1.0, source_offset_beats: 0.0 },
            ],
          },
        });
        const bounceResp = await client.call({ cmd: 'dispatch_studio_event', event: { event_kind: 'bounce_in_place', track_id: 'lead', start_beat: 0.0, duration_beats: 4.0 } });
        const consResp = await client.call({ cmd: 'dispatch_studio_event', event: { event_kind: 'consolidate_selection', track_id: 'gtr', clip_ids: ['part_a', 'part_b'] } });
        const freezeResp = await client.call({ cmd: 'dispatch_studio_event', event: { event_kind: 'freeze_track', track_id: 'pad' } });
        await client.call({ cmd: 'create_jj_snapshot', label: 'comp_and_freeze_checkpoint' });
        await client.call({ cmd: 'create_named_snapshot_bookmark', bookmark_name: 'm40_e2e_v1', description: 'M40 checkpoint' });
        const preset1Resp = await client.call({ cmd: 'save_user_device_preset', preset: 'Warm Bus Glue', module_type: 'Compressor', args_code: 'threshold: -15db, ratio: 3.2' });
        const finalState = await client.call({ cmd: 'get_studio_state' });
        await new Promise((r) => setTimeout(r, 250));
        client.close();

        const meta = ((finalState.studio_state as Record<string, unknown> | undefined)?.metadata ?? {}) as Record<string, unknown>;
        const casRefs = (meta.sample_cas_refs ?? finalState.sample_cas_refs ?? {}) as Record<string, string>;
        const consSha = casRefs['audio/consolidated/gtr_0b_3b.wav'] ?? '';
        const freezeSha = casRefs['audio/freeze/pad.wav'] ?? '';
        const consBytes = await w.__tonaReadIdbCasBlob!(consSha);
        const dv = consBytes && consBytes.byteLength >= 44 ? new DataView(consBytes.buffer, consBytes.byteOffset, consBytes.byteLength) : null;
        const freezeBlobPre = await w.__tonaReadIdbCasBlob!(freezeSha);
        return {
          take1Path: String(take1Commit.takePath ?? ''),
          take2Path: String(take2Commit.takePath ?? ''),
          compPath: String(compResp.comp_path ?? ''),
          bounceStatus: String(bounceResp.status ?? ''),
          consCode: String(consResp.code ?? ''),
          freezeCode: String(freezeResp.code ?? ''),
          casKeys: Object.keys(casRefs),
          consFmtTag: dv ? dv.getUint16(20, true) : 0,
          consChannels: dv ? dv.getUint16(22, true) : 0,
          consBitDepth: dv ? dv.getUint16(34, true) : 0,
          freezeSha,
          hasFreezeBlobBeforeReload: Boolean(freezeBlobPre && freezeBlobPre.byteLength > 44),
          preset1Status: JSON.stringify(preset1Resp),
        };
      },
      { pid: workerProjId, wavA: partAWav, wavB: partBWav },
    );

    expect(phase1.take1Path).toContain('vox_take1.wav');
    expect(phase1.take2Path).toContain('vox_take2.wav');
    expect(phase1.compPath.endsWith('.wav')).toBe(true);
    expect(phase1.bounceStatus).toBe('document_updated');
    expect(phase1.consCode).toContain('audio/consolidated/gtr_0b_3b.wav');
    expect(phase1.freezeCode).toContain('audio/freeze/pad.wav');
    expect(phase1.casKeys).toEqual(expect.arrayContaining(['audio/rec/vox_take1.wav', 'audio/rec/vox_take2.wav', phase1.compPath, 'audio/consolidated/gtr_0b_3b.wav', 'audio/freeze/pad.wav']));
    expect(phase1.consFmtTag).toBe(3);
    expect(phase1.consChannels).toBe(2);
    expect(phase1.consBitDepth).toBe(32);
    expect(phase1.hasFreezeBlobBeforeReload).toBe(true);
    expect(phase1.preset1Status).toContain('Warm Bus Glue');

    await page.reload({ waitUntil: 'domcontentloaded' });
    await waitForStudioReadyState(page);
    await enableFlutterSemantics(page);

    const phase2 = await page.evaluate(
      async ({ pid, freezeSha }) => {
        const w = window as unknown as StudioWindow;
        const client = await w.__tonaOpenE2eWorker!(pid);
        const reloadedState = await client.call({ cmd: 'get_studio_state' });
        const studioState = (reloadedState.studio_state ?? {}) as Record<string, unknown>;
        const reloadedMeta = (studioState.metadata ?? {}) as Record<string, unknown>;
        const reloadedCasRefs = (reloadedMeta.sample_cas_refs ?? {}) as Record<string, string>;
        const jjSnapshots = JSON.stringify(studioState.jj_snapshots ?? []);

        const measurePeak = async (trackId: string): Promise<number> => {
          const r = await client.call({ cmd: 'render_offline_audio', track_id: trackId, duration_seconds: 0.5, sample_rate: 48_000, bit_depth: 16 });
          const left = r.left instanceof Float32Array ? r.left : new Float32Array(0);
          let max = 0;
          for (let i = 0; i < left.length; i += 1) if (Math.abs(left[i]) > max) max = Math.abs(left[i]);
          return max;
        };
        const voxPeak = await measurePeak('vox');
        const gtrPeak = await measurePeak('gtr');
        const frozenPadPeak = await measurePeak('pad');
        const unfreezeResp = await client.call({ cmd: 'dispatch_studio_event', event: { event_kind: 'unfreeze_track', track_id: 'pad' } });
        const preset2Resp = await client.call({ cmd: 'save_user_device_preset', preset: 'Crisp Air Shelf', module_type: 'HighPass', args_code: 'cutoff: 95hz' });
        await new Promise((r) => setTimeout(r, 250));
        client.close();

        const hasIdbFreezeAfter = Boolean(await w.__tonaReadIdbCasBlob!(freezeSha));
        let hasOpfsFreezeAfter = false;
        try {
          const casDir = await (await navigator.storage.getDirectory()).getDirectoryHandle('tona_cas', { create: false });
          hasOpfsFreezeAfter = (await (await casDir.getFileHandle(`${freezeSha}.bin`, { create: false })).getFile()).size > 0;
        } catch (err) {
          console.debug('Expected OPFS NotFoundError after freeze eviction:', err);
          hasOpfsFreezeAfter = false;
        }
        const presetsArr = Array.isArray(preset2Resp.presets) ? (preset2Resp.presets as Array<{ name?: string }>) : [];
        return {
          reloadedCasKeys: Object.keys(reloadedCasRefs),
          jjSnapshots,
          voxPeak,
          gtrPeak,
          frozenPadPeak,
          retiredWavPath: String(unfreezeResp.retired_wav_path ?? ''),
          unfrozenCode: String(unfreezeResp.code ?? ''),
          hasIdbFreezeAfter,
          hasOpfsFreezeAfter,
          presetNames: presetsArr.map((p) => String(p.name ?? '')),
        };
      },
      { pid: workerProjId, freezeSha: phase1.freezeSha },
    );

    expect(phase2.reloadedCasKeys).toEqual(expect.arrayContaining(['audio/rec/vox_take1.wav', 'audio/rec/vox_take2.wav', phase1.compPath, 'audio/consolidated/gtr_0b_3b.wav', 'audio/freeze/pad.wav']));
    expect(phase2.voxPeak).toBeGreaterThan(0.05);
    expect(phase2.gtrPeak).toBeGreaterThan(0.05);
    expect(phase2.frozenPadPeak).toBeGreaterThan(0.02);
    expect(phase2.retiredWavPath).toBe('audio/freeze/pad.wav');
    expect(phase2.unfrozenCode).toMatch(/pad\s*=\s*Saw\(cutoff:\s*(?:1500hz|1\.5khz)\)\.reverb\(decay:\s*0\.82,\s*mix:\s*0\.35\)/);
    expect(phase2.unfrozenCode).not.toContain('audio/freeze/pad.wav');
    expect(phase2.hasIdbFreezeAfter).toBe(false);
    expect(phase2.hasOpfsFreezeAfter).toBe(false);
    expect(phase2.jjSnapshots).toContain('comp_and_freeze_checkpoint');
    expect(phase2.jjSnapshots).toContain('m40_e2e_v1');
    expect(phase2.presetNames).toEqual(expect.arrayContaining(['Warm Bus Glue', 'Crisp Air Shelf']));
    assertCleanHealth(monitors);
  });

  test('4. M40.4/M40.8b: Export Studio real downloads (WAV, FLAC, Stems ZIP, MIDI, Live 12 .als with WarpMarkers & unique Ids, shader WebM, GIF89a, .tona)', async ({ page }) => {
    test.setTimeout(300_000);
    const sessionId = `m40exp${Date.now().toString(36)}`;
    const exportScript = 'bpm: 120\nlead = PolySynth(waveform: #saw, cutoff: 1800hz, gain: 0.7)\nbass = Synth(waveform: #saw, cutoff: 420hz, gain: 0.75)\nvox = Audio(warp: #complex_pro)\nviz = VideoOut(scene: #neon_tunnel, bloom: 1.4, kaleidoscope: 5)\nlead -> viz\nlead -> out\nbass -> out\n#intro 1bar {\n    lead [C4 E4 G4 B4]\n    bass [C2 _ G1 _]\n}\nsong {\n    #intro\n    vox 1 "drum_break_120bpm.wav" from: 2beats dur: 4beats bpm: 120 warp_markers: "0->0, 1->1.5, 2.5->3, 4->4"\n}\n';
    await seedProjectAndSessionScript(page, baseUrl, sessionId, exportScript, {
      name: 'drum_break_120bpm.wav',
      wavBytes: buildStereoPcm16WavBytes(48_000, 48_000, 220.0, 330.0),
    });
    const monitors = attachHealthMonitors(page);
    await bootStudioAndEnableSemantics(page, `${baseUrl}/#s=${sessionId}`);
    await installWebDownloadCaptureHook(page);

    await clickFoundNode(page, (n) => n.label.includes('Export') && n.y < 52, 'Top Bar Export');
    await page.waitForTimeout(SETTLE_MS);
    await findNode(page, (n) => n.label.includes('From Script'), 'From Script default video scene');

    const wavDl = await clickExportTileAndCaptureArtifact(page, 'WAV Master');
    expect(wavDl.filename.endsWith('.wav') && wavDl.href.startsWith('blob:')).toBe(true);
    expect(wavDl.bytes.subarray(0, 4).toString('ascii')).toBe('RIFF');
    expect(wavDl.bytes.subarray(8, 12).toString('ascii')).toBe('WAVE');
    expect(wavDl.bytes.length).toBeGreaterThan(44_000);

    const flacDl = await clickExportTileAndCaptureArtifact(page, 'FLAC Lossless');
    expect(flacDl.filename.endsWith('.flac') && flacDl.bytes.subarray(0, 4).toString('ascii') === 'fLaC').toBe(true);
    expect(flacDl.bytes.length).toBeGreaterThan(256);

    const zipDl = await clickExportTileAndCaptureArtifact(page, 'Stems ZIP');
    expect(zipDl.filename.endsWith('.zip') && zipDl.bytes.readUInt32LE(0) === 0x04034b50).toBe(true);
    expect(parseZipLocalEntryNames(zipDl.bytes)).toEqual(expect.arrayContaining(['master.wav', 'lead.wav', 'bass.wav']));

    const midiDl = await clickExportTileAndCaptureArtifact(page, 'MIDI File');
    expect(midiDl.filename.endsWith('.mid') && midiDl.bytes.subarray(0, 4).toString('ascii') === 'MThd').toBe(true);
    expect(midiDl.bytes.includes(Buffer.from('MTrk', 'ascii'))).toBe(true);

    const alsDl = await clickExportTileAndCaptureArtifact(page, /^(?:Export )?Live Set \(\.als\)/);
    expect(alsDl.filename.endsWith('.als') && alsDl.bytes[0] === 0x1f && alsDl.bytes[1] === 0x8b).toBe(true);
    const alsXml = zlib.gunzipSync(alsDl.bytes).toString('utf8');
    for (const tag of ['<Ableton MajorVersion="5"', '<PreHearTrack>', '<ReturnTrack Id=', '<SendsPre>', '<Scenes>', '<SampleRef>', '<FileRef>', '<WarpMarkers>', '<WarpMarker Id=']) {
      expect(alsXml).toContain(tag);
    }
    const seenIds = new Set<number>();
    let maxId = 0;
    const idRe = /\sId="(\d+)"/g;
    for (let m = idRe.exec(alsXml); m !== null; m = idRe.exec(alsXml)) {
      const idVal = Number(m[1]);
      expect(seenIds.has(idVal), `Duplicate Live 12 XML Id="${idVal}"`).toBe(false);
      seenIds.add(idVal);
      if (idVal > maxId) maxId = idVal;
    }
    expect(seenIds.size).toBeGreaterThan(25);
    expect(Number(/<NextPointeeId Value="(\d+)"/.exec(alsXml)?.[1] ?? 0)).toBeGreaterThan(maxId);

    const warpMarkers = parseAlsWarpMarkers(alsXml);
    expect(warpMarkers.length, 'song {} warp_markers must serialize >= 4 <WarpMarker> elements').toBeGreaterThanOrEqual(4);
    const expectedVoxPairs: ReadonlyArray<readonly [number, number]> = [[1.0, 0.0], [1.5, 1.5], [2.25, 3.0], [3.0, 4.0]];
    for (let i = 0; i < expectedVoxPairs.length; i += 1) {
      expect(warpMarkers[i].secTime).toBeCloseTo(expectedVoxPairs[i][0], 2);
      expect(warpMarkers[i].beatTime).toBeCloseTo(expectedVoxPairs[i][1], 2);
      if (i > 0) expect(warpMarkers[i].id).toBeGreaterThan(warpMarkers[i - 1].id);
    }

    const videoDl = await clickExportTileAndCaptureArtifact(page, 'Video (WebM)');
    expect(videoDl.filename.endsWith('.webm') || videoDl.filename.endsWith('.mp4')).toBe(true);
    if (videoDl.filename.endsWith('.webm')) expect(videoDl.bytes.readUInt32BE(0)).toBe(0x1a45dfa3);
    else expect(videoDl.bytes.subarray(4, 8).toString('ascii')).toBe('ftyp');
    expect(videoDl.bytes.length).toBeGreaterThan(512);

    const shaderMuxGlsl = await page.evaluate(() => {
      const muxer = (window as unknown as StudioWindow).TonaWebVideoMuxer;
      if (!muxer) return '';
      const built = muxer.buildFragmentGlslFromOptions({ sourceCode: 'viz = VideoOut(shader: "fragColor = vec4(v_uv.x, 0.25 + 0.5 * u_energy, v_uv.y, 1.0);")' });
      return typeof built === 'string' ? built : built.glsl;
    });
    expect(shaderMuxGlsl).toContain('#version 300 es');
    expect(shaderMuxGlsl).toContain('fragColor = vec4(v_uv.x, 0.25 + 0.5 * u_energy, v_uv.y, 1.0);');
    expect(shaderMuxGlsl.includes('shader:') || shaderMuxGlsl.includes('@fragment')).toBe(false);

    const gifDl = await clickExportTileAndCaptureArtifact(page, 'Animated GIF');
    expect(gifDl.filename.endsWith('.gif') && gifDl.bytes.subarray(0, 6).toString('ascii') === 'GIF89a').toBe(true);
    expect(gifDl.bytes[gifDl.bytes.length - 1]).toBe(0x3b);
    const gceOffsets: number[] = [];
    for (let i = 0; i + 4 <= gifDl.bytes.length; i += 1) {
      if (gifDl.bytes[i] === 0x21 && gifDl.bytes[i + 1] === 0xf9 && gifDl.bytes[i + 2] === 0x04) gceOffsets.push(i);
    }
    expect(gceOffsets.length).toBeGreaterThanOrEqual(10);
    const distinctFrames = new Set<string>();
    for (let i = 0; i + 1 < gceOffsets.length; i += 1) distinctFrames.add(gifDl.bytes.subarray(gceOffsets[i] + 8, gceOffsets[i + 1]).toString('hex'));
    expect(distinctFrames.size).toBeGreaterThanOrEqual(2);

    const tonaDl = await clickExportTileAndCaptureArtifact(page, /^Project(?: Bundle)? \(\.tona\)/);
    expect(tonaDl.filename.endsWith('.tona') && tonaDl.bytes.length > 128).toBe(true);

    await page.keyboard.press('Escape');
    assertCleanHealth(monitors);
  });

  test('5. M40.5/M40.8c: Piano Roll atomic move/nudge/CC/Humanize, QWERTY key-up (0 error banners), EQ shapes/Q & Mixer/LUFS/CPU, Live Session rec, & Rename + Share Session title preservation', async ({ page }) => {
    const monitors = attachHealthMonitors(page);
    const wsFramesSent: string[] = [];
    const wsFramesReceived: string[] = [];
    const wsErrors: string[] = [];
    page.on('websocket', (ws: PwWebSocket) => {
      ws.on('framesent', (f) => wsFramesSent.push(String(f.payload)));
      ws.on('framereceived', (f) => wsFramesReceived.push(String(f.payload)));
      ws.on('socketerror', (err) => wsErrors.push(err));
    });

    await bootStudioAndEnableSemantics(page, baseUrl);
    const topNodes = (await semanticNodes(page)).filter((n) => n.y < 52);
    expect(topNodes.some((n) => n.label.includes('CPU')), 'Simplified top bar must omit noisy CPU text').toBe(false);
    expect(topNodes.some((n) => n.label.includes('LUFS')), 'Simplified top bar must omit noisy LUFS text').toBe(false);

    await clickFoundNode(page, (n) => n.label === 'Mix' && n.y < 52, 'Top bar Mix switcher');
    await page.waitForTimeout(SETTLE_MS);
    await findNode(page, (n) => n.label.includes('-inf') || /[+-]\d+\.\d/.test(n.label), 'Mixer peak-hold dB');
    await clickFoundNode(page, (n) => n.label === 'Arrange' && n.y < 52, 'Top bar Arrange switcher');
    await page.waitForTimeout(SETTLE_MS);

    await clickFoundNode(page, (n) => (n.label === 'Notes' || n.label === 'Pattern') && n.y > 400, 'Notes tab');
    await page.waitForTimeout(SETTLE_MS);
    await clickFoundNode(
      page,
      (n) => (n.label.includes('Note & MIDI Tools') || n.label === 'Tools') && n.y > 400,
      'Piano Roll Tools drawer toggle',
    );
    await page.waitForTimeout(SETTLE_MS);
    await clickFoundNode(page, (n) => (n.label.includes('Free Off-Grid') || n.label.endsWith('Free')) && n.y > 400, 'Piano Roll Free');
    await findNode(page, (n) => n.label.includes('Free: On') && n.y > 400, 'Piano Roll Free: On');
    await clickFoundNode(page, (n) => n.label.includes('Legato') && n.y > 400, 'Piano Roll Legato');
    await clickFoundNode(page, (n) => n.label.includes('Strum') && n.y > 400, 'Piano Roll Strum');
    await clickFoundNode(page, (n) => n.label.includes('Humanize') && n.y > 400, 'Piano Roll Humanize');
    await page.waitForTimeout(SETTLE_MS);

    await clickFoundNode(page, (n) => n.label.includes('Live Keys') && n.y > 400, 'Piano Roll Live Keys');
    await page.waitForTimeout(200);
    for (const key of ['KeyA', 'KeyS']) {
      await page.keyboard.down(key);
      await page.waitForTimeout(80);
      await page.keyboard.up(key);
    }
    await page.waitForTimeout(250);
    const errorBannerHits = (await semanticNodes(page)).map((n) => n.label).filter((l) => /\b(unknown command|invalid studio|diagnostic error)\b/i.test(l));
    expect(errorBannerHits, 'QWERTY keydown + keyup must emit 0 error banners').toEqual([]);

    const surgicalVerify = await page.evaluate(async () => {
      const client = await (window as unknown as StudioWindow).__tonaOpenE2eWorker!(`m405_surg_${Date.now()}`);
      await client.call({
        cmd: 'load_script',
        code: 'bpm: 124\nlead = PolySynth(waveform: #saw).eq(low_freq: 100hz, low: 0db, mid_freq: 600hz, mid: 3db, mid_q: 1.4, high_freq: 6khz, high: -2db)\n#main 2bars {\n    lead [<C4:2@0.90 E4:2@0.80 G4:2@0.75> _ _ _  A4:1@0.85 _ _ _]\n}\n',
      });
      const moved = await client.call({
        cmd: 'dispatch_studio_event',
        event: {
          event_kind: 'move_polyphonic_notes',
          seq_index: 0,
          moves: [{ from_step: 0, from_midi: 60, to_step: 1, delta_semitones: 2, nudge_beats: 0.03 }, { from_step: 0, from_midi: 64, to_step: 0, delta_semitones: 1 }],
        },
      });
      const undone = await client.call({ cmd: 'undo' });
      const ccApplied = await client.call({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'apply_expression_curve_to_sequence', seq_index: 0, lane: 'bend', points: [{ step_index: 4, normalized_value: 0.75 }] },
      });
      const eqUpdated = await client.call({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'update_track_eq_band', track_id: 'lead', band: 'low', q: 1.25, shape: 'hpf' },
      });
      client.close();
      return { movedCode: String(moved.code ?? ''), undoneCode: String(undone.code ?? ''), ccCode: String(ccApplied.code ?? ''), eqCode: String(eqUpdated.code ?? '') };
    });
    expect(surgicalVerify.movedCode).toContain('D4');
    expect(surgicalVerify.movedCode).toContain('F4');
    expect(surgicalVerify.movedCode).toContain('nudge:');
    expect(surgicalVerify.undoneCode).toContain('C4');
    expect(surgicalVerify.undoneCode).not.toContain('F4');
    expect(surgicalVerify.ccCode).toContain('bend: 6');
    expect(surgicalVerify.eqCode).toContain('low_shape: #hpf');
    expect(surgicalVerify.eqCode).toContain('low_q: 1.25');

    await clickFoundNode(page, (n) => n.label === 'Live' && n.y < 52, 'Top bar Live switcher');
    await page.waitForTimeout(SETTLE_MS);
    const recSessionBtn = await clickFoundNode(page, (n) => n.label.includes('Rec Session'), 'Rec Session button');
    await page.waitForTimeout(200);
    await clickFoundNode(page, (n) => n.label.includes('intro') && n.y > 70, 'Live #intro scene');
    await page.waitForTimeout(450);
    await clickCenter(page, recSessionBtn);
    await page.waitForTimeout(SETTLE_MS);
    await clickFoundNode(page, (n) => n.label === 'Arrange' && n.y < 52, 'Arrange view');
    await findNode(page, (n) => n.label === '#intro', '#intro restored after Live recording');

    const customTitle = `Aurora Synth ${Date.now().toString(36).slice(-4)}`;
    const titleBadge = await findNode(page, (n) => n.label.includes('Project Title (Double-click to rename)') && n.y < 52, 'Project title badge');
    await page.mouse.dblclick(titleBadge.x + 48, titleBadge.y + titleBadge.h / 2);
    const saveRenameBtn = await findNode(page, (n) => n.label === 'Save', 'Rename Save button');
    await page.keyboard.press('Control+a');
    await page.keyboard.type(customTitle, { delay: 15 });
    await clickCenter(page, saveRenameBtn);
    await page.waitForTimeout(500);

    await findNode(page, (n) => n.label.includes(customTitle) && n.y < 52, 'Renamed title in top bar');
    expect((await semanticNodes(page)).some((n) => n.label.includes(`${customTitle} · ${customTitle}`))).toBe(false);

    await page.reload({ waitUntil: 'domcontentloaded' });
    await waitForStudioReadyState(page);
    await enableFlutterSemantics(page);
    await findNode(page, (n) => n.label.includes(customTitle) && n.y < 52, 'Renamed title surviving page.reload()');
    expect((await semanticNodes(page)).some((n) => n.label.includes(`${customTitle} · ${customTitle}`))).toBe(false);

    wsFramesSent.length = 0;
    wsFramesReceived.length = 0;
    await clickFoundNode(page, (n) => n.label.includes('More Controls') && n.y < 52, 'More Controls');
    await clickFoundNode(page, (n) => n.label.includes('Share Session'), 'Share Session menu item');
    await page.waitForTimeout(700);

    const shareLinkNode = await findNode(page, (n) => /#s=[A-Za-z0-9_-]+/.test(n.label), 'Share Session #s=<session_id> URL in dialog');
    expect(shareLinkNode.label).toMatch(/#s=[A-Za-z0-9_-]+/);
    await expect.poll(() => wsFramesSent.some((raw) => raw.includes('"type":"join"')), { timeout: 10_000 }).toBe(true);
    await expect.poll(() => wsFramesReceived.some((raw) => raw.includes('"session_state"')), { timeout: 10_000 }).toBe(true);
    expect(wsErrors).toEqual([]);
    expect(wsFramesReceived.filter((raw) => /"type"\s*:\s*"(reject|permission_denied)"/i.test(raw))).toEqual([]);

    await page.keyboard.press('Escape');
    await page.waitForTimeout(SETTLE_MS);
    await findNode(page, (n) => n.label.includes(customTitle) && n.y < 52, 'Title preserved after Share Session WS');
    expect((await semanticNodes(page)).some((n) => n.y < 52 && n.label.includes('Live Studio Session'))).toBe(false);
    assertCleanHealth(monitors);
  });

  test('6. M40.1/M40.6/M40.7/M40.8b: Soft-wrap gutter @ 1280x720 (>= 20 visible lines), brand-free completions, live AudioWorklet WASM DSP plugin audio processing, & true context.setOffline(true) boot', async ({ page, context }) => {
    const monitors = attachHealthMonitors(page);
    await page.setViewportSize(COMPACT_1280_VIEWPORT);
    await bootStudioAndEnableSemantics(page, baseUrl);

    const extractVisibleGutterCol = async (): Promise<Map<number, { y: number; h: number }>> => {
      const cols = new Map<number, Map<number, { y: number; h: number }>>();
      for (const n of await semanticNodes(page)) {
        if (/^\d+$/.test(n.label) && n.y >= 60 && n.y + n.h <= COMPACT_1280_VIEWPORT.height) {
          const ln = Number.parseInt(n.label, 10);
          if (ln >= 1 && ln <= 40) {
            const bucket = Math.round((n.x + n.w) / 16);
            const col = cols.get(bucket) ?? new Map<number, { y: number; h: number }>();
            col.set(ln, { y: n.y, h: n.h });
            cols.set(bucket, col);
          }
        }
      }
      let best = new Map<number, { y: number; h: number }>();
      for (const col of cols.values()) if (col.size > best.size) best = col;
      return best;
    };

    let bestGutterCol = await extractVisibleGutterCol();
    if (bestGutterCol.size < 10) {
      await clickFoundNode(page, (n) => n.label.includes('Code') && n.y < 52, 'Top bar Code switcher @ 1280x720');
      await page.waitForTimeout(500);
      await enableFlutterSemantics(page);
      bestGutterCol = await extractVisibleGutterCol();
    }
    const singleRowH = bestGutterCol.get(1)?.h ?? 19;
    const visibleVisualRows = Array.from(bestGutterCol.values()).reduce(
      (sum, geom) => sum + Math.max(1, Math.round(geom.h / Math.max(1, singleRowH))),
      0,
    );
    expect(bestGutterCol.size, 'Code editor @ 1280x720 must display >= 15 logical lines').toBeGreaterThanOrEqual(15);
    expect(visibleVisualRows, 'Code editor @ 1280x720 must display >= 20 visible visual rows').toBeGreaterThanOrEqual(20);
    let foundWrappedAlignedLine = false;
    for (const [ln, geom] of bestGutterCol.entries()) {
      const next = bestGutterCol.get(ln + 1);
      if (geom.h > singleRowH * 1.5 && next && Math.abs(next.y - (geom.y + geom.h)) <= 3) {
        foundWrappedAlignedLine = true;
      }
    }
    expect(foundWrappedAlignedLine, 'Soft-wrapped line in gutter must expand 1:1 with wrapped visual rows').toBe(true);

    const completionCleanCheck = await page.evaluate(async () => {
      const client = await (window as unknown as StudioWindow).__tonaOpenE2eWorker!(`m40_comp_${Date.now()}`);
      const resp = await client.call({ cmd: 'get_touch_completions', code: 'bass = Ba', cursor_byte: 9 });
      client.close();
      return JSON.stringify(resp);
    });
    expect(completionCleanCheck).toContain('BassSynth');
    expect(completionCleanCheck.toLowerCase()).not.toContain('tb-303');
    expect(completionCleanCheck).not.toContain('FrozenTrack');

    const wasmPluginBytes = Array.from(buildStereoGainWasmPluginBytes());
    const workletDspResult = await page.evaluate(async (rawBytes: number[]) => {
      const bridge = (window as unknown as StudioWindow).TonbandBridge;
      if (!bridge) return { loadedEventOk: false, paramEventOk: false, unloadedEventOk: false, nonSilentBlocks: 0, peakMax: 0 };
      bridge.setPlaying(true, 128);
      const deadlinePort = Date.now() + 8_000;
      let port: MessagePort | null = bridge.getMessagePort();
      while (!port && Date.now() < deadlinePort) {
        await new Promise((r) => setTimeout(r, 60));
        port = bridge.getMessagePort();
      }
      if (!port) return { loadedEventOk: false, paramEventOk: false, unloadedEventOk: false, nonSilentBlocks: 0, peakMax: 0 };

      const observedEvents: Array<{ type?: string; ok?: boolean }> = [];
      const prevOnMessage = port.onmessage;
      port.onmessage = function (this: MessagePort, ev: MessageEvent): void {
        if (typeof prevOnMessage === 'function') prevOnMessage.call(this, ev);
        const data = ev?.data as { type?: string; ok?: boolean } | undefined;
        if (data && typeof data.type === 'string' && data.type.startsWith('wasm_plugin_')) observedEvents.push({ type: data.type, ok: data.ok });
      };
      try {
        bridge.postWorkletCommand({ type: 'load_wasm_plugin', id: 'm40_live_worklet_gain', name: 'M40 Live Worklet Gain', wasmBytes: new Uint8Array(rawBytes), sampleRate: 48_000 }, true);
        bridge.postWorkletCommand({ type: 'set_wasm_plugin_param', id: 'm40_live_worklet_gain', index: 0, value: 0.85 }, false);
        const waitDeadline = Date.now() + 6_000;
        while (Date.now() < waitDeadline && (!observedEvents.some((e) => e.type === 'wasm_plugin_loaded') || bridge.getAudioHealthStats().nonSilentBlocks < 2)) {
          await new Promise((r) => setTimeout(r, 80));
        }
        const stats = bridge.getAudioHealthStats();
        bridge.postWorkletCommand({ type: 'unload_wasm_plugin', id: 'm40_live_worklet_gain' }, false);
        const unloadDeadline = Date.now() + 4_000;
        while (Date.now() < unloadDeadline && !observedEvents.some((e) => e.type === 'wasm_plugin_unloaded')) await new Promise((r) => setTimeout(r, 50));
        bridge.setPlaying(false, 128);
        return {
          loadedEventOk: observedEvents.some((e) => e.type === 'wasm_plugin_loaded' && e.ok === true),
          paramEventOk: observedEvents.some((e) => e.type === 'wasm_plugin_param_updated' && e.ok === true),
          unloadedEventOk: observedEvents.some((e) => e.type === 'wasm_plugin_unloaded' && e.ok === true),
          nonSilentBlocks: stats.nonSilentBlocks,
          peakMax: Math.max(stats.peakL, stats.peakR),
        };
      } finally {
        port.onmessage = prevOnMessage;
      }
    }, wasmPluginBytes);

    expect(workletDspResult.loadedEventOk && workletDspResult.paramEventOk && workletDspResult.unloadedEventOk).toBe(true);
    expect(workletDspResult.nonSilentBlocks).toBeGreaterThan(0);
    expect(workletDspResult.peakMax).toBeGreaterThan(0.005);

    const swPrecache = await page.evaluate(async () => {
      if (!('serviceWorker' in navigator)) return { active: false, paths: [] as string[] };
      const reg = await navigator.serviceWorker.ready;
      const keys = await caches.keys();
      const shellKey = keys.find((k) => k.startsWith('tona-studio-shell-')) ?? keys[0] ?? '';
      const paths: string[] = [];
      if (shellKey) for (const req of await (await caches.open(shellKey)).keys()) paths.push(new URL(req.url).pathname);
      return { active: Boolean(reg.active), paths };
    });
    expect(swPrecache.active).toBe(true);
    expect(swPrecache.paths).toEqual(expect.arrayContaining(['/index.html', '/main.dart.wasm', '/pkg/tona_studio_wasm_bg.wasm', '/pkg/tonband_wasm_bg.wasm', '/assets/fonts/fallback/Roboto-Regular.ttf']));

    await page.reload({ waitUntil: 'domcontentloaded' });
    await waitForStudioReadyState(page);

    const httpErrorsBeforeOffline = monitors.httpErrors.length;
    await context.setOffline(true);
    try {
      const offlineNav = await page.reload({ waitUntil: 'domcontentloaded' });
      expect(offlineNav?.status()).toBe(200);
      expect(await page.evaluate(() => navigator.onLine)).toBe(false);
      await waitForStudioReadyState(page);
      await enableFlutterSemantics(page);
      await findNode(page, (n) => n.label === '#intro', '#intro rendered cleanly during offline boot');
    } finally {
      await context.setOffline(false);
    }

    const unexpectedOfflineHttpErrors = monitors.httpErrors.slice(httpErrorsBeforeOffline).filter((entry) => !entry.includes('/api/'));
    expect(monitors.httpErrors.slice(0, httpErrorsBeforeOffline)).toEqual([]);
    expect(unexpectedOfflineHttpErrors).toEqual([]);
    expect(monitors.externalCdnRequests).toEqual([]);
    expect(monitors.sampleHttpErrors).toEqual([]);
    expect(monitors.consoleErrors).toEqual([]);
    expect(monitors.pageErrors).toEqual([]);
  });
});
