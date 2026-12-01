import { webcrypto } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vm from 'node:vm';
import { describe, expect, it } from 'vitest';

const WEB_DIR = path.resolve(__dirname, '../../tona/web');
const readWebJs = (name: string): string => fs.readFileSync(path.join(WEB_DIR, name), 'utf8');

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  const digest = await webcrypto.subtle.digest('SHA-256', copy.buffer);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('');
}

interface RecordedFetchCall {
  readonly url: string;
  readonly method: string;
  readonly headers: Record<string, string>;
}

describe('M40.8e: Worker CAS Bearer auth & error events, FIFO serialization + mic take cancellation, and WebGL2 disposal', () => {
  it('[FE P0-2] attaches Bearer Authorization header on CAS PUT/GET and emits collab_sample_cas_error on non-2xx upload', async () => {
    const posted: Record<string, unknown>[] = [];
    const fetchCalls: RecordedFetchCall[] = [];
    const remoteStore = new Map<string, Uint8Array>();
    let nextPutStatus = 403;

    const fakeFetch = async (input: unknown, init?: RequestInit): Promise<Response> => {
      const url = String(input);
      const method = (init?.method ?? 'GET').toUpperCase();
      const rawHeaders = (init?.headers ?? {}) as Record<string, string>;
      const headers: Record<string, string> = {};
      for (const [k, v] of Object.entries(rawHeaders)) headers[k] = String(v);
      fetchCalls.push({ url, method, headers });

      if (method === 'PUT') {
        if (nextPutStatus >= 200 && nextPutStatus < 300) {
          const shaMatch = /\/api\/(?:tona|vibe)\/blobs\/([0-9a-f]{64})/i.exec(url);
          const rawBody = init?.body;
          if (shaMatch && rawBody && ArrayBuffer.isView(rawBody)) {
            const view = new Uint8Array(rawBody.buffer, rawBody.byteOffset, rawBody.byteLength);
            remoteStore.set(shaMatch[1].toLowerCase(), view.slice());
          }
          return { ok: true, status: nextPutStatus } as Response;
        }
        return { ok: false, status: nextPutStatus } as Response;
      }

      const getMatch = /\/api\/(?:tona|vibe)\/blobs\/([0-9a-f]{64})/i.exec(url);
      const found = getMatch ? remoteStore.get(getMatch[1].toLowerCase()) : undefined;
      if (!found) return { ok: false, status: 404 } as Response;
      return {
        ok: true,
        status: 200,
        arrayBuffer: async () => found.slice().buffer,
      } as Response;
    };

    const wasmStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_load_custom_sample_wav_bytes: () => JSON.stringify({ status: 'ok' }),
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: () => '{}',
      tona_studio_wasm_dispatch_worker_message_json: () => '{"shouldPersist":false}',
      tona_studio_wasm_dispatch_js_event: () => '{"shouldPersist":false}',
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{"revision":1}',
      tona_studio_wasm_load_state_json: () => true,
    });

    const scope: Record<string, unknown> = {
      Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
      TextEncoder, TextDecoder, setInterval, clearInterval, setTimeout, clearTimeout,
      crypto: webcrypto,
      fetch: fakeFetch,
      wasm_bindgen: wasmStub,
      location: { hash: '#s=collab_room_1' },
      postMessage: (msg: unknown) => {
        if (msg && typeof msg === 'object') posted.push(msg as Record<string, unknown>);
      },
      onmessage: null,
    };
    scope.globalThis = scope;
    scope.self = scope;

    vm.runInContext(readWebJs('tona_studio_worker.js'), vm.createContext(scope));
    const onmessage = scope.onmessage as ((ev: { data: unknown }) => Promise<void>) | null;
    if (!onmessage) throw new Error('tona_studio_worker did not register onmessage');

    await onmessage({ data: { type: 'init', projectId: 'collab_room_1' } });
    posted.length = 0;
    fetchCalls.length = 0;

    // 1. Upload with explicit authToken onto a failing 403 endpoint:
    //    must attach Bearer header, persist collabAuthToken, and emit `collab_sample_cas_error`!
    const failBytes = new Uint8Array([0x52, 0x49, 0x46, 0x46, 1, 2, 3, 4]);
    const failSha = await sha256Hex(failBytes);
    await onmessage({
      data: {
        type: 'upload_collab_sample_blob',
        logicalPath: 'samples/kick.wav',
        wavBytes: failBytes,
        sessionId: 'collab_room_1',
        apiBaseUrl: 'https://collab.tona.test',
        authToken: 'tok_alpha_99',
        requestId: 'req_fail_403',
      },
    });

    expect(fetchCalls).toHaveLength(1);
    expect(fetchCalls[0]?.method).toBe('PUT');
    expect(fetchCalls[0]?.headers.Authorization).toBe('Bearer tok_alpha_99');

    const errEvt = posted.find((m) => m.event === 'collab_sample_cas_error');
    expect(errEvt).toBeDefined();
    expect(errEvt?.type).toBe('collab_sample_cas_error');
    expect(errEvt?.sha256).toBe(failSha);
    expect(errEvt?.status).toBe(403);
    expect(String(errEvt?.error ?? '')).toContain('403');
    expect(posted.some((m) => m.type === 'collab_sample_cas_published')).toBe(false);

    // 2. Subsequent PUT (200) and remote GET hydration WITHOUT passing authToken again must reuse persisted `collabAuthToken`,
    //    and `set_collab_auth` updates it cleanly!
    posted.length = 0;
    fetchCalls.length = 0;
    nextPutStatus = 200;
    const okBytes = new Uint8Array([0x52, 0x49, 0x46, 0x46, 9, 8, 7, 6]);
    const okSha = await sha256Hex(okBytes);
    await onmessage({
      data: {
        type: 'upload_collab_sample_cas',
        logicalPath: 'samples/snare.wav',
        wavBytes: okBytes,
        sessionId: 'collab_room_1',
        apiBaseUrl: 'https://collab.tona.test',
      },
    });
    expect(fetchCalls[0]?.headers.Authorization).toBe('Bearer tok_alpha_99');
    expect(posted.some((m) => m.type === 'collab_sample_cas_published' && m.sha256 === okSha)).toBe(true);

    // Seed remote blob not in local worker memory and verify `set_collab_auth` + `hydrate_collab_sample_blob` GET header!
    const remoteBytes = new Uint8Array([0x52, 0x49, 0x46, 0x46, 11, 22, 33, 44]);
    const remoteSha = await sha256Hex(remoteBytes);
    remoteStore.set(remoteSha, remoteBytes);

    await onmessage({ data: { type: 'set_collab_auth', authToken: 'Bearer tok_rotated_77' } });
    fetchCalls.length = 0;
    posted.length = 0;
    await onmessage({
      data: {
        type: 'hydrate_collab_sample_blob',
        logicalPath: 'samples/remote_hat.wav',
        sha256: remoteSha,
        sessionId: 'collab_room_1',
        apiBaseUrl: 'https://collab.tona.test',
      },
    });
    expect(fetchCalls).toHaveLength(1);
    expect(fetchCalls[0]?.method).toBe('GET');
    expect(fetchCalls[0]?.headers.Authorization).toBe('Bearer tok_rotated_77');
    expect(posted.some((m) => m.type === 'collab_sample_cas_hydrated' && m.sha256 === remoteSha)).toBe(true);
  });

  it('[FE P1-2] serializes concurrent onmessage dispatches in strict FIFO order and cancels in-flight mic takes on project switch', async () => {
    const executionTrace: string[] = [];
    const committedTakes: { readonly project: string; readonly trackId: string; readonly takeName: string; readonly frames: number }[] = [];
    let releaseSlowSwitch: (() => void) | null = null;
    let activeWasmProj = 'proj_a';

    const fakeIndexedDB = {
      open: () => {
        const db = {
          objectStoreNames: { contains: () => true },
          transaction: () => {
            const tx: { oncomplete: (() => void) | null; onerror: null; objectStore?: unknown } = {
              oncomplete: null,
              onerror: null,
            };
            const fireDone = (): void => { queueMicrotask(() => tx.oncomplete?.()); };
            tx.objectStore = () => ({
              put: () => { fireDone(); return {}; },
              delete: () => { fireDone(); return {}; },
              get: (key: string) => {
                const req: { result: unknown; onsuccess: (() => void) | null; onerror: null } = {
                  result: undefined,
                  onsuccess: null,
                  onerror: null,
                };
                if (key === 'project:proj_b' && releaseSlowSwitch === null) {
                  releaseSlowSwitch = () => {
                    executionTrace.push('switch_idb_resolved');
                    req.result = { key, data: '{"revision":3,"code_text":"bpm: 95"}', timestamp_ms: 1 };
                    req.onsuccess?.();
                  };
                } else {
                  queueMicrotask(() => req.onsuccess?.());
                }
                return req;
              },
            });
            return tx;
          },
        };
        const openReq: { result: unknown; onsuccess: (() => void) | null; onupgradeneeded: null; onerror: null } = {
          result: db,
          onsuccess: null,
          onupgradeneeded: null,
          onerror: null,
        };
        queueMicrotask(() => openReq.onsuccess?.());
        return openReq;
      },
    };

    const wasmStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: (pid: string) => { activeWasmProj = pid; },
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_register_recorded_take_pcm_json: (trackId: string, takeName: string, pcmL: Float32Array) => {
        committedTakes.push({ project: activeWasmProj, trackId, takeName, frames: pcmL.length });
        return JSON.stringify({ ok: true, take_path: `audio/rec/${takeName}.wav`, track_id: trackId, revision: 5 });
      },
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: () => '{}',
      tona_studio_wasm_dispatch_worker_message_json: () => '{"shouldPersist":false}',
      tona_studio_wasm_dispatch_js_event: (raw: unknown, pid: string) => {
        activeWasmProj = pid;
        const tag = (raw as { tag?: string })?.tag ?? 'unknown';
        executionTrace.push(`dispatch:${tag}@${pid}`);
        return JSON.stringify({ shouldPersist: false, response: { type: 'ack', tag, pid } });
      },
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{"revision":2}',
      tona_studio_wasm_load_state_json: () => { activeWasmProj = 'proj_b'; return true; },
    });

    let portHandler: ((ev: { data: unknown }) => void) | null = null;
    const fakeAudioPort = {
      postMessage: () => undefined,
      start: () => undefined,
      set onmessage(fn: ((ev: { data: unknown }) => void) | null) { portHandler = fn; },
      get onmessage() { return portHandler; },
    };

    const scope: Record<string, unknown> = {
      Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
      TextEncoder, TextDecoder, setInterval, clearInterval, setTimeout, clearTimeout,
      crypto: webcrypto,
      indexedDB: fakeIndexedDB,
      wasm_bindgen: wasmStub,
      location: { hash: '#s=proj_a' },
      postMessage: () => undefined,
      onmessage: null,
    };
    scope.globalThis = scope;
    scope.self = scope;

    vm.runInContext(readWebJs('tona_studio_worker.js'), vm.createContext(scope));
    const onmessage = scope.onmessage as ((ev: { data: unknown }) => Promise<void>) | null;
    if (!onmessage) throw new Error('onmessage missing');

    await onmessage({ data: { type: 'init', projectId: 'proj_a', audioPort: fakeAudioPort } });
    if (!portHandler) throw new Error('audioPort.onmessage missing');
    const emitPort: (ev: { data: unknown }) => void = portHandler;

    // Accumulate mic take chunks in Project A (`proj_a`):
    emitPort({
      data: {
        type: 'take_recording_chunk',
        trackId: 'vox',
        takeName: 'proj_a_take1',
        pcmLeft: new Float32Array([0.4, 0.5, 0.6, 0.7]),
        pcmRight: new Float32Array([0.4, 0.5, 0.6, 0.7]),
      },
    });

    // Fire 3 un-awaited worker messages concurrently:
    //   1) `switch_project` -> `proj_b` (blocks on slow IndexedDB read!)
    //   2) `edit_1`
    //   3) `edit_2`
    const pSwitch = onmessage({ data: { type: 'switch_project', projectId: 'proj_b' } });
    const pEdit1 = onmessage({ data: { type: 'custom_event', tag: 'edit_1' } });
    const pEdit2 = onmessage({ data: { type: 'custom_event', tag: 'edit_2' } });

    // Wait several microtask turns while `pSwitch` is suspended at IndexedDB:
    await new Promise<void>((r) => setTimeout(r, 10));
    // Without FIFO serialization, `edit_1` and `edit_2` would have already dispatched on `proj_a`!
    expect(executionTrace).toEqual([]);

    // Release slow IndexedDB read for `proj_b`:
    if (!releaseSlowSwitch) throw new Error('Expected switch_project to await proj_b IndexedDB read');
    const unlock: () => void = releaseSlowSwitch;
    unlock();
    await Promise.all([pSwitch, pEdit1, pEdit2]);

    // Verify strict FIFO execution order on `proj_b`:
    expect(executionTrace).toEqual([
      'switch_idb_resolved',
      'dispatch:edit_1@proj_b',
      'dispatch:edit_2@proj_b',
    ]);

    // Now fire the trailing `take_recording_stopped` from Project A's cancelled take (even carrying tail samples!):
    emitPort({
      data: {
        type: 'take_recording_stopped',
        trackId: 'vox',
        takeName: 'proj_a_take1',
        pcmLeft: new Float32Array([0.8, 0.9]),
        pcmRight: new Float32Array([0.8, 0.9]),
        sampleRate: 48000,
      },
    });
    await new Promise<void>((r) => setTimeout(r, 5));
    expect(committedTakes).toHaveLength(0);

    // Record a fresh take in Project B (`proj_b`) and verify it commits cleanly to `proj_b`:
    emitPort({
      data: {
        type: 'take_recording_chunk',
        trackId: 'lead',
        takeName: 'proj_b_take1',
        pcmLeft: new Float32Array([0.1, 0.2, 0.3]),
        pcmRight: new Float32Array([0.1, 0.2, 0.3]),
      },
    });
    emitPort({
      data: {
        type: 'take_recording_stopped',
        trackId: 'lead',
        takeName: 'proj_b_take1',
        pcmLeft: new Float32Array([0.4]),
        pcmRight: new Float32Array([0.4]),
        sampleRate: 48000,
      },
    });
    expect(committedTakes).toEqual([
      { project: 'proj_b', trackId: 'lead', takeName: 'proj_b_take1', frames: 4 },
    ]);
  });

  it('[FE P1-11] disposes WebGL2 shaders, program, VAO, and loses WebGL2 context in renderAndMuxWebVideo finally block on both success and failure', async () => {
    const scope: Record<string, unknown> = {
      Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
    };
    scope.globalThis = scope;
    scope.self = scope;
    vm.runInContext(readWebJs('web_video_muxer.js'), vm.createContext(scope));

    const muxer = scope.TonaWebVideoMuxer as {
      renderAndMuxWebVideo(opts: Record<string, unknown>): Promise<{ readonly bytes: Uint8Array; readonly backend: string }>;
    };

    const makeTrackedGl = () => {
      const deletedShaders: unknown[] = [];
      const detachedShaders: unknown[] = [];
      const deletedPrograms: unknown[] = [];
      const deletedVaos: unknown[] = [];
      let loseContextCount = 0;

      const gl = {
        VERTEX_SHADER: 0x8b31,
        FRAGMENT_SHADER: 0x8b30,
        COMPILE_STATUS: 0x8b81,
        LINK_STATUS: 0x8b82,
        TRIANGLES: 0x0004,
        createShader: (stage: number) => ({ stage }),
        shaderSource: () => undefined,
        compileShader: () => undefined,
        getShaderParameter: () => true,
        detachShader: (_prog: unknown, sh: unknown) => { detachedShaders.push(sh); },
        deleteShader: (sh: unknown) => { deletedShaders.push(sh); },
        createProgram: () => ({ id: 'prog_1' }),
        attachShader: () => undefined,
        linkProgram: () => undefined,
        getProgramParameter: () => true,
        deleteProgram: (p: unknown) => { deletedPrograms.push(p); },
        getUniformLocation: (_p: unknown, name: string) => ({ name }),
        createVertexArray: () => ({ id: 'vao_1' }),
        bindVertexArray: () => undefined,
        deleteVertexArray: (v: unknown) => { deletedVaos.push(v); },
        viewport: () => undefined,
        useProgram: () => undefined,
        uniform1f: () => undefined,
        uniform2f: () => undefined,
        uniform3f: () => undefined,
        drawArrays: () => undefined,
        flush: () => undefined,
        getExtension: (ext: string) => (ext === 'WEBGL_lose_context' ? { loseContext: () => { loseContextCount += 1; } } : null),
      };
      return { gl, deletedShaders, detachedShaders, deletedPrograms, deletedVaos, getLoseCount: () => loseContextCount };
    };

    // 1. Success path:
    const successTrack = makeTrackedGl();
    const pcm = new Float32Array(8000).fill(0.25);
    const okRes = await muxer.renderAndMuxWebVideo({
      width: 320,
      height: 180,
      fps: 10,
      durationSeconds: 0.2,
      audioLeft: pcm,
      audioRight: pcm,
      sampleRate: 8000,
      canvasFactory: (w: number, h: number) => ({
        width: w,
        height: h,
        getContext: (mode: string) => (mode === 'webgl2' ? successTrack.gl : null),
      }),
      offlineEncoderFactory: () => ({
        extension: 'webm',
        mimeType: 'video/webm;codecs=vp9,opus',
        encodeFrame: () => undefined,
        finalize: async () => new Uint8Array([0x1a, 0x45, 0xdf, 0xa3, 1, 2]),
      }),
    });
    expect(okRes.backend).toBe('webgl2_shader');
    expect(successTrack.detachedShaders).toHaveLength(2);
    expect(successTrack.deletedShaders).toHaveLength(2);
    expect(successTrack.deletedPrograms).toHaveLength(1);
    expect(successTrack.deletedVaos).toHaveLength(1);
    expect(successTrack.getLoseCount()).toBe(1);

    // 2. Error path (encoder throws mid-render): `finally` MUST still dispose all WebGL2 resources!
    const failTrack = makeTrackedGl();
    await expect(
      muxer.renderAndMuxWebVideo({
        width: 320,
        height: 180,
        fps: 10,
        durationSeconds: 0.2,
        audioLeft: pcm,
        audioRight: pcm,
        sampleRate: 8000,
        canvasFactory: (w: number, h: number) => ({
          width: w,
          height: h,
          getContext: (mode: string) => (mode === 'webgl2' ? failTrack.gl : null),
        }),
        offlineEncoderFactory: () => ({
          extension: 'webm',
          mimeType: 'video/webm;codecs=vp9,opus',
          encodeFrame: () => { throw new Error('Simulated mid-export encoder failure'); },
          finalize: async () => new Uint8Array([1]),
        }),
      }),
    ).rejects.toThrow('Simulated mid-export encoder failure');

    expect(failTrack.deletedShaders).toHaveLength(2);
    expect(failTrack.deletedPrograms).toHaveLength(1);
    expect(failTrack.deletedVaos).toHaveLength(1);
    expect(failTrack.getLoseCount()).toBe(1);
  });

  it('normalizes inbound transferable Uint8Array fields (midi_bytes, als_bytes, bundle_bytes) into JSON arrays before WASM dispatch', async () => {
    const seenPayloads: unknown[] = [];
    const wasmStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: () => '{}',
      tona_studio_wasm_dispatch_worker_message_json: () => '{"shouldPersist":false}',
      tona_studio_wasm_dispatch_js_event: (payload: unknown) => {
        seenPayloads.push(JSON.parse(JSON.stringify(payload)));
        return '{"shouldPersist":false}';
      },
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{"revision":1}',
      tona_studio_wasm_load_state_json: () => true,
    });
    const scope: Record<string, unknown> = {
      Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, Map, Set, Math, Number, String, Boolean, Object, JSON, Date, console,
      TextEncoder, TextDecoder, setInterval, clearInterval, setTimeout, clearTimeout,
      wasm_bindgen: wasmStub,
      location: { hash: '' },
      postMessage: () => undefined,
      onmessage: null,
    };
    scope.globalThis = scope;
    scope.self = scope;

    vm.runInContext(readWebJs('tona_studio_worker.js'), vm.createContext(scope));
    const onmessage = scope.onmessage as ((ev: { data: unknown }) => Promise<void>) | null;
    if (!onmessage) throw new Error('tona_studio_worker did not register onmessage');

    await onmessage({ data: { type: 'init', projectId: 'midi_xfer_proj' } });
    await onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'req_mid',
        request: {
          cmd: 'import_midi_bytes',
          midi_bytes: new Uint8Array([0x4d, 0x54, 0x68, 0x64]),
          append: true,
        },
      },
    });
    expect(seenPayloads).toHaveLength(1);
    const req = (seenPayloads[0] as { request?: { midi_bytes?: unknown } }).request;
    expect(Array.isArray(req?.midi_bytes)).toBe(true);
    expect(req?.midi_bytes).toEqual([0x4d, 0x54, 0x68, 0x64]);
  });
});
