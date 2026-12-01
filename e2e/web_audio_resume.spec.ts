import { test, expect } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

const PORT = 8100;
const BASE_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}`;

let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

interface WindowWithAudioBridge extends Window {
  __AudioContextInstances?: AudioContext[];
  TonbandBridge?: {
    isContextSuspended: () => boolean;
    resumeContext: () => void;
  };
  AudioContext: typeof AudioContext;
}

async function ensureLiveStudioServer(): Promise<void> {
  try {
    const res = await fetch(`${BASE_URL}/api/health`);
    if (res.ok) return;
  } catch (err) {
    console.warn('Starting live studio server:', err);
  }

  const repoRoot = path.resolve(__dirname, '..');
  const targetDir = process.env.CARGO_TARGET_DIR ?? path.join(repoRoot, 'target');
  const binPath = path.join(targetDir, 'debug', 'tona-server');
  const buildWebDir = path.join(repoRoot, 'tona', 'build', 'web');
  const webDir = fs.existsSync(buildWebDir)
    ? buildWebDir
    : path.join(repoRoot, 'tona', 'web');

  tempStorageDir = path.join(targetDir, `e2e_audio_${PORT}_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });

  if (fs.existsSync(binPath)) {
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
      } catch {
        await new Promise((r) => setTimeout(r, 200));
      }
    }
  } else {
    serverProcess = spawn(
      'python3',
      [path.join(repoRoot, 'scripts', 'serve_wasm.py')],
      {
        cwd: webDir,
        env: { ...process.env, TONA_WASM_PORT: String(PORT) },
        stdio: 'ignore',
        detached: true,
      },
    );
    const deadline = Date.now() + 15_000;
    while (Date.now() < deadline) {
      try {
        const res = await fetch(BASE_URL);
        if (res.ok) return;
      } catch {
        await new Promise((r) => setTimeout(r, 200));
      }
    }
  }
}

test.describe('M10.1 WebAudio Context Resume', () => {
  test.beforeAll(async () => {
    await ensureLiveStudioServer();
  });

  test.afterAll(async () => {
    if (serverProcess?.pid) {
      try {
        process.kill(-serverProcess.pid, 'SIGTERM');
      } catch (err) {
        console.warn('Server stop warning:', err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test('AudioContext recovers from suspended state on user interaction', async ({ page }) => {
    await page.addInitScript(() => {
      const win = window as unknown as WindowWithAudioBridge;
      win.__AudioContextInstances = [];
      const OriginalAudioContext = win.AudioContext;
      if (OriginalAudioContext) {
        const WrappedAudioContext = function (
          this: AudioContext,
          options?: AudioContextOptions,
        ): AudioContext {
          const ctx = new OriginalAudioContext(options);
          win.__AudioContextInstances?.push(ctx);
          return ctx;
        } as unknown as typeof AudioContext;
        Object.setPrototypeOf(WrappedAudioContext, OriginalAudioContext);
        Object.setPrototypeOf(WrappedAudioContext.prototype, OriginalAudioContext.prototype);
        win.AudioContext = WrappedAudioContext;
      }
    });

    await page.goto(BASE_URL, { waitUntil: 'load' });

    await page.waitForFunction(
      () => {
        const win = window as unknown as WindowWithAudioBridge;
        return win.TonbandBridge !== undefined;
      },
      undefined,
      { timeout: 30000 },
    );

    await page.waitForTimeout(2000);
    await page.click('body', { force: true });

    await page.waitForFunction(
      () => {
        const win = window as unknown as WindowWithAudioBridge;
        return Boolean(win.__AudioContextInstances && win.__AudioContextInstances.length > 0);
      },
      undefined,
      { timeout: 10000 },
    );

    await page.evaluate(async () => {
      const win = window as unknown as WindowWithAudioBridge;
      const ctx = win.__AudioContextInstances?.[0];
      if (ctx && ctx.state !== 'running') {
        await ctx.resume();
      }
    });

    await page.evaluate(async () => {
      const win = window as unknown as WindowWithAudioBridge;
      const ctx = win.__AudioContextInstances?.[0];
      if (ctx) {
        await ctx.suspend();
      }
    });

    const isSuspendedBefore = await page.evaluate(() => {
      const win = window as unknown as WindowWithAudioBridge;
      return Boolean(win.TonbandBridge?.isContextSuspended());
    });
    expect(isSuspendedBefore).toBe(true);

    await page.click('body', { force: true });
    await page.waitForTimeout(1000);

    const isSuspendedAfter = await page.evaluate(() => {
      const win = window as unknown as WindowWithAudioBridge;
      return Boolean(win.TonbandBridge?.isContextSuspended());
    });
    expect(isSuspendedAfter).toBe(false);
  });

  test('Graceful degradation when AudioContext is completely missing', async ({ page }) => {
    await page.addInitScript(() => {
      Object.defineProperty(window, 'AudioContext', { value: undefined, writable: true });
      Object.defineProperty(window, 'webkitAudioContext', { value: undefined, writable: true });
    });

    const pageErrors: Error[] = [];
    page.on('pageerror', (err) => pageErrors.push(err));

    await page.goto(BASE_URL, { waitUntil: 'load' });
    await page.waitForTimeout(3000);
    await page.click('body', { force: true });
    await page.waitForTimeout(1000);

    expect(pageErrors.length).toBe(0);
  });

  test('AudioContext handles init throwing due to strict policies', async ({ page }) => {
    await page.addInitScript(() => {
      const win = window as unknown as WindowWithAudioBridge;
      win.__AudioContextInstances = [];
      const OriginalAudioContext = win.AudioContext;
      if (OriginalAudioContext) {
        const WrappedAudioContext = function (
          this: AudioContext,
          options?: AudioContextOptions,
        ): AudioContext {
          const ctx = new OriginalAudioContext(options);
          ctx.resume = () =>
            Promise.reject(
              new Error(
                "NotAllowedError: play() failed because the user didn't interact with the document first.",
              ),
            );
          win.__AudioContextInstances?.push(ctx);
          return ctx;
        } as unknown as typeof AudioContext;
        Object.setPrototypeOf(WrappedAudioContext, OriginalAudioContext);
        Object.setPrototypeOf(WrappedAudioContext.prototype, OriginalAudioContext.prototype);
        win.AudioContext = WrappedAudioContext;
      }
    });

    const pageErrors: Error[] = [];
    page.on('pageerror', (err) => pageErrors.push(err));

    await page.goto(BASE_URL, { waitUntil: 'load' });
    await page.waitForTimeout(3000);
    await page.click('body', { force: true });
    await page.waitForTimeout(1000);

    expect(pageErrors.length).toBe(0);
  });
});
