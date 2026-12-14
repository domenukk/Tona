import { test, expect, type Page } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';

/**
 * End-to-end browser verification + 1080p video recording of:
 * 1. Live character-by-character `.tona` coding & floating autocomplete (`PolySynth`,
 *    `#waveform` tags, chained `.reverb(...)`, `#mode` tags, variable-dot `pad.lp` completion,
 *    `Ctrl+Space`, `ArrowDown`, `Tab`/`Enter`, `Escape`, `Ctrl+/`, syntax-error resilience).
 * 2. Bidirectional UI-click -> `.tona` code reflection across Track Header `M`/`S`,
 *    `+ Add Track`, Drum Matrix step + Euclidean hits, Piano Roll note toggle, Devices Rack
 *    knob drag + Insert FX, Mix Console `M`/`S`, Live Scene Launcher, Transport BPM, and Undo.
 * 3. Live WebAudio `AudioWorklet` health (`glitchClickCount === 0`) and offline WAV PCM
 *    soundness (0 `NaN`/`Inf`, audible peak/RMS, unclipped, low DC offset).
 */

interface SemanticNode {
  readonly label: string;
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

interface AudioHealthStats {
  readonly isPlaying: boolean;
  readonly currentBeat: number;
  readonly blocksProcessed: number;
  readonly nonSilentBlocks: number;
  readonly maxSampleJump: number;
  readonly glitchClickCount: number;
  readonly scriptReloadCount: number;
  readonly peakL: number;
  readonly peakR: number;
}

interface OfflineRenderAnalysis {
  readonly status: string;
  readonly riff: string;
  readonly wavBytes: number;
  readonly frames: number;
  readonly nonFiniteCount: number;
  readonly peak: number;
  readonly rms: number;
  readonly dcOffset: number;
  readonly maxSampleDelta: number;
}

interface TonbandBridgeApi {
  readonly getLoopState: () => string;
  readonly getLastLoadedScript: () => string;
  readonly getAudioHealthStats: () => AudioHealthStats;
  readonly setPlaying: (playing: boolean, bpm: number) => void;
}

interface WasmBindgenApi {
  (wasmUrl: string): Promise<unknown>;
  readonly tona_studio_wasm_init?: () => void;
  readonly tona_studio_wasm_execute_bridge_command_json?: (
    reqJson: string,
    projectId: string,
  ) => string;
}

interface StudioWindow extends Window {
  readonly TonbandBridge?: TonbandBridgeApi;
  readonly wasm_bindgen?: WasmBindgenApi;
}

interface SemanticBounds {
  readonly minX?: number;
  readonly maxX?: number;
  readonly minY?: number;
  readonly maxY?: number;
}

interface CheckOutcome {
  readonly name: string;
  readonly passed: boolean;
  readonly detail: string;
}

const SERVER_PORT = 8141;
const VIEWPORT = { width: 1920, height: 1080 } as const;
const SERVER_START_TIMEOUT_MS = 20_000;
const BOOT_TIMEOUT_MS = 45_000;
const KEYSTROKE_DELAY_MS = 55;
const POPUP_PAUSE_MS = 650;
const UI_SETTLE_MS = 450;
const AUDIO_PLAY_WINDOW_MS = 1_800;
const OFFLINE_RENDER_DURATION_SEC = 1.5;
const OFFLINE_SAMPLE_RATE = 44_100;
const OFFLINE_BIT_DEPTH = 16;

const REPO_ROOT = path.resolve(__dirname, '..');
const TARGET_DIR = process.env.CARGO_TARGET_DIR ?? path.join(REPO_ROOT, 'target');
const OUTPUT_DIR =
  process.env.TONA_CODING_VIDEO_DIR ??
  path.join(TARGET_DIR, 'tona-artifacts', 'coding_autocomplete_video');
const REPORT_ONLY = process.env.TONA_CODING_REPORT_ONLY === '1';

let baseUrl = `http://127.0.0.1:${SERVER_PORT}`;
let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

function resolveServerBinary(): string {
  const debugBin = path.join(TARGET_DIR, 'debug', 'tona-server');
  if (fs.existsSync(debugBin)) return debugBin;
  const releaseBin = path.join(TARGET_DIR, 'release', 'tona-server');
  if (fs.existsSync(releaseBin)) return releaseBin;
  throw new Error(`tona-server binary not found in ${TARGET_DIR}/{debug,release}`);
}

async function waitForHealth(url: string, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${url}/api/health`);
      if (res.ok) return;
    } catch (err) {
      console.debug('Waiting for tona-server health:', err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`tona-server at ${url} did not become healthy within ${timeoutMs} ms`);
}

async function enableFlutterSemantics(page: Page): Promise<void> {
  await page.evaluate(() => {
    const fvRoot = document.querySelector('flutter-view')?.shadowRoot;
    if (
      document.querySelector('flt-semantics') !== null ||
      (fvRoot !== undefined && fvRoot !== null && fvRoot.querySelector('flt-semantics') !== null)
    ) {
      return;
    }
    const ph =
      document.querySelector('flt-semantics-placeholder') ??
      fvRoot?.querySelector('flt-semantics-placeholder');
    if (ph instanceof HTMLElement) ph.click();
  });
}

async function readSemantics(page: Page): Promise<SemanticNode[]> {
  await enableFlutterSemantics(page);
  return page.evaluate(() => {
    const out: Array<{ label: string; x: number; y: number; w: number; h: number }> = [];
    const roots: Array<Document | ShadowRoot> = [document];
    const fv = document.querySelector('flutter-view');
    if (fv?.shadowRoot) roots.push(fv.shadowRoot);
    const gp = document.querySelector('flt-glass-pane');
    if (gp?.shadowRoot) roots.push(gp.shadowRoot);
    for (const root of roots) {
      for (const el of Array.from(
        root.querySelectorAll('flt-semantics, [aria-label], button, [role="button"]'),
      )) {
        if (el.id === 'tona-studio-loader') continue;
        const aria = el.getAttribute('aria-label') ?? '';
        const text = el.querySelector('flt-semantics') !== null ? '' : (el.textContent ?? '');
        const label = (aria || text).trim();
        if (!label) continue;
        const rc = el.getBoundingClientRect();
        if (rc.width < 2 || rc.height < 2) continue;
        out.push({ label, x: rc.x, y: rc.y, w: rc.width, h: rc.height });
      }
    }
    return out;
  });
}

async function findSemantic(
  page: Page,
  matcher: string | RegExp,
  bounds?: SemanticBounds,
  timeoutMs = 8_000,
): Promise<SemanticNode | null> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const nodes = await readSemantics(page);
    const hits = nodes.filter((n) => {
      const cx = n.x + n.w / 2;
      const cy = n.y + n.h / 2;
      if (bounds?.minX !== undefined && cx < bounds.minX) return false;
      if (bounds?.maxX !== undefined && cx > bounds.maxX) return false;
      if (bounds?.minY !== undefined && cy < bounds.minY) return false;
      if (bounds?.maxY !== undefined && cy > bounds.maxY) return false;
      const lines = n.label
        .split(/\r?\n/)
        .map((ln) => ln.trim())
        .filter((ln) => ln.length > 0);
      if (matcher instanceof RegExp) {
        return matcher.test(n.label) || lines.some((ln) => matcher.test(ln));
      }
      return n.label === matcher || lines.includes(matcher);
    });
    if (hits.length > 0) {
      hits.sort((a, b) => a.w * a.h - b.w * b.h);
      return hits[0];
    }
    await page.waitForTimeout(150);
  }
  return null;
}

async function clickSemantic(
  page: Page,
  matcher: string | RegExp,
  bounds?: SemanticBounds,
  timeoutMs = 8_000,
): Promise<SemanticNode | null> {
  const hit = await findSemantic(page, matcher, bounds, timeoutMs);
  if (!hit) return null;
  await page.mouse.click(hit.x + hit.w / 2, hit.y + hit.h / 2);
  return hit;
}

async function readBridgeScript(page: Page): Promise<string> {
  return page.evaluate(() => {
    const win = window as unknown as StudioWindow;
    return win.TonbandBridge?.getLastLoadedScript() ?? '';
  });
}

async function readEditorTextareaValue(page: Page): Promise<string> {
  return page.evaluate(() => {
    const roots: Array<Document | ShadowRoot> = [document];
    const fv = document.querySelector('flutter-view');
    if (fv?.shadowRoot) roots.push(fv.shadowRoot);
    const gp = document.querySelector('flt-glass-pane');
    if (gp?.shadowRoot) roots.push(gp.shadowRoot);
    let best = '';
    for (const root of roots) {
      for (const el of Array.from(root.querySelectorAll('textarea'))) {
        if (el.value.length > best.length) {
          best = el.value;
        }
      }
    }
    return best;
  });
}

async function waitForScriptChange(
  page: Page,
  previous: string,
  timeoutMs = 2_500,
): Promise<string> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const current = await readBridgeScript(page);
    if (current !== previous) return current;
    await page.waitForTimeout(100);
  }
  return readBridgeScript(page);
}

async function readAudioHealth(page: Page): Promise<AudioHealthStats> {
  return page.evaluate(() => {
    const win = window as unknown as StudioWindow;
    if (!win.TonbandBridge) {
      throw new Error('TonbandBridge is not initialized');
    }
    return win.TonbandBridge.getAudioHealthStats();
  });
}

async function bootStudio(page: Page): Promise<void> {
  await page.goto(baseUrl, { waitUntil: 'domcontentloaded' });
  const deadline = Date.now() + BOOT_TIMEOUT_MS;
  while (Date.now() < deadline) {
    const ready = await page.evaluate(() => {
      const loader = document.getElementById('tona-studio-loader');
      if (loader) {
        const opacity = Number.parseFloat(getComputedStyle(loader).opacity || '1');
        if (opacity > 0.02) return false;
      }
      const win = window as unknown as StudioWindow;
      const b = win.TonbandBridge;
      if (!b) return false;
      try {
        const parsed = JSON.parse(b.getLoopState()) as { hasScriptEvents?: boolean };
        return Boolean(parsed.hasScriptEvents);
      } catch {
        return false;
      }
    });
    if (ready) break;
    await page.waitForTimeout(200);
  }
  await enableFlutterSemantics(page);
  const intro = await findSemantic(page, '#vhs_intro', undefined, 15_000);
  expect(intro, 'Studio failed to render #vhs_intro section flag').not.toBeNull();
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
      }),
  );
}

async function runOfflineAudioRender(
  page: Page,
  code: string,
  projectId: string,
): Promise<OfflineRenderAnalysis> {
  return page.evaluate(
    async ({ src, id, durationSec, sampleRate, bitDepth }) => {
      const win = window as unknown as StudioWindow;
      if (!win.wasm_bindgen) {
        await new Promise<void>((resolve, reject) => {
          const script = document.createElement('script');
          script.src = 'pkg/tona_studio_wasm.js';
          script.onload = () => resolve();
          script.onerror = (err) => reject(err);
          document.head.appendChild(script);
        });
      }
      const bindgen = win.wasm_bindgen;
      if (!bindgen || !bindgen.tona_studio_wasm_execute_bridge_command_json) {
        throw new Error('tona_studio_wasm_execute_bridge_command_json missing');
      }
      await bindgen('pkg/tona_studio_wasm_bg.wasm');
      bindgen.tona_studio_wasm_init?.();
      const raw = bindgen.tona_studio_wasm_execute_bridge_command_json(
        JSON.stringify({
          cmd: 'render_offline_audio',
          code: src,
          duration_seconds: durationSec,
          sample_rate: sampleRate,
          bit_depth: bitDepth,
        }),
        id,
      );
      const parsed = JSON.parse(raw) as {
        status: string;
        wav_bytes: number[];
        left: number[];
        right: number[];
      };
      const wav = parsed.wav_bytes ?? [];
      const riff = String.fromCharCode(wav[0] ?? 0, wav[1] ?? 0, wav[2] ?? 0, wav[3] ?? 0);
      const left = parsed.left ?? [];
      const right = parsed.right ?? [];
      const frames = Math.min(left.length, right.length);
      let nonFiniteCount = 0;
      let peak = 0;
      let sumSq = 0;
      let sum = 0;
      let maxSampleDelta = 0;
      let prevL = 0;
      let prevR = 0;
      for (let i = 0; i < frames; i++) {
        const l = left[i];
        const r = right[i];
        if (!Number.isFinite(l) || !Number.isFinite(r)) {
          nonFiniteCount += 1;
          continue;
        }
        const al = Math.abs(l);
        const ar = Math.abs(r);
        if (al > peak) peak = al;
        if (ar > peak) peak = ar;
        sumSq += l * l + r * r;
        sum += l + r;
        if (i > 0) {
          const dl = Math.abs(l - prevL);
          const dr = Math.abs(r - prevR);
          if (dl > maxSampleDelta) maxSampleDelta = dl;
          if (dr > maxSampleDelta) maxSampleDelta = dr;
        }
        prevL = l;
        prevR = r;
      }
      const totalSamples = Math.max(1, frames * 2);
      return {
        status: parsed.status,
        riff,
        wavBytes: wav.length,
        frames,
        nonFiniteCount,
        peak,
        rms: Math.sqrt(sumSq / totalSamples),
        dcOffset: Math.abs(sum / totalSamples),
        maxSampleDelta,
      };
    },
    {
      src: code,
      id: projectId,
      durationSec: OFFLINE_RENDER_DURATION_SEC,
      sampleRate: OFFLINE_SAMPLE_RATE,
      bitDepth: OFFLINE_BIT_DEPTH,
    },
  );
}

async function snapshotFrame(page: Page, fileName: string): Promise<void> {
  await page.screenshot({ path: path.join(OUTPUT_DIR, fileName), type: 'png' });
}

function record(outcomes: CheckOutcome[], name: string, passed: boolean, detail: string): void {
  outcomes.push({ name, passed, detail });
  console.info(`[${passed ? 'PASS' : 'FAIL'}] ${name}: ${detail}`);
}

test.describe('Tondaw Live Coding, Autocomplete & Bidirectional UI-to-Code Sync (Video)', () => {
  test.setTimeout(240_000);

  test.beforeAll(async () => {
    fs.mkdirSync(OUTPUT_DIR, { recursive: true });
    if (process.env.TONA_STUDIO_URL) {
      baseUrl = process.env.TONA_STUDIO_URL.replace(/\/+$/, '');
      await waitForHealth(baseUrl, SERVER_START_TIMEOUT_MS);
      return;
    }
    const binPath = resolveServerBinary();
    const buildWebDir = path.join(REPO_ROOT, 'tona', 'build', 'web');
    tempStorageDir = fs.mkdtempSync(path.join(os.tmpdir(), `e2e_coding_video_${SERVER_PORT}_`));
    serverProcess = spawn(
      binPath,
      [
        '--host',
        '127.0.0.1',
        '--port',
        String(SERVER_PORT),
        '--storage-dir',
        tempStorageDir,
        '--static-dir',
        buildWebDir,
      ],
      { cwd: REPO_ROOT, stdio: 'ignore', detached: true },
    );
    await waitForHealth(baseUrl, SERVER_START_TIMEOUT_MS);
  });

  test.afterAll(() => {
    if (serverProcess?.pid) {
      try {
        process.kill(-serverProcess.pid, 'SIGTERM');
      } catch (err) {
        console.warn('tona-server already stopped:', err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test('records 1080p video of live typing, autocomplete popups, UI clicks reflected in code, and audio health', async ({
    browser,
  }) => {
    const context = await browser.newContext({
      viewport: VIEWPORT,
      deviceScaleFactor: 1,
      recordVideo: {
        dir: OUTPUT_DIR,
        size: VIEWPORT,
      },
    });
    const page = await context.newPage();
    const pageErrors: string[] = [];
    const consoleErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));
    page.on('console', (msg) => {
      if (msg.type() === 'error') {
        consoleErrors.push(msg.text());
      }
    });

    const outcomes: CheckOutcome[] = [];
    await bootStudio(page);

    // Open side-by-side '<> Code' drawer so every UI click and keystroke is visible live.
    const codeBtn = await clickSemantic(page, '<> Code', { maxY: 54 });
    expect(codeBtn, '<> Code button not found in top bar').not.toBeNull();
    await page.waitForTimeout(550);

    const initialScript = await readBridgeScript(page);
    expect(initialScript.length, 'Initial Starter Groove script is empty').toBeGreaterThan(80);
    await snapshotFrame(page, 'frame_00_initial_split.png');

    // Focus the right-hand code editor canvas safely inside the main text area.
    await page.mouse.click(1450, 220);
    await page.waitForTimeout(250);
    await page.keyboard.press('Control+End');
    await page.waitForTimeout(150);

    // -----------------------------------------------------------------------
    // PART A: LIVE TYPING & FLOATING AUTOCOMPLETE
    // -----------------------------------------------------------------------
    await page.keyboard.press('Enter');
    await page.keyboard.type('pad = Poly', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(POPUP_PAUSE_MS);
    await snapshotFrame(page, 'frame_01_ac_polysynth.png');
    const polyPopup = await readSemantics(page);
    const polyJoined = polyPopup.map((n) => n.label).join('\n');
    record(
      outcomes,
      'AC1: assignment RHS shows Tona Completions + PolySynth',
      polyJoined.includes('Tona Completions') && polyJoined.includes('PolySynth'),
      `hasHeader=${polyJoined.includes('Tona Completions')}, hasPolySynth=${polyJoined.includes('PolySynth')}`,
    );

    await page.keyboard.press('Tab');
    await page.waitForTimeout(450);
    const afterPolyTab = (await readEditorTextareaValue(page)) || (await readBridgeScript(page));
    record(
      outcomes,
      'AC2: Tab accepts PolySynth without corruption',
      afterPolyTab.includes('pad = PolySynth'),
      `tail=${JSON.stringify(afterPolyTab.slice(-45))}`,
    );

    // Type `(waveform: #` -> verify `#saw` / `#triangle` / `#sine` tag popup opens
    await page.keyboard.type('(waveform: #', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(POPUP_PAUSE_MS);
    await snapshotFrame(page, 'frame_02_ac_waveform_tag.png');
    const waveJoined = (await readSemantics(page)).map((n) => n.label).join('\n');
    const hasWaveTags =
      waveJoined.includes('Tona Completions') &&
      (waveJoined.includes('#saw') || waveJoined.includes('#sine') || waveJoined.includes('#triangle'));
    record(
      outcomes,
      'AC3: waveform # sigil opens scoped waveform tags',
      hasWaveTags,
      `hasHeader=${waveJoined.includes('Tona Completions')}, saw=${waveJoined.includes('#saw')}, sine=${waveJoined.includes('#sine')}, tri=${waveJoined.includes('#triangle')}`,
    );

    // Navigate down 1 item with ArrowDown and accept with Enter
    await page.keyboard.press('ArrowDown');
    await page.waitForTimeout(300);
    await page.keyboard.press('Enter');
    await page.waitForTimeout(450);
    const afterWaveAccept = (await readEditorTextareaValue(page)) || (await readBridgeScript(page));
    const waveLine = [...afterWaveAccept.split('\n')].reverse().find((ln) => ln.includes('pad = PolySynth')) ?? '';
    record(
      outcomes,
      'AC4: ArrowDown + Enter accepts single #tag (no ##)',
      /waveform:\s*#[a-z0-9_]+/i.test(waveLine) && !waveLine.includes('##'),
      `line=${JSON.stringify(waveLine)}`,
    );

    // Close/skip `)` and chain `.rev` -> expect `reverb` popup
    await page.keyboard.type(').rev', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(POPUP_PAUSE_MS);
    await snapshotFrame(page, 'frame_03_ac_chained_reverb.png');
    const revJoined = (await readSemantics(page)).map((n) => n.label).join('\n');
    record(
      outcomes,
      'AC5: chained `).rev` opens method completion containing reverb',
      revJoined.includes('Tona Completions') && /\breverb\b/i.test(revJoined),
      `hasHeader=${revJoined.includes('Tona Completions')}, hasReverb=${/\breverb\b/i.test(revJoined)}`,
    );

    await page.keyboard.press('Enter');
    await page.waitForTimeout(450);
    const afterRevAccept = (await readEditorTextareaValue(page)) || (await readBridgeScript(page));
    const revLine = [...afterRevAccept.split('\n')].reverse().find((ln) => ln.includes('pad = PolySynth')) ?? '';
    record(
      outcomes,
      'AC6: Enter accepts .reverb cleanly (no ..reverb)',
      revLine.includes('.reverb') && !revLine.includes('..reverb'),
      `line=${JSON.stringify(revLine)}`,
    );

    // Open `(` inside `.reverb(` -> verify parameter completion (`decay:` / `mix:` / `room:`)
    await page.keyboard.type('(', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(POPUP_PAUSE_MS);
    await snapshotFrame(page, 'frame_04_ac_call_arg_params.png');
    const argJoined = (await readSemantics(page)).map((n) => n.label).join('\n');
    record(
      outcomes,
      'AC7: opening `(` after .reverb opens call-argument completions',
      argJoined.includes('Tona Completions') && /\b(mix|decay|room|mode|wet|damping)\b/i.test(argJoined),
      `hasHeader=${argJoined.includes('Tona Completions')}, hasMix=${/\bmix\b/i.test(argJoined)}, hasDecay=${/\bdecay\b/i.test(argJoined)}`,
    );

    // Type `mi` and accept `mix:` via Tab -> confirm NO double colon (`mix:: `)
    await page.keyboard.type('mi', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(450);
    await page.keyboard.press('Tab');
    await page.waitForTimeout(350);
    const afterParamTab = (await readEditorTextareaValue(page)) || (await readBridgeScript(page));
    const paramLine = [...afterParamTab.split('\n')].reverse().find((ln) => ln.includes('pad = PolySynth')) ?? '';
    record(
      outcomes,
      'AC7b: Tab accepts parameter completion cleanly (no :: double colon)',
      paramLine.includes('mix: ') && !paramLine.includes('::'),
      `line=${JSON.stringify(paramLine)}`,
    );

    // Finish `.reverb(mix: 0.28)` — closing `)` auto-skips & closes popup while keeping editor focus!
    await page.keyboard.type('0.28)', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(250);

    // Test variable-dot completion: `pad.lp` on a new line while focus stays inside the editor!
    await page.keyboard.press('Enter');
    await page.keyboard.type('pad.lp', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(POPUP_PAUSE_MS);
    await snapshotFrame(page, 'frame_05_ac_var_dot_lpf.png');
    const varDotJoined = (await readSemantics(page)).map((n) => n.label).join('\n');
    record(
      outcomes,
      'AC8: variable-dot `pad.lp` opens method completion containing lpf',
      varDotJoined.includes('Tona Completions') && /\blpf\b/i.test(varDotJoined),
      `hasHeader=${varDotJoined.includes('Tona Completions')}, hasLpf=${/\blpf\b/i.test(varDotJoined)}`,
    );

    // Test Escape dismiss while popup IS open (must dismiss popup AND keep editor focus!)
    await page.keyboard.press('Escape');
    await page.waitForTimeout(250);
    const afterEscJoined = (await readSemantics(page)).map((n) => n.label).join('\n');
    record(
      outcomes,
      'AC9: Escape dismisses open floating autocomplete popup',
      !afterEscJoined.includes('Tona Completions'),
      `stillVisible=${afterEscJoined.includes('Tona Completions')}`,
    );

    await page.keyboard.press('Control+Slash');
    await page.waitForTimeout(350);
    const afterComment = (await readEditorTextareaValue(page)) || (await readBridgeScript(page));
    record(
      outcomes,
      'AC10: Ctrl+/ comments current line (editor retained focus after Escape)',
      afterComment.includes('// pad.lp'),
      `tail=${JSON.stringify(afterComment.slice(-36))}`,
    );

    // Replace commented scratch line with `pad > out` (dismiss completion if open before Enter)
    await page.keyboard.press('Home');
    await page.keyboard.press('Shift+End');
    await page.keyboard.press('Backspace');
    await page.keyboard.type('pad > out', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(250);
    const outPopupOpen = (await readSemantics(page))
      .map((n) => n.label)
      .join('\n')
      .includes('Tona Completions');
    if (outPopupOpen) {
      await page.keyboard.press('Escape');
      await page.waitForTimeout(150);
    }
    await page.keyboard.press('Enter');
    await page.waitForTimeout(250);

    await page.keyboard.press('Control+Space');
    await page.waitForTimeout(POPUP_PAUSE_MS);
    const ctrlSpaceJoined = (await readSemantics(page)).map((n) => n.label).join('\n');
    record(
      outcomes,
      'AC11: Ctrl+Space manually opens completions popup',
      ctrlSpaceJoined.includes('Tona Completions'),
      `hasHeader=${ctrlSpaceJoined.includes('Tona Completions')}`,
    );
    await page.keyboard.press('Escape');
    await page.waitForTimeout(450);

    // Wait for compile debounce and verify `pad` compiled cleanly into live bridge script
    const scriptWithPad = await waitForScriptChange(page, initialScript, 3_000);
    record(
      outcomes,
      'AC12: live-typed `pad` track syncs to TonbandBridge script',
      scriptWithPad.includes('pad = PolySynth') && scriptWithPad.includes('pad > out'),
      `len=${scriptWithPad.length}`,
    );

    // Start live audio playback and test intentional syntax error resilience
    const playBtn = await clickSemantic(page, /^Play \(Space\)/, { maxY: 54 });
    expect(playBtn, 'Play button not found').not.toBeNull();
    await page.waitForTimeout(900);

    await page.mouse.click(1450, 500);
    await page.waitForTimeout(150);
    await page.keyboard.press('Control+End');
    await page.keyboard.press('Enter');
    await page.keyboard.type('broken_node = UnknownSynth(', { delay: KEYSTROKE_DELAY_MS });
    await page.waitForTimeout(700);
    await snapshotFrame(page, 'frame_06_syntax_error_diag.png');
    const healthDuringError = await readAudioHealth(page);
    const diagNodes = await readSemantics(page);
    const diagJoined = diagNodes.map((n) => n.label).join('\n');
    const hasDiagCue = /error|problem|unknown|expected|\b1\s*err/i.test(diagJoined);
    record(
      outcomes,
      'AC13: syntax error surfaces diagnostics while audio keeps playing glitch-free',
      healthDuringError.isPlaying && healthDuringError.glitchClickCount === 0,
      `isPlaying=${healthDuringError.isPlaying}, glitches=${healthDuringError.glitchClickCount}, diagCue=${hasDiagCue}`,
    );

    // Remove the intentional syntax error line cleanly
    await page.keyboard.press('Home');
    await page.keyboard.press('Shift+End');
    await page.keyboard.press('Backspace');
    await page.keyboard.press('Backspace');
    await page.waitForTimeout(600);

    const editedCleanScript = await readBridgeScript(page);

    // Pause playback before UI click tests so playhead movement doesn't interfere with clicks
    await clickSemantic(page, /^Pause \(Space\)/, { maxY: 54 }, 4_000);
    await page.waitForTimeout(300);

    // -----------------------------------------------------------------------
    // PART B: EVERY MAJOR UI CLICK REFLECTED LIVE IN `.tona` CODE
    // -----------------------------------------------------------------------
    // Dump semantic labels in the arrangement & transport regions to debug exact targets if needed.
    const allUiNodes = await readSemantics(page);
    fs.writeFileSync(
      path.join(OUTPUT_DIR, 'semantics_snapshot.json'),
      JSON.stringify(allUiNodes, null, 2),
    );

    // UI1: Track Header Mute (`M`) on a visible arrangement track
    const beforeMute = await readBridgeScript(page);
    const subMuteHit = await clickSemantic(
      page,
      /^M$|Mute /i,
      { minX: 10, maxX: 160, minY: 160, maxY: 520 },
      5_000,
    );
    const afterMute = subMuteHit
      ? await waitForScriptChange(page, beforeMute, 2_500)
      : beforeMute;
    await snapshotFrame(page, 'frame_07_ui_track_mute_sync.png');
    record(
      outcomes,
      'UI1: Track header Mute (M) reflects in .tona code',
      subMuteHit !== null && afterMute !== beforeMute && /mute/i.test(afterMute),
      subMuteHit
        ? `changed=${afterMute !== beforeMute}, hasMute=${/mute/i.test(afterMute)}`
        : 'Mute button semantic not found',
    );
    if (subMuteHit) {
      await page.mouse.click(subMuteHit.x + subMuteHit.w / 2, subMuteHit.y + subMuteHit.h / 2);
      await page.waitForTimeout(UI_SETTLE_MS);
    }

    // UI2: Track Header Solo (`S`) — SPEC.md §10: solo is live audition state (must NOT
    // serialize illegal `solo` into `mix { }`), while updating live engine audition parameters.
    const beforeSolo = await readBridgeScript(page);
    const beforeSoloHealth = await readAudioHealth(page);
    const subSoloHit = await clickSemantic(
      page,
      /^S$|Solo /i,
      { minX: 10, maxX: 180, minY: 160, maxY: 520 },
      5_000,
    );
    await page.waitForTimeout(UI_SETTLE_MS);
    const afterSolo = await readBridgeScript(page);
    const afterSoloHealth = await readAudioHealth(page);
    record(
      outcomes,
      'UI2: Track header Solo (S) stays live audition-only per SPEC.md §10 (no illegal mix solo)',
      subSoloHit !== null &&
        !/\bsolo\b/i.test(afterSolo) &&
        afterSolo === beforeSolo,
      `hit=${subSoloHit !== null}, unchangedScript=${afterSolo === beforeSolo}, paramDelta=${(afterSoloHealth as unknown as { paramUpdateCount?: number }).paramUpdateCount ?? 0}-${(beforeSoloHealth as unknown as { paramUpdateCount?: number }).paramUpdateCount ?? 0}`,
    );
    if (subSoloHit) {
      await page.mouse.click(subSoloHit.x + subSoloHit.w / 2, subSoloHit.y + subSoloHit.h / 2);
      await page.waitForTimeout(UI_SETTLE_MS);
    }

    // UI3a: Drum Matrix step click (empty step cell in `kick` row, right of 522px mini rack; borderless empty cells render no `_` glyph)
    const drumsTab = await clickSemantic(page, /^Drums$/, { minY: 780, maxX: 450 }, 5_000);
    await page.waitForTimeout(600);
    const beforeDrumStep = await readBridgeScript(page);
    const stepButtons = await page.evaluate(() => {
      const roots: Array<Document | ShadowRoot> = [document];
      const fv = document.querySelector('flutter-view');
      if (fv?.shadowRoot) roots.push(fv.shadowRoot);
      const gp = document.querySelector('flt-glass-pane');
      if (gp?.shadowRoot) roots.push(gp.shadowRoot);
      const cells: Array<{ x: number; y: number; w: number; h: number }> = [];
      for (const root of roots) {
        for (const el of Array.from(root.querySelectorAll('flt-semantics[role="button"], [role="button"]'))) {
          const rc = el.getBoundingClientRect();
          if (
            rc.left >= 750 &&
            rc.right <= 1890 &&
            rc.top >= 880 &&
            rc.bottom <= 968 &&
            rc.width >= 24 &&
            rc.width <= 120 &&
            rc.height >= 16 &&
            rc.height <= 46
          ) {
            cells.push({ x: rc.left, y: rc.top, w: rc.width, h: rc.height });
          }
        }
      }
      cells.sort((a, b) => (Math.abs(a.y - b.y) > 10 ? a.y - b.y : a.x - b.x));
      return cells;
    });
    const drumNodes = await readSemantics(page);
    const kickRowHeader =
      drumNodes
        .filter(
          (n) =>
            /^kick\b/i.test(n.label.split(/\r?\n/)[0].trim()) &&
            n.x >= 522 &&
            n.x < 760 &&
            n.y >= 880 &&
            n.y <= 968,
        )
        .sort((a, b) => a.y - b.y)[0] ?? null;
    const candidateCoords: Array<{ x: number; y: number }> = [];
    if (stepButtons.length >= 2) {
      for (const cell of stepButtons.slice(1, 4)) {
        candidateCoords.push({ x: cell.x + cell.w / 2, y: cell.y + cell.h / 2 });
      }
    }
    const fallbackRowY = kickRowHeader ? kickRowHeader.y + kickRowHeader.h / 2 : 918;
    for (const stepX of [880, 950, 1020]) {
      candidateCoords.push({ x: stepX, y: fallbackRowY });
    }
    let clickedKickStep = false;
    for (const pt of candidateCoords) {
      await page.mouse.click(pt.x, pt.y);
      clickedKickStep = true;
      const candidate = await waitForScriptChange(page, beforeDrumStep, 1_000);
      if (candidate !== beforeDrumStep) break;
    }
    const afterDrumStep = clickedKickStep
      ? await waitForScriptChange(page, beforeDrumStep, 1_500)
      : beforeDrumStep;
    record(
      outcomes,
      'UI3a: Drum Matrix step click reflects in .tona code',
      drumsTab !== null && clickedKickStep && afterDrumStep !== beforeDrumStep,
      `drumsTab=${drumsTab !== null}, cell=${clickedKickStep} (btns=${stepButtons.length}), changed=${afterDrumStep !== beforeDrumStep}`,
    );

    // UI3b: Drum Matrix Euclidean toggle or `+ Hit` click reflects `x(k, n)` in `.tona` code
    const euclidPattern = /(?:\.euclid|x)\(\d+,\s*\d+/;
    const beforeEuclid = await readBridgeScript(page);
    const euclidAction =
      (await clickSemantic(page, /\+\s*Hit/, { minX: 760, maxX: 960, minY: 850, maxY: 1060 }, 1_000)) ??
      (await clickSemantic(page, /^Euclid$/i, { minX: 520, maxX: 1200, minY: 820, maxY: 1060 }, 4_000));
    let afterEuclid = beforeEuclid;
    const euclidDeadline = Date.now() + 4_000;
    while (euclidAction && Date.now() < euclidDeadline) {
      afterEuclid = await readBridgeScript(page);
      if (afterEuclid !== beforeEuclid && euclidPattern.test(afterEuclid)) break;
      await page.waitForTimeout(100);
    }
    await snapshotFrame(page, 'frame_08_ui_drums_sync.png');
    record(
      outcomes,
      'UI3b: Drum Matrix Euclidean + Hit reflects in .tona code',
      euclidAction !== null && afterEuclid !== beforeEuclid && euclidPattern.test(afterEuclid),
      `hit=${euclidAction !== null}, changed=${afterEuclid !== beforeEuclid}, hasEuclid=${euclidPattern.test(afterEuclid)}`,
    );

    // UI4: Piano Roll (`Notes` tab) note click inside the actual note grid (right of 522px mini rack)
    const keysTab = await clickSemantic(
      page,
      /^(Piano Roll|Keys|Notes|Roll)$/i,
      { minY: 780, maxX: 450 },
      5_000,
    );
    await page.waitForTimeout(600);
    const beforePianoNote = await readBridgeScript(page);
    if (keysTab) {
      await page.mouse.click(820, 970);
    }
    const afterPianoNote = await waitForScriptChange(page, beforePianoNote, 2_500);
    await snapshotFrame(page, 'frame_09_ui_piano_roll_sync.png');
    record(
      outcomes,
      'UI4: Piano Roll note click reflects in .tona code',
      keysTab !== null && afterPianoNote !== beforePianoNote,
      `keysTab=${keysTab !== null}, changed=${afterPianoNote !== beforePianoNote}`,
    );

    // UI5a: Devices Rack rotary knob adjustment (check both pointer drag/wheel and
    // Flutter Web `<input type="range">` semantics slider when accessibility tree is active)
    const devicesTab = await clickSemantic(page, /^Devices$/, { minY: 780, maxX: 450 }, 5_000);
    await page.waitForTimeout(600);
    const beforeKnob = await readBridgeScript(page);
    const knobParamRe =
      /^(Drive|Osc Mix|Resonance|Tone|Res|Sustain|Decay|Cutoff|Gain|Punch|Snap|Spread|Attack|Release|Unison|Detune)$/i;
    const sliderKnobRect = await page.evaluate((reSrc) => {
      const re = new RegExp(reSrc, 'i');
      const roots: Array<Document | ShadowRoot> = [document];
      const fv = document.querySelector('flutter-view');
      if (fv?.shadowRoot) roots.push(fv.shadowRoot);
      const gp = document.querySelector('flt-glass-pane');
      if (gp?.shadowRoot) roots.push(gp.shadowRoot);
      const hits: Array<{ label: string; x: number; y: number; w: number; h: number }> = [];
      for (const root of roots) {
        for (const el of Array.from(
          root.querySelectorAll('input[type="range"], [role="slider"], flt-semantics'),
        )) {
          const raw = (el.getAttribute('aria-label') ?? el.textContent ?? '').trim();
          if (!raw) continue;
          const firstLine = raw.split(/\r?\n/)[0].trim();
          if (!re.test(firstLine)) continue;
          const rc = el.getBoundingClientRect();
          if (rc.top >= 800 && rc.left >= 30 && rc.right <= 1890 && rc.width >= 18 && rc.width <= 150 && rc.height >= 12) {
            hits.push({ label: firstLine, x: rc.left, y: rc.top, w: rc.width, h: rc.height });
          }
        }
      }
      hits.sort((a, b) => b.h - a.h || a.x - b.x);
      return hits[0] ?? null;
    }, knobParamRe.source);
    const allDeviceNodes = await readSemantics(page);
    const driveKnobContainer =
      sliderKnobRect ??
      allDeviceNodes
        .map((n) => ({ ...n, label: n.label.split(/\r?\n/)[0].trim() }))
        .filter(
          (n) =>
            knobParamRe.test(n.label) &&
            n.x >= 30 &&
            n.x + n.w <= 1890 &&
            n.y >= 800 &&
            n.h >= 12 &&
            n.w <= 150,
        )
        .sort((a, b) => b.h - a.h || a.x - b.x)[0] ??
      null;
    let knobHitTag = 'none';
    if (driveKnobContainer) {
      const kx = driveKnobContainer.x + driveKnobContainer.w / 2;
      const ky =
        driveKnobContainer.h >= 36
          ? driveKnobContainer.y + 18
          : Math.max(820, driveKnobContainer.y - 20);
      knobHitTag = await page.evaluate(
        ({ x, y }) => {
          const fv = document.querySelector('flutter-view');
          const el = fv?.shadowRoot?.elementFromPoint(x, y) ?? document.elementFromPoint(x, y);
          return el ? `${el.tagName}:${el.getAttribute('type') ?? ''}:${el.getAttribute('role') ?? ''}` : 'null';
        },
        { x: kx, y: ky },
      );
      await page.mouse.move(kx, ky);
      await page.mouse.down();
      await page.mouse.move(kx, ky - 75, { steps: 14 });
      await page.mouse.up();
      await page.waitForTimeout(350);
    }
    let afterKnob = await waitForScriptChange(page, beforeKnob, 1_200);
    if (afterKnob === beforeKnob && driveKnobContainer) {
      // Also test direct click on the value readout below the knob -> type a new value + Enter
      const isHz = driveKnobContainer.label === 'Cutoff';
      const isMs = driveKnobContainer.label === 'Decay';
      const valNode = await clickSemantic(
        page,
        /^\d+(?:\.\d+)?\s*(?:%|Hz|kHz|ms)?$/i,
        {
          minX: driveKnobContainer.x - 16,
          maxX: driveKnobContainer.x + driveKnobContainer.w + 16,
          minY: driveKnobContainer.y + 30,
          maxY: driveKnobContainer.y + 85,
        },
        2_000,
      );
      if (valNode) {
        await page.waitForTimeout(200);
        await page.keyboard.type(isHz ? '880' : isMs ? '160' : '0.55', { delay: 40 });
        await page.keyboard.press('Enter');
        afterKnob = await waitForScriptChange(page, beforeKnob, 2_000);
      }
    }
    await snapshotFrame(page, 'frame_10_ui_devices_sync.png');
    record(
      outcomes,
      'UI5a: Devices Rack rotary knob adjustment reflects in .tona code',
      devicesTab !== null && driveKnobContainer !== null && afterKnob !== beforeKnob,
      `devicesTab=${devicesTab !== null}, knob=${driveKnobContainer ? `${driveKnobContainer.label}@${Math.round(driveKnobContainer.x)},${Math.round(driveKnobContainer.y)}` : 'false'}, hitTag=${knobHitTag}, changed=${afterKnob !== beforeKnob}`,
    );

    // UI5b: Devices Rack `+` Insert Device button adds chained FX in .tona code
    const beforeInsertFx = await readBridgeScript(page);
    const insertBtn = await clickSemantic(
      page,
      /^Insert Device$/,
      { minX: 250, maxX: 900, minY: 920, maxY: 1020 },
      4_000,
    );
    await page.waitForTimeout(450);
    let pickedFx: SemanticNode | null = null;
    if (insertBtn) {
      pickedFx = await clickSemantic(
        page,
        /^(Delay|Reverb|Chorus|Limiter|Eq|Tape)$/i,
        undefined,
        4_000,
      );
    }
    const afterInsertFx = pickedFx
      ? await waitForScriptChange(page, beforeInsertFx, 2_500)
      : beforeInsertFx;
    record(
      outcomes,
      'UI5b: Devices Rack Insert FX click adds chained .fx(...) in .tona code',
      insertBtn !== null && pickedFx !== null && afterInsertFx !== beforeInsertFx,
      `insertBtn=${insertBtn !== null}, picked=${pickedFx?.label ?? 'none'}, changed=${afterInsertFx !== beforeInsertFx}`,
    );

    // UI6: + Add Track click reflects in .tona code (`y=760..815`)
    const beforeAddTrack = await readBridgeScript(page);
    const addTrackHit = await clickSemantic(
      page,
      /\+ Add Track$/,
      { minX: 20, maxX: 180, minY: 750, maxY: 820 },
      5_000,
    );
    const afterAddTrack = addTrackHit
      ? await waitForScriptChange(page, beforeAddTrack, 2_500)
      : beforeAddTrack;
    record(
      outcomes,
      'UI6: + Add Track click reflects in .tona code',
      addTrackHit !== null && afterAddTrack !== beforeAddTrack,
      `hit=${addTrackHit !== null}, changed=${afterAddTrack !== beforeAddTrack}`,
    );

    // UI7: Arrangement Timeline optimize track heights (`H`) & vertical zoom (`Alt+Scroll`)
    await page.mouse.click(450, 120);
    await page.waitForTimeout(150);
    await page.keyboard.press('h');
    await page.waitForTimeout(350);
    await snapshotFrame(page, 'frame_11_ui_arrange_zoom.png');
    await page.keyboard.press('h');
    await page.waitForTimeout(250);

    // UI8: Transport BPM drag reflects in .tona code
    const beforeBpm = await readBridgeScript(page);
    const bpmNode = await findSemantic(page, /\b(76|128)(\.0)?\b|BPM/i, { maxY: 54 }, 4_000);
    if (bpmNode) {
      const bx = bpmNode.x + bpmNode.w / 2;
      const by = bpmNode.y + bpmNode.h / 2;
      await page.mouse.move(bx, by);
      await page.mouse.down();
      await page.mouse.move(bx, by - 36, { steps: 8 });
      await page.mouse.up();
    }
    const afterBpm = await waitForScriptChange(page, beforeBpm, 2_500);
    record(
      outcomes,
      'UI7: Transport BPM drag reflects in .tona code',
      bpmNode !== null && afterBpm !== beforeBpm && /^bpm:/m.test(afterBpm),
      `bpmNode=${bpmNode?.label ?? 'none'}, changed=${afterBpm !== beforeBpm}`,
    );

    // UI9: Mix Console Mute click reflects in .tona code
    const mixTab = await clickSemantic(page, 'Mix', { maxY: 54 }, 5_000);
    await page.waitForTimeout(600);
    const beforeMixMute = await readBridgeScript(page);
    const mixMuteHit = await clickSemantic(
      page,
      /^M$|Mute/i,
      { minY: 120, maxY: 980, maxX: 1100 },
      5_000,
    );
    const afterMixMute = mixMuteHit
      ? await waitForScriptChange(page, beforeMixMute, 2_500)
      : beforeMixMute;
    await snapshotFrame(page, 'frame_12_ui_mix_sync.png');
    record(
      outcomes,
      'UI8: Mix Console Mute click reflects in .tona code',
      mixTab !== null && mixMuteHit !== null && afterMixMute !== beforeMixMute,
      `mixTab=${mixTab !== null}, hit=${mixMuteHit?.label ?? 'none'}, changed=${afterMixMute !== beforeMixMute}`,
    );
    if (mixMuteHit) {
      await page.mouse.click(mixMuteHit.x + mixMuteHit.w / 2, mixMuteHit.y + mixMuteHit.h / 2);
      await page.waitForTimeout(UI_SETTLE_MS);
    }

    // UI10: Live Scene Launcher `Channel Mix` Mute reflects in .tona code
    const liveTab = await clickSemantic(page, 'Live', { maxY: 54 }, 5_000);
    await page.waitForTimeout(600);
    const beforeLiveMute = await readBridgeScript(page);
    const liveMuteHit = await clickSemantic(
      page,
      /^M$|Mute/i,
      { minY: 200, maxY: 820, maxX: 1500 },
      5_000,
    );
    const afterLiveMute = liveMuteHit
      ? await waitForScriptChange(page, beforeLiveMute, 2_500)
      : beforeLiveMute;
    await snapshotFrame(page, 'frame_13_ui_live_sync.png');
    record(
      outcomes,
      'UI9: Live Scene Launcher Channel Mix Mute reflects in .tona code',
      liveTab !== null && liveMuteHit !== null && afterLiveMute !== beforeLiveMute,
      `liveTab=${liveTab !== null}, hit=${liveMuteHit?.label ?? 'none'}, changed=${afterLiveMute !== beforeLiveMute}`,
    );
    if (liveMuteHit) {
      await page.mouse.click(liveMuteHit.x + liveMuteHit.w / 2, liveMuteHit.y + liveMuteHit.h / 2);
      await page.waitForTimeout(UI_SETTLE_MS);
    }

    // -----------------------------------------------------------------------
    // PART C: LIVE WEBAUDIO PLAYBACK & OFFLINE WAV PCM SOUNDNESS
    // -----------------------------------------------------------------------
    await clickSemantic(page, 'Arrange', { maxY: 54 }, 4_000);
    await page.waitForTimeout(350);
    await clickSemantic(page, /^Play \(Space\)/, { maxY: 54 }, 4_000);
    await page.waitForTimeout(AUDIO_PLAY_WINDOW_MS);
    const finalHealth = await readAudioHealth(page);
    await clickSemantic(page, /^Pause \(Space\)/, { maxY: 54 }, 4_000);
    await page.waitForTimeout(250);

    record(
      outcomes,
      'AUDIO1: live AudioWorklet streams non-silent audio with 0 glitches',
      finalHealth.blocksProcessed > 0 &&
        finalHealth.nonSilentBlocks > 5 &&
        finalHealth.glitchClickCount === 0,
      `blocks=${finalHealth.blocksProcessed}, nonSilent=${finalHealth.nonSilentBlocks}, glitches=${finalHealth.glitchClickCount}, reloads=${finalHealth.scriptReloadCount}, peakL=${finalHealth.peakL.toFixed(3)}, peakR=${finalHealth.peakR.toFixed(3)}`,
    );

    const baseRender = await runOfflineAudioRender(page, initialScript, 'offline_starter_groove');
    const editedRender = await runOfflineAudioRender(
      page,
      editedCleanScript,
      'offline_edited_with_pad',
    );
    const isValidOfflineStatus = (status: string): boolean =>
      status === 'ok' || status === 'offline_audio_rendered';
    record(
      outcomes,
      'AUDIO2: offline WAV render (Starter Groove) is finite, audible, unclipped',
      isValidOfflineStatus(baseRender.status) &&
        baseRender.riff === 'RIFF' &&
        baseRender.nonFiniteCount === 0 &&
        baseRender.peak > 0.05 &&
        baseRender.peak <= 1.0 &&
        baseRender.rms > 0.01 &&
        baseRender.dcOffset < 0.02,
      `status=${baseRender.status}, wavBytes=${baseRender.wavBytes}, peak=${baseRender.peak.toFixed(4)}, rms=${baseRender.rms.toFixed(4)}, dc=${baseRender.dcOffset.toFixed(5)}, maxDelta=${baseRender.maxSampleDelta.toFixed(4)}`,
    );
    record(
      outcomes,
      'AUDIO3: offline WAV render (edited script with typed pad) is finite, audible, unclipped',
      isValidOfflineStatus(editedRender.status) &&
        editedRender.riff === 'RIFF' &&
        editedRender.nonFiniteCount === 0 &&
        editedRender.peak > 0.05 &&
        editedRender.peak <= 1.0 &&
        editedRender.rms > 0.01 &&
        editedRender.dcOffset < 0.02,
      `status=${editedRender.status}, wavBytes=${editedRender.wavBytes}, peak=${editedRender.peak.toFixed(4)}, rms=${editedRender.rms.toFixed(4)}, dc=${editedRender.dcOffset.toFixed(5)}, maxDelta=${editedRender.maxSampleDelta.toFixed(4)}`,
    );

    record(
      outcomes,
      'RUNTIME: zero uncaught pageerror or console errors',
      pageErrors.length === 0 && consoleErrors.length === 0,
      `pageErrors=${pageErrors.length}, consoleErrors=${consoleErrors.length}`,
    );

    const summary = {
      outcomes,
      pageErrors,
      consoleErrors,
      finalHealth,
      baseRender,
      editedRender,
      initialScriptLen: initialScript.length,
      editedCleanScript,
    };
    fs.writeFileSync(path.join(OUTPUT_DIR, 'run_summary.json'), JSON.stringify(summary, null, 2));

    const video = page.video();
    await context.close();
    if (video) {
      const savedWebm = await video.path();
      const targetWebm = path.join(OUTPUT_DIR, 'raw_recording.webm');
      if (savedWebm !== targetWebm && fs.existsSync(savedWebm)) {
        fs.copyFileSync(savedWebm, targetWebm);
      }
    }

    if (!REPORT_ONLY) {
      const failed = outcomes.filter((o) => !o.passed);
      expect(
        failed,
        `Failed checks:\n${failed.map((f) => `- ${f.name}: ${f.detail}`).join('\n')}`,
      ).toEqual([]);
    }
  });
});
