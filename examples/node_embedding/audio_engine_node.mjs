#!/usr/bin/env node
// Node.js modular synthesizer example using tonband and tonband/worklet.
//
// Usage:
//   node examples/node_embedding/audio_engine_node.mjs [output.wav]

import { writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

// In an external project (`npm install tonband`):
//   import init, { WasmModularGraph } from "tonband";
//   import { PlanarRenderView, encodeWavPcm16 } from "tonband/worklet";
import init, { WasmModularGraph } from "../web_embedding/pkg/tonband_wasm.node.mjs";
import { PlanarRenderView, encodeWavPcm16 } from "../web_embedding/pkg/worklet.mjs";

const SAMPLE_RATE_HZ = 48_000;
const BLOCK_FRAMES = 256;
const DURATION_SECS = 2.0;
const TOTAL_BLOCKS = Math.ceil((SAMPLE_RATE_HZ * DURATION_SECS) / BLOCK_FRAMES);
const TOTAL_FRAMES = TOTAL_BLOCKS * BLOCK_FRAMES;
const STEREO_CHANNELS = 2;

const NODE_SYNTH = 1;
const NODE_FILTER = 2;
const NODE_REVERB = 3;
const NODE_MASTER = 4;

const CHORD_NOTES = [60, 63, 67, 70, 74];
const CHORD_VELOCITY = 0.68;
const NOTE_OFF_BLOCK = Math.floor(TOTAL_BLOCKS * 0.68);

const outWavPath =
  process.argv[2] ?? path.join(os.tmpdir(), "audio_engine_node_demo.wav");

const wasm = await init();
const graph = new WasmModularGraph(SAMPLE_RATE_HZ);

try {
  if (
    !graph.spawn_node(NODE_SYNTH, "PolySynth") ||
    !graph.spawn_node(NODE_FILTER, "ZdfFilter") ||
    !graph.spawn_node(NODE_REVERB, "Reverb") ||
    !graph.spawn_node(NODE_MASTER, "MasterBus")
  ) {
    throw new Error("Failed to spawn modular DSP graph nodes");
  }

  if (
    !graph.connect_nodes(NODE_SYNTH, "out", NODE_FILTER, "in") ||
    !graph.connect_nodes(NODE_FILTER, "out", NODE_REVERB, "in") ||
    !graph.connect_nodes(NODE_REVERB, "out", NODE_MASTER, "in") ||
    !graph.set_master_output(NODE_MASTER)
  ) {
    throw new Error("Failed to wire modular DSP graph topology");
  }

  const cutoffParamIndex = graph.resolve_param_index(NODE_FILTER, "cutoff");
  if (cutoffParamIndex < 0) {
    throw new Error("Failed to resolve ZdfFilter 'cutoff' parameter index");
  }

  graph.set_node_parameter(NODE_SYNTH, "attack", 0.02);
  graph.set_node_parameter(NODE_SYNTH, "release", 0.35);
  graph.set_node_parameter(NODE_SYNTH, "detune", 0.16);
  graph.set_node_parameter(NODE_SYNTH, "gain", 0.55);
  graph.set_node_parameter(NODE_FILTER, "resonance", 0.30);
  graph.set_node_parameter(NODE_REVERB, "mix", 0.24);

  for (const midiNote of CHORD_NOTES) {
    graph.note_on(NODE_SYNTH, 0, midiNote, CHORD_VELOCITY, 0);
  }

  const renderView = new PlanarRenderView(graph, wasm.memory);
  const interleavedMix = new Float32Array(TOTAL_FRAMES * STEREO_CHANNELS);
  let maxPeakL = 0;
  let maxPeakR = 0;

  for (let block = 0; block < TOTAL_BLOCKS; block += 1) {
    if (block === NOTE_OFF_BLOCK) {
      for (const midiNote of CHORD_NOTES) {
        graph.note_off(NODE_SYNTH, 0, midiNote, 0);
      }
    }

    const progress = block / Math.max(1, TOTAL_BLOCKS - 1);
    const cutoffHz = 480.0 * Math.pow(10.0, Math.sin(progress * Math.PI));
    graph.set_node_parameter_fast(NODE_FILTER, cutoffParamIndex, cutoffHz);

    const sampleStart = block * BLOCK_FRAMES * STEREO_CHANNELS;
    const sampleEnd = sampleStart + BLOCK_FRAMES * STEREO_CHANNELS;
    renderView.renderInterleavedInto(interleavedMix.subarray(sampleStart, sampleEnd));

    maxPeakL = Math.max(maxPeakL, graph.peak_left());
    maxPeakR = Math.max(maxPeakR, graph.peak_right());
  }

  const wavBytes = encodeWavPcm16(interleavedMix, SAMPLE_RATE_HZ, STEREO_CHANNELS);
  writeFileSync(outWavPath, wavBytes);

  process.stdout.write(
    `${JSON.stringify({
      example: "audio_engine_node",
      frames: TOTAL_FRAMES,
      sampleRateHz: SAMPLE_RATE_HZ,
      peakL: Number(maxPeakL.toFixed(4)),
      peakR: Number(maxPeakR.toFixed(4)),
      wavBytes: wavBytes.byteLength,
      outputPath: outWavPath,
    })}\n`,
  );
} finally {
  graph.free();
}
