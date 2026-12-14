"use strict";
(() => {
    function handleCompileWorkletScriptRequest(audioPort, rec) {
        const reqSeq = typeof rec.reqSeq === 'number' && Number.isFinite(rec.reqSeq) ? rec.reqSeq : 0;
        const source = typeof rec.source === 'string' ? rec.source : String(rec.source ?? '');
        const qFields = {
            ...(typeof rec.quantized === 'boolean' ? { quantized: rec.quantized } : {}),
            ...(typeof rec.quantizeBeats === 'number' && Number.isFinite(rec.quantizeBeats) ? { quantizeBeats: rec.quantizeBeats } : {}),
            ...(typeof rec.quantizeBars === 'number' && Number.isFinite(rec.quantizeBars) ? { quantizeBars: rec.quantizeBars } : {}),
        };
        const compileFn = wasmInstance?.tona_studio_wasm_compile_worklet_graph_json;
        if (!wasmInstance || typeof compileFn !== 'function') {
            audioPort.postMessage({ type: 'compiled_worklet_script', reqSeq, ok: false, unsupported: true, source, ...qFields });
            return;
        }
        try {
            const parsed = JSON.parse(compileFn.call(wasmInstance, source, currentProjectId));
            if (parsed.ok === true && typeof parsed.compiled_graph_json === 'string' && parsed.compiled_graph_json.length > 0) {
                audioPort.postMessage({
                    type: 'compiled_worklet_script', reqSeq, ok: true, source, compiledGraphJson: parsed.compiled_graph_json,
                    cacheHit: Boolean(parsed.cache_hit), ...qFields,
                });
                return;
            }
            audioPort.postMessage({
                type: 'compiled_worklet_script', reqSeq, ok: false, source,
                error: typeof parsed.error === 'string' && parsed.error.length > 0 ? parsed.error : 'Tona compilation failed', ...qFields,
            });
        }
        catch (err) {
            console.warn('[StudioWorker] compile_worklet_script failed:', err);
            audioPort.postMessage({ type: 'compiled_worklet_script', reqSeq, ok: false, source, error: String(err), ...qFields });
        }
    }
    const DB_NAME = 'tona_studio_db', DB_VERSION = 2, STORE_NAME = 'projects', BLOBS_STORE_NAME = 'blobs';
    const GLOBAL_USER_PRESETS_KEY = '__tona_user_device_presets__', GLOBAL_USER_SONG_PRESETS_KEY = '__tona_user_song_presets__', NAMED_BLOB_INDEX_KEY = '__tona_named_blob_index__', NAMED_BLOB_PREFIX = 'named_blob:';
    const OPFS_CAS_DIR_NAME = 'tona_cas', OPFS_PROJECTS_DIR_NAME = 'tona_projects', DEFAULT_PROJECT_ID = 'default_project', TELEMETRY_INTERVAL_MS = 50;
    let hasAttachedAudioWorkletPort = false;
    const BINARY_TELEMETRY_F32_LEN = 460, TELEM_IDX_CURRENT_BEAT = 0, TELEM_IDX_BPM = 1, TELEM_IDX_PEAK_L = 2, TELEM_IDX_PEAK_R = 3, TELEM_IDX_RMS = 4;
    const TELEM_IDX_LOOP_LENGTH_BEATS = 7, TELEM_IDX_PHASE_CORR = 8, TELEM_IDX_MOM_LUFS = 9, TELEM_IDX_SHORT_LUFS = 10, TELEM_IDX_INT_LUFS = 11;
    const TELEM_OFFSET_MONO_SCOPE = 12, TELEM_SCOPE_LEN = 128, TELEM_OFFSET_LEFT_SCOPE = 140;
    const TELEM_OFFSET_RIGHT_SCOPE = 268, TELEM_OFFSET_SPECTRUM = 396, TELEM_SPECTRUM_LEN = 64, DEFAULT_FALLBACK_BPM = 128.0, DEFAULT_FALLBACK_LOOP_BEATS = 16.0;
    function isValidSha256Hex(raw) {
        if (raw.length !== 64)
            return false;
        for (let i = 0; i < 64; i++) {
            const c = raw.charCodeAt(i);
            if (!((c >= 0x30 && c <= 0x39) || (c >= 0x61 && c <= 0x66) || (c >= 0x41 && c <= 0x46)))
                return false;
        }
        return true;
    }
    function bytesToHexLower(bytes) {
        const lut = '0123456789abcdef';
        let out = '';
        for (let i = 0; i < bytes.length; i++) {
            const b = bytes[i];
            out += lut[b >> 4] + lut[b & 0x0f];
        }
        return out;
    }
    function hexToUint8Bytes(hex) {
        const trimmed = hex.trim();
        if (trimmed.length === 0 || (trimmed.length & 1) !== 0)
            return null;
        const out = new Uint8Array(trimmed.length >> 1);
        for (let i = 0; i < out.length; i++) {
            const byte = parseInt(trimmed.slice(i * 2, i * 2 + 2), 16);
            if (Number.isNaN(byte))
                return null;
            out[i] = byte;
        }
        return out;
    }
    async function computeSha256Hex(bytes) {
        if (typeof crypto !== 'undefined' && crypto.subtle && typeof crypto.subtle.digest === 'function') {
            const copy = new Uint8Array(bytes.byteLength);
            copy.set(bytes);
            return bytesToHexLower(new Uint8Array(await crypto.subtle.digest('SHA-256', copy.buffer)));
        }
        throw new Error('WebCrypto crypto.subtle.digest(SHA-256) is unavailable');
    }
    function encodePcmToWav16Bytes(pcmLeft, pcmRight, sampleRate) {
        const frames = pcmLeft.length;
        if (frames === 0)
            return new Uint8Array(0);
        const hasStereo = pcmRight.length === frames && pcmRight.length > 0, channels = hasStereo ? 2 : 1;
        const sr = Math.max(8000, Math.min(192000, Math.round(sampleRate || 48000))), dataBytes = frames * channels * 2;
        const buf = new ArrayBuffer(44 + dataBytes), view = new DataView(buf);
        const writeTag = (offset, tag) => { for (let i = 0; i < 4; i++)
            view.setUint8(offset + i, tag.charCodeAt(i)); };
        writeTag(0, 'RIFF');
        view.setUint32(4, 36 + dataBytes, true);
        writeTag(8, 'WAVE');
        writeTag(12, 'fmt ');
        view.setUint32(16, 16, true);
        view.setUint16(20, 1, true);
        view.setUint16(22, channels, true);
        view.setUint32(24, sr, true);
        view.setUint32(28, sr * channels * 2, true);
        view.setUint16(32, channels * 2, true);
        view.setUint16(34, 16, true);
        writeTag(36, 'data');
        view.setUint32(40, dataBytes, true);
        let offset = 44;
        for (let i = 0; i < frames; i++) {
            const l = Math.max(-1.0, Math.min(1.0, Number.isFinite(pcmLeft[i]) ? pcmLeft[i] : 0.0));
            view.setInt16(offset, l < 0 ? Math.round(l * 32768) : Math.round(l * 32767), true);
            offset += 2;
            if (hasStereo) {
                const r = Math.max(-1.0, Math.min(1.0, Number.isFinite(pcmRight[i]) ? pcmRight[i] : 0.0));
                view.setInt16(offset, r < 0 ? Math.round(r * 32768) : Math.round(r * 32767), true);
                offset += 2;
            }
        }
        return new Uint8Array(buf);
    }
    function toBinaryUint8Array(raw) {
        if (raw instanceof Uint8Array)
            return raw;
        if (raw instanceof ArrayBuffer)
            return new Uint8Array(raw);
        if (ArrayBuffer.isView(raw))
            return new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength);
        if (Array.isArray(raw))
            return new Uint8Array(raw);
        return new Uint8Array(0);
    }
    const OUTBOUND_BINARY_BYTE_KEYS = ['midi_bytes', 'bundle_bytes', 'zip_bytes', 'als_bytes', 'flac_bytes', 'wav_bytes', 'wavBytes', 'byte_data', 'bytes'];
    const BINARY_TRANSFER_BYTE_KEYS = [
        'wav_bytes', 'flac_bytes', 'zip_bytes', 'audio_bytes', 'bundle_bytes',
        'midi_bytes', 'als_bytes', 'video_bytes', 'rgba_bytes', 'bmp_bytes',
    ];
    const BINARY_TRANSFER_FLOAT_KEYS = ['left', 'right'];
    function isBinaryBufferView(v) { return v instanceof Uint8Array || v instanceof ArrayBuffer || ArrayBuffer.isView(v); }
    function extractBinaryBridgePayload(reqObj, requestId) {
        let foundField = null, foundRaw = null;
        const meta = requestId !== undefined ? { requestId } : {};
        const takeBin = (k, v) => {
            if (!isBinaryBufferView(v))
                return false;
            if (foundField === null || (!OUTBOUND_BINARY_BYTE_KEYS.includes(foundField) && OUTBOUND_BINARY_BYTE_KEYS.includes(k))) {
                foundField = k;
                foundRaw = v;
            }
            return true;
        };
        for (const [k, v] of Object.entries(reqObj)) {
            if (takeBin(k, v))
                continue;
            if (k === 'event' && v && typeof v === 'object' && !Array.isArray(v)) {
                const cleanEv = {};
                for (const [ek, ev] of Object.entries(v)) {
                    if (!takeBin(ek, ev))
                        cleanEv[ek] = ev;
                }
                meta.event = cleanEv;
            }
            else
                meta[k] = v;
        }
        if (foundField === null)
            return null;
        meta.binaryField = foundField;
        return { bytes: toBinaryUint8Array(foundRaw), metaJson: JSON.stringify(meta) };
    }
    function packPayloadFieldsForTransfer(obj, transfer, seenBuffers) {
        let cloned = null;
        const ensureCloned = () => (cloned ?? (cloned = { ...obj }));
        for (const key of BINARY_TRANSFER_BYTE_KEYS) {
            const raw = obj[key];
            if (raw === undefined || raw === null)
                continue;
            const u8 = raw instanceof Uint8Array ? (raw.byteOffset === 0 && raw.byteLength === raw.buffer.byteLength ? raw : raw.slice())
                : (Array.isArray(raw) && raw.length > 0 ? Uint8Array.from(raw) : null);
            if (u8 && u8.byteLength > 0) {
                ensureCloned()[key] = u8;
                if (!seenBuffers.has(u8.buffer)) {
                    seenBuffers.add(u8.buffer);
                    transfer.push(u8.buffer);
                }
            }
        }
        for (const key of BINARY_TRANSFER_FLOAT_KEYS) {
            const raw = obj[key];
            if (raw === undefined || raw === null)
                continue;
            const f32 = raw instanceof Float32Array ? (raw.byteOffset === 0 && raw.byteLength === raw.buffer.byteLength ? raw : raw.slice())
                : (Array.isArray(raw) && raw.length > 0 ? Float32Array.from(raw) : null);
            if (f32 && f32.byteLength > 0) {
                ensureCloned()[key] = f32;
                if (!seenBuffers.has(f32.buffer)) {
                    seenBuffers.add(f32.buffer);
                    transfer.push(f32.buffer);
                }
            }
        }
        return cloned ?? obj;
    }
    function unpackInboundBinaryFieldsForJson(obj) {
        let cloned = null;
        const ensureCloned = () => (cloned ?? (cloned = { ...obj }));
        for (const key of BINARY_TRANSFER_BYTE_KEYS) {
            const raw = obj[key];
            if (raw instanceof Uint8Array)
                ensureCloned()[key] = Array.from(raw);
            else if (raw instanceof ArrayBuffer)
                ensureCloned()[key] = Array.from(new Uint8Array(raw));
            else if (ArrayBuffer.isView(raw))
                ensureCloned()[key] = Array.from(new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength));
        }
        return cloned ?? obj;
    }
    function normalizeInboundWorkerPayloadForWasmJson(rawData) {
        if (!rawData || typeof rawData !== 'object' || rawData instanceof Uint8Array)
            return rawData;
        const msgRec = rawData;
        if (msgRec.type !== 'bridge_command' || !msgRec.request || typeof msgRec.request !== 'object')
            return rawData;
        const reqObj = msgRec.request;
        let nextReq = unpackInboundBinaryFieldsForJson(reqObj);
        const hasWsMaps = Boolean((reqObj.workspace_files && typeof reqObj.workspace_files === 'object') || (reqObj.files && typeof reqObj.files === 'object') || (reqObj.track_sources && typeof reqObj.track_sources === 'object'));
        if ((reqObj.event && typeof reqObj.event === 'object') || hasWsMaps) {
            const baseEv = reqObj.event && typeof reqObj.event === 'object' ? reqObj.event : {};
            let nextEv = unpackInboundBinaryFieldsForJson(baseEv);
            if (hasWsMaps) {
                nextEv = { ...nextEv, ...(reqObj.workspace_files && typeof reqObj.workspace_files === 'object' ? { workspace_files: reqObj.workspace_files } : {}), ...(reqObj.files && typeof reqObj.files === 'object' ? { files: reqObj.files } : {}), ...(reqObj.track_sources && typeof reqObj.track_sources === 'object' ? { track_sources: reqObj.track_sources } : {}) };
            }
            if (nextEv !== reqObj.event)
                nextReq = nextReq === reqObj ? { ...reqObj, event: nextEv } : { ...nextReq, event: nextEv };
        }
        if (nextReq.cmd === 'export_video' && wasmInstance && typeof wasmInstance.tona_studio_wasm_execute_bridge_command_json === 'function') {
            try {
                const prep = JSON.parse(wasmInstance.tona_studio_wasm_execute_bridge_command_json(JSON.stringify({ ...nextReq, cmd: 'prepare_wasm_export_request' }), currentProjectId));
                if (prep.status === 'prepared_export_request' && typeof prep.code === 'string' && typeof prep.duration_seconds === 'number' && prep.duration_seconds > 0) {
                    nextReq = { ...nextReq, code: prep.code, start_beat: typeof prep.start_beat === 'number' && prep.start_beat > 0 ? prep.start_beat : undefined, end_beat: undefined, section_name: undefined, video_duration_seconds: prep.duration_seconds, duration_seconds: prep.duration_seconds };
                }
            }
            catch (err) {
                console.debug('[StudioWorker] prepare_wasm_export_request skipped:', err);
            }
        }
        return nextReq === reqObj ? rawData : { ...msgRec, request: nextReq };
    }
    const BINARY_EXPORT_SLOTS_KEY = '__binary_export_slots';
    function hydrateBinaryExportSlotsOnObj(obj) {
        const rawSlots = obj[BINARY_EXPORT_SLOTS_KEY];
        if (!rawSlots || typeof rawSlots !== 'object' || Array.isArray(rawSlots))
            return;
        delete obj[BINARY_EXPORT_SLOTS_KEY];
        if (!wasmInstance)
            return;
        const slots = rawSlots;
        if (slots.bytes && typeof wasmInstance.tona_studio_wasm_take_export_bytes === 'function') {
            for (const [field, slotId] of Object.entries(slots.bytes)) {
                if (typeof slotId !== 'string' || !slotId)
                    continue;
                const view = toBinaryUint8Array(wasmInstance.tona_studio_wasm_take_export_bytes(slotId));
                obj[field] = view.buffer instanceof ArrayBuffer && view.byteOffset === 0 && view.byteLength === view.buffer.byteLength ? view : view.slice();
            }
        }
        if (slots.floats && typeof wasmInstance.tona_studio_wasm_take_export_f32 === 'function') {
            for (const [field, slotId] of Object.entries(slots.floats)) {
                if (typeof slotId !== 'string' || !slotId)
                    continue;
                const raw = wasmInstance.tona_studio_wasm_take_export_f32(slotId);
                const view = raw instanceof Float32Array ? raw : Float32Array.from(raw);
                obj[field] = view.buffer instanceof ArrayBuffer && view.byteOffset === 0 && view.byteLength === view.buffer.byteLength ? view : view.slice();
            }
        }
    }
    function hydrateBinaryExportSlots(response) {
        hydrateBinaryExportSlotsOnObj(response);
        if (response.type === 'bridge_response' && response.response && typeof response.response === 'object') {
            hydrateBinaryExportSlotsOnObj(response.response);
        }
    }
    function packResponseWithTransferables(response) {
        const transfer = [], seenBuffers = new Set();
        let message = packPayloadFieldsForTransfer(response, transfer, seenBuffers);
        if (message.type === 'bridge_response' && message.response && typeof message.response === 'object') {
            const nested = packPayloadFieldsForTransfer(message.response, transfer, seenBuffers);
            if (nested !== message.response)
                message = { ...message, response: nested };
        }
        return { message, transfer };
    }
    function runIdbStoreWrite(storeName, label, mutate) {
        const db = indexedDbInstance;
        if (!db || !db.objectStoreNames.contains(storeName))
            return Promise.resolve(false);
        return new Promise((resolve) => {
            try {
                const tx = db.transaction(storeName, 'readwrite');
                mutate(tx.objectStore(storeName));
                tx.oncomplete = () => resolve(true);
                tx.onerror = (err) => { console.warn(label, err); resolve(false); };
            }
            catch (err) {
                console.warn(label, err);
                resolve(false);
            }
        });
    }
    function runIdbStoreGet(storeName, key, label) {
        const db = indexedDbInstance;
        if (!db || !db.objectStoreNames.contains(storeName))
            return Promise.resolve(undefined);
        return new Promise((resolve) => {
            try {
                const req = db.transaction(storeName, 'readonly').objectStore(storeName).get(key);
                req.onsuccess = () => resolve(req.result);
                req.onerror = (err) => { console.warn(label, err); resolve(undefined); };
            }
            catch (err) {
                console.warn(label, err);
                resolve(undefined);
            }
        });
    }
    function deleteIdbSnapshot(key) {
        return runIdbStoreWrite(STORE_NAME, 'IndexedDB snapshot delete error:', (s) => { s.delete(key); });
    }
    function extractSnapshotRevision(rawJson) {
        if (!rawJson || !rawJson.trim())
            return -1;
        try {
            const parsed = JSON.parse(rawJson);
            return typeof parsed.revision === 'number' && Number.isFinite(parsed.revision) ? parsed.revision : -1;
        }
        catch (err) {
            console.debug('[StudioWorker] Failed parsing snapshot revision:', err);
            return -1;
        }
    }
    async function getOpfsSubdir(dirName, create, requestPersist = false) {
        if (typeof navigator === 'undefined' || !navigator.storage)
            return null;
        const storage = navigator.storage;
        if (requestPersist && typeof storage.persist === 'function') {
            storage.persist().catch((err) => console.warn('[Worker Storage] Persistence request failed:', err));
        }
        const getDir = storage.getDirectory;
        if (typeof getDir !== 'function')
            return null;
        const root = await getDir.call(storage);
        return root.getDirectoryHandle(dirName, { create });
    }
    async function removeOrTruncateOpfsEntry(dir, fileName) {
        if (typeof dir.removeEntry === 'function') {
            await dir.removeEntry(fileName);
            return true;
        }
        const fh = await dir.getFileHandle(fileName, { create: false });
        if (typeof fh.createSyncAccessHandle === 'function') {
            const sync = await fh.createSyncAccessHandle();
            try {
                sync.truncate(0);
                sync.flush();
                return true;
            }
            finally {
                sync.close();
            }
        }
        return false;
    }
    async function deleteOpfsProjectSnapshot(projectId) {
        const snapName = `project_${projectId}.snap`;
        try {
            const dir = await getOpfsSubdir(OPFS_PROJECTS_DIR_NAME, false);
            if (dir)
                return await removeOrTruncateOpfsEntry(dir, snapName);
        }
        catch (err) {
            console.debug('[StudioWorker] OPFS project snapshot delete skipped:', snapName, err);
        }
        return false;
    }
    async function cleanupDeletedProjectStorage(rawProjectId) {
        const pid = normalizeSessionProjectId(rawProjectId), prefix = `${pid}/`;
        const ops = [deleteIdbSnapshot(idbScopedKey(pid)), deleteIdbSnapshot(idbSamplesManifestKey(pid)), deleteOpfsProjectSnapshot(pid)];
        if (pid === DEFAULT_PROJECT_ID)
            ops.push(deleteIdbSnapshot(DEFAULT_PROJECT_ID));
        for (const key of Array.from(knownNamedBlobKeys)) {
            if (key.startsWith(prefix)) {
                knownNamedBlobKeys.delete(key);
                ops.push(deleteIdbSnapshot(idbNamedBlobKey(key)));
            }
        }
        ops.push(deleteIdbSnapshot(idbNamedBlobKey(`${pid}/jj_repo.json`)), deleteIdbSnapshot(idbNamedBlobKey(`${pid}/preferences.json`)));
        await Promise.all(ops);
        await saveIdbSnapshot(NAMED_BLOB_INDEX_KEY, JSON.stringify(Array.from(knownNamedBlobKeys)));
    }
    async function persistSamplesManifestIfNonEmpty(projectId, requireArrayCheck) {
        if (!wasmInstance || typeof wasmInstance.tona_studio_wasm_save_samples_manifest_json !== 'function')
            return;
        const manifest = wasmInstance.tona_studio_wasm_save_samples_manifest_json();
        if (!manifest || !manifest.trim())
            return;
        if (!requireArrayCheck) {
            await saveIdbSnapshot(idbSamplesManifestKey(projectId), manifest);
            return;
        }
        try {
            const p = JSON.parse(manifest);
            if (Array.isArray(p.samples) && p.samples.length > 0)
                await saveIdbSnapshot(idbSamplesManifestKey(projectId), manifest);
        }
        catch (err) {
            console.debug('[StudioWorker] Flush samples_manifest parse skipped:', err);
        }
    }
    async function flushActiveProjectToIdb(projectId) {
        if (!wasmInstance || !projectId)
            return;
        await flushPendingWasmArtifacts(projectId);
        if (typeof wasmInstance.tona_studio_wasm_get_state_json === 'function') {
            const stateJson = wasmInstance.tona_studio_wasm_get_state_json(), memRev = extractSnapshotRevision(stateJson);
            if (stateJson && memRev >= 0 && memRev >= extractSnapshotRevision(await loadIdbSnapshot(idbScopedKey(projectId))))
                await saveIdbSnapshot(idbScopedKey(projectId), stateJson);
        }
        await persistSamplesManifestIfNonEmpty(projectId, true);
    }
    function safeOpfsSize(h) {
        if (!h || typeof h.getSize !== 'function')
            return false;
        try {
            return h.getSize() > 0;
        }
        catch (err) {
            console.debug('[StudioWorker] OPFS getSize skipped:', err);
            return false;
        }
    }
    async function attachOpfsAndPickNewerState(opfsHandle, idbData, projectId) {
        if (!wasmInstance)
            return;
        const opfsHasBytes = safeOpfsSize(opfsHandle);
        const attached = Boolean(opfsHandle && typeof wasmInstance.tona_studio_wasm_attach_opfs_sync_handle === 'function' && wasmInstance.tona_studio_wasm_attach_opfs_sync_handle(opfsHandle));
        const opfsStateJson = attached && (opfsHasBytes || typeof opfsHandle?.getSize !== 'function') && typeof wasmInstance.tona_studio_wasm_get_state_json === 'function' ? wasmInstance.tona_studio_wasm_get_state_json() : null;
        const opfsRev = attached && opfsStateJson ? extractSnapshotRevision(opfsStateJson) : -1, idbRev = extractSnapshotRevision(idbData);
        if (idbData && typeof wasmInstance.tona_studio_wasm_load_state_json === 'function' && (!attached || opfsRev < 0 || idbRev > opfsRev)) {
            wasmInstance.tona_studio_wasm_load_state_json(idbData);
            if (opfsHandle && typeof wasmInstance.tona_studio_wasm_save_snapshot === 'function')
                wasmInstance.tona_studio_wasm_save_snapshot();
        }
        else if (opfsStateJson && opfsRev > idbRev)
            await saveIdbSnapshot(idbScopedKey(projectId), opfsStateJson);
    }
    async function rebindOpfsHandleAfterCommandSwitch(nextPid, allowNewerOpfsOverride) {
        const opfsHandle = await acquireOpfsSyncHandle(nextPid);
        if (!opfsHandle || !wasmInstance || typeof wasmInstance.tona_studio_wasm_attach_opfs_sync_handle !== 'function')
            return;
        const postSwitchJson = typeof wasmInstance.tona_studio_wasm_get_state_json === 'function' ? wasmInstance.tona_studio_wasm_get_state_json() : null;
        const postSwitchRev = extractSnapshotRevision(postSwitchJson), opfsHasBytes = safeOpfsSize(opfsHandle);
        const attached = wasmInstance.tona_studio_wasm_attach_opfs_sync_handle(opfsHandle);
        const opfsJson = attached && opfsHasBytes && typeof wasmInstance.tona_studio_wasm_get_state_json === 'function' ? wasmInstance.tona_studio_wasm_get_state_json() : null;
        const opfsRev = opfsJson ? extractSnapshotRevision(opfsJson) : -1;
        if (allowNewerOpfsOverride && opfsJson && opfsRev > postSwitchRev)
            await saveIdbSnapshot(idbScopedKey(nextPid), opfsJson);
        else if (postSwitchJson && typeof wasmInstance.tona_studio_wasm_load_state_json === 'function') {
            wasmInstance.tona_studio_wasm_load_state_json(postSwitchJson);
            if (typeof wasmInstance.tona_studio_wasm_save_snapshot === 'function')
                wasmInstance.tona_studio_wasm_save_snapshot();
        }
    }
    async function syncProjectSwitchFromOutcomeResponse(response, hasPersistedSamples, allowNewerOpfsOverride) {
        const inner = (response.type === 'bridge_response' && response.response && typeof response.response === 'object' ? response.response : response);
        if (typeof inner.deleted_project_id === 'string' && inner.deleted_project_id.trim())
            await cleanupDeletedProjectStorage(inner.deleted_project_id);
        let switched = false;
        if (typeof inner.active_project_id === 'string' && inner.active_project_id.trim()) {
            const nextPid = normalizeSessionProjectId(inner.active_project_id);
            if (nextPid !== currentProjectId) {
                switched = true;
                discardInFlightProjectTakes();
                initProjectCoordination(nextPid);
                await rebindOpfsHandleAfterCommandSwitch(nextPid, allowNewerOpfsOverride);
                await hydrateNamedBlobsForProject(nextPid, false);
                if (!hasPersistedSamples)
                    await restoreSamplesManifestForProject(nextPid);
            }
        }
        if (Array.isArray(inner.projects))
            await saveIdbSnapshot('__tona_projects_catalog__', JSON.stringify(inner.projects));
        return switched;
    }
    function isCollabSessionId(projectId) { return projectId.length > 0 && projectId !== DEFAULT_PROJECT_ID && projectId !== 'local'; }
    const collabSessionIds = new Set();
    function hasExplicitCollabHash(raw) { return typeof raw === 'string' && /(?:^|#)s=/.test(raw.trim()); }
    function markCollabSessionActive(rawSessionId) {
        const norm = normalizeSessionProjectId(rawSessionId);
        if (isCollabSessionId(norm))
            collabSessionIds.add(norm);
        return norm;
    }
    function isActiveCollabSession(projectId) {
        return isCollabSessionId(projectId) && collabSessionIds.has(projectId);
    }
    function resolveApiUrl(apiPath, apiBaseUrl) {
        const cleanBase = typeof apiBaseUrl === 'string' ? apiBaseUrl.trim().replace(/\/+$/, '') : '';
        return cleanBase ? `${cleanBase}${apiPath}` : apiPath;
    }
    function formatStudioFallbackTelemetryJson(f32, isPlaying) {
        const safe = (idx, fb = 0.0) => (idx < f32.length && Number.isFinite(f32[idx]) ? f32[idx] : fb);
        const sliceFinite = (off, cnt) => { const out = new Array(cnt); for (let i = 0; i < cnt; i++)
            out[i] = safe(off + i, 0.0); return out; };
        const rawBpm = safe(TELEM_IDX_BPM, DEFAULT_FALLBACK_BPM), rawLoopLen = safe(TELEM_IDX_LOOP_LENGTH_BEATS, DEFAULT_FALLBACK_LOOP_BEATS), rms = safe(TELEM_IDX_RMS, 0.0);
        return JSON.stringify({
            current_beat: safe(TELEM_IDX_CURRENT_BEAT, 0.0), is_running: isPlaying, bpm: rawBpm > 0.0 ? rawBpm : DEFAULT_FALLBACK_BPM,
            loop_length_beats: rawLoopLen > 0.0 ? rawLoopLen : DEFAULT_FALLBACK_LOOP_BEATS, peak_l: safe(TELEM_IDX_PEAK_L, 0.0), peak_r: safe(TELEM_IDX_PEAK_R, 0.0), rms_l: rms, rms_r: rms,
            phase_correlation: safe(TELEM_IDX_PHASE_CORR, 1.0), momentary_lufs: safe(TELEM_IDX_MOM_LUFS, -70.0),
            short_term_lufs: safe(TELEM_IDX_SHORT_LUFS, -70.0), integrated_lufs: safe(TELEM_IDX_INT_LUFS, -70.0),
            scope_samples: sliceFinite(TELEM_OFFSET_MONO_SCOPE, TELEM_SCOPE_LEN), scope_samples_l: sliceFinite(TELEM_OFFSET_LEFT_SCOPE, TELEM_SCOPE_LEN),
            scope_samples_r: sliceFinite(TELEM_OFFSET_RIGHT_SCOPE, TELEM_SCOPE_LEN), spectrum_bins: sliceFinite(TELEM_OFFSET_SPECTRUM, TELEM_SPECTRUM_LEN),
        });
    }
    const workerScope = self;
    let wasmInstance = null, currentProjectId = DEFAULT_PROJECT_ID, collabAuthToken = '';
    let webLockRelease = null, broadcastChannel = null;
    let telemetryTimer = null, audioWorkletTelemetryActive = false;
    let indexedDbInstance = null, initPromise = null, webGpuComputeEnabled = false;
    async function handleWebGpuComputeCommand(action) {
        const inst = wasmInstance, compiled = Boolean(inst?.tona_studio_wasm_webgpu_compute_compiled?.());
        if (action === 'status')
            return { status: 'ok', compiled, enabled: webGpuComputeEnabled, ...(compiled ? {} : { reason: 'Default WASM bundle built without opt-in flm-gpu-wgpu feature' }) };
        if (!compiled || !inst || typeof inst.tona_studio_wasm_enable_webgpu_compute !== 'function') {
            webGpuComputeEnabled = false;
            return { status: 'unavailable', compiled, enabled: false, reason: 'Opt-in flm-gpu-wgpu WebGPU compute feature is not compiled into this WASM bundle' };
        }
        try {
            const detail = await inst.tona_studio_wasm_enable_webgpu_compute();
            webGpuComputeEnabled = true;
            return { status: 'ok', compiled: true, enabled: true, detail };
        }
        catch (err) {
            webGpuComputeEnabled = false;
            console.warn('[StudioWorker] WebGPU compute init failed:', err);
            return { status: 'error', compiled: true, enabled: false, reason: String(err) };
        }
    }
    let messageQueue = Promise.resolve(), activeQueueDepth = 0, projectTakeEpoch = 0, rejectOrphanedStopAfterSwitch = false;
    const cancelledTakeKeys = new Set(), pendingTakeChunks = new Map();
    const inMemoryCasBlobs = new Map(), uploadedCollabBlobKeys = new Set(), knownNamedBlobKeys = new Set();
    function normalizeBearerToken(raw) { return typeof raw === 'string' ? raw.trim().replace(/^bearer\s+/i, '').trim() : null; }
    function captureCollabAuthToken(rec, allowClear) {
        const reqObj = rec.request && typeof rec.request === 'object' ? rec.request : null;
        const evObj = reqObj?.event && typeof reqObj.event === 'object' ? reqObj.event : null;
        const found = normalizeBearerToken(rec.authToken ?? rec.auth_token ?? rec.serverAuthToken ?? rec.server_auth_token)
            ?? (reqObj ? normalizeBearerToken(reqObj.authToken ?? reqObj.auth_token) : null)
            ?? (evObj ? normalizeBearerToken(evObj.authToken ?? evObj.auth_token) : null);
        if (found !== null && (found.length > 0 || allowClear))
            collabAuthToken = found;
        return found && found.length > 0 ? found : collabAuthToken;
    }
    function discardInFlightProjectTakes() {
        projectTakeEpoch += 1;
        rejectOrphanedStopAfterSwitch = true;
        for (const k of pendingTakeChunks.keys())
            cancelledTakeKeys.add(k);
        pendingTakeChunks.clear();
    }
    function enqueueWorkerTask(task) {
        activeQueueDepth += 1;
        const run = messageQueue.then(task, task).finally(() => { activeQueueDepth -= 1; });
        messageQueue = run.catch((err) => console.warn('[StudioWorker] Queued task error:', err));
        return run;
    }
    function idbNamedBlobKey(rawKey) { return rawKey === GLOBAL_USER_PRESETS_KEY ? GLOBAL_USER_PRESETS_KEY : `${NAMED_BLOB_PREFIX}${rawKey}`; }
    function encodeUtf8Safe(text) {
        if (typeof TextEncoder !== 'undefined')
            return new TextEncoder().encode(text);
        const out = new Uint8Array(text.length);
        for (let i = 0; i < text.length; i++)
            out[i] = text.charCodeAt(i) & 0xff;
        return out;
    }
    function decodeUtf8Safe(bytes) {
        if (typeof TextDecoder !== 'undefined')
            return new TextDecoder().decode(bytes);
        let out = '';
        for (let i = 0; i < bytes.length; i++)
            out += String.fromCharCode(bytes[i]);
        return out;
    }
    function openIndexedDb() {
        if (typeof indexedDB === 'undefined')
            return Promise.resolve(null);
        return new Promise((resolve) => {
            const request = indexedDB.open(DB_NAME, DB_VERSION);
            request.onupgradeneeded = () => {
                const db = request.result;
                if (!db.objectStoreNames.contains(STORE_NAME))
                    db.createObjectStore(STORE_NAME, { keyPath: 'key' });
                if (!db.objectStoreNames.contains(BLOBS_STORE_NAME))
                    db.createObjectStore(BLOBS_STORE_NAME, { keyPath: 'sha256' });
            };
            request.onsuccess = () => { indexedDbInstance = request.result; resolve(indexedDbInstance); };
            request.onerror = (err) => { console.warn('IndexedDB open error:', err); resolve(null); };
        });
    }
    function saveIdbBinaryBlob(sha256, bytes) {
        const record = { sha256, bytes, byte_len: bytes.byteLength, timestamp_ms: Date.now() };
        return runIdbStoreWrite(BLOBS_STORE_NAME, 'IndexedDB binary blob save error:', (s) => { s.put(record); });
    }
    async function loadIdbBinaryBlob(sha256) {
        const rec = await runIdbStoreGet(BLOBS_STORE_NAME, sha256, 'IndexedDB binary blob load error:');
        const b = rec ? toBinaryUint8Array(rec.bytes) : null;
        return b && b.byteLength > 0 ? b : null;
    }
    async function withOpfsSyncHandle(dirName, fileName, create, op) {
        const dir = await getOpfsSubdir(dirName, create);
        if (!dir)
            return null;
        const fh = await dir.getFileHandle(fileName, { create });
        if (typeof fh.createSyncAccessHandle !== 'function')
            return null;
        const sync = await fh.createSyncAccessHandle();
        try {
            return op(sync);
        }
        finally {
            sync.close();
        }
    }
    async function writeOpfsBinaryBlob(sha256, bytes) {
        try {
            const owned = bytes.buffer instanceof ArrayBuffer ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength) : new Uint8Array(bytes);
            return (await withOpfsSyncHandle(OPFS_CAS_DIR_NAME, `${sha256}.bin`, true, (s) => { s.truncate(0); s.write(owned, { at: 0 }); s.flush(); return true; })) === true;
        }
        catch (err) {
            console.warn('[Worker CAS] OPFS binary blob write failed:', sha256, err);
            return false;
        }
    }
    async function readOpfsBinaryBlob(sha256) {
        try {
            return await withOpfsSyncHandle(OPFS_CAS_DIR_NAME, `${sha256}.bin`, false, (s) => {
                const size = s.getSize();
                if (size <= 0)
                    return null;
                const buf = new Uint8Array(size), readLen = s.read(buf, { at: 0 });
                return readLen > 0 ? buf.subarray(0, readLen) : null;
            });
        }
        catch (err) {
            console.debug('[Worker CAS] OPFS binary blob miss:', sha256, err);
            return null;
        }
    }
    function isNotFoundStorageErr(err) {
        return Boolean(err && typeof err === 'object' && err.name === 'NotFoundError');
    }
    function deleteIdbBinaryBlob(sha256) {
        return Promise.all([
            runIdbStoreWrite(BLOBS_STORE_NAME, '[Worker CAS] IndexedDB binary blob delete error:', (s) => { s.delete(sha256); }),
            deleteIdbSnapshot(`cas_blob:${sha256}`),
        ]).then((res) => res.some(Boolean));
    }
    async function deleteOpfsBinaryBlob(sha256) {
        let removed = false;
        for (const dirName of [OPFS_CAS_DIR_NAME, 'cas_blobs']) {
            try {
                const casDir = await getOpfsSubdir(dirName, false);
                if (casDir && (await removeOrTruncateOpfsEntry(casDir, `${sha256}.bin`)))
                    removed = true;
            }
            catch (err) {
                if (!isNotFoundStorageErr(err))
                    console.warn('[Worker CAS] OPFS binary blob delete error:', dirName, sha256, err);
            }
        }
        return removed;
    }
    async function evictDurableBinaryCasBlob(sha256) {
        inMemoryCasBlobs.delete(sha256);
        for (const k of Array.from(uploadedCollabBlobKeys)) {
            if (k.endsWith(`::${sha256}`))
                uploadedCollabBlobKeys.delete(k);
        }
        await Promise.all([deleteOpfsBinaryBlob(sha256), deleteIdbBinaryBlob(sha256)]);
    }
    async function persistBinaryCasBlob(bytes, expectedSha) {
        if (bytes.byteLength === 0)
            return null;
        let sha256;
        try {
            sha256 = await computeSha256Hex(bytes);
        }
        catch (err) {
            console.warn('[Worker CAS] SHA-256 digest unavailable:', err);
            return null;
        }
        if (expectedSha && isValidSha256Hex(expectedSha) && sha256 !== expectedSha.toLowerCase()) {
            console.warn('[Worker CAS] SHA-256 mismatch on persist:', expectedSha, sha256);
            return null;
        }
        inMemoryCasBlobs.set(sha256, bytes);
        await Promise.all([writeOpfsBinaryBlob(sha256, bytes), saveIdbBinaryBlob(sha256, bytes)]);
        return sha256;
    }
    async function readBinaryCasBlob(rawSha) {
        const sha256 = rawSha.trim().toLowerCase();
        if (!isValidSha256Hex(sha256))
            return null;
        const mem = inMemoryCasBlobs.get(sha256);
        if (mem && mem.byteLength > 0)
            return mem;
        const found = (await readOpfsBinaryBlob(sha256)) ?? (await loadIdbBinaryBlob(sha256));
        if (found && found.byteLength > 0) {
            inMemoryCasBlobs.set(sha256, found);
            return found;
        }
        return null;
    }
    const inFlightCollabUploads = new Map();
    async function uploadCollabSampleBlob(logicalPath, wavBytes, projectId, apiBaseUrl, explicitAuthToken, requestId, forceExplicitCollab = false) {
        const sha256 = await persistBinaryCasBlob(wavBytes);
        const canSync = forceExplicitCollab ? isCollabSessionId(projectId) : isActiveCollabSession(projectId);
        if (!sha256 || !canSync || typeof fetch !== 'function')
            return sha256;
        const token = normalizeBearerToken(explicitAuthToken) || collabAuthToken, uploadDedupeKey = `${projectId}::${sha256}`;
        let outcome = uploadedCollabBlobKeys.has(uploadDedupeKey) ? { ok: true, status: 200 } : { ok: false, status: 0 };
        if (!outcome.ok) {
            let pending = inFlightCollabUploads.get(uploadDedupeKey);
            if (!pending) {
                const encodedSid = encodeURIComponent(projectId), encodedName = encodeURIComponent(logicalPath);
                const blobUrl = resolveApiUrl(`/api/tona/blobs/${sha256}?session_id=${encodedSid}&name=${encodedName}`, apiBaseUrl);
                const bodyView = wavBytes.byteOffset === 0 && wavBytes.byteLength === wavBytes.buffer.byteLength ? wavBytes : wavBytes.slice();
                const headers = { 'Content-Type': 'application/octet-stream', 'X-Tona-Session-Id': projectId, 'X-Sample-Name': logicalPath };
                if (token)
                    headers.Authorization = `Bearer ${token}`;
                pending = fetch(blobUrl, { method: 'PUT', headers, body: bodyView })
                    .then((blobResp) => {
                    if (!blobResp.ok) {
                        console.warn('[Worker CAS] PUT /api/tona/blobs failed:', blobResp.status, sha256);
                        return { ok: false, status: blobResp.status, error: `PUT /api/tona/blobs/${sha256} failed with HTTP ${blobResp.status}` };
                    }
                    uploadedCollabBlobKeys.add(uploadDedupeKey);
                    return { ok: true, status: blobResp.status };
                })
                    .catch((err) => {
                    console.warn('[Worker CAS] Collab sample upload error:', logicalPath, err);
                    return { ok: false, status: 0, error: String(err) };
                })
                    .finally(() => { inFlightCollabUploads.delete(uploadDedupeKey); });
                inFlightCollabUploads.set(uploadDedupeKey, pending);
            }
            outcome = await pending;
        }
        if (outcome.ok) {
            workerScope.postMessage({ type: 'collab_sample_cas_published', logicalPath, sha256, byteLen: wavBytes.byteLength, projectId });
        }
        else {
            workerScope.postMessage({
                type: 'collab_sample_cas_error', event: 'collab_sample_cas_error',
                ...(requestId !== undefined ? { requestId } : {}),
                logicalPath, sha256, projectId, status: outcome.status, error: outcome.error ?? `HTTP ${outcome.status}`,
            });
        }
        return sha256;
    }
    async function hydrateCollabSampleBlob(rawSha, projectId, apiBaseUrl, explicitAuthToken) {
        const sha256 = rawSha.trim().toLowerCase();
        if (!isValidSha256Hex(sha256))
            return null;
        const local = await readBinaryCasBlob(sha256);
        if (local)
            return local;
        if (typeof fetch !== 'function')
            return null;
        const token = normalizeBearerToken(explicitAuthToken) || collabAuthToken;
        const query = isCollabSessionId(projectId) ? `?session_id=${encodeURIComponent(projectId)}` : '';
        const reqInit = token ? { method: 'GET', headers: { Authorization: `Bearer ${token}` } } : { method: 'GET' };
        try {
            const resp = await fetch(resolveApiUrl(`/api/tona/blobs/${sha256}${query}`, apiBaseUrl), reqInit);
            if (!resp.ok) {
                console.warn('[Worker CAS] GET /api/tona/blobs failed:', resp.status, sha256);
                return null;
            }
            const bytes = new Uint8Array(await resp.arrayBuffer());
            return (await persistBinaryCasBlob(bytes, sha256)) ? bytes : null;
        }
        catch (err) {
            console.warn('[Worker CAS] Collab CAS blob fetch error:', sha256, err);
            return null;
        }
    }
    const fetchCollabCasBlob = hydrateCollabSampleBlob;
    function saveIdbSnapshot(key, snapshotJson) {
        const record = { key, data: snapshotJson, timestamp_ms: Date.now() };
        return runIdbStoreWrite(STORE_NAME, 'IndexedDB snapshot save error:', (s) => { s.put(record); });
    }
    function saveIdbNamedBlob(rawKey, bytes) {
        const owned = bytes.slice();
        const record = { key: idbNamedBlobKey(rawKey), data: decodeUtf8Safe(owned), bytes: owned, timestamp_ms: Date.now() };
        return runIdbStoreWrite(STORE_NAME, 'IndexedDB named blob save error:', (s) => { s.put(record); });
    }
    async function loadIdbNamedBlob(rawKey) {
        const rec = await runIdbStoreGet(STORE_NAME, idbNamedBlobKey(rawKey), 'IndexedDB named blob load error:');
        if (!rec)
            return null;
        const bin = toBinaryUint8Array(rec.bytes);
        return bin.byteLength > 0 ? bin : (typeof rec.data === 'string' && rec.data.length > 0 ? encodeUtf8Safe(rec.data) : null);
    }
    async function loadIdbSnapshot(key) {
        const rec = await runIdbStoreGet(STORE_NAME, key, 'IndexedDB snapshot load error:');
        return rec ? rec.data : null;
    }
    async function flushPendingWasmArtifacts(projectId, outcomeResp) {
        if (!wasmInstance)
            return;
        if (typeof wasmInstance.tona_studio_wasm_take_pending_cas_hashes_json === 'function' && typeof wasmInstance.tona_studio_wasm_read_cas_blob_bytes === 'function') {
            try {
                const hashes = JSON.parse(wasmInstance.tona_studio_wasm_take_pending_cas_hashes_json());
                const r = (outcomeResp && typeof outcomeResp === 'object' ? outcomeResp : null);
                const inner = (r?.response && typeof r.response === 'object' ? r.response : r);
                const ss = (inner?.studio_state && typeof inner.studio_state === 'object' ? inner.studio_state : null);
                const refs = (ss?.metadata?.sample_cas_refs ?? null);
                for (const rawSha of Array.isArray(hashes) ? hashes : []) {
                    const sha = typeof rawSha === 'string' ? rawSha.trim().toLowerCase() : '';
                    if (!isValidSha256Hex(sha))
                        continue;
                    const copy = toBinaryUint8Array(wasmInstance.tona_studio_wasm_read_cas_blob_bytes(sha)).slice();
                    if (copy.byteLength === 0)
                        continue;
                    await persistBinaryCasBlob(copy, sha);
                    if (isActiveCollabSession(projectId) && refs && !uploadedCollabBlobKeys.has(`${projectId}::${sha}`)) {
                        const path = Object.entries(refs).find(([, v]) => typeof v === 'string' && v.trim().toLowerCase() === sha)?.[0];
                        if (path)
                            await uploadCollabSampleBlob(path, copy, projectId);
                    }
                }
            }
            catch (err) {
                console.warn('[Worker CAS] flushPendingCasBlobs error:', err);
            }
        }
        if (typeof wasmInstance.tona_studio_wasm_take_pending_cas_deletes_json === 'function') {
            try {
                const evicted = JSON.parse(wasmInstance.tona_studio_wasm_take_pending_cas_deletes_json());
                for (const rawSha of Array.isArray(evicted) ? evicted : []) {
                    const sha = typeof rawSha === 'string' ? rawSha.trim().toLowerCase() : '';
                    if (isValidSha256Hex(sha))
                        await evictDurableBinaryCasBlob(sha);
                }
            }
            catch (err) {
                console.warn('[Worker CAS] flushPendingCasDeletes error:', err);
            }
        }
        if (typeof wasmInstance.tona_studio_wasm_take_pending_named_blob_ops_json === 'function' && typeof wasmInstance.tona_studio_wasm_read_persisted_blob_bytes === 'function') {
            try {
                const ops = JSON.parse(wasmInstance.tona_studio_wasm_take_pending_named_blob_ops_json());
                if (Array.isArray(ops) && ops.length > 0) {
                    let indexChanged = false;
                    for (const item of ops) {
                        const key = typeof item?.key === 'string' ? item.key.trim() : '';
                        if (!key)
                            continue;
                        if (item.op === 'delete') {
                            await deleteIdbSnapshot(idbNamedBlobKey(key));
                            if (knownNamedBlobKeys.delete(key))
                                indexChanged = true;
                        }
                        else if (item.op === 'put') {
                            await saveIdbNamedBlob(key, toBinaryUint8Array(wasmInstance.tona_studio_wasm_read_persisted_blob_bytes(key)));
                            if (key !== GLOBAL_USER_PRESETS_KEY && key !== GLOBAL_USER_SONG_PRESETS_KEY && !knownNamedBlobKeys.has(key)) {
                                knownNamedBlobKeys.add(key);
                                indexChanged = true;
                            }
                        }
                    }
                    if (indexChanged)
                        await saveIdbSnapshot(NAMED_BLOB_INDEX_KEY, JSON.stringify(Array.from(knownNamedBlobKeys)));
                }
            }
            catch (err) {
                console.warn('[StudioWorker] flushPendingNamedBlobs error:', err);
            }
        }
    }
    async function hydrateNamedBlobsForProject(projectId, includeGlobal) {
        if (!wasmInstance || typeof wasmInstance.tona_studio_wasm_hydrate_persisted_blob_bytes !== 'function')
            return;
        if (includeGlobal) {
            const rawIdx = await loadIdbSnapshot(NAMED_BLOB_INDEX_KEY);
            if (rawIdx) {
                try {
                    const arr = JSON.parse(rawIdx);
                    if (Array.isArray(arr)) {
                        for (const k of arr) {
                            if (typeof k === 'string' && k.trim())
                                knownNamedBlobKeys.add(k.trim());
                        }
                    }
                }
                catch (err) {
                    console.debug('[StudioWorker] Named blob index parse skipped:', err);
                }
            }
            const presetBytes = await loadIdbNamedBlob(GLOBAL_USER_PRESETS_KEY);
            if (presetBytes && presetBytes.byteLength > 0)
                wasmInstance.tona_studio_wasm_hydrate_persisted_blob_bytes(GLOBAL_USER_PRESETS_KEY, presetBytes);
            const songPresetBytes = await loadIdbNamedBlob(GLOBAL_USER_SONG_PRESETS_KEY);
            if (songPresetBytes && songPresetBytes.byteLength > 0)
                wasmInstance.tona_studio_wasm_hydrate_persisted_blob_bytes(GLOBAL_USER_SONG_PRESETS_KEY, songPresetBytes);
        }
        const prefix = `${projectId}/`, candidateKeys = new Set([`${prefix}jj_repo.json`, `${prefix}preferences.json`]);
        for (const k of knownNamedBlobKeys) {
            if (k.startsWith(prefix))
                candidateKeys.add(k);
        }
        for (const key of candidateKeys) {
            const blobBytes = await loadIdbNamedBlob(key);
            if (blobBytes && blobBytes.byteLength > 0)
                wasmInstance.tona_studio_wasm_hydrate_persisted_blob_bytes(key, blobBytes);
        }
    }
    async function acquireOpfsSyncHandle(projectId) {
        try {
            const dir = await getOpfsSubdir(OPFS_PROJECTS_DIR_NAME, true, true);
            if (!dir)
                return null;
            const fileHandle = await dir.getFileHandle(`project_${projectId}.snap`, { create: true });
            if (typeof fileHandle.createSyncAccessHandle === 'function')
                return await fileHandle.createSyncAccessHandle();
        }
        catch (err) {
            console.warn('OPFS storage initialization failed:', err);
        }
        return null;
    }
    function handleBroadcastMessage(data) {
        if (!data || typeof data !== 'object')
            return;
        const candidate = data;
        if (candidate.type === 'state_delta' && candidate.envelope !== undefined)
            workerScope.postMessage({ type: 'remote_state_delta', envelope: candidate.envelope });
    }
    function broadcastDelta(envelope) {
        if (!broadcastChannel)
            return;
        try {
            broadcastChannel.postMessage({ type: 'state_delta', envelope });
        }
        catch (err) {
            console.warn('BroadcastChannel postMessage error:', err);
        }
    }
    function initProjectCoordination(projectId) {
        currentProjectId = projectId;
        if (broadcastChannel) {
            broadcastChannel.close();
            broadcastChannel = null;
        }
        if (typeof BroadcastChannel !== 'undefined') {
            broadcastChannel = new BroadcastChannel(`tona_project_${projectId}`);
            broadcastChannel.onmessage = (event) => handleBroadcastMessage(event.data);
        }
        const navLocks = typeof navigator !== 'undefined' && 'locks' in navigator ? (navigator.locks ?? null) : null;
        if (navLocks && typeof navLocks.request === 'function') {
            if (webLockRelease) {
                webLockRelease();
                webLockRelease = null;
            }
            navLocks.request(`tona_project_${projectId}`, { mode: 'exclusive' }, () => new Promise((resolve) => {
                webLockRelease = resolve;
                workerScope.postMessage({ type: 'leader_status', isLeader: true, projectId: currentProjectId });
            })).catch((err) => console.warn('Web Lock request failed:', err));
        }
        else {
            workerScope.postMessage({ type: 'leader_status', isLeader: true, projectId: currentProjectId });
        }
    }
    function stopTelemetryTicker() { if (telemetryTimer !== null) {
        clearInterval(telemetryTimer);
        telemetryTimer = null;
    } }
    function startTelemetryTicker() {
        if (telemetryTimer !== null || hasAttachedAudioWorkletPort || audioWorkletTelemetryActive)
            return;
        telemetryTimer = setInterval(() => {
            if (!wasmInstance || hasAttachedAudioWorkletPort || audioWorkletTelemetryActive) {
                if (hasAttachedAudioWorkletPort || audioWorkletTelemetryActive)
                    stopTelemetryTicker();
                return;
            }
            try {
                const jsonStr = typeof wasmInstance.tona_studio_wasm_tick_telemetry_json === 'function'
                    ? wasmInstance.tona_studio_wasm_tick_telemetry_json() : decodeUtf8Safe(wasmInstance.tona_studio_wasm_tick_telemetry());
                workerScope.postMessage({ type: 'telemetry', envelope: JSON.parse(jsonStr) });
            }
            catch (err) {
                console.warn('Telemetry ticker dispatch error:', err);
            }
        }, TELEMETRY_INTERVAL_MS);
    }
    async function matchCachedWasmResponse(resolvedUrl) {
        if (typeof caches === 'undefined')
            return undefined;
        try {
            const matched = await caches.match(resolvedUrl, { ignoreSearch: true, ignoreVary: true });
            if (matched && matched.ok)
                return matched;
        }
        catch (err) {
            console.debug('[StudioWorker] CacheStorage match skipped:', err);
        }
        return undefined;
    }
    async function compileOrBufferWasmResponse(resp) {
        const ct = resp.headers?.get?.('content-type')?.toLowerCase() ?? '';
        if (typeof WebAssembly !== 'undefined' && typeof WebAssembly.compileStreaming === 'function' && ct.includes('application/wasm')) {
            const cloned = typeof resp.clone === 'function' ? resp.clone() : null;
            try {
                return await WebAssembly.compileStreaming(resp);
            }
            catch (err) {
                console.debug('[StudioWorker] WebAssembly.compileStreaming fell back to arrayBuffer:', err);
                return (cloned ?? resp).arrayBuffer();
            }
        }
        return resp.arrayBuffer();
    }
    async function fetchWasmModuleOrBytes(resolvedUrl) {
        if (typeof navigator !== 'undefined' && navigator.onLine === false) {
            const cached = await matchCachedWasmResponse(resolvedUrl);
            if (cached)
                return compileOrBufferWasmResponse(cached);
        }
        try {
            const resp = await fetch(resolvedUrl, { cache: 'no-cache' });
            if (resp.ok)
                return await compileOrBufferWasmResponse(resp);
            throw new Error(`HTTP ${resp.status} fetching ${resolvedUrl}`);
        }
        catch (primaryErr) {
            if ((typeof navigator === 'undefined' || navigator.onLine !== false) && typeof setTimeout === 'function') {
                await new Promise((resolve) => setTimeout(resolve, 50));
                try {
                    const retryResp = await fetch(resolvedUrl, { cache: 'no-cache' });
                    if (retryResp.ok)
                        return await compileOrBufferWasmResponse(retryResp);
                }
                catch (retryErr) {
                    console.debug('[StudioWorker] Retry no-cache WASM fetch failed, falling back:', retryErr);
                }
            }
            const fallbackResp = (await matchCachedWasmResponse(resolvedUrl)) ?? (await fetch(resolvedUrl));
            if (!fallbackResp.ok)
                throw primaryErr;
            return compileOrBufferWasmResponse(fallbackResp);
        }
    }
    async function loadWasmModule(resolvedUrl) {
        try {
            if (typeof workerScope.wasm_bindgen === 'undefined' && typeof wasm_bindgen === 'undefined' && typeof workerScope.importScripts === 'function') {
                workerScope.importScripts('pkg/tona_studio_wasm.js');
            }
            if (typeof workerScope.TonaVocalModels === 'undefined' && typeof workerScope.importScripts === 'function') {
                try {
                    workerScope.importScripts('vocal_models.js');
                }
                catch (vmErr) {
                    console.debug('[StudioWorker] vocal_models.js lazy load notice:', vmErr);
                }
            }
            const resolvedBindgen = workerScope.wasm_bindgen ?? (typeof wasm_bindgen !== 'undefined' ? wasm_bindgen : undefined);
            if (typeof resolvedBindgen === 'function') {
                const modArg = typeof fetch === 'function' || typeof caches !== 'undefined' ? await fetchWasmModuleOrBytes(resolvedUrl) : resolvedUrl;
                await resolvedBindgen({ module_or_path: modArg });
                wasmInstance = resolvedBindgen;
            }
            else if (typeof workerScope.tona_studio_wasm_init === 'function') {
                wasmInstance = workerScope;
            }
        }
        catch (err) {
            console.warn('WASM module fetch or instantiate error:', err);
            workerScope.postMessage({ type: 'wasm_error', error: String(err), stack: err instanceof Error ? err.stack : undefined });
            if (typeof workerScope.tona_studio_wasm_init === 'function')
                wasmInstance = workerScope;
        }
    }
    function normalizeSessionProjectId(raw) {
        const candidate = (raw ?? workerScope.location?.hash ?? '').trim(), hashIdx = candidate.indexOf('#');
        let clean = hashIdx >= 0 ? candidate.slice(hashIdx + 1) : candidate;
        if (clean.startsWith('s='))
            clean = clean.slice(2);
        const ampIdx = clean.indexOf('&');
        if (ampIdx >= 0)
            clean = clean.slice(0, ampIdx);
        let sanitized = '';
        for (let i = 0; i < clean.length; i++) {
            const ch = clean.charCodeAt(i);
            if ((ch >= 0x30 && ch <= 0x39) || (ch >= 0x41 && ch <= 0x5a) || (ch >= 0x61 && ch <= 0x7a) || ch === 0x5f || ch === 0x2d)
                sanitized += clean[i];
        }
        return sanitized.length > 0 ? sanitized : DEFAULT_PROJECT_ID;
    }
    function idbScopedKey(projectId) { return `project:${projectId}`; }
    function idbSamplesManifestKey(projectId) { return `${projectId}/samples_manifest`; }
    function assembleWorkerTakeChunks(takeKey, expectedProjectId, expectedEpoch, tailLeft, tailRight, trimFrames) {
        const acc = pendingTakeChunks.get(takeKey);
        pendingTakeChunks.delete(takeKey);
        if (cancelledTakeKeys.delete(takeKey))
            return null;
        if (acc && (acc.projectId !== expectedProjectId || acc.epoch !== expectedEpoch))
            return null;
        if (!acc && rejectOrphanedStopAfterSwitch) {
            rejectOrphanedStopAfterSwitch = false;
            return null;
        }
        const total = (acc ? acc.totalFrames : 0) + tailLeft.length;
        if (total === 0)
            return { pcmLeft: new Float32Array(0), pcmRight: new Float32Array(0) };
        const fullL = new Float32Array(total), fullR = new Float32Array(total);
        let cursor = 0;
        if (acc) {
            for (let i = 0; i < acc.left.length; i++) {
                const cl = acc.left[i], cr = acc.right[i];
                fullL.set(cl, cursor);
                fullR.set(cr.length === cl.length ? cr : cl, cursor);
                cursor += cl.length;
            }
        }
        if (tailLeft.length > 0) {
            fullL.set(tailLeft, cursor);
            fullR.set(tailRight.length === tailLeft.length ? tailRight : tailLeft, cursor);
        }
        const trim = total > 1 ? Math.max(0, Math.min(trimFrames, total - 1)) : 0;
        return trim > 0 ? { pcmLeft: fullL.slice(trim), pcmRight: fullR.slice(trim) } : { pcmLeft: fullL, pcmRight: fullR };
    }
    function hydrateSampleBytesIntoWasm(logicalPath, wavBytes, projectId) {
        if (!wasmInstance || wavBytes.byteLength === 0)
            return false;
        try {
            if (typeof wasmInstance.tona_studio_wasm_load_custom_sample_wav_bytes === 'function') {
                return JSON.parse(wasmInstance.tona_studio_wasm_load_custom_sample_wav_bytes(logicalPath, wavBytes, projectId, false)).status !== 'error';
            }
            if (typeof wasmInstance.tona_studio_wasm_execute_bridge_command_json === 'function') {
                const cmdJson = JSON.stringify({ cmd: 'load_custom_sample_wav', sample_name: logicalPath, byte_len: wavBytes.byteLength });
                return JSON.parse(wasmInstance.tona_studio_wasm_execute_bridge_command_json(cmdJson, projectId)).status !== 'error';
            }
        }
        catch (err) {
            console.warn('[Worker CAS] hydrateSampleBytesIntoWasm failed:', logicalPath, err);
        }
        return false;
    }
    async function handleTakeRecordingStopped(rec, msgProjectId, arrivalEpoch) {
        if (!wasmInstance || msgProjectId !== currentProjectId || arrivalEpoch !== projectTakeEpoch)
            return;
        if (typeof rec.projectId === 'string' && rec.projectId.trim() && normalizeSessionProjectId(rec.projectId) !== msgProjectId)
            return;
        const hasJsonCommit = typeof wasmInstance.tona_studio_wasm_register_recorded_take_pcm_json === 'function';
        const hasBoolCommit = typeof wasmInstance.tona_studio_wasm_register_recorded_take_pcm === 'function';
        if (!hasJsonCommit && !hasBoolCommit)
            return;
        const trackId = String(rec.trackId || ''), takeName = String(rec.takeName || trackId || 'recorded_take');
        const tailL = rec.pcmLeft instanceof Float32Array ? rec.pcmLeft : new Float32Array(0), tailR = rec.pcmRight instanceof Float32Array ? rec.pcmRight : new Float32Array(0);
        const trim = rec.latencyCompApplied ? 0 : Math.max(0, Math.round(Number(rec.latencyCompFrames || 0)));
        const assembled = assembleWorkerTakeChunks(takeName, msgProjectId, arrivalEpoch, tailL, tailR, trim);
        if (!assembled || assembled.pcmLeft.length === 0)
            return;
        const sr = typeof rec.sampleRate === 'number' && rec.sampleRate > 0 ? rec.sampleRate : 48000;
        const explicitBeat = typeof rec.startBeat === 'number' && Number.isFinite(rec.startBeat) && rec.startBeat >= 0.0 ? rec.startBeat : -1.0;
        let commitDto = null, stored = false;
        if (hasJsonCommit && wasmInstance.tona_studio_wasm_register_recorded_take_pcm_json) {
            commitDto = JSON.parse(wasmInstance.tona_studio_wasm_register_recorded_take_pcm_json(trackId, takeName, assembled.pcmLeft, assembled.pcmRight, sr, explicitBeat));
            stored = Boolean(commitDto.ok);
        }
        else if (wasmInstance.tona_studio_wasm_register_recorded_take_pcm) {
            stored = wasmInstance.tona_studio_wasm_register_recorded_take_pcm(trackId, takeName, assembled.pcmLeft, assembled.pcmRight, sr);
        }
        if (!stored)
            return;
        const stateJson = commitDto?.state_json ?? (typeof wasmInstance.tona_studio_wasm_get_state_json === 'function' ? wasmInstance.tona_studio_wasm_get_state_json() : '');
        const samplesJson = commitDto?.samples_manifest_json ?? (typeof wasmInstance.tona_studio_wasm_save_samples_manifest_json === 'function' ? wasmInstance.tona_studio_wasm_save_samples_manifest_json() : '');
        let envelope = commitDto?.envelope, docUpdated = commitDto?.document_updated, resolvedCode = commitDto?.code ?? '', resolvedRev = commitDto?.revision ?? 1;
        if (!envelope && stateJson) {
            try {
                const st = JSON.parse(stateJson);
                resolvedCode = String(st.code_text ?? st.code ?? st.source ?? '');
                resolvedRev = typeof st.revision === 'number' && Number.isFinite(st.revision) ? st.revision : 1;
                envelope = { state_delta: { rev: resolvedRev, last_applied_client_seq: null, changed_slices: [{ workspace: { slice_version: resolvedRev, active_file: String(st.active_file ?? 'main.tona'), code_text: resolvedCode } }] } };
                docUpdated = { status: 'document_updated', code: resolvedCode, source: resolvedCode, revision: resolvedRev };
            }
            catch (err) {
                console.debug('[Worker] Fallback take state_delta build note:', err);
            }
        }
        const resolvedTakePath = commitDto?.take_path || takeName;
        if (envelope) {
            workerScope.postMessage({
                type: 'server_envelope', status: 'document_updated', takePath: resolvedTakePath, trackId: commitDto?.track_id || trackId,
                sha256: commitDto?.sha256, code: resolvedCode, revision: resolvedRev, autoPunchCycle: rec.autoPunchCycle, autoContinue: Boolean(rec.autoContinue),
                envelope, documentUpdated: docUpdated,
            });
            broadcastDelta(envelope);
        }
        if (typeof wasmInstance.tona_studio_wasm_save_snapshot === 'function')
            wasmInstance.tona_studio_wasm_save_snapshot();
        const persistOps = [];
        if (stateJson)
            persistOps.push(saveIdbSnapshot(idbScopedKey(msgProjectId), stateJson));
        if (samplesJson)
            persistOps.push(saveIdbSnapshot(idbSamplesManifestKey(msgProjectId), samplesJson));
        persistOps.push(flushPendingWasmArtifacts(msgProjectId));
        let wavBytes = commitDto?.sha256 && typeof wasmInstance.tona_studio_wasm_read_cas_blob_bytes === 'function'
            ? toBinaryUint8Array(wasmInstance.tona_studio_wasm_read_cas_blob_bytes(commitDto.sha256)).slice() : new Uint8Array(0);
        if (wavBytes.byteLength === 0)
            wavBytes = encodePcmToWav16Bytes(assembled.pcmLeft, assembled.pcmRight, sr);
        if (wavBytes.byteLength > 0)
            persistOps.push(uploadCollabSampleBlob(resolvedTakePath, wavBytes, msgProjectId));
        await Promise.all(persistOps);
    }
    function attachStudioAudioPort(audioPort) {
        if (!wasmInstance || typeof wasmInstance.tona_studio_wasm_set_audio_port !== 'function')
            return;
        hasAttachedAudioWorkletPort = true;
        audioWorkletTelemetryActive = false;
        stopTelemetryTicker();
        wasmInstance.tona_studio_wasm_set_audio_port(audioPort);
        audioPort.onmessage = (ev) => {
            if (!wasmInstance)
                return;
            const raw = ev.data;
            if (typeof raw === 'string') {
                audioWorkletTelemetryActive = true;
                stopTelemetryTicker();
                if (typeof wasmInstance.tona_studio_wasm_ingest_audio_telemetry === 'function')
                    wasmInstance.tona_studio_wasm_ingest_audio_telemetry(raw);
                return;
            }
            if (raw === null || typeof raw !== 'object')
                return;
            const rec = raw;
            if (rec.type === 'compile_worklet_script') {
                handleCompileWorkletScriptRequest(audioPort, rec);
                return;
            }
            if (rec.type === 'take_recording_chunk' && rec.pcmLeft instanceof Float32Array) {
                if (typeof rec.projectId === 'string' && rec.projectId.trim() && normalizeSessionProjectId(rec.projectId) !== currentProjectId)
                    return;
                const takeKey = String(rec.takeName || rec.trackId || 'recorded_take');
                if (cancelledTakeKeys.has(takeKey))
                    return;
                rejectOrphanedStopAfterSwitch = false;
                const frames = Math.min(rec.pcmLeft.length, Math.max(0, Number(rec.frames ?? rec.pcmLeft.length)));
                if (frames > 0) {
                    const existing = pendingTakeChunks.get(takeKey);
                    const acc = existing && existing.projectId === currentProjectId && existing.epoch === projectTakeEpoch
                        ? existing : { left: [], right: [], totalFrames: 0, projectId: currentProjectId, epoch: projectTakeEpoch };
                    acc.left.push(rec.pcmLeft.slice(0, frames));
                    const rSrc = rec.pcmRight instanceof Float32Array && rec.pcmRight.length >= frames ? rec.pcmRight : rec.pcmLeft;
                    acc.right.push(rSrc.slice(0, frames));
                    acc.totalFrames += frames;
                    pendingTakeChunks.set(takeKey, acc);
                }
                return;
            }
            if (rec.type === 'take_recording_stopped') {
                const arrivalProjectId = currentProjectId, arrivalEpoch = projectTakeEpoch;
                const takeKey = String(rec.takeName || rec.trackId || 'recorded_take');
                if (cancelledTakeKeys.delete(takeKey)) {
                    pendingTakeChunks.delete(takeKey);
                    rejectOrphanedStopAfterSwitch = false;
                    return;
                }
                if (activeQueueDepth === 0) {
                    activeQueueDepth += 1;
                    messageQueue = handleTakeRecordingStopped(rec, arrivalProjectId, arrivalEpoch)
                        .catch((err) => console.warn('[StudioWorker] Take stop commit error:', err))
                        .finally(() => { activeQueueDepth -= 1; });
                }
                else {
                    void enqueueWorkerTask(() => handleTakeRecordingStopped(rec, arrivalProjectId, arrivalEpoch));
                }
                return;
            }
            if (typeof rec.type === 'string' && rec.type !== 'telemetry')
                return;
            audioWorkletTelemetryActive = true;
            stopTelemetryTicker();
            if (rec.telemetryF32 instanceof Float32Array && rec.telemetryF32.length >= BINARY_TELEMETRY_F32_LEN) {
                const isPlaying = Boolean(rec.isPlaying ?? true);
                if (typeof wasmInstance.tona_studio_wasm_ingest_audio_telemetry_f32 === 'function') {
                    wasmInstance.tona_studio_wasm_ingest_audio_telemetry_f32(rec.telemetryF32, isPlaying);
                }
                else if (typeof wasmInstance.tona_studio_wasm_ingest_audio_telemetry === 'function') {
                    wasmInstance.tona_studio_wasm_ingest_audio_telemetry(formatStudioFallbackTelemetryJson(rec.telemetryF32, isPlaying));
                }
                return;
            }
            if (typeof wasmInstance.tona_studio_wasm_ingest_audio_telemetry !== 'function')
                return;
            const telemetryStr = typeof rec.telemetryJson === 'string' && rec.telemetryJson.length > 0 ? rec.telemetryJson
                : typeof rec.telemetry === 'string' && rec.telemetry.length > 0 ? rec.telemetry : null;
            const payload = telemetryStr ?? (rec.telemetry !== null && typeof rec.telemetry === 'object' ? JSON.stringify(rec.telemetry) : JSON.stringify(rec));
            wasmInstance.tona_studio_wasm_ingest_audio_telemetry(payload);
        };
        if (typeof audioPort.start === 'function')
            audioPort.start();
    }
    async function restoreSamplesManifestForProject(projectId) {
        if (!wasmInstance)
            return;
        const samplesData = await loadIdbSnapshot(idbSamplesManifestKey(projectId));
        if (!samplesData)
            return;
        const hasBinaryLoader = typeof wasmInstance.tona_studio_wasm_load_custom_sample_wav_bytes === 'function';
        let parsed = null, migratedLegacy = false;
        try {
            parsed = JSON.parse(samplesData);
        }
        catch (err) {
            console.warn('[Worker CAS] Failed parsing samples_manifest JSON:', err);
        }
        if (parsed && Array.isArray(parsed.samples)) {
            const blobCache = new Map(), unhydrated = [];
            for (const entry of parsed.samples) {
                const name = typeof entry.name === 'string' ? entry.name.trim() : '';
                if (!name)
                    continue;
                if (typeof entry.sha256 === 'string' && isValidSha256Hex(entry.sha256)) {
                    const normSha = entry.sha256.toLowerCase();
                    const blob = blobCache.has(normSha) ? (blobCache.get(normSha) ?? null) : await fetchCollabCasBlob(normSha, projectId);
                    blobCache.set(normSha, blob);
                    if (!(blob && blob.byteLength > 0 && hasBinaryLoader && hydrateSampleBytesIntoWasm(name, blob, projectId)))
                        unhydrated.push(entry);
                }
                else if ((typeof entry.wav_hex === 'string' && entry.wav_hex.length > 0) || (Array.isArray(entry.wav_bytes) && entry.wav_bytes.length > 0)) {
                    const legacyBytes = typeof entry.wav_hex === 'string' && entry.wav_hex.length > 0 ? hexToUint8Bytes(entry.wav_hex) : Uint8Array.from(entry.wav_bytes ?? []);
                    if (legacyBytes && legacyBytes.byteLength > 0) {
                        await persistBinaryCasBlob(legacyBytes);
                        migratedLegacy = true;
                        if (!(hasBinaryLoader && hydrateSampleBytesIntoWasm(name, legacyBytes, projectId)))
                            unhydrated.push(entry);
                    }
                }
                else
                    unhydrated.push(entry);
            }
            if (unhydrated.length > 0 && typeof wasmInstance.tona_studio_wasm_load_samples_manifest_json === 'function') {
                wasmInstance.tona_studio_wasm_load_samples_manifest_json(unhydrated.length === parsed.samples.length ? samplesData : JSON.stringify({ ...parsed, samples: unhydrated }));
            }
        }
        else if (typeof wasmInstance.tona_studio_wasm_load_samples_manifest_json === 'function') {
            migratedLegacy = wasmInstance.tona_studio_wasm_load_samples_manifest_json(samplesData);
        }
        if (migratedLegacy)
            void persistSamplesManifestIfNonEmpty(projectId, false);
    }
    async function initializeWorker(initMsg) {
        captureCollabAuthToken(initMsg, false);
        const projId = normalizeSessionProjectId(initMsg.projectId), resolvedUrl = initMsg.wasmUrl ?? 'pkg/tona_studio_wasm_bg.wasm';
        const rawLocHash = workerScope.location?.hash ?? '';
        if (hasExplicitCollabHash(initMsg.projectId) || (hasExplicitCollabHash(rawLocHash) && normalizeSessionProjectId(rawLocHash) === projId)) {
            markCollabSessionActive(projId);
        }
        hasAttachedAudioWorkletPort = false;
        audioWorkletTelemetryActive = false;
        webGpuComputeEnabled = false;
        initProjectCoordination(projId);
        const [, opfsHandle] = await Promise.all([openIndexedDb(), acquireOpfsSyncHandle(projId), loadWasmModule(resolvedUrl)]);
        if (wasmInstance) {
            if (typeof wasmInstance.tona_studio_wasm_init_for_project === 'function')
                wasmInstance.tona_studio_wasm_init_for_project(projId);
            else if (typeof wasmInstance.tona_studio_wasm_init === 'function')
                wasmInstance.tona_studio_wasm_init();
            if (typeof wasmInstance.tona_studio_wasm_set_binary_export_slots_enabled === 'function') {
                wasmInstance.tona_studio_wasm_set_binary_export_slots_enabled(true);
            }
        }
        if (initMsg.audioPort)
            attachStudioAudioPort(initMsg.audioPort);
        let idbData = await loadIdbSnapshot(idbScopedKey(currentProjectId));
        if (!idbData && currentProjectId === DEFAULT_PROJECT_ID)
            idbData = await loadIdbSnapshot(DEFAULT_PROJECT_ID);
        await attachOpfsAndPickNewerState(opfsHandle, idbData, currentProjectId);
        const catalogJson = await loadIdbSnapshot('__tona_projects_catalog__');
        if (catalogJson && wasmInstance && typeof wasmInstance.tona_studio_wasm_hydrate_project_catalog_json === 'function')
            wasmInstance.tona_studio_wasm_hydrate_project_catalog_json(catalogJson);
        await hydrateNamedBlobsForProject(currentProjectId, true);
        await restoreSamplesManifestForProject(currentProjectId);
        workerScope.postMessage({ type: 'wasm_ready', projectId: currentProjectId, hasWasm: Boolean(wasmInstance), hasEnvelopeHandler: Boolean(wasmInstance && typeof wasmInstance.tona_studio_wasm_handle_envelope === 'function') });
    }
    function parseTypedWorkerMsg(rawData, expectedType) {
        let obj = rawData;
        if (typeof rawData === 'string') {
            try {
                obj = JSON.parse(rawData);
            }
            catch (err) {
                console.debug(`[StudioWorker] JSON parse skipped (${expectedType}):`, err);
                return null;
            }
        }
        return obj && typeof obj === 'object' && obj.type === expectedType ? obj : null;
    }
    function extractInitMessage(rawData) { return parseTypedWorkerMsg(rawData, 'init'); }
    function extractAudioPortMessage(rawData) {
        if (!rawData || typeof rawData !== 'object')
            return null;
        const rec = rawData;
        if (rec.type !== 'set_audio_port' && rec.type !== 'attach_audio_port')
            return null;
        const candidate = (rec.audioPort ?? rec.port);
        return candidate && typeof candidate.postMessage === 'function' ? candidate : null;
    }
    function extractSwitchProjectId(rawData) {
        const rec = parseTypedWorkerMsg(rawData, 'switch_project') ?? parseTypedWorkerMsg(rawData, 'open_project');
        if (!rec)
            return null;
        const candidate = rec.projectId ?? rec.project_id ?? rec.path;
        return typeof candidate === 'string' && candidate.trim() ? normalizeSessionProjectId(candidate) : null;
    }
    function extractCollabCasFields(msgRec) {
        const logicalPath = String(msgRec.logicalPath ?? msgRec.sampleName ?? msgRec.name ?? '').trim();
        const sessionId = typeof msgRec.sessionId === 'string' && msgRec.sessionId.trim() ? normalizeSessionProjectId(msgRec.sessionId) : currentProjectId;
        const apiBaseUrl = typeof msgRec.apiBaseUrl === 'string' ? msgRec.apiBaseUrl : undefined;
        return { logicalPath, sessionId, apiBaseUrl };
    }
    async function processWorkerMessage(event) {
        const rawData = event.data;
        if (rawData === null || rawData === undefined)
            return;
        const activeReqId = rawData && typeof rawData === 'object' ? rawData.requestId : undefined;
        let responsePosted = false;
        const postBridgeError = (message) => {
            if (responsePosted || activeReqId === undefined)
                return;
            responsePosted = true;
            workerScope.postMessage({ type: 'bridge_response', requestId: activeReqId, response: { status: 'error', message } });
        };
        try {
            const initMsg = extractInitMessage(rawData);
            if (initMsg) {
                initPromise = initializeWorker(initMsg);
                await initPromise;
                return;
            }
            if (initPromise)
                await initPromise;
            const attachedPort = extractAudioPortMessage(rawData);
            if (attachedPort) {
                attachStudioAudioPort(attachedPort);
                return;
            }
            const switchedProject = extractSwitchProjectId(rawData);
            if (switchedProject && switchedProject !== currentProjectId) {
                const rawSw = parseTypedWorkerMsg(rawData, 'switch_project') ?? parseTypedWorkerMsg(rawData, 'open_project');
                const rawCand = rawSw?.projectId ?? rawSw?.project_id ?? rawSw?.path;
                const preserveCurrent = rawSw?.preserveCurrentSource === true;
                if (typeof rawCand === 'string' && hasExplicitCollabHash(rawCand))
                    markCollabSessionActive(switchedProject);
                discardInFlightProjectTakes();
                await flushActiveProjectToIdb(currentProjectId);
                initProjectCoordination(switchedProject);
                if (preserveCurrent) {
                    const currentStateJson = wasmInstance && typeof wasmInstance.tona_studio_wasm_get_state_json === 'function'
                        ? wasmInstance.tona_studio_wasm_get_state_json()
                        : null;
                    if (currentStateJson && wasmInstance && typeof wasmInstance.tona_studio_wasm_hydrate_project_snapshot_json === 'function') {
                        wasmInstance.tona_studio_wasm_hydrate_project_snapshot_json(switchedProject, currentStateJson);
                    }
                    await rebindOpfsHandleAfterCommandSwitch(switchedProject, false);
                    await flushActiveProjectToIdb(switchedProject);
                }
                else {
                    const [opfsHandle, idbData] = await Promise.all([acquireOpfsSyncHandle(switchedProject), loadIdbSnapshot(idbScopedKey(switchedProject))]);
                    await attachOpfsAndPickNewerState(opfsHandle, idbData, switchedProject);
                }
                await hydrateNamedBlobsForProject(switchedProject, false);
                await restoreSamplesManifestForProject(switchedProject);
                return;
            }
            let allowNewerOpfsOverride = false;
            let pendingBinaryCall = null;
            if (rawData && typeof rawData === 'object') {
                const msgRec = rawData;
                if (msgRec.type === 'get_webgpu_compute_status' || msgRec.type === 'enable_webgpu_compute') {
                    const response = await handleWebGpuComputeCommand(msgRec.type === 'enable_webgpu_compute' ? 'enable' : 'status');
                    responsePosted = true;
                    workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response });
                    return;
                }
                if (msgRec.type === 'set_collab_auth') {
                    captureCollabAuthToken(msgRec, true);
                    if (collabAuthToken.length > 0) {
                        const rawSid = typeof msgRec.sessionId === 'string' ? msgRec.sessionId : (typeof msgRec.session_id === 'string' ? msgRec.session_id : '');
                        if (rawSid.trim())
                            markCollabSessionActive(rawSid);
                    }
                    if (msgRec.requestId !== undefined) {
                        responsePosted = true;
                        workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: { status: 'ok', authenticated: collabAuthToken.length > 0 } });
                    }
                    return;
                }
                const resolvedAuth = captureCollabAuthToken(msgRec, false);
                if (msgRec.type === 'create_project' || msgRec.type === 'new_project')
                    discardInFlightProjectTakes();
                if (msgRec.type === 'upload_collab_sample_cas' || msgRec.type === 'upload_collab_sample_blob') {
                    const { logicalPath, sessionId, apiBaseUrl } = extractCollabCasFields(msgRec);
                    const explicitUploadSid = typeof msgRec.sessionId === 'string' && msgRec.sessionId.trim().length > 0;
                    if (explicitUploadSid)
                        markCollabSessionActive(sessionId);
                    const canForceUpload = explicitUploadSid || isActiveCollabSession(sessionId);
                    const wavBytes = toBinaryUint8Array(msgRec.wavBytes ?? msgRec.wav_bytes ?? msgRec.flac_bytes ?? msgRec.byte_data ?? msgRec.bytes);
                    if (logicalPath && wavBytes.byteLength > 0) {
                        const sha256 = await uploadCollabSampleBlob(logicalPath, wavBytes, sessionId, apiBaseUrl, resolvedAuth, msgRec.requestId, canForceUpload);
                        if (sha256) {
                            hydrateSampleBytesIntoWasm(logicalPath, wavBytes, sessionId);
                            if (!canForceUpload || !isCollabSessionId(sessionId) || typeof fetch !== 'function' || uploadedCollabBlobKeys.has(`${sessionId}::${sha256}`)) {
                                workerScope.postMessage({ type: 'collab_sample_cas_uploaded', requestId: msgRec.requestId, logicalPath, sha256, byteLen: wavBytes.byteLength, projectId: sessionId });
                            }
                        }
                    }
                    return;
                }
                if (msgRec.type === 'sync_collab_sample_cas' || msgRec.type === 'hydrate_collab_sample_blob') {
                    const { logicalPath, sessionId, apiBaseUrl } = extractCollabCasFields(msgRec);
                    const sha256 = String(msgRec.sha256 ?? msgRec.sha256Hex ?? '').trim().toLowerCase();
                    if (isValidSha256Hex(sha256)) {
                        const bytes = await hydrateCollabSampleBlob(sha256, sessionId, apiBaseUrl, resolvedAuth);
                        if (bytes && bytes.byteLength > 0) {
                            const hydrated = logicalPath ? hydrateSampleBytesIntoWasm(logicalPath, bytes, sessionId) : false;
                            if (hydrated || !wasmInstance)
                                workerScope.postMessage({ type: 'collab_sample_cas_hydrated', requestId: msgRec.requestId, logicalPath, sha256, byteLen: bytes.byteLength, hydrated, projectId: sessionId });
                            else
                                workerScope.postMessage({ type: 'collab_sample_cas_error', event: 'collab_sample_cas_error', requestId: msgRec.requestId, logicalPath, sha256, status: 422, error: `Failed to hydrate CAS blob ${sha256}` });
                        }
                        else {
                            workerScope.postMessage({ type: 'collab_sample_cas_error', event: 'collab_sample_cas_error', requestId: msgRec.requestId, logicalPath, sha256, status: 404, error: `Failed to fetch or verify CAS blob ${sha256}` });
                        }
                    }
                    return;
                }
                if (msgRec.type === 'bridge_command' && msgRec.request && typeof msgRec.request === 'object') {
                    const reqObj = msgRec.request, cmd = typeof reqObj.cmd === 'string' ? reqObj.cmd : '';
                    if (cmd === 'get_webgpu_compute_status' || cmd === 'enable_webgpu_compute') {
                        const response = await handleWebGpuComputeCommand(cmd === 'enable_webgpu_compute' ? 'enable' : 'status');
                        responsePosted = true;
                        workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response });
                        return;
                    }
                    if (cmd === 'set_collab_auth') {
                        captureCollabAuthToken(reqObj, true);
                        if (collabAuthToken.length > 0) {
                            const rawSid = typeof reqObj.session_id === 'string' ? reqObj.session_id : (typeof reqObj.sessionId === 'string' ? reqObj.sessionId : '');
                            if (rawSid.trim())
                                markCollabSessionActive(rawSid);
                        }
                        responsePosted = true;
                        workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: { status: 'ok', authenticated: collabAuthToken.length > 0 } });
                        return;
                    }
                    const vocalBridge = workerScope.TonaVocalModels;
                    if (wasmInstance && vocalBridge && (cmd === 'get_vocal_model_specs' || cmd === 'get_vocal_model_statuses' || cmd === 'get_required_capabilities' || cmd === 'pull_vocal_model' || cmd === 'restore_cached_vocal_model' || cmd === 'clear_vocal_model' || cmd === 'audit_bundle_lock')) {
                        if (cmd === 'get_vocal_model_specs') {
                            responsePosted = true;
                            workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: { status: 'ok', specs: vocalBridge.getVocalModelSpecs(wasmInstance) } });
                            return;
                        }
                        if (cmd === 'get_vocal_model_statuses') {
                            responsePosted = true;
                            workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: { status: 'ok', models: vocalBridge.getVocalModelStatuses(wasmInstance) } });
                            return;
                        }
                        if (cmd === 'get_required_capabilities') {
                            const srcCode = typeof reqObj.code === 'string' ? reqObj.code : (typeof reqObj.source === 'string' ? reqObj.source : '');
                            responsePosted = true;
                            workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: { status: 'ok', capabilities: vocalBridge.getRequiredCapabilities(wasmInstance, srcCode) } });
                            return;
                        }
                        if (cmd === 'clear_vocal_model') {
                            vocalBridge.clearTechSingerSvs(wasmInstance);
                            responsePosted = true;
                            workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: { status: 'ok', models: vocalBridge.getVocalModelStatuses(wasmInstance) } });
                            return;
                        }
                        if (cmd === 'audit_bundle_lock') {
                            const rawBundle = toBinaryUint8Array(reqObj.bundle_bytes ?? reqObj.byte_data ?? reqObj.bytes);
                            responsePosted = true;
                            workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: { status: 'ok', audit: vocalBridge.auditBundleLock(wasmInstance, rawBundle) } });
                            return;
                        }
                        const rawKind = typeof reqObj.kind === 'string' ? reqObj.kind : (typeof reqObj.model === 'string' ? reqObj.model : '');
                        if (rawKind !== 'pocket_tts' && rawKind !== 'techsinger_svs') {
                            postBridgeError(`Unknown vocal model kind '${rawKind}'`);
                            return;
                        }
                        const opfsStore = await vocalBridge.createOpfsVocalModelStore();
                        const onProgress = (progress) => {
                            workerScope.postMessage({ type: 'vocal_model_progress', requestId: msgRec.requestId, progress });
                        };
                        const lockedFiles = reqObj.locked_files && typeof reqObj.locked_files === 'object' ? reqObj.locked_files : undefined;
                        const modelStatus = cmd === 'restore_cached_vocal_model'
                            ? await vocalBridge.restoreCachedVocalModel(wasmInstance, opfsStore, rawKind, { lockedFiles, onProgress })
                            : await vocalBridge.pullAndRegisterVocalModel(wasmInstance, opfsStore, rawKind, {
                                repoOverride: typeof reqObj.repo === 'string' ? reqObj.repo : undefined,
                                revisionOverride: typeof reqObj.revision === 'string' ? reqObj.revision : undefined,
                                lockedFiles,
                                authToken: typeof reqObj.hf_token === 'string' ? reqObj.hf_token : undefined,
                                onProgress,
                            });
                        responsePosted = true;
                        workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: { status: 'ok', model_status: modelStatus } });
                        return;
                    }
                    if (cmd === 'start_recording' || cmd === 'record' || cmd === 'toggle_record') {
                        cancelledTakeKeys.clear();
                        rejectOrphanedStopAfterSwitch = false;
                    }
                    const rawSampleName = typeof reqObj.sample_name === 'string' ? reqObj.sample_name : (typeof reqObj.sample_path === 'string' ? reqObj.sample_path : (typeof reqObj.track_id === 'string' ? reqObj.track_id : ''));
                    if (cmd === 'load_custom_sample_wav' && rawSampleName.trim()) {
                        const msgProjectId = currentProjectId, rawWav = toBinaryUint8Array(reqObj.wav_bytes ?? reqObj.flac_bytes ?? reqObj.wavBytes ?? reqObj.byte_data ?? reqObj.bytes);
                        const hasExplicitCollabSid = typeof reqObj.session_id === 'string' && isCollabSessionId(normalizeSessionProjectId(reqObj.session_id));
                        const collabSid = hasExplicitCollabSid ? markCollabSessionActive(reqObj.session_id) : (isActiveCollabSession(msgProjectId) ? msgProjectId : '');
                        const apiBase = typeof reqObj.api_base_url === 'string' ? reqObj.api_base_url : undefined;
                        if (wasmInstance && typeof wasmInstance.tona_studio_wasm_load_custom_sample_wav_bytes === 'function') {
                            const parsedResp = JSON.parse(wasmInstance.tona_studio_wasm_load_custom_sample_wav_bytes(rawSampleName, rawWav, msgProjectId, true));
                            if (parsedResp.status !== 'error') {
                                await persistSamplesManifestIfNonEmpty(msgProjectId, false);
                                await flushPendingWasmArtifacts(msgProjectId);
                            }
                            responsePosted = true;
                            workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: parsedResp });
                            if (parsedResp.status !== 'error' && rawWav.byteLength > 0) {
                                if (collabSid)
                                    await uploadCollabSampleBlob(rawSampleName, rawWav, collabSid, apiBase, resolvedAuth, msgRec.requestId, hasExplicitCollabSid);
                                else
                                    await persistBinaryCasBlob(rawWav);
                            }
                            return;
                        }
                        if (rawWav.byteLength > 0) {
                            if (collabSid)
                                void uploadCollabSampleBlob(rawSampleName, rawWav, collabSid, apiBase, resolvedAuth, msgRec.requestId, hasExplicitCollabSid);
                            else
                                void persistBinaryCasBlob(rawWav);
                        }
                    }
                    const evRec = reqObj.event && typeof reqObj.event === 'object' ? reqObj.event : null;
                    if (cmd === 'dispatch_studio_event' && evRec && wasmInstance && typeof wasmInstance.tona_studio_wasm_register_sample_cas_bytes === 'function') {
                        const rawCas = evRec.byte_data ?? evRec.wav_bytes ?? evRec.wavBytes ?? evRec.flac_bytes ?? evRec.bytes;
                        if (evRec.event_kind === 'register_sample_cas_asset' && isBinaryBufferView(rawCas) && typeof evRec.logical_path === 'string') {
                            const casBytes = toBinaryUint8Array(rawCas), msgProjectId = currentProjectId;
                            if (casBytes.byteLength > 0) {
                                const rawSha = typeof evRec.sha256_hex === 'string' && isValidSha256Hex(evRec.sha256_hex) ? evRec.sha256_hex : await computeSha256Hex(casBytes);
                                const parsedResp = JSON.parse(wasmInstance.tona_studio_wasm_register_sample_cas_bytes(evRec.logical_path, rawSha, casBytes, msgProjectId));
                                await persistSamplesManifestIfNonEmpty(msgProjectId, false);
                                await flushPendingWasmArtifacts(msgProjectId);
                                responsePosted = true;
                                workerScope.postMessage({ type: 'bridge_response', requestId: msgRec.requestId, response: parsedResp });
                                return;
                            }
                        }
                    }
                    const isBundleImport = cmd === 'import_project_bundle' || cmd === 'import_seekable_tona_bundle_v3' || cmd === 'import_tona_bundle' || cmd === 'import_tona_bundle_v3' || cmd === 'import_seekable_vibe_bundle_v3' || cmd === 'import_vibe_bundle' || cmd === 'import_vibe_bundle_v3';
                    const isNewMidiImport = (cmd === 'import_midi_bytes' || cmd === 'import_midi' || cmd === 'import_midi_smf') && Boolean(reqObj.open_as_new_project ?? evRec?.open_as_new_project);
                    if (cmd === 'switch_project' || cmd === 'open_saved_project' || cmd === 'open_project' || cmd === 'create_project' || cmd === 'new_project' || cmd === 'save_project_as' || isBundleImport || isNewMidiImport) {
                        discardInFlightProjectTakes();
                        await flushActiveProjectToIdb(currentProjectId);
                    }
                    if (cmd === 'switch_project' || cmd === 'open_saved_project' || cmd === 'open_project' || cmd === 'delete_project') {
                        discardInFlightProjectTakes();
                        allowNewerOpfsOverride = true;
                    }
                    if ((cmd === 'switch_project' || cmd === 'open_saved_project' || cmd === 'open_project') && wasmInstance && typeof wasmInstance.tona_studio_wasm_hydrate_project_snapshot_json === 'function') {
                        const rawTarget = typeof reqObj.target_id === 'string' ? reqObj.target_id : (typeof reqObj.project_id === 'string' ? reqObj.project_id : '');
                        if (rawTarget.trim()) {
                            const normTarget = normalizeSessionProjectId(rawTarget), snap = await loadIdbSnapshot(idbScopedKey(normTarget));
                            if (snap)
                                wasmInstance.tona_studio_wasm_hydrate_project_snapshot_json(normTarget, snap);
                        }
                    }
                    const binaryBridge = extractBinaryBridgePayload(reqObj, msgRec.requestId);
                    if (binaryBridge)
                        pendingBinaryCall = { cmd, bytes: binaryBridge.bytes, metaJson: binaryBridge.metaJson, requestId: msgRec.requestId };
                }
                else if (OUTBOUND_BINARY_BYTE_KEYS.some((k) => isBinaryBufferView(msgRec[k]))) {
                    const binMsg = extractBinaryBridgePayload(msgRec, msgRec.requestId);
                    if (binMsg)
                        pendingBinaryCall = { cmd: typeof msgRec.cmd === 'string' ? msgRec.cmd : String(msgRec.type ?? ''), bytes: binMsg.bytes, metaJson: binMsg.metaJson, requestId: msgRec.requestId };
                }
            }
            const hasBinaryImport = Boolean(wasmInstance && typeof wasmInstance.tona_studio_wasm_import_binary_payload === 'function');
            const hasJsDispatch = Boolean(wasmInstance && typeof wasmInstance.tona_studio_wasm_dispatch_js_event === 'function');
            if (pendingBinaryCall && !hasBinaryImport && !hasJsDispatch) {
                postBridgeError(`Binary import entrypoint unavailable for ${pendingBinaryCall.cmd}`);
                return;
            }
            if (!wasmInstance || (!hasBinaryImport && !hasJsDispatch)) {
                postBridgeError('Studio WASM runtime is not initialized');
                return;
            }
            const msgProjectId = currentProjectId, binaryImportFn = wasmInstance.tona_studio_wasm_import_binary_payload;
            const outcomeJson = pendingBinaryCall && typeof binaryImportFn === 'function' ? binaryImportFn(pendingBinaryCall.cmd, pendingBinaryCall.bytes, pendingBinaryCall.metaJson, msgProjectId) : wasmInstance.tona_studio_wasm_dispatch_js_event(normalizeInboundWorkerPayloadForWasmJson(rawData), msgProjectId);
            const outcome = JSON.parse(outcomeJson);
            if (outcome.response)
                hydrateBinaryExportSlots(outcome.response);
            if (outcome.telemetryAction === 'start')
                startTelemetryTicker();
            else if (outcome.telemetryAction === 'stop')
                stopTelemetryTicker();
            if (outcome.broadcastEnvelope)
                broadcastDelta(outcome.broadcastEnvelope);
            let switchedViaOutcome = false;
            if (outcome.response) {
                switchedViaOutcome = await syncProjectSwitchFromOutcomeResponse(outcome.response, Boolean(outcome.persistedSamplesJson), allowNewerOpfsOverride);
            }
            const targetPid = switchedViaOutcome ? currentProjectId : msgProjectId;
            if (outcome.shouldPersist && outcome.persistedStateJson && !switchedViaOutcome) {
                await saveIdbSnapshot(idbScopedKey(targetPid), outcome.persistedStateJson);
            }
            else if (outcome.shouldPersist && outcome.persistedStateJson && switchedViaOutcome) {
                const latestJson = typeof wasmInstance.tona_studio_wasm_get_state_json === 'function' ? wasmInstance.tona_studio_wasm_get_state_json() : outcome.persistedStateJson;
                const latestRev = extractSnapshotRevision(latestJson), outcomeRev = extractSnapshotRevision(outcome.persistedStateJson);
                await saveIdbSnapshot(idbScopedKey(targetPid), latestJson && latestRev > outcomeRev ? latestJson : outcome.persistedStateJson);
            }
            if (outcome.persistedSamplesJson)
                await saveIdbSnapshot(idbSamplesManifestKey(targetPid), outcome.persistedSamplesJson);
            await flushPendingWasmArtifacts(targetPid, outcome.response);
            if (outcome.response) {
                const packed = packResponseWithTransferables(outcome.response);
                responsePosted = true;
                if (packed.transfer.length > 0)
                    workerScope.postMessage(packed.message, packed.transfer);
                else
                    workerScope.postMessage(packed.message);
            }
        }
        catch (err) {
            console.warn('Worker message dispatch error:', err);
            postBridgeError(`Worker dispatch error: ${err instanceof Error ? err.message : String(err)}`);
        }
    }
    workerScope.onmessage = (event) => enqueueWorkerTask(() => processWorkerMessage(event));
})();
