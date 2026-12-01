#!/usr/bin/env node
// Adaptive game soundtrack example (`#explore` -> `#combat` -> `#victory`) using
// tonband (`WasmAudioRuntime`) and tonband/worklet (`PlanarRenderView`, `encodeWavPcm16`).
//
// Demonstrates dynamic song inspection (`list_tracks_json`, `list_sections_json`,
// `list_macros_json`), zero-allocation live macro modulation (`set_macro_value`),
// quantized smooth scene morphing (`morph_to_section`), and WAV + FLAC export.
//
// Usage:
//   node examples/node_embedding/adaptive_game_music.mjs [output_dir]

import { mkdirSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

// In an external game or app (`npm install tonband`):
//   import init, { WasmAudioRuntime, encode_flac, validate_tona_script_json } from "tonband";
//   import { PlanarRenderView, encodeWavPcm16, interleaveStereo } from "tonband/worklet";
import init, {
  WasmAudioRuntime,
  encode_flac,
  validate_tona_script_json,
} from "../web_embedding/pkg/tonband_wasm.node.mjs";
import {
  PlanarRenderView,
  encodeWavPcm16,
  interleaveStereo,
} from "../web_embedding/pkg/worklet.mjs";

const SAMPLE_RATE_HZ = 48_000;
const BLOCK_FRAMES = 256;
const FLAC_BITS_PER_SAMPLE = 16;

// Render 6.0 seconds (~3 bars at 120 BPM):
//   0.0s - 1.8s: #explore with rising tension macro
//   1.8s - 4.0s: smooth morph into #combat at high intensity + filter sweep
//   4.0s - 6.0s: smooth morph into #victory with bright shimmer and gentle settle
const DURATION_SECS = 6.0;
const TOTAL_BLOCKS = Math.ceil((SAMPLE_RATE_HZ * DURATION_SECS) / BLOCK_FRAMES);
const TOTAL_FRAMES = TOTAL_BLOCKS * BLOCK_FRAMES;
const COMBAT_TRIGGER_BLOCK = Math.floor(TOTAL_BLOCKS * 0.30);
const VICTORY_TRIGGER_BLOCK = Math.floor(TOTAL_BLOCKS * 0.67);
const MORPH_LENGTH_BARS = 0.5;

const GAME_SOUNDTRACK_SOURCE = `bpm: 120
root: D3
scale: #minor

pad = PolySynth(waveform: #saw, cutoff: 950hz, res: 0.22, attack: 0.08, release: 0.45, detune: 0.18)
    .chorus(rate: 0.45hz, depth: 0.45, mix: 0.35)
    .reverb(0.28, decay: 0.68)
bass = PolySynth(waveform: #saw, cutoff: 340hz, res: 0.24, attack: 0.01, decay: 0.22, sustain: 0.72, release: 0.12)
lead = PolySynth(waveform: #saw, cutoff: 1.5khz, res: 0.28, attack: 0.01, decay: 0.20, sustain: 0.68, release: 0.20, detune: 0.14)
    .reverb(0.22, decay: 0.55)
kick = Drum(#kick, punch: 0.80)
snare = Drum(#snare, snap: 0.42)
hat = Drum(#hat_closed)
    .lpf(cutoff: 11khz)

macro intensity = 0.25 { lead.cutoff: 750hz..4.2khz, bass.cutoff: 220hz..1.2khz, pad.cutoff: 650hz..2.6khz }
macro space = 0.30 { pad.detune: 0.10..0.28, lead.detune: 0.08..0.24 }

mix {
    pad    -7db  pan: -0.18
    bass   -5db
    lead   -6db  pan: 0.18
    kick   -4db
    snare  -5db  pan: 0.06
    hat   -10db  pan: -0.22
}

#explore 2bars {
    pad  [Dm7:1bar Bbmaj7:1bar]
    bass [D2 _ _ A1  Bb1 _ _ C2]
    lead [A4 _ F4 _  D4 _ F4 G4]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
}

#combat 2bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ x]
    hat   [x _ x _  x _ x*2 _  x _ x _  x _ x*2 _]
    pad   [Dm7:1bar Gm7:2beats A7:2beats]
    bass  [D2 D2 F2 D2  G2 G2 A2 Bb2]
    lead  [D5 A4 F4 G4  A4 Bb4 C5 A4]
}

#victory 2bars {
    kick [X _ _ _  _ _ X _  X _ _ _  _ _ _ _]
    hat  [_ _ x _  _ _ x _  _ _ x _  _ _ x _]
    pad  [Fmaj7:1bar Cmaj7:2beats Dm9:2beats]
    bass [F2 _ C2 _  G2 _ D2 _]
    lead [A4 C5 D5 F5  E5 C5 D5 A4]
}

song {
    #explore
    #combat
    #victory
}
`;

const outDir =
  process.argv[2] ?? path.join(os.tmpdir(), "adaptive_game_music_demo");
mkdirSync(outDir, { recursive: true });

const validation = JSON.parse(validate_tona_script_json(GAME_SOUNDTRACK_SOURCE));
if (!validation.ok) {
  throw new Error(
    `Game soundtrack validation failed: ${JSON.stringify(validation.diagnostics)}`,
  );
}

const wasm = await init();
const runtime = new WasmAudioRuntime(SAMPLE_RATE_HZ);

try {
  runtime.load_script_quantized(GAME_SOUNDTRACK_SOURCE, 0.0);
  runtime.set_launch_quantize_token("1bar");

  const tracks = JSON.parse(runtime.list_tracks_json());
  const sections = JSON.parse(runtime.list_sections_json());
  const macros = JSON.parse(runtime.list_macros_json());

  // Begin looping in the #explore cue until gameplay state escalates.
  if (!runtime.launch_scene("explore", true)) {
    throw new Error("Failed to launch initial #explore scene");
  }

  const renderView = new PlanarRenderView(runtime, wasm.memory);
  const leftOut = new Float32Array(TOTAL_FRAMES);
  const rightOut = new Float32Array(TOTAL_FRAMES);
  const transitions = [];

  for (let block = 0; block < TOTAL_BLOCKS; block += 1) {
    if (block === COMBAT_TRIGGER_BLOCK) {
      const morphBeats = runtime.morph_to_section("combat", MORPH_LENGTH_BARS);
      transitions.push({ scene: "combat", block, morphBeats });
    } else if (block === VICTORY_TRIGGER_BLOCK) {
      const morphBeats = runtime.morph_to_section("victory", MORPH_LENGTH_BARS);
      transitions.push({ scene: "victory", block, morphBeats });
    }

    const intensity =
      block < COMBAT_TRIGGER_BLOCK
        ? 0.22 + 0.35 * (block / COMBAT_TRIGGER_BLOCK)
        : block < VICTORY_TRIGGER_BLOCK
          ? 0.92
          : 0.68 -
            0.22 *
              ((block - VICTORY_TRIGGER_BLOCK) /
                Math.max(1, TOTAL_BLOCKS - VICTORY_TRIGGER_BLOCK));
    const space = block >= VICTORY_TRIGGER_BLOCK ? 0.72 : 0.35;

    runtime.set_macro_value("intensity", intensity);
    runtime.set_macro_value("space", space);

    // Subtle live resonance modulation during #combat.
    const leadRes = block >= COMBAT_TRIGGER_BLOCK && block < VICTORY_TRIGGER_BLOCK ? 0.36 : 0.24;
    runtime.set_node_parameter("lead", "resonance", leadRes);

    const frameStart = block * BLOCK_FRAMES;
    const frameEnd = frameStart + BLOCK_FRAMES;
    renderView.renderInto(
      leftOut.subarray(frameStart, frameEnd),
      rightOut.subarray(frameStart, frameEnd),
    );
  }

  const finalMacros = JSON.parse(runtime.list_macros_json());
  const wavBytes = encodeWavPcm16(interleaveStereo(leftOut, rightOut), SAMPLE_RATE_HZ);
  const flacBytes = encode_flac(leftOut, rightOut, SAMPLE_RATE_HZ, FLAC_BITS_PER_SAMPLE);

  const wavPath = path.join(outDir, "adaptive_game_music.wav");
  const flacPath = path.join(outDir, "adaptive_game_music.flac");
  writeFileSync(wavPath, wavBytes);
  writeFileSync(flacPath, flacBytes);

  process.stdout.write(
    `${JSON.stringify({
      example: "adaptive_game_music",
      bpm: runtime.bpm(),
      frames: TOTAL_FRAMES,
      sampleRateHz: SAMPLE_RATE_HZ,
      tracks: tracks.map((t) => t.name),
      sections: sections.map((s) => s.name),
      macros: macros.map((m) => m.name),
      finalIntensity: Number((finalMacros[0]?.value ?? 0).toFixed(3)),
      transitions,
      wavBytes: wavBytes.byteLength,
      flacBytes: flacBytes.byteLength,
      wavPath,
      flacPath,
    })}\n`,
  );
} finally {
  runtime.free();
}
