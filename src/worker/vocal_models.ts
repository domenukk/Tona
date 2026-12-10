// Browser OPFS + CORS fetch helper for downloading, verifying, and restoring optional neural vocal
// models into `tona-studio-wasm`. Compiled via `tsc -p tsconfig.worker.json` into classic-worker
// script `tona/web/vocal_models.js` (exposing `globalThis.TonaVocalModels`).

(() => {
  type VocalModelKindId = 'pocket_tts' | 'techsinger_svs';

  type VocalModelInstallSource = 'in_memory' | 'local_cache' | 'missing';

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
    readonly source: VocalModelInstallSource;
    readonly local_path: string | null;
    readonly repo_id: string | null;
    readonly cache_dir: string;
    readonly approx_bytes: number;
  }

  type BrowserVocalModelStage =
    | 'fetching_manifest'
    | 'reading_cache'
    | 'downloading'
    | 'verifying'
    | 'registering'
    | 'ready'
    | 'failed';

  interface BrowserVocalModelProgress {
    readonly kind: VocalModelKindId;
    readonly stage: BrowserVocalModelStage;
    readonly currentFile?: string;
    readonly fileIndex: number;
    readonly totalFiles: number;
    readonly doneBytes: number;
    readonly totalBytes: number;
    readonly message: string;
  }

  interface RequiredVocalModel {
    readonly kind_id: VocalModelKindId;
    readonly requested_tag: string;
    readonly active_tag: string;
    readonly using_fallback: boolean;
    readonly installed: boolean;
    readonly approx_bytes: number;
    readonly repo_id: string | null;
    readonly revision: string;
  }

  interface RequiredPlugin {
    readonly node_id: string;
    readonly module_type: string;
    readonly path: string;
    readonly is_embedded_tonarack: boolean;
    readonly available: boolean;
  }

  type ExternalIoKind = 'osc_out' | 'dmx_out' | 'midi_out' | 'cv_out' | 'shm' | 'net_dsp';

  interface RequiredExternalIo {
    readonly node_id: string;
    readonly kind: ExternalIoKind;
  }

  interface RequiredCapabilities {
    readonly engine_version: string;
    readonly dsp_profile_version: string;
    readonly vocal_models: readonly RequiredVocalModel[];
    readonly plugins: readonly RequiredPlugin[];
    readonly external_io: readonly RequiredExternalIo[];
    readonly uses_video: boolean;
    readonly missing_model_count: number;
    readonly unavailable_plugin_count: number;
    readonly fallback_voice_count: number;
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

  interface RestoreCachedVocalModelOptions {
    readonly lockedFiles?: Readonly<Record<string, string>>;
    readonly onProgress?: (event: BrowserVocalModelProgress) => void;
  }

  interface PullBrowserVocalModelOptions {
    readonly repoOverride?: string;
    readonly revisionOverride?: string;
    readonly lockedFiles?: Readonly<Record<string, string>>;
    readonly authToken?: string;
    readonly signal?: AbortSignal;
    readonly fetchImpl?: typeof fetch;
    readonly onProgress?: (event: BrowserVocalModelProgress) => void;
  }

  interface OpfsSyncAccessHandleCompat {
    truncate(newSize: number): void;
    write(buffer: BufferSource | Uint8Array, options?: { at?: number }): number;
    flush(): void;
    close(): void;
  }

  interface FileSystemFileHandleWithSync extends FileSystemFileHandle {
    createSyncAccessHandle?: () => Promise<OpfsSyncAccessHandleCompat>;
  }

  interface HfTreeLfs {
    readonly oid?: string;
    readonly sha256?: string;
    readonly size?: number;
  }

  interface HfTreeEntry {
    readonly type?: string;
    readonly path?: string;
    readonly size?: number;
    readonly lfs?: HfTreeLfs;
  }

  const OPFS_ROOT_DIR = 'tona_models';
  const SHA256_HEX_REGEX = /^[0-9a-f]{64}$/i;
  const HF_REPO_ID_REGEX = /^[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+$/;
  const HF_REVISION_REGEX = /^[A-Za-z0-9._/-]+$/;

  function validateHfRepoId(rawRepoId: string): string {
    const trimmed = rawRepoId.trim();
    if (
      !HF_REPO_ID_REGEX.test(trimmed) ||
      trimmed.includes('..') ||
      trimmed.startsWith('.') ||
      trimmed.includes('/.')
    ) {
      throw new Error(`Invalid Hugging Face repository identifier '${rawRepoId}' (expected '<owner>/<repo>')`);
    }
    return trimmed;
  }

  function validateHfRevision(rawRevision: string): string {
    const trimmed = rawRevision.trim();
    if (
      trimmed.length === 0 ||
      !HF_REVISION_REGEX.test(trimmed) ||
      trimmed.includes('..') ||
      trimmed.startsWith('/') ||
      trimmed.endsWith('/')
    ) {
      throw new Error(`Invalid Hugging Face revision '${rawRevision}'`);
    }
    return trimmed;
  }

  function encodePathSegments(relPath: string): string {
    const { dirs, fileName } = splitCacheKey(relPath);
    return [...dirs, fileName].map((segment) => encodeURIComponent(segment)).join('/');
  }

  function splitCacheKey(cacheKey: string): { readonly dirs: readonly string[]; readonly fileName: string } {
    if (
      cacheKey.length === 0 ||
      cacheKey.startsWith('/') ||
      cacheKey.endsWith('/') ||
      cacheKey.includes('\\') ||
      cacheKey.includes('\0')
    ) {
      throw new Error(`Unsafe vocal model cache key: '${cacheKey}'`);
    }
    const rawParts = cacheKey.split('/');
    for (const segment of rawParts) {
      if (segment.length === 0 || segment === '.' || segment === '..') {
        throw new Error(`Unsafe path segment in vocal model cache key: '${cacheKey}'`);
      }
    }
    return {
      dirs: rawParts.slice(0, -1),
      fileName: rawParts[rawParts.length - 1],
    };
  }

  function resolveExpectedLockedSha(
    lockedFiles: Readonly<Record<string, string>> | undefined,
    relPath: string,
  ): string | null {
    const raw = lockedFiles?.[relPath]?.trim() ?? null;
    if (raw === null || raw.length === 0) {
      return null;
    }
    if (!SHA256_HEX_REGEX.test(raw)) {
      throw new Error(`Malformed locked SHA-256 digest for '${relPath}'`);
    }
    return raw.toLowerCase();
  }

  /** Creates an OPFS-backed blob store rooted under `tona_models/` (supports Safari Worker SyncAccessHandle). */
  async function createOpfsVocalModelStore(): Promise<VocalModelBlobStore> {
    const storage = globalThis.navigator?.storage;
    if (!storage || typeof storage.getDirectory !== 'function') {
      throw new Error('Origin Private File System (OPFS) is not available in this browser context');
    }
    const opfsRoot = await storage.getDirectory();
    const modelsRoot = await opfsRoot.getDirectoryHandle(OPFS_ROOT_DIR, { create: true });

    async function resolveDir(dirs: readonly string[], create: boolean): Promise<FileSystemDirectoryHandle | null> {
      let current = modelsRoot;
      for (const dir of dirs) {
        try {
          current = await current.getDirectoryHandle(dir, { create });
        } catch (err) {
          if (!create && err instanceof DOMException && err.name === 'NotFoundError') {
            return null;
          }
          throw err;
        }
      }
      return current;
    }

    return {
      async read(cacheKey: string): Promise<Uint8Array | null> {
        const { dirs, fileName } = splitCacheKey(cacheKey);
        const dir = await resolveDir(dirs, false);
        if (!dir) {
          return null;
        }
        try {
          const handle = await dir.getFileHandle(fileName, { create: false });
          const file = await handle.getFile();
          return new Uint8Array(await file.arrayBuffer());
        } catch (err) {
          if (err instanceof DOMException && err.name === 'NotFoundError') {
            return null;
          }
          throw err;
        }
      },
      async write(cacheKey: string, bytes: Uint8Array): Promise<void> {
        const { dirs, fileName } = splitCacheKey(cacheKey);
        const dir = await resolveDir(dirs, true);
        if (!dir) {
          throw new Error(`Failed creating OPFS directory for '${cacheKey}'`);
        }
        const handle = (await dir.getFileHandle(fileName, { create: true })) as FileSystemFileHandleWithSync;
        if (typeof handle.createWritable === 'function') {
          const writable = await handle.createWritable();
          try {
            const view = new Uint8Array(
              bytes.buffer as ArrayBuffer,
              bytes.byteOffset,
              bytes.byteLength,
            );
            await writable.write(view);
            await writable.close();
            return;
          } catch (err) {
            await writable.abort();
            throw err;
          }
        }
        if (typeof handle.createSyncAccessHandle === 'function') {
          const syncHandle = await handle.createSyncAccessHandle();
          try {
            syncHandle.truncate(0);
            syncHandle.write(bytes, { at: 0 });
            syncHandle.flush();
          } finally {
            syncHandle.close();
          }
          return;
        }
        throw new Error(`OPFS file handle for '${cacheKey}' supports neither createWritable nor createSyncAccessHandle`);
      },
      async remove(cacheKey: string): Promise<void> {
        const { dirs, fileName } = splitCacheKey(cacheKey);
        const dir = await resolveDir(dirs, false);
        if (!dir) {
          return;
        }
        try {
          await dir.removeEntry(fileName);
        } catch (err) {
          if (!(err instanceof DOMException && err.name === 'NotFoundError')) {
            throw err;
          }
        }
      },
    };
  }

  function getVocalModelSpecs(wasm: VocalModelWasmExports): readonly VocalModelSpec[] {
    return JSON.parse(wasm.tona_studio_wasm_vocal_model_specs_json()) as VocalModelSpec[];
  }

  function getVocalModelStatuses(wasm: VocalModelWasmExports): readonly VocalModelStatus[] {
    return JSON.parse(wasm.tona_studio_wasm_vocal_model_status_json()) as VocalModelStatus[];
  }

  function getRequiredCapabilities(wasm: VocalModelWasmExports, source: string): RequiredCapabilities {
    if (typeof wasm.tona_studio_wasm_required_capabilities_json !== 'function') {
      throw new Error('WASM bundle does not export tona_studio_wasm_required_capabilities_json');
    }
    return JSON.parse(wasm.tona_studio_wasm_required_capabilities_json(source)) as RequiredCapabilities;
  }

  function clearTechSingerSvs(wasm: VocalModelWasmExports): void {
    if (typeof wasm.tona_studio_wasm_clear_techsinger_svs === 'function') {
      wasm.tona_studio_wasm_clear_techsinger_svs();
    }
  }

  function auditBundleLock(wasm: VocalModelWasmExports, bundleBytes: Uint8Array): Record<string, unknown> {
    if (typeof wasm.tona_studio_wasm_audit_bundle_lock_json !== 'function') {
      throw new Error('WASM bundle does not export tona_studio_wasm_audit_bundle_lock_json');
    }
    return JSON.parse(wasm.tona_studio_wasm_audit_bundle_lock_json(bundleBytes)) as Record<string, unknown>;
  }

  function findSpecOrThrow(wasm: VocalModelWasmExports, kind: VocalModelKindId): VocalModelSpec {
    const spec = getVocalModelSpecs(wasm).find((entry) => entry.kind === kind || entry.id === kind);
    if (!spec) {
      throw new Error(`Unknown vocal model kind '${kind}'`);
    }
    return spec;
  }

  /** Restores a previously OPFS-cached vocal model into WASM memory without touching the network. */
  async function restoreCachedVocalModel(
    wasm: VocalModelWasmExports,
    store: VocalModelBlobStore,
    kind: VocalModelKindId,
    optionsOrProgress?: ((event: BrowserVocalModelProgress) => void) | RestoreCachedVocalModelOptions,
  ): Promise<VocalModelStatus | null> {
    const opts: RestoreCachedVocalModelOptions =
      typeof optionsOrProgress === 'function' ? { onProgress: optionsOrProgress } : (optionsOrProgress ?? {});
    const spec = findSpecOrThrow(wasm, kind);
    const totalFiles = spec.files.length;
    let stagedCount = 0;
    let doneBytes = 0;

    try {
      for (let i = 0; i < totalFiles; i += 1) {
        const fileSpec = spec.files[i];
        const expectedSha = resolveExpectedLockedSha(opts.lockedFiles, fileSpec.rel_path);
        const cacheKey = `${spec.cache_subdir}/${fileSpec.rel_path}`;
        const cached = await store.read(cacheKey);
        if (!cached) {
          if (fileSpec.required) {
            wasm.tona_studio_wasm_clear_vocal_model_staging(kind);
            return null;
          }
          continue;
        }
        opts.onProgress?.({
          kind,
          stage: 'reading_cache',
          currentFile: fileSpec.rel_path,
          fileIndex: i + 1,
          totalFiles,
          doneBytes,
          totalBytes: spec.approx_bytes,
          message: `Loading cached ${fileSpec.rel_path}...`,
        });
        wasm.tona_studio_wasm_stage_vocal_model_file(kind, fileSpec.rel_path, cached, expectedSha);
        stagedCount += 1;
        doneBytes += cached.byteLength;
      }

      if (stagedCount === 0) {
        return null;
      }

      opts.onProgress?.({
        kind,
        stage: 'registering',
        fileIndex: totalFiles,
        totalFiles,
        doneBytes,
        totalBytes: doneBytes,
        message: `Registering ${spec.display_name} in memory...`,
      });
      const status = JSON.parse(wasm.tona_studio_wasm_finalize_vocal_model(kind)) as VocalModelStatus;
      opts.onProgress?.({
        kind,
        stage: 'ready',
        fileIndex: totalFiles,
        totalFiles,
        doneBytes,
        totalBytes: doneBytes,
        message: `${spec.display_name} ready from cache`,
      });
      return status;
    } catch (err) {
      wasm.tona_studio_wasm_clear_vocal_model_staging(kind);
      throw err;
    }
  }

  async function readResponseWithProgress(
    response: Response,
    expectedSize: number,
    onChunk: (deltaBytes: number) => void,
  ): Promise<Uint8Array> {
    if (!response.body || typeof response.body.getReader !== 'function') {
      const buf = new Uint8Array(await response.arrayBuffer());
      onChunk(buf.byteLength);
      return buf;
    }
    const contentLenHeader = response.headers?.get('content-length');
    const parsedHeaderLen = contentLenHeader ? Number.parseInt(contentLenHeader, 10) : 0;
    const knownLen = Number.isFinite(parsedHeaderLen) && parsedHeaderLen > 0 ? parsedHeaderLen : expectedSize;
    const reader = response.body.getReader();

    if (knownLen > 0) {
      let dest = new Uint8Array(knownLen);
      let offset = 0;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) {
          break;
        }
        if (value && value.byteLength > 0) {
          const needed = offset + value.byteLength;
          if (needed > dest.byteLength) {
            const grown = new Uint8Array(Math.max(needed, dest.byteLength * 2));
            grown.set(dest.subarray(0, offset), 0);
            dest = grown;
          }
          dest.set(value, offset);
          offset += value.byteLength;
          onChunk(value.byteLength);
        }
      }
      return offset === dest.byteLength ? dest : dest.subarray(0, offset);
    }

    const chunks: Array<Uint8Array | null> = [];
    let total = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) {
        break;
      }
      if (value && value.byteLength > 0) {
        chunks.push(value);
        total += value.byteLength;
        onChunk(value.byteLength);
      }
    }
    const merged = new Uint8Array(total);
    let offset = 0;
    for (let idx = 0; idx < chunks.length; idx += 1) {
      const chunk = chunks[idx];
      if (chunk) {
        merged.set(chunk, offset);
        offset += chunk.byteLength;
        chunks[idx] = null;
      }
    }
    return merged;
  }

  /**
   * Downloads all required files for `kind` from Hugging Face via CORS `fetch`, verifies LFS
   * SHA-256 digests inside Rust WASM, persists each file into `store` (OPFS), and registers the
   * model in memory.
   */
  async function pullAndRegisterVocalModel(
    wasm: VocalModelWasmExports,
    store: VocalModelBlobStore,
    kind: VocalModelKindId,
    options: PullBrowserVocalModelOptions = {},
  ): Promise<VocalModelStatus> {
    const spec = findSpecOrThrow(wasm, kind);
    const rawRepoId = options.repoOverride?.trim() || spec.repo_id;
    if (!rawRepoId) {
      throw new Error(
        `No Hugging Face repository configured for '${kind}'. Pass repoOverride pointing to a repo containing converted .safetensors weights.`,
      );
    }
    const repoId = validateHfRepoId(rawRepoId);
    const revision = validateHfRevision(options.revisionOverride?.trim() || spec.revision);
    const [repoOwner, repoName] = repoId.split('/');
    const encodedRepoPath = `${encodeURIComponent(repoOwner)}/${encodeURIComponent(repoName)}`;
    const fetchFn = options.fetchImpl ?? globalThis.fetch.bind(globalThis);
    const baseUrl = spec.base_url.replace(/\/+$/, '');
    const headers: Record<string, string> = {};
    if (options.authToken && options.authToken.trim().length > 0) {
      headers.Authorization = `Bearer ${options.authToken.trim()}`;
    }

    const notify = (event: BrowserVocalModelProgress): void => {
      options.onProgress?.(event);
    };

    try {
      notify({
        kind,
        stage: 'fetching_manifest',
        fileIndex: 0,
        totalFiles: spec.files.length,
        doneBytes: 0,
        totalBytes: spec.approx_bytes,
        message: `Fetching manifest for ${repoId}...`,
      });

      const treeUrl = `${baseUrl}/api/models/${encodedRepoPath}/tree/${encodeURIComponent(revision)}?recursive=true`;
      const treeResp = await fetchFn(treeUrl, { headers, signal: options.signal });
      if (!treeResp.ok) {
        throw new Error(`Manifest request failed (${treeResp.status} ${treeResp.statusText}) for ${repoId}`);
      }
      const rawTree = (await treeResp.json()) as readonly HfTreeEntry[];
      const treeByPath = new Map<string, HfTreeEntry>();
      for (const entry of rawTree) {
        if ((entry.type === 'file' || entry.type === undefined) && typeof entry.path === 'string') {
          treeByPath.set(entry.path, entry);
        }
      }

      const plan: Array<{ readonly spec: VocalModelFileSpec; readonly size: number; readonly sha256: string | null }> =
        [];
      const missingRequired: string[] = [];
      for (const fileSpec of spec.files) {
        const entry = treeByPath.get(fileSpec.rel_path);
        if (!entry) {
          if (fileSpec.required) {
            missingRequired.push(fileSpec.rel_path);
          }
          continue;
        }
        const lockedSha = resolveExpectedLockedSha(options.lockedFiles, fileSpec.rel_path);
        const rawSha = entry.lfs?.oid ?? entry.lfs?.sha256 ?? null;
        const treeSha = rawSha && SHA256_HEX_REGEX.test(rawSha) ? rawSha.toLowerCase() : null;
        if (lockedSha && treeSha && lockedSha !== treeSha) {
          throw new Error(
            `Locked SHA-256 mismatch against manifest for '${fileSpec.rel_path}': expected ${lockedSha}, manifest has ${treeSha}`,
          );
        }
        const sha256 = lockedSha ?? treeSha;
        const size = entry.lfs?.size ?? entry.size ?? 0;
        plan.push({ spec: fileSpec, size, sha256 });
      }
      if (missingRequired.length > 0) {
        throw new Error(`Repository '${repoId}' is missing required files: ${missingRequired.join(', ')}`);
      }

      const totalBytes = plan.reduce((acc, item) => acc + item.size, 0) || spec.approx_bytes;
      let doneBytes = 0;

      for (let i = 0; i < plan.length; i += 1) {
        const item = plan[i];
        const fileIndex = i + 1;
        const cacheKey = `${spec.cache_subdir}/${item.spec.rel_path}`;
        let bytes = await store.read(cacheKey);
        let loadedFromCache = false;

        if (bytes) {
          try {
            notify({
              kind,
              stage: 'verifying',
              currentFile: item.spec.rel_path,
              fileIndex,
              totalFiles: plan.length,
              doneBytes,
              totalBytes,
              message: `Verifying cached ${item.spec.rel_path}...`,
            });
            wasm.tona_studio_wasm_stage_vocal_model_file(kind, item.spec.rel_path, bytes, item.sha256);
            doneBytes += bytes.byteLength;
            loadedFromCache = true;
          } catch (cacheErr) {
            const reason = cacheErr instanceof Error ? cacheErr.message : String(cacheErr);
            notify({
              kind,
              stage: 'downloading',
              currentFile: item.spec.rel_path,
              fileIndex,
              totalFiles: plan.length,
              doneBytes,
              totalBytes,
              message: `Cached ${item.spec.rel_path} failed verification (${reason}); re-downloading...`,
            });
            await store.remove(cacheKey);
            bytes = null;
          }
        }

        if (!loadedFromCache) {
          const fileUrl = `${baseUrl}/${encodedRepoPath}/resolve/${encodeURIComponent(revision)}/${encodePathSegments(item.spec.rel_path)}`;
          const resp = await fetchFn(fileUrl, { headers, signal: options.signal });
          if (!resp.ok) {
            throw new Error(
              `Download failed (${resp.status} ${resp.statusText}) for ${item.spec.rel_path}`,
            );
          }
          const downloaded = await readResponseWithProgress(resp, item.size, (delta) => {
            doneBytes += delta;
            notify({
              kind,
              stage: 'downloading',
              currentFile: item.spec.rel_path,
              fileIndex,
              totalFiles: plan.length,
              doneBytes,
              totalBytes,
              message: `Downloading ${item.spec.rel_path} (${fileIndex}/${plan.length})...`,
            });
          });
          notify({
            kind,
            stage: 'verifying',
            currentFile: item.spec.rel_path,
            fileIndex,
            totalFiles: plan.length,
            doneBytes,
            totalBytes,
            message: `Verifying ${item.spec.rel_path}...`,
          });
          wasm.tona_studio_wasm_stage_vocal_model_file(kind, item.spec.rel_path, downloaded, item.sha256);
          await store.write(cacheKey, downloaded);
        }
      }

      notify({
        kind,
        stage: 'registering',
        fileIndex: plan.length,
        totalFiles: plan.length,
        doneBytes,
        totalBytes,
        message: `Registering ${spec.display_name} in WASM...`,
      });
      const status = JSON.parse(wasm.tona_studio_wasm_finalize_vocal_model(kind)) as VocalModelStatus;
      notify({
        kind,
        stage: 'ready',
        fileIndex: plan.length,
        totalFiles: plan.length,
        doneBytes,
        totalBytes,
        message: `${spec.display_name} ready`,
      });
      return status;
    } catch (err) {
      wasm.tona_studio_wasm_clear_vocal_model_staging(kind);
      const detail = err instanceof Error ? err.message : String(err);
      notify({
        kind,
        stage: 'failed',
        fileIndex: 0,
        totalFiles: spec.files.length,
        doneBytes: 0,
        totalBytes: spec.approx_bytes,
        message: detail,
      });
      throw err;
    }
  }

  const vocalModelsApi = {
    splitCacheKey,
    validateHfRepoId,
    validateHfRevision,
    createOpfsVocalModelStore,
    getVocalModelSpecs,
    getVocalModelStatuses,
    getRequiredCapabilities,
    clearTechSingerSvs,
    auditBundleLock,
    restoreCachedVocalModel,
    pullAndRegisterVocalModel,
  } as const;

  (globalThis as typeof globalThis & { TonaVocalModels?: typeof vocalModelsApi }).TonaVocalModels =
    vocalModelsApi;
})();
