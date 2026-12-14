import { test, expect, type Page, type ConsoleMessage, type Response } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

/**
 * M39.11 Full Release DAW Playwright Chromium E2E Suite.
 *
 * Exercises the production-built M39 Studio bundle (`tona/build/web` + stripped release WASM)
 * in real headless Chromium and verifies:
 * - Zero console errors, zero uncaught page errors, zero HTTP 4xx/5xx responses;
 * - Genuine WASM + Flutter boot (`window.__tonaStudioReady === true`, `#tona-studio-loader` hidden);
 * - Multi-Project Manager & safe double-click title rename dialog (never overwrites song source);
 * - `+ Add Track` instant Synth creation & type-menu Audio track creation;
 * - Code View canonical `main.tona` tab hygiene & `Ctrl+F` / `Cmd+F` Find bar match counting;
 * - Live Session launcher view (`Rec Session` / `Back to Arrangement`);
 * - Video Stage GPU backend badge (`WebGPU` / `WebGL2` / `Canvas 2D`, zero `Shader Error`);
 * - AI Co-Producer `AgentTaskMode` 5-mode pill selector (`Compose` .. `Arrange`).
 */

interface SemanticNode {
  label: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

interface AudioHealthStats {
  isPlaying: boolean;
  currentBeat: number;
  blocksProcessed: number;
  scriptReloadCount: number;
}

interface StudioBridge {
  getLoopState: () => string;
  getLastLoadedScript?: () => string;
  getAudioHealthStats: () => AudioHealthStats;
}

interface StudioWindow extends Window {
  __tonaStudioReady?: boolean;
  TonbandBridge?: StudioBridge;
}

const PORT_BASE = 8147;
const VIEWPORT = { width: 1600, height: 1000 } as const;
const SERVER_START_TIMEOUT_MS = 15_000;
const BOOT_TIMEOUT_MS = 45_000;
const FIND_NODE_TIMEOUT_MS = 12_000;
const SETTLE_MS = 350;
const TRACK_COLUMN_SCROLL_X = 96;
const TRACK_COLUMN_SCROLL_Y = 360;
const TRACK_COLUMN_WHEEL_DY = 320;
const TRACK_BINDING_PATTERN = /^\s*[a-zA-Z_]\w*\s*=\s*(?!VideoOut\b|Video\b|Bus\b|Master\b)[A-Z]\w*\s*\(/gm;
const POSITIVE_MATCH_PATTERN = /\b([1-9]\d*)\/([1-9]\d*)\b/;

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
  tempStorageDir = path.join(TARGET_DIR, `e2e_m39_release_${port}_${Date.now()}`);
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
    .slice(0, 35)
    .map((n) => `${n.label} @(${Math.round(n.x)},${Math.round(n.y)})`)
    .join(' | ');
  throw new Error(`Semantics node not found (${description}). Sample nodes: ${sample}`);
}

async function clickCenter(page: Page, node: SemanticNode): Promise<void> {
  await page.mouse.click(node.x + node.w / 2, node.y + node.h / 2);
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

async function waitForTrackCount(page: Page, expected: number, timeoutMs = 4_000): Promise<number> {
  const deadline = Date.now() + timeoutMs;
  let current = await readTrackCount(page);
  while (Date.now() < deadline && current !== expected) {
    await page.waitForTimeout(120);
    current = await readTrackCount(page);
  }
  return current;
}

async function bootStudioAndEnableSemantics(page: Page): Promise<void> {
  await page.goto(baseUrl, { waitUntil: 'domcontentloaded' });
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
  expect(booted, 'Studio must emit __tona_studio_ready__, hide loader, and load WASM script events').toBe(true);

  await page.evaluate(() => {
    const ph =
      document.querySelector('flt-semantics-placeholder') ??
      document.querySelector('flutter-view')?.shadowRoot?.querySelector('flt-semantics-placeholder');
    if (ph instanceof HTMLElement) ph.click();
  });

  await findNode(page, (n) => n.label === '#vhs_intro', 'initial #vhs_intro timeline section flag');
}

interface HealthMonitors {
  consoleErrors: string[];
  pageErrors: string[];
  httpErrors: string[];
}

function attachHealthMonitors(page: Page): HealthMonitors {
  const monitors: HealthMonitors = {
    consoleErrors: [],
    pageErrors: [],
    httpErrors: [],
  };
  page.on('console', (msg: ConsoleMessage) => {
    if (msg.type() === 'error') {
      monitors.consoleErrors.push(msg.text());
    }
  });
  page.on('pageerror', (err: Error) => {
    monitors.pageErrors.push(err.message);
  });
  page.on('response', (res: Response) => {
    if (res.status() >= 400) {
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

test.describe('M39.11 Full Release DAW E2E Verification', () => {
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

  test('1. Boot (__tona_studio_ready__), Multi-Project Manager & safe double-click title rename', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await bootStudioAndEnableSemantics(page);

    // Open Multi-Project Manager via top-bar Projects chevron button.
    const projectsBtn = await findNode(
      page,
      (n) => n.label.includes('Switch or Manage Projects') && n.y < 52,
      'Projects button',
    );
    await clickCenter(page, projectsBtn);
    await findNode(page, (n) => n.label === 'New Song' || n.label === 'New Project', 'New Song action inside Project Manager');
    await findNode(page, (n) => n.label === 'Save As', 'Save As action inside Project Manager');
    await page.keyboard.press('Escape');
    await page.waitForTimeout(SETTLE_MS);

    // Double-click the project title text -> opens safe Rename Project dialog without resetting song source.
    const titleBadge = await findNode(
      page,
      (n) => n.label.includes('Double-click to rename') && n.w < 400 && n.y < 52,
      'Project title badge',
    );
    await page.mouse.dblclick(titleBadge.x + 48, titleBadge.y + titleBadge.h / 2);
    await findNode(page, (n) => n.label === 'Cancel', 'Cancel button inside Rename Project dialog');
    const saveRenameBtn = await findNode(
      page,
      (n) => n.label === 'Save',
      'Save button inside Rename Project dialog',
    );

    const renamedTitle = 'M39 Release Session';
    await page.keyboard.press('Control+a');
    await page.keyboard.type(renamedTitle, { delay: 20 });
    await clickCenter(page, saveRenameBtn);
    await page.waitForTimeout(SETTLE_MS);

    await findNode(
      page,
      (n) => n.label.includes(renamedTitle),
      'renamed project title reflected in top header',
    );

    const hasEventsAfterRename = await page.evaluate(() => {
      const w = window as unknown as StudioWindow;
      const bridge = w.TonbandBridge;
      if (!bridge) return false;
      const state = JSON.parse(bridge.getLoopState()) as { hasScriptEvents?: boolean };
      return Boolean(state.hasScriptEvents);
    });
    expect(hasEventsAfterRename, 'Safe project rename must preserve active song events').toBe(true);

    assertCleanHealth(monitors);
  });

  test('2. + Add Track instant Synth & Audio creation, canonical main.tona & Ctrl+F Find bar', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await bootStudioAndEnableSemantics(page);

    // Scroll track list to reveal `+ Add Track` pill and chevron above bottom tray.
    const countBefore = await readTrackCount(page);
    await page.mouse.move(TRACK_COLUMN_SCROLL_X, TRACK_COLUMN_SCROLL_Y);
    await page.mouse.wheel(0, TRACK_COLUMN_WHEEL_DY);
    await page.waitForTimeout(SETTLE_MS);

    const addSynthPill = await findNode(
      page,
      (n) => n.label.endsWith('+ Add Track') && n.y < 760,
      '+ Add Track instant synth pill',
    );
    await clickCenter(page, addSynthPill);
    const countAfterSynth = await waitForTrackCount(page, countBefore + 1);
    expect(countAfterSynth, '+ Add Track must instantly create one synth track').toBe(countBefore + 1);

    // Scroll slightly further if needed, open track type chevron menu, and create an Audio track.
    await page.mouse.move(TRACK_COLUMN_SCROLL_X, TRACK_COLUMN_SCROLL_Y);
    await page.mouse.wheel(0, TRACK_COLUMN_WHEEL_DY);
    await page.waitForTimeout(SETTLE_MS);

    const addChevron = await findNode(
      page,
      (n) => n.label.includes('Add Track of Type') && n.y < 760 && n.w < 60,
      'Add Track type chevron',
    );
    await clickCenter(page, addChevron);
    await findNode(page, (n) => n.label === 'Popup menu', 'Add Track popup menu');
    const audioMenuItem = await findNode(
      page,
      (n) => n.label === 'Audio' && n.x < 350,
      'Audio track type menu item',
    );
    await clickCenter(page, audioMenuItem);
    const countAfterAudio = await waitForTrackCount(page, countBefore + 2);
    expect(countAfterAudio, 'Chevron -> Audio must create one Audio track').toBe(countBefore + 2);

    // Open Code view (default boot is clean Arrange) and verify canonical `main` tab hygiene.
    const codeTab = await findNode(
      page,
      (n) => n.label.includes('Code') && n.y < 52,
      'Top-bar Code view switcher',
    );
    await clickCenter(page, codeTab);
    await page.waitForTimeout(SETTLE_MS);
    await findNode(
      page,
      (n) => (n.label === 'main' || n.label === 'main.tona') && n.x >= 850,
      'main tab in Code view',
    );

    const nodes = await semanticNodes(page);
    const codeHeaderTabs = nodes.filter((n) => n.x >= 850 && n.y >= 35 && n.y <= 105 && n.h <= 38);
    const tabLabels = codeHeaderTabs.map((n) => n.label);
    expect(tabLabels.some((l) => l === 'main' || l === 'main.tona' || l.startsWith('main'))).toBe(true);
    expect(tabLabels.some((l) => l === 'sub' || l === 'lead' || l === 'kick')).toBe(false);

    // Focus code editor and trigger Ctrl+F -> Find bar opens & counts live matches.
    await page.mouse.click(1140, 240);
    await page.waitForTimeout(250);
    await page.keyboard.press('Control+f');
    const findInput = await findNode(
      page,
      (n) => n.label.includes('Find in script'),
      'Code editor Find input',
    );
    await clickCenter(page, findInput);
    await page.waitForTimeout(150);
    await page.keyboard.type('song', { delay: 20 });
    await page.waitForTimeout(SETTLE_MS);

    const matchCounter = await findNode(
      page,
      (n) => POSITIVE_MATCH_PATTERN.test(n.label),
      'Find match counter with >= 1 match',
    );
    expect(POSITIVE_MATCH_PATTERN.test(matchCounter.label)).toBe(true);
    await page.keyboard.press('Escape');
    await page.waitForTimeout(250);

    assertCleanHealth(monitors);
  });

  test('3. Live Session view, Video Stage GPU backend badge & AI Co-Producer AgentTaskMode selector', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await bootStudioAndEnableSemantics(page);

    // Switch to Live Session view -> verify Live Scene Launcher controls appear, then return to Arrange.
    const liveTab = await findNode(
      page,
      (n) => n.label === 'Live' && n.y < 52,
      'Top-bar Live view switcher',
    );
    await clickCenter(page, liveTab);
    await findNode(page, (n) => n.label.includes('Rec Session'), 'Live Session Rec Session pill');
    await findNode(
      page,
      (n) => n.label.includes('Back to Arrangement'),
      'Live Session Back to Arrangement button',
    );

    const arrangeTab = await findNode(
      page,
      (n) => n.label === 'Arrange' && n.y < 52,
      'Top-bar Arrange view switcher',
    );
    await clickCenter(page, arrangeTab);
    await findNode(page, (n) => n.label === '#vhs_intro', 'Timeline restored after returning to Arrange');

    // Open Video Stage via Bottom Detail Tray `More` menu -> verify clean mount & zero Shader Error.
    const moreTrayBtn = await findNode(
      page,
      (n) => (n.label.includes('More Tools') || n.label === 'More') && n.y > 500,
      'Bottom Detail Tray More menu button',
    );
    await clickCenter(page, moreTrayBtn);
    const videoMenuItem = await findNode(
      page,
      (n) => (n.label === 'Video' || n.label.includes('Video')) && n.y > 52,
      'Bottom Detail Tray More -> Video item',
    );
    await clickCenter(page, videoMenuItem);
    await findNode(
      page,
      (n) =>
        n.y > 500 &&
        (n.label.includes('Export') ||
          n.label.includes('Cyberpunk') ||
          n.label.includes('Video Stage Backend:') ||
          /\b(WebGPU|WebGL2|Canvas 2D)\b/.test(n.label)),
      'Video Stage controls mounted',
    );
    const stageNodes = await semanticNodes(page);
    expect(
      stageNodes.some((n) => n.label.includes('Shader Error')),
      'Video Stage must render with zero Shader Error badges',
    ).toBe(false);

    // Open AI Co-Producer right dock via More Controls menu -> verify all 5 AgentTaskMode pills.
    const moreMenu = await findNode(
      page,
      (n) => n.label.includes('More Controls'),
      'Top-bar More Controls menu button',
    );
    await clickCenter(page, moreMenu);
    const coProducerItem = await findNode(
      page,
      (n) => n.label.includes('AI Co-Producer') && n.y > 52,
      'AI Co-Producer menu item',
    );
    await clickCenter(page, coProducerItem);

    const matchesModePill = (label: string, modeLabel: string): boolean =>
      label.split('\n').some((line) => line.trim() === modeLabel);
    const expectedModes = ['Compose', 'Mix', 'Fix', 'Sound', 'Arrange'];
    for (const modeLabel of expectedModes) {
      await findNode(
        page,
        (n) => matchesModePill(n.label, modeLabel) && n.x > 950,
        `AgentTaskMode pill: ${modeLabel}`,
      );
    }

    // Switch mode pills interactively and confirm stability.
    const soundDesignPill = await findNode(
      page,
      (n) => matchesModePill(n.label, 'Sound') && n.x > 950,
      'Sound mode pill',
    );
    await clickCenter(page, soundDesignPill);
    await page.waitForTimeout(200);

    const mixMasterPill = await findNode(
      page,
      (n) => matchesModePill(n.label, 'Mix') && n.x > 950,
      'Mix mode pill',
    );
    await clickCenter(page, mixMasterPill);
    await page.waitForTimeout(200);

    assertCleanHealth(monitors);
  });
});
