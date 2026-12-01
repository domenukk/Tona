import { test, expect } from '@playwright/test';
import * as fs from 'fs';
import * as http from 'http';
import type { AddressInfo } from 'net';
import * as path from 'path';

const MIME_BY_EXT: Readonly<Record<string, string>> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'application/javascript; charset=utf-8',
  '.mjs': 'application/javascript; charset=utf-8',
  '.wasm': 'application/wasm',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.tona': 'text/plain; charset=utf-8',
};

const DESKTOP_VIEWPORT = { width: 1440, height: 900 } as const;
const MOBILE_VIEWPORT = { width: 390, height: 844 } as const;
const MIN_TOUCH_TARGET_PX = 44;
const UTF8_MULTIBYTE_COMMENT = '// Warm pad — C♯ minor → E♭ major ♪ 𝄞';

interface AudioEngineDemoState {
  readonly ready: boolean;
  readonly workletReady: boolean;
  readonly workletPlaying: boolean;
  readonly workletTelemetryFrames: number;
  readonly nodeCount: number;
  readonly activeVoices: number;
  readonly latencySamples: number;
  readonly cutoffHz: number;
  readonly resonance: number;
  readonly reverbMix: number;
  readonly peakL: number;
  readonly peakR: number;
  readonly rms: number;
}

interface AudioEngineDemoHandle {
  isReady(): boolean;
  getState(): AudioEngineDemoState;
  startAudioWorklet(): Promise<AudioEngineDemoState>;
  toggleAudioWorklet(): Promise<AudioEngineDemoState>;
  triggerNote(
    midiNote: number,
    velocity?: number,
    renderBlocks?: number,
  ): {
    readonly rms: number;
    readonly peakL: number;
    readonly peakR: number;
    readonly activeVoices: number;
    readonly left: number[];
    readonly right: number[];
  };
  setParameter(nodeId: number, param: string, value: number): boolean;
  renderOfflineWorkletBlocks(
    midiNote: number,
    cutoffHz: number,
    totalFrames?: number,
  ): Promise<{ readonly rms: number; readonly peak: number }>;
  resetGraph(): void;
  dispose(): void;
}

interface LiveTelemetryState {
  readonly isPlaying: boolean;
  readonly workletActive: boolean;
  readonly workletTelemetryFrames: number;
  readonly bpm: number;
  readonly currentBeat: number;
  readonly pendingBarSwapBeat: number;
  readonly peakL: number;
  readonly peakR: number;
  readonly rms: number;
  readonly lastWorkletSummaryJson: string;
  readonly lastWorkletError: string | null;
  readonly scopeSamples: number[];
  readonly spectrumBins: number[];
}

interface DiagnosticEntry {
  readonly line: number;
  readonly column: number;
  readonly severity: string;
  readonly code: string | null;
  readonly message: string;
}

interface TonaDemoHandle {
  isReady(): boolean;
  getEditorSource(): string;
  setEditorSource(source: string): { readonly ok: boolean; readonly diagnostics: readonly DiagnosticEntry[] };
  validateSource(source: string): { readonly ok: boolean; readonly diagnostics: readonly DiagnosticEntry[] };
  formatEditor(fixLegacy?: boolean): string;
  scrubInEditor(targetLiteral: string, replacementLiteral: string): string;
  togglePlayback(playing?: boolean): Promise<boolean>;
  hotReloadQuantized(quantizeBars?: number): {
    readonly ok: boolean;
    readonly error: string | null;
    readonly pendingBarSwapBeat: number;
  };
  setLiveParameter(nodeName: string, paramName: string, value: number): boolean;
  getLiveTelemetryState(): LiveTelemetryState;
  renderBlocks(
    blockCount: number,
    blockFrames?: number,
  ): {
    readonly rms: number;
    readonly peakL: number;
    readonly peakR: number;
    readonly currentBeat: number;
    readonly pendingBarSwapBeat: number;
    readonly scopeSamples: number[];
    readonly spectrumBins: number[];
  };
  renderOfflineWorkletAudio(totalFrames?: number): Promise<{ readonly rms: number; readonly peak: number }>;
  exportWavBytes(durationSecs?: number): Uint8Array;
  exportFlacBytes(durationSecs?: number): Uint8Array;
  dispose(): void;
}

interface EmbedDemoWindow extends Window {
  __audioEngineEmbedDemo?: AudioEngineDemoHandle;
  __tonaScriptEmbedDemo?: TonaDemoHandle;
}

let server: http.Server | null = null;
let baseUrl = '';

function resolveServedFile(repoRoot: string, rawUrl: string): string | null {
  const pathname = decodeURIComponent(rawUrl.split('?')[0] ?? '/');
  if (pathname === '/favicon.ico') return '__FAVICON__';
  const normalized = path.posix.normalize(pathname).replace(/^\/+/, '');
  if (normalized.startsWith('..')) return null;
  if (normalized.startsWith('pkg/')) {
    const pkgCandidate = path.join(repoRoot, 'examples', 'web_embedding', normalized);
    if (fs.existsSync(pkgCandidate) && fs.statSync(pkgCandidate).isFile()) return pkgCandidate;
  }
  const fullPath = path.join(repoRoot, normalized);
  if (!fullPath.startsWith(repoRoot)) return null;
  return fs.existsSync(fullPath) && fs.statSync(fullPath).isFile() ? fullPath : null;
}

test.describe('ML.78 — Zero-Alloc Web Embedding SDKs, UTF-8 Polyfill, UI Calmness & AudioWorklet E2E', () => {
  test.beforeAll(async () => {
    const repoRoot = path.resolve(__dirname, '..');
    const wasmPkgPath = path.join(repoRoot, 'examples', 'web_embedding', 'pkg', 'tonband_wasm_bg.wasm');
    if (!fs.existsSync(wasmPkgPath)) {
      throw new Error(`Missing built WASM bundle at ${wasmPkgPath}; build examples/web_embedding/pkg first.`);
    }

    server = http.createServer((req, res) => {
      res.setHeader('Cache-Control', 'no-store');
      res.setHeader('Cross-Origin-Opener-Policy', 'same-origin');
      res.setHeader('Cross-Origin-Embedder-Policy', 'require-corp');

      const resolved = resolveServedFile(repoRoot, req.url ?? '/');
      if (resolved === '__FAVICON__') {
        res.statusCode = 204;
        res.end();
        return;
      }
      if (!resolved) {
        res.statusCode = 404;
        res.setHeader('Content-Type', 'text/plain; charset=utf-8');
        res.end('Not found');
        return;
      }

      const ext = path.extname(resolved).toLowerCase();
      res.statusCode = 200;
      res.setHeader('Content-Type', MIME_BY_EXT[ext] ?? 'application/octet-stream');
      fs.createReadStream(resolved).pipe(res);
    });

    await new Promise<void>((resolve, reject) => {
      if (!server) {
        reject(new Error('HTTP server not created'));
        return;
      }
      server.once('error', reject);
      server.listen(0, '127.0.0.1', () => resolve());
    });

    const addr = server.address() as AddressInfo | null;
    if (!addr) throw new Error('Failed to bind local E2E HTTP server');
    baseUrl = `http://127.0.0.1:${addr.port}`;
  });

  test.afterAll(async () => {
    if (server) {
      const active = server;
      server = null;
      await new Promise<void>((resolve) => active.close(() => resolve()));
    }
  });

  test('Example 1 (audio_engine_worklet): zero-alloc WasmModularGraph renders live AudioWorklet telemetry, activeVoices, monochrome-at-rest UI, >=44px targets & 0px overflow', async ({
    page,
  }) => {
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on('console', (msg) => {
      if (msg.type() === 'error') consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => pageErrors.push(String(err)));

    await page.setViewportSize(DESKTOP_VIEWPORT);
    await page.goto(`${baseUrl}/examples/web_embedding/audio_engine_worklet/index.html`, {
      waitUntil: 'load',
    });

    await page.waitForFunction(() => Boolean((window as unknown as EmbedDemoWindow).__audioEngineEmbedDemo?.isReady()));
    await expect(page.locator('#engine-status')).toHaveText('Engine Ready');
    await expect(page.locator('#metric-nodes')).toHaveText('4');
    await expect(page.locator('#metric-voices')).toHaveText('0');

    const restingUi = await page.evaluate(() => {
      const startBtn = document.getElementById('btn-start-audio');
      const resetBtn = document.getElementById('btn-reset-graph');
      const statusEl = document.getElementById('engine-status');
      if (!startBtn || !resetBtn || !statusEl) throw new Error('Missing topbar controls');
      const touchTargets = Array.from(
        document.querySelectorAll<HTMLElement>('button, input[type="range"]'),
      ).map((el) => ({
        id: el.id || el.className,
        height: el.getBoundingClientRect().height,
        width: el.getBoundingClientRect().width,
      }));
      return {
        startBg: window.getComputedStyle(startBtn).backgroundColor,
        resetBg: window.getComputedStyle(resetBtn).backgroundColor,
        startHasActive: startBtn.classList.contains('is-active'),
        statusHasActive: statusEl.classList.contains('is-active'),
        startX: startBtn.getBoundingClientRect().x,
        touchTargets,
        overflowDesktop: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      };
    });

    expect(restingUi.startBg).toBe(restingUi.resetBg);
    expect(restingUi.startHasActive).toBe(false);
    expect(restingUi.statusHasActive).toBe(false);
    expect(restingUi.overflowDesktop).toBeLessThanOrEqual(0);
    for (const target of restingUi.touchTargets) {
      expect(target.height, `Touch target height < 44px on ${target.id}`).toBeGreaterThanOrEqual(MIN_TOUCH_TARGET_PX);
      expect(target.width, `Touch target width < 44px on ${target.id}`).toBeGreaterThanOrEqual(MIN_TOUCH_TARGET_PX);
    }

    await page.locator('#btn-start-audio').click();
    await page.waitForFunction(() => {
      const st = (window as unknown as EmbedDemoWindow).__audioEngineEmbedDemo?.getState();
      return Boolean(st?.workletReady && st.workletPlaying);
    });

    const activeUi = await page.evaluate(() => {
      const startBtn = document.getElementById('btn-start-audio');
      const resetBtn = document.getElementById('btn-reset-graph');
      const statusEl = document.getElementById('engine-status');
      if (!startBtn || !resetBtn || !statusEl) throw new Error('Missing topbar controls');
      return {
        startBg: window.getComputedStyle(startBtn).backgroundColor,
        resetBg: window.getComputedStyle(resetBtn).backgroundColor,
        startHasActive: startBtn.classList.contains('is-active'),
        statusHasActive: statusEl.classList.contains('is-active'),
        startX: startBtn.getBoundingClientRect().x,
      };
    });

    expect(activeUi.startHasActive).toBe(true);
    expect(activeUi.statusHasActive).toBe(true);
    expect(activeUi.startBg).not.toBe(activeUi.resetBg);
    expect(Math.abs(activeUi.startX - restingUi.startX)).toBeLessThanOrEqual(0.5);

    // Trigger C4 pad on live AudioWorkletNode and assert real port telemetry & activeVoices.
    await page.locator('button.note-btn[data-note="60"]').click();
    await page.waitForFunction(() => {
      const st = (window as unknown as EmbedDemoWindow).__audioEngineEmbedDemo?.getState();
      return Boolean(
        st && st.workletTelemetryFrames >= 2 && st.activeVoices >= 1 && st.peakL > 0.01 && st.peakR > 0.01,
      );
    });

    const liveNoteState = await page.evaluate(
      () => (window as unknown as EmbedDemoWindow).__audioEngineEmbedDemo?.getState() ?? null,
    );
    expect(liveNoteState?.activeVoices).toBeGreaterThanOrEqual(1);
    expect(liveNoteState?.peakL).toBeGreaterThan(0.01);
    expect(liveNoteState?.peakR).toBeGreaterThan(0.01);

    await page.locator('#slider-cutoff').fill('4800');
    await page.locator('#slider-cutoff').dispatchEvent('input');
    await expect(page.locator('#val-cutoff')).toHaveText('4800 Hz');

    await page.locator('#slider-resonance').fill('0.55');
    await page.locator('#slider-resonance').dispatchEvent('input');
    await expect(page.locator('#val-resonance')).toHaveText('0.55');

    await page.locator('#slider-reverb').fill('0.35');
    await page.locator('#slider-reverb').dispatchEvent('input');
    await expect(page.locator('#val-reverb')).toHaveText('0.35');

    // Pause toggle returns #btn-start-audio to monochrome-at-rest.
    await page.locator('#btn-start-audio').click();
    await expect(page.locator('#engine-status')).toHaveText('AudioWorklet Paused');
    expect(await page.locator('#btn-start-audio').evaluate((el) => el.classList.contains('is-active'))).toBe(false);

    const metrics = await page.evaluate(async () => {
      const demo = (window as unknown as EmbedDemoWindow).__audioEngineEmbedDemo;
      if (!demo) throw new Error('Missing window.__audioEngineEmbedDemo');

      const workletAudio = await demo.renderOfflineWorkletBlocks(60, 3600, 4096);
      demo.resetGraph();
      demo.setParameter(2, 'cutoff', 3200);
      demo.setParameter(2, 'resonance', 0.3);
      const pass1 = demo.triggerNote(60, 0.85, 16);

      demo.resetGraph();
      const pass2 = demo.triggerNote(60, 0.85, 16);

      let maxDiff = 0;
      for (let i = 0; i < pass1.left.length; i += 1) {
        const dl = Math.abs((pass1.left[i] ?? 0) - (pass2.left[i] ?? 0));
        const dr = Math.abs((pass1.right[i] ?? 0) - (pass2.right[i] ?? 0));
        maxDiff = Math.max(maxDiff, dl, dr);
      }
      return {
        workletRms: workletAudio.rms,
        workletPeak: workletAudio.peak,
        pass1Rms: pass1.rms,
        pass1PeakL: pass1.peakL,
        pass1PeakR: pass1.peakR,
        pass1Voices: pass1.activeVoices,
        resetMaxDiff: maxDiff,
      };
    });

    expect(metrics.workletRms).toBeGreaterThan(0.01);
    expect(metrics.workletPeak).toBeGreaterThan(0.05);
    expect(metrics.pass1Rms).toBeGreaterThan(0.01);
    expect(metrics.pass1PeakL).toBeGreaterThan(0.05);
    expect(metrics.pass1PeakR).toBeGreaterThan(0.05);
    expect(metrics.pass1Voices).toBeGreaterThanOrEqual(1);
    expect(metrics.resetMaxDiff).toBe(0);

    await page.setViewportSize(MOBILE_VIEWPORT);
    const mobileOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(mobileOverflow).toBeLessThanOrEqual(0);
    expect(consoleErrors).toEqual([]);
    expect(pageErrors).toEqual([]);
  });

  test('Example 2 (tona_live_embed): UTF-8 polyfill round-trip, silence-vs-playing spectrum canvas, live bar-quantized hot-reload without renderBlocks, LKG continuity & WAV/FLAC export', async ({
    page,
  }) => {
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on('console', (msg) => {
      if (msg.type() === 'error') consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => pageErrors.push(String(err)));

    await page.setViewportSize(DESKTOP_VIEWPORT);
    await page.goto(`${baseUrl}/examples/web_embedding/tona_live_embed/index.html`, {
      waitUntil: 'load',
    });

    await page.waitForFunction(() => Boolean((window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo?.isReady()));
    await expect(page.locator('#runtime-status')).toHaveText('Interpreter Ready');
    await expect(page.locator('#diag-summary')).toHaveText('0 diagnostics');

    // 1. Monochrome-at-rest UI, >= 44px touch targets, and P0-06 silence spectrum canvas check.
    const restingCheck = await page.evaluate(() => {
      const demo = (window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo;
      const playBtn = document.getElementById('btn-play-toggle');
      const reloadBtn = document.getElementById('btn-hot-reload');
      const statusEl = document.getElementById('runtime-status');
      const canvas = document.getElementById('telemetry-canvas') as HTMLCanvasElement | null;
      if (!demo || !playBtn || !reloadBtn || !statusEl || !canvas) {
        throw new Error('Missing Tona embed DOM elements');
      }
      const ctx = canvas.getContext('2d');
      if (!ctx) throw new Error('Missing 2D canvas context');

      const countAmberRow = (rowFraction: number): number => {
        const y = Math.min(canvas.height - 1, Math.max(0, Math.floor(canvas.height * rowFraction)));
        const row = ctx.getImageData(0, y, canvas.width, 1).data;
        let count = 0;
        for (let idx = 0; idx < row.length; idx += 4) {
          if ((row[idx] ?? 0) > 45 && (row[idx] ?? 0) > (row[idx + 2] ?? 0) + 10) count += 1;
        }
        return count;
      };

      const telem = demo.getLiveTelemetryState();
      const touchTargets = Array.from(
        document.querySelectorAll<HTMLElement>('button, input[type="range"]'),
      ).map((el) => ({
        id: el.id || el.className,
        height: el.getBoundingClientRect().height,
        width: el.getBoundingClientRect().width,
      }));

      return {
        playBg: window.getComputedStyle(playBtn).backgroundColor,
        reloadBg: window.getComputedStyle(reloadBtn).backgroundColor,
        playHasActive: playBtn.classList.contains('is-active'),
        statusHasActive: statusEl.classList.contains('is-active'),
        playX: playBtn.getBoundingClientRect().x,
        reloadX: reloadBtn.getBoundingClientRect().x,
        spectrumBinCount: telem.spectrumBins.length,
        maxSilentBin: telem.spectrumBins.reduce((acc, v) => Math.max(acc, v), 0),
        silentAmberUpperRow: countAmberRow(0.3),
        silentAmberLowerRow: countAmberRow(0.8),
        touchTargets,
        overflowDesktop: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      };
    });

    expect(restingCheck.playBg).toBe(restingCheck.reloadBg);
    expect(restingCheck.playHasActive).toBe(false);
    expect(restingCheck.statusHasActive).toBe(false);
    expect(restingCheck.spectrumBinCount).toBe(64);
    expect(restingCheck.maxSilentBin).toBeLessThan(0.05);
    expect(restingCheck.silentAmberUpperRow).toBe(0);
    expect(restingCheck.silentAmberLowerRow).toBe(0);
    expect(restingCheck.overflowDesktop).toBeLessThanOrEqual(0);
    for (const target of restingCheck.touchTargets) {
      expect(target.height, `Touch target height < 44px on ${target.id}`).toBeGreaterThanOrEqual(MIN_TOUCH_TARGET_PX);
      expect(target.width, `Touch target width < 44px on ${target.id}`).toBeGreaterThanOrEqual(MIN_TOUCH_TARGET_PX);
    }

    // 2. Start live AudioWorklet playback via #btn-play-toggle (NO demo.renderBlocks!).
    await page.locator('#btn-play-toggle').click();
    await expect(page.locator('#btn-play-toggle')).toHaveText('Pause');

    await page.waitForFunction(() => {
      const demo = (window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo;
      if (!demo) return false;
      const st = demo.getLiveTelemetryState();
      const beatInBar = st.currentBeat % 4.0;
      return (
        st.workletTelemetryFrames >= 4 &&
        st.currentBeat > 0.25 &&
        beatInBar > 0.25 &&
        beatInBar < 3.25 &&
        st.peakL > 0.01 &&
        st.spectrumBins.some((v) => v > 0.05)
      );
    });

    const livePlayingCheck = await page.evaluate(() => {
      const demo = (window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo;
      const playBtn = document.getElementById('btn-play-toggle');
      const reloadBtn = document.getElementById('btn-hot-reload');
      const canvas = document.getElementById('telemetry-canvas') as HTMLCanvasElement | null;
      if (!demo || !playBtn || !reloadBtn || !canvas) throw new Error('Missing playback DOM elements');
      const ctx = canvas.getContext('2d');
      if (!ctx) throw new Error('Missing 2D canvas context');

      const bottomRow = ctx.getImageData(0, Math.max(0, canvas.height - 3), canvas.width, 1).data;
      let activeAmberPixels = 0;
      for (let idx = 0; idx < bottomRow.length; idx += 4) {
        if ((bottomRow[idx] ?? 0) > 45 && (bottomRow[idx] ?? 0) > (bottomRow[idx + 2] ?? 0) + 10) {
          activeAmberPixels += 1;
        }
      }
      const st = demo.getLiveTelemetryState();
      return {
        playHasActive: playBtn.classList.contains('is-active'),
        playX: playBtn.getBoundingClientRect().x,
        reloadX: reloadBtn.getBoundingClientRect().x,
        activeAmberPixels,
        maxBin: st.spectrumBins.reduce((acc, v) => Math.max(acc, v), 0),
        minBin: st.spectrumBins.reduce((acc, v) => Math.min(acc, v), 1),
      };
    });

    expect(livePlayingCheck.playHasActive).toBe(true);
    expect(Math.abs(livePlayingCheck.playX - restingCheck.playX)).toBeLessThanOrEqual(0.5);
    expect(Math.abs(livePlayingCheck.reloadX - restingCheck.reloadX)).toBeLessThanOrEqual(0.5);
    expect(livePlayingCheck.activeAmberPixels).toBeGreaterThan(0);
    expect(livePlayingCheck.maxBin).toBeGreaterThan(0.05);
    expect(livePlayingCheck.minBin).toBeLessThan(0.95);

    // 3. P0-05 UTF-8 multi-byte round-trip + P0-07 live UI #btn-hot-reload WITHOUT renderBlocks!
    const utf8Prep = await page.evaluate((utf8Comment: string) => {
      const demo = (window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo;
      if (!demo) throw new Error('Missing window.__tonaScriptEmbedDemo');
      const scrubbed = demo.scrubInEditor('1.6khz', '2.4khz');
      const withUtf8 = `${utf8Comment}\n${scrubbed}\n\n\n`;
      const validation = demo.validateSource(withUtf8);
      demo.setEditorSource(withUtf8);
      const formatted = demo.formatEditor(false);
      return {
        validationOk: validation.ok,
        diagCount: validation.diagnostics.length,
        formattedPreservesUtf8: formatted.includes(utf8Comment),
        formattedPreservesScrub: formatted.includes('cutoff: 2.4khz'),
        formattedSingleNewline: formatted.endsWith('\n') && !formatted.endsWith('\n\n'),
      };
    }, UTF8_MULTIBYTE_COMMENT);

    expect(utf8Prep.validationOk).toBe(true);
    expect(utf8Prep.diagCount).toBe(0);
    expect(utf8Prep.formattedPreservesUtf8).toBe(true);
    expect(utf8Prep.formattedPreservesScrub).toBe(true);
    expect(utf8Prep.formattedSingleNewline).toBe(true);

    await page.locator('#btn-hot-reload').click();
    await expect(page.locator('#runtime-status')).toHaveText('Reload Queued (Next Bar)');
    await expect(page.locator('#metric-swap')).toContainText('Beat ');

    const swapQueuedState = await page.evaluate(
      () => (window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo?.getLiveTelemetryState() ?? null,
    );
    expect(swapQueuedState?.pendingBarSwapBeat).toBeGreaterThan(0);
    expect(swapQueuedState?.lastWorkletError).toBeNull();

    await page.locator('#scrub-cutoff').fill('3400');
    await page.locator('#scrub-cutoff').dispatchEvent('input');
    await expect(page.locator('#val-lead-cutoff')).toHaveText('3400 Hz');

    await page.locator('#scrub-drive').fill('0.55');
    await page.locator('#scrub-drive').dispatchEvent('input');
    await expect(page.locator('#val-lead-drive')).toHaveText('0.55');

    // 4. OfflineAudioContext worklet render, WAV/FLAC export, and LKG syntax-error continuity.
    const exportAndLkg = await page.evaluate(async () => {
      const demo = (window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo;
      if (!demo) throw new Error('Missing window.__tonaScriptEmbedDemo');

      const workletRender = await demo.renderOfflineWorkletAudio(8192);
      const wav = demo.exportWavBytes(1.0);
      const flac = demo.exportFlacBytes(1.0);
      const wavHeader = String.fromCharCode(wav[0] ?? 0, wav[1] ?? 0, wav[2] ?? 0, wav[3] ?? 0);
      const waveTag = String.fromCharCode(wav[8] ?? 0, wav[9] ?? 0, wav[10] ?? 0, wav[11] ?? 0);
      const flacHeader = String.fromCharCode(flac[0] ?? 0, flac[1] ?? 0, flac[2] ?? 0, flac[3] ?? 0);

      const badReport = demo.setEditorSource(
        'bpm: 124\nlead = PolySynth(waveform: #saw)\n#s 1bars {\n    lead [C4 . G4 .]\n}\nsong {\n    #s\n}\n',
      );
      const failedReload = demo.hotReloadQuantized(1.0);
      const lkgSnap = demo.renderBlocks(32, 128);

      return {
        workletRms: workletRender.rms,
        workletPeak: workletRender.peak,
        wavHeader,
        waveTag,
        wavByteLength: wav.byteLength,
        flacHeader,
        flacByteLength: flac.byteLength,
        badReportOk: badReport.ok,
        hasRemovedSpelling: badReport.diagnostics.some((d) => d.code === 'RemovedSpelling'),
        failedReloadOk: failedReload.ok,
        lkgRms: lkgSnap.rms,
      };
    });

    expect(exportAndLkg.workletRms).toBeGreaterThan(0.01);
    expect(exportAndLkg.workletPeak).toBeGreaterThan(0.05);
    expect(exportAndLkg.wavHeader).toBe('RIFF');
    expect(exportAndLkg.waveTag).toBe('WAVE');
    expect(exportAndLkg.wavByteLength).toBeGreaterThan(48000 * 4);
    expect(exportAndLkg.flacHeader).toBe('fLaC');
    expect(exportAndLkg.flacByteLength).toBeGreaterThan(256);
    expect(exportAndLkg.badReportOk).toBe(false);
    expect(exportAndLkg.hasRemovedSpelling).toBe(true);
    expect(exportAndLkg.failedReloadOk).toBe(false);
    expect(exportAndLkg.lkgRms).toBeGreaterThan(0.01);

    await page.waitForFunction(() =>
      Boolean((window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo?.getLiveTelemetryState().lastWorkletError),
    );
    const workletErrText = await page.evaluate(
      () => (window as unknown as EmbedDemoWindow).__tonaScriptEmbedDemo?.getLiveTelemetryState().lastWorkletError ?? '',
    );
    expect(workletErrText.length).toBeGreaterThan(0);
    expect(workletErrText.includes('\ufffd')).toBe(false);

    await expect(page.locator('#runtime-status')).toContainText('Syntax Error');
    await expect(page.locator('#diag-tbody')).toContainText('RemovedSpelling');

    await page.setViewportSize(MOBILE_VIEWPORT);
    const mobileOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(mobileOverflow).toBeLessThanOrEqual(0);
    expect(consoleErrors).toEqual([]);
    expect(pageErrors).toEqual([]);
  });
});
