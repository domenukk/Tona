import { webcrypto } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vm from 'node:vm';
import { describe, expect, it } from 'vitest';

const WORKER_JS_PATH = path.resolve(__dirname, '../../tona/web/tona_studio_worker.js');
const readWorkerJs = (): string => fs.readFileSync(WORKER_JS_PATH, 'utf8');

interface PostedRecord {
  readonly msg: Record<string, unknown>;
  readonly transfer: readonly Transferable[];
}

function createWorkerHarness(options: {
  readonly wasmStub?: (() => Promise<unknown>) | null;
  readonly locationHash?: string;
  readonly onFetch?: (url: string, init?: RequestInit) => Promise<Response>;
}) {
  const posted: PostedRecord[] = [];
  const fetchCalls: { readonly url: string; readonly method: string }[] = [];
  const fakeFetch = async (input: unknown, init?: RequestInit): Promise<Response> => {
    const url = String(input);
    const method = (init?.method ?? 'GET').toUpperCase();
    fetchCalls.push({ url, method });
    if (options.onFetch) return options.onFetch(url, init);
    if (method === 'GET' && url.endsWith('.wasm')) {
      return {
        ok: true,
        status: 200,
        arrayBuffer: async () => new Uint8Array([0x00, 0x61, 0x73, 0x6d]).buffer,
      } as Response;
    }
    return { ok: false, status: 404 } as Response;
  };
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
    console,
    TextEncoder,
    TextDecoder,
    setInterval,
    clearInterval,
    setTimeout,
    clearTimeout,
    crypto: webcrypto,
    fetch: fakeFetch,
    wasm_bindgen: options.wasmStub === null ? undefined : options.wasmStub,
    location: { hash: options.locationHash ?? '' },
    postMessage: (msg: unknown, transfer?: Transferable[]) => {
      if (msg && typeof msg === 'object') {
        posted.push({ msg: msg as Record<string, unknown>, transfer: transfer ?? [] });
      }
    },
    onmessage: null,
  };
  scope.globalThis = scope;
  scope.self = scope;
  vm.runInContext(readWorkerJs(), vm.createContext(scope));
  const onmessage = scope.onmessage as (ev: { data: unknown }) => Promise<void>;
  return { onmessage, posted, fetchCalls };
}

describe('Web worker zero-JSON export slots (#8), local collab guard (#9), and error replies (#11)', () => {
  it('enables and hydrates __binary_export_slots into zero-copy transferables (#8)', async () => {
    let slotsEnabled = false;
    const rawWav = new Uint8Array([0x52, 0x49, 0x46, 0x46, 0x24, 0x00, 0x00, 0x00]);
    const rawLeft = new Float32Array([0.25, -0.5, 0.75]);
    const byteSlots = new Map<string, Uint8Array>();
    const floatSlots = new Map<string, Float32Array>();

    const wasmStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_set_binary_export_slots_enabled: (enabled: boolean) => {
        slotsEnabled = enabled;
      },
      tona_studio_wasm_take_export_bytes: (slotId: string) => {
        const found = byteSlots.get(slotId) ?? new Uint8Array(0);
        byteSlots.delete(slotId);
        return found;
      },
      tona_studio_wasm_take_export_f32: (slotId: string) => {
        const found = floatSlots.get(slotId) ?? new Float32Array(0);
        floatSlots.delete(slotId);
        return found;
      },
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: () => '{}',
      tona_studio_wasm_dispatch_worker_message_json: () => '{"shouldPersist":false}',
      tona_studio_wasm_dispatch_js_event: () => {
        byteSlots.set('b_wav_bytes_1', rawWav.slice());
        floatSlots.set('f_left_2', rawLeft.slice());
        return JSON.stringify({
          shouldPersist: false,
          response: {
            type: 'bridge_response',
            requestId: 'req-export-1',
            response: {
              status: 'offline_audio_rendered',
              wav_bytes: [],
              left: [],
              right: [],
              __binary_export_slots: {
                bytes: { wav_bytes: 'b_wav_bytes_1' },
                floats: { left: 'f_left_2' },
              },
            },
          },
        });
      },
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{"revision":1}',
      tona_studio_wasm_load_state_json: () => true,
    });

    const { onmessage, posted } = createWorkerHarness({ wasmStub });
    await onmessage({ data: { type: 'init', projectId: 'default_project' } });
    expect(slotsEnabled).toBe(true);

    await onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'req-export-1',
        request: { cmd: 'render_offline_audio' },
      },
    });
    const reply = posted.find(
      (entry) => entry.msg.type === 'bridge_response' && entry.msg.requestId === 'req-export-1',
    );
    expect(reply).toBeDefined();
    const inner = reply?.msg.response as Record<string, unknown>;
    expect(inner.__binary_export_slots).toBeUndefined();
    expect(inner.wav_bytes).toBeInstanceOf(Uint8Array);
    expect(Array.from(inner.wav_bytes as Uint8Array)).toEqual(Array.from(rawWav));
    expect(inner.left).toBeInstanceOf(Float32Array);
    expect(Array.from(inner.left as Float32Array)).toEqual(Array.from(rawLeft));
    expect(reply?.transfer.length).toBe(2);
    expect(byteSlots.size).toBe(0);
    expect(floatSlots.size).toBe(0);
  });

  it('never fires PUT /api/tona/blobs for plain local projects created without #s= collab (#9)', async () => {
    const wasmStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_load_custom_sample_wav_bytes: () => JSON.stringify({ status: 'ok' }),
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: () => '{}',
      tona_studio_wasm_dispatch_worker_message_json: () => '{"shouldPersist":false}',
      tona_studio_wasm_dispatch_js_event: () =>
        JSON.stringify({
          shouldPersist: true,
          response: {
            type: 'bridge_response',
            requestId: 'req-create',
            response: { status: 'project_created', active_project_id: 'my_song_2' },
          },
        }),
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{"revision":1}',
      tona_studio_wasm_load_state_json: () => true,
    });

    const { onmessage, posted, fetchCalls } = createWorkerHarness({ wasmStub });
    await onmessage({ data: { type: 'init', projectId: 'default_project' } });
    expect(posted.find((e) => e.msg.type === 'wasm_ready')?.msg.hasWasm).toBe(true);
    fetchCalls.length = 0;

    await onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'req-create',
        request: { cmd: 'create_project', title: 'My Song 2' },
      },
    });
    await onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'req-sample',
        request: {
          cmd: 'load_custom_sample_wav',
          sample_name: 'kick.wav',
          wav_bytes: new Uint8Array([1, 2, 3, 4]),
        },
      },
    });

    const blobPuts = fetchCalls.filter(
      (call) => call.method === 'PUT' && call.url.includes('/api/tona/blobs'),
    );
    expect(blobPuts).toHaveLength(0);
    expect(posted.some((entry) => entry.msg.type === 'collab_sample_cas_error')).toBe(false);
    expect(
      posted.some(
        (entry) => entry.msg.type === 'bridge_response' && entry.msg.requestId === 'req-sample',
      ),
    ).toBe(true);
  });

  it('always posts an error bridge_response when WASM is missing or dispatch throws (#11)', async () => {
    const uninit = createWorkerHarness({ wasmStub: null });
    await uninit.onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'req-no-wasm',
        request: { cmd: 'render_offline_audio' },
      },
    });
    const noWasmReply = uninit.posted.find(
      (entry) => entry.msg.type === 'bridge_response' && entry.msg.requestId === 'req-no-wasm',
    );
    expect(noWasmReply).toBeDefined();
    expect((noWasmReply?.msg.response as Record<string, unknown>).status).toBe('error');

    const crashingStub = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => false,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: () => '{}',
      tona_studio_wasm_dispatch_worker_message_json: () => '{"shouldPersist":false}',
      tona_studio_wasm_dispatch_js_event: () => {
        throw new RangeError('boom-export-oom');
      },
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{"revision":1}',
      tona_studio_wasm_load_state_json: () => true,
    });
    const crashing = createWorkerHarness({ wasmStub: crashingStub });
    await crashing.onmessage({ data: { type: 'init', projectId: 'default_project' } });
    await crashing.onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'req-crash',
        request: { cmd: 'render_offline_audio' },
      },
    });
    const crashReply = crashing.posted.find(
      (entry) => entry.msg.type === 'bridge_response' && entry.msg.requestId === 'req-crash',
    );
    expect(crashReply).toBeDefined();
    const crashInner = crashReply?.msg.response as Record<string, unknown>;
    expect(crashInner.status).toBe('error');
    expect(String(crashInner.message)).toContain('boom-export-oom');
  });
});
