import initWasm, { WasmModularGraph } from '../pkg/tonband_wasm.js';
import { PlanarRenderView } from '../pkg/worklet.mjs';

interface WorkletMessagePort {
  onmessage: ((event: MessageEvent<WorkletInboundMessage>) => void) | null;
  postMessage(message: WorkletOutboundMessage, transfer?: Transferable[]): void;
}

interface WorkletNodeInitOptions {
  readonly processorOptions?: {
    readonly wasmBytes?: ArrayBuffer;
    readonly initialCutoffHz?: number;
    readonly initialResonance?: number;
    readonly initialReverbMix?: number;
  };
}

declare class AudioWorkletProcessor {
  readonly port: WorkletMessagePort;
  constructor(options?: WorkletNodeInitOptions);
  process(inputs: Float32Array[][], outputs: Float32Array[][]): boolean;
}

declare function registerProcessor(
  name: string,
  processorCtor: new (options?: WorkletNodeInitOptions) => AudioWorkletProcessor,
): void;

declare const sampleRate: number;

const PROCESSOR_NAME = 'audio-engine-embed-processor';
const NODE_POLY_SYNTH = 1;
const NODE_ZDF_FILTER = 2;
const NODE_REVERB = 3;
const NODE_MASTER_BUS = 4;

const DEFAULT_SYNTH_CUTOFF_HZ = 16000.0;
const DEFAULT_FILTER_CUTOFF_HZ = 2400.0;
const DEFAULT_FILTER_RESONANCE = 0.32;
const DEFAULT_REVERB_MIX = 0.24;
const TELEMETRY_BLOCK_STRIDE = 4;
const SCOPE_PREVIEW_SAMPLES = 128;
const PING_PONG_POOL_SLOTS = 2;

interface ScopeBufferPair {
  readonly leftBuffer: ArrayBuffer;
  readonly rightBuffer: ArrayBuffer;
  readonly leftView: Float32Array;
  readonly rightView: Float32Array;
}

function createScopeBufferPair(sampleCount: number): ScopeBufferPair {
  const byteLength = sampleCount * Float32Array.BYTES_PER_ELEMENT;
  const leftBuffer = new ArrayBuffer(byteLength);
  const rightBuffer = new ArrayBuffer(byteLength);
  return {
    leftBuffer,
    rightBuffer,
    leftView: new Float32Array(leftBuffer),
    rightView: new Float32Array(rightBuffer),
  };
}

export type WorkletInboundMessage =
  | { readonly type: 'note_on'; readonly note: number; readonly velocity: number }
  | { readonly type: 'note_off'; readonly note: number }
  | {
      readonly type: 'set_param';
      readonly nodeId: number;
      readonly param: string;
      readonly value: number;
    }
  | { readonly type: 'set_playing'; readonly playing: boolean }
  | { readonly type: 'set_tempo'; readonly bpm: number }
  | { readonly type: 'reset' }
  | {
      readonly type: 'recycle_scope_buffers';
      readonly leftBuffer: ArrayBuffer;
      readonly rightBuffer: ArrayBuffer;
    };

export type WorkletOutboundMessage =
  | {
      readonly type: 'ready';
      readonly nodeCount: number;
      readonly latencySamples: number;
      readonly activeVoices: number;
    }
  | {
      readonly type: 'telemetry';
      readonly peakL: number;
      readonly peakR: number;
      readonly rms: number;
      readonly latencySamples: number;
      readonly activeVoices: number;
      readonly blocksRendered: number;
      readonly leftBuffer: ArrayBuffer;
      readonly rightBuffer: ArrayBuffer;
    }
  | { readonly type: 'error'; readonly message: string };

class AudioEngineEmbedWorkletProcessor extends AudioWorkletProcessor {
  private graph: WasmModularGraph | null = null;
  private renderView: PlanarRenderView | null = null;
  private pendingQueue: WorkletInboundMessage[] = [];
  private blockCount = 0;

  private cutoffIdx = -1;
  private resIdx = -1;
  private reverbMixIdx = -1;

  private readonly scopePool: ScopeBufferPair[] = [];

  constructor(options?: WorkletNodeInitOptions) {
    super(options);
    for (let i = 0; i < PING_PONG_POOL_SLOTS; i += 1) {
      this.scopePool.push(createScopeBufferPair(SCOPE_PREVIEW_SAMPLES));
    }

    this.port.onmessage = (event: MessageEvent<WorkletInboundMessage>): void => {
      if (event.data.type === 'recycle_scope_buffers') {
        this.recycleScopePair(event.data.leftBuffer, event.data.rightBuffer);
        return;
      }
      if (!this.graph) {
        this.pendingQueue.push(event.data);
        return;
      }
      this.applyMessage(event.data);
    };

    const opts = options?.processorOptions;
    if (opts?.wasmBytes) {
      void this.bootstrapGraph(
        opts.wasmBytes,
        opts.initialCutoffHz ?? DEFAULT_FILTER_CUTOFF_HZ,
        opts.initialResonance ?? DEFAULT_FILTER_RESONANCE,
        opts.initialReverbMix ?? DEFAULT_REVERB_MIX,
      );
    }
  }

  private recycleScopePair(leftBuffer: ArrayBuffer, rightBuffer: ArrayBuffer): void {
    const minBytes = SCOPE_PREVIEW_SAMPLES * Float32Array.BYTES_PER_ELEMENT;
    if (leftBuffer.byteLength < minBytes || rightBuffer.byteLength < minBytes) {
      return;
    }
    this.scopePool.push({
      leftBuffer,
      rightBuffer,
      leftView: new Float32Array(leftBuffer, 0, SCOPE_PREVIEW_SAMPLES),
      rightView: new Float32Array(rightBuffer, 0, SCOPE_PREVIEW_SAMPLES),
    });
  }

  private refreshFastParamIndices(g: WasmModularGraph): void {
    this.cutoffIdx = g.resolve_param_index(NODE_ZDF_FILTER, 'cutoff');
    this.resIdx = g.resolve_param_index(NODE_ZDF_FILTER, 'resonance');
    this.reverbMixIdx = g.resolve_param_index(NODE_REVERB, 'mix');
  }

  private async bootstrapGraph(
    wasmBytes: ArrayBuffer,
    cutoffHz: number,
    resonance: number,
    reverbMix: number,
  ): Promise<void> {
    try {
      const wasmInit = await initWasm({ module_or_path: wasmBytes });

      const g = new WasmModularGraph(sampleRate);
      g.spawn_node(NODE_POLY_SYNTH, 'PolySynth');
      g.spawn_node(NODE_ZDF_FILTER, 'ZdfFilter');
      g.spawn_node(NODE_REVERB, 'Reverb');
      g.spawn_node(NODE_MASTER_BUS, 'MasterBus');

      g.connect_nodes(NODE_POLY_SYNTH, 'out', NODE_ZDF_FILTER, 'in');
      g.connect_nodes(NODE_ZDF_FILTER, 'out', NODE_REVERB, 'in');
      g.connect_nodes(NODE_REVERB, 'out', NODE_MASTER_BUS, 'in');
      g.set_master_output(NODE_MASTER_BUS);

      this.refreshFastParamIndices(g);
      g.set_node_parameter(NODE_POLY_SYNTH, 'cutoff', DEFAULT_SYNTH_CUTOFF_HZ);
      if (this.cutoffIdx >= 0) {
        g.set_node_parameter_fast(NODE_ZDF_FILTER, this.cutoffIdx, cutoffHz);
      } else {
        g.set_node_parameter(NODE_ZDF_FILTER, 'cutoff', cutoffHz);
      }
      if (this.resIdx >= 0) {
        g.set_node_parameter_fast(NODE_ZDF_FILTER, this.resIdx, resonance);
      } else {
        g.set_node_parameter(NODE_ZDF_FILTER, 'resonance', resonance);
      }
      if (this.reverbMixIdx >= 0) {
        g.set_node_parameter_fast(NODE_REVERB, this.reverbMixIdx, reverbMix);
      } else {
        g.set_node_parameter(NODE_REVERB, 'mix', reverbMix);
      }

      this.graph = g;
      this.renderView = new PlanarRenderView(g, wasmInit.memory);
      for (const queued of this.pendingQueue) {
        this.applyMessage(queued);
      }
      this.pendingQueue = [];

      this.port.postMessage({
        type: 'ready',
        nodeCount: g.node_count(),
        latencySamples: g.total_latency_samples(),
        activeVoices: g.active_voice_count(),
      });
    } catch (err) {
      this.port.postMessage({ type: 'error', message: String(err) });
    }
  }

  private applyFastOrNamedParam(
    g: WasmModularGraph,
    nodeId: number,
    param: string,
    value: number,
  ): void {
    if (nodeId === NODE_ZDF_FILTER && param === 'cutoff' && this.cutoffIdx >= 0) {
      g.set_node_parameter_fast(NODE_ZDF_FILTER, this.cutoffIdx, value);
      return;
    }
    if (nodeId === NODE_ZDF_FILTER && param === 'resonance' && this.resIdx >= 0) {
      g.set_node_parameter_fast(NODE_ZDF_FILTER, this.resIdx, value);
      return;
    }
    if (nodeId === NODE_REVERB && param === 'mix' && this.reverbMixIdx >= 0) {
      g.set_node_parameter_fast(NODE_REVERB, this.reverbMixIdx, value);
      return;
    }
    g.set_node_parameter(nodeId, param, value);
  }

  private applyMessage(msg: WorkletInboundMessage): void {
    const g = this.graph;
    if (!g) return;
    switch (msg.type) {
      case 'note_on':
        g.note_on(NODE_POLY_SYNTH, 0, msg.note, msg.velocity, 0);
        break;
      case 'note_off':
        g.note_off(NODE_POLY_SYNTH, 0, msg.note, 0);
        break;
      case 'set_param':
        this.applyFastOrNamedParam(g, msg.nodeId, msg.param, msg.value);
        break;
      case 'set_playing':
        g.set_playing(msg.playing);
        break;
      case 'set_tempo':
        g.set_tempo(msg.bpm);
        break;
      case 'reset':
        g.reset();
        this.refreshFastParamIndices(g);
        break;
      case 'recycle_scope_buffers':
        this.recycleScopePair(msg.leftBuffer, msg.rightBuffer);
        break;
    }
  }

  override process(_inputs: Float32Array[][], outputs: Float32Array[][]): boolean {
    const outputBus = outputs[0];
    if (!outputBus || outputBus.length === 0) {
      return true;
    }
    const outL = outputBus[0];
    const outR = outputBus[1] ?? outL;
    if (!outL) {
      return true;
    }

    const g = this.graph;
    const view = this.renderView;
    if (!g || !view) {
      outL.fill(0);
      outR.fill(0);
      return true;
    }

    const rendered = view.renderInto(outL, outR);

    this.blockCount += 1;
    if (this.blockCount % TELEMETRY_BLOCK_STRIDE === 0) {
      const slot = this.scopePool.pop();
      if (slot) {
        const copyCount = Math.min(rendered, slot.leftView.length);
        if (copyCount === slot.leftView.length && outL.length === slot.leftView.length) {
          slot.leftView.set(outL);
          slot.rightView.set(outR);
        } else {
          for (let i = 0; i < copyCount; i += 1) {
            slot.leftView[i] = outL[i] ?? 0;
            slot.rightView[i] = outR[i] ?? 0;
          }
          for (let i = copyCount; i < slot.leftView.length; i += 1) {
            slot.leftView[i] = 0;
            slot.rightView[i] = 0;
          }
        }
        this.port.postMessage(
          {
            type: 'telemetry',
            peakL: g.peak_left(),
            peakR: g.peak_right(),
            rms: g.rms_level(),
            latencySamples: g.total_latency_samples(),
            activeVoices: g.active_voice_count(),
            blocksRendered: this.blockCount,
            leftBuffer: slot.leftBuffer,
            rightBuffer: slot.rightBuffer,
          },
          [slot.leftBuffer, slot.rightBuffer],
        );
      }
    }
    return true;
  }
}

registerProcessor(PROCESSOR_NAME, AudioEngineEmbedWorkletProcessor);
