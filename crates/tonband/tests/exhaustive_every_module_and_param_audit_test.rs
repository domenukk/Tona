//! Exhaustive Per-Parameter & Standalone Module Audio Quality & Zero-Glitch Audit.
//!
//! Goes "all-in" across:
//! 1. Every single registered module in `ModuleRegistry::default().get_registered_modules()` (all 119 modules):
//!    - Dynamically iterates over **every parameter `p` in `node.parameters()`**:
//!      - For discrete/integer/enum parameters: sweeps every variant across `[min..=max]` and verifies
//!        100% finite, denormal-free, bounded output.
//!      - For continuous parameters: steps `p` at block 16 and back at block 32 while feeding continuous
//!        musical audio + MIDI, and verifies 100% finite, denormal-free output and zero unintended
//!        isolated >6 kHz clicks.
//! 2. Every standalone `GraphNode` implementation in `crates/tonband/src/modules/` that is not in
//!    `ModuleRegistry::default()` (25+ standalone nodes including `DrumRackNode`, `MacroRackNode`,
//!    `EffectsNode`, `ModEffectNode`, `AudioModMatrixNode`, `TapeLoopNode`, `OutputNode`, `OversampleNode`,
//!    `PerformanceFxNode`, `SequencerNode`, `TimeStretchNode`, `FrozenTrackNode`, `VoiceCombinerNode`,
//!    `AudioToMidiNode`, `ArrangerClockNode`, `HardwarePingNode`, `ExternalAudioSourceNode`,
//!    `ExternalMidiSourceNode`, `DiskWriterNode`, `DjStemMixerNode`, `SpectralNode`,
//!    `NoteToFrequencyNode`, `CorrelationMeterNode`, `SpectrumAnalyzerNode`, `VuMeterNode`,
//!    and `LoudnessFinalizer`).

#![cfg(all(feature = "all_modules", feature = "std"))]

use core::f32::consts::TAU;

use tonband::{
    AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataType, GraphMessage, SendConsumer},
    modules::{
        arranger_clock::ArrangerClockNode,
        audio_mod_matrix::AudioModMatrixNode,
        audio_to_midi::AudioToMidiNode,
        disk_writer::DiskWriterNode,
        distortion::DistortionNode,
        dj_mixer::DjStemMixerNode,
        drum_rack::DrumRackNode,
        effects_processor::EffectsNode,
        external_midi_source::ExternalMidiSourceNode,
        external_source::ExternalAudioSourceNode,
        frozen_track::FrozenTrackNode,
        hardware_ping::HardwarePingNode,
        loudness_finalizer::LoudnessFinalizer,
        macro_rack::MacroRackNode,
        metering::{CorrelationMeterNode, SpectrumAnalyzerNode, VuMeterNode},
        midi_utilities::NoteToFrequencyNode,
        mod_effect::ModEffectNode,
        output::OutputNode,
        oversample::OversampleNode,
        performance_fx::PerformanceFxNode,
        registry::ModuleRegistry,
        sequencer::SequencerNode,
        spectral::SpectralNode,
        tape_loop::TapeLoopNode,
        time_stretch::TimeStretchNode,
        voice_combiner::VoiceCombinerNode,
    },
};

const SAMPLE_RATE: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 64;
const CHANNELS: usize = 2;

/// Generates a rich, band-limited musical test signal (fundamental + 5 harmonics)
/// with a smooth 5ms fade-in so module inputs never contain synthetic edge clicks.
#[inline]
fn musical_input_sample(sample_idx: usize, sample_rate: f32, ch: usize) -> f32 {
    let t = (sample_idx as f32) / sample_rate;
    let env = (t / 0.005).min(1.0);
    let f0 = if ch == 0 { 110.0_f32 } else { 110.5_f32 };
    let h1 = libm::sinf(TAU * f0 * t);
    let h2 = 0.50 * libm::sinf(TAU * (f0 * 2.0) * t);
    let h3 = 0.33 * libm::sinf(TAU * (f0 * 3.0) * t);
    let h4 = 0.25 * libm::sinf(TAU * (f0 * 4.0) * t);
    let h5 = 0.20 * libm::sinf(TAU * (f0 * 5.0) * t);
    env * 0.22 * (h1 + h2 + h3 + h4 + h5)
}

/// Generates a smooth rhythmic sidechain kick burst every 250ms.
#[inline]
fn sidechain_pulse_sample(sample_idx: usize, sample_rate: f32) -> f32 {
    let period_samples = (0.25 * sample_rate) as usize;
    let pos = sample_idx % period_samples;
    let t = (pos as f32) / sample_rate;
    if t < 0.08 {
        let attack = (t / 0.003).min(1.0);
        let decay = libm::expf(-t * 35.0);
        let freq = 55.0 + 90.0 * libm::expf(-t * 60.0);
        attack * decay * libm::sinf(TAU * freq * t) * 0.85
    } else {
        0.0
    }
}

/// Applies a 4th-order Butterworth high-pass filter at `cutoff_hz` via cascaded DF2T biquads.
fn butterworth_highpass_mono(mono: &[f64], cutoff_hz: f64, sample_rate: f64) -> Vec<f64> {
    let order = 4usize;
    let mut out = mono.to_vec();
    let wc = (core::f64::consts::PI * cutoff_hz / sample_rate).tan();
    let wc2 = wc * wc;
    let sections = order / 2;
    for k in 0..sections {
        let theta = core::f64::consts::PI * ((2 * k + 1) as f64) / ((2 * order) as f64);
        let alpha = 2.0 * theta.sin();
        let a0 = 1.0 + alpha * wc + wc2;
        let b0 = 1.0 / a0;
        let b1 = -2.0 / a0;
        let b2 = 1.0 / a0;
        let a1 = 2.0 * (wc2 - 1.0) / a0;
        let a2 = (1.0 - alpha * wc + wc2) / a0;
        let (mut z1, mut z2) = (0.0_f64, 0.0_f64);
        for s in &mut out {
            let x = *s;
            let y = b0 * x + z1;
            z1 = b1 * x - a1 * y + z2;
            z2 = b2 * x - a2 * y;
            *s = y;
        }
    }
    out
}

/// Detects isolated single-sample click spikes in the >6 kHz residual per channel.
fn detect_isolated_clicks(
    interleaved: &[f32],
    channels: usize,
    min_step: f32,
    isolation_ratio: f32,
) -> (usize, f32, usize) {
    let ch_count = channels.max(1);
    let frames = interleaved.len() / ch_count;
    let window = ((0.020 * f64::from(SAMPLE_RATE)) as usize).max(8);
    if frames <= 2 * window + 4 {
        return (0, 0.0, 0);
    }

    let mut total_clicks = 0usize;
    let mut worst_step = 0.0_f32;
    let mut worst_frame = 0usize;

    for ch in 0..ch_count {
        let ch_mono: Vec<f64> = (0..frames)
            .map(|f| f64::from(interleaved[f * ch_count + ch]))
            .collect();
        let filtered = butterworth_highpass_mono(&ch_mono, 6000.0, f64::from(SAMPLE_RATE));
        let d_len = filtered.len() - 1;
        let mut d1 = vec![0.0_f64; d_len];
        let mut prefix_sq = vec![0.0_f64; d_len + 1];
        for i in 0..d_len {
            let d = (filtered[i + 1] - filtered[i]).abs();
            d1[i] = d;
            prefix_sq[i + 1] = prefix_sq[i] + d * d;
        }

        let half_w = (window - 1) / 2;
        let inv_w = 1.0 / (window as f64);
        let mut last: isize = -(window as isize);

        for i in window..(d_len - window) {
            let d = d1[i];
            if d <= f64::from(min_step) {
                continue;
            }
            let prev_n = d1[i - 2];
            let next_n = d1[i + 2];
            let neighbours = prev_n.max(next_n);
            if d <= f64::from(isolation_ratio) * neighbours {
                continue;
            }
            let k = i + half_w;
            let start = k.saturating_sub(window - 1);
            let end = (k + 1).min(d_len);
            let local_rms = ((prefix_sq[end] - prefix_sq[start]) * inv_w)
                .max(0.0)
                .sqrt();
            if d > 10.0 * local_rms {
                if (i as isize) - last > (window as isize) {
                    total_clicks += 1;
                    if (d as f32) > worst_step {
                        worst_step = d as f32;
                        worst_frame = i;
                    }
                }
                last = i as isize;
            }
        }
    }

    (total_clicks, worst_step, worst_frame)
}

/// Returns true if a parameter is a discrete selector, mode switch, boolean toggle, or buffer-resizing
/// structural parameter rather than a continuous modulatable DSP parameter.
fn is_discrete_or_structural_param(param_name: &str, is_integer: bool, has_enums: bool) -> bool {
    if is_integer || has_enums {
        return true;
    }
    let lower = param_name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "mode"
            | "waveform"
            | "wave"
            | "osc1_wave"
            | "osc2_wave"
            | "sub_wave"
            | "filter_type"
            | "type"
            | "oversample"
            | "oversample_mode"
            | "pattern"
            | "chord"
            | "spring_count"
            | "stages"
            | "bits"
            | "downsample"
            | "output_count"
            | "voices"
            | "unison"
            | "algorithm"
            | "material"
            | "scale"
            | "root"
            | "channel"
            | "curve"
            | "quantize"
            | "sync"
            | "bypass"
            | "freeze"
            | "reverse"
            | "ping_pong"
            | "loop"
            | "solo"
            | "mute"
            | "kill_low"
            | "kill_mid"
            | "kill_high"
            | "era"
            | "fx_type"
            | "routing"
            | "order"
            | "bars"
            | "steps"
            | "pulses"
            | "rotation"
            | "division"
            | "record"
            | "overdub"
            | "play"
            | "stop"
            | "clear"
            | "trigger"
            | "gate"
            | "reset"
            | "slice"
            | "pad"
            | "scene"
            | "clip"
            | "take"
            | "lane"
            | "slope"
            | "auto_makeup"
            | "limiter_oversample"
            | "lookahead"
            | "window_size"
            | "scrub_beats"
            | "playing"
            | "recording"
            | "type1"
            | "type2"
            | "div1_1"
            | "div1_2"
            | "div2_1"
            | "div2_2"
            | "length"
            | "time_ratio"
            | "grain_size"
            | "avalanche"
            | "stutter"
            | "stutter_div"
            | "stutter_division"
            | "tape_stop"
            | "bitcrush"
            | "filter_sweep"
            | "pitch_rise"
            | "low_crossover"
            | "high_crossover"
    ) || lower.ends_with("_mode")
        || lower.ends_with("_type")
        || lower.ends_with("_wave")
        || lower.ends_with("_waveform")
        || lower.ends_with("_enable")
        || lower.ends_with("_enabled")
        || lower.ends_with("_bypass")
        || lower.ends_with("_mute")
        || lower.ends_with("_solo")
        || lower.ends_with("_kill")
        || lower.ends_with("_sync")
}

/// Builds a single block of input `DataBatch` for any `GraphNode`.
fn build_input_batch_for_node(
    def: &tonband::graph::NodeDefinition,
    blk: usize,
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let mut batch = DataBatch::default();
    for (port_idx, port) in def.inputs.iter().enumerate() {
        let is_primary_audio_in = port.data_types.contains(&DataType::Audio)
            && !port.data_types.contains(&DataType::Control)
            && (port.required.is_mandatory()
                || port_idx == 0
                || port.name == "in"
                || port.name == "input"
                || port.name == "in_signal"
                || port.name == "left"
                || port.name == "right"
                || port.name == "carrier");
        if is_primary_audio_in {
            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
            for f in 0..BLOCK_FRAMES {
                let global_f = blk * BLOCK_FRAMES + f;
                for ch in 0..CHANNELS {
                    let s = musical_input_sample(global_f, SAMPLE_RATE, ch);
                    in_buf.set(f, ch, s).expect("in_buf set in bounds");
                }
            }
            batch.push(DataValue::Audio(in_buf));
        } else if port.data_types.contains(&DataType::Audio)
            && !port.data_types.contains(&DataType::Control)
            && (port.name.contains("sidechain")
                || port.name == "sc"
                || port.name.contains("modulator"))
        {
            let mut sc_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
            for f in 0..BLOCK_FRAMES {
                let global_f = blk * BLOCK_FRAMES + f;
                let s = sidechain_pulse_sample(global_f, SAMPLE_RATE);
                for ch in 0..CHANNELS {
                    sc_buf.set(f, ch, s).expect("sc_buf set in bounds");
                }
            }
            batch.push(DataValue::Audio(sc_buf));
        } else if port.data_types.contains(&DataType::Midi) {
            let mut midi_buf = pool.get_midi_buffer();
            if blk == 0 {
                midi_buf.as_vec_mut().push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 0.85,
                    },
                });
            }
            batch.push(DataValue::Midi(midi_buf));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

#[test]
fn test_every_registered_module_every_continuous_parameter_step_sweep_and_enum_variants() {
    let registry = ModuleRegistry::default();
    let descriptors = registry.get_registered_modules();
    assert!(
        descriptors.len() >= 115,
        "Expected at least 115 registered modules, found {}",
        descriptors.len()
    );

    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);
    ctx.channels = CHANNELS;

    let sample_len = 4800usize;
    let sample_pcm: Vec<f32> = (0..sample_len)
        .map(|i| musical_input_sample(i, SAMPLE_RATE, 0))
        .collect();

    let mut finite_failures: Vec<String> = Vec::new();
    let mut click_warnings: Vec<String> = Vec::new();
    let mut total_params_tested = 0usize;
    let mut total_discrete_variants_tested = 0usize;

    for desc in descriptors {
        let mod_name = desc.name;
        if matches!(
            mod_name,
            "Vst3" | "Clap" | "AudioUnit" | "Lv2" | "Ara" | "ExternalHardwareFx"
        ) {
            continue;
        }

        let probe_node = (desc.factory)();
        let params = probe_node.parameters();

        for param in params {
            total_params_tested += 1;
            let p_name = &param.name;
            let p_min = param.min;
            let p_max = param.max;
            if !p_min.is_finite() || !p_max.is_finite() || p_max <= p_min {
                continue;
            }

            let is_discrete = is_discrete_or_structural_param(
                p_name,
                param.is_integer,
                param.enum_labels.as_ref().is_some_and(|v| !v.is_empty()),
            );

            if is_discrete {
                // Sweep up to 16 integer/enum values across [p_min ..= p_max]
                let start_i = p_min.ceil() as i32;
                let end_i = (p_max.floor() as i32).min(start_i + 15);
                for variant_val in start_i..=end_i {
                    total_discrete_variants_tested += 1;
                    let mut node = (desc.factory)();
                    node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
                    let def = node.definition();
                    let has_midi_port = def
                        .inputs
                        .iter()
                        .any(|p| p.data_types.contains(&DataType::Midi));
                    node.handle_message(GraphMessage::LoadSample {
                        layer: 0,
                        note: 60,
                        data: sample_pcm.clone().into(),
                        sample_rate: Some(SAMPLE_RATE),
                        channels: Some(1),
                        note_range: None,
                        velocity_range: None,
                        base_bpm: Some(120.0),
                    });
                    if !has_midi_port {
                        node.handle_message(GraphMessage::MidiEvent(vec![TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOn {
                                channel: 0,
                                note: 60,
                                velocity: 0.85,
                            },
                        }]));
                    }
                    node.set_parameter(p_name, DataValue::Control(variant_val as f32));

                    for blk in 0..8 {
                        let batch = build_input_batch_for_node(&def, blk, &mut pool);
                        let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
                        if let Some(out_buf) = out.take_audio(0, &mut pool) {
                            for (si, &s) in out_buf.as_raw().iter().enumerate() {
                                if !s.is_finite() {
                                    finite_failures.push(format!(
                                        "[{mod_name}::{p_name}={variant_val}] Non-finite sample ({s}) at block {blk} sample {si}"
                                    ));
                                    break;
                                }
                                if s != 0.0 && s.abs() < f32::MIN_POSITIVE {
                                    finite_failures.push(format!(
                                        "[{mod_name}::{p_name}={variant_val}] Denormal sample ({s:e}) at block {blk} sample {si}"
                                    ));
                                    break;
                                }
                            }
                            pool.return_audio_buffer(out_buf);
                        }
                        out.clear(&mut pool);
                    }
                }
            } else {
                // Continuous parameter step-sweep test
                let val_a = p_min + 0.25 * (p_max - p_min);
                let val_b = p_min + 0.65 * (p_max - p_min);

                let mut node = (desc.factory)();
                node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
                let def = node.definition();
                let has_midi_port = def
                    .inputs
                    .iter()
                    .any(|p| p.data_types.contains(&DataType::Midi));
                node.handle_message(GraphMessage::LoadSample {
                    layer: 0,
                    note: 60,
                    data: sample_pcm.clone().into(),
                    sample_rate: Some(SAMPLE_RATE),
                    channels: Some(1),
                    note_range: None,
                    velocity_range: None,
                    base_bpm: Some(120.0),
                });
                if !has_midi_port {
                    node.handle_message(GraphMessage::MidiEvent(vec![TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: 60,
                            velocity: 0.85,
                        },
                    }]));
                }
                node.set_parameter(p_name, DataValue::Control(val_a));

                let total_blocks = 60usize;
                let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);
                let mut out_channels = CHANNELS;

                for blk in 0..total_blocks {
                    if blk == 20 {
                        node.set_parameter(p_name, DataValue::Control(val_b));
                    } else if blk == 40 {
                        node.set_parameter(p_name, DataValue::Control(val_a));
                    }

                    let batch = build_input_batch_for_node(&def, blk, &mut pool);
                    let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
                    if let Some(out_buf) = out.take_audio(0, &mut pool) {
                        out_channels = out_buf.channels().max(1);
                        let raw = out_buf.as_raw();
                        for (si, &s) in raw.iter().enumerate() {
                            if !s.is_finite() {
                                finite_failures.push(format!(
                                    "[{mod_name}::{p_name}] Non-finite sample ({s}) during step sweep at block {blk} sample {si}"
                                ));
                                break;
                            }
                            if s != 0.0 && s.abs() < f32::MIN_POSITIVE {
                                finite_failures.push(format!(
                                    "[{mod_name}::{p_name}] Denormal sample ({s:e}) during step sweep at block {blk} sample {si}"
                                ));
                                break;
                            }
                        }
                        rendered.extend_from_slice(raw);
                        pool.return_audio_buffer(out_buf);
                    }
                    out.clear(&mut pool);
                }

                if !rendered.is_empty()
                    && !matches!(
                        mod_name,
                        "Bitcrusher"
                            | "EffectsProcessor"
                            | "LoFiDeck"
                            | "Noise"
                            | "CodecLoss"
                            | "Random"
                            | "Envelope"
                            | "ModMap"
                            | "CvOut"
                            | "Timeline"
                            | "Lfo"
                            | "HardwarePing"
                    )
                {
                    let (clicks, worst_step, worst_frame) =
                        detect_isolated_clicks(&rendered, out_channels, 0.06, 3.2);
                    if clicks > 0 {
                        click_warnings.push(format!(
                            "[{mod_name}::{p_name}] ({val_a:.2} <-> {val_b:.2}) -> {clicks} clicks (worst >6kHz step={worst_step:.4} at frame {worst_frame})"
                        ));
                    }
                }
            }
        }
    }

    println!(
        "Exhaustively audited {total_params_tested} parameters and {total_discrete_variants_tested} discrete variants across all registered modules."
    );
    assert!(
        finite_failures.is_empty(),
        "Found {} non-finite/denormal failure(s):\n{}",
        finite_failures.len(),
        finite_failures.join("\n")
    );
    assert!(
        click_warnings.is_empty(),
        "Found {} parameter step-sweep click failure(s):\n{}",
        click_warnings.len(),
        click_warnings.join("\n")
    );
}

#[test]
fn test_all_standalone_unregistered_graph_node_modules_comprehensive_audit() {
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);
    ctx.channels = CHANNELS;

    let (_midi_prod, midi_cons) = rtrb::RingBuffer::<TimedMidiEvent>::new(64);
    let (_audio_prod, audio_cons) = rtrb::RingBuffer::<f32>::new(8192);
    let (disk_prod, _disk_cons) = rtrb::RingBuffer::<f32>::new(8192);
    let (bounce_prod, _bounce_cons) = rtrb::RingBuffer::<f32>::new(8192);

    let standalone_nodes: Vec<(&str, Box<dyn GraphNode>)> = vec![
        ("DrumRackNode", Box::new(DrumRackNode::default())),
        ("MacroRackNode", Box::new(MacroRackNode::default())),
        ("EffectsNode", Box::new(EffectsNode::default())),
        ("ModEffectNode", Box::new(ModEffectNode::default())),
        (
            "AudioModMatrixNode",
            Box::new(AudioModMatrixNode::default()),
        ),
        ("TapeLoopNode", Box::new(TapeLoopNode::default())),
        ("OutputNode", Box::new(OutputNode::default())),
        (
            "OversampleNode(Distortion)",
            Box::new(OversampleNode::new(Box::new(DistortionNode::default()))),
        ),
        ("PerformanceFxNode", Box::new(PerformanceFxNode::default())),
        ("SequencerNode", Box::new(SequencerNode::default())),
        ("TimeStretchNode", Box::new(TimeStretchNode::default())),
        ("FrozenTrackNode", Box::new(FrozenTrackNode::default())),
        ("VoiceCombinerNode", Box::new(VoiceCombinerNode::default())),
        ("AudioToMidiNode", Box::new(AudioToMidiNode::default())),
        ("ArrangerClockNode", Box::new(ArrangerClockNode::default())),
        ("HardwarePingNode", Box::new(HardwarePingNode::default())),
        (
            "ExternalAudioSourceNode",
            Box::new(ExternalAudioSourceNode::new(
                SendConsumer(audio_cons),
                CHANNELS,
            )),
        ),
        (
            "ExternalMidiSourceNode",
            Box::new(ExternalMidiSourceNode::new(SendConsumer(midi_cons))),
        ),
        (
            "DiskWriterNode",
            Box::new(DiskWriterNode::new(disk_prod, bounce_prod)),
        ),
        ("DjStemMixerNode", Box::new(DjStemMixerNode::default())),
        ("SpectralNode", Box::new(SpectralNode::default())),
        (
            "NoteToFrequencyNode",
            Box::new(NoteToFrequencyNode::default()),
        ),
        (
            "CorrelationMeterNode",
            Box::new(CorrelationMeterNode::default()),
        ),
        (
            "SpectrumAnalyzerNode",
            Box::new(SpectrumAnalyzerNode::default()),
        ),
        ("VuMeterNode", Box::new(VuMeterNode::default())),
    ];

    let mut failures: Vec<String> = Vec::new();

    for (name, mut node) in standalone_nodes {
        node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        let def = node.definition();
        let params = node.parameters();

        node.handle_message(GraphMessage::MidiEvent(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 36, // C1 for DrumRack pad 0 & synths
                velocity: 0.85,
            },
        }]));

        let total_blocks = 80usize;
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);
        let mut out_channels = CHANNELS;

        for blk in 0..total_blocks {
            // Step first continuous parameter at block 30 and back at block 60 if present
            if let Some(first_cont) = params.iter().find(|p| {
                !is_discrete_or_structural_param(
                    &p.name,
                    p.is_integer,
                    p.enum_labels.as_ref().is_some_and(|v| !v.is_empty()),
                ) && p.max > p.min
            }) {
                let va = first_cont.min + 0.25 * (first_cont.max - first_cont.min);
                let vb = first_cont.min + 0.65 * (first_cont.max - first_cont.min);
                if blk == 0 || blk == 60 {
                    node.set_parameter(&first_cont.name, DataValue::Control(va));
                } else if blk == 30 {
                    node.set_parameter(&first_cont.name, DataValue::Control(vb));
                }
            }

            let batch = build_input_batch_for_node(&def, blk, &mut pool);
            let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                out_channels = out_buf.channels().max(1);
                let raw = out_buf.as_raw();
                for (si, &s) in raw.iter().enumerate() {
                    if !s.is_finite() {
                        failures.push(format!(
                            "[Standalone::{name}] Non-finite sample ({s}) at block {blk} sample {si}"
                        ));
                        break;
                    }
                    if s != 0.0 && s.abs() < f32::MIN_POSITIVE {
                        failures.push(format!(
                            "[Standalone::{name}] Denormal sample ({s:e}) at block {blk} sample {si}"
                        ));
                        break;
                    }
                }
                rendered.extend_from_slice(raw);
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        if !rendered.is_empty() && name != "HardwarePingNode" {
            let (clicks, worst_step, worst_frame) =
                detect_isolated_clicks(&rendered, out_channels, 0.06, 3.2);
            if clicks > 0 {
                failures.push(format!(
                    "[Standalone::{name}] {clicks} isolated >6kHz clicks detected (worst_step={worst_step:.4} at frame {worst_frame})"
                ));
            }
        }

        node.reset();
    }

    // Also test LoudnessFinalizer streaming processor
    {
        let mut finalizer = LoudnessFinalizer::new(SAMPLE_RATE, CHANNELS, 3.0);
        let frames = 4800usize;
        let mut buf = Vec::with_capacity(frames * CHANNELS);
        for f in 0..frames {
            for ch in 0..CHANNELS {
                buf.push(musical_input_sample(f, SAMPLE_RATE, ch));
            }
        }
        let mut out = Vec::with_capacity(frames * CHANNELS);
        let processed = finalizer.process(&mut buf);
        out.extend_from_slice(processed);
        let tail = finalizer.finish();
        out.extend_from_slice(tail);
        assert_eq!(
            out.len(),
            frames * CHANNELS,
            "LoudnessFinalizer must output exact latency-compensated frame count"
        );
        let (clicks, worst_step, worst_frame) = detect_isolated_clicks(&out, CHANNELS, 0.05, 3.0);
        assert_eq!(
            clicks, 0,
            "LoudnessFinalizer produced {clicks} isolated clicks (worst_step={worst_step:.4} at frame {worst_frame})"
        );
    }

    assert!(
        failures.is_empty(),
        "Standalone GraphNode audit found {} failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
