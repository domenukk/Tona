"use strict";
// Thin Web AudioWorklet loader and MessagePort bridge for Tona Studio (Track AU.1, M1.2, M25.3, M39.4).
// Routes all playback, recording, and synthesis exclusively through tona-rust-audio-worklet-processor (tonband_wasm) via { type: 'init_wasm' }.
(() => {
    const LOOP_OFF_SENTINEL = 2048.0, MIN_LOOP_BEATS = 0.25, DEFAULT_LOOP_BEATS = 16.0, DEFAULT_BAR_BEATS = 4.0, DEFAULT_METRO_DB = -6.0, AUDIO_WASM_URL = "pkg/tonband_wasm_bg.wasm";
    const g = globalThis, proc = () => g.TonaRustAudioWorkletProcessor;
    let audioCtx = null, workletNode = null, micStream = null, micSourceNode = null;
    let selectedInputDeviceId = null, activeMicDeviceId = null, activeMicChannelCount = 2, activeInputChannelCount = 2, activeInputRoute = "1/2", activeTrackInputRoutes = {}, isInputArmed = false, isTakeRecordingActive = false;
    let inputMonitoringEnabled = false, inputMonitorGain = 1.0, countInBars = 0, autoPunchEnabled = false, latencyCompOffsetMs = 0.0, metronomeVolumeDb = DEFAULT_METRO_DB;
    let lastSessionStateJson = null, wasmBufferPromise = null, windowWasmInitPromise = null;
    let studioPort1Transferred = false, studioPort2Taken = false, windowWasmReady = false, audioBackendMode = "uninitialized";
    const studioWorkerChannel = typeof MessageChannel === "function" ? new MessageChannel() : null;
    const activePunchInPads = new Set(), pendingMessages = [], samplePeaksCache = new Map();
    const state = { currentBeat: 0.0, anchorBeat: 0.0, isPlaying: false, currentBpm: 128.0, anchorTime: 0.0, loopStart: 0.0, loopLen: DEFAULT_LOOP_BEATS, loopEnabled: true, hasScriptEvents: false, peakL: 0.0, peakR: 0.0 };
    const computePeaksCsv = (buf, bins) => proc().computePeaksCsv(buf, bins);
    const wrapAfterLoopEnd = (beat, start, len) => (beat <= 0.0 ? 0.0 : (len > 0.0 && beat >= start + len ? start + ((beat - start) % len) : beat));
    const toUint8 = (r) => (r instanceof Uint8Array ? r : r instanceof ArrayBuffer ? new Uint8Array(r) : ArrayBuffer.isView(r) ? new Uint8Array(r.buffer, r.byteOffset, r.byteLength) : Array.isArray(r) ? new Uint8Array(r) : new Uint8Array(0));
    const parseSongPos = (raw, bpb) => { const p = /^([1-9][0-9]*)(?:\.([1-9][0-9]*))?$/.exec(raw.trim()); return p ? Math.max(0, Number(p[1]) - 1) * bpb + (p[2] !== undefined ? Math.max(0, Number(p[2]) - 1) : 0) : null; };
    const applyScriptHeaderToState = (st, src) => {
        const decl = /(?:^|\n)\s*([a-zA-Z_][a-zA-Z0-9_]*)\s*=/.exec(src), trimmed = src.trim();
        const _decl = decl && decl[1] !== "out" && decl[1] !== "master" && (st.activeFilterNode = decl[1]);
        const bpmM = /(?:^|\n)\s*(?:bpm|tempo)\s*:\s*([0-9]+(?:\.[0-9]+)?)/i.exec(trimmed), meterM = /(?:^|\n)\s*meter\s*:\s*([1-9][0-9]*)\s*\/\s*([1-9][0-9]*)/i.exec(trimmed);
        const bpb = meterM && Number(meterM[1]) > 0 && Number(meterM[2]) > 0 ? Math.max(MIN_LOOP_BEATS, (Number(meterM[1]) / Number(meterM[2])) * 4.0) : DEFAULT_BAR_BEATS;
        const loopM = /(?:^|\n)\s*loop\s+([1-9][0-9]*(?:\.[1-9][0-9]*)?)\s*\.\.\s*([1-9][0-9]*(?:\.[1-9][0-9]*)?)(?:[ \t]+(off)\b)?/i.exec(trimmed);
        const sB = loopM ? parseSongPos(loopM[1], bpb) : null, eB = loopM ? parseSongPos(loopM[2], bpb) : null;
        const _loop = loopM && sB !== null && eB !== null && eB > sB && Object.assign(st, { loopStart: Math.max(0.0, sB), loopLen: Math.max(MIN_LOOP_BEATS, eB - sB), loopEnabled: (loopM[3] || "").toLowerCase() !== "off" });
        Object.assign(st, { hasScriptEvents: trimmed.length > 0, currentBpm: bpmM && Number(bpmM[1]) > 20.0 ? Number(bpmM[1]) : st.currentBpm, beatsPerBar: bpb, hasWrappedLoop: false, lastSentLoopStart: st.loopStart, lastSentLoopLen: st.loopLen, lastSentLoopEnabled: st.loopEnabled, lastSentBpm: bpmM && Number(bpmM[1]) > 20.0 ? Number(bpmM[1]) : st.currentBpm });
        void _decl;
        void _loop;
    };
    const applyLoopToState = (st, ctx, startBeat, lengthBeats, enabled) => {
        const start = Math.max(0.0, Number(startBeat || 0.0)), rawLen = Number(lengthBeats || DEFAULT_LOOP_BEATS), sentinelOff = !Number.isFinite(rawLen) || rawLen >= LOOP_OFF_SENTINEL;
        const loopEnabled = typeof enabled === "boolean" ? enabled : !sentinelOff;
        const len = sentinelOff ? (st.loopLen > 0.0 && st.loopLen < LOOP_OFF_SENTINEL ? st.loopLen : DEFAULT_LOOP_BEATS) : Math.max(MIN_LOOP_BEATS, rawLen);
        if (st.lastSentLoopStart !== undefined && st.lastSentLoopLen !== undefined && st.lastSentLoopEnabled === loopEnabled && Math.abs(st.lastSentLoopStart - start) < 1e-6 && Math.abs(st.lastSentLoopLen - len) < 1e-6)
            return null;
        const cur = proc().computeCurrentBeat(st, ctx), nextBeat = loopEnabled ? wrapAfterLoopEnd(cur, start, len) : Math.max(0.0, cur);
        return (Object.assign(st, { currentBeat: nextBeat, anchorBeat: nextBeat, anchorTime: proc().nowClock(ctx), loopStart: start, loopLen: len, loopEnabled, lastSentLoopStart: start, lastSentLoopLen: len, lastSentLoopEnabled: loopEnabled }), { start, len, enabled: loopEnabled });
    };
    const applyScheduleToState = (st, schedule) => {
        try {
            const p = (typeof schedule === "string" ? JSON.parse(schedule) : schedule);
            Object.assign(st, { loopLen: !st.hasScriptEvents && p && typeof p.totalBeats === "number" && p.totalBeats > 0.0 ? p.totalBeats : st.loopLen, currentBpm: p && typeof p.bpm === "number" && p.bpm > 20.0 ? p.bpm : st.currentBpm, beatsPerBar: p && typeof p.beatsPerBar === "number" && p.beatsPerBar > 0.0 ? p.beatsPerBar : st.beatsPerBar });
        }
        catch (err) {
            console.warn("[TonbandBridge] applyScheduleToState failed:", err);
        }
    };
    const resolveTelemetryJson = (st) => (st.lastTelemetryJson && st.lastTelemetryJsonRunning === st.isPlaying && st.lastTelemetryJsonCpu === (st.cpuLoadPercent ?? 0.0) ? st.lastTelemetryJson : (st.lastTelemetryF32 ? ((st.lastTelemetryJson = proc().formatTelemetryF32ToJson(st.lastTelemetryF32, st.isPlaying, undefined, st.cpuLoadPercent ?? 0.0)), (st.lastTelemetryJsonRunning = st.isPlaying), (st.lastTelemetryJsonCpu = st.cpuLoadPercent ?? 0.0), st.lastTelemetryJson) : (st.lastTelemetryJson ?? null)));
    const outLatSec = () => proc().resolveOutputLatencySec?.(audioCtx, state.outputLatencySec) ?? ((typeof audioCtx?.baseLatency === "number" && Number.isFinite(audioCtx.baseLatency) ? Math.max(0.0, audioCtx.baseLatency) : 0.0) + (typeof audioCtx?.outputLatency === "number" && Number.isFinite(audioCtx.outputLatency) ? Math.max(0.0, audioCtx.outputLatency) : 0.0));
    const roundTripLatencySec = (extraMs) => Math.max(0.0, outLatSec() + (typeof extraMs === "number" && Number.isFinite(extraMs) ? extraMs : latencyCompOffsetMs) / 1000.0);
    const ensureWindowWasm = (source) => (typeof g.tonband_wasm_bindgen !== "function" || !source ? Promise.resolve() : (windowWasmInitPromise ?? (windowWasmInitPromise = g.tonband_wasm_bindgen({ module_or_path: source }).then(() => { windowWasmReady = true; }).catch((err) => { console.warn("[TonbandBridge] window bindgen init failed:", err); windowWasmInitPromise = null; windowWasmReady = false; }))));
    const fetchWasmBytes = () => ((!wasmBufferPromise && typeof fetch === "function" && (wasmBufferPromise = fetch(AUDIO_WASM_URL, { cache: "no-cache" }).then((r) => (r.ok ? r.arrayBuffer() : null)).catch((err) => (console.warn("[TonbandBridge] WASM fetch failed:", err), null)))), wasmBufferPromise || Promise.resolve(null));
    const runFlacWasm = (l, r, sr, bits) => (windowWasmReady ? (g.tonband_wasm_bindgen?.encode_pcm_to_flac_wasm?.(l, r, sr, bits) ?? g.tonband_wasm_bindgen?.encode_flac?.(l, r, sr, bits) ?? new Uint8Array(0)) : new Uint8Array(0));
    const transferStudioPort = (node) => { if (!studioWorkerChannel || studioPort1Transferred)
        return; const msg = ((studioPort1Transferred = true), { type: "attach_studio_worker_port", port: studioWorkerChannel.port1 }); try {
        node.port.postMessage(msg, [studioWorkerChannel.port1]);
    }
    catch (err) {
        console.debug("[TonbandBridge] fallback port attach:", err);
        node.port.postMessage(msg);
    } };
    const connectMic = () => { if (!audioCtx || !workletNode || !micStream || micSourceNode || typeof audioCtx.createMediaStreamSource !== "function")
        return; try {
        const src = (micSourceNode = audioCtx.createMediaStreamSource(micStream));
        void (proc().configureInputNodeChannels?.(src, activeInputChannelCount), proc().configureInputNodeChannels?.(workletNode, activeInputChannelCount), src.connect(workletNode));
    }
    catch (err) {
        console.warn("[TonbandBridge] mic connect failed:", err);
    } };
    const releaseMic = () => { void (micSourceNode && (() => { try {
        micSourceNode?.disconnect();
    }
    catch (err) {
        console.debug("[TonbandBridge] mic disconnect:", err);
    } })(), micStream && micStream.getTracks().forEach((tr) => tr.stop()), (micSourceNode = null), (micStream = null), (activeMicDeviceId = null)); };
    const requestMic = (overrideId) => {
        const clean = typeof overrideId === "string" ? overrideId.trim() : "", target = (clean ? (selectedInputDeviceId = clean) : selectedInputDeviceId);
        if (micStream && (activeMicDeviceId !== target || activeMicChannelCount !== activeInputChannelCount))
            releaseMic();
        if (micStream || typeof navigator === "undefined" || !navigator.mediaDevices || typeof navigator.mediaDevices.getUserMedia !== "function")
            return connectMic();
        const audio = ((activeMicDeviceId = target), (activeMicChannelCount = activeInputChannelCount), proc().buildMicAudioConstraints?.(target, activeInputChannelCount) ?? { autoGainControl: false, noiseSuppression: false, echoCancellation: false, channelCount: { ideal: activeInputChannelCount }, ...(target ? { deviceId: { exact: target } } : {}) });
        navigator.mediaDevices.getUserMedia({ audio }).then((s) => ((micStream = s), ensureAudioContext(), connectMic())).catch((err) => ((activeMicDeviceId = null), console.warn("[TonbandBridge] getUserMedia unavailable:", err)));
    };
    const onWorkletMsg = (ev, ctx) => {
        const d = ev && ev.data;
        if (d && d.type === "take_recording_chunk" && d.pcmLeft instanceof Float32Array && !d.isFinal && workletNode?.port) {
            const repL = new Float32Array(d.pcmLeft.length), repR = new Float32Array(d.pcmLeft.length);
            try {
                workletNode.port.postMessage({ type: "return_take_chunk_buffer", pcmLeft: repL, pcmRight: repR }, [repL.buffer, repR.buffer]);
            }
            catch (err) {
                console.debug("[TonbandBridge] recycle chunk skipped:", err);
            }
        }
        if (d && (d.type === "take_recording_stopped" || d.type === "take_count_in_cancelled") && !d.autoContinue)
            isTakeRecordingActive = false;
        if (d && d.type === "session_state_updated" && typeof d.sessionStateJson === "string")
            lastSessionStateJson = d.sessionStateJson;
        if (d && d.type === "session_recording_stopped")
            lastSessionStateJson = g.TonaLiveSessionBridge?.onSessionRecordingStoppedMessage?.(d) ?? lastSessionStateJson;
        proc().recordPortTelemetry(state, ev, ctx);
    };
    const bindFade = () => g.TonaLiveSessionBridge?.bindLifecycleFadeHandlers?.(() => audioCtx, () => state.isPlaying);
    const resumeCtx = (ctx) => g.TonaLiveSessionBridge?.resumeWithFade ? g.TonaLiveSessionBridge.resumeWithFade(ctx) : (ctx && ctx.state !== "running" && ctx.resume().catch((err) => console.warn("[TonbandBridge] resume:", err)));
    const freshPlay = (m) => (m.type === "set_playing" && m.playing ? { ...m, bpm: state.currentBpm, outputLatencySec: (state.outputLatencySec = outLatSec()) } : m);
    function ensureAudioContext(activate = false, deferPlay = false) {
        const Ctx = typeof AudioContext !== "undefined" ? AudioContext : g.webkitAudioContext;
        if (!audioCtx && typeof Ctx === "function") {
            try {
                const ctx = (audioCtx = new Ctx()), sync = { active: true };
                bindFade();
                void (proc().connectAudioNode(ctx, fetchWasmBytes(), (ev) => onWorkletMsg(ev, ctx), (node, wasmSource, isFallback) => {
                    workletNode = ((audioBackendMode = isFallback ? "scheduled_buffer_fallback" : "audio_worklet"), void (isFallback && ensureWindowWasm(wasmSource)), proc().configureInputNodeChannels?.(node, activeInputChannelCount), transferStudioPort(node), node.port.postMessage({ type: "init_wasm", wasmBytes: wasmSource, sampleRate: ctx.sampleRate, outputLatencySec: outLatSec() }), node);
                    connectMic();
                    const sentPlay = pendingMessages.splice(0).reduce((acc, pm) => (node.port.postMessage(freshPlay(pm)), pm.type === "set_playing" ? Boolean(pm.playing) : acc), false);
                    if (state.isPlaying && !sentPlay && !(deferPlay && sync.active))
                        node.port.postMessage({ type: "set_playing", playing: true, bpm: state.currentBpm, outputLatencySec: (state.outputLatencySec = outLatSec()) });
                    proc().preloadSample?.("drum_break_120bpm.wav", () => ctx, computePeaksCsv, samplePeaksCache, (m) => postToWorklet(m, false));
                }), (sync.active = false));
            }
            catch (err) {
                return (console.warn("[TonbandBridge] AudioContext init failed:", err), null);
            }
        }
        return (audioCtx && (audioCtx.state !== "running" || (activate && g.TonaLiveSessionBridge?.isFadingOut?.(audioCtx))) && void resumeCtx(audioCtx), audioCtx);
    }
    const postToWorklet = (msg, activate, transfer) => {
        const hadCtx = Boolean(audioCtx), _c = (activate || hadCtx) && ensureAudioContext(activate, msg.type === "set_playing" && Boolean(msg.playing));
        void _c;
        if (!workletNode?.port) {
            pendingMessages.push(msg);
            return;
        }
        if (transfer && transfer.length > 0) {
            try {
                return workletNode.port.postMessage(msg, transfer);
            }
            catch (err) {
                console.debug("[TonbandBridge] transfer fallback:", err);
            }
        }
        workletNode.port.postMessage(hadCtx ? msg : freshPlay(msg));
    };
    const syncClock = () => { const cur = proc().computeCurrentBeat(state, audioCtx); return (Object.assign(state, { currentBeat: cur, anchorBeat: cur, anchorTime: proc().nowClock(audioCtx) }), cur); };
    const secRef = (ref, idxKey) => (typeof ref === "number" && Number.isFinite(ref) ? { [idxKey]: Math.max(0, Math.floor(ref)) } : { sectionName: String(ref || "0").trim().replace(/^#/, "") });
    const postSamplePcm = (name, xfer, sr, ch, csv) => postToWorklet((proc().registerCustomSamplePath?.(name), void (csv && (samplePeaksCache.set(name, csv), samplePeaksCache.set(name.split("/").pop() || name, csv))), { type: "load_sample_pcm", sampleName: name, pcm: xfer, sampleRate: sr, channels: ch }), false, [xfer.buffer]);
    const bridge = {
        init: () => (void fetchWasmBytes(), bindFade(), void proc()?.bindGestureUnlock?.(() => ensureAudioContext(true))),
        resumeContext: () => resumeCtx(audioCtx),
        suspendContext: () => g.TonaLiveSessionBridge?.suspendWithFade ? g.TonaLiveSessionBridge.suspendWithFade(audioCtx) : audioCtx?.suspend?.().catch((err) => console.warn("[TonbandBridge] suspend:", err)),
        isContextSuspended: () => (audioCtx ? audioCtx.state === "suspended" : false),
        getWorkletNode: () => workletNode,
        getMessagePort: () => (workletNode ? workletNode.port : null),
        postWorkletCommand: (msg, activate = false) => void (msg && typeof msg === "object" && typeof msg.type === "string" && msg.type && postToWorklet(msg, Boolean(activate))),
        takeStudioWorkerAudioPort: () => (!studioWorkerChannel || studioPort2Taken ? null : ((studioPort2Taken = true), studioWorkerChannel.port2)),
        getLastPeaks: () => ({ peakL: state.peakL, peakR: state.peakR, currentBeat: bridge.getCurrentBeat(), isPlaying: state.isPlaying }),
        getAudioHealthStats: () => ({ blocksProcessed: state.blocksProcessed || 0, nonSilentBlocks: state.nonSilentBlocks || 0, maxSampleJump: state.maxSampleJump || 0.0, glitchClickCount: state.glitchClickCount || 0, scriptReloadCount: state.scriptReloadCount || 0, scheduleSyncCount: state.scheduleSyncCount || 0, paramUpdateCount: state.paramUpdateCount || 0, pendingBarSwapBeat: typeof state.pendingBarSwapBeat === "number" ? state.pendingBarSwapBeat : -1.0, currentBeat: proc().computeCurrentBeat(state, audioCtx), isPlaying: state.isPlaying, peakL: state.peakL, peakR: state.peakR, audioBackendMode: audioBackendMode !== "uninitialized" ? audioBackendMode : (proc()?._audioBackendMode ?? "uninitialized") }),
        getLoopState: () => JSON.stringify({ loopStart: state.loopStart, loopLen: state.loopLen, loopEnabled: state.loopEnabled, bpm: state.currentBpm, hasScriptEvents: state.hasScriptEvents }),
        getLastLoadedScript: () => state.lastLoadedScript ?? "",
        ingestWorkletMessage: (data) => onWorkletMsg({ data }, audioCtx),
        getLatestTelemetryJson: () => resolveTelemetryJson(state),
        getTelemetrySeq: () => state.telemetrySeq ?? 0,
        getLatestTelemetryF32: () => state.lastTelemetryF32 ?? null,
        getLatestCpuLoadPercent: () => state.cpuLoadPercent ?? 0.0,
        getTelemetryManifestSeq: () => proc()._latestTelemetryManifestSeq ?? 0,
        getTelemetryManifestJson: () => proc()._latestTelemetryManifestJson ?? null,
        loadScript: (source) => { const text = String(source || ""); if (text.length === 0 || text !== state.lastLoadedScript) {
            applyScriptHeaderToState(((state.lastLoadedScript = text), state), text);
            void (audioCtx && proc().preloadScriptSamples?.(text, () => audioCtx, computePeaksCsv, samplePeaksCache, (m) => postToWorklet(m, false)));
            postToWorklet({ type: "load_script", source: text }, false);
        } },
        loadCompiledGraph: (source, compiledGraphJson, quantized) => { const text = String(source || ""), gJson = String(compiledGraphJson || ""); void ((state.lastLoadedScript = text), text && applyScriptHeaderToState(state, text), text && audioCtx && proc().preloadScriptSamples?.(text, () => audioCtx, computePeaksCsv, samplePeaksCache, (m) => postToWorklet(m, false))); postToWorklet({ type: "load_script", source: text, compiledGraphJson: gJson, ...(typeof quantized === "boolean" ? { quantized } : {}) }, false); },
        setSchedule: (s) => void ((!String(s || "") || state.lastSentSchedule !== String(s || "")) && postToWorklet(((state.lastSentSchedule = String(s || "")), applyScheduleToState(state, String(s || "")), { type: "set_schedule", schedule: String(s || "") }), false)),
        setLoop: (startBeat, lengthBeats, enabled) => { const r = applyLoopToState(state, audioCtx, startBeat, lengthBeats, enabled); void (r && postToWorklet({ type: "set_loop", startBeat: r.start, lengthBeats: r.len, enabled: r.enabled }, false)); },
        setNodeParameter: (nodeName, paramName, value) => {
            const n = proc().trackActiveFilterNode(state, nodeName), p = String(paramName || ""), v = Number(value || 0.0);
            if ((n === "master" || n === "__tona_loudness__" || n === "__vibe_loudness__") && p === "reset_loudness_meter")
                return void (v >= 0.5 && bridge.resetLoudnessMeter());
            if (n === "master" && p === "input_monitoring")
                return bridge.setInputMonitoring(v >= 0.5);
            if (n === "master" && p === "count_in_bars")
                return bridge.setCountInBars(v);
            if (n === "master" && p === "auto_punch")
                return bridge.setAutoPunch(v >= 0.5);
            if (n === "master" && p === "latency_comp_offset_ms")
                return bridge.setLatencyCompOffsetMs(v);
            postToWorklet({ type: "set_node_parameter", nodeName: n, paramName: p, value: v }, false);
        },
        setTrackSolo: (trackName, solo) => postToWorklet({ type: "set_track_solo", trackName: String(trackName || ""), solo: Boolean(solo) }, false),
        setSelectedTrack: (trackName) => void (String(trackName || "").trim() && postToWorklet({ type: "set_selected_track", trackName: String(trackName || "").trim() }, false)),
        setMetronome: (enabled, volumeDb) => postToWorklet(((metronomeVolumeDb = typeof volumeDb === "number" && Number.isFinite(volumeDb) ? volumeDb : metronomeVolumeDb), { type: "set_metronome", enabled: Boolean(enabled), volumeDb: metronomeVolumeDb }), Boolean(enabled)),
        setCalibrationTestTone: (enabled, frequencyHz, levelDb) => postToWorklet({ type: "set_calibration_test_tone", enabled: Boolean(enabled), frequencyHz: Number(frequencyHz || 440.0), levelDb: typeof levelDb === "number" ? levelDb : -12.0 }, Boolean(enabled)),
        setPlaying: (playing, bpm) => {
            const next = Boolean(playing), nextBpm = Number(bpm) > 20.0 ? Number(bpm) : state.currentBpm, was = state.isPlaying, lat = outLatSec();
            if (was === next && Math.abs(state.currentBpm - nextBpm) < 1e-6 && !(next && state.pendingPausedSeek))
                return;
            const cur = syncClock(), seek = !was && next && Boolean(state.pendingPausedSeek);
            postToWorklet((Object.assign(state, { isPlaying: next, currentBpm: nextBpm, outputLatencySec: lat, pendingPausedSeek: next ? false : Boolean(state.pendingPausedSeek) }), seek ? { type: "set_playing", playing: next, bpm: nextBpm, beat: cur, outputLatencySec: lat } : { type: "set_playing", playing: next, bpm: nextBpm, outputLatencySec: lat }), next);
        },
        seekToBeat: (beat) => { const t = Math.max(0.0, Number(beat || 0.0)); postToWorklet((Object.assign(state, { currentBeat: t, anchorBeat: t, anchorTime: proc().nowClock(audioCtx), hasWrappedLoop: state.loopEnabled && state.loopLen > 0.0 && t >= state.loopStart + state.loopLen, pendingPausedSeek: !state.isPlaying }), { type: "seek_to_beat_warm", targetBeat: t, preRollBeats: 0.25 }), false); },
        resetLoudnessMeter: () => postToWorklet({ type: "reset_loudness_meter" }, false),
        getCurrentBeat: () => proc().computeCurrentBeat(state, audioCtx),
        setBpm: (bpm) => { const nb = Number(bpm || 120.0); if (state.lastSentBpm === undefined || Math.abs(state.lastSentBpm - nb) >= 1e-6)
            postToWorklet((syncClock(), Object.assign(state, { currentBpm: nb, lastSentBpm: nb }), { type: "set_bpm", bpm: nb }), false); },
        setFilterCutoff: (hz, nodeName) => void (String(nodeName || state.activeFilterNode || "").trim() && postToWorklet({ type: "set_node_parameter", nodeName: String(nodeName || state.activeFilterNode || "").trim(), paramName: "cutoff", value: Number(hz) }, false)),
        setResonance: (res, nodeName) => void (String(nodeName || state.activeFilterNode || "").trim() && postToWorklet({ type: "set_node_parameter", nodeName: String(nodeName || state.activeFilterNode || "").trim(), paramName: "res", value: Number(res) }, false)),
        setMasterVolumeDb: (db) => postToWorklet({ type: "set_node_parameter", nodeName: "master", paramName: "volume_db", value: Number(db) }, false),
        setSynthParams: (attackMs, decayMs, sustain, releaseMs, drive, reverbMix) => postToWorklet({ type: "set_synth_params", attackMs, decayMs, sustain, releaseMs, drive, reverbMix }, false),
        setPunchInFx: (fxSlug, active, intensity) => {
            const slug = String(fxSlug || "").trim(), on = Boolean(active);
            void (slug && (on ? activePunchInPads.add(slug) : activePunchInPads.delete(slug)));
            postToWorklet({ type: "set_punch_in_pad", fxSlug: slug, active: on, intensity }, on);
        },
        setPunchInPad: (padId, active, intensity) => bridge.setPunchInFx(padId, active, intensity),
        getActivePunchInPads: () => Array.from(activePunchInPads),
        launchClipSlot: (trackId, sectionOrSlot, now) => { const t = String(trackId || "").trim(); if (t)
            postToWorklet({ type: "launch_clip_slot", trackId: t, ...secRef(sectionOrSlot, "slotIndex"), now: Boolean(now) }, true); },
        launchScene: (sectionOrIndex, now) => postToWorklet({ type: "launch_scene", ...secRef(sectionOrIndex, "sceneIndex"), now: Boolean(now) }, true),
        stopClipTrack: (trackId, now) => { const t = String(trackId || "").trim(); if (t)
            postToWorklet({ type: "stop_clip_track", trackId: t, now: Boolean(now) }, false); },
        setLaunchQuantize: (quantizeBeats) => postToWorklet({ type: "set_launch_quantize", quantizeBeats: Math.max(0.0, Number(quantizeBeats ?? (state.beatsPerBar ?? DEFAULT_BAR_BEATS))) }, false),
        setFollowAction: (sectionOrIndex, action, repeats) => postToWorklet({ type: "set_follow_action", ...secRef(sectionOrIndex, "sceneIndex"), action: String(action || "repeat").trim() || "repeat", repeats: Math.max(1, Math.round(Number(repeats ?? 1))) }, false),
        morphToSection: (sectionName, morphBars) => { const s = String(sectionName || "").trim().replace(/^#/, ""); if (s)
            postToWorklet({ type: "morph_to_section", sectionName: s, morphBars: Math.max(MIN_LOOP_BEATS, Number(morphBars ?? DEFAULT_BAR_BEATS)) }, true); },
        backToArrangement: (now) => postToWorklet({ type: "back_to_arrangement", now: now !== undefined ? Boolean(now) : true }, false),
        setSessionRecordingArmed: (armed) => g.TonaLiveSessionBridge?.requestSetSessionRecordingArmed?.(Boolean(armed), Boolean(workletNode?.port), postToWorklet) ?? (postToWorklet({ type: "set_session_recording_armed", armed: Boolean(armed) }, Boolean(armed)), Promise.resolve("[]")),
        getLiveSessionState: () => lastSessionStateJson,
        playNote: (noteName, durationSec, waveform, velocity) => postToWorklet({ type: "play_note", noteName, durationSec, waveform, velocity }, true),
        noteOff: (noteName, instrumentId) => postToWorklet({ type: "note_off", noteName: String(noteName ?? ""), ...(instrumentId ? { instrumentId: String(instrumentId) } : {}) }, false),
        playDrum: (drumType, velocity) => postToWorklet({ type: "play_drum", drumType, velocity }, true),
        previewInstrument: (slug, note = "C4", velocity = 0.85, durationSec = 0.5) => void (String(slug ?? "").trim() && postToWorklet({ type: "preview_instrument", slug: String(slug).trim(), note: String(note || "C4"), velocity: Number(velocity ?? 0.85), durationSec: Number(durationSec ?? 0.5) }, true)),
        previewSample: (sampleName, maxDurationSec) => (void proc().preloadSample?.(sampleName, ensureAudioContext, computePeaksCsv, samplePeaksCache, (m) => postToWorklet(m, false)), postToWorklet({ type: "preview_sample", sampleName: String(sampleName ?? "").trim(), maxDurationSec: Math.max(0.05, Math.min(4.0, Number(maxDurationSec ?? 4.0) || 4.0)) }, true)),
        playSampleSlice: (sampleName, sliceIndex, sliceCount, startRatio, endRatio, durationSec, pitchSemitones, cutoffHz, resonanceQ, velocity, repeatCount, isReversed, filterType) => (void proc().preloadSample?.(sampleName, ensureAudioContext, computePeaksCsv, samplePeaksCache, (m) => postToWorklet(m, false)), postToWorklet({ type: "play_sample_slice", sampleName, sliceIndex, sliceCount, startRatio, endRatio, durationSec, pitchSemitones, cutoffHz, resonanceQ, velocity, repeatCount, isReversed, filterType }, true)),
        setInputDevice: (deviceId) => void (((selectedInputDeviceId = (typeof deviceId === "string" ? deviceId.trim() : "") || null), (isInputArmed || isTakeRecordingActive) && requestMic(selectedInputDeviceId))),
        setInputRouting: (channelCount, inputRoute, trackRoutesJson) => {
            const cfg = proc().normalizeInputRouting?.(channelCount, inputRoute, trackRoutesJson) ?? { channelCount: Math.max(1, Math.min(64, Math.round(Number(channelCount) || 2))), inputRoute: String(inputRoute || "1/2").trim() || "1/2", trackRoutes: {} };
            postToWorklet((void ((activeInputChannelCount = cfg.channelCount), (activeInputRoute = cfg.inputRoute), (activeTrackInputRoutes = cfg.trackRoutes), proc().configureInputNodeChannels?.(micSourceNode, activeInputChannelCount), proc().configureInputNodeChannels?.(workletNode, activeInputChannelCount), micStream && activeMicChannelCount !== activeInputChannelCount && (isInputArmed || isTakeRecordingActive) && requestMic()), { type: "set_input_routing", cmd: "set_input_routing", channelCount: activeInputChannelCount, inputRoute: activeInputRoute, trackRoutes: activeTrackInputRoutes }), false);
        },
        setInputMonitoring: (enabled, gain) => {
            inputMonitoringEnabled = ((inputMonitorGain = typeof gain === "number" && Number.isFinite(gain) ? Math.max(0.0, Math.min(2.0, gain)) : inputMonitorGain), Boolean(enabled));
            void (inputMonitoringEnabled && isInputArmed && requestMic());
            postToWorklet({ type: "set_input_monitoring", enabled: inputMonitoringEnabled, gain: inputMonitorGain }, inputMonitoringEnabled);
        },
        setCountInBars: (bars) => void (countInBars = Math.round(Number(bars || 0)) >= 2 ? 2 : (Math.round(Number(bars || 0)) >= 1 ? 1 : 0)),
        setAutoPunch: (enabled) => void (autoPunchEnabled = Boolean(enabled)),
        setLatencyCompOffsetMs: (offsetMs) => void (latencyCompOffsetMs = Number.isFinite(Number(offsetMs)) ? Math.max(-250.0, Math.min(250.0, Number(offsetMs))) : 0.0),
        cacheSampleWavBytes: (sampleName, wavBytes) => void (String(sampleName || "").trim() && toUint8(wavBytes).byteLength > 0 && proc().cacheSampleWavBytes?.(String(sampleName || "").trim(), toUint8(wavBytes))),
        getRoundTripLatencyMs: () => roundTripLatencySec() * 1000.0,
        getRecordingConfig: () => ({ inputDeviceId: selectedInputDeviceId, inputChannelCount: activeInputChannelCount, inputRoute: activeInputRoute, trackInputRoutes: { ...activeTrackInputRoutes }, inputMonitoring: inputMonitoringEnabled, inputMonitorGain, countInBars, autoPunch: autoPunchEnabled, latencyCompOffsetMs, roundTripLatencyMs: roundTripLatencySec() * 1000.0, isRecording: isTakeRecordingActive }),
        armAudioInput: (trackId, armed, deviceId) => {
            isInputArmed = Boolean(armed);
            selectedInputDeviceId = typeof deviceId === "string" && deviceId.trim() ? deviceId.trim() : selectedInputDeviceId;
            void (isInputArmed ? requestMic() : (!isTakeRecordingActive && releaseMic()));
            postToWorklet({ type: "arm_input", trackId, armed: isInputArmed }, isInputArmed);
        },
        startInputRecording: (trackId, startBeat, opts) => {
            if (isTakeRecordingActive)
                return;
            isTakeRecordingActive = (void (opts?.deviceId && (selectedInputDeviceId = opts.deviceId.trim() || null)), requestMic(), true);
            const latFrames = Math.max(0, Math.round(roundTripLatencySec(opts?.latencyCompOffsetMs) * (audioCtx?.sampleRate ?? 48000)));
            postToWorklet({ type: "start_take_recording", trackId, startBeat, countInBars: typeof opts?.countInBars === "number" ? opts.countInBars : countInBars, beatsPerBar: state.beatsPerBar ?? DEFAULT_BAR_BEATS, autoPunch: typeof opts?.autoPunch === "boolean" ? opts.autoPunch : autoPunchEnabled, ...(typeof opts?.punchInBeat === "number" ? { punchInBeat: opts.punchInBeat } : {}), ...(typeof opts?.punchOutBeat === "number" ? { punchOutBeat: opts.punchOutBeat } : {}), ...(typeof opts?.chunkFrames === "number" ? { chunkFrames: opts.chunkFrames } : {}), ...(typeof opts?.takeName === "string" && opts.takeName.trim() ? { takeName: opts.takeName.trim() } : {}), latencyCompFrames: latFrames }, true);
        },
        stopInputRecording: (trackId, endBeat) => {
            if (!isTakeRecordingActive)
                return;
            postToWorklet(((isTakeRecordingActive = false), { type: "stop_take_recording", trackId, endBeat, latencyCompFrames: Math.max(0, Math.round(roundTripLatencySec() * (audioCtx?.sampleRate ?? 48000))) }), false);
            if (!isInputArmed || !inputMonitoringEnabled)
                releaseMic();
        },
        loadSamplePcm: (sampleName, pcm, sampleRate, channels) => {
            const n = String(sampleName || "uploaded_sample.wav").trim() || "uploaded_sample.wav", ch = Math.max(1, Math.round(Number(channels || 1))), xfer = pcm instanceof Float32Array ? pcm.slice() : (Array.isArray(pcm) ? new Float32Array(pcm) : new Float32Array(0));
            void (xfer.length > 0 && postSamplePcm(n, xfer, Math.max(8000, Number(sampleRate || 48000)), ch, proc().computeInterleavedPeaksCsv?.(xfer, ch, 64) || ""));
        },
        loadCustomSampleWavBytes: (sampleName, wavBytes) => {
            const n = String(sampleName || "uploaded_sample.wav").trim() || "uploaded_sample.wav", u8 = toUint8(wavBytes), ctx = u8.byteLength > 0 ? (proc().cacheSampleWavBytes?.(n, u8), ensureAudioContext()) : null;
            void (ctx && typeof ctx.decodeAudioData === "function" && ctx.decodeAudioData(u8.slice().buffer).then((buf) => { const { pcm, channels } = proc().extractInterleavedPcm(buf); postSamplePcm(n, pcm.byteOffset === 0 && pcm.byteLength === pcm.buffer.byteLength ? pcm : pcm.slice(), buf.sampleRate, channels, computePeaksCsv(buf, 64)); }).catch((err) => console.warn("[TonbandBridge] loadCustomSampleWavBytes failed:", n, err)));
        },
        decodeEncodedAudioToWavBytes: (audioBytes) => proc().decodeEncodedAudioToWavBytes?.(toUint8(audioBytes), ensureAudioContext) ?? Promise.resolve(new Uint8Array(0)),
        encodePcmToFlac: (l, r, sr, bits = 16) => (windowWasmInitPromise !== null && windowWasmReady ? runFlacWasm(l, r, sr, bits) : (void fetchWasmBytes().then(ensureWindowWasm), new Uint8Array(0))),
        encodePcmToFlacAsync: (l, r, sr, bits = 16) => (windowWasmReady ? Promise.resolve(runFlacWasm(l, r, sr, bits)) : fetchWasmBytes().then(ensureWindowWasm).then(() => runFlacWasm(l, r, sr, bits))),
        encodePcmToWav16: (l, r, sr) => proc()?.encodePcmToWav16Js?.(l, r, sr) ?? (windowWasmReady ? g.tonband_wasm_bindgen?.encode_pcm_to_wav16_wasm?.(l, r, sr) ?? new Uint8Array(0) : new Uint8Array(0)),
        exportMuxedAudioVideo: (options) => (g.TonaWebVideoMuxer?.muxAudioAndCanvasToVideo ? g.TonaWebVideoMuxer.muxAudioAndCanvasToVideo(options) : Promise.reject(new Error("TonaWebVideoMuxer is unavailable in this browser runtime"))),
        getSamplePeaksCsv: (name) => samplePeaksCache.get(String(name || "")) || "",
        getSampleWavBytes: (name) => proc().getSampleWavBytes?.(name) || null,
        pickAndUploadAudioFile: (cb) => proc().pickAudioFile((ab) => { const c = ensureAudioContext(); return c ? c.decodeAudioData(ab) : Promise.reject(new Error("No AudioContext")); }, computePeaksCsv, samplePeaksCache, (m) => postToWorklet(m, true), cb),
        probeWebGpuCompute: () => proc()?.probeWebGpuCompute?.() ?? Promise.resolve({ supported: false, available: false, backend: "unavailable", adapterName: "", architecture: "", maxStorageBufferBindingSize: 0, maxComputeInvocationsPerWorkgroup: 0, reason: "TonaRustAudioWorkletProcessor unavailable" }),
        getWebGpuStatus: () => proc()?.getWebGpuStatus?.() ?? { supported: false, available: false, backend: "unavailable", adapterName: "", architecture: "", maxStorageBufferBindingSize: 0, maxComputeInvocationsPerWorkgroup: 0, reason: "WebGPU compute probe not yet executed" },
    };
    g.TonbandBridge = bridge;
    proc()?.bindGestureUnlock?.(() => ensureAudioContext(true));
    proc()?.bootWebAppShell?.();
})();
