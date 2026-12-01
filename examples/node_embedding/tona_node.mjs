#!/usr/bin/env node
// Node.js Tona live runtime, autocomplete, and WAV/FLAC export example
// using tonband and tonband/worklet.
//
// Usage:
//   node examples/node_embedding/tona_node.mjs [output_dir]

import { mkdirSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

// In an external project (`npm install tonband`):
//   import init, { WasmAudioRuntime, ... } from "tonband";
//   import { PlanarRenderView, encodeWavPcm16, interleaveStereo } from "tonband/worklet";
import init, {
  WasmAudioRuntime,
  encode_flac,
  format_tona_script_wasm,
  get_tona_script_completions_json,
  render_tona_script_offline_flac_wasm,
  render_tona_script_offline_wav16_wasm,
  validate_tona_script_json,
} from "../web_embedding/pkg/tonband_wasm.node.mjs";
import {
  PlanarRenderView,
  encodeWavPcm16,
  interleaveStereo,
} from "../web_embedding/pkg/worklet.mjs";

const SAMPLE_RATE_HZ = 48_000;
const BLOCK_FRAMES = 256;
const REALTIME_BLOCKS = 375; // 2.0 seconds at 48 kHz
const HOT_RELOAD_BLOCK = 180;
const OFFLINE_DURATION_SECS = 2.0;
const FLAC_BITS_PER_SAMPLE = 16;

const INTRO_SOURCE = `bpm: 124
root: C3
scale: #minor

sub = PolySynth(waveform: #sine, cutoff: 150hz, res: 0.15)
lead = PolySynth(waveform: #saw, cutoff: 1.4khz, res: 0.32, detune: 0.16)
    .reverb(0.22, decay: 0.55)
kick = Drum(#kick, punch: 0.82)
hat = Drum(#hat_closed)
    .lpf(cutoff: 11khz)

mix {
    sub   -5db
    lead  -5db  pan: 0.12
    kick  -3db
    hat   -9db  pan: -0.18
}

#loop 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x*2 _]
    sub  [C2 _ C2 _  Eb2 _ G2 _]
    lead [C4 Eb4 G4 Bb4  G4 Eb4 C4 G3]
}

song {
    #loop
}
`;

const DROP_SOURCE = `bpm: 124
root: C3
scale: #minor

sub = PolySynth(waveform: #sine, cutoff: 165hz, res: 0.18)
lead = PolySynth(waveform: #saw, cutoff: 2.4khz, res: 0.36, detune: 0.20)
    .chorus(rate: 0.8hz, depth: 0.50, mix: 0.40)
    .reverb(0.24, decay: 0.58)
kick = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.42)
hat = Drum(#hat_closed)
    .lpf(cutoff: 11khz)

mix {
    sub    -5db
    lead   -5db  pan: 0.14
    kick   -3db
    snare  -4db
    hat    -9db  pan: -0.18
}

#loop 2bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat   [x _ x _  x _ x*2 _  x _ x _  x _ x*2 _]
    sub   [C2 C2 Eb2 C2  F2 F2 G2 Bb1]
    lead  [C5 Bb4 G4 Eb4  F4 G4 Eb4 C4]
}

song {
    #loop
}
`;

const outDir =
  process.argv[2] ?? path.join(os.tmpdir(), "tona_node_demo");
mkdirSync(outDir, { recursive: true });

const formattedIntro = format_tona_script_wasm(INTRO_SOURCE);
const formattedDrop = format_tona_script_wasm(DROP_SOURCE);

for (const [label, src] of [
  ["intro", formattedIntro],
  ["drop", formattedDrop],
]) {
  const report = JSON.parse(validate_tona_script_json(src));
  if (!report.ok) {
    throw new Error(
      `Tona validation failed for ${label}: ${JSON.stringify(report.diagnostics)}`,
    );
  }
}

const completionProbe = "lead = PolySynth()\nlead.";
const completions = JSON.parse(
  get_tona_script_completions_json(completionProbe, completionProbe.length),
);

const wasm = await init();
const runtime = new WasmAudioRuntime(SAMPLE_RATE_HZ);

try {
  runtime.load_script_quantized(formattedIntro, 0.0);

  const renderView = new PlanarRenderView(runtime, wasm.memory);
  const totalFrames = REALTIME_BLOCKS * BLOCK_FRAMES;
  const leftRealtime = new Float32Array(totalFrames);
  const rightRealtime = new Float32Array(totalFrames);

  for (let block = 0; block < REALTIME_BLOCKS; block += 1) {
    if (block === HOT_RELOAD_BLOCK) {
      runtime.load_script_quantized(formattedDrop, 1.0);
    }

    const sweepCutoffHz = 900.0 + (block / REALTIME_BLOCKS) * 2_400.0;
    runtime.set_node_parameter("lead", "cutoff", sweepCutoffHz);

    const start = block * BLOCK_FRAMES;
    const end = start + BLOCK_FRAMES;
    renderView.renderInto(
      leftRealtime.subarray(start, end),
      rightRealtime.subarray(start, end),
    );
  }

  const telemetryLen = runtime.capture_telemetry_in_place();
  const realtimeWavBytes = encodeWavPcm16(
    interleaveStereo(leftRealtime, rightRealtime),
    SAMPLE_RATE_HZ,
  );
  const flacBytes = encode_flac(
    leftRealtime,
    rightRealtime,
    SAMPLE_RATE_HZ,
    FLAC_BITS_PER_SAMPLE,
  );
  const offlineWavBytes = render_tona_script_offline_wav16_wasm(
    formattedDrop,
    OFFLINE_DURATION_SECS,
    SAMPLE_RATE_HZ,
  );
  const offlineFlacBytes = render_tona_script_offline_flac_wasm(
    formattedDrop,
    OFFLINE_DURATION_SECS,
    SAMPLE_RATE_HZ,
  );

  const realtimeWavPath = path.join(outDir, "tona_realtime.wav");
  const flacPath = path.join(outDir, "tona_realtime.flac");
  const wavPath = path.join(outDir, "tona_offline.wav");
  const offlineFlacPath = path.join(outDir, "tona_offline.flac");
  writeFileSync(realtimeWavPath, realtimeWavBytes);
  writeFileSync(flacPath, flacBytes);
  writeFileSync(wavPath, offlineWavBytes);
  writeFileSync(offlineFlacPath, offlineFlacBytes);

  process.stdout.write(
    `${JSON.stringify({
      example: "tona_node",
      bpm: runtime.bpm(),
      realtimeFrames: totalFrames,
      telemetryFloats: telemetryLen,
      completionCount: completions.length,
      flacBytes: flacBytes.byteLength,
      offlineFlacBytes: offlineFlacBytes.byteLength,
      wavBytes: offlineWavBytes.byteLength,
      realtimeWavPath,
      flacPath,
      offlineFlacPath,
      wavPath,
    })}\n`,
  );
} finally {
  runtime.free();
}
