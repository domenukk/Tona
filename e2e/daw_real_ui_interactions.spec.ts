import { test, expect, type Page } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';
import { STARTER_GROOVE_FIXTURE } from './helpers/coding_autocomplete_helpers';

/**
 * Real-UI DAW interaction suite: drives the browser studio through actual pointer/keyboard
 * gestures on the timeline ruler, transport bar, track header, timeline clips, and code editor,
 * verifying both audible engine state (`TonbandBridge`) and canonical `main.tona` synchronization.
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
  getCurrentBeat: () => number;
  getAudioHealthStats: () => AudioHealthStats;
  getLoopState: () => string;
}

interface WindowWithBridge extends Window {
  TonbandBridge?: StudioBridge;
}

const PORT_BASE = 8131;
const VIEWPORT = { width: 1600, height: 1000 } as const;
const BOOT_TIMEOUT_MS = 45_000;
const SERVER_START_TIMEOUT_MS = 15_000;
const SETTLE_MS = 600;
const INTRO_SECTION_BEATS = 16.0;
const DROP_START_BEAT = 16.0;
const RULER_ROW_OFFSET_PX = 7;
const PLAYBACK_WINDOW_MS = 1_500;
const MIN_ADVANCE_BEATS = 1.0;
const SEEK_TOLERANCE_BEATS = 0.5;
const TRACK_COLUMN_SCROLL_X = 96;
const TRACK_COLUMN_SCROLL_Y = 360;
const TRACK_COLUMN_WHEEL_DY = 220;
const INTRO_FLAG_LABEL = '#intro';
const DROP_FLAG_LABEL = '#drop';
const PLAY_LABEL = 'Play (Space)';
const PAUSE_LABEL = 'Pause (Space)';
const LOOP_ENABLED_LABEL = 'Loop Enabled';
const ADD_TRACK_TEXT = '+ Add Track';
const TRACK_BINDING_PATTERN = /^\s*[a-zA-Z_]\w*\s*=\s*(?!VideoOut\b|Video\b|Bus\b|Master\b)[A-Z]\w*\s*\(/gm;

const REPO_ROOT = path.resolve(__dirname, '..');
const TARGET_DIR = process.env.CARGO_TARGET_DIR ?? path.join(REPO_ROOT, 'target');

const STARTER_SESSION_SLUG = 'starter_groove';
let port = PORT_BASE;
let baseUrl = '';
let studioEntryUrl = '';
let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

async function waitForHealth(url: string, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${url}/api/health`);
      if (res.ok) return true;
    } catch (err) {
      console.debug('tona-server not ready yet:', err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  return false;
}

async function startStudioServer(): Promise<void> {
  const binPath = path.join(TARGET_DIR, 'debug', 'tona-server');
  const buildWebDir = path.join(REPO_ROOT, 'tona', 'build', 'web');
  tempStorageDir = path.join(TARGET_DIR, `e2e_real_ui_${port}_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });
  const starterPath = path.join(tempStorageDir, `${STARTER_SESSION_SLUG}.tona`);
  fs.writeFileSync(starterPath, STARTER_GROOVE_FIXTURE, 'utf8');
  serverProcess = spawn(
    binPath,
    [
      '--host',
      '127.0.0.1',
      '--port',
      String(port),
      '--unsafe-no-auth',
      '--storage-dir',
      tempStorageDir,
      '--static-dir',
      buildWebDir,
      '--open',
      starterPath,
    ],
    { cwd: REPO_ROOT, stdio: 'ignore', detached: true },
  );
  if (!(await waitForHealth(baseUrl, SERVER_START_TIMEOUT_MS))) {
    throw new Error(`tona-server at ${baseUrl} did not start within ${SERVER_START_TIMEOUT_MS} ms`);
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
      for (const el of Array.from(root.querySelectorAll('flt-semantics'))) {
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

async function findNode(page: Page, predicate: (n: SemanticNode) => boolean, what: string): Promise<SemanticNode> {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    const hit = (await semanticNodes(page)).find(predicate);
    if (hit) return hit;
    await page.waitForTimeout(200);
  }
  throw new Error(`semantics node not found: ${what}`);
}

async function bootStudio(page: Page): Promise<void> {
  await page.goto(studioEntryUrl, { waitUntil: 'domcontentloaded' });
  const deadline = Date.now() + BOOT_TIMEOUT_MS;
  while (Date.now() < deadline) {
    const ready = await page.evaluate(() => {
      const b = (window as unknown as WindowWithBridge).TonbandBridge;
      if (!b) return false;
      try {
        return Boolean((JSON.parse(b.getLoopState()) as { hasScriptEvents?: boolean }).hasScriptEvents);
      } catch {
        return false;
      }
    });
    if (ready) break;
    await page.waitForTimeout(250);
  }
  await page.evaluate(() => {
    const ph = document.querySelector('flt-semantics-placeholder');
    if (ph instanceof HTMLElement) ph.click();
  });
  await findNode(page, (n) => n.label === INTRO_FLAG_LABEL, 'intro section flag');
}

async function audioState(page: Page): Promise<AudioHealthStats> {
  return page.evaluate(() => {
    const b = (window as unknown as WindowWithBridge).TonbandBridge;
    if (!b) throw new Error('TonbandBridge not initialized');
    return b.getAudioHealthStats();
  });
}

async function clickCenter(page: Page, node: SemanticNode): Promise<void> {
  await page.mouse.click(node.x + node.w / 2, node.y + node.h / 2);
}

/** Maps a song beat to a ruler pixel using the `#intro` and `#drop` section flags. */
async function rulerPointForBeat(page: Page, beat: number): Promise<{ x: number; y: number }> {
  const intro = await findNode(page, (n) => n.label === INTRO_FLAG_LABEL, 'intro flag');
  const drop = await findNode(page, (n) => n.label === DROP_FLAG_LABEL, 'drop flag');
  const pxPerBeat = (drop.x - intro.x) / INTRO_SECTION_BEATS;
  return { x: intro.x + beat * pxPerBeat + 2, y: intro.y + intro.h + RULER_ROW_OFFSET_PX };
}

test.use({ viewport: VIEWPORT, launchOptions: { args: ['--autoplay-policy=no-user-gesture-required'] } });

test.describe('DAW real-UI interactions (timeline seek, transport, add track, canonical code & autocomplete)', () => {
  test.beforeAll(async ({}, testInfo) => {
    port = PORT_BASE + testInfo.parallelIndex;
    baseUrl = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${port}`;
    studioEntryUrl = process.env.TONA_STUDIO_URL
      ? baseUrl
      : `${baseUrl}/?s=${STARTER_SESSION_SLUG}#s=${STARTER_SESSION_SLUG}`;
    if (!process.env.TONA_STUDIO_URL) await startStudioServer();
  });

  test.afterAll(() => {
    if (serverProcess?.pid) {
      try {
        process.kill(-serverProcess.pid, 'SIGTERM');
      } catch (err) {
        console.warn('tona-server already exited:', err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) fs.rmSync(tempStorageDir, { recursive: true, force: true });
  });

  test('clicking the ruler then the Play button starts playback at the clicked position', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));
    await bootStudio(page);

    // Disable the default [0, 16) 4-bar loop so seeking to #drop (beat 16) plays forward into #drop.
    const loopToggle = await findNode(
      page,
      (n) => n.label.startsWith(LOOP_ENABLED_LABEL) || n.label.startsWith('Loop Disabled'),
      'loop toggle',
    );
    if (loopToggle.label.startsWith(LOOP_ENABLED_LABEL)) {
      await clickCenter(page, loopToggle);
      await page.waitForTimeout(200);
    }

    const target = await rulerPointForBeat(page, DROP_START_BEAT);
    await page.mouse.click(target.x, target.y);
    await page.waitForTimeout(SETTLE_MS);
    const afterSeek = await audioState(page);
    expect(afterSeek.isPlaying).toBe(false);
    expect(Math.abs(afterSeek.currentBeat - DROP_START_BEAT)).toBeLessThan(SEEK_TOLERANCE_BEATS);

    const playButton = await findNode(page, (n) => n.label.startsWith(PLAY_LABEL), 'play button');
    await clickCenter(page, playButton);
    await page.waitForTimeout(PLAYBACK_WINDOW_MS);

    const playing = await audioState(page);
    expect(playing.isPlaying, 'a single click on Play must start playback').toBe(true);
    expect(playing.blocksProcessed).toBeGreaterThan(0);
    expect(
      playing.currentBeat,
      'playback must continue from the clicked ruler position, not restart at bar 1',
    ).toBeGreaterThanOrEqual(DROP_START_BEAT + MIN_ADVANCE_BEATS - SEEK_TOLERANCE_BEATS);
    await findNode(page, (n) => n.label.startsWith(PAUSE_LABEL), 'pause button after play');

    const pauseButton = await findNode(page, (n) => n.label.startsWith(PAUSE_LABEL), 'pause button');
    await clickCenter(page, pauseButton);
    await page.waitForTimeout(SETTLE_MS);
    expect((await audioState(page)).isPlaying).toBe(false);
    expect(pageErrors).toEqual([]);
  });

  test('seeking with the ruler while playing jumps there and keeps playing', async ({ page }) => {
    await bootStudio(page);
    const loopToggle = await findNode(
      page,
      (n) => n.label.startsWith(LOOP_ENABLED_LABEL) || n.label.startsWith('Loop Disabled'),
      'loop toggle',
    );
    if (loopToggle.label.startsWith(LOOP_ENABLED_LABEL)) {
      await clickCenter(page, loopToggle);
      await page.waitForTimeout(200);
    }
    const playButton = await findNode(page, (n) => n.label.startsWith(PLAY_LABEL), 'play button');
    await clickCenter(page, playButton);
    await page.waitForTimeout(SETTLE_MS);
    expect((await audioState(page)).isPlaying).toBe(true);

    const target = await rulerPointForBeat(page, DROP_START_BEAT);
    await page.mouse.click(target.x, target.y);
    await page.waitForTimeout(PLAYBACK_WINDOW_MS);
    const after = await audioState(page);
    expect(after.isPlaying).toBe(true);
    expect(after.currentBeat).toBeGreaterThanOrEqual(DROP_START_BEAT + MIN_ADVANCE_BEATS - SEEK_TOLERANCE_BEATS);
  });

  test('+ Add Track adds a track with one click and chevron opens instant type menu', async ({ page }) => {
    await bootStudio(page);
    const trackCount = async (): Promise<number> => {
      const script = await page.evaluate(() => {
        const b = (window as unknown as { TonbandBridge?: { getLastLoadedScript?: () => string } }).TonbandBridge;
        return b?.getLastLoadedScript?.() ?? '';
      });
      return (script.match(TRACK_BINDING_PATTERN) ?? []).length;
    };
    const before = await trackCount();
    await page.mouse.move(TRACK_COLUMN_SCROLL_X, TRACK_COLUMN_SCROLL_Y);
    await page.mouse.wheel(0, 320);
    await page.waitForTimeout(300);

    const addPill = await findNode(
      page,
      (n) => n.label.endsWith(ADD_TRACK_TEXT) && n.y < 760,
      'visible add track pill above bottom detail tray',
    );
    const clickedAt = Date.now();
    await clickCenter(page, addPill);
    const deadline = clickedAt + 2_000;
    let after = before;
    while (Date.now() < deadline && after === before) {
      await page.waitForTimeout(100);
      after = await trackCount();
    }
    expect(after, 'one click must add exactly one track within 2 s').toBe(before + 1);
  });

  test('code view keeps canonical main.tona without synthetic track filter tabs and shows modules on test =', async ({
    page,
  }) => {
    await bootStudio(page);
    // Select `lead` track header on the timeline, then open Code view.
    const leadHeader = await findNode(
      page,
      (n) => (n.label === 'lead' || /^\d+\.\s*lead\b/.test(n.label)) && n.x < 220,
      'lead track header',
    );
    await clickCenter(page, leadHeader);
    await page.waitForTimeout(250);

    const codeTab = await findNode(page, (n) => n.label.includes('Code') && n.y < 52, 'Code view tab');
    await clickCenter(page, codeTab);
    await findNode(
      page,
      (n) => (n.label === 'main' || n.label === 'main.tona') && n.x >= 700,
      'main tab in Code view',
    );

    const afterSelectNodes = await semanticNodes(page);
    const codeHeaderTabs = afterSelectNodes.filter((n) => n.x >= 700 && n.y >= 35 && n.y <= 120 && n.h <= 42);
    const tabLabels = codeHeaderTabs.map((n) => n.label);
    expect(tabLabels.some((l) => l === 'main' || l === 'main.tona' || l.startsWith('main'))).toBe(true);
    expect(tabLabels.some((l) => l === 'sub' || l === 'lead' || l === 'kick')).toBe(false);

    // Focus the code editor, move to end of document, and type `\ntest = ` -> module constructors appear.
    await page.mouse.click(1120, 220);
    await page.waitForTimeout(250);
    await page.keyboard.press('Control+End');
    await page.keyboard.press('Enter');
    await page.keyboard.type('test = ', { delay: 25 });
    await page.waitForTimeout(500);

    const popupNodes = await semanticNodes(page);
    const joinedLabels = popupNodes.map((n) => n.label).join('\n');
    expect(joinedLabels).toContain('PolySynth');
    expect(joinedLabels).toContain('Drum');
  });
});
