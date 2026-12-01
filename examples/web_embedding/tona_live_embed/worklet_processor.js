import initWasm, { WasmAudioRuntime } from '../pkg/tonband_wasm.js';
import { BINARY_TELEMETRY_F32_LEN, PlanarRenderView } from '../pkg/worklet.mjs';
const PROCESSOR_NAME = 'tona-live-embed-processor';
const TELEMETRY_STRIDE_BLOCKS = 6;
const TELEMETRY_PING_PONG_SLOTS = 2;
function createTelemetrySlot(floatLen) {
    const buffer = new ArrayBuffer(floatLen * Float32Array.BYTES_PER_ELEMENT);
    return {
        buffer,
        view: new Float32Array(buffer),
    };
}
class TonaLiveEmbedProcessor extends AudioWorkletProcessor {
    wasmMemory = null;
    runtime = null;
    renderView = null;
    queuedCommands = [];
    blockCounter = 0;
    cachedTelemRawBuf = null;
    cachedTelemPtr = -1;
    cachedTelemLen = 0;
    wasmTelemView = null;
    telemetryPool = [];
    constructor(options) {
        super(options);
        for (let i = 0; i < TELEMETRY_PING_PONG_SLOTS; i += 1) {
            this.telemetryPool.push(createTelemetrySlot(BINARY_TELEMETRY_F32_LEN));
        }
        this.port.onmessage = (ev) => {
            if (ev.data.type === 'recycle_telemetry_buffer') {
                this.recycleTelemetryBuffer(ev.data.telemetryBuffer);
                return;
            }
            if (!this.runtime) {
                this.queuedCommands.push(ev.data);
                return;
            }
            this.handleCommand(ev.data);
        };
        const opts = options?.processorOptions;
        if (opts?.wasmBytes) {
            void this.bootstrap(opts.wasmBytes, opts.initialSource ?? '', opts.startPlaying === true);
        }
    }
    recycleTelemetryBuffer(buffer) {
        const minBytes = BINARY_TELEMETRY_F32_LEN * Float32Array.BYTES_PER_ELEMENT;
        if (buffer.byteLength < minBytes) {
            return;
        }
        this.telemetryPool.push({
            buffer,
            view: new Float32Array(buffer, 0, BINARY_TELEMETRY_F32_LEN),
        });
    }
    ensureTelemetryView(rt, mem, telemLen) {
        const rawBuf = mem.buffer;
        const telemPtr = rt.telemetry_f32_ptr();
        if (this.cachedTelemRawBuf !== rawBuf ||
            this.cachedTelemPtr !== telemPtr ||
            this.cachedTelemLen !== telemLen ||
            this.wasmTelemView === null) {
            this.cachedTelemRawBuf = rawBuf;
            this.cachedTelemPtr = telemPtr;
            this.cachedTelemLen = telemLen;
            this.wasmTelemView = new Float32Array(rawBuf, telemPtr, telemLen);
        }
        return this.wasmTelemView;
    }
    async bootstrap(wasmBytes, initialSource, startPlaying) {
        try {
            const wasmInit = await initWasm({ module_or_path: wasmBytes });
            this.wasmMemory = wasmInit.memory;
            const rt = new WasmAudioRuntime(sampleRate);
            if (initialSource.trim().length > 0) {
                const summaryJson = rt.load_script_quantized(initialSource, 0.0);
                this.port.postMessage({
                    type: 'script_loaded',
                    summaryJson,
                    pendingBarSwapBeat: rt.pending_bar_swap_beat(),
                });
            }
            rt.set_playing(startPlaying);
            if (this.wasmMemory) {
                this.renderView = new PlanarRenderView(rt, this.wasmMemory);
                this.ensureTelemetryView(rt, this.wasmMemory, rt.telemetry_f32_len());
            }
            this.runtime = rt;
            for (const cmd of this.queuedCommands) {
                this.handleCommand(cmd);
            }
            this.queuedCommands = [];
            this.port.postMessage({ type: 'ready', bpm: rt.bpm() });
        }
        catch (err) {
            this.port.postMessage({ type: 'script_error', error: String(err) });
        }
    }
    handleCommand(cmd) {
        const rt = this.runtime;
        if (!rt)
            return;
        switch (cmd.type) {
            case 'load_script':
                try {
                    const summaryJson = rt.load_script_quantized(cmd.source, cmd.quantizeBars);
                    this.port.postMessage({
                        type: 'script_loaded',
                        summaryJson,
                        pendingBarSwapBeat: rt.pending_bar_swap_beat(),
                    });
                }
                catch (err) {
                    // Last-known-good graph remains active without audio dropout on syntax error.
                    this.port.postMessage({ type: 'script_error', error: String(err) });
                }
                break;
            case 'set_playing':
                rt.set_playing(cmd.playing);
                break;
            case 'set_bpm':
                rt.set_bpm(cmd.bpm);
                break;
            case 'set_loop':
                rt.set_loop(cmd.startBeat, cmd.lengthBeats);
                break;
            case 'seek_warm':
                rt.seek_to_beat_warm(cmd.targetBeat, cmd.preRollBeats);
                break;
            case 'set_param':
                rt.set_node_parameter(cmd.nodeName, cmd.paramName, cmd.value);
                break;
            case 'punch_in':
                try {
                    rt.trigger_punch_in_fx(cmd.fxSlug, cmd.active, cmd.intensity);
                }
                catch (err) {
                    this.port.postMessage({ type: 'script_error', error: String(err) });
                }
                break;
            case 'recycle_telemetry_buffer':
                this.recycleTelemetryBuffer(cmd.telemetryBuffer);
                break;
        }
    }
    process(_inputs, outputs) {
        const outputBus = outputs[0];
        if (!outputBus || outputBus.length === 0) {
            return true;
        }
        const outL = outputBus[0];
        const outR = outputBus[1] ?? outL;
        if (!outL) {
            return true;
        }
        const rt = this.runtime;
        const mem = this.wasmMemory;
        const view = this.renderView;
        if (!rt || !mem || !view) {
            outL.fill(0);
            outR.fill(0);
            return true;
        }
        view.renderInto(outL, outR);
        this.blockCounter += 1;
        if (this.blockCounter % TELEMETRY_STRIDE_BLOCKS === 0) {
            const slot = this.telemetryPool.pop();
            if (slot) {
                const telemLen = rt.capture_telemetry_in_place();
                const wasmTelem = this.ensureTelemetryView(rt, mem, telemLen);
                if (telemLen === slot.view.length) {
                    slot.view.set(wasmTelem);
                }
                else {
                    const copyLen = Math.min(telemLen, slot.view.length);
                    for (let i = 0; i < copyLen; i += 1) {
                        slot.view[i] = wasmTelem[i] ?? 0;
                    }
                    for (let i = copyLen; i < slot.view.length; i += 1) {
                        slot.view[i] = 0;
                    }
                }
                this.port.postMessage({
                    type: 'telemetry',
                    telemetryBuffer: slot.buffer,
                    blocksRendered: this.blockCounter,
                }, [slot.buffer]);
            }
        }
        return true;
    }
}
registerProcessor(PROCESSOR_NAME, TonaLiveEmbedProcessor);
