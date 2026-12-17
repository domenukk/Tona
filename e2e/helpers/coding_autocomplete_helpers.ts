import { expect, type Page } from '@playwright/test';
import * as fs from 'fs';
import * as path from 'path';

export interface SemanticNode {
  readonly label: string;
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

export interface AudioHealthStats {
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

export interface OfflineRenderAnalysis {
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

export interface TonbandBridgeApi {
  readonly getLoopState: () => string;
  readonly getLastLoadedScript: () => string;
  readonly getAudioHealthStats: () => AudioHealthStats;
  readonly setPlaying: (playing: boolean, bpm: number) => void;
}

export interface WasmBindgenApi {
  (wasmUrl: string): Promise<unknown>;
  readonly tona_studio_wasm_init?: () => void;
  readonly tona_studio_wasm_execute_bridge_command_json?: (
    reqJson: string,
    projectId: string,
  ) => string;
}

export interface StudioWindow extends Window {
  readonly TonbandBridge?: TonbandBridgeApi;
  readonly wasm_bindgen?: WasmBindgenApi;
}

export interface SemanticBounds {
  readonly minX?: number;
  readonly maxX?: number;
  readonly minY?: number;
  readonly maxY?: number;
}

export interface CheckOutcome {
  readonly name: string;
  readonly passed: boolean;
  readonly detail: string;
}

export const STARTER_GROOVE_FIXTURE = `bpm: 128
root: C3
scale: #minor

macro filter = 0.65 { lead.cutoff: 3khz..14khz }
macro space  = 0.5 { lead.chorus.mix: 0.2..0.5 }
macro drive  = 0.45 { lead.drive: 0.1..0.4 }
macro pump   = 0.6 { kick.punch: 0.4..0.7 }

kick  = Drum(#kick, punch: 0.56, gain: 0.72)
snare = Drum(#snare, snap: 0.4, gain: 0.52)
hat = Drum(
    #hat_closed,
    brightness: 8.6khz,
    decay: 80ms,
    tone: 0.7,
    spread: 0.85,
    gain: 0.7,
)
clap = Drum(#clap, gain: 0.6).reverb(mode: #plate, mix: 0.32)
sub = PolySynth(
    waveform: #sine,
    cutoff: 145hz,
    drive: 0.2,
    gain: 0.48,
)
    .compress(sidechain: kick, ratio: 5, thresh: -18db)
lead = PolySynth(
    waveform: #supersaw,
    waveform_secondary: #pulse,
    osc_mix: 0.4,
    fm_amount: 0.34,
    unison: 0.9,
    detune: 0.13,
    cutoff: 12.5khz,
    drive: 0.22,
    gain: 0.78,
)
    .chorus(mode: #ensemble, mix: 0.44)
    .width(1.36)

#intro 4bars {
    kick [X _ _ _  x _ _ _  X _ _ _  x _ _ _]
    hat  [_ _ x _  _ _ X _  _ _ x _  _ _ x*2 _]
    clap [x(3, 8)]
    sub  [C2@0.9 _ C2@0.7 _  Eb2 _ G2@0.7 _]
    lead [C4@0.9 Eb4@0.7 G4 Bb4  G4 Eb4@0.7 C4 G3@0.6]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ x*2 x*4]
    hat   [x o X o  x o x*2 _  x o X o  x o x*2 _]
    clap  [x(3, 8)]
    sub   [C2@0.95 C2@0.7 Eb2 C2  F2@0.9 F2 G2 Bb1@0.7]
    lead  [C5@0.9 Bb4@0.7 G4 Eb4  F4@0.9 G4 Eb4 C4@0.7]
}

song {
    #intro
    #drop
}
`;

export const BOOT_TIMEOUT_MS = 45_000;
const OFFLINE_RENDER_DURATION_SEC = 1.5;
const OFFLINE_SAMPLE_RATE = 44_100;
const OFFLINE_BIT_DEPTH = 16;

export function resolveServerBinary(targetDir: string): string {
  const debugBin = path.join(targetDir, 'debug', 'tona-server');
  if (fs.existsSync(debugBin)) return debugBin;
  const releaseBin = path.join(targetDir, 'release', 'tona-server');
  if (fs.existsSync(releaseBin)) return releaseBin;
  throw new Error(`tona-server binary not found in ${targetDir}/{debug,release}`);
}

export async function waitForHealth(url: string, timeoutMs: number): Promise<void> {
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

export async function enableFlutterSemantics(page: Page): Promise<void> {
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

export async function readSemantics(page: Page): Promise<SemanticNode[]> {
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

export async function findSemantic(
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

export async function clickSemantic(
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

export async function readBridgeScript(page: Page): Promise<string> {
  return page.evaluate(() => {
    const win = window as unknown as StudioWindow;
    return win.TonbandBridge?.getLastLoadedScript() ?? '';
  });
}

export async function readEditorTextareaValue(page: Page): Promise<string> {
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

export async function waitForScriptChange(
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

export async function readAudioHealth(page: Page): Promise<AudioHealthStats> {
  return page.evaluate(() => {
    const win = window as unknown as StudioWindow;
    if (!win.TonbandBridge) {
      throw new Error('TonbandBridge is not initialized');
    }
    return win.TonbandBridge.getAudioHealthStats();
  });
}

export async function bootStudio(page: Page, baseUrl: string): Promise<void> {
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
      } catch (err) {
        console.debug('TonbandBridge.getLoopState pending:', err);
        return false;
      }
    });
    if (ready) break;
    await page.waitForTimeout(200);
  }
  await enableFlutterSemantics(page);
  const intro = await findSemantic(page, '#intro', undefined, 15_000);
  expect(intro, 'Studio failed to render #intro section flag').not.toBeNull();
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
      }),
  );
}

export async function runOfflineAudioRender(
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

export function record(
  outcomes: CheckOutcome[],
  name: string,
  passed: boolean,
  detail: string,
): void {
  outcomes.push({ name, passed, detail });
  console.info(`[${passed ? 'PASS' : 'FAIL'}] ${name}: ${detail}`);
}
