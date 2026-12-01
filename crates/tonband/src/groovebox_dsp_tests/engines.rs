//! Behavioral DSP regression tests for groovebox synthesis, sampler, and drum engines.

#[cfg(feature = "super-nodes")]
use alloc::sync::Arc;
use alloc::{boxed::Box, vec, vec::Vec};

use super::{
    BLOCK_FRAMES, MONO_CHANNELS, SAMPLE_RATE_44K, SAMPLE_RATE_44K_F32, STEREO_CHANNELS,
    compute_rms, count_rising_zero_crossings, goertzel_power,
};
use crate::{
    AudioCommand, AudioThreadState, CommandQueue,
    buffer_pool::{AudioBufferPool, TEST_MUTEX, set_allow_pool_expansion},
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    events::{MidiEvent, TimedMidiEvent},
    graph::{
        DataBatch, DataValue, ExecutionUnit, GraphMessage, GraphNode, NodeId, ProcessContext,
        Transport,
    },
    modules::{
        fm::FmSynthNode, howler::HowlerNode, poly_synth::PolySynthNode, sequencer::SequencerNode,
        synth::SynthNode,
    },
};
#[cfg(feature = "fundsp-drums")]
use crate::{dsp::DrumModel, modules::drum_machine::DrumMachineNode};
#[cfg(feature = "super-nodes")]
use crate::{
    graph::LoopMode,
    modules::sampler::{SampleData, SampleZone, SamplerNode},
};

/// `PolySynth` `detune` > 0 produces unmistakable chorus/beating even when `waveform_secondary` is None and `osc_mix == 0`.
#[test]
fn test_polysynth_detune_audible_without_secondary_waveform() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut render_poly = |detune: f32| -> Vec<f32> {
        let mut node = PolySynthNode::new(4);
        node.activate(SAMPLE_RATE_44K, BLOCK_FRAMES);
        node.set_parameter("waveform", DataValue::Control(3.0));
        node.set_parameter("osc_mix", DataValue::Control(0.0));
        node.set_parameter("unison", DataValue::Control(0.0));
        node.set_parameter("pitch_drift", DataValue::Control(0.0));
        node.set_parameter("detune", DataValue::Control(detune));
        node.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 69,
                velocity: 0.9,
            },
        });

        let mut samples = Vec::new();
        for b in 0..32 {
            let transport = Transport {
                playing: true,
                bpm: 120.0,
                position_samples: (b * BLOCK_FRAMES) as i64,
                ..Transport::default()
            };
            let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
            ctx.transport = &transport;
            let out = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(DataValue::Audio(buf)) = out.get(0) {
                for frame in buf.as_raw().as_chunks::<STEREO_CHANNELS>().0 {
                    samples.push(frame[0]);
                }
            }
            out.return_to_pool(&mut pool);
        }
        samples
    };

    let dry = render_poly(0.0);
    let detuned = render_poly(0.65);
    let diff: Vec<f32> = dry.iter().zip(&detuned).map(|(a, b)| a - b).collect();
    let diff_rms = compute_rms(&diff[1024..]);
    assert!(
        diff_rms > 0.05,
        "PolySynth detune=0.65 with waveform_secondary=None & osc_mix=0.0 must produce unmistakable chorus/beating (diff_rms={diff_rms})"
    );
    set_allow_pool_expansion(false);
}

/// `FmSynth` `"lfo_depth"` and touch `"lfo_rate"` produce real carrier pitch modulation.
#[test]
fn test_fm_synth_touch_lfo_rate_and_lfo_depth_modulate_carrier_pitch() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut measure_period_spread = |lfo_rate: Option<f32>, lfo_depth: Option<f32>| -> f32 {
        let mut fm = FmSynthNode::new(1);
        fm.activate_impl(SAMPLE_RATE_44K, BLOCK_FRAMES);
        fm.set_parameter("op2_level", DataValue::Control(0.0));
        fm.set_parameter("op3_level", DataValue::Control(0.0));
        fm.set_parameter("op4_level", DataValue::Control(0.0));
        fm.set_parameter("op1_sustain", DataValue::Control(1.0));
        if let Some(r) = lfo_rate {
            fm.set_parameter("lfo_rate", DataValue::Control(r));
        }
        if let Some(d) = lfo_depth {
            fm.set_parameter("lfo_depth", DataValue::Control(d));
        }
        fm.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 69,
                velocity: 1.0,
            },
        });

        let mut mono = Vec::new();
        for b in 0..64 {
            let transport = Transport {
                playing: true,
                bpm: 120.0,
                position_samples: (b * BLOCK_FRAMES) as i64,
                ..Transport::default()
            };
            let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
            ctx.transport = &transport;
            let mut midi = pool.get_midi_buffer();
            midi.as_vec_mut().clear();
            let mut batch = fm.create_input_batch(&mut pool);
            batch.set(0, DataValue::Midi(midi), &mut pool);
            let out = fm.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            if let Some(DataValue::Audio(buf)) = out.get(0) {
                for frame in buf.as_raw().as_chunks::<STEREO_CHANNELS>().0 {
                    mono.push(frame[0]);
                }
            }
            out.return_to_pool(&mut pool);
        }
        let crossings = count_rising_zero_crossings(&mono[2048..]);
        let periods: Vec<f32> = crossings.windows(2).map(|w| w[1] - w[0]).collect();
        let min_p = periods.iter().copied().fold(f32::MAX, f32::min);
        let max_p = periods.iter().copied().fold(0.0_f32, f32::max);
        let mean_p = periods.iter().sum::<f32>() / (periods.len().max(1) as f32);
        (max_p - min_p) / mean_p.max(1e-6)
    };

    let static_spread = measure_period_spread(None, None);
    let touch_rate_only_spread = measure_period_spread(Some(6.5), None);
    let explicit_depth_spread = measure_period_spread(Some(6.5), Some(0.9));
    let explicit_zero_depth = measure_period_spread(Some(6.5), Some(0.0));

    assert!(
        static_spread < 0.002,
        "Default FmSynth without LFO rate touch must remain pitch-stable, got {static_spread}"
    );
    assert!(
        touch_rate_only_spread > 0.01,
        "Driving FmSynth lfo_rate via Touch Y while lfo_depth is unconfigured must modulate carrier pitch, got {touch_rate_only_spread}"
    );
    assert!(
        explicit_depth_spread > touch_rate_only_spread,
        "Explicit lfo_depth=0.9 must produce wider vibrato ({explicit_depth_spread}) than auto touch depth ({touch_rate_only_spread})"
    );
    assert!(
        explicit_zero_depth < 0.002,
        "Explicit lfo_depth=0.0 must disable vibrato cleanly, got {explicit_zero_depth}"
    );
    set_allow_pool_expansion(false);
}

/// Howler `"pitch"` shifts fundamental, `MIDI_IN_PORT` (10) triggers sound over `RenderWire`, and 4 digital models differ.
#[test]
fn test_howler_pitch_midi_wire_and_four_models() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);

    let render_howler_via_graph = |pitch_st: f32| -> Vec<f32> {
        let mut engine = AudioThreadState::new(STEREO_CHANNELS, SAMPLE_RATE_44K);
        let cmd_queue = CommandQueue::with_capacity(64);
        let seq_id = NodeId::new();
        let howler_id = NodeId::new();

        let mut seq = SequencerNode::default();
        let mut seq_data = SequencerData::default();
        seq_data.tracks[0].patterns[0].length = 4;
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step: 0.0,
            note: 57,
            duration: 4.0,
            velocity: 1.0,
            ..NoteEvent::default()
        });
        seq.handle_message(GraphMessage::UpdateSequencer(Box::new(seq_data)));
        let seq_def = seq.definition();

        let mut howler = HowlerNode::default();
        howler.set_parameter("model", DataValue::Control(3.0));
        howler.set_parameter("timbre", DataValue::Control(0.0));
        howler.set_parameter("color", DataValue::Control(0.0));
        howler.set_parameter("attack", DataValue::Control(0.001));
        howler.set_parameter("decay", DataValue::Control(1.0));
        howler.set_parameter("pitch", DataValue::Control(pitch_st));
        let howler_def = howler.definition();

        cmd_queue
            .push(AudioCommand::SpawnNode(seq_id, Box::new(seq)))
            .expect("cmd_queue has capacity");
        cmd_queue
            .push(AudioCommand::SpawnNode(howler_id, Box::new(howler)))
            .expect("cmd_queue has capacity");
        cmd_queue
            .push(AudioCommand::SetMasterOutput(Some(howler_id)))
            .expect("cmd_queue has capacity");
        cmd_queue
            .push(AudioCommand::UpdateTopology {
                wires: vec![RenderWire {
                    source: seq_id,
                    source_port: 0,
                    target: howler_id,
                    target_port: HowlerNode::MIDI_IN_PORT,
                    feedback: false,
                }],
                execution_order: vec![
                    vec![ExecutionUnit::Node(seq_id)],
                    vec![ExecutionUnit::Node(howler_id)],
                ],
                definitions: vec![(seq_id, seq_def), (howler_id, howler_def)],
                modulations: Vec::new(),
            })
            .expect("cmd_queue has capacity");
        engine.transport.playing = true;
        engine.transport.bpm = 120.0;

        let howler_render_blocks = 16_usize;
        let mut mono_out = Vec::with_capacity(howler_render_blocks * BLOCK_FRAMES);
        let mut block = [0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
        for _ in 0..howler_render_blocks {
            block.fill(0.0);
            engine.process(&mut block, None, &cmd_queue);
            mono_out.extend(block.as_chunks::<STEREO_CHANNELS>().0.iter().map(|f| f[0]));
        }
        mono_out
    };

    let mono_0st = render_howler_via_graph(0.0);
    let mono_12st = render_howler_via_graph(12.0);
    assert!(
        compute_rms(&mono_0st[512..]) > 0.05,
        "Howler wired via MIDI_IN_PORT (port 10) must trigger audible sound from Sequencer MIDI!"
    );
    let zc_0 = count_rising_zero_crossings(&mono_0st[512..3584]).len() as f32;
    let zc_12 = count_rising_zero_crossings(&mono_12st[512..3584]).len() as f32;
    assert!(
        ((zc_12 / zc_0.max(1.0)) - 2.0).abs() < 0.12,
        "Howler pitch=+12.0 st must double fundamental zero-crossing rate (zc_0={zc_0}, zc_12={zc_12})"
    );

    let mut pool = AudioBufferPool::new();
    let mut render_model = |model: f32, color: f32, timbre: f32| -> Vec<f32> {
        let mut node = HowlerNode::default();
        let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, MONO_CHANNELS, u64::MAX);
        let mut out_samples = Vec::new();
        for _ in 0..4 {
            let batch = DataBatch::new(vec![
                DataValue::Control(220.0),
                DataValue::Control(1.0),
                DataValue::Control(model),
                DataValue::Control(0.001),
                DataValue::Control(0.5),
                DataValue::Control(color),
                DataValue::Control(timbre),
                DataValue::Control(16_000.0),
                DataValue::Control(0.0),
                DataValue::Control(1.0),
            ]);
            let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            out_samples.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        out_samples
    };

    let sq_sym = render_model(1.0, 0.5, 0.0);
    let sq_pwm = render_model(1.0, 0.15, 0.0);
    let h2_sym = goertzel_power(&sq_sym[256..], 440.0, SAMPLE_RATE_44K_F32);
    let h2_pwm = goertzel_power(&sq_pwm[256..], 440.0, SAMPLE_RATE_44K_F32);
    assert!(
        h2_pwm > h2_sym * 8.0 + 1e-3,
        "Howler Model 1 (Square/PWM) must vary pulse width duty cycle with color (2nd harmonic pwm={h2_pwm} vs sym={h2_sym})"
    );

    // Verify all 4 synthesis models (0=Saw/PD, 1=Square/PWM, 2=Tri/Sync, 3=Sine/FM) are spectrally & waveform distinct
    let model_0_saw = render_model(0.0, 0.5, 0.0);
    let model_1_sq = sq_sym;
    let model_2_tri = render_model(2.0, 0.0, 0.0);
    let model_3_sin = render_model(3.0, 0.0, 0.0);
    let models = [&model_0_saw, &model_1_sq, &model_2_tri, &model_3_sin];
    for i in 0..models.len() {
        for j in (i + 1)..models.len() {
            let pair_diff: Vec<f32> = models[i][256..]
                .iter()
                .zip(&models[j][256..])
                .map(|(a, b)| a - b)
                .collect();
            let d_rms = compute_rms(&pair_diff);
            assert!(
                d_rms > 0.04,
                "Howler models {i} and {j} must produce distinct waveforms, got diff_rms={d_rms}"
            );
        }
    }

    let sin_f1 = goertzel_power(&model_3_sin[256..], 220.0, SAMPLE_RATE_44K_F32);
    let sin_harm = goertzel_power(&model_3_sin[256..], 440.0, SAMPLE_RATE_44K_F32)
        + goertzel_power(&model_3_sin[256..], 660.0, SAMPLE_RATE_44K_F32);
    assert!(
        sin_f1 > sin_harm * 100.0,
        "Howler Model 3 (Sine, timbre=0) must be a clean fundamental (f1={sin_f1}, harm={sin_harm})"
    );
    let model_3_fm = render_model(3.0, 0.0, 0.35);
    let fm_harm = goertzel_power(&model_3_fm[256..], 440.0, SAMPLE_RATE_44K_F32)
        + goertzel_power(&model_3_fm[256..], 660.0, SAMPLE_RATE_44K_F32)
        + goertzel_power(&model_3_fm[256..], 880.0, SAMPLE_RATE_44K_F32);
    assert!(
        fm_harm > sin_harm * 50.0 + 1e-2,
        "Howler Model 3 (Sine/FM, timbre=0.35) must generate FM sideband harmonics (fm_harm={fm_harm}, sin_harm={sin_harm})"
    );

    let model_2_sync = render_model(2.0, 0.0, 0.5);
    let tri_even = goertzel_power(&model_2_tri[256..], 440.0, SAMPLE_RATE_44K_F32)
        + goertzel_power(&model_2_tri[256..], 880.0, SAMPLE_RATE_44K_F32);
    let sync_even = goertzel_power(&model_2_sync[256..], 440.0, SAMPLE_RATE_44K_F32)
        + goertzel_power(&model_2_sync[256..], 880.0, SAMPLE_RATE_44K_F32);
    assert!(
        sync_even > tri_even * 25.0 + 1.0,
        "Howler Model 2 (Tri/Sync, 2.5x ratio) must generate hard-sync even harmonics (sync={sync_even} vs tri={tri_even})"
    );

    let model_0_pd = render_model(0.0, 0.9, 0.8);
    let pd_diff: Vec<f32> = model_0_saw[256..]
        .iter()
        .zip(&model_0_pd[256..])
        .map(|(a, b)| a - b)
        .collect();
    assert!(
        compute_rms(&pd_diff) > 0.04,
        "Howler Model 0 (Saw/PD) must reshape waveform with color/timbre"
    );

    // PitchBend on MIDI_IN_PORT (+/- 2 semitones)
    let mut render_pitch_bend = |bend: f32| -> f32 {
        let mut node = HowlerNode::default();
        node.set_parameter("model", DataValue::Control(3.0));
        node.set_parameter("timbre", DataValue::Control(0.0));
        node.set_parameter("color", DataValue::Control(0.0));
        node.set_parameter("attack", DataValue::Control(0.001));
        node.set_parameter("decay", DataValue::Control(1.0));
        let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, MONO_CHANNELS, u64::MAX);
        let mut samples = Vec::new();
        for b in 0..8 {
            let mut batch = DataBatch::default();
            if b == 0 {
                while batch.len() <= HowlerNode::MIDI_IN_PORT {
                    batch.push(DataValue::None);
                }
                let mut midi = pool.get_midi_buffer();
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 69,
                        velocity: 1.0,
                    },
                });
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::PitchBend {
                        channel: 0,
                        value: bend,
                    },
                });
                batch.set(HowlerNode::MIDI_IN_PORT, DataValue::Midi(midi), &mut pool);
            }
            let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            samples.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        let zc = count_rising_zero_crossings(&samples[256..2048]);
        let span = zc.last().copied().unwrap_or(1.0) - zc.first().copied().unwrap_or(0.0);
        SAMPLE_RATE_44K_F32 * (zc.len().saturating_sub(1) as f32) / span.max(1.0)
    };
    let hz_bend_0 = render_pitch_bend(0.0);
    let hz_bend_up = render_pitch_bend(1.0);
    let hz_bend_dn = render_pitch_bend(-1.0);
    let expected_up = libm::powf(2.0, 2.0 / 12.0);
    let expected_dn = libm::powf(2.0, -2.0 / 12.0);
    assert!(
        ((hz_bend_up / hz_bend_0) - expected_up).abs() < 0.005
            && ((hz_bend_dn / hz_bend_0) - expected_dn).abs() < 0.005,
        "Howler PitchBend +/-1.0 must shift fundamental by +/-2st (dn={hz_bend_dn:.2} Hz, 0={hz_bend_0:.2} Hz, up={hz_bend_up:.2} Hz)"
    );

    // CC 74 at timing == 0 AND persisting through NoteOff release tail (even when base cutoff != 20kHz)
    let mut render_cc74_with_release = |cc74_val: f32, cc_timing: u32| -> (f64, f64) {
        let mut node = HowlerNode::default();
        node.set_parameter("model", DataValue::Control(0.0));
        node.set_parameter("color", DataValue::Control(0.0));
        node.set_parameter("timbre", DataValue::Control(0.0));
        node.set_parameter("attack", DataValue::Control(0.001));
        node.set_parameter("decay", DataValue::Control(0.45));
        node.set_parameter("cutoff", DataValue::Control(14_000.0));
        let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, MONO_CHANNELS, u64::MAX);
        let mut gated_samples = Vec::new();
        let mut release_samples = Vec::new();
        for b in 0..8 {
            let mut batch = DataBatch::default();
            if b == 0 || b == 4 {
                while batch.len() <= HowlerNode::MIDI_IN_PORT {
                    batch.push(DataValue::None);
                }
                let mut midi = pool.get_midi_buffer();
                if b == 0 {
                    midi.push(TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: 57,
                            velocity: 1.0,
                        },
                    });
                    midi.push(TimedMidiEvent {
                        timing: cc_timing,
                        event: MidiEvent::ControlChange {
                            channel: 0,
                            controller: 74,
                            value: cc74_val,
                        },
                    });
                } else {
                    midi.push(TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOff {
                            channel: 0,
                            note: 57,
                            velocity: 0.0,
                        },
                    });
                }
                batch.set(HowlerNode::MIDI_IN_PORT, DataValue::Midi(midi), &mut pool);
            }
            let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let raw = out[0].as_audio().expect("audio").as_raw();
            if b < 4 {
                gated_samples.extend_from_slice(raw);
            } else {
                release_samples.extend_from_slice(raw);
            }
            out.return_to_pool(&mut pool);
        }
        assert!(
            compute_rms(&release_samples) > 0.01,
            "Release tail must still be audible during decay"
        );
        let hf_gated = goertzel_power(&gated_samples[512..], 2_200.0, SAMPLE_RATE_44K_F32)
            + goertzel_power(&gated_samples[512..], 3_300.0, SAMPLE_RATE_44K_F32);
        let hf_release = goertzel_power(&release_samples[256..], 2_200.0, SAMPLE_RATE_44K_F32)
            + goertzel_power(&release_samples[256..], 3_300.0, SAMPLE_RATE_44K_F32);
        (hf_gated, hf_release)
    };

    let (hf_bright_t0, hf_rel_bright_t0) = render_cc74_with_release(0.95, 0);
    let (hf_dark_t0, hf_rel_dark_t0) = render_cc74_with_release(0.35, 0);
    assert!(
        hf_dark_t0 < hf_bright_t0 * 0.02,
        "Howler CC 74=0.35 at timing=0 must darken filter even when cutoff!=20kHz (dark={hf_dark_t0} vs bright={hf_bright_t0})"
    );
    assert!(
        hf_rel_dark_t0 < hf_rel_bright_t0 * 0.02,
        "Howler CC 74=0.35 must persist through NoteOff release tail without snapping back to open cutoff (rel_dark={hf_rel_dark_t0} vs rel_bright={hf_rel_bright_t0})"
    );

    let (hf_dark_mid, hf_rel_dark_mid) = render_cc74_with_release(0.35, 128);
    assert!(
        hf_dark_mid < hf_bright_t0 * 0.02 && hf_rel_dark_mid < hf_rel_bright_t0 * 0.02,
        "Howler CC 74=0.35 at timing=128 must darken filter mid-block and across NoteOff release (mid={hf_dark_mid}, rel={hf_rel_dark_mid})"
    );

    // CC 71 resonance at timing == 0 (plus > 32 queued MIDI events without heap expansion)
    let cutoff_1320_norm = libm::log10f(1_320.0 / 20.0) / 3.0;
    let mut render_cc71 = |cc71_val: f32| -> f64 {
        let mut node = HowlerNode::default();
        node.set_parameter("model", DataValue::Control(0.0));
        node.set_parameter("color", DataValue::Control(0.0));
        node.set_parameter("timbre", DataValue::Control(0.0));
        node.set_parameter("attack", DataValue::Control(0.001));
        node.set_parameter("decay", DataValue::Control(1.0));
        let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, MONO_CHANNELS, u64::MAX);
        let mut samples = Vec::new();
        for b in 0..8 {
            let mut batch = DataBatch::default();
            if b == 0 {
                while batch.len() <= HowlerNode::MIDI_IN_PORT {
                    batch.push(DataValue::None);
                }
                let mut midi = pool.get_midi_buffer();
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 57,
                        velocity: 1.0,
                    },
                });
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: 0,
                        controller: 74,
                        value: cutoff_1320_norm,
                    },
                });
                // Queue 40 CC 71 events (> old Vec::with_capacity(32)) to stress bounded RT MIDI handling
                for k in 0..40_u32 {
                    midi.push(TimedMidiEvent {
                        timing: k.min(32),
                        event: MidiEvent::ControlChange {
                            channel: 0,
                            controller: 71,
                            value: cc71_val,
                        },
                    });
                }
                batch.set(HowlerNode::MIDI_IN_PORT, DataValue::Midi(midi), &mut pool);
            }
            let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            samples.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        goertzel_power(&samples[512..], 1_320.0, SAMPLE_RATE_44K_F32)
    };
    let p_cc71_flat = render_cc71(0.0);
    let p_cc71_res = render_cc71(0.92);
    assert!(
        p_cc71_res > p_cc71_flat * 2.5,
        "Howler CC 71=0.92 must boost resonant peak power at 1320 Hz cutoff (res={p_cc71_res} vs flat={p_cc71_flat})"
    );
    set_allow_pool_expansion(false);
}

/// `SamplerNode` handles CC 71 (filter resonance) and CC 5 / CC 65 (portamento pitch slide).
#[cfg(feature = "super-nodes")]
#[test]
fn test_sampler_cc71_resonance_and_cc5_cc65_slide() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let pcm: Vec<f32> = (0..22_050)
        .map(|i| {
            let p = ((i as f32) * 440.0 / SAMPLE_RATE_44K_F32).fract();
            (2.0 * p - 1.0) * 0.6
        })
        .collect();
    let sample_arc = Arc::new(pcm);

    let mut render_with_cc71 = |cc71: f32| -> f64 {
        let mut node = SamplerNode::new(4);
        node.cutoff = 1_320.0 / 18_000.0;
        node.resonance = 0.0;
        node.vel_to_cutoff = 0.0;
        node.vel_to_cutoff_st = 0.0;
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::clone(&sample_arc)),
            sample_rate: SAMPLE_RATE_44K_F32,
            root_note: 69,
            loop_mode: LoopMode::Forward,
            ..SampleZone::default()
        });

        let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, MONO_CHANNELS, u64::MAX);
        let mut rendered = Vec::new();
        for b in 0..8 {
            let mut midi = pool.get_midi_buffer();
            if b == 0 {
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 1,
                        note: 69,
                        velocity: 1.0,
                    },
                });
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: 1,
                        controller: 71,
                        value: cc71,
                    },
                });
            }
            let mut inputs = DataBatch::default();
            inputs.push(DataValue::Midi(midi));
            let out = node.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &ctx);
            rendered.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        goertzel_power(&rendered[512..], 1_320.0, SAMPLE_RATE_44K_F32)
    };

    let p_flat = render_with_cc71(0.0);
    let p_res = render_with_cc71(0.92);
    assert!(
        p_res > p_flat * 3.0,
        "SamplerNode CC 71=0.92 must boost resonant peak power at cutoff across blocks (res={p_res} vs flat={p_flat})"
    );

    let mut slide_node = SamplerNode::new(4);
    let sine_pcm: Vec<f32> = (0..44_100)
        .map(|i| libm::sinf(core::f32::consts::TAU * 440.0 * (i as f32) / SAMPLE_RATE_44K_F32))
        .collect();
    slide_node.zones.push(SampleZone {
        data: SampleData::Ram(Arc::new(sine_pcm)),
        sample_rate: SAMPLE_RATE_44K_F32,
        root_note: 69,
        loop_mode: LoopMode::Forward,
        ..SampleZone::default()
    });

    let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, MONO_CHANNELS, u64::MAX);
    for b in 0..2 {
        let mut midi = pool.get_midi_buffer();
        if b == 0 {
            midi.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 1,
                    note: 69,
                    velocity: 1.0,
                },
            });
        }
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Midi(midi));
        let out = slide_node.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    }

    let mut slide_audio = Vec::new();
    for b in 0..20 {
        let mut midi = pool.get_midi_buffer();
        if b == 0 {
            midi.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 2,
                    note: 81,
                    velocity: 1.0,
                },
            });
            midi.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 2,
                    controller: 65,
                    value: 1.0,
                },
            });
            midi.push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: 2,
                    controller: 5,
                    value: 0.35,
                },
            });
        }
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Midi(midi));
        let out = slide_node.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &ctx);
        slide_audio.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
        out.return_to_pool(&mut pool);
    }

    let early_zc = count_rising_zero_crossings(&slide_audio[..512]);
    let late_zc = count_rising_zero_crossings(&slide_audio[3584..5120]);
    let early_hz = SAMPLE_RATE_44K_F32
        / ((early_zc.last().unwrap_or(&1.0) - early_zc.first().unwrap_or(&0.0))
            / (early_zc.len().saturating_sub(1).max(1) as f32));
    let late_hz = SAMPLE_RATE_44K_F32
        / ((late_zc.last().unwrap_or(&1.0) - late_zc.first().unwrap_or(&0.0))
            / (late_zc.len().saturating_sub(1).max(1) as f32));
    assert!(
        early_hz < 640.0 && late_hz > early_hz + 140.0,
        "SamplerNode CC 65 + CC 5 must glide pitch smoothly from ~440 Hz toward 880 Hz (early={early_hz:.1} Hz, late={late_hz:.1} Hz)"
    );
    set_allow_pool_expansion(false);
}

/// Sampler time-stretch modes (`Off=0.0`, `Repitch=0.333`, `Stretch=0.667`, `Warp=1.0`) produce distinct DSP playback.
#[cfg(feature = "super-nodes")]
#[test]
fn test_sampler_four_time_stretch_modes_distinct() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let pcm: Vec<f32> = (0..11_025)
        .map(|i| {
            libm::sinf(core::f32::consts::TAU * 440.0 * (i as f32) / SAMPLE_RATE_44K_F32) * 0.8
        })
        .collect();
    let sample_arc = Arc::new(pcm);

    let mut render_mode = |ts_val: f32| -> Vec<f32> {
        let mut node = SamplerNode::new(4);
        node.time_stretch = ts_val;
        node.zones.push(SampleZone {
            data: SampleData::Ram(Arc::clone(&sample_arc)),
            sample_rate: SAMPLE_RATE_44K_F32,
            root_note: 60,
            base_bpm: Some(120.0),
            loop_mode: LoopMode::Off,
            ..SampleZone::default()
        });

        let transport = Transport {
            playing: true,
            bpm: 150.0,
            ..Transport::default()
        };
        let mut ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, MONO_CHANNELS, u64::MAX);
        ctx.transport = &transport;

        let mut out_vec = Vec::new();
        for b in 0..48 {
            let mut midi = pool.get_midi_buffer();
            if b == 0 {
                midi.push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 1.0,
                    },
                });
            }
            let mut batch = DataBatch::default();
            batch.push(DataValue::Midi(midi));
            let out = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            out_vec.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        out_vec
    };

    let out_off = render_mode(0.0);
    let out_repitch = render_mode(1.0 / 3.0);
    let out_stretch = render_mode(2.0 / 3.0);
    let out_warp = render_mode(1.0);

    let p440_off = goertzel_power(&out_off[512..4096], 440.0, SAMPLE_RATE_44K_F32);
    let p550_repitch = goertzel_power(&out_repitch[512..4096], 550.0, SAMPLE_RATE_44K_F32);
    let p440_repitch = goertzel_power(&out_repitch[512..4096], 440.0, SAMPLE_RATE_44K_F32);
    assert!(
        p550_repitch > p440_repitch * 5.0 && p440_off > p550_repitch * 0.2,
        "Repitch (0.333) must repitch 440 Hz -> 550 Hz at 150 BPM while Off (0.0) stays at 440 Hz (p550_rep={p550_repitch}, p440_rep={p440_repitch})"
    );

    let p440_stretch = goertzel_power(&out_stretch[512..4096], 440.0, SAMPLE_RATE_44K_F32);
    let p550_stretch = goertzel_power(&out_stretch[512..4096], 550.0, SAMPLE_RATE_44K_F32);
    assert!(
        p440_stretch > p550_stretch * 4.0,
        "Stretch (0.667) must preserve 440 Hz pitch at 150 BPM instead of repitching to 550 Hz"
    );

    let stretch_warp_diff = compute_rms(
        &out_stretch[512..4096]
            .iter()
            .zip(&out_warp[512..4096])
            .map(|(a, b)| a - b)
            .collect::<Vec<_>>(),
    );
    assert!(
        stretch_warp_diff > 0.01,
        "Stretch (0.667) and Warp (1.0) must not collapse into identical DSP output (diff_rms={stretch_warp_diff})"
    );
    set_allow_pool_expansion(false);
}

/// `SynthNode` / `BasicSynth` selecting Sine (`osc1_waveform = 3.0`) has no Saw/Square bleed, and `cutoff` composes with filter envelope.
#[test]
fn test_basic_synth_clean_sine_and_cutoff_filter_envelope_composition() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut synth = SynthNode::new(1);
    synth.activate_impl(SAMPLE_RATE_44K, BLOCK_FRAMES);
    synth.set_parameter("osc1_waveform", DataValue::Control(0.0));
    synth.set_parameter("osc2_waveform", DataValue::Control(0.0));
    synth.set_parameter("detune", DataValue::Control(0.005));
    synth.set_parameter("timbre", DataValue::Control(0.0));
    synth.set_parameter("cutoff", DataValue::Control(20_000.0));
    synth.set_parameter("resonance", DataValue::Control(0.0));
    synth.set_parameter("osc1_waveform", DataValue::Control(3.0));
    synth.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69,
            velocity: 0.8,
        },
    });

    let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);
    let mut sine_mono = Vec::new();
    for _ in 0..16 {
        let out = synth.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        for frame in out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .as_chunks::<STEREO_CHANNELS>()
            .0
        {
            sine_mono.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }

    let p_fund = goertzel_power(&sine_mono[1024..], 440.0, SAMPLE_RATE_44K_F32);
    let p_harm = goertzel_power(&sine_mono[1024..], 880.0, SAMPLE_RATE_44K_F32)
        + goertzel_power(&sine_mono[1024..], 1320.0, SAMPLE_RATE_44K_F32)
        + goertzel_power(&sine_mono[1024..], 220.0, SAMPLE_RATE_44K_F32);
    assert!(
        p_fund > p_harm * 250.0,
        "BasicSynth Sine (osc1_waveform=3.0) must not leak osc2/osc3 Saw/Square or sub harmonics (fund={p_fund}, harm={p_harm})"
    );

    let mut env_synth = SynthNode::new(1);
    env_synth.activate_impl(SAMPLE_RATE_44K, BLOCK_FRAMES);
    env_synth.set_parameter("osc1_waveform", DataValue::Control(0.0));
    env_synth.set_parameter("sustain", DataValue::Control(1.0));
    env_synth.set_parameter("cutoff", DataValue::Control(20_000.0));
    env_synth.set_parameter("filter_attack", DataValue::Control(0.001));
    env_synth.set_parameter("filter_decay", DataValue::Control(0.06));
    env_synth.set_parameter("filter_sustain", DataValue::Control(0.0));
    env_synth.set_parameter("filter_env_amount", DataValue::Control(48.0));
    env_synth.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 48,
            velocity: 1.0,
        },
    });

    let mut pluck_mono = Vec::new();
    for _ in 0..32 {
        let out = env_synth.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
        for frame in out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .as_chunks::<STEREO_CHANNELS>()
            .0
        {
            pluck_mono.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }

    let early_hf = goertzel_power(&pluck_mono[64..1088], 3_500.0, SAMPLE_RATE_44K_F32);
    let late_hf = goertzel_power(&pluck_mono[6000..7024], 3_500.0, SAMPLE_RATE_44K_F32);
    assert!(
        early_hf > late_hf * 6.0,
        "Filter envelope (+48st, decay=60ms, sustain=0) must decay HF brightness even when SynthNode cutoff=20kHz (early_hf={early_hf}, late_hf={late_hf})"
    );
    set_allow_pool_expansion(false);
}

/// All 14 `DrumMachine` models (`0..=13` including Conga, Bongo, Shaker, Guiro & Tambourine) synthesize clean, distinct audio.
#[cfg(feature = "fundsp-drums")]
#[test]
fn test_drum_machine_all_eleven_models_render_cleanly() {
    let _lock = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44K_F32, STEREO_CHANNELS, u64::MAX);

    assert_eq!(DrumModel::COUNT, 14);
    let mut model_renders: Vec<Vec<f32>> = Vec::with_capacity(DrumModel::COUNT);

    for model_idx in 0..DrumModel::COUNT {
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(SAMPLE_RATE_44K, BLOCK_FRAMES);
        dm.set_parameter("pad0_model", DataValue::Control(model_idx as f32));
        dm.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 36,
                velocity: 0.9,
            },
        });

        let mut samples = Vec::new();
        for _ in 0..8 {
            let out = dm.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            samples.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
            out.return_to_pool(&mut pool);
        }
        assert!(
            samples.iter().all(|s| s.is_finite()),
            "DrumModel {model_idx} ({}) produced non-finite samples",
            DrumModel::ALL[model_idx].tag()
        );
        let rms = compute_rms(&samples);
        assert!(
            rms > 0.005,
            "DrumModel {model_idx} ({}) must produce audible output, got rms={rms}",
            DrumModel::ALL[model_idx].tag()
        );
        model_renders.push(samples);
    }

    let diff_pair = |a: usize, b: usize| {
        compute_rms(
            &model_renders[a]
                .iter()
                .zip(&model_renders[b])
                .map(|(x, y)| x - y)
                .collect::<Vec<_>>(),
        )
    };
    assert!(diff_pair(8, 9) > 0.01 && diff_pair(9, 10) > 0.01);
    assert!(
        diff_pair(11, 12) > 0.01 && diff_pair(12, 13) > 0.01 && diff_pair(3, 13) > 0.01,
        "Shaker (11), Guiro (12), Tambourine (13), and OpenHat (3) must synthesize distinct timbres"
    );
    set_allow_pool_expansion(false);
}
