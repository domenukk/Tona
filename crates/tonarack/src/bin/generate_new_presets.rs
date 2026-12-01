//! Generator binary for new presets covering unused modules.
//!
//! Run with: `cargo run --bin generate_new_presets`
//!
//! Generates 8 preset JSON files:
//! 1. Spectral Shimmer - Ambient (Spectral, Phaser, Stereo Imager, Envelope Follower)
//! 2. Robot Voice - Vocoder (Vocoder, Vibrato, Tremolo)
//! 3. Physical Resonance - Physical modeling (Waveguide, Resonator, Random)
//! 4. Live Performance - Performance FX (Performance Fx, Live Looper, Multiband Compressor)
//! 5. Ring Mod Mayhem - Experimental (Ring Modulator, Flanger, De-esser, Arpeggiator)
//! 6. Chord Cathedral - Chordifier (Chordifier, `PitchLock`)
//! 7. Howling Winds - Feedback drone (Howler)
//! 8. Euclidean Polyrhythm - Generative (Euclidean Sequencer)

use std::{fs::File, io::Write};

use audio_engine::graph::DataValue;
use bevy::prelude::*;
use tonarack::core::{
    module::ModuleRegistry,
    state::{NodeData, NodeMetadata, TonaRackState, WireData},
};
use uuid::Uuid;

/// Column width for positioning nodes horizontally.
const COL_WIDTH: f32 = 250.0;
/// Row height for positioning nodes vertically.
const ROW_HEIGHT: f32 = 300.0;

/// Helper: creates a new node, inserts it, and returns its UUID.
fn add_node(
    state: &mut TonaRackState,
    registry: &ModuleRegistry,
    module_name: &str,
    col: f32,
    row: f32,
) -> Uuid {
    let module = registry
        .get(module_name)
        .unwrap_or_else(|| panic!("Module not found: {module_name}"));
    let default_state = module.default_state();
    let id = Uuid::new_v4();
    state.nodes.insert(
        id,
        NodeData {
            state: default_state,
            position: Vec2::new(col * COL_WIDTH, row * ROW_HEIGHT),
            metadata: NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );
    id
}

/// Helper: creates a new node with parameter overrides.
fn add_node_with_params(
    state: &mut TonaRackState,
    registry: &ModuleRegistry,
    module_name: &str,
    col: f32,
    row: f32,
    params: Vec<(&str, DataValue)>,
) -> Uuid {
    let module = registry
        .get(module_name)
        .unwrap_or_else(|| panic!("Module not found: {module_name}"));
    let mut node_state = module.default_state();
    for (name, value) in params {
        node_state.set_parameter(name, value);
    }
    let id = Uuid::new_v4();
    state.nodes.insert(
        id,
        NodeData {
            state: node_state,
            position: Vec2::new(col * COL_WIDTH, row * ROW_HEIGHT),
            metadata: NodeMetadata::new(),
            group_id: None,
            name: None,
        },
    );
    id
}

/// Helper: wires two nodes together.
fn wire(state: &mut TonaRackState, src: Uuid, src_port: &str, dst: Uuid, dst_port: &str) {
    state.wires.push(WireData {
        source_node: src,
        source_port: src_port.to_string(),
        dest_node: dst,
        dest_port: dst_port.to_string(),
        color: LinearRgba::WHITE,
    });
}

/// Adds the standard output tail: Visualizer → Output.
/// Returns (`visualizer_id`, `output_id`).
fn add_output_chain(
    state: &mut TonaRackState,
    registry: &ModuleRegistry,
    col: f32,
    row: f32,
) -> (Uuid, Uuid) {
    let vis = add_node(state, registry, "Visualizer", col, row);
    let out = add_node(state, registry, "Output", col + 1.0, row);
    wire(state, vis, "out", out, "in");
    (vis, out)
}

// ─── Preset 1: Spectral Shimmer ──────────────────────────────────────────

fn generate_spectral_shimmer(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    // Source
    let seq = add_node(&mut state, registry, "Universal Sequencer", 0.0, 0.0);
    let poly = add_node(&mut state, registry, "Poly Synth", 1.0, 0.0);

    // Wavetable for rich harmonic content (driven via Note to Freq converter)
    let note2freq = add_node(&mut state, registry, "Note to Freq", 0.5, 1.0);
    let wt = add_node_with_params(
        &mut state,
        registry,
        "Wavetable",
        1.0,
        1.0,
        vec![("morph", DataValue::Control(0.4))],
    );

    // Mix Poly Synth + Wavetable before effects
    let mixer = add_node(&mut state, registry, "Mixer", 2.0, 0.5);

    // Spectral processing
    let spectral = add_node_with_params(
        &mut state,
        registry,
        "Spectral",
        3.0,
        0.0,
        vec![
            ("mix", DataValue::Control(0.7)),
            ("blur", DataValue::Control(0.4)),
        ],
    );

    // Modulation FX chain
    let phaser = add_node_with_params(
        &mut state,
        registry,
        "Phaser",
        4.0,
        0.0,
        vec![
            ("rate", DataValue::Control(0.3)),
            ("depth", DataValue::Control(0.6)),
            ("feedback", DataValue::Control(0.4)),
        ],
    );
    let chorus = add_node_with_params(
        &mut state,
        registry,
        "Chorus",
        5.0,
        0.0,
        vec![
            ("rate", DataValue::Control(0.8)),
            ("depth", DataValue::Control(0.4)),
            ("mix", DataValue::Control(0.5)),
        ],
    );
    let imager = add_node_with_params(
        &mut state,
        registry,
        "StereoImager",
        6.0,
        0.0,
        vec![("width", DataValue::Control(1.6))],
    );

    // Reverb tail
    let reverb = add_node_with_params(
        &mut state,
        registry,
        "Reverb",
        7.0,
        0.0,
        vec![
            ("size", DataValue::Control(0.9)),
            ("mix", DataValue::Control(0.5)),
        ],
    );

    // Envelope follower modulation
    let env_fol = add_node(&mut state, registry, "Envelope Follower", 3.0, 1.0);

    // Output chain
    let (vis, _) = add_output_chain(&mut state, registry, 8.0, 0.0);

    // Signal chain wiring
    let mult = add_node(&mut state, registry, "Mult", 2.5, 0.5);
    wire(&mut state, seq, "midi_out_0", poly, "in");
    wire(&mut state, seq, "midi_out_1", note2freq, "in");
    wire(&mut state, note2freq, "out", wt, "freq");

    // Mix both sources
    wire(&mut state, poly, "out", mixer, "in0");
    wire(&mut state, wt, "out", mixer, "in1");

    // Effects chain + sidechain split via Mult
    wire(&mut state, mixer, "out", mult, "in");
    wire(&mut state, mult, "out0", spectral, "in");
    wire(&mut state, spectral, "out", phaser, "in");
    wire(&mut state, phaser, "out", chorus, "input");
    wire(&mut state, chorus, "out", imager, "input");
    wire(&mut state, imager, "out", reverb, "in");
    wire(&mut state, reverb, "out", vis, "in");

    // Modulation: Envelope follower sidechain from mixer → phaser depth
    wire(&mut state, mult, "out1", env_fol, "in");
    wire(&mut state, env_fol, "out", phaser, "depth");

    state
}

// ─── Preset 2: Robot Voice ───────────────────────────────────────────────

fn generate_robot_voice(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    let seq = add_node(&mut state, registry, "Universal Sequencer", 0.0, 0.0);
    let poly = add_node(&mut state, registry, "Poly Synth", 1.0, 0.0);

    // Carrier: Noise
    let noise = add_node_with_params(
        &mut state,
        registry,
        "Noise",
        1.0,
        1.0,
        vec![], // default white noise
    );

    // Vocoder
    let vocoder = add_node_with_params(
        &mut state,
        registry,
        "Vocoder",
        2.0,
        0.0,
        vec![
            ("bands", DataValue::Control(24.0)),
            ("mix", DataValue::Control(1.0)),
        ],
    );

    // Modulation FX
    let vibrato = add_node_with_params(
        &mut state,
        registry,
        "ModEffect",
        3.0,
        0.0,
        vec![
            ("mode", DataValue::Control(2.0)),
            ("rate", DataValue::Control(3.0)),
            ("depth", DataValue::Control(1.5)),
        ],
    );
    let tremolo = add_node_with_params(
        &mut state,
        registry,
        "ModEffect",
        4.0,
        0.0,
        vec![
            ("mode", DataValue::Control(3.0)),
            ("rate", DataValue::Control(4.0)),
            ("depth", DataValue::Control(15.0)),
        ],
    );

    let reverb = add_node_with_params(
        &mut state,
        registry,
        "Reverb",
        5.0,
        0.0,
        vec![
            ("size", DataValue::Control(0.4)),
            ("mix", DataValue::Control(0.3)),
        ],
    );

    let (vis, _) = add_output_chain(&mut state, registry, 6.0, 0.0);

    // Wiring
    wire(&mut state, seq, "midi_out_0", poly, "in");
    wire(&mut state, poly, "out", vocoder, "input"); // modulator
    wire(&mut state, noise, "out", vocoder, "carrier"); // carrier
    wire(&mut state, vocoder, "out", vibrato, "in");
    wire(&mut state, vibrato, "out", tremolo, "in");
    wire(&mut state, tremolo, "out", reverb, "in");
    wire(&mut state, reverb, "out", vis, "in");

    state
}

// ─── Preset 3: Physical Resonance ────────────────────────────────────────

fn generate_physical_resonance(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    let seq = add_node(&mut state, registry, "Universal Sequencer", 0.0, 0.0);

    // Exciter: Noise through Envelope (sequencer MIDI drives gate directly)
    let noise = add_node(&mut state, registry, "Noise", 1.0, 1.0);
    let envelope = add_node_with_params(
        &mut state,
        registry,
        "Envelope",
        2.0,
        1.0,
        vec![
            ("attack", DataValue::Control(0.001)),
            ("decay", DataValue::Control(0.03)),
            ("sustain", DataValue::Control(0.0)),
            ("release", DataValue::Control(0.01)),
        ],
    );
    let amp = add_node(&mut state, registry, "Amplifier", 3.0, 1.0);

    // Physical models
    let waveguide = add_node_with_params(
        &mut state,
        registry,
        "Waveguide",
        4.0,
        0.0,
        vec![
            ("freq", DataValue::Control(220.0)),
            ("damping", DataValue::Control(0.3)),
            ("feedback", DataValue::Control(0.995)),
            ("pick_pos", DataValue::Control(0.25)),
        ],
    );
    let resonator = add_node_with_params(
        &mut state,
        registry,
        "Resonator",
        5.0,
        0.0,
        vec![
            ("freq", DataValue::Control(220.0)),
            ("damping", DataValue::Control(0.3)),
            ("brightness", DataValue::Control(0.6)),
        ],
    );

    // Random modulation
    let random = add_node_with_params(
        &mut state,
        registry,
        "Random",
        4.0,
        1.0,
        vec![("rate", DataValue::Control(0.5))],
    );

    // Mix and effects
    let mixer = add_node(&mut state, registry, "Mixer", 6.0, 0.0);
    let delay = add_node_with_params(
        &mut state,
        registry,
        "Delay",
        7.0,
        0.0,
        vec![
            ("time", DataValue::Control(0.3)),
            ("feedback", DataValue::Control(0.5)),
            ("mix", DataValue::Control(0.4)),
        ],
    );
    let reverb = add_node_with_params(
        &mut state,
        registry,
        "Reverb",
        8.0,
        0.0,
        vec![
            ("size", DataValue::Control(0.8)),
            ("mix", DataValue::Control(0.4)),
        ],
    );

    let (vis, _) = add_output_chain(&mut state, registry, 9.0, 0.0);

    // Wiring: Exciter chain — seq MIDI drives envelope gate directly
    let mult = add_node(&mut state, registry, "Mult", 3.5, 0.5);
    wire(&mut state, seq, "midi_out_0", envelope, "gate");
    wire(&mut state, noise, "out", amp, "in_signal");
    wire(&mut state, envelope, "out", amp, "gain");

    // Waveguide and Resonator in parallel fed by exciter via Mult
    wire(&mut state, amp, "out", mult, "in");
    wire(&mut state, mult, "out0", waveguide, "in");
    wire(&mut state, mult, "out1", resonator, "in");
    wire(&mut state, seq, "midi_out_1", waveguide, "midi");

    // Random → resonator freq modulation
    wire(&mut state, random, "out", resonator, "freq");

    // Mix both
    wire(&mut state, waveguide, "out", mixer, "in0");
    wire(&mut state, resonator, "out", mixer, "in1");

    // Effects
    wire(&mut state, mixer, "out", delay, "input");
    wire(&mut state, delay, "out", reverb, "in");
    wire(&mut state, reverb, "out", vis, "in");

    state
}

// ─── Preset 4: Live Performance ──────────────────────────────────────────

fn generate_live_performance(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    let seq = add_node(&mut state, registry, "Universal Sequencer", 0.0, 0.0);
    let poly = add_node(&mut state, registry, "Poly Synth", 1.0, 0.0);

    // Performance FX
    let perf_fx = add_node(&mut state, registry, "PerformanceFx", 2.0, 0.0);

    // Live Looper
    let looper = add_node_with_params(
        &mut state,
        registry,
        "LiveLooper",
        3.0,
        0.0,
        vec![("play", DataValue::Control(1.0))],
    );

    // Multiband Compressor
    let mb_comp = add_node_with_params(
        &mut state,
        registry,
        "Multiband Compressor",
        4.0,
        0.0,
        vec![
            ("crossover1", DataValue::Control(200.0)),
            ("crossover2", DataValue::Control(3000.0)),
        ],
    );

    // Limiter
    let limiter = add_node(&mut state, registry, "Limiter", 5.0, 0.0);

    let (vis, _) = add_output_chain(&mut state, registry, 6.0, 0.0);

    // Wiring
    wire(&mut state, seq, "midi_out_0", poly, "in");
    wire(&mut state, poly, "out", perf_fx, "in");
    wire(&mut state, perf_fx, "out", looper, "in");
    wire(&mut state, looper, "out", mb_comp, "in");
    wire(&mut state, mb_comp, "out", limiter, "in");
    wire(&mut state, limiter, "out", vis, "in");

    state
}

// ─── Preset 5: Ring Mod Mayhem ───────────────────────────────────────────

fn generate_ring_mod_mayhem(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    let seq = add_node(&mut state, registry, "Universal Sequencer", 0.0, 0.0);

    // Arpeggiator takes MIDI and outputs arpeggiated MIDI
    let arp = add_node_with_params(
        &mut state,
        registry,
        "Arpeggiator",
        1.0,
        0.0,
        vec![
            ("rate", DataValue::Control(8.0)),
            ("gate", DataValue::Control(0.5)),
            ("octaves", DataValue::Control(3.0)),
        ],
    );

    let poly = add_node(&mut state, registry, "Poly Synth", 2.0, 0.0);

    // Ring Modulator
    let ring_mod = add_node_with_params(
        &mut state,
        registry,
        "Ring Modulator",
        3.0,
        0.0,
        vec![
            ("frequency", DataValue::Control(300.0)),
            ("mix", DataValue::Control(0.6)),
        ],
    );

    // Flanger
    let flanger = add_node_with_params(
        &mut state,
        registry,
        "Flanger",
        4.0,
        0.0,
        vec![
            ("rate", DataValue::Control(0.3)),
            ("depth", DataValue::Control(0.7)),
            ("feedback", DataValue::Control(0.6)),
            ("mix", DataValue::Control(0.5)),
        ],
    );

    // Distortion
    let dist = add_node_with_params(
        &mut state,
        registry,
        "Distortion",
        5.0,
        0.0,
        vec![("drive", DataValue::Control(3.0))],
    );

    // De-esser to tame harshness (-16.5 dB ≈ 0.15 linear)
    let de_esser = add_node_with_params(
        &mut state,
        registry,
        "De-esser",
        6.0,
        0.0,
        vec![
            ("threshold", DataValue::Control(-16.5)),
            ("ratio", DataValue::Control(8.0)),
        ],
    );

    let (vis, _) = add_output_chain(&mut state, registry, 7.0, 0.0);

    // Wiring
    wire(&mut state, seq, "midi_out_0", arp, "in_midi");
    wire(&mut state, arp, "out", poly, "in");
    wire(&mut state, poly, "out", ring_mod, "input");
    wire(&mut state, ring_mod, "out", flanger, "input");
    wire(&mut state, flanger, "out", dist, "in");
    wire(&mut state, dist, "out", de_esser, "input");
    wire(&mut state, de_esser, "out", vis, "in");

    state
}

// ─── Preset 6: Chord Cathedral ───────────────────────────────────────────

fn generate_chord_cathedral(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    let seq = add_node(&mut state, registry, "Universal Sequencer", 0.0, 0.0);

    // Chordifier turns single notes into chords
    let chord = add_node_with_params(
        &mut state,
        registry,
        "Chordifier",
        1.0,
        0.0,
        vec![
            ("scheme", DataValue::Control(0.0)), // Major
            ("strum", DataValue::Control(30.0)),
            ("humanize", DataValue::Control(0.2)),
        ],
    );

    let poly = add_node(&mut state, registry, "Poly Synth", 2.0, 0.0);

    // PitchLock for pitch-perfect chords
    let pitch_lock = add_node_with_params(
        &mut state,
        registry,
        "PitchLock",
        3.0,
        0.0,
        vec![
            ("speed", DataValue::Control(0.8)),
            ("amount", DataValue::Control(0.9)),
        ],
    );

    // Lush effects
    let chorus = add_node_with_params(
        &mut state,
        registry,
        "Chorus",
        4.0,
        0.0,
        vec![
            ("rate", DataValue::Control(0.6)),
            ("depth", DataValue::Control(0.4)),
            ("mix", DataValue::Control(0.5)),
        ],
    );
    let imager = add_node_with_params(
        &mut state,
        registry,
        "StereoImager",
        5.0,
        0.0,
        vec![("width", DataValue::Control(1.5))],
    );
    let reverb = add_node_with_params(
        &mut state,
        registry,
        "Reverb",
        6.0,
        0.0,
        vec![
            ("size", DataValue::Control(0.95)),
            ("mix", DataValue::Control(0.5)),
        ],
    );

    let (vis, _) = add_output_chain(&mut state, registry, 7.0, 0.0);

    // Wiring
    wire(&mut state, seq, "midi_out_0", chord, "in");
    wire(&mut state, chord, "out", poly, "in");
    wire(&mut state, poly, "out", pitch_lock, "in");
    wire(&mut state, pitch_lock, "out", chorus, "input");
    wire(&mut state, chorus, "out", imager, "input");
    wire(&mut state, imager, "out", reverb, "in");
    wire(&mut state, reverb, "out", vis, "in");

    state
}

// ─── Preset 7: Howling Winds ─────────────────────────────────────────────

fn generate_howling_winds(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    // Howler as the main sound source (feedback resonance synth)
    let howler = add_node_with_params(
        &mut state,
        registry,
        "Howler",
        1.0,
        0.0,
        vec![
            ("freq", DataValue::Control(80.0)),
            ("gate", DataValue::Control(1.0)),
            ("attack", DataValue::Control(0.5)),
            ("decay", DataValue::Control(2.0)),
            ("color", DataValue::Control(0.3)),
            ("timbre", DataValue::Control(0.6)),
            ("cutoff", DataValue::Control(800.0)),
            ("res", DataValue::Control(0.4)),
        ],
    );

    // LFO modulation of howler frequency
    let lfo = add_node_with_params(
        &mut state,
        registry,
        "LFO",
        1.0,
        1.0,
        vec![
            ("rate", DataValue::Control(0.1)),
            ("depth", DataValue::Control(1.0)),
        ],
    );

    // Spectral processing
    let spectral = add_node_with_params(
        &mut state,
        registry,
        "Spectral",
        2.0,
        0.0,
        vec![
            ("mix", DataValue::Control(0.5)),
            ("blur", DataValue::Control(0.6)),
        ],
    );

    // Tremolo for rhythmic pulsing
    let tremolo = add_node_with_params(
        &mut state,
        registry,
        "ModEffect",
        3.0,
        0.0,
        vec![
            ("mode", DataValue::Control(3.0)),
            ("rate", DataValue::Control(0.2)),
            ("depth", DataValue::Control(15.0)),
        ],
    );

    // Big reverb
    let reverb = add_node_with_params(
        &mut state,
        registry,
        "Reverb",
        4.0,
        0.0,
        vec![
            ("size", DataValue::Control(0.95)),
            ("mix", DataValue::Control(0.6)),
        ],
    );

    // Envelope follower for dynamic width
    let env_fol = add_node(&mut state, registry, "Envelope Follower", 3.0, 1.0);

    let (vis, _) = add_output_chain(&mut state, registry, 5.0, 0.0);

    // Wiring: howler gate stays at 1.0 (drone), LFO modulates frequency
    let mult = add_node(&mut state, registry, "Mult", 1.5, 0.5);
    wire(&mut state, lfo, "out", howler, "freq");
    wire(&mut state, howler, "out", mult, "in");
    wire(&mut state, mult, "out0", spectral, "in");
    wire(&mut state, spectral, "out", tremolo, "in");
    wire(&mut state, tremolo, "out", reverb, "in");
    wire(&mut state, reverb, "out", vis, "in");

    // Envelope follower: sidechain from howler → spectral blur
    wire(&mut state, mult, "out1", env_fol, "in");
    wire(&mut state, env_fol, "out", spectral, "blur");

    state
}

// ─── Preset 8: Euclidean Polyrhythm ──────────────────────────────────────

fn generate_euclidean_polyrhythm(registry: &ModuleRegistry) -> TonaRackState {
    let mut state = TonaRackState::new_default();

    let seq = add_node(&mut state, registry, "Universal Sequencer", 0.0, 0.0);

    // LFO as clock source
    let clock = add_node_with_params(
        &mut state,
        registry,
        "LFO",
        1.0,
        0.0,
        vec![
            ("rate", DataValue::Control(4.0)),
            ("depth", DataValue::Control(1.0)),
        ],
    );

    // Three Euclidean sequencers with different patterns
    let euc1 = add_node_with_params(
        &mut state,
        registry,
        "Euclidean Sequencer",
        2.0,
        0.0,
        vec![
            ("steps", DataValue::Control(16.0)),
            ("hits", DataValue::Control(7.0)),
        ],
    );
    let euc2 = add_node_with_params(
        &mut state,
        registry,
        "Euclidean Sequencer",
        2.0,
        1.0,
        vec![
            ("steps", DataValue::Control(12.0)),
            ("hits", DataValue::Control(5.0)),
            ("offset", DataValue::Control(2.0)),
        ],
    );
    let euc3 = add_node_with_params(
        &mut state,
        registry,
        "Euclidean Sequencer",
        2.0,
        2.0,
        vec![
            ("steps", DataValue::Control(8.0)),
            ("hits", DataValue::Control(3.0)),
            ("offset", DataValue::Control(1.0)),
        ],
    );

    // Drum machine and poly synth as sound sources
    let poly = add_node(&mut state, registry, "Poly Synth", 3.0, 0.0);
    let drum = add_node(&mut state, registry, "Drum Machine", 3.0, 1.0);

    // Envelopes triggered by euclidean patterns for the third voice
    let env3 = add_node_with_params(
        &mut state,
        registry,
        "Envelope",
        3.0,
        2.0,
        vec![
            ("attack", DataValue::Control(0.001)),
            ("decay", DataValue::Control(0.1)),
            ("sustain", DataValue::Control(0.0)),
            ("release", DataValue::Control(0.05)),
        ],
    );
    let noise = add_node(&mut state, registry, "Noise", 3.5, 2.0);
    let amp3 = add_node(&mut state, registry, "Amplifier", 4.0, 2.0);

    // Mixer
    let mixer = add_node(&mut state, registry, "Mixer", 5.0, 0.0);

    // Master chain
    let punch = add_node(&mut state, registry, "Punch", 6.0, 0.0);
    let mb_comp = add_node(&mut state, registry, "Multiband Compressor", 7.0, 0.0);

    let (vis, _) = add_output_chain(&mut state, registry, 8.0, 0.0);

    // Wiring: Clock → Euclidean sequencers via 3-way Mult
    let mult = add_node(&mut state, registry, "Mult", 1.5, 0.0);
    if let Some(ms) = state.nodes.get_mut(&mult).and_then(|n| {
        n.state
            .as_any_mut()
            .downcast_mut::<audio_engine::modules::mult::MultState>()
    }) {
        ms.output_count = 3;
    }
    wire(&mut state, clock, "out", mult, "in");
    wire(&mut state, mult, "out0", euc1, "clock");
    wire(&mut state, mult, "out1", euc2, "clock");
    wire(&mut state, mult, "out2", euc3, "clock");

    // Sequencer MIDI drives poly synth and drum machine
    wire(&mut state, seq, "midi_out_0", poly, "in");
    wire(&mut state, euc1, "trigger", poly, "timbre"); // rhythmic modulation
    // Drum machine gets its own sequencer track
    wire(&mut state, seq, "midi_drums_0", drum, "midi");
    wire(&mut state, euc2, "trigger", mixer, "in3"); // rhythmic trigger

    // Euclidean 3 → noise burst (envelope-gated)
    wire(&mut state, euc3, "trigger", env3, "gate");
    wire(&mut state, noise, "out", amp3, "in_signal");
    wire(&mut state, env3, "out", amp3, "gain");

    // Mix everything
    wire(&mut state, poly, "out", mixer, "in0");
    wire(&mut state, drum, "out", mixer, "in1");
    wire(&mut state, amp3, "out", mixer, "in2");

    // Master chain
    wire(&mut state, mixer, "out", punch, "in");
    wire(&mut state, punch, "out", mb_comp, "in");
    wire(&mut state, mb_comp, "out", vis, "in");

    state
}

/// Writes a preset state to a JSON file.
fn save_preset(state: &TonaRackState, filename: &str) {
    let json = serde_json::to_string_pretty(state).unwrap();
    let path = format!("../../assets/presets/{filename}");
    let mut file = File::create(&path).unwrap_or_else(|e| panic!("Cannot create {path}: {e}"));
    file.write_all(json.as_bytes()).unwrap();
    println!("Generated: {path}");
}

fn main() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);

    let presets: Vec<(&str, TonaRackState)> = vec![
        (
            "spectral_shimmer.json",
            generate_spectral_shimmer(&registry),
        ),
        ("robot_voice.json", generate_robot_voice(&registry)),
        (
            "physical_resonance.json",
            generate_physical_resonance(&registry),
        ),
        (
            "live_performance.json",
            generate_live_performance(&registry),
        ),
        ("ring_mod_mayhem.json", generate_ring_mod_mayhem(&registry)),
        ("chord_cathedral.json", generate_chord_cathedral(&registry)),
        ("howling_winds.json", generate_howling_winds(&registry)),
        (
            "euclidean_polyrhythm.json",
            generate_euclidean_polyrhythm(&registry),
        ),
    ];

    for (filename, state) in &presets {
        save_preset(state, filename);
    }

    println!("\nAll {} presets generated successfully!", presets.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get_registry() -> ModuleRegistry {
        let mut registry = ModuleRegistry::default();
        tonarack::register_default_modules(&mut registry);
        registry
    }

    /// Named generator entry: preset name + generator function.
    type PresetGeneratorEntry = (&'static str, fn(&ModuleRegistry) -> TonaRackState);

    #[test]
    fn test_all_new_presets_validate() {
        let registry = get_registry();

        let generators: Vec<PresetGeneratorEntry> = vec![
            ("Spectral Shimmer", generate_spectral_shimmer),
            ("Robot Voice", generate_robot_voice),
            ("Physical Resonance", generate_physical_resonance),
            ("Live Performance", generate_live_performance),
            ("Ring Mod Mayhem", generate_ring_mod_mayhem),
            ("Chord Cathedral", generate_chord_cathedral),
            ("Howling Winds", generate_howling_winds),
            ("Euclidean Polyrhythm", generate_euclidean_polyrhythm),
        ];

        for (name, generator) in generators {
            let state = generator(&registry);

            // Sanitize
            let mut sanitized = state;
            tonarack::ui::library::sanitize_connections(&mut sanitized);

            // Validate
            if let Err(e) = tonarack::ui::library::validate_preset_state(&sanitized, &registry) {
                panic!("Preset '{name}' failed validation: {e}");
            }
            println!(
                "✅ {name} passed validation ({} nodes, {} wires)",
                sanitized.nodes.len(),
                sanitized.wires.len()
            );
        }
    }

    #[test]
    fn test_all_new_presets_serializable() {
        let registry = get_registry();

        let generators: Vec<PresetGeneratorEntry> = vec![
            ("Spectral Shimmer", generate_spectral_shimmer),
            ("Robot Voice", generate_robot_voice),
            ("Physical Resonance", generate_physical_resonance),
            ("Live Performance", generate_live_performance),
            ("Ring Mod Mayhem", generate_ring_mod_mayhem),
            ("Chord Cathedral", generate_chord_cathedral),
            ("Howling Winds", generate_howling_winds),
            ("Euclidean Polyrhythm", generate_euclidean_polyrhythm),
        ];

        for (name, generator) in generators {
            let state = generator(&registry);

            let json = serde_json::to_string(&state)
                .unwrap_or_else(|e| panic!("Preset '{name}' serialization failed: {e}"));

            let deserialized: TonaRackState = serde_json::from_str(&json)
                .unwrap_or_else(|e| panic!("Preset '{name}' deserialization failed: {e}"));
            assert_eq!(
                state.nodes.len(),
                deserialized.nodes.len(),
                "Preset '{name}' roundtrip lost nodes"
            );

            println!("✅ {name} round-trip serde passed");
        }
    }
}
