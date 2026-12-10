import { test, expect } from '@playwright/test';
import { spawn, type ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';
import {
  ensureTonbandWasmScriptLoaded,
  type TonbandWasmGlobalScope,
} from './tonband_wasm_helper';

let PORT = 8098;
let BASE_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}`;

let serverProcess: ChildProcess | null = null;
let tempStorageDir = '';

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

  tempStorageDir = path.join(targetDir, `e2e_full_${PORT}_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });

  serverProcess = spawn(
    binPath,
    ['--host', '127.0.0.1', '--port', String(PORT), '--storage-dir', tempStorageDir, '--static-dir', webDir],
    { cwd: repoRoot, stdio: 'ignore', detached: true },
  );

  const deadline = Date.now() + 15_000;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${BASE_URL}/api/health`);
      if (res.ok) return;
    } catch (err) {
      console.warn('Waiting for live studio server:', err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`tona-server at ${BASE_URL} did not start within 15s`);
}

test.describe('Full End-to-End Studio Verification Suite (Audio, AST, Clips, Loop, Sampler, Collab)', () => {
  test.beforeAll(async ({}, testInfo) => {
    PORT = 8098 + testInfo.parallelIndex;
    BASE_URL = process.env.TONA_STUDIO_URL ?? `http://127.0.0.1:${PORT}`;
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

  test('1. WasmAudioRuntime in-browser multi-round looping, sampler slice playback, cross-track clip move audio diff, and live node parameter modulation', async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));

    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });
    await ensureTonbandWasmScriptLoaded(page);

    const wasmAudioResult = await page.evaluate(async () => {
      const bg = (globalThis as unknown as TonbandWasmGlobalScope).tonband_wasm_bindgen;
      if (!bg) throw new Error('tonband_wasm_bindgen missing on globalThis');
      await bg('/pkg/tonband_wasm_bg.wasm');

      const sr = 48000;
      const rt = new bg.WasmAudioRuntime(sr);

      const scriptLead = `
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 2600hz, gain: 0.8)
lead > out
sub = PolySynth(waveform: #sine, cutoff: 180hz, gain: 0.8)
sub > out
chop = Sample("drum_break_120bpm.wav").slice(16)
chop > out

#main 1bar {
    lead [C4 E4 G4 B4]
    chop [0 1 2 3]
}

song {
    loop 1..2
    marker 1 "MainLoop"
    entry 1
    1..2 #main
    lead 1 #main from: 0bars dur: 1bar
    chop 1 #main from: 0bars dur: 1bar
}
`;
      const summary = JSON.parse(rt.load_script(scriptLead));
      rt.set_playing(true);

      const framesPerRound = sr * 2; // 4 beats at 120 BPM = 2.0s
      const blockSize = 128;
      const blocksPerRound = Math.floor(framesPerRound / blockSize);

      const roundEnergies: number[] = [];
      const round1Samples: number[] = [];

      for (let round = 0; round < 4; round++) {
        let energy = 0;
        for (let b = 0; b < blocksPerRound; b++) {
          const out: Float32Array = rt.render_interleaved_block(blockSize);
          for (let i = 0; i < out.length; i++) {
            energy += out[i] * out[i];
            if (round === 0 && round1Samples.length < 4096) {
              round1Samples.push(out[i]);
            }
          }
        }
        roundEnergies.push(energy);
      }

      // Move clip from lead to sub and verify rendered audio changes
      const scriptSub = `
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 2600hz, gain: 0.8)
lead > out
sub = PolySynth(waveform: #sine, cutoff: 180hz, gain: 0.8)
sub > out
chop = Sample("drum_break_120bpm.wav").slice(16)
chop > out

#main 1bar {
    sub [C2 E2 G2 B2]
    chop [0 1 2 3]
}

song {
    loop 1..2
    marker 1 "MainLoop"
    entry 1
    1..2 #main
    sub 1 #main from: 0bars dur: 1bar
    chop 1 #main from: 0bars dur: 1bar
}
`;
      const rtSub = new bg.WasmAudioRuntime(sr);
      rtSub.load_script(scriptSub);
      rtSub.set_playing(true);

      const subSamples: number[] = [];
      for (let b = 0; b < blocksPerRound; b++) {
        const out: Float32Array = rtSub.render_interleaved_block(blockSize);
        for (let i = 0; i < out.length; i++) {
          if (subSamples.length < 4096) {
            subSamples.push(out[i]);
          }
        }
      }

      let diffEnergy = 0;
      for (let i = 0; i < Math.min(round1Samples.length, subSamples.length); i++) {
        const d = round1Samples[i] - subSamples[i];
        diffEnergy += d * d;
      }

      const cutoffUpdated = rt.set_node_parameter('lead', 'cutoff', 420.0);

      return {
        loopStartBeat: summary.loop_start_beat,
        loopLengthBeats: summary.loop_length_beats,
        loopEnabled: summary.loop_enabled,
        bpm: summary.bpm,
        roundEnergies,
        diffEnergy,
        cutoffUpdated,
      };
    });

    expect(wasmAudioResult.bpm).toBe(120);
    expect(wasmAudioResult.loopStartBeat).toBe(0);
    expect(wasmAudioResult.loopLengthBeats).toBe(4);
    expect(wasmAudioResult.loopEnabled).toBe(true);
    expect(wasmAudioResult.cutoffUpdated).toBe(true);
    for (let r = 0; r < 4; r++) {
      expect(wasmAudioResult.roundEnergies[r]).toBeGreaterThan(1.0);
    }
    expect(wasmAudioResult.diffEnergy).toBeGreaterThan(0.1);
    expect(pageErrors).toEqual([]);
  });

  test('2. WasmStudioWorker in-browser bidirectional AST commands, clip derivation, cross-track move, split, trim, mute, and loop sync', async ({
    page,
  }) => {
    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });

    const studioResult = await page.evaluate(async () => {
      const channel = new MessageChannel();
      const worker = new Worker('./tona_studio_worker.js');

      await new Promise<void>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('Worker init timeout')), 10_000);
        worker.onmessage = (ev) => {
          if (ev.data && (ev.data.type === 'wasm_ready' || ev.data.type === 'ready')) {
            clearTimeout(t);
            resolve();
          }
        };
        worker.postMessage(
          { type: 'init', projectId: 'ast_test_' + Date.now(), audioPort: channel.port2 },
          [channel.port2],
        );
      });

      interface AstBridgeResp {
        code?: string;
        studio_state?: { metadata?: { arrangement_clips?: Record<string, unknown> } };
      }
      let reqCounter = 0;
      const sendBridgeCmd = (request: Record<string, unknown>): Promise<AstBridgeResp> => {
        const requestId = `req_${++reqCounter}`;
        return new Promise((resolve, reject) => {
          const t = setTimeout(
            () => reject(new Error(`Timeout waiting for ${requestId} (${request.cmd})`)),
            10_000,
          );
          const handler = (ev: MessageEvent) => {
            if (ev.data?.type === 'bridge_response' && ev.data?.requestId === requestId) {
              clearTimeout(t);
              worker.removeEventListener('message', handler);
              resolve(ev.data.response as AstBridgeResp);
            }
          };
          worker.addEventListener('message', handler);
          worker.postMessage({ type: 'bridge_command', requestId, request });
        });
      };

      const initialScript = `bpm: 128
root: C3
scale: #minor
kick = Drum(#kick)
lead = PolySynth(waveform: #saw)
sub = PolySynth(waveform: #sine)
lead > out
sub > out

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    lead [C3 _ Eb3 _]
}

song {
    loop 1..5
    marker 1 "Intro"
    entry 1
    1..5 #intro
    lead 1 #intro from: 0bars dur: 4bars name: "lead_clip_1"
}
`;

      const loadResp = await sendBridgeCmd({ cmd: 'load_script', code: initialScript, revision: 1 });
      const moveResp = await sendBridgeCmd({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'move_arrangement_clip', track_id: 'lead', clip_id: 'lead_clip_1', target_track_id: 'sub', new_start_bar: 2.0 },
      });
      const loopResp = await sendBridgeCmd({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'set_loop_region', start_bar: 2.0, end_bar: 6.0, enabled: true },
      });
      const splitResp = await sendBridgeCmd({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'split_arrangement_clip', track_id: 'sub', clip_id: 'lead_clip_1', split_bar: 4.0 },
      });
      const prResp = await sendBridgeCmd({
        cmd: 'update_piano_roll_step',
        seq_index: 0,
        step_index: 1,
        pitch: 67,
        velocity: 0.95,
        duration_steps: 2.0,
        probability: 1.0,
      });
      const drumResp = await sendBridgeCmd({
        cmd: 'set_drum_step',
        pattern_index: 0,
        step_index: 1,
        state: 'accent',
        velocity: 1.0,
      });

      worker.terminate();
      const clipsMap = (loadResp?.studio_state?.metadata?.arrangement_clips ?? {}) as Record<string, unknown>;
      const totalClips = Object.values(clipsMap).reduce<number>(
        (acc, arr) => acc + (Array.isArray(arr) ? arr.length : 0),
        0,
      );
      return {
        loadClipsCount: totalClips,
        moveCode: String(moveResp?.code ?? ''),
        loopCode: String(loopResp?.code ?? ''),
        splitCode: String(splitResp?.code ?? ''),
        prCode: String(prResp?.code ?? ''),
        drumCode: String(drumResp?.code ?? ''),
      };
    });

    expect(studioResult.loadClipsCount).toBeGreaterThanOrEqual(1);
    expect(studioResult.moveCode).toMatch(/sub\s+2\s+#(?:intro|sub_intro_clip)/);
    expect(studioResult.loopCode).toContain('loop 2..6');
    expect(studioResult.splitCode).toContain('lead_clip_1_L');
    expect(studioResult.splitCode).toContain('lead_clip_1_R');
    expect(studioResult.prCode).toContain('G4:2');
    expect(studioResult.drumCode).toContain('X');
  });

  test('3. Two-client WebSocket collaboration & transport/loop/code synchronization', async ({
    browser,
  }) => {
    const sessionId = `verify_${Date.now()}`;
    const wsUrl = `${BASE_URL.replace(/^http/, 'ws')}/ws/session/${sessionId}`;

    const ctxA = await browser.newContext({ viewport: { width: 1280, height: 900 } });
    const ctxB = await browser.newContext({ viewport: { width: 390, height: 844 } });
    const pageA = await ctxA.newPage();
    const pageB = await ctxB.newPage();

    try {
      await pageA.goto(`${BASE_URL}/#s=${sessionId}`, { waitUntil: 'domcontentloaded' });
      await pageB.goto(`${BASE_URL}/#s=${sessionId}`, { waitUntil: 'domcontentloaded' });

      const syncResult = await pageA.evaluate(
        async ({ url }) => {
          interface CollabMsg {
            type?: string;
            source?: string;
            peers?: Array<{ peer_id?: string }>;
            session?: { peers?: Array<{ peer_id?: string }> };
          }
          const eventsA: CollabMsg[] = [];
          const wsA = new WebSocket(url);
          await new Promise<void>((resolve, reject) => {
            wsA.onopen = () => {
              wsA.send(JSON.stringify({ type: 'join', peer_id: 'peer_desktop', display_name: '@desktop', color_hex: '#FF5500' }));
              resolve();
            };
            wsA.onerror = () => reject(new Error('wsA failed'));
            wsA.onmessage = (e) => eventsA.push(JSON.parse(String(e.data)) as CollabMsg);
          });

          const eventsB: CollabMsg[] = [];
          const wsB = new WebSocket(url);
          await new Promise<void>((resolve, reject) => {
            wsB.onopen = () => {
              wsB.send(JSON.stringify({ type: 'join', peer_id: 'peer_mobile', display_name: '@mobile', color_hex: '#00E5FF' }));
              resolve();
            };
            wsB.onerror = () => reject(new Error('wsB failed'));
            wsB.onmessage = (e) => eventsB.push(JSON.parse(String(e.data)) as CollabMsg);
          });

          const joinDeadline = performance.now() + 2000;
          while (performance.now() < joinDeadline) {
            const bJoined = eventsB.some((ev) => {
              const peers = ev.peers ?? ev.session?.peers ?? [];
              return peers.some((p) => p.peer_id === 'peer_mobile');
            });
            if (bJoined) break;
            await new Promise((r) => setTimeout(r, 10));
          }

          wsA.send(
            JSON.stringify({
              type: 'surgical_edit',
              op: { peer_id: 'peer_desktop', base_revision: 1, start_byte: 0, end_byte: 8, replacement_text: 'bpm: 138', description: 'Update BPM to 138' },
            }),
          );

          const deadline = performance.now() + 2000;
          while (performance.now() < deadline) {
            const editEv = eventsB.find((e) => e.type === 'edit_applied');
            if (editEv) {
              wsA.close();
              wsB.close();
              return { editReceivedByB: true, source: String(editEv.source ?? '') };
            }
            await new Promise((r) => setTimeout(r, 10));
          }
          wsA.close();
          wsB.close();
          return { editReceivedByB: false, source: '' };
        },
        { url: wsUrl },
      );

      expect(syncResult.editReceivedByB).toBe(true);
      expect(syncResult.source).toContain('bpm: 138');
    } finally {
      await ctxA.close();
      await ctxB.close();
    }
  });

  test('4. Mixer fader, pan, mute, send, and solo synchronization across WasmStudioWorker, .tona mix {} block, server state, and WasmAudioRuntime PCM', async ({
    page,
  }) => {
    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });
    await ensureTonbandWasmScriptLoaded(page);

    const mixerResult = await page.evaluate(async () => {
      const channel = new MessageChannel();
      const worker = new Worker('./tona_studio_worker.js');
      await new Promise<void>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('Worker init timeout')), 10_000);
        worker.onmessage = (ev) => {
          if (ev.data?.type === 'wasm_ready' || ev.data?.type === 'ready') {
            clearTimeout(t);
            resolve();
          }
        };
        worker.postMessage({ type: 'init', audioPort: channel.port2 }, [channel.port2]);
      });

      interface TrackEntry {
        id: number;
        name: string;
        soloed?: boolean;
      }
      interface BridgeResp {
        code?: string;
        revision?: number;
        studio_state?: { tracks?: TrackEntry[] };
      }
      let reqCounter = 0;
      const sendBridgeCmd = (request: Record<string, unknown>): Promise<BridgeResp> => {
        const requestId = `mix_${++reqCounter}`;
        return new Promise((resolve, reject) => {
          const t = setTimeout(() => reject(new Error(`Timeout ${requestId}`)), 10_000);
          const h = (ev: MessageEvent) => {
            if (ev.data?.type === 'bridge_response' && ev.data?.requestId === requestId) {
              clearTimeout(t);
              worker.removeEventListener('message', h);
              resolve(ev.data.response as BridgeResp);
            }
          };
          worker.addEventListener('message', h);
          worker.postMessage({ type: 'bridge_command', requestId, request });
        });
      };

      const sendEnvelope = (payload: Record<string, unknown>): Promise<unknown> => {
        const requestId = `env_${++reqCounter}`;
        return new Promise((resolve, reject) => {
          const t = setTimeout(() => reject(new Error(`Timeout ${requestId}`)), 10_000);
          const h = (ev: MessageEvent) => {
            if (ev.data?.type === 'server_envelope' && ev.data?.requestId === requestId) {
              clearTimeout(t);
              worker.removeEventListener('message', h);
              resolve(ev.data.envelope);
            }
          };
          worker.addEventListener('message', h);
          worker.postMessage({ type: 'client_envelope', requestId, payload });
        });
      };

      const baseScript = `bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 2000hz, gain: 0.8)
sub = PolySynth(waveform: #sine, cutoff: 220hz, gain: 0.8)
lead > out
sub > out

#main 2bars {
    lead [C4 E4 G4 B4]
    sub [C2 C2 G2 G2]
}
`;
      await sendBridgeCmd({ cmd: 'load_script', code: baseScript, revision: 1 });

      const volResp = await sendBridgeCmd({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'set_track_volume', track_id: 'lead', volume_db: -6.5 },
      });
      const panResp = await sendBridgeCmd({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'set_track_pan', track_id: 'lead', pan: 0.45 },
      });
      const sendResp = await sendBridgeCmd({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'set_track_send', track_id: 'lead', send_index: 0, level_db: -9.0 },
      });
      const muteResp = await sendBridgeCmd({
        cmd: 'dispatch_studio_event',
        event: { event_kind: 'toggle_track_mute', track_id: 'sub', muted: true },
      });

      const stateBeforeSolo = await sendBridgeCmd({ cmd: 'get_studio_state' });
      const leadTrack = (stateBeforeSolo?.studio_state?.tracks ?? []).find(
        (t) => t.name === 'lead',
      );
      const leadTrackId = leadTrack ? leadTrack.id : 1;

      await sendEnvelope({
        client_seq: 10,
        base_rev: stateBeforeSolo?.revision ?? 1,
        command: { apply_intent: { toggle_track_solo: { track_id: leadTrackId } } },
      });
      const stateAfterSolo = await sendBridgeCmd({ cmd: 'get_studio_state' });
      const leadTrackAfterSolo = (stateAfterSolo?.studio_state?.tracks ?? []).find(
        (t) => t.name === 'lead',
      );
      worker.terminate();

      const bg = (globalThis as unknown as TonbandWasmGlobalScope).tonband_wasm_bindgen;
      if (!bg) throw new Error('tonband_wasm_bindgen missing on globalThis');
      await bg('/pkg/tonband_wasm_bg.wasm');

      const rtFull = new bg.WasmAudioRuntime(48000);
      rtFull.load_script(baseScript);
      rtFull.set_playing(true);
      let fullEnergy = 0;
      for (let i = 0; i < 60; i++) {
        const blk: Float32Array = rtFull.render_interleaved_block(128);
        for (let j = 0; j < blk.length; j++) fullEnergy += blk[j] * blk[j];
      }

      const rtAttenuated = new bg.WasmAudioRuntime(48000);
      rtAttenuated.load_script(String(muteResp?.code ?? baseScript));
      rtAttenuated.set_playing(true);
      rtAttenuated.set_node_parameter('lead', 'gain', 0.25);
      let attenuatedEnergy = 0;
      for (let i = 0; i < 60; i++) {
        const blk: Float32Array = rtAttenuated.render_interleaved_block(128);
        for (let j = 0; j < blk.length; j++) attenuatedEnergy += blk[j] * blk[j];
      }

      return {
        volCode: String(volResp?.code ?? ''),
        panCode: String(panResp?.code ?? ''),
        sendCode: String(sendResp?.code ?? ''),
        muteCode: String(muteResp?.code ?? ''),
        soloedInState: Boolean(leadTrackAfterSolo?.soloed),
        codeafterSolo: String(stateAfterSolo?.code ?? ''),
        fullEnergy,
        attenuatedEnergy,
      };
    });

    expect(mixerResult.volCode).toContain('mix {');
    expect(mixerResult.volCode).toMatch(/-6\.5\.?db/);
    expect(mixerResult.panCode).toContain('pan: 0.45');
    expect(mixerResult.sendCode).toMatch(/send_1:\s*-9(\.0)?\.?db/);
    expect(mixerResult.muteCode).toContain('mute');
    expect(mixerResult.soloedInState).toBe(true);
    expect(mixerResult.codeafterSolo).toMatch(/lead\s+-6\.5\.?db/);
    expect(mixerResult.fullEnergy).toBeGreaterThan(1.0);
    expect(mixerResult.attenuatedEnergy).toBeGreaterThan(0.01);
    expect(mixerResult.attenuatedEnergy).toBeLessThan(mixerResult.fullEnergy * 0.65);
  });

  test('5. Device rack insert, reorder, parameter edit, bypass, and remove across WasmStudioWorker and StudioCore', async ({
    page,
  }) => {
    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });

    const deviceRackResult = await page.evaluate(async () => {
      const channel = new MessageChannel();
      const worker = new Worker('./tona_studio_worker.js');
      await new Promise<void>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('Worker init timeout')), 10_000);
        worker.onmessage = (ev) => {
          if (ev.data?.type === 'wasm_ready' || ev.data?.type === 'ready') {
            clearTimeout(t);
            resolve();
          }
        };
        worker.postMessage({ type: 'init', audioPort: channel.port2 }, [channel.port2]);
      });

      interface DevEntry {
        id: number;
        bypassed?: boolean;
      }
      interface TrackDevEntry {
        id: number;
        name: string;
        devices: DevEntry[];
      }
      interface InstLensEntry {
        instrument_id: string;
        effects?: Array<{ effect_id: string }>;
      }
      interface DevBridgeResp {
        code?: string;
        revision?: number;
        studio_state?: { tracks?: TrackDevEntry[] };
        lens?: { instruments?: InstLensEntry[] };
      }
      let reqCounter = 0;
      const sendBridgeCmd = (request: Record<string, unknown>): Promise<DevBridgeResp> => {
        const requestId = `dev_${++reqCounter}`;
        return new Promise((resolve, reject) => {
          const t = setTimeout(() => reject(new Error(`Timeout ${requestId}`)), 10_000);
          const h = (ev: MessageEvent) => {
            if (ev.data?.type === 'bridge_response' && ev.data?.requestId === requestId) {
              clearTimeout(t);
              worker.removeEventListener('message', h);
              resolve(ev.data.response as DevBridgeResp);
            }
          };
          worker.addEventListener('message', h);
          worker.postMessage({ type: 'bridge_command', requestId, request });
        });
      };

      const sendEnvelope = (payload: Record<string, unknown>): Promise<unknown> => {
        const requestId = `denv_${++reqCounter}`;
        return new Promise((resolve, reject) => {
          const t = setTimeout(() => reject(new Error(`Timeout ${requestId}`)), 10_000);
          const h = (ev: MessageEvent) => {
            if (ev.data?.type === 'server_envelope' && ev.data?.requestId === requestId) {
              clearTimeout(t);
              worker.removeEventListener('message', h);
              resolve(ev.data.envelope);
            }
          };
          worker.addEventListener('message', h);
          worker.postMessage({ type: 'client_envelope', requestId, payload });
        });
      };

      const initialScript = `bpm: 126
lead = PolySynth(waveform: #saw, cutoff: 1200hz).chorus(rate: 0.8hz, depth: 0.35).delay(time: 250ms, feedback: 0.4)
lead > out
#main 2bars {
    lead [C4 Eb4 G4 Bb4]
}
`;
      await sendBridgeCmd({ cmd: 'load_script', code: initialScript, revision: 1 });

      const insertResp = await sendBridgeCmd({
        cmd: 'insert_effect',
        instrument_id: 'lead',
        effect_module: 'Reverb',
      });
      const codeAfterInsert = String(insertResp?.code ?? '');

      await sendBridgeCmd({ cmd: 'load_script', code: initialScript, revision: 2 });
      const reorderResp = await sendBridgeCmd({
        cmd: 'reorder_device_in_chain',
        instrument_id: 'lead',
        from_index: 0,
        to_index: 1,
      });
      const codeAfterReorder = String(reorderResp?.code ?? '');

      const stBefore = await sendBridgeCmd({ cmd: 'get_studio_state' });
      const leadTrack = (stBefore?.studio_state?.tracks ?? []).find(
        (t) => t.name === 'lead',
      );
      const trackId = leadTrack?.id ?? 1;
      const firstDeviceId = leadTrack?.devices?.[0]?.id ?? 1;

      await sendEnvelope({
        client_seq: 20,
        base_rev: stBefore.revision,
        command: {
          apply_intent: {
            toggle_device_bypass: { track_id: trackId, device_id: firstDeviceId },
          },
        },
      });
      const stAfterBypass = await sendBridgeCmd({ cmd: 'get_studio_state' });
      const bypassedFlag = Boolean(
        (stAfterBypass?.studio_state?.tracks ?? [])
          .find((t) => t.id === trackId)
          ?.devices?.find((d) => d.id === firstDeviceId)?.bypassed,
      );

      await sendBridgeCmd({ cmd: 'load_script', code: codeAfterInsert, revision: 5 });
      const leadInst = (insertResp?.lens?.instruments ?? []).find(
        (i) => i.instrument_id === 'lead',
      );
      const effectIdToRemove =
        leadInst?.effects?.[leadInst.effects.length - 1]?.effect_id ?? 'lead_reverb_1';
      const removeResp = await sendBridgeCmd({
        cmd: 'remove_effect',
        instrument_id: 'lead',
        effect_id: effectIdToRemove,
      });
      const codeAfterRemove = String(removeResp?.code ?? '');

      worker.terminate();
      return {
        codeAfterInsert,
        codeAfterReorder,
        bypassedFlag,
        effectIdToRemove,
        codeAfterRemove,
      };
    });

    expect(deviceRackResult.codeAfterInsert.toLowerCase()).toContain('reverb');
    const delayPos = deviceRackResult.codeAfterReorder.indexOf('.delay(');
    const chorusPos = deviceRackResult.codeAfterReorder.indexOf('.chorus(');
    expect(delayPos).toBeGreaterThan(0);
    expect(chorusPos).toBeGreaterThan(delayPos);
    expect(deviceRackResult.bypassedFlag).toBe(true);
    expect(deviceRackResult.codeAfterRemove).not.toContain(
      `> ${deviceRackResult.effectIdToRemove}`,
    );
  });

  test('6. Punch-In FX pads live trigger, WebSocket peer broadcast, and Bake to Script with WasmAudioRuntime verification', async ({
    page,
  }) => {
    const sessionId = `punchfx_${Date.now()}`;
    const wsUrl = `${BASE_URL.replace(/^http/, 'ws')}/ws/session/${sessionId}`;
    await page.goto(`${BASE_URL}/#s=${sessionId}`, { waitUntil: 'load', timeout: 30_000 });
    await ensureTonbandWasmScriptLoaded(page);

    const punchInResult = await page.evaluate(
      async ({ baseUrl, wsEndpoint, sid }) => {
        const triggerRes = await fetch(`${baseUrl}/api/tona/command?session_id=${sid}`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ cmd: 'trigger_punch_in_fx', fx: 'stutter16', active: true, intensity: 0.85 }),
        });
        const triggerJson = await triggerRes.json();

        const releaseRes = await fetch(`${baseUrl}/api/tona/command?session_id=${sid}`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ cmd: 'trigger_punch_in_fx', fx: 'stutter16', active: false, intensity: 0.0 }),
        });
        const releaseJson = await releaseRes.json();

        const peerEvents: Array<{ type?: string; active?: boolean }> = [];
        const wsA = new WebSocket(wsEndpoint);
        const wsB = new WebSocket(wsEndpoint);
        await Promise.all([
          new Promise<void>((res, rej) => {
            wsA.onopen = () => {
              wsA.send(JSON.stringify({ type: 'join', peer_id: 'fx_sender', display_name: '@fx_sender', color_hex: '#FF3366' }));
              res();
            };
            wsA.onerror = () => rej(new Error('wsA error'));
          }),
          new Promise<void>((res, rej) => {
            wsB.onopen = () => {
              wsB.send(JSON.stringify({ type: 'join', peer_id: 'fx_listener', display_name: '@fx_listener', color_hex: '#33CCFF' }));
              res();
            };
            wsB.onerror = () => rej(new Error('wsB error'));
            wsB.onmessage = (ev) => peerEvents.push(JSON.parse(String(ev.data)) as { type?: string; active?: boolean });
          }),
        ]);

        wsA.send(JSON.stringify({ type: 'punch_in_fx', peer_id: 'fx_sender', fx: 'tape_stop', active: true, intensity: 0.9 }));

        let punchBroadcastReceived = false;
        const deadline = performance.now() + 2000;
        while (performance.now() < deadline) {
          if (peerEvents.some((e) => e.type === 'punch_in_fx_updated' && e.active === true)) {
            punchBroadcastReceived = true;
            break;
          }
          await new Promise((r) => setTimeout(r, 15));
        }
        wsA.close();
        wsB.close();

        const channel = new MessageChannel();
        const worker = new Worker('./tona_studio_worker.js');
        await new Promise<void>((resolve, reject) => {
          const t = setTimeout(() => reject(new Error('Worker init timeout')), 10_000);
          worker.onmessage = (ev) => {
            if (ev.data?.type === 'wasm_ready' || ev.data?.type === 'ready') {
              clearTimeout(t);
              resolve();
            }
          };
          worker.postMessage({ type: 'init', audioPort: channel.port2 }, [channel.port2]);
        });

        let reqId = 0;
        const sendBridgeCmd = (request: Record<string, unknown>): Promise<{ code?: string }> => {
          const id = `bake_${++reqId}`;
          return new Promise((resolve, reject) => {
            const t = setTimeout(() => reject(new Error(`Timeout ${id}`)), 10_000);
            const h = (ev: MessageEvent) => {
              if (ev.data?.type === 'bridge_response' && ev.data?.requestId === id) {
                clearTimeout(t);
                worker.removeEventListener('message', h);
                resolve(ev.data.response as { code?: string });
              }
            };
            worker.addEventListener('message', h);
            worker.postMessage({ type: 'bridge_command', requestId: id, request });
          });
        };

        const scriptBeforeBake = `bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 1800hz)
lead > out
#drop 4bars {
    lead [C4 Eb4 G4 C5]
}
`;
        await sendBridgeCmd({ cmd: 'load_script', code: scriptBeforeBake, revision: 1 });
        const bakeResp = await sendBridgeCmd({
          cmd: 'bake_punch_in_fx',
          target_id: 'lead',
          fx_method: 'stutter',
          args_code: '16',
          section_idx: 0,
        });
        worker.terminate();

        const bakedCode = String(bakeResp?.code ?? '');
        const bg = (globalThis as unknown as TonbandWasmGlobalScope).tonband_wasm_bindgen;
        if (!bg) throw new Error('tonband_wasm_bindgen missing on globalThis');
        await bg('/pkg/tonband_wasm_bg.wasm');
        const rt = new bg.WasmAudioRuntime(48000);
        const loadSummary = JSON.parse(rt.load_script(bakedCode));
        rt.set_playing(true);
        let bakedAudioEnergy = 0;
        for (let i = 0; i < 40; i++) {
          const blk: Float32Array = rt.render_interleaved_block(128);
          for (let j = 0; j < blk.length; j++) bakedAudioEnergy += blk[j] * blk[j];
        }

        return {
          triggerStatus: String(triggerJson?.status ?? ''),
          releaseStatus: String(releaseJson?.status ?? ''),
          punchBroadcastReceived,
          bakedCode,
          bakedNodeCount: Number(loadSummary?.node_count ?? 0),
          bakedAudioEnergy,
        };
      },
      { baseUrl: BASE_URL, wsEndpoint: wsUrl, sid: sessionId },
    );

    expect(punchInResult.triggerStatus).toBe('telemetry');
    expect(punchInResult.releaseStatus).toBe('telemetry');
    expect(punchInResult.punchBroadcastReceived).toBe(true);
    expect(punchInResult.bakedCode).toContain('stutter(16)');
    expect(punchInResult.bakedNodeCount).toBeGreaterThan(0);
    expect(punchInResult.bakedAudioEnergy).toBeGreaterThan(0.1);
  });

  test('7. Multi-file track stems synthesis, independent stem editing, surgical merge into main.tona, and audio verification', async ({
    page,
  }) => {
    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });
    await ensureTonbandWasmScriptLoaded(page);

    const stemsResult = await page.evaluate(async () => {
      const channel = new MessageChannel();
      const worker = new Worker('./tona_studio_worker.js');
      await new Promise<void>((resolve, reject) => {
        const t = setTimeout(() => reject(new Error('Worker init timeout')), 10_000);
        worker.onmessage = (ev) => {
          if (ev.data?.type === 'wasm_ready' || ev.data?.type === 'ready') {
            clearTimeout(t);
            resolve();
          }
        };
        worker.postMessage(
          { type: 'init', projectId: 'stems_test_' + Date.now(), audioPort: channel.port2 },
          [channel.port2],
        );
      });

      interface StemBridgeResp {
        code?: string;
        content?: string;
        stem_source?: string;
        track_sources?: Record<string, string>;
        workspace_files?: Record<string, string>;
      }
      let reqCounter = 0;
      const sendBridgeCmd = (request: Record<string, unknown>): Promise<StemBridgeResp> => {
        const requestId = `stem_${++reqCounter}`;
        return new Promise((resolve, reject) => {
          const t = setTimeout(() => reject(new Error(`Timeout ${requestId}`)), 10_000);
          const h = (ev: MessageEvent) => {
            if (ev.data?.type === 'bridge_response' && ev.data?.requestId === requestId) {
              clearTimeout(t);
              worker.removeEventListener('message', h);
              resolve(ev.data.response as StemBridgeResp);
            }
          };
          worker.addEventListener('message', h);
          worker.postMessage({ type: 'bridge_command', requestId, request });
        });
      };

      const mainSource = `bpm: 128
root: C3
scale: #minor

kick = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.40)
sub = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.15)
lead = PolySynth(waveform: #saw, cutoff: 1450hz, res: 0.45)

#intro 4bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    snare [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
    sub [C2 _ C2 _  Eb2 _ G2 _]
    lead [C4 Eb4 G4 Bb4]
}
`;
      await sendBridgeCmd({ cmd: 'load_script', code: mainSource, revision: 1 });
      const wsLensResp = await sendBridgeCmd({ cmd: 'get_workspace_lens' });
      const drumsStem = String(wsLensResp?.track_sources?.['tracks/kick.tona'] ?? wsLensResp?.workspace_files?.['tracks/kick.tona'] ?? '');
      const bassStem = String(wsLensResp?.track_sources?.['tracks/sub.tona'] ?? wsLensResp?.workspace_files?.['tracks/sub.tona'] ?? '');

      const synthBassResp = await sendBridgeCmd({
        cmd: 'focus_workspace_file',
        relative_path: 'tracks/sub.tona',
        main_source: mainSource,
      });
      const editedBassStem = String(synthBassResp?.content ?? synthBassResp?.stem_source ?? bassStem)
        .replace(/140\.?hz/, '320hz')
        .replace('C2 _ C2 _', 'F2 F2 Ab2 G2');

      const mergeResp = await sendBridgeCmd({
        cmd: 'apply_workspace_file_edit',
        relative_path: 'tracks/sub.tona',
        content: editedBassStem,
        main_source: mainSource,
      });
      const mergedMain = String(mergeResp?.code ?? '');
      worker.terminate();

      const bg = (globalThis as unknown as TonbandWasmGlobalScope).tonband_wasm_bindgen;
      if (!bg) throw new Error('tonband_wasm_bindgen missing on globalThis');
      await bg('/pkg/tonband_wasm_bg.wasm');
      const rt = new bg.WasmAudioRuntime(48000);
      const summary = JSON.parse(rt.load_script(mergedMain));
      rt.set_playing(true);
      let mergedEnergy = 0;
      for (let i = 0; i < 40; i++) {
        const blk: Float32Array = rt.render_interleaved_block(128);
        for (let j = 0; j < blk.length; j++) mergedEnergy += blk[j] * blk[j];
      }

      return {
        drumsStem,
        bassStem,
        mergedMain,
        mergedNodeCount: Number(summary?.node_count ?? 0),
        mergedEnergy,
      };
    });

    expect(stemsResult.drumsStem).toContain('kick');
    expect(stemsResult.bassStem).toContain('sub');
    expect(stemsResult.mergedMain).toMatch(/320\.?hz/);
    expect(stemsResult.mergedMain).toContain('F2 F2 Ab2 G2');
    expect(stemsResult.mergedMain).toMatch(/kick\s*=\s*(DrumMachine|Drum\(#kick)/);
    expect(stemsResult.mergedMain).toMatch(/lead\s*=\s*(PolySynth|Saw)/);
    expect(stemsResult.mergedNodeCount).toBeGreaterThan(0);
    expect(stemsResult.mergedEnergy).toBeGreaterThan(0.5);
  });

  test('8. JJ VCS named snapshots, undo, op restore, revision checkout, 3-way commit merge, conflict resolution, and Worker Undo/Redo', async ({
    page,
  }) => {
    const sessionId = `jj_vcs_${Date.now()}`;
    // Navigate to BASE_URL without `#s=${sessionId}` so the background Flutter app
    // does not auto-join the same collab session and race this test's REST jj commands.
    await page.goto(BASE_URL, { waitUntil: 'load', timeout: 30_000 });

    const jjResult = await page.evaluate(
      async ({ baseUrl, sid }) => {
        interface JjSnap {
          bookmark_name?: string;
          commit_id?: string;
        }
        interface JjPostResp {
          code?: string;
          status?: string;
          studio_state?: {
            jj_snapshots?: JjSnap[];
            jj_working_copy_commit_id?: string;
            jj_op_count?: number;
            active_conflicts?: unknown[];
          };
        }
        const postCmd = async (payload: Record<string, unknown>): Promise<JjPostResp> => {
          const res = await fetch(`${baseUrl}/api/tona/command?session_id=${sid}`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(payload),
          });
          return (await res.json()) as JjPostResp;
        };

        const v1Script = `bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 900hz)
lead > out
#intro 4bars {
    lead [C4 E4 G4 B4]
}
`;
        await postCmd({ cmd: 'load_script', code: v1Script, quantized: false });
        const snap1Resp = await postCmd({
          cmd: 'dispatch_studio_event',
          event: { event_kind: 'jj_create_named_snapshot', bookmark_name: 'v1_baseline', description: 'Initial 120 BPM baseline' },
        });
        const snapshotsAfterV1 = snap1Resp?.studio_state?.jj_snapshots ?? [];
        const v1Snap = snapshotsAfterV1.find((s) => s.bookmark_name === 'v1_baseline');
        const v1CommitId = String(v1Snap?.commit_id ?? snap1Resp?.studio_state?.jj_working_copy_commit_id ?? '');
        const v1OpCount = Number(snap1Resp?.studio_state?.jj_op_count ?? 1);

        const v2Script = `bpm: 140
lead = PolySynth(waveform: #saw, cutoff: 2400hz)
lead > out
#intro 4bars {
    lead [C4 G4 C5 E5]
}
`;
        await postCmd({ cmd: 'load_script', code: v2Script, quantized: false });
        const snap2Resp = await postCmd({
          cmd: 'dispatch_studio_event',
          event: { event_kind: 'jj_create_named_snapshot', bookmark_name: 'v2_energetic', description: 'Energetic 140 BPM variation' },
        });
        const v2CommitId = String(
          (snap2Resp?.studio_state?.jj_snapshots ?? []).find((s) => s.bookmark_name === 'v2_energetic')?.commit_id ??
            snap2Resp?.studio_state?.jj_working_copy_commit_id ?? '',
        );

        const checkoutV1Resp = await postCmd({
          cmd: 'dispatch_studio_event',
          event: { event_kind: 'jj_checkout_revision', target_rev: v1CommitId },
        });
        const codeAfterCheckoutV1 = String(checkoutV1Resp?.code ?? '');

        const v3Script = `bpm: 120
lead = PolySynth(waveform: #square, cutoff: 600hz)
lead > out
#intro 4bars {
    lead [A3 C4 E4 A4]
}
`;
        await postCmd({ cmd: 'load_script', code: v3Script, quantized: false });
        const snap3Resp = await postCmd({
          cmd: 'dispatch_studio_event',
          event: { event_kind: 'jj_create_named_snapshot', bookmark_name: 'v3_divergent', description: 'Square wave variation' },
        });
        const v3CommitId = String(
          (snap3Resp?.studio_state?.jj_snapshots ?? []).find((s) => s.bookmark_name === 'v3_divergent')?.commit_id ??
            snap3Resp?.studio_state?.jj_working_copy_commit_id ?? '',
        );

        const mergeResp = await postCmd({
          cmd: 'dispatch_studio_event',
          event: { event_kind: 'merge_jj_commits', base_commit_id: v1CommitId, side_a_commit_id: v2CommitId, side_b_commit_id: v3CommitId },
        });
        const activeConflictsAfterMerge = mergeResp?.studio_state?.active_conflicts?.length ?? 0;

        let resolvedCode = String(mergeResp?.code ?? '');
        if (activeConflictsAfterMerge > 0) {
          const resolveResp = await postCmd({
            cmd: 'dispatch_studio_event',
            event: { event_kind: 'resolve_merge_conflict', file_path: 'main.tona', chosen_side_index: 0 },
          });
          resolvedCode = String(resolveResp?.code ?? '');
        }

        const undoResp = await postCmd({ cmd: 'dispatch_studio_event', event: { event_kind: 'jj_undo' } });
        const restoreOpResp = await postCmd({ cmd: 'dispatch_studio_event', event: { event_kind: 'jj_restore_op', op_id: v1OpCount } });

        const channel = new MessageChannel();
        const worker = new Worker('./tona_studio_worker.js');
        await new Promise<void>((resolve, reject) => {
          const t = setTimeout(() => reject(new Error('Worker init timeout')), 10_000);
          worker.onmessage = (ev) => {
            if (ev.data?.type === 'wasm_ready' || ev.data?.type === 'ready') {
              clearTimeout(t);
              resolve();
            }
          };
          worker.postMessage({ type: 'init', audioPort: channel.port2 }, [channel.port2]);
        });

        interface EnvSlice {
          transport?: { bpm?: number };
        }
        interface UndoEnvelope {
          state_delta?: { changed_slices?: EnvSlice[]; slices?: EnvSlice[] };
        }
        let seq = 0;
        const sendEnv = (payload: Record<string, unknown>): Promise<UndoEnvelope> => {
          const requestId = `undo_env_${++seq}`;
          return new Promise((resolve, reject) => {
            const t = setTimeout(() => reject(new Error(`Timeout ${requestId}`)), 10_000);
            const h = (ev: MessageEvent) => {
              if (ev.data?.type === 'server_envelope' && ev.data?.requestId === requestId) {
                clearTimeout(t);
                worker.removeEventListener('message', h);
                resolve(ev.data.envelope as UndoEnvelope);
              }
            };
            worker.addEventListener('message', h);
            worker.postMessage({ type: 'client_envelope', requestId, payload });
          });
        };

        await sendEnv({ client_seq: 1, base_rev: 0, command: { apply_intent: { set_tempo_bpm: { bpm: 110.0 } } } });
        await sendEnv({ client_seq: 2, base_rev: 1, command: { apply_intent: { set_tempo_bpm: { bpm: 155.0 } } } });
        const undoEnv = await sendEnv({ client_seq: 3, base_rev: 2, command: 'undo' });
        const undoSlices = undoEnv?.state_delta?.changed_slices ?? undoEnv?.state_delta?.slices ?? [];
        const bpmAfterWorkerUndo = undoSlices.find((s) => s.transport)?.transport?.bpm ?? 0;

        const redoEnv = await sendEnv({ client_seq: 4, base_rev: 3, command: 'redo' });
        const redoSlices = redoEnv?.state_delta?.changed_slices ?? redoEnv?.state_delta?.slices ?? [];
        const bpmAfterWorkerRedo = redoSlices.find((s) => s.transport)?.transport?.bpm ?? 0;

        worker.terminate();

        return {
          snapshotCount: (snap3Resp?.studio_state?.jj_snapshots ?? []).length,
          v1CommitId,
          v2CommitId,
          v3CommitId,
          codeAfterCheckoutV1,
          activeConflictsAfterMerge,
          resolvedCode,
          undoStatus: String(undoResp?.status ?? ''),
          restoreOpStatus: String(restoreOpResp?.status ?? ''),
          bpmAfterWorkerUndo,
          bpmAfterWorkerRedo,
        };
      },
      { baseUrl: BASE_URL, sid: sessionId },
    );

    expect(jjResult.snapshotCount).toBeGreaterThanOrEqual(3);
    expect(jjResult.v1CommitId.length).toBeGreaterThan(0);
    expect(jjResult.v2CommitId.length).toBeGreaterThan(0);
    expect(jjResult.v3CommitId.length).toBeGreaterThan(0);
    expect(jjResult.codeAfterCheckoutV1).toContain('900hz');
    expect(jjResult.resolvedCode).toMatch(/2400hz|2\.4khz/);
    expect(jjResult.undoStatus).toBe('document_updated');
    expect(jjResult.restoreOpStatus).toBe('document_updated');
    expect(jjResult.bpmAfterWorkerUndo).toBe(110);
    expect(jjResult.bpmAfterWorkerRedo).toBe(155);
  });
});
