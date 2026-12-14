"use strict";
(() => {
    const LOOP_DISABLE_SENTINEL_BEATS = 2048.0, MIN_LOOP_BEATS = 0.25, DEFAULT_BEATS_PER_BAR = 4.0, DEFAULT_METRONOME_VOLUME_DB = -6.0, MUTE_FLOOR_DB = -59.5;
    const COUNT_IN_ACCENT_HZ = 1760.0, COUNT_IN_BEAT_HZ = 880.0, COUNT_IN_UPBEAT_SCALE = 0.7, COUNT_IN_CLICK_SEC = 0.025, TWO_PI = Math.PI * 2.0;
    const DEFAULT_WORKLET_QUANTUM_FRAMES = 128, DEFAULT_TAKE_CHUNK_FRAMES = 32768, TAKE_CHUNK_POOL_SIZE = 8, TELEMETRY_POOL_MASK = 3;
    const DEFAULT_TELEMETRY_STRIDE_BLOCKS = 16, WORKER_TELEMETRY_FORWARD_STRIDE = 8;
    const IDLE_SILENCE_PEAK_FLOOR = 1e-5, POST_STOP_SETTLE_TELEMETRY_FRAMES = 3, LUFS_SILENCE_FLOOR = -70.0;
    const FALLBACK_SLICE_FRAMES = 1024, FALLBACK_POOL_SLOTS = 32, FALLBACK_LOOKAHEAD_SEC = 0.24, FALLBACK_PUMP_INTERVAL_MS = 25;
    const FALLBACK_REANCHOR_LEAD_SEC = 0.032, FALLBACK_UNDERRUN_GUARD_SEC = 0.015, FALLBACK_FADE_IN_FRAMES = 64;
    const FALLBACK_MAX_LOOKAHEAD_SEC = 0.72, FALLBACK_LOOKAHEAD_STEP_UP_SEC = 0.12, FALLBACK_LOOKAHEAD_STEP_DOWN_SEC = 0.012, FALLBACK_RELAX_HOLD_SEC = 8.0;
    const gScope = globalThis;
    const nowPerfMs = () => (typeof performance !== 'undefined' && typeof performance.now === 'function' ? performance.now() : Date.now());
    const LEGACY_BINARY_TELEMETRY_F32_LEN = gScope.TonaTelemetryDecoder?.LEGACY_BINARY_TELEMETRY_F32_LEN ?? 460;
    const BINARY_TELEMETRY_F32_LEN = gScope.TonaTelemetryDecoder?.BINARY_TELEMETRY_F32_LEN ?? 768;
    const isWasmMemory = (cand) => (typeof WebAssembly !== 'undefined' && cand instanceof WebAssembly.Memory) || Boolean(cand && typeof cand === 'object' && 'buffer' in cand && typeof (cand.buffer?.byteLength) === 'number');
    const wrapBeatAfterLoopEnd = (beat, start, len) => { const c = Math.max(0.0, beat); return len <= 0.0 || c < start + len ? c : start + ((c - start) % len); };
    const parseMeterBeatsPerBar = (src) => { const m = /(?:^|\n)\s*meter\s*:\s*([1-9][0-9]*)\s*\/\s*([1-9][0-9]*)/i.exec(src); return m && Number(m[1]) > 0 && Number(m[2]) > 0 ? Math.max(MIN_LOOP_BEATS, (Number(m[1]) / Number(m[2])) * 4.0) : null; };
    const nextQuantizedBarBeat = (beat, beatsPerBar) => { const b = beatsPerBar > 0.0 ? beatsPerBar : DEFAULT_BEATS_PER_BAR, r = beat % b; return r <= 1e-4 || b - r <= 1e-4 ? beat : Math.ceil(beat / b) * b; };
    const resolveAudioBindgen = (allowGenericFallback = false) => gScope.tonband_wasm_bindgen ?? (typeof tonband_wasm_bindgen !== 'undefined' ? tonband_wasm_bindgen : (allowGenericFallback ? (gScope.wasm_bindgen ?? (typeof wasm_bindgen !== 'undefined' ? wasm_bindgen : undefined)) : undefined));
    const drainSharedAudioRingBlock = (sharedIndices, ringLeft, ringRight, outLeft, outRight) => {
        const readIdx = Atomics.load(sharedIndices, 0), writeIdx = Atomics.load(sharedIndices, 1), capacity = ringLeft.length, count = Math.min(outLeft.length, (writeIdx - readIdx + capacity) % capacity);
        for (let i = 0; i < count; i += 1) {
            const slot = (readIdx + i) % capacity;
            outLeft[i] = ringLeft[slot];
            outRight[i] = ringRight[slot];
        }
        Atomics.store(sharedIndices, 0, (readIdx + count) % capacity);
    };
    const _sliceParamScratch = new Float32Array(10);
    const buildSliceParamBlock = (sliceIdx, sliceCount, startRatio, endRatio, durSec, pitchSt, cutoffHz, resQ, velocity, repeatCount) => {
        _sliceParamScratch.set([sliceIdx, sliceCount, startRatio, endRatio, durSec, pitchSt, cutoffHz, resQ, velocity, repeatCount]);
        return _sliceParamScratch;
    };
    // AudioWorkletGlobalScope polyfills required by `wasm-bindgen` generated glue (`pkg/tonband_wasm.js`).
    if (typeof globalThis !== 'undefined') {
        const gRec = globalThis, isUtf8Cont = (b) => (b & 0xc0) === 0x80;
        const utf8EncodeInto = (raw, dest) => {
            const s = String(raw), cap = dest.length;
            let r = 0, w = 0;
            while (r < s.length) {
                const c = s.charCodeAt(r);
                if (c < 0x80) {
                    if (w + 1 > cap)
                        break;
                    dest[w++] = c;
                    r += 1;
                }
                else if (c < 0x800) {
                    if (w + 2 > cap)
                        break;
                    dest[w++] = 0xc0 | (c >> 6);
                    dest[w++] = 0x80 | (c & 0x3f);
                    r += 1;
                }
                else if (c >= 0xd800 && c <= 0xdbff && r + 1 < s.length && (s.charCodeAt(r + 1) & 0xfc00) === 0xdc00) {
                    if (w + 4 > cap)
                        break;
                    const cp = 0x10000 + (((c & 0x3ff) << 10) | (s.charCodeAt(r + 1) & 0x3ff));
                    dest[w++] = 0xf0 | (cp >> 18);
                    dest[w++] = 0x80 | ((cp >> 12) & 0x3f);
                    dest[w++] = 0x80 | ((cp >> 6) & 0x3f);
                    dest[w++] = 0x80 | (cp & 0x3f);
                    r += 2;
                }
                else {
                    if (w + 3 > cap)
                        break;
                    const bmp = c >= 0xd800 && c <= 0xdfff ? 0xfffd : c;
                    dest[w++] = 0xe0 | (bmp >> 12);
                    dest[w++] = 0x80 | ((bmp >> 6) & 0x3f);
                    dest[w++] = 0x80 | (bmp & 0x3f);
                    r += 1;
                }
            }
            return { read: r, written: w };
        };
        if (typeof gRec.TextDecoder === 'undefined') {
            gRec.TextDecoder = class TextDecoderPolyfill {
                decode(bytes) {
                    if (!bytes)
                        return '';
                    const u8 = bytes instanceof Uint8Array ? bytes : ArrayBuffer.isView(bytes) ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength) : new Uint8Array(bytes), n = u8.length;
                    let out = '', i = 0;
                    while (i < n) {
                        const b0 = u8[i];
                        if (b0 < 0x80) {
                            out += String.fromCharCode(b0);
                            i += 1;
                        }
                        else if (b0 >= 0xc2 && b0 <= 0xdf) {
                            if (i + 1 < n && isUtf8Cont(u8[i + 1])) {
                                out += String.fromCharCode(((b0 & 0x1f) << 6) | (u8[i + 1] & 0x3f));
                                i += 2;
                            }
                            else {
                                out += '\ufffd';
                                i += 1;
                            }
                        }
                        else if (b0 >= 0xe0 && b0 <= 0xef) {
                            const lo = b0 === 0xe0 ? 0xa0 : 0x80, hi = b0 === 0xed ? 0x9f : 0xbf;
                            if (i + 1 >= n || u8[i + 1] < lo || u8[i + 1] > hi) {
                                out += '\ufffd';
                                i += 1;
                            }
                            else if (i + 2 >= n || !isUtf8Cont(u8[i + 2])) {
                                out += '\ufffd';
                                i += 2;
                            }
                            else {
                                out += String.fromCharCode(((b0 & 0x0f) << 12) | ((u8[i + 1] & 0x3f) << 6) | (u8[i + 2] & 0x3f));
                                i += 3;
                            }
                        }
                        else if (b0 >= 0xf0 && b0 <= 0xf4) {
                            const lo = b0 === 0xf0 ? 0x90 : 0x80, hi = b0 === 0xf4 ? 0x8f : 0xbf;
                            if (i + 1 >= n || u8[i + 1] < lo || u8[i + 1] > hi) {
                                out += '\ufffd';
                                i += 1;
                            }
                            else if (i + 2 >= n || !isUtf8Cont(u8[i + 2])) {
                                out += '\ufffd';
                                i += 2;
                            }
                            else if (i + 3 >= n || !isUtf8Cont(u8[i + 3])) {
                                out += '\ufffd';
                                i += 3;
                            }
                            else {
                                const cp = (((b0 & 0x07) << 18) | ((u8[i + 1] & 0x3f) << 12) | ((u8[i + 2] & 0x3f) << 6) | (u8[i + 3] & 0x3f)) - 0x10000;
                                out += String.fromCharCode(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff));
                                i += 4;
                            }
                        }
                        else {
                            out += '\ufffd';
                            i += 1;
                        }
                    }
                    return out;
                }
            };
        }
        if (typeof gRec.TextEncoder === 'undefined') {
            gRec.TextEncoder = class TextEncoderPolyfill {
                encode(str) { const s = str === undefined ? '' : String(str), buf = new Uint8Array(s.length * 3); return buf.subarray(0, utf8EncodeInto(s, buf).written); }
                encodeInto(str, dest) { return utf8EncodeInto(str, dest); }
            };
        }
        if (typeof globalThis.crypto === 'undefined' || typeof globalThis.crypto.getRandomValues !== 'function') {
            let sA = ((Date.now() & 0xffffffff) ^ Math.floor(Math.random() * 0x100000000)) >>> 0 || 1, sB = (Math.floor(Math.random() * 0x100000000) ^ ((Date.now() >>> 16) & 0xffff)) >>> 0 || 2;
            gRec.crypto = { getRandomValues(buf) {
                    const u8 = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
                    sA = (sA ^ (Date.now() & 0xffffffff) ^ Math.floor(Math.random() * 0x100000000)) >>> 0 || 1;
                    sB = (sB ^ Math.floor(Math.random() * 0x100000000)) >>> 0 || 2;
                    for (let i = 0; i < u8.length;) {
                        let s1 = sA;
                        const s0 = sB;
                        sA = s0;
                        s1 = (s1 ^ (s1 << 23)) >>> 0;
                        s1 = (s1 ^ (s1 >>> 17) ^ s0 ^ (s0 >>> 26)) >>> 0;
                        sB = s1;
                        const w = (s1 + s0) >>> 0;
                        u8[i++] = w & 0xff;
                        if (i < u8.length)
                            u8[i++] = (w >>> 8) & 0xff;
                        if (i < u8.length)
                            u8[i++] = (w >>> 16) & 0xff;
                        if (i < u8.length)
                            u8[i++] = (w >>> 24) & 0xff;
                    }
                    return buf;
                } };
        }
    }
    const BaseWorkletProcessor = typeof gScope.AudioWorkletProcessor !== 'undefined' ? gScope.AudioWorkletProcessor : class FallbackWorkletProcessorBase {
        constructor() {
            this.port = { postMessage: () => { }, onmessage: null };
        }
    };
    const LOCAL_GEN_SAMPLE_PREFIXES = ['audio/rec/', 'audio/bounce/', 'audio/freeze/', 'audio/consolidated/', 'audio/comp/', 'audio/silence_clip.wav', 'audio/silence.wav'];
    const MAX_INPUT_CHANNELS = 64, DEFAULT_INPUT_ROUTE_PACKED = 0x0100;
    const parseCh1 = (tok) => { const t = tok.trim(), v = /^[0-9]+$/.test(t) ? Number(t) : 0; return Number.isInteger(v) && v >= 1 && v <= MAX_INPUT_CHANNELS ? v - 1 : -1; };
    const packRoute = (l, r, mono) => (l & 0xff) | ((r & 0xff) << 8) | (mono ? 0x10000 : 0);
    const parseInputRoutePacked = (raw) => {
        const lower = String(raw ?? '').trim().toLowerCase();
        if (!lower)
            return -1;
        if (lower === 'stereo')
            return DEFAULT_INPUT_ROUTE_PACKED;
        if (lower.startsWith('[') && lower.endsWith(']')) {
            const p = lower.slice(1, -1).split(','), a = p.length === 2 ? parseCh1(p[0]) : -1, b = p.length === 2 ? parseCh1(p[1]) : -1;
            return a >= 0 && b >= 0 && a !== b ? packRoute(a, b, false) : -1;
        }
        const norm = lower.replace(/_/g, ' ').replace(/\s+/g, ' ').trim(), expS = norm.startsWith('stereo '), expM = norm.startsWith('mono ');
        let body = norm;
        for (const p of ['stereo ', 'mono ', 'input ', 'in ', 'ch ']) {
            if (norm.startsWith(p)) {
                body = norm.slice(p.length).trim();
                break;
            }
        }
        const m1 = body === norm ? /^(?:mono|input|in|ch)([0-9]+)$/.exec(body) : null;
        if (m1) {
            const c = parseCh1(m1[1]);
            return c >= 0 ? packRoute(c, c, true) : -1;
        }
        const mp = /^([0-9]+)\s*(?:\/|\+|-|\s)\s*([0-9]+)$/.exec(body);
        if (mp) {
            const a = parseCh1(mp[1]), b = parseCh1(mp[2]);
            return !expM && a >= 0 && b >= 0 && a !== b ? packRoute(a, b, false) : -1;
        }
        const mono = expS ? -1 : parseCh1(body);
        return mono >= 0 ? packRoute(mono, mono, true) : -1;
    };
    const ingestDecodedSampleBuffer = (audioBuf, primaryName, aliasName, computePeaksCsvFn, samplePeaksCache, postToWorklet) => {
        const csv = computePeaksCsvFn(audioBuf, 64), { pcm, channels } = TonaRustAudioWorkletProcessor.extractInterleavedPcm(audioBuf);
        samplePeaksCache.set(primaryName, csv);
        TonaRustAudioWorkletProcessor.registerCustomSamplePath(primaryName);
        if (aliasName && aliasName !== primaryName) {
            samplePeaksCache.set(aliasName, csv);
            TonaRustAudioWorkletProcessor.registerCustomSamplePath(aliasName);
        }
        postToWorklet({ type: 'load_sample_pcm', sampleName: primaryName, pcm, sampleRate: audioBuf.sampleRate, channels });
        return csv;
    };
    class TonaRustAudioWorkletProcessor extends BaseWorkletProcessor {
        constructor(options) {
            super(options);
            this.wasmRuntime = null;
            this.wasmMemory = null;
            this.studioWorkerPort = null;
            this.cachedWasmBuf = null;
            this.cachedLeftPtr = -1;
            this.cachedRightPtr = -1;
            this.cachedPlanarFrames = 0;
            this.cachedLeftView = null;
            this.cachedRightView = null;
            this.cachedTelemBuf = null;
            this.cachedTelemPtr = -1;
            this.cachedTelemLen = 0;
            this.cachedTelemView = null;
            this.telemetryPoolIdx = 0;
            this.isPlaying = false;
            this.bpm = 128.0;
            this.currentBeat = 0.0;
            this.beatsPerBar = DEFAULT_BEATS_PER_BAR;
            this.loopStartBeat = 0.0;
            this.loopLengthBeats = 16.0;
            this.loopEnabled = true;
            this.hasExplicitLoop = false;
            this.lastScheduledStep16 = -1;
            this.frameCounter = 0;
            this.telemetryStrideBlocks = DEFAULT_TELEMETRY_STRIDE_BLOCKS;
            this.idleSettledFrames = 0;
            this.workerTelemSkip = 0;
            this.sharedRingLeft = null;
            this.sharedRingRight = null;
            this.sharedIndices = null;
            this.currentSchedule = null;
            this.pendingSchedule = null;
            this.pendingScheduleSwapBeat = -1.0;
            this.lastScheduleJson = '';
            this.lastScriptSource = '';
            this.lastCompiledGraphJson = '';
            this.lastSummaryJson = '';
            this.compileReqSeq = 0;
            this.scriptEventCount = 0;
            this.sampleRate = 48000;
            this.outputLatencySec = 0.0;
            this.blocksProcessed = 0;
            this.nonSilentBlocks = 0;
            this.smoothedCpuPercent = 0.0;
            this.lastMomLufs = LUFS_SILENCE_FLOOR;
            this.lastShortLufs = LUFS_SILENCE_FLOOR;
            this.prevSampleL = 0.0;
            this.prevSampleR = 0.0;
            this.hasPrevSample = false;
            this.maxSampleJump = 0.0;
            this.glitchClickCount = 0;
            this.seekSmoothFromL = 0.0;
            this.seekSmoothFromR = 0.0;
            this.seekSmoothPos = 0;
            this.seekSmoothTotal = 0;
            this.scriptReloadCount = 0;
            this.scheduleSyncCount = 0;
            this.paramUpdateCount = 0;
            this.sampleBank = new Map();
            this.sampleMetaBank = new Map();
            this.armedInputTrackId = '';
            this.activeTakeRecording = null;
            this.pendingCountInTake = null;
            this.takeChunkPoolL = [];
            this.takeChunkPoolR = [];
            this.takeRecyclePoolL = [];
            this.takeRecyclePoolR = [];
            this.takeChunkFrames = DEFAULT_TAKE_CHUNK_FRAMES;
            this.takeChunkSlot = 0;
            this.takeChunkCursor = 0;
            this.takeChunkSeq = 0;
            this.takeTotalFrames = 0;
            this.takeOverflowFrames = 0;
            this.takeCounterByTrack = new Map();
            this.inputMonitoringEnabled = false;
            this.inputMonitorGain = 1.0;
            this.metronomeEnabled = false;
            this.metronomeVolumeDb = DEFAULT_METRONOME_VOLUME_DB;
            this.inputChannelCount = 2;
            this.hasExplicitInputChannelCount = false;
            this.inputRoutePacked = DEFAULT_INPUT_ROUTE_PACKED;
            this.inputRouteSpec = '1/2';
            this.trackInputRouteMap = new Map();
            this.zeroInputScratch = new Float32Array(DEFAULT_WORKLET_QUANTUM_FRAMES);
            this.countInRemainingBeats = 0.0;
            this.countInRemainingFrames = 0;
            this.countInElapsedFrames = 0;
            this.countInLastClickBeat = -1;
            this.countInRestoreMetronome = null;
            this.countInClickFramesLeft = 0;
            this.countInClickTotalFrames = 1;
            this.countInClickPhase = 0.0;
            this.countInClickFreqHz = COUNT_IN_BEAT_HZ;
            this.countInClickGain = 0.0;
            this.activePunchInPads = new Set();
            this.punchInPadTracker = null;
            this.wasmPluginHost = null;
            this.telemetryPool = [new Float32Array(BINARY_TELEMETRY_F32_LEN), new Float32Array(BINARY_TELEMETRY_F32_LEN), new Float32Array(BINARY_TELEMETRY_F32_LEN), new Float32Array(BINARY_TELEMETRY_F32_LEN)];
            if (gScope.TonaLiveSessionBridge)
                this.punchInPadTracker = new gScope.TonaLiveSessionBridge.IndependentPunchInPadTracker();
            if (gScope.TonaWasmDspPluginHost)
                this.wasmPluginHost = new gScope.TonaWasmDspPluginHost.Host(typeof gScope.sampleRate === 'number' && gScope.sampleRate > 0 ? gScope.sampleRate : this.sampleRate, 128);
            this.port.onmessage = (event) => this._handleMessage(event.data);
        }
        _prewarmLinearMemoryViews() {
            const rt = this.wasmRuntime, mem = this.wasmMemory;
            if (!rt || !mem)
                return;
            const rawBuf = mem.buffer;
            if (typeof rt.planar_left_ptr === 'function' && typeof rt.planar_right_ptr === 'function') {
                const leftPtr = rt.planar_left_ptr(), rightPtr = rt.planar_right_ptr(), frames = this.cachedPlanarFrames > 0 ? this.cachedPlanarFrames : DEFAULT_WORKLET_QUANTUM_FRAMES, needed = frames * 4;
                if (leftPtr >= 0 && rightPtr >= 0 && leftPtr + needed <= rawBuf.byteLength && rightPtr + needed <= rawBuf.byteLength && (rawBuf !== this.cachedWasmBuf || leftPtr !== this.cachedLeftPtr || rightPtr !== this.cachedRightPtr || frames !== this.cachedPlanarFrames || !this.cachedLeftView || !this.cachedRightView)) {
                    this.cachedWasmBuf = rawBuf;
                    this.cachedLeftPtr = leftPtr;
                    this.cachedRightPtr = rightPtr;
                    this.cachedPlanarFrames = frames;
                    this.cachedLeftView = new Float32Array(rawBuf, leftPtr, frames);
                    this.cachedRightView = new Float32Array(rawBuf, rightPtr, frames);
                }
            }
            if (typeof rt.telemetry_f32_ptr === 'function') {
                const tPtr = rt.telemetry_f32_ptr(), tLen = typeof rt.telemetry_f32_len === 'function' ? rt.telemetry_f32_len() : BINARY_TELEMETRY_F32_LEN, needed = tLen * 4;
                if (tLen > 0 && this.telemetryPool[0].length !== tLen)
                    this.telemetryPool = [new Float32Array(tLen), new Float32Array(tLen), new Float32Array(tLen), new Float32Array(tLen)];
                if (tLen > 0 && tPtr >= 0 && tPtr + needed <= rawBuf.byteLength && (rawBuf !== this.cachedTelemBuf || tPtr !== this.cachedTelemPtr || tLen !== this.cachedTelemLen || !this.cachedTelemView)) {
                    this.cachedTelemBuf = rawBuf;
                    this.cachedTelemPtr = tPtr;
                    this.cachedTelemLen = tLen;
                    this.cachedTelemView = new Float32Array(rawBuf, tPtr, tLen);
                }
            }
        }
        _registerSampleAliases(aliases, pcm, sampleRate, channels) {
            const dedup = [];
            for (const a of aliases) {
                const c = a.trim();
                if (c && !dedup.includes(c)) {
                    dedup.push(c);
                    this.sampleBank.set(c, pcm);
                    this.sampleMetaBank.set(c, { sampleRate, channels });
                }
            }
            if (dedup.length > 0 && this.wasmRuntime) {
                if (typeof this.wasmRuntime.register_sample_pcm_with_aliases === 'function')
                    this.wasmRuntime.register_sample_pcm_with_aliases(dedup[0], dedup.join('\n'), pcm, sampleRate, channels);
                else
                    this.wasmRuntime.register_sample_pcm?.(dedup[0], pcm, sampleRate, channels);
            }
            this._prewarmLinearMemoryViews();
        }
        _emitToPorts(payload) {
            this.port.postMessage(payload);
            if (this.studioWorkerPort) {
                try {
                    this.studioWorkerPort.postMessage(payload);
                }
                catch (err) {
                    console.warn('[TonaRustWorklet] studioWorkerPort postMessage error:', err);
                }
            }
        }
        _applyLoadedScriptSummary(summaryJson) {
            if (typeof summaryJson !== 'string' || !summaryJson)
                return;
            try {
                const s = JSON.parse(summaryJson), bpb = typeof s.beats_per_bar === 'number' ? s.beats_per_bar : (typeof s.beatsPerBar === 'number' ? s.beatsPerBar : 0.0);
                if (typeof s.event_count === 'number')
                    this.scriptEventCount = s.event_count;
                if (typeof s.bpm === 'number' && s.bpm > 20.0)
                    this.bpm = s.bpm;
                if (typeof s.loop_start_beat === 'number' && s.loop_start_beat >= 0.0)
                    this.loopStartBeat = s.loop_start_beat;
                if (typeof s.loop_length_beats === 'number' && s.loop_length_beats > 0.0 && s.loop_length_beats < LOOP_DISABLE_SENTINEL_BEATS)
                    this.loopLengthBeats = s.loop_length_beats;
                if (typeof s.loop_enabled === 'boolean')
                    this.loopEnabled = s.loop_enabled;
                if (bpb > 0.0)
                    this.beatsPerBar = bpb;
            }
            catch (err) {
                console.warn('[TonaRustWorklet] Failed to parse loaded script summary:', err);
            }
        }
        _applyRuntimeMetronome(enabled, volumeDb) { const rt = this.wasmRuntime; if (!rt)
            return; if (typeof rt.set_metronome === 'function')
            rt.set_metronome(enabled, volumeDb);
        else {
            rt.set_node_parameter('master', 'metronome_volume_db', volumeDb);
            rt.set_node_parameter('master', 'metronome_enabled', enabled ? 1.0 : 0.0);
        } }
        _syncRuntimeLoop() { const rt = this.wasmRuntime; if (!rt)
            return; if (typeof rt.set_loop_enabled === 'function') {
            rt.set_loop?.(this.loopStartBeat, this.loopLengthBeats);
            rt.set_loop_enabled(this.loopEnabled);
            return;
        } rt.set_loop?.(this.loopEnabled ? this.loopStartBeat : 0.0, this.loopEnabled ? this.loopLengthBeats : LOOP_DISABLE_SENTINEL_BEATS); }
        _postScriptLoaded(summaryJson) {
            const pendingBarSwapBeat = typeof this.wasmRuntime?.pending_bar_swap_beat === 'function' ? this.wasmRuntime.pending_bar_swap_beat() : -1.0, telemetryManifestJson = typeof this.wasmRuntime?.telemetry_manifest_json === 'function' ? this.wasmRuntime.telemetry_manifest_json() : undefined;
            this.port.postMessage({ type: 'script_loaded', summaryJson, telemetryManifestJson, bpm: this.bpm, beatsPerBar: this.beatsPerBar, loopStartBeat: this.loopStartBeat, loopLengthBeats: this.loopLengthBeats, loopEnabled: this.loopEnabled !== false, eventCount: this.scriptEventCount, scriptReloadCount: this.scriptReloadCount, currentBeat: this.currentBeat, pendingBarSwapBeat });
        }
        _restoreExplicitLoop(el) { if (!el)
            return; this.loopStartBeat = el.start; this.loopLengthBeats = el.len; this.loopEnabled = el.enabled; this._syncRuntimeLoop(); }
        _clearPendingSchedule() { this.pendingSchedule = null; this.pendingScheduleSwapBeat = -1.0; }
        _resetIdleTelemetry() { this.idleSettledFrames = 0; }
        _syncRuntimeAfterInit(sr) {
            if (!this.wasmRuntime)
                return;
            if (typeof this.wasmRuntime.register_sample_pcm_with_aliases === 'function' || typeof this.wasmRuntime.register_sample_pcm === 'function') {
                const grouped = new Map();
                for (const [sn, pcmArr] of this.sampleBank.entries()) {
                    const meta = this.sampleMetaBank.get(sn) ?? { sampleRate: sr, channels: 1 }, b = grouped.get(pcmArr);
                    if (b)
                        b.aliases.push(sn);
                    else
                        grouped.set(pcmArr, { aliases: [sn], sr: meta.sampleRate, ch: meta.channels });
                }
                for (const [pcmArr, g] of grouped.entries()) {
                    if (typeof this.wasmRuntime.register_sample_pcm_with_aliases === 'function')
                        this.wasmRuntime.register_sample_pcm_with_aliases(g.aliases[0], g.aliases.join('\n'), pcmArr, g.sr, g.ch);
                    else
                        this.wasmRuntime.register_sample_pcm?.(g.aliases[0], pcmArr, g.sr, g.ch);
                }
            }
            const explicitLoop = this.hasExplicitLoop ? { start: this.loopStartBeat, len: this.loopLengthBeats, enabled: this.loopEnabled } : null;
            if (this.lastScriptSource || this.lastCompiledGraphJson) {
                const s = this.lastScriptSource, g = this.lastCompiledGraphJson;
                this.lastScriptSource = '';
                this.lastCompiledGraphJson = '';
                this._handleLoadScriptMsg({ type: 'load_script', source: s, ...(g ? { compiledGraphJson: g } : {}) });
                if (explicitLoop)
                    this.hasExplicitLoop = true;
            }
            this._restoreExplicitLoop(explicitLoop);
            if (this.currentSchedule)
                this.wasmRuntime.set_schedule?.(JSON.stringify(this.currentSchedule));
            this.wasmRuntime.set_bpm?.(this.bpm);
            if (this.currentBeat > 1e-3)
                this.wasmRuntime.seek_to_beat_warm?.(this.currentBeat, 0.25);
            this.wasmRuntime.set_playing?.(this.isPlaying);
            this._resetIdleTelemetry();
            this._prewarmLinearMemoryViews();
            this.port.postMessage({ type: 'wasm_ready', telemetryManifestJson: typeof this.wasmRuntime.telemetry_manifest_json === 'function' ? this.wasmRuntime.telemetry_manifest_json() : undefined, sampleRate: sr, bpm: this.bpm, loopStartBeat: this.loopStartBeat, loopLengthBeats: this.loopLengthBeats, loopEnabled: this.loopEnabled !== false, eventCount: this.scriptEventCount });
        }
        _initWasm(msg) {
            const sr = Number(msg.sampleRate || (typeof gScope.sampleRate === 'number' ? gScope.sampleRate : 48000));
            this.sampleRate = sr > 0 ? sr : 48000;
            if (typeof msg.outputLatencySec === 'number' && Number.isFinite(msg.outputLatencySec) && msg.outputLatencySec >= 0.0)
                this.outputLatencySec = msg.outputLatencySec;
            this.hasPrevSample = false;
            this.prevSampleL = 0.0;
            this.prevSampleR = 0.0;
            this.seekSmoothTotal = 0;
            this.seekSmoothPos = 0;
            if (isWasmMemory(msg.wasmMemory))
                this.wasmMemory = msg.wasmMemory;
            if (typeof SharedArrayBuffer !== 'undefined' && msg.sharedAudioSab instanceof SharedArrayBuffer && msg.sharedIndexSab instanceof SharedArrayBuffer) {
                this.sharedIndices = new Int32Array(msg.sharedIndexSab);
                const halfBytes = msg.sharedAudioSab.byteLength >> 1;
                this.sharedRingLeft = new Float32Array(msg.sharedAudioSab, 0, halfBytes >> 2);
                this.sharedRingRight = new Float32Array(msg.sharedAudioSab, halfBytes, halfBytes >> 2);
            }
            const syncCtor = gScope.WasmAudioWorkletEngine ?? gScope.WasmAudioRuntime;
            if (syncCtor || gScope.TonaWasmAudioRuntimeFactory) {
                this.wasmRuntime = syncCtor ? new syncCtor(sr) : (gScope.TonaWasmAudioRuntimeFactory ? gScope.TonaWasmAudioRuntimeFactory.create(sr) : null);
                const memCand = gScope.tonband_wasm_bindgen?.wasm_linear_memory?.() ?? resolveAudioBindgen(true)?.wasm_linear_memory?.();
                if (isWasmMemory(memCand))
                    this.wasmMemory = memCand;
                return this._syncRuntimeAfterInit(sr);
            }
            const onWasmErr = (err) => this.port.postMessage({ type: 'wasm_error', error: String(err) }), bindgen = resolveAudioBindgen(true);
            const wasmSource = (msg.wasmModule ?? msg.wasmBytes);
            if (typeof bindgen === 'function' && wasmSource) {
                bindgen({ module_or_path: wasmSource }).then((initRes) => {
                    const memCand = initRes?.memory ?? bindgen.wasm_linear_memory?.();
                    if (isWasmMemory(memCand))
                        this.wasmMemory = memCand;
                    if (typeof bindgen.WasmAudioRuntime === 'function')
                        this.wasmRuntime = new bindgen.WasmAudioRuntime(sr);
                    this._syncRuntimeAfterInit(sr);
                }).catch(onWasmErr);
                return;
            }
            if (wasmSource && typeof WebAssembly !== 'undefined') {
                const instP = wasmSource instanceof WebAssembly.Module ? WebAssembly.instantiate(wasmSource, {}) : WebAssembly.instantiate(wasmSource, {});
                instP.then((res) => {
                    const inst = 'instance' in res ? res.instance : res;
                    const exportsObj = inst?.exports;
                    if (exportsObj && isWasmMemory(exportsObj.memory))
                        this.wasmMemory = exportsObj.memory;
                    if (exportsObj && typeof exportsObj.WasmAudioRuntime === 'function')
                        this.wasmRuntime = new exportsObj.WasmAudioRuntime(sr);
                    this._syncRuntimeAfterInit(sr);
                }).catch(onWasmErr);
                return;
            }
            this.port.postMessage({ type: 'wasm_ready', sampleRate: sr });
        }
        _requestWorkerCompile(source, msg) {
            if (!this.studioWorkerPort)
                return false;
            const reqSeq = ++this.compileReqSeq;
            const req = { type: 'compile_worklet_script', reqSeq, source, ...(typeof msg.quantized === 'boolean' ? { quantized: msg.quantized } : {}), ...(typeof msg.quantizeBeats === 'number' ? { quantizeBeats: msg.quantizeBeats } : {}), ...(typeof msg.quantizeBars === 'number' ? { quantizeBars: msg.quantizeBars } : {}) };
            try {
                this.studioWorkerPort.postMessage(req);
                return true;
            }
            catch (err) {
                console.warn('[TonaRustWorklet] compile_worklet_script post failed:', err);
                return false;
            }
        }
        _handleCompiledWorkletScriptMsg(msg) {
            const reqSeq = typeof msg.reqSeq === 'number' ? msg.reqSeq : -1;
            if (!Number.isFinite(reqSeq) || reqSeq < this.compileReqSeq)
                return;
            if (msg.ok === true && typeof msg.compiledGraphJson === 'string' && msg.compiledGraphJson.length > 0)
                return this._handleLoadScriptMsg({ ...msg, type: 'load_script', offloadToWorker: false, _fromWorkerSeq: reqSeq });
            if (msg.unsupported === true)
                return this._handleLoadScriptMsg({ ...msg, type: 'load_script', compiledGraphJson: undefined, offloadToWorker: false, _fromWorkerSeq: reqSeq });
            this.port.postMessage({ type: 'script_error', error: String(msg.error || 'Tona compilation failed') });
        }
        _handleLoadScriptMsg(msg) {
            this._resetIdleTelemetry();
            const nextSource = String(msg.source || ''), graphJson = typeof msg.compiledGraphJson === 'string' && msg.compiledGraphJson.length > 0 ? msg.compiledGraphJson : '', fromWorker = typeof msg._fromWorkerSeq === 'number';
            if (nextSource && nextSource === this.lastScriptSource && (!graphJson || !this.lastCompiledGraphJson || graphJson === this.lastCompiledGraphJson) && this.wasmRuntime && this.lastSummaryJson) {
                if (!fromWorker)
                    this.compileReqSeq += 1;
                return this._postScriptLoaded(this.lastSummaryJson);
            }
            if (!this.wasmRuntime || (!graphJson && !nextSource)) {
                if (!fromWorker)
                    this.compileReqSeq += 1;
                const pm = parseMeterBeatsPerBar(nextSource);
                if (pm !== null)
                    this.beatsPerBar = pm;
                this.lastScriptSource = nextSource;
                this.lastCompiledGraphJson = graphJson;
                return;
            }
            const rt = this.wasmRuntime, loadGraphFn = rt.load_compiled_graph, loadGraphQFn = rt.load_compiled_graph_quantized, loadSrcFn = rt.load_script, loadSrcQFn = rt.load_script_quantized;
            if (!graphJson && this.studioWorkerPort !== null && msg.offloadToWorker !== false && typeof loadGraphFn === 'function' && this._requestWorkerCompile(nextSource, msg))
                return;
            if (!fromWorker)
                this.compileReqSeq += 1;
            const useCompiled = graphJson.length > 0 && typeof loadGraphFn === 'function', explicitLoop = this.hasExplicitLoop ? { start: this.loopStartBeat, len: this.loopLengthBeats, enabled: this.loopEnabled } : null;
            if (!useCompiled && (!nextSource || typeof loadSrcFn !== 'function')) {
                const pm = parseMeterBeatsPerBar(nextSource);
                if (pm !== null)
                    this.beatsPerBar = pm;
                this.lastScriptSource = nextSource;
                this.lastCompiledGraphJson = graphJson;
                return;
            }
            try {
                const parsedMeter = parseMeterBeatsPerBar(nextSource), barBeats = parsedMeter !== null ? parsedMeter : (this.beatsPerBar > 0.0 ? this.beatsPerBar : DEFAULT_BEATS_PER_BAR);
                const qBars = msg.quantized === false ? 0.0 : (typeof msg.quantizeBeats === 'number' ? Math.max(0.0, msg.quantizeBeats) / barBeats : (typeof msg.quantizeBars === 'number' ? Math.max(0.0, msg.quantizeBars) : null));
                const summaryJson = typeof loadGraphFn === 'function' && graphJson.length > 0
                    ? (qBars !== null && typeof loadGraphQFn === 'function' ? loadGraphQFn.call(rt, graphJson, nextSource, qBars) : loadGraphFn.call(rt, graphJson, nextSource))
                    : (typeof loadSrcFn === 'function' ? (qBars !== null && typeof loadSrcQFn === 'function' ? loadSrcQFn.call(rt, nextSource, qBars) : loadSrcFn.call(rt, nextSource)) : '');
                if (parsedMeter !== null)
                    this.beatsPerBar = parsedMeter;
                this.lastScriptSource = nextSource;
                this.lastCompiledGraphJson = useCompiled ? graphJson : '';
                this.lastSummaryJson = summaryJson;
                this.scriptReloadCount += 1;
                this._applyLoadedScriptSummary(summaryJson);
                if (this.isPlaying)
                    this._restoreExplicitLoop(explicitLoop);
                else {
                    this.hasExplicitLoop = false;
                    this.hasPrevSample = false;
                }
                rt.set_playing?.(this.isPlaying);
                if (!this.isPlaying && typeof rt.current_beat === 'function')
                    this.currentBeat = rt.current_beat();
                this._prewarmLinearMemoryViews();
                this._postScriptLoaded(summaryJson);
            }
            catch (err) {
                this.port.postMessage({ type: 'script_error', error: String(err) });
            }
        }
        _handleSetScheduleMsg(msg) {
            if (typeof msg.schedule === 'string' && msg.schedule === this.lastScheduleJson && this.currentSchedule) {
                this.port.postMessage({ type: 'schedule_updated' });
                return;
            }
            let parsedSched = null;
            try {
                parsedSched = typeof msg.schedule === 'string' ? JSON.parse(msg.schedule) : (msg.schedule ?? null);
                this.lastScheduleJson = typeof msg.schedule === 'string' ? msg.schedule : (msg.schedule ? JSON.stringify(msg.schedule) : '');
            }
            catch (err) {
                console.warn('[TonaRustWorklet] Failed to parse schedule JSON:', err);
                this.lastScheduleJson = '';
            }
            if (!this.isPlaying) {
                this.lastScheduledStep16 = -1;
                this._clearPendingSchedule();
            }
            if (parsedSched) {
                this.scheduleSyncCount += 1;
                if (typeof parsedSched.bpm === 'number' && parsedSched.bpm > 20.0)
                    this.bpm = parsedSched.bpm;
                const schedBpb = typeof parsedSched.beatsPerBar === 'number' ? parsedSched.beatsPerBar : (typeof parsedSched.beats_per_bar === 'number' ? parsedSched.beats_per_bar : 0.0);
                if (schedBpb > 0.0)
                    this.beatsPerBar = schedBpb;
                if (this.scriptEventCount === 0 && typeof parsedSched.totalBeats === 'number' && parsedSched.totalBeats > 0.0)
                    this.loopLengthBeats = parsedSched.totalBeats;
                if (this.isPlaying && this.currentSchedule !== null && this.currentBeat > 1e-4) {
                    this.pendingSchedule = parsedSched;
                    this.pendingScheduleSwapBeat = nextQuantizedBarBeat(this.currentBeat, this.beatsPerBar);
                }
                else {
                    this.currentSchedule = parsedSched;
                    this._clearPendingSchedule();
                }
                this.wasmRuntime?.set_schedule?.(this.lastScheduleJson);
                this.wasmRuntime?.set_playing?.(this.isPlaying);
            }
            else {
                this.currentSchedule = null;
                this._clearPendingSchedule();
            }
            this.port.postMessage({ type: 'schedule_updated', pendingBarSwapBeat: this.pendingScheduleSwapBeat });
        }
        _handleTransportMsg(msg) {
            const wasPlaying = this.isPlaying, nextPlaying = msg.playing ?? msg.isPlaying ?? msg.is_playing;
            if (nextPlaying !== undefined)
                this.isPlaying = Boolean(nextPlaying);
            if (typeof msg.outputLatencySec === 'number' && Number.isFinite(msg.outputLatencySec) && msg.outputLatencySec >= 0.0)
                this.outputLatencySec = msg.outputLatencySec;
            if (typeof msg.bpm === 'number' && msg.bpm > 20.0 && Math.abs(this.bpm - msg.bpm) >= 1e-6) {
                this.bpm = msg.bpm;
                this.wasmRuntime?.set_bpm?.(this.bpm);
            }
            const bpb = typeof msg.beatsPerBar === 'number' ? msg.beatsPerBar : (typeof msg.beats_per_bar === 'number' ? msg.beats_per_bar : 0.0);
            if (bpb > 0.0)
                this.beatsPerBar = bpb;
            const rawLoopStart = typeof msg.loop_start === 'number' ? msg.loop_start : (typeof msg.loopStart === 'number' ? msg.loopStart : undefined);
            const rawLoopEnd = typeof msg.loop_end === 'number' ? msg.loop_end : (typeof msg.loopEnd === 'number' ? msg.loopEnd : undefined);
            const rawLoopEnabled = typeof msg.loop_enabled === 'boolean' ? msg.loop_enabled : (typeof msg.loopEnabled === 'boolean' ? msg.loopEnabled : undefined);
            if (rawLoopStart !== undefined || rawLoopEnd !== undefined || rawLoopEnabled !== undefined) {
                this.hasExplicitLoop = true;
                if (rawLoopStart !== undefined)
                    this.loopStartBeat = Math.max(0.0, rawLoopStart);
                if (rawLoopEnd !== undefined) {
                    const span = rawLoopEnd - this.loopStartBeat;
                    if (span >= LOOP_DISABLE_SENTINEL_BEATS)
                        this.loopEnabled = false;
                    else if (span > 0.0)
                        this.loopLengthBeats = Math.max(MIN_LOOP_BEATS, span);
                }
                if (rawLoopEnabled !== undefined)
                    this.loopEnabled = rawLoopEnabled;
                this._syncRuntimeLoop();
            }
            const rawBeat = typeof msg.beat === 'number' ? msg.beat : (typeof msg.playhead_beat === 'number' ? msg.playhead_beat : undefined);
            const runtimeBeat = typeof this.wasmRuntime?.current_beat === 'function' ? this.wasmRuntime.current_beat() : this.currentBeat;
            if (typeof rawBeat === 'number' && Number.isFinite(rawBeat) && rawBeat >= 0.0 && (Math.abs(rawBeat - runtimeBeat) > 1e-3 || rawBeat <= 1e-3)) {
                this.currentBeat = rawBeat;
                this.lastScheduledStep16 = -1;
                if (rawBeat <= 1e-3) {
                    this.lastMomLufs = LUFS_SILENCE_FLOOR;
                    this.lastShortLufs = LUFS_SILENCE_FLOOR;
                }
                this.wasmRuntime?.seek_to_beat_warm?.(this.currentBeat, 0.25);
            }
            if (!this.isPlaying)
                this.lastScheduledStep16 = -1;
            if (!wasPlaying && this.isPlaying && this.currentBeat <= 1e-3) {
                this.lastMomLufs = LUFS_SILENCE_FLOOR;
                this.lastShortLufs = LUFS_SILENCE_FLOOR;
            }
            if (wasPlaying !== this.isPlaying)
                this.wasmRuntime?.set_playing?.(this.isPlaying);
            this._resetIdleTelemetry();
        }
        _ensureTakeChunkPool(chunkFrames) {
            const targetFrames = Math.max(128, Math.round(chunkFrames || DEFAULT_TAKE_CHUNK_FRAMES));
            if (this.takeChunkPoolL.length >= TAKE_CHUNK_POOL_SIZE && this.takeChunkFrames === targetFrames)
                return;
            this.takeChunkFrames = targetFrames;
            this.takeChunkPoolL = [];
            this.takeChunkPoolR = [];
            for (let i = 0; i < TAKE_CHUNK_POOL_SIZE; i++) {
                this.takeChunkPoolL.push(new Float32Array(targetFrames));
                this.takeChunkPoolR.push(new Float32Array(targetFrames));
            }
            this.takeChunkSlot = 0;
        }
        _nextAutoTakePath(trackId) {
            const clean = (trackId || 'rec').replace(/[^a-zA-Z0-9_-]/g, '_') || 'rec', next = (this.takeCounterByTrack.get(clean) ?? 0) + 1;
            this.takeCounterByTrack.set(clean, next);
            return `audio/rec/${clean}_take${next}.wav`;
        }
        _flushActiveTakeChunk(frames, isFinal) {
            const rec = this.activeTakeRecording;
            if (!rec || frames <= 0 || this.takeChunkPoolL.length === 0)
                return;
            const slot = this.takeChunkSlot, bufL = this.takeChunkPoolL[slot], bufR = this.takeChunkPoolR[slot], chunkSeq = this.takeChunkSeq;
            this.takeChunkSeq += 1;
            const payload = { type: 'take_recording_chunk', trackId: rec.trackId, takeName: rec.takeName, chunkSeq, frames, isFinal, sampleRate: this.sampleRate, pcmLeft: bufL, pcmRight: bufR };
            if (this.studioWorkerPort) {
                try {
                    this.studioWorkerPort.postMessage(payload);
                }
                catch (err) {
                    console.warn('[TonaRustWorklet] studioWorkerPort chunk post error:', err);
                }
            }
            const canTransfer = !isFinal && this.takeRecyclePoolL.length > 0 && this.takeRecyclePoolR.length > 0;
            if (canTransfer) {
                const repL = this.takeRecyclePoolL.pop(), repR = this.takeRecyclePoolR.pop();
                if (repL && repR) {
                    this.takeChunkPoolL[slot] = repL;
                    this.takeChunkPoolR[slot] = repR;
                    this.port.postMessage(payload, [bufL.buffer, bufR.buffer]);
                }
                else
                    this.port.postMessage(payload);
            }
            else
                this.port.postMessage(payload);
            this.takeChunkSlot = (slot + 1) % this.takeChunkPoolL.length;
            this.takeChunkCursor = 0;
        }
        _startActiveTakeCapture(cfg, countInCompleted, actualStartBeat, transportStarted = false) {
            const resolvedStart = typeof actualStartBeat === 'number' && Number.isFinite(actualStartBeat) ? Math.max(0.0, actualStartBeat) : cfg.startBeat;
            const inWindow = !cfg.autoPunch || (this.currentBeat >= cfg.punchInBeat && this.currentBeat < cfg.punchOutBeat);
            this.takeChunkSlot = 0;
            this.takeChunkCursor = 0;
            this.takeChunkSeq = 0;
            this.takeTotalFrames = 0;
            this.takeOverflowFrames = 0;
            this.activeTakeRecording = { trackId: cfg.trackId, takeName: cfg.takeName, startBeat: resolvedStart, latencyCompFrames: cfg.latencyCompFrames, autoPunch: cfg.autoPunch, punchInBeat: cfg.punchInBeat, punchOutBeat: cfg.punchOutBeat, inPunchWindow: inWindow, takeCycle: 1 };
            this._emitToPorts({ type: 'take_recording_started', trackId: cfg.trackId, takeName: cfg.takeName, startBeat: resolvedStart, chunkFrames: this.takeChunkFrames, poolSize: this.takeChunkPoolL.length, countInCompleted, autoPunch: cfg.autoPunch, transportStarted });
        }
        _restoreCountInMetronome() {
            this.countInClickFramesLeft = 0;
            this.countInLastClickBeat = -1;
            this.countInElapsedFrames = 0;
            this.countInRemainingFrames = 0;
            if (this.countInRestoreMetronome !== null) {
                this.metronomeEnabled = this.countInRestoreMetronome;
                this._applyRuntimeMetronome(this.metronomeEnabled, this.metronomeVolumeDb);
                this.countInRestoreMetronome = null;
            }
        }
        _renderPreRollCountInBlock(left, right, sr, beatsPerBar) {
            const clickEnabled = this.metronomeVolumeDb > MUTE_FLOOR_DB, baseGain = clickEnabled ? Math.pow(10.0, this.metronomeVolumeDb / 20.0) : 0.0;
            const beatsPerSample = (this.bpm / 60.0) / sr, barBeatsInt = Math.max(1, Math.round(beatsPerBar)), clickDur = Math.max(8, Math.round(COUNT_IN_CLICK_SEC * sr));
            const count = Math.min(left.length, this.countInRemainingFrames);
            for (let i = 0; i < count; i++) {
                const beatIdx = Math.floor(this.countInElapsedFrames * beatsPerSample + 1e-9);
                if (clickEnabled && beatIdx !== this.countInLastClickBeat) {
                    this.countInLastClickBeat = beatIdx;
                    this.countInClickFramesLeft = clickDur;
                    this.countInClickTotalFrames = clickDur;
                    this.countInClickPhase = 0.0;
                    const accent = beatIdx % barBeatsInt === 0;
                    this.countInClickFreqHz = accent ? COUNT_IN_ACCENT_HZ : COUNT_IN_BEAT_HZ;
                    this.countInClickGain = accent ? baseGain : baseGain * COUNT_IN_UPBEAT_SCALE;
                }
                if (this.countInClickFramesLeft > 0) {
                    const env = this.countInClickFramesLeft / this.countInClickTotalFrames, s = Math.sin(this.countInClickPhase) * this.countInClickGain * env * env;
                    left[i] += s;
                    if (right !== left)
                        right[i] += s;
                    this.countInClickPhase = (this.countInClickPhase + (TWO_PI * this.countInClickFreqHz) / sr) % TWO_PI;
                    this.countInClickFramesLeft -= 1;
                }
                this.countInElapsedFrames += 1;
            }
            this.countInRemainingFrames = Math.max(0, this.countInRemainingFrames - count);
            this.countInRemainingBeats = this.countInRemainingFrames * beatsPerSample;
        }
        _handleStartTakeRecording(msg) {
            if (this.activeTakeRecording !== null || this.pendingCountInTake !== null)
                return;
            const trackId = String(msg.trackId || this.armedInputTrackId || '').trim(), startBeat = Math.max(0.0, Number(msg.startBeat ?? this.currentBeat));
            const takeName = (typeof msg.takeName === 'string' ? msg.takeName.trim() : '') || this._nextAutoTakePath(trackId);
            this._ensureTakeChunkPool(Math.max(128, Number(msg.chunkFrames || DEFAULT_TAKE_CHUNK_FRAMES)));
            const latencyCompFrames = Math.max(0, Math.round(Number(msg.latencyCompFrames || 0))), autoPunch = Boolean(msg.autoPunch);
            const punchInBeat = typeof msg.punchInBeat === 'number' ? Math.max(0.0, msg.punchInBeat) : this.loopStartBeat;
            const punchOutBeat = typeof msg.punchOutBeat === 'number' && msg.punchOutBeat > punchInBeat ? msg.punchOutBeat : (punchInBeat + Math.max(MIN_LOOP_BEATS, this.loopLengthBeats));
            const countInBars = Math.max(0, Math.min(4, Math.round(Number(msg.countInBars || 0)))), beatsPerBar = Math.max(MIN_LOOP_BEATS, Number(msg.beatsPerBar || this.beatsPerBar || DEFAULT_BEATS_PER_BAR));
            const startedWhileStopped = !this.isPlaying, targetStart = autoPunch ? punchInBeat : startBeat;
            const cfg = { trackId, takeName, startBeat: targetStart, latencyCompFrames, autoPunch, punchInBeat, punchOutBeat, startedWhileStopped, beatsPerBar };
            if (countInBars > 0) {
                const sr = typeof gScope.sampleRate === 'number' && gScope.sampleRate > 0 ? gScope.sampleRate : (this.sampleRate || 48000);
                this.pendingCountInTake = cfg;
                this.countInRemainingBeats = countInBars * beatsPerBar;
                this.countInRemainingFrames = Math.max(1, Math.round((this.countInRemainingBeats * 60.0 / Math.max(20.0, this.bpm)) * sr));
                this.countInElapsedFrames = 0;
                this.countInLastClickBeat = -1;
                this.countInClickFramesLeft = 0;
                this.countInRestoreMetronome = this.metronomeEnabled;
                if (startedWhileStopped) {
                    this.currentBeat = targetStart;
                    this.lastScheduledStep16 = -1;
                    this.wasmRuntime?.set_playing?.(false);
                    this.wasmRuntime?.seek_to_beat_warm?.(targetStart, 0.0);
                }
                else if (!this.metronomeEnabled) {
                    this.metronomeEnabled = true;
                    this._applyRuntimeMetronome(true, this.metronomeVolumeDb);
                }
                this.port.postMessage({ type: 'take_count_in_started', trackId, countInBars, startBeat: targetStart, startedWhileStopped, remainingBeats: this.countInRemainingBeats });
                return;
            }
            this._startActiveTakeCapture(cfg, false);
        }
        _handleStopTakeRecording(msg) {
            if (this.pendingCountInTake !== null && this.activeTakeRecording === null) {
                const cancelled = this.pendingCountInTake;
                this.pendingCountInTake = null;
                this.countInRemainingBeats = 0.0;
                this._restoreCountInMetronome();
                this.port.postMessage({ type: 'take_count_in_cancelled', trackId: cancelled.trackId });
                return;
            }
            const rec = this.activeTakeRecording;
            if (!rec)
                return;
            const trackId = String(msg.trackId || rec.trackId || this.armedInputTrackId || '').trim(), startBeat = rec.startBeat, endBeat = Math.max(startBeat, Number(msg.endBeat ?? this.currentBeat));
            const takeName = String(msg.takeName || rec.takeName).trim() || this._nextAutoTakePath(trackId);
            const latencyCompFrames = Math.max(rec.latencyCompFrames, Math.max(0, Math.round(Number(msg.latencyCompFrames || 0)))), chunked = this.takeChunkSeq > 0;
            let pcmLeft = new Float32Array(0), pcmRight = new Float32Array(0), latencyCompApplied = false;
            if (chunked) {
                if (this.takeChunkCursor > 0)
                    this._flushActiveTakeChunk(this.takeChunkCursor, true);
            }
            else {
                const count = this.takeChunkCursor, trim = count > 1 ? Math.min(latencyCompFrames, count - 1) : 0;
                latencyCompApplied = trim > 0;
                const curL = this.takeChunkPoolL[this.takeChunkSlot], curR = this.takeChunkPoolR[this.takeChunkSlot];
                pcmLeft = count > trim && curL ? curL.slice(trim, count) : new Float32Array(0);
                pcmRight = count > trim && curR ? curR.slice(trim, count) : new Float32Array(0);
                if (pcmLeft.length > 0) {
                    const hasStereo = pcmRight.length === pcmLeft.length && pcmRight.length > 0, channels = hasStereo ? 2 : 1, interleaved = hasStereo ? new Float32Array(pcmLeft.length * 2) : pcmLeft;
                    if (hasStereo) {
                        for (let i = 0; i < pcmLeft.length; i++) {
                            interleaved[i * 2] = pcmLeft[i];
                            interleaved[i * 2 + 1] = pcmRight[i];
                        }
                    }
                    const aliases = takeName.endsWith('.wav') ? [takeName] : [takeName, `${takeName}.wav`], base = takeName.split('/').pop() || takeName;
                    if (base !== takeName)
                        aliases.push(base);
                    if (trackId && trackId !== takeName)
                        aliases.push(trackId, `${trackId}.wav`);
                    this._registerSampleAliases(aliases, interleaved, this.sampleRate, channels);
                }
            }
            const totalFrames = this.takeTotalFrames, chunkCount = this.takeChunkSeq, overflowFrames = this.takeOverflowFrames;
            this.takeChunkCursor = 0;
            this.takeChunkSeq = 0;
            this.takeTotalFrames = 0;
            this.takeOverflowFrames = 0;
            this.activeTakeRecording = null;
            this._emitToPorts({ type: 'take_recording_stopped', trackId, takeName, startBeat, endBeat, sampleRate: this.sampleRate, pcmLeft, pcmRight, chunked, chunkCount, totalFrames, latencyCompFrames, latencyCompApplied, overflowFrames });
        }
        _emitSessionState() {
            if (this.wasmRuntime)
                this._emitToPorts({ type: 'session_state_updated', sessionStateJson: this.wasmRuntime.session_state_json?.() });
        }
        _dispatchLiveSessionMessage(msg) {
            const bridge = gScope.TonaLiveSessionBridge;
            if (!bridge)
                return false;
            if (!this.punchInPadTracker)
                this.punchInPadTracker = new bridge.IndependentPunchInPadTracker();
            const outcome = bridge.dispatchLiveSessionWorkletCommand(this.wasmRuntime, msg, this.punchInPadTracker);
            if (!outcome.handled)
                return false;
            if (outcome.eventType === 'punch_in_pads_updated') {
                this.activePunchInPads.clear();
                if (outcome.activePadSlugs) {
                    for (const slug of outcome.activePadSlugs)
                        this.activePunchInPads.add(slug);
                }
                this._emitToPorts({ type: 'punch_in_pads_updated', activePadCount: outcome.activePadCount ?? this.activePunchInPads.size, activePadSlugs: outcome.activePadSlugs ?? Array.from(this.activePunchInPads), activePadMask: outcome.activePadMask ?? this.punchInPadTracker.bitmask() });
            }
            else if (outcome.eventType === 'section_morph_started')
                this._emitToPorts({ type: 'section_morph_started', sectionName: outcome.sectionName ?? bridge.resolveSectionRefFromMsg(msg), morphBars: outcome.morphBars ?? Math.max(0.25, Number(msg.morphBars ?? msg.morph_bars ?? 4.0)), durationBeats: outcome.durationBeats, sessionStateJson: outcome.sessionStateJson });
            else if (outcome.eventType === 'session_recording_stopped')
                this._emitToPorts({ type: 'session_recording_stopped', recordingArmed: false, recordedSpansJson: outcome.recordedSpansJson ?? '[]', sessionStateJson: outcome.sessionStateJson });
            else if (outcome.eventType === 'session_state_updated')
                this._emitToPorts({ type: 'session_state_updated', sessionStateJson: outcome.sessionStateJson });
            else if (outcome.eventType === 'fx_error')
                this.port.postMessage({ type: 'fx_error', error: outcome.error ?? 'Live session command failed' });
            return true;
        }
        _handleInputRoutingMsg(msg) {
            if (typeof msg.channelCount === 'number' && Number.isFinite(msg.channelCount) && msg.channelCount >= 1) {
                this.inputChannelCount = Math.max(1, Math.min(MAX_INPUT_CHANNELS, Math.round(msg.channelCount)));
                this.hasExplicitInputChannelCount = true;
            }
            if (typeof msg.inputRoute === 'string' && msg.inputRoute.trim()) {
                const p = parseInputRoutePacked(msg.inputRoute);
                if (p >= 0) {
                    this.inputRoutePacked = p;
                    this.inputRouteSpec = msg.inputRoute.trim();
                }
            }
            if (msg.trackRoutes !== undefined) {
                this.trackInputRouteMap.clear();
                let rawMap = msg.trackRoutes;
                if (typeof rawMap === 'string' && rawMap.trim()) {
                    try {
                        rawMap = JSON.parse(rawMap);
                    }
                    catch (err) {
                        console.warn('[TonaRustWorklet] Invalid trackRoutes JSON:', err);
                        rawMap = null;
                    }
                }
                if (rawMap && typeof rawMap === 'object' && !Array.isArray(rawMap)) {
                    for (const [tid, spec] of Object.entries(rawMap)) {
                        const k = tid.trim(), p = parseInputRoutePacked(spec);
                        if (k && p >= 0)
                            this.trackInputRouteMap.set(k, p);
                    }
                }
            }
            this.port.postMessage({ type: 'input_routing_updated', channelCount: this.inputChannelCount, inputRoute: this.inputRouteSpec, leftChannel: (this.inputRoutePacked & 0xff) + 1, rightChannel: ((this.inputRoutePacked >>> 8) & 0xff) + 1, isMono: (this.inputRoutePacked & 0x10000) !== 0 });
        }
        _handleMessage(rawMsg) {
            let msg = null;
            if (typeof rawMsg === 'string') {
                try {
                    const parsed = JSON.parse(rawMsg);
                    if (parsed && typeof parsed === 'object')
                        msg = parsed;
                }
                catch (err) {
                    console.warn('[TonaRustWorklet] Failed to parse worklet message JSON:', err);
                    return;
                }
            }
            else if (rawMsg && typeof rawMsg === 'object')
                msg = rawMsg;
            if (!msg)
                return;
            const msgKind = typeof msg.type === 'string' && msg.type ? msg.type : (typeof msg.cmd === 'string' ? msg.cmd : '');
            switch (msgKind) {
                case 'attach_studio_worker_port': {
                    const np = msg.port;
                    if (np && typeof np.postMessage === 'function') {
                        this.studioWorkerPort = np;
                        np.onmessage = (ev) => this._handleMessage(ev.data);
                        np.start?.();
                    }
                    break;
                }
                case 'init_wasm':
                case 'init_wasm_runtime':
                    this._initWasm(msg);
                    break;
                case 'load_script':
                    this._handleLoadScriptMsg(msg);
                    break;
                case 'compiled_worklet_script':
                    this._handleCompiledWorkletScriptMsg(msg);
                    break;
                case 'set_schedule':
                    this._handleSetScheduleMsg(msg);
                    break;
                case 'set_playing':
                case 'transport':
                case 'sync_transport':
                case 'set_transport':
                    this._handleTransportMsg(msg);
                    break;
                case 'seek_to_beat':
                case 'seek_to_beat_warm':
                case 'jump_to_section': {
                    this._resetIdleTelemetry();
                    const tb = Math.max(0.0, Number(msg.targetBeat ?? msg.beat ?? 0.0));
                    if (tb <= 1e-3) {
                        this.lastMomLufs = LUFS_SILENCE_FLOOR;
                        this.lastShortLufs = LUFS_SILENCE_FLOOR;
                    }
                    if (Math.abs(tb - this.currentBeat) > 1e-3 || !this.isPlaying || tb <= 1e-3) {
                        if (this.isPlaying && this.hasPrevSample) {
                            this.seekSmoothFromL = this.prevSampleL;
                            this.seekSmoothFromR = this.prevSampleR;
                            this.seekSmoothPos = 0;
                            this.seekSmoothTotal = 256;
                        }
                        this.currentBeat = tb;
                        this.lastScheduledStep16 = -1;
                        this.wasmRuntime?.seek_to_beat_warm?.(this.currentBeat, Number(msg.preRollBeats ?? 0.25));
                    }
                    break;
                }
                case 'reset_loudness_meter':
                    this.wasmRuntime?.reset_loudness_meter?.();
                    this.lastMomLufs = LUFS_SILENCE_FLOOR;
                    this.lastShortLufs = LUFS_SILENCE_FLOOR;
                    this._resetIdleTelemetry();
                    break;
                case 'set_output_latency':
                    if (typeof msg.outputLatencySec === 'number' && Number.isFinite(msg.outputLatencySec))
                        this.outputLatencySec = Math.max(0.0, msg.outputLatencySec);
                    break;
                case 'morph_to_section': {
                    this._resetIdleTelemetry();
                    if (!this._dispatchLiveSessionMessage(msg)) {
                        const tb = Math.max(0.0, Number(msg.targetBeat ?? msg.beat ?? 0.0));
                        if (Math.abs(tb - this.currentBeat) > 1e-3 || !this.isPlaying) {
                            this.currentBeat = tb;
                            this.lastScheduledStep16 = -1;
                            this.wasmRuntime?.seek_to_beat_warm?.(this.currentBeat, Number(msg.preRollBeats ?? 0.25));
                        }
                    }
                    break;
                }
                case 'launch_clip_slot':
                case 'launch_scene':
                case 'back_to_arrangement':
                    this._resetIdleTelemetry();
                    this._dispatchLiveSessionMessage(msg);
                    break;
                case 'stop_clip_track':
                case 'set_launch_quantize':
                case 'set_follow_action':
                case 'set_session_recording_armed':
                    this._dispatchLiveSessionMessage(msg);
                    break;
                case 'set_node_parameter':
                case 'set_param': {
                    const nn = String(msg.nodeName || msg.nodeId || 'master'), pn = String(msg.paramName || msg.paramId || '');
                    if (this.wasmRuntime && pn) {
                        this.paramUpdateCount += 1;
                        this.wasmRuntime.set_node_parameter(nn, pn, Number(msg.value || 0.0));
                    }
                    break;
                }
                case 'set_selected_track': {
                    const tn = String(msg.trackName || msg.trackId || '').trim();
                    if (tn)
                        this.wasmRuntime?.set_selected_telemetry_track?.(tn);
                    break;
                }
                case 'set_track_solo': {
                    const tn = String(msg.trackName || msg.trackId || '').trim(), solo = Boolean(msg.solo);
                    if (this.wasmRuntime && tn) {
                        this.paramUpdateCount += 1;
                        if (typeof this.wasmRuntime.set_track_solo === 'function')
                            this.wasmRuntime.set_track_solo(tn, solo);
                        else
                            this.wasmRuntime.set_node_parameter(tn, 'solo', solo ? 1.0 : 0.0);
                    }
                    break;
                }
                case 'set_metronome': {
                    const en = Boolean(msg.enabled);
                    if (typeof msg.volumeDb === 'number' && Number.isFinite(msg.volumeDb))
                        this.metronomeVolumeDb = msg.volumeDb;
                    if (this.countInRestoreMetronome !== null) {
                        this.countInRestoreMetronome = en;
                        if (!this.pendingCountInTake?.startedWhileStopped)
                            this._applyRuntimeMetronome(true, this.metronomeVolumeDb);
                    }
                    else {
                        this.metronomeEnabled = en;
                        this._applyRuntimeMetronome(en, this.metronomeVolumeDb);
                    }
                    break;
                }
                case 'set_calibration_test_tone':
                    this.wasmRuntime?.set_calibration_test_tone?.(Boolean(msg.enabled), Number(msg.frequencyHz || 440.0), typeof msg.levelDb === 'number' ? msg.levelDb : -12.0);
                    break;
                case 'set_punch_in_pad':
                case 'trigger_punch_in_fx':
                    if (!this._dispatchLiveSessionMessage(msg) && this.wasmRuntime) {
                        const slug = String(msg.fxSlug ?? msg.padId ?? msg.fx ?? '').trim();
                        if (slug)
                            this.wasmRuntime.trigger_punch_in_fx(slug, Boolean(msg.active), Number(msg.intensity ?? 0.75));
                    }
                    break;
                case 'set_bpm': {
                    const nb = Number(msg.bpm || 120.0);
                    if (Math.abs(this.bpm - nb) >= 1e-6 || !this.wasmRuntime) {
                        this.bpm = nb;
                        this.wasmRuntime?.set_bpm?.(this.bpm);
                    }
                    break;
                }
                case 'set_loop': {
                    this.hasExplicitLoop = true;
                    const ns = Math.max(0.0, Number(msg.startBeat || 0.0)), rawLen = Number(msg.lengthBeats || 16.0), isSentinelOff = !Number.isFinite(rawLen) || rawLen >= LOOP_DISABLE_SENTINEL_BEATS;
                    const nextEnabled = typeof msg.enabled === 'boolean' ? msg.enabled : (typeof msg.loopEnabled === 'boolean' ? msg.loopEnabled : !isSentinelOff);
                    const nl = isSentinelOff ? (this.loopLengthBeats > 0.0 && this.loopLengthBeats < LOOP_DISABLE_SENTINEL_BEATS ? this.loopLengthBeats : 16.0) : Math.max(MIN_LOOP_BEATS, rawLen);
                    if (Math.abs(this.loopStartBeat - ns) >= 1e-6 || Math.abs(this.loopLengthBeats - nl) >= 1e-6 || this.loopEnabled !== nextEnabled || !this.wasmRuntime) {
                        const prevBeat = this.currentBeat;
                        this.loopStartBeat = ns;
                        this.loopLengthBeats = nl;
                        this.loopEnabled = nextEnabled;
                        this._syncRuntimeLoop();
                        if (nextEnabled) {
                            this.currentBeat = wrapBeatAfterLoopEnd(prevBeat, ns, nl);
                            if (prevBeat >= ns + nl && typeof this.wasmRuntime?.current_beat === 'function')
                                this.currentBeat = this.wasmRuntime.current_beat();
                        }
                        else
                            this.currentBeat = Math.max(0.0, prevBeat);
                    }
                    break;
                }
                case 'play_note':
                    this.wasmRuntime?.play_note?.(String(msg.noteName || 'C4'), Number(msg.durationSec || 0.35), String(msg.waveform || 'sawtooth'), Number(msg.velocity || 0.85));
                    break;
                case 'note_off': {
                    const n = String(msg.noteName ?? msg.note ?? msg.pitch ?? '').trim(), tgt = String(msg.instrumentId ?? msg.instrument_id ?? msg.trackId ?? msg.track_id ?? msg.waveform ?? '').trim();
                    if (n && this.wasmRuntime) {
                        if (tgt)
                            this.wasmRuntime.note_off_scoped?.(n, tgt);
                        else
                            this.wasmRuntime.note_off?.(n, undefined);
                    }
                    break;
                }
                case 'play_drum': {
                    const dt = String(msg.drumType || '').trim();
                    if (dt)
                        this.wasmRuntime?.play_drum?.(dt, Number(msg.velocity || 0.85));
                    break;
                }
                case 'preview_instrument': {
                    const slug = String(msg.slug ?? msg.instrument_id ?? msg.instrumentId ?? msg.waveform ?? '').trim();
                    if (slug) {
                        this._resetIdleTelemetry();
                        const note = String(msg.note ?? msg.noteName ?? msg.note_name ?? 'C4').trim() || 'C4', vel = Number(msg.velocity ?? 0.85), dur = Number(msg.durationSec ?? msg.duration_sec ?? 0.5);
                        if (typeof this.wasmRuntime?.preview_instrument === 'function')
                            this.wasmRuntime.preview_instrument(slug, note, vel, dur);
                        else
                            this.wasmRuntime?.play_note?.(note, dur, slug, vel);
                    }
                    break;
                }
                case 'preview_sample': {
                    const sn = String(msg.sampleName ?? msg.sample ?? '').trim();
                    if (sn) {
                        this._resetIdleTelemetry();
                        const dur = Math.max(0.05, Math.min(4.0, Number(msg.maxDurationSec ?? msg.durationSec ?? 4.0) || 4.0));
                        if (typeof this.wasmRuntime?.preview_sample === 'function')
                            this.wasmRuntime.preview_sample(sn, dur);
                        else
                            this.wasmRuntime?.play_sample_slice?.(sn, buildSliceParamBlock(0, 1, 0.0, 1.0, dur, 0.0, 18000.0, 0.707, 0.85, 1), false, 'lowpass');
                    }
                    break;
                }
                case 'play_sample_slice':
                    this.wasmRuntime?.play_sample_slice?.(String(msg.sampleName || ''), buildSliceParamBlock(Number(msg.sliceIndex || 0), Number(msg.sliceCount || 16), Number(msg.startRatio || 0.0), Number(msg.endRatio || 1.0), Number(msg.durationSec || 0.25), Number(msg.pitchSemitones || 0.0), Number(msg.cutoffHz || 6500.0), Number(msg.resonanceQ || 1.5), Number(msg.velocity || 0.9), Number(msg.repeatCount || 1)), Boolean(msg.isReversed), String(msg.filterType || 'lowpass'));
                    break;
                case 'set_synth_params':
                    this.wasmRuntime?.set_synth_params?.(Number(msg.attackMs || 10.0), Number(msg.decayMs || 180.0), Number(msg.sustain || 0.7), Number(msg.releaseMs || 250.0), Number(msg.drive || 0.1), Number(msg.reverbMix || 0.15));
                    break;
                case 'load_sample_pcm':
                    if (msg.sampleName && (msg.pcm instanceof Float32Array || Array.isArray(msg.pcm))) {
                        const pcmArr = msg.pcm instanceof Float32Array ? msg.pcm : new Float32Array(msg.pcm), sr = Number(msg.sampleRate || 48000), ch = Number(msg.channels || 1), key = String(msg.sampleName).trim(), clean = key.replace(/^@/, ''), baseKey = clean.split('/').pop() || clean;
                        const aliases = Array.isArray(msg.aliases) ? [key, baseKey, `audio/${baseKey}`, `@samples/${baseKey}`, ...msg.aliases.map(String)] : [key, baseKey, `audio/${baseKey}`, `@samples/${baseKey}`];
                        for (const a of aliases)
                            TonaRustAudioWorkletProcessor.registerCustomSamplePath(a);
                        this._registerSampleAliases(aliases, pcmArr, sr, ch);
                    }
                    break;
                case 'arm_input': {
                    const armed = Boolean(msg.armed), trackId = String(msg.trackId || '').trim();
                    this.armedInputTrackId = armed ? trackId : '';
                    this.port.postMessage({ type: 'input_armed', trackId, armed });
                    break;
                }
                case 'set_input_routing':
                    this._handleInputRoutingMsg(msg);
                    break;
                case 'set_input_monitoring': {
                    this.inputMonitoringEnabled = Boolean(msg.enabled);
                    if (typeof msg.gain === 'number' && Number.isFinite(msg.gain))
                        this.inputMonitorGain = Math.max(0.0, Math.min(2.0, msg.gain));
                    this.port.postMessage({ type: 'input_monitoring_updated', enabled: this.inputMonitoringEnabled, gain: this.inputMonitorGain });
                    break;
                }
                case 'return_take_chunk_buffer':
                    if (msg.pcmLeft instanceof Float32Array && msg.pcmRight instanceof Float32Array && msg.pcmLeft.length === this.takeChunkFrames && msg.pcmRight.length === this.takeChunkFrames && this.takeRecyclePoolL.length < TAKE_CHUNK_POOL_SIZE) {
                        this.takeRecyclePoolL.push(msg.pcmLeft);
                        this.takeRecyclePoolR.push(msg.pcmRight);
                    }
                    break;
                case 'start_take_recording':
                    this._handleStartTakeRecording(msg);
                    break;
                case 'stop_take_recording':
                    this._handleStopTakeRecording(msg);
                    break;
                case 'load_wasm_plugin':
                case 'unload_wasm_plugin':
                case 'set_wasm_plugin_param':
                case 'set_wasm_plugin_bypass':
                case 'reset_wasm_plugin':
                case 'list_wasm_plugins': {
                    const api = gScope.TonaWasmDspPluginHost;
                    if (!api)
                        break;
                    if (!this.wasmPluginHost)
                        this.wasmPluginHost = new api.Host(typeof gScope.sampleRate === 'number' && gScope.sampleRate > 0 ? gScope.sampleRate : (this.sampleRate || 48000), 128);
                    const out = api.dispatchWasmPluginWorkletCommand(this.wasmPluginHost, msg);
                    if (out.handled && out.eventType)
                        this._emitToPorts({ type: out.eventType, ok: out.ok, plugin: out.plugin, plugins: out.plugins, error: out.error });
                    break;
                }
                default: break;
            }
        }
        _commitPendingSchedule() { if (!this.pendingSchedule)
            return; this.currentSchedule = this.pendingSchedule; this._clearPendingSchedule(); }
        _advanceScheduleForBlock(blockFrames) {
            if (!this.currentSchedule || !this.wasmRuntime || this.scriptEventCount > 0)
                return;
            const sr = typeof gScope.sampleRate === 'number' && gScope.sampleRate > 0 ? gScope.sampleRate : (this.sampleRate || 48000);
            const totalBeats = Math.max(MIN_LOOP_BEATS, Number(this.currentSchedule.totalBeats || this.loopLengthBeats || 16.0)), totalSteps16 = Math.max(4, Math.round(totalBeats * 4)), step16 = Math.floor(this.currentBeat * 4.0) % totalSteps16;
            const stepsPerBar = Math.max(1, Math.round((this.beatsPerBar > 0.0 ? this.beatsPerBar : DEFAULT_BEATS_PER_BAR) * 4.0));
            if (this.pendingSchedule && (this.currentBeat >= this.pendingScheduleSwapBeat - 1e-4 || (step16 !== this.lastScheduledStep16 && step16 % stepsPerBar === 0)))
                this._commitPendingSchedule();
            if (step16 !== this.lastScheduledStep16) {
                this.lastScheduledStep16 = step16;
                for (const drum of Array.isArray(this.currentSchedule.drums) ? this.currentSchedule.drums : []) {
                    const steps = drum && Array.isArray(drum.steps) ? drum.steps : [];
                    if (!drum || drum.muted || (drum.gain !== undefined && drum.gain <= 0.0005) || steps.length === 0)
                        continue;
                    const cell = steps[step16 % steps.length], voice = String(drum.voice || drum.instrumentId || '').trim();
                    if (cell && cell.active && voice && typeof this.wasmRuntime.play_drum === 'function')
                        this.wasmRuntime.play_drum(voice, Math.min(1.0, Number(cell.velocity || 0.85) * Number(drum.gain ?? 1.0)));
                }
                for (const synth of Array.isArray(this.currentSchedule.synths) ? this.currentSchedule.synths : []) {
                    const steps = synth && Array.isArray(synth.steps) ? synth.steps : [];
                    if (!synth || synth.muted || (synth.gain !== undefined && synth.gain <= 0.0005) || steps.length === 0)
                        continue;
                    const spe = Math.max(1, Number(synth.stepsPerElem || 1));
                    if (step16 % spe !== 0)
                        continue;
                    const st = steps[Math.floor(step16 / spe) % steps.length];
                    if (st && !st.isRest && !st.isTie && Array.isArray(st.notes) && typeof this.wasmRuntime.play_note === 'function') {
                        const vel = Math.min(1.0, Number(st.velocity || 0.85) * Number(synth.gain ?? 1.0)), dur = Number(st.durationSec || 0.25), wf = String(synth.waveform || 'sawtooth');
                        for (const note of st.notes)
                            this.wasmRuntime.play_note(String(note), dur, wf, vel);
                    }
                }
                for (const chop of Array.isArray(this.currentSchedule.samplers) ? this.currentSchedule.samplers : []) {
                    const steps = chop && Array.isArray(chop.steps) ? chop.steps : [];
                    if (!chop || chop.muted || (chop.gain !== undefined && chop.gain <= 0.0005) || steps.length === 0)
                        continue;
                    const st = steps[step16 % steps.length];
                    if (st && !st.isRest && typeof this.wasmRuntime.play_sample_slice === 'function') {
                        this.wasmRuntime.play_sample_slice(String(chop.sampleName || ''), buildSliceParamBlock(Number(st.sliceIndex || 0), Number(chop.sliceCount || 16), Number(chop.startRatio || 0.0), Number(chop.endRatio || 1.0), 0.25, Number(chop.pitchSemitones || 0.0) + Number(st.pitchSemitones || 0.0), Number(chop.cutoffHz || 6500.0), Number(chop.resonanceQ || 1.5), Math.min(1.0, Number(st.velocity || 0.9) * Number(chop.gain ?? 1.0)), Number(st.repeat || 1)), Boolean(st.isReversed), String(chop.filterType || 'lowpass'));
                    }
                }
            }
            const nextBeat = this.currentBeat + (blockFrames / sr) * (this.bpm / 60.0);
            if (this.loopEnabled !== false && this.loopLengthBeats > 0.0) {
                const ls = Math.max(0.0, this.loopStartBeat || 0.0), ll = Math.max(MIN_LOOP_BEATS, this.loopLengthBeats);
                if (nextBeat >= ls + ll) {
                    this._commitPendingSchedule();
                    this.currentBeat = wrapBeatAfterLoopEnd(nextBeat, ls, ll);
                }
                else
                    this.currentBeat = nextBeat;
            }
            else {
                if (nextBeat >= totalBeats && this.currentBeat < totalBeats)
                    this._commitPendingSchedule();
                this.currentBeat = nextBeat;
            }
        }
        _captureTakeInputBlock(inCh0, inCh1, totalIn) {
            if (this.takeChunkPoolL.length === 0 || totalIn <= 0)
                return;
            let offset = 0;
            while (offset < totalIn) {
                const curL = this.takeChunkPoolL[this.takeChunkSlot], curR = this.takeChunkPoolR[this.takeChunkSlot];
                const avail = curL.length - this.takeChunkCursor, remain = totalIn - offset, toCopy = remain <= avail ? remain : avail;
                if (offset === 0 && toCopy === totalIn && inCh0.length === totalIn && inCh1.length === totalIn) {
                    curL.set(inCh0, this.takeChunkCursor);
                    curR.set(inCh1, this.takeChunkCursor);
                }
                else {
                    for (let i = 0; i < toCopy; i++) {
                        const srcIdx = offset + i;
                        curL[this.takeChunkCursor + i] = srcIdx < inCh0.length ? inCh0[srcIdx] : 0.0;
                        curR[this.takeChunkCursor + i] = srcIdx < inCh1.length ? inCh1[srcIdx] : 0.0;
                    }
                }
                this.takeChunkCursor += toCopy;
                this.takeTotalFrames += toCopy;
                offset += toCopy;
                if (this.takeChunkCursor >= curL.length)
                    this._flushActiveTakeChunk(this.takeChunkCursor, false);
            }
        }
        _rollAutoPunchCycle(rec) {
            if (this.takeChunkCursor > 0)
                this._flushActiveTakeChunk(this.takeChunkCursor, true);
            const finishedName = rec.takeName, finishedCycle = rec.takeCycle, totalFrames = this.takeTotalFrames, chunkCount = this.takeChunkSeq;
            this.takeChunkCursor = 0;
            this.takeChunkSeq = 0;
            this.takeTotalFrames = 0;
            this.takeOverflowFrames = 0;
            this._emitToPorts({ type: 'take_recording_stopped', trackId: rec.trackId, takeName: finishedName, startBeat: rec.punchInBeat, endBeat: rec.punchOutBeat, sampleRate: this.sampleRate, chunked: true, chunkCount, totalFrames, latencyCompFrames: rec.latencyCompFrames, latencyCompApplied: false, overflowFrames: 0, autoPunchCycle: finishedCycle, autoContinue: this.loopEnabled });
            if (this.loopEnabled) {
                rec.takeCycle += 1;
                rec.takeName = this._nextAutoTakePath(rec.trackId);
                rec.inPunchWindow = true;
            }
            else {
                rec.inPunchWindow = false;
                this.activeTakeRecording = null;
            }
        }
        process(inputs, outputs) {
            const output = outputs[0];
            if (!output || output.length === 0)
                return true;
            const left = output[0], right = output.length > 1 ? output[1] : output[0];
            const sr = typeof gScope.sampleRate === 'number' && gScope.sampleRate > 0 ? gScope.sampleRate : (this.sampleRate || 48000);
            const inBus = inputs.length > 0 ? inputs[0] : undefined, hwCh = inBus ? inBus.length : 0;
            let inFrames = 0;
            if (inBus) {
                for (let c = 0; c < hwCh; c++) {
                    const chBuf = inBus[c];
                    if (chBuf && chBuf.length > 0) {
                        inFrames = chBuf.length;
                        break;
                    }
                }
            }
            let inCh0 = null, inCh1 = null;
            if (inFrames > 0 && inBus) {
                if (this.zeroInputScratch.length < inFrames)
                    this.zeroInputScratch = new Float32Array(inFrames);
                const routeTid = this.activeTakeRecording ? this.activeTakeRecording.trackId : this.armedInputTrackId;
                const routePacked = (routeTid ? this.trackInputRouteMap.get(routeTid) : undefined) ?? this.inputRoutePacked;
                const selL = routePacked & 0xff, selR = (routePacked >>> 8) & 0xff, isMonoRoute = (routePacked & 0x10000) !== 0;
                const capCh = this.hasExplicitInputChannelCount && this.inputChannelCount < hwCh ? this.inputChannelCount : hwCh;
                const chL = selL < capCh ? inBus[selL] : undefined, chR = selR < capCh ? inBus[selR] : undefined;
                inCh0 = chL && chL.length > 0 ? chL : this.zeroInputScratch;
                inCh1 = isMonoRoute ? inCh0 : (chR && chR.length > 0 ? chR : (selL === 0 && selR === 1 && hwCh === 1 && (!this.hasExplicitInputChannelCount || this.inputChannelCount >= 2) ? inCh0 : this.zeroInputScratch));
            }
            const pendingPreRoll = this.pendingCountInTake, prevBeat = this.currentBeat, renderStartMs = nowPerfMs();
            if (this.activeTakeRecording && !pendingPreRoll) {
                const rec = this.activeTakeRecording;
                if (rec.autoPunch && !rec.inPunchWindow && this.currentBeat >= rec.punchInBeat && this.currentBeat < rec.punchOutBeat)
                    rec.inPunchWindow = true;
                if (rec.inPunchWindow && inCh0 && inCh1)
                    this._captureTakeInputBlock(inCh0, inCh1, inFrames);
            }
            if (this.wasmRuntime) {
                if (this.isPlaying)
                    this._advanceScheduleForBlock(left.length);
                if (typeof this.wasmRuntime.render_planar_in_place === 'function' && typeof this.wasmRuntime.planar_left_ptr === 'function' && typeof this.wasmRuntime.planar_right_ptr === 'function' && this.wasmMemory) {
                    const rendered = this.wasmRuntime.render_planar_in_place(left.length);
                    if (rendered > 0) {
                        const rawBuf = this.wasmMemory.buffer, leftPtr = this.wasmRuntime.planar_left_ptr(), rightPtr = this.wasmRuntime.planar_right_ptr();
                        if (rawBuf !== this.cachedWasmBuf || leftPtr !== this.cachedLeftPtr || rightPtr !== this.cachedRightPtr || rendered !== this.cachedPlanarFrames || !this.cachedLeftView || !this.cachedRightView) {
                            this.cachedWasmBuf = rawBuf;
                            this.cachedLeftPtr = leftPtr;
                            this.cachedRightPtr = rightPtr;
                            this.cachedPlanarFrames = rendered;
                            this.cachedLeftView = new Float32Array(rawBuf, leftPtr, rendered);
                            this.cachedRightView = new Float32Array(rawBuf, rightPtr, rendered);
                        }
                        if (rendered === left.length) {
                            left.set(this.cachedLeftView);
                            if (right !== left)
                                right.set(this.cachedRightView);
                        }
                        else {
                            for (let i = 0; i < rendered; i++) {
                                left[i] = this.cachedLeftView[i];
                                if (right !== left)
                                    right[i] = this.cachedRightView[i];
                            }
                            for (let i = rendered; i < left.length; i++) {
                                left[i] = 0.0;
                                if (right !== left)
                                    right[i] = 0.0;
                            }
                        }
                    }
                    else {
                        left.fill(0.0);
                        if (right !== left)
                            right.fill(0.0);
                    }
                }
                else
                    this.wasmRuntime.render_planar_block(left, right);
                if (this.isPlaying && typeof this.wasmRuntime.bpm === 'function') {
                    const rtBpm = this.wasmRuntime.bpm();
                    if (rtBpm > 20.0)
                        this.bpm = rtBpm;
                }
                if (this.isPlaying && this.scriptEventCount > 0 && typeof this.wasmRuntime.current_beat === 'function')
                    this.currentBeat = this.wasmRuntime.current_beat();
            }
            else if (this.sharedRingLeft && this.sharedRingRight && this.sharedIndices && this.isPlaying)
                drainSharedAudioRingBlock(this.sharedIndices, this.sharedRingLeft, this.sharedRingRight, left, right);
            else {
                left.fill(0.0);
                right.fill(0.0);
                if (this.isPlaying) {
                    const nextBeat = this.currentBeat + (left.length / sr) * (this.bpm / 60.0);
                    this.currentBeat = this.loopEnabled && this.loopLengthBeats > 0.0 ? wrapBeatAfterLoopEnd(nextBeat, this.loopStartBeat, this.loopLengthBeats) : nextBeat;
                }
            }
            const budgetMs = left.length > 0 ? (left.length / sr) * 1000.0 : 0.0, rawCpu = budgetMs > 0.0 ? Math.min(100.0, Math.max(0.0, ((nowPerfMs() - renderStartMs) / budgetMs) * 100.0)) : 0.0;
            this.smoothedCpuPercent = this.isPlaying ? (this.smoothedCpuPercent * 0.85 + rawCpu * 0.15) : (this.smoothedCpuPercent * 0.5 < 0.05 ? 0.0 : this.smoothedCpuPercent * 0.5);
            if (pendingPreRoll) {
                let done = false;
                if (pendingPreRoll.startedWhileStopped) {
                    this._renderPreRollCountInBlock(left, right, sr, pendingPreRoll.beatsPerBar);
                    done = this.countInRemainingFrames <= 0;
                }
                else {
                    this.countInRemainingBeats -= (left.length / sr) * (this.bpm / 60.0);
                    done = this.countInRemainingBeats <= 1e-6;
                }
                if (done) {
                    this.pendingCountInTake = null;
                    this.countInRemainingBeats = 0.0;
                    this._restoreCountInMetronome();
                    if (pendingPreRoll.startedWhileStopped) {
                        this.currentBeat = pendingPreRoll.startBeat;
                        this.lastScheduledStep16 = -1;
                        this.isPlaying = true;
                        this.wasmRuntime?.seek_to_beat_warm?.(pendingPreRoll.startBeat, 0.0);
                        this.wasmRuntime?.set_playing?.(true);
                        this._startActiveTakeCapture(pendingPreRoll, true, pendingPreRoll.startBeat, true);
                    }
                    else
                        this._startActiveTakeCapture(pendingPreRoll, true, pendingPreRoll.autoPunch ? pendingPreRoll.punchInBeat : this.currentBeat, false);
                }
            }
            if (this.inputMonitoringEnabled && inCh0 && inCh1 && inFrames > 0 && (this.armedInputTrackId !== '' || this.activeTakeRecording !== null || this.pendingCountInTake !== null)) {
                const g = this.inputMonitorGain, n = left.length < inFrames ? left.length : inFrames;
                for (let i = 0; i < n; i++) {
                    left[i] += (i < inCh0.length ? inCh0[i] : 0.0) * g;
                    if (right !== left)
                        right[i] += (i < inCh1.length ? inCh1[i] : 0.0) * g;
                }
            }
            if (this.wasmPluginHost && this.wasmPluginHost.activeCount > 0)
                this.wasmPluginHost.processChain(left, right, left, right, left.length);
            if (this.seekSmoothTotal > 0 && left.length > 0) {
                const total = this.seekSmoothTotal;
                for (let i = 0; i < left.length && this.seekSmoothPos < total; i++) {
                    const w = 0.5 - 0.5 * Math.cos(Math.PI * ((this.seekSmoothPos + 1) / total));
                    left[i] = this.seekSmoothFromL * (1.0 - w) + left[i] * w;
                    if (right !== left)
                        right[i] = this.seekSmoothFromR * (1.0 - w) + right[i] * w;
                    this.seekSmoothPos += 1;
                }
                if (this.seekSmoothPos >= total) {
                    this.seekSmoothTotal = 0;
                    this.seekSmoothPos = 0;
                }
            }
            if (this.activeTakeRecording && this.activeTakeRecording.autoPunch && this.activeTakeRecording.inPunchWindow && this.isPlaying && (this.currentBeat < prevBeat - 1e-3 || this.currentBeat >= this.activeTakeRecording.punchOutBeat - 1e-4) && this.takeTotalFrames > 0)
                this._rollAutoPunchCycle(this.activeTakeRecording);
            if (this.wasmRuntime) {
                let peakL = 0.0, peakR = 0.0, prevL = this.hasPrevSample ? this.prevSampleL : (left.length > 0 ? left[0] : 0.0), prevR = this.hasPrevSample ? this.prevSampleR : (right.length > 0 ? right[0] : 0.0);
                for (let i = 0; i < left.length; i++) {
                    const sl = left[i], srS = right[i], al = Math.abs(sl), ar = Math.abs(srS), jump = Math.max(Math.abs(sl - prevL), Math.abs(srS - prevR));
                    if (al > peakL)
                        peakL = al;
                    if (ar > peakR)
                        peakR = ar;
                    if (jump > this.maxSampleJump)
                        this.maxSampleJump = jump;
                    if (jump > 0.92)
                        this.glitchClickCount += 1;
                    prevL = sl;
                    prevR = srS;
                }
                if (left.length > 0) {
                    this.prevSampleL = left[left.length - 1];
                    this.prevSampleR = right[right.length - 1];
                    this.hasPrevSample = true;
                }
                const audible = peakL > IDLE_SILENCE_PEAK_FLOOR || peakR > IDLE_SILENCE_PEAK_FLOOR;
                if (this.isPlaying) {
                    this.blocksProcessed += 1;
                    if (audible)
                        this.nonSilentBlocks += 1;
                }
                const activeOrAudible = this.isPlaying || audible || this.activeTakeRecording !== null || this.pendingCountInTake !== null;
                if (activeOrAudible)
                    this._resetIdleTelemetry();
                if (++this.frameCounter >= this.telemetryStrideBlocks) {
                    this.frameCounter = 0;
                    let emitTelemetry = true;
                    if (!activeOrAudible) {
                        if (this.idleSettledFrames < POST_STOP_SETTLE_TELEMETRY_FRAMES)
                            this.idleSettledFrames += 1;
                        else
                            emitTelemetry = false;
                    }
                    if (emitTelemetry) {
                        try {
                            const pendingBarSwapBeat = typeof this.wasmRuntime.pending_bar_swap_beat === 'function' ? this.wasmRuntime.pending_bar_swap_beat() : this.pendingScheduleSwapBeat;
                            let telemetryF32, telemetryJson;
                            if (typeof this.wasmRuntime.capture_telemetry_in_place === 'function' && typeof this.wasmRuntime.telemetry_f32_ptr === 'function' && this.wasmMemory) {
                                const telemLen = this.wasmRuntime.capture_telemetry_in_place(), rawTelemBuf = this.wasmMemory.buffer, telemPtr = this.wasmRuntime.telemetry_f32_ptr();
                                if (rawTelemBuf !== this.cachedTelemBuf || telemPtr !== this.cachedTelemPtr || telemLen !== this.cachedTelemLen || !this.cachedTelemView) {
                                    this.cachedTelemBuf = rawTelemBuf;
                                    this.cachedTelemPtr = telemPtr;
                                    this.cachedTelemLen = telemLen;
                                    this.cachedTelemView = new Float32Array(rawTelemBuf, telemPtr, telemLen);
                                }
                                const slot = this.telemetryPool[this.telemetryPoolIdx];
                                this.telemetryPoolIdx = ((this.telemetryPoolIdx + 1) & TELEMETRY_POOL_MASK);
                                if (telemLen === slot.length)
                                    slot.set(this.cachedTelemView);
                                else {
                                    const copyLen = telemLen < slot.length ? telemLen : slot.length;
                                    for (let i = 0; i < copyLen; i++)
                                        slot[i] = this.cachedTelemView[i];
                                    for (let i = copyLen; i < slot.length; i++)
                                        slot[i] = 0.0;
                                }
                                if (slot.length > 10) {
                                    if (!this.isPlaying && !audible) {
                                        if (slot[9] > LUFS_SILENCE_FLOOR && slot[9] >= this.lastMomLufs - 1e-4)
                                            slot[9] = Math.max(LUFS_SILENCE_FLOOR, this.lastMomLufs - 6.0);
                                        if (slot[10] > LUFS_SILENCE_FLOOR && slot[10] >= this.lastShortLufs - 1e-4)
                                            slot[10] = Math.max(LUFS_SILENCE_FLOOR, this.lastShortLufs - 4.0);
                                    }
                                    this.lastMomLufs = slot[9];
                                    this.lastShortLufs = slot[10];
                                }
                                telemetryF32 = slot;
                            }
                            else
                                telemetryJson = this.wasmRuntime.capture_telemetry_json();
                            const telemMsg = { type: 'telemetry', telemetryF32, telemetryJson, isPlaying: this.isPlaying, currentBeat: this.currentBeat, loopStartBeat: this.loopStartBeat, loopLengthBeats: this.loopLengthBeats, loopEnabled: this.loopEnabled !== false, bpm: this.bpm, eventCount: this.scriptEventCount, peakL, peakR, cpuLoadPercent: this.smoothedCpuPercent, blocksProcessed: this.blocksProcessed, nonSilentBlocks: this.nonSilentBlocks, maxSampleJump: this.maxSampleJump, glitchClickCount: this.glitchClickCount, scriptReloadCount: this.scriptReloadCount, scheduleSyncCount: this.scheduleSyncCount, paramUpdateCount: this.paramUpdateCount, pendingBarSwapBeat };
                            this.port.postMessage(telemMsg);
                            if (this.studioWorkerPort && (!activeOrAudible || (++this.workerTelemSkip >= WORKER_TELEMETRY_FORWARD_STRIDE))) {
                                this.workerTelemSkip = 0;
                                try {
                                    this.studioWorkerPort.postMessage(telemMsg);
                                }
                                catch (err) {
                                    console.warn('[TonaRustWorklet] studioWorkerPort telemetry error:', err);
                                }
                            }
                        }
                        catch (err) {
                            console.warn('[TonaRustWorklet] telemetry capture failed:', err);
                        }
                    }
                }
            }
            return true;
        }
        static formatTelemetryF32ToJson(f32, isRunning, manifestOverride, cpuLoadPercent = 0.0) {
            const manifest = manifestOverride ?? TonaRustAudioWorkletProcessor._latestTelemetryManifest ?? null, decoder = gScope.TonaTelemetryDecoder;
            if (!decoder || typeof decoder.formatBinaryTelemetryToJson !== 'function')
                throw new Error('TonaTelemetryDecoder must be loaded before formatTelemetryF32ToJson');
            return decoder.formatBinaryTelemetryToJson(f32, isRunning, manifest, cpuLoadPercent);
        }
        static nowClock(audioCtx) {
            return audioCtx && audioCtx.state === 'running' ? audioCtx.currentTime : (typeof performance !== 'undefined' ? performance.now() / 1000.0 : Date.now() / 1000.0);
        }
        static resolveOutputLatencySec(audioCtx, fallbackSec = 0.0) {
            const base = audioCtx && typeof audioCtx.baseLatency === 'number' && Number.isFinite(audioCtx.baseLatency) ? Math.max(0.0, audioCtx.baseLatency) : 0.0;
            const out = audioCtx && typeof audioCtx.outputLatency === 'number' && Number.isFinite(audioCtx.outputLatency) ? Math.max(0.0, audioCtx.outputLatency) : 0.0;
            return base + out > 0.0 ? base + out : (typeof fallbackSec === 'number' && Number.isFinite(fallbackSec) && fallbackSec > 0.0 ? fallbackSec : 0.0);
        }
        static computeCurrentBeat(state, audioCtx) {
            const loopStart = typeof state.loopStart === 'number' ? Math.max(0.0, state.loopStart) : 0.0, loopLen = state.loopLen > 0.0 ? state.loopLen : 16.0, loopEnabled = state.loopEnabled !== false;
            if (!state.isPlaying)
                return (state.currentBeat = loopEnabled ? wrapBeatAfterLoopEnd(state.currentBeat, loopStart, loopLen) : Math.max(0.0, state.currentBeat));
            const anchorBeat = typeof state.anchorBeat === 'number' ? state.anchorBeat : state.currentBeat, bpm = state.currentBpm > 0.0 ? state.currentBpm : 128.0;
            const uncompBeat = anchorBeat + Math.max(0.0, TonaRustAudioWorkletProcessor.nowClock(audioCtx) - state.anchorTime) * (bpm / 60.0);
            const latSec = TonaRustAudioWorkletProcessor.resolveOutputLatencySec(audioCtx, state.outputLatencySec ?? 0.0);
            state.outputLatencySec = latSec;
            if (loopEnabled && loopLen > 0.0 && uncompBeat >= loopStart + loopLen)
                state.hasWrappedLoop = true;
            const compBeat = uncompBeat - latSec * (bpm / 60.0);
            if (!loopEnabled)
                return (state.currentBeat = Math.max(0.0, compBeat));
            if (state.hasWrappedLoop)
                return (state.currentBeat = compBeat < loopStart ? loopStart + ((((compBeat - loopStart) % loopLen) + loopLen) % loopLen) : wrapBeatAfterLoopEnd(compBeat, loopStart, loopLen));
            return (state.currentBeat = wrapBeatAfterLoopEnd(Math.max(0.0, compBeat), loopStart, loopLen));
        }
        static assembleTakeChunks(takeKey, tailLeft, tailRight, trimFrames) {
            const acc = TonaRustAudioWorkletProcessor._takeChunksByKey?.get(takeKey);
            TonaRustAudioWorkletProcessor._takeChunksByKey?.delete(takeKey);
            const total = (acc ? acc.totalFrames : 0) + tailLeft.length;
            if (total === 0)
                return { pcmLeft: new Float32Array(0), pcmRight: new Float32Array(0) };
            const fullL = new Float32Array(total), fullR = new Float32Array(total);
            let cursor = 0;
            if (acc) {
                for (let c = 0; c < acc.left.length; c++) {
                    const cl = acc.left[c], cr = acc.right[c];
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
        static recordPortTelemetry(state, event, audioCtx) {
            const data = event && event.data;
            if (!data)
                return;
            if (data.type === 'take_recording_chunk' && data.pcmLeft instanceof Float32Array) {
                const frames = Math.min(data.pcmLeft.length, Math.max(0, Number(data.frames ?? data.pcmLeft.length)));
                if (frames > 0) {
                    const takeKey = String(data.takeName || data.trackId || 'recorded_take'), chunks = (TonaRustAudioWorkletProcessor._takeChunksByKey ?? (TonaRustAudioWorkletProcessor._takeChunksByKey = new Map())), bucket = chunks.get(takeKey) ?? { left: [], right: [], totalFrames: 0 };
                    const rSrc = data.pcmRight instanceof Float32Array && data.pcmRight.length >= frames ? data.pcmRight : data.pcmLeft;
                    bucket.left.push(data.pcmLeft.slice(0, frames));
                    bucket.right.push(rSrc.slice(0, frames));
                    bucket.totalFrames += frames;
                    chunks.set(takeKey, bucket);
                }
                return;
            }
            if (data.type === 'take_recording_stopped') {
                const key = String(data.trackId || 'recorded_take'), takeKey = String(data.takeName || key), tailL = data.pcmLeft instanceof Float32Array ? data.pcmLeft : new Float32Array(0), tailR = data.pcmRight instanceof Float32Array ? data.pcmRight : new Float32Array(0);
                const assembled = TonaRustAudioWorkletProcessor.assembleTakeChunks(takeKey, tailL, tailR, data.latencyCompApplied ? 0 : Math.max(0, Math.round(Number(data.latencyCompFrames || 0))));
                if (assembled.pcmLeft.length > 0) {
                    const sr = Math.round(typeof data.sampleRate === 'number' && data.sampleRate > 0 ? data.sampleRate : (audioCtx?.sampleRate ?? 48000)), wav = TonaRustAudioWorkletProcessor.encodePcmToWav16Js(assembled.pcmLeft, assembled.pcmRight, sr);
                    TonaRustAudioWorkletProcessor.cacheSampleWavBytes(key, wav);
                    if (takeKey !== key)
                        TonaRustAudioWorkletProcessor.cacheSampleWavBytes(takeKey, wav);
                }
            }
            if (typeof data.telemetryManifestJson === 'string' && data.telemetryManifestJson.trim()) {
                TonaRustAudioWorkletProcessor._latestTelemetryManifestJson = data.telemetryManifestJson;
                TonaRustAudioWorkletProcessor._latestTelemetryManifestSeq = (TonaRustAudioWorkletProcessor._latestTelemetryManifestSeq ?? 0) + 1;
                const parsedManifest = gScope.TonaTelemetryDecoder?.parseTelemetryManifest(data.telemetryManifestJson);
                if (parsedManifest)
                    TonaRustAudioWorkletProcessor._latestTelemetryManifest = parsedManifest;
                else {
                    try {
                        TonaRustAudioWorkletProcessor._latestTelemetryManifest = JSON.parse(data.telemetryManifestJson);
                    }
                    catch (err) {
                        console.warn('[TonaRustWorklet] Failed to parse telemetryManifestJson:', err);
                    }
                }
            }
            if (data.telemetryF32 instanceof Float32Array && data.telemetryF32.length >= LEGACY_BINARY_TELEMETRY_F32_LEN) {
                state.lastTelemetryF32 = data.telemetryF32;
                state.lastTelemetryJson = null;
                state.telemetrySeq = (state.telemetrySeq ?? 0) + 1;
            }
            else if (typeof data.telemetryJson === 'string') {
                state.lastTelemetryJson = data.telemetryJson;
                state.lastTelemetryF32 = null;
                state.telemetrySeq = (state.telemetrySeq ?? 0) + 1;
            }
            for (const k of ['peakL', 'peakR', 'cpuLoadPercent', 'blocksProcessed', 'nonSilentBlocks', 'maxSampleJump', 'glitchClickCount', 'scriptReloadCount', 'scheduleSyncCount', 'paramUpdateCount', 'pendingBarSwapBeat']) {
                const v = data[k];
                if (typeof v === 'number')
                    state[k] = v;
            }
            if (data.type === 'script_loaded') {
                state.lastSentBpm = undefined;
                state.lastSentLoopStart = undefined;
                state.lastSentLoopLen = undefined;
                state.lastSentLoopEnabled = undefined;
                state.hasWrappedLoop = false;
            }
            if (data.type === 'take_recording_started' && data.transportStarted === true) {
                state.isPlaying = true;
                if (typeof data.startBeat === 'number' && Number.isFinite(data.startBeat)) {
                    state.currentBeat = data.startBeat;
                    state.anchorBeat = data.startBeat;
                    state.anchorTime = TonaRustAudioWorkletProcessor.nowClock(audioCtx);
                }
            }
            if (typeof data.eventCount === 'number')
                state.hasScriptEvents = data.eventCount > 0;
            if (typeof data.beatsPerBar === 'number' && data.beatsPerBar > 0.0)
                state.beatsPerBar = data.beatsPerBar;
            if (typeof data.bpm === 'number' && Number.isFinite(data.bpm) && data.bpm > 20.0 && Math.abs(state.currentBpm - data.bpm) >= 1e-6) {
                if (state.isPlaying && typeof data.currentBeat !== 'number') {
                    const cur = TonaRustAudioWorkletProcessor.computeCurrentBeat(state, audioCtx);
                    state.anchorBeat = cur;
                    state.anchorTime = TonaRustAudioWorkletProcessor.nowClock(audioCtx);
                }
                state.currentBpm = data.bpm;
                if (data.type === 'telemetry' && state.lastSentBpm !== undefined && Math.abs(state.lastSentBpm - data.bpm) >= 1e-3)
                    state.lastSentBpm = undefined;
            }
            if (data.type !== 'telemetry' || state.lastSentLoopStart === undefined) {
                if (typeof data.loopStartBeat === 'number' && data.loopStartBeat >= 0.0)
                    state.loopStart = data.loopStartBeat;
                if (typeof data.loopLengthBeats === 'number' && data.loopLengthBeats > 0.0 && data.loopLengthBeats < LOOP_DISABLE_SENTINEL_BEATS)
                    state.loopLen = data.loopLengthBeats;
                if (typeof data.loopEnabled === 'boolean')
                    state.loopEnabled = data.loopEnabled;
            }
            if (typeof data.currentBeat === 'number' && Number.isFinite(data.currentBeat) && (state.isPlaying || (data.type !== 'telemetry' && data.type !== 'script_loaded'))) {
                const prevAnchor = typeof state.anchorBeat === 'number' ? state.anchorBeat : state.currentBeat;
                if (!state.isPlaying)
                    state.hasWrappedLoop = false;
                else if (state.loopEnabled !== false && state.loopLen > 0.0 && prevAnchor >= state.loopStart && data.currentBeat + Math.min(0.25, state.loopLen * 0.25) < prevAnchor)
                    state.hasWrappedLoop = true;
                state.anchorBeat = data.currentBeat;
                state.anchorTime = TonaRustAudioWorkletProcessor.nowClock(audioCtx);
                state.currentBeat = state.isPlaying ? TonaRustAudioWorkletProcessor.computeCurrentBeat(state, audioCtx) : data.currentBeat;
            }
        }
        static trackActiveFilterNode(state, nodeName) {
            const resolved = String(nodeName || 'master').trim() || 'master';
            if (resolved === '__tona_studio_ready__') {
                if (typeof window !== 'undefined') {
                    window.__tonaStudioReady = true;
                    if (typeof window.dispatchEvent === 'function' && typeof CustomEvent === 'function')
                        window.dispatchEvent(new CustomEvent('tona-studio-ready'));
                }
                return 'global';
            }
            if (resolved !== 'master' && resolved !== 'master_bus' && resolved !== 'out' && resolved !== 'video' && resolved !== 'metronome' && resolved !== 'macro' && resolved !== 'global')
                state.activeFilterNode = resolved;
            return resolved;
        }
        static computePeaksCsv(audioBuffer, bucketCount) {
            const bins = bucketCount || 64;
            if (!audioBuffer || audioBuffer.length === 0)
                return '';
            const ch0 = audioBuffer.getChannelData(0), ch1 = audioBuffer.numberOfChannels > 1 ? audioBuffer.getChannelData(1) : ch0, step = Math.max(1, Math.floor(ch0.length / bins)), peaks = [];
            for (let b = 0; b < bins; b++) {
                let maxAmp = 0.0;
                const start = b * step, end = b === bins - 1 ? ch0.length : Math.min(ch0.length, start + step);
                for (let i = start; i < end; i++) {
                    const amp = Math.max(Math.abs(ch0[i]), Math.abs(ch1[i]));
                    if (amp > maxAmp)
                        maxAmp = amp;
                }
                peaks.push(Math.min(1.0, maxAmp).toFixed(4));
            }
            return peaks.join(',');
        }
        static extractInterleavedPcm(audioBuf) {
            const ch = Math.max(1, audioBuf.numberOfChannels || 1), len = audioBuf.length || 0;
            if (ch === 1 || len === 0)
                return { pcm: new Float32Array(audioBuf.getChannelData(0)), channels: 1 };
            const channelsData = [], out = new Float32Array(len * ch);
            for (let c = 0; c < ch; c++)
                channelsData.push(audioBuf.getChannelData(c));
            for (let i = 0; i < len; i++) {
                const base = i * ch;
                for (let c = 0; c < ch; c++)
                    out[base + c] = channelsData[c][i];
            }
            return { pcm: out, channels: ch };
        }
        static parseInputRouteSpec(raw) { const p = parseInputRoutePacked(raw); return p < 0 ? null : { leftCh: p & 0xff, rightCh: (p >>> 8) & 0xff, isMono: (p & 0x10000) !== 0 }; }
        static normalizeInputRouting(channelCount, inputRoute, trackRoutesRaw) {
            const ch = Number.isFinite(Number(channelCount)) && Number(channelCount) >= 1 ? Math.max(1, Math.min(MAX_INPUT_CHANNELS, Math.round(Number(channelCount)))) : 2;
            const cleanRoute = String(inputRoute ?? '').trim(), resolvedRoute = parseInputRoutePacked(cleanRoute) >= 0 ? cleanRoute : (ch >= 2 ? '1/2' : '1'), trackRoutes = {};
            let parsed = trackRoutesRaw;
            if (typeof parsed === 'string' && parsed.trim()) {
                try {
                    parsed = JSON.parse(parsed);
                }
                catch (err) {
                    console.warn('[TonaRustWorklet] normalizeInputRouting JSON parse failed:', err);
                    parsed = null;
                }
            }
            if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
                for (const [k, v] of Object.entries(parsed)) {
                    const tk = k.trim(), tv = String(v ?? '').trim();
                    if (tk && parseInputRoutePacked(tv) >= 0)
                        trackRoutes[tk] = tv;
                }
            }
            return { channelCount: ch, inputRoute: resolvedRoute, trackRoutes };
        }
        static configureInputNodeChannels(node, channelCount) {
            if (!node)
                return;
            const ch = Math.max(1, Math.min(MAX_INPUT_CHANNELS, Math.round(channelCount || 2)));
            try {
                node.channelCount = ch;
                node.channelCountMode = ch > 2 ? 'explicit' : 'max';
                node.channelInterpretation = ch > 2 ? 'discrete' : 'speakers';
            }
            catch (err) {
                console.debug('[TonaRustWorklet] configureInputNodeChannels skipped:', err);
            }
        }
        static buildMicAudioConstraints(deviceId, channelCount) { const ch = Math.max(1, Math.min(MAX_INPUT_CHANNELS, Math.round(channelCount || 2))); return { autoGainControl: false, noiseSuppression: false, echoCancellation: false, channelCount: { ideal: ch }, ...(deviceId ? { deviceId: { exact: deviceId } } : {}) }; }
        static registerCustomSamplePath(sampleName) {
            const raw = String(sampleName ?? '').trim();
            if (!raw)
                return;
            const set = (TonaRustAudioWorkletProcessor._hydratedCustomSamples ?? (TonaRustAudioWorkletProcessor._hydratedCustomSamples = new Set())), norm = raw.replace(/\\/g, '/').replace(/^\/+/, '').replace(/^@/, ''), base = norm.split('/').pop() || norm;
            for (const k of [raw, norm, norm.toLowerCase(), base, base.toLowerCase()]) {
                if (k)
                    set.add(k);
            }
        }
        static isLocalGeneratedSamplePath(sampleName) { const norm = String(sampleName ?? '').trim().replace(/\\/g, '/').replace(/^\/+/, '').replace(/^@/, '').toLowerCase(); return LOCAL_GEN_SAMPLE_PREFIXES.some((prefix) => norm.startsWith(prefix)); }
        static preloadSample(sampleName, getCtxFn, computePeaksCsvFn, samplePeaksCache, postToWorklet) {
            const clean = String(sampleName || '').trim();
            if (!clean || typeof fetch !== 'function' || TonaRustAudioWorkletProcessor.isLocalGeneratedSamplePath(clean))
                return;
            const norm = clean.replace(/\\/g, '/').replace(/^\/+/, '').replace(/^@/, ''), baseName = norm.split('/').pop() || norm;
            const wavCache = TonaRustAudioWorkletProcessor._sampleWavCache, customSet = TonaRustAudioWorkletProcessor._hydratedCustomSamples;
            for (const cand of [clean, norm, norm.toLowerCase(), baseName, baseName.toLowerCase()]) {
                if (cand && (samplePeaksCache?.has(cand) || wavCache?.has(cand) || customSet?.has(cand)))
                    return;
            }
            const preloaded = (TonaRustAudioWorkletProcessor._preloadedSamples ?? (TonaRustAudioWorkletProcessor._preloadedSamples = new Set()));
            if (preloaded.has(clean) || preloaded.has(norm))
                return;
            const ctx = typeof getCtxFn === 'function' ? getCtxFn() : getCtxFn;
            if (!ctx || typeof ctx.decodeAudioData !== 'function')
                return;
            preloaded.add(clean);
            preloaded.add(norm);
            const url = clean.startsWith('http') || norm.startsWith('samples/') || norm.startsWith('audio/') || norm.startsWith('api/tona/blobs/') || norm.startsWith('api/vibe/blobs/') ? (clean.startsWith('http') ? clean : norm) : `samples/${baseName}`;
            fetch(url).then((r) => (r.ok ? r.arrayBuffer() : null)).then((ab) => (ab ? ctx.decodeAudioData(ab) : null)).then((audioBuf) => { if (audioBuf)
                ingestDecodedSampleBuffer(audioBuf, clean, baseName !== clean ? baseName : null, computePeaksCsvFn, samplePeaksCache, postToWorklet); }).catch((err) => { console.warn('[TonaRustWorklet] Failed to preload sample:', clean, err); preloaded.delete(clean); preloaded.delete(norm); });
        }
        static extractScriptSamplePaths(src) {
            const text = String(src || ''), seen = new Set(), out = [];
            const add = (raw) => { const clean = String(raw || '').trim(); if (clean && !seen.has(clean)) {
                seen.add(clean);
                out.push(clean);
            } };
            for (const m of text.matchAll(/(?:(?:Sample|Sampler)\(\s*|sample\s*:\s*|Audio\(\s*(?:(?:file|path|src)\s*:\s*)?)["']([^"']+)["']/g))
                add(m[1]);
            for (const block of text.matchAll(/\bsong\s*\{([\s\S]*?)\}/g)) {
                for (const rawLine of block[1].split('\n')) {
                    const row = /^([a-zA-Z_][a-zA-Z0-9_]*)\s+[0-9]+(?:\.[0-9]+)?\s+["']([^"']+)["']/.exec(rawLine.replace(/\/\/.*$/, '').trim());
                    if (row && row[1] !== 'marker')
                        add(row[2]);
                }
            }
            for (const m of text.matchAll(/(?:^|\n)\s*([a-zA-Z_][a-zA-Z0-9_]*)\s+["']([^"']+\.(?:wav|flac|mp3|ogg|aiff|m4a))["']/gi)) {
                if (m[1] !== 'marker' && m[1] !== 'name')
                    add(m[2]);
            }
            return out;
        }
        static preloadScriptSamples(src, getCtxFn, computePeaksCsvFn, samplePeaksCache, postToWorklet) {
            for (const p of TonaRustAudioWorkletProcessor.extractScriptSamplePaths(src))
                TonaRustAudioWorkletProcessor.preloadSample(p, getCtxFn, computePeaksCsvFn, samplePeaksCache, postToWorklet);
        }
        static encodePcmToWav16Js(ch0, ch1, sampleRate) {
            const frames = ch0.length;
            if (frames === 0)
                return new Uint8Array(0);
            const stereo = ch1.length === frames && ch1.length > 0, ch = stereo ? 2 : 1, sr = Math.max(8000, Math.min(192000, Math.round(sampleRate || 48000))), dataBytes = frames * ch * 2, buf = new ArrayBuffer(44 + dataBytes), v = new DataView(buf);
            const tag = (o, s) => { for (let i = 0; i < 4; i++)
                v.setUint8(o + i, s.charCodeAt(i)); };
            tag(0, 'RIFF');
            v.setUint32(4, 36 + dataBytes, true);
            tag(8, 'WAVE');
            tag(12, 'fmt ');
            v.setUint32(16, 16, true);
            v.setUint16(20, 1, true);
            v.setUint16(22, ch, true);
            v.setUint32(24, sr, true);
            v.setUint32(28, sr * ch * 2, true);
            v.setUint16(32, ch * 2, true);
            v.setUint16(34, 16, true);
            tag(36, 'data');
            v.setUint32(40, dataBytes, true);
            for (let i = 0, o = 44; i < frames; i++) {
                const l = Math.max(-1, Math.min(1, Number.isFinite(ch0[i]) ? ch0[i] : 0));
                v.setInt16(o, Math.round(l * (l < 0 ? 32768 : 32767)), true);
                o += 2;
                if (stereo) {
                    const r = Math.max(-1, Math.min(1, Number.isFinite(ch1[i]) ? ch1[i] : 0));
                    v.setInt16(o, Math.round(r * (r < 0 ? 32768 : 32767)), true);
                    o += 2;
                }
            }
            return new Uint8Array(buf);
        }
        static encodeAudioBufferToWav16(audioBuf) {
            if (!audioBuf || !audioBuf.length)
                return new Uint8Array(0);
            const ch0 = audioBuf.getChannelData(0), ch1 = (audioBuf.numberOfChannels || 1) > 1 ? audioBuf.getChannelData(1) : new Float32Array(0);
            return TonaRustAudioWorkletProcessor.encodePcmToWav16Js(ch0, ch1, Math.round(audioBuf.sampleRate || 44100));
        }
        static computeInterleavedPeaksCsv(pcm, channels, bucketCount) {
            const ch = Math.max(1, Math.round(channels || 1)), frames = Math.floor(pcm.length / ch), bins = Math.max(1, bucketCount || 64);
            if (frames <= 0)
                return '';
            const step = Math.max(1, Math.floor(frames / bins)), peaks = [];
            for (let b = 0; b < bins; b++) {
                const start = b * step, end = b === bins - 1 ? frames : Math.min(frames, start + step);
                let maxAmp = 0.0;
                for (let f = start; f < end; f++) {
                    const base = f * ch;
                    for (let c = 0; c < ch; c++) {
                        const v = Math.abs(pcm[base + c]);
                        if (v > maxAmp)
                            maxAmp = v;
                    }
                }
                peaks.push(Math.min(1.0, maxAmp).toFixed(4));
            }
            return peaks.join(',');
        }
        static decodeEncodedAudioToWavBytes(rawBytes, getCtxFn) {
            if (!rawBytes || rawBytes.byteLength === 0)
                return Promise.resolve(new Uint8Array(0));
            const liveCtx = typeof getCtxFn === 'function' ? getCtxFn() : null;
            const decoder = liveCtx && typeof liveCtx.decodeAudioData === 'function' ? liveCtx : (typeof OfflineAudioContext === 'function' ? new OfflineAudioContext(2, 1, 48000) : null);
            if (!decoder)
                return Promise.resolve(new Uint8Array(0));
            return decoder.decodeAudioData(rawBytes.slice().buffer).then((buf) => TonaRustAudioWorkletProcessor.encodeAudioBufferToWav16(buf)).catch((err) => { console.warn('[TonaRustWorklet] decodeEncodedAudioToWavBytes failed:', err); return new Uint8Array(0); });
        }
        static getSampleWavBytes(sampleName) { return TonaRustAudioWorkletProcessor._sampleWavCache?.get(String(sampleName || '')) ?? null; }
        static cacheSampleWavBytes(sampleName, wavBytes) {
            const key = String(sampleName || '').trim();
            if (!key || wavBytes.byteLength === 0)
                return;
            TonaRustAudioWorkletProcessor.registerCustomSamplePath(key);
            if (!TonaRustAudioWorkletProcessor._sampleWavCache)
                TonaRustAudioWorkletProcessor._sampleWavCache = new Map();
            const base = key.split('/').pop() || key;
            for (const alias of [key, base, key.endsWith('.wav') ? key : `${key}.wav`, base.endsWith('.wav') ? base : `${base}.wav`])
                TonaRustAudioWorkletProcessor._sampleWavCache.set(alias, wavBytes);
        }
        static pickAudioFile(decodeAudioBufferFn, computePeaksCsvFn, samplePeaksCache, postToWorklet, cb) {
            if (typeof document === 'undefined')
                return;
            const input = document.createElement('input');
            input.type = 'file';
            input.accept = 'audio/*,.wav,.flac,.mp3,.ogg,.aiff,.m4a';
            input.onchange = () => {
                const file = input.files && input.files[0];
                if (!file)
                    return;
                file.arrayBuffer().then((ab) => decodeAudioBufferFn(ab)).then((audioBuf) => {
                    try {
                        TonaRustAudioWorkletProcessor.cacheSampleWavBytes(file.name, TonaRustAudioWorkletProcessor.encodeAudioBufferToWav16(audioBuf));
                    }
                    catch (err) {
                        console.warn('[TonaRustWorklet] encodeAudioBufferToWav16 failed:', err);
                    }
                    const csv = ingestDecodedSampleBuffer(audioBuf, file.name, null, computePeaksCsvFn, samplePeaksCache, postToWorklet);
                    if (typeof cb === 'function')
                        cb(file.name, audioBuf.duration, csv);
                }).catch((err) => console.warn('[TonaRustWorklet] Sample decode failed:', err));
            };
            input.click();
        }
        static _buildUnavailableWebGpuStatus(supported, reason) { return { supported, available: false, backend: typeof gScope.WebGL2RenderingContext === 'function' ? 'webgl2_fallback' : 'unavailable', adapterName: '', architecture: '', maxStorageBufferBindingSize: 0, maxComputeInvocationsPerWorkgroup: 0, reason }; }
        static getWebGpuStatus() {
            if (TonaRustAudioWorkletProcessor._webGpuStatus)
                return TonaRustAudioWorkletProcessor._webGpuStatus;
            const nav = typeof navigator !== 'undefined' ? navigator : undefined;
            return TonaRustAudioWorkletProcessor._buildUnavailableWebGpuStatus(typeof nav?.gpu?.requestAdapter === 'function', 'WebGPU compute probe not yet executed');
        }
        static probeWebGpuCompute() {
            if (TonaRustAudioWorkletProcessor._webGpuProbePromise)
                return TonaRustAudioWorkletProcessor._webGpuProbePromise;
            const run = async () => {
                const nav = typeof navigator !== 'undefined' ? navigator : undefined;
                if (!nav?.gpu || typeof nav.gpu.requestAdapter !== 'function')
                    return (TonaRustAudioWorkletProcessor._webGpuStatus = TonaRustAudioWorkletProcessor._buildUnavailableWebGpuStatus(false, gScope.isSecureContext === false ? 'WebGPU requires a secure context (HTTPS or localhost)' : 'navigator.gpu is unavailable in this browser runtime'));
                try {
                    const adapter = await nav.gpu.requestAdapter({ powerPreference: 'high-performance' });
                    if (!adapter)
                        return (TonaRustAudioWorkletProcessor._webGpuStatus = TonaRustAudioWorkletProcessor._buildUnavailableWebGpuStatus(true, 'navigator.gpu.requestAdapter returned null (no compatible GPU adapter)'));
                    const info = adapter.info ?? (typeof adapter.requestAdapterInfo === 'function' ? await adapter.requestAdapterInfo().catch((err) => (console.debug('[TonaRustWorklet] requestAdapterInfo skipped:', err), undefined)) : undefined);
                    const adapterName = [info?.description, info?.device, adapter.name, info?.vendor].find((s) => typeof s === 'string' && s.trim().length > 0)?.trim() ?? 'WebGPU High-Performance Adapter';
                    const architecture = typeof info?.architecture === 'string' ? info.architecture.trim() : '';
                    const maxStorageBufferBindingSize = Number.isFinite(Number(adapter.limits?.maxStorageBufferBindingSize)) ? Math.max(0, Math.round(Number(adapter.limits?.maxStorageBufferBindingSize))) : 0;
                    const maxComputeInvocationsPerWorkgroup = Number.isFinite(Number(adapter.limits?.maxComputeInvocationsPerWorkgroup)) ? Math.max(0, Math.round(Number(adapter.limits?.maxComputeInvocationsPerWorkgroup))) : 0;
                    return (TonaRustAudioWorkletProcessor._webGpuStatus = { supported: true, available: true, backend: 'webgpu', adapterName, architecture, maxStorageBufferBindingSize, maxComputeInvocationsPerWorkgroup, reason: null });
                }
                catch (err) {
                    console.warn('[TonaRustWorklet] WebGPU adapter probe failed:', err);
                    return (TonaRustAudioWorkletProcessor._webGpuStatus = TonaRustAudioWorkletProcessor._buildUnavailableWebGpuStatus(true, `WebGPU requestAdapter failed: ${err instanceof Error ? err.message : String(err)}`));
                }
            };
            return (TonaRustAudioWorkletProcessor._webGpuProbePromise = run());
        }
        static mountFallbackNode(audioCtx, _wasmBytes, onMessage) {
            TonaRustAudioWorkletProcessor._audioBackendMode = 'scheduled_buffer_fallback';
            const proc = new TonaRustAudioWorkletProcessor(), emptyInputs = [], stereoPair = [new Float32Array(0), new Float32Array(0)], outputsWrapper = [stereoPair], pool = [], activeSources = new Set();
            let destNode = (globalThis.TonaLiveSessionBridge?.ensureOutputGainNode?.(audioCtx)) ?? audioCtx.destination, pumpTimer = null, nextHwTime = 0.0, sliceDurSec = FALLBACK_SLICE_FRAMES / 48000, poolIdx = 0, needFadeIn = true, stopped = false;
            let lookaheadSec = FALLBACK_LOOKAHEAD_SEC, cleanAudioSec = 0.0, resizeListener = null;
            const pumpScheduledSlices = () => {
                if (stopped || pool.length === 0 || (typeof audioCtx.state === 'string' && audioCtx.state !== 'running'))
                    return;
                const now = typeof audioCtx.currentTime === 'number' && Number.isFinite(audioCtx.currentTime) ? audioCtx.currentTime : 0.0;
                if (nextHwTime < now + FALLBACK_UNDERRUN_GUARD_SEC) {
                    if (nextHwTime > 0.0) {
                        lookaheadSec = Math.min(FALLBACK_MAX_LOOKAHEAD_SEC, lookaheadSec + FALLBACK_LOOKAHEAD_STEP_UP_SEC);
                        cleanAudioSec = 0.0;
                    }
                    nextHwTime = now + FALLBACK_REANCHOR_LEAD_SEC;
                    needFadeIn = true;
                }
                let scheduled = 0;
                while (nextHwTime < now + lookaheadSec && scheduled < FALLBACK_POOL_SLOTS) {
                    const buf = pool[poolIdx];
                    poolIdx = (poolIdx + 1) % pool.length;
                    const ch0 = buf.getChannelData(0), ch1 = buf.numberOfChannels > 1 ? buf.getChannelData(1) : ch0;
                    stereoPair[0] = ch0;
                    stereoPair[1] = ch1;
                    proc.process(emptyInputs, outputsWrapper);
                    if (needFadeIn) {
                        const fadeN = Math.min(FALLBACK_FADE_IN_FRAMES, ch0.length);
                        for (let i = 0; i < fadeN; i++) {
                            const g = 0.5 - 0.5 * Math.cos((Math.PI * (i + 1)) / fadeN);
                            ch0[i] = Number.isFinite(ch0[i]) ? ch0[i] * g : 0.0;
                            if (ch1 !== ch0)
                                ch1[i] = Number.isFinite(ch1[i]) ? ch1[i] * g : 0.0;
                        }
                        needFadeIn = false;
                    }
                    try {
                        const src = audioCtx.createBufferSource();
                        src.buffer = buf;
                        src.connect(destNode);
                        src.onended = () => { activeSources.delete(src); try {
                            src.disconnect();
                        }
                        catch (err) {
                            console.debug('[TonaRustWorklet] Fallback source disconnect skipped:', err);
                        } };
                        src.start(nextHwTime);
                        activeSources.add(src);
                        nextHwTime += sliceDurSec;
                        scheduled += 1;
                        cleanAudioSec += sliceDurSec;
                        if (lookaheadSec > FALLBACK_LOOKAHEAD_SEC && cleanAudioSec >= FALLBACK_RELAX_HOLD_SEC) {
                            lookaheadSec = Math.max(FALLBACK_LOOKAHEAD_SEC, lookaheadSec - FALLBACK_LOOKAHEAD_STEP_DOWN_SEC);
                            cleanAudioSec = 0.0;
                        }
                    }
                    catch (err) {
                        console.warn('[TonaRustWorklet] Scheduled fallback slice failed:', err);
                        break;
                    }
                }
            };
            const ensureScheduledPump = () => {
                if (pumpTimer !== null)
                    return true;
                if (typeof audioCtx.createBuffer !== 'function' || typeof audioCtx.createBufferSource !== 'function')
                    return false;
                const sr = Math.max(8000, Number(audioCtx.sampleRate || 48000));
                sliceDurSec = FALLBACK_SLICE_FRAMES / sr;
                stopped = false;
                if (pool.length === 0) {
                    for (let i = 0; i < FALLBACK_POOL_SLOTS; i++)
                        pool.push(audioCtx.createBuffer(2, FALLBACK_SLICE_FRAMES, sr));
                }
                if (resizeListener === null && typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
                    resizeListener = () => { if (stopped)
                        return; lookaheadSec = FALLBACK_MAX_LOOKAHEAD_SEC; cleanAudioSec = 0.0; pumpScheduledSlices(); };
                    window.addEventListener('resize', resizeListener, { capture: true, passive: true });
                }
                pumpScheduledSlices();
                pumpTimer = setInterval(pumpScheduledSlices, FALLBACK_PUMP_INTERVAL_MS);
                return true;
            };
            const isTrigger = (m) => ((m.type === 'set_playing' || m.type === 'transport') && Boolean(m.playing ?? m.isPlaying ?? m.is_playing)) || m.type === 'play_note' || m.type === 'play_drum' || m.type === 'preview_instrument' || m.type === 'preview_sample' || m.type === 'play_sample_slice' || m.type === 'launch_clip_slot' || m.type === 'launch_scene' || m.type === 'morph_to_section' || ((m.type === 'trigger_punch_in_fx' || m.type === 'set_punch_in_pad') && Boolean(m.active)) || m.type === 'start_take_recording';
            const wrapperPort = { onmessage: onMessage || null, postMessage(msg, _transfer) { proc._handleMessage(msg); if (isTrigger(msg))
                    ensureScheduledPump(); } };
            proc.port = { onmessage: null, postMessage(msg) { if (typeof wrapperPort.onmessage === 'function')
                    wrapperPort.onmessage({ data: msg }); } };
            const disconnect = (dest) => {
                if (dest && dest !== destNode)
                    return;
                stopped = true;
                if (pumpTimer !== null) {
                    clearInterval(pumpTimer);
                    pumpTimer = null;
                }
                if (resizeListener !== null) {
                    if (typeof window !== 'undefined' && typeof window.removeEventListener === 'function')
                        window.removeEventListener('resize', resizeListener, { capture: true });
                    resizeListener = null;
                }
                for (const src of Array.from(activeSources)) {
                    try {
                        src.stop?.();
                    }
                    catch (err) {
                        console.debug('[TonaRustWorklet] Fallback source stop skipped:', err);
                    }
                    try {
                        src.disconnect?.();
                    }
                    catch (err) {
                        console.debug('[TonaRustWorklet] Fallback source disconnect skipped:', err);
                    }
                }
                activeSources.clear();
                nextHwTime = 0.0;
                lookaheadSec = FALLBACK_LOOKAHEAD_SEC;
                cleanAudioSec = 0.0;
                needFadeIn = true;
            };
            return { context: audioCtx, port: wrapperPort, ensureScheduledPump, connect: (dest) => { destNode = dest || audioCtx.destination; ensureScheduledPump(); return destNode; }, disconnect };
        }
        static bindGestureUnlock(onUnlock) {
            const win = typeof window !== 'undefined' ? window : null;
            if (!win || typeof window.addEventListener !== 'function' || win.__tonaUnlockBound)
                return;
            win.__tonaUnlockBound = true;
            const handler = () => { try {
                onUnlock();
            }
            catch (err) {
                console.warn('[TonaRustWorklet] Gesture unlock handler failed:', err);
            } };
            ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click', 'keydown', 'touchstart', 'touchend'].forEach((ev) => window.addEventListener(ev, handler, { capture: true, passive: true }));
        }
        static bootWebAppShell() {
            if (typeof window === 'undefined' || typeof document === 'undefined')
                return;
            const win = window;
            if (win.__tonaWebShellBooted)
                return;
            win.__tonaWebShellBooted = true;
            let dismissed = false, pollTimer = null;
            const hasPaintedStudioSurface = () => {
                const surf = document.querySelector('flutter-view, flt-glass-pane, canvas'), rect = surf && typeof surf.getBoundingClientRect === 'function' ? surf.getBoundingClientRect() : null;
                if (!rect || rect.width <= 0 || rect.height <= 0)
                    return false;
                if (win.__tonaStudioReady)
                    return true;
                const bridge = win.TonbandBridge;
                if (typeof bridge?.getLoopState !== 'function')
                    return false;
                try {
                    return Boolean(JSON.parse(String(bridge.getLoopState())).hasScriptEvents);
                }
                catch (err) {
                    console.debug('[TonaRustWorklet] getLoopState parse failed:', err);
                    return false;
                }
            };
            const dismissTonaLoader = () => { if (dismissed)
                return; dismissed = true; if (pollTimer !== null) {
                clearInterval(pollTimer);
                pollTimer = null;
            } const el = document.getElementById('tona-studio-loader'); if (!el)
                return; el.classList.add('tona-loader-hide'); setTimeout(() => { if (el.parentNode)
                el.parentNode.removeChild(el); }, 280); };
            const schedulePostFrameDismiss = () => { const raf = typeof requestAnimationFrame === 'function' ? requestAnimationFrame : (cb) => setTimeout(cb, 16); raf(() => raf(dismissTonaLoader)); };
            win.__tonaDismissBootSplash = dismissTonaLoader;
            window.addEventListener('tona-studio-ready', () => { win.__tonaStudioReady = true; schedulePostFrameDismiss(); });
            window.addEventListener('flutter-first-frame', () => { if (dismissed)
                return; if (hasPaintedStudioSurface()) {
                setTimeout(schedulePostFrameDismiss, 320);
                return;
            } const deadline = Date.now() + 4500; if (pollTimer !== null)
                clearInterval(pollTimer); pollTimer = setInterval(() => { if (hasPaintedStudioSurface() || Date.now() >= deadline) {
                if (pollTimer !== null) {
                    clearInterval(pollTimer);
                    pollTimer = null;
                }
                setTimeout(schedulePostFrameDismiss, 240);
            } }, 80); });
            setTimeout(dismissTonaLoader, 8000);
            if ('serviceWorker' in navigator && navigator.serviceWorker) {
                const sw = navigator.serviceWorker, origReg = sw.register.bind(sw);
                let swP = null;
                const ensureSw = () => (swP ?? (swP = String(sw.controller?.scriptURL || '').includes('sw.js?coi=1') && sw.ready ? sw.ready : origReg('sw.js')));
                try {
                    sw.register = ((u, o) => String(u).includes('flutter_service_worker') ? ensureSw() : origReg(u, o));
                }
                catch (err) {
                    console.debug('[ServiceWorker] Guard hook skipped:', err);
                }
                window.addEventListener('load', () => { sw.getRegistrations?.().then((rs) => rs.forEach((r) => { if (String(r.active?.scriptURL || r.installing?.scriptURL || '').includes('flutter_service_worker'))
                    void r.unregister(); })).catch((err) => console.debug('[ServiceWorker] Stale SW check skipped:', err)); ensureSw().then((reg) => console.info('[ServiceWorker] Registered with scope:', reg.scope)).catch((err) => console.warn('[ServiceWorker] Registration failed:', err)); });
            }
            if (navigator.storage?.persist)
                navigator.storage.persist().then((g) => console.info(g ? '[Storage] Persistence granted' : '[Storage] Persistence not granted')).catch((err) => console.warn('[Storage] Persistence request error:', err));
        }
        static connectAudioNode(audioCtx, wasmBytesPromise, onMessage, onNodeReady) {
            TonaRustAudioWorkletProcessor.bindGestureUnlock(() => { if (audioCtx && audioCtx.state !== 'running')
                audioCtx.resume().catch((err) => console.warn('[TonaRustWorklet] AudioContext resume failed:', err)); });
            const fallback = () => void wasmBytesPromise.then((wasmBytes) => onNodeReady(TonaRustAudioWorkletProcessor.mountFallbackNode(audioCtx, wasmBytes, onMessage), wasmBytes, true));
            if (!audioCtx.audioWorklet || typeof audioCtx.audioWorklet.addModule !== 'function' || typeof AudioWorkletNode !== 'function')
                return fallback();
            Promise.all([audioCtx.audioWorklet.addModule('wasm_plugin_host.js').then(() => audioCtx.audioWorklet.addModule('live_session_bridge.js')).then(() => audioCtx.audioWorklet.addModule('tona_rust_worklet.js')).then(() => audioCtx.audioWorklet.addModule('pkg/tonband_wasm.js')), wasmBytesPromise])
                .then(([, wasmBytes]) => { const node = new AudioWorkletNode(audioCtx, 'tona-rust-audio-worklet-processor', { numberOfInputs: 1, numberOfOutputs: 1, outputChannelCount: [2] }); node.connect((globalThis.TonaLiveSessionBridge?.ensureOutputGainNode?.(audioCtx)) ?? audioCtx.destination); node.port.onmessage = onMessage; TonaRustAudioWorkletProcessor._audioBackendMode = 'audio_worklet'; onNodeReady(node, wasmBytes, false); })
                .catch((err) => { console.warn('[TonaRustWorklet] AudioWorklet addModule failed, falling back to hardware-clock AudioBufferSourceNode scheduler:', err); fallback(); });
        }
    }
    TonaRustAudioWorkletProcessor._audioBackendMode = 'uninitialized';
    if (typeof gScope.registerProcessor === 'function') {
        try {
            gScope.registerProcessor('tona-rust-audio-worklet-processor', TonaRustAudioWorkletProcessor);
            gScope.registerProcessor('tona-rust-worklet-processor', TonaRustAudioWorkletProcessor);
        }
        catch (err) {
            console.debug('[TonaRustWorklet] Processor already registered:', err);
        }
    }
    if (typeof globalThis !== 'undefined')
        gScope.TonaRustAudioWorkletProcessor = TonaRustAudioWorkletProcessor;
    const cjsMod = (typeof globalThis !== 'undefined' ? globalThis.module : undefined);
    if (cjsMod?.exports)
        cjsMod.exports = { TonaRustAudioWorkletProcessor };
})();
