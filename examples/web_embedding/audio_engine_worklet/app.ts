import initWasm, { WasmModularGraph } from '../pkg/tonband_wasm.js';
import {
  AUDIO_LIFECYCLE_FADE_WAIT_MS,
  bindAudioLifecycleFade,
  createOutputFadeGain,
  fadeOutAndSuspend,
  fadeOutForUnload,
  resumeAndFadeIn,
} from '../shared/audio_fade.js';
import { installWorkletPolyfills } from '../shared/worklet_polyfills.js';
import type { WorkletInboundMessage, WorkletOutboundMessage } from './worklet_processor.js';

const WASM_BINARY_URL = new URL('../pkg/tonband_wasm_bg.wasm', import.meta.url).toString();
const WORKLET_MODULE_URL = new URL('./worklet_processor.js', import.meta.url).toString();
const PROCESSOR_NAME = 'audio-engine-embed-processor';

const NODE_POLY_SYNTH = 1;
const NODE_ZDF_FILTER = 2;
const NODE_REVERB = 3;
const NODE_MASTER_BUS = 4;

const DEFAULT_SAMPLE_RATE_HZ = 48000;
const DEFAULT_SYNTH_CUTOFF_HZ = 16000;
const DEFAULT_CUTOFF_HZ = 2400;
const DEFAULT_RESONANCE = 0.32;
const DEFAULT_REVERB_MIX = 0.24;
const DEFAULT_VELOCITY = 0.85;
const DEFAULT_BLOCK_FRAMES = 128;
const CLICK_GATE_DURATION_MS = 260;
const WORKLET_BOOT_TIMEOUT_MS = 8000;
const DEFAULT_CANVAS_WIDTH = 480;
const DEFAULT_CANVAS_HEIGHT = 180;
const MAX_CANVAS_DPR = 2;
const SCOPE_AMPLITUDE_SCALE = 0.42;

type StatusTone = 'neutral' | 'active' | 'queued' | 'error';

export interface AudioEngineDemoState {
  readonly ready: boolean;
  readonly workletReady: boolean;
  readonly workletPlaying: boolean;
  readonly workletTelemetryFrames: number;
  readonly nodeCount: number;
  readonly activeVoices: number;
  readonly latencySamples: number;
  readonly cutoffHz: number;
  readonly resonance: number;
  readonly reverbMix: number;
  readonly peakL: number;
  readonly peakR: number;
  readonly rms: number;
}

export interface DeterministicBlockRenderResult {
  readonly rms: number;
  readonly peakL: number;
  readonly peakR: number;
  readonly activeVoices: number;
  readonly left: number[];
  readonly right: number[];
}

export interface AudioEngineEmbedDemoApi {
  isReady(): boolean;
  getState(): AudioEngineDemoState;
  startAudioWorklet(): Promise<AudioEngineDemoState>;
  toggleAudioWorklet(): Promise<AudioEngineDemoState>;
  triggerNote(
    midiNote: number,
    velocity?: number,
    renderBlocks?: number,
  ): DeterministicBlockRenderResult;
  releaseNote(midiNote: number): void;
  setParameter(nodeId: number, param: string, value: number): boolean;
  renderDeterministicBlocks(
    blockCount: number,
    blockFrames?: number,
  ): DeterministicBlockRenderResult;
  renderOfflineWorkletBlocks(
    midiNote: number,
    cutoffHz: number,
    totalFrames?: number,
  ): Promise<{ readonly rms: number; readonly peak: number }>;
  resetGraph(): void;
  dispose(): void;
}

declare global {
  interface Window {
    __audioEngineEmbedDemo?: AudioEngineEmbedDemoApi;
  }
}

function buildConfiguredModularGraph(
  sampleRateHz: number,
  cutoffHz: number,
  resonance: number,
  reverbMix: number,
): WasmModularGraph {
  const g = new WasmModularGraph(sampleRateHz);
  g.spawn_node(NODE_POLY_SYNTH, 'PolySynth');
  g.spawn_node(NODE_ZDF_FILTER, 'ZdfFilter');
  g.spawn_node(NODE_REVERB, 'Reverb');
  g.spawn_node(NODE_MASTER_BUS, 'MasterBus');

  g.connect_nodes(NODE_POLY_SYNTH, 'out', NODE_ZDF_FILTER, 'in');
  g.connect_nodes(NODE_ZDF_FILTER, 'out', NODE_REVERB, 'in');
  g.connect_nodes(NODE_REVERB, 'out', NODE_MASTER_BUS, 'in');
  g.set_master_output(NODE_MASTER_BUS);

  g.set_node_parameter(NODE_POLY_SYNTH, 'cutoff', DEFAULT_SYNTH_CUTOFF_HZ);
  g.set_node_parameter(NODE_ZDF_FILTER, 'cutoff', cutoffHz);
  g.set_node_parameter(NODE_ZDF_FILTER, 'resonance', resonance);
  g.set_node_parameter(NODE_REVERB, 'mix', reverbMix);
  return g;
}

function syncCanvasHiDpi(canvas: HTMLCanvasElement): {
  readonly cssWidth: number;
  readonly cssHeight: number;
  readonly dpr: number;
} {
  const rect = canvas.getBoundingClientRect();
  const cssWidth = Math.max(1, Math.round(rect.width || DEFAULT_CANVAS_WIDTH));
  const cssHeight = Math.max(1, Math.round(rect.height || DEFAULT_CANVAS_HEIGHT));
  const dpr = Math.min(Math.max(window.devicePixelRatio || 1, 1), MAX_CANVAS_DPR);
  const backingWidth = Math.round(cssWidth * dpr);
  const backingHeight = Math.round(cssHeight * dpr);
  if (canvas.width !== backingWidth || canvas.height !== backingHeight) {
    canvas.width = backingWidth;
    canvas.height = backingHeight;
  }
  return { cssWidth, cssHeight, dpr };
}

class AudioEngineEmbedController implements AudioEngineEmbedDemoApi {
  private wasmBytes: ArrayBuffer | null = null;
  private mainWasmMemory: WebAssembly.Memory | null = null;
  private localGraph: WasmModularGraph | null = null;
  private localCutoffIdx = -1;
  private localResIdx = -1;
  private localReverbMixIdx = -1;

  private audioCtx: AudioContext | null = null;
  private outputGain: GainNode | null = null;
  private workletNode: AudioWorkletNode | null = null;
  private unbindLifecycleFade: (() => void) | null = null;
  private workletReady = false;
  private workletPlaying = false;
  private playbackOpId = 0;
  private workletTelemetryFrames = 0;
  private resizeObserver: ResizeObserver | null = null;

  private cutoffHz = DEFAULT_CUTOFF_HZ;
  private resonance = DEFAULT_RESONANCE;
  private reverbMix = DEFAULT_REVERB_MIX;
  private peakL = 0;
  private peakR = 0;
  private rms = 0;
  private activeVoices = 0;
  private latencySamples = 0;
  private readonly scopeL = new Float32Array(DEFAULT_BLOCK_FRAMES);
  private readonly scopeR = new Float32Array(DEFAULT_BLOCK_FRAMES);

  async init(): Promise<void> {
    const resp = await fetch(WASM_BINARY_URL, { cache: 'no-store' });
    if (!resp.ok) {
      throw new Error(`Failed to fetch WASM bundle (${resp.status})`);
    }
    this.wasmBytes = await resp.arrayBuffer();
    const wasmInit = await initWasm({ module_or_path: this.wasmBytes.slice(0) });
    this.mainWasmMemory = wasmInit.memory;

    this.localGraph = buildConfiguredModularGraph(
      DEFAULT_SAMPLE_RATE_HZ,
      this.cutoffHz,
      this.resonance,
      this.reverbMix,
    );
    this.localCutoffIdx = this.localGraph.resolve_param_index(NODE_ZDF_FILTER, 'cutoff');
    this.localResIdx = this.localGraph.resolve_param_index(NODE_ZDF_FILTER, 'resonance');
    this.localReverbMixIdx = this.localGraph.resolve_param_index(NODE_REVERB, 'mix');
    this.latencySamples = this.localGraph.total_latency_samples();
    this.activeVoices = this.localGraph.active_voice_count();

    this.bindDomControls();
    this.observeCanvasResize();
    this.unbindLifecycleFade?.();
    this.unbindLifecycleFade = bindAudioLifecycleFade({
      getContext: () => this.audioCtx,
      getGainNode: () => this.outputGain,
      shouldResumeOnVisible: () => this.workletPlaying,
      onPageHide: () => {
        this.dispose(true);
      },
    });

    this.updateDomReadouts('Engine Ready', 'neutral');
    this.drawScope();
  }

  isReady(): boolean {
    return this.localGraph !== null;
  }

  getState(): AudioEngineDemoState {
    return {
      ready: this.localGraph !== null,
      workletReady: this.workletReady,
      workletPlaying: this.workletPlaying,
      workletTelemetryFrames: this.workletTelemetryFrames,
      nodeCount: this.localGraph ? this.localGraph.node_count() : 0,
      activeVoices: this.activeVoices,
      latencySamples: this.latencySamples,
      cutoffHz: this.cutoffHz,
      resonance: this.resonance,
      reverbMix: this.reverbMix,
      peakL: this.peakL,
      peakR: this.peakR,
      rms: this.rms,
    };
  }

  async startAudioWorklet(): Promise<AudioEngineDemoState> {
    if (!this.wasmBytes) {
      throw new Error('WASM binary has not been loaded yet');
    }
    const opId = ++this.playbackOpId;
    if (!this.audioCtx) {
      const ctx = new AudioContext({ latencyHint: 'interactive' });
      await installWorkletPolyfills(ctx);
      await ctx.audioWorklet.addModule(WORKLET_MODULE_URL);

      const readyPromise = new Promise<void>((resolve, reject) => {
        const timer = window.setTimeout(() => {
          reject(new Error('Timed out waiting for AudioWorklet WasmModularGraph ready'));
        }, WORKLET_BOOT_TIMEOUT_MS);

        const node = new AudioWorkletNode(ctx, PROCESSOR_NAME, {
          numberOfInputs: 0,
          numberOfOutputs: 1,
          outputChannelCount: [2],
          processorOptions: {
            wasmBytes: this.wasmBytes ? this.wasmBytes.slice(0) : new ArrayBuffer(0),
            initialCutoffHz: this.cutoffHz,
            initialResonance: this.resonance,
            initialReverbMix: this.reverbMix,
          },
        });

        node.port.onmessage = (ev: MessageEvent<WorkletOutboundMessage>): void => {
          const msg = ev.data;
          if (msg.type === 'ready') {
            window.clearTimeout(timer);
            this.workletReady = true;
            this.latencySamples = msg.latencySamples;
            this.activeVoices = msg.activeVoices;
            this.updateDomReadouts('AudioWorklet Active', 'active');
            resolve();
          } else if (msg.type === 'telemetry') {
            this.workletTelemetryFrames += 1;
            this.peakL = msg.peakL;
            this.peakR = msg.peakR;
            this.rms = msg.rms;
            this.latencySamples = msg.latencySamples;
            this.activeVoices = msg.activeVoices;

            const leftView = new Float32Array(msg.leftBuffer);
            const rightView = new Float32Array(msg.rightBuffer);
            const copyLen = Math.min(this.scopeL.length, leftView.length, rightView.length);
            for (let i = 0; i < copyLen; i += 1) {
              this.scopeL[i] = leftView[i] ?? 0;
              this.scopeR[i] = rightView[i] ?? 0;
            }
            node.port.postMessage(
              {
                type: 'recycle_scope_buffers',
                leftBuffer: msg.leftBuffer,
                rightBuffer: msg.rightBuffer,
              } satisfies WorkletInboundMessage,
              [msg.leftBuffer, msg.rightBuffer],
            );

            this.updateDomReadouts();
            this.drawScope();
          } else if (msg.type === 'error') {
            window.clearTimeout(timer);
            this.updateDomReadouts('Worklet Error', 'error');
            reject(new Error(msg.message));
          }
        };

        const gainNode = createOutputFadeGain(ctx);
        node.connect(gainNode);
        this.outputGain = gainNode;
        this.workletNode = node;
      });

      this.audioCtx = ctx;
      await readyPromise;
      if (opId !== this.playbackOpId) {
        return this.getState();
      }
    }

    const resumed = await resumeAndFadeIn(this.audioCtx, this.outputGain);
    if (opId !== this.playbackOpId) {
      return this.getState();
    }
    this.workletPlaying = resumed;
    this.postToWorklet({ type: 'set_playing', playing: this.workletPlaying });
    this.syncStartButtonDom();
    this.updateDomReadouts(
      this.workletPlaying ? 'AudioWorklet Active' : 'AudioWorklet Paused',
      this.workletPlaying ? 'active' : 'neutral',
    );
    return this.getState();
  }

  async toggleAudioWorklet(): Promise<AudioEngineDemoState> {
    if (!this.audioCtx || !this.workletReady) {
      return this.startAudioWorklet();
    }
    if (this.workletPlaying && this.audioCtx.state === 'running') {
      const opId = ++this.playbackOpId;
      this.workletPlaying = false;
      try {
        await fadeOutAndSuspend(this.audioCtx, this.outputGain);
      } catch (err) {
        console.warn('AudioContext suspend warning:', err);
      }
      if (opId !== this.playbackOpId || this.workletPlaying) {
        return this.getState();
      }
      this.postToWorklet({ type: 'set_playing', playing: false });
      this.syncStartButtonDom();
      this.updateDomReadouts('AudioWorklet Paused', 'neutral');
      return this.getState();
    }
    return this.startAudioWorklet();
  }

  private syncStartButtonDom(): void {
    const startBtn = document.getElementById('btn-start-audio');
    if (!startBtn) return;
    startBtn.classList.toggle('is-active', this.workletPlaying);
    if (!this.workletReady) {
      startBtn.textContent = 'Start AudioWorklet';
    } else {
      startBtn.textContent = this.workletPlaying ? 'Pause AudioWorklet' : 'Resume AudioWorklet';
    }
  }

  private postToWorklet(msg: WorkletInboundMessage): void {
    if (this.workletNode) {
      this.workletNode.port.postMessage(msg);
    }
  }

  triggerNote(
    midiNote: number,
    velocity = DEFAULT_VELOCITY,
    renderBlocks = 16,
  ): DeterministicBlockRenderResult {
    if (!this.localGraph) {
      throw new Error('WasmModularGraph is not initialized');
    }
    this.localGraph.note_on(NODE_POLY_SYNTH, 0, midiNote, velocity, 0);
    return this.renderDeterministicBlocks(renderBlocks, DEFAULT_BLOCK_FRAMES);
  }

  releaseNote(midiNote: number): void {
    if (this.workletReady && this.workletPlaying) {
      this.postToWorklet({ type: 'note_off', note: midiNote });
      return;
    }
    if (this.localGraph) {
      this.localGraph.note_off(NODE_POLY_SYNTH, 0, midiNote, 0);
    }
  }

  private triggerInteractivePadNote(midiNote: number, btn: HTMLButtonElement): void {
    btn.classList.add('active');
    const routedToLiveWorklet = this.workletReady && this.workletPlaying && this.workletNode !== null;
    if (routedToLiveWorklet) {
      this.postToWorklet({ type: 'note_on', note: midiNote, velocity: DEFAULT_VELOCITY });
    } else if (this.localGraph) {
      this.localGraph.note_on(NODE_POLY_SYNTH, 0, midiNote, DEFAULT_VELOCITY, 0);
      this.renderDeterministicBlocks(12, DEFAULT_BLOCK_FRAMES);
    }

    window.setTimeout(() => {
      if (routedToLiveWorklet) {
        this.postToWorklet({ type: 'note_off', note: midiNote });
      } else if (this.localGraph) {
        this.localGraph.note_off(NODE_POLY_SYNTH, 0, midiNote, 0);
      }
      btn.classList.remove('active');
    }, CLICK_GATE_DURATION_MS);
  }

  setParameter(nodeId: number, param: string, value: number): boolean {
    if (!this.localGraph) {
      return false;
    }
    let applied: boolean;
    if (nodeId === NODE_ZDF_FILTER && param === 'cutoff' && this.localCutoffIdx >= 0) {
      applied = this.localGraph.set_node_parameter_fast(
        NODE_ZDF_FILTER,
        this.localCutoffIdx,
        value,
      );
    } else if (nodeId === NODE_ZDF_FILTER && param === 'resonance' && this.localResIdx >= 0) {
      applied = this.localGraph.set_node_parameter_fast(NODE_ZDF_FILTER, this.localResIdx, value);
    } else if (nodeId === NODE_REVERB && param === 'mix' && this.localReverbMixIdx >= 0) {
      applied = this.localGraph.set_node_parameter_fast(NODE_REVERB, this.localReverbMixIdx, value);
    } else {
      applied = this.localGraph.set_node_parameter(nodeId, param, value);
    }
    if (!applied) {
      return false;
    }
    if (nodeId === NODE_ZDF_FILTER && param === 'cutoff') {
      this.cutoffHz = value;
    } else if (nodeId === NODE_ZDF_FILTER && param === 'resonance') {
      this.resonance = value;
    } else if (nodeId === NODE_REVERB && param === 'mix') {
      this.reverbMix = value;
    }
    this.postToWorklet({ type: 'set_param', nodeId, param, value });
    this.updateDomReadouts();
    return true;
  }

  renderDeterministicBlocks(
    blockCount: number,
    blockFrames = DEFAULT_BLOCK_FRAMES,
  ): DeterministicBlockRenderResult {
    const g = this.localGraph;
    if (!g) {
      throw new Error('WasmModularGraph is not initialized');
    }
    const count = Math.max(1, blockCount);
    const frames = Math.min(Math.max(32, blockFrames), g.max_planar_frames());
    const allLeft: number[] = [];
    const allRight: number[] = [];
    let sumSq = 0;
    let maxL = 0;
    let maxR = 0;

    for (let b = 0; b < count; b += 1) {
      const rendered = g.render_planar_in_place(frames);
      maxL = Math.max(maxL, g.peak_left());
      maxR = Math.max(maxR, g.peak_right());

      if (this.mainWasmMemory) {
        const rawBuf = this.mainWasmMemory.buffer;
        const leftView = new Float32Array(rawBuf, g.planar_left_ptr(), rendered);
        const rightView = new Float32Array(rawBuf, g.planar_right_ptr(), rendered);
        for (let i = 0; i < rendered; i += 1) {
          const sl = leftView[i] ?? 0;
          const sr = rightView[i] ?? 0;
          allLeft.push(sl);
          allRight.push(sr);
          sumSq += 0.5 * (sl * sl + sr * sr);
        }
        if (b === count - 1) {
          const copyCount = Math.min(this.scopeL.length, rendered);
          for (let i = 0; i < copyCount; i += 1) {
            this.scopeL[i] = leftView[i] ?? 0;
            this.scopeR[i] = rightView[i] ?? 0;
          }
        }
      }
    }

    const totalSamples = Math.max(1, allLeft.length);
    const computedRms = Math.sqrt(sumSq / totalSamples);
    this.peakL = maxL;
    this.peakR = maxR;
    this.rms = g.rms_level();
    this.activeVoices = g.active_voice_count();
    this.latencySamples = g.total_latency_samples();
    this.updateDomReadouts();
    this.drawScope();

    return {
      rms: computedRms,
      peakL: maxL,
      peakR: maxR,
      activeVoices: this.activeVoices,
      left: allLeft,
      right: allRight,
    };
  }

  async renderOfflineWorkletBlocks(
    midiNote: number,
    cutoffHz: number,
    totalFrames = 4096,
  ): Promise<{ readonly rms: number; readonly peak: number }> {
    if (!this.wasmBytes) {
      throw new Error('WASM binary has not been loaded yet');
    }
    const offlineCtx = new OfflineAudioContext(2, totalFrames, DEFAULT_SAMPLE_RATE_HZ);
    await installWorkletPolyfills(offlineCtx);
    await offlineCtx.audioWorklet.addModule(WORKLET_MODULE_URL);

    await new Promise<void>((resolve, reject) => {
      const node = new AudioWorkletNode(offlineCtx, PROCESSOR_NAME, {
        numberOfInputs: 0,
        numberOfOutputs: 1,
        outputChannelCount: [2],
        processorOptions: {
          wasmBytes: this.wasmBytes ? this.wasmBytes.slice(0) : new ArrayBuffer(0),
          initialCutoffHz: cutoffHz,
          initialResonance: this.resonance,
          initialReverbMix: this.reverbMix,
        },
      });
      node.port.onmessage = (ev: MessageEvent<WorkletOutboundMessage>): void => {
        if (ev.data.type === 'ready') {
          node.port.postMessage({
            type: 'note_on',
            note: midiNote,
            velocity: DEFAULT_VELOCITY,
          } satisfies WorkletInboundMessage);
          resolve();
        } else if (ev.data.type === 'error') {
          reject(new Error(ev.data.message));
        }
      };
      node.connect(offlineCtx.destination);
    });

    const rendered = await offlineCtx.startRendering();
    const ch0 = rendered.getChannelData(0);
    const ch1 = rendered.getChannelData(1);
    let sumSq = 0;
    let peak = 0;
    for (let i = 0; i < rendered.length; i += 1) {
      const l = ch0[i] ?? 0;
      const r = ch1[i] ?? 0;
      peak = Math.max(peak, Math.abs(l), Math.abs(r));
      sumSq += 0.5 * (l * l + r * r);
    }
    return {
      rms: Math.sqrt(sumSq / rendered.length),
      peak,
    };
  }

  resetGraph(): void {
    if (this.localGraph) {
      this.localGraph.reset();
      this.localCutoffIdx = this.localGraph.resolve_param_index(NODE_ZDF_FILTER, 'cutoff');
      this.localResIdx = this.localGraph.resolve_param_index(NODE_ZDF_FILTER, 'resonance');
      this.localReverbMixIdx = this.localGraph.resolve_param_index(NODE_REVERB, 'mix');
      this.activeVoices = this.localGraph.active_voice_count();
    }
    this.postToWorklet({ type: 'reset' });
    this.peakL = 0;
    this.peakR = 0;
    this.rms = 0;
    this.scopeL.fill(0);
    this.scopeR.fill(0);
    this.updateDomReadouts();
    this.drawScope();
  }

  dispose(immediateUnload = false): void {
    this.unbindLifecycleFade?.();
    this.unbindLifecycleFade = null;
    if (this.resizeObserver) {
      this.resizeObserver.disconnect();
      this.resizeObserver = null;
    }
    const node = this.workletNode;
    this.workletNode = null;
    const gain = this.outputGain;
    this.outputGain = null;
    const ctx = this.audioCtx;
    this.audioCtx = null;
    this.workletReady = false;
    this.workletPlaying = false;
    if (node) {
      node.port.onmessage = null;
    }
    if (ctx) {
      const wasRunning = ctx.state === 'running';
      fadeOutForUnload(ctx, gain);
      const finalizeAudio = (): void => {
        if (node) {
          node.disconnect();
        }
        if (gain) {
          gain.disconnect();
        }
        void ctx.close().catch((err: unknown) => {
          console.warn('AudioContext close warning:', err);
        });
      };
      if (wasRunning && !immediateUnload) {
        window.setTimeout(finalizeAudio, AUDIO_LIFECYCLE_FADE_WAIT_MS);
      } else {
        finalizeAudio();
      }
    } else if (node) {
      node.disconnect();
    }
    if (this.localGraph) {
      this.localGraph.free();
      this.localGraph = null;
    }
  }

  private observeCanvasResize(): void {
    const canvas = document.getElementById('scope-canvas') as HTMLCanvasElement | null;
    if (!canvas || typeof ResizeObserver === 'undefined') return;
    this.resizeObserver = new ResizeObserver(() => {
      this.drawScope();
    });
    this.resizeObserver.observe(canvas);
  }

  private bindDomControls(): void {
    const startBtn = document.getElementById('btn-start-audio');
    if (startBtn) {
      startBtn.addEventListener('click', () => {
        void this.toggleAudioWorklet();
      });
    }

    const resetBtn = document.getElementById('btn-reset-graph');
    if (resetBtn) {
      resetBtn.addEventListener('click', () => {
        this.resetGraph();
      });
    }

    const noteButtons = document.querySelectorAll<HTMLButtonElement>('.note-btn');
    noteButtons.forEach((btn) => {
      const noteVal = Number(btn.dataset.note ?? '60');
      btn.addEventListener('click', () => {
        this.triggerInteractivePadNote(noteVal, btn);
      });
    });

    const cutoffSlider = document.getElementById('slider-cutoff') as HTMLInputElement | null;
    if (cutoffSlider) {
      cutoffSlider.addEventListener('input', () => {
        this.setParameter(NODE_ZDF_FILTER, 'cutoff', Number(cutoffSlider.value));
      });
    }

    const resSlider = document.getElementById('slider-resonance') as HTMLInputElement | null;
    if (resSlider) {
      resSlider.addEventListener('input', () => {
        this.setParameter(NODE_ZDF_FILTER, 'resonance', Number(resSlider.value));
      });
    }

    const revSlider = document.getElementById('slider-reverb') as HTMLInputElement | null;
    if (revSlider) {
      revSlider.addEventListener('input', () => {
        this.setParameter(NODE_REVERB, 'mix', Number(revSlider.value));
      });
    }
  }

  private updateDomReadouts(statusLabel?: string, tone?: StatusTone): void {
    const statusEl = document.getElementById('engine-status');
    if (statusEl && statusLabel !== undefined) {
      statusEl.textContent = statusLabel;
      if (tone !== undefined) {
        statusEl.classList.toggle('is-active', tone === 'active');
        statusEl.classList.toggle('is-queued', tone === 'queued');
        statusEl.classList.toggle('error', tone === 'error');
      }
    }
    const setTxt = (id: string, text: string): void => {
      const el = document.getElementById(id);
      if (el) el.textContent = text;
    };
    setTxt('val-cutoff', `${Math.round(this.cutoffHz)} Hz`);
    setTxt('val-resonance', this.resonance.toFixed(2));
    setTxt('val-reverb', this.reverbMix.toFixed(2));
    setTxt('metric-nodes', String(this.localGraph ? this.localGraph.node_count() : 0));
    setTxt('metric-voices', String(this.activeVoices));
    setTxt('metric-latency', `${this.latencySamples} smp`);
    setTxt('metric-peak-l', this.peakL.toFixed(3));
    setTxt('metric-peak-r', this.peakR.toFixed(3));
    setTxt('metric-rms', this.rms.toFixed(3));
  }

  private drawScope(): void {
    const canvas = document.getElementById('scope-canvas') as HTMLCanvasElement | null;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const { cssWidth: w, cssHeight: h, dpr } = syncCanvasHiDpi(canvas);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = '#191d28';
    ctx.fillRect(0, 0, w, h);

    ctx.strokeStyle = '#252b3b';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(0, h * 0.5);
    ctx.lineTo(w, h * 0.5);
    ctx.stroke();

    const drawChannel = (samples: Float32Array, stroke: string): void => {
      if (samples.length === 0) return;
      ctx.strokeStyle = stroke;
      ctx.lineWidth = 1.75;
      ctx.beginPath();
      for (let i = 0; i < samples.length; i += 1) {
        const x = (i / Math.max(1, samples.length - 1)) * w;
        const sample = Math.max(-1, Math.min(1, samples[i] ?? 0));
        const y = h * 0.5 - sample * (h * SCOPE_AMPLITUDE_SCALE);
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.stroke();
    };

    drawChannel(this.scopeR, '#f59e0b');
    drawChannel(this.scopeL, '#38bdf8');
  }
}

const controller = new AudioEngineEmbedController();
window.__audioEngineEmbedDemo = controller;
void controller.init().catch((err: unknown) => {
  console.error('Failed to initialize AudioEngineEmbedController:', err);
  const statusEl = document.getElementById('engine-status');
  if (statusEl) {
    statusEl.textContent = `Init Error: ${String(err)}`;
    statusEl.classList.add('error');
  }
});
