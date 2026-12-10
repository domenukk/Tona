/** Default fade duration in seconds before suspend/unload and after resume. */
export const AUDIO_LIFECYCLE_FADE_SEC = 0.02;
/** Wall-clock settle wait in milliseconds after scheduling a 20 ms fade-out ramp. */
export const AUDIO_LIFECYCLE_FADE_WAIT_MS = 24;
/** Silent output gain target. */
export const AUDIO_GAIN_SILENT = 0.0;
/** Unity output gain target. */
export const AUDIO_GAIN_UNITY = 1.0;
/** Creates an output `GainNode` connected to `ctx.destination` starting at `initialGain`. */
export function createOutputFadeGain(ctx, initialGain = AUDIO_GAIN_SILENT) {
    const gainNode = ctx.createGain();
    gainNode.gain.setValueAtTime(initialGain, ctx.currentTime);
    gainNode.connect(ctx.destination);
    return gainNode;
}
/** Smoothly ramps `gainNode` to `targetGain` over `durationSec` without abrupt step clicks. */
export function rampOutputGain(gainNode, ctx, targetGain, durationSec = AUDIO_LIFECYCLE_FADE_SEC) {
    if (!gainNode || !ctx || ctx.state === 'closed') {
        return;
    }
    const param = gainNode.gain;
    const now = ctx.currentTime;
    const safeDuration = Math.max(0.0, durationSec);
    if (typeof param.cancelAndHoldAtTime === 'function') {
        param.cancelAndHoldAtTime(now);
    }
    else {
        param.cancelScheduledValues(now);
        param.setValueAtTime(param.value, now);
    }
    if (safeDuration <= 0.0) {
        param.setValueAtTime(targetGain, now);
        return;
    }
    param.linearRampToValueAtTime(targetGain, now + safeDuration);
}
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
async function runTrackedSuspend(ctx, state) {
    const pending = ctx.suspend();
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
/** Schedules a synchronous fade-out ramp to silence for page unload or disposal. */
export function fadeOutForUnload(ctx, gainNode, fadeSec = AUDIO_LIFECYCLE_FADE_SEC) {
    if (ctx && ctx.state !== 'closed') {
        advanceFadeState(ctx, false, false);
    }
    rampOutputGain(gainNode, ctx, AUDIO_GAIN_SILENT, fadeSec);
}
/** Ramps `gainNode` down to `0.0` over `fadeSec`, waits for completion, then suspends `ctx`. */
export async function fadeOutAndSuspend(ctx, gainNode, fadeSec = AUDIO_LIFECYCLE_FADE_SEC) {
    if (!ctx || ctx.state === 'closed') {
        return;
    }
    const { state: fadeState, epoch } = advanceFadeState(ctx, true, true);
    const wasRunning = ctx.state === 'running';
    rampOutputGain(gainNode, ctx, AUDIO_GAIN_SILENT, fadeSec);
    if (wasRunning && fadeSec > 0.0) {
        const waitMs = Math.max(AUDIO_LIFECYCLE_FADE_WAIT_MS, Math.ceil(fadeSec * 1000) + 4);
        await new Promise((resolve) => {
            globalThis.setTimeout(resolve, waitMs);
        });
    }
    if (fadeState.epoch !== epoch) {
        return;
    }
    fadeState.fadingOut = false;
    if (fadeState.pendingSuspend) {
        await fadeState.pendingSuspend;
    }
    else if (ctx.state === 'running') {
        await runTrackedSuspend(ctx, fadeState);
    }
}
/** Resumes `ctx` if needed and fades `gainNode` up from silence to `targetGain` over `fadeSec`. */
export async function resumeAndFadeIn(ctx, gainNode, targetGain = AUDIO_GAIN_UNITY, fadeSec = AUDIO_LIFECYCLE_FADE_SEC) {
    if (!ctx || ctx.state === 'closed') {
        return false;
    }
    const { state: fadeState, epoch } = advanceFadeState(ctx, false, false);
    if (fadeState.pendingSuspend) {
        try {
            await fadeState.pendingSuspend;
        }
        catch (err) {
            console.warn('AudioContext pending suspend warning:', err);
        }
        if (fadeState.epoch !== epoch || ctx.state === 'closed') {
            return false;
        }
    }
    if (ctx.state !== 'running') {
        if (gainNode) {
            const now = ctx.currentTime;
            gainNode.gain.cancelScheduledValues(now);
            gainNode.gain.setValueAtTime(AUDIO_GAIN_SILENT, now);
        }
        try {
            await ctx.resume();
        }
        catch (err) {
            console.warn('AudioContext resume deferred until user gesture:', err);
            return false;
        }
    }
    if (fadeState.epoch !== epoch) {
        if (fadeState.wantSuspended && ctx.state === 'running') {
            try {
                await runTrackedSuspend(ctx, fadeState);
            }
            catch (err) {
                console.warn('AudioContext deferred suspend warning:', err);
            }
        }
        return false;
    }
    if (ctx.state !== 'running') {
        return false;
    }
    rampOutputGain(gainNode, ctx, targetGain, fadeSec);
    return true;
}
/** Binds `visibilitychange` (fade-out/suspend on hide, resume/fade-in on return), `pagehide`, and BFCache `pageshow`. */
export function bindAudioLifecycleFade(opts) {
    const fadeSec = opts.fadeSec ?? AUDIO_LIFECYCLE_FADE_SEC;
    let suspendedByVisibility = false;
    const onVisibilityChange = () => {
        const ctx = opts.getContext();
        const gainNode = opts.getGainNode();
        if (!ctx || ctx.state === 'closed') {
            suspendedByVisibility = false;
            return;
        }
        if (typeof document !== 'undefined' && document.visibilityState === 'hidden') {
            if (ctx.state === 'running') {
                suspendedByVisibility = true;
                void fadeOutAndSuspend(ctx, gainNode, fadeSec).catch((err) => {
                    console.warn('AudioContext visibility suspend warning:', err);
                });
            }
            return;
        }
        if (suspendedByVisibility) {
            suspendedByVisibility = false;
            if (opts.shouldResumeOnVisible()) {
                void resumeAndFadeIn(ctx, gainNode, AUDIO_GAIN_UNITY, fadeSec);
            }
        }
    };
    const onPageHide = () => {
        suspendedByVisibility = false;
        fadeOutForUnload(opts.getContext(), opts.getGainNode(), fadeSec);
        opts.onPageHide?.();
    };
    const onPageShow = (event) => {
        if (event.persisted && opts.shouldResumeOnVisible()) {
            void resumeAndFadeIn(opts.getContext(), opts.getGainNode(), AUDIO_GAIN_UNITY, fadeSec);
        }
    };
    if (typeof document !== 'undefined') {
        document.addEventListener('visibilitychange', onVisibilityChange);
    }
    if (typeof window !== 'undefined') {
        window.addEventListener('pagehide', onPageHide);
        window.addEventListener('pageshow', onPageShow);
    }
    return () => {
        if (typeof document !== 'undefined') {
            document.removeEventListener('visibilitychange', onVisibilityChange);
        }
        if (typeof window !== 'undefined') {
            window.removeEventListener('pagehide', onPageHide);
            window.removeEventListener('pageshow', onPageShow);
        }
    };
}
