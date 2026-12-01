import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { compileWorkerSources } from './test_support/compile_worker_sources';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const COMPILED_DIR = path.join(REPO_ROOT, 'target', 'vitest_m39_9_compile');

beforeAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
  compileWorkerSources(REPO_ROOT, COMPILED_DIR);
});

afterAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
});

function readCompiledJs(fileName: string): string {
  return fs.readFileSync(path.join(COMPILED_DIR, fileName), 'utf8');
}

interface PostedCall {
  readonly message: unknown;
  readonly transfer: readonly unknown[] | undefined;
}

describe('M39.9: Transferable ArrayBuffer worker transfers (zero JSON float arrays) & Web Video Muxer', () => {
  it('transfers WAV/FLAC/ZIP Uint8Array and stereo Float32Array buffers via postMessage transferables', async () => {
    const postedCalls: PostedCall[] = [];
    const wavBytesSample = [0x52, 0x49, 0x46, 0x46, 0x24, 0x00, 0x00, 0x00];
    const flacBytesSample = [0x66, 0x4c, 0x61, 0x43, 0x00, 0x00, 0x00, 0x22];
    const zipBytesSample = [0x50, 0x4b, 0x03, 0x04, 0x14, 0x00, 0x00, 0x00];
    const leftPcmSample = [0.25, -0.5, 0.75, -0.125];
    const rightPcmSample = [-0.25, 0.5, -0.75, 0.125];

    let nextOutcomeJson = JSON.stringify({
      response: {
        type: 'bridge_response',
        requestId: 'req_1',
        response: {
          status: 'offline_audio_rendered',
          wav_bytes: wavBytesSample,
          left: leftPcmSample,
          right: rightPcmSample,
          sample_rate: 48000,
          bit_depth: 16,
          duration_seconds: 1.0,
        },
      },
      shouldPersist: false,
    });

    const wasmStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => true,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: () => '{}',
      tona_studio_wasm_dispatch_worker_message_json: () => nextOutcomeJson,
      tona_studio_wasm_dispatch_js_event: () => nextOutcomeJson,
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{}',
      tona_studio_wasm_load_state_json: () => true,
    });

    const scope: Record<string, unknown> = {
      Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
      TextDecoder, setInterval, clearInterval,
      wasm_bindgen: wasmStub,
      location: { hash: '' },
      postMessage: (message: unknown, transfer?: unknown[]) => postedCalls.push({ message, transfer }),
      onmessage: null,
    };
    scope.globalThis = scope;
    scope.self = scope;

    vm.runInContext(readCompiledJs('tona_studio_worker.js'), vm.createContext(scope));
    const onmessage = scope.onmessage as ((ev: { data: unknown }) => Promise<void>) | null;
    if (!onmessage) throw new Error('tona_studio_worker did not register onmessage');

    await onmessage({ data: { type: 'init', projectId: 'm39_9_transfer' } });
    postedCalls.length = 0;

    // 1. Offline WAV + stereo Float32Array PCM transfer
    await onmessage({ data: { type: 'bridge_command', requestId: 'req_1', request: { cmd: 'render_offline_audio' } } });
    expect(postedCalls).toHaveLength(1);
    const wavCall = postedCalls[0];
    expect(wavCall.transfer).toBeDefined();
    expect(wavCall.transfer?.length).toBe(3);

    const wavEnvelope = wavCall.message as { response: Record<string, unknown> };
    expect(wavEnvelope.response.wav_bytes).toBeInstanceOf(Uint8Array);
    expect(wavEnvelope.response.left).toBeInstanceOf(Float32Array);
    expect(wavEnvelope.response.right).toBeInstanceOf(Float32Array);
    expect(Array.isArray(wavEnvelope.response.left)).toBe(false);
    expect(Array.isArray(wavEnvelope.response.right)).toBe(false);
    expect(wavCall.transfer).toContain((wavEnvelope.response.wav_bytes as Uint8Array).buffer);
    expect(wavCall.transfer).toContain((wavEnvelope.response.left as Float32Array).buffer);
    expect(wavCall.transfer).toContain((wavEnvelope.response.right as Float32Array).buffer);

    // 2. Lossless FLAC transfer (`fLaC`)
    postedCalls.length = 0;
    nextOutcomeJson = JSON.stringify({
      response: {
        type: 'bridge_response',
        requestId: 'req_2',
        response: { status: 'flac_audio_exported', flac_bytes: flacBytesSample },
      },
      shouldPersist: false,
    });
    await onmessage({ data: { type: 'bridge_command', requestId: 'req_2', request: { cmd: 'export_flac_audio' } } });
    expect(postedCalls).toHaveLength(1);
    const flacCall = postedCalls[0];
    const flacResp = (flacCall.message as { response: Record<string, unknown> }).response;
    expect(flacResp.flac_bytes).toBeInstanceOf(Uint8Array);
    expect(Array.from((flacResp.flac_bytes as Uint8Array).slice(0, 4))).toEqual([0x66, 0x4c, 0x61, 0x43]);
    expect(flacCall.transfer).toEqual([(flacResp.flac_bytes as Uint8Array).buffer]);

    // 3. Stems ZIP transfer (`PK\x03\x04`)
    postedCalls.length = 0;
    nextOutcomeJson = JSON.stringify({
      response: {
        type: 'bridge_response',
        requestId: 'req_3',
        response: { status: 'stems_zip_exported', zip_bytes: zipBytesSample, entry_names: ['master.wav', 'lead.wav'] },
      },
      shouldPersist: false,
    });
    await onmessage({ data: { type: 'bridge_command', requestId: 'req_3', request: { cmd: 'export_stems_zip' } } });
    expect(postedCalls).toHaveLength(1);
    const zipCall = postedCalls[0];
    const zipResp = (zipCall.message as { response: Record<string, unknown> }).response;
    expect(zipResp.zip_bytes).toBeInstanceOf(Uint8Array);
    expect(Array.from((zipResp.zip_bytes as Uint8Array).slice(0, 4))).toEqual([0x50, 0x4b, 0x03, 0x04]);
    expect(zipCall.transfer).toEqual([(zipResp.zip_bytes as Uint8Array).buffer]);
  });

  it('negotiates real MediaRecorder codecs honestly, binds both audio + video tracks, and fails gracefully when unsupported', async () => {
    const scope: Record<string, unknown> = {
      Float32Array, Uint8Array, ArrayBuffer, Blob, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
      setInterval, clearInterval,
    };
    scope.globalThis = scope;
    scope.self = scope;

    vm.runInContext(readCompiledJs('web_video_muxer.js'), vm.createContext(scope));
    const muxer = scope.TonaWebVideoMuxer as {
      negotiateMuxContainerCodec(
        preferredFormat?: 'mp4' | 'webm',
        ctor?: { isTypeSupported?(mime: string): boolean },
      ): { readonly mimeType: string; readonly extension: string; readonly container: string };
      muxAudioAndCanvasToVideo(options: Record<string, unknown>): Promise<{
        readonly bytes: Uint8Array;
        readonly mimeType: string;
        readonly extension: string;
        readonly container: string;
        readonly hasAudioTrack: boolean;
        readonly hasVideoTrack: boolean;
      }>;
    };
    expect(muxer).toBeDefined();

    // 1. Honest container negotiation: browser requests 'mp4' but only supports WebM VP9+Opus -> honestly returns .webm!
    class WebmOnlyRecorder {
      static isTypeSupported(mime: string): boolean {
        return mime === 'video/webm;codecs=vp9,opus';
      }
      state = 'inactive';
      ondataavailable: ((ev: { data: Blob | null }) => void) | null = null;
      onerror: ((ev: { error?: unknown }) => void) | null = null;
      onstop: (() => void) | null = null;
      readonly boundStream: { readonly tracks: readonly { readonly kind: string; stopped: boolean }[] };
      readonly chosenMimeType: string;
      constructor(stream: unknown, opts?: unknown) {
        const s =
          typeof stream === 'object' && stream !== null && 'tracks' in stream && Array.isArray(stream.tracks)
            ? { tracks: stream.tracks }
            : { tracks: [] };
        const mime =
          typeof opts === 'object' && opts !== null && 'mimeType' in opts && typeof opts.mimeType === 'string'
            ? opts.mimeType
            : '';
        this.boundStream = s;
        this.chosenMimeType = mime;
      }
      start(): void {
        this.state = 'recording';
        // EBML header bytes for WebM container
        const ebmlPayload = new Uint8Array([0x1a, 0x45, 0xdf, 0xa3, 0x9f, 0x42, 0x86, 0x81, 0x01]);
        this.ondataavailable?.({ data: new Blob([ebmlPayload], { type: this.chosenMimeType }) });
      }
      stop(): void {
        this.state = 'inactive';
        this.onstop?.();
      }
    }

    const negotiated = muxer.negotiateMuxContainerCodec('mp4', WebmOnlyRecorder);
    expect(negotiated.mimeType).toBe('video/webm;codecs=vp9,opus');
    expect(negotiated.extension).toBe('webm');
    expect(negotiated.container).toBe('webm');

    // 2. Graceful error when NO codec is supported
    class UnsupportedRecorder {
      static isTypeSupported(): boolean { return false; }
      constructor() { /* noop */ }
    }
    expect(() => muxer.negotiateMuxContainerCodec('mp4', UnsupportedRecorder)).toThrow(/No supported audio\+video MediaRecorder codec/);

    // 3. Full mux pipeline binds BOTH captured canvas video track AND MediaStreamAudioDestinationNode audio track
    const videoTrack = { kind: 'video', stopped: false, stop() { this.stopped = true; } };
    const audioTrack = { kind: 'audio', stopped: false, stop() { this.stopped = true; } };
    let capturedFps = 0;
    let drawnFrames = 0;
    let audioCtxClosed = false;
    let combinedTracks: readonly { readonly kind: string }[] = [];

    class FakeMediaStream {
      readonly tracks: readonly { readonly kind: string; stopped: boolean }[];
      constructor(tracks: readonly { readonly kind: string; stopped: boolean }[]) {
        this.tracks = tracks;
        combinedTracks = tracks;
      }
    }

    const fakeCtx = {
      fillStyle: '',
      strokeStyle: '',
      lineWidth: 1,
      fillRect: () => { drawnFrames += 1; },
      beginPath: () => undefined,
      moveTo: () => undefined,
      lineTo: () => undefined,
      stroke: () => undefined,
    };

    const result = await muxer.muxAudioAndCanvasToVideo({
      width: 1280,
      height: 720,
      fps: 30,
      durationSeconds: 0.15,
      audioLeft: new Float32Array(4800).fill(0.4),
      audioRight: new Float32Array(4800).fill(-0.4),
      sampleRate: 48000,
      preferredFormat: 'mp4',
      frameIntervalMs: 5,
      canvasFactory: () => ({
        width: 1280,
        height: 720,
        getContext: () => fakeCtx,
        captureStream: (fps: number) => {
          capturedFps = fps;
          return { getVideoTracks: () => [videoTrack] };
        },
      }),
      audioContextFactory: () => {
        const ch0 = new Float32Array(4800);
        const ch1 = new Float32Array(4800);
        return {
          sampleRate: 48000,
          createBuffer: () => ({
            getChannelData: (idx: number) => (idx === 0 ? ch0 : ch1),
          }),
          createBufferSource: () => ({
            buffer: null,
            onended: null as (() => void) | null,
            connect: () => undefined,
            start: () => undefined,
            stop: () => undefined,
          }),
          createMediaStreamDestination: () => ({
            stream: { getAudioTracks: () => [audioTrack] },
          }),
          close: async () => { audioCtxClosed = true; },
        };
      },
      mediaRecorderCtor: WebmOnlyRecorder,
      mediaStreamCtor: FakeMediaStream,
    });

    expect(capturedFps).toBe(30);
    expect(drawnFrames).toBeGreaterThan(0);
    expect(combinedTracks.map((t) => t.kind)).toEqual(['video', 'audio']);
    expect(result.hasVideoTrack).toBe(true);
    expect(result.hasAudioTrack).toBe(true);
    expect(result.extension).toBe('webm');
    expect(result.mimeType).toBe('video/webm;codecs=vp9,opus');
    expect(Array.from(result.bytes.slice(0, 4))).toEqual([0x1a, 0x45, 0xdf, 0xa3]);
    expect(videoTrack.stopped).toBe(true);
    expect(audioTrack.stopped).toBe(true);
    expect(audioCtxClosed).toBe(true);

    // 4. M40.4: Comment/string-aware VideoOut shader parsing, WHATWG-compliant fallback, & default WebCodecs WebM muxing
    const fullMuxer = scope.TonaWebVideoMuxer as {
      resolveFullVideoDurationSeconds(req: number, frames: number, sr: number): number;
      extractScriptVideoDirectives(sourceCode?: string): {
        readonly preset?: string;
        readonly shaderSnippet?: string;
        readonly bloom?: number;
        readonly kaleidoscope?: number;
      };
      buildFragmentGlslFromOptions(opts: Record<string, unknown>): string;
      muxAudioAndCanvasToVideo(options: Record<string, unknown>): Promise<{
        readonly bytes: Uint8Array;
        readonly mimeType: string;
        readonly durationSeconds: number;
        readonly frameCount: number;
        readonly backend: string;
        readonly extension: string;
        readonly container: string;
        readonly hasAudioTrack: boolean;
        readonly hasVideoTrack: boolean;
      }>;
    };
    expect(fullMuxer.resolveFullVideoDurationSeconds(165.5, 165.5 * 8000, 8000)).toBeCloseTo(165.5, 3);
    expect(fullMuxer.resolveFullVideoDurationSeconds(0, 150 * 8000, 8000)).toBeCloseTo(150.0, 3);

    // (a) Comment/string-safe VideoOut(shader: "...") parsing & spec-valid #version 300 es GLSL (0 `shader:` leaks!)
    const richVsSource = [
      '// VideoOut(#acid_osc, shader: "COMMENTED_OUT_BROKEN")',
      '/* block comment shader: "ALSO_IGNORED" VideoOut(#minimal_grid) */',
      'viz = VideoOut(',
      '  scene: #kaleidoscope_tunnel,',
      '  bloom: 1.3,',
      '  kaleidoscope: 5,',
      '  shader: "vec3(\\n  clamp(u_bass, 0.0, 1.0),\\n  /* inline */ u_mid,\\n  0.5 + 0.5 * sin(u_beat)\\n)"',
      ')',
    ].join('\n');
    const parsedDir = fullMuxer.extractScriptVideoDirectives(richVsSource);
    expect(parsedDir.preset).toBe('kaleidoscope_tunnel');
    expect(parsedDir.bloom).toBeCloseTo(1.3, 3);
    expect(parsedDir.kaleidoscope).toBe(5);
    expect(parsedDir.shaderSnippet).not.toContain('shader:');
    expect(parsedDir.shaderSnippet).not.toContain('COMMENTED_OUT');
    expect(parsedDir.shaderSnippet).toContain('clamp(u_bass, 0.0, 1.0)');

    const wgslDir = fullMuxer.extractScriptVideoDirectives(
      'viz = VideoOut(#synthwave_crt, shader: "@fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }")',
    );
    expect(wgslDir.preset).toBe('synthwave_crt');
    expect(wgslDir.shaderSnippet).toBeUndefined();
    const wgslFallbackGlsl = fullMuxer.buildFragmentGlslFromOptions({
      sourceCode: 'viz = VideoOut(#synthwave_crt, shader: "@fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }")',
    });
    expect(wgslFallbackGlsl).toContain('#version 300 es');
    expect(wgslFallbackGlsl).not.toContain('@fragment');
    expect(wgslFallbackGlsl).not.toContain('shader:');

    const stmtGlsl = fullMuxer.buildFragmentGlslFromOptions({
      sourceCode: 'let my_fs = "vec3 c = vec3(uv.x, u_bass, u_high);\\nfragColor = vec4(c, 1.0);"\nviz = VideoOut(shader: my_fs)',
    });
    expect(stmtGlsl).toContain('#version 300 es');
    expect(stmtGlsl).toContain('void main()');
    expect(stmtGlsl).toContain('fragColor = vec4(c, 1.0);');
    expect(stmtGlsl).not.toContain('shader:');

    const assertValidGlslFragment = (src: string): boolean => {
      if (!src.startsWith('#version 300 es')) return false;
      if (src.includes('shader:') || src.includes('@fragment') || src.includes('SYNTAX_ERR')) return false;
      if (!/\bout\s+vec4\s+fragColor\s*;/.test(src)) return false;
      if (!/\bvoid\s+main\s*\(\s*\)\s*\{/.test(src)) return false;
      if (!/\bfragColor\s*=\s*[^;]+;/.test(src)) return false;
      let braces = 0;
      let parens = 0;
      for (const ch of src) {
        if (ch === '{') braces++;
        else if (ch === '}') braces--;
        else if (ch === '(') parens++;
        else if (ch === ')') parens--;
        if (braces < 0 || parens < 0) return false;
      }
      return braces === 0 && parens === 0;
    };

    const compiledFragments: string[] = [];
    const pushedBeats: number[] = [];
    const makeValidatingGl = (rejectAll: boolean) => ({
      VERTEX_SHADER: 0x8b31,
      FRAGMENT_SHADER: 0x8b30,
      COMPILE_STATUS: 0x8b81,
      LINK_STATUS: 0x8b82,
      TRIANGLES: 0x0004,
      createShader: (stage: number) => ({ stage, src: '', ok: false }),
      shaderSource: (sh: { stage: number; src: string }, src: string) => {
        sh.src = src;
        if (sh.stage === 0x8b30) compiledFragments.push(src);
      },
      compileShader: (sh: { stage: number; src: string; ok: boolean }) => {
        sh.ok = !rejectAll && (sh.stage === 0x8b31 ? srcHasMain(sh.src) : assertValidGlslFragment(sh.src));
      },
      getShaderParameter: (sh: { ok: boolean }) => sh.ok,
      deleteShader: () => undefined,
      createProgram: () => ({ linked: true }),
      attachShader: () => undefined,
      linkProgram: () => undefined,
      getProgramParameter: (p: { linked: boolean }) => !rejectAll && p.linked,
      deleteProgram: () => undefined,
      getUniformLocation: (_p: unknown, name: string) => ({ name }),
      createVertexArray: () => ({}),
      bindVertexArray: () => undefined,
      viewport: () => undefined,
      useProgram: () => undefined,
      uniform1f: (loc: { name: string }, val: number) => {
        if (loc.name === 'u_beat') pushedBeats.push(val);
      },
      uniform2f: () => undefined,
      uniform3f: () => undefined,
      drawArrays: () => undefined,
      flush: () => undefined,
    });
    const srcHasMain = (s: string): boolean => s.startsWith('#version 300 es') && s.includes('gl_Position');

    // WHATWG HTML §4.12.5.1.1 spec-compliant canvas mock: locks context mode on first getContext()!
    const makeSpecCanvasFactory = (glImpl: unknown) => {
      let createdCount = 0;
      return {
        get count(): number { return createdCount; },
        create: (w: number, h: number) => {
          createdCount += 1;
          let lockedMode: string | null = null;
          return {
            width: w,
            height: h,
            getContext: (kind: string) => {
              if (lockedMode !== null && lockedMode !== kind) {
                return null; // Spec: getContext('2d') after getContext('webgl2') ALWAYS returns null!
              }
              lockedMode = kind;
              return kind === 'webgl2' ? glImpl : fakeCtx;
            },
            captureStream: () => ({ getVideoTracks: () => [videoTrack] }),
          };
        },
      };
    };

    // (c) Install production WebCodecs VideoEncoder + VideoFrame + AudioEncoder + AudioData (NO offlineEncoderFactory!)
    let encodedVideoFrames = 0;
    let closedVideoFrames = 0;
    let encodedAudioFrames = 0;
    let closedAudioData = 0;
    scope.VideoFrame = class FakeVideoFrame {
      readonly timestamp: number;
      readonly duration: number;
      constructor(_src: unknown, init: { timestamp: number; duration: number }) {
        this.timestamp = init.timestamp;
        this.duration = init.duration;
      }
      close(): void { closedVideoFrames += 1; }
    };
    scope.VideoEncoder = class FakeVideoEncoder {
      static async isConfigSupported(cfg: { codec: string }): Promise<{ supported: boolean }> {
        return { supported: cfg.codec.startsWith('vp09') || cfg.codec === 'vp8' };
      }
      state = 'unconfigured';
      encodeQueueSize = 0;
      private readonly onOut: (chunk: {
        type: 'key' | 'delta';
        timestamp: number;
        duration: number;
        byteLength: number;
        copyTo(dst: Uint8Array): void;
      }) => void;
      constructor(init: { output: FakeVideoEncoder['onOut'] }) { this.onOut = init.output; }
      configure(): void { this.state = 'configured'; }
      encode(frame: { timestamp: number; duration: number }, opts?: { keyFrame?: boolean }): void {
        encodedVideoFrames += 1;
        const payload = new Uint8Array([0x9d, 0x01, 0x2a, encodedVideoFrames & 0xff]);
        this.onOut({
          type: opts?.keyFrame ? 'key' : 'delta',
          timestamp: frame.timestamp,
          duration: frame.duration,
          byteLength: payload.byteLength,
          copyTo: (dst: Uint8Array) => dst.set(payload),
        });
      }
      async flush(): Promise<void> { this.encodeQueueSize = 0; }
      close(): void { this.state = 'closed'; }
    };
    scope.AudioData = class FakeAudioData {
      readonly timestamp: number;
      constructor(init: { timestamp: number }) { this.timestamp = init.timestamp; }
      close(): void { closedAudioData += 1; }
    };
    scope.AudioEncoder = class FakeAudioEncoder {
      static async isConfigSupported(cfg: { codec: string }): Promise<{ supported: boolean }> {
        return { supported: cfg.codec === 'opus' };
      }
      state = 'unconfigured';
      encodeQueueSize = 0;
      private readonly onOut: (chunk: {
        type: 'key';
        timestamp: number;
        byteLength: number;
        copyTo(dst: Uint8Array): void;
      }) => void;
      constructor(init: { output: FakeAudioEncoder['onOut'] }) { this.onOut = init.output; }
      configure(): void { this.state = 'configured'; }
      encode(data: { timestamp: number }): void {
        encodedAudioFrames += 1;
        const pkt = new Uint8Array([0xfc, encodedAudioFrames & 0xff]);
        this.onOut({
          type: 'key',
          timestamp: data.timestamp,
          byteLength: pkt.byteLength,
          copyTo: (dst: Uint8Array) => dst.set(pkt),
        });
      }
      async flush(): Promise<void> { this.encodeQueueSize = 0; }
      close(): void { this.state = 'closed'; }
    };

    const glSurface = makeSpecCanvasFactory(makeValidatingGl(false));
    const longRes = await fullMuxer.muxAudioAndCanvasToVideo({
      width: 320,
      height: 180,
      fps: 2,
      durationSeconds: 150.0, // > 120s — MUST NOT clamp to 120s!
      startBeat: 16.0,
      bpm: 120.0,
      audioLeft: new Float32Array(8000).fill(0.35),
      audioRight: new Float32Array(8000).fill(-0.35),
      sampleRate: 8000,
      sourceCode: richVsSource,
      preferredFormat: 'webm',
      canvasFactory: glSurface.create,
    });
    expect(longRes.durationSeconds).toBe(150.0);
    expect(longRes.frameCount).toBe(300);
    expect(encodedVideoFrames).toBe(300);
    expect(closedVideoFrames).toBe(300);
    expect(encodedAudioFrames).toBeGreaterThan(0);
    expect(closedAudioData).toBe(encodedAudioFrames);
    expect(longRes.backend).toBe('webgl2_shader');
    expect(longRes.extension).toBe('webm');
    expect(longRes.mimeType).toBe('video/webm;codecs=vp9,opus');
    expect(longRes.hasVideoTrack).toBe(true);
    expect(longRes.hasAudioTrack).toBe(true);
    expect(glSurface.count).toBe(1);
    expect(compiledFragments).toHaveLength(1);
    expect(assertValidGlslFragment(compiledFragments[0])).toBe(true);
    expect(compiledFragments[0]).toContain('fragColor = vec4(vec3(');
    expect(pushedBeats).toHaveLength(300);
    expect(pushedBeats[0]).toBeCloseTo(16.0, 3);
    expect(pushedBeats[299]).toBeCloseTo(315.0, 3);

    // Verify real EBML/Matroska WebM structure: magic, DocType="webm", Info Duration=150000.0ms, V_VP9, A_OPUS, OpusHead, Clusters!
    expect(Array.from(longRes.bytes.slice(0, 4))).toEqual([0x1a, 0x45, 0xdf, 0xa3]);
    const asciiView = Array.from(longRes.bytes, (b) => (b >= 32 && b < 127 ? String.fromCharCode(b) : '.')).join('');
    expect(asciiView).toContain('webm');
    expect(asciiView).toContain('V_VP9');
    expect(asciiView).toContain('A_OPUS');
    expect(asciiView).toContain('OpusHead');
    // Locate EBML Duration element [0x44, 0x89, 0x88, <8-byte float64 ms>] and verify exact 150_000.0 ms!
    let durOffset = -1;
    for (let i = 0; i + 11 <= longRes.bytes.length; i++) {
      if (longRes.bytes[i] === 0x44 && longRes.bytes[i + 1] === 0x89 && longRes.bytes[i + 2] === 0x88) {
        durOffset = i + 3;
        break;
      }
    }
    expect(durOffset).toBeGreaterThan(0);
    const webmDurationMs = new DataView(
      longRes.bytes.buffer,
      longRes.bytes.byteOffset + durOffset,
      8,
    ).getFloat64(0, false);
    expect(webmDurationMs).toBeCloseTo(150_000.0, 3);

    // (b1) Broken custom GLSL retries built-in #version 300 es shader on the SAME WebGL2 context (1 canvas, 2 fragment compiles)
    compiledFragments.length = 0;
    const retrySurface = makeSpecCanvasFactory(makeValidatingGl(false));
    const retryRes = await fullMuxer.muxAudioAndCanvasToVideo({
      width: 160,
      height: 90,
      fps: 4,
      durationSeconds: 1.0,
      audioLeft: new Float32Array(800).fill(0.25),
      audioRight: new Float32Array(800).fill(-0.25),
      sampleRate: 8000,
      sourceCode: 'viz = VideoOut(#acid_osc, shader: "void main() { SYNTAX_ERR }")',
      canvasFactory: retrySurface.create,
    });
    expect(retryRes.backend).toBe('webgl2_shader');
    expect(retryRes.frameCount).toBe(4);
    expect(retrySurface.count).toBe(1);
    expect(compiledFragments).toHaveLength(2);
    expect(assertValidGlslFragment(compiledFragments[1])).toBe(true);

    // (b2) Total WebGL2 failure allocates a FRESH 2nd canvas for getContext('2d') (respects WHATWG HTML §4.12.5.1.1!)
    const fallbackSurface = makeSpecCanvasFactory(makeValidatingGl(true));
    const fallbackRes = await fullMuxer.muxAudioAndCanvasToVideo({
      width: 160,
      height: 90,
      fps: 4,
      durationSeconds: 1.0,
      audioLeft: new Float32Array(800).fill(0.25),
      audioRight: new Float32Array(800).fill(-0.25),
      sampleRate: 8000,
      sourceCode: 'viz = VideoOut(#synthwave_crt, bloom: 0.9)',
      canvasFactory: fallbackSurface.create,
    });
    expect(fallbackRes.backend).toBe('canvas2d_shader_fallback');
    expect(fallbackRes.frameCount).toBe(4);
    expect(fallbackSurface.count).toBe(2);
    expect(Array.from(fallbackRes.bytes.slice(0, 4))).toEqual([0x1a, 0x45, 0xdf, 0xa3]);
  });

  it('wires encodePcmToFlac and transferable load_sample_pcm on TonbandBridge', async () => {
    const workletPosts: { readonly msg: unknown; readonly transfer?: readonly unknown[] }[] = [];
    const flacMagic = new Uint8Array([0x66, 0x4c, 0x61, 0x43, 0x00, 0x00, 0x00, 0x22]);
    let flacCallArgs: { sr: number; bps: number; frames: number } | null = null;

    const fakePort = {
      postMessage: (msg: unknown, transfer?: unknown[]) => workletPosts.push({ msg, transfer }),
    };
    const fakeAudioCtx = {
      state: 'running',
      sampleRate: 48000,
      resume: async () => undefined,
      decodeAudioData: async () => ({
        sampleRate: 48000,
        numberOfChannels: 2,
        length: 4,
        getChannelData: () => new Float32Array([0.2, -0.2, 0.3, -0.3]),
      }),
    };

    const scope: Record<string, unknown> = {
      Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
      fetch: async () => ({ ok: true, arrayBuffer: async () => new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]).buffer }),
      AudioContext: function AudioContext() { return fakeAudioCtx; },
      tonband_wasm_bindgen: (() => {
        let initialized = false;
        return Object.assign(
          async () => { initialized = true; },
          {
            encode_pcm_to_flac_wasm: (l: Float32Array, _r: Float32Array, sr: number, bps: number) => {
              if (!initialized) throw new Error('window WASM bindgen called before init');
              flacCallArgs = { sr, bps, frames: l.length };
              return flacMagic;
            },
          },
        );
      })(),
      TonaRustAudioWorkletProcessor: {
        computePeaksCsv: () => '0.5,0.5',
        extractInterleavedPcm: () => ({ pcm: new Float32Array([0.1, -0.1, 0.2, -0.2]), channels: 2 }),
        connectAudioNode: (_ctx: unknown, _wp: unknown, _onTel: unknown, onReady: (node: unknown, wasmBytes: null) => void) => {
          onReady({ port: fakePort }, null);
        },
        recordPortTelemetry: () => undefined,
        formatTelemetryF32ToJson: () => '{}',
        trackActiveFilterNode: (_s: unknown, n: unknown) => String(n ?? ''),
        nowClock: () => 0,
        computeCurrentBeat: () => 0,
        pickAudioFile: () => undefined,
      },
    };
    scope.globalThis = scope;
    scope.self = scope;

    vm.runInContext(readCompiledJs('tonband.js'), vm.createContext(scope));
    const bridge = scope.TonbandBridge as {
      encodePcmToFlac(l: Float32Array, r: Float32Array, sr: number, bps?: number): Uint8Array;
      encodePcmToFlacAsync(l: Float32Array, r: Float32Array, sr: number, bps?: number): Promise<Uint8Array>;
      loadCustomSampleWavBytes(name: string, bytes: Uint8Array): void;
      loadSamplePcm(name: string, pcm: Float32Array, sr: number, ch: number): void;
    };

    // Calling sync encodePcmToFlac while windowWasmInitPromise === null must NOT throw on uninitialized bindgen
    const coldAttempt = bridge.encodePcmToFlac(new Float32Array([0.5, -0.5]), new Float32Array([0.5, -0.5]), 48000, 24);
    expect(coldAttempt.byteLength).toBe(0);
    // Explicit async call awaits lazy window WASM init and encodes valid FLAC
    const encoded = await bridge.encodePcmToFlacAsync(new Float32Array([0.5, -0.5]), new Float32Array([0.5, -0.5]), 48000, 24);
    expect(Array.from(encoded.slice(0, 4))).toEqual([0x66, 0x4c, 0x61, 0x43]);
    expect(flacCallArgs).toEqual({ sr: 48000, bps: 24, frames: 2 });
    // Subsequent sync call succeeds once window WASM is initialized
    expect(Array.from(bridge.encodePcmToFlac(new Float32Array([0.5, -0.5]), new Float32Array([0.5, -0.5]), 48000, 16).slice(0, 4))).toEqual([0x66, 0x4c, 0x61, 0x43]);

    bridge.loadCustomSampleWavBytes('kick_test.wav', new Uint8Array([0x52, 0x49, 0x46, 0x46]));
    await new Promise<void>((resolve) => setTimeout(resolve, 20));
    const loadSamplePost = workletPosts.find(
      (p) => typeof p.msg === 'object' && p.msg !== null && (p.msg as { type?: string }).type === 'load_sample_pcm',
    );
    expect(loadSamplePost).toBeDefined();
    expect(loadSamplePost?.transfer?.length).toBe(1);
    const pcmPayload = (loadSamplePost?.msg as { pcm: Float32Array }).pcm;
    expect(pcmPayload).toBeInstanceOf(Float32Array);
    expect(loadSamplePost?.transfer?.[0]).toBe(pcmPayload.buffer);
  });

  it('persists __tona_projects_catalog__ in IndexedDB and hydrates it back across worker teardown and reload', async () => {
    interface StoredProjectRow {
      readonly key: string;
      readonly data: string;
      readonly timestamp_ms: number;
    }
    interface SavedProjEntry {
      readonly project_id: string;
      readonly title: string;
      readonly bpm: number;
      readonly updated_at_ms: number;
      readonly revision: number;
      readonly is_active: boolean;
    }

    const persistentIdbProjects = new Map<string, StoredProjectRow>();

    function createFakeIndexedDb(): Record<string, unknown> {
      const storeNames = {
        contains: (name: string) => name === 'projects' || name === 'blobs',
      };
      const fakeDb = {
        objectStoreNames: storeNames,
        createObjectStore: () => undefined,
        transaction: (_storeName: string, _mode: string) => {
          const tx: {
            oncomplete: (() => void) | null;
            onerror: ((err: unknown) => void) | null;
            objectStore: () => {
              put: (record: StoredProjectRow) => void;
              get: (key: string) => {
                result: StoredProjectRow | undefined;
                onsuccess: (() => void) | null;
                onerror: ((err: unknown) => void) | null;
              };
              delete: (key: string) => void;
            };
          } = {
            oncomplete: null,
            onerror: null,
            objectStore: () => ({
              put: (record: StoredProjectRow) => {
                persistentIdbProjects.set(record.key, record);
                queueMicrotask(() => tx.oncomplete?.());
              },
              get: (key: string) => {
                const req: {
                  result: StoredProjectRow | undefined;
                  onsuccess: (() => void) | null;
                  onerror: ((err: unknown) => void) | null;
                } = {
                  result: persistentIdbProjects.get(key),
                  onsuccess: null,
                  onerror: null,
                };
                queueMicrotask(() => req.onsuccess?.());
                return req;
              },
              delete: (key: string) => {
                persistentIdbProjects.delete(key);
                queueMicrotask(() => tx.oncomplete?.());
              },
            }),
          };
          return tx;
        },
      };
      return {
        open: () => {
          const req: {
            result: typeof fakeDb;
            onupgradeneeded: (() => void) | null;
            onsuccess: (() => void) | null;
            onerror: ((err: unknown) => void) | null;
          } = {
            result: fakeDb,
            onupgradeneeded: null,
            onsuccess: null,
            onerror: null,
          };
          queueMicrotask(() => req.onsuccess?.());
          return req;
        },
      };
    }

    function spawnWorkerInstance() {
      const posted: PostedCall[] = [];
      let catalog: SavedProjEntry[] = [];
      let activeId = 'default_project';
      const hydratedCatalogCalls: string[] = [];
      const hydratedSnapshots = new Map<string, string>();

      const wasmStub = Object.assign(async () => undefined, {
        tona_studio_wasm_init: () => undefined,
        tona_studio_wasm_init_for_project: (pid: string) => { activeId = pid; },
        tona_studio_wasm_set_audio_port: () => undefined,
        tona_studio_wasm_attach_opfs_sync_handle: () => false,
        tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
        tona_studio_wasm_execute_bridge_command_json: () => '{}',
        tona_studio_wasm_dispatch_worker_message_json: () => '{}',
        tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
        tona_studio_wasm_tick_telemetry_json: () => '{}',
        tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
        tona_studio_wasm_load_snapshot: () => true,
        tona_studio_wasm_get_state_json: () => '{}',
        tona_studio_wasm_load_state_json: () => true,
        tona_studio_wasm_hydrate_project_catalog_json: (json: string) => {
          hydratedCatalogCalls.push(json);
          catalog = JSON.parse(json) as SavedProjEntry[];
          return true;
        },
        tona_studio_wasm_hydrate_project_snapshot_json: (pid: string, json: string) => {
          hydratedSnapshots.set(pid, json);
          return true;
        },
        tona_studio_wasm_dispatch_js_event: (eventData: unknown) => {
          const ev = eventData as { requestId?: string; request?: { cmd?: string; new_name?: string; target_id?: string; code?: string } };
          const cmd = ev.request?.cmd ?? '';
          const reqId = ev.requestId ?? 'req';
          if (cmd === 'create_project') {
            const title = ev.request?.new_name ?? 'Untitled';
            const pid = title.toLowerCase().replace(/[^a-z0-9]+/g, '_');
            activeId = pid;
            const entry: SavedProjEntry = {
              project_id: pid,
              title,
              bpm: 128,
              updated_at_ms: Date.now(),
              revision: 1,
              is_active: true,
            };
            catalog = [...catalog.map((p) => ({ ...p, is_active: false })), entry];
            return JSON.stringify({
              response: {
                type: 'bridge_response',
                requestId: reqId,
                response: {
                  status: 'project_created',
                  active_project_id: pid,
                  project: entry,
                  projects: catalog,
                  code: ev.request?.code ?? 'bpm: 128\n',
                },
              },
              shouldPersist: true,
              persistedStateJson: JSON.stringify({ source: ev.request?.code ?? 'bpm: 128\n', revision: 1 }),
            });
          }
          if (cmd === 'list_projects') {
            return JSON.stringify({
              response: {
                type: 'bridge_response',
                requestId: reqId,
                response: {
                  status: 'projects_listed',
                  active_project_id: activeId,
                  projects: catalog,
                },
              },
              shouldPersist: false,
            });
          }
          if (cmd === 'switch_project') {
            const target = ev.request?.target_id ?? activeId;
            activeId = target;
            const snap = hydratedSnapshots.get(target) ?? '{}';
            const parsed = JSON.parse(snap) as { source?: string };
            return JSON.stringify({
              response: {
                type: 'bridge_response',
                requestId: reqId,
                response: {
                  status: 'project_switched',
                  active_project_id: target,
                  projects: catalog,
                  code: parsed.source ?? '',
                },
              },
              shouldPersist: false,
            });
          }
          return JSON.stringify({ shouldPersist: false });
        },
      });

      const scope: Record<string, unknown> = {
        Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
        TextDecoder, setInterval, clearInterval, queueMicrotask,
        indexedDB: createFakeIndexedDb(),
        wasm_bindgen: wasmStub,
        location: { hash: '' },
        postMessage: (message: unknown, transfer?: unknown[]) => posted.push({ message, transfer }),
        onmessage: null,
      };
      scope.globalThis = scope;
      scope.self = scope;

      vm.runInContext(readCompiledJs('tona_studio_worker.js'), vm.createContext(scope));
      const onmessage = scope.onmessage as ((ev: { data: unknown }) => Promise<void>) | null;
      if (!onmessage) throw new Error('worker failed to register onmessage');
      return { onmessage, posted, hydratedCatalogCalls, hydratedSnapshots };
    }

    // Session 1: initialize worker and create 2 distinct projects
    const worker1 = spawnWorkerInstance();
    await worker1.onmessage({ data: { type: 'init', projectId: 'default_project' } });
    await worker1.onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'create_1',
        request: { cmd: 'create_project', new_name: 'Acid Warehouse', code: 'bpm: 136\nacid = Saw()\n' },
      },
    });
    await worker1.onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'create_2',
        request: { cmd: 'create_project', new_name: 'Ambient Drift', code: 'bpm: 92\npad = PolySynth()\n' },
      },
    });
    await new Promise<void>((resolve) => setTimeout(resolve, 20));
    expect(persistentIdbProjects.has('__tona_projects_catalog__')).toBe(true);

    // Tear down worker1 and spawn brand-new worker2 (simulating full browser page reload!)
    const worker2 = spawnWorkerInstance();
    await worker2.onmessage({ data: { type: 'init', projectId: 'ambient_drift' } });

    expect(worker2.hydratedCatalogCalls).toHaveLength(1);
    const hydratedTitles = (JSON.parse(worker2.hydratedCatalogCalls[0]) as SavedProjEntry[]).map((p) => p.title);
    expect(hydratedTitles).toEqual(['Acid Warehouse', 'Ambient Drift']);

    worker2.posted.length = 0;
    await worker2.onmessage({
      data: { type: 'bridge_command', requestId: 'list_after_reload', request: { cmd: 'list_projects' } },
    });
    expect(worker2.posted).toHaveLength(1);
    const listResp = (worker2.posted[0].message as { response: { status: string; projects: SavedProjEntry[] } }).response;
    expect(listResp.status).toBe('projects_listed');
    expect(listResp.projects.map((p) => p.title)).toEqual(['Acid Warehouse', 'Ambient Drift']);

    // Switching back to the first saved project after reload hydrates its snapshot from IndexedDB too!
    worker2.posted.length = 0;
    await worker2.onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'switch_after_reload',
        request: { cmd: 'switch_project', target_id: 'acid_warehouse' },
      },
    });
    const switchCall = worker2.posted.find(
      (p) => (p.message as { type?: string }).type === 'bridge_response',
    );
    expect(switchCall).toBeDefined();
    const switchResp = ((switchCall?.message ?? {}) as { response: { status: string; code: string } }).response;
    expect(switchResp.status).toBe('project_switched');
    expect(switchResp.code).toContain('bpm: 136');
  });
});
