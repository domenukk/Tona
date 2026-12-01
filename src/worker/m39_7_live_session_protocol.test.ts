import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { describe, expect, it } from 'vitest';

const COMPILED_WEB_DIR = path.resolve(__dirname, '../../tona/web');

interface LiveSessionWasmTarget {
  launch_clip_slot?(trackId: string, sectionRef: string, now: boolean): boolean;
  launch_scene?(sectionRef: string, now: boolean): boolean;
  stop_clip_track?(trackId: string, now: boolean): boolean;
  set_launch_quantize?(quantizeBeats: number): void;
  set_follow_action?(sectionRef: string, action: string, repeats: number): boolean;
  morph_to_section?(sectionName: string, morphBars: number): number;
  back_to_arrangement?(now: boolean): void;
  set_punch_in_pad?(fxSlug: string, active: boolean, intensity: number): number;
  trigger_punch_in_fx?(fxSlug: string, active: boolean, intensity: number): void;
  session_state_json?(): string;
}

interface PunchInTrackerInstance {
  setPad(slug: string, active: boolean, intensity: number): number;
  isActive(slug: string): boolean;
  activeSlugs(): string[];
  count(): number;
  bitmask(): number;
}

interface LiveSessionBridgeGlobal {
  readonly IndependentPunchInPadTracker: new () => PunchInTrackerInstance;
  dispatchLiveSessionWorkletCommand(
    runtime: LiveSessionWasmTarget | null,
    msg: Record<string, unknown>,
    padTracker: PunchInTrackerInstance,
  ): {
    readonly handled: boolean;
    readonly eventType?: string;
    readonly activePadCount?: number;
    readonly activePadSlugs?: readonly string[];
    readonly activePadMask?: number;
    readonly durationBeats?: number;
    readonly sessionStateJson?: string;
    readonly error?: string;
  };
}

function readCompiledJs(fileName: string): string {
  return fs.readFileSync(path.join(COMPILED_WEB_DIR, fileName), 'utf8');
}

function loadLiveSessionBridge(): LiveSessionBridgeGlobal {
  const scope: Record<string, unknown> = {
    console,
    Math,
    Number,
    String,
    Boolean,
    Array,
    Object,
    Map,
    Set,
    JSON,
  };
  scope.globalThis = scope;
  vm.runInContext(readCompiledJs('live_session_bridge.js'), vm.createContext(scope));
  return scope.TonaLiveSessionBridge as LiveSessionBridgeGlobal;
}

describe('M39.7 Live Session Launcher & Multi-Pad Master Punch-In FX Protocol', () => {
  it('forwards clip launch, scene launch, stop track, quantize, follow action, smooth morph, back_to_arrangement, and independent multi-pad punch-in release via compiled tona_rust_worklet.js & tonband.js', () => {
    const calls: string[] = [];
    const postedToMain: Record<string, unknown>[] = [];
    const wasmMem = new WebAssembly.Memory({ initial: 4 });
    const leftPtr = 0;
    const rightPtr = 4096;
    const telemPtr = 8192;
    let activeMask = 0;

    const mockWasmRuntime = {
      load_script: (src: string) => {
        calls.push(`load_script:${src.length}`);
        return JSON.stringify({
          ok: true,
          bpm: 120,
          loop_start_beat: 0,
          loop_length_beats: 16,
          loop_enabled: true,
          node_count: 2,
          event_count: 8,
          diagnostics: [],
        });
      },
      set_playing: (p: boolean) => calls.push(`set_playing:${p}`),
      set_bpm: (b: number) => calls.push(`set_bpm:${b}`),
      set_loop: (s: number, l: number) => calls.push(`set_loop:${s}:${l}`),
      seek_to_beat_warm: (b: number) => calls.push(`seek_to_beat_warm:${b}`),
      set_node_parameter: (n: string, p: string, v: number) => {
        calls.push(`param:${n}.${p}=${v}`);
        return true;
      },
      launch_clip_slot: (trackId: string, sec: string, now: boolean) => {
        calls.push(`launch_clip_slot:${trackId}:${sec}:${now}`);
        return true;
      },
      launch_scene: (sec: string, now: boolean) => {
        calls.push(`launch_scene:${sec}:${now}`);
        return true;
      },
      stop_clip_track: (trackId: string, now: boolean) => {
        calls.push(`stop_clip_track:${trackId}:${now}`);
        return true;
      },
      set_launch_quantize: (q: number) => {
        calls.push(`set_launch_quantize:${q}`);
      },
      set_follow_action: (sec: string, act: string, reps: number) => {
        calls.push(`set_follow_action:${sec}:${act}:${reps}`);
        return true;
      },
      morph_to_section: (sec: string, bars: number) => {
        calls.push(`morph_to_section:${sec}:${bars}`);
        return bars * 4.0;
      },
      back_to_arrangement: (now: boolean) => {
        calls.push(`back_to_arrangement:${now}`);
      },
      set_punch_in_pad: (slug: string, active: boolean, intensity: number) => {
        calls.push(`set_punch_in_pad:${slug}:${active}:${intensity}`);
        const bit = slug === 'stutter16' ? 1 : slug === 'bit_crush' ? 256 : 4;
        activeMask = active ? activeMask | bit : activeMask & ~bit;
        return activeMask;
      },
      trigger_punch_in_fx: (slug: string, active: boolean, intensity: number) => {
        calls.push(`trigger_punch_in_fx:${slug}:${active}:${intensity}`);
      },
      session_state_json: () =>
        JSON.stringify({
          quantize_beats: 4.0,
          has_overrides: true,
          recording_armed: false,
          tracks: [{ track_name: 'lead', mode: 'playing', active_section_name: 'intro' }],
        }),
      current_beat: () => 2.5,
      planar_left_ptr: () => leftPtr,
      planar_right_ptr: () => rightPtr,
      render_planar_in_place: (frames: number) => frames,
      render_planar_block: (l: Float32Array, r: Float32Array) => {
        l.fill(0.1);
        r.fill(0.1);
        return l.length;
      },
      telemetry_f32_ptr: () => telemPtr,
      telemetry_f32_len: () => 768,
      capture_telemetry_in_place: () => 768,
      capture_telemetry_json: () => '{}',
    };

    const scope: Record<string, unknown> = {
      console,
      Math,
      Number,
      String,
      Boolean,
      Array,
      Object,
      Map,
      Set,
      JSON,
      Float32Array,
      Int32Array,
      Uint8Array,
      ArrayBuffer,
      WebAssembly,
      Date,
      Promise,
      setTimeout,
      clearTimeout,
      sampleRate: 48000,
      TonaWasmAudioRuntimeFactory: { create: () => mockWasmRuntime },
      tonband_wasm_bindgen: { wasm_linear_memory: () => wasmMem },
    };
    scope.globalThis = scope;
    const ctx = vm.createContext(scope);
    vm.runInContext(readCompiledJs('live_session_bridge.js'), ctx);
    vm.runInContext(readCompiledJs('tona_rust_worklet.js'), ctx);

    const ProcCtor = scope.TonaRustAudioWorkletProcessor as new () => {
      port: {
        onmessage: ((ev: { data: unknown }) => void) | null;
        postMessage: (msg: Record<string, unknown>) => void;
      };
      activePunchInPads: Set<string>;
      process: (inputs: Float32Array[][], outputs: Float32Array[][]) => boolean;
    };
    const proc = new ProcCtor();
    proc.port.postMessage = (msg: Record<string, unknown>) => {
      postedToMain.push(msg);
    };
    const send = (data: Record<string, unknown>): void => {
      proc.port.onmessage?.({ data });
    };

    send({ type: 'init_wasm', sampleRate: 48000, wasmMemory: wasmMem });
    send({ type: 'set_playing', playing: true, bpm: 120 });
    send({ type: 'set_launch_quantize', quantizeBeats: 4.0 });
    send({ type: 'launch_clip_slot', trackId: 'lead', sectionName: '#intro', now: true });
    send({ type: 'launch_clip_slot', trackId: 'bass', sectionName: '#drop', now: false });
    send({ type: 'stop_clip_track', trackId: 'lead', now: true });
    send({ type: 'set_follow_action', sectionName: '#intro', action: 'random', repeats: 2 });
    send({ type: 'launch_scene', sectionName: '#drop', now: false });

    // Smooth morph MUST call wasmRuntime.morph_to_section and NOT plain seek_to_beat_warm!
    const seeksBeforeMorph = calls.filter((c) => c.startsWith('seek_to_beat_warm:')).length;
    send({ type: 'morph_to_section', sectionName: '#drop', morphBars: 2.0 });
    const seeksAfterMorph = calls.filter((c) => c.startsWith('seek_to_beat_warm:')).length;
    expect(seeksAfterMorph).toBe(seeksBeforeMorph);
    expect(calls).toContain('morph_to_section:drop:2');
    expect(postedToMain.some((m) => m.type === 'section_morph_started')).toBe(true);

    send({ type: 'back_to_arrangement', now: true });

    // Independent multi-pad punch-in hold/release: releasing Pad A must NOT clear Pad B!
    send({ type: 'set_punch_in_pad', fxSlug: 'stutter16', active: true, intensity: 0.9 });
    send({ type: 'set_punch_in_pad', fxSlug: 'bit_crush', active: true, intensity: 0.8 });
    expect(proc.activePunchInPads.has('stutter16')).toBe(true);
    expect(proc.activePunchInPads.has('bit_crush')).toBe(true);
    send({ type: 'set_punch_in_pad', fxSlug: 'stutter16', active: false, intensity: 0.9 });
    expect(proc.activePunchInPads.has('stutter16')).toBe(false);
    expect(proc.activePunchInPads.has('bit_crush')).toBe(true);
    expect(activeMask & 256).toBe(256);
    expect(postedToMain.some((m) => m.type === 'session_state_updated')).toBe(true);
    const padUpdateEvents = postedToMain.filter((m) => m.type === 'punch_in_pads_updated');
    expect(padUpdateEvents.length).toBeGreaterThanOrEqual(3);
    const lastPadUpdate = padUpdateEvents[padUpdateEvents.length - 1];
    expect(lastPadUpdate.activePadCount).toBe(1);
    expect(lastPadUpdate.activePadSlugs).toEqual(['bit_crush']);

    expect(calls).toContain('set_launch_quantize:4');
    expect(calls).toContain('launch_clip_slot:lead:intro:true');
    expect(calls).toContain('launch_clip_slot:bass:drop:false');
    expect(calls).toContain('stop_clip_track:lead:true');
    expect(calls).toContain('set_follow_action:intro:random:2');
    expect(calls).toContain('launch_scene:drop:false');
    expect(calls).toContain('back_to_arrangement:true');

    // Verify 0 Float32Array heap allocations inside real-time process()!
    const outL = new Float32Array(128);
    const outR = new Float32Array(128);
    // Warm up linear memory views once before allocation gate.
    proc.process([], [[outL, outR]]);
    let f32Allocs = 0;
    const OrigFloat32Array = Float32Array;
    scope.Float32Array = new Proxy(OrigFloat32Array, {
      construct(target, args) {
        f32Allocs += 1;
        return Reflect.construct(target, args);
      },
    });
    for (let block = 0; block < 16; block += 1) {
      expect(proc.process([], [[outL, outR]])).toBe(true);
    }
    expect(f32Allocs).toBe(0);
  });

  it('exposes live session and independent multi-pad punch-in bridge methods on compiled tonband.js', () => {
    const sentToWorklet: Record<string, unknown>[] = [];
    const fakeWorkletNode = {
      port: {
        postMessage: (msg: Record<string, unknown>) => sentToWorklet.push(msg),
        onmessage: null,
      },
    };
    const scope: Record<string, unknown> = {
      console,
      Math,
      Number,
      String,
      Boolean,
      Array,
      Object,
      Map,
      Set,
      JSON,
      Float32Array,
      Int32Array,
      Uint8Array,
      ArrayBuffer,
      Date,
      Promise,
      AudioContext: class MockAudioContext {
        state = 'running';
        currentTime = 1.0;
        sampleRate = 48000;
        resume(): Promise<void> {
          return Promise.resolve();
        }
      },
      TonaRustAudioWorkletProcessor: {
        computePeaksCsv: () => '',
        extractInterleavedPcm: () => ({ pcm: new Float32Array(0), channels: 1 }),
        connectAudioNode: (
          _ctx: unknown,
          _wp: unknown,
          _onTel: unknown,
          onReady: (node: unknown, wb: unknown) => void,
        ) => onReady(fakeWorkletNode, null),
        recordPortTelemetry: () => {},
        formatTelemetryF32ToJson: () => '{}',
        trackActiveFilterNode: (_s: unknown, n: unknown) => String(n || 'master'),
        nowClock: () => 1.0,
        computeCurrentBeat: () => 4.0,
        pickAudioFile: () => {},
      },
    };
    const ctx = vm.createContext(scope);
    vm.runInContext(readCompiledJs('tonband.js'), ctx);

    const bridge = scope.TonbandBridge as {
      launchClipSlot(t: string, sec: string | number, now?: boolean): void;
      launchScene(sec: string | number, now?: boolean): void;
      stopClipTrack(t: string, now?: boolean): void;
      setLaunchQuantize(q: number): void;
      setFollowAction(sec: string | number, action: string, repeats?: number): void;
      morphToSection(sec: string, morphBars?: number): void;
      backToArrangement(now?: boolean): void;
      setPunchInPad(slug: string, active: boolean, intensity: number): void;
      getActivePunchInPads(): string[];
    };

    bridge.launchClipSlot('lead', '#intro', false);
    bridge.stopClipTrack('lead', true);
    bridge.setLaunchQuantize(4.0);
    bridge.setFollowAction('#intro', 'first', 2);
    bridge.morphToSection('#drop', 2.0);
    bridge.backToArrangement(true);
    bridge.setPunchInPad('tape_stop', true, 0.9);
    bridge.setPunchInPad('rhythmic_gate', true, 0.75);
    expect(bridge.getActivePunchInPads()).toEqual(['tape_stop', 'rhythmic_gate']);
    bridge.setPunchInPad('tape_stop', false, 0.9);
    expect(bridge.getActivePunchInPads()).toEqual(['rhythmic_gate']);

    expect(sentToWorklet.some((m) => m.type === 'launch_clip_slot' && m.trackId === 'lead' && m.sectionName === 'intro')).toBe(true);
    expect(sentToWorklet.some((m) => m.type === 'stop_clip_track' && m.trackId === 'lead')).toBe(true);
    expect(sentToWorklet.some((m) => m.type === 'set_launch_quantize' && m.quantizeBeats === 4.0)).toBe(true);
    expect(sentToWorklet.some((m) => m.type === 'set_follow_action' && m.action === 'first' && m.repeats === 2)).toBe(true);
    expect(sentToWorklet.some((m) => m.type === 'morph_to_section' && m.sectionName === 'drop' && m.morphBars === 2.0)).toBe(true);
    expect(sentToWorklet.some((m) => m.type === 'back_to_arrangement' && m.now === true)).toBe(true);
  });

  it('tracks independent multi-pad bitmask and dispatches typed live_session_bridge commands cleanly', () => {
    const { IndependentPunchInPadTracker, dispatchLiveSessionWorkletCommand } = loadLiveSessionBridge();
    const tracker = new IndependentPunchInPadTracker();
    const seen: string[] = [];
    const target: LiveSessionWasmTarget = {
      launch_clip_slot: (t, s, n) => {
        seen.push(`clip:${t}:${s}:${n}`);
        return true;
      },
      morph_to_section: (s, b) => {
        seen.push(`morph:${s}:${b}`);
        return b * 4.0;
      },
      set_punch_in_pad: (slug, a, i) => {
        seen.push(`pad:${slug}:${a}:${i}`);
        return tracker.bitmask();
      },
    };
    const r1 = dispatchLiveSessionWorkletCommand(
      target,
      { type: 'set_punch_in_pad', fxSlug: 'stutter16', active: true, intensity: 0.9 },
      tracker,
    );
    const r2 = dispatchLiveSessionWorkletCommand(
      target,
      { type: 'set_punch_in_pad', fxSlug: 'bit_crush', active: true, intensity: 0.8 },
      tracker,
    );
    const r3 = dispatchLiveSessionWorkletCommand(
      target,
      { type: 'set_punch_in_pad', fxSlug: 'stutter16', active: false, intensity: 0.9 },
      tracker,
    );
    expect(r1.activePadCount).toBe(1);
    expect(r2.activePadCount).toBe(2);
    expect(r3.activePadCount).toBe(1);
    expect(r3.activePadSlugs).toEqual(['bit_crush']);
    expect(tracker.isActive('bit_crush')).toBe(true);
    expect(tracker.isActive('stutter16')).toBe(false);

    const morphRes = dispatchLiveSessionWorkletCommand(
      target,
      { type: 'morph_to_section', sectionName: '#chorus', morphBars: 3.0 },
      tracker,
    );
    expect(morphRes.handled).toBe(true);
    expect(morphRes.durationBeats).toBe(12.0);
    expect(seen).toContain('morph:chorus:3');
  });
});
