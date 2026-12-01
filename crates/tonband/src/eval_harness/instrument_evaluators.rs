//! Polyphonic Instrument & Articulation Matrix Evaluation Harness.

use alloc::{format, string::ToString, vec::Vec};

use super::{InstrumentEvalReport, signal_probes::analyze_interleaved_slice};
use crate::{
    buffer_pool::AudioBufferPool,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::PolySynthNode,
};

/// Evaluates any MIDI-driven instrument [`GraphNode`] across velocity dynamics,
/// velocity-to-timbre articulation, 4-voice polyphonic chord headroom, MPE slide/pressure,
/// and `NoteOff` release decay.
#[must_use]
pub fn evaluate_instrument_node(
    node: &mut dyn GraphNode,
    instrument_name: &str,
    sample_rate: f32,
) -> InstrumentEvalReport {
    let mut pool = AudioBufferPool::new();
    let frames = 256usize;
    let channels = 2usize;
    node.activate(sample_rate as f64, frames);

    let mut failures = Vec::new();

    // Helper closure to render a single note at `velocity` over `blocks`
    let mut render_single_note = |velocity: f32, blocks: usize| -> super::SignalMetrics {
        node.reset();
        node.set_parameter("midi_controlled", DataValue::Control(1.0));
        let mut samples = Vec::with_capacity(frames * blocks * channels);
        for b in 0..blocks {
            let ctx = ProcessContext::new(sample_rate, channels, (b * frames) as u64);
            if b == 0 {
                node.handle_midi_event(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity,
                    },
                });
            }
            let batch = DataBatch::default();
            let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
            if let Some(buf) = out.take_audio(0, &mut pool) {
                samples.extend_from_slice(buf.as_raw());
                pool.return_audio_buffer(buf);
            }
            for val in out.drain_all() {
                val.recycle(&mut pool);
            }
        }
        analyze_interleaved_slice(&samples, channels, sample_rate)
    };

    // 1. Velocity Dynamic & Timbral Articulation (vel = 0.20 vs vel = 0.98)
    let low_vel = render_single_note(0.20, 8);
    let high_vel = render_single_note(0.98, 8);
    if !low_vel.is_finite || !high_vel.is_finite {
        failures.push(format!(
            "{instrument_name}: NaN/Inf during single-note velocity probe"
        ));
    }
    let velocity_dynamic_range_db = high_vel.rms_db - low_vel.rms_db;
    if velocity_dynamic_range_db < 1.0 {
        failures.push(format!(
            "{instrument_name}: velocity dynamic range {velocity_dynamic_range_db:.2} dB < 1.0 dB"
        ));
    }

    // 2. 4-Voice Polyphonic Chord Headroom Probe ([60, 64, 67, 71])
    node.reset();
    node.set_parameter("midi_controlled", DataValue::Control(1.0));
    let mut chord_samples = Vec::with_capacity(frames * 8 * channels);
    for b in 0..8 {
        let ctx = ProcessContext::new(sample_rate, channels, (b * frames) as u64);
        if b == 0 {
            for &note in &[60u8, 64, 67, 71] {
                node.handle_midi_event(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 0.85,
                    },
                });
            }
        }
        let batch = DataBatch::default();
        let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(buf) = out.take_audio(0, &mut pool) {
            chord_samples.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
        for val in out.drain_all() {
            val.recycle(&mut pool);
        }
    }
    let chord_metrics = analyze_interleaved_slice(&chord_samples, channels, sample_rate);
    if !chord_metrics.is_finite {
        failures.push(format!(
            "{instrument_name}: NaN/Inf during 4-voice chord playback"
        ));
    }

    // 3. NoteOff Release Decay Probe
    let mut release_samples = Vec::with_capacity(frames * 8 * channels);
    for b in 0..8 {
        let ctx = ProcessContext::new(sample_rate, channels, ((8 + b) * frames) as u64);
        if b == 0 {
            for &note in &[60u8, 64, 67, 71] {
                node.handle_midi_event(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                });
            }
        }
        let batch = DataBatch::default();
        let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(buf) = out.take_audio(0, &mut pool) {
            release_samples.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
        for val in out.drain_all() {
            val.recycle(&mut pool);
        }
    }
    let release_metrics = analyze_interleaved_slice(&release_samples, channels, sample_rate);
    if !release_metrics.is_finite {
        failures.push(format!("{instrument_name}: NaN/Inf during release tail"));
    }

    // 4. MPE Per-Note Expression Probe (Channel 2 NoteOn + CC74 Slide + Pressure)
    let mut mpe_low_samples = Vec::with_capacity(frames * 4 * channels);
    let mut mpe_high_samples = Vec::with_capacity(frames * 4 * channels);
    for (target_vec, cc74_val, pressure_val) in [
        (&mut mpe_low_samples, 0.05f32, 0.1f32),
        (&mut mpe_high_samples, 0.95f32, 0.95f32),
    ] {
        node.reset();
        node.set_parameter("midi_controlled", DataValue::Control(1.0));
        for b in 0..4 {
            let ctx = ProcessContext::new(sample_rate, channels, (b * frames) as u64);
            if b == 0 {
                node.handle_midi_event(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 1,
                        note: 60,
                        velocity: 0.85,
                    },
                });
                node.handle_midi_event(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: 1,
                        controller: 74,
                        value: cc74_val,
                    },
                });
                node.handle_midi_event(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ChannelPressure {
                        channel: 1,
                        pressure: pressure_val,
                    },
                });
            }
            let batch = DataBatch::default();
            let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
            if let Some(buf) = out.take_audio(0, &mut pool) {
                target_vec.extend_from_slice(buf.as_raw());
                pool.return_audio_buffer(buf);
            }
            for val in out.drain_all() {
                val.recycle(&mut pool);
            }
        }
    }
    let mpe_low = analyze_interleaved_slice(&mpe_low_samples, channels, sample_rate);
    let mpe_high = analyze_interleaved_slice(&mpe_high_samples, channels, sample_rate);
    let mpe_slide_centroid_delta_hz = mpe_high.spectral_centroid_hz - mpe_low.spectral_centroid_hz;

    let passed_all_invariants = failures.is_empty();
    InstrumentEvalReport {
        instrument_name: instrument_name.to_string(),
        low_vel_rms_db: low_vel.rms_db,
        high_vel_rms_db: high_vel.rms_db,
        velocity_dynamic_range_db,
        low_vel_centroid_hz: low_vel.spectral_centroid_hz,
        high_vel_centroid_hz: high_vel.spectral_centroid_hz,
        chord_polyphony_rms_db: chord_metrics.rms_db,
        chord_polyphony_peak_db: chord_metrics.peak_db,
        mpe_slide_centroid_delta_hz,
        release_tail_rms_db: release_metrics.rms_db,
        passed_all_invariants,
        failures,
    }
}

/// Summary report for `PolySynthNode` across its full AAA articulation matrix.
#[derive(Debug, Clone)]
pub struct PolySynthArticulationReport {
    /// Spectral centroids (Hz) measured across the 8 per-voice filter topologies (`0..=7`).
    pub filter_topology_centroids_hz: [f32; 8],
    /// Centroid shift (Hz) from `vel = 0.15` to `vel = 0.98` when `vel_to_cutoff = 36.0`.
    pub vel_to_cutoff_centroid_shift_hz: f32,
    /// Centroid shift (Hz) between positive (`+36 st`) and negative (`-36 st`) filter envelope modulation.
    pub bipolar_filter_env_centroid_delta_hz: f32,
    /// Centroid shift (Hz) between C2 (MIDI 36) and C6 (MIDI 84) with `filter_keytrack = 1.0`.
    pub keytrack_centroid_delta_hz: f32,
    /// True if all articulation matrix invariants passed.
    pub passed_all_invariants: bool,
}

/// Evaluates `PolySynthNode` across all 8 filter topologies, velocity-to-cutoff routing,
/// bipolar filter ADSR envelope modulation, and 100% keyboard tracking.
#[must_use]
pub fn evaluate_polysynth_articulation_matrix(sample_rate: f32) -> PolySynthArticulationReport {
    let mut pool = AudioBufferPool::new();
    let frames = 1024usize;
    let ctx = ProcessContext::new(sample_rate, 2, 0);

    let mut render_note = |configure: &dyn Fn(&mut PolySynthNode), note: u8, vel: f32| -> f32 {
        let mut synth = PolySynthNode::new(8);
        synth.activate(sample_rate as f64, frames);
        synth.set_parameter("waveform", DataValue::Control(0.0)); // Saw
        synth.set_parameter("cutoff", DataValue::Control(900.0));
        synth.set_parameter("resonance", DataValue::Control(0.65));
        configure(&mut synth);

        let mut batch = DataBatch::default();
        let mut midi = pool.get_midi_buffer();
        midi.push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: vel,
            },
        });
        batch.push(DataValue::Midi(midi));
        let mut out = synth.process_buffer(batch, frames, &mut pool, &ctx);
        let Some(out_buf) = out.take_audio(0, &mut pool) else {
            return 0.0;
        };
        let m = analyze_interleaved_slice(&out_buf.as_raw()[256..], 2, sample_rate);
        pool.return_audio_buffer(out_buf);
        m.spectral_centroid_hz
    };

    let mut filter_topology_centroids_hz = [0.0f32; 8];
    for (idx, slot) in filter_topology_centroids_hz.iter_mut().enumerate() {
        *slot = render_note(
            &|s| {
                s.set_parameter("filter_type", DataValue::Control(idx as f32));
            },
            48,
            0.9,
        );
    }

    let low_v_c = render_note(
        &|s| {
            s.set_parameter("cutoff", DataValue::Control(500.0));
            s.set_parameter("vel_to_cutoff", DataValue::Control(36.0));
        },
        60,
        0.15,
    );
    let high_v_c = render_note(
        &|s| {
            s.set_parameter("cutoff", DataValue::Control(500.0));
            s.set_parameter("vel_to_cutoff", DataValue::Control(36.0));
        },
        60,
        0.98,
    );
    let vel_to_cutoff_centroid_shift_hz = high_v_c - low_v_c;

    let neg_env_c = render_note(
        &|s| {
            s.set_parameter("cutoff", DataValue::Control(1500.0));
            s.set_parameter("filter_env_amount", DataValue::Control(-36.0));
            s.set_parameter("filter_attack", DataValue::Control(0.001));
            s.set_parameter("filter_decay", DataValue::Control(0.5));
            s.set_parameter("filter_sustain", DataValue::Control(0.8));
        },
        60,
        0.9,
    );
    let pos_env_c = render_note(
        &|s| {
            s.set_parameter("cutoff", DataValue::Control(1500.0));
            s.set_parameter("filter_env_amount", DataValue::Control(36.0));
            s.set_parameter("filter_attack", DataValue::Control(0.001));
            s.set_parameter("filter_decay", DataValue::Control(0.5));
            s.set_parameter("filter_sustain", DataValue::Control(0.8));
        },
        60,
        0.9,
    );
    let bipolar_filter_env_centroid_delta_hz = pos_env_c - neg_env_c;

    let c2_centroid = render_note(
        &|s| {
            s.set_parameter("cutoff", DataValue::Control(800.0));
            s.set_parameter("filter_keytrack", DataValue::Control(1.0));
        },
        36,
        0.9,
    );
    let c6_centroid = render_note(
        &|s| {
            s.set_parameter("cutoff", DataValue::Control(800.0));
            s.set_parameter("filter_keytrack", DataValue::Control(1.0));
        },
        84,
        0.9,
    );
    let keytrack_centroid_delta_hz = c6_centroid - c2_centroid;

    let passed_all_invariants = filter_topology_centroids_hz.iter().all(|c| *c > 50.0)
        && vel_to_cutoff_centroid_shift_hz > 150.0
        && bipolar_filter_env_centroid_delta_hz > 250.0
        && keytrack_centroid_delta_hz > 300.0;

    PolySynthArticulationReport {
        filter_topology_centroids_hz,
        vel_to_cutoff_centroid_shift_hz,
        bipolar_filter_env_centroid_delta_hz,
        keytrack_centroid_delta_hz,
        passed_all_invariants,
    }
}
