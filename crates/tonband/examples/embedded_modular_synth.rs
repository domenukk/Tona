//! Standalone modular synthesizer example using `tonband::prelude::*`.
//!
//! Builds a `PolySynth -> LadderFilter -> Reverb -> MasterBus` signal chain in one call via
//! [`EmbeddedModularGraph::chain`], modulates filter cutoff in O(1) via `param_index` +
//! `set_node_parameter_fast`, renders zero-allocation interleaved stereo blocks via
//! [`EmbeddedModularGraph::render_interleaved_into`], and writes a 16-bit PCM `.wav` file.

use std::{fs::File, path::PathBuf};

use tonband::{
    io::{BitDepth, DitherType, WavWriter},
    prelude::*,
};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const SAMPLE_RATE_U32: u32 = 48_000;
const STEREO_CHANNELS: u16 = 2;
const BLOCK_FRAMES: usize = 256;
const INTERLEAVED_LEN: usize = BLOCK_FRAMES * (STEREO_CHANNELS as usize);
const TOTAL_BLOCKS: usize = 280;
const NOTE_OFF_BLOCK: usize = 180;

const NODE_SYNTH: u32 = 1;
const NODE_FILTER: u32 = 2;
const NODE_REVERB: u32 = 3;
const NODE_MASTER: u32 = 4;

const MIDI_CHANNEL: u8 = 0;
const NOTE_VELOCITY: f32 = 0.82;
const CHORD_NOTES: [u8; 5] = [60, 63, 67, 70, 74];
const BASE_CUTOFF_HZ: f32 = 420.0;
const CUTOFF_SWEEP_OCTAVES: f32 = 3.4;
const FILTER_RESONANCE: f32 = 0.35;
const REVERB_MIX: f32 = 0.24;
const DEFAULT_WAV_FILENAME: &str = "embedded_modular_synth.wav";

fn resolve_output_path() -> PathBuf {
    std::env::args().nth(1).map_or_else(
        || std::env::temp_dir().join(DEFAULT_WAV_FILENAME),
        PathBuf::from,
    )
}

fn build_synth_graph() -> Result<(EmbeddedModularGraph, u32), EmbeddedGraphError> {
    let mut graph = EmbeddedModularGraph::new(SAMPLE_RATE_HZ);
    graph.chain(&[
        (NODE_SYNTH, "PolySynth"),
        (NODE_FILTER, "LadderFilter"),
        (NODE_REVERB, "Reverb"),
        (NODE_MASTER, "MasterBus"),
    ])?;

    assert!(graph.set_node_parameter(NODE_FILTER, "resonance", FILTER_RESONANCE));
    assert!(graph.set_node_parameter(NODE_REVERB, "mix", REVERB_MIX));

    let cutoff_idx = graph
        .param_index(NODE_FILTER, "cutoff")
        .expect("LadderFilter must expose cutoff parameter");
    Ok((graph, cutoff_idx))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_path = resolve_output_path();
    let (mut graph, cutoff_idx) = build_synth_graph()?;

    for note in CHORD_NOTES {
        assert!(graph.note_on(NODE_SYNTH, MIDI_CHANNEL, note, NOTE_VELOCITY, 0));
    }

    let mut interleaved_block = [0.0_f32; INTERLEAVED_LEN];
    let file = File::create(&out_path)?;
    let mut writer = WavWriter::new(
        file,
        SAMPLE_RATE_U32,
        STEREO_CHANNELS,
        DitherType::Tpdf,
        BitDepth::Pcm16,
    )
    .expect("initialize WavWriter");

    let mut max_peak = 0.0_f32;
    for block in 0..TOTAL_BLOCKS {
        if block == NOTE_OFF_BLOCK {
            for note in CHORD_NOTES {
                assert!(graph.note_off(NODE_SYNTH, MIDI_CHANNEL, note, 0));
            }
        }

        let phase = (block as f32) / ((TOTAL_BLOCKS - 1) as f32);
        let sweep = (phase * core::f32::consts::PI).sin() * CUTOFF_SWEEP_OCTAVES;
        let cutoff_hz = BASE_CUTOFF_HZ * sweep.exp2();
        assert!(graph.set_node_parameter_fast(NODE_FILTER, cutoff_idx, cutoff_hz));

        let rendered = graph.render_interleaved_into(&mut interleaved_block);
        assert_eq!(rendered, BLOCK_FRAMES);
        max_peak = max_peak.max(graph.peak_left()).max(graph.peak_right());

        writer
            .write_samples(&interleaved_block)
            .expect("write PCM block");
    }

    writer.finalize().expect("finalize WAV file");
    assert!(
        max_peak > 0.02,
        "expected audible stereo output, got peak {max_peak}"
    );
    println!(
        "Rendered {} stereo frames at {} Hz (peak {:.4}) to {}",
        TOTAL_BLOCKS * BLOCK_FRAMES,
        graph.sample_rate(),
        max_peak,
        out_path.display()
    );
    Ok(())
}
