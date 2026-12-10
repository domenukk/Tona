import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { compileWorkerSources } from './test_support/compile_worker_sources';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const COMPILED_DIR = path.join(REPO_ROOT, 'target', 'vitest_tonband_timeline');

interface LoopStateDto {
  readonly loopStart: number;
  readonly loopLen: number;
  readonly loopEnabled: boolean;
  readonly bpm: number;
  readonly hasScriptEvents: boolean;
}

interface TonbandBridgeApi {
  loadScript(source: string): void;
  setLoop(startBeat: number, lengthBeats: number, enabled?: boolean): void;
  seekToBeat(beat: number): void;
  setPlaying(playing: boolean, bpm: number): void;
  setBpm(bpm: number): void;
  setMetronome(enabled: boolean, volumeDb?: number): void;
  getCurrentBeat(): number;
  getLoopState(): string;
  getLastLoadedScript(): string;
  ingestWorkletMessage(data: Record<string, unknown>): void;
}

interface WorkletPortStub {
  onmessage: ((event: { data: unknown }) => void) | null;
  postMessage(msg: Record<string, unknown>, transfer?: Transferable[]): void;
}

interface WorkletProcessorInstance {
  port: WorkletPortStub;
  currentBeat: number;
  isPlaying: boolean;
  loopStartBeat: number;
  loopLengthBeats: number;
  loopEnabled: boolean;
  process(inputs: Float32Array[][], outputs: Float32Array[][]): boolean;
}

interface WorkletProcessorCtor {
  new (): WorkletProcessorInstance;
  computeCurrentBeat(state: Record<string, unknown>, ctx: unknown): number;
  recordPortTelemetry(state: Record<string, unknown>, ev: { data: Record<string, unknown> }, ctx: unknown): void;
  nowClock(ctx: unknown): number;
  trackActiveFilterNode(state: Record<string, unknown>, nodeName: unknown): string;
  computePeaksCsv(buf: unknown, bins: number): string;
  extractInterleavedPcm(buf: unknown): { pcm: Float32Array; channels: number };
  connectAudioNode(...args: unknown[]): void;
  formatTelemetryF32ToJson(f32: Float32Array, isRunning: boolean): string;
  pickAudioFile(...args: unknown[]): void;
  bootWebAppShell(): void;
}

beforeAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
  compileWorkerSources(REPO_ROOT, COMPILED_DIR);
});

afterAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
});

function bootRealWorkletAndBridgeVm(clockRef: { nowSec: number } = { nowSec: 0.0 }): {
  readonly bridge: TonbandBridgeApi;
  readonly WorkletCtor: WorkletProcessorCtor;
  readonly scope: Record<string, unknown>;
} {
  const scope: Record<string, unknown> = {
    Float32Array,
    Uint8Array,
    Int32Array,
    ArrayBuffer,
    DataView,
    Map,
    Set,
    Math,
    Number,
    String,
    Boolean,
    Object,
    JSON,
    Date,
    Promise,
    Error,
    console,
    sampleRate: 48000,
    performance: { now: () => clockRef.nowSec * 1000.0 },
  };
  scope.globalThis = scope;
  scope.self = scope;
  const ctx = vm.createContext(scope);
  vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'tona_rust_worklet.js'), 'utf8'), ctx);
  vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'tonband.js'), 'utf8'), ctx);
  const bridge = scope.TonbandBridge as TonbandBridgeApi | undefined;
  const WorkletCtor = scope.TonaRustAudioWorkletProcessor as WorkletProcessorCtor | undefined;
  if (!bridge || !WorkletCtor) {
    throw new Error('Failed to boot TonaRustAudioWorkletProcessor and TonbandBridge');
  }
  return { bridge, WorkletCtor, scope };
}

describe('src/worker/tonband.ts + tona_rust_worklet.ts loop, play-in, count-in, metronome & tempo sync', () => {
  it('honors loop <start>..<end> off and exposes getLastLoadedScript()', () => {
    const { bridge } = bootRealWorkletAndBridgeVm();
    const scriptWithOff = [
      'bpm: 132',
      'lead = PolySynth()',
      '#intro 8bars {',
      '    lead [C4 E4 G4 B4]',
      '}',
      'song {',
      '    #intro',
      '    loop 5..9 off',
      '}',
    ].join('\n');

    bridge.loadScript(scriptWithOff);
    expect(bridge.getLastLoadedScript()).toBe(scriptWithOff);

    const parsed = JSON.parse(bridge.getLoopState()) as LoopStateDto;
    expect(parsed.bpm).toBe(132);
    expect(parsed.hasScriptEvents).toBe(true);
    expect(parsed.loopStart).toBeCloseTo(16.0, 5);
    expect(parsed.loopLen).toBeCloseTo(16.0, 5);
    expect(parsed.loopEnabled).toBe(false);
  });

  it('parses SPEC.md §13.1 1-based bar.beat loop bounds across 4/4, 3/4, and 6/8 meters', () => {
    const { bridge } = bootRealWorkletAndBridgeVm();

    bridge.loadScript(`bpm: 124
meter: 4/4
song {
    loop 1.3..5.3
}
`);
    const fourFour = JSON.parse(bridge.getLoopState()) as LoopStateDto;
    expect(fourFour.loopStart).toBeCloseTo(2.0, 5);
    expect(fourFour.loopLen).toBeCloseTo(16.0, 5);
    expect(fourFour.loopEnabled).toBe(true);

    bridge.loadScript(`bpm: 110
meter: 3/4
song {
    loop 2.2..4.2
}
`);
    const threeFour = JSON.parse(bridge.getLoopState()) as LoopStateDto;
    expect(threeFour.loopStart).toBeCloseTo(4.0, 5);
    expect(threeFour.loopLen).toBeCloseTo(6.0, 5);
    expect(threeFour.loopEnabled).toBe(true);

    bridge.loadScript(`bpm: 120
meter: 6/8
song {
    loop 2..6
}
`);
    const sixEight = JSON.parse(bridge.getLoopState()) as LoopStateDto;
    expect(sixEight.loopStart).toBeCloseTo(3.0, 5);
    expect(sixEight.loopLen).toBeCloseTo(12.0, 5);
    expect(sixEight.loopEnabled).toBe(true);
  });

  it('disables looping on setLoop(start, len, false) and len >= 2048 sentinel without teleporting playhead to 2048', () => {
    const clock = { nowSec: 0.0 };
    const { bridge, WorkletCtor } = bootRealWorkletAndBridgeVm(clock);

    bridge.setLoop(16.0, 16.0, true);
    bridge.seekToBeat(20.0);
    bridge.setPlaying(true, 120.0);

    // Disable via 2048 sentinel: must set loopEnabled=false, keep musical loopLen=16, never teleport to 2048
    bridge.setLoop(16.0, 2048.0);
    const afterSentinel = JSON.parse(bridge.getLoopState()) as LoopStateDto;
    expect(afterSentinel.loopEnabled).toBe(false);
    expect(afterSentinel.loopStart).toBeCloseTo(16.0, 5);
    expect(afterSentinel.loopLen).toBeCloseTo(16.0, 5);
    expect(bridge.getCurrentBeat()).toBeCloseTo(20.0, 5);

    // Advance 10s @ 120 BPM (= 20 beats): plays linearly past loop end (32) to beat 40, never wraps or jumps to 2048
    clock.nowSec = 10.0;
    expect(bridge.getCurrentBeat()).toBeCloseTo(40.0, 5);

    // Explicit setLoop(8, 8, false) also keeps loop disabled without teleporting
    bridge.setLoop(8.0, 8.0, false);
    const afterExplicitOff = JSON.parse(bridge.getLoopState()) as LoopStateDto;
    expect(afterExplicitOff.loopEnabled).toBe(false);
    expect(afterExplicitOff.loopStart).toBeCloseTo(8.0, 5);
    expect(afterExplicitOff.loopLen).toBeCloseTo(8.0, 5);
    expect(bridge.getCurrentBeat()).toBeCloseTo(40.0, 5);

    // Also verify TonaRustAudioWorkletProcessor set_loop with 2048 sentinel and enabled=false
    const proc = new WorkletCtor();
    proc.port.onmessage?.({ data: { type: 'set_loop', startBeat: 16.0, lengthBeats: 16.0, enabled: true } });
    proc.port.onmessage?.({ data: { type: 'seek_to_beat', targetBeat: 18.0 } });
    proc.port.onmessage?.({ data: { type: 'set_loop', startBeat: 16.0, lengthBeats: 2048.0 } });
    expect(proc.loopEnabled).toBe(false);
    expect(proc.loopLengthBeats).toBeCloseTo(16.0, 5);
    expect(proc.currentBeat).toBeCloseTo(18.0, 5);
  });

  it('preserves pre-loop seek (0.0, 12.0) and smooth intro play-in into loop 5..9 (beats 16..32), wrapping only at >= 32', () => {
    const clock = { nowSec: 0.0 };
    const { bridge, WorkletCtor } = bootRealWorkletAndBridgeVm(clock);

    bridge.loadScript(`bpm: 120
meter: 4/4
song {
    loop 5..9
}
`);
    // Seek to Bar 1 (0.0) and Bar 4 (12.0) while stopped: must NEVER jump to 16.0 or 28.0!
    bridge.seekToBeat(12.0);
    expect(bridge.getCurrentBeat()).toBeCloseTo(12.0, 5);
    bridge.seekToBeat(0.0);
    expect(bridge.getCurrentBeat()).toBeCloseTo(0.0, 5);

    // Start playback at 0.0 (120 BPM = 2 beats/sec): plays 0 -> 12 -> 16 -> 31 -> wraps 33.5 -> 17.5
    bridge.setPlaying(true, 120.0);
    expect(bridge.getCurrentBeat()).toBeCloseTo(0.0, 5);
    clock.nowSec = 6.0; // beat 12.0 (Bar 4 pre-loop play-in)
    expect(bridge.getCurrentBeat()).toBeCloseTo(12.0, 5);
    clock.nowSec = 8.0; // beat 16.0 (enters Bar 5 loop start smoothly)
    expect(bridge.getCurrentBeat()).toBeCloseTo(16.0, 5);
    clock.nowSec = 16.75; // rawBeat = 33.5 >= 32.0 -> wraps to 16 + 1.5 = 17.5
    expect(bridge.getCurrentBeat()).toBeCloseTo(17.5, 5);

    // Worklet processor schedule clock also plays 0..16 smoothly into 16..32 without jumping to 28
    const proc = new WorkletCtor();
    proc.port.onmessage?.({ data: { type: 'set_bpm', bpm: 120.0 } });
    proc.port.onmessage?.({ data: { type: 'set_loop', startBeat: 16.0, lengthBeats: 16.0, enabled: true } });
    proc.port.onmessage?.({ data: { type: 'seek_to_beat', targetBeat: 0.0 } });
    proc.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 120.0 } });
    const outL = new Float32Array(128);
    const outR = new Float32Array(128);
    proc.process([], [[outL, outR]]);
    expect(proc.currentBeat).toBeGreaterThan(0.0);
    expect(proc.currentBeat).toBeLessThan(1.0);
  });

  it('preserves user metronomeVolumeDb across count-in, renders stopped pre-roll clicks then starts at startBeat, and updates startBeat when recording while playing', () => {
    const { WorkletCtor, scope } = bootRealWorkletAndBridgeVm();
    const metroCalls: Array<{ enabled: boolean; volumeDb: number }> = [];
    let runtimePlaying = false;
    let runtimeBeat = 0.0;
    let runtimeBpm = 120.0;

    scope.WasmAudioRuntime = class FakeRuntime {
      set_metronome(enabled: boolean, volumeDb: number): void {
        metroCalls.push({ enabled, volumeDb });
      }
      set_playing(playing: boolean): void {
        runtimePlaying = playing;
      }
      set_bpm(bpm: number): void {
        runtimeBpm = bpm;
      }
      set_loop(): void {}
      seek_to_beat_warm(target: number): void {
        runtimeBeat = target;
      }
      current_beat(): number {
        return runtimeBeat;
      }
      load_script(src: string): string {
        const m = /bpm\s*:\s*([0-9]+(?:\.[0-9]+)?)/i.exec(src);
        if (m) runtimeBpm = Number(m[1]);
        return JSON.stringify({ ok: true, bpm: runtimeBpm, loop_start_beat: 0, loop_length_beats: 32, loop_enabled: true, event_count: 4 });
      }
      set_node_parameter(): boolean {
        return true;
      }
      trigger_punch_in_fx(): void {}
      render_planar_block(left: Float32Array, right: Float32Array): number {
        left.fill(0.0);
        right.fill(0.0);
        if (runtimePlaying) {
          runtimeBeat += (left.length / 48000.0) * (runtimeBpm / 60.0);
        }
        return left.length;
      }
      capture_telemetry_json(): string {
        return '{}';
      }
    };

    // Case (a): Stopped recording with countInBars=1 at startBeat=8.0 and user metronomeVolumeDb=-15 dB
    const stoppedProc = new WorkletCtor();
    const stoppedEvents: Record<string, unknown>[] = [];
    stoppedProc.port.postMessage = (msg) => stoppedEvents.push(msg);
    stoppedProc.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });
    stoppedProc.port.onmessage?.({ data: { type: 'load_script', source: 'bpm: 120' } });
    stoppedProc.port.onmessage?.({ data: { type: 'set_metronome', enabled: false, volumeDb: -15.0 } });
    metroCalls.length = 0;

    stoppedProc.port.onmessage?.({
      data: { type: 'start_take_recording', trackId: 'vox', startBeat: 8.0, countInBars: 1, beatsPerBar: 4 },
    });
    const micL = new Float32Array(128).fill(0.25);
    const micR = new Float32Array(128).fill(0.25);
    const outL = new Float32Array(128);
    const outR = new Float32Array(128);

    // During 1-bar count-in (750 quanta @ 120 BPM, 48 kHz): audible clicks render while arrangement holds at 8.0
    let maxClickPeak = 0.0;
    for (let q = 0; q < 749; q++) {
      stoppedProc.process([[micL, micR]], [[outL, outR]]);
      for (let i = 0; i < outL.length; i++) {
        const a = Math.abs(outL[i]);
        if (a > maxClickPeak) maxClickPeak = a;
      }
      expect(stoppedProc.isPlaying).toBe(false);
      expect(stoppedProc.currentBeat).toBeCloseTo(8.0, 5);
    }
    expect(maxClickPeak).toBeGreaterThan(0.05);
    expect(maxClickPeak).toBeLessThan(0.25); // respects -15 dB (10^(-15/20) ~= 0.1778, not -6 dB = 0.501)

    // Complete 750th count-in quantum -> arrangement playback & capture both start at beat 8.0
    stoppedProc.process([[micL, micR]], [[outL, outR]]);
    expect(stoppedProc.isPlaying).toBe(true);
    expect(runtimePlaying).toBe(true);
    const startedEvt = stoppedEvents.find((e) => e.type === 'take_recording_started');
    expect(startedEvt?.startBeat).toBeCloseTo(8.0, 5);
    expect(metroCalls.every((c) => Math.abs(c.volumeDb - -15.0) < 1e-6)).toBe(true);

    // Record 10 quanta of actual performance starting at beat 8.0
    for (let q = 0; q < 10; q++) {
      stoppedProc.process([[micL, micR]], [[outL, outR]]);
    }
    stoppedProc.port.onmessage?.({ data: { type: 'stop_take_recording', trackId: 'vox' } });
    const stoppedEvt = stoppedEvents.find((e) => e.type === 'take_recording_stopped');
    expect(stoppedEvt?.startBeat).toBeCloseTo(8.0, 5);
    expect(stoppedEvt?.totalFrames).toBe(10 * 128);

    // Case (b): Recording started while ALREADY playing at beat 0.0 with countInBars=1 (4 beats)
    metroCalls.length = 0;
    runtimeBeat = 0.0;
    runtimePlaying = false;
    const playingProc = new WorkletCtor();
    const playingEvents: Record<string, unknown>[] = [];
    playingProc.port.postMessage = (msg) => playingEvents.push(msg);
    playingProc.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });
    playingProc.port.onmessage?.({ data: { type: 'load_script', source: 'bpm: 120' } });
    playingProc.port.onmessage?.({ data: { type: 'set_metronome', enabled: false, volumeDb: -12.0 } });
    metroCalls.length = 0;
    playingProc.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 120.0 } });
    playingProc.port.onmessage?.({
      data: { type: 'start_take_recording', trackId: 'gtr', startBeat: 0.0, countInBars: 1, beatsPerBar: 4 },
    });
    expect(metroCalls).toEqual([{ enabled: true, volumeDb: -12.0 }]);

    // Run 750 count-in quanta (beats 0..4) + 20 capture quanta
    for (let q = 0; q < 770; q++) {
      playingProc.process([[micL, micR]], [[outL, outR]]);
    }
    expect(metroCalls).toEqual([
      { enabled: true, volumeDb: -12.0 },
      { enabled: false, volumeDb: -12.0 },
    ]);
    playingProc.port.onmessage?.({ data: { type: 'stop_take_recording', trackId: 'gtr' } });
    const gtrStarted = playingEvents.find((e) => e.type === 'take_recording_started');
    const gtrStopped = playingEvents.find((e) => e.type === 'take_recording_stopped');
    expect(gtrStarted?.startBeat).toBeCloseTo(4.0, 4);
    expect(gtrStopped?.startBeat).toBeCloseTo(4.0, 4);
    expect(gtrStopped?.totalFrames).toBe(20 * 128);
  });

  it('resets lastSentBpm/lastSentLoopStart on script_loaded, tracks mid-song tempo automation, quantizes schedule swaps to active beatsPerBar, and shares one cache version', () => {
    const clock = { nowSec: 0.0 };
    const { bridge, WorkletCtor } = bootRealWorkletAndBridgeVm(clock);

    // User manually sets BPM to 140 and loop to 8..16 (setting lastSentBpm & lastSentLoopStart)
    bridge.setBpm(140.0);
    bridge.setLoop(8.0, 8.0, true);

    // Paused user seek to beat 10 must not be clobbered back to 0 by an in-flight script_loaded
    bridge.seekToBeat(10.0);
    expect(bridge.getCurrentBeat()).toBeCloseTo(10.0, 5);

    // script_loaded arrives with BPM 96 and loop 0..12: must reset sticky lastSent* and accept new values
    // while preserving the paused playhead position
    bridge.ingestWorkletMessage({
      type: 'script_loaded',
      bpm: 96.0,
      loopStartBeat: 0.0,
      loopLengthBeats: 12.0,
      loopEnabled: true,
      beatsPerBar: 3.0,
      eventCount: 8,
      currentBeat: 0.0,
    });
    const afterLoad = JSON.parse(bridge.getLoopState()) as LoopStateDto;
    expect(afterLoad.bpm).toBeCloseTo(96.0, 5);
    expect(afterLoad.loopStart).toBeCloseTo(0.0, 5);
    expect(afterLoad.loopLen).toBeCloseTo(12.0, 5);
    expect(bridge.getCurrentBeat()).toBeCloseTo(10.0, 5);

    // Mid-song tempo automation shifts worklet telemetry BPM to 60 BPM (1 beat/sec) at beat 3.0
    bridge.setPlaying(true, 96.0);
    clock.nowSec = 2.0;
    bridge.ingestWorkletMessage({ type: 'telemetry', bpm: 60.0, currentBeat: 3.0 });
    clock.nowSec = 4.0; // +2s @ 60 BPM = +2.0 beats -> beat 5.0 (NOT 3.0 + 2*1.6 = 6.2)
    expect(bridge.getCurrentBeat()).toBeCloseTo(5.0, 5);

    // 3/4 schedule swap quantizes to beatsPerBar=3.0 (at beat 1.2 -> swaps at 3.0, NOT 4.0)
    const proc = new WorkletCtor();
    const schedEvents: Record<string, unknown>[] = [];
    proc.port.postMessage = (m) => schedEvents.push(m);
    proc.port.onmessage?.({ data: { type: 'load_script', source: `bpm: 120
meter: 3/4
` } });
    proc.port.onmessage?.({ data: { type: 'set_schedule', schedule: JSON.stringify({ bpm: 120, totalBeats: 12, drums: [] }) } });
    proc.port.onmessage?.({ data: { type: 'seek_to_beat', targetBeat: 1.2 } });
    proc.port.onmessage?.({ data: { type: 'set_playing', playing: true, bpm: 120 } });
    proc.port.onmessage?.({ data: { type: 'set_schedule', schedule: JSON.stringify({ bpm: 120, totalBeats: 6, drums: [] }) } });
    const swapEvt = schedEvents[schedEvents.length - 1];
    expect(swapEvt?.pendingBarSwapBeat).toBeCloseTo(3.0, 5);

    // M40.1: Verify sw.js, index.html, tonband.js, tona_rust_worklet.js, and tona_studio_worker.js use unified bare URLs (0 ?v= double-fetches)
    const indexHtml = fs.readFileSync(path.resolve(__dirname, '../../tona/web/index.html'), 'utf8');
    for (const file of ['tona_rust_worklet.js', 'tonband.js', 'tona_studio_worker.js', 'sw.js']) {
      const content = fs.readFileSync(path.join(COMPILED_DIR, file), 'utf8');
      expect(Array.from(content.matchAll(/\?v=[0-9]+/g))).toHaveLength(0);
    }
    expect(Array.from(indexHtml.matchAll(/\?v=[0-9]+/g))).toHaveLength(0);
  });

  it('tona_studio_worker.ts picks strictly newer revision on boot, flushes/re-acquires OPFS+samples on switch_project, and cleans OPFS+IDB on delete_project', async () => {
    const idbProjects = new Map<string, string>();
    const opfsProjectFiles = new Map<string, Uint8Array>();
    const acquiredOpfsProjects: string[] = [];
    const deletedOpfsEntries: string[] = [];
    const loadedManifests: string[] = [];

    const enc = new TextEncoder();
    const dec = new TextDecoder();

    // Seed stale OPFS snapshot (revision 3) vs strictly newer IDB snapshot (revision 9) for proj_alpha
    opfsProjectFiles.set('project_proj_alpha.snap', enc.encode(JSON.stringify({ revision: 3, code_text: 'bpm: 100' })));
    idbProjects.set('project:proj_alpha', JSON.stringify({ revision: 9, code_text: 'bpm: 140' }));
    // Seed proj_beta state and samples_manifest in IDB
    idbProjects.set('project:proj_beta', JSON.stringify({ revision: 5, code_text: 'bpm: 128' }));
    idbProjects.set(
      'proj_beta/samples_manifest',
      JSON.stringify({ version: 2, project_id: 'proj_beta', samples: [{ name: 'vox.wav', sample_rate: 48000, channels: 1 }] }),
    );
    opfsProjectFiles.set('project_proj_beta.snap', enc.encode(JSON.stringify({ revision: 5, code_text: 'bpm: 128' })));

    let activeState = { revision: 0, code_text: '' };
    let activeOpfsFile: string | null = null;
    const makeSyncHandle = (fileName: string) => ({
      fileName,
      truncate(sz: number): void {
        const cur = opfsProjectFiles.get(fileName) ?? new Uint8Array(0);
        opfsProjectFiles.set(fileName, cur.slice(0, sz));
      },
      write(buf: ArrayBufferView): number {
        const copy = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength).slice();
        opfsProjectFiles.set(fileName, copy);
        return copy.byteLength;
      },
      read(buf: ArrayBufferView): number {
        const src = opfsProjectFiles.get(fileName) ?? new Uint8Array(0);
        const dst = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
        const n = Math.min(src.byteLength, dst.byteLength);
        dst.set(src.subarray(0, n));
        return n;
      },
      flush(): void {},
      getSize(): number {
        return (opfsProjectFiles.get(fileName) ?? new Uint8Array(0)).byteLength;
      },
      close(): void {},
    });

    const fakeIndexedDb = {
      open: () => {
        const storeNames = new Set<string>(['projects', 'blobs']);
        const db = {
          objectStoreNames: { contains: (n: string) => storeNames.has(n) },
          createObjectStore: (n: string) => {
            storeNames.add(n);
            return {};
          },
          transaction: (name: string) => {
            const tx: { oncomplete: (() => void) | null; onerror: ((e: unknown) => void) | null; objectStore: () => Record<string, unknown> } = {
              oncomplete: null,
              onerror: null,
              objectStore: () => ({
                put: (rec: { key?: string; data?: string }) => {
                  if (name === 'projects' && typeof rec.key === 'string' && typeof rec.data === 'string') {
                    idbProjects.set(rec.key, rec.data);
                  }
                  setTimeout(() => tx.oncomplete?.(), 0);
                },
                delete: (key: string) => {
                  if (name === 'projects') idbProjects.delete(key);
                  setTimeout(() => tx.oncomplete?.(), 0);
                },
                get: (key: string) => {
                  const req: { result?: unknown; onsuccess: (() => void) | null; onerror: ((e: unknown) => void) | null } = {
                    onsuccess: null,
                    onerror: null,
                  };
                  setTimeout(() => {
                    const found = name === 'projects' ? idbProjects.get(key) : undefined;
                    req.result = found !== undefined ? { key, data: found, timestamp_ms: 1 } : undefined;
                    req.onsuccess?.();
                  }, 0);
                  return req;
                },
              }),
            };
            return tx;
          },
        };
        const openReq: { result: typeof db; onupgradeneeded: (() => void) | null; onsuccess: (() => void) | null; onerror: ((e: unknown) => void) | null } = {
          result: db,
          onupgradeneeded: null,
          onsuccess: null,
          onerror: null,
        };
        setTimeout(() => openReq.onsuccess?.(), 0);
        return openReq;
      },
    };

    const fakeNavigator = {
      storage: {
        getDirectory: async () => ({
          getDirectoryHandle: async (dirName: string) => ({
            getFileHandle: async (fileName: string) => ({
              createSyncAccessHandle: async () => {
                if (dirName === 'tona_projects') acquiredOpfsProjects.push(fileName);
                return makeSyncHandle(fileName);
              },
            }),
            removeEntry: async (fileName: string) => {
              deletedOpfsEntries.push(fileName);
              opfsProjectFiles.delete(fileName);
            },
          }),
        }),
      },
    };

    const hydratedSnapshots = new Map<string, string>();
    const workerScope: Record<string, unknown> = {
      Float32Array,
      Uint8Array,
      Int32Array,
      ArrayBuffer,
      DataView,
      TextEncoder,
      TextDecoder,
      Map,
      Set,
      Math,
      Number,
      String,
      Boolean,
      Object,
      Array,
      JSON,
      Date,
      Promise,
      Error,
      setTimeout,
      clearTimeout,
      setInterval,
      clearInterval,
      console,
      indexedDB: fakeIndexedDb,
      navigator: fakeNavigator,
      onmessage: null,
      postMessage: () => undefined,
      tona_studio_wasm_init_for_project: () => {
        activeState = { revision: 0, code_text: '' };
      },
      tona_studio_wasm_init: () => {
        activeState = { revision: 0, code_text: '' };
      },
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: (handle: { fileName: string; getSize(): number; read(b: Uint8Array): number }) => {
        activeOpfsFile = handle.fileName;
        const sz = handle.getSize();
        if (sz <= 0) return false;
        const buf = new Uint8Array(sz);
        handle.read(buf);
        activeState = JSON.parse(dec.decode(buf)) as { revision: number; code_text: string };
        return true;
      },
      tona_studio_wasm_save_snapshot: () => {
        const bytes = enc.encode(JSON.stringify(activeState));
        if (activeOpfsFile) opfsProjectFiles.set(activeOpfsFile, bytes);
        return bytes;
      },
      tona_studio_wasm_get_state_json: () => JSON.stringify(activeState),
      tona_studio_wasm_load_state_json: (json: string) => {
        activeState = JSON.parse(json) as { revision: number; code_text: string };
        return true;
      },
      tona_studio_wasm_load_samples_manifest_json: (json: string) => {
        loadedManifests.push(json);
        return true;
      },
      tona_studio_wasm_hydrate_project_catalog_json: () => true,
      tona_studio_wasm_hydrate_project_snapshot_json: (pid: string, json: string) => {
        hydratedSnapshots.set(pid, json);
        return true;
      },
      tona_studio_wasm_execute_bridge_command_json: () => JSON.stringify({ status: 'ok' }),
      tona_studio_wasm_dispatch_js_event: (ev: Record<string, unknown>) => {
        const req = (ev.request ?? {}) as Record<string, unknown>;
        if (req.cmd === 'switch_project') {
          const tid = String(req.target_id);
          const snap = hydratedSnapshots.get(tid);
          if (snap) activeState = JSON.parse(snap) as { revision: number; code_text: string };
          return JSON.stringify({
            shouldPersist: true,
            persistedStateJson: JSON.stringify(activeState),
            response: { type: 'bridge_response', response: { status: 'ok', active_project_id: tid } },
          });
        }
        if (req.cmd === 'delete_project') {
          const delId = String(req.target_id);
          activeState = JSON.parse(idbProjects.get('project:proj_alpha') ?? '{"revision":11,"code_text":"bpm: 155"}') as {
            revision: number;
            code_text: string;
          };
          return JSON.stringify({
            shouldPersist: true,
            persistedStateJson: JSON.stringify(activeState),
            response: {
              type: 'bridge_response',
              response: { status: 'ok', deleted_project_id: delId, active_project_id: 'proj_alpha' },
            },
          });
        }
        return JSON.stringify({ shouldPersist: false });
      },
    };
    workerScope.self = workerScope;
    workerScope.globalThis = workerScope;
    vm.runInContext(fs.readFileSync(path.join(COMPILED_DIR, 'tona_studio_worker.js'), 'utf8'), vm.createContext(workerScope));

    const dispatch = workerScope.onmessage as (ev: { data: unknown }) => Promise<void>;
    await dispatch({ data: { type: 'init', projectId: 'proj_alpha' } });
    // IDB revision 9 MUST beat stale OPFS revision 3!
    expect(activeState.revision).toBe(9);
    expect(activeState.code_text).toBe('bpm: 140');

    // Mutate proj_alpha in memory to revision 11, then bridge_command switch_project -> proj_beta
    activeState = { revision: 11, code_text: 'bpm: 155' };
    loadedManifests.length = 0;
    await dispatch({ data: { type: 'bridge_command', request: { cmd: 'switch_project', target_id: 'proj_beta' } } });
    // Outgoing proj_alpha flushed to IDB at rev 11, OPFS re-acquired for proj_beta, and proj_beta samples restored!
    expect(JSON.parse(idbProjects.get('project:proj_alpha') ?? '{}').revision).toBe(11);
    expect(acquiredOpfsProjects).toContain('project_proj_beta.snap');
    expect(loadedManifests.some((m) => m.includes('vox.wav'))).toBe(true);

    // Delete proj_beta -> cleans up IDB project:proj_beta, IDB proj_beta/samples_manifest, and OPFS project_proj_beta.snap!
    await dispatch({ data: { type: 'bridge_command', request: { cmd: 'delete_project', target_id: 'proj_beta' } } });
    expect(idbProjects.has('project:proj_beta')).toBe(false);
    expect(idbProjects.has('proj_beta/samples_manifest')).toBe(false);
    expect(deletedOpfsEntries).toContain('project_proj_beta.snap');
  });
});
