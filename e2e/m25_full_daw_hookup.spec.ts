import { test, expect } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

let PORT = 8107;
let BASE_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}`;
let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

function buildPcm16MonoSineWav(
  sampleRate: number,
  frameCount: number,
  frequencyHz: number,
  amplitude: number,
): Uint8Array {
  const dataByteLen = frameCount * 2;
  const totalLen = 44 + dataByteLen;
  const buf = new ArrayBuffer(totalLen);
  const view = new DataView(buf);
  const writeAscii = (offset: number, s: string): void => {
    for (let i = 0; i < s.length; i++) view.setUint8(offset + i, s.charCodeAt(i));
  };
  writeAscii(0, 'RIFF');
  view.setUint32(4, totalLen - 8, true);
  writeAscii(8, 'WAVE');
  writeAscii(12, 'fmt ');
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  writeAscii(36, 'data');
  view.setUint32(40, dataByteLen, true);
  for (let i = 0; i < frameCount; i++) {
    const sample = Math.sin((2.0 * Math.PI * frequencyHz * i) / sampleRate) * amplitude;
    const pcm16 = Math.max(-32768, Math.min(32767, Math.round(sample * 32767)));
    view.setInt16(44 + i * 2, pcm16, true);
  }
  return new Uint8Array(buf);
}

async function ensureLiveStudioServer(): Promise<void> {
  try {
    const res = await fetch(`${BASE_URL}/api/health`);
    if (res.ok) return;
  } catch (err) {
    console.warn('Starting M25 live studio server:', err);
  }
  const repoRoot = path.resolve(__dirname, '..');
  const targetDir = process.env.CARGO_TARGET_DIR ?? path.join(repoRoot, 'target');
  const binPath = path.join(targetDir, 'debug', 'tona-server');
  const buildWebDir = path.join(repoRoot, 'tona', 'build', 'web');
  const webDir = fs.existsSync(buildWebDir) ? buildWebDir : path.join(repoRoot, 'tona', 'web');

  tempStorageDir = path.join(targetDir, `e2e_m25_storage_${PORT}_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });

  serverProcess = spawn(
    binPath,
    ['--host', '127.0.0.1', '--port', String(PORT), '--storage-dir', tempStorageDir, '--static-dir', webDir],
    { cwd: repoRoot, stdio: 'ignore', detached: true },
  );

  const deadline = Date.now() + 15_000;
  let lastProbeError = 'not probed';
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${BASE_URL}/api/health`);
      if (res.ok) return;
      lastProbeError = `HTTP ${res.status}`;
    } catch (err) {
      lastProbeError = err instanceof Error ? err.message : String(err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`tona-server at ${BASE_URL} did not start within 15s (${lastProbeError})`);
}

test.describe('M25 Full DAW Hookup Browser E2E Suite', () => {
  test.describe.configure({ mode: 'serial' });

  test.beforeAll(async ({}, testInfo) => {
    PORT = 8107 + testInfo.parallelIndex;
    BASE_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}`;
    await ensureLiveStudioServer();
  });

  test.beforeEach(async () => {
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

  test('1. #s=<hash> deep-link session isolation across /ws/session/<hash>, /api/tona/command, /api/samples/upload, and /api/tona/render', async ({
    browser,
  }) => {
    const contextA = await browser.newContext();
    const contextB = await browser.newContext();
    const pageA = await contextA.newPage();
    const pageB = await contextB.newPage();
    try {
      await Promise.all([
        pageA.goto(`${BASE_URL}/#s=m25e2esess01`, { waitUntil: 'load', timeout: 30_000 }),
        pageB.goto(`${BASE_URL}/#s=m25e2esess02`, { waitUntil: 'load', timeout: 30_000 }),
      ]);
      const wavBytes = Array.from(buildPcm16MonoSineWav(44_100, 22_050, 880.0, 0.85));

      const sessionAResult = await pageA.evaluate(
        async ({ port, wav }) => {
          const sessionId = 'm25e2esess01';
          const codeA = 'bpm: 138\ntone_a = Audio("m25_sess01_tone.wav")\n#intro 4bars {\n    tone_a [x _ _ _]\n}\n';
          await new Promise<void>((resolve, reject) => {
            const ws = new WebSocket(`ws://127.0.0.1:${port}/ws/session/${sessionId}`);
            const timer = setTimeout(() => reject(new Error('WS session A timeout')), 8_000);
            let sentEdit = false;
            ws.onopen = () =>
              ws.send(JSON.stringify({ type: 'join', peer_id: 'peer_m25_a', display_name: 'M25 Peer A', color_hex: '#00E5FF' }));
            ws.onmessage = (ev) => {
              const msg = JSON.parse(String(ev.data)) as {
                type?: string;
                session?: { revision?: number; source?: string };
              };
              if (msg.type === 'session_state' && !sentEdit) {
                sentEdit = true;
                const prevSource = msg.session?.source ?? '';
                const baseRev = msg.session?.revision ?? 1;
                const endByte = new TextEncoder().encode(prevSource).length;
                ws.send(
                  JSON.stringify({
                    type: 'surgical_edit',
                    op: {
                      peer_id: 'peer_m25_a',
                      base_revision: baseRev,
                      start_byte: 0,
                      end_byte: endByte,
                      replacement_text: codeA,
                      description: 'Set M25 session A script',
                    },
                  }),
                );
              } else if (msg.type === 'edit_applied') {
                clearTimeout(timer);
                ws.close();
                resolve();
              }
            };
            ws.onerror = () => (clearTimeout(timer), reject(new Error('WS session A error')));
          });

          const uploadRes = await fetch('/api/samples/upload?name=m25_sess01_tone.wav', {
            method: 'POST',
            headers: { 'Content-Type': 'audio/wav', 'X-Tona-Session-Id': sessionId },
            body: new Uint8Array(wav),
          });
          const uploadJson = (await uploadRes.json()) as { status?: string; session_id?: string };
          const stateRes = await fetch('/api/tona/command', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json', 'X-Tona-Session-Id': sessionId },
            body: JSON.stringify({ cmd: 'get_studio_state' }),
          });
          const stateJson = (await stateRes.json()) as { code?: string };
          const renderRes = await fetch('/api/tona/render', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json', 'X-Tona-Session-Id': sessionId },
            body: JSON.stringify({ duration: 0.75 }),
          });
          const renderJson = (await renderRes.json()) as {
            status?: string;
            session_id?: string;
            left_peak?: number;
            right_peak?: number;
          };
          return {
            hash: window.location.hash,
            uploadStatus: uploadJson.status,
            uploadSessionId: uploadJson.session_id,
            code: stateJson.code ?? '',
            renderStatus: renderJson.status,
            renderSessionId: renderJson.session_id,
            maxPeak: Math.max(renderJson.left_peak ?? 0, renderJson.right_peak ?? 0),
          };
        },
        { port: PORT, wav: wavBytes },
      );

      const sessionBResult = await pageB.evaluate(async (port) => {
        const sessionId = 'm25e2esess02';
        const codeB = 'bpm: 96\nlead_b = Saw(cutoff: 1200hz)\n#intro 4bars {\n    lead_b [C4 _ E4 _]\n}\n';
        await new Promise<void>((resolve, reject) => {
          const ws = new WebSocket(`ws://127.0.0.1:${port}/ws/session/${sessionId}`);
          const timer = setTimeout(() => reject(new Error('WS session B timeout')), 8_000);
          let sentEdit = false;
          ws.onopen = () =>
            ws.send(JSON.stringify({ type: 'join', peer_id: 'peer_m25_b', display_name: 'M25 Peer B', color_hex: '#FF6D00' }));
          ws.onmessage = (ev) => {
            const msg = JSON.parse(String(ev.data)) as {
              type?: string;
              session?: { revision?: number; source?: string };
            };
            if (msg.type === 'session_state' && !sentEdit) {
              sentEdit = true;
              const prevSource = msg.session?.source ?? '';
              const baseRev = msg.session?.revision ?? 1;
              const endByte = new TextEncoder().encode(prevSource).length;
              ws.send(
                JSON.stringify({
                  type: 'surgical_edit',
                  op: {
                    peer_id: 'peer_m25_b',
                    base_revision: baseRev,
                    start_byte: 0,
                    end_byte: endByte,
                    replacement_text: codeB,
                    description: 'Set M25 session B script',
                  },
                }),
              );
            } else if (msg.type === 'edit_applied') {
              clearTimeout(timer);
              ws.close();
              resolve();
            }
          };
          ws.onerror = () => (clearTimeout(timer), reject(new Error('WS session B error')));
        });
        const stateBJson = (await (
          await fetch('/api/tona/command', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json', 'X-Tona-Session-Id': sessionId },
            body: JSON.stringify({ cmd: 'get_studio_state' }),
          })
        ).json()) as { code?: string };
        const defaultJson = (await (
          await fetch('/api/tona/command', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json', 'X-Tona-Session-Id': 'default00001' },
            body: JSON.stringify({ cmd: 'get_studio_state' }),
          })
        ).json()) as { code?: string };
        return { hash: window.location.hash, codeB: stateBJson.code ?? '', defaultCode: defaultJson.code ?? '' };
      }, PORT);

      expect(sessionAResult.hash).toBe('#s=m25e2esess01');
      expect(sessionAResult.uploadStatus).toBe('ok');
      expect(sessionAResult.uploadSessionId).toBe('m25e2esess01');
      expect(sessionAResult.code).toContain('m25_sess01_tone.wav');
      expect(sessionAResult.code).toContain('bpm: 138');
      expect(sessionAResult.renderStatus).toBe('success');
      expect(sessionAResult.renderSessionId).toBe('m25e2esess01');
      expect(sessionAResult.maxPeak).toBeGreaterThan(0.05);
      expect(sessionBResult.hash).toBe('#s=m25e2esess02');
      expect(sessionBResult.codeB).toContain('bpm: 96');
      expect(sessionBResult.codeB).not.toContain('m25_sess01_tone.wav');
      expect(sessionBResult.defaultCode).not.toContain('m25_sess01_tone.wav');
      expect(sessionBResult.defaultCode).not.toContain('lead_b');
    } finally {
      await contextA.close();
      await contextB.close();
    }
  });

  test('2. Web TonbandBridge + WasmStudioWorker AUDIO_WORKLET_PORT & custom .wav sample persistence across page reload', async ({
    page,
  }) => {
    await page.goto(`${BASE_URL}/#s=m25e2eworker01`, { waitUntil: 'load', timeout: 30_000 });
    await page.waitForFunction(
      () =>
        typeof (window as unknown as { TonbandBridge?: { takeStudioWorkerAudioPort?: unknown } })
          .TonbandBridge?.takeStudioWorkerAudioPort === 'function',
      null,
      { timeout: 15_000 },
    );
    const wavBytes = Array.from(buildPcm16MonoSineWav(48_000, 4_800, 660.0, 0.75));

    const firstPass = await page.evaluate(async (wav) => {
      const channel = new MessageChannel();
      const portMessages: Array<{ type?: string; sampleName?: string }> = [];
      channel.port1.onmessage = (ev) => {
        const raw = typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data;
        if (raw && typeof raw === 'object') portMessages.push(raw as { type?: string; sampleName?: string });
      };
      channel.port1.start();
      const worker = new Worker('./tona_studio_worker.js');
      await new Promise<void>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('Worker init timeout')), 12_000);
        worker.onmessage = (ev) => {
          const msg = typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data;
          if (msg?.type === 'wasm_ready') (clearTimeout(t), resolve());
        };
        worker.postMessage(
          { type: 'init', wasmUrl: './pkg/tona_studio_wasm_bg.wasm', projectId: 'm25e2eworker01', audioPort: channel.port2 },
          [channel.port2],
        );
      });
      const pyramidResp = await new Promise<{ status?: string; total_frames?: number }>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('load_custom_sample_wav timeout')), 10_000);
        worker.onmessage = (ev) => {
          const msg = typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data;
          if (msg?.requestId === 'req_m25_wav') {
            clearTimeout(t);
            resolve((msg.response ?? msg.payload ?? msg) as { status?: string; total_frames?: number });
          }
        };
        worker.postMessage({
          type: 'bridge_command',
          requestId: 'req_m25_wav',
          request: { cmd: 'load_custom_sample_wav', sample_name: 'm25_persisted_hookup.wav', wav_bytes: wav },
        });
      });
      await new Promise((r) => setTimeout(r, 350));
      worker.terminate();
      channel.port1.close();
      return {
        status: pyramidResp.status,
        totalFrames: pyramidResp.total_frames ?? 0,
        forwardedOverAudioPort: portMessages.some(
          (m) => m.type === 'load_sample_pcm' && m.sampleName === 'm25_persisted_hookup.wav',
        ),
      };
    }, wavBytes);

    expect(firstPass.status).toBe('waveform_pyramid_ready');
    expect(firstPass.totalFrames).toBeGreaterThan(1000);
    expect(firstPass.forwardedOverAudioPort).toBe(true);

    await page.reload({ waitUntil: 'load', timeout: 30_000 });
    const afterReload = await page.evaluate(async () => {
      const channel = new MessageChannel();
      const portMessages: Array<{ type?: string; sampleName?: string }> = [];
      channel.port1.onmessage = (ev) => {
        const raw = typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data;
        if (raw && typeof raw === 'object') portMessages.push(raw as { type?: string; sampleName?: string });
      };
      channel.port1.start();
      const worker = new Worker('./tona_studio_worker.js');
      await new Promise<void>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('Worker reload init timeout')), 12_000);
        worker.onmessage = (ev) => {
          const msg = typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data;
          if (msg?.type === 'wasm_ready') (clearTimeout(t), resolve());
        };
        worker.postMessage(
          { type: 'init', wasmUrl: './pkg/tona_studio_wasm_bg.wasm', projectId: 'm25e2eworker01', audioPort: channel.port2 },
          [channel.port2],
        );
      });
      const cachedResp = await new Promise<{ status?: string; total_frames?: number }>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('Cached sample lookup timeout')), 10_000);
        worker.onmessage = (ev) => {
          const msg = typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data;
          if (msg?.requestId === 'req_m25_verify') {
            clearTimeout(t);
            resolve((msg.response ?? msg.payload ?? msg) as { status?: string; total_frames?: number });
          }
        };
        worker.postMessage({
          type: 'bridge_command',
          requestId: 'req_m25_verify',
          request: { cmd: 'get_mipmap_waveform_pyramid', sample_name: 'm25_persisted_hookup.wav' },
        });
      });
      await new Promise((r) => setTimeout(r, 200));
      worker.terminate();
      channel.port1.close();
      return {
        status: cachedResp.status,
        totalFrames: cachedResp.total_frames ?? 0,
        rehydratedOverAudioPort: portMessages.some(
          (m) => m.type === 'load_sample_pcm' && m.sampleName === 'm25_persisted_hookup.wav',
        ),
      };
    });

    expect(afterReload.status).toBe('waveform_pyramid_ready');
    expect(afterReload.totalFrames).toBeGreaterThan(1000);
    expect(afterReload.rehydratedOverAudioPort).toBe(true);
  });

  test('3. Multi-MB WAV export uses Blob + URL.createObjectURL (blob:...) instead of 2 MB-limited data: base64 URI', async ({
    page,
  }) => {
    await page.goto(`${BASE_URL}/#s=m25e2eblob01`, { waitUntil: 'load', timeout: 30_000 });
    await page.waitForFunction(
      () =>
        typeof (
          window as unknown as { __tonaTriggerWebDownload?: (n: string, b: Uint8Array, m: string) => string }
        ).__tonaTriggerWebDownload === 'function',
      null,
      { timeout: 30_000 },
    );

    const blobCheck = await page.evaluate(() => {
      const capturedBlobs: Array<{ size: number; type: string; url: string }> = [];
      const clickedAnchors: Array<{ href: string; download: string }> = [];
      const origCreateObjectUrl = URL.createObjectURL.bind(URL);
      const origAnchorClick = HTMLAnchorElement.prototype.click;
      URL.createObjectURL = (obj: Blob | MediaSource): string => {
        const url = origCreateObjectUrl(obj);
        if (obj instanceof Blob) capturedBlobs.push({ size: obj.size, type: obj.type, url });
        return url;
      };
      HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement): void {
        clickedAnchors.push({ href: this.href, download: this.download });
      };
      try {
        const totalBytes = 2_600_044;
        const wavPayload = new Uint8Array(totalBytes);
        wavPayload.set([0x52, 0x49, 0x46, 0x46], 0);
        wavPayload.set([0x57, 0x41, 0x56, 0x45], 8);
        const trigger = (
          window as unknown as { __tonaTriggerWebDownload: (n: string, b: Uint8Array, m: string) => string }
        ).__tonaTriggerWebDownload;
        const returnedUrl = trigger('m25_master_export.wav', wavPayload, 'audio/wav');
        return { returnedUrl, capturedBlobs, clickedAnchors };
      } finally {
        URL.createObjectURL = origCreateObjectUrl;
        HTMLAnchorElement.prototype.click = origAnchorClick;
      }
    });

    expect(blobCheck.capturedBlobs.length).toBe(1);
    expect(blobCheck.capturedBlobs[0].size).toBe(2_600_044);
    expect(blobCheck.capturedBlobs[0].type).toBe('audio/wav');
    expect(blobCheck.returnedUrl.startsWith('blob:')).toBe(true);
    expect(blobCheck.returnedUrl.startsWith('data:')).toBe(false);
    expect(blobCheck.clickedAnchors.length).toBe(1);
    expect(blobCheck.clickedAnchors[0].href).toBe(blobCheck.returnedUrl);
    expect(blobCheck.clickedAnchors[0].download).toBe('m25_master_export.wav');
  });
});
