import { test, expect, type Page } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

const TONA_PORT = 8118;
const STUDIO_PORT = 8119;
const TONA_URL = `http://127.0.0.1:${TONA_PORT}`;
const STUDIO_URL =
  process.env.TONA_STUDIO_URL?.replace(/\/+$/, '') ??
  `http://127.0.0.1:${STUDIO_PORT}`;
const TARGET_DIR =
  process.env.CARGO_TARGET_DIR ?? path.join(path.resolve(__dirname, '..'), 'target');
const ARTIFACT_DIR =
  process.env.TONA_ARTIFACT_DIR ?? path.join(TARGET_DIR, 'tona-artifacts');

let tonaServer: ChildProcess | null = null;
let studioServer: ChildProcess | null = null;
let tempStorageDir = '';

async function waitForHttpOk(url: string, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(url);
      if (res.ok) return;
    } catch (err) {
      console.warn('waitForHttpOk retry:', err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`Server at ${url} did not respond within ${timeoutMs}ms`);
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

      const win = window as unknown as {
        TonbandBridge?: { getLoopState?: () => string };
      };
      const b = win.TonbandBridge;
      if (!b || typeof b.getLoopState !== 'function') return false;
      let hasEvents = false;
      try {
        hasEvents = Boolean(
          (JSON.parse(String(b.getLoopState())) as { hasScriptEvents?: boolean }).hasScriptEvents,
        );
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

test.describe('TonaRack Modular Synth & Tona Studio Full Browser Verification + Screenshots', () => {
  test.setTimeout(180_000);

  test.beforeAll(async () => {
    const repoRoot = path.resolve(__dirname, '..');
    fs.mkdirSync(ARTIFACT_DIR, { recursive: true });

    // 1. Start Tona WASM Server (scripts/serve_wasm.py serving modular_synth.html + ./out/tonarack_bg.wasm)
    tonaServer = spawn('python3', ['scripts/serve_wasm.py', '--root', '.'], {
      cwd: repoRoot,
      env: { ...process.env, TONA_WASM_PORT: String(TONA_PORT), TONA_WASM_ROOT: '.' },
      stdio: 'ignore',
      detached: true,
    });
    await waitForHttpOk(`${TONA_URL}/modular_synth.html`, 15_000);

    // 2. Start Tona Studio Server (or reuse external TONA_STUDIO_URL if already healthy)
    let externalStudioHealthy = false;
    if (process.env.TONA_STUDIO_URL) {
      try {
        const probe = await fetch(`${STUDIO_URL}/api/health`);
        externalStudioHealthy = probe.ok;
      } catch (err) {
        console.warn('External TONA_STUDIO_URL not yet running, spawning local server:', err);
      }
    }
    if (!externalStudioHealthy) {
      const binPath = path.join(TARGET_DIR, 'debug', 'tona-server');
      const buildWebDir = path.join(repoRoot, 'tona', 'build', 'web');
      const webDir = fs.existsSync(buildWebDir)
        ? buildWebDir
        : path.join(repoRoot, 'tona', 'web');
      tempStorageDir = path.join(
        TARGET_DIR,
        `tona_both_e2e_${STUDIO_PORT}_${Date.now()}`,
      );
      fs.mkdirSync(tempStorageDir, { recursive: true });

      studioServer = spawn(
        binPath,
        [
          '--host',
          '127.0.0.1',
          '--port',
          String(STUDIO_PORT),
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
      await waitForHttpOk(`${STUDIO_URL}/api/health`, 15_000);
    }
  });

  test.afterAll(async () => {
    for (const proc of [tonaServer, studioServer]) {
      if (proc?.pid) {
        try {
          process.kill(-proc.pid, 'SIGTERM');
        } catch (err) {
          console.warn('Server already exited:', err);
        }
      }
    }
    tonaServer = null;
    studioServer = null;
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test('1. TonaRack Modular Synth (Bevy WASM + WebGL2) boots in browser, renders node graph, 3D cables, SynthPad & Virtual Keyboard HUD, responds to interaction, and captures screenshots', async ({
    browser,
  }) => {
    const context = await browser.newContext({
      viewport: { width: 1920, height: 1080 },
      deviceScaleFactor: 1,
    });
    const page = await context.newPage();
    const fatalErrors: string[] = [];
    page.on('pageerror', (err) => {
      const msg = String(err.message || err);
      if (!msg.includes('Using exceptions for control flow')) {
        fatalErrors.push(msg);
      }
    });
    page.on('console', (msg) => {
      const text = msg.text();
      if (/Failed to load preset|Failed to deserialize|unknown variant/i.test(text)) {
        fatalErrors.push(`[console.${msg.type()}] ${text}`);
      }
    });

    try {
      await page.addInitScript(() => {
        const origGetContext = HTMLCanvasElement.prototype.getContext;
        HTMLCanvasElement.prototype.getContext = function (
          this: HTMLCanvasElement,
          type: string,
          attrs?: unknown,
        ) {
          if (type === 'webgl2' || type === 'webgl') {
            attrs = Object.assign({}, (attrs as Record<string, unknown>) || {}, {
              preserveDrawingBuffer: true,
            });
          }
          return (origGetContext as (t: string, a?: unknown) => RenderingContext | null).call(
            this,
            type,
            attrs,
          );
        } as typeof HTMLCanvasElement.prototype.getContext;
      });

      await page.goto(`${TONA_URL}/modular_synth.html`, {
        waitUntil: 'domcontentloaded',
        timeout: 60_000,
      });

      // Wait for Bevy WASM module to instantiate, start_app() to run, and #loading-overlay to hide
      await page.waitForFunction(
        () => {
          const overlay = document.getElementById('loading-overlay');
          const canvas = document.getElementById('tonarack-canvas') as HTMLCanvasElement | null;
          return (
            Boolean(overlay && overlay.classList.contains('hidden')) &&
            Boolean(canvas && canvas.width > 0 && canvas.height > 0)
          );
        },
        undefined,
        { timeout: 90_000 },
      );

      // Let Bevy render initial frames, hydrate node ports, relax 3D catenary cables, and settle layout
      await page.waitForTimeout(3500);

      const defaultShot = path.join(
        ARTIFACT_DIR,
        'tona_modular_synth_browser_default_1920x1080.png',
      );
      await page.screenshot({ path: defaultShot });
      expect(fs.existsSync(defaultShot)).toBe(true);
      expect(fs.statSync(defaultShot).size).toBeGreaterThan(25_000);

      // Verify WebGL2 canvas has non-uniform rendered pixel content AND bright node cards/ports/cables
      const canvasStats = await page.evaluate(() => {
        const canvas = document.getElementById('tonarack-canvas') as HTMLCanvasElement | null;
        if (!canvas) return { width: 0, height: 0, nonBgSamples: 0, brightNodeSamples: 0 };
        const gl = canvas.getContext('webgl2') || canvas.getContext('webgl');
        if (!gl) {
          return {
            width: canvas.width,
            height: canvas.height,
            nonBgSamples: -1,
            brightNodeSamples: -1,
          };
        }
        const w = gl.drawingBufferWidth;
        const h = gl.drawingBufferHeight;
        const px = new Uint8Array(4);
        let nonBgSamples = 0;
        let brightNodeSamples = 0;
        for (let gx = 1; gx <= 24; gx++) {
          for (let gy = 1; gy <= 14; gy++) {
            const x = Math.floor((w * gx) / 25);
            const yFrac = 0.15 + (0.65 * (gy - 1)) / 13;
            const y = Math.floor(h * yFrac);
            gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
            if (px[0] > 20 || px[1] > 24 || px[2] > 35) {
              nonBgSamples += 1;
            }
            if (px[0] > 75 || px[1] > 95 || px[2] > 120) {
              brightNodeSamples += 1;
            }
          }
        }
        return { width: w, height: h, nonBgSamples, brightNodeSamples };
      });

      expect(canvasStats.width).toBeGreaterThanOrEqual(1280);
      expect(canvasStats.height).toBeGreaterThanOrEqual(720);
      expect(canvasStats.nonBgSamples).toBeGreaterThan(3);
      expect(canvasStats.brightNodeSamples).toBeGreaterThanOrEqual(6);

      // Interact with the modular synth in the browser:
      // 1. Click TopPanel 'Play' (1185, 29) so the sequencer, cables, and Visualizer spectrum animate live
      // 2. Click TopPanel 'Keys' (1642, 29) to open the 2-octave Virtual Piano Keyboard + 16-pad MPC Drum HUD
      // 3. Hold 'KeyZ' (C4) and 'F1' (KCK pad) so the virtual keyboard and drum pads glow active
      await page.mouse.click(1185, 29);
      await page.waitForTimeout(250);
      await page.mouse.click(1642, 29);
      await page.mouse.move(2, 2);
      await page.waitForTimeout(600);

      await page.keyboard.down('KeyZ');
      await page.keyboard.down('F1');
      await page.waitForTimeout(600);

      const interactedShot = path.join(
        ARTIFACT_DIR,
        'tona_modular_synth_browser_interacted_1920x1080.png',
      );
      await page.screenshot({ path: interactedShot });

      // Release live audition keys before capturing the resting Dark Obsidian view so keys/pads
      // are clearly shown at rest (not stuck pressed) while transport & Visualizer keep running.
      await page.keyboard.up('KeyZ');
      await page.keyboard.up('F1');
      await page.waitForTimeout(250);

      // 4. Toggle TopPanel 'Theme' (1833, 29) to Dark Obsidian finish, clear hover tooltip, and capture screenshot
      await page.mouse.click(1833, 29);
      await page.mouse.move(2, 2);
      await page.waitForTimeout(450);
      const darkShot = path.join(
        ARTIFACT_DIR,
        'tona_modular_synth_browser_dark_1920x1080.png',
      );
      await page.screenshot({ path: darkShot });
      expect(fs.existsSync(interactedShot)).toBe(true);
      expect(fs.statSync(interactedShot).size).toBeGreaterThan(25_000);
      expect(fs.existsSync(darkShot)).toBe(true);
      expect(fs.statSync(darkShot).size).toBeGreaterThan(25_000);
      expect(fatalErrors).toEqual([]);
    } finally {
      await context.close();
    }
  });

  test('2. Tona Studio (Flutter Web + Rust AudioWorklet + Studio Worker) boots in browser across Desktop (1920x1080), Tablet (820x1180), and Mobile (390x844), streams glitch-free audio, and captures screenshots', async ({
    browser,
  }) => {
    // A. Desktop 1920x1080 (Arrangement + Piano Roll, Drum Matrix, Devices with TonaRack VST3/CLAP, Audio, Video, Automation, Live, Mix, Code + Full Workflow Video)
    {
      const videoTmpDir = path.join(ARTIFACT_DIR, 'videos');
      fs.mkdirSync(videoTmpDir, { recursive: true });
      const context = await browser.newContext({
        viewport: { width: 1920, height: 1080 },
        deviceScaleFactor: 1,
        recordVideo: {
          dir: videoTmpDir,
          size: { width: 1920, height: 1080 },
        },
      });
      const page = await context.newPage();
      const pageErrors: string[] = [];
      page.on('pageerror', (err) => pageErrors.push(err.message));

      let recordedVideoPath: string | null = null;
      try {
        await page.goto(`${STUDIO_URL}/#s=studio_verify_desktop_${Date.now()}`, {
          waitUntil: 'load',
          timeout: 30_000,
        });
        await waitForStudioPaintedUi(page, 30_000);
        await page.waitForTimeout(400);

        // Start playback (`Space` + `TonbandBridge.setPlaying(true, 128)`)
        await page.mouse.click(700, 20);
        await page.keyboard.press(' ');
        await page.evaluate(() => {
          const win = window as unknown as {
            TonbandBridge?: { setPlaying?: (p: boolean, bpm: number) => void };
          };
          win.TonbandBridge?.setPlaying?.(true, 128);
        });
        await page.waitForTimeout(600);

        const ensureFlutterSemantics = async (): Promise<void> => {
          await page.evaluate(() => {
            const flutterView = document.querySelector('flutter-view');
            const ph =
              document.querySelector('flt-semantics-placeholder') ??
              flutterView?.shadowRoot?.querySelector('flt-semantics-placeholder');
            if (ph instanceof HTMLElement) ph.click();
          });
        };

        const waitForStudioSemantic = async (
          matcher: RegExp,
          timeoutMs = 6_000,
        ): Promise<string> => {
          const deadline = Date.now() + timeoutMs;
          while (Date.now() < deadline) {
            await ensureFlutterSemantics();
            const matched = await page.evaluate(
              ({ src, flags }) => {
                const roots: Array<Document | ShadowRoot> = [document];
                const fv = document.querySelector('flutter-view');
                if (fv?.shadowRoot) roots.push(fv.shadowRoot);
                const gp = document.querySelector('flt-glass-pane');
                if (gp?.shadowRoot) roots.push(gp.shadowRoot);
                const rx = new RegExp(src, flags);
                for (const r of roots) {
                  for (const el of Array.from(
                    r.querySelectorAll('flt-semantics, [aria-label], button, [role="button"]'),
                  )) {
                    const lbl = (el.getAttribute('aria-label') ?? el.textContent ?? '').trim();
                    if (!lbl || !rx.test(lbl)) continue;
                    const rect = el.getBoundingClientRect();
                    if (rect.width >= 2 && rect.height >= 2) return lbl;
                  }
                }
                return '';
              },
              { src: matcher.source, flags: matcher.flags },
            );
            if (matched) return matched;
            await page.waitForTimeout(120);
          }
          throw new Error(`Expected visible studio semantic matching ${matcher}`);
        };

        const clickStudioSemantic = async (
          matcher: string | RegExp,
          fallback: { x: number; y: number },
          bounds?: { minY?: number; maxY?: number; minX?: number; maxX?: number },
        ): Promise<void> => {
          await ensureFlutterSemantics();
          await page.waitForTimeout(180);
          const src = matcher instanceof RegExp ? matcher.source : matcher;
          const isRx = matcher instanceof RegExp;
          const flags = matcher instanceof RegExp ? matcher.flags : '';
          const pt = await page.evaluate(
            ({ s, rxMode, rxFlags, b }) => {
              const roots: Array<Document | ShadowRoot> = [document];
              const fv = document.querySelector('flutter-view');
              if (fv?.shadowRoot) roots.push(fv.shadowRoot);
              const gp = document.querySelector('flt-glass-pane');
              if (gp?.shadowRoot) roots.push(gp.shadowRoot);
              const rx = rxMode ? new RegExp(s, rxFlags) : null;
              const hits: Array<{ x: number; y: number; area: number }> = [];
              for (const r of roots) {
                for (const el of Array.from(
                  r.querySelectorAll('flt-semantics, [aria-label], button, [role="button"]'),
                )) {
                  const lbl = (el.getAttribute('aria-label') ?? el.textContent ?? '').trim();
                  if (!lbl) continue;
                  const lines = lbl.split(/\r?\n/).map((ln) => ln.trim()).filter(Boolean);
                  const ok = rx
                    ? rx.test(lbl) || lines.some((ln) => rx.test(ln))
                    : lbl === s || lines.includes(s);
                  if (!ok) continue;
                  const rect = el.getBoundingClientRect();
                  if (rect.width < 4 || rect.height < 4) continue;
                  const cx = rect.left + rect.width / 2;
                  const cy = rect.top + rect.height / 2;
                  if (b?.minY !== undefined && cy < b.minY) continue;
                  if (b?.maxY !== undefined && cy > b.maxY) continue;
                  if (b?.minX !== undefined && cx < b.minX) continue;
                  if (b?.maxX !== undefined && cx > b.maxX) continue;
                  hits.push({ x: cx, y: cy, area: rect.width * rect.height });
                }
              }
              hits.sort((a, c) => a.area - c.area);
              return hits[0] ?? null;
            },
            { s: src, rxMode: isRx, rxFlags: flags, b: bounds },
          );
          if (pt) {
            await page.mouse.click(pt.x, pt.y);
          } else {
            await page.mouse.click(fallback.x, fallback.y);
          }
          await page.mouse.move(2, 2);
        };

        // Open the side-by-side '<> Code' drawer so Arrangement + live .tona code + Piano Roll render together
        await clickStudioSemantic('<> Code', { x: 185, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(500);

        const arrangeShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_arrange_piano_roll_1920x1080.png',
        );
        await captureVerifiedStudioScreenshot(page, arrangeShot, 20_000);

        // Switch to Drum Matrix tab by clicking the 'Drums' pill in the bottom detail tray header bar and capture screenshot
        await clickStudioSemantic(/^Drums$/, { x: 170, y: 750 }, { minY: 450 });
        await page.waitForTimeout(800);
        const drumShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_drum_matrix_1920x1080.png',
        );
        await page.screenshot({ path: drumShot });
        expect(fs.existsSync(drumShot)).toBe(true);

        // Open the left Browser · Instruments panel via Toggle Browser, select 'lead' track
        // so the full multi-stage synth + FX chain renders in 'Devices', and capture screenshot
        await clickStudioSemantic(/Toggle Browser/, { x: 1748, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(400);
        await clickStudioSemantic(/^Devices$/, { x: 46, y: 750 }, { minY: 450 });
        await page.waitForTimeout(300);
        await clickStudioSemantic(/^lead$/i, { x: 345, y: 798 }, { minY: 760, maxX: 700 });
        await waitForStudioSemantic(/cutoff|PolySynth|Drum|Vst3|Clap|Add Device/i);
        await page.waitForTimeout(500);

        const vstShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_tonarack_vst3_1920x1080.png',
        );
        await page.screenshot({ path: vstShot });
        expect(fs.existsSync(vstShot)).toBe(true);

        // Collapse left Browser back to the 4-Pillar layout and exercise inline Audio, Video, Automation + More -> Punch-In, Sections, Library
        await clickStudioSemantic(/Toggle Browser/, { x: 1748, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(300);

        await clickStudioSemantic(/^Audio$/, { x: 228, y: 750 }, { minY: 450 });
        await waitForStudioSemantic(/Active · #0|16s|#15/);
        await page.waitForTimeout(500);
        const samplerShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_sampler_chop_1920x1080.png',
        );
        await page.screenshot({ path: samplerShot });
        expect(fs.existsSync(samplerShot)).toBe(true);

        // Video and Automation live under 'More Tools' ('More ▾') in the bottom detail tray
        await clickStudioSemantic(/^More(?:\s*·.*)?$|^More Tools$/, { x: 245, y: 750 }, { minY: 450 });
        await page.waitForTimeout(300);
        await clickStudioSemantic(/Video/, { x: 245, y: 790 }, { minY: 450 });
        await waitForStudioSemantic(/Export|Cyberpunk|Bloom|Strobe/i);
        await page.waitForTimeout(500);
        const videoShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_video_stage_1920x1080.png',
        );
        await page.screenshot({ path: videoShot });
        expect(fs.existsSync(videoShot)).toBe(true);

        await clickStudioSemantic(/^More(?:\s*·.*)?$|^More Tools$/, { x: 310, y: 750 }, { minY: 450 });
        await page.waitForTimeout(300);
        await clickStudioSemantic(/Automation/, { x: 310, y: 822 }, { minY: 450 });
        await page.waitForTimeout(600);

        // Exercise Punch-In FX, Sections, and DSP Library via bottom_detail_more_menu ('More Tools' / 'More · ...')
        await clickStudioSemantic(/^More(?:\s*·.*)?$|^More Tools$/, { x: 430, y: 750 }, { minY: 450 });
        await page.waitForTimeout(300);
        await clickStudioSemantic(/Punch-In/, { x: 430, y: 790 }, { minY: 450 });
        await waitForStudioSemantic(/Punch-In FX|More · Punch-In/);
        await page.waitForTimeout(500);
        const punchInShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_punch_in_fx_1920x1080.png',
        );
        await page.screenshot({ path: punchInShot });
        expect(fs.existsSync(punchInShot)).toBe(true);

        const tabShots = [drumShot, vstShot, samplerShot, videoShot, punchInShot].map((p) =>
          fs.readFileSync(p),
        );
        for (let i = 0; i < tabShots.length; i++) {
          for (let j = i + 1; j < tabShots.length; j++) {
            expect(tabShots[i].equals(tabShots[j])).toBe(false);
          }
        }

        await clickStudioSemantic(/^More(?:\s*·.*)?$|^More Tools$/, { x: 430, y: 750 }, { minY: 450 });
        await page.waitForTimeout(300);
        await clickStudioSemantic(/Sections/, { x: 430, y: 822 }, { minY: 450 });
        await page.waitForTimeout(500);
        await clickStudioSemantic(/^More(?:\s*·.*)?$|^More Tools$/, { x: 430, y: 750 }, { minY: 450 });
        await page.waitForTimeout(300);
        await clickStudioSemantic(/Library/, { x: 430, y: 854 }, { minY: 450 });
        await page.waitForTimeout(500);

        // Click promoted Top Bar 'Live' button in top_bar_view_switcher
        await clickStudioSemantic('Live', { x: 375, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(1000);
        const liveShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_live_launcher_1920x1080.png',
        );
        await page.screenshot({ path: liveShot });
        expect(fs.existsSync(liveShot)).toBe(true);

        await clickStudioSemantic('Mix', { x: 416, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(1000);
        const mixShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_mix_console_1920x1080.png',
        );
        await page.screenshot({ path: mixShot });
        expect(fs.existsSync(mixShot)).toBe(true);

        await clickStudioSemantic('<> Code', { x: 462, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(500);
        await clickStudioSemantic(/Toggle Inspector/, { x: 1817, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(1000);
        const codeInspectorShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_code_inspector_1920x1080.png',
        );
        await page.screenshot({ path: codeInspectorShot });
        expect(fs.existsSync(codeInspectorShot)).toBe(true);

        // Open Preferences Modal, capture screenshot, and close with Escape
        await clickStudioSemantic(/Preferences/, { x: 1900, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(900);
        const prefsShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_preferences_modal_1920x1080.png',
        );
        await page.screenshot({ path: prefsShot });
        expect(fs.existsSync(prefsShot)).toBe(true);
        await page.keyboard.press('Escape');
        await page.waitForTimeout(400);

        await clickStudioSemantic('Arrange', { x: 326, y: 20 }, { maxY: 50 });
        await page.waitForTimeout(600);

        const browserOfflineRender = await page.evaluate(async () => {
          const src =
            'bpm: 128\ntonarack_vst3 = Vst3("TonaRack.vst3", cutoff: 1800hz, res: 0.40, detune: 0.22, drive: 0.25, release: 0.35s)\ntonarack_clap = Clap("TonaRack.clap", cutoff: 2200hz, res: 0.35, detune: 0.18, drive: 0.20)\nlfo = Lfo(rate: 4hz, depth: 0.8)\nlfo -> tonarack_vst3.cutoff\ntonarack_vst3 > out\ntonarack_clap > out\n#intro 4bars {\n  tonarack_vst3 [C3:4@0.9 Eb3:4@0.9 G3:4@0.9 Bb3:4@0.9]\n  tonarack_clap [C4:4@0.8 G4:4@0.8 Eb4:4@0.8 Bb4:4@0.8]\n  tonarack_clap.cutoff 800hz -> 6000hz over 4bars\n}\n';
          const win = window as unknown as {
            TonbandBridge?: {
              loadScript?: (s: string) => void;
              setPlaying?: (p: boolean, bpm: number) => void;
            };
            wasm_bindgen?: ((wasmUrl: string) => Promise<unknown>) & {
              tona_studio_wasm_init?: () => void;
              tona_studio_wasm_execute_bridge_command_json?: (
                reqJson: string,
                projectId: string,
              ) => string;
            };
          };
          win.TonbandBridge?.loadScript?.(src);
          win.TonbandBridge?.setPlaying?.(true, 128);

          // Load tona_studio_wasm in the browser if not already on main window and run render_offline_audio
          if (!win.wasm_bindgen) {
            await new Promise<void>((resolve, reject) => {
              const s = document.createElement('script');
              s.src = 'pkg/tona_studio_wasm.js';
              s.onload = () => resolve();
              s.onerror = (e) => reject(e);
              document.head.appendChild(s);
            });
          }
          const bindgen = win.wasm_bindgen;
          if (!bindgen || !bindgen.tona_studio_wasm_execute_bridge_command_json) {
            throw new Error('wasm_bindgen or tona_studio_wasm_execute_bridge_command_json missing');
          }
          await bindgen('pkg/tona_studio_wasm_bg.wasm');
          bindgen.tona_studio_wasm_init?.();
          const rawResp = bindgen.tona_studio_wasm_execute_bridge_command_json(
            JSON.stringify({
              cmd: 'render_offline_audio',
              code: src,
              duration_seconds: 1.0,
              sample_rate: 44100,
              bit_depth: 16,
            }),
            'browser_vst_render_check',
          );
          const parsed = JSON.parse(rawResp) as {
            status: string;
            wav_bytes: number[];
            left: number[];
            right: number[];
          };
          const riff = String.fromCharCode(
            parsed.wav_bytes[0] || 0,
            parsed.wav_bytes[1] || 0,
            parsed.wav_bytes[2] || 0,
            parsed.wav_bytes[3] || 0,
          );
          let peak = 0;
          for (let i = 0; i < parsed.left.length; i++) {
            const l = Math.abs(parsed.left[i]);
            const r = Math.abs(parsed.right[i]);
            if (l > peak) peak = l;
            if (r > peak) peak = r;
          }
          return {
            status: parsed.status,
            riff,
            wavLen: parsed.wav_bytes.length,
            frames: parsed.left.length,
            peak,
          };
        });
        expect(browserOfflineRender.status).toBe('offline_audio_rendered');
        expect(browserOfflineRender.riff).toBe('RIFF');
        expect(browserOfflineRender.frames).toBe(44_100);
        expect(browserOfflineRender.wavLen).toBeGreaterThan(176_000);
        expect(browserOfflineRender.peak).toBeGreaterThan(0.05);

        await page.waitForTimeout(900);
        const vstHealth = await page.evaluate(() => {
          const win = window as unknown as {
            TonbandBridge?: {
              getAudioHealthStats?: () => {
                blocksProcessed: number;
                nonSilentBlocks: number;
                glitchClickCount: number;
                scriptReloadCount: number;
              };
            };
          };
          return win.TonbandBridge?.getAudioHealthStats?.() ?? null;
        });
        if (!vstHealth) {
          throw new Error('Expected vstHealth from TonbandBridge.getAudioHealthStats()');
        }
        expect(vstHealth.scriptReloadCount).toBeGreaterThanOrEqual(1);
        expect(vstHealth.nonSilentBlocks).toBeGreaterThan(10);
        expect(vstHealth.glitchClickCount).toBe(0);

        // Verify next-bar quantized schedule & script takeover in browser AudioWorklet while playing mid-bar
        const nextBarCheck = await page.evaluate(async () => {
          const win = window as unknown as {
            TonbandBridge?: {
              seekToBeat?: (b: number) => void;
              setPlaying?: (p: boolean, bpm: number) => void;
              loadScript?: (s: string) => void;
              getAudioHealthStats?: () => {
                currentBeat: number;
                pendingBarSwapBeat: number;
                glitchClickCount: number;
                scriptReloadCount?: number;
              };
            };
          };
          const bridge = win.TonbandBridge;
          if (!bridge) {
            throw new Error('TonbandBridge not available');
          }
          bridge.setPlaying?.(true, 128);
          bridge.seekToBeat?.(0.25);
          await new Promise((r) => setTimeout(r, 50));
          const beforeReloads =
            bridge.getAudioHealthStats?.().scriptReloadCount ?? 0;
          bridge.loadScript?.(
            'bpm: 128\nkick = Drum(#kick, punch: 0.9)\n#beat_loop 4bars {\n  kick [X _ X _  X _ X _  X _ X _  X _ X _]\n}\nsong {\n  #beat_loop\n}\n',
          );
          const deadline = Date.now() + 2500;
          while (
            Date.now() < deadline &&
            (bridge.getAudioHealthStats?.().scriptReloadCount ?? 0) <=
              beforeReloads
          ) {
            await new Promise((r) => setTimeout(r, 25));
          }
          const stats = bridge.getAudioHealthStats?.() ?? {
            currentBeat: 0,
            pendingBarSwapBeat: -1,
            glitchClickCount: 0,
            scriptReloadCount: 0,
          };
          return stats;
        });
        expect(nextBarCheck.currentBeat).toBeGreaterThan(0.1);
        expect(nextBarCheck.pendingBarSwapBeat).toBe(4);
        expect(nextBarCheck.glitchClickCount).toBe(0);
        expect(pageErrors).toEqual([]);

        const videoObj = page.video();
        if (videoObj) {
          recordedVideoPath = await videoObj.path();
        }
      } finally {
        await context.close();
      }
      if (recordedVideoPath && fs.existsSync(recordedVideoPath)) {
        fs.copyFileSync(
          recordedVideoPath,
          path.join(ARTIFACT_DIR, 'tona_studio_full_workflow_1920x1080.webm'),
        );
      }
    }

    // B. Tablet 820x1180
    {
      const context = await browser.newContext({
        viewport: { width: 820, height: 1180 },
        deviceScaleFactor: 1,
      });
      const page = await context.newPage();
      try {
        await page.goto(`${STUDIO_URL}/#s=studio_verify_tablet_${Date.now()}`, {
          waitUntil: 'load',
          timeout: 30_000,
        });
        await waitForStudioPaintedUi(page, 30_000);
        await page.waitForTimeout(400);
        await page.mouse.click(175, 20);
        await page.keyboard.press(' ');
        await page.evaluate(() => {
          const win = window as unknown as {
            TonbandBridge?: { setPlaying?: (p: boolean, bpm: number) => void };
          };
          win.TonbandBridge?.setPlaying?.(true, 128);
        });
        await page.waitForTimeout(600);

        const tabletShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_tablet_820x1180.png',
        );
        await captureVerifiedStudioScreenshot(page, tabletShot, 20_000);
      } finally {
        await context.close();
      }
    }

    // C. Mobile 390x844 (16-Pad MPC Live Performance View + Pattern + Song + Mix/FX Workflow Video)
    {
      const videoTmpDir = path.join(ARTIFACT_DIR, 'videos');
      fs.mkdirSync(videoTmpDir, { recursive: true });
      const context = await browser.newContext({
        viewport: { width: 390, height: 844 },
        deviceScaleFactor: 1,
        recordVideo: {
          dir: videoTmpDir,
          size: { width: 390, height: 844 },
        },
      });
      const page = await context.newPage();
      let mobileVideoPath: string | null = null;
      try {
        await page.goto(`${STUDIO_URL}/#s=studio_verify_mobile_${Date.now()}`, {
          waitUntil: 'load',
          timeout: 30_000,
        });
        await waitForStudioPaintedUi(page, 30_000);
        await page.waitForTimeout(400);
        // Click mobile top-bar Play button (rightmost at x=368, y=24; More menu sits to its left at x=326)
        await page.mouse.click(368, 24);
        await page.mouse.move(2, 2);
        await page.evaluate(() => {
          const win = window as unknown as {
            TonbandBridge?: {
              setPlaying?: (p: boolean, bpm: number) => void;
              playDrum?: (d: string, v: number) => void;
            };
          };
          win.TonbandBridge?.setPlaying?.(true, 128);
          win.TonbandBridge?.playDrum?.('kick', 0.9);
        });
        await page.waitForTimeout(600);

        const mobileShot = path.join(
          ARTIFACT_DIR,
          'tona_studio_browser_mobile_pads_390x844.png',
        );
        await captureVerifiedStudioScreenshot(page, mobileShot, 12_000);

        // Walk through Mobile Pattern, Song, Mix/FX (including scrolling mixer to clap via track pill), and back to Live Pads
        await page.mouse.click(146, 818);
        await page.waitForTimeout(1200);
        await page.mouse.click(244, 818);
        await page.waitForTimeout(1200);
        await page.mouse.click(342, 818);
        await page.waitForTimeout(1000);
        await page.mouse.click(199, 503);
        await page.waitForTimeout(1100);
        await page.mouse.click(50, 818);
        await page.waitForTimeout(600);

        const videoObj = page.video();
        if (videoObj) {
          mobileVideoPath = await videoObj.path();
        }
      } finally {
        await context.close();
      }
      if (mobileVideoPath && fs.existsSync(mobileVideoPath)) {
        fs.copyFileSync(
          mobileVideoPath,
          path.join(ARTIFACT_DIR, 'tona_studio_mobile_workflow_390x844.webm'),
        );
      }
    }
  });
});
