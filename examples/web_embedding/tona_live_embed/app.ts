import initWasm, {
  WasmAudioRuntime,
  encode_flac,
  encode_pcm_to_wav16_wasm,
  format_tona_script_fix_wasm,
  format_tona_script_wasm,
  render_tona_script_offline_wav16_wasm,
  scrub_tona_value_in_source_wasm,
  validate_tona_script_json,
} from '../pkg/tonband_wasm.js';
import {
  AUDIO_LIFECYCLE_FADE_WAIT_MS,
  bindAudioLifecycleFade,
  createOutputFadeGain,
  fadeOutAndSuspend,
  fadeOutForUnload,
  resumeAndFadeIn,
} from '../shared/audio_fade.js';
import {
  TELEM_IDX_BPM,
  TELEM_IDX_CURRENT_BEAT,
  TELEM_IDX_PEAK_L,
  TELEM_IDX_PEAK_R,
  TELEM_IDX_PENDING_SWAP_BEAT,
  TELEM_IDX_RMS,
  TELEM_MONO_SCOPE_OFFSET,
  TELEM_SCOPE_LEN,
  TELEM_SPECTRUM_LEN,
  TELEM_SPECTRUM_OFFSET,
  installWorkletPolyfills,
} from '../shared/worklet_polyfills.js';
import type {
  TonaWorkletCommand,
  TonaWorkletEvent,
} from './worklet_processor.js';

const WASM_BINARY_URL = new URL('../pkg/tonband_wasm_bg.wasm', import.meta.url).toString();
const WORKLET_MODULE_URL = new URL('./worklet_processor.js', import.meta.url).toString();
const STARTER_PATCH_URL = new URL('./starter_patch.tona', import.meta.url).toString();
const PROCESSOR_NAME = 'tona-live-embed-processor';

const DEFAULT_SAMPLE_RATE_HZ = 48000;
const DEFAULT_BLOCK_FRAMES = 128;
const DEFAULT_EXPORT_DURATION_SECS = 2.0;
const WORKLET_BOOT_TIMEOUT_MS = 8000;
const WAV_PCM_HEADER_BYTES = 44;
const PCM16_SCALE = 32768.0;
const FLAC_BITS_PER_SAMPLE = 16;
const DEFAULT_CANVAS_WIDTH = 480;
const DEFAULT_CANVAS_HEIGHT = 180;
const MAX_CANVAS_DPR = 2;
const SPECTRUM_HEIGHT_FRACTION = 0.78;
const MIN_SPECTRUM_BAR_PX = 0.5;
const SCOPE_AMPLITUDE_SCALE = 0.42;

type RuntimeStatusTone = 'neutral' | 'active' | 'queued' | 'error';

export interface DiagnosticItem {
  readonly line: number;
  readonly column: number;
  readonly severity: string;
  readonly code: string | null;
  readonly message: string;
}

export interface CompileValidationReport {
  readonly ok: boolean;
  readonly bpm: number;
  readonly loop_length_beats: number;
  readonly node_count: number;
  readonly event_count: number;
  readonly diagnostics: readonly DiagnosticItem[];
}

export interface HotReloadOutcome {
  readonly ok: boolean;
  readonly error: string | null;
  readonly pendingBarSwapBeat: number;
}

export interface RuntimeBlockRenderSnapshot {
  readonly rms: number;
  readonly peakL: number;
  readonly peakR: number;
  readonly currentBeat: number;
  readonly pendingBarSwapBeat: number;
  readonly scopeSamples: number[];
  readonly spectrumBins: number[];
}

export interface LiveTelemetryState {
  readonly isPlaying: boolean;
  readonly workletActive: boolean;
  readonly workletTelemetryFrames: number;
  readonly bpm: number;
  readonly currentBeat: number;
  readonly pendingBarSwapBeat: number;
  readonly peakL: number;
  readonly peakR: number;
  readonly rms: number;
  readonly lastWorkletSummaryJson: string;
  readonly lastWorkletError: string | null;
  readonly scopeSamples: number[];
  readonly spectrumBins: number[];
}

export interface TonaEmbedDemoApi {
  isReady(): boolean;
  getEditorSource(): string;
  setEditorSource(source: string): CompileValidationReport;
  validateSource(source: string): CompileValidationReport;
  formatEditor(fixLegacy?: boolean): string;
  scrubInEditor(targetLiteral: string, replacementLiteral: string): string;
  togglePlayback(playing?: boolean): Promise<boolean>;
  hotReloadQuantized(quantizeBars?: number): HotReloadOutcome;
  setLiveParameter(nodeName: string, paramName: string, value: number): boolean;
  getLiveTelemetryState(): LiveTelemetryState;
  renderBlocks(blockCount: number, blockFrames?: number): RuntimeBlockRenderSnapshot;
  renderOfflineWorkletAudio(
    totalFrames?: number,
  ): Promise<{ readonly rms: number; readonly peak: number }>;
  exportWavBytes(durationSecs?: number): Uint8Array;
  exportFlacBytes(durationSecs?: number): Uint8Array;
  dispose(): void;
}

declare global {
  interface Window {
    __tonaScriptEmbedDemo?: TonaEmbedDemoApi;
  }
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

class TonaLiveEmbedController implements TonaEmbedDemoApi {
  private wasmBytes: ArrayBuffer | null = null;
  private mainWasmMemory: WebAssembly.Memory | null = null;
  private localRuntime: WasmAudioRuntime | null = null;
  private audioCtx: AudioContext | null = null;
  private outputGain: GainNode | null = null;
  private workletNode: AudioWorkletNode | null = null;
  private unbindLifecycleFade: (() => void) | null = null;
  private resizeObserver: ResizeObserver | null = null;

  private isPlaying = false;
  private playbackOpId = 0;
  private hasActiveSyntaxError = false;
  private workletTelemetryFrames = 0;
  private lastWorkletSummaryJson = '';
  private lastWorkletError: string | null = null;
  private bpm = 124.0;
  private currentBeat = 0.0;
  private pendingBarSwapBeat = -1.0;
  private peakL = 0.0;
  private peakR = 0.0;
  private rms = 0.0;
  private readonly scopeSamplesBuf = new Float32Array(TELEM_SCOPE_LEN);
  private readonly spectrumBinsBuf = new Float32Array(TELEM_SPECTRUM_LEN);

  async init(): Promise<void> {
    const [wasmResp, patchResp] = await Promise.all([
      fetch(WASM_BINARY_URL, { cache: 'no-store' }),
      fetch(STARTER_PATCH_URL, { cache: 'no-store' }),
    ]);
    if (!wasmResp.ok) {
      throw new Error(`Failed to fetch WASM binary (${wasmResp.status})`);
    }
    if (!patchResp.ok) {
      throw new Error(`Failed to fetch starter_patch.tona (${patchResp.status})`);
    }

    this.wasmBytes = await wasmResp.arrayBuffer();
    const starterSource = await patchResp.text();
    const wasmInit = await initWasm({ module_or_path: this.wasmBytes.slice(0) });
    this.mainWasmMemory = wasmInit.memory;

    const editor = this.editorElement();
    if (editor) {
      editor.value = starterSource;
    }

    const rt = new WasmAudioRuntime(DEFAULT_SAMPLE_RATE_HZ);
    rt.load_script_quantized(starterSource, 0.0);
    this.bpm = rt.bpm();
    this.localRuntime = rt;
    this.captureLocalBinaryTelemetry(rt);

    const report = this.validateSource(starterSource);
    this.renderDiagnostics(report);
    this.bindDomEvents();
    this.observeCanvasResize();
    this.unbindLifecycleFade?.();
    this.unbindLifecycleFade = bindAudioLifecycleFade({
      getContext: () => this.audioCtx,
      getGainNode: () => this.outputGain,
      shouldResumeOnVisible: () => this.isPlaying,
      onPageHide: () => {
        this.dispose(true);
      },
    });

    this.updateTelemetryDom('Interpreter Ready', 'neutral');
    this.drawTelemetryCanvas();
  }

  isReady(): boolean {
    return this.localRuntime !== null;
  }

  private editorElement(): HTMLTextAreaElement | null {
    return document.getElementById('vs-editor') as HTMLTextAreaElement | null;
  }

  getEditorSource(): string {
    return this.editorElement()?.value ?? '';
  }

  setEditorSource(source: string): CompileValidationReport {
    const editor = this.editorElement();
    if (editor) {
      editor.value = source;
    }
    const report = this.validateSource(source);
    this.renderDiagnostics(report);
    return report;
  }

  validateSource(source: string): CompileValidationReport {
    const json = validate_tona_script_json(source);
    return JSON.parse(json) as CompileValidationReport;
  }

  formatEditor(fixLegacy = false): string {
    const current = this.getEditorSource();
    const formatted = fixLegacy
      ? format_tona_script_fix_wasm(current)
      : format_tona_script_wasm(current);
    this.setEditorSource(formatted);
    return formatted;
  }

  scrubInEditor(targetLiteral: string, replacementLiteral: string): string {
    const source = this.getEditorSource();
    const encoder = new TextEncoder();
    const prefixIndex = source.indexOf(targetLiteral);
    if (prefixIndex < 0) {
      throw new Error(`Literal '${targetLiteral}' not found in editor source`);
    }
    const startByte = encoder.encode(source.slice(0, prefixIndex)).byteLength;
    const endByte = startByte + encoder.encode(targetLiteral).byteLength;
    const scrubbed = scrub_tona_value_in_source_wasm(
      source,
      startByte,
      endByte,
      replacementLiteral,
    );
    this.setEditorSource(scrubbed);
    return scrubbed;
  }

  async togglePlayback(playing?: boolean): Promise<boolean> {
    const nextState = playing ?? !this.isPlaying;
    const opId = ++this.playbackOpId;
    if (nextState) {
      await this.ensureAudioWorkletStarted();
      if (opId !== this.playbackOpId) {
        return this.isPlaying;
      }
      this.isPlaying = true;
      if (this.localRuntime) {
        this.localRuntime.set_playing(true);
      }
      this.postWorklet({ type: 'set_playing', playing: true });
      await resumeAndFadeIn(this.audioCtx, this.outputGain);
      if (opId !== this.playbackOpId) {
        return this.isPlaying;
      }
    } else {
      this.isPlaying = false;
      try {
        await fadeOutAndSuspend(this.audioCtx, this.outputGain);
      } catch (err) {
        console.warn('AudioContext suspend warning:', err);
      }
      if (opId !== this.playbackOpId || this.isPlaying) {
        return this.isPlaying;
      }
      if (this.localRuntime) {
        this.localRuntime.set_playing(false);
      }
      this.postWorklet({ type: 'set_playing', playing: false });
    }

    const playBtn = document.getElementById('btn-play-toggle');
    if (playBtn) {
      playBtn.textContent = nextState ? 'Pause' : 'Play';
      playBtn.classList.toggle('is-active', nextState);
    }
    if (!this.hasActiveSyntaxError) {
      this.updateTelemetryDom(
        nextState ? 'Playing' : 'Paused',
        nextState ? 'active' : 'neutral',
      );
    }
    return this.isPlaying;
  }

  hotReloadQuantized(quantizeBars = 1.0): HotReloadOutcome {
    const rt = this.localRuntime;
    if (!rt) {
      throw new Error('WasmAudioRuntime is not initialized');
    }
    const source = this.getEditorSource();
    const report = this.validateSource(source);
    this.renderDiagnostics(report);

    if (!report.ok) {
      this.hasActiveSyntaxError = true;
      this.postWorklet({ type: 'load_script', source, quantizeBars });
      const errMessage =
        report.diagnostics
          .map((d) => `${d.line}:${d.column} ${d.code ?? d.severity}: ${d.message}`)
          .join('; ') || 'Tona validation failed';
      this.updateTelemetryDom('LKG Audio Active (Syntax Error)', 'error');
      return {
        ok: false,
        error: errMessage,
        pendingBarSwapBeat: this.pendingBarSwapBeat,
      };
    }

    this.postWorklet({ type: 'load_script', source, quantizeBars });
    try {
      if (this.workletNode !== null && this.isPlaying) {
        rt.seek_to_beat_warm(this.currentBeat, 0.0);
        rt.set_playing(true);
      }
      rt.load_script_quantized(source, quantizeBars);
      this.hasActiveSyntaxError = false;
      this.lastWorkletError = null;
      this.bpm = rt.bpm();
      this.pendingBarSwapBeat = rt.pending_bar_swap_beat();
      if (this.pendingBarSwapBeat > 0) {
        this.updateTelemetryDom('Reload Queued (Next Bar)', 'queued');
      } else {
        this.updateTelemetryDom(
          this.isPlaying ? 'Playing' : 'Patch Reloaded',
          this.isPlaying ? 'active' : 'neutral',
        );
      }
      return {
        ok: true,
        error: null,
        pendingBarSwapBeat: this.pendingBarSwapBeat,
      };
    } catch (err) {
      this.hasActiveSyntaxError = true;
      this.updateTelemetryDom('LKG Audio Active (Syntax Error)', 'error');
      return {
        ok: false,
        error: String(err),
        pendingBarSwapBeat: rt.pending_bar_swap_beat(),
      };
    }
  }

  setLiveParameter(nodeName: string, paramName: string, value: number): boolean {
    if (!this.localRuntime) {
      return false;
    }
    const updated = this.localRuntime.set_node_parameter(nodeName, paramName, value);
    this.postWorklet({ type: 'set_param', nodeName, paramName, value });
    return updated;
  }

  getLiveTelemetryState(): LiveTelemetryState {
    return {
      isPlaying: this.isPlaying,
      workletActive: this.workletNode !== null,
      workletTelemetryFrames: this.workletTelemetryFrames,
      bpm: this.bpm,
      currentBeat: this.currentBeat,
      pendingBarSwapBeat: this.pendingBarSwapBeat,
      peakL: this.peakL,
      peakR: this.peakR,
      rms: this.rms,
      lastWorkletSummaryJson: this.lastWorkletSummaryJson,
      lastWorkletError: this.lastWorkletError,
      scopeSamples: Array.from(this.scopeSamplesBuf),
      spectrumBins: Array.from(this.spectrumBinsBuf),
    };
  }

  private ingestBinaryTelemetryView(view: Float32Array): void {
    this.currentBeat = view[TELEM_IDX_CURRENT_BEAT] ?? this.currentBeat;
    const reportedBpm = view[TELEM_IDX_BPM] ?? 0;
    if (reportedBpm > 0) {
      this.bpm = reportedBpm;
    }
    this.peakL = view[TELEM_IDX_PEAK_L] ?? 0;
    this.peakR = view[TELEM_IDX_PEAK_R] ?? 0;
    this.rms = view[TELEM_IDX_RMS] ?? 0;
    this.pendingBarSwapBeat = view[TELEM_IDX_PENDING_SWAP_BEAT] ?? -1;

    if (view.length >= TELEM_MONO_SCOPE_OFFSET + TELEM_SCOPE_LEN) {
      this.scopeSamplesBuf.set(
        view.subarray(TELEM_MONO_SCOPE_OFFSET, TELEM_MONO_SCOPE_OFFSET + TELEM_SCOPE_LEN),
      );
    }
    if (view.length >= TELEM_SPECTRUM_OFFSET + TELEM_SPECTRUM_LEN) {
      this.spectrumBinsBuf.set(
        view.subarray(TELEM_SPECTRUM_OFFSET, TELEM_SPECTRUM_OFFSET + TELEM_SPECTRUM_LEN),
      );
    }
  }

  private captureLocalBinaryTelemetry(rt: WasmAudioRuntime): void {
    if (!this.mainWasmMemory) return;
    const len = rt.capture_telemetry_in_place();
    const view = new Float32Array(this.mainWasmMemory.buffer, rt.telemetry_f32_ptr(), len);
    this.ingestBinaryTelemetryView(view);
  }

  renderBlocks(
    blockCount: number,
    blockFrames = DEFAULT_BLOCK_FRAMES,
  ): RuntimeBlockRenderSnapshot {
    const rt = this.localRuntime;
    if (!rt) {
      throw new Error('WasmAudioRuntime is not initialized');
    }
    rt.set_playing(true);
    const count = Math.max(1, blockCount);
    const frames = Math.min(Math.max(32, blockFrames), rt.max_planar_frames());
    let sumSq = 0;
    let peakL = 0;
    let peakR = 0;

    for (let b = 0; b < count; b += 1) {
      const rendered = rt.render_planar_in_place(frames);
      if (this.mainWasmMemory) {
        const rawBuf = this.mainWasmMemory.buffer;
        const leftView = new Float32Array(rawBuf, rt.planar_left_ptr(), rendered);
        const rightView = new Float32Array(rawBuf, rt.planar_right_ptr(), rendered);
        for (let i = 0; i < rendered; i += 1) {
          const sl = leftView[i] ?? 0;
          const sr = rightView[i] ?? 0;
          peakL = Math.max(peakL, Math.abs(sl));
          peakR = Math.max(peakR, Math.abs(sr));
          sumSq += 0.5 * (sl * sl + sr * sr);
        }
      }
    }

    this.captureLocalBinaryTelemetry(rt);
    this.peakL = peakL;
    this.peakR = peakR;
    this.rms = Math.sqrt(sumSq / (count * frames));

    this.updateTelemetryDom();
    this.drawTelemetryCanvas();

    return {
      rms: this.rms,
      peakL,
      peakR,
      currentBeat: this.currentBeat,
      pendingBarSwapBeat: this.pendingBarSwapBeat,
      scopeSamples: Array.from(this.scopeSamplesBuf),
      spectrumBins: Array.from(this.spectrumBinsBuf),
    };
  }

  async renderOfflineWorkletAudio(
    totalFrames = 8192,
  ): Promise<{ readonly rms: number; readonly peak: number }> {
    if (!this.wasmBytes) {
      throw new Error('WASM binary has not been loaded yet');
    }
    const source = this.getEditorSource();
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
          initialSource: source,
          startPlaying: true,
        },
      });
      node.port.onmessage = (ev: MessageEvent<TonaWorkletEvent>): void => {
        if (ev.data.type === 'ready') {
          resolve();
        } else if (ev.data.type === 'script_error') {
          reject(new Error(ev.data.error));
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

  exportWavBytes(durationSecs = DEFAULT_EXPORT_DURATION_SECS): Uint8Array {
    const source = this.getEditorSource();
    const bytes = render_tona_script_offline_wav16_wasm(
      source,
      durationSecs,
      DEFAULT_SAMPLE_RATE_HZ,
    );
    this.setExportStatus(`WAV exported (${bytes.byteLength} bytes)`);
    return bytes;
  }

  exportFlacBytes(durationSecs = DEFAULT_EXPORT_DURATION_SECS): Uint8Array {
    const wavBytes = render_tona_script_offline_wav16_wasm(
      this.getEditorSource(),
      durationSecs,
      DEFAULT_SAMPLE_RATE_HZ,
    );
    const totalFrames = Math.max(0, Math.floor((wavBytes.byteLength - WAV_PCM_HEADER_BYTES) / 4));
    const view = new DataView(wavBytes.buffer, wavBytes.byteOffset, wavBytes.byteLength);
    const left = new Float32Array(totalFrames);
    const right = new Float32Array(totalFrames);
    for (let i = 0; i < totalFrames; i += 1) {
      const bytePos = WAV_PCM_HEADER_BYTES + i * 4;
      left[i] = view.getInt16(bytePos, true) / PCM16_SCALE;
      right[i] = view.getInt16(bytePos + 2, true) / PCM16_SCALE;
    }
    if (totalFrames === 0) {
      return encode_pcm_to_wav16_wasm(left, right, DEFAULT_SAMPLE_RATE_HZ);
    }
    const flacBytes = encode_flac(left, right, DEFAULT_SAMPLE_RATE_HZ, FLAC_BITS_PER_SAMPLE);
    this.setExportStatus(`FLAC exported (${flacBytes.byteLength} bytes)`);
    return flacBytes;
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
    this.isPlaying = false;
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
    if (this.localRuntime) {
      this.localRuntime.free();
      this.localRuntime = null;
    }
  }

  private triggerDownload(bytes: Uint8Array, filename: string, mimeType: string): void {
    const copy = new Uint8Array(bytes.byteLength);
    copy.set(bytes);
    const blob = new Blob([copy], { type: mimeType });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = filename;
    anchor.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  }

  private async ensureAudioWorkletStarted(): Promise<void> {
    if (!this.wasmBytes) {
      throw new Error('WASM binary not initialized');
    }
    if (!this.audioCtx) {
      const ctx = new AudioContext({ latencyHint: 'interactive' });
      await installWorkletPolyfills(ctx);
      await ctx.audioWorklet.addModule(WORKLET_MODULE_URL);

      const readyPromise = new Promise<void>((resolve, reject) => {
        const timeout = window.setTimeout(() => {
          reject(new Error('Timed out waiting for Tona AudioWorklet ready'));
        }, WORKLET_BOOT_TIMEOUT_MS);

        const node = new AudioWorkletNode(ctx, PROCESSOR_NAME, {
          numberOfInputs: 0,
          numberOfOutputs: 1,
          outputChannelCount: [2],
          processorOptions: {
            wasmBytes: this.wasmBytes ? this.wasmBytes.slice(0) : new ArrayBuffer(0),
            initialSource: this.getEditorSource(),
            startPlaying: false,
          },
        });

        node.port.onmessage = (ev: MessageEvent<TonaWorkletEvent>): void => {
          const msg = ev.data;
          if (msg.type === 'ready') {
            window.clearTimeout(timeout);
            this.bpm = msg.bpm;
            resolve();
          } else if (msg.type === 'script_loaded') {
            this.lastWorkletSummaryJson = msg.summaryJson;
            this.lastWorkletError = null;
            this.hasActiveSyntaxError = false;
            this.pendingBarSwapBeat = msg.pendingBarSwapBeat;
            if (msg.pendingBarSwapBeat > 0) {
              this.updateTelemetryDom('Reload Queued (Next Bar)', 'queued');
            } else {
              this.updateTelemetryDom(
                this.isPlaying ? 'Playing' : 'Patch Reloaded',
                this.isPlaying ? 'active' : 'neutral',
              );
            }
          } else if (msg.type === 'script_error') {
            this.hasActiveSyntaxError = true;
            this.lastWorkletError = msg.error;
            this.updateTelemetryDom('LKG Audio Active (Syntax Error)', 'error');
          } else if (msg.type === 'telemetry') {
            this.workletTelemetryFrames += 1;
            const prevSwap = this.pendingBarSwapBeat;
            const view = new Float32Array(msg.telemetryBuffer);
            this.ingestBinaryTelemetryView(view);
            node.port.postMessage(
              {
                type: 'recycle_telemetry_buffer',
                telemetryBuffer: msg.telemetryBuffer,
              } satisfies TonaWorkletCommand,
              [msg.telemetryBuffer],
            );
            if (!this.hasActiveSyntaxError && prevSwap > 0 && this.pendingBarSwapBeat <= 0) {
              this.updateTelemetryDom(
                this.isPlaying ? 'Playing' : 'Paused',
                this.isPlaying ? 'active' : 'neutral',
              );
            } else {
              this.updateTelemetryDom();
            }
            this.drawTelemetryCanvas();
          }
        };

        const gainNode = createOutputFadeGain(ctx);
        node.connect(gainNode);
        this.outputGain = gainNode;
        this.workletNode = node;
      });

      this.audioCtx = ctx;
      await readyPromise;
    }

    if (this.audioCtx.state !== 'running') {
      await resumeAndFadeIn(this.audioCtx, this.outputGain);
    }
  }

  private postWorklet(cmd: TonaWorkletCommand): void {
    if (this.workletNode) {
      this.workletNode.port.postMessage(cmd);
    }
  }

  private observeCanvasResize(): void {
    const canvas = document.getElementById('telemetry-canvas') as HTMLCanvasElement | null;
    if (!canvas || typeof ResizeObserver === 'undefined') return;
    this.resizeObserver = new ResizeObserver(() => {
      this.drawTelemetryCanvas();
    });
    this.resizeObserver.observe(canvas);
  }

  private bindDomEvents(): void {
    const editor = this.editorElement();
    if (editor) {
      editor.addEventListener('input', () => {
        const report = this.validateSource(editor.value);
        this.renderDiagnostics(report);
      });
    }

    document.getElementById('btn-play-toggle')?.addEventListener('click', () => {
      void this.togglePlayback();
    });

    document.getElementById('btn-format')?.addEventListener('click', () => {
      this.formatEditor(false);
    });

    document.getElementById('btn-hot-reload')?.addEventListener('click', () => {
      this.hotReloadQuantized(1.0);
    });

    document.getElementById('btn-export-wav')?.addEventListener('click', () => {
      try {
        const bytes = this.exportWavBytes(DEFAULT_EXPORT_DURATION_SECS);
        this.triggerDownload(bytes, 'tona_export.wav', 'audio/wav');
      } catch (err) {
        this.setExportStatus(`WAV error: ${String(err)}`);
      }
    });

    document.getElementById('btn-export-flac')?.addEventListener('click', () => {
      try {
        const bytes = this.exportFlacBytes(DEFAULT_EXPORT_DURATION_SECS);
        this.triggerDownload(bytes, 'tona_export.flac', 'audio/flac');
      } catch (err) {
        this.setExportStatus(`FLAC error: ${String(err)}`);
      }
    });

    const cutoffSlider = document.getElementById('scrub-cutoff') as HTMLInputElement | null;
    if (cutoffSlider) {
      cutoffSlider.addEventListener('input', () => {
        const val = Number(cutoffSlider.value);
        const label = document.getElementById('val-lead-cutoff');
        if (label) label.textContent = `${Math.round(val)} Hz`;
        this.setLiveParameter('lead', 'cutoff', val);
      });
    }

    const driveSlider = document.getElementById('scrub-drive') as HTMLInputElement | null;
    if (driveSlider) {
      driveSlider.addEventListener('input', () => {
        const val = Number(driveSlider.value);
        const label = document.getElementById('val-lead-drive');
        if (label) label.textContent = val.toFixed(2);
        this.setLiveParameter('lead', 'drive', val);
      });
    }
  }

  private renderDiagnostics(report: CompileValidationReport): void {
    const summaryEl = document.getElementById('diag-summary');
    if (summaryEl) {
      summaryEl.textContent = `${report.diagnostics.length} diagnostics`;
    }
    if (report.ok && report.bpm > 0) {
      this.bpm = report.bpm;
    }
    const tbody = document.getElementById('diag-tbody');
    if (!tbody) return;
    tbody.replaceChildren();

    if (report.diagnostics.length === 0) {
      const tr = document.createElement('tr');
      const td = document.createElement('td');
      td.colSpan = 4;
      td.textContent = `0 errors, 0 warnings (${report.node_count} nodes, ${report.event_count} events)`;
      tr.appendChild(td);
      tbody.appendChild(tr);
      return;
    }

    for (const d of report.diagnostics) {
      const tr = document.createElement('tr');
      const locTd = document.createElement('td');
      locTd.textContent = `${d.line}:${d.column}`;
      const sevTd = document.createElement('td');
      sevTd.textContent = d.severity;
      const codeTd = document.createElement('td');
      codeTd.textContent = d.code ?? 'Syntax';
      const msgTd = document.createElement('td');
      msgTd.textContent = d.message;
      tr.append(locTd, sevTd, codeTd, msgTd);
      tbody.appendChild(tr);
    }
  }

  private setExportStatus(message: string): void {
    const el = document.getElementById('export-status');
    if (el) el.textContent = message;
  }

  private updateTelemetryDom(statusText?: string, tone?: RuntimeStatusTone): void {
    const statusEl = document.getElementById('runtime-status');
    if (statusEl && statusText !== undefined) {
      statusEl.textContent = statusText;
      if (tone !== undefined) {
        statusEl.classList.toggle('is-active', tone === 'active');
        statusEl.classList.toggle('is-queued', tone === 'queued');
        statusEl.classList.toggle('error', tone === 'error');
      }
    }
    const setTxt = (id: string, val: string): void => {
      const el = document.getElementById(id);
      if (el) el.textContent = val;
    };
    setTxt('metric-bpm', this.bpm.toFixed(1));
    setTxt('metric-beat', this.currentBeat.toFixed(2));
    setTxt(
      'metric-swap',
      this.pendingBarSwapBeat > 0 ? `Beat ${this.pendingBarSwapBeat.toFixed(1)}` : 'None',
    );
    setTxt('metric-peaks', `${this.peakL.toFixed(2)}/${this.peakR.toFixed(2)}`);
  }

  private drawTelemetryCanvas(): void {
    const canvas = document.getElementById('telemetry-canvas') as HTMLCanvasElement | null;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const { cssWidth: w, cssHeight: h, dpr } = syncCanvasHiDpi(canvas);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = '#191d28';
    ctx.fillRect(0, 0, w, h);

    // Spectrum bins from WasmAudioRuntime are already normalized to [0.0, 1.0].
    const bins = this.spectrumBinsBuf;
    if (bins.length > 0) {
      const barW = w / bins.length;
      ctx.fillStyle = 'rgba(245, 158, 11, 0.34)';
      for (let i = 0; i < bins.length; i += 1) {
        const norm = Math.max(0, Math.min(1, bins[i] ?? 0));
        const barH = norm * (h * SPECTRUM_HEIGHT_FRACTION);
        if (barH >= MIN_SPECTRUM_BAR_PX) {
          ctx.fillRect(i * barW, h - barH, Math.max(1, barW - 1), barH);
        }
      }
    }

    const scope = this.scopeSamplesBuf;
    if (scope.length > 0) {
      ctx.strokeStyle = '#38bdf8';
      ctx.lineWidth = 1.75;
      ctx.beginPath();
      for (let i = 0; i < scope.length; i += 1) {
        const x = (i / Math.max(1, scope.length - 1)) * w;
        const sample = Math.max(-1, Math.min(1, scope[i] ?? 0));
        const y = h * 0.5 - sample * (h * SCOPE_AMPLITUDE_SCALE);
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.stroke();
    }
  }
}

const liveController = new TonaLiveEmbedController();
window.__tonaScriptEmbedDemo = liveController;
void liveController.init().catch((err: unknown) => {
  console.error('Failed to initialize TonaLiveEmbedController:', err);
  const statusEl = document.getElementById('runtime-status');
  if (statusEl) {
    statusEl.textContent = `Init Error: ${String(err)}`;
    statusEl.classList.add('error');
  }
});
