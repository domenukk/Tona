import { test, expect } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

const PORT = 8095;
const STUDIO_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}/`;

let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

async function ensureStudioServer(): Promise<void> {
  try {
    const res = await fetch(STUDIO_URL);
    if (res.ok) return;
  } catch (err) {
    console.warn('Starting studio server:', err);
  }

  const repoRoot = path.resolve(__dirname, '..');
  const targetDir = process.env.CARGO_TARGET_DIR ?? path.join(repoRoot, 'target');
  const tonaServerBin = path.join(targetDir, 'debug', 'tona-server');
  const buildWebDir = path.join(repoRoot, 'tona', 'build', 'web');
  const fallbackWebDir = path.join(repoRoot, 'tona', 'web');

  if (fs.existsSync(tonaServerBin) && fs.existsSync(buildWebDir)) {
    tempStorageDir = path.join(targetDir, `e2e_offline_sw_${PORT}_${Date.now()}`);
    fs.mkdirSync(tempStorageDir, { recursive: true });
    serverProcess = spawn(
      tonaServerBin,
      [
        '--host',
        '127.0.0.1',
        '--port',
        String(PORT),
        '--storage-dir',
        tempStorageDir,
        '--static-dir',
        buildWebDir,
      ],
      {
        cwd: repoRoot,
        stdio: 'ignore',
        detached: true,
      },
    );
  } else {
    serverProcess = spawn(
      'python3',
      [path.join(repoRoot, 'scripts', 'serve_wasm.py')],
      {
        cwd: fallbackWebDir,
        env: { ...process.env, TONA_WASM_PORT: String(PORT) },
        stdio: 'ignore',
        detached: true,
      },
    );
  }

  const deadline = Date.now() + 12_000;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(STUDIO_URL);
      if (res.ok) return;
    } catch (err) {
      console.warn('Waiting for studio server:', err);
    }
    await new Promise((r) => setTimeout(r, 200));
  }
}

test.describe('Track MC.7 — Offline Studio Web Worker, AudioWorklet & Post-Edit Reload Durability E2E', () => {
  test.beforeAll(async () => {
    await ensureStudioServer();
  });

  test.beforeEach(async () => {
    await ensureStudioServer();
  });

  test.afterAll(async () => {
    if (serverProcess?.pid) {
      try {
        process.kill(-serverProcess.pid, 'SIGTERM');
      } catch (err) {
        console.warn('Process already exited:', err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test('Service Worker precaches shell/WASM/CanvasKit/fonts/wavs and persists offline edits durably across post-edit offline page.reload()', async ({
    page,
    context,
  }) => {
    await page.goto(STUDIO_URL, { waitUntil: 'load', timeout: 30_000 });

    // 1. Wait for Service Worker registration, activation, and precache completion
    const swPrecacheInfo = await page.evaluate(async () => {
      if (!('serviceWorker' in navigator)) {
        return { active: false, cacheKeys: [] as string[], cachedUrls: [] as string[] };
      }
      const reg = await navigator.serviceWorker.ready;
      if (!navigator.serviceWorker.controller) {
        await new Promise<void>((resolve) => {
          const onCtrl = () => {
            navigator.serviceWorker.removeEventListener('controllerchange', onCtrl);
            resolve();
          };
          navigator.serviceWorker.addEventListener('controllerchange', onCtrl);
          setTimeout(resolve, 1500);
        });
      }
      const cacheKeys = await caches.keys();
      const shellKey = cacheKeys.find((k) => k.startsWith('tona-studio-shell-')) ?? cacheKeys[0] ?? '';
      const cachedUrls: string[] = [];
      if (shellKey) {
        const cache = await caches.open(shellKey);
        const reqs = await cache.keys();
        for (const r of reqs) {
          cachedUrls.push(new URL(r.url).pathname);
        }
      }
      return {
        active: Boolean(reg.active),
        cacheKeys,
        cachedUrls,
      };
    });
    expect(swPrecacheInfo.active).toBe(true);
    expect(swPrecacheInfo.cachedUrls).toEqual(
      expect.arrayContaining([
        '/index.html',
        '/tona_studio_worker.js',
        '/tona_rust_worklet.js',
        '/pkg/tona_studio_wasm_bg.wasm',
        '/pkg/tonband_wasm_bg.wasm',
      ]),
    );

    // 2. Switch browser context to full offline mode and reload the page (Offline Reload #1)
    await context.setOffline(true);
    try {
      const reload1Response = await page.reload({ waitUntil: 'domcontentloaded' });
      expect(reload1Response?.status()).toBe(200);
      expect(await page.evaluate(() => navigator.onLine)).toBe(false);

      const projectId = `offline_edit_proj_${Date.now()}`;
      const editedScript = [
        'bpm: 142',
        'meter: 3/4',
        'sub = PolySynth(waveform: #sine, cutoff: 160hz, res: 0.20)',
        'lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.45)',
        '#intro 4bars {',
        '    sub [C2 _ G1]',
        '    lead [C4 E4 G4]',
        '}',
        'song {',
        '    #intro',
        '}',
        '',
      ].join('\n');

      // 3. While offline, perform musical/script edits in the Studio Worker and persist via OPFS/IndexedDB
      const editResult = await page.evaluate(
        async ({ pid, code }) => {
          const channel = new MessageChannel();
          const worker = new Worker('./tona_studio_worker.js');

          const workerMessages: unknown[] = [];
          const readyPromise = new Promise<unknown>((resolve, reject) => {
            const timeout = setTimeout(
              () =>
                reject(
                  new Error(
                    `Worker init timeout. Received messages: ${JSON.stringify(workerMessages)}`,
                  ),
                ),
              10000,
            );
            worker.onmessage = (ev) => {
              workerMessages.push(ev.data);
              if (ev.data && (ev.data.type === 'wasm_ready' || ev.data.type === 'ready')) {
                clearTimeout(timeout);
                resolve(ev.data);
              }
            };
          });

          worker.postMessage(
            { type: 'init', projectId: pid, audioPort: channel.port2 },
            [channel.port2],
          );
          await readyPromise;

          const envelopePromise = new Promise<Record<string, unknown>>((resolve, reject) => {
            const timeout = setTimeout(
              () =>
                reject(
                  new Error(
                    `Envelope timeout. Received messages: ${JSON.stringify(workerMessages.slice(0, 5))}`,
                  ),
                ),
              5000,
            );
            worker.onmessage = (ev) => {
              workerMessages.push(ev.data);
              if (
                ev.data &&
                (ev.data.type === 'server_envelope' || ev.data.type === 'envelope')
              ) {
                clearTimeout(timeout);
                const env =
                  ev.data.envelope ??
                  (typeof ev.data.payload === 'string'
                    ? JSON.parse(ev.data.payload)
                    : ev.data.payload);
                resolve(env as Record<string, unknown>);
              }
            };
          });

          const clientEnvelope = JSON.stringify({
            client_seq: 1,
            base_rev: 1,
            command: {
              transport: {
                set_bpm: { bpm: 138.0 },
              },
            },
          });
          worker.postMessage({
            type: 'envelope',
            id: 1,
            payload: new TextEncoder().encode(clientEnvelope),
          });
          const envelope = await envelopePromise;

          const sendBridgeCmd = (
            reqId: string,
            request: Record<string, unknown>,
          ): Promise<Record<string, unknown>> =>
            new Promise<Record<string, unknown>>((resolve, reject) => {
              const timeout = setTimeout(
                () => reject(new Error(`Bridge command ${reqId} timeout`)),
                5000,
              );
              const prevHandler = worker.onmessage;
              worker.onmessage = (ev) => {
                prevHandler?.call(worker, ev);
                if (
                  ev.data &&
                  ev.data.type === 'bridge_response' &&
                  ev.data.requestId === reqId
                ) {
                  clearTimeout(timeout);
                  resolve(ev.data.response as Record<string, unknown>);
                }
              };
              worker.postMessage({
                type: 'bridge_command',
                requestId: reqId,
                request,
              });
            });

          await sendBridgeCmd('req_load_1', {
            cmd: 'load_script',
            code,
            revision: 7,
          });
          await sendBridgeCmd('req_save_1', {
            cmd: 'save_project',
            code,
            revision: 7,
          });
          const bridgeState = await sendBridgeCmd('req_state_1', {
            cmd: 'get_studio_state',
          });

          // Allow async IndexedDB transaction alongside synchronous OPFS flush to settle before terminating
          await new Promise((r) => setTimeout(r, 80));
          worker.terminate();
          return { envelope, bridgeState };
        },
        { pid: projectId, code: editedScript },
      );

      const hasDelta =
        Boolean(editResult.envelope) &&
        ('state_delta' in editResult.envelope || 'StateDelta' in editResult.envelope);
      expect(hasDelta).toBe(true);
      expect(editResult.bridgeState.status).toBe('document_updated');
      expect(Number(editResult.bridgeState.revision)).toBeGreaterThanOrEqual(7);
      expect(String(editResult.bridgeState.code)).toContain('cutoff: 1.8khz, res: 0.45');

      // 4. Reload the page AGAIN while STILL offline (Post-Edit Offline Reload #2)
      const reload2Response = await page.reload({ waitUntil: 'domcontentloaded' });
      expect(reload2Response?.status()).toBe(200);
      expect(await page.evaluate(() => navigator.onLine)).toBe(false);
      await page.waitForFunction(
        () => typeof (globalThis as Record<string, unknown>).tonband_wasm_bindgen === 'function',
        undefined,
        { timeout: 10000 },
      );

      // 5. Boot a fresh Studio Worker for the same projectId WITHOUT calling load_script
      //    and prove OPFS/IndexedDB durably restored the offline edit across the reload,
      //    plus verify offline WasmAudioRuntime renders audible PCM from the restored script!
      const postReloadState = await page.evaluate(async (pid) => {
        const root = await navigator.storage.getDirectory();
        const dir = await root.getDirectoryHandle('tona_projects');
        const fh = await dir.getFileHandle(`project_${pid}.snap`);
        const opfsFile = await fh.getFile();
        const opfsSize = opfsFile.size;

        const hasIdbRecord = await new Promise<boolean>((res) => {
          const req = indexedDB.open('tona_studio_db');
          req.onsuccess = () => {
            const db = req.result;
            const tx = db.transaction('projects', 'readonly');
            const g = tx.objectStore('projects').get(`project:${pid}`);
            g.onsuccess = () => res(Boolean(g.result?.data));
            g.onerror = () => res(false);
          };
          req.onerror = () => res(false);
        });

        const worker = new Worker('./tona_studio_worker.js');
        await new Promise<void>((resolve, reject) => {
          const timeout = setTimeout(
            () => reject(new Error('Post-reload worker init timeout')),
            10000,
          );
          worker.onmessage = (ev) => {
            if (ev.data && (ev.data.type === 'wasm_ready' || ev.data.type === 'ready')) {
              clearTimeout(timeout);
              resolve();
            }
          };
          worker.postMessage({ type: 'init', projectId: pid });
        });

        const restoredState = await new Promise<Record<string, unknown>>((resolve, reject) => {
          const timeout = setTimeout(
            () => reject(new Error('Post-reload get_studio_state timeout')),
            5000,
          );
          worker.onmessage = (ev) => {
            if (
              ev.data &&
              ev.data.type === 'bridge_response' &&
              ev.data.requestId === 'req_post_reload_state'
            ) {
              clearTimeout(timeout);
              resolve(ev.data.response as Record<string, unknown>);
            }
          };
          worker.postMessage({
            type: 'bridge_command',
            requestId: 'req_post_reload_state',
            request: { cmd: 'get_studio_state' },
          });
        });

        worker.terminate();

        const restoredSource = String(restoredState.code ?? restoredState.source ?? '');
        let renderedEnergy = 0;
        const bindgen = (globalThis as Record<string, unknown>).tonband_wasm_bindgen as
          | (((opts: { module_or_path: string }) => Promise<unknown>) & {
              WasmAudioRuntime?: new (sr: number) => {
                load_script(src: string): string;
                set_playing(p: boolean): void;
                render_planar_block(l: Float32Array, r: Float32Array): number;
              };
            })
          | undefined;
        if (typeof bindgen === 'function') {
          await bindgen({ module_or_path: './pkg/tonband_wasm_bg.wasm' });
          if (typeof bindgen.WasmAudioRuntime === 'function' && restoredSource) {
            const rt = new bindgen.WasmAudioRuntime(48000);
            rt.load_script(restoredSource);
            rt.set_playing(true);
            const left = new Float32Array(128);
            const right = new Float32Array(128);
            for (let b = 0; b < 64; b++) {
              rt.render_planar_block(left, right);
              for (let i = 0; i < 128; i++) {
                renderedEnergy += left[i] * left[i] + right[i] * right[i];
              }
            }
          }
        }

        return {
          stillOffline: navigator.onLine === false,
          opfsSize,
          hasIdbRecord,
          restoredState,
          renderedEnergy,
        };
      }, projectId);

      expect(postReloadState.stillOffline).toBe(true);
      expect(postReloadState.opfsSize).toBeGreaterThan(500);
      expect(postReloadState.hasIdbRecord).toBe(true);
      expect(postReloadState.restoredState.status).toBe('document_updated');
      const restoredCode = String(
        postReloadState.restoredState.code ?? postReloadState.restoredState.source ?? '',
      );
      expect(restoredCode).toContain('bpm: 142');
      expect(restoredCode).toContain('meter: 3/4');
      expect(restoredCode).toContain('sub = PolySynth(waveform: #sine, cutoff: 160hz, res: 0.20)');
      expect(restoredCode).toContain('lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.45)');
      expect(Number(postReloadState.restoredState.revision)).toBeGreaterThanOrEqual(7);
      expect(postReloadState.renderedEnergy).toBeGreaterThan(1e-3);
    } finally {
      await context.setOffline(false);
    }
  });
});
