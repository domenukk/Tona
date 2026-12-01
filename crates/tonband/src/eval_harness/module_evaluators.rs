//! Automated DSP module evaluators: registry-wide probing, filter topology evaluation,
//! sidechain dynamics verification, modulated FDN reverb analysis, and warp engine evaluation.

use alloc::{format, string::ToString, sync::Arc, vec, vec::Vec};
use core::f32::consts::PI;

use super::{
    ModuleEvalReport,
    signal_probes::{
        analyze_interleaved_slice, generate_bandlimited_saw, generate_quadrature_sine_with_offset,
        generate_sine, generate_sine_with_offset, goertzel_mag_db, measure_max_discontinuity,
        measure_stereo_correlation,
    },
};
use crate::{
    buffer_pool::AudioBufferPool,
    data_model::arranger::WarpMarker,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataType, DataValue, GraphNode, ProcessContext},
    modules::{
        CompressorNode, ModuleRegistry, ReverbNode, ZdfFilterNode,
        compressor::SidechainFilterMode,
        warp::{TransientLoopMode, WarpAlgorithmMode as WarpMode, WarpNode},
        zdf_filter::ZdfFilterType,
    },
};

/// Glitch ceiling for smooth / filtered modules under steady-state excitation.
const STEADY_STATE_DISCONTINUITY_CEILING: f32 = 0.75;
/// Bandlimited 256-harmonic sawtooth reset edge (`~1.15` at C4/48 kHz) ceiling for
/// unfiltered full-bandwidth wavetable oscillators (`morph = 0.35`).
const FULL_BANDWIDTH_WAVETABLE_DISCONTINUITY_CEILING: f32 = 1.35;

/// Evaluates every module registered in [`ModuleRegistry::default()`] and returns their reports.
#[must_use]
pub fn evaluate_all_registered_modules(sample_rate: f32) -> Vec<ModuleEvalReport> {
    let reg = ModuleRegistry::default();
    let mut reports = Vec::new();
    for desc in reg.get_registered_modules() {
        let mut node = (desc.factory)();
        let report = evaluate_module_node(&mut *node, desc.name, desc.category, sample_rate);
        reports.push(report);
    }
    reports
}

/// Evaluates a registered module by its canonical name or alias.
#[must_use]
pub fn evaluate_module_by_name(module_name: &str, sample_rate: f32) -> Option<ModuleEvalReport> {
    let reg = ModuleRegistry::default();
    let canonical = reg.resolve_canonical_name(module_name)?;
    let desc = reg
        .get_registered_modules()
        .iter()
        .find(|d| d.name == canonical)?;
    let mut node = (desc.factory)();
    Some(evaluate_module_node(
        &mut *node,
        desc.name,
        desc.category,
        sample_rate,
    ))
}

/// Evaluates any [`GraphNode`] instance across 3 standardized probes:
/// 1. Excitation probe (impulse + 440 Hz sine wave + MIDI note-on for synths)
/// 2. Continuous parameter automation sweep across all declared `ParameterDefinition`s
/// 3. `reset()` + silence tail hygiene probe
#[must_use]
pub fn evaluate_module_node(
    node: &mut dyn GraphNode,
    module_name: &str,
    category: &str,
    sample_rate: f32,
) -> ModuleEvalReport {
    let mut pool = AudioBufferPool::new();
    let frames = 256usize;
    let channels = 2usize;
    node.activate(sample_rate as f64, frames);
    let def = node.definition();
    let latency_samples = node.latency_samples();

    let mut failures = Vec::new();

    // 1. Excitation Probe (8 blocks = 2048 frames)
    let mut excitation_samples = Vec::with_capacity(frames * 8 * channels);
    for block in 0..8 {
        let ctx = ProcessContext::new(sample_rate, channels, (block * frames) as u64);
        let batch = build_excitation_batch(&def, &mut pool, frames, channels, sample_rate, block);
        let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(buf) = out.take_audio(0, &mut pool) {
            excitation_samples.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
        for val in out.drain_all() {
            val.recycle(&mut pool);
        }
    }
    let excitation_metrics = analyze_interleaved_slice(&excitation_samples, channels, sample_rate);
    if !excitation_metrics.is_finite {
        failures.push(format!(
            "Excitation produced {} NaN/Inf samples",
            excitation_metrics.nan_or_inf_count
        ));
    }
    if excitation_metrics.peak_db > 36.0 {
        failures.push(format!(
            "Excitation peak {:.2} dBFS exceeded +36 dBFS safety ceiling",
            excitation_metrics.peak_db
        ));
    }

    let is_intentional_step_module = matches!(
        module_name,
        "Noise"
            | "Bitcrusher"
            | "CodecLoss"
            | "LofiDeck"
            | "Random"
            | "TuringMachine"
            | "LogicGate"
    );
    if !is_intentional_step_module && excitation_samples.len() > frames * channels * 2 {
        let steady_disc =
            measure_max_discontinuity(&excitation_samples[frames * channels * 2..], channels);
        let disc_ceiling = if module_name == "Wavetable" {
            FULL_BANDWIDTH_WAVETABLE_DISCONTINUITY_CEILING
        } else {
            STEADY_STATE_DISCONTINUITY_CEILING
        };
        if steady_disc > disc_ceiling {
            failures.push(format!(
                "Steady-state max sample-to-sample discontinuity {steady_disc:.4} exceeded {disc_ceiling} glitch ceiling"
            ));
        }
    }

    // 2. Parameter Automation Sweep Probe
    let params = node.parameters();
    let swept_parameter_count = params.len();
    let mut sweep_samples = Vec::with_capacity(frames * 8 * channels);
    for step in 0..8 {
        let t = (step as f32) / 7.0;
        for p in &params {
            let val = p.min + (p.max - p.min) * t;
            node.set_parameter(&p.name, DataValue::Control(val));
        }
        let ctx = ProcessContext::new(sample_rate, channels, ((8 + step) * frames) as u64);
        let batch =
            build_excitation_batch(&def, &mut pool, frames, channels, sample_rate, step + 1);
        let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(buf) = out.take_audio(0, &mut pool) {
            sweep_samples.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
        for val in out.drain_all() {
            val.recycle(&mut pool);
        }
    }
    let param_sweep_metrics = analyze_interleaved_slice(&sweep_samples, channels, sample_rate);
    if !param_sweep_metrics.is_finite {
        failures.push(format!(
            "Parameter sweep produced {} NaN/Inf samples",
            param_sweep_metrics.nan_or_inf_count
        ));
    }

    // Restore default parameters, reset node, and run silence hygiene probe
    for p in &params {
        node.set_parameter(&p.name, DataValue::Control(p.default));
    }
    node.reset();

    let mut silence_samples = Vec::with_capacity(frames * 4 * channels);
    for block in 0..4 {
        let ctx = ProcessContext::new(sample_rate, channels, ((16 + block) * frames) as u64);
        let batch = build_silence_batch(&def, &mut pool, frames, channels);
        let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(buf) = out.take_audio(0, &mut pool) {
            silence_samples.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
        for val in out.drain_all() {
            val.recycle(&mut pool);
        }
    }
    let silence_metrics = analyze_interleaved_slice(&silence_samples, channels, sample_rate);
    if !silence_metrics.is_finite {
        failures.push(format!(
            "Post-reset silence produced {} NaN/Inf samples",
            silence_metrics.nan_or_inf_count
        ));
    }

    let passed_all_invariants = failures.is_empty();
    ModuleEvalReport {
        module_name: module_name.to_string(),
        category: category.to_string(),
        excitation_metrics,
        param_sweep_metrics,
        silence_after_reset_rms_db: silence_metrics.rms_db,
        latency_samples,
        swept_parameter_count,
        passed_all_invariants,
        failures,
    }
}

fn build_excitation_batch(
    def: &crate::graph::NodeDefinition,
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    sample_rate: f32,
    block_idx: usize,
) -> DataBatch {
    let mut batch = DataBatch::default();
    let start_frame = block_idx * frames;
    for (port_idx, port) in def.inputs.iter().enumerate() {
        if port.data_types.contains(&DataType::Midi)
            && (port_idx == 0 || port.name.eq_ignore_ascii_case("midi"))
        {
            if block_idx == 0 {
                let mut events = pool.get_midi_buffer();
                events.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 0.85,
                    },
                });
                batch.push(DataValue::Midi(events));
            } else {
                batch.push(DataValue::Midi(pool.get_midi_buffer()));
            }
        } else if port_idx == 0
            && port.data_types.contains(&DataType::Audio)
            && !port.data_types.contains(&DataType::Control)
        {
            let buf =
                if def.name.contains("Timecode") || port.documentation.contains("control vinyl") {
                    generate_quadrature_sine_with_offset(
                        pool,
                        frames,
                        channels,
                        1000.0,
                        0.4,
                        sample_rate,
                        start_frame,
                    )
                } else {
                    generate_sine_with_offset(
                        pool,
                        frames,
                        channels,
                        440.0,
                        0.4,
                        sample_rate,
                        start_frame,
                    )
                };
            batch.push(DataValue::Audio(buf));
        } else if port_idx == 0
            && port.data_types.contains(&DataType::Control)
            && !port.data_types.contains(&DataType::Audio)
        {
            batch.push(DataValue::Control(if block_idx < 4 { 1.0 } else { 0.0 }));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

fn build_silence_batch(
    def: &crate::graph::NodeDefinition,
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
) -> DataBatch {
    let mut batch = DataBatch::default();
    for (port_idx, port) in def.inputs.iter().enumerate() {
        if port_idx == 0 && port.data_types.contains(&DataType::Audio) {
            batch.push(DataValue::Audio(
                pool.get_audio_buffer_zeroed(frames, channels),
            ));
        } else if port_idx == 0 && port.data_types.contains(&DataType::Midi) {
            batch.push(DataValue::Midi(pool.get_midi_buffer()));
        } else if port_idx == 0 && port.data_types.contains(&DataType::Control) {
            batch.push(DataValue::Control(0.0));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

/// Quantitative transfer-function metrics for a [`ZdfFilterNode`] topology.
#[derive(Debug, Clone, Copy)]
pub struct FilterEvalMetrics {
    /// Gain in dB at `0.25 * cutoff_hz` (low frequency).
    pub low_band_db: f32,
    /// Gain in dB at `1.0 * cutoff_hz` (cutoff frequency).
    pub cutoff_band_db: f32,
    /// Gain in dB at `4.0 * cutoff_hz` (high frequency).
    pub high_band_db: f32,
    /// Spectral centroid in Hz when driven by a 220 Hz sawtooth wave.
    pub saw_centroid_hz: f32,
    /// Reported PDC latency in base-rate samples.
    pub pdc_latency_samples: u32,
    /// True if all output samples are finite.
    pub is_finite: bool,
}

/// Evaluates a [`ZdfFilterType`] topology at `(cutoff_hz, resonance, drive_db, oversample)`.
#[must_use]
pub fn evaluate_filter_topology(
    filter_type: ZdfFilterType,
    cutoff_hz: f32,
    resonance: f32,
    drive_db: f32,
    oversample: usize,
    sample_rate: f32,
) -> FilterEvalMetrics {
    let mut pool = AudioBufferPool::new();
    let frames = 2048usize;
    let ctx = ProcessContext::new(sample_rate, 1, 0);

    let probe_tone = |freq_hz: f32, pool: &mut AudioBufferPool| -> (f32, bool, u32) {
        let mut node = ZdfFilterNode::new(filter_type);
        node.set_parameter("cutoff", DataValue::Control(cutoff_hz));
        node.set_parameter("resonance", DataValue::Control(resonance));
        node.set_parameter("drive", DataValue::Control(drive_db));
        node.set_parameter("oversample", DataValue::Control(oversample as f32));
        let lat = node.latency_samples();

        let in_buf = generate_sine(pool, frames, 1, freq_hz, 0.5, sample_rate);
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf));
        let mut out = node.process_buffer(batch, frames, pool, &ctx);
        let Some(out_buf) = out.take_audio(0, pool) else {
            return (-120.0, false, lat);
        };
        let raw = out_buf.as_raw();
        let finite = raw.iter().all(|x| x.is_finite());
        let steady = &raw[512..];
        let out_db = goertzel_mag_db(steady, freq_hz, sample_rate);
        let in_db = 20.0 * libm::log10f(0.5);
        pool.return_audio_buffer(out_buf);
        (out_db - in_db, finite, lat)
    };

    let (low_band_db, f1, pdc_latency_samples) =
        probe_tone((cutoff_hz * 0.25).max(30.0), &mut pool);
    let (cutoff_band_db, f2, _) = probe_tone(cutoff_hz, &mut pool);
    let (high_band_db, f3, _) = probe_tone((cutoff_hz * 4.0).min(sample_rate * 0.44), &mut pool);

    // Sawtooth harmonic spectrum probe
    let mut saw_node = ZdfFilterNode::new(filter_type);
    saw_node.set_parameter("cutoff", DataValue::Control(cutoff_hz));
    saw_node.set_parameter("resonance", DataValue::Control(resonance));
    saw_node.set_parameter("drive", DataValue::Control(drive_db));
    saw_node.set_parameter("oversample", DataValue::Control(oversample as f32));
    let saw_in = generate_bandlimited_saw(&mut pool, frames, 1, 220.0, 0.5, sample_rate);
    let mut batch = DataBatch::default();
    batch.push(DataValue::Audio(saw_in));
    let mut out = saw_node.process_buffer(batch, frames, &mut pool, &ctx);
    let (saw_centroid_hz, saw_finite) = if let Some(out_buf) = out.take_audio(0, &mut pool) {
        let metrics = analyze_interleaved_slice(&out_buf.as_raw()[512..], 1, sample_rate);
        pool.return_audio_buffer(out_buf);
        (metrics.spectral_centroid_hz, metrics.is_finite)
    } else {
        (0.0, false)
    };

    FilterEvalMetrics {
        low_band_db,
        cutoff_band_db,
        high_band_db,
        saw_centroid_hz,
        pdc_latency_samples,
        is_finite: f1 && f2 && f3 && saw_finite,
    }
}

/// Quantitative evaluation metrics for [`CompressorNode`].
#[derive(Debug, Clone, Copy)]
pub struct DynamicsEvalMetrics {
    /// Gain reduction (in dB) when sidechain key is a 50 Hz sub-bass tone with `sc_hpf_hz = 180 Hz`.
    pub sub_key_gain_reduction_db: f32,
    /// Gain reduction (in dB) when sidechain key is a 1000 Hz tone with `sc_hpf_hz = 180 Hz`.
    pub high_key_gain_reduction_db: f32,
    /// Sidechain HPF discrimination delta (`high_key_gr_db - sub_key_gr_db`).
    pub sc_hpf_discrimination_db: f32,
    /// True if all output samples are finite.
    pub is_finite: bool,
}

/// Evaluates [`CompressorNode`] sidechain SVF filtering and gain reduction ballistics.
#[must_use]
pub fn evaluate_compressor_response(sample_rate: f32) -> DynamicsEvalMetrics {
    let mut pool = AudioBufferPool::new();
    let frames = 2048usize;
    let ctx = ProcessContext::new(sample_rate, 2, 0);

    let measure_gr_with_key_freq = |key_freq_hz: f32, pool: &mut AudioBufferPool| -> (f32, bool) {
        let mut comp = CompressorNode::default();
        comp.activate(sample_rate as f64, frames);
        comp.set_parameter("thresh", DataValue::Control(-24.0));
        comp.set_parameter("ratio", DataValue::Control(8.0));
        comp.set_parameter("attack", DataValue::Control(1.0));
        comp.set_parameter("release", DataValue::Control(100.0));
        comp.set_parameter("sc_hpf_hz", DataValue::Control(200.0));
        comp.sc_filter_mode = SidechainFilterMode::HighPass;

        let main_in = generate_sine(pool, frames, 2, 1000.0, 0.25, sample_rate);
        let sc_in = generate_sine(pool, frames, 2, key_freq_hz, 0.85, sample_rate);
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(main_in));
        batch.push(DataValue::Audio(sc_in));
        batch.push(DataValue::Control(-24.0)); // thresh
        batch.push(DataValue::Control(8.0)); // ratio
        batch.push(DataValue::Control(1.0)); // attack
        batch.push(DataValue::Control(100.0)); // release
        batch.push(DataValue::Control(0.0)); // makeup
        batch.push(DataValue::Control(0.0)); // knee
        batch.push(DataValue::Control(0.0)); // auto_makeup
        batch.push(DataValue::Control(0.0)); // detection_mode
        batch.push(DataValue::Control(10.0)); // rms_window_ms
        batch.push(DataValue::Control(0.0)); // lookahead
        batch.push(DataValue::Control(200.0)); // sidechain_hpf
        batch.push(DataValue::Control(200.0)); // sc_hpf_hz

        let mut out = comp.process_buffer(batch, frames, pool, &ctx);
        let Some(out_buf) = out.take_audio(0, pool) else {
            return (0.0, false);
        };
        let m = analyze_interleaved_slice(&out_buf.as_raw()[1024..], 2, sample_rate);
        let ref_rms_db = 20.0 * libm::log10f(0.25 / core::f32::consts::SQRT_2);
        let gr_db = (ref_rms_db - m.rms_db).max(0.0);
        pool.return_audio_buffer(out_buf);
        (gr_db, m.is_finite)
    };

    let (sub_gr, f1) = measure_gr_with_key_freq(45.0, &mut pool);
    let (high_gr, f2) = measure_gr_with_key_freq(1200.0, &mut pool);

    DynamicsEvalMetrics {
        sub_key_gain_reduction_db: sub_gr,
        high_key_gain_reduction_db: high_gr,
        sc_hpf_discrimination_db: high_gr - sub_gr,
        is_finite: f1 && f2,
    }
}

/// Quantitative evaluation metrics for [`ReverbNode`].
#[derive(Debug, Clone, Copy)]
pub struct ReverbEvalMetrics {
    /// Tail RMS level in dBFS (`100..400 ms` after impulse).
    pub tail_rms_db: f32,
    /// Stereo correlation of the reverberant tail (`< 0.9` indicates true stereo decorrelation).
    pub stereo_correlation: f32,
    /// High-to-low spectral energy delta (dB) between `high_damping_hz = 1200 Hz` and `12000 Hz`.
    pub damping_brightness_delta_db: f32,
    /// True if all output samples are finite.
    pub is_finite: bool,
}

/// Evaluates [`ReverbNode`] modulated FDN tail diffusion, stereo decorrelation, and HF crossover damping.
#[must_use]
pub fn evaluate_reverb_response(sample_rate: f32) -> ReverbEvalMetrics {
    let mut pool = AudioBufferPool::new();
    let frames = 4096usize;
    let ctx = ProcessContext::new(sample_rate, 2, 0);

    let run_with_damping_hz = |damp_hz: f32, pool: &mut AudioBufferPool| -> (Vec<f32>, f32) {
        let mut rev = ReverbNode::default();
        rev.activate(sample_rate as f64, frames);
        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let _ok0 = in_buf.set(0, 0, 1.0);
        let _ok1 = in_buf.set(0, 1, 1.0);
        for i in 1..128 {
            let t = (i as f32) / sample_rate;
            let burst = 0.25
                * (libm::sinf(2.0 * PI * 400.0 * t)
                    + libm::sinf(2.0 * PI * 2400.0 * t)
                    + libm::sinf(2.0 * PI * 6400.0 * t)
                    + libm::sinf(2.0 * PI * 10000.0 * t));
            let _ok_l = in_buf.set(i, 0, burst);
            let _ok_r = in_buf.set(i, 1, burst);
        }
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(in_buf)); // 0: in
        batch.push(DataValue::Control(1.0)); // 1: mix
        batch.push(DataValue::Control(0.90)); // 2: decay
        batch.push(DataValue::Control(0.05)); // 3: damping
        batch.push(DataValue::Control(0.0)); // 4: pre_delay
        batch.push(DataValue::Control(1.0)); // 5: width
        batch.push(DataValue::Control(0.0)); // 6: mode (FDN)
        batch.push(DataValue::Control(0.5)); // 7: tension
        batch.push(DataValue::Control(0.0)); // 8: shimmer
        batch.push(DataValue::Control(1.0)); // 9: send_level
        batch.push(DataValue::Control(0.8)); // 10: mod_rate
        batch.push(DataValue::Control(4.0)); // 11: mod_depth
        batch.push(DataValue::Control(1.0)); // 12: low_rt60_mult
        batch.push(DataValue::Control(damp_hz)); // 13: high_damping_hz

        let mut out = rev.process_buffer(batch, frames, pool, &ctx);
        let Some(out_buf) = out.take_audio(0, pool) else {
            return (vec![0.0; frames * 2], 0.0);
        };
        let raw = out_buf.as_raw().to_vec();
        pool.return_audio_buffer(out_buf);

        let mono_tail: Vec<f32> = raw[1024 * 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f32::midpoint(c[0], c[1]))
            .collect();
        let hf_db = goertzel_mag_db(&mono_tail, 6400.0, sample_rate);
        let lf_db = goertzel_mag_db(&mono_tail, 400.0, sample_rate);
        (raw, hf_db - lf_db)
    };

    let (dark_raw, dark_brightness_db) = run_with_damping_hz(650.0, &mut pool);
    let (_bright_raw, bright_brightness_db) = run_with_damping_hz(16_000.0, &mut pool);

    let tail_slice = &dark_raw[512 * 2..];
    let tail_metrics = analyze_interleaved_slice(tail_slice, 2, sample_rate);
    let corr = measure_stereo_correlation(tail_slice, 2);

    ReverbEvalMetrics {
        tail_rms_db: tail_metrics.rms_db,
        stereo_correlation: corr,
        damping_brightness_delta_db: bright_brightness_db - dark_brightness_db,
        is_finite: tail_metrics.is_finite,
    }
}

/// Quantitative evaluation metrics for [`WarpNode`].
#[derive(Debug, Clone, Copy)]
pub struct WarpEvalMetrics {
    /// Output RMS level in dBFS.
    pub rms_db: f32,
    /// Measured fundamental frequency peak (in dBFS) at the target pitch-shifted frequency.
    pub target_pitch_mag_db: f32,
    /// Maximum sample-to-sample discontinuity across grain/warp boundaries.
    pub max_discontinuity: f32,
    /// True if all output samples are finite.
    pub is_finite: bool,
}

/// Evaluates [`WarpNode`] for a given [`WarpMode`], `stretch_ratio`, and `pitch_semitones`.
#[must_use]
pub fn evaluate_warp_mode(
    mode: WarpMode,
    stretch_ratio: f32,
    pitch_semitones: f32,
    sample_rate: f32,
) -> WarpEvalMetrics {
    let mut pool = AudioBufferPool::new();
    let frames = 2048usize;

    let base_freq = 220.0f32;
    let src_frames = (sample_rate as usize).max(16384);
    let mut sample_data = vec![0.0f32; src_frames * 2];
    for i in 0..src_frames {
        let s = libm::sinf(2.0 * PI * base_freq * (i as f32) / sample_rate) * 0.6;
        sample_data[i * 2] = s;
        sample_data[i * 2 + 1] = s;
    }

    let mut node = WarpNode::default();
    node.sample_data = Some(Arc::new(sample_data));
    node.channels = 2;
    node.sample_rate = sample_rate;
    node.source_bpm = 120.0;
    node.target_bpm = 120.0;
    node.warp_markers.push(WarpMarker {
        beat_offset: 0.0,
        sample_offset: 0,
    });
    node.warp_markers.push(WarpMarker {
        beat_offset: f64::from(2.0 * stretch_ratio.max(0.25)),
        sample_offset: src_frames as u64,
    });
    node.warp_mode = mode as u8 as f32;
    node.transient_loop_mode = TransientLoopMode::PingPong as u8 as f32;
    node.pitch = pitch_semitones;
    node.grain_size = 45.0;

    let beats_per_block = (frames as f32) * 120.0 / (60.0 * sample_rate);
    let mut steady_raw = Vec::with_capacity(frames * 2 * 2);
    for b in 0..3 {
        let ctx = ProcessContext::new(sample_rate, 2, (b * frames) as u64);
        let mut pos_buf = pool.get_audio_buffer_zeroed(frames, 1);
        let start_beat = (b as f32) * beats_per_block;
        for f in 0..frames {
            let beat = start_beat + (f as f32) / (frames as f32) * beats_per_block;
            let _ok = pos_buf.set(f, 0, beat);
        }

        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(pos_buf));
        batch.push(DataValue::Control(pitch_semitones));
        batch.push(DataValue::Control(mode as u8 as f32));
        batch.push(DataValue::Control(45.0));
        batch.push(DataValue::Control(2.0));

        let mut out = node.process_buffer(batch, frames, &mut pool, &ctx);
        if let Some(out_buf) = out.take_audio(0, &mut pool) {
            if b >= 1 {
                steady_raw.extend_from_slice(out_buf.as_raw());
            }
            pool.return_audio_buffer(out_buf);
        }
    }

    let metrics = analyze_interleaved_slice(&steady_raw, 2, sample_rate);
    let max_disc = measure_max_discontinuity(&steady_raw, 2);

    let mono: Vec<f32> = steady_raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| f32::midpoint(c[0], c[1]))
        .collect();
    let expected_freq = base_freq * libm::powf(2.0, pitch_semitones / 12.0);
    let target_pitch_mag_db = goertzel_mag_db(&mono, expected_freq, sample_rate);

    WarpEvalMetrics {
        rms_db: metrics.rms_db,
        target_pitch_mag_db,
        max_discontinuity: max_disc,
        is_finite: metrics.is_finite,
    }
}
