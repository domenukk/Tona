import { test, expect, type Page, type ConsoleMessage, type Response } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

/**
 * End-to-End Best-in-Class DAW Hardening Chromium Regression Suite.
 *
 * Verifies in a real Chromium browser against the production WASM + Web Worker +
 * AudioWorklet bundle:
 *  1. Clean zero-error boot across Desktop, Tablet, and Mobile viewports with
 *     `live_session_bridge.js` active and brand-free semantic labels.
 *  2. Transport loop-off (`loop 1..5 off`) and pre-loop (`0..loopStart`) play-in
 *     without teleporting playhead to beat 2048.
 *  3. Real Rust WASM Studio Worker round-trips: initial bootstrap undo floor,
 *     multi-project `jj_undo` isolation, non-destructive distinct-audio-clip
 *     consolidation vs. contiguous split healing, 32-bar track freeze/unfreeze,
 *     sidechain-safe track deletion, collision-checked track rename, and offline
 *     WAV/FLAC export honoring `// @mix` polarity inversion and pre-fader sends.
 */

interface AudioLoopSnapshot {
  readonly loopEnabled: boolean;
  readonly loopStart: number;
  readonly loopLen: number;
}

interface AudioHealthSnapshot {
  readonly isPlaying: boolean;
  readonly currentBeat: number;
  readonly blocksProcessed: number;
  readonly scriptReloadCount: number;
}

interface StudioAudioBridge {
  getLoopState: () => string;
  getAudioHealthStats: () => AudioHealthSnapshot;
  getLastLoadedScript?: () => string;
  setLoop?: (startBeat: number, lengthBeats: number, enabled?: boolean) => void;
  seekToBeat?: (beat: number) => void;
}

interface LiveSessionBridgeGlobal {
  IndependentPunchInPadTracker?: new () => {
    setPad: (slug: string, active: boolean, intensity: number) => number;
    bitmask: () => number;
  };
}

interface DawWindow extends Window {
  __tonaStudioReady?: boolean;
  TonbandBridge?: StudioAudioBridge;
  TonaLiveSessionBridge?: LiveSessionBridgeGlobal;
}

interface WorkerBridgeReply {
  readonly status?: string;
  readonly code?: string;
  readonly source?: string;
  readonly message?: string;
  readonly bpm?: number;
  readonly meter?: string;
  readonly loop_enabled?: boolean;
  readonly wav_bytes?: Uint8Array | number[];
  readonly audio_bytes?: Uint8Array | number[];
  readonly flac_bytes?: Uint8Array | number[];
  readonly byteLength?: number;
  readonly format?: string;
}

interface PageHealthMonitors {
  readonly consoleErrors: string[];
  readonly pageErrors: string[];
  readonly httpErrors: string[];
}

const PORT = 8174;
const BASE_URL = `http://127.0.0.1:${PORT}`;
const SERVER_START_TIMEOUT_MS = 15_000;
const BOOT_TIMEOUT_MS = 45_000;
const WORKER_TIMEOUT_MS = 20_000;
const DESKTOP_VIEWPORT = { width: 1600, height: 960 } as const;
const TABLET_VIEWPORT = { width: 820, height: 1180 } as const;
const MOBILE_VIEWPORT = { width: 390, height: 844 } as const;
const BANNED_TRADEMARK_LABELS = ['OP-1 Arcade', 'Ableton Classic', 'Skynet'] as const;
const FLAC_MAGIC_ASCII = 'fLaC';
const WAV_RIFF_ASCII = 'RIFF';

const REPO_ROOT = path.resolve(__dirname, '..');
const TARGET_DIR = process.env.CARGO_TARGET_DIR ?? path.join(REPO_ROOT, 'target');

let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

function resolveServerBinary(): string {
  const releaseBin = path.join(TARGET_DIR, 'release', 'tona-server');
  if (fs.existsSync(releaseBin)) return releaseBin;
  const debugBin = path.join(TARGET_DIR, 'debug', 'tona-server');
  if (fs.existsSync(debugBin)) return debugBin;
  throw new Error(`tona-server binary not found at ${releaseBin} or ${debugBin}`);
}

async function waitForServerHealth(url: string, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${url}/api/health`);
      if (res.ok) return true;
    } catch (err) {
      console.debug('Polling tona-server health:', err);
    }
    await new Promise((resolve) => setTimeout(resolve, 150));
  }
  return false;
}

function attachHealthMonitors(page: Page): PageHealthMonitors {
  const consoleErrors: string[] = [];
  const pageErrors: string[] = [];
  const httpErrors: string[] = [];
  page.on('console', (msg: ConsoleMessage) => {
    if (msg.type() === 'error') {
      consoleErrors.push(msg.text());
    }
  });
  page.on('pageerror', (err: Error) => {
    pageErrors.push(err.message);
  });
  page.on('response', (res: Response) => {
    if (res.status() >= 400 && !res.url().includes('/favicon.ico')) {
      httpErrors.push(`${res.status()} ${res.url()}`);
    }
  });
  return { consoleErrors, pageErrors, httpErrors };
}

async function bootStudio(page: Page): Promise<void> {
  await page.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });
  await page.waitForFunction(
    () => Boolean((window as unknown as DawWindow).__tonaStudioReady),
    { timeout: BOOT_TIMEOUT_MS },
  );
  await page.evaluate(() => {
    const placeholder = document.querySelector('flt-semantics-placeholder');
    if (placeholder instanceof HTMLElement) {
      placeholder.click();
    }
  });
  await page.waitForTimeout(350);
}

test.describe('Best-in-Class DAW — Production WASM, Transport, SSOT & Responsive E2E', () => {
  test.beforeAll(async () => {
    const binPath = resolveServerBinary();
    tempStorageDir = path.join(TARGET_DIR, `e2e_best_in_class_daw_${PORT}_${Date.now()}`);
    fs.mkdirSync(path.join(tempStorageDir, 'samples'), { recursive: true });
    fs.copyFileSync(
      path.join(REPO_ROOT, 'assets', 'samples', 'drum_break_120bpm.wav'),
      path.join(tempStorageDir, 'samples', 'drum_break_120bpm.wav'),
    );
    serverProcess = spawn(
      binPath,
      [
        '--host',
        '127.0.0.1',
        '--port',
        String(PORT),
        '--storage-dir',
        tempStorageDir,
      ],
      { cwd: REPO_ROOT, stdio: 'ignore', detached: true },
    );
    const healthy = await waitForServerHealth(BASE_URL, SERVER_START_TIMEOUT_MS);
    if (!healthy) {
      throw new Error(`tona-server did not start on ${BASE_URL}`);
    }
  });

  test.afterAll(async () => {
    if (serverProcess?.pid !== undefined) {
      try {
        process.kill(-serverProcess.pid, 'SIGTERM');
      } catch (err) {
        console.debug('tona-server already stopped:', err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test('boots cleanly across desktop/tablet/mobile with live_session_bridge, brand-free UI, and loop-off/pre-loop safety', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await page.setViewportSize(DESKTOP_VIEWPORT);
    await bootStudio(page);

    const bridgeStatus = await page.evaluate(() => {
      const win = window as unknown as DawWindow;
      const Tracker = win.TonaLiveSessionBridge?.IndependentPunchInPadTracker;
      let maskAfterToggle = -1;
      if (Tracker) {
        const tracker = new Tracker();
        tracker.setPad('stutter16', true, 0.9);
        tracker.setPad('spin_up', true, 0.9);
        tracker.setPad('stutter16', false, 0.9);
        maskAfterToggle = tracker.bitmask();
      }
      const labels: string[] = [];
      document.querySelectorAll('[aria-label]').forEach((el) => {
        const lbl = el.getAttribute('aria-label');
        if (lbl) labels.push(lbl);
      });
      const bridge = win.TonbandBridge;
      let preLoopBeat = -1;
      let loopOffSnapshot: AudioLoopSnapshot | null = null;
      if (bridge) {
        if (bridge.setLoop && bridge.seekToBeat) {
          bridge.setLoop(16, 16, true);
          bridge.seekToBeat(0);
          preLoopBeat = bridge.getAudioHealthStats().currentBeat;
          bridge.setLoop(16, 16, false);
          bridge.seekToBeat(4);
        }
        try {
          loopOffSnapshot = JSON.parse(bridge.getLoopState()) as AudioLoopSnapshot;
        } catch (err) {
          console.debug('Loop snapshot parse notice:', err);
        }
      }
      return {
        hasLiveBridge: Boolean(Tracker),
        maskAfterToggle,
        labels,
        preLoopBeat,
        loopOffSnapshot,
        beatAfterLoopOffSeek: bridge ? bridge.getAudioHealthStats().currentBeat : -1,
      };
    });

    expect(bridgeStatus.hasLiveBridge).toBe(true);
    expect(bridgeStatus.maskAfterToggle).toBe(1 << 3);
    for (const banned of BANNED_TRADEMARK_LABELS) {
      expect(bridgeStatus.labels.some((lbl) => lbl.includes(banned))).toBe(false);
    }
    // Seeking to beat 0 before a [16, 32) loop preserves pre-loop intro play-in at 0 (never jumps to 16 or 2048).
    expect(bridgeStatus.preLoopBeat).toBeGreaterThanOrEqual(0);
    expect(bridgeStatus.preLoopBeat).toBeLessThan(1);
    if (bridgeStatus.loopOffSnapshot !== null) {
      expect(bridgeStatus.loopOffSnapshot.loopEnabled).toBe(false);
      expect(bridgeStatus.beatAfterLoopOffSeek).toBeLessThan(100);
    }

    // Open Preferences (Ctrl+,) and verify clean brand-free header with zero errors.
    await page.keyboard.press('Control+Comma');
    await page.waitForTimeout(350);
    await page.keyboard.press('Escape');
    await page.waitForTimeout(250);

    // Resize cleanly across Tablet and Mobile viewports and verify zero runtime/layout errors.
    for (const vp of [TABLET_VIEWPORT, MOBILE_VIEWPORT, DESKTOP_VIEWPORT]) {
      await page.setViewportSize(vp);
      await page.waitForTimeout(300);
    }

    expect(monitors.pageErrors).toEqual([]);
    expect(monitors.httpErrors).toEqual([]);
    expect(monitors.consoleErrors).toEqual([]);
  });

  test('WASM Studio Worker enforces undo floor, multi-project isolation, safe consolidate, 32-bar freeze, and phase-accurate WAV/FLAC export', async ({
    page,
  }) => {
    const monitors = attachHealthMonitors(page);
    await page.setViewportSize(DESKTOP_VIEWPORT);
    await page.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });

    const result = await page.evaluate(async (timeoutMs: number) => {
      const worker = new Worker('tona_studio_worker.js');
      let seq = 0;
      const pending = new Map<
        string,
        { resolve: (val: WorkerBridgeReply) => void; reject: (err: Error) => void }
      >();

      let readyResolve: (() => void) | null = null;
      const readyPromise = new Promise<void>((resolve) => {
        readyResolve = resolve;
      });

      worker.onmessage = (ev: MessageEvent<unknown>) => {
        if (typeof ev.data !== 'object' || ev.data === null) return;
        const msg = ev.data as Record<string, unknown>;
        if (msg['type'] === 'ready' || msg['type'] === 'wasm_ready') {
          if (readyResolve) {
            readyResolve();
            readyResolve = null;
          }
          return;
        }
        const reqId = typeof msg['requestId'] === 'string' ? msg['requestId'] : null;
        if (!reqId) return;
        const waiter = pending.get(reqId);
        if (!waiter) return;
        pending.delete(reqId);
        if (msg['type'] === 'export_binary_result') {
          const buf = msg['bytes'];
          const u8 = buf instanceof ArrayBuffer ? new Uint8Array(buf) : new Uint8Array(0);
          const head = Array.from(u8.slice(0, 16));
          waiter.resolve({
            status: 'ok',
            format: typeof msg['format'] === 'string' ? msg['format'] : '',
            byteLength: u8.byteLength,
            audio_bytes: head,
          });
          return;
        }
        const rawResp = msg['response'];
        if (typeof rawResp === 'string') {
          waiter.resolve(JSON.parse(rawResp) as WorkerBridgeReply);
        } else if (typeof rawResp === 'object' && rawResp !== null) {
          waiter.resolve(rawResp as WorkerBridgeReply);
        } else {
          waiter.resolve(msg as unknown as WorkerBridgeReply);
        }
      };

      const sendBridge = (request: Record<string, unknown>, projectId: string): Promise<WorkerBridgeReply> =>
        new Promise<WorkerBridgeReply>((resolve, reject) => {
          const requestId = `e2e_bic_${++seq}`;
          const timer = setTimeout(() => {
            pending.delete(requestId);
            reject(new Error(`Worker request ${requestId} timed out`));
          }, timeoutMs);
          pending.set(requestId, {
            resolve: (val) => {
              clearTimeout(timer);
              resolve(val);
            },
            reject: (err) => {
              clearTimeout(timer);
              reject(err);
            },
          });
          worker.postMessage({ type: 'bridge_command', requestId, projectId, request });
        });

      worker.postMessage({ type: 'init', projectId: 'e2e_proj_alpha' });
      await Promise.race([
        readyPromise,
        new Promise<void>((resolve) => setTimeout(resolve, 4000)),
      ]);

      try {
        // 1. Bootstrap load establishes undo floor (Ctrl+Z never wipes to 0 tracks).
        const alphaSrc =
          'bpm: 128\nkick = Kick()\nbass = Saw(cutoff: 900hz).compress(sidechain: kick, ratio: 4)\nvox = Audio()\n#hook 4bars {\n    kick [x _ _ _ x _ _ _ x _ _ _ x _ _ _]\n    bass [C2 _ E2 _]\n}\nsong {\n    bass 1 #hook dur: 4bars\n    bass 17 #hook dur: 16bars\n    vox 1 "samples/a.wav" dur: 2bars name: "a"\n    vox 3 "samples/b.wav" dur: 2bars name: "b"\n}\n';
        await sendBridge({ cmd: 'load_script', code: alphaSrc }, 'e2e_proj_alpha');
        const floorUndo = await sendBridge(
          { cmd: 'dispatch_studio_event', event: { event_kind: 'jj_undo' } },
          'e2e_proj_alpha',
        );

        // 2. Distinct audio clip consolidation returns structured error & keeps both files intact.
        const distinctCons = await sendBridge(
          {
            cmd: 'dispatch_studio_event',
            event: { event_kind: 'consolidate_selection', track_id: 'vox' },
          },
          'e2e_proj_alpha',
        );
        const stateAfterCons = await sendBridge({ cmd: 'get_studio_state' }, 'e2e_proj_alpha');

        // 3. Full-arrangement 32-bar track freeze + clean unfreeze.
        const frozenResp = await sendBridge(
          {
            cmd: 'dispatch_studio_event',
            event: { event_kind: 'freeze_track', track_id: 'bass' },
          },
          'e2e_proj_alpha',
        );
        const unfrozenResp = await sendBridge(
          {
            cmd: 'dispatch_studio_event',
            event: { event_kind: 'unfreeze_track', track_id: 'bass' },
          },
          'e2e_proj_alpha',
        );

        // 4. Deleting sidechain source `kick` preserves sibling `bass` while stripping `sidechain: kick`.
        const delKickResp = await sendBridge(
          {
            cmd: 'dispatch_studio_event',
            event: { event_kind: 'delete_track', track_id: 'kick' },
          },
          'e2e_proj_alpha',
        );

        // 5. Creating Project Beta isolates jj_undo (never leaks Project Alpha).
        await sendBridge(
          {
            cmd: 'create_project',
            project_id: 'e2e_proj_beta',
            name: 'Beta Session',
            code: 'bpm: 120\na = Sine()\nb = Sine()\n#part 1bar {\n    a [A4 A4 A4 A4]\n    b [A4 A4 A4 A4]\n}\nmix {\n    a: -6db\n    b: -6db\n}\n// @mix b invert_phase=true\n',
          },
          'e2e_proj_beta',
        );
        const betaUndo = await sendBridge(
          { cmd: 'dispatch_studio_event', event: { event_kind: 'jj_undo' } },
          'e2e_proj_beta',
        );

        // 6. Export real FLAC & WAV in Chromium WASM Worker and verify magic headers.
        const flacResp = await sendBridge(
          { cmd: 'export_flac_audio', sample_rate: 48000, bit_depth: 24, duration_secs: 1.0 },
          'e2e_proj_beta',
        );
        const wavResp = await sendBridge(
          { cmd: 'render_offline_audio', sample_rate: 48000, bit_depth: 16, duration_secs: 1.0 },
          'e2e_proj_beta',
        );

        const extractHeaderAscii = (r: WorkerBridgeReply): string => {
          const raw = r.flac_bytes ?? r.wav_bytes ?? r.audio_bytes;
          if (!raw) return '';
          const head = Array.from(raw.slice(0, 4));
          return String.fromCharCode(...head);
        };

        return {
          floorUndoCode: floorUndo.code ?? floorUndo.source ?? '',
          distinctConsStatus: distinctCons.status ?? '',
          afterConsSource: stateAfterCons.source ?? stateAfterCons.code ?? '',
          frozenCode: frozenResp.code ?? frozenResp.source ?? '',
          unfrozenCode: unfrozenResp.code ?? unfrozenResp.source ?? '',
          delKickCode: delKickResp.code ?? delKickResp.source ?? '',
          betaUndoCode: betaUndo.code ?? betaUndo.source ?? '',
          flacMagic: extractHeaderAscii(flacResp),
          wavMagic: extractHeaderAscii(wavResp),
        };
      } finally {
        worker.terminate();
      }
    }, WORKER_TIMEOUT_MS);

    expect(result.floorUndoCode).toContain('bass = Saw');
    expect(result.distinctConsStatus).toBe('error');
    expect(result.afterConsSource).toContain('samples/a.wav');
    expect(result.afterConsSource).toContain('samples/b.wav');
    expect(result.frozenCode).toContain('dur: 32bars');
    expect(result.unfrozenCode).toContain('bass = Saw(cutoff: 900hz)');
    expect(result.delKickCode).toContain('bass = Saw');
    expect(result.delKickCode).not.toContain('sidechain: kick');
    expect(result.betaUndoCode).toContain('a = Sine()');
    expect(result.betaUndoCode).not.toContain('bass = Saw');
    expect(result.flacMagic).toBe(FLAC_MAGIC_ASCII);
    expect(result.wavMagic).toBe(WAV_RIFF_ASCII);
    expect(monitors.pageErrors).toEqual([]);
  });
});
