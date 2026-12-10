import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { describe, expect, it, vi } from 'vitest';

import {
  AUDIO_GAIN_SILENT,
  AUDIO_GAIN_UNITY,
  AUDIO_LIFECYCLE_FADE_SEC,
  bindAudioLifecycleFade,
  createOutputFadeGain,
  fadeOutAndSuspend,
  fadeOutForUnload,
  resumeAndFadeIn,
} from '../../examples/web_embedding/shared/audio_fade.js';

interface RecordedGainCall {
  readonly op: string;
  readonly value?: number;
  readonly time: number;
}

function makeFakeAudioHarness(initialState: AudioContextState = 'running') {
  const calls: RecordedGainCall[] = [];
  const lifecycleEvents: string[] = [];
  const gainParam = {
    value: AUDIO_GAIN_UNITY,
    cancelAndHoldAtTime(t: number) {
      calls.push({ op: 'cancelAndHoldAtTime', time: t });
      return gainParam;
    },
    cancelScheduledValues(t: number) {
      calls.push({ op: 'cancelScheduledValues', time: t });
      return gainParam;
    },
    setValueAtTime(v: number, t: number) {
      gainParam.value = v;
      calls.push({ op: 'setValueAtTime', value: v, time: t });
      return gainParam;
    },
    linearRampToValueAtTime(v: number, t: number) {
      gainParam.value = v;
      calls.push({ op: 'linearRampToValueAtTime', value: v, time: t });
      return gainParam;
    },
  };
  const gainNode = {
    gain: gainParam,
    connect: vi.fn(),
    disconnect: vi.fn(),
  } as unknown as GainNode;
  const ctx = {
    state: initialState,
    currentTime: 1.5,
    destination: {} as AudioDestinationNode,
    createGain: () => gainNode,
    suspend: vi.fn(async () => {
      lifecycleEvents.push(`suspend@gain=${gainParam.value}`);
      ctx.state = 'suspended';
    }),
    resume: vi.fn(async () => {
      lifecycleEvents.push(`resume@gain=${gainParam.value}`);
      ctx.state = 'running';
    }),
  };
  return { ctx: ctx as unknown as AudioContext, rawCtx: ctx, gainNode, calls, lifecycleEvents };
}

describe('audio_fade lifecycle helpers', () => {
  it('ramps output GainNode down over 20 ms BEFORE suspending AudioContext', async () => {
    const { ctx, rawCtx, calls, lifecycleEvents } = makeFakeAudioHarness('running');
    const gain = createOutputFadeGain(ctx, AUDIO_GAIN_UNITY);
    calls.length = 0;

    await fadeOutAndSuspend(ctx, gain);

    expect(calls[0]).toEqual({ op: 'cancelAndHoldAtTime', time: 1.5 });
    expect(calls[1]?.op).toBe('linearRampToValueAtTime');
    expect(calls[1]?.value).toBe(AUDIO_GAIN_SILENT);
    expect(calls[1]?.time).toBeCloseTo(1.5 + AUDIO_LIFECYCLE_FADE_SEC, 6);
    expect(rawCtx.suspend).toHaveBeenCalledTimes(1);
    expect(lifecycleEvents).toEqual(['suspend@gain=0']);
  });

  it('holds silence before resume and fades back up to unity over 20 ms', async () => {
    const { ctx, rawCtx, gainNode, calls, lifecycleEvents } = makeFakeAudioHarness('suspended');

    const active = await resumeAndFadeIn(ctx, gainNode);

    expect(active).toBe(true);
    expect(rawCtx.resume).toHaveBeenCalledTimes(1);
    expect(lifecycleEvents).toEqual(['resume@gain=0']);
    const rampCall = calls.find((c) => c.op === 'linearRampToValueAtTime');
    expect(rampCall?.value).toBe(AUDIO_GAIN_UNITY);
    expect(rampCall?.time).toBeCloseTo(1.5 + AUDIO_LIFECYCLE_FADE_SEC, 6);
  });

  it('handles visibilitychange hide/return and pagehide fade-out with clean unbind', async () => {
    const { ctx, rawCtx, gainNode, calls } = makeFakeAudioHarness('running');
    const docListeners = new Map<string, EventListener>();
    const winListeners = new Map<string, EventListener>();
    let visState: DocumentVisibilityState = 'visible';
    const fakeDoc = {
      get visibilityState(): DocumentVisibilityState {
        return visState;
      },
      addEventListener: (name: string, fn: EventListener) => docListeners.set(name, fn),
      removeEventListener: (name: string) => docListeners.delete(name),
    };
    const fakeWin = {
      addEventListener: (name: string, fn: EventListener) => winListeners.set(name, fn),
      removeEventListener: (name: string) => winListeners.delete(name),
    };
    vi.stubGlobal('document', fakeDoc);
    vi.stubGlobal('window', fakeWin);

    let pageHideCalled = 0;
    const unbind = bindAudioLifecycleFade({
      getContext: () => ctx,
      getGainNode: () => gainNode,
      shouldResumeOnVisible: () => true,
      onPageHide: () => {
        pageHideCalled += 1;
      },
    });

    try {
      visState = 'hidden';
      docListeners.get('visibilitychange')?.({} as Event);
      await new Promise((r) => setTimeout(r, 40));
      expect(rawCtx.suspend).toHaveBeenCalledTimes(1);
      expect(rawCtx.state).toBe('suspended');

      visState = 'visible';
      docListeners.get('visibilitychange')?.({} as Event);
      await new Promise((r) => setTimeout(r, 10));
      expect(rawCtx.resume).toHaveBeenCalledTimes(1);
      expect(rawCtx.state).toBe('running');

      calls.length = 0;
      winListeners.get('pagehide')?.({} as Event);
      expect(pageHideCalled).toBe(1);
      expect(calls.some((c) => c.op === 'linearRampToValueAtTime' && c.value === 0)).toBe(true);

      calls.length = 0;
      winListeners.get('pageshow')?.({ persisted: false } as PageTransitionEvent);
      expect(calls).toHaveLength(0);

      winListeners.get('pageshow')?.({ persisted: true } as PageTransitionEvent);
      await new Promise((r) => setTimeout(r, 10));
      expect(
        calls.some(
          (c) => c.op === 'linearRampToValueAtTime' && c.value === AUDIO_GAIN_UNITY,
        ),
      ).toBe(true);
    } finally {
      unbind();
      vi.unstubAllGlobals();
    }
    expect(docListeners.size).toBe(0);
    expect(winListeners.size).toBe(0);
  });

  it('cancels superseded fadeOutAndSuspend when resumeAndFadeIn fires during fade wait', async () => {
    const { ctx, rawCtx, gainNode } = makeFakeAudioHarness('running');
    const suspendPromise = fadeOutAndSuspend(ctx, gainNode);
    await new Promise((r) => setTimeout(r, 5));
    const resumed = await resumeAndFadeIn(ctx, gainNode);
    await suspendPromise;

    expect(resumed).toBe(true);
    expect(rawCtx.suspend).not.toHaveBeenCalled();
    expect(rawCtx.state).toBe('running');
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_UNITY);
  });

  it('suspends at silence when fadeOutAndSuspend supersedes a slow resumeAndFadeIn', async () => {
    const { ctx, rawCtx, gainNode, lifecycleEvents } = makeFakeAudioHarness('suspended');
    let resolveResume!: () => void;
    rawCtx.resume = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveResume = () => {
            lifecycleEvents.push(`resume@gain=${gainNode.gain.value}`);
            rawCtx.state = 'running';
            resolve();
          };
        }),
    );

    const resumePromise = resumeAndFadeIn(ctx, gainNode);
    await fadeOutAndSuspend(ctx, gainNode);
    resolveResume();
    const resumed = await resumePromise;

    expect(resumed).toBe(false);
    expect(rawCtx.state).toBe('suspended');
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_SILENT);
    expect(lifecycleEvents).toEqual(['resume@gain=0', 'suspend@gain=0']);
  });

  it('awaits an in-flight slow suspend before resuming and fading in', async () => {
    const { ctx, rawCtx, gainNode, lifecycleEvents } = makeFakeAudioHarness('running');
    let resolveSuspend!: () => void;
    rawCtx.suspend = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveSuspend = () => {
            lifecycleEvents.push(`suspend@gain=${gainNode.gain.value}`);
            rawCtx.state = 'suspended';
            resolve();
          };
        }),
    );

    const suspendPromise = fadeOutAndSuspend(ctx, gainNode, 0.0);
    const resumePromise = resumeAndFadeIn(ctx, gainNode);
    resolveSuspend();
    const [, resumed] = await Promise.all([suspendPromise, resumePromise]);

    expect(resumed).toBe(true);
    expect(rawCtx.state).toBe('running');
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_UNITY);
    expect(lifecycleEvents).toEqual(['suspend@gain=0', 'resume@gain=0']);
  });

  it('prevents an in-flight slow resumeAndFadeIn from unmuting after fadeOutForUnload', async () => {
    const { ctx, rawCtx, gainNode } = makeFakeAudioHarness('suspended');
    let resolveResume!: () => void;
    rawCtx.resume = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveResume = () => {
            rawCtx.state = 'running';
            resolve();
          };
        }),
    );

    const resumePromise = resumeAndFadeIn(ctx, gainNode);
    fadeOutForUnload(ctx, gainNode);
    resolveResume();
    const resumed = await resumePromise;

    expect(resumed).toBe(false);
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_SILENT);
  });
});

interface LiveSessionBridgeFadeApi {
  ensureOutputGainNode(ctx: AudioContext): AudioNode;
  isFadingOut(ctx: AudioContext | null): boolean;
  resumeWithFade(ctx: AudioContext | null): Promise<void>;
  suspendWithFade(ctx: AudioContext | null): Promise<void>;
  bindLifecycleFadeHandlers(getCtx: () => AudioContext | null, isPlaying: () => boolean): void;
}

const LIVE_SESSION_BRIDGE_JS = fs.readFileSync(
  path.resolve(__dirname, '../../tona/web/live_session_bridge.js'),
  'utf8',
);
const TONBAND_JS = fs.readFileSync(path.resolve(__dirname, '../../tona/web/tonband.js'), 'utf8');

function loadLiveSessionBridgeVm(
  fakeDoc?: Record<string, unknown>,
  fakeWin?: Record<string, unknown>,
): LiveSessionBridgeFadeApi {
  const sandbox: Record<string, unknown> = {
    setTimeout,
    clearTimeout,
    console,
    document: fakeDoc,
    window: fakeWin,
  };
  sandbox.globalThis = sandbox;
  vm.runInNewContext(LIVE_SESSION_BRIDGE_JS, sandbox, { filename: 'live_session_bridge.js' });
  return sandbox.TonaLiveSessionBridge as LiveSessionBridgeFadeApi;
}

describe('live_session_bridge.js lifecycle fade & tonband.js integration', () => {
  it('cancels superseded suspendWithFade on resumeWithFade and tracks isFadingOut', async () => {
    const api = loadLiveSessionBridgeVm();
    const { ctx, rawCtx, gainNode } = makeFakeAudioHarness('running');
    api.ensureOutputGainNode(ctx);

    const suspendPromise = api.suspendWithFade(ctx);
    expect(api.isFadingOut(ctx)).toBe(true);
    await new Promise((r) => setTimeout(r, 5));
    await api.resumeWithFade(ctx);
    expect(api.isFadingOut(ctx)).toBe(false);
    await suspendPromise;

    expect(rawCtx.suspend).not.toHaveBeenCalled();
    expect(rawCtx.state).toBe('running');
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_UNITY);
  });

  it('suspends at silence when suspendWithFade supersedes a slow resumeWithFade', async () => {
    const api = loadLiveSessionBridgeVm();
    const { ctx, rawCtx, gainNode, lifecycleEvents } = makeFakeAudioHarness('suspended');
    api.ensureOutputGainNode(ctx);
    let resolveResume!: () => void;
    rawCtx.resume = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveResume = () => {
            lifecycleEvents.push(`resume@gain=${gainNode.gain.value}`);
            rawCtx.state = 'running';
            resolve();
          };
        }),
    );

    const resumePromise = api.resumeWithFade(ctx);
    await api.suspendWithFade(ctx);
    resolveResume();
    await resumePromise;

    expect(rawCtx.state).toBe('suspended');
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_SILENT);
    expect(lifecycleEvents).toEqual(['resume@gain=0', 'suspend@gain=0']);
  });

  it('handles rapid visibility hide->show and restores gain on persisted pageshow', async () => {
    const docListeners = new Map<string, (ev: unknown) => void>();
    const winListeners = new Map<string, (ev: unknown) => void>();
    let visState: DocumentVisibilityState = 'visible';
    const api = loadLiveSessionBridgeVm(
      {
        get visibilityState(): DocumentVisibilityState {
          return visState;
        },
        addEventListener: (name: string, fn: (ev: unknown) => void) => docListeners.set(name, fn),
      },
      {
        addEventListener: (name: string, fn: (ev: unknown) => void) => winListeners.set(name, fn),
      },
    );
    const { ctx, rawCtx, gainNode } = makeFakeAudioHarness('running');
    api.ensureOutputGainNode(ctx);
    api.bindLifecycleFadeHandlers(
      () => ctx,
      () => true,
    );

    visState = 'hidden';
    docListeners.get('visibilitychange')?.({});
    await new Promise((r) => setTimeout(r, 5));
    visState = 'visible';
    docListeners.get('visibilitychange')?.({});
    await new Promise((r) => setTimeout(r, 35));
    expect(rawCtx.suspend).not.toHaveBeenCalled();
    expect(rawCtx.state).toBe('running');
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_UNITY);

    winListeners.get('pagehide')?.({});
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_SILENT);
    winListeners.get('pageshow')?.({ persisted: false });
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_SILENT);
    winListeners.get('pageshow')?.({ persisted: true });
    await new Promise((r) => setTimeout(r, 5));
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_UNITY);
  });

  function createTonbandBridgeHarness(readyMode: 'sync' | 'async') {
    const { ctx, rawCtx, gainNode } = makeFakeAudioHarness('running');
    const posted: Record<string, unknown>[] = [];
    const fakeNode = { port: { postMessage: (msg: Record<string, unknown>) => posted.push(msg) } };
    let deferredReady: (() => void) | null = null;
    const sandbox: Record<string, unknown> = {
      setTimeout,
      clearTimeout,
      console,
      AudioContext: function FakeAudioContext() {
        return ctx;
      },
      TonaRustAudioWorkletProcessor: {
        connectAudioNode(
          c: AudioContext,
          _wasm: Promise<unknown>,
          _onTel: unknown,
          onReady: (node: unknown, bytes: null, fb: boolean) => void,
        ) {
          (sandbox.TonaLiveSessionBridge as LiveSessionBridgeFadeApi).ensureOutputGainNode(c);
          const trigger = () => onReady(fakeNode, null, false);
          if (readyMode === 'sync') {
            trigger();
          } else {
            deferredReady = trigger;
          }
        },
        nowClock: () => 0.0,
        computeCurrentBeat: (s: { currentBeat: number }) => s.currentBeat,
        trackActiveFilterNode: (_s: unknown, n: unknown) => String(n),
        recordPortTelemetry: () => undefined,
        formatTelemetryF32ToJson: () => '{}',
        computePeaksCsv: () => '',
        extractInterleavedPcm: () => ({ pcm: new Float32Array(0), channels: 2 }),
        pickAudioFile: () => undefined,
      },
    };
    sandbox.globalThis = sandbox;
    vm.runInNewContext(LIVE_SESSION_BRIDGE_JS, sandbox, { filename: 'live_session_bridge.js' });
    vm.runInNewContext(TONBAND_JS, sandbox, { filename: 'tonband.js' });

    const bridge = sandbox.TonbandBridge as {
      seekToBeat(beat: number): void;
      setPlaying(playing: boolean, bpm: number): void;
      setNodeParameter(node: string, param: string, val: number): void;
      suspendContext(): Promise<void>;
    };
    const fadeApi = sandbox.TonaLiveSessionBridge as LiveSessionBridgeFadeApi;
    const flushReady = (): void => {
      if (!deferredReady) {
        throw new Error('Expected connectAudioNode to register an async onReady callback');
      }
      const fn = deferredReady;
      deferredReady = null;
      fn();
    };
    return { ctx, rawCtx, gainNode, posted, bridge, fadeApi, flushReady };
  }

  it.each(['sync', 'async'] as const)(
    'does not emit a duplicate set_playing on cold-boot %s onReady and preserves paused seek beat',
    (readyMode) => {
      const { posted, bridge, flushReady } = createTonbandBridgeHarness(readyMode);
      bridge.seekToBeat(10.0);
      bridge.setPlaying(false, 120.0);
      bridge.setPlaying(true, 132.0);
      if (readyMode === 'async') {
        flushReady();
      }
      const playMsgs = posted.filter((m) => m.type === 'set_playing' && m.playing === true);
      expect(playMsgs).toHaveLength(1);
      expect(playMsgs[0]?.beat).toBeCloseTo(10.0, 5);
      expect(playMsgs[0]?.bpm).toBeCloseTo(132.0, 5);
    },
  );

  it('preserves pendingPausedSeek across paused setPlaying(false) calls and cancels fade-out on activation', async () => {
    const { ctx, rawCtx, gainNode, posted, bridge, fadeApi } = createTonbandBridgeHarness('sync');

    // Warm AudioContext, pause, seek to beat 10, then exercise redundant and BPM-changing paused syncs.
    bridge.setPlaying(true, 120.0);
    bridge.setPlaying(false, 120.0);
    posted.length = 0;

    bridge.seekToBeat(10.0);
    bridge.setPlaying(false, 120.0);
    bridge.setPlaying(false, 132.0);
    bridge.setPlaying(true, 132.0);
    const playMsgs = posted.filter((m) => m.type === 'set_playing' && m.playing === true);
    expect(playMsgs).toHaveLength(1);
    expect(playMsgs[0]?.beat).toBeCloseTo(10.0, 5);
    expect(playMsgs[0]?.bpm).toBeCloseTo(132.0, 5);

    // Non-activating param update must not cancel an in-flight fade-out; activating play must.
    const suspendDone = bridge.suspendContext();
    bridge.setNodeParameter('master', 'volume_db', -3.0);
    expect(fadeApi.isFadingOut(ctx)).toBe(true);
    bridge.setPlaying(false, 132.0);
    expect(fadeApi.isFadingOut(ctx)).toBe(true);
    bridge.setPlaying(true, 132.0);
    expect(fadeApi.isFadingOut(ctx)).toBe(false);
    await suspendDone;
    expect(rawCtx.suspend).not.toHaveBeenCalled();
    expect(rawCtx.state).toBe('running');
    expect(gainNode.gain.value).toBe(AUDIO_GAIN_UNITY);
  });
});
