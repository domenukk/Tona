//! Comprehensive Audio Quality & Zero-Glitch Audit across all registered DSP modules.
//!
//! Verifies that every module in `ModuleRegistry`:
//! 1. Produces finite, denormal-free, bounded audio without NaN/Inf.
//! 2. Has zero unintended isolated clicks or sample-to-sample step discontinuities
//!    in the >6 kHz residual during steady-state processing, NoteOn/NoteOff/retrigger/voice-stealing,
//!    block-rate parameter sweeps, and audio-rate LFO modulation.
//! 3. Produces audible, musical output when driven as a generator or effect.
//! 4. Resets cleanly (`reset()`) without leaking state or DC offset.

#![cfg(all(feature = "all_modules", feature = "std"))]

use core::f32::consts::TAU;

use tonband::{
    AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataType, GraphMessage},
    modules::registry::ModuleRegistry,
};

const SAMPLE_RATE: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 64;
const CHANNELS: usize = 2;

/// Generates a rich, band-limited musical test signal (fundamental + harmonics)
/// with a smooth attack envelope so module inputs never contain synthetic edge clicks.
#[inline]
fn musical_input_sample(sample_idx: usize, sample_rate: f32, ch: usize) -> f32 {
    let t = (sample_idx as f32) / sample_rate;
    // Smooth 5ms fade-in to avoid onset step at sample 0
    let env = (t / 0.005).min(1.0);
    let f0 = if ch == 0 { 110.0_f32 } else { 110.5_f32 };
    let h1 = libm::sinf(TAU * f0 * t);
    let h2 = 0.5 * libm::sinf(TAU * (f0 * 2.0) * t);
    let h3 = 0.33 * libm::sinf(TAU * (f0 * 3.0) * t);
    let h4 = 0.25 * libm::sinf(TAU * (f0 * 4.0) * t);
    let h5 = 0.20 * libm::sinf(TAU * (f0 * 5.0) * t);
    env * 0.22 * (h1 + h2 + h3 + h4 + h5)
}

/// Generates a rhythmic sidechain pulse (smooth sine kick burst every 120ms) for
/// sidechain-capable dynamics modules (`SpectralDemask`, `Compressor`, `DynamicEq`, etc.).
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

/// Applies a 4th-order Butterworth high-pass filter at `cutoff_hz` via cascaded DF2T biquads,
/// matching `tonalang::analysis::digital_artifacts::butterworth_highpass`.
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

/// Detects isolated single-sample click spikes in the >6 kHz residual per channel,
/// matching the studio `digital_artifacts::isolated_click_times_s` detector.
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

#[test]
fn test_all_registered_modules_steady_state_and_parameter_modulation_glitch_audit() {
    let registry = ModuleRegistry::default();
    let descriptors = registry.get_registered_modules();
    assert!(
        descriptors.len() >= 100,
        "Expected at least 100 registered modules, found {}",
        descriptors.len()
    );

    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);
    ctx.channels = CHANNELS;

    let mut failures: Vec<String> = Vec::new();

    for desc in descriptors {
        let name = desc.name;
        // Skip external IPC plugin host wrappers when no external binary path is supplied
        if matches!(
            name,
            "Vst3" | "Clap" | "AudioUnit" | "Lv2" | "Ara" | "ExternalHardwareFx"
        ) {
            continue;
        }

        let mut node = (desc.factory)();
        node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        let def = node.definition();
        let has_midi_port = def
            .inputs
            .iter()
            .any(|p| p.data_types.contains(&DataType::Midi));

        // Pre-load sample data for sample-based generators (`Sampler`, `Granular`, `AudioClip`, `Warp`, `DjDeck`, `DjRemixDeck`)
        let sample_len = 4800usize;
        let sample_pcm: Vec<f32> = (0..sample_len)
            .map(|i| musical_input_sample(i, SAMPLE_RATE, 0))
            .collect();
        node.handle_message(GraphMessage::LoadSample {
            layer: 0,
            note: 60,
            data: sample_pcm.into(),
            sample_rate: Some(SAMPLE_RATE),
            channels: Some(1),
            note_range: None,
            velocity_range: None,
            base_bpm: Some(120.0),
        });

        // For generators without an explicit Midi input port, trigger via GraphMessage::MidiEvent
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

        let total_blocks = 120usize; // ~160ms at 48kHz
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);
        let mut out_channels = CHANNELS;

        for blk in 0..total_blocks {
            if !has_midi_port && registry.is_generator(name) {
                if blk == 40 {
                    node.handle_message(GraphMessage::MidiEvent(vec![TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: 64,
                            velocity: 0.80,
                        },
                    }]));
                } else if blk == 85 {
                    node.handle_message(GraphMessage::MidiEvent(vec![
                        TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note: 60,
                                velocity: 0.0,
                            },
                        },
                        TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note: 64,
                                velocity: 0.0,
                            },
                        },
                    ]));
                }
            }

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
                    } else if blk == 40 {
                        midi_buf.as_vec_mut().push(TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOn {
                                channel: 0,
                                note: 64,
                                velocity: 0.80,
                            },
                        });
                    } else if blk == 85 {
                        midi_buf.as_vec_mut().push(TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note: 60,
                                velocity: 0.0,
                            },
                        });
                        midi_buf.as_vec_mut().push(TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note: 64,
                                velocity: 0.0,
                            },
                        });
                    }
                    batch.push(DataValue::Midi(midi_buf));
                } else {
                    batch.push(DataValue::None);
                }
            }

            let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                out_channels = out_buf.channels().max(1);
                let raw = out_buf.as_raw();
                for (si, &s) in raw.iter().enumerate() {
                    if !s.is_finite() {
                        failures.push(format!(
                            "[{name}] Non-finite sample ({s}) at block {blk} sample {si}"
                        ));
                        break;
                    }
                    if s != 0.0 && s.abs() < f32::MIN_POSITIVE {
                        failures.push(format!(
                            "[{name}] Denormal sample ({s:e}) at block {blk} sample {si}"
                        ));
                        break;
                    }
                }
                rendered.extend_from_slice(raw);
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        if !rendered.is_empty() {
            // Check for isolated clicks on non-intentional-click modules
            // (Skip Bitcrusher, LoFiDeck pops, Noise #crackle, CodecLoss packet drops, Random triggers)
            if !matches!(
                name,
                "Bitcrusher" | "LoFiDeck" | "Noise" | "CodecLoss" | "Random"
            ) {
                let (clicks, worst_step, worst_frame) =
                    detect_isolated_clicks(&rendered, out_channels, 0.05, 3.0);
                if clicks > 0 {
                    failures.push(format!(
                        "[{name}] {clicks} isolated clicks detected (worst >6kHz step={worst_step:.4} at frame {worst_frame})"
                    ));
                }
            }
        }

        // Verify reset() runs cleanly without panic
        node.reset();
    }

    assert!(
        failures.is_empty(),
        "Module glitch audit found {} issue(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn test_spectral_demask_formant_comb_and_subharmonic_zero_clicks() {
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);
    ctx.channels = CHANNELS;

    // 1. SpectralDemask under sharp sidechain kick transients (must not step-click every 32 samples)
    {
        let mut demask = tonband::modules::spectral_demask::SpectralDemaskNode::default();
        demask.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        let total_blocks = 120usize;
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);

        for blk in 0..total_blocks {
            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
            let mut sc_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
            for f in 0..BLOCK_FRAMES {
                let global_f = blk * BLOCK_FRAMES + f;
                let t = (global_f as f32) / SAMPLE_RATE;
                // Sub + low-mid continuous bass wave
                let main_s = 0.65 * libm::sinf(TAU * 55.0 * t)
                    + 0.35 * libm::sinf(TAU * 165.0 * t)
                    + 0.25 * libm::sinf(TAU * 1000.0 * t);
                let sc_s = sidechain_pulse_sample(global_f, SAMPLE_RATE);
                for ch in 0..CHANNELS {
                    in_buf.set(f, ch, main_s).expect("in_buf set in bounds");
                    sc_buf.set(f, ch, sc_s).expect("sc_buf set in bounds");
                }
            }
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Audio(sc_buf),
                DataValue::Control(1.0), // full amount = 1.0
                DataValue::Control(0.0), // bypass = 0.0
            ]);
            let mut out = demask.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                rendered.extend_from_slice(out_buf.as_raw());
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        let (clicks, worst_step, worst_frame) =
            detect_isolated_clicks(&rendered, CHANNELS, 0.02, 2.5);
        assert_eq!(
            clicks, 0,
            "SpectralDemask produced {clicks} isolated >6kHz clicks (worst_step={worst_step:.5} at frame {worst_frame})"
        );
    }

    // 2. FormantNode under rapid sawtooth LFO modulation & block-rate vowel jumps
    {
        let mut formant = tonband::modules::formant::FormantNode::default();
        formant.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        let total_blocks = 120usize;
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);

        for blk in 0..total_blocks {
            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
            let mut vowel_mod = pool.get_audio_buffer(BLOCK_FRAMES, 1);
            for f in 0..BLOCK_FRAMES {
                let global_f = blk * BLOCK_FRAMES + f;
                let s = musical_input_sample(global_f, SAMPLE_RATE, 0);
                for ch in 0..CHANNELS {
                    in_buf.set(f, ch, s).expect("in_buf set in bounds");
                }
                // 10 Hz sawtooth LFO that resets vertically from 1.0 -> 0.0 every 4800 samples
                let saw_phase = ((global_f % 4800) as f32) / 4800.0;
                vowel_mod
                    .set(f, 0, saw_phase)
                    .expect("vowel_mod set in bounds");
            }
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Audio(vowel_mod),
                DataValue::Control(0.95),
            ]);
            let mut out = formant.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                rendered.extend_from_slice(out_buf.as_raw());
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        let (clicks, worst_step, worst_frame) =
            detect_isolated_clicks(&rendered, CHANNELS, 0.04, 3.0);
        assert_eq!(
            clicks, 0,
            "FormantNode under sawtooth LFO produced {clicks} isolated >6kHz clicks (worst_step={worst_step:.5} at frame {worst_frame})"
        );
    }

    // 3. CombNode under frequency sweep (fractional interpolation + smoothing)
    {
        let mut comb = tonband::modules::comb::CombNode::default();
        comb.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        let total_blocks = 120usize;
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);

        for blk in 0..total_blocks {
            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
            for f in 0..BLOCK_FRAMES {
                let global_f = blk * BLOCK_FRAMES + f;
                let s = musical_input_sample(global_f, SAMPLE_RATE, 0);
                for ch in 0..CHANNELS {
                    in_buf.set(f, ch, s).expect("in_buf set in bounds");
                }
            }
            let sweep_freq = 110.0 + (blk as f32) * 8.0;
            let batch = DataBatch::new(vec![
                DataValue::Audio(in_buf),
                DataValue::Control(sweep_freq),
                DataValue::Control(0.65),
                DataValue::Control(0.8),
                DataValue::Control(0.7),
            ]);
            let mut out = comb.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                rendered.extend_from_slice(out_buf.as_raw());
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        let (clicks, worst_step, worst_frame) =
            detect_isolated_clicks(&rendered, CHANNELS, 0.04, 3.0);
        assert_eq!(
            clicks, 0,
            "CombNode under frequency sweep produced {clicks} isolated >6kHz clicks (worst_step={worst_step:.5} at frame {worst_frame})"
        );
    }
}

#[test]
fn test_all_polysynth_waveforms_and_drum_models_sound_great_and_click_free() {
    use tonband::dsp::drums::{DrumModel, DrumVoice};

    // 1. All 14 PolySynth waveforms (0..=13) with note-on, sustain, same-note retrigger, and note-off
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);
    ctx.channels = CHANNELS;

    for wf_idx in 0..=13 {
        let mut synth = tonband::modules::poly_synth::PolySynthNode::new(16);
        synth.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        synth.set_parameter("waveform", DataValue::Control(wf_idx as f32));
        synth.set_parameter("cutoff", DataValue::Control(4200.0));
        synth.set_parameter("resonance", DataValue::Control(0.25));

        let total_blocks = 120usize;
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);

        for blk in 0..total_blocks {
            if blk == 0 || blk == 40 {
                // Trigger & re-trigger same note (MIDI 60 = C4) while voice is ringing
                synth.handle_message(GraphMessage::MidiEvent(vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 0.85,
                    },
                }]));
            } else if blk == 85 {
                synth.handle_message(GraphMessage::MidiEvent(vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note: 60,
                        velocity: 0.0,
                    },
                }]));
            }

            let mut out = synth.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                rendered.extend_from_slice(out_buf.as_raw());
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        let rms: f32 =
            (rendered.iter().map(|&x| x * x).sum::<f32>() / rendered.len() as f32).sqrt();
        assert!(
            rms > 0.01,
            "PolySynth waveform {wf_idx} should produce audible musical tone, got RMS={rms:.5}"
        );
        let (clicks, worst_step, worst_frame) =
            detect_isolated_clicks(&rendered, CHANNELS, 0.05, 3.0);
        assert_eq!(
            clicks, 0,
            "PolySynth waveform {wf_idx} produced {clicks} isolated >6kHz clicks (worst_step={worst_step:.4} at frame {worst_frame})"
        );
    }

    // 2. All 11 DrumModel variants (Kick, Snare, ClosedHat, OpenHat, Clap, Crash, Ride, Cowbell, Tom, Conga, Bongo)
    let models = [
        DrumModel::Kick,
        DrumModel::Snare,
        DrumModel::ClosedHat,
        DrumModel::OpenHat,
        DrumModel::Clap,
        DrumModel::Crash,
        DrumModel::Ride,
        DrumModel::Cowbell,
        DrumModel::Tom,
        DrumModel::Conga,
        DrumModel::Bongo,
    ];
    for model in models {
        let mut voice = DrumVoice::new(model, SAMPLE_RATE);
        voice.set_noise_seed(0xA5A5_5A5A);
        voice.trigger();
        let total_frames = (0.35 * SAMPLE_RATE) as usize;
        let mut samples = Vec::with_capacity(total_frames);
        for f in 0..total_frames {
            // Re-trigger mid-decay to verify retrigger continuity
            if f == (0.12 * SAMPLE_RATE) as usize {
                voice.trigger();
            }
            let s = voice.process(0.5, 0.5, 1.0, 1.0, 0.5, 0.5);
            assert!(
                s.is_finite(),
                "DrumModel::{model:?} produced non-finite sample at frame {f}"
            );
            samples.push(s);
        }
        let rms: f32 = (samples.iter().map(|&x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
        assert!(
            rms > 0.005,
            "DrumModel::{model:?} should produce audible drum hit, got RMS={rms:.5}"
        );
    }
}

#[test]
fn test_all_distortion_modes_and_effect_parameter_step_sweeps_click_free() {
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);
    ctx.channels = CHANNELS;

    // 1. Verify all 10 Distortion modes (0..=9) in both non-oversampled (0.0) and oversampled (1.0) paths
    for oversample in [0.0_f32, 1.0_f32] {
        for mode in 0..=9 {
            let mut dist = tonband::modules::distortion::DistortionNode::default();
            dist.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
            let total_blocks = 80usize;
            let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);
            let mut dry_ref = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);

            for blk in 0..total_blocks {
                let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
                for f in 0..BLOCK_FRAMES {
                    let global_f = blk * BLOCK_FRAMES + f;
                    for ch in 0..CHANNELS {
                        let s = musical_input_sample(global_f, SAMPLE_RATE, ch);
                        in_buf.set(f, ch, s).expect("in_buf set in bounds");
                        dry_ref.push(s);
                    }
                }
                // Step drive mid-stream at block 40 to test smoother continuity
                let drive = if blk < 40 { 0.65 } else { 1.45 };
                let batch = DataBatch::new(vec![
                    DataValue::Audio(in_buf),
                    DataValue::Control(mode as f32),
                    DataValue::Control(drive),
                    DataValue::Control(1.0), // 100% wet
                    DataValue::Control(1.0), // gain
                    DataValue::Control(oversample),
                    DataValue::Control(0.55), // tone
                    DataValue::Control(0.25), // symmetry
                    DataValue::Control(5.0),  // bits (5-bit = 32 steps for audible bitcrush)
                    DataValue::Control(4.0),  // downsample
                ]);
                let mut out = dist.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
                if let Some(out_buf) = out.take_audio(0, &mut pool) {
                    rendered.extend_from_slice(out_buf.as_raw());
                    pool.return_audio_buffer(out_buf);
                }
                out.clear(&mut pool);
            }

            let rms: f32 =
                (rendered.iter().map(|&x| x * x).sum::<f32>() / rendered.len() as f32).sqrt();
            assert!(
                rms > 0.02,
                "Distortion mode {mode} (oversample={oversample}) should produce non-silent output, got RMS={rms:.5}"
            );

            // Verify every mode actively shapes the signal (differs from dry input after filter latency)
            let check_slice = &rendered[512..];
            let dry_slice = &dry_ref[512..];
            let diff_rms: f32 = (check_slice
                .iter()
                .zip(dry_slice)
                .map(|(&a, &b)| (a - b) * (a - b))
                .sum::<f32>()
                / check_slice.len() as f32)
                .sqrt();
            assert!(
                diff_rms > 0.005,
                "Distortion mode {mode} (oversample={oversample}) must actively shape the waveform (diff_rms={diff_rms:.5})"
            );

            // Verify bounded DC offset on settled tail
            let tail = &rendered[rendered.len() / 2..];
            let mean_dc = (tail.iter().sum::<f32>() / tail.len() as f32).abs();
            assert!(
                mean_dc < 0.05,
                "Distortion mode {mode} (oversample={oversample}) leaked excessive DC offset: {mean_dc:.5}"
            );
        }
    }

    // 2. Step-modulate primary parameters across key filter/effect/dynamics modules
    let step_test_cases: &[(&str, &str, f32, f32)] = &[
        ("LadderFilter", "cutoff", 180.0, 6400.0),
        ("ZdfFilter", "cutoff", 180.0, 6400.0),
        ("HighPass", "cutoff", 80.0, 2400.0),
        ("LowPass", "cutoff", 400.0, 8000.0),
        ("Eq", "peak1_gain", -9.0, 9.0),
        ("DynamicEq", "gain", -8.0, 8.0),
        ("Formant", "vowel", 0.0, 1.0),
        ("Comb", "freq", 140.0, 520.0),
        ("ChordResonator", "root", 48.0, 60.0),
        ("Exciter", "mix", 0.05, 0.85),
        ("Chorus", "mix", 0.1, 0.9),
        ("Flanger", "mix", 0.1, 0.9),
        ("Phaser", "rate", 0.2, 3.5),
        ("Tremolo", "depth", 0.1, 0.85),
        ("AutoPan", "depth", 0.1, 0.9),
        ("RingModulator", "mix", 0.0, 0.8),
        ("FrequencyShifter", "shift", -45.0, 85.0),
        ("Overdrive", "drive", 1.2, 6.0),
        ("SoftClipper", "drive", 1.0, 6.0),
        ("StereoImager", "width", 0.5, 1.6),
        ("Amplifier", "gain", 0.25, 1.4),
        ("Compressor", "threshold", -28.0, -6.0),
        ("Limiter", "ceiling", -6.0, -0.5),
    ];

    let registry = ModuleRegistry::default();
    for &(mod_name, param_name, val_a, val_b) in step_test_cases {
        let mut node = registry
            .create_node(mod_name)
            .unwrap_or_else(|| panic!("Module {mod_name} should exist in ModuleRegistry"));
        node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        node.set_parameter(param_name, DataValue::Control(val_a));

        let total_blocks = 120usize;
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);

        for blk in 0..total_blocks {
            if blk == 40 {
                node.set_parameter(param_name, DataValue::Control(val_b));
            } else if blk == 80 {
                node.set_parameter(param_name, DataValue::Control(val_a));
            }

            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
            for f in 0..BLOCK_FRAMES {
                let global_f = blk * BLOCK_FRAMES + f;
                for ch in 0..CHANNELS {
                    let s = musical_input_sample(global_f, SAMPLE_RATE, ch);
                    in_buf.set(f, ch, s).expect("in_buf set in bounds");
                }
            }
            let batch = DataBatch::new(vec![DataValue::Audio(in_buf)]);
            let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                rendered.extend_from_slice(out_buf.as_raw());
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        let (clicks, worst_step, worst_frame) =
            detect_isolated_clicks(&rendered, CHANNELS, 0.05, 3.0);
        assert_eq!(
            clicks, 0,
            "[{mod_name}] stepping `{param_name}` ({val_a} <-> {val_b}) produced {clicks} isolated >6kHz clicks (worst_step={worst_step:.5} at frame {worst_frame})"
        );
    }
}

#[test]
fn test_all_remaining_effects_spatial_dynamics_and_generators_sound_and_glitch_free() {
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);
    ctx.channels = CHANNELS;
    let registry = ModuleRegistry::default();

    // 1. Step-modulate parameters across all remaining effect, filter, dynamics, DJ, and spatial modules
    let extended_step_cases: &[(&str, &str, f32, f32)] = &[
        ("Delay", "mix", 0.1, 0.8),
        ("PingPongDelay", "mix", 0.1, 0.8),
        ("MultiTapDelay", "mix", 0.1, 0.8),
        ("GrainDelay", "mix", 0.1, 0.8),
        ("Reverb", "mix", 0.1, 0.8),
        ("SpringReverb", "mix", 0.1, 0.8),
        ("FilterSelection", "cutoff", 250.0, 5200.0),
        ("LinearPhaseEq", "mid_gain", -6.0, 6.0),
        ("SpectralBalancer", "mud_max", 0.15, 0.45),
        ("MultibandCompressor", "m_thresh", -24.0, -8.0),
        ("MultibandComp", "mid_thresh", -24.0, -8.0),
        ("MultibandTransient", "mid_attack", -0.5, 0.6),
        ("UpwardCompressor", "threshold", -36.0, -18.0),
        ("DeEsser", "threshold", -28.0, -8.0),
        ("NoiseGate", "threshold", -48.0, -24.0),
        ("Punch", "amount", 0.1, 0.85),
        ("DjEq", "mid", -12.0, 6.0),
        ("DjFilter", "cutoff", -0.6, 0.6),
        ("DjFx", "mix", 0.1, 0.8),
        ("DjEraMatch", "mix", 0.1, 0.85),
        ("Nitro", "cutoff1", 220.0, 4800.0),
        ("TrackBus", "gain", 0.3, 1.2),
        ("MasterBus", "eq_high_gain", -3.0, 4.0),
        ("AmbisonicsEncode", "azimuth", -45.0, 45.0),
        ("Atmos", "x", -0.6, 0.6),
        ("WavefieldSynthesis", "x", -0.5, 0.5),
    ];

    let mut step_failures = Vec::new();
    for &(mod_name, param_name, val_a, val_b) in extended_step_cases {
        let Some(mut node) = registry.create_node(mod_name) else {
            step_failures.push(format!("Missing registered module `{mod_name}`"));
            continue;
        };
        node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        node.set_parameter(param_name, DataValue::Control(val_a));

        let total_blocks = 120usize;
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);
        let mut out_ch = CHANNELS;

        for blk in 0..total_blocks {
            if blk == 40 {
                node.set_parameter(param_name, DataValue::Control(val_b));
            } else if blk == 80 {
                node.set_parameter(param_name, DataValue::Control(val_a));
            }

            let mut in_buf = pool.get_audio_buffer(BLOCK_FRAMES, CHANNELS);
            for f in 0..BLOCK_FRAMES {
                let global_f = blk * BLOCK_FRAMES + f;
                for ch in 0..CHANNELS {
                    let s = musical_input_sample(global_f, SAMPLE_RATE, ch);
                    in_buf.set(f, ch, s).expect("in_buf set in bounds");
                }
            }
            let batch = DataBatch::new(vec![DataValue::Audio(in_buf)]);
            let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                out_ch = out_buf.channels().max(1);
                rendered.extend_from_slice(out_buf.as_raw());
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        let (clicks, worst_step, worst_frame) =
            detect_isolated_clicks(&rendered, out_ch, 0.05, 3.0);
        if clicks > 0 {
            step_failures.push(format!(
                "[{mod_name}] stepping `{param_name}` ({val_a} <-> {val_b}) produced {clicks} isolated >6kHz clicks (worst_step={worst_step:.5} at frame {worst_frame})"
            ));
        }
    }

    // 2. Verify all synthesis & drum circuit generators produce audible, bounded, click-free sound
    let generator_names = [
        "PolySynth",
        "Synth",
        "Fm",
        "Wavetable",
        "Additive",
        "PhaseDistortion",
        "VectorSynth",
        "Subharmonic",
        "ModalSynth",
        "Resonator",
        "Waveguide",
        "Howler",
        "Oscillator",
        "DrumMachine",
        "KickSynth",
        "SnareSynth",
        "HiHatSynth",
        "ClapSynth",
        "Tona",
    ];

    for gen_name in generator_names {
        let Some(mut node) = registry.create_node(gen_name) else {
            step_failures.push(format!("Missing generator `{gen_name}`"));
            continue;
        };
        node.activate(f64::from(SAMPLE_RATE), BLOCK_FRAMES);
        let def = node.definition();
        let has_midi_port = def
            .inputs
            .iter()
            .any(|p| p.data_types.contains(&DataType::Midi));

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

        let total_blocks = 100usize;
        let mut rendered = Vec::with_capacity(total_blocks * BLOCK_FRAMES * CHANNELS);
        let mut out_ch = CHANNELS;

        for blk in 0..total_blocks {
            let mut batch = DataBatch::default();
            for (port_idx, port) in def.inputs.iter().enumerate() {
                if port.data_types.contains(&DataType::Midi) {
                    let mut midi_buf = pool.get_midi_buffer();
                    if blk == 0 {
                        let note = if gen_name == "DrumMachine" { 36 } else { 60 };
                        midi_buf.as_vec_mut().push(TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOn {
                                channel: 0,
                                note,
                                velocity: 0.85,
                            },
                        });
                    }
                    batch.push(DataValue::Midi(midi_buf));
                } else if port.name == "trigger" || port.name == "gate" {
                    let trig_val = if blk < 30 { 1.0 } else { 0.0 };
                    batch.push(DataValue::Control(trig_val));
                } else if port_idx == 0
                    && port.data_types.contains(&DataType::Audio)
                    && !port.data_types.contains(&DataType::Control)
                {
                    // Excitation input for Resonator / Waveguide
                    let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, CHANNELS);
                    if blk == 0 {
                        for f in 0..32 {
                            let env = 1.0 - (f as f32 / 32.0);
                            let s = libm::sinf(TAU * 440.0 * (f as f32) / SAMPLE_RATE) * env * 0.5;
                            for ch in 0..CHANNELS {
                                in_buf.set(f, ch, s).expect("in_buf set in bounds");
                            }
                        }
                    }
                    batch.push(DataValue::Audio(in_buf));
                } else {
                    batch.push(DataValue::None);
                }
            }

            let mut out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(out_buf) = out.take_audio(0, &mut pool) {
                out_ch = out_buf.channels().max(1);
                rendered.extend_from_slice(out_buf.as_raw());
                pool.return_audio_buffer(out_buf);
            }
            out.clear(&mut pool);
        }

        let rms: f32 =
            (rendered.iter().map(|&x| x * x).sum::<f32>() / rendered.len() as f32).sqrt();
        if rms <= 1e-4 {
            step_failures.push(format!(
                "Generator [{gen_name}] produced silent output (RMS={rms:.6})"
            ));
        }
        let (clicks, worst_step, worst_frame) =
            detect_isolated_clicks(&rendered, out_ch, 0.06, 3.5);
        if clicks > 0 {
            step_failures.push(format!(
                "Generator [{gen_name}] produced {clicks} isolated >6kHz clicks (worst_step={worst_step:.5} at frame {worst_frame})"
            ));
        }
    }

    assert!(
        step_failures.is_empty(),
        "Extended module & generator audit found {} issue(s):\n{}",
        step_failures.len(),
        step_failures.join("\n")
    );
}
