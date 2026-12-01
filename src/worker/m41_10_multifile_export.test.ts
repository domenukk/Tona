import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { compileWorkerSources } from './test_support/compile_worker_sources';

const REPO_ROOT = path.resolve(__dirname, '..', '..');
const COMPILED_DIR = path.join(REPO_ROOT, 'target', 'vitest_m41_10_compile');

beforeAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
  compileWorkerSources(REPO_ROOT, COMPILED_DIR);
});

afterAll(() => {
  fs.rmSync(COMPILED_DIR, { recursive: true, force: true });
});

interface PostedCall {
  readonly message: unknown;
  readonly transfer: readonly unknown[] | undefined;
}

describe('M41.10: Multi-file use "tracks/..." worker export forwarding & MasterTempoMap video preparation', () => {
  it('forwards workspace_files / files / track_sources into WASM bridge events and prepares tempo-ramped export_video', async () => {
    const postedCalls: PostedCall[] = [];
    const dispatchedRequests: Record<string, unknown>[] = [];
    const preparedCommands: Record<string, unknown>[] = [];

    const recomposedSong = [
      'bpm: 120',
      'drums = Drum(#kick)',
      'bass = Saw(cutoff: 420hz)',
      '#groove 2bars {',
      '    drums [X _ X _]',
      '    bass [C2 _ G2 _]',
      '}',
      'song {',
      '    bpm 1: 120  3: 60',
      '    #groove',
      '}',
    ].join('\n');

    const wasmHarness = Object.assign(async () => undefined, {
      tona_studio_wasm_init: () => undefined,
      tona_studio_wasm_init_for_project: () => undefined,
      tona_studio_wasm_set_audio_port: () => undefined,
      tona_studio_wasm_attach_opfs_sync_handle: () => true,
      tona_studio_wasm_handle_envelope: (b: Uint8Array) => b,
      tona_studio_wasm_execute_bridge_command_json: (reqJson: string) => {
        const parsed = JSON.parse(reqJson) as Record<string, unknown>;
        preparedCommands.push(parsed);
        if (parsed.cmd === 'prepare_wasm_export_request') {
          return JSON.stringify({
            status: 'prepared_export_request',
            code: recomposedSong,
            start_beat: 0.0,
            end_beat: 8.0,
            duration_seconds: 5.545,
          });
        }
        return '{}';
      },
      tona_studio_wasm_dispatch_worker_message_json: () => '{}',
      tona_studio_wasm_dispatch_js_event: (eventData: unknown) => {
        const env = eventData as { request?: Record<string, unknown>; requestId?: string };
        if (env.request) dispatchedRequests.push(env.request);
        const cmd = env.request?.cmd;
        if (cmd === 'export_video') {
          return JSON.stringify({
            response: {
              type: 'bridge_response',
              requestId: env.requestId,
              response: {
                status: 'video_exported',
                video_bytes: [0x47, 0x49, 0x46, 0x38, 0x39, 0x61],
                duration_seconds: env.request?.video_duration_seconds,
              },
            },
            shouldPersist: false,
          });
        }
        return JSON.stringify({
          response: {
            type: 'bridge_response',
            requestId: env.requestId,
            response: {
              status: 'stems_zip_exported',
              zip_bytes: [0x50, 0x4b, 0x03, 0x04],
              entry_names: ['master.wav', 'drums.wav', 'bass.wav'],
            },
          },
          shouldPersist: false,
        });
      },
      tona_studio_wasm_tick_telemetry: () => new Uint8Array(0),
      tona_studio_wasm_tick_telemetry_json: () => '{}',
      tona_studio_wasm_save_snapshot: () => new Uint8Array(0),
      tona_studio_wasm_load_snapshot: () => true,
      tona_studio_wasm_get_state_json: () => '{}',
      tona_studio_wasm_load_state_json: () => true,
    });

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
      TextDecoder,
      setInterval,
      clearInterval,
      wasm_bindgen: wasmHarness,
      location: { hash: '' },
      postMessage: (message: unknown, transfer?: unknown[]) =>
        postedCalls.push({ message, transfer }),
      onmessage: null,
    };
    scope.globalThis = scope;
    scope.self = scope;

    const workerJs = fs.readFileSync(path.join(COMPILED_DIR, 'tona_studio_worker.js'), 'utf8');
    vm.runInContext(workerJs, vm.createContext(scope));
    const onmessage = scope.onmessage as ((ev: { data: unknown }) => Promise<void>) | null;
    if (!onmessage) throw new Error('tona_studio_worker did not attach onmessage');

    await onmessage({ data: { type: 'init', projectId: 'm41_10_worker' } });
    postedCalls.length = 0;

    // 1. Multi-file Stems ZIP request carrying top-level `workspace_files` & `track_sources`:
    const mainWithImports = 'bpm: 120\nuse "tracks/drums.tona"\nuse "tracks/bass.tona"\nsong {\n    #groove\n}\n';
    await onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'stems_mf_1',
        request: {
          cmd: 'export_stems_zip',
          code: mainWithImports,
          workspace_files: {
            'main.tona': mainWithImports,
            'tracks/drums.tona': 'drums = Drum(#kick)\n#groove 2bars {\n    drums [X _ X _]\n}\n',
          },
          track_sources: {
            bass: 'bass = Saw(cutoff: 420hz)\n#groove 2bars {\n    bass [C2 _ G2 _]\n}\n',
          },
        },
      },
    });

    expect(dispatchedRequests).toHaveLength(1);
    const stemsEv = dispatchedRequests[0].event as Record<string, unknown>;
    expect(stemsEv).toBeDefined();
    expect((stemsEv.workspace_files as Record<string, string>)['tracks/drums.tona']).toContain('Drum(#kick)');
    expect((stemsEv.track_sources as Record<string, string>).bass).toContain('Saw(cutoff: 420hz)');
    expect(postedCalls).toHaveLength(1);
    const stemsMsg = postedCalls[0].message as { response: Record<string, unknown> };
    expect(stemsMsg.response.zip_bytes).toBeInstanceOf(Uint8Array);

    // 2. Multi-file + ritardando `export_video` (`gif`) pre-resolves joined `code` & MasterTempoMap `duration_seconds`!
    dispatchedRequests.length = 0;
    postedCalls.length = 0;
    await onmessage({
      data: {
        type: 'bridge_command',
        requestId: 'vid_mf_2',
        request: {
          cmd: 'export_video',
          format: 'gif',
          code: mainWithImports,
          duration_seconds: 4.0,
          end_beat: 8.0,
          files: {
            'tracks/drums.tona': 'drums = Drum(#kick)\n',
            'tracks/bass.tona': 'bass = Saw(cutoff: 420hz)\n',
          },
        },
      },
    });

    expect(preparedCommands).toHaveLength(1);
    expect(preparedCommands[0].cmd).toBe('prepare_wasm_export_request');
    expect(dispatchedRequests).toHaveLength(1);
    expect(dispatchedRequests[0].cmd).toBe('export_video');
    expect(dispatchedRequests[0].code).toBe(recomposedSong);
    expect(dispatchedRequests[0].video_duration_seconds).toBeCloseTo(5.545, 3);
    expect(dispatchedRequests[0].end_beat).toBeUndefined();
    expect(postedCalls).toHaveLength(1);
    const vidMsg = postedCalls[0].message as { response: Record<string, unknown> };
    expect(vidMsg.response.video_bytes).toBeInstanceOf(Uint8Array);
    expect(vidMsg.response.duration_seconds).toBeCloseTo(5.545, 3);
  });
});
