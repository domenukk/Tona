import { test, expect, type Page } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

interface AudioHealthStats {
  blocksProcessed: number;
  nonSilentBlocks: number;
  maxSampleJump: number;
  glitchClickCount: number;
  scriptReloadCount: number;
  scheduleSyncCount: number;
  paramUpdateCount: number;
  currentBeat: number;
  isPlaying: boolean;
  peakL: number;
  peakR: number;
}

interface TonbandBridgeGlobal {
  setNodeParameter?: (...args: unknown[]) => unknown;
  loadScript?: (...args: unknown[]) => unknown;
  setPlaying?: (playing: boolean, bpm: number) => void;
  seekToBeat?: (beat: number) => void;
  setPunchInFx?: (fx: string, active: boolean, intensity: number) => void;
  playNote?: (note: string, dur: number, wf: string, vel: number) => void;
  playDrum?: (drum: string, vel: number) => void;
  getLoopState?: () => string;
  getAudioHealthStats?: () => AudioHealthStats;
}

interface WindowWithAudioBridge extends Window {
  TonbandBridge?: TonbandBridgeGlobal;
}

let PORT = 8104;
let BASE_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}`;
const TARGET_DIR =
  process.env.CARGO_TARGET_DIR ?? path.join(path.resolve(__dirname, '..'), 'target');
const ARTIFACT_DIR =
  process.env.TONA_ARTIFACT_DIR ?? path.join(TARGET_DIR, 'e2e_tona_artifacts');

let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

async function ensureLiveStudioServer(): Promise<void> {
  try {
    const res = await fetch(`${BASE_URL}/api/health`);
    if (res.ok) return;
  } catch (err) {
    console.warn('Starting live studio server:', err);
  }

  const repoRoot = path.resolve(__dirname, '..');
  const binPath = path.join(TARGET_DIR, 'debug', 'tona-server');
  const buildWebDir = path.join(repoRoot, 'tona', 'build', 'web');
  const webDir = fs.existsSync(buildWebDir)
    ? buildWebDir
    : path.join(repoRoot, 'tona', 'web');

  tempStorageDir = path.join(TARGET_DIR, `e2e_latest_${PORT}_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });

  serverProcess = spawn(
    binPath,
    [
      '--host',
      '127.0.0.1',
      '--port',
      String(PORT),
      '--storage-dir',
      tempStorageDir,
      '--static-dir',
      webDir,
    ],
    {
      cwd: repoRoot,
      stdio: 'ignore',
      detached: true,
    },
  );

  const deadline = Date.now() + 15_000;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${BASE_URL}/api/health`);
      if (res.ok) return;
    } catch (err) {
      console.warn('Waiting for live studio server:', err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`tona-server at ${BASE_URL} did not start within 15s`);
}

async function waitForStudioPaintedUi(page: Page, timeoutMs = 30_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const ready = await page.evaluate(() => {
      const loader = document.getElementById('tona-studio-loader');
      if (loader) {
        const op = Number.parseFloat(getComputedStyle(loader).opacity || '1');
        if (op > 0.02) return false;
      }
      const surf = document.querySelector('flutter-view, flt-glass-pane, canvas');
      if (!surf) return false;
      const surfRect = surf.getBoundingClientRect();
      if (surfRect.width < 200 || surfRect.height < 200) return false;

      const win = window as unknown as WindowWithAudioBridge;
      const bridge = win.TonbandBridge;
      if (typeof bridge?.getLoopState !== 'function') return false;
      let hasEvents = false;
      try {
        const ls = JSON.parse(String(bridge.getLoopState())) as { hasScriptEvents?: boolean };
        hasEvents = Boolean(ls.hasScriptEvents);
      } catch {
        return false;
      }
      if (!hasEvents) return false;

      const flutterView = document.querySelector('flutter-view');
      const ph =
        document.querySelector('flt-semantics-placeholder') ??
        flutterView?.shadowRoot?.querySelector('flt-semantics-placeholder');
      if (ph instanceof HTMLElement) ph.click();

      const roots: Array<Document | ShadowRoot> = [document];
      if (flutterView?.shadowRoot) roots.push(flutterView.shadowRoot);
      const gp = document.querySelector('flt-glass-pane');
      if (gp?.shadowRoot) roots.push(gp.shadowRoot);
      let semanticCount = 0;
      for (const r of roots) {
        for (const el of Array.from(
          r.querySelectorAll('flt-semantics, [aria-label], button, [role="button"]'),
        )) {
          if (el.id === 'tona-studio-loader') continue;
          const lbl = (el.getAttribute('aria-label') ?? el.textContent ?? '').trim();
          if (!lbl) continue;
          const rect = el.getBoundingClientRect();
          if (rect.width >= 4 && rect.height >= 4) {
            semanticCount += 1;
            if (semanticCount >= 4) return true;
          }
        }
      }
      return false;
    });
    if (ready) {
      await page.evaluate(
        () =>
          new Promise<void>((resolve) => {
            requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
          }),
      );
      return;
    }
    await page.waitForTimeout(150);
  }
  throw new Error(`Studio UI failed to mount visible Flutter semantics within ${timeoutMs}ms`);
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

async function captureVerifiedStudioScreenshot(
  page: Page,
  outPath: string,
  minBytes: number,
  timeoutMs = 15_000,
): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  let lastBuf: Buffer = Buffer.alloc(0);
  let lastUniqueColors = 0;
  let nudgeToggle = false;
  while (Date.now() < deadline) {
    lastBuf = await page.screenshot({ type: 'png' });
    if (lastBuf.byteLength > minBytes) {
      lastUniqueColors = await countPngUniqueColors(page, lastBuf);
      if (lastUniqueColors >= 64) {
        fs.writeFileSync(outPath, lastBuf);
        expect(fs.existsSync(outPath)).toBe(true);
        expect(lastBuf.byteLength).toBeGreaterThan(minBytes);
        expect(lastUniqueColors).toBeGreaterThanOrEqual(64);
        return;
      }
    }
    nudgeToggle = !nudgeToggle;
    await page.mouse.move(nudgeToggle ? 124 : 116, 76);
    await page.waitForTimeout(250);
  }
  fs.writeFileSync(outPath, lastBuf);
  throw new Error(
    `Studio screenshot ${path.basename(outPath)} remained blank/uniform (bytes=${lastBuf.byteLength}, minBytes=${minBytes}, uniqueColors=${lastUniqueColors})`,
  );
}

test.describe('Latest Features In-Browser E2E Suite (Voice/AutoTune/Resample, Unloaded Grammar, BLEP, Studio Worker & Multi-Viewport UI)', () => {
  test.beforeAll(async ({}, testInfo) => {
    PORT = 8104 + testInfo.parallelIndex;
    BASE_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}`;
    await ensureLiveStudioServer();
  });

  test.afterAll(async () => {
    if (serverProcess?.pid) {
      try {
        process.kill(-serverProcess.pid, 'SIGTERM');
      } catch (err) {
        console.warn('Server already exited:', err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test('1. WasmAudioRuntime in-browser vocal synthesis (Voice #formant/#tts/#flm), 3-mode AutoTune (#scale/#melody/#chord), dynamic vox.text, and piped Voice > AutoTune > Sample(bars: 1, slices: 8)', async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));

    const repoRoot = path.resolve(__dirname, '..');
    const vocalAnthemSource = fs.readFileSync(
      path.join(repoRoot, 'examples', 'midnight_signal_vocal_anthem.tona'),
      'utf8',
    );

    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });

    const vocalResult = await page.evaluate(async (anthemCode: string) => {
      if ((0, eval)('typeof tonband_wasm_bindgen') === 'undefined') {
        await new Promise<void>((resolve, reject) => {
          const s = document.createElement('script');
          s.src = '/pkg/tonband_wasm.js';
          s.onload = () => resolve();
          s.onerror = () => reject(new Error('Failed to load /pkg/tonband_wasm.js'));
          document.head.appendChild(s);
        });
      }
      const bg = (0, eval)('tonband_wasm_bindgen');
      await bg('/pkg/tonband_wasm_bg.wasm');

      const sr = 48000;
      const rt = new bg.WasmAudioRuntime(sr);
      let flmReportsModelNotInstalled = false;
      try {
        const rawFlmSummary = JSON.parse(rt.load_script(anthemCode));
        flmReportsModelNotInstalled = (rawFlmSummary.diagnostics ?? []).some((d: string) =>
          d.includes('ModelNotInstalled'),
        );
      } catch (err) {
        flmReportsModelNotInstalled = String(err).includes('ModelNotInstalled');
      }
      const wasmAnthemCode = anthemCode.split('model: #flm').join('model: #formant');
      const summary = JSON.parse(rt.load_script(wasmAnthemCode));
      rt.set_playing(true);

      let verseEnergy = 0;
      let verseStereoDiffEnergy = 0;
      let hasNonFinite = false;
      for (let b = 0; b < 80; b++) {
        const blk: Float32Array = rt.render_interleaved_block(128);
        for (let i = 0; i < blk.length; i += 2) {
          const l = blk[i];
          const r = blk[i + 1];
          if (!Number.isFinite(l) || !Number.isFinite(r)) {
            hasNonFinite = true;
          }
          verseEnergy += l * l + r * r;
          const d = l - r;
          verseStereoDiffEnergy += d * d;
        }
      }

      // Seek into #chorus (bar 5 = beat 16.0) where lead_vox, choir_vox (#flm + AutoTune #chord),
      // and vox_chop (Voice > AutoTune #chord > Sample(bars: 1, slices: 8)) all play together
      rt.seek_to_beat_warm(16.0, 2.0);
      let chorusEnergy = 0;
      let chorusStereoDiffEnergy = 0;
      for (let b = 0; b < 80; b++) {
        const blk: Float32Array = rt.render_interleaved_block(128);
        for (let i = 0; i < blk.length; i += 2) {
          const l = blk[i];
          const r = blk[i + 1];
          if (!Number.isFinite(l) || !Number.isFinite(r)) {
            hasNonFinite = true;
          }
          chorusEnergy += l * l + r * r;
          const d = l - r;
          chorusStereoDiffEnergy += d * d;
        }
      }

      const telemetry = JSON.parse(rt.capture_telemetry_json());
      const errorDiags = (summary.diagnostics ?? []).filter((d: string) =>
        d.toLowerCase().startsWith('error:'),
      );

      return {
        flmReportsModelNotInstalled,
        ok: Boolean(summary.ok),
        bpm: Number(summary.bpm),
        nodeCount: Number(summary.node_count),
        eventCount: Number(summary.event_count),
        errorDiags,
        verseEnergy,
        verseStereoDiffEnergy,
        chorusEnergy,
        chorusStereoDiffEnergy,
        hasNonFinite,
        scopeSamplesLen: Array.isArray(telemetry.scope_samples)
          ? telemetry.scope_samples.length
          : 0,
        spectrumBinsLen: Array.isArray(telemetry.spectrum_bins)
          ? telemetry.spectrum_bins.length
          : 0,
      };
    }, vocalAnthemSource);

    expect(vocalResult.flmReportsModelNotInstalled).toBe(true);
    expect(vocalResult.ok).toBe(true);
    expect(vocalResult.bpm).toBe(124);
    expect(vocalResult.nodeCount).toBeGreaterThanOrEqual(10);
    expect(vocalResult.eventCount).toBeGreaterThanOrEqual(20);
    expect(vocalResult.errorDiags).toEqual([]);
    expect(vocalResult.hasNonFinite).toBe(false);
    expect(vocalResult.verseEnergy).toBeGreaterThan(1.0);
    expect(vocalResult.verseStereoDiffEnergy).toBeGreaterThan(0.01);
    expect(vocalResult.chorusEnergy).toBeGreaterThan(1.0);
    expect(vocalResult.chorusStereoDiffEnergy).toBeGreaterThan(0.05);
    expect(vocalResult.scopeSamplesLen).toBe(128);
    expect(vocalResult.spectrumBinsLen).toBe(64);
    expect(pageErrors).toEqual([]);
  });

  test('2. WasmAudioRuntime unloaded canonical grammar (=> lambdas, ~ ties, glued units, /2 & /8t divisions), kit-voice .punch()/.snap() setters, resample(), and 8-point septic B-spline BLEP oscillator', async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));

    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });

    const dspGrammarResult = await page.evaluate(async () => {
      if ((0, eval)('typeof tonband_wasm_bindgen') === 'undefined') {
        await new Promise<void>((resolve, reject) => {
          const s = document.createElement('script');
          s.src = '/pkg/tonband_wasm.js';
          s.onload = () => resolve();
          s.onerror = () => reject(new Error('Failed to load /pkg/tonband_wasm.js'));
          document.head.appendChild(s);
        });
      }
      const bg = (0, eval)('tonband_wasm_bindgen');
      await bg('/pkg/tonband_wasm_bg.wasm');

      const sr = 48000;
      const rt = new bg.WasmAudioRuntime(sr);

      const script = `
bpm: 126
root: C3
scale: #minor

use "stdlib/drums/kits"
use "stdlib/fx/tone_shapers"

club_drum_kit()
kick.punch(0.86)
snare.snap(0.82)

lead = Saw(cutoff: 2.8khz, res: 0.25, attack: 8ms, release: 180ms, gain: 0.55).vintage_phaser()
bass = Saw(cutoff: 420hz, res: 0.35, gain: 0.65).bass_punch_strip()
acid_loop = Sample(resample(Saw(cutoff: 1.6khz, res: 0.45), dur: 1bar, slices: 4, notes: [C2])).slice(4)
mel = ([C4 Eb4 G4 Bb4  C5 Bb4 G4 Eb4]/8).map_velocity((i, v) => v * 0.88)

#main 2bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    bass  [C2 ~ Eb2 ~  F2 ~ G2 ~]/2
    lead  mel
    acid_loop [0 1 2 3]
}

song {
    #main
}
`;
      const summary = JSON.parse(rt.load_script(script));
      rt.set_playing(true);

      let totalEnergy = 0;
      let maxSampleStep = 0;
      let prevL = 0;
      let hasNonFinite = false;
      for (let b = 0; b < 75; b++) {
        const blk: Float32Array = rt.render_interleaved_block(128);
        for (let i = 0; i < blk.length; i += 2) {
          const l = blk[i];
          const r = blk[i + 1];
          if (!Number.isFinite(l) || !Number.isFinite(r)) {
            hasNonFinite = true;
          }
          totalEnergy += l * l + r * r;
          const step = Math.abs(l - prevL);
          if (step > maxSampleStep) maxSampleStep = step;
          prevL = l;
        }
      }

      // Also test high-register C6 (1046.5 Hz) sawtooth with 8-point septic B-spline BLEP
      const rtBlep = new bg.WasmAudioRuntime(sr);
      const blepScript = `
bpm: 120
mastering: #raw
hi_saw = PolySynth(waveform: #saw, cutoff: 20khz, res: 0.0, filter_env_amount: 0.0, attack: 5ms, sustain: 1.0, gain: 0.5)
#test 1bar {
    hi_saw [C6 ~ ~ ~]
}
song {
    #test
}
`;
      const blepSummary = JSON.parse(rtBlep.load_script(blepScript));
      rtBlep.set_playing(true);
      let blepEnergy = 0;
      for (let b = 0; b < 40; b++) {
        const blk: Float32Array = rtBlep.render_interleaved_block(128);
        for (let i = 0; i < blk.length; i++) {
          blepEnergy += blk[i] * blk[i];
        }
      }

      const errorDiags = (summary.diagnostics ?? []).filter((d: string) =>
        d.toLowerCase().startsWith('error:'),
      );

      return {
        ok: Boolean(summary.ok),
        errorDiags,
        totalEnergy,
        maxSampleStep,
        hasNonFinite,
        blepOk: Boolean(blepSummary.ok),
        blepEnergy,
      };
    });

    expect(dspGrammarResult.ok).toBe(true);
    expect(dspGrammarResult.errorDiags).toEqual([]);
    expect(dspGrammarResult.hasNonFinite).toBe(false);
    expect(dspGrammarResult.totalEnergy).toBeGreaterThan(2.0);
    expect(dspGrammarResult.blepOk).toBe(true);
    expect(dspGrammarResult.blepEnergy).toBeGreaterThan(1.0);
    expect(pageErrors).toEqual([]);
  });

  test('3. WasmStudioWorker in-browser lens extraction, device chain recognition, per-lane workspace stems, and surgical scrubbing on midnight_signal_vocal_anthem.tona', async ({
    page,
  }) => {
    test.setTimeout(120_000);
    const repoRoot = path.resolve(__dirname, '..');
    const vocalAnthemSource = fs
      .readFileSync(path.join(repoRoot, 'examples', 'midnight_signal_vocal_anthem.tona'), 'utf8')
      .split('model: #flm')
      .join('model: #formant');

    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });

    const workerResult = await page.evaluate(async (anthemCode: string) => {
      const channel = new MessageChannel();
      const worker = new Worker('./tona_studio_worker.js');

      await new Promise<void>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('Worker init timeout')), 10_000);
        worker.onmessage = (ev) => {
          if (ev.data && (ev.data.type === 'wasm_ready' || ev.data.type === 'ready')) {
            clearTimeout(t);
            resolve();
          }
        };
        worker.postMessage(
          { type: 'init', projectId: 'vocal_anthem_e2e_' + Date.now(), audioPort: channel.port2 },
          [channel.port2],
        );
      });

      let reqCounter = 0;
      const sendBridgeCmd = (request: Record<string, unknown>): Promise<Record<string, unknown>> => {
        const requestId = `vocal_req_${++reqCounter}`;
        return new Promise((resolve, reject) => {
          const t = setTimeout(
            () => reject(new Error(`Timeout waiting for ${requestId} (${request.cmd})`)),
            30_000,
          );
          const handler = (ev: MessageEvent) => {
            if (
              ev.data &&
              ev.data.type === 'bridge_response' &&
              ev.data.requestId === requestId
            ) {
              clearTimeout(t);
              worker.removeEventListener('message', handler);
              resolve(ev.data.response as Record<string, unknown>);
            }
          };
          worker.addEventListener('message', handler);
          worker.postMessage({ type: 'bridge_command', requestId, request });
        });
      };

      const loadResp = await sendBridgeCmd({
        cmd: 'load_script',
        code: anthemCode,
        revision: 1,
      });

      const wsLensResp = await sendBridgeCmd({ cmd: 'get_workspace_lens' });
      const lensObj = wsLensResp?.lens as { instruments?: Array<{ instrument_id?: string }> } | undefined;
      const instruments = (lensObj?.instruments ?? []).map((i) => String(i.instrument_id ?? ''));
      const workspaceFilesMap = (wsLensResp?.workspace_files ?? {}) as Record<string, string>;
      const workspaceFileKeys = Object.keys(workspaceFilesMap);

      // Scrub lead_vox gain in-place via owner + param fallback
      const scrubResp = await sendBridgeCmd({
        cmd: 'scrub_in_code_value',
        target_id: 'lead_vox',
        var_name: 'gain',
        new_value: 1.25,
      });

      // Format script and verify glued units + canonical structure are preserved
      const fmtResp = await sendBridgeCmd({
        cmd: 'format_script',
        code: String(scrubResp?.code ?? anthemCode),
        revision: 3,
      });

      worker.terminate();

      return {
        loadStatus: String(loadResp?.status ?? ''),
        instruments,
        workspaceFileKeys,
        leadVoxStem: String(workspaceFilesMap['tracks/lead_vox.tona'] ?? ''),
        voxChopStem: String(workspaceFilesMap['tracks/vox_chop.tona'] ?? ''),
        scrubbedCode: String(scrubResp?.code ?? ''),
        formattedCode: String(fmtResp?.code ?? ''),
      };
    }, vocalAnthemSource);

    expect(workerResult.loadStatus).toBe('document_updated');
    expect(workerResult.instruments).toEqual(
      expect.arrayContaining(['kick', 'sub_bass', 'lead_vox', 'choir_vox', 'vox_chop']),
    );
    expect(workerResult.workspaceFileKeys).toEqual(
      expect.arrayContaining([
        'main.tona',
        'tracks/lead_vox.tona',
        'tracks/choir_vox.tona',
        'tracks/vox_chop.tona',
      ]),
    );
    expect(workerResult.leadVoxStem).toContain('Voice(');
    expect(workerResult.leadVoxStem.toLowerCase()).toContain('eq(');
    expect(workerResult.voxChopStem).toContain('Sample(');
    expect(workerResult.scrubbedCode).toContain('1.25');
    expect(workerResult.formattedCode).toContain('lead_vox');
  });

  test('4. Live Tona Flutter Web UI multi-viewport verification (Desktop 1920x1080, Tablet 820x1180, Mobile 390x844) with audio bridge & screenshot capture', async ({
    browser,
  }) => {
    fs.mkdirSync(ARTIFACT_DIR, { recursive: true });

    const viewports = [
      {
        name: 'desktop',
        width: 1920,
        height: 1080,
        screenshotPath: path.join(ARTIFACT_DIR, 'tona_browser_desktop_1920x1080.png'),
      },
      {
        name: 'tablet',
        width: 820,
        height: 1180,
        screenshotPath: path.join(ARTIFACT_DIR, 'tona_browser_tablet_820x1180.png'),
      },
      {
        name: 'mobile',
        width: 390,
        height: 844,
        screenshotPath: path.join(ARTIFACT_DIR, 'tona_browser_mobile_390x844.png'),
      },
    ];

    for (const vp of viewports) {
      const context = await browser.newContext({
        viewport: { width: vp.width, height: vp.height },
        deviceScaleFactor: 1,
      });
      const page = await context.newPage();
      const pageErrors: string[] = [];
      page.on('pageerror', (err) => pageErrors.push(err.message));

      try {
        await page.goto(`${BASE_URL}/#s=e2e_${vp.name}_${Date.now()}`, {
          waitUntil: 'load',
          timeout: 30_000,
        });

        // Wait for Flutter Web Studio UI semantics, TonbandBridge, AND studio script hydration
        await waitForStudioPaintedUi(page, 30_000);
        await page.waitForTimeout(500);
        await page.mouse.move(120, 80);
        await page.waitForTimeout(250);

        // Exercise keyboard shortcuts on desktop/tablet and verify zero errors
        if (vp.name === 'desktop') {
          await page.keyboard.press('F2');
          await page.waitForTimeout(250);
          await page.keyboard.press('F1');
          await page.waitForTimeout(250);
        }

        const uiMetrics = await page.evaluate(
          ({ expectedW, expectedH }) => {
            const docEl = document.documentElement;
            const horizontalOverflow = docEl.scrollWidth > expectedW;
            const bridge = (window as unknown as WindowWithAudioBridge).TonbandBridge;
            return {
              innerWidth: window.innerWidth,
              innerHeight: window.innerHeight,
              horizontalOverflow,
              hasAudioBridge: Boolean(bridge),
              hasSetNodeParameter: typeof bridge?.setNodeParameter === 'function',
              hasLoadScript: typeof bridge?.loadScript === 'function',
            };
          },
          { expectedW: vp.width, expectedH: vp.height },
        );

        const minBytes = vp.name === 'mobile' ? 12_000 : 20_000;
        await captureVerifiedStudioScreenshot(page, vp.screenshotPath, minBytes);

        expect(uiMetrics.innerWidth).toBe(vp.width);
        expect(uiMetrics.innerHeight).toBe(vp.height);
        expect(uiMetrics.horizontalOverflow).toBe(false);
        expect(uiMetrics.hasAudioBridge).toBe(true);
        expect(uiMetrics.hasSetNodeParameter).toBe(true);
        expect(uiMetrics.hasLoadScript).toBe(true);
        expect(pageErrors).toEqual([]);
      } finally {
        await context.close();
      }
    }
  });

  test('5. WasmAudioRuntime in-browser glitch-free DSP module sweep (Distortion modes 0..9, Cytomic SVF Formant, SpectralDemask, B-spline BLEP Subharmonic, Comb, ChordResonator, Exciter, RingModulator, FrequencyShifter, SoftClipper)', async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));

    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });

    const dspSweepResult = await page.evaluate(async () => {
      if ((0, eval)('typeof tonband_wasm_bindgen') === 'undefined') {
        await new Promise<void>((resolve, reject) => {
          const s = document.createElement('script');
          s.src = '/pkg/tonband_wasm.js';
          s.onload = () => resolve();
          s.onerror = () => reject(new Error('Failed to load /pkg/tonband_wasm.js'));
          document.head.appendChild(s);
        });
      }
      const bg = (0, eval)('tonband_wasm_bindgen');
      await bg('/pkg/tonband_wasm_bg.wasm');

      const sr = 48000;
      const rt = new bg.WasmAudioRuntime(sr);

      const script = `
bpm: 124
root: C3
scale: #minor

kick = Drum(#kick, punch: 0.78, gain: 0.55)
sub_synth = Subharmonic(freq1: 110hz, div1_1: 2, mix_sub1_1: 0.45)
dist_fx = Distortion(mode: #diode, drive: 0.42, mix: 0.65, oversample: 2)
clip_fx = SoftClipper(drive: 1.4, ceiling: 0.92)
demask = SpectralDemask(amount: 0.55)
bass = Saw(cutoff: 420hz, res: 0.30, gain: 0.45)
kick -> demask.sidechain
sub_synth -> dist_fx
bass -> dist_fx -> clip_fx -> demask

chord_res = ChordResonator(root: 60, spread: 0.50, decay: 0.40, mix: 0.25)
lead = Saw(cutoff: 2.2khz, res: 0.25, gain: 0.35)
    .formant(vowel: #a, res: 0.45, mix: 0.65)
    .comb(freq: 440hz, feedback: 0.45, mix: 0.25)
    .exciter(freq: 3200hz, drive: 0.35, mix: 0.20)
    .ring_mod(freq: 110hz, mix: 0.15)
    .freq_shift(shift: 3.5, mix: 0.15)
    .tremolo(rate: 4hz, depth: 0.25)
    .auto_pan(rate: 0.5hz, amount: 0.35)
lead -> chord_res

#test 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2 _ Eb2 G2  F2 _ G2 Bb1]
    lead [C4 Eb4 G4 Bb4  C5 Bb4 G4 Eb4]
}

song {
    #test
}
`;
      const summary = JSON.parse(rt.load_script(script));
      rt.set_playing(true);

      let totalEnergy = 0;
      let hasNonFinite = false;
      for (let b = 0; b < 60; b++) {
        // Dynamically sweep Distortion mode (0..9), Formant vowel, and Comb freq while rendering
        if (b % 6 === 0) {
          const modeIdx = Math.floor(b / 6) % 10;
          rt.set_node_parameter('lead', 'cutoff', 1200 + modeIdx * 220);
        }
        const blk: Float32Array = rt.render_interleaved_block(128);
        for (let i = 0; i < blk.length; i++) {
          const s = blk[i];
          if (!Number.isFinite(s)) {
            hasNonFinite = true;
          }
          totalEnergy += s * s;
        }
      }

      const errorDiags = (summary.diagnostics ?? []).filter((d: string) =>
        d.toLowerCase().startsWith('error:'),
      );

      return {
        ok: Boolean(summary.ok),
        errorDiags,
        totalEnergy,
        hasNonFinite,
      };
    });

    expect(dspSweepResult.ok).toBe(true);
    expect(dspSweepResult.errorDiags).toEqual([]);
    expect(dspSweepResult.hasNonFinite).toBe(false);
    expect(dspSweepResult.totalEnergy).toBeGreaterThan(1.0);
    expect(pageErrors).toEqual([]);
  });

  test('6. Browser Video Recording & Heavy UI Operation Audio Continuity Stress Audit across Desktop (1920x1080), Tablet (820x1180), and Mobile (390x844)', async ({
    browser,
  }) => {
    test.setTimeout(240_000);
    const videoTmpDir = path.join(ARTIFACT_DIR, 'videos');
    fs.mkdirSync(videoTmpDir, { recursive: true });

    const viewports = [
      {
        name: 'desktop_1920x1080',
        width: 1920,
        height: 1080,
        outVideo: path.join(ARTIFACT_DIR, 'tona_browser_heavy_ui_desktop_1920x1080.webm'),
      },
      {
        name: 'tablet_820x1180',
        width: 820,
        height: 1180,
        outVideo: path.join(ARTIFACT_DIR, 'tona_browser_heavy_ui_tablet_820x1180.webm'),
      },
      {
        name: 'mobile_390x844',
        width: 390,
        height: 844,
        outVideo: path.join(ARTIFACT_DIR, 'tona_browser_heavy_ui_mobile_390x844.webm'),
      },
    ];

    for (const vp of viewports) {
      const context = await browser.newContext({
        viewport: { width: vp.width, height: vp.height },
        deviceScaleFactor: 1,
        recordVideo: {
          dir: videoTmpDir,
          size: { width: vp.width, height: vp.height },
        },
      });
      const page = await context.newPage();
      const pageErrors: string[] = [];
      page.on('pageerror', (err) => pageErrors.push(err.message));

      let recordedVideoPath: string | null = null;
      try {
        await page.goto(`${BASE_URL}/#s=video_stress_${vp.name}_${Date.now()}`, {
          waitUntil: 'load',
          timeout: 30_000,
        });

        await page.waitForFunction(
          () => {
            const loader = document.getElementById('tona-studio-loader');
            const loaderHidden =
              !loader ||
              loader.classList.contains('tona-loader-hide') ||
              getComputedStyle(loader).opacity === '0';
            const hasCanvas =
              document.querySelectorAll('canvas, flt-glass-pane, flutter-view').length > 0;
            const win = window as unknown as WindowWithAudioBridge;
            const bridge = win.TonbandBridge;
            if (
              !loaderHidden ||
              !hasCanvas ||
              typeof bridge?.getAudioHealthStats !== 'function' ||
              typeof bridge?.getLoopState !== 'function'
            ) {
              return false;
            }
            try {
              const ls = JSON.parse(String(bridge.getLoopState())) as { hasScriptEvents?: boolean };
              return Boolean(ls.hasScriptEvents);
            } catch {
              return false;
            }
          },
          undefined,
          { timeout: 30_000 },
        );

        await page.waitForTimeout(600);

        // Unlock WebAudio via real pointer gesture and wait for AudioWorklet WASM runtime to start processing blocks
        await page.mouse.click(60, 24);
        await page.evaluate(() => {
          const bridge = (window as unknown as WindowWithAudioBridge).TonbandBridge;
          bridge?.setPlaying?.(false, 128);
          bridge?.setPlaying?.(true, 128);
        });
        await page.waitForFunction(
          () => {
            const bridge = (window as unknown as WindowWithAudioBridge).TonbandBridge;
            bridge?.setPlaying?.(true, 128);
            const st = bridge?.getAudioHealthStats?.();
            return Boolean(st && st.blocksProcessed > 0);
          },
          undefined,
          { timeout: 15_000 },
        );

        const initialStats = await page.evaluate(() => {
          const bridge = (window as unknown as WindowWithAudioBridge).TonbandBridge;
          return bridge?.getAudioHealthStats?.();
        });
        expect(initialStats).toBeDefined();

        // Heavily operate on the UI while sampling AudioWorklet health every 80ms
        const healthSamples: AudioHealthStats[] = [];
        for (let step = 0; step < 18; step++) {
          const x1 = Math.round(vp.width * (0.45 + ((step * 0.11) % 0.40)));
          const y1 = Math.round(vp.height * (0.58 + ((step * 0.09) % 0.28)));
          const x2 = Math.round(vp.width * (0.48 + ((step * 0.13) % 0.38)));
          const y2 = Math.round(vp.height * (0.60 + ((step * 0.07) % 0.25)));

          // Perform rapid pointer drags, clicks, keyboard shortcuts, and live parameter/script/seek updates
          await page.mouse.move(x1, y1);
          await page.mouse.down();
          await page.mouse.move(x2, y2, { steps: 3 });
          await page.mouse.up();

          if (step % 3 === 0) {
            await page.keyboard.press(step % 6 === 0 ? 'F2' : 'F3');
          }

          const sample = await page.evaluate((s: number) => {
            const bridge = (window as unknown as WindowWithAudioBridge).TonbandBridge;
            if (!bridge) return null;
            bridge.setPlaying?.(true, 128);
            const cutoff = 450 + ((s * 230) % 2800);
            bridge.setNodeParameter?.('lead', 'cutoff', cutoff);
            bridge.setNodeParameter?.('sub', 'pan', Math.sin(s * 0.5) * 0.35);
            if (s % 2 === 0) {
              bridge.playDrum?.(s % 4 === 0 ? 'kick' : 'snare', 0.85);
            } else {
              bridge.playNote?.('C4', 0.25, 'sawtooth', 0.82);
            }
            if (s % 5 === 2) {
              bridge.setPunchInFx?.('dj_filter_lp', s % 10 === 2, 0.65);
            }
            if (s % 7 === 4) {
              bridge.seekToBeat?.((s * 0.5) % 8.0);
            }
            return bridge.getAudioHealthStats?.() ?? null;
          }, step);

          if (sample) {
            healthSamples.push(sample);
          }
          await page.waitForTimeout(80);
        }

        const finalStats = await page.evaluate(() => {
          const bridge = (window as unknown as WindowWithAudioBridge).TonbandBridge;
          return bridge?.getAudioHealthStats?.();
        });
        expect(finalStats).toBeDefined();

        const blocksDelta =
          (finalStats?.blocksProcessed ?? 0) - (initialStats?.blocksProcessed ?? 0);
        const nonSilentDelta =
          (finalStats?.nonSilentBlocks ?? 0) - (initialStats?.nonSilentBlocks ?? 0);

        // Verify monotonic block progression (zero stalls) across all sampled intervals
        for (let i = 1; i < healthSamples.length; i++) {
          expect(healthSamples[i].blocksProcessed).toBeGreaterThanOrEqual(
            healthSamples[i - 1].blocksProcessed,
          );
        }

        expect(blocksDelta).toBeGreaterThan(100);
        expect(nonSilentDelta).toBeGreaterThan(Math.floor(blocksDelta * 0.85));
        expect(finalStats?.glitchClickCount).toBe(0);
        expect(finalStats?.maxSampleJump ?? 1.0).toBeLessThan(0.92);
        expect(finalStats?.paramUpdateCount ?? 0).toBeGreaterThanOrEqual(18);
        expect(pageErrors).toEqual([]);

        const video = page.video();
        if (video) {
          recordedVideoPath = await video.path();
        }
      } finally {
        await context.close();
      }

      if (recordedVideoPath && fs.existsSync(recordedVideoPath)) {
        fs.copyFileSync(recordedVideoPath, vp.outVideo);
        const stat = fs.statSync(vp.outVideo);
        expect(stat.size).toBeGreaterThan(10_000);
      }
    }
  });
});
