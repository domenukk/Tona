//! FM, Wavetable, Modal, and Granular Behavioral Verification Suite:
//! 1. `FmSynthNode`: `DualPair` (`algo: 3`) `(4 -> 3) + (2 -> 1)` routing + `[true, false, true, false]`
//!    carriers, `+4` steal-headroom voice crossfade, idle `0.0`-level operator skip, Nyquist operator
//!    mute (`f_op >= 0.49 * sr`), and 2-sample averaged self-feedback.
//! 2. `ModalSynthNode`: Nyquist mode mute (`f_mode >= 0.49 * sr`) instead of piling onto `0.45 * sr`,
//!    and multi-block MIDI `NoteOn` / `TriggerNote` pitch retention across subsequent blocks.
//! 3. `GranularNode`: `asset_sr / graph_sr` playback pitch ratio compensation, MIDI `TriggerNote`
//!    (`2^((note - 60) / 12)`) transposition, and bounded constant-power 2D stereo pan energy.
//! 4. `WavetableNode`: Preallocated settled harmonic spectrum (`cached_spec_re` / `cached_spec_im` +
//!    settled bandlimited frame) SNR parity & throughput, plus oversampler reset/HardStop hygiene.
//! 5. `SubharmonicNode`, `PhaseDistortionNode`, & `AdditiveNode`: Bandlimited PolyBLEP/PolyBLAMP on
//!    high-pitch sub-octave transitions (`>= 12 dB` alias suppression), `AdditiveNode` `0.49 * sr`
//!    Nyquist gate, and `PhaseDistortionNode` wrap-safe `f64` phase continuity & `0.0`/`1.0` `NaN` safety.

use std::sync::Arc;

use tonband::{
    buffer_pool::{AudioBufferPool, TEST_MUTEX, set_allow_pool_expansion},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, ProcessContext},
    modules::{
        AdditiveNode, FmSynthNode, GranularNode, ModalSynthNode, PhaseDistortionNode,
        SubharmonicNode, WavetableNode,
        additive::AdditiveCommand,
        fm::{FM_ALGORITHMS, FM_CARRIERS, FmAlgorithm, calculate_modulation_matrix},
        phase_distortion::PhaseDistortionKernel,
        subharmonic::{SUB_WAVE_SQUARE, SUB_WAVE_TRIANGLE},
    },
};

const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;

fn goertzel_power(signal: &[f32], freq_hz: f32, sample_rate: f32) -> f64 {
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sample_rate);
    let coeff = 2.0 * omega.cos();
    let (mut s_prev, mut s_prev2) = (0.0_f64, 0.0_f64);
    let len_f = signal.len().max(1) as f64;
    for (i, &x) in signal.iter().enumerate() {
        let hann = 0.5 - 0.5 * (core::f64::consts::TAU * (i as f64) / len_f).cos();
        let s = f64::from(x) * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    (s_prev * s_prev + s_prev2 * s_prev2 - coeff * s_prev * s_prev2).max(1e-30)
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

fn build_fm_batch(node: &FmSynthNode) -> DataBatch {
    let mut vals = vec![
        DataValue::None, // midi
        DataValue::Control(node.cutoff),
        DataValue::Control(node.resonance),
        DataValue::Control(node.op1_ratio),
        DataValue::Control(node.op1_level),
        DataValue::Control(node.op1_attack),
        DataValue::Control(node.op1_decay),
        DataValue::Control(node.op1_sustain),
        DataValue::Control(node.op1_release),
        DataValue::Control(node.op2_ratio),
        DataValue::Control(node.op2_level),
        DataValue::Control(node.op2_attack),
        DataValue::Control(node.op2_decay),
        DataValue::Control(node.op2_sustain),
        DataValue::Control(node.op2_release),
        DataValue::Control(node.op3_ratio),
        DataValue::Control(node.op3_level),
        DataValue::Control(node.op3_attack),
        DataValue::Control(node.op3_decay),
        DataValue::Control(node.op3_sustain),
        DataValue::Control(node.op3_release),
        DataValue::Control(node.op4_ratio),
        DataValue::Control(node.op4_level),
        DataValue::Control(node.op4_attack),
        DataValue::Control(node.op4_decay),
        DataValue::Control(node.op4_sustain),
        DataValue::Control(node.op4_release),
        DataValue::Control(node.algo),
        DataValue::Control(node.lfo_rate),
        DataValue::Control(node.lfo_depth),
        DataValue::Control(node.lfo_shape),
        DataValue::Control(node.lfo_dest),
        DataValue::Control(node.lfo_sync),
        DataValue::Control(node.fm_depth),
        DataValue::Control(node.cross_mod_depth),
        DataValue::Control(node.carrier_1),
        DataValue::Control(node.carrier_2),
        DataValue::Control(node.carrier_3),
        DataValue::Control(node.carrier_4),
        DataValue::Control(node.mod_env_amount),
    ];
    vals.extend((0..16).map(|_| DataValue::Control(0.0)));
    vals.push(DataValue::Control(node.feedback));
    DataBatch::new(vals)
}

#[test]
fn test_m34_2b_fm_dual_pair_routing_and_carriers() {
    let idx = FmAlgorithm::DualPair as usize;
    assert_eq!(
        FM_CARRIERS[idx],
        [true, false, true, false],
        "M34.2b(1): DualPair (algo 3) carriers must be [true, false, true, false] (Op 1 and Op 3)"
    );
    assert_eq!(
        FM_ALGORITHMS[idx],
        [
            [0.0, 1.0, 0.0, 0.0], // Op 2 -> Op 1
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0], // Op 4 -> Op 3
            [0.0, 0.0, 0.0, 0.0],
        ],
        "M34.2b(1): DualPair (algo 3) matrix must route (4 -> 3) + (2 -> 1)"
    );

    let (mat, carriers) =
        calculate_modulation_matrix(idx, 0.0, &[[0.0; 4]; 4], [false; 4]).expect("valid algo 3");
    assert_eq!(carriers, [true, false, true, false]);
    assert!((mat[0][1] - 1.0).abs() < 1e-6);
    assert!((mat[2][3] - 1.0).abs() < 1e-6);

    // Behavioral PCM check: Pair B (Op 4 -> Op 3) alone must produce FM carrier + sidebands!
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_44K1, 1, 0);

    let mut fm = FmSynthNode::new(4);
    fm.activate(f64::from(SR_44K1), 1024);
    fm.algo = FmAlgorithm::DualPair as u8 as f32;
    fm.carrier_1 = 0.0;
    fm.op1_level = 0.0;
    fm.op2_level = 0.0;
    fm.op3_ratio = 1.0;
    fm.op3_level = 0.8;
    fm.op3_attack = 0.001;
    fm.op3_sustain = 1.0;
    fm.op4_ratio = 2.0;
    fm.op4_level = 0.6;
    fm.op4_attack = 0.001;
    fm.op4_sustain = 1.0;

    fm.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69, // A4 = 440 Hz
            velocity: 1.0,
        },
    });

    let mut pcm = Vec::with_capacity(4096);
    for _ in 0..4 {
        let out = fm.process_buffer(build_fm_batch(&fm), 1024, &mut pool, &ctx);
        let buf = out[0].as_audio().expect("audio");
        pcm.extend_from_slice(buf.as_raw());
        out.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);

    let pair_b_rms = rms(&pcm[1024..]);
    assert!(
        pair_b_rms > 0.05,
        "M34.2b(1): DualPair Op 4 -> Op 3 pair must produce audible carrier output, got RMS {pair_b_rms}"
    );
    // Sideband at 440 + 880 = 1320 Hz must be present from Op 4 modulating Op 3.
    let p_fund = goertzel_power(&pcm[1024..], 440.0, SR_44K1);
    let p_sb = goertzel_power(&pcm[1024..], 1320.0, SR_44K1);
    assert!(
        p_sb > p_fund * 1e-3,
        "M34.2b(1): Op 4 -> Op 3 must generate FM sideband at 1320 Hz (p_fund={p_fund:.3e}, p_sb={p_sb:.3e})"
    );
}

#[test]
fn test_m34_2b_fm_steal_headroom_idle_zero_op_nyquist_mute_and_2sample_feedback() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_44K1, 1, 0);

    // 1. +4 voice-steal crossfade headroom slots
    let mut fm_steal = FmSynthNode::new(4);
    fm_steal.activate(f64::from(SR_44K1), 256);
    assert_eq!(
        fm_steal.voice_mgr.max_voices, 4,
        "M34.2b(1): logical max_voices must remain 4"
    );
    assert_eq!(
        fm_steal.voice_mgr.voices.len(),
        8,
        "M34.2b(1): FmSynthNode::new(4) must allocate 4 + 4 = 8 pool slots for steal crossfade"
    );

    fm_steal.op1_attack = 0.005;
    fm_steal.op1_sustain = 0.8;
    fm_steal.op2_level = 0.0;
    fm_steal.op3_level = 0.0;
    fm_steal.op4_level = 0.0;
    for note in [60_u8, 64, 67, 71] {
        fm_steal.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 0.9,
            },
        });
    }
    let mut steal_pcm = Vec::new();
    for _ in 0..4 {
        let out = fm_steal.process_buffer(build_fm_batch(&fm_steal), 256, &mut pool, &ctx);
        steal_pcm.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    // Trigger 5th note to force voice steal while 4 voices are sustaining at full amplitude
    fm_steal.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 74,
            velocity: 0.9,
        },
    });
    let out_steal = fm_steal.process_buffer(build_fm_batch(&fm_steal), 256, &mut pool, &ctx);
    steal_pcm.extend_from_slice(out_steal[0].as_audio().expect("audio").as_raw());
    out_steal.return_to_pool(&mut pool);

    let boundary = 4 * 256;
    let boundary_step = (steal_pcm[boundary] - steal_pcm[boundary - 1]).abs();
    assert!(
        boundary_step < 0.25,
        "M34.2b(1): FM voice steal boundary step must crossfade click-free, got {boundary_step}"
    );

    // 2. Skip/mute idle 0.0-level operators
    let mut fm_zero = FmSynthNode::new(4);
    fm_zero.activate(f64::from(SR_44K1), 512);
    fm_zero.algo = FmAlgorithm::Additive as u8 as f32;
    fm_zero.op1_level = 0.0;
    fm_zero.op2_level = 0.0;
    fm_zero.op3_level = 0.0;
    fm_zero.op4_level = 0.0;
    fm_zero.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69,
            velocity: 1.0,
        },
    });
    let out_zero = fm_zero.process_buffer(build_fm_batch(&fm_zero), 512, &mut pool, &ctx);
    let zero_max = out_zero[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    out_zero.return_to_pool(&mut pool);
    assert!(
        zero_max == 0.0,
        "M34.2b(1): 0.0-level operators must output exact 0.0, got {zero_max}"
    );

    // 3. Nyquist operator mute: MIDI 108 (4186.01 Hz) * op4_ratio 6.0 = 25,116 Hz > 0.49 * 44,100 Hz
    let mut fm_nyq = FmSynthNode::new(4);
    fm_nyq.activate(f64::from(SR_44K1), 512);
    fm_nyq.algo = FmAlgorithm::Additive as u8 as f32;
    fm_nyq.op1_level = 0.0;
    fm_nyq.op2_level = 0.0;
    fm_nyq.op3_level = 0.0;
    fm_nyq.op4_ratio = 6.0;
    fm_nyq.op4_level = 0.9;
    fm_nyq.op4_attack = 0.001;
    fm_nyq.op4_sustain = 1.0;
    fm_nyq.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 108,
            velocity: 1.0,
        },
    });
    let mut nyq_pcm = Vec::new();
    for _ in 0..4 {
        let out = fm_nyq.process_buffer(build_fm_batch(&fm_nyq), 512, &mut pool, &ctx);
        nyq_pcm.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    let nyq_rms = rms(&nyq_pcm[256..]);
    assert!(
        nyq_rms < 1e-5,
        "M34.2b(1): Ultrasonic FM operator (25.1 kHz >= 0.49 * 44.1 kHz) must be muted, got RMS {nyq_rms}"
    );

    // 4. 2-sample averaged self-feedback prevents high-feedback Nyquist hunting
    let mut fm_fb = FmSynthNode::new(4);
    fm_fb.activate(f64::from(SR_44K1), 1024);
    fm_fb.algo = FmAlgorithm::Additive as u8 as f32;
    fm_fb.op1_level = 0.0;
    fm_fb.op2_level = 0.0;
    fm_fb.op3_level = 0.0;
    fm_fb.op4_ratio = 1.0;
    fm_fb.op4_level = 0.85;
    fm_fb.op4_attack = 0.001;
    fm_fb.op4_sustain = 1.0;
    fm_fb.feedback = 0.6; // ~3.5 rad (full DX7 max feedback regime where 1-sample feedback limit-cycles at Nyquist)
    fm_fb.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60, // 261.63 Hz
            velocity: 1.0,
        },
    });
    let mut fb_pcm = Vec::new();
    for _ in 0..4 {
        let out = fm_fb.process_buffer(build_fm_batch(&fm_fb), 1024, &mut pool, &ctx);
        fb_pcm.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);

    let p_fb_fund = goertzel_power(&fb_pcm[1024..], 261.63, SR_44K1);
    let p_fb_nyq_hunt = goertzel_power(&fb_pcm[1024..], 22_020.0, SR_44K1);
    let hunt_db = 10.0 * (p_fb_nyq_hunt / p_fb_fund).log10();
    assert!(
        hunt_db < -45.0,
        "M34.2b(1): 2-sample averaged FM feedback must suppress Nyquist limit-cycle hunting, got {hunt_db:.2} dBc"
    );
}

#[test]
fn test_m34_2b_modal_nyquist_mode_mute_and_multiblock_midi_pitch() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_44K1, 1, 0);

    // 1. Nyquist mode mute: high fundamental (7902.13 Hz = B8, MIDI 119) on Metal modes.
    // Several Metal modes exceed 0.49 * 44100 = 21,609 Hz. They must NOT clamp onto 0.45 * sr = 19,845 Hz!
    let mut modal_hi = ModalSynthNode::default();
    modal_hi.activate(f64::from(SR_44K1), 512);
    modal_hi.handle_message(GraphMessage::TriggerNote {
        note: 119,
        velocity: 100.0,
    });
    let mut hi_pcm = Vec::new();
    for _ in 0..8 {
        let batch = DataBatch::new(vec![
            DataValue::None,
            DataValue::None,
            DataValue::Control(440.0),
            DataValue::Control(0.85), // long damping
            DataValue::Control(1.0),  // max brightness
            DataValue::Control(0.0),  // Metal
            DataValue::Control(1.0),  // 100% wet
        ]);
        let out = modal_hi.process_buffer(batch, 512, &mut pool, &ctx);
        hi_pcm.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    let p_hi_fund = goertzel_power(&hi_pcm[512..], 7_902.13, SR_44K1);
    let p_old_clamp_bin = goertzel_power(&hi_pcm[512..], SR_44K1 * 0.45, SR_44K1);
    let clamp_spur_db = 10.0 * (p_old_clamp_bin / p_hi_fund).log10();
    assert!(
        clamp_spur_db < -30.0,
        "M34.2b(2): Ultrasonic ModalSynth modes must mute instead of piling onto 0.45*sr (spur={clamp_spur_db:.2} dBc)"
    );

    // 2. Multi-block MIDI pitch retention when static `freq` input port is non-440 (220 Hz)
    let mut modal_midi = ModalSynthNode::default();
    modal_midi.activate(f64::from(SR_44K1), 512);
    modal_midi.handle_message(GraphMessage::TriggerNote {
        note: 72, // C5 = 523.25 Hz
        velocity: 100.0,
    });
    let mut tail_pcm = Vec::new();
    for block in 0..8 {
        let batch = DataBatch::new(vec![
            DataValue::None,
            DataValue::None,
            DataValue::Control(220.0), // static UI knob at 220 Hz (unchanged across blocks!)
            DataValue::Control(0.9),   // long decay
            DataValue::Control(0.7),
            DataValue::Control(1.0), // Wood (harmonic-ish fundamental at 1.0x)
            DataValue::Control(1.0),
        ]);
        let out = modal_midi.process_buffer(batch, 512, &mut pool, &ctx);
        if block >= 2 {
            tail_pcm.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
        }
        out.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);

    let p_c5 = goertzel_power(&tail_pcm, 523.251, SR_44K1);
    let p_static_220 = goertzel_power(&tail_pcm, 220.0, SR_44K1);
    let midi_dominance_db = 10.0 * (p_c5 / p_static_220).log10();
    assert!(
        midi_dominance_db > 25.0,
        "M34.2b(2): ModalSynth must retain MIDI C5 (523.25 Hz) across blocks 2..8 instead of reverting to static 220 Hz, got {midi_dominance_db:.2} dB"
    );
}

#[test]
fn test_m34_2b_granular_sr_ratio_midi_trigger_note_and_stereo_pan_energy() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    // Deterministic 440 Hz sine asset recorded at 44,100 Hz (2 seconds = 88,200 samples)
    let asset_len = 88_200usize;
    let sine_440_at_44k1: Vec<f32> = (0..asset_len)
        .map(|i| {
            let phase = core::f64::consts::TAU * 440.0 * (i as f64) / f64::from(SR_44K1);
            phase.sin() as f32
        })
        .collect();
    let asset_arc = Arc::new(sine_440_at_44k1);

    // 1. Sample-rate ratio compensation: 44.1 kHz asset rendered on 48 kHz graph -> 440 Hz (not 478.91 Hz!)
    let ctx_48k = ProcessContext::new(SR_48K, 2, 0);
    let mut gran = GranularNode::default();
    gran.handle_message(GraphMessage::LoadSample {
        data: Arc::clone(&asset_arc),
        sample_rate: Some(SR_44K1),
        channels: Some(1),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    let mut pcm_48k_l = Vec::new();
    for _ in 0..16 {
        let batch = DataBatch::new(vec![
            DataValue::Control(0.1),   // position
            DataValue::Control(0.0),   // spray = 0
            DataValue::Control(250.0), // size = 250 ms
            DataValue::Control(16.0),  // density
            DataValue::Control(0.0),   // pitch = 0 st
            DataValue::Control(0.0),   // pitch_spray = 0
            DataValue::Control(0.0),   // pan_spray = 0
            DataValue::Control(1.0),   // gate = 1
            DataValue::Control(0.0),   // x
            DataValue::Control(0.0),   // y
            DataValue::Control(0.0),   // z
            DataValue::Control(0.0),   // stereo mode
            DataValue::None,           // midi
            DataValue::Control(0.0),   // Hann envelope
            DataValue::Control(0.0),   // reverse_prob = 0
        ]);
        let out = gran.process_buffer(batch, 512, &mut pool, &ctx_48k);
        let raw = out[0].as_audio().expect("audio").as_raw();
        for frame in raw.as_chunks::<2>().0 {
            pcm_48k_l.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }

    let p_440 = goertzel_power(&pcm_48k_l[1024..], 440.0, SR_48K);
    let p_sharp_479 = goertzel_power(&pcm_48k_l[1024..], 440.0 * (SR_48K / SR_44K1), SR_48K);
    let sr_comp_db = 10.0 * (p_440 / p_sharp_479).log10();
    assert!(
        sr_comp_db > 20.0,
        "M34.2b(3): 44.1 kHz asset on 48 kHz graph must play at 440 Hz (+0 cents), not 478.9 Hz (+147 cents); 440-vs-478.9 = {sr_comp_db:.2} dB"
    );

    // 2. MIDI TriggerNote pitch transposition: Note 72 (+12 st -> 880 Hz) with gate = 0.0
    let mut gran_midi = GranularNode::default();
    gran_midi.handle_message(GraphMessage::LoadSample {
        data: Arc::clone(&asset_arc),
        sample_rate: Some(SR_44K1),
        channels: Some(1),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    gran_midi.handle_message(GraphMessage::TriggerNote {
        note: 72,
        velocity: 100.0,
    });

    let mut midi_pcm_l = Vec::new();
    for _ in 0..12 {
        let batch = DataBatch::new(vec![
            DataValue::Control(0.1),
            DataValue::Control(0.0),
            DataValue::Control(220.0),
            DataValue::Control(16.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0), // gate = 0, triggered purely by TriggerNote!
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::None,
            DataValue::Control(0.0),
            DataValue::Control(0.0),
        ]);
        let out = gran_midi.process_buffer(batch, 512, &mut pool, &ctx_48k);
        let raw = out[0].as_audio().expect("audio").as_raw();
        for frame in raw.as_chunks::<2>().0 {
            midi_pcm_l.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        rms(&midi_pcm_l) > 0.02,
        "M34.2b(3): GraphMessage::TriggerNote must gate GranularNode and produce audible output"
    );
    let p_880 = goertzel_power(&midi_pcm_l, 880.0, SR_48K);
    let p_440_untransposed = goertzel_power(&midi_pcm_l, 440.0, SR_48K);
    let transpose_db = 10.0 * (p_880 / p_440_untransposed).log10();
    assert!(
        transpose_db > 20.0,
        "M34.2b(3): TriggerNote(72) must transpose immediately to 880 Hz (880-vs-440 = {transpose_db:.2} dB)"
    );

    // 3. Stereo constant-power / bounded 2D pan energy: panning across y in [-1, 1] at x=0, z=0
    // must preserve constant stereo power (g_l^2 + g_r^2 <= 1.0) without -6 dB distance drop at hard L/R!
    let dc_asset = Arc::new(vec![1.0_f32 / 1.80; 16_384]);
    let mut powers = Vec::new();
    for &pan_y in &[-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
        let mut gp = GranularNode::default();
        gp.handle_message(GraphMessage::LoadSample {
            data: Arc::clone(&dc_asset),
            sample_rate: Some(SR_48K),
            channels: Some(1),
            note: 60,
            note_range: None,
            velocity_range: None,
            base_bpm: None,
            layer: 0,
        });
        let batch = DataBatch::new(vec![
            DataValue::Control(0.1),
            DataValue::Control(0.0),
            DataValue::Control(10.0), // 10 ms = 480 samples (peaks at sample 240 before 2nd grain spawns!)
            DataValue::Control(1.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Control(0.0), // pan_spray = 0
            DataValue::Control(1.0),
            DataValue::Control(0.0),   // x = 0 (zero depth distance)
            DataValue::Control(pan_y), // stereo L/R pan
            DataValue::Control(0.0),   // z = 0 (zero elevation distance)
            DataValue::Control(0.0),   // stereo mode
            DataValue::None,
            DataValue::Control(1.0), // Triangular window (exact peak 1.0 at midpoint)
            DataValue::Control(0.0),
        ]);
        let out = gp.process_buffer(batch, 1024, &mut pool, &ctx_48k);
        let raw = out[0].as_audio().expect("audio").as_raw();
        let mut peak_power = 0.0_f32;
        for frame in raw.as_chunks::<2>().0 {
            let p = frame[0] * frame[0] + frame[1] * frame[1];
            peak_power = peak_power.max(p);
        }
        powers.push(peak_power);
        out.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);

    let center_power = powers[2];
    for (idx, &p) in powers.iter().enumerate() {
        assert!(
            p <= 1.0 + 1e-4,
            "M34.2b(3): stereo pan power must be bounded <= 1.0, got {p} at idx {idx}"
        );
        assert!(
            (p - center_power).abs() < center_power * 0.02,
            "M34.2b(3): constant-power stereo pan must keep equal energy across L..C..R, center={center_power}, idx {idx}={p}"
        );
    }
}

#[test]
fn test_m34_2b_wavetable_settled_spectrum_cache_and_oversampler_hygiene() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_48K, 2, 0);

    // 1. Precomputed settled harmonic spectrum (`cached_spec_re` / `cached_spec_im`) + throughput
    let mut wt = WavetableNode::default();
    wt.activate(f64::from(SR_48K), 512);

    let make_wt_batch = |morph: f32, oversample: f32, freq: f32, midi_ctrl: f32| {
        DataBatch::new(vec![
            DataValue::Control(freq),
            DataValue::Control(morph),
            DataValue::Control(oversample),
            DataValue::None,
            DataValue::Control(2048.0),
            DataValue::Control(1.0), // spectral_morph = 1.0
            DataValue::Control(4.0), // 4-voice unison
            DataValue::Control(0.6), // stereo spread
            DataValue::Control(0.2), // detune
            DataValue::None,
            DataValue::Control(midi_ctrl),
            DataValue::Control(1.0),
        ])
    };

    // Warm up cache on block 0
    let warm = wt.process_buffer(make_wt_batch(0.42, 0.0, 220.0, 0.0), 512, &mut pool, &ctx);
    let warm_raw = warm[0].as_audio().expect("audio").as_raw().to_vec();
    assert!(
        rms(&warm_raw) > 0.05,
        "M34.2b(4): spectral morph wavetable must produce audible harmonic energy"
    );
    assert_eq!(wt.cached_spec_re.len(), 2048);
    assert_eq!(wt.cached_spec_im.len(), 2048);
    assert!(
        wt.cached_spec_re.iter().any(|&v| v.abs() > 1e-4)
            || wt.cached_spec_im.iter().any(|&v| v.abs() > 1e-4),
        "M34.2b(4): cached_spec_re/im must hold precomputed Cartesian spectral coefficients"
    );
    warm.return_to_pool(&mut pool);

    // Render settled blocks and check non-silent finite clean audio + throughput
    let start = std::time::Instant::now();
    let mut last_sample = 0.0_f32;
    for _ in 0..200 {
        let out = wt.process_buffer(make_wt_batch(0.42, 0.0, 220.0, 0.0), 512, &mut pool, &ctx);
        let raw = out[0].as_audio().expect("audio").as_raw();
        last_sample = raw[raw.len() - 1];
        out.return_to_pool(&mut pool);
    }
    let elapsed = start.elapsed();
    println!("M34.2b(4): Wavetable 200 settled 4-voice spectral blocks elapsed = {elapsed:?}");
    assert!(
        last_sample.is_finite(),
        "M34.2b(4): settled wavetable output must be finite"
    );
    // 200 blocks * 512 frames * 4 unison voices = 409,600 voice-samples.
    // Unoptimized per-sample 108-harmonic sincosf took 269.78 ms in debug; precomputed settled table takes < 35 ms!
    assert!(
        elapsed.as_millis() < 60,
        "M34.2b(4): settled 4-voice spectral wavetable must use precomputed cache (< 60 ms in debug, got {elapsed:?})"
    );

    // 2. Oversampler state/latency hygiene on HardStop & reset_impl
    let mut wt_os = WavetableNode::default();
    wt_os.activate(f64::from(SR_48K), 256);
    assert_eq!(wt_os.latency_samples(), 0);
    let out_loud = wt_os.process_buffer(make_wt_batch(0.65, 1.0, 880.0, 0.0), 256, &mut pool, &ctx);
    assert_eq!(
        wt_os.latency_samples(),
        1,
        "M34.2b(4): 2x MinimumPhaseIir downsampler must report 1-sample latency when oversample=1"
    );
    assert!(rms(out_loud[0].as_audio().expect("audio").as_raw()) > 0.05);
    out_loud.return_to_pool(&mut pool);

    // Send HardStop and immediately render MIDI-gated silence with oversample = 1.0:
    // residual downsampler filter state MUST be flushed so 0 tail energy leaks!
    wt_os.handle_message(GraphMessage::HardStop);
    let out_after_stop =
        wt_os.process_buffer(make_wt_batch(0.65, 1.0, 880.0, 1.0), 256, &mut pool, &ctx);
    let max_leak = out_after_stop[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    out_after_stop.return_to_pool(&mut pool);
    set_allow_pool_expansion(false);

    assert!(
        max_leak < 1e-7,
        "M34.2b(4): HardStop must flush WavetableNode oversampler state cleanly, got leak {max_leak}"
    );
}

#[test]
fn test_m34_2b_subharmonic_blep_blamp_and_pd_additive_nyquist_hygiene() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR_44K1, 1, 0);

    // 1. SubharmonicNode: high-pitch sub-octave square (f1 = 13,200 Hz, div1_1 = 2 -> f_sub = 6,600 Hz,
    //    dt_sub = 0.14966 > 0.125 at 44.1 kHz!).
    //    Without 2-point PolyBLEP fallback above dt = 0.125, septic BLEP clamps dt to 0.125 and wraps!
    //    Compare in-band alias spur at |44100 - 5 * 6600| = 11,100 Hz against naive square wave!
    let mut sub_sq = SubharmonicNode::default();
    sub_sq.activate(f64::from(SR_44K1), 4096);
    let sq_batch = DataBatch::new(vec![
        DataValue::Control(13_200.0),               // freq1
        DataValue::Control(220.0),                  // freq2
        DataValue::Control(SUB_WAVE_SQUARE as f32), // wave1 = Square
        DataValue::Control(0.0),                    // wave2
        DataValue::Control(2.0),                    // div1_1 = 2 -> 6,600 Hz (dt = 0.14966 > 0.125)
        DataValue::Control(2.0),                    // div1_2
        DataValue::Control(2.0),                    // div2_1
        DataValue::Control(2.0),                    // div2_2
        DataValue::Control(0.0),                    // mix_osc1 = 0
        DataValue::Control(0.0),                    // mix_osc2 = 0
        DataValue::Control(0.5),                    // mix_sub1_1 = 0.5 (linear region of tanh)
        DataValue::Control(0.0),                    // mix_sub1_2 = 0
        DataValue::Control(0.0),                    // mix_sub2_1 = 0
        DataValue::Control(0.0),                    // mix_sub2_2 = 0
        DataValue::Control(0.5),                    // pulse_width = 0.5
    ]);
    let out_sq = sub_sq.process_buffer(sq_batch, 4096, &mut pool, &ctx);
    let sq_pcm = out_sq[0].as_audio().expect("audio").as_raw().to_vec();
    out_sq.return_to_pool(&mut pool);

    // Naive 6,600 Hz square reference processed through identical gain
    let naive_sq: Vec<f32> = (0..4096)
        .map(|i| {
            let p = ((i as f64) * 6_600.0 / f64::from(SR_44K1)).fract();
            let raw = if p < 0.5 { 1.0_f32 } else { -1.0_f32 };
            (raw * 0.25 * 0.75).tanh()
        })
        .collect();

    let spur_freq = 11_100.0; // |44100 - 5 * 6600| = 11,100 Hz (5th harmonic alias)
    let p_sub_fund = goertzel_power(&sq_pcm[512..], 6_600.0, SR_44K1);
    let p_sub_spur = goertzel_power(&sq_pcm[512..], spur_freq, SR_44K1);
    let p_naive_fund = goertzel_power(&naive_sq[512..], 6_600.0, SR_44K1);
    let p_naive_spur = goertzel_power(&naive_sq[512..], spur_freq, SR_44K1);

    let sub_spur_dbc = 10.0 * (p_sub_spur / p_sub_fund).log10();
    let naive_spur_dbc = 10.0 * (p_naive_spur / p_naive_fund).log10();
    let suppression_db = naive_spur_dbc - sub_spur_dbc;
    assert!(
        suppression_db >= 12.0,
        "M34.2b(5): SubharmonicNode sub-octave square must suppress alias spur at {spur_freq} Hz by >= 12 dB (naive={naive_spur_dbc:.2} dBc, sub={sub_spur_dbc:.2} dBc, diff={suppression_db:.2} dB)"
    );

    // Also verify Triangle subharmonic uses PolyBLAMP to suppress slope-corner aliasing at 3,400 Hz
    let mut sub_tri = SubharmonicNode::default();
    sub_tri.activate(f64::from(SR_44K1), 4096);
    let tri_batch = DataBatch::new(vec![
        DataValue::Control(6_800.0),                  // freq1
        DataValue::Control(220.0),                    // freq2
        DataValue::Control(SUB_WAVE_TRIANGLE as f32), // wave1 = Triangle
        DataValue::Control(0.0),
        DataValue::Control(2.0), // div1_1 = 2 -> 3,400 Hz
        DataValue::Control(2.0),
        DataValue::Control(2.0),
        DataValue::Control(2.0),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Control(0.4),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Control(0.5),
    ]);
    let out_tri = sub_tri.process_buffer(tri_batch, 4096, &mut pool, &ctx);
    let tri_pcm = out_tri[0].as_audio().expect("audio").as_raw().to_vec();
    out_tri.return_to_pool(&mut pool);

    let naive_tri: Vec<f32> = (0..4096)
        .map(|i| {
            let p = ((i as f64) * 3_400.0 / f64::from(SR_44K1)).fract() as f32;
            let raw = 2.0 * (2.0 * p - 1.0).abs() - 1.0;
            (raw * 0.2 * 0.75).tanh()
        })
        .collect();
    // 7th harmonic of 3400 Hz is 23,800 Hz -> folds to 44100 - 23800 = 20,300 Hz;
    // 9th harmonic is 30,600 Hz -> folds to 44100 - 30600 = 13,500 Hz!
    let tri_spur_hz = 13_500.0;
    let tri_spur_dbc = 10.0
        * (goertzel_power(&tri_pcm[512..], tri_spur_hz, SR_44K1)
            / goertzel_power(&tri_pcm[512..], 3_400.0, SR_44K1))
        .log10();
    let naive_tri_spur_dbc = 10.0
        * (goertzel_power(&naive_tri[512..], tri_spur_hz, SR_44K1)
            / goertzel_power(&naive_tri[512..], 3_400.0, SR_44K1))
        .log10();
    assert!(
        naive_tri_spur_dbc - tri_spur_dbc >= 12.0,
        "M34.2b(5): SubharmonicNode triangle must apply PolyBLAMP (>= 12 dB alias suppression, naive={naive_tri_spur_dbc:.2} dBc vs tri={tri_spur_dbc:.2} dBc)"
    );

    // 2. AdditiveNode: gate harmonics >= 0.49 * sample_rate (21,609 Hz at 44.1 kHz)
    // MIDI 103 (G7 = 3135.96 Hz) * harmonic 7 = 21,951.7 Hz (between 0.49 * sr and 0.50 * sr!)
    let mut add = AdditiveNode::default();
    add.activate(f64::from(SR_44K1), 512);
    let mut mags = vec![0.0_f32; 64];
    mags[7] = 1.0; // ONLY 7th harmonic active (21,951.7 Hz >= 0.49 * 44,100 = 21,609 Hz)
    add.handle_message(GraphMessage::Custom(Arc::new(
        AdditiveCommand::SetMagnitudes(mags),
    )));
    add.handle_message(GraphMessage::TriggerNote {
        note: 103, // 3135.96 Hz -> 7th partial = 21,951.7 Hz
        velocity: 100.0,
    });
    let mut add_pcm = Vec::new();
    for _ in 0..4 {
        let out = add.process_buffer(
            DataBatch::new(vec![
                DataValue::None,
                DataValue::Control(1.0),
                DataValue::Control(0.0),
            ]),
            512,
            &mut pool,
            &ctx,
        );
        add_pcm.extend_from_slice(out[0].as_audio().expect("audio").as_raw());
        out.return_to_pool(&mut pool);
    }
    assert!(
        rms(&add_pcm[128..]) < 1e-6,
        "M34.2b(5): AdditiveNode must gate partials >= 0.49 * sample_rate (21,951.7 Hz), got RMS {}",
        rms(&add_pcm[128..])
    );

    // 3. PhaseDistortionNode & Kernel: NaN-free at extreme dcw 0.0 / 1.0 and wrap-safe f64 phase
    for wf in 0..=7 {
        for &dcw in &[0.0_f32, 1.0, -10.0, 10.0, f32::NAN] {
            for &ph in &[0.0_f32, 0.5, 0.999_999, -1e6, 1e6, f32::NAN] {
                let s = PhaseDistortionKernel::evaluate_sample(ph, dcw, wf, 1.0);
                assert!(
                    s.is_finite() && (-1.05..=1.05).contains(&s),
                    "M34.2b(5): PhaseDistortionKernel wf={wf} dcw={dcw} ph={ph} produced invalid sample {s}"
                );
            }
        }
    }

    let mut pd = PhaseDistortionNode::default();
    pd.activate(f64::from(SR_48K), 1024);
    let ctx_pd = ProcessContext::new(SR_48K, 1, 0);
    for &dcw_ext in &[0.0_f32, 1.0] {
        let out = pd.process_buffer(
            DataBatch::new(vec![
                DataValue::Control(440.0),
                DataValue::Control(dcw_ext),
                DataValue::Control(7.0), // SawPulse
                DataValue::Control(1.0),
                DataValue::Control(0.0),
                DataValue::Control(1.0),
            ]),
            1024,
            &mut pool,
            &ctx_pd,
        );
        let raw = out[0].as_audio().expect("audio").as_raw();
        assert!(
            raw.iter().all(|s| s.is_finite()),
            "M34.2b(5): PhaseDistortionNode output must be finite at extreme dcw={dcw_ext}"
        );
        out.return_to_pool(&mut pool);
    }
    set_allow_pool_expansion(false);
}
