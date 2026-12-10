import { describe, expect, it } from 'vitest';
import './vocal_models';

type VocalModelKindId = 'pocket_tts' | 'techsinger_svs';

interface VocalModelFileSpec {
  readonly rel_path: string;
  readonly required: boolean;
}

interface VocalModelSpec {
  readonly kind: VocalModelKindId;
  readonly id: VocalModelKindId;
  readonly display_name: string;
  readonly tona_tags: readonly string[];
  readonly repo_id: string | null;
  readonly repo_env_var: string;
  readonly revision: string;
  readonly base_url: string;
  readonly cache_subdir: string;
  readonly license: string;
  readonly approx_bytes: number;
  readonly requires_auth_token: boolean;
  readonly files: readonly VocalModelFileSpec[];
}

interface VocalModelStatus {
  readonly kind: VocalModelKindId;
  readonly id: VocalModelKindId;
  readonly display_name: string;
  readonly tona_tags: readonly string[];
  readonly installed: boolean;
  readonly source: 'in_memory' | 'local_cache' | 'missing';
  readonly local_path: string | null;
  readonly repo_id: string | null;
  readonly cache_dir: string;
  readonly approx_bytes: number;
}

interface BrowserVocalModelProgress {
  readonly kind: VocalModelKindId;
  readonly stage:
    | 'fetching_manifest'
    | 'reading_cache'
    | 'downloading'
    | 'verifying'
    | 'registering'
    | 'ready'
    | 'failed';
  readonly currentFile?: string;
  readonly fileIndex: number;
  readonly totalFiles: number;
  readonly doneBytes: number;
  readonly totalBytes: number;
  readonly message: string;
}

interface VocalModelWasmExports {
  tona_studio_wasm_vocal_model_specs_json(): string;
  tona_studio_wasm_vocal_model_status_json(): string;
  tona_studio_wasm_stage_vocal_model_file(
    kind: string,
    relPath: string,
    bytes: Uint8Array,
    expectedSha256?: string | null,
  ): void;
  tona_studio_wasm_finalize_vocal_model(kind: string): string;
  tona_studio_wasm_clear_vocal_model_staging(kind: string): void;
  tona_studio_wasm_clear_techsinger_svs?(): void;
  tona_studio_wasm_required_capabilities_json?(source: string): string;
  tona_studio_wasm_audit_bundle_lock_json?(bundleBytes: Uint8Array): string;
}

interface VocalModelBlobStore {
  read(cacheKey: string): Promise<Uint8Array | null>;
  write(cacheKey: string, bytes: Uint8Array): Promise<void>;
  remove(cacheKey: string): Promise<void>;
}

interface TonaVocalModelsGlobalApi {
  splitCacheKey(cacheKey: string): { readonly dirs: readonly string[]; readonly fileName: string };
  validateHfRepoId(rawRepoId: string): string;
  createOpfsVocalModelStore(): Promise<VocalModelBlobStore>;
  getRequiredCapabilities(wasm: VocalModelWasmExports, source: string): Record<string, unknown>;
  clearTechSingerSvs(wasm: VocalModelWasmExports): void;
  auditBundleLock(wasm: VocalModelWasmExports, bundleBytes: Uint8Array): Record<string, unknown>;
  restoreCachedVocalModel(
    wasm: VocalModelWasmExports,
    store: VocalModelBlobStore,
    kind: VocalModelKindId,
    optionsOrProgress?:
      | ((event: BrowserVocalModelProgress) => void)
      | { readonly lockedFiles?: Readonly<Record<string, string>>; readonly onProgress?: (event: BrowserVocalModelProgress) => void },
  ): Promise<VocalModelStatus | null>;
  pullAndRegisterVocalModel(
    wasm: VocalModelWasmExports,
    store: VocalModelBlobStore,
    kind: VocalModelKindId,
    options?: {
      readonly repoOverride?: string;
      readonly revisionOverride?: string;
      readonly lockedFiles?: Readonly<Record<string, string>>;
      readonly authToken?: string;
      readonly fetchImpl?: typeof fetch;
      readonly onProgress?: (event: BrowserVocalModelProgress) => void;
    },
  ): Promise<VocalModelStatus>;
}

function getApi(): TonaVocalModelsGlobalApi {
  const api = (globalThis as typeof globalThis & { TonaVocalModels?: TonaVocalModelsGlobalApi })
    .TonaVocalModels;
  if (!api) {
    throw new Error('TonaVocalModels global not registered');
  }
  return api;
}

function createMemoryStore(): VocalModelBlobStore & { readonly files: Map<string, Uint8Array> } {
  const files = new Map<string, Uint8Array>();
  return {
    files,
    async read(key: string): Promise<Uint8Array | null> {
      return files.get(key) ?? null;
    },
    async write(key: string, bytes: Uint8Array): Promise<void> {
      files.set(key, new Uint8Array(bytes));
    },
    async remove(key: string): Promise<void> {
      files.delete(key);
    },
  };
}

function createFakeWasm(specs: readonly VocalModelSpec[]): {
  readonly wasm: VocalModelWasmExports;
  readonly staged: Map<string, Map<string, { bytes: Uint8Array; sha: string | null }>>;
  readonly finalized: string[];
  readonly cleared: string[];
  readonly techSingerClearedCount: () => number;
} {
  const staged = new Map<string, Map<string, { bytes: Uint8Array; sha: string | null }>>();
  const finalized: string[] = [];
  const cleared: string[] = [];
  let installed = false;
  let svsCleared = 0;

  const wasm: VocalModelWasmExports = {
    tona_studio_wasm_vocal_model_specs_json: () => JSON.stringify(specs),
    tona_studio_wasm_vocal_model_status_json: () =>
      JSON.stringify(
        specs.map(
          (spec): VocalModelStatus => ({
            kind: spec.kind,
            id: spec.id,
            display_name: spec.display_name,
            tona_tags: spec.tona_tags,
            installed,
            source: installed ? 'in_memory' : 'missing',
            local_path: null,
            repo_id: spec.repo_id,
            cache_dir: spec.cache_subdir,
            approx_bytes: spec.approx_bytes,
          }),
        ),
      ),
    tona_studio_wasm_stage_vocal_model_file: (kind, relPath, bytes, expectedSha256) => {
      if (expectedSha256 === 'badbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbad0') {
        throw new Error(`SHA-256 digest mismatch for '${relPath}'`);
      }
      let bucket = staged.get(kind);
      if (!bucket) {
        bucket = new Map();
        staged.set(kind, bucket);
      }
      bucket.set(relPath, { bytes: new Uint8Array(bytes), sha: expectedSha256 ?? null });
    },
    tona_studio_wasm_finalize_vocal_model: (kind) => {
      finalized.push(kind);
      installed = true;
      staged.delete(kind);
      const spec = specs.find((s) => s.kind === kind);
      if (!spec) {
        throw new Error(`Unknown model kind '${kind}'`);
      }
      const status: VocalModelStatus = {
        kind: spec.kind,
        id: spec.id,
        display_name: spec.display_name,
        tona_tags: spec.tona_tags,
        installed: true,
        source: 'in_memory',
        local_path: null,
        repo_id: spec.repo_id,
        cache_dir: spec.cache_subdir,
        approx_bytes: spec.approx_bytes,
      };
      return JSON.stringify(status);
    },
    tona_studio_wasm_clear_vocal_model_staging: (kind) => {
      cleared.push(kind);
      staged.delete(kind);
    },
    tona_studio_wasm_clear_techsinger_svs: () => {
      svsCleared += 1;
    },
    tona_studio_wasm_required_capabilities_json: () =>
      JSON.stringify({ engine_version: '0.1.0', missing_model_count: 0 }),
    tona_studio_wasm_audit_bundle_lock_json: (bytes) =>
      JSON.stringify({ byteLen: bytes.byteLength, drifts: [], frozen_stems: [] }),
  };
  return { wasm, staged, finalized, cleared, techSingerClearedCount: () => svsCleared };
}

const SAMPLE_SPECS: readonly VocalModelSpec[] = [
  {
    kind: 'pocket_tts',
    id: 'pocket_tts',
    display_name: 'PocketTTS',
    tona_tags: ['#pocket_tts', '#flm'],
    repo_id: 'kyutai/pocket-tts-without-voice-cloning',
    repo_env_var: 'TONA_POCKET_TTS_REPO',
    revision: 'main',
    base_url: 'https://huggingface.co',
    cache_subdir: 'pocket-tts',
    license: 'CC-BY-4.0',
    approx_bytes: 12,
    requires_auth_token: false,
    files: [
      { rel_path: 'tts_b6369a24.safetensors', required: true },
      { rel_path: 'tokenizer.json', required: true },
      { rel_path: 'embeddings/marius.safetensors', required: true },
    ],
  },
  {
    kind: 'techsinger_svs',
    id: 'techsinger_svs',
    display_name: 'TechSinger',
    tona_tags: ['#flm_rvq', '#edge0', '#flm'],
    repo_id: null,
    repo_env_var: 'TONA_TECHSINGER_REPO',
    revision: 'main',
    base_url: 'https://huggingface.co',
    cache_subdir: 'techsinger',
    license: 'MIT',
    approx_bytes: 100,
    requires_auth_token: false,
    files: [
      { rel_path: 'techsinger_svs.safetensors', required: true },
      { rel_path: 'phone_set.json', required: false },
    ],
  },
];

describe('browser vocal model OPFS helper', () => {
  it('downloads required files, persists to store, and restores offline with lockedFiles verification', async () => {
    const api = getApi();
    const store = createMemoryStore();
    const { wasm, finalized, techSingerClearedCount } = createFakeWasm(SAMPLE_SPECS);
    const fetchedUrls: string[] = [];
    const stages: BrowserVocalModelProgress['stage'][] = [];
    const validSha = 'a'.repeat(64);
    const badSha = 'badbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbad0';

    const fakeFetch: typeof fetch = async (input) => {
      const url = String(input);
      fetchedUrls.push(url);
      if (url.includes('/api/models/')) {
        return new Response(
          JSON.stringify([
            { type: 'file', path: 'tts_b6369a24.safetensors', size: 4, lfs: { oid: validSha, size: 4 } },
            { type: 'file', path: 'tokenizer.json', size: 2 },
            { type: 'file', path: 'embeddings/marius.safetensors', size: 3, lfs: { oid: validSha, size: 3 } },
            { type: 'file', path: 'languages/dutch/model.safetensors', size: 999_999 },
          ]),
          { status: 200 },
        );
      }
      return new Response(new Uint8Array([1, 2, 3, 4]), { status: 200, headers: { 'content-length': '4' } });
    };

    const status = await api.pullAndRegisterVocalModel(wasm, store, 'pocket_tts', {
      fetchImpl: fakeFetch,
      onProgress: (evt) => stages.push(evt.stage),
    });

    expect(status.installed).toBe(true);
    expect(status.source).toBe('in_memory');
    expect(finalized).toEqual(['pocket_tts']);
    expect(fetchedUrls.some((u) => u.includes('languages/dutch'))).toBe(false);
    expect(store.files.size).toBe(3);
    expect(stages[0]).toBe('fetching_manifest');
    expect(stages[stages.length - 1]).toBe('ready');

    const restored = await api.restoreCachedVocalModel(wasm, store, 'pocket_tts', {
      lockedFiles: { 'tokenizer.json': validSha },
    });
    expect(restored?.installed).toBe(true);
    expect(finalized).toEqual(['pocket_tts', 'pocket_tts']);

    await expect(
      api.restoreCachedVocalModel(wasm, store, 'pocket_tts', {
        lockedFiles: { 'tokenizer.json': badSha },
      }),
    ).rejects.toThrow(/SHA-256 digest mismatch/);

    api.clearTechSingerSvs(wasm);
    expect(techSingerClearedCount()).toBe(1);
    const audit = api.auditBundleLock(wasm, new Uint8Array([1, 2, 3]));
    expect(audit.byteLen).toBe(3);
  });

  it('rejects path-traversal cache keys and malformed repoOverride URL injection', async () => {
    const api = getApi();
    expect(() => api.splitCacheKey('../secret')).toThrow(/Unsafe/);
    expect(() => api.splitCacheKey('pocket-tts/../../evil')).toThrow(/Unsafe/);
    expect(() => api.splitCacheKey('pocket-tts\\weights.safetensors')).toThrow(/Unsafe/);
    expect(() => api.splitCacheKey('/abs/path')).toThrow(/Unsafe/);

    const store = createMemoryStore();
    const { wasm } = createFakeWasm(SAMPLE_SPECS);
    await expect(
      api.pullAndRegisterVocalModel(wasm, store, 'techsinger_svs', {
        repoOverride: 'org/../../api/whoami?leak=1',
        authToken: 'hf_secret_token',
      }),
    ).rejects.toThrow(/Invalid Hugging Face repository identifier/);
  });

  it('fails loudly when repo_id is unconfigured for TechSinger', async () => {
    const api = getApi();
    const store = createMemoryStore();
    const { wasm } = createFakeWasm(SAMPLE_SPECS);
    await expect(api.pullAndRegisterVocalModel(wasm, store, 'techsinger_svs')).rejects.toThrow(
      /No Hugging Face repository configured/,
    );
  });

  it('returns null and clears staging when cached files are incomplete', async () => {
    const api = getApi();
    const store = createMemoryStore();
    await store.write('pocket-tts/tts_b6369a24.safetensors', new Uint8Array([9]));
    const { wasm, cleared } = createFakeWasm(SAMPLE_SPECS);
    const restored = await api.restoreCachedVocalModel(wasm, store, 'pocket_tts');
    expect(restored).toBeNull();
    expect(cleared).toContain('pocket_tts');
  });

  it('honors revisionOverride and verifies lockedFiles SHA-256 digests on non-LFS files', async () => {
    const api = getApi();
    const store = createMemoryStore();
    const { wasm } = createFakeWasm(SAMPLE_SPECS);
    const fetchedUrls: string[] = [];
    const pinnedRev = '0fc18535ef60b43603130f82832a2b6dbbe6b04b';
    const goodSha = 'a'.repeat(64);
    const badSha = 'badbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbadbad0';

    const fakeFetch: typeof fetch = async (input) => {
      const url = String(input);
      fetchedUrls.push(url);
      if (url.includes('/api/models/')) {
        return new Response(
          JSON.stringify([
            { type: 'file', path: 'tts_b6369a24.safetensors', size: 4, lfs: { oid: goodSha, size: 4 } },
            { type: 'file', path: 'tokenizer.json', size: 2 },
            { type: 'file', path: 'embeddings/marius.safetensors', size: 3, lfs: { oid: goodSha, size: 3 } },
          ]),
          { status: 200 },
        );
      }
      return new Response(new Uint8Array([1, 2]), { status: 200 });
    };

    await expect(
      api.pullAndRegisterVocalModel(wasm, store, 'pocket_tts', {
        revisionOverride: pinnedRev,
        lockedFiles: { 'tokenizer.json': badSha },
        fetchImpl: fakeFetch,
      }),
    ).rejects.toThrow(/SHA-256 digest mismatch/);
    expect(fetchedUrls[0]).toContain(`/tree/${pinnedRev}?recursive=true`);
    expect(fetchedUrls.some((u) => u.includes(`/resolve/${pinnedRev}/tokenizer.json`))).toBe(true);
  });
});
