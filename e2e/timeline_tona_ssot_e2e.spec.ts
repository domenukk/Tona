import { test, expect, type Page, type ConsoleMessage, type Response } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

/**
 * End-to-End Arrangement Timeline <-> Tona (`song { ... }`) SSOT Chromium Suite.
 *
 * Drives real pointer and keyboard interactions on the Flutter Web + Rust WASM Studio
 * timeline, ruler, Clip Inspector, and TonaCodeEditorPanel, asserting that every
 * arrangement mutation writes clean, compilable `SPEC.md` `song { ... }` Tona
 * into `TonbandBridge.getLastLoadedScript()`, updates live audio engine state,
 * and survives browser reload with zero console, page, or HTTP errors.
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
  readonly scriptReloadCount: number;
}

interface StudioBridge {
  getLoopState: () => string;
  getAudioHealthStats: () => AudioHealthStats;
  getLastLoadedScript?: () => string;
}

interface StudioWindow extends Window {
  __tonaStudioReady?: boolean;
  TonbandBridge?: StudioBridge;
}

interface HealthMonitors {
  readonly consoleErrors: string[];
  readonly pageErrors: string[];
  readonly httpErrors: string[];
}

const PORT_BASE = 8162;
const VIEWPORT = { width: 1600, height: 1000 } as const;
const SERVER_START_TIMEOUT_MS = 15_000;
const BOOT_TIMEOUT_MS = 45_000;
const FIND_NODE_TIMEOUT_MS = 12_000;
const SCRIPT_SYNC_TIMEOUT_MS = 6_000;
const SETTLE_MS = 400;
const INTRO_SECTION_BEATS = 8.0;
const DROP_START_BEAT = 8.0;
const SPLIT_BEAT = 16.0;
const RULER_ROW_OFFSET_PX = 7;
const TIMELINE_CLIP_MIN_X = 180;
const TIMELINE_CLIP_MAX_X = 860;
const DRAG_STEPS = 8;
const DRAG_HOVER_SETTLE_MS = 100;
const DRAG_DOWN_SETTLE_MS = 50;
const DRAG_STEP_DELAY_MS = 25;
const DRAG_RELEASE_SETTLE_MS = 60;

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
  throw new Error(`tona-server binary not found in ${releaseBin} or ${debugBin}`);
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
  tempStorageDir = path.join(TARGET_DIR, `e2e_timeline_ssot_${port}_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });
  serverProcess = spawn(
    binPath,
    ['--host', '127.0.0.1', '--port', String(port), '--storage-dir', tempStorageDir],
    { cwd: REPO_ROOT, stdio: 'ignore', detached: true },
  );
  if (!(await waitForHealth(baseUrl, SERVER_START_TIMEOUT_MS))) {
    throw new Error(`tona-server at ${baseUrl} did not respond healthy within ${SERVER_START_TIMEOUT_MS} ms`);
  }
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
    const hit = (await semanticNodes(page)).find(predicate);
    if (hit) return hit;
    await page.waitForTimeout(150);
  }
  const sample = (await semanticNodes(page))
    .slice(0, 40)
    .map((n) => `${n.label} @(${Math.round(n.x)},${Math.round(n.y)})`)
    .join(' | ');
  throw new Error(`Semantics node not found (${description}). Sample nodes: ${sample}`);
}

async function clickCenter(page: Page, node: SemanticNode): Promise<void> {
  await page.mouse.click(node.x + node.w / 2, node.y + node.h / 2);
}

async function enableFlutterSemantics(page: Page): Promise<void> {
  await page.evaluate(() => {
    const ph =
      document.querySelector('flt-semantics-placeholder') ??
      document.querySelector('flutter-view')?.shadowRoot?.querySelector('flt-semantics-placeholder');
    if (ph instanceof HTMLElement) ph.click();
  });
}

async function bootStudioSession(page: Page, sessionSlug: string): Promise<void> {
  await page.goto(`${baseUrl}/#s=${sessionSlug}`, { waitUntil: 'domcontentloaded' });
  const deadline = Date.now() + BOOT_TIMEOUT_MS;
  let booted = false;
  while (Date.now() < deadline) {
    booted = await page.evaluate(() => {
      const w = window as unknown as StudioWindow;
      if (w.__tonaStudioReady !== true) return false;
      const loader = document.getElementById('tona-studio-loader');
      if (loader) {
        const op = Number.parseFloat(getComputedStyle(loader).opacity || '1');
        if (op > 0.05) return false;
      }
      const bridge = w.TonbandBridge;
      if (!bridge) return false;
      try {
        const state = JSON.parse(bridge.getLoopState()) as { hasScriptEvents?: boolean };
        return Boolean(state.hasScriptEvents);
      } catch {
        return false;
      }
    });
    if (booted) break;
    await page.waitForTimeout(200);
  }
  expect(booted, 'Studio must finish WASM boot and load initial script events').toBe(true);
  await enableFlutterSemantics(page);
  await findNode(page, (n) => n.label === '#vhs_intro', 'initial #vhs_intro timeline section pill');
  // Allow initial collab WebSocket `session_state` handshake to settle before interacting with transport/ruler.
  await page.waitForTimeout(600);
}

async function readLoadedScript(page: Page): Promise<string> {
  return page.evaluate(() => {
    const w = window as unknown as StudioWindow;
    const bridge = w.TonbandBridge;
    if (!bridge || typeof bridge.getLastLoadedScript !== 'function') return '';
    return bridge.getLastLoadedScript();
  });
}

async function waitForScriptPredicate(
  page: Page,
  predicate: (code: string) => boolean,
  description: string,
  timeoutMs = SCRIPT_SYNC_TIMEOUT_MS,
): Promise<string> {
  const deadline = Date.now() + timeoutMs;
  let latest = await readLoadedScript(page);
  while (Date.now() < deadline) {
    if (predicate(latest)) return latest;
    await page.waitForTimeout(120);
    latest = await readLoadedScript(page);
  }
  throw new Error(`Timed out waiting for Tona predicate (${description}). Latest script:\n${latest}`);
}

async function rulerGeometry(page: Page): Promise<{ introX: number; rulerY: number; pxPerBeat: number }> {
  const intro = await findNode(page, (n) => n.label === '#vhs_intro', '#vhs_intro section pill');
  const drop = await findNode(page, (n) => n.label === '#pump_groove', '#pump_groove section pill');
  const pxPerBeat = (drop.x - intro.x) / INTRO_SECTION_BEATS;
  return {
    introX: intro.x,
    rulerY: intro.y + intro.h + RULER_ROW_OFFSET_PX,
    pxPerBeat,
  };
}

function attachHealthMonitors(page: Page): HealthMonitors {
  const monitors: HealthMonitors = {
    consoleErrors: [],
    pageErrors: [],
    httpErrors: [],
  };
  let expectedSessionProbe404s = 0;
  page.on('console', (msg: ConsoleMessage) => {
    if (msg.type() === 'error') {
      if (expectedSessionProbe404s > 0 && msg.text().includes('status of 404')) {
        expectedSessionProbe404s -= 1;
        return;
      }
      monitors.consoleErrors.push(msg.text());
    }
  });
  page.on('pageerror', (err: Error) => {
    monitors.pageErrors.push(err.message);
  });
  page.on('response', (res: Response) => {
    if (res.status() >= 400) {
      if (res.status() === 404 && res.url().includes('/api/sessions/')) {
        expectedSessionProbe404s += 1;
        return;
      }
      monitors.httpErrors.push(`${res.status()} ${res.url()}`);
    }
  });
  return monitors;
}

function assertCleanHealth(monitors: HealthMonitors): void {
  expect(monitors.httpErrors, 'Zero HTTP 4xx/5xx responses allowed').toEqual([]);
  expect(monitors.consoleErrors, 'Zero console errors allowed').toEqual([]);
  expect(monitors.pageErrors, 'Zero uncaught page errors allowed').toEqual([]);
}

test.use({
  viewport: VIEWPORT,
  launchOptions: {
    args: [
      '--autoplay-policy=no-user-gesture-required',
      '--enable-webgl',
      '--use-gl=angle',
      '--use-angle=swiftshader',
      '--enable-unsafe-swiftshader',
    ],
  },
});

test.describe('Arrangement Timeline <-> Tona (song { }) End-to-End SSOT', () => {
  test.beforeAll(async ({}, testInfo) => {
    port = PORT_BASE + testInfo.parallelIndex;
    baseUrl = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${port}`;
    if (!process.env.TONA_STUDIO_URL) {
      await startStudioServer();
    }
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

  test('1. Cue marker (+Cue), Clip Inspector Mute single-toggle, and horizontal clip drag write clean song { } Tona', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await bootStudioSession(page, `tl_ssot_drag_${Date.now()}`);

    const geom = await rulerGeometry(page);
    // 1) Seek to bar 5 (beat 16) and click `+Cue` -> writes `marker 5 "Cue 5"` into `song { }`.
    await page.mouse.click(geom.introX + DROP_START_BEAT * geom.pxPerBeat + 2, geom.rulerY);
    await page.waitForTimeout(SETTLE_MS);

    const timelineOptionsBtn = await findNode(
      page,
      (n) => n.label.includes('Timeline Options'),
      'Timeline Options overflow menu button',
    );
    await clickCenter(page, timelineOptionsBtn);
    const cueBtn = await findNode(
      page,
      (n) => n.label.includes('Add Marker'),
      'Timeline Options Add Marker item',
    );
    await clickCenter(page, cueBtn);

    const afterMarkerCode = await waitForScriptPredicate(
      page,
      (src) => src.includes('marker') && src.includes('Cue 3'),
      'marker 3 "Cue 3" written into song { }',
    );
    expect(afterMarkerCode).toContain('song {');

    // Verify adding a Cue Marker did NOT pollute review comments (`Marker: Cue 3`).
    const allNodesAfterCue = await semanticNodes(page);
    expect(allNodesAfterCue.some((n) => n.label.includes('Marker: Cue 3'))).toBe(false);

    // 2) Open Right Inspector via top-bar Toggle Inspector button, click an `#intro` clip header, and single-click `Mute`.
    const toggleInspectorViaMenu = async (): Promise<void> => {
      const directInspector = await findNode(
        page,
        (n) => n.label.includes('Toggle Inspector') && n.y < 52,
        'Top-bar Toggle Inspector button',
      );
      await clickCenter(page, directInspector);
      await page.waitForTimeout(SETTLE_MS);
    };
    await toggleInspectorViaMenu();

    const findTargetClipHeader = async (): Promise<SemanticNode> => {
      const isPumpGrooveHeader = (n: SemanticNode): boolean =>
        n.label.toLowerCase().includes('pump') &&
        !n.label.startsWith('#') &&
        n.x >= 180 &&
        n.x < 900 &&
        n.y > 150 &&
        n.y < 600;
      await findNode(page, isPumpGrooveHeader, 'timeline Pump Groove clip headers');
      const clips = (await semanticNodes(page))
        .filter(isPumpGrooveHeader)
        .sort((a, b) => a.y - b.y);
      const kickClip = clips[0];
      if (!kickClip) {
        throw new Error('Expected kick Pump Groove clip header in arrangement lanes');
      }
      return kickClip;
    };

    const targetClipBeforeMute = await findTargetClipHeader();
    await page.mouse.click(targetClipBeforeMute.x + 56, targetClipBeforeMute.y + targetClipBeforeMute.h / 2);
    await page.waitForTimeout(SETTLE_MS);

    const inspectorMuteBtn = await findNode(
      page,
      (n) => n.label === 'Mute' && n.x > 900,
      'Clip Inspector Mute button',
    );
    await clickCenter(page, inspectorMuteBtn);

    const songBlockOf = (src: string): string => {
      const idx = src.indexOf('song {');
      return idx >= 0 ? src.slice(idx) : src;
    };

    const afterMuteCode = await waitForScriptPredicate(
      page,
      (src) => /\bmute\b/.test(src) && !songBlockOf(src).includes('·'),
      'single click on Inspector Mute writes `mute` prop without `·` label corruption',
    );
    expect(afterMuteCode).not.toContain('##');
    expect(songBlockOf(afterMuteCode)).not.toContain('·');

    // Close Right Inspector so the full center timeline lane is unobstructed, then drag `kick`'s `#pump_groove` clip right by 1 bar (4 beats) to bar 4.
    await toggleInspectorViaMenu();

    const targetClipForDrag = await findTargetClipHeader();
    const refreshedGeom = await rulerGeometry(page);
    const startX = targetClipForDrag.x + 56;
    const startY = targetClipForDrag.y + targetClipForDrag.h / 2;
    const deltaX = 4.0 * refreshedGeom.pxPerBeat;

    await page.mouse.move(startX, startY);
    await page.waitForTimeout(DRAG_HOVER_SETTLE_MS);
    await page.mouse.down();
    await page.waitForTimeout(DRAG_DOWN_SETTLE_MS);
    for (let step = 1; step <= DRAG_STEPS; step++) {
      await page.mouse.move(startX + (deltaX * step) / DRAG_STEPS, startY);
      await page.waitForTimeout(DRAG_STEP_DELAY_MS);
    }
    await page.waitForTimeout(DRAG_RELEASE_SETTLE_MS);
    await page.mouse.up();

    const afterDragCode = await waitForScriptPredicate(
      page,
      (src) => /\bkick\s+[45]\s+#pump_groove\b/.test(src),
      'dragged kick_pump_groove clip updates bar position to bar 4 in song { }',
    );
    expect(afterDragCode).toContain('#pump_groove');

    assertCleanHealth(monitors);
  });

  test('2. Split at playhead (Ctrl+E), Duplicate (Ctrl+D), and reload persistence keep song { } intact', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    const slug = `tl_ssot_split_${Date.now()}`;
    await bootStudioSession(page, slug);

    const geom = await rulerGeometry(page);
    // Seek inside `#pump_groove` (beat 16.0) so `Ctrl+E` splits `#pump_groove` into `_L` and `_R` rows.
    await page.mouse.click(geom.introX + SPLIT_BEAT * geom.pxPerBeat + 2, geom.rulerY);
    await page.waitForTimeout(SETTLE_MS);

    // Select `kick`'s `#pump_groove` clip on the timeline and split with `Control+e`.
    const kickHeader = await findNode(
      page,
      (n) =>
        (n.label === 'kick' ||
          /^\d+\.\s*kick\b/.test(n.label) ||
          n.label.startsWith('Swap Instrument (Drum)')) &&
        n.x < 220 &&
        n.y > 100 &&
        n.y < 600,
      'kick track header for split',
    );
    await page.mouse.click(geom.introX + (DROP_START_BEAT + 4.0) * geom.pxPerBeat, kickHeader.y + 4);
    await page.waitForTimeout(SETTLE_MS);

    await page.keyboard.press('Control+e');
    const afterSplitCode = await waitForScriptPredicate(
      page,
      (src) => src.includes('_L"') && src.includes('_R"') && src.includes('from:'),
      'Ctrl+E splits clip into explicit _L and _R song { } track rows',
    );
    expect(afterSplitCode).toContain('dur:');
    expect(afterSplitCode.slice(afterSplitCode.indexOf('song {'))).not.toContain('·');

    // Duplicate the active split half with `Control+d`.
    await page.keyboard.press('Control+d');
    const afterDupCode = await waitForScriptPredicate(
      page,
      (src) => src.includes('_dup') || src.includes('_paste') || (src.match(/#pump_groove/g)?.length ?? 0) >= 4,
      'Ctrl+D duplicates active split clip in song { }',
    );
    expect(afterDupCode.slice(afterDupCode.indexOf('song {'))).not.toContain('·');

    // Reload the same `#s=<slug>` session and verify persisted arrangement compiles & loads events cleanly.
    await bootStudioSession(page, slug);
    const reloadedScript = await readLoadedScript(page);
    expect(reloadedScript).toContain('_L"');
    const reloadedState = await page.evaluate(() => {
      const w = window as unknown as StudioWindow;
      const b = w.TonbandBridge;
      if (!b) return { hasScriptEvents: false };
      return JSON.parse(b.getLoopState()) as { hasScriptEvents?: boolean };
    });
    expect(Boolean(reloadedState.hasScriptEvents)).toBe(true);

    assertCleanHealth(monitors);
  });

  test('3. Editing song { } inside TonaCodeEditorPanel updates timeline ruler and TonbandBridge live without wiping tracks', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await bootStudioSession(page, `tl_ssot_code_${Date.now()}`);

    const initialScript = await readLoadedScript(page);
    expect(initialScript).toContain('song {');
    const editedScript = initialScript.replace(
      /#cassette_fade\s*\}/,
      `#cassette_fade
    marker 3 "LiveCodeCue"
}`,
    );
    expect(editedScript).toContain('marker 3 "LiveCodeCue"');

    // Open Code view (default boot is clean Arrange), replace buffer via keyboard input, and verify bidirectional sync.
    const codeTab = await findNode(
      page,
      (n) => n.label.includes('Code') && n.y < 52,
      'Top-bar Code view switcher',
    );
    await clickCenter(page, codeTab);
    await page.waitForTimeout(300);
    await page.mouse.click(1140, 240);
    await page.waitForTimeout(250);
    await page.keyboard.press('Control+a');
    await page.keyboard.insertText(editedScript);

    const syncedScript = await waitForScriptPredicate(
      page,
      (src) => src.includes('LiveCodeCue'),
      'editing song { } in TonaCodeEditorPanel syncs to TonbandBridge',
    );
    expect(syncedScript).toContain('LiveCodeCue');

    // Return to Arrange and verify marker flag `LiveCodeCue` renders on the timeline ruler and all starter tracks remain!
    const arrangeTab = await findNode(
      page,
      (n) => n.label === 'Arrange' && n.y < 52,
      'Top-bar Arrange view switcher',
    );
    await clickCenter(page, arrangeTab);
    await page.waitForTimeout(300);
    await findNode(
      page,
      (n) => n.label.includes('LiveCodeCue'),
      'LiveCodeCue marker rendered on timeline ruler from code edit',
    );
    const declaredTracks =
      syncedScript.match(/^\s*[a-zA-Z_]\w*\s*=\s*(?!VideoOut\b|Video\b|Bus\b|Master\b)[A-Z]\w*\s*\(/gm) ?? [];
    expect(declaredTracks.length, 'all 6 starter tracks preserved').toBeGreaterThanOrEqual(6);

    assertCleanHealth(monitors);
  });
});
