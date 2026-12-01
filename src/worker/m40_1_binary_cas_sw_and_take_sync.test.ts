import { webcrypto } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vm from 'node:vm';
import { describe, expect, it } from 'vitest';

const WEB_DIR = path.resolve(__dirname, '../../tona/web');
const readWebFile = (name: string): string => fs.readFileSync(path.join(WEB_DIR, name), 'utf8');
const utf8Enc = new TextEncoder();
const utf8Dec = new TextDecoder();

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  const digest = await webcrypto.subtle.digest('SHA-256', copy.buffer);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('');
}

interface MockProjectRecord {
  readonly key: string;
  readonly data: string;
  readonly bytes?: Uint8Array;
  readonly timestamp_ms: number;
}

interface MockBlobRecord {
  readonly sha256: string;
  readonly bytes: Uint8Array;
  readonly byte_len: number;
  readonly timestamp_ms: number;
}

function createPersistentBrowserStorage() {
  const idbProjects = new Map<string, MockProjectRecord>();
  const idbBlobs = new Map<string, MockBlobRecord>();
  const opfsFiles = new Map<string, Uint8Array>();

  const indexedDB = {
    open: () => {
      const db = {
        objectStoreNames: { contains: (n: string) => n === 'projects' || n === 'blobs' },
        transaction: (storeName: string) => {
          const tx: Record<string, unknown> = { oncomplete: null, onerror: null };
          const fireComplete = (): void => {
            queueMicrotask(() => (tx.oncomplete as (() => void) | null)?.());
          };
          tx.objectStore = () => ({
            put: (rec: MockProjectRecord | MockBlobRecord) => {
              if (storeName === 'blobs') {
                const b = rec as MockBlobRecord;
                idbBlobs.set(b.sha256, { ...b, bytes: new Uint8Array(b.bytes) });
              } else {
                const p = rec as MockProjectRecord;
                idbProjects.set(p.key, {
                  ...p,
                  bytes: p.bytes ? new Uint8Array(p.bytes) : undefined,
                });
              }
              fireComplete();
              return {};
            },
            get: (key: string) => {
              const r: Record<string, unknown> = { result: undefined, onsuccess: null, onerror: null };
              queueMicrotask(() => {
                r.result = storeName === 'blobs' ? idbBlobs.get(key) : idbProjects.get(key);
                (r.onsuccess as (() => void) | null)?.();
              });
              return r;
            },
            delete: (key: string) => {
              if (storeName === 'blobs') idbBlobs.delete(key);
              else idbProjects.delete(key);
              fireComplete();
              return {};
            },
          });
          return tx;
        },
      };
      const openReq: Record<string, unknown> = { result: db, onupgradeneeded: null, onsuccess: null, onerror: null };
      queueMicrotask(() => (openReq.onsuccess as (() => void) | null)?.());
      return openReq;
    },
  };

  const makeDir = (prefix: string) => ({
    getDirectoryHandle: async (sub: string) => makeDir(`${prefix}${sub}/`),
    removeEntry: async (name: string) => {
      const fullPath = `${prefix}${name}`;
      if (!opfsFiles.delete(fullPath)) {
        const err = new Error(`OPFS entry not found: ${fullPath}`);
        err.name = 'NotFoundError';
        throw err;
      }
    },
    getFileHandle: async (name: string) => {
      const fullPath = `${prefix}${name}`;
      return {
        createSyncAccessHandle: async () => ({
          truncate: (newSize: number) => {
            const prev = opfsFiles.get(fullPath) ?? new Uint8Array(0);
            opfsFiles.set(fullPath, prev.slice(0, newSize));
          },
          write: (buf: ArrayBufferView) => {
            const copy = new Uint8Array(buf.byteLength);
            copy.set(new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength));
            opfsFiles.set(fullPath, copy);
            return copy.byteLength;
          },
          read: (buf: ArrayBufferView) => {
            const saved = opfsFiles.get(fullPath);
            if (!saved) return 0;
            const target = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
            const len = Math.min(saved.byteLength, target.byteLength);
            target.set(saved.subarray(0, len));
            return len;
          },
          flush: () => undefined,
          getSize: () => opfsFiles.get(fullPath)?.byteLength ?? 0,
          close: () => undefined,
        }),
      };
    },
  });

  const navigator = {
    onLine: true,
    storage: {
      persist: async () => true,
      getDirectory: async () => makeDir(''),
    },
  };

  return { idbProjects, idbBlobs, opfsFiles, indexedDB, navigator };
}

function makeTestWav(tagByte: number): Uint8Array {
  const out = new Uint8Array(52);
  out.set(utf8Enc.encode('RIFF'), 0);
  out.set(utf8Enc.encode('WAVE'), 8);
  out.set(utf8Enc.encode('fmt '), 12);
  out.set(utf8Enc.encode('data'), 36);
  out[44] = tagByte;
  out[45] = (tagByte * 7) & 0xff;
  out[46] = (tagByte * 13) & 0xff;
  out[47] = 0x5a;
  return out;
}

describe('M40.1 durable binary CAS, named-blob hydration, zero-copy transfers, single SW & take sync', () => {
  it('immediately emits DocumentUpdated/StateDelta + saves IDB snapshot on take_recording_stopped (including loop auto-punch rollovers)', async () => {
    const storage = createPersistentBrowserStorage();
    const posted: Record<string, unknown>[] = [];
    const fetchCalls: { method: string; url: string }[] = [];
    let audioPortHandler: ((ev: { data: unknown }) => void) | null = null;
    const casInWasm = new Map<string, Uint8Array>();
    let pendingCasHashes: string[] = [];
    let revision = 1;
    let currentCode = 'bpm: 120\nvox = Audio(in: 1)\n';
    const recordedTakes: { name: string; sha: string; beat: number }[] = [];

    const audioPort = {
      set onmessage(fn: ((ev: { data: unknown }) => void) | null) {
        audioPortHandler = fn;
      },
      get onmessage() {
        return audioPortHandler;
      },
      postMessage: () => undefined,
      start: () => undefined,
    };

    const scope: Record<string, unknown> = {
      console,
      crypto: webcrypto,
      Uint8Array,
      Float32Array,
      ArrayBuffer,
      DataView,
      TextEncoder,
      TextDecoder,
      JSON,
      Promise,
      Map,
      Set,
      Date,
      Math,
      Number,
      String,
      Boolean,
      Array,
      setTimeout,
      clearTimeout,
      setInterval,
      clearInterval,
      encodeURIComponent,
      indexedDB: storage.indexedDB,
      navigator: storage.navigator,
      postMessage: (msg: Record<string, unknown>) => posted.push(msg),
      onmessage: null,
      fetch: async (input: string, init?: RequestInit) => {
        const method = (init?.method ?? 'GET').toUpperCase();
        fetchCalls.push({ method, url: String(input) });
        return new Response('{"status":"ok"}', { status: 200 });
      },
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_save_snapshot: () => utf8Enc.encode(JSON.stringify({ revision, code_text: currentCode })),
      tona_studio_wasm_get_state_json: () => JSON.stringify({ revision, code_text: currentCode }),
      tona_studio_wasm_load_state_json: () => true,
      tona_studio_wasm_register_recorded_take_pcm_json: (
        trackId: string,
        takeName: string,
        pcmL: Float32Array,
        _pcmR: Float32Array,
        _sr: number,
        startBeat: number,
      ) => {
        revision += 1;
        const takeIdx = recordedTakes.length + 1;
        const takePath = takeName.endsWith('.wav') ? takeName : `audio/rec/${trackId}_take${takeIdx}.wav`;
        const wav = makeTestWav(takeIdx + Math.round(pcmL[0] * 10));
        // Deterministic precomputed SHA replaced in commit test via real sha256 below
        const sha = Array.from(pendingCasHashes)[0] ?? '';
        casInWasm.set(sha, wav);
        recordedTakes.push({ name: takePath, sha, beat: startBeat });
        currentCode += `\nsong {\n    ${trackId} ${startBeat >= 0 ? startBeat + 1 : 1} "${takePath}"\n}\n`;
        const stateJson = JSON.stringify({ revision, code_text: currentCode });
        const manifestJson = JSON.stringify({
          version: 2,
          project_id: 'take_proj',
          samples: recordedTakes.map((t) => ({ name: t.name, sha256: t.sha, byte_len: wav.byteLength, sample_rate: 48000, channels: 2 })),
        });
        return JSON.stringify({
          ok: true,
          status: 'document_updated',
          take_path: takePath,
          track_id: trackId,
          sha256: sha,
          revision,
          code: currentCode,
          state_json: stateJson,
          samples_manifest_json: manifestJson,
          envelope: {
            state_delta: {
              rev: revision,
              last_applied_client_seq: null,
              changed_slices: [
                { workspace: { active_file: 'main.tona', code_text: currentCode, open_tabs: ['main.tona'], is_dirty: false } },
              ],
            },
          },
          document_updated: { status: 'document_updated', code: currentCode, source: currentCode, revision },
        });
      },
      tona_studio_wasm_take_pending_cas_hashes_json: () => {
        const out = JSON.stringify(pendingCasHashes);
        pendingCasHashes = [];
        return out;
      },
      tona_studio_wasm_read_cas_blob_bytes: (sha: string) => casInWasm.get(sha) ?? new Uint8Array(0),
      tona_studio_wasm_take_pending_named_blob_ops_json: () => '[]',
      tona_studio_wasm_read_persisted_blob_bytes: () => new Uint8Array(0),
      tona_studio_wasm_hydrate_persisted_blob_bytes: () => true,
      tona_studio_wasm_dispatch_js_event: () => JSON.stringify({ shouldPersist: false }),
    };
    scope.self = scope;
    scope.globalThis = scope;

    vm.runInContext(readWebFile('tona_studio_worker.js'), vm.createContext(scope));
    const onmsg = scope.onmessage as (ev: { data: unknown }) => Promise<void>;
    await onmsg({ data: { type: 'init', projectId: 'default_project', audioPort } });
    expect(audioPortHandler).not.toBeNull();

    // Auto-punch loop cycle 1 (autoContinue: true)
    const wav1 = makeTestWav(4);
    const sha1 = await sha256Hex(wav1);
    casInWasm.set(sha1, wav1);
    pendingCasHashes = [sha1];
    audioPort.onmessage?.({
      data: {
        type: 'take_recording_stopped',
        trackId: 'vox',
        takeName: 'audio/rec/vox_take1.wav',
        startBeat: 4.0,
        pcmLeft: new Float32Array([0.3, -0.3, 0.2, -0.2]),
        pcmRight: new Float32Array([0.3, -0.3, 0.2, -0.2]),
        sampleRate: 48000,
        autoPunchCycle: 1,
        autoContinue: true,
      },
    });
    await new Promise<void>((r) => setTimeout(r, 25));

    // Auto-punch loop cycle 2 (rollover!)
    const wav2 = makeTestWav(5);
    const sha2 = await sha256Hex(wav2);
    casInWasm.set(sha2, wav2);
    pendingCasHashes = [sha2];
    audioPort.onmessage?.({
      data: {
        type: 'take_recording_stopped',
        trackId: 'vox',
        takeName: 'audio/rec/vox_take2.wav',
        startBeat: 4.0,
        pcmLeft: new Float32Array([0.3, 0.25, -0.25, 0.1]),
        pcmRight: new Float32Array([0.3, 0.25, -0.25, 0.1]),
        sampleRate: 48000,
        autoPunchCycle: 2,
        autoContinue: false,
      },
    });
    await new Promise<void>((r) => setTimeout(r, 25));

    const takeEnvelopes = posted.filter((m) => m.type === 'server_envelope' && m.status === 'document_updated');
    expect(takeEnvelopes).toHaveLength(2);
    expect(takeEnvelopes[0]?.takePath).toBe('audio/rec/vox_take1.wav');
    expect(takeEnvelopes[0]?.autoPunchCycle).toBe(1);
    expect(takeEnvelopes[1]?.takePath).toBe('audio/rec/vox_take2.wav');
    expect(takeEnvelopes[1]?.autoPunchCycle).toBe(2);
    expect(String(takeEnvelopes[1]?.code)).toContain('audio/rec/vox_take1.wav');
    expect(String(takeEnvelopes[1]?.code)).toContain('audio/rec/vox_take2.wav');

    // Verify immediate IDB snapshot + samples_manifest + binary CAS blob durability
    const persistedSnap = storage.idbProjects.get('project:default_project');
    expect(persistedSnap).toBeDefined();
    expect(persistedSnap?.data).toContain('audio/rec/vox_take1.wav');
    expect(persistedSnap?.data).toContain('audio/rec/vox_take2.wav');
    expect(storage.idbBlobs.get(sha1)?.bytes).toEqual(wav1);
    expect(storage.idbBlobs.get(sha2)?.bytes).toEqual(wav2);
    expect(storage.opfsFiles.get(`tona_cas/${sha1}.bin`)).toEqual(wav1);
    expect(storage.opfsFiles.get(`tona_cas/${sha2}.bin`)).toEqual(wav2);
    expect(fetchCalls).toHaveLength(0);
  });

  it('persists generated CAS WAVs (bounce/comp/freeze/consolidate/silence) + named blobs (jj & global presets) across worker reload', async () => {
    const storage = createPersistentBrowserStorage();
    const bounceWav = makeTestWav(11);
    const compWav = makeTestWav(22);
    const freezeWav = makeTestWav(33);
    const consolidateWav = makeTestWav(44);
    const silenceWav = makeTestWav(55);
    const [bounceSha, compSha, freezeSha, consolidateSha, silenceSha] = await Promise.all([
      sha256Hex(bounceWav),
      sha256Hex(compWav),
      sha256Hex(freezeWav),
      sha256Hex(consolidateWav),
      sha256Hex(silenceWav),
    ]);
    const allGenerated: readonly [string, string, Uint8Array][] = [
      ['audio/bounce/lead_bounce.wav', bounceSha, bounceWav],
      ['audio/rec/vox_comp1.wav', compSha, compWav],
      ['audio/freeze/pad.wav', freezeSha, freezeWav],
      ['audio/consolidate/drums_merged.wav', consolidateSha, consolidateWav],
      ['audio/silence.wav', silenceSha, silenceWav],
    ];

    const jjRepoPayload = JSON.stringify({
      commits: ['c_init', 'c_verse', 'c_chorus'],
      bookmarks: { main: 'c_chorus', verse_v1: 'c_verse' },
      op_log_len: 5,
    });
    const preset1 = { name: 'Warm Sub', device_type: 'LowPass', args: 'cutoff: 140hz' };
    const preset2 = { name: 'Air Sheen', device_type: 'HighShelf', args: 'gain: 3db' };

    // Session 1: generate all 5 WAV assets, save jj_repo.json, save preset 1, and delete a temp named blob
    {
      const wasmCas = new Map<string, Uint8Array>(allGenerated.map(([, s, b]) => [s, b]));
      const wasmNamed = new Map<string, Uint8Array>([
        ['proj_one/jj_repo.json', utf8Enc.encode(jjRepoPayload)],
        ['proj_one/scratch.bin', new Uint8Array([1, 2, 3])],
        ['__tona_user_device_presets__', utf8Enc.encode(JSON.stringify([preset1]))],
      ]);
      let queuedCas = allGenerated.map(([, s]) => s);
      let queuedNamed: { op: string; key: string }[] = [
        { op: 'put', key: 'proj_one/jj_repo.json' },
        { op: 'put', key: 'proj_one/scratch.bin' },
        { op: 'put', key: '__tona_user_device_presets__' },
      ];
      const manifestJson = JSON.stringify({
        version: 2,
        project_id: 'proj_one',
        samples: allGenerated.map(([name, sha, b]) => ({ name, sha256: sha, byte_len: b.byteLength, sample_rate: 48000, channels: 2 })),
      });

      const scope1: Record<string, unknown> = {
        console, crypto: webcrypto, Uint8Array, Float32Array, ArrayBuffer, DataView, TextEncoder, TextDecoder,
        JSON, Promise, Map, Set, Date, Math, Number, String, Boolean, Array, setTimeout, clearTimeout, setInterval, clearInterval, encodeURIComponent,
        indexedDB: storage.indexedDB, navigator: storage.navigator,
        postMessage: () => undefined, onmessage: null,
        tona_studio_wasm_init: () => undefined,
        tona_studio_wasm_init_for_project: () => undefined,
        tona_studio_wasm_set_audio_port: () => undefined,
        tona_studio_wasm_attach_opfs_sync_handle: () => false,
        tona_studio_wasm_get_state_json: () => JSON.stringify({ revision: 7, code_text: 'bpm: 128\n' }),
        tona_studio_wasm_load_state_json: () => true,
        tona_studio_wasm_take_pending_cas_hashes_json: () => { const r = JSON.stringify(queuedCas); queuedCas = []; return r; },
        tona_studio_wasm_read_cas_blob_bytes: (sha: string) => wasmCas.get(sha) ?? new Uint8Array(0),
        tona_studio_wasm_take_pending_named_blob_ops_json: () => { const r = JSON.stringify(queuedNamed); queuedNamed = []; return r; },
        tona_studio_wasm_read_persisted_blob_bytes: (key: string) => wasmNamed.get(key) ?? new Uint8Array(0),
        tona_studio_wasm_hydrate_persisted_blob_bytes: () => true,
        tona_studio_wasm_dispatch_js_event: () =>
          JSON.stringify({
            response: { type: 'bridge_response', requestId: 'r1', response: { status: 'document_updated' } },
            shouldPersist: true,
            persistedStateJson: JSON.stringify({ revision: 7, code_text: 'bpm: 128\n' }),
            persistedSamplesJson: manifestJson,
          }),
      };
      scope1.self = scope1;
      vm.runInContext(readWebFile('tona_studio_worker.js'), vm.createContext(scope1));
      const onmsg1 = scope1.onmessage as (ev: { data: unknown }) => Promise<void>;
      await onmsg1({ data: { type: 'init', projectId: 'proj_one' } });
      await onmsg1({ data: { type: 'bridge_command', requestId: 'r1', request: { cmd: 'bounce_in_place' } } });

      // Delete scratch.bin named blob and verify deletion flushes
      wasmNamed.delete('proj_one/scratch.bin');
      queuedNamed = [{ op: 'delete', key: 'proj_one/scratch.bin' }];
      await onmsg1({ data: { type: 'bridge_command', requestId: 'r2', request: { cmd: 'get_studio_state' } } });
    }

    for (const [, sha, bytes] of allGenerated) {
      expect(storage.opfsFiles.get(`tona_cas/${sha}.bin`)).toEqual(bytes);
      expect(storage.idbBlobs.get(sha)?.bytes).toEqual(bytes);
    }
    expect(storage.idbProjects.has('named_blob:proj_one/scratch.bin')).toBe(false);

    // Session 2 (fresh worker after page reload): hydrate BEFORE wasm_ready, verify single-pass binary Uint8Array hydration
    // (ZERO redundant `tona_studio_wasm_load_samples_manifest_json` re-decode!), verify jj_repo.json restored, append preset 2!
    const hydratedNamed = new Map<string, string>();
    const hydratedBinarySamples = new Map<string, Uint8Array>();
    let redundantManifestDecodeCalls = 0;
    let jsonCommandCalledWithWavBytes = false;
    let hydratedBeforeReady = false;
    {
      let activePresets: (typeof preset1)[] = [];
      let pendingOps2: { op: string; key: string }[] = [];
      const scope2: Record<string, unknown> = {
        console, crypto: webcrypto, Uint8Array, Float32Array, ArrayBuffer, DataView, TextEncoder, TextDecoder,
        JSON, Promise, Map, Set, Date, Math, Number, String, Boolean, Array, setTimeout, clearTimeout, setInterval, clearInterval, encodeURIComponent,
        indexedDB: storage.indexedDB, navigator: storage.navigator,
        postMessage: (msg: Record<string, unknown>) => {
          if (msg.type === 'wasm_ready') {
            hydratedBeforeReady =
              hydratedNamed.has('proj_one/jj_repo.json') &&
              hydratedNamed.has('__tona_user_device_presets__') &&
              hydratedBinarySamples.size === allGenerated.length;
          }
        },
        onmessage: null,
        tona_studio_wasm_init: () => undefined,
        tona_studio_wasm_init_for_project: () => undefined,
        tona_studio_wasm_set_audio_port: () => undefined,
        tona_studio_wasm_attach_opfs_sync_handle: () => false,
        tona_studio_wasm_get_state_json: () => JSON.stringify({ revision: 7, code_text: 'bpm: 128\n' }),
        tona_studio_wasm_load_state_json: () => true,
        tona_studio_wasm_load_samples_manifest_json: () => { redundantManifestDecodeCalls += 1; return true; },
        tona_studio_wasm_load_custom_sample_wav_bytes: (name: string, bytes: Uint8Array, _pid: string, markPending: boolean) => {
          expect(bytes).toBeInstanceOf(Uint8Array);
          expect(markPending).toBe(false);
          hydratedBinarySamples.set(name, new Uint8Array(bytes));
          return JSON.stringify({ status: 'waveform_pyramid_ready', sha256_hex: '' });
        },
        tona_studio_wasm_execute_bridge_command_json: (reqJson: string) => {
          if (reqJson.includes('wav_bytes')) jsonCommandCalledWithWavBytes = true;
          return '{"status":"ok"}';
        },
        tona_studio_wasm_hydrate_persisted_blob_bytes: (key: string, data: Uint8Array) => {
          const text = utf8Dec.decode(data);
          hydratedNamed.set(key, text);
          if (key === '__tona_user_device_presets__') {
            activePresets = JSON.parse(text) as (typeof preset1)[];
          }
          return true;
        },
        tona_studio_wasm_take_pending_cas_hashes_json: () => '[]',
        tona_studio_wasm_read_cas_blob_bytes: () => new Uint8Array(0),
        tona_studio_wasm_take_pending_named_blob_ops_json: () => { const r = JSON.stringify(pendingOps2); pendingOps2 = []; return r; },
        tona_studio_wasm_read_persisted_blob_bytes: (key: string) =>
          key === '__tona_user_device_presets__' ? utf8Enc.encode(JSON.stringify(activePresets)) : new Uint8Array(0),
        tona_studio_wasm_dispatch_js_event: () => {
          activePresets = [...activePresets, preset2];
          pendingOps2 = [{ op: 'put', key: '__tona_user_device_presets__' }];
          return JSON.stringify({
            response: { type: 'bridge_response', requestId: 'p2', response: { status: 'ok', presets: activePresets, saved: true } },
            shouldPersist: true,
            persistedStateJson: JSON.stringify({ revision: 8, code_text: 'bpm: 128\n' }),
          });
        },
      };
      scope2.self = scope2;
      vm.runInContext(readWebFile('tona_studio_worker.js'), vm.createContext(scope2));
      const onmsg2 = scope2.onmessage as (ev: { data: unknown }) => Promise<void>;
      await onmsg2({ data: { type: 'init', projectId: 'proj_one' } });

      expect(hydratedBeforeReady).toBe(true);
      expect(redundantManifestDecodeCalls).toBe(0);
      expect(jsonCommandCalledWithWavBytes).toBe(false);
      expect(hydratedNamed.get('proj_one/jj_repo.json')).toBe(jjRepoPayload);
      expect(hydratedNamed.has('proj_one/scratch.bin')).toBe(false);
      for (const [name, , expected] of allGenerated) {
        expect(hydratedBinarySamples.get(name)).toEqual(expected);
      }

      // Append preset 2 after reload -> preserves preset 1 and persists under global key across project switches
      await onmsg2({ data: { type: 'bridge_command', requestId: 'p2', request: { cmd: 'save_user_device_preset', preset: preset2.name } } });
      const savedGlobal = JSON.parse(storage.idbProjects.get('__tona_user_device_presets__')?.data ?? '[]') as (typeof preset1)[];
      expect(savedGlobal).toEqual([preset1, preset2]);
    }
  });

  it('deduplicates sample alias registration in worklet, skips window WASM init on AudioWorklet, deduplicates collab PUT, and blocks competing Flutter SW', async () => {
    const aliasCalls: { primary: string; aliases: string[]; len: number }[] = [];
    let legacyCalls = 0;
    let windowWasmInstantiations = 0;
    const registeredSwUrls: string[] = [];
    let staleFlutterSwUnregistered = false;
    const loadListeners: (() => void)[] = [];

    const mockSwReg = { scope: 'https://studio.local/' };
    const workletScope: Record<string, unknown> = {
      console, Math, Number, String, Boolean, Array, Set, Map, Float32Array, Uint8Array, Int32Array, ArrayBuffer, DataView, JSON, Promise,
      setTimeout, clearTimeout, setInterval, clearInterval,
      window: {
        addEventListener: (ev: string, cb: () => void) => { if (ev === 'load') loadListeners.push(cb); },
        dispatchEvent: () => true,
      },
      document: { getElementById: () => null, querySelector: () => null },
      navigator: {
        serviceWorker: {
          register: async (url: string) => { registeredSwUrls.push(String(url)); return mockSwReg; },
          getRegistrations: async () => [
            { active: { scriptURL: 'https://studio.local/flutter_service_worker.js?v=99' }, unregister: async () => { staleFlutterSwUnregistered = true; return true; } },
          ],
        },
        storage: { persist: async () => true },
      },
      AudioWorkletNode: class FakeAudioWorkletNode {
        port = { onmessage: null, postMessage: () => undefined };
        connect(): void {}
        disconnect(): void {}
      },
      AudioContext: class FakeAudioContext {
        state = 'running';
        sampleRate = 48000;
        currentTime = 0;
        destination = {};
        audioWorklet = { addModule: async () => undefined };
        resume = async () => undefined;
      },
      tonband_wasm_bindgen: Object.assign(
        async () => { windowWasmInstantiations += 1; return {}; },
        {},
      ),
      WasmAudioRuntime: class MockRuntime {
        register_sample_pcm(): void { legacyCalls += 1; }
        register_sample_pcm_with_aliases(primary: string, aliasesNewline: string, pcm: Float32Array): void {
          aliasCalls.push({ primary, aliases: aliasesNewline.split('\n'), len: pcm.length });
        }
        set_node_parameter(): boolean { return true; }
        trigger_punch_in_fx(): void {}
        render_planar_block(): number { return 128; }
        capture_telemetry_json(): string { return '{}'; }
      },
    };
    workletScope.globalThis = workletScope;
    workletScope.self = workletScope;

    const ctx = vm.createContext(workletScope);
    vm.runInContext(readWebFile('tona_rust_worklet.js'), ctx);
    vm.runInContext(readWebFile('tonband.js'), ctx);

    // 1. Trigger AudioWorklet playback -> fetchWasmBytes + connectAudioNode MUST NOT instantiate window WASM
    const wasmFetchUrls: { url: string; cache?: string }[] = [];
    workletScope.fetch = async (url: string, init?: RequestInit) => {
      wasmFetchUrls.push({ url: String(url), cache: init?.cache });
      return new Response(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]), { status: 200 });
    };
    const bridge = workletScope.TonbandBridge as { setPlaying(p: boolean, bpm: number): void };
    bridge.setPlaying(true, 128);
    await new Promise<void>((r) => setTimeout(r, 20));
    expect(windowWasmInstantiations).toBe(0);
    expect(wasmFetchUrls[0]).toEqual({ url: 'pkg/tonband_wasm_bg.wasm', cache: 'no-cache' });

    // 2. Verify competing Flutter service worker is intercepted and only single sw.js registers
    const navSw = (workletScope.navigator as { serviceWorker: { register: (u: string) => Promise<unknown> } }).serviceWorker;
    await navSw.register('flutter_service_worker.js?v=12345');
    for (const fn of loadListeners) fn();
    await new Promise<void>((r) => setTimeout(r, 20));
    expect(registeredSwUrls).toEqual(['sw.js']);
    expect(staleFlutterSwUnregistered).toBe(true);

    // 3. Verify worklet sample loading shares ONE buffer across foo.wav, audio/foo.wav, and @samples/foo.wav
    const WorkletCtor = workletScope.TonaRustAudioWorkletProcessor as new () => {
      sampleBank: Map<string, Float32Array>;
      port: { onmessage: ((ev: { data: unknown }) => void) | null; postMessage: (msg: unknown) => void };
    };
    const proc = new WorkletCtor();
    proc.port.onmessage?.({ data: { type: 'init_wasm', sampleRate: 48000 } });
    const sharedPcm = new Float32Array([0.25, -0.5, 0.75, -0.25]);
    proc.port.onmessage?.({ data: { type: 'load_sample_pcm', sampleName: 'audio/foo.wav', pcm: sharedPcm, sampleRate: 48000, channels: 2 } });

    expect(legacyCalls).toBe(0);
    expect(aliasCalls).toHaveLength(1);
    expect(aliasCalls[0]?.aliases).toEqual(expect.arrayContaining(['audio/foo.wav', 'foo.wav', '@samples/foo.wav']));
    expect(proc.sampleBank.get('foo.wav')).toBe(sharedPcm);
    expect(proc.sampleBank.get('audio/foo.wav')).toBe(sharedPcm);
    expect(proc.sampleBank.get('@samples/foo.wav')).toBe(sharedPcm);

    // 4. Verify cacheSampleWavBytes + loadSamplePcm + decodeEncodedAudioToWavBytes (.flac/.ogg/.mp3 -> RIFF WAV)
    //    and tonband.js line budget strictly < 300 + sw.js clean precache + post-PUT collab ordering
    const audioBridgeFull = workletScope.TonbandBridge as {
      cacheSampleWavBytes(name: string, bytes: Uint8Array): void;
      loadSamplePcm(name: string, pcm: Float32Array, sr: number, ch: number): void;
      getSampleWavBytes(name: string): Uint8Array | null;
      getSamplePeaksCsv(name: string): string;
      decodeEncodedAudioToWavBytes(bytes: Uint8Array): Promise<Uint8Array>;
    };
    (workletScope as { OfflineAudioContext?: unknown }).OfflineAudioContext = class FakeOfflineCtx {
      async decodeAudioData(): Promise<unknown> {
        return {
          length: 4,
          sampleRate: 48000,
          numberOfChannels: 2,
          getChannelData: (c: number) => (c === 0 ? new Float32Array([0.5, -0.5, 0.25, -0.25]) : new Float32Array([-0.5, 0.5, -0.25, 0.25])),
        };
      }
    };
    const decodedFlacWav = await audioBridgeFull.decodeEncodedAudioToWavBytes(new Uint8Array([0x66, 0x4c, 0x61, 0x43, 1, 2]));
    expect(utf8Dec.decode(decodedFlacWav.subarray(0, 4))).toBe('RIFF');
    expect(utf8Dec.decode(decodedFlacWav.subarray(8, 12))).toBe('WAVE');
    expect(decodedFlacWav.byteLength).toBe(44 + 4 * 2 * 2);
    audioBridgeFull.cacheSampleWavBytes('audio/bass.flac', decodedFlacWav);
    audioBridgeFull.loadSamplePcm('audio/bass.flac', new Float32Array([0.5, -0.5, 0.25, -0.25]), 48000, 2);
    expect(audioBridgeFull.getSampleWavBytes('audio/bass.flac')).toEqual(decodedFlacWav);
    expect(audioBridgeFull.getSamplePeaksCsv('audio/bass.flac')).toContain('0.5000');
    expect(windowWasmInstantiations).toBe(0);

    const audioJsLines = readWebFile('tonband.js').split('\n').length;
    expect(audioJsLines).toBeLessThan(300);
    expect(readWebFile('tona_studio_worker.js')).not.toContain('Array.from(wavBytes)');
    expect(readWebFile('sw.js')).not.toContain("'./flutter.js'");

    // 5. Verify worker collab_sample_cas_published fires strictly AFTER PUT /api/vibe/blobs/<sha> resolves
    const putStorage = createPersistentBrowserStorage();
    const putEvents: string[] = [];
    const putGate: { release: (() => void) | null } = { release: null };
    const putScope: Record<string, unknown> = {
      console, crypto: webcrypto, Uint8Array, Float32Array, ArrayBuffer, DataView, TextEncoder, TextDecoder,
      JSON, Promise, Map, Set, Date, Math, Number, String, Boolean, Array, setTimeout, clearTimeout, setInterval, clearInterval, encodeURIComponent,
      indexedDB: putStorage.indexedDB, navigator: putStorage.navigator,
      postMessage: (msg: Record<string, unknown>) => {
        if (msg.type === 'bridge_response' || msg.type === 'collab_sample_cas_published') putEvents.push(String(msg.type));
      },
      onmessage: null,
      fetch: async (_url: string, init?: RequestInit) => {
        if ((init?.method ?? 'GET').toUpperCase() === 'PUT') {
          putEvents.push('put_started');
          await new Promise<void>((res) => { putGate.release = res; });
          putEvents.push('put_resolved');
        }
        return new Response('{"status":"ok"}', { status: 200 });
      },
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_load_custom_sample_wav_bytes: () => JSON.stringify({ status: 'waveform_pyramid_ready', sha256_hex: 'b'.repeat(64) }),
      tona_studio_wasm_save_samples_manifest_json: () => '{"version":2,"samples":[]}',
      tona_studio_wasm_take_pending_cas_hashes_json: () => '[]',
      tona_studio_wasm_take_pending_named_blob_ops_json: () => '[]',
      tona_studio_wasm_dispatch_js_event: () => JSON.stringify({ shouldPersist: false }),
    };
    putScope.self = putScope;
    vm.runInContext(readWebFile('tona_studio_worker.js'), vm.createContext(putScope));
    const putOnMsg = putScope.onmessage as (ev: { data: unknown }) => Promise<void>;
    await putOnMsg({ data: { type: 'init', projectId: '#s=collab_order_99' } });
    const uploadDone = putOnMsg({
      data: {
        type: 'bridge_command',
        requestId: 'lc1',
        request: { cmd: 'load_custom_sample_wav', sample_name: 'audio/lead.wav', wav_bytes: makeTestWav(77) },
      },
    });
    await new Promise<void>((r) => setTimeout(r, 20));
    expect(putEvents).toEqual(['bridge_response', 'put_started']);
    expect(putEvents).not.toContain('collab_sample_cas_published');
    putGate.release?.();
    await uploadDone;
    expect(putEvents).toEqual(['bridge_response', 'put_started', 'put_resolved', 'collab_sample_cas_published']);
  });

  it('M40.8b: evicts unfreeze CAS blobs across RAM/OPFS/IDB, eliminates spurious 404 sample fetches, precaches Roboto-Regular.ttf, and routes multi-channel inputs with 0 allocs', async () => {
    // 1. Service Worker precaches local fallback Roboto-Regular.ttf
    const swSrc = readWebFile('sw.js');
    expect(swSrc).toContain("'./assets/fonts/fallback/Roboto-Regular.ttf'");

    // 2. Durable CAS eviction drains pending_cas_deletes across inMemoryCasBlobs, OPFS (tona_cas + cas_blobs), and IDB (blobs + cas_blob:<sha>) and warns on unexpected storage errors
    const storage = createPersistentBrowserStorage();
    const freezeWav = makeTestWav(512);
    const keepWav = makeTestWav(777);
    const freezeSha = await sha256Hex(freezeWav);
    const keepSha = await sha256Hex(keepWav);
    const wasmCas = new Map<string, Uint8Array>([[freezeSha, freezeWav], [keepSha, keepWav]]);
    let pendingAdds: string[] = [freezeSha, keepSha];
    let pendingDeletes: string[] = [];
    let throwOpfsPermError = false;
    const warnLogs: string[] = [];
    const customNavigator = {
      storage: {
        getDirectory: async () => {
          if (throwOpfsPermError) {
            const err = new Error('Simulated OPFS SecurityError');
            err.name = 'SecurityError';
            throw err;
          }
          return storage.navigator.storage.getDirectory();
        },
      },
    };
    const customConsole = {
      ...console,
      warn: (...args: unknown[]) => { warnLogs.push(args.map(String).join(' ')); },
    };
    const workerScope: Record<string, unknown> = {
      console: customConsole, crypto: webcrypto, Uint8Array, Float32Array, ArrayBuffer, DataView, TextEncoder, TextDecoder,
      JSON, Promise, Map, Set, Date, Math, Number, String, Boolean, Array, setTimeout, clearTimeout, setInterval, clearInterval, encodeURIComponent,
      indexedDB: storage.indexedDB, navigator: customNavigator,
      postMessage: () => undefined, onmessage: null,
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_take_pending_cas_hashes_json: () => { const out = pendingAdds; pendingAdds = []; return JSON.stringify(out); },
      tona_studio_wasm_take_pending_cas_deletes_json: () => { const out = pendingDeletes; pendingDeletes = []; return JSON.stringify(out); },
      tona_studio_wasm_read_cas_blob_bytes: (sha: string) => wasmCas.get(sha) ?? new Uint8Array(0),
      tona_studio_wasm_take_pending_named_blob_ops_json: () => '[]',
      tona_studio_wasm_read_persisted_blob_bytes: () => new Uint8Array(0),
      tona_studio_wasm_save_samples_manifest_json: () => '{"version":2,"samples":[]}',
      tona_studio_wasm_dispatch_js_event: () => JSON.stringify({ response: { type: 'bridge_response', response: { status: 'document_updated' } }, shouldPersist: true, persistedStateJson: '{"code_text":"bpm: 120","revision":2}' }),
    };
    workerScope.self = workerScope;
    vm.runInContext(readWebFile('tona_studio_worker.js'), vm.createContext(workerScope));
    const onMsg = workerScope.onmessage as (ev: { data: unknown }) => Promise<void>;
    await onMsg({ data: { type: 'init', projectId: 'unfreeze_evict_proj' } });

    // Persist both freezeSha and keepSha
    await onMsg({ data: { type: 'bridge_command', requestId: 'frz1', request: { cmd: 'dispatch_studio_event', event: { event_kind: 'freeze_track', track_id: 'lead' } } } });
    storage.opfsFiles.set(`cas_blobs/${freezeSha}.bin`, freezeWav);
    storage.idbProjects.set(`cas_blob:${freezeSha}`, { key: `cas_blob:${freezeSha}`, data: '', bytes: freezeWav, timestamp_ms: 1 });
    expect(storage.opfsFiles.has(`tona_cas/${freezeSha}.bin`)).toBe(true);
    expect(storage.idbBlobs.has(freezeSha)).toBe(true);
    expect(storage.opfsFiles.has(`tona_cas/${keepSha}.bin`)).toBe(true);

    // Unfreeze evicts freezeSha across RAM, OPFS, and IDB while preserving keepSha with 0 spurious NotFound warnings
    wasmCas.delete(freezeSha);
    pendingDeletes = [freezeSha];
    await onMsg({ data: { type: 'bridge_command', requestId: 'unfrz1', request: { cmd: 'dispatch_studio_event', event: { event_kind: 'unfreeze_track', track_id: 'lead' } } } });
    expect(storage.opfsFiles.has(`tona_cas/${freezeSha}.bin`)).toBe(false);
    expect(storage.opfsFiles.has(`cas_blobs/${freezeSha}.bin`)).toBe(false);
    expect(storage.idbBlobs.has(freezeSha)).toBe(false);
    expect(storage.idbProjects.has(`cas_blob:${freezeSha}`)).toBe(false);
    expect(storage.opfsFiles.has(`tona_cas/${keepSha}.bin`)).toBe(true);
    expect(storage.idbBlobs.has(keepSha)).toBe(true);
    expect(warnLogs).toHaveLength(0);

    // Verify inMemoryCasBlobs was cleared for freezeSha (sync_collab_sample_cas hits network) while keepSha stays cached locally
    const networkShas: string[] = [];
    workerScope.fetch = async (url: string) => { networkShas.push(String(url)); return new Response('missing', { status: 404 }); };
    await onMsg({ data: { type: 'sync_collab_sample_cas', sha256: keepSha, logicalPath: 'samples/keep.wav', sessionId: 'unfreeze_evict_proj' } });
    expect(networkShas).toHaveLength(0);
    await onMsg({ data: { type: 'sync_collab_sample_cas', sha256: freezeSha, logicalPath: 'audio/freeze/lead.wav', sessionId: 'unfreeze_evict_proj' } });
    expect(networkShas).toHaveLength(1);
    expect(networkShas[0]).toContain(freezeSha);

    // Verify unexpected OPFS storage errors during CAS delete are logged (never silently swallowed)
    warnLogs.length = 0;
    throwOpfsPermError = true;
    pendingDeletes = [keepSha];
    await onMsg({ data: { type: 'bridge_command', requestId: 'unfrz2', request: { cmd: 'dispatch_studio_event', event: { event_kind: 'unfreeze_track', track_id: 'pad' } } } });
    expect(warnLogs.some((line) => line.includes('OPFS binary blob delete error'))).toBe(true);

    // 3. Zero spurious 404s in preloadSample + 4. Multi-channel input routing (1/2, 3/4, 5/6, Mono 1..N, trackRoutes, out-of-range zero-fill, 0 RT allocs)
    const fetchedUrls: string[] = [];
    const gumCalls: Record<string, unknown>[] = [];
    const createdMicNodes: { channelCount: number; channelCountMode: string; channelInterpretation: string; connect: () => void; disconnect: () => void }[] = [];
    const workletPosted: Record<string, unknown>[] = [];
    const workletNodeStub = {
      channelCount: 2, channelCountMode: 'max', channelInterpretation: 'speakers',
      port: { postMessage: (m: Record<string, unknown>) => workletPosted.push(m), onmessage: null },
      connect: () => undefined, disconnect: () => undefined,
    };
    const audioScope: Record<string, unknown> = {
      console, Uint8Array, Float32Array, Int32Array, ArrayBuffer, DataView, Promise, Map, Set, Date, Math, Number, String, Boolean, Array, Object, Error, JSON,
      performance: { now: () => 0 }, setTimeout, clearTimeout,
      fetch: async (url: string) => { fetchedUrls.push(String(url)); return { ok: true, arrayBuffer: async () => new ArrayBuffer(16) }; },
      navigator: {
        mediaDevices: {
          getUserMedia: async (c: Record<string, unknown>) => {
            gumCalls.push(c);
            return { getTracks: () => [{ stop: () => undefined }] };
          },
        },
      },
      AudioContext: class MultiChCtx {
        sampleRate = 48000; state = 'running'; currentTime = 0; baseLatency = 0; outputLatency = 0;
        resume = async () => undefined;
        decodeAudioData = async () => ({ numberOfChannels: 1, length: 4, sampleRate: 48000, getChannelData: () => new Float32Array([0.2, -0.2, 0.2, -0.2]) });
        createMediaStreamSource = () => {
          const n = { channelCount: 2, channelCountMode: 'max', channelInterpretation: 'speakers', connect: () => undefined, disconnect: () => undefined };
          createdMicNodes.push(n);
          return n;
        };
      },
    };
    audioScope.globalThis = audioScope;
    const audioVm = vm.createContext(audioScope);
    vm.runInContext(readWebFile('tona_rust_worklet.js'), audioVm);
    const WorkletCtor = audioScope.TonaRustAudioWorkletProcessor as {
      new (): {
        port: { onmessage: ((ev: { data: unknown }) => void) | null; postMessage: (msg: Record<string, unknown>) => void };
        _handleMessage: (msg: Record<string, unknown>) => void;
        process: (inputs: Float32Array[][], outputs: Float32Array[][]) => boolean;
      };
      connectAudioNode: (ctx: unknown, p: unknown, onMsg: unknown, onReady: (node: typeof workletNodeStub, bytes: null, fb: boolean) => void) => void;
      preloadSample: (name: string, getCtx: () => unknown, peaksFn: () => string, cache: Map<string, string>, post: (m: Record<string, unknown>) => void) => void;
    };
    WorkletCtor.connectAudioNode = (_ctx, _p, _onMsg, onReady) => onReady(workletNodeStub, null, false);
    vm.runInContext(readWebFile('tonband.js'), audioVm);
    const bridge = audioScope.TonbandBridge as {
      loadSamplePcm: (name: string, pcm: Float32Array, sr: number, ch: number) => void;
      cacheSampleWavBytes: (name: string, bytes: Uint8Array) => void;
      loadCustomSampleWavBytes: (name: string, bytes: Uint8Array) => void;
      loadScript: (src: string) => void;
      playSampleSlice: (...args: unknown[]) => void;
      setInputRouting: (channelCount: number, inputRoute: string, trackRoutesJson?: string) => void;
      armAudioInput: (trackId: string, armed: boolean, deviceId?: string) => void;
    };

    // Trigger AudioContext init (fetches only built-in drum_break_120bpm.wav once)
    bridge.loadSamplePcm('samples/user_pcm.wav', new Float32Array([0.4, -0.4, 0.4, -0.4]), 48000, 1);
    bridge.cacheSampleWavBytes('samples/user_cached.wav', freezeWav);
    bridge.loadCustomSampleWavBytes('custom/user_wav.wav', keepWav);
    await new Promise<void>((r) => setTimeout(r, 15));
    fetchedUrls.length = 0;

    // Load script referencing all generated/CAS prefixes + hydrated custom samples + 1 genuine uncached sample
    bridge.loadScript([
      'bpm: 124',
      'a = Sample("samples/user_pcm.wav")',
      'b = Sample("/samples/user_cached.wav")',
      'c = Sample("user_wav.wav")',
      'k = Sample("samples/fresh_uncached_kick.wav")',
      'song {',
      '  vox 1 "audio/rec/vox_take2.wav" dur: 4beats',
      '  vox 2 "/audio/rec/vox_take3.wav" dur: 4beats',
      '  lead 1 "audio/bounce/lead_bip1.wav" dur: 4beats',
      '  pad 1 "/audio/freeze/pad.wav" dur: 4beats',
      '  gtr 1 "audio/consolidated/gtr_cons1.wav" dur: 4beats',
      '  vox 3 "audio/comp/vox_comp1.wav" dur: 4beats',
      '  fx 1 "audio/silence_clip.wav" dur: 4beats',
      '  fx 2 "/audio/silence_clip.wav" dur: 4beats',
      '}',
    ].join('\n'));
    const peaksMap = new Map<string, string>([['cached_peak_loop.wav', '0.5,0.5']]);
    WorkletCtor.preloadSample('samples/cached_peak_loop.wav', () => ({ decodeAudioData: async () => null }), () => '', peaksMap, () => undefined);
    bridge.playSampleSlice('/audio/bounce/chop_bip.wav', 0, 16, 0, 1, 0.25, 0, 8000, 1, 0.9, 1, false, 'lowpass');
    await new Promise<void>((r) => setTimeout(r, 15));
    expect(fetchedUrls).toEqual(['samples/fresh_uncached_kick.wav']);

    // Configure 4-channel input routing ("Stereo 3/4" + per-track routes) and verify getUserMedia + discrete node config
    bridge.setInputRouting(4, 'Stereo 3/4', JSON.stringify({ vox: 'Mono 3', synths: '5/6' }));
    bridge.armAudioInput('gtr', true, 'scarlett_18i8');
    await new Promise<void>((r) => setTimeout(r, 10));
    expect(gumCalls[0]).toEqual({
      audio: { autoGainControl: false, noiseSuppression: false, echoCancellation: false, channelCount: { ideal: 4 }, deviceId: { exact: 'scarlett_18i8' } },
    });
    expect(createdMicNodes[0]?.channelCount).toBe(4);
    expect(createdMicNodes[0]?.channelCountMode).toBe('explicit');
    expect(createdMicNodes[0]?.channelInterpretation).toBe('discrete');
    expect(workletNodeStub.channelCount).toBe(4);
    expect(workletNodeStub.channelInterpretation).toBe('discrete');
    const routingMsg = workletPosted.find((m) => m.cmd === 'set_input_routing');
    expect(routingMsg).toMatchObject({ cmd: 'set_input_routing', channelCount: 4, inputRoute: 'Stereo 3/4', trackRoutes: { vox: 'Mono 3', synths: '5/6' } });

    // Upgrade to 8 channels while armed -> re-acquires stream with ideal: 8; downgrade to 2 -> speakers mode
    bridge.setInputRouting(8, '5/6', JSON.stringify({ vox: 'Mono 3', synths: '7/8' }));
    await new Promise<void>((r) => setTimeout(r, 10));
    expect((gumCalls[1]?.audio as { channelCount?: { ideal?: number } })?.channelCount).toEqual({ ideal: 8 });
    expect(createdMicNodes[1]?.channelCount).toBe(8);
    expect(createdMicNodes[1]?.channelInterpretation).toBe('discrete');
    bridge.setInputRouting(2, '1/2');
    await new Promise<void>((r) => setTimeout(r, 10));
    expect(workletNodeStub.channelCount).toBe(2);
    expect(workletNodeStub.channelInterpretation).toBe('speakers');

    // Verify AudioWorkletProcessor.process() routes stereo pairs, mono channels, per-track overrides, and out-of-range zero-fill for BOTH recording & monitoring with 0 RT allocs
    const makeConstCh = (amp: number, len = 128): Float32Array => { const a = new Float32Array(len); a.fill(amp); return a; };
    const eightChInput: Float32Array[][] = [[
      makeConstCh(0.11), makeConstCh(0.22), makeConstCh(0.33), makeConstCh(0.44),
      makeConstCh(0.55), makeConstCh(0.66), makeConstCh(0.77), makeConstCh(0.88),
    ]];
    const twoChInput: Float32Array[][] = [[makeConstCh(0.11), makeConstCh(0.22)]];
    const runRoutedCapture = (
      inputs: Float32Array[][],
      channelCount: number,
      inputRoute: string,
      trackId: string,
      trackRoutes?: Record<string, string>,
    ): { recL: number; recR: number; monL: number; monR: number } => {
      const emitted: Record<string, unknown>[] = [];
      const proc = new WorkletCtor();
      proc.port = { onmessage: null, postMessage: (m) => emitted.push(m) };
      proc._handleMessage({ cmd: 'set_input_routing', channelCount, inputRoute, trackRoutes: trackRoutes ?? {} });
      proc._handleMessage({ type: 'arm_input', trackId, armed: true });
      proc._handleMessage({ type: 'set_input_monitoring', enabled: true, gain: 1.0 });
      proc._handleMessage({ type: 'start_take_recording', trackId, startBeat: 0, chunkFrames: 1024 });
      const outL = new Float32Array(128), outR = new Float32Array(128);
      proc.process(inputs, [[outL, outR]]);
      const monL = outL[0], monR = outR[0];
      proc._handleMessage({ type: 'stop_take_recording', trackId, endBeat: 1 });
      const stopped = emitted.find((e) => e.type === 'take_recording_stopped') as { pcmLeft: Float32Array; pcmRight: Float32Array };
      return { recL: stopped.pcmLeft[0], recR: stopped.pcmRight[0], monL, monR };
    };

    const expectRoute = (res: { recL: number; recR: number; monL: number; monR: number }, expL: number, expR: number): void => {
      expect(res.recL).toBeCloseTo(expL, 5);
      expect(res.recR).toBeCloseTo(expR, 5);
      expect(res.monL).toBeCloseTo(expL, 5);
      expect(res.monR).toBeCloseTo(expR, 5);
    };
    expectRoute(runRoutedCapture(eightChInput, 8, '1/2', 'gtr'), 0.11, 0.22);
    expectRoute(runRoutedCapture(eightChInput, 8, 'Stereo 1/2', 'gtr'), 0.11, 0.22);
    expectRoute(runRoutedCapture(eightChInput, 8, '3/4', 'gtr'), 0.33, 0.44);
    expectRoute(runRoutedCapture(eightChInput, 8, 'Stereo 3/4', 'gtr'), 0.33, 0.44);
    expectRoute(runRoutedCapture(eightChInput, 8, '5/6', 'gtr'), 0.55, 0.66);
    expectRoute(runRoutedCapture(eightChInput, 8, '1', 'vox'), 0.11, 0.11);
    expectRoute(runRoutedCapture(eightChInput, 8, 'mono_1', 'vox'), 0.11, 0.11);
    expectRoute(runRoutedCapture(eightChInput, 8, 'Mono 1', 'vox'), 0.11, 0.11);
    expectRoute(runRoutedCapture(eightChInput, 8, '3', 'vox'), 0.33, 0.33);
    expectRoute(runRoutedCapture(eightChInput, 8, 'mono_3', 'vox'), 0.33, 0.33);
    expectRoute(runRoutedCapture(eightChInput, 8, 'Mono 3', 'vox'), 0.33, 0.33);
    // Per-track route override beats default route while unlisted track uses default
    const trMap = { vox: 'Mono 4', synths: 'Stereo 7/8' };
    expectRoute(runRoutedCapture(eightChInput, 8, '1/2', 'vox', trMap), 0.44, 0.44);
    expectRoute(runRoutedCapture(eightChInput, 8, '1/2', 'synths', trMap), 0.77, 0.88);
    expectRoute(runRoutedCapture(eightChInput, 8, '3/4', 'bass', trMap), 0.33, 0.44);
    // Out-of-range channels strictly zero-fill (never leak ch1)
    expectRoute(runRoutedCapture(twoChInput, 4, '3/4', 'gtr'), 0.0, 0.0);
    expectRoute(runRoutedCapture(twoChInput, 4, 'Mono 3', 'vox'), 0.0, 0.0);
    expectRoute(runRoutedCapture(twoChInput, 4, '2/3', 'gtr'), 0.22, 0.0);
    expectRoute(runRoutedCapture(eightChInput, 2, '3/4', 'gtr'), 0.0, 0.0);

    // Verify 0 Float32Array allocations during steady-state multi-channel process() blocks
    let rtAllocs = 0;
    const allocScope: Record<string, unknown> = { ...audioScope };
    allocScope.Float32Array = new Proxy(Float32Array, {
      construct(target, args) { rtAllocs += 1; return Reflect.construct(target, args) as Float32Array; },
    });
    allocScope.globalThis = allocScope;
    vm.runInContext(readWebFile('tona_rust_worklet.js'), vm.createContext(allocScope));
    const AllocProcCtor = allocScope.TonaRustAudioWorkletProcessor as typeof WorkletCtor;
    const rtProc = new AllocProcCtor();
    rtProc.port = { onmessage: null, postMessage: () => undefined };
    rtProc._handleMessage({ cmd: 'set_input_routing', channelCount: 8, inputRoute: '3/4', trackRoutes: { vox: 'Mono 5' } });
    rtProc._handleMessage({ type: 'arm_input', trackId: 'vox', armed: true });
    rtProc._handleMessage({ type: 'set_input_monitoring', enabled: true, gain: 0.8 });
    rtProc._handleMessage({ type: 'start_take_recording', trackId: 'vox', startBeat: 0, chunkFrames: 8192 });
    const rtOut: Float32Array[][] = [[new Float32Array(128), new Float32Array(128)]];
    rtAllocs = 0;
    for (let b = 0; b < 32; b++) rtProc.process(eightChInput, rtOut);
    expect(rtAllocs).toBe(0);
    expect(rtOut[0][0][0]).toBeCloseTo(0.55 * 0.8, 5);
  });

  it('M40.8g: routes Uint8Array import_midi_bytes, import_project_bundle, import_als_bytes & all binary keys zero-copy without JSON.stringify', async () => {
    const storage = createPersistentBrowserStorage();
    const posted: Record<string, unknown>[] = [];
    const binaryImportCalls: { cmd: string; len: number; magic: string; meta: Record<string, unknown>; pid: string }[] = [];
    const casRegCalls: { path: string; sha: string; len: number }[] = [];
    const sampleWavCalls: { name: string; len: number }[] = [];
    let jsEventFallbacks = 0;

    const bundleSampleWav = makeTestWav(320);
    const bundleSampleSha = await sha256Hex(bundleSampleWav);
    const wasmCas = new Map<string, Uint8Array>();
    let pendingCas: string[] = [];

    const scope: Record<string, unknown> = {
      console, crypto: webcrypto, Uint8Array, Float32Array, ArrayBuffer, DataView, TextEncoder, TextDecoder, Object,
      JSON, Promise, Map, Set, Date, Math, Number, String, Boolean, Array, setTimeout, clearTimeout, setInterval, clearInterval, encodeURIComponent,
      indexedDB: storage.indexedDB, navigator: storage.navigator,
      postMessage: (msg: Record<string, unknown>) => posted.push(msg),
      onmessage: null,
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_get_state_json: () => JSON.stringify({ revision: 1, code_text: 'bpm: 120\n' }),
      tona_studio_wasm_save_samples_manifest_json: () => JSON.stringify({ version: 2, samples: [{ name: 'samples/pad.wav', sha256: bundleSampleSha, byte_len: bundleSampleWav.byteLength }] }),
      tona_studio_wasm_take_pending_cas_hashes_json: () => { const r = JSON.stringify(pendingCas); pendingCas = []; return r; },
      tona_studio_wasm_take_pending_cas_deletes_json: () => '[]',
      tona_studio_wasm_read_cas_blob_bytes: (sha: string) => wasmCas.get(sha) ?? new Uint8Array(0),
      tona_studio_wasm_take_pending_named_blob_ops_json: () => '[]',
      tona_studio_wasm_read_persisted_blob_bytes: () => new Uint8Array(0),
      tona_studio_wasm_load_custom_sample_wav_bytes: (name: string, bytes: Uint8Array) => {
        expect(bytes).toBeInstanceOf(Uint8Array);
        sampleWavCalls.push({ name, len: bytes.byteLength });
        return JSON.stringify({ status: 'waveform_pyramid_ready', track_id: name });
      },
      tona_studio_wasm_register_sample_cas_bytes: (path: string, sha: string, bytes: Uint8Array) => {
        expect(bytes).toBeInstanceOf(Uint8Array);
        expect(sha).toHaveLength(64);
        casRegCalls.push({ path, sha, len: bytes.byteLength });
        return JSON.stringify({ status: 'ok', logical_path: path, sha256_hex: sha });
      },
      tona_studio_wasm_import_binary_payload: (cmd: string, bytes: Uint8Array, metaJson: string, pid: string) => {
        expect(bytes).toBeInstanceOf(Uint8Array);
        // metaJson must NEVER contain serialized Uint8Array keys {"0":...} or raw byte arrays
        expect(metaJson).not.toContain('"0":');
        for (const k of ['midi_bytes', 'bundle_bytes', 'als_bytes', 'flac_bytes', 'wav_bytes', 'wavBytes', 'byte_data']) {
          expect(metaJson).not.toContain(`"${k}":`);
        }
        const meta = JSON.parse(metaJson) as Record<string, unknown>;
        const magic = utf8Dec.decode(bytes.subarray(0, Math.min(4, bytes.byteLength)));
        binaryImportCalls.push({ cmd, len: bytes.byteLength, magic, meta, pid });
        if (cmd === 'import_midi_bytes' && Boolean(meta.open_as_new_project)) {
          return JSON.stringify({
            response: {
              type: 'bridge_response', requestId: meta.requestId,
              response: {
                status: 'midi_project_imported', active_project_id: 'night_drive_42',
                project: { project_id: 'night_drive_42', title: 'night drive', bpm: 132, updated_at_ms: 1, revision: 1, is_active: true },
                projects: [{ project_id: 'night_drive_42', title: 'night drive', bpm: 132, updated_at_ms: 1, revision: 1, is_active: true }],
                code: 'bpm: 132\n', source: 'bpm: 132\n', revision: 1,
              },
            },
            shouldPersist: true, persistedStateJson: JSON.stringify({ revision: 1, code_text: 'bpm: 132\n' }),
          });
        }
        if (cmd === 'import_project_bundle' || cmd === 'import_seekable_tona_bundle_v3') {
          wasmCas.set(bundleSampleSha, bundleSampleWav);
          pendingCas = [bundleSampleSha];
          return JSON.stringify({
            response: { type: 'bridge_response', requestId: meta.requestId, response: { status: 'document_updated', code: 'bpm: 126\n', revision: 5 } },
            shouldPersist: true,
            persistedStateJson: JSON.stringify({ revision: 5, code_text: 'bpm: 126\n' }),
            persistedSamplesJson: JSON.stringify({ version: 2, samples: [{ name: 'samples/pad.wav', sha256: bundleSampleSha, byte_len: bundleSampleWav.byteLength }] }),
          });
        }
        return JSON.stringify({
          response: { type: 'bridge_response', requestId: meta.requestId, response: { status: 'document_updated', code: 'bpm: 124\n', revision: 3 } },
          shouldPersist: true, persistedStateJson: JSON.stringify({ revision: 3, code_text: 'bpm: 124\n' }),
        });
      },
      tona_studio_wasm_dispatch_js_event: () => {
        jsEventFallbacks += 1;
        return JSON.stringify({ shouldPersist: false });
      },
    };
    scope.self = scope;
    const workerJs = readWebFile('tona_studio_worker.js');
    expect(workerJs).not.toContain('Array.from(bytes');
    expect(workerJs).not.toContain('Array.from(midi');
    expect(workerJs).not.toContain('Array.from(bundle');
    expect(workerJs).not.toContain('Array.from(als');
    vm.runInContext(workerJs, vm.createContext(scope));
    const onmsg = scope.onmessage as (ev: { data: unknown }) => Promise<void>;
    await onmsg({ data: { type: 'init', projectId: 'm40_8g_proj' } });

    const smfBytes = new Uint8Array([0x4d, 0x54, 0x68, 0x64, 0, 0, 0, 6, 0, 1, 0, 1, 1, 0xe0]);
    const bundleBytes = new Uint8Array([0x54, 0x4f, 0x4e, 0x41, 3, 0, 0, 0, 9, 8, 7]);
    const alsBytes = new Uint8Array([0x1f, 0x8b, 0x08, 0x00, 1, 2, 3, 4]);
    const flacBytes = new Uint8Array([0x66, 0x4c, 0x61, 0x43, 0, 0, 0, 34]);

    // 1. import_midi_bytes (Append Tracks)
    await onmsg({
      data: {
        type: 'bridge_command', requestId: 'mid_app',
        request: {
          cmd: 'import_midi_bytes', midi_bytes: smfBytes, append: true, append_to_project: true, mode: 'append',
          file_path: 'hook.mid', event: { append: true, mode: 'append', file_name: 'hook.mid' },
        },
      },
    });
    // 2. import_project_bundle & import_seekable_tona_bundle_v3 -> saves IDB snapshot + samples_manifest + OPFS/IDB CAS
    await onmsg({ data: { type: 'bridge_command', requestId: 'bun_1', request: { cmd: 'import_project_bundle', bundle_bytes: bundleBytes } } });
    await onmsg({ data: { type: 'bridge_command', requestId: 'bun_2', request: { cmd: 'import_seekable_tona_bundle_v3', bundle_bytes: bundleBytes } } });
    // 3. import_als_bytes & import_als_xml
    await onmsg({ data: { type: 'bridge_command', requestId: 'als_1', request: { cmd: 'import_als_bytes', als_bytes: alsBytes } } });
    await onmsg({ data: { type: 'bridge_command', requestId: 'als_2', request: { cmd: 'import_als_xml', als_bytes: alsBytes } } });
    // 4. Every remaining _kOutboundBinaryByteFields key: flac_bytes, wav_bytes, wavBytes, byte_data (empty sha!), bytes
    await onmsg({ data: { type: 'bridge_command', requestId: 'pyr_1', request: { cmd: 'get_mipmap_waveform_pyramid', sample_name: 'a.flac', flac_bytes: flacBytes } } });
    await onmsg({ data: { type: 'bridge_command', requestId: 'wav_1', request: { cmd: 'load_custom_sample_wav', sample_path: 'b.wav', wavBytes: bundleSampleWav } } });
    await onmsg({ data: { type: 'bridge_command', requestId: 'cas_1', request: { cmd: 'dispatch_studio_event', event: { event_kind: 'register_sample_cas_asset', logical_path: 'c.wav', sha256_hex: '', byte_data: bundleSampleWav } } } });
    await onmsg({ data: { type: 'bridge_command', requestId: 'gen_1', request: { cmd: 'import_project_bundle', bytes: bundleBytes } } });
    // 5. import_midi_bytes (open_as_new_project: true) -> switches project & updates catalog
    await onmsg({
      data: {
        type: 'bridge_command', requestId: 'mid_new',
        request: { cmd: 'import_midi_bytes', midi_bytes: smfBytes, append: false, open_as_new_project: true, file_name: 'night_drive.mid' },
      },
    });

    expect(jsEventFallbacks).toBe(0);
    expect(sampleWavCalls).toEqual([{ name: 'b.wav', len: bundleSampleWav.byteLength }]);
    expect(casRegCalls).toEqual([{ path: 'c.wav', sha: bundleSampleSha, len: bundleSampleWav.byteLength }]);
    expect(binaryImportCalls.map((c) => c.cmd)).toEqual([
      'import_midi_bytes', 'import_project_bundle', 'import_seekable_tona_bundle_v3',
      'import_als_bytes', 'import_als_xml', 'get_mipmap_waveform_pyramid', 'import_project_bundle', 'import_midi_bytes',
    ]);
    expect(binaryImportCalls[0]?.magic).toBe('MThd');
    expect(binaryImportCalls[0]?.meta.append).toBe(true);
    expect(binaryImportCalls[0]?.meta.append_to_project).toBe(true);
    expect(binaryImportCalls[0]?.meta.file_path).toBe('hook.mid');
    expect(binaryImportCalls[1]?.magic).toBe('TONA');
    expect(binaryImportCalls[3]?.len).toBe(alsBytes.byteLength);
    expect(binaryImportCalls[7]?.meta.file_name).toBe('night_drive.mid');
    expect(storage.idbProjects.get('project:m40_8g_proj')?.data).toContain('bpm: 126');
    expect(storage.idbProjects.get('m40_8g_proj/samples_manifest')?.data).toContain(bundleSampleSha);
    expect(storage.opfsFiles.has(`tona_cas/${bundleSampleSha}.bin`)).toBe(true);
    expect(storage.idbBlobs.has(bundleSampleSha)).toBe(true);
    expect(storage.idbProjects.get('project:night_drive_42')?.data).toContain('bpm: 132');
    expect(storage.idbProjects.get('__tona_projects_catalog__')?.data).toContain('night_drive_42');
    expect(posted.filter((m) => m.type === 'bridge_response')).toHaveLength(10);
  });
});
