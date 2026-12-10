/** Default fade duration in seconds before suspend/unload and after resume. */
export const AUDIO_LIFECYCLE_FADE_SEC = 0.02;

/** Wall-clock settle wait in milliseconds after scheduling a 20 ms fade-out ramp. */
export const AUDIO_LIFECYCLE_FADE_WAIT_MS = 24;

/** Silent output gain target. */
export const AUDIO_GAIN_SILENT = 0.0;

/** Unity output gain target. */
export const AUDIO_GAIN_UNITY = 1.0;

type AudioParamWithOptionalHold = Omit<AudioParam, 'cancelAndHoldAtTime'> & {
  cancelAndHoldAtTime?(cancelTime: number): AudioParam;
};

export interface AudioLifecycleFadeOptions {
  readonly getContext: () => AudioContext | null;
  readonly getGainNode: () => GainNode | null;
  readonly shouldResumeOnVisible: () => boolean;
  readonly onPageHide?: () => void;
  readonly fadeSec?: number;
}

/** Creates an output `GainNode` connected to `ctx.destination` starting at `initialGain`. */
export function createOutputFadeGain(
  ctx: AudioContext,
  initialGain = AUDIO_GAIN_SILENT,
): GainNode {
  const gainNode = ctx.createGain();
  gainNode.gain.setValueAtTime(initialGain, ctx.currentTime);
  gainNode.connect(ctx.destination);
  return gainNode;
}

/** Smoothly ramps `gainNode` to `targetGain` over `durationSec` without abrupt step clicks. */
export function rampOutputGain(
  gainNode: GainNode | null,
  ctx: AudioContext | null,
  targetGain: number,
  durationSec = AUDIO_LIFECYCLE_FADE_SEC,
): void {
  if (!gainNode || !ctx || ctx.state === 'closed') {
    return;
  }
  const param = gainNode.gain as AudioParamWithOptionalHold;
  const now = ctx.currentTime;
  const safeDuration = Math.max(0.0, durationSec);
  if (typeof param.cancelAndHoldAtTime === 'function') {
    param.cancelAndHoldAtTime(now);
  } else {
    param.cancelScheduledValues(now);
    param.setValueAtTime(param.value, now);
  }
  if (safeDuration <= 0.0) {
    param.setValueAtTime(targetGain, now);
    return;
  }
  param.linearRampToValueAtTime(targetGain, now + safeDuration);
}

interface LifecycleFadeState {
  epoch: number;
  fadingOut: boolean;
  wantSuspended: boolean;
  pendingSuspend: Promise<void> | null;
}

const lifecycleFadeStates = new WeakMap<AudioContext, LifecycleFadeState>();

function getOrCreateFadeState(ctx: AudioContext): LifecycleFadeState {
  let state = lifecycleFadeStates.get(ctx);
  if (!state) {
    state = { epoch: 0, fadingOut: false, wantSuspended: false, pendingSuspend: null };
    lifecycleFadeStates.set(ctx, state);
  }
  return state;
}

function advanceFadeState(
  ctx: AudioContext,
  fadingOut: boolean,
  wantSuspended: boolean,
): { readonly state: LifecycleFadeState; readonly epoch: number } {
  const state = getOrCreateFadeState(ctx);
  state.epoch += 1;
  state.fadingOut = fadingOut;
  state.wantSuspended = wantSuspended;
  return { state, epoch: state.epoch };
}

async function runTrackedSuspend(ctx: AudioContext, state: LifecycleFadeState): Promise<void> {
  const pending = ctx.suspend();
  state.pendingSuspend = pending;
  try {
    await pending;
  } finally {
    if (state.pendingSuspend === pending) {
      state.pendingSuspend = null;
    }
  }
}

/** Schedules a synchronous fade-out ramp to silence for page unload or disposal. */
export function fadeOutForUnload(
  ctx: AudioContext | null,
  gainNode: GainNode | null,
  fadeSec = AUDIO_LIFECYCLE_FADE_SEC,
): void {
  if (ctx && ctx.state !== 'closed') {
    advanceFadeState(ctx, false, false);
  }
  rampOutputGain(gainNode, ctx, AUDIO_GAIN_SILENT, fadeSec);
}

/** Ramps `gainNode` down to `0.0` over `fadeSec`, waits for completion, then suspends `ctx`. */
export async function fadeOutAndSuspend(
  ctx: AudioContext | null,
  gainNode: GainNode | null,
  fadeSec = AUDIO_LIFECYCLE_FADE_SEC,
): Promise<void> {
  if (!ctx || ctx.state === 'closed') {
    return;
  }
  const { state: fadeState, epoch } = advanceFadeState(ctx, true, true);
  const wasRunning = ctx.state === 'running';
  rampOutputGain(gainNode, ctx, AUDIO_GAIN_SILENT, fadeSec);
  if (wasRunning && fadeSec > 0.0) {
    const waitMs = Math.max(AUDIO_LIFECYCLE_FADE_WAIT_MS, Math.ceil(fadeSec * 1000) + 4);
    await new Promise<void>((resolve) => {
      globalThis.setTimeout(resolve, waitMs);
    });
  }
  if (fadeState.epoch !== epoch) {
    return;
  }
  fadeState.fadingOut = false;
  if (fadeState.pendingSuspend) {
    await fadeState.pendingSuspend;
  } else if ((ctx.state as AudioContextState) === 'running') {
    await runTrackedSuspend(ctx, fadeState);
  }
}

/** Resumes `ctx` if needed and fades `gainNode` up from silence to `targetGain` over `fadeSec`. */
export async function resumeAndFadeIn(
  ctx: AudioContext | null,
  gainNode: GainNode | null,
  targetGain = AUDIO_GAIN_UNITY,
  fadeSec = AUDIO_LIFECYCLE_FADE_SEC,
): Promise<boolean> {
  if (!ctx || ctx.state === 'closed') {
    return false;
  }
  const { state: fadeState, epoch } = advanceFadeState(ctx, false, false);
  if (fadeState.pendingSuspend) {
    try {
      await fadeState.pendingSuspend;
    } catch (err: unknown) {
      console.warn('AudioContext pending suspend warning:', err);
    }
    if (fadeState.epoch !== epoch || (ctx.state as AudioContextState) === 'closed') {
      return false;
    }
  }
  if ((ctx.state as AudioContextState) !== 'running') {
    if (gainNode) {
      const now = ctx.currentTime;
      gainNode.gain.cancelScheduledValues(now);
      gainNode.gain.setValueAtTime(AUDIO_GAIN_SILENT, now);
    }
    try {
      await ctx.resume();
    } catch (err: unknown) {
      console.warn('AudioContext resume deferred until user gesture:', err);
      return false;
    }
  }
  if (fadeState.epoch !== epoch) {
    if (fadeState.wantSuspended && (ctx.state as AudioContextState) === 'running') {
      try {
        await runTrackedSuspend(ctx, fadeState);
      } catch (err: unknown) {
        console.warn('AudioContext deferred suspend warning:', err);
      }
    }
    return false;
  }
  if ((ctx.state as AudioContextState) !== 'running') {
    return false;
  }
  rampOutputGain(gainNode, ctx, targetGain, fadeSec);
  return true;
}

/** Binds `visibilitychange` (fade-out/suspend on hide, resume/fade-in on return), `pagehide`, and BFCache `pageshow`. */
export function bindAudioLifecycleFade(opts: AudioLifecycleFadeOptions): () => void {
  const fadeSec = opts.fadeSec ?? AUDIO_LIFECYCLE_FADE_SEC;
  let suspendedByVisibility = false;

  const onVisibilityChange = (): void => {
    const ctx = opts.getContext();
    const gainNode = opts.getGainNode();
    if (!ctx || ctx.state === 'closed') {
      suspendedByVisibility = false;
      return;
    }
    if (typeof document !== 'undefined' && document.visibilityState === 'hidden') {
      if (ctx.state === 'running') {
        suspendedByVisibility = true;
        void fadeOutAndSuspend(ctx, gainNode, fadeSec).catch((err: unknown) => {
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

  const onPageHide = (): void => {
    suspendedByVisibility = false;
    fadeOutForUnload(opts.getContext(), opts.getGainNode(), fadeSec);
    opts.onPageHide?.();
  };

  const onPageShow = (event: PageTransitionEvent): void => {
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

  return (): void => {
    if (typeof document !== 'undefined') {
      document.removeEventListener('visibilitychange', onVisibilityChange);
    }
    if (typeof window !== 'undefined') {
      window.removeEventListener('pagehide', onPageHide);
      window.removeEventListener('pageshow', onPageShow);
    }
  };
}
