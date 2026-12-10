"use strict";
// Typed Live Session Launcher & independent multi-pad Master Punch-In FX protocol bridge (`M39.7`).
// Compiled from TypeScript (`src/worker/live_session_bridge.ts`) via `tsc -p tsconfig.worker.json` into `tona/web/live_session_bridge.js`.
(() => {
    const PUNCH_IN_PAD_SLUGS = [
        'stutter16',
        'stutter32',
        'tape_stop',
        'spin_up',
        'dj_filter_lp',
        'dj_filter_hp',
        'space_wash',
        'freeze',
        'bit_crush',
        'rhythmic_gate',
        'sub_drop',
    ];
    /**
     * Tracks independent per-pad hold/release state so releasing Pad A never clears Pad B.
     */
    class IndependentPunchInPadTracker {
        constructor() {
            this.intensities = new Map();
        }
        setPad(slug, active, intensity) {
            const clean = slug.trim().toLowerCase();
            if (!clean)
                return this.bitmask();
            const clamped = Number.isFinite(intensity) ? Math.max(0.05, Math.min(1.0, intensity)) : 0.85;
            if (active) {
                this.intensities.set(clean, clamped);
            }
            else {
                this.intensities.delete(clean);
            }
            return this.bitmask();
        }
        clearAll() {
            this.intensities.clear();
        }
        isActive(slug) {
            return this.intensities.has(slug.trim().toLowerCase());
        }
        activeSlugs() {
            return Array.from(this.intensities.keys());
        }
        count() {
            return this.intensities.size;
        }
        bitmask() {
            let mask = 0;
            for (let i = 0; i < PUNCH_IN_PAD_SLUGS.length; i += 1) {
                if (this.intensities.has(PUNCH_IN_PAD_SLUGS[i])) {
                    mask |= 1 << i;
                }
            }
            return mask;
        }
    }
    function resolveSectionRefFromMsg(msg) {
        const rawName = typeof msg.sectionName === 'string' ? msg.sectionName.trim() : '';
        if (rawName)
            return rawName.replace(/^#/, '');
        if (typeof msg.section === 'string' && msg.section.trim()) {
            return msg.section.trim().replace(/^#/, '');
        }
        if (typeof msg.slotIndex === 'number' && Number.isFinite(msg.slotIndex)) {
            return String(Math.max(0, Math.floor(msg.slotIndex)));
        }
        if (typeof msg.sceneIndex === 'number' && Number.isFinite(msg.sceneIndex)) {
            return String(Math.max(0, Math.floor(msg.sceneIndex)));
        }
        return '0';
    }
    function dispatchLiveSessionWorkletCommand(runtime, msg, padTracker) {
        const type = typeof msg.type === 'string' ? msg.type : '';
        switch (type) {
            case 'launch_clip_slot': {
                const trackId = String(msg.trackId ?? msg.track_id ?? '').trim();
                const secRef = resolveSectionRefFromMsg(msg);
                const now = Boolean(msg.now);
                if (runtime && trackId) {
                    runtime.launch_clip_slot?.(trackId, secRef, now);
                }
                return {
                    handled: true,
                    eventType: 'session_state_updated',
                    sessionStateJson: runtime?.session_state_json?.(),
                };
            }
            case 'launch_scene': {
                const secRef = resolveSectionRefFromMsg(msg);
                const now = Boolean(msg.now);
                runtime?.launch_scene?.(secRef, now);
                return {
                    handled: true,
                    eventType: 'session_state_updated',
                    sessionStateJson: runtime?.session_state_json?.(),
                };
            }
            case 'stop_clip_track': {
                const trackId = String(msg.trackId ?? msg.track_id ?? '').trim();
                const now = Boolean(msg.now);
                if (runtime && trackId) {
                    runtime.stop_clip_track?.(trackId, now);
                }
                return {
                    handled: true,
                    eventType: 'session_state_updated',
                    sessionStateJson: runtime?.session_state_json?.(),
                };
            }
            case 'set_launch_quantize': {
                const beats = Math.max(0.0, Number(msg.quantizeBeats ?? msg.quantize_beats ?? 4.0));
                runtime?.set_launch_quantize?.(beats);
                return {
                    handled: true,
                    eventType: 'session_state_updated',
                    sessionStateJson: runtime?.session_state_json?.(),
                };
            }
            case 'set_follow_action':
            case 'set_cell_follow_action': {
                const secRef = resolveSectionRefFromMsg(msg);
                const trackId = String(msg.trackId ?? msg.track_id ?? '').trim();
                const action = String(msg.action ?? 'repeat').trim() || 'repeat';
                const repeats = Math.max(1, Math.round(Number(msg.repeats ?? 1)));
                if (trackId) {
                    runtime?.set_cell_follow_action?.(secRef, trackId, action, repeats);
                }
                else {
                    runtime?.set_follow_action?.(secRef, action, repeats);
                }
                return {
                    handled: true,
                    eventType: 'session_state_updated',
                    sessionStateJson: runtime?.session_state_json?.(),
                };
            }
            case 'morph_to_section': {
                const secRef = resolveSectionRefFromMsg(msg);
                const morphBars = Math.max(0.25, Number(msg.morphBars ?? msg.morph_bars ?? 4.0));
                const rawCurve = typeof msg.curve === 'string' && msg.curve.trim() ? msg.curve.trim() : undefined;
                const rawQuant = msg.quantizedBeats ?? msg.quantized_beats ?? msg.quantizeBeats ?? msg.quantize_beats;
                const quantizedBeats = typeof rawQuant === 'number' && Number.isFinite(rawQuant) ? Math.max(0.0, rawQuant) : undefined;
                if (!runtime || !secRef || typeof runtime.morph_to_section !== 'function') {
                    return { handled: false };
                }
                try {
                    if (quantizedBeats !== undefined)
                        runtime.set_launch_quantize?.(quantizedBeats);
                    const durationBeats = runtime.morph_to_section(secRef, morphBars);
                    return {
                        handled: true,
                        eventType: 'section_morph_started',
                        sectionName: secRef,
                        morphBars,
                        ...(rawCurve !== undefined ? { curve: rawCurve } : {}),
                        ...(quantizedBeats !== undefined ? { quantizedBeats } : {}),
                        durationBeats,
                        sessionStateJson: runtime.session_state_json?.(),
                    };
                }
                catch (err) {
                    return { handled: true, eventType: 'fx_error', error: String(err) };
                }
            }
            case 'back_to_arrangement': {
                const now = msg.now !== undefined ? Boolean(msg.now) : true;
                runtime?.back_to_arrangement?.(now);
                return {
                    handled: true,
                    eventType: 'session_state_updated',
                    sessionStateJson: runtime?.session_state_json?.(),
                };
            }
            case 'set_session_recording_armed': {
                const armed = Boolean(msg.armed);
                if (runtime) {
                    try {
                        runtime.set_session_recording_armed?.(armed);
                        const recordedSpansJson = !armed
                            ? (runtime.drain_session_recorded_spans_json?.() ?? '[]')
                            : undefined;
                        return {
                            handled: true,
                            eventType: armed ? 'session_state_updated' : 'session_recording_stopped',
                            recordingArmed: armed,
                            ...(recordedSpansJson !== undefined ? { recordedSpansJson } : {}),
                            sessionStateJson: runtime.session_state_json?.(),
                        };
                    }
                    catch (err) {
                        return { handled: true, eventType: 'fx_error', error: String(err) };
                    }
                }
                return {
                    handled: true,
                    eventType: armed ? 'session_state_updated' : 'session_recording_stopped',
                    recordingArmed: armed,
                    ...(!armed ? { recordedSpansJson: '[]' } : {}),
                };
            }
            case 'set_punch_in_pad':
            case 'trigger_punch_in_fx': {
                const slug = String(msg.fxSlug ?? msg.padId ?? msg.fx ?? '').trim();
                if (!slug)
                    return { handled: true };
                const active = Boolean(msg.active);
                const intensity = Number(msg.intensity ?? 0.85);
                const mask = padTracker.setPad(slug, active, intensity);
                if (runtime) {
                    try {
                        if (typeof runtime.set_punch_in_pad === 'function') {
                            runtime.set_punch_in_pad(slug, active, intensity);
                        }
                        else {
                            runtime.trigger_punch_in_fx?.(slug, active, intensity);
                        }
                    }
                    catch (err) {
                        return { handled: true, eventType: 'fx_error', error: String(err) };
                    }
                }
                return {
                    handled: true,
                    eventType: 'punch_in_pads_updated',
                    activePadCount: padTracker.count(),
                    activePadSlugs: padTracker.activeSlugs(),
                    activePadMask: mask,
                };
            }
            default:
                return { handled: false };
        }
    }
    let lastRecordedSessionSpansJson = null;
    const pendingDisarmResolvers = [];
    function onSessionRecordingStoppedMessage(msg) {
        if (!msg || msg.type !== 'session_recording_stopped')
            return null;
        const spansJson = typeof msg.recordedSpansJson === 'string' ? msg.recordedSpansJson : '[]';
        lastRecordedSessionSpansJson = spansJson;
        while (pendingDisarmResolvers.length > 0)
            pendingDisarmResolvers.shift()?.(spansJson);
        return typeof msg.sessionStateJson === 'string' ? msg.sessionStateJson : null;
    }
    function requestSetSessionRecordingArmed(armed, hasActivePort, postToWorklet) {
        if (armed) {
            lastRecordedSessionSpansJson = null;
            postToWorklet({ type: 'set_session_recording_armed', armed: true }, true);
            return Promise.resolve('[]');
        }
        if (!hasActivePort) {
            postToWorklet({ type: 'set_session_recording_armed', armed: false }, false);
            return Promise.resolve(lastRecordedSessionSpansJson ?? '[]');
        }
        return new Promise((resolve) => {
            let settled = false;
            const finish = (json) => {
                if (!settled) {
                    settled = true;
                    resolve(json);
                }
            };
            pendingDisarmResolvers.push(finish);
            setTimeout(() => finish(lastRecordedSessionSpansJson ?? '[]'), 150);
            postToWorklet({ type: 'set_session_recording_armed', armed: false }, false);
        });
    }
    const AUDIO_LIFECYCLE_FADE_SEC = 0.02;
    const AUDIO_LIFECYCLE_FADE_WAIT_MS = 24;
    const AUDIO_GAIN_SILENT = 0.0;
    const AUDIO_GAIN_UNITY = 1.0;
    const lifecycleFadeStates = new WeakMap();
    function getOrCreateFadeState(ctx) {
        let state = lifecycleFadeStates.get(ctx);
        if (!state) {
            state = { epoch: 0, fadingOut: false, wantSuspended: false, pendingSuspend: null };
            lifecycleFadeStates.set(ctx, state);
        }
        return state;
    }
    function advanceFadeState(ctx, fadingOut, wantSuspended) {
        const state = getOrCreateFadeState(ctx);
        state.epoch += 1;
        state.fadingOut = fadingOut;
        state.wantSuspended = wantSuspended;
        return { state, epoch: state.epoch };
    }
    function isFadingOut(ctx) {
        if (!ctx)
            return false;
        const state = lifecycleFadeStates.get(ctx);
        return Boolean(state && (state.fadingOut || state.pendingSuspend !== null));
    }
    async function runTrackedSuspend(ctx, state) {
        const pending = ctx.suspend().catch((err) => {
            console.warn('[TonbandBridge] suspend:', err);
        });
        state.pendingSuspend = pending;
        try {
            await pending;
        }
        finally {
            if (state.pendingSuspend === pending) {
                state.pendingSuspend = null;
            }
        }
    }
    function ensureOutputGainNode(audioCtx) {
        const tagged = audioCtx;
        if (tagged.__tonaMasterGain)
            return tagged.__tonaMasterGain;
        if (typeof audioCtx.createGain !== 'function')
            return audioCtx.destination;
        const gain = audioCtx.createGain();
        gain.gain.setValueAtTime(AUDIO_GAIN_UNITY, audioCtx.currentTime);
        gain.connect(audioCtx.destination);
        tagged.__tonaMasterGain = gain;
        return gain;
    }
    function masterGainFor(ctx) {
        return ctx?.__tonaMasterGain ?? null;
    }
    function rampMasterGain(ctx, target, fadeSec = AUDIO_LIFECYCLE_FADE_SEC) {
        const gain = masterGainFor(ctx);
        if (!ctx || !gain || ctx.state === 'closed')
            return;
        const param = gain.gain;
        const now = ctx.currentTime;
        if (typeof param.cancelAndHoldAtTime === 'function') {
            param.cancelAndHoldAtTime(now);
        }
        else {
            param.cancelScheduledValues(now);
            param.setValueAtTime(param.value, now);
        }
        param.linearRampToValueAtTime(target, now + Math.max(0.0, fadeSec));
    }
    async function resumeWithFade(ctx) {
        if (!ctx || ctx.state === 'closed')
            return;
        const { state: fadeState, epoch } = advanceFadeState(ctx, false, false);
        if (fadeState.pendingSuspend) {
            await fadeState.pendingSuspend;
            if (fadeState.epoch !== epoch || ctx.state === 'closed')
                return;
        }
        if (ctx.state !== 'running') {
            const gain = masterGainFor(ctx);
            if (gain) {
                const now = ctx.currentTime;
                gain.gain.cancelScheduledValues(now);
                gain.gain.setValueAtTime(AUDIO_GAIN_SILENT, now);
            }
            try {
                await ctx.resume();
            }
            catch (err) {
                console.warn('[TonbandBridge] resume:', err);
                return;
            }
        }
        if (fadeState.epoch !== epoch) {
            if (fadeState.wantSuspended && ctx.state === 'running') {
                await runTrackedSuspend(ctx, fadeState);
            }
            return;
        }
        if (ctx.state === 'running') {
            rampMasterGain(ctx, AUDIO_GAIN_UNITY, AUDIO_LIFECYCLE_FADE_SEC);
        }
    }
    async function suspendWithFade(ctx) {
        if (!ctx || ctx.state === 'closed')
            return;
        const { state: fadeState, epoch } = advanceFadeState(ctx, true, true);
        const wasRunning = ctx.state === 'running';
        rampMasterGain(ctx, AUDIO_GAIN_SILENT, AUDIO_LIFECYCLE_FADE_SEC);
        if (wasRunning) {
            await new Promise((resolve) => {
                globalThis.setTimeout(resolve, AUDIO_LIFECYCLE_FADE_WAIT_MS);
            });
        }
        if (fadeState.epoch !== epoch)
            return;
        fadeState.fadingOut = false;
        if (fadeState.pendingSuspend) {
            await fadeState.pendingSuspend;
        }
        else if (ctx.state === 'running') {
            await runTrackedSuspend(ctx, fadeState);
        }
    }
    let lifecycleFadeBound = false;
    let suspendedByVisibility = false;
    function bindLifecycleFadeHandlers(getCtx, isPlaying) {
        if (lifecycleFadeBound)
            return;
        lifecycleFadeBound = true;
        if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
            document.addEventListener('visibilitychange', () => {
                const ctx = getCtx();
                if (!ctx || ctx.state === 'closed') {
                    suspendedByVisibility = false;
                    return;
                }
                if (document.visibilityState === 'hidden') {
                    if (ctx.state === 'running') {
                        suspendedByVisibility = true;
                        void suspendWithFade(ctx);
                    }
                }
                else if (suspendedByVisibility) {
                    suspendedByVisibility = false;
                    if (isPlaying())
                        void resumeWithFade(ctx);
                }
            });
        }
        if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
            window.addEventListener('pagehide', () => {
                suspendedByVisibility = false;
                const ctx = getCtx();
                if (ctx && ctx.state !== 'closed') {
                    advanceFadeState(ctx, false, false);
                }
                rampMasterGain(ctx, AUDIO_GAIN_SILENT, AUDIO_LIFECYCLE_FADE_SEC);
            });
            window.addEventListener('pageshow', (event) => {
                if (event.persisted && isPlaying())
                    void resumeWithFade(getCtx());
            });
        }
    }
    const liveSessionBridgeApi = {
        PUNCH_IN_PAD_SLUGS,
        IndependentPunchInPadTracker,
        resolveSectionRefFromMsg,
        dispatchLiveSessionWorkletCommand,
        onSessionRecordingStoppedMessage,
        requestSetSessionRecordingArmed,
        ensureOutputGainNode,
        isFadingOut,
        rampMasterGain,
        resumeWithFade,
        suspendWithFade,
        bindLifecycleFadeHandlers,
    };
    if (typeof globalThis !== 'undefined') {
        globalThis.TonaLiveSessionBridge = liveSessionBridgeApi;
    }
    const cjsMod = (typeof globalThis !== 'undefined'
        ? globalThis.module
        : undefined);
    if (cjsMod && cjsMod.exports) {
        cjsMod.exports = liveSessionBridgeApi;
    }
})();
