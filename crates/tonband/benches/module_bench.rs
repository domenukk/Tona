//! Benchmarks for individual audio engine module `process_buffer()` latency.
//!
//! Measures frame processing throughput for the most computationally
//! intensive modules: `DjDeck`, `PolySynth`, and Granular.
//! Convolution is behind the `all_modules` feature gate, so we conditionally
//! include it.

use std::{hint::black_box, sync::Arc};

use criterion::{Criterion, criterion_group, criterion_main};
use tonband::{
    buffer_pool::set_allow_pool_expansion,
    commands::{AudioCommand, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataValue, ExecutionUnit, GraphNode, NodeId, ProcessContext,
    },
    modules::{
        chorus::ChorusNode,
        compressor::CompressorNode,
        delay::DelayNode,
        distortion::DistortionNode,
        dj_deck::DjDeckNode,
        drum_machine::DrumMachineNode,
        eq::EqNode,
        flanger::FlangerNode,
        granular::GranularNode,
        limiter::LimiterNode,
        oscillator::OscillatorNode,
        poly_synth::{node::PolySynthNode, patch::PolySynthPatch},
        reverb::ReverbNode,
        sampler::SamplerNode,
    },
    offline_renderer::OfflineRenderContext,
};

const SAMPLE_RATE: f32 = 44100.0;
const BUFFER_SIZE_SMALL: usize = 64;
const BUFFER_SIZE_MEDIUM: usize = 256;
const BUFFER_SIZE_LARGE: usize = 1024;

// ── DjDeck benchmarks ───────────────────────────────────────────────────────

/// Build the standard `DjDeck` input batch (15 slots matching `DjDeckNode` inputs).
fn make_dj_deck_inputs(pool: &mut AudioBufferPool, frames: usize) -> DataBatch {
    let in_buf = pool.get_audio_buffer(frames, 2);
    let inputs = vec![
        DataValue::Audio(in_buf), // 0: track_input
        DataValue::Control(1.0),  // 1: speed
        DataValue::Control(1.0),  // 2: play
        DataValue::Control(0.0),  // 3: slip_mode
        DataValue::Control(0.0),  // 4: scratch_active
        DataValue::Control(0.0),  // 5: scratch_delta
        DataValue::Control(0.0),  // 6: loop_active
        DataValue::Control(0.0),  // 7: loop_start
        DataValue::Control(0.0),  // 8: loop_length
        DataValue::Control(0.5),  // 9: spin_up_duration
        DataValue::Control(1.0),  // 10: brake_duration
        DataValue::Control(0.0),  // 11: sync_phase_active
        DataValue::Control(0.0),  // 12: target_downbeat
        DataValue::Control(0.0),  // 13: current_downbeat
        DataValue::Control(1.0),  // 14: time_stretch_ratio
    ];
    DataBatch::new(inputs)
}

fn bench_dj_deck(c: &mut Criterion) {
    // Allow pool to allocate larger buffers (default no-std caps at 512 elements).
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("dj_deck");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut deck = DjDeckNode::default();
            // Warm up: process a few blocks so speed ramps up
            for _ in 0..100 {
                let batch = make_dj_deck_inputs(&mut pool, buf_size);
                black_box(deck.process_buffer(batch, buf_size, &mut pool, &ctx));
            }
            b.iter(|| {
                let batch = make_dj_deck_inputs(&mut pool, buf_size);
                let result = deck.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── PolySynth benchmarks ────────────────────────────────────────────────────

fn bench_poly_synth(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("poly_synth");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("chord_4_voices_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut synth = PolySynthNode::new(8);

            // Set up patch for all channels
            synth.state.channel_map[0] = Some(PolySynthPatch::Saw);

            // Trigger 4 notes (C major chord: C4, E4, G4, C5)
            let chord_notes: [u8; 4] = [60, 64, 67, 72];
            for &note in &chord_notes {
                synth.handle_midi_event(tonband::TimedMidiEvent {
                    timing: 0,
                    event: tonband::MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 0.8,
                    },
                });
            }

            // Build the input for PolySynth: midi_in, gain, mpe_p_gain, mpe_bend
            let make_inputs = || -> DataBatch {
                let inputs = vec![
                    DataValue::None,          // 0: midi in (no new events)
                    DataValue::Control(1.0),  // 1: gain
                    DataValue::Control(0.0),  // 2: mpe_p_gain
                    DataValue::Control(48.0), // 3: mpe_bend
                ];
                DataBatch::new(inputs)
            };

            // Warm up
            for _ in 0..10 {
                let batch = make_inputs();
                black_box(synth.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs();
                let result = synth.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Granular benchmarks ─────────────────────────────────────────────────────

fn bench_granular(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("granular");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = GranularNode::default();

            // Load a synthetic sample (1 second of sine wave)
            let sample_len = SAMPLE_RATE as usize;
            let sample_data: Vec<f32> = (0..sample_len)
                .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / SAMPLE_RATE).sin())
                .collect();
            node.samples.insert(60, Arc::new(sample_data));
            node.current_note = 60;
            node.gate = 1.0;
            node.density = 50.0;
            node.size = 100.0;

            // Build inputs for granular: position, spray, size, density, pitch,
            // pitch_spray, pan_spray, gate, x, y, z, spatial_mode, midi, envelope
            let make_inputs = |_pool: &mut AudioBufferPool| -> DataBatch {
                let inputs = vec![
                    DataValue::Control(0.5),   // 0: position
                    DataValue::Control(0.1),   // 1: spray
                    DataValue::Control(100.0), // 2: size
                    DataValue::Control(50.0),  // 3: density
                    DataValue::Control(0.0),   // 4: pitch
                    DataValue::Control(0.0),   // 5: pitch_spray
                    DataValue::Control(0.5),   // 6: pan_spray
                    DataValue::Control(1.0),   // 7: gate
                    DataValue::Control(0.0),   // 8: x
                    DataValue::Control(0.0),   // 9: y
                    DataValue::Control(0.0),   // 10: z
                    DataValue::Control(0.0),   // 11: spatial_mode
                    DataValue::None,           // 12: midi
                    DataValue::Control(0.0),   // 13: envelope
                ];
                DataBatch::new(inputs)
            };

            // Warm up to spawn grains
            for _ in 0..50 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Compressor benchmarks ───────────────────────────────────────────────────

fn bench_compressor(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("compressor");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = CompressorNode::default();

            let make_inputs = |pool: &mut AudioBufferPool| -> DataBatch {
                let mut audio_in = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.8;
                }
                DataBatch::new(vec![
                    DataValue::Audio(audio_in), // in_signal
                    DataValue::None,            // sidechain
                    DataValue::Control(-20.0),  // thresh
                    DataValue::Control(4.0),    // ratio
                    DataValue::Control(20.0),   // attack
                    DataValue::Control(200.0),  // release
                    DataValue::Control(0.0),    // makeup
                    DataValue::Control(0.0),    // knee
                    DataValue::Control(0.0),    // auto_makeup
                ])
            };

            // Warm up
            for _ in 0..10 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Limiter benchmarks ──────────────────────────────────────────────────────

fn bench_limiter(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("limiter");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = LimiterNode::default();

            let make_inputs = |pool: &mut AudioBufferPool| -> DataBatch {
                let mut audio_in = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 1.2;
                }
                DataBatch::new(vec![
                    DataValue::Audio(audio_in), // in
                    DataValue::Control(-0.1),   // ceiling
                    DataValue::Control(100.0),  // release
                    DataValue::Control(0.0),    // makeup
                    DataValue::Control(0.0),    // oversample off
                ])
            };

            // Warm up
            for _ in 0..10 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Reverb benchmarks ───────────────────────────────────────────────────────

fn bench_reverb(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("reverb");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = ReverbNode::default();

            let make_inputs = |pool: &mut AudioBufferPool| -> DataBatch {
                let mut audio_in = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.5;
                }
                DataBatch::new(vec![
                    DataValue::Audio(audio_in), // in
                    DataValue::Control(0.3),    // mix
                    DataValue::Control(0.5),    // decay
                    DataValue::Control(0.5),    // damping
                    DataValue::Control(20.0),   // pre_delay
                    DataValue::Control(1.0),    // width
                ])
            };

            // Warm up to fill delay lines
            for _ in 0..50 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Delay benchmarks ────────────────────────────────────────────────────────

fn bench_delay(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("delay");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = DelayNode::default();

            let make_inputs = |pool: &mut AudioBufferPool| -> DataBatch {
                let mut audio_in = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.5;
                }
                DataBatch::new(vec![
                    DataValue::Audio(audio_in), // input
                    DataValue::Control(0.3),    // time
                    DataValue::Control(0.5),    // feedback
                    DataValue::Control(0.5),    // mix
                ])
            };

            // Warm up
            for _ in 0..10 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── EQ benchmarks ───────────────────────────────────────────────────────────

fn bench_eq(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("eq");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = EqNode::default();

            let make_inputs = |pool: &mut AudioBufferPool| -> DataBatch {
                let mut audio_in = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.5;
                }
                DataBatch::new(vec![
                    DataValue::Audio(audio_in), // in
                    DataValue::Control(100.0),  // low_freq
                    DataValue::Control(-6.0),   // low_gain
                    DataValue::Control(500.0),  // peak1_freq
                    DataValue::Control(3.0),    // peak1_gain
                    DataValue::Control(1.0),    // peak1_q
                    DataValue::Control(2000.0), // peak2_freq
                    DataValue::Control(-3.0),   // peak2_gain
                    DataValue::Control(1.0),    // peak2_q
                    DataValue::Control(5000.0), // high_freq
                    DataValue::Control(6.0),    // high_gain
                ])
            };

            // Warm up to initialise filter state
            for _ in 0..10 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Chorus benchmarks ───────────────────────────────────────────────────────

fn bench_chorus(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("chorus");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = ChorusNode::default();

            let make_inputs = |pool: &mut AudioBufferPool| -> DataBatch {
                let mut audio_in = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.5;
                }
                DataBatch::new(vec![
                    DataValue::Audio(audio_in), // input
                    DataValue::Control(1.0),    // rate
                    DataValue::Control(0.5),    // depth
                    DataValue::Control(0.5),    // mix
                ])
            };

            // Warm up
            for _ in 0..10 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Distortion benchmarks ───────────────────────────────────────────────────

fn bench_distortion(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("distortion");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = DistortionNode::default();

            let make_inputs = |pool: &mut AudioBufferPool| -> DataBatch {
                let mut audio_in = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.5;
                }
                DataBatch::new(vec![
                    DataValue::Audio(audio_in), // in
                    DataValue::Control(0.7),    // drive
                    DataValue::Control(1.0),    // mix
                    DataValue::Control(1.0),    // gain
                ])
            };

            // Warm up
            for _ in 0..10 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Flanger benchmarks ──────────────────────────────────────────────────────

fn bench_flanger(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("flanger");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = FlangerNode::default();

            let make_inputs = |pool: &mut AudioBufferPool| -> DataBatch {
                let mut audio_in = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in audio_in.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.5;
                }
                DataBatch::new(vec![
                    DataValue::Audio(audio_in), // input
                    DataValue::Control(0.5),    // rate
                    DataValue::Control(0.5),    // depth
                    DataValue::Control(0.5),    // feedback
                    DataValue::Control(0.5),    // mix
                ])
            };

            // Warm up
            for _ in 0..10 {
                let batch = make_inputs(&mut pool);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let batch = make_inputs(&mut pool);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── DrumMachine benchmarks ──────────────────────────────────────────────────

fn bench_drum_machine(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("drum_machine");

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = DrumMachineNode::default();
            node.set_sample_rate(SAMPLE_RATE);

            // Trigger 4 drum hits to simulate typical usage
            let notes: [u8; 4] = [36, 38, 42, 49]; // kick, snare, hat, crash
            for &note in &notes {
                node.pending_midi.push(tonband::events::TimedMidiEvent {
                    timing: 0,
                    event: tonband::events::MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 1.0,
                    },
                });
            }

            // Build minimal input (midi slot is None for steady-state)
            let make_inputs = || -> DataBatch { DataBatch::new(vec![DataValue::None]) };

            // Warm up: first call processes the pending MIDI
            for _ in 0..10 {
                let batch = make_inputs();
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            }

            b.iter(|| {
                let batch = make_inputs();
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Convolution benchmarks (requires all_modules feature) ───────────────────

#[cfg(feature = "all_modules")]
fn bench_convolution(c: &mut Criterion) {
    use tonband::modules::convolution::ConvolutionNode;

    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("convolution");

    // Create a short impulse response (512 samples ≈ 11ms at 44.1kHz)
    let ir_len = 512;
    let ir: Vec<f32> = (0..ir_len)
        .map(|i| (-3.0 * i as f32 / ir_len as f32).exp() * 0.5)
        .collect();

    for &buf_size in &[BUFFER_SIZE_SMALL, BUFFER_SIZE_MEDIUM, BUFFER_SIZE_LARGE] {
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

        group.bench_function(format!("process_{buf_size}"), |b| {
            let mut pool = AudioBufferPool::new();
            let mut node = ConvolutionNode::new_with_ir(&ir);
            node.mix = 0.5;

            // Warm up
            for _ in 0..10 {
                let mut input = pool.get_audio_buffer(buf_size, 2);
                // Fill with noise-like signal
                for (i, sample) in input.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.5;
                }
                let batch = DataBatch::new(vec![
                    DataValue::Audio(input),
                    DataValue::Control(0.5), // mix
                ]);
                black_box(node.process_buffer(batch, buf_size, &mut pool, &ctx));
            }

            b.iter(|| {
                let mut input = pool.get_audio_buffer(buf_size, 2);
                for (i, sample) in input.as_raw_mut().iter_mut().enumerate() {
                    *sample = ((i as f32 * 0.1).sin()) * 0.5;
                }
                let batch = DataBatch::new(vec![
                    DataValue::Audio(input),
                    DataValue::Control(0.5), // mix
                ]);
                let result = node.process_buffer(batch, buf_size, &mut pool, &ctx);
                black_box(result);
            });
        });
    }
    group.finish();
}

// ── Graph 64-node throughput benchmark ───────────────────────────────────────

/// Benchmark a 64-node graph using `OfflineRenderContext`.
///
/// Spawns 64 oscillator nodes organised as 8 layers × 8 nodes per layer,
/// wires them in a layered topology (each node in layer N feeds a corresponding
/// node in layer N+1), and measures rendering throughput.
fn bench_graph_64_node_throughput(c: &mut Criterion) {
    const NUM_LAYERS: usize = 8;
    const NODES_PER_LAYER: usize = 8;
    const TOTAL_NODES: usize = NUM_LAYERS * NODES_PER_LAYER;

    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("graph_throughput");

    for &duration_blocks in &[10, 50, 100] {
        // Each block is 128 frames internally in OfflineRenderContext.
        let duration_secs = (f64::from(duration_blocks) * 128.0) / 48000.0;

        group.bench_function(format!("64_nodes_{duration_blocks}_blocks"), |b| {
            let mut context = OfflineRenderContext::new(48000.0, 2);
            context.state.parallel_enabled = false;
            let sender = context.command_sender();

            // Spawn 64 oscillator nodes
            let mut nodes = Vec::with_capacity(TOTAL_NODES);
            for _ in 0..TOTAL_NODES {
                let id = NodeId::new();
                sender
                    .send(AudioCommand::SpawnNode(
                        id,
                        Box::new(OscillatorNode::default()),
                    ))
                    .unwrap();
                nodes.push(id);
            }

            // Wire layer N -> layer N+1 (each node feeds its corresponding
            // partner in the next layer).
            let mut wires = Vec::new();
            for layer in 0..(NUM_LAYERS - 1) {
                for i in 0..NODES_PER_LAYER {
                    let src = nodes[layer * NODES_PER_LAYER + i];
                    let dst = nodes[(layer + 1) * NODES_PER_LAYER + i];
                    wires.push(RenderWire {
                        source: src,
                        source_port: 0,
                        target: dst,
                        target_port: 0,
                        feedback: false,
                    });
                }
            }

            // Build execution order: each layer in its own execution step.
            let execution_order: Vec<Vec<ExecutionUnit>> = (0..NUM_LAYERS)
                .map(|layer| {
                    (0..NODES_PER_LAYER)
                        .map(|i| ExecutionUnit::Node(nodes[layer * NODES_PER_LAYER + i]))
                        .collect()
                })
                .collect();

            sender
                .send(AudioCommand::UpdateTopology {
                    wires,
                    execution_order,
                    definitions: vec![],
                    modulations: vec![],
                })
                .unwrap();

            // Set the last node in the final layer as master output.
            sender
                .send(AudioCommand::SetMasterOutput(Some(nodes[TOTAL_NODES - 1])))
                .unwrap();
            sender.send(AudioCommand::ForceRebuild).unwrap();

            // Warm up
            context.render(0.1, |_| {});

            b.iter(|| {
                black_box(context.render(duration_secs, |_| {}));
            });
        });
    }
    group.finish();
}

// ── Buffer pool get/return benchmark ────────────────────────────────────────

/// Benchmark `AudioBufferPool::get_audio_buffer()` + drop cycle at different
/// buffer sizes, measuring the hot-path pool throughput.
fn bench_buffer_pool_ops(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("buffer_pool");

    for &frames in &[64, 256, 1024] {
        group.bench_function(format!("get_return_audio_{frames}"), |b| {
            let mut pool = AudioBufferPool::new();
            // Warm up the pool
            for _ in 0..10 {
                let buf = pool.get_audio_buffer(frames, 2);
                pool.return_audio_buffer(buf);
            }
            b.iter(|| {
                let buf = pool.get_audio_buffer(frames, 2);
                pool.return_audio_buffer(buf);
            });
        });

        group.bench_function(format!("get_return_midi_{frames}"), |b| {
            let mut pool = AudioBufferPool::new();
            // Warm up
            for _ in 0..10 {
                let buf = pool.get_midi_buffer_with_capacity(frames);
                pool.return_midi_buffer(buf);
            }
            b.iter(|| {
                let buf = pool.get_midi_buffer_with_capacity(frames);
                pool.return_midi_buffer(buf);
            });
        });
    }
    group.finish();
}

// ── Full preset (Sampler → Reverb chain) benchmark ──────────────────────────

/// Benchmark full-preset rendering: a Sampler wired through a Reverb, rendered
/// via `OfflineRenderContext`. Pattern matches `tests/hot_path_alloc_test.rs`
/// `test_no_allocs_full_patch`.
fn bench_full_preset(c: &mut Criterion) {
    set_allow_pool_expansion(true);
    let mut group = c.benchmark_group("full_preset");

    group.bench_function("sampler_reverb_chain", |b| {
        let mut context = OfflineRenderContext::new(48000.0, 2);
        context.state.parallel_enabled = false;
        let sender = context.command_sender();

        let sampler_id = NodeId::new();
        let reverb_id = NodeId::new();

        sender
            .send(AudioCommand::SpawnNode(
                sampler_id,
                Box::new(SamplerNode::new(4)),
            ))
            .unwrap();
        sender
            .send(AudioCommand::SpawnNode(
                reverb_id,
                Box::new(ReverbNode::default()),
            ))
            .unwrap();

        // Load a synthetic 1-second sample into the sampler.
        let sample_data: Vec<f32> = (0..48000)
            .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin())
            .collect();
        sender
            .send(AudioCommand::LoadSample {
                node_id: sampler_id,
                note: 60,
                data: Arc::new(sample_data),
                sample_rate: Some(48000.0),
                channels: Some(1),
                base_bpm: None,
                layer: 0,
            })
            .unwrap();

        // Wire Sampler → Reverb
        sender
            .send(AudioCommand::UpdateTopology {
                wires: vec![RenderWire {
                    source: sampler_id,
                    source_port: 0,
                    target: reverb_id,
                    target_port: 0,
                    feedback: false,
                }],
                execution_order: vec![
                    vec![ExecutionUnit::Node(sampler_id)],
                    vec![ExecutionUnit::Node(reverb_id)],
                ],
                definitions: vec![],
                modulations: vec![],
            })
            .unwrap();

        sender
            .send(AudioCommand::SetMasterOutput(Some(reverb_id)))
            .unwrap();
        sender.send(AudioCommand::ForceRebuild).unwrap();

        // Inject a note to trigger the sampler
        sender
            .send(AudioCommand::InjectMidi(
                sampler_id,
                vec![tonband::events::TimedMidiEvent {
                    timing: 0,
                    event: tonband::events::MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 1.0,
                    },
                }],
            ))
            .unwrap();

        // Warm up
        context.render(0.5, |_| {});

        b.iter(|| {
            black_box(context.render(1.0, |_| {}));
        });
    });
    group.finish();
}

#[cfg(feature = "all_modules")]
criterion_group!(
    benches,
    bench_dj_deck,
    bench_poly_synth,
    bench_granular,
    bench_drum_machine,
    bench_compressor,
    bench_limiter,
    bench_reverb,
    bench_delay,
    bench_eq,
    bench_chorus,
    bench_distortion,
    bench_flanger,
    bench_convolution,
    bench_graph_64_node_throughput,
    bench_buffer_pool_ops,
    bench_full_preset,
);

#[cfg(not(feature = "all_modules"))]
criterion_group!(
    benches,
    bench_dj_deck,
    bench_poly_synth,
    bench_granular,
    bench_drum_machine,
    bench_compressor,
    bench_limiter,
    bench_reverb,
    bench_delay,
    bench_eq,
    bench_chorus,
    bench_distortion,
    bench_flanger,
    bench_graph_64_node_throughput,
    bench_buffer_pool_ops,
    bench_full_preset,
);

criterion_main!(benches);
