"use strict";
// Standards-compliant, zero-RT-allocation WebAssembly custom audio DSP plug-in host (`M40.6`).
// Compiled from TypeScript (`src/worker/wasm_plugin_host.ts`) via `tsc -p tsconfig.worker.json` into `tona/web/wasm_plugin_host.js`.
//
// Plug-in ABI contract (`vibe.wasm.dsp.v1`):
//   Required exports:
//     - `memory: WebAssembly.Memory` (at least 1 linear-memory page)
//     - `process(inLPtr: i32, inRPtr: i32, outLPtr: i32, outRPtr: i32, frames: i32) -> void | i32`
//   Optional exports:
//     - `init(sampleRate: f32) -> void`
//     - `reset() -> void`
//     - `set_param(index: i32, value: f32) -> void`
//     - `get_param_count() -> i32`
//     - `alloc(byteLength: i32) -> i32` (when omitted, the host grows `memory` by 1 page at load
//       time and reserves 16-byte-aligned `[inL, inR, outL, outR]` f32 scratch buffers there so
//       real-time `processBlock()` performs 0 allocations per 128-frame AudioWorklet quantum).
(() => {
    const WASM_MAGIC_0 = 0x00;
    const WASM_MAGIC_1 = 0x61;
    const WASM_MAGIC_2 = 0x73;
    const WASM_MAGIC_3 = 0x6d;
    const WASM_VERSION_1 = 0x01;
    const WASM_PAGE_BYTES = 65536;
    const BYTES_PER_F32 = 4;
    const SCRATCH_ALIGNMENT_BYTES = 16;
    const DEFAULT_MAX_BLOCK_FRAMES = 128;
    const MAX_ALLOWED_BLOCK_FRAMES = 4096;
    const MAX_PLUGIN_BINARY_BYTES = 16 * 1024 * 1024;
    const DEFAULT_SAMPLE_RATE = 48000;
    const MAX_ABS_SAFE_SAMPLE = 64.0;
    function alignUp(offset, alignment) {
        const rem = offset % alignment;
        return rem === 0 ? offset : offset + (alignment - rem);
    }
    function toByteView(source) {
        if (source instanceof Uint8Array) {
            return source;
        }
        if (source instanceof ArrayBuffer) {
            return new Uint8Array(source);
        }
        if (ArrayBuffer.isView(source)) {
            return new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
        }
        return null;
    }
    function validateWasmBinaryHeader(bytes) {
        if (bytes.byteLength < 8) {
            return `WebAssembly module too small (${bytes.byteLength} bytes; expected >= 8 bytes)`;
        }
        if (bytes.byteLength > MAX_PLUGIN_BINARY_BYTES) {
            return `WebAssembly module exceeds ${MAX_PLUGIN_BINARY_BYTES}-byte safety cap`;
        }
        if (bytes[0] !== WASM_MAGIC_0 ||
            bytes[1] !== WASM_MAGIC_1 ||
            bytes[2] !== WASM_MAGIC_2 ||
            bytes[3] !== WASM_MAGIC_3) {
            return 'Invalid WebAssembly magic header (expected \\0asm)';
        }
        if (bytes[4] !== WASM_VERSION_1 ||
            bytes[5] !== 0x00 ||
            bytes[6] !== 0x00 ||
            bytes[7] !== 0x00) {
            return `Unsupported WebAssembly binary version (${bytes[4]}.${bytes[5]}.${bytes[6]}.${bytes[7]})`;
        }
        return null;
    }
    function copyDryStereo(inL, inR, outL, outR, frames) {
        for (let i = 0; i < frames; i += 1) {
            const sampleL = inL[i];
            const sampleR = inR[i];
            outL[i] = Number.isFinite(sampleL) ? sampleL : 0.0;
            outR[i] = Number.isFinite(sampleR) ? sampleR : 0.0;
        }
    }
    /**
     * Single instantiated `WebAssembly.Instance` DSP plug-in with pre-allocated linear-memory
     * scratch views so `processQuantum()` performs zero heap allocations per AudioWorklet block.
     */
    class WasmDspPluginSlot {
        constructor(meta, memory, processFn, resetFn, setParamFn) {
            this.meta = meta;
            this.memory = memory;
            this.processFn = processFn;
            this.resetFn = resetFn;
            this.setParamFn = setParamFn;
            this.cachedBuffer = memory.buffer;
            this.inLView = new Float32Array(this.cachedBuffer, meta.inLPtr, meta.maxBlockFrames);
            this.inRView = new Float32Array(this.cachedBuffer, meta.inRPtr, meta.maxBlockFrames);
            this.outLView = new Float32Array(this.cachedBuffer, meta.outLPtr, meta.maxBlockFrames);
            this.outRView = new Float32Array(this.cachedBuffer, meta.outRPtr, meta.maxBlockFrames);
        }
        refreshViewsIfMemoryDetached() {
            const liveBuf = this.memory.buffer;
            if (liveBuf === this.cachedBuffer) {
                return;
            }
            this.cachedBuffer = liveBuf;
            this.inLView = new Float32Array(liveBuf, this.meta.inLPtr, this.meta.maxBlockFrames);
            this.inRView = new Float32Array(liveBuf, this.meta.inRPtr, this.meta.maxBlockFrames);
            this.outLView = new Float32Array(liveBuf, this.meta.outLPtr, this.meta.maxBlockFrames);
            this.outRView = new Float32Array(liveBuf, this.meta.outRPtr, this.meta.maxBlockFrames);
        }
        setParam(index, value) {
            if (this.meta.faulted ||
                this.setParamFn === null ||
                !Number.isInteger(index) ||
                index < 0 ||
                !Number.isFinite(value)) {
                return false;
            }
            try {
                this.setParamFn(index, value);
                return true;
            }
            catch (err) {
                this.recordFault(err);
                return false;
            }
        }
        reset() {
            if (this.meta.faulted) {
                return false;
            }
            if (this.resetFn === null) {
                return true;
            }
            try {
                this.resetFn();
                return true;
            }
            catch (err) {
                this.recordFault(err);
                return false;
            }
        }
        setBypassed(bypassed) {
            this.meta.bypassed = Boolean(bypassed);
        }
        recordFault(err) {
            this.meta.faulted = true;
            this.meta.bypassed = true;
            this.meta.lastFaultMessage = err instanceof Error ? err.message : String(err);
        }
        /**
         * Processes up to `maxBlockFrames` stereo PCM samples with zero heap/TypedArray allocations.
         * Supports both distinct `(in, out)` buffers and in-place `(inL === outL)` processing.
         */
        processQuantum(inL, inR, outL, outR, requestedFrames) {
            const maxAvail = Math.min(inL.length, inR.length, outL.length, outR.length);
            const totalFrames = Math.max(0, Math.min(requestedFrames | 0, maxAvail));
            if (totalFrames === 0) {
                return true;
            }
            if (this.meta.bypassed || this.meta.faulted) {
                if (inL !== outL || inR !== outR) {
                    copyDryStereo(inL, inR, outL, outR, totalFrames);
                }
                return !this.meta.faulted;
            }
            const chunkCap = this.meta.maxBlockFrames;
            let offset = 0;
            try {
                while (offset < totalFrames) {
                    const chunk = Math.min(chunkCap, totalFrames - offset);
                    this.refreshViewsIfMemoryDetached();
                    const scratchInL = this.inLView;
                    const scratchInR = this.inRView;
                    const scratchOutL = this.outLView;
                    const scratchOutR = this.outRView;
                    for (let i = 0; i < chunk; i += 1) {
                        const sL = inL[offset + i];
                        const sR = inR[offset + i];
                        scratchInL[i] = Number.isFinite(sL) ? sL : 0.0;
                        scratchInR[i] = Number.isFinite(sR) ? sR : 0.0;
                        scratchOutL[i] = 0.0;
                        scratchOutR[i] = 0.0;
                    }
                    this.processFn(this.meta.inLPtr, this.meta.inRPtr, this.meta.outLPtr, this.meta.outRPtr, chunk);
                    this.refreshViewsIfMemoryDetached();
                    const postOutL = this.outLView;
                    const postOutR = this.outRView;
                    for (let i = 0; i < chunk; i += 1) {
                        const rawL = postOutL[i];
                        const rawR = postOutR[i];
                        outL[offset + i] =
                            Number.isFinite(rawL)
                                ? Math.max(-MAX_ABS_SAFE_SAMPLE, Math.min(MAX_ABS_SAFE_SAMPLE, rawL))
                                : 0.0;
                        outR[offset + i] =
                            Number.isFinite(rawR)
                                ? Math.max(-MAX_ABS_SAFE_SAMPLE, Math.min(MAX_ABS_SAFE_SAMPLE, rawR))
                                : 0.0;
                    }
                    offset += chunk;
                }
                return true;
            }
            catch (err) {
                this.recordFault(err);
                copyDryStereo(inL, inR, outL, outR, totalFrames);
                return false;
            }
        }
    }
    function allocateScratchRegion(memory, allocFn, maxBlockFrames) {
        const channelBytes = alignUp(maxBlockFrames * BYTES_PER_F32, SCRATCH_ALIGNMENT_BYTES);
        const totalBytes = channelBytes * 4 + SCRATCH_ALIGNMENT_BYTES;
        if (allocFn !== null) {
            const rawPtr = allocFn(totalBytes);
            if (!Number.isInteger(rawPtr) || rawPtr < 0) {
                return {
                    ok: false,
                    usesPluginAllocator: true,
                    inLPtr: 0,
                    inRPtr: 0,
                    outLPtr: 0,
                    outRPtr: 0,
                    error: `Plug-in alloc(${totalBytes}) returned invalid pointer ${rawPtr}`,
                };
            }
            const aligned = alignUp(rawPtr, SCRATCH_ALIGNMENT_BYTES);
            const endByte = aligned + channelBytes * 4;
            if (!Number.isSafeInteger(aligned) ||
                !Number.isSafeInteger(endByte) ||
                endByte > memory.buffer.byteLength) {
                return {
                    ok: false,
                    usesPluginAllocator: true,
                    inLPtr: 0,
                    inRPtr: 0,
                    outLPtr: 0,
                    outRPtr: 0,
                    error: `Plug-in alloc(${totalBytes}) exceeded linear memory (${endByte} > ${memory.buffer.byteLength})`,
                };
            }
            return {
                ok: true,
                usesPluginAllocator: true,
                inLPtr: aligned,
                inRPtr: aligned + channelBytes,
                outLPtr: aligned + channelBytes * 2,
                outRPtr: aligned + channelBytes * 3,
            };
        }
        // Plug-in does not export `alloc`: grow linear memory once at load time to carve out a
        // dedicated, non-overlapping, 16-byte-aligned scratch region above all plug-in static data.
        const baseOffset = alignUp(memory.buffer.byteLength, SCRATCH_ALIGNMENT_BYTES);
        const neededPages = Math.max(1, Math.ceil((channelBytes * 4 + SCRATCH_ALIGNMENT_BYTES) / WASM_PAGE_BYTES));
        try {
            memory.grow(neededPages);
        }
        catch (growErr) {
            console.debug('[TonaWasmDspPluginHost] memory.grow skipped; falling back to top-of-page scratch region:', growErr);
            // Fixed-maximum page module: place scratch at the top of existing memory if >= 50% remains free.
            const memLen = memory.buffer.byteLength;
            const needed = channelBytes * 4;
            if (memLen < needed * 2) {
                return {
                    ok: false,
                    usesPluginAllocator: false,
                    inLPtr: 0,
                    inRPtr: 0,
                    outLPtr: 0,
                    outRPtr: 0,
                    error: 'Fixed-size WebAssembly memory cannot grow for AudioWorklet scratch buffers; export alloc(bytes) or allow memory growth',
                };
            }
            const unalignedBase = memLen - needed;
            const fallbackBase = unalignedBase - (unalignedBase % SCRATCH_ALIGNMENT_BYTES);
            return {
                ok: true,
                usesPluginAllocator: false,
                inLPtr: fallbackBase,
                inRPtr: fallbackBase + channelBytes,
                outLPtr: fallbackBase + channelBytes * 2,
                outRPtr: fallbackBase + channelBytes * 3,
            };
        }
        return {
            ok: true,
            usesPluginAllocator: false,
            inLPtr: baseOffset,
            inRPtr: baseOffset + channelBytes,
            outLPtr: baseOffset + channelBytes * 2,
            outRPtr: baseOffset + channelBytes * 3,
        };
    }
    /**
     * Zero-RT-allocation host managing custom `WebAssembly.Instance` stereo DSP plug-ins inside
     * a browser `AudioWorkletProcessor` (or Node/Vitest harness).
     */
    class TonaWasmDspPluginHost {
        recomputeActiveCount() {
            let active = 0;
            for (let i = 0; i < this.slots.length; i += 1) {
                const meta = this.slots[i].meta;
                if (!meta.bypassed && !meta.faulted) {
                    active += 1;
                }
            }
            this._activeCount = active;
        }
        constructor(defaultSampleRate = DEFAULT_SAMPLE_RATE, defaultMaxBlockFrames = DEFAULT_MAX_BLOCK_FRAMES) {
            this.slots = [];
            this.slotById = new Map();
            this._activeCount = 0;
            this.defaultSampleRate =
                Number.isFinite(defaultSampleRate) && defaultSampleRate >= 8000
                    ? defaultSampleRate
                    : DEFAULT_SAMPLE_RATE;
            this.defaultMaxBlockFrames =
                Number.isInteger(defaultMaxBlockFrames) &&
                    defaultMaxBlockFrames >= 1 &&
                    defaultMaxBlockFrames <= MAX_ALLOWED_BLOCK_FRAMES
                    ? defaultMaxBlockFrames
                    : DEFAULT_MAX_BLOCK_FRAMES;
        }
        /**
         * Synchronously validates, compiles, instantiates, initializes, and pre-allocates scratch
         * buffers for a custom `.wasm` audio plug-in (safe to run from `port.onmessage` in AudioWorklet).
         */
        loadPluginFromBytes(wasmSource, options) {
            const id = typeof options.id === 'string' ? options.id.trim() : '';
            if (!id) {
                return { ok: false, error: 'Plug-in id must be a non-empty string' };
            }
            const bytes = toByteView(wasmSource);
            if (bytes === null) {
                return { ok: false, error: 'Plug-in binary must be an ArrayBuffer or Uint8Array' };
            }
            const headerError = validateWasmBinaryHeader(bytes);
            if (headerError !== null) {
                return { ok: false, error: headerError };
            }
            const maxBlockFrames = options.maxBlockFrames ?? this.defaultMaxBlockFrames;
            if (!Number.isInteger(maxBlockFrames) ||
                maxBlockFrames < 1 ||
                maxBlockFrames > MAX_ALLOWED_BLOCK_FRAMES) {
                return {
                    ok: false,
                    error: `maxBlockFrames (${maxBlockFrames}) must be an integer in 1..=${MAX_ALLOWED_BLOCK_FRAMES}`,
                };
            }
            const sampleRate = options.sampleRate ?? this.defaultSampleRate;
            if (!Number.isFinite(sampleRate) || sampleRate < 8000 || sampleRate > 384000) {
                return {
                    ok: false,
                    error: `sampleRate (${sampleRate}) must be within 8000..=384000 Hz`,
                };
            }
            let compiled;
            try {
                const ownedCopy = new Uint8Array(bytes.byteLength);
                ownedCopy.set(bytes);
                compiled = new WebAssembly.Module(ownedCopy);
            }
            catch (err) {
                return {
                    ok: false,
                    error: `WebAssembly compilation failed: ${err instanceof Error ? err.message : String(err)}`,
                };
            }
            const requiredImports = WebAssembly.Module.imports(compiled);
            if (requiredImports.length > 0) {
                const first = requiredImports[0];
                return {
                    ok: false,
                    error: `Sandboxed audio plug-in must be self-contained (unexpected import ${first.module}.${first.name})`,
                };
            }
            let instance;
            try {
                instance = new WebAssembly.Instance(compiled, {});
            }
            catch (err) {
                return {
                    ok: false,
                    error: `WebAssembly instantiation failed: ${err instanceof Error ? err.message : String(err)}`,
                };
            }
            return this.registerInstance(instance, {
                id,
                name: options.name ?? id,
                sampleRate,
                maxBlockFrames,
            });
        }
        /**
         * Registers an already-instantiated `WebAssembly.Instance`, verifying its export contract
         * and pre-allocating stereo linear-memory scratch buffers ahead of real-time playback.
         */
        registerInstance(instance, options) {
            const exportsObj = instance.exports;
            const memCandidate = exportsObj.memory;
            if (!(memCandidate instanceof WebAssembly.Memory)) {
                return {
                    ok: false,
                    error: 'Plug-in must export linear `memory` (WebAssembly.Memory)',
                };
            }
            if (memCandidate.buffer.byteLength < WASM_PAGE_BYTES) {
                return {
                    ok: false,
                    error: 'Plug-in exported `memory` must have at least 1 page (64 KiB)',
                };
            }
            const procCandidate = exportsObj.process;
            if (typeof procCandidate !== 'function') {
                return {
                    ok: false,
                    error: 'Plug-in must export function `process(in_l_ptr, in_r_ptr, out_l_ptr, out_r_ptr, frames)`',
                };
            }
            if (procCandidate.length !== 5) {
                return {
                    ok: false,
                    error: `Plug-in \`process\` must accept 5 arguments (in_l, in_r, out_l, out_r, frames), got ${procCandidate.length}`,
                };
            }
            const initCandidate = exportsObj.init;
            if (initCandidate !== undefined && typeof initCandidate !== 'function') {
                return { ok: false, error: 'Optional export `init` must be a function' };
            }
            const resetCandidate = exportsObj.reset;
            if (resetCandidate !== undefined && typeof resetCandidate !== 'function') {
                return { ok: false, error: 'Optional export `reset` must be a function' };
            }
            const setParamCandidate = exportsObj.set_param;
            if (setParamCandidate !== undefined && typeof setParamCandidate !== 'function') {
                return { ok: false, error: 'Optional export `set_param` must be a function' };
            }
            const getParamCountCandidate = exportsObj.get_param_count;
            if (getParamCountCandidate !== undefined && typeof getParamCountCandidate !== 'function') {
                return { ok: false, error: 'Optional export `get_param_count` must be a function' };
            }
            const allocCandidate = exportsObj.alloc;
            if (allocCandidate !== undefined && typeof allocCandidate !== 'function') {
                return { ok: false, error: 'Optional export `alloc` must be a function' };
            }
            const initFn = typeof initCandidate === 'function' ? initCandidate : null;
            const resetFn = typeof resetCandidate === 'function' ? resetCandidate : null;
            const setParamFn = typeof setParamCandidate === 'function' ? setParamCandidate : null;
            const getParamCountFn = typeof getParamCountCandidate === 'function'
                ? getParamCountCandidate
                : null;
            const allocFn = typeof allocCandidate === 'function' ? allocCandidate : null;
            let paramCount = 0;
            let scratch;
            try {
                if (initFn !== null) {
                    initFn(options.sampleRate);
                }
                if (getParamCountFn !== null) {
                    const rawCount = getParamCountFn();
                    paramCount = Number.isInteger(rawCount) && rawCount > 0 ? Math.min(rawCount, 256) : 0;
                }
                scratch = allocateScratchRegion(memCandidate, allocFn, options.maxBlockFrames);
            }
            catch (err) {
                return {
                    ok: false,
                    error: `Plug-in initialization trapped: ${err instanceof Error ? err.message : String(err)}`,
                };
            }
            if (!scratch.ok) {
                return { ok: false, error: scratch.error ?? 'Scratch allocation failed' };
            }
            const meta = {
                id: options.id,
                name: options.name.trim() || options.id,
                sampleRate: options.sampleRate,
                maxBlockFrames: options.maxBlockFrames,
                paramCount,
                hasInit: initFn !== null,
                hasReset: resetFn !== null,
                hasSetParam: setParamFn !== null,
                usesPluginAllocator: scratch.usesPluginAllocator,
                inLPtr: scratch.inLPtr,
                inRPtr: scratch.inRPtr,
                outLPtr: scratch.outLPtr,
                outRPtr: scratch.outRPtr,
                bypassed: false,
                faulted: false,
                lastFaultMessage: null,
            };
            const slot = new WasmDspPluginSlot(meta, memCandidate, procCandidate, resetFn, setParamFn);
            this.unloadPlugin(options.id);
            this.slots.push(slot);
            this.slotById.set(options.id, slot);
            this.recomputeActiveCount();
            return { ok: true, plugin: meta };
        }
        unloadPlugin(id) {
            const existing = this.slotById.get(id);
            if (existing === undefined) {
                return false;
            }
            this.slotById.delete(id);
            const idx = this.slots.indexOf(existing);
            if (idx >= 0) {
                this.slots.splice(idx, 1);
            }
            this.recomputeActiveCount();
            return true;
        }
        clear() {
            this.slots.length = 0;
            this.slotById.clear();
            this._activeCount = 0;
        }
        setParam(id, index, value) {
            const slot = this.slotById.get(id);
            if (slot === undefined) {
                return false;
            }
            const ok = slot.setParam(index, value);
            if (!ok && slot.meta.faulted) {
                this.recomputeActiveCount();
            }
            return ok;
        }
        setBypassed(id, bypassed) {
            const slot = this.slotById.get(id);
            if (slot === undefined) {
                return false;
            }
            slot.setBypassed(bypassed);
            this.recomputeActiveCount();
            return true;
        }
        resetPlugin(id) {
            const slot = this.slotById.get(id);
            if (slot === undefined) {
                return false;
            }
            const ok = slot.reset();
            if (!ok && slot.meta.faulted) {
                this.recomputeActiveCount();
            }
            return ok;
        }
        getPlugin(id) {
            return this.slotById.get(id)?.meta;
        }
        listPlugins() {
            return this.slots.map((slot) => ({ ...slot.meta }));
        }
        get count() {
            return this.slots.length;
        }
        get activeCount() {
            return this._activeCount;
        }
        /**
         * Real-time zero-allocation single-plugin stereo processor (`AudioWorkletProcessor.process`).
         */
        processPlugin(id, inL, inR, outL, outR, frames) {
            const slot = this.slotById.get(id);
            if (slot === undefined) {
                if (inL !== outL || inR !== outR) {
                    const safeFrames = Math.max(0, Math.min(frames | 0, inL.length, inR.length, outL.length, outR.length));
                    copyDryStereo(inL, inR, outL, outR, safeFrames);
                }
                return false;
            }
            const ok = slot.processQuantum(inL, inR, outL, outR, frames);
            if (!ok && slot.meta.faulted) {
                this.recomputeActiveCount();
            }
            return ok;
        }
        /**
         * Real-time zero-allocation insert-chain stereo processor running all loaded plug-ins in series.
         */
        processChain(inL, inR, outL, outR, frames) {
            const count = this.slots.length;
            const safeFrames = Math.max(0, Math.min(frames | 0, inL.length, inR.length, outL.length, outR.length));
            if (safeFrames === 0) {
                return;
            }
            if (count === 0 || this._activeCount === 0) {
                if (inL !== outL || inR !== outR) {
                    copyDryStereo(inL, inR, outL, outR, safeFrames);
                }
                return;
            }
            let sawFault = false;
            if (!this.slots[0].processQuantum(inL, inR, outL, outR, safeFrames)) {
                sawFault = sawFault || this.slots[0].meta.faulted;
            }
            for (let i = 1; i < count; i += 1) {
                if (!this.slots[i].processQuantum(outL, outR, outL, outR, safeFrames)) {
                    sawFault = sawFault || this.slots[i].meta.faulted;
                }
            }
            if (sawFault) {
                this.recomputeActiveCount();
            }
        }
    }
    function dispatchWasmPluginWorkletCommand(host, msg) {
        const type = typeof msg.type === 'string' ? msg.type : '';
        switch (type) {
            case 'load_wasm_plugin': {
                const id = typeof msg.id === 'string' ? msg.id.trim() : '';
                const name = typeof msg.name === 'string' ? msg.name : id;
                const rawBytes = msg.wasmBytes;
                if (!(rawBytes instanceof ArrayBuffer) && !ArrayBuffer.isView(rawBytes)) {
                    return {
                        handled: true,
                        eventType: 'wasm_plugin_error',
                        ok: false,
                        error: 'load_wasm_plugin requires binary wasmBytes (ArrayBuffer or Uint8Array)',
                    };
                }
                const sampleRate = typeof msg.sampleRate === 'number' ? msg.sampleRate : undefined;
                const maxBlockFrames = typeof msg.maxBlockFrames === 'number' ? msg.maxBlockFrames : undefined;
                const res = host.loadPluginFromBytes(rawBytes, {
                    id,
                    name,
                    sampleRate,
                    maxBlockFrames,
                });
                return {
                    handled: true,
                    eventType: res.ok ? 'wasm_plugin_loaded' : 'wasm_plugin_error',
                    ok: res.ok,
                    plugin: res.plugin,
                    plugins: host.listPlugins(),
                    error: res.error,
                };
            }
            case 'unload_wasm_plugin': {
                const id = typeof msg.id === 'string' ? msg.id.trim() : '';
                const removed = host.unloadPlugin(id);
                return {
                    handled: true,
                    eventType: 'wasm_plugin_unloaded',
                    ok: removed,
                    plugins: host.listPlugins(),
                };
            }
            case 'set_wasm_plugin_param': {
                const id = typeof msg.id === 'string' ? msg.id.trim() : '';
                const index = typeof msg.index === 'number' ? msg.index : -1;
                const value = typeof msg.value === 'number' ? msg.value : Number.NaN;
                const ok = host.setParam(id, index, value);
                return {
                    handled: true,
                    eventType: 'wasm_plugin_param_updated',
                    ok,
                };
            }
            case 'set_wasm_plugin_bypass': {
                const id = typeof msg.id === 'string' ? msg.id.trim() : '';
                const bypassed = Boolean(msg.bypassed);
                const ok = host.setBypassed(id, bypassed);
                return {
                    handled: true,
                    eventType: 'wasm_plugin_bypass_updated',
                    ok,
                    plugins: host.listPlugins(),
                };
            }
            case 'reset_wasm_plugin': {
                const id = typeof msg.id === 'string' ? msg.id.trim() : '';
                const ok = host.resetPlugin(id);
                return {
                    handled: true,
                    eventType: 'wasm_plugin_reset',
                    ok,
                };
            }
            case 'list_wasm_plugins': {
                return {
                    handled: true,
                    eventType: 'wasm_plugins_listed',
                    ok: true,
                    plugins: host.listPlugins(),
                };
            }
            default:
                return { handled: false };
        }
    }
    globalThis.TonaWasmDspPluginHost = {
        Host: TonaWasmDspPluginHost,
        validateWasmBinaryHeader,
        dispatchWasmPluginWorkletCommand,
        DEFAULT_MAX_BLOCK_FRAMES,
        WASM_PAGE_BYTES,
    };
})();
