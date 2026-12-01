//! Oscillator, `PolySynth`, Synth, and Waveguide Behavioral Verification Suite:
//! 1. `blep::BLEP_MAX_PHASE_INC == 0.125` + 2-point `PolyBLEP` fallback for `0.125 < dt < 0.5` + Nyquist mute (`dt >= 0.5`).
//! 2. Secondary & unison oscillator `dt` scaling (`dt * ratio`) + `f64` `cont_phase` fractional wrap precision.
//! 3. Zero-DC asymmetric PWM (`duty = 0.15` / `0.85` -> `|DC| < 1e-3`) in `LiteOscillator` and `OscillatorVoice`.
//! 4. `PolySynth` live `attack_curve`, `decay_curve`, `release_curve` (`parameter_index` + curved trajectories).
//! 5. `PolySynth` `+4` steal-headroom slots, `voices <= 32`, first-note mono snap, held-note trill stack, & MPE `NoteOff` safety.
//! 6. `SynthNode` / `VoiceManager` `max_voices` cap, idle smoother snap, independent amp/filter curves, & simultaneous `vibrato_delay` + LFO.
//! 7. `WaveguideNode` DC-free excitation (`feedback = 0.995` -> `|DC| < 1e-3`), headroom, & settled trig/div cache.

use tonband::{
    buffer_pool::AudioBufferPool,
    data_model::{NodeState, Waveform},
    dsp::{blep, oscillator::LiteOscillator},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        PolySynthNode, SynthNode,
        poly_synth::{OscillatorVoice, PolySynthPatch, PolySynthState, Voice},
        waveguide::WaveguideNode,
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

fn mean_dc(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s)).sum();
    (sum / samples.len() as f64) as f32
}

#[test]
fn test_m34_2a_osc_blep_max_phase_inc_and_2pt_fallback_above_fs_over_8() {
    // 1. Septic 8-point BLEP non-overlapping limit for ±4 sample half-support is 1 / 8 = 0.125.
    assert!(
        (blep::BLEP_MAX_PHASE_INC - 0.125).abs() < 1e-6,
        "M34.2a(1): BLEP_MAX_PHASE_INC must be 0.125 (1 / 8), got {}",
        blep::BLEP_MAX_PHASE_INC
    );

    // 2. Existing C6 (1046.5 Hz, dt = 0.0237 < 0.125) septic suppression >= 50 dBc must hold.
    let mut osc_c6 = LiteOscillator::default();
    let inc_c6 = 1_046.5 / SR_44K1;
    let c6_samples: Vec<f32> = (0..88_200)
        .map(|_| osc_c6.process_sample(inc_c6, Waveform::Saw))
        .skip(4_096)
        .collect();
    let c6_fund = goertzel_power(&c6_samples, 1_046.5, SR_44K1);
    for h in [23_u32, 24, 25, 26, 27] {
        let alias_hz = SR_44K1 - (h as f32) * 1_046.5;
        let sup_db = 10.0 * (c6_fund / goertzel_power(&c6_samples, alias_hz, SR_44K1)).log10();
        assert!(
            sup_db >= 50.0,
            "M34.2a(1): C6 folded harmonic {h} ({alias_hz:.0} Hz) suppression {sup_db:.1} dB < 50 dB"
        );
    }

    // 3. 4,000 Hz at 44.1 kHz (dt = 0.0907 in (0.0625, 0.125]) must get full septic BLEP without dt=0.0625 clamping.
    let mut osc_4k = LiteOscillator::default();
    let inc_4k = 4_000.0 / SR_44K1;
    let s_4k: Vec<f32> = (0..44_100)
        .map(|_| osc_4k.process_sample(inc_4k, Waveform::Saw))
        .skip(2_048)
        .collect();
    let p_4k_fund = goertzel_power(&s_4k, 4_000.0, SR_44K1);
    // 11th harmonic (44,000 Hz) folds to 44,100 - 44,000 = 100 Hz!
    let sup_4k_h11_db = 10.0 * (p_4k_fund / goertzel_power(&s_4k, 100.0, SR_44K1)).log10();
    assert!(
        sup_4k_h11_db >= 42.0,
        "M34.2a(1): 4 kHz saw (dt=0.0907 <= 0.125) must suppress 100 Hz folded H11 by >= 42 dBc, got {sup_4k_h11_db:.1} dBc"
    );

    // 4. High note 9,600 Hz at 44.1 kHz (dt = 0.2177 > 0.125) falls back to 2-point PolyBLEP cleanly:
    //    midpoint t=0.5 has 0.0 residual (no ±4-sample window overlap) and folded H3 (15.3 kHz) is suppressed vs naive saw.
    let dt_high = 9_600.0 / SR_44K1;
    assert_eq!(
        blep::bipolar_blep(0.5, dt_high),
        0.0,
        "M34.2a(1): 2-point PolyBLEP fallback for dt={dt_high:.4} > 0.125 must be 0.0 at t=0.5"
    );
    let mut osc_hi = LiteOscillator::default();
    let mut ph_naive = 0.0_f32;
    let mut hi_blep = Vec::with_capacity(32_768);
    let mut hi_naive = Vec::with_capacity(32_768);
    for _ in 0..32_768 {
        hi_blep.push(osc_hi.process_sample(dt_high, Waveform::Saw));
        hi_naive.push(2.0 * ph_naive - 1.0);
        ph_naive = (ph_naive + dt_high).fract();
    }
    // H3 = 28,800 Hz folds to 44,100 - 28,800 = 15,300 Hz.
    let alias_h3_hz = SR_44K1 - 3.0 * 9_600.0;
    let blep_sup = 10.0
        * (goertzel_power(&hi_blep, 9_600.0, SR_44K1)
            / goertzel_power(&hi_blep, alias_h3_hz, SR_44K1))
        .log10();
    let naive_sup = 10.0
        * (goertzel_power(&hi_naive, 9_600.0, SR_44K1)
            / goertzel_power(&hi_naive, alias_h3_hz, SR_44K1))
        .log10();
    assert!(
        blep_sup - naive_sup >= 10.0,
        "M34.2a(1): 9.6 kHz 2-pt PolyBLEP fallback must beat naive saw alias suppression by >= 10 dB ({blep_sup:.1} vs {naive_sup:.1} dB)"
    );

    // 5. Above Nyquist (dt >= 0.5) must output bandlimited 0.0 without aliasing.
    let mut osc_nyq = LiteOscillator::default();
    for _ in 0..64 {
        let s = osc_nyq.process_sample(0.55, Waveform::Saw);
        assert!(
            s.abs() < 1e-6,
            "M34.2a(1): phase_inc >= 0.5 must mute to 0.0 without aliasing, got {s}"
        );
    }
}

#[test]
fn test_m34_2a_secondary_and_unison_dt_scaling_and_cont_phase_f64_precision() {
    let ctx = ProcessContext::new(SR_48K, 1, 0);

    // 1. Secondary Saw +24 st (ratio = 4.0) over 1,100 Hz primary -> 4,400 Hz secondary (dt_sec = 0.0917).
    //    H11 = 48,400 Hz folds to 400 Hz! Must be suppressed >= 40 dBc below 4,400 Hz fundamental.
    let mut voice = OscillatorVoice::new(PolySynthPatch::Sine, 1_100.0, 1.0, SR_48K);
    voice.waveform_secondary = Some(PolySynthPatch::Saw);
    voice.osc_mix = 1.0;
    voice.osc_mix_smoother.reset(1.0);
    voice.osc_detune = 24.0;
    voice.osc_detune_smoother.reset(24.0);
    voice.cutoff = 20_000.0;
    voice.pitch_drift = 0.0;
    voice.attack = 0.0005;
    voice.sustain = 1.0;
    let mut buf = vec![0.0_f32; 32_768];
    voice.process(&mut buf, 0, &ctx, 0);
    let steady = &buf[4_096..];
    let p_sec_fund = goertzel_power(steady, 4_400.0, SR_48K);
    let p_sec_alias_400 = goertzel_power(steady, 400.0, SR_48K);
    let sec_sup_db = 10.0 * (p_sec_fund / p_sec_alias_400).log10();
    assert!(
        sec_sup_db >= 40.0,
        "M34.2a(1b): Secondary Saw (+24 st = 4.4 kHz) folded H11 at 400 Hz must be >= 40 dBc down (requires dt * ratio), got {sec_sup_db:.1} dBc"
    );

    // Secondary above Nyquist (7,000 Hz * 4 = 28,000 Hz > 24,000 Hz) must mute cleanly (osc_mix = 1.0).
    let mut voice_nyq = OscillatorVoice::new(PolySynthPatch::Sine, 7_000.0, 1.0, SR_48K);
    voice_nyq.waveform_secondary = Some(PolySynthPatch::Saw);
    voice_nyq.osc_mix = 1.0;
    voice_nyq.osc_mix_smoother.reset(1.0);
    voice_nyq.osc_detune = 24.0;
    voice_nyq.osc_detune_smoother.reset(24.0);
    voice_nyq.cutoff = 20_000.0;
    voice_nyq.pitch_drift = 0.0;
    voice_nyq.attack = 0.0005;
    voice_nyq.sustain = 1.0;
    let mut nyq_buf = vec![0.0_f32; 4_096];
    voice_nyq.process(&mut nyq_buf, 0, &ctx, 0);
    assert!(
        rms(&nyq_buf[512..]) < 1e-4,
        "M34.2a(1b): Secondary oscillator above Nyquist (28 kHz @ 48 kHz) must mute cleanly, got rms={}",
        rms(&nyq_buf[512..])
    );

    // 2. `cont_phase` f64 fractional precision near CONT_PHASE_MODULUS (e.g. 2040.0 cycles):
    //    At 55 Hz (dt = 0.0011458), f32 truncation of 2040.xxx has ULP 1/8192 = 1.22e-4 (>10% step error!),
    //    creating quantization spurs > -72 dBc. With f64 fractional wrap, recurrence residual stays < 2e-3.
    let f0 = 55.0_f32;
    let mut v_long = OscillatorVoice::new(PolySynthPatch::Sine, f0, 0.5, SR_48K);
    v_long.set_start_phase(2_040.0);
    v_long.cutoff = 20_000.0;
    v_long.filter_keytrack = 0.0;
    v_long.vel_mod.amp_gain = 1.0;
    v_long.attack = 0.0001;
    v_long.sustain = 1.0;
    v_long.pitch_drift = 0.0;
    let mut warm = [0.0_f32; 256];
    v_long.process(&mut warm, 0, &ctx, 0);

    let mut long_buf = vec![0.0_f32; 4_096];
    v_long.process(&mut long_buf, 256, &ctx, 0);
    let expected_frac =
        ((v_long.cont_phase & ((1_u64 << 53) - 1)) as f64 / ((1_u64 << 53) as f64)) as f32;
    assert!(
        (v_long.phase - expected_frac).abs() < 2e-6,
        "M34.2a(1c): voice.phase ({}) must match Q11.53 fractional cont_phase ({expected_frac})",
        v_long.phase
    );
    let twice_cos = 2.0 * (core::f64::consts::TAU * f64::from(f0 / SR_48K)).cos();
    let peak = long_buf
        .iter()
        .fold(0.0_f64, |a, &s| a.max(f64::from(s).abs()))
        .max(1e-9);
    let max_rec_err = long_buf
        .windows(3)
        .map(|w| (f64::from(w[2]) + f64::from(w[0]) - twice_cos * f64::from(w[1])).abs())
        .fold(0.0_f64, f64::max)
        / peak;
    assert!(
        max_rec_err < 1.5e-4,
        "M34.2a(1c): Sine at cont_phase=2040 must preserve f64 fractional precision without f32 staircase jitter, got normalized recurrence residual {max_rec_err:.6}"
    );
}

#[test]
fn test_m34_2a_zero_dc_asymmetric_pwm_oscillator_and_voice() {
    let inc = 220.0 / SR_48K;
    for &duty in &[0.15_f32, 0.85_f32] {
        let mut osc = LiteOscillator::default();
        let samples: Vec<f32> = (0..48_000)
            .map(|_| osc.process_sample_pw(inc, duty, Waveform::Square))
            .collect();
        let dc = mean_dc(&samples).abs();
        assert!(
            dc < 1e-3,
            "M34.2a(1d): LiteOscillator Square PWM at duty={duty} must have |DC| < 1e-3, got {dc:.5}"
        );
        assert!(
            rms(&samples) > 0.4,
            "M34.2a(1d): PWM at duty={duty} must retain full AC energy"
        );
    }

    // OscillatorVoice Pulse with timbre = 0.875 -> duty = 0.5 + 0.875 * 0.4 = 0.85
    let ctx = ProcessContext::new(SR_48K, 1, 0);
    let mut voice = OscillatorVoice::new(PolySynthPatch::Pulse, 220.0, 1.0, SR_48K);
    voice.timbre = 0.875;
    voice.timbre_smoother.reset(0.875);
    voice.cutoff = 20_000.0;
    voice.attack = 0.0001;
    voice.sustain = 1.0;
    let mut vbuf = vec![0.0_f32; 48_000];
    voice.process(&mut vbuf, 0, &ctx, 0);
    let v_dc = mean_dc(&vbuf[2_048..]).abs();
    assert!(
        v_dc < 1e-3,
        "M34.2a(1d): OscillatorVoice Pulse at duty=0.85 must have |DC| < 1e-3, got {v_dc:.5}"
    );
}

#[test]
fn test_m34_2a_polysynth_live_amp_curves_parameter_index_and_trajectories() {
    let mut state = PolySynthState::default();
    let idx_atk = state
        .parameter_index("attack_curve")
        .expect("M34.2a(2a): PolySynthState::parameter_index must expose attack_curve");
    let idx_dec = state
        .parameter_index("decay_curve")
        .expect("M34.2a(2a): PolySynthState::parameter_index must expose decay_curve");
    let idx_rel = state
        .parameter_index("release_curve")
        .expect("M34.2a(2a): PolySynthState::parameter_index must expose release_curve");

    state.set_parameter_fast(idx_atk, 0.75);
    state.set_parameter_fast(idx_dec, -0.75);
    state.set_parameter_fast(idx_rel, 0.65);
    assert!((state.attack_curve - 0.75).abs() < 1e-6);
    assert!((state.decay_curve - (-0.75)).abs() < 1e-6);
    assert!((state.release_curve - 0.65).abs() < 1e-6);

    let mut pool = AudioBufferPool::new();
    let frames = 256usize;

    // Helper rendering mono energy trajectory from PolySynthNode
    let mut render_curve = |atk: f32,
                            dec: f32,
                            sus: f32,
                            rel: f32,
                            atk_c: f32,
                            dec_c: f32,
                            rel_c: f32,
                            note_off_block: Option<usize>,
                            total_blocks: usize|
     -> Vec<f32> {
        let mut node = PolySynthNode::new(4);
        node.activate_impl(f64::from(SR_48K), frames);
        node.set_parameter(
            "waveform",
            DataValue::Control(PolySynthPatch::Sine.to_f32()),
        );
        node.set_parameter("cutoff", DataValue::Control(20_000.0));
        node.set_parameter("attack", DataValue::Control(atk));
        node.set_parameter("decay", DataValue::Control(dec));
        node.set_parameter("sustain", DataValue::Control(sus));
        node.set_parameter("release", DataValue::Control(rel));
        node.set_parameter("attack_curve", DataValue::Control(atk_c));
        node.set_parameter("decay_curve", DataValue::Control(dec_c));
        node.set_parameter("release_curve", DataValue::Control(rel_c));
        node.set_parameter("pitch_drift", DataValue::Control(0.0));

        let mut mono = Vec::with_capacity(total_blocks * frames);
        for b in 0..total_blocks {
            let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
            if b == 0 {
                node.handle_midi_event_impl(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: 69,
                        velocity: 1.0,
                    },
                });
            }
            if note_off_block == Some(b) {
                node.handle_midi_event_impl(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note: 69,
                        velocity: 0.0,
                    },
                });
            }
            let mut out = node.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
            let raw = out[0].as_audio().expect("audio").as_raw();
            for pair in raw.as_chunks::<2>().0 {
                mono.push(f32::midpoint(pair[0], pair[1]));
            }
            out.clear(&mut pool);
        }
        mono
    };

    // Attack curve: attack = 0.20 s (9,600 samples). Midpoint window [2400..7200].
    let atk_concave = render_curve(0.20, 0.20, 1.0, 0.20, -0.8, -0.5, -0.5, None, 45);
    let atk_convex = render_curve(0.20, 0.20, 1.0, 0.20, 0.8, -0.5, -0.5, None, 45);
    let atk_ratio_db =
        20.0 * (rms(&atk_convex[2_400..7_200]) / rms(&atk_concave[2_400..7_200]).max(1e-7)).log10();
    assert!(
        atk_ratio_db >= 6.0,
        "M34.2a(2a): Convex attack_curve=+0.8 must exceed concave -0.8 by >= 6 dB mid-attack, got {atk_ratio_db:.2} dB"
    );

    // Decay curve: attack = 0.001 s, decay = 0.24 s (11,520 samples), sustain = 0.0. Midpoint window [3000..8500].
    let dec_concave = render_curve(0.001, 0.24, 0.0, 0.20, 0.0, -0.8, -0.5, None, 50);
    let dec_convex = render_curve(0.001, 0.24, 0.0, 0.20, 0.0, 0.8, -0.5, None, 50);
    let dec_ratio_db =
        20.0 * (rms(&dec_convex[3_000..8_500]) / rms(&dec_concave[3_000..8_500]).max(1e-7)).log10();
    assert!(
        dec_ratio_db >= 6.0,
        "M34.2a(2a): Convex decay_curve=+0.8 must exceed concave -0.8 by >= 6 dB mid-decay, got {dec_ratio_db:.2} dB"
    );

    // Release curve: sustain = 1.0, NoteOff at block 10 (frame 2560), release = 0.24 s. Window [5500..11000].
    let rel_concave = render_curve(0.001, 0.05, 1.0, 0.24, 0.0, -0.5, -0.8, Some(10), 60);
    let rel_convex = render_curve(0.001, 0.05, 1.0, 0.24, 0.0, -0.5, 0.8, Some(10), 60);
    let rel_ratio_db = 20.0
        * (rms(&rel_convex[5_500..11_000]) / rms(&rel_concave[5_500..11_000]).max(1e-7)).log10();
    assert!(
        rel_ratio_db >= 6.0,
        "M34.2a(2a): Convex release_curve=+0.8 must exceed concave -0.8 by >= 6 dB mid-release, got {rel_ratio_db:.2} dB"
    );
}

#[test]
fn test_m34_2a_polysynth_steal_headroom_max_voices_32_mono_glide_trill_and_mpe() {
    let mut pool = AudioBufferPool::new();
    let frames = 256usize;

    // 1. max_voices up to 32 + +4 steal-headroom slots
    let mut poly32 = PolySynthNode::new(32);
    poly32.activate_impl(f64::from(SR_48K), frames);
    assert_eq!(
        poly32.max_voices, 32,
        "M34.2a(2b): PolySynthNode::new(32) must support 32 voices (not clamp to 16)"
    );
    assert!(
        poly32.voices.len() >= 36,
        "M34.2a(2b): PolySynthNode::new(32) must allocate +4 steal-headroom slots (>= 36), got {}",
        poly32.voices.len()
    );
    for n in 0..32u8 {
        poly32.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 36 + n,
                velocity: 0.7,
            },
        });
    }
    let ctx0 = ProcessContext::new(SR_48K, 2, 0);
    let mut out32 = poly32.process_buffer(DataBatch::default(), frames, &mut pool, &ctx0);
    out32.clear(&mut pool);
    assert!(
        poly32.active_voices_impl() >= 32,
        "M34.2a(2b): All 32 chord voices must sound simultaneously, got {}",
        poly32.active_voices_impl()
    );

    // Also verify dynamic resize via set_parameter("voices", 24) on PolySynthNode::new(8)
    let mut poly_dyn = PolySynthNode::new(8);
    poly_dyn.set_parameter("voices", DataValue::Control(24.0));
    assert_eq!(poly_dyn.max_voices, 24);
    assert!(poly_dyn.voices.len() >= 28);

    // 2. Steal headroom crossfade: max_voices = 4, trigger 4 notes, sustain, then trigger 4 new notes:
    //    during the 10 ms fast-release window, stolen voices crossfade in the +4 headroom slots!
    let mut poly4 = PolySynthNode::new(4);
    poly4.activate_impl(f64::from(SR_48K), frames);
    poly4.set_parameter(
        "waveform",
        DataValue::Control(PolySynthPatch::Sine.to_f32()),
    );
    poly4.set_parameter("attack", DataValue::Control(0.002));
    poly4.set_parameter("sustain", DataValue::Control(1.0));
    poly4.set_parameter("release", DataValue::Control(0.5));
    for &n in &[60u8, 64, 67, 71] {
        poly4.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: n,
                velocity: 0.85,
            },
        });
    }
    let mut prev_l = 0.0_f32;
    let mut max_step = 0.0_f32;
    for b in 0..8 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        if b == 4 {
            for &n in &[62u8, 65, 69, 72] {
                poly4.handle_midi_event_impl(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: n,
                        velocity: 0.85,
                    },
                });
            }
        }
        let mut out = poly4.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        let raw = out[0].as_audio().expect("audio").as_raw();
        for pair in raw.as_chunks::<2>().0 {
            if b >= 3 {
                max_step = max_step.max((pair[0] - prev_l).abs());
            }
            prev_l = pair[0];
        }
        if b == 4 {
            assert_eq!(
                poly4.active_voices_impl(),
                4,
                "M34.2a(2b): Logical non-fast-releasing polyphony must remain capped at max_voices=4"
            );
            assert!(
                poly4.sounding_voices_count() > 4,
                "M34.2a(2b): During chord steal crossfade, headroom slots must keep stolen voices fading alongside 4 new voices, got {}",
                poly4.sounding_voices_count()
            );
        }
        out.clear(&mut pool);
    }
    assert!(
        max_step < 0.12,
        "M34.2a(2b): Chord voice steal crossfade must be click-free (max_step={max_step:.4})"
    );

    // 3. Mono/Legato first-note snap from idle + held-note trill stack return!
    let mut mono = PolySynthNode::new(8);
    mono.activate_impl(f64::from(SR_48K), frames);
    mono.set_parameter(
        "waveform",
        DataValue::Control(PolySynthPatch::Sine.to_f32()),
    );
    mono.set_parameter("voice_mode", DataValue::Control(2.0)); // Legato
    mono.set_parameter("glide", DataValue::Control(0.60));
    mono.set_parameter("attack", DataValue::Control(0.001));
    mono.set_parameter("sustain", DataValue::Control(1.0));
    mono.set_parameter("release", DataValue::Control(0.02));
    mono.set_parameter("pitch_drift", DataValue::Control(0.0));

    // Play first note from idle: C2 (MIDI 36 = 65.406 Hz). Must NOT glide down from 440 Hz!
    mono.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36,
            velocity: 0.9,
        },
    });
    let mut first_note_mono = Vec::with_capacity(4 * frames);
    for b in 0..4 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let mut out = mono.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        for pair in out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .as_chunks::<2>()
            .0
        {
            first_note_mono.push(pair[0]);
        }
        out.clear(&mut pool);
    }
    let p_c2 = goertzel_power(&first_note_mono[128..], 65.406, SR_48K);
    let p_a4 = goertzel_power(&first_note_mono[128..], 440.0, SR_48K);
    assert!(
        p_c2 > p_a4 * 100.0,
        "M34.2a(2c): First mono/legato note from idle must snap immediately to C2 (65.4 Hz) instead of gliding from 440 Hz!"
    );

    // Trill: while C2 (36) is still held, press C4 (60 = 261.63 Hz), render 12 blocks, then release C4 (60)!
    mono.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.9,
        },
    });
    for b in 4..16 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let mut out = mono.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        out.clear(&mut pool);
    }
    // Release upper trill note 60 while lower note 36 is STILL held!
    mono.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    let mut trill_return = Vec::with_capacity(20 * frames);
    for b in 16..36 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let mut out = mono.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        for pair in out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .as_chunks::<2>()
            .0
        {
            trill_return.push(pair[0]);
        }
        out.clear(&mut pool);
    }
    let tail_slice = &trill_return[12 * frames..];
    assert!(
        rms(tail_slice) > 0.05,
        "M34.2a(2c): Releasing upper trill note while lower note 36 is held must NOT silence the mono voice (rms={})",
        rms(tail_slice)
    );
    let p_ret_c2 = goertzel_power(tail_slice, 65.406, SR_48K);
    let p_ret_c4 = goertzel_power(tail_slice, 261.626, SR_48K);
    assert!(
        p_ret_c2 > p_ret_c4 * 20.0,
        "M34.2a(2c): Held-note stack must glide back to still-held C2 (65.4 Hz) after releasing C4!"
    );

    // 4. MPE channel isolation: stale NoteOff for previous note on same MPE channel must not kill new note or clear channel_map!
    let mut mpe = PolySynthNode::new(8);
    mpe.activate_impl(f64::from(SR_48K), frames);
    mpe.state.channel_map[2] = Some(PolySynthPatch::Saw);
    mpe.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 2,
            note: 60,
            velocity: 0.8,
        },
    });
    let mut out = mpe.process_buffer(
        DataBatch::default(),
        frames,
        &mut pool,
        &ProcessContext::new(SR_48K, 2, 0),
    );
    out.clear(&mut pool);
    // Retarget channel 2 in mono/MPE or trigger note 64 on channel 2, then send stale NoteOff(channel=2, note=60)
    mpe.set_parameter("voice_mode", DataValue::Control(1.0));
    mpe.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 2,
            note: 64,
            velocity: 0.8,
        },
    });
    mpe.handle_midi_event_impl(TimedMidiEvent {
        timing: 16,
        event: MidiEvent::NoteOff {
            channel: 2,
            note: 60,
            velocity: 0.0,
        },
    });
    // Release note 60 first so it isn't in held stack, wait — note 64 was triggered after 60, so releasing 60 removes 60 from stack while keeping 64 active AND channel 2 pitch-bendable!
    mpe.handle_midi_event_impl(TimedMidiEvent {
        timing: 32,
        event: MidiEvent::PitchBend {
            channel: 2,
            value: 0.25,
        },
    });
    let mut out2 = mpe.process_buffer(
        DataBatch::default(),
        frames,
        &mut pool,
        &ProcessContext::new(SR_48K, 2, frames as u64),
    );
    out2.clear(&mut pool);
    assert_eq!(
        mpe.state.channel_map[2],
        Some(PolySynthPatch::Saw),
        "M34.2a(2c): Stale NoteOff on MPE channel 2 must preserve channel_map[2]"
    );
    assert!(
        mpe.voices[0].as_ref().is_some_and(|v| v.is_held()),
        "M34.2a(2c): Stale NoteOff(note=60) on channel 2 must not release active note=64!"
    );
}

#[test]
fn test_m34_2a_synth_node_max_voices_smoother_snap_independent_curves_and_simultaneous_vibrato_lfo()
{
    let mut pool = AudioBufferPool::new();
    let frames = 256usize;

    // 1. SynthNode max_voices cap (with +4 steal fadeout slots, steady non-dying voices MUST <= max_voices!)
    let mut synth = SynthNode::new(8);
    synth.activate(f64::from(SR_48K), frames);
    synth.set_parameter("voices", DataValue::Control(2.0));
    synth.set_parameter("sustain", DataValue::Control(0.9));
    synth.set_parameter("release", DataValue::Control(0.8));
    for &n in &[48u8, 52, 55, 60, 64, 67] {
        synth.handle_midi_event(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: n,
                velocity: 0.85,
            },
        });
    }
    // Render 8 blocks (~42 ms > 10 ms fast steal fadeout)
    for b in 0..8 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let mut out = synth.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        out.clear(&mut pool);
    }
    assert!(
        synth.active_voices() <= 2,
        "M34.2a(3a): SynthNode with max_voices=2 must cap active non-dying voices to <= 2, got {}",
        synth.active_voices()
    );

    // 2. Idle smoother advance/snap: after idle blocks at cutoff=150 Hz + prior note 36 released to idle,
    //    jumping cutoff to 12,000 Hz with glide=0.4 on a fresh NoteOn(72) from all-idle must snap pitch & cutoff!
    let mut synth_snap = SynthNode::new(4);
    synth_snap.activate(f64::from(SR_48K), frames);
    synth_snap.set_parameter("osc1_waveform", DataValue::Control(3.0)); // Sine
    synth_snap.set_parameter("osc_mix", DataValue::Control(0.0));
    synth_snap.set_parameter("sub_level", DataValue::Control(0.0));
    synth_snap.set_parameter("cutoff", DataValue::Control(150.0));
    synth_snap.set_parameter("env_mod", DataValue::Control(0.0));
    synth_snap.set_parameter("glide", DataValue::Control(0.45));
    synth_snap.set_parameter("attack", DataValue::Control(0.0005));
    synth_snap.set_parameter("release", DataValue::Control(0.005));
    // Trigger & release note 36 until completely idle
    synth_snap.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 36,
            velocity: 0.9,
        },
    });
    synth_snap.handle_midi_event(TimedMidiEvent {
        timing: 32,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 36,
            velocity: 0.0,
        },
    });
    for b in 0..8 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let mut out = synth_snap.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        out.clear(&mut pool);
    }
    assert_eq!(synth_snap.active_voices(), 0);

    // Now while idle, step cutoff to 12,000 Hz and trigger C5 (MIDI 72 = 523.25 Hz):
    // must NOT glide up from stale note 36 (65.4 Hz) and must NOT be muffled by un-advanced 150 Hz smoother!
    synth_snap.set_parameter("cutoff", DataValue::Control(12_000.0));
    synth_snap.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 72,
            velocity: 1.0,
        },
    });
    let ctx_snap = ProcessContext::new(SR_48K, 2, (8 * frames) as u64);
    let mut snap_batch = DataBatch::default();
    snap_batch.push(DataValue::None); // midi (already queued via handle_midi_event)
    snap_batch.push(DataValue::Control(12_000.0)); // cutoff input
    let mut out_snap = synth_snap.process_buffer(snap_batch, frames, &mut pool, &ctx_snap);
    let snap_mono: Vec<f32> = out_snap[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| p[0])
        .collect();
    out_snap.clear(&mut pool);
    let p_c5 = goertzel_power(&snap_mono[32..], 523.25, SR_48K);
    let p_c2 = goertzel_power(&snap_mono[32..], 65.41, SR_48K);
    assert!(
        p_c5 > p_c2 * 50.0 && rms(&snap_mono[32..]) > 0.02,
        "M34.2a(3b): Fresh NoteOn from all-idle must snap pitch & cutoff smoother immediately (rms={}, p_c5={p_c5:.2e}, p_c2={p_c2:.2e})",
        rms(&snap_mono[32..])
    );

    // 3. Independent amp vs filter envelope curves
    let mut synth_curves = SynthNode::new(4);
    synth_curves.set_parameter("attack_curve", DataValue::Control(0.8));
    synth_curves.set_parameter("decay_curve", DataValue::Control(0.6));
    synth_curves.set_parameter("release_curve", DataValue::Control(0.4));
    synth_curves.set_parameter("filter_attack_curve", DataValue::Control(-0.7));
    synth_curves.set_parameter("filter_decay_curve", DataValue::Control(-0.5));
    synth_curves.set_parameter("filter_release_curve", DataValue::Control(-0.3));
    assert_eq!(
        synth_curves.get_parameter("attack_curve"),
        Some(DataValue::Control(0.8)),
        "M34.2a(3c): attack_curve must remain independent of filter_*_curve"
    );
    assert_eq!(
        synth_curves.get_parameter("decay_curve"),
        Some(DataValue::Control(0.6))
    );
    assert_eq!(
        synth_curves.get_parameter("release_curve"),
        Some(DataValue::Control(0.4))
    );
    assert_eq!(
        synth_curves.get_parameter("filter_attack_curve"),
        Some(DataValue::Control(-0.7))
    );

    // 4. Live vibrato_delay (0..5 s) AND simultaneous vibrato + main LFO (Amp tremolo)
    let mut synth_vib = SynthNode::new(4);
    synth_vib.activate(f64::from(SR_48K), frames);
    synth_vib.set_parameter("osc1_waveform", DataValue::Control(3.0)); // Sine
    synth_vib.set_parameter("osc_mix", DataValue::Control(0.0));
    synth_vib.set_parameter("sub_level", DataValue::Control(0.0));
    synth_vib.set_parameter("attack", DataValue::Control(0.001));
    synth_vib.set_parameter("sustain", DataValue::Control(1.0));
    synth_vib.set_parameter("vibrato_rate", DataValue::Control(6.0));
    synth_vib.set_parameter("vibrato_depth", DataValue::Control(1.0)); // 1 semitone peak
    synth_vib.set_parameter("vibrato_delay", DataValue::Control(0.30)); // 300 ms delay
    synth_vib.set_parameter("lfo_rate", DataValue::Control(8.0));
    synth_vib.set_parameter("lfo_depth", DataValue::Control(0.9));
    synth_vib.set_parameter("lfo_dest", DataValue::Control(1.0)); // LFO_DEST_AMP

    synth_vib.handle_midi_event(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69, // 440 Hz
            velocity: 1.0,
        },
    });
    // Render 100 blocks (~0.533 s) passing matching LFO inputs
    let mut vib_samples = Vec::with_capacity(100 * frames);
    for b in 0..100 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let batch = DataBatch::new(vec![
            DataValue::None,              // midi
            DataValue::Control(20_000.0), // cutoff
            DataValue::Control(0.0),      // resonance
            DataValue::Control(0.0),      // detune
            DataValue::Control(0.0),      // env_mod
            DataValue::Control(0.001),    // attack
            DataValue::Control(0.2),      // decay
            DataValue::Control(1.0),      // sustain
            DataValue::Control(0.3),      // release
            DataValue::Control(0.0),      // spread
            DataValue::Control(0.0),      // drive
            DataValue::Control(0.0),      // noise
            DataValue::Control(0.0),      // timbre
            DataValue::Control(8.0),      // lfo_rate
            DataValue::Control(0.9),      // lfo_depth
            DataValue::Control(3.0),      // lfo_shape (Sine)
            DataValue::Control(1.0),      // lfo_dest (Amp)
            DataValue::Control(0.0),      // lfo_sync
            DataValue::Control(0.5),      // pwm
            DataValue::Control(0.0),      // pitch
            DataValue::Control(3.0),      // osc1_waveform (Sine)
            DataValue::Control(3.0),      // osc2_waveform
            DataValue::Control(3.0),      // osc3_waveform
            DataValue::Control(0.0),      // pan
        ]);
        let mut out = synth_vib.process_buffer(batch, frames, &mut pool, &ctx);
        for pair in out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .as_chunks::<2>()
            .0
        {
            vib_samples.push(pair[0]);
        }
        out.clear(&mut pool);
    }

    // Measure short-window RMS modulation (proving main Amp LFO is active during first 150 ms!)
    let win = 600usize; // 12.5 ms windows across 8 Hz LFO (period = 6000 samples)
    let mut early_rms_min = f32::MAX;
    let mut early_rms_max = 0.0_f32;
    for w_idx in 1..10 {
        let slice = &vib_samples[w_idx * win..(w_idx + 1) * win];
        let r = rms(slice);
        early_rms_min = early_rms_min.min(r);
        early_rms_max = early_rms_max.max(r);
    }
    assert!(
        early_rms_max > early_rms_min * 1.5,
        "M34.2a(3d): Main Amp LFO must actively modulate amplitude alongside vibrato (max={early_rms_max:.4}, min={early_rms_min:.4})"
    );

    // Measure instantaneous frequency spread via zero-crossing periods:
    // Early window [480..3840] (10..80 ms << 300 ms vibrato_delay) vs Late window [16800..24960] (350..520 ms > vibrato_delay)
    let pitch_spread_hz = |slice: &[f32]| -> f32 {
        let mut crossings = Vec::new();
        for k in 1..slice.len() {
            if slice[k - 1] <= 0.0 && slice[k] > 0.0 {
                let frac = -slice[k - 1] / (slice[k] - slice[k - 1]).max(1e-9);
                crossings.push((k - 1) as f32 + frac);
            }
        }
        let mut f_min = f32::MAX;
        let mut f_max = 0.0_f32;
        for pair in crossings.windows(2) {
            let hz = SR_48K / (pair[1] - pair[0]).max(1.0);
            f_min = f_min.min(hz);
            f_max = f_max.max(hz);
        }
        (f_max - f_min).max(0.0)
    };
    let early_spread = pitch_spread_hz(&vib_samples[480..3_840]);
    let late_spread = pitch_spread_hz(&vib_samples[16_800..24_960]);
    assert!(
        early_spread < 8.0 && late_spread > 24.0,
        "M34.2a(3d): vibrato_delay=0.30s must keep early pitch spread small (<8 Hz, got {early_spread:.2} Hz) while blooming to full vibrato (>24 Hz, got {late_spread:.2} Hz) simultaneously with Amp LFO!"
    );
}

#[test]
fn test_m34_2a_waveguide_dc_free_high_feedback_headroom_and_settled_coeff_cache() {
    let mut pool = AudioBufferPool::new();
    let frames = 256usize;
    let mut wg = WaveguideNode::default();
    wg.feedback = 0.995;
    wg.damping = 0.3;
    wg.pick_pos = 0.25;
    wg.mix = 1.0;
    wg.activate_impl(f64::from(SR_48K), frames);

    let notes = [48u8, 55, 60, 67, 52, 64];
    let mut all_l = Vec::with_capacity(64 * frames);
    for b in 0..64 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let mut in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        if b % 10 == 0 {
            // Biased external excitation burst + MIDI NoteOn pitch jump
            for f in 0..48 {
                in_buf.as_raw_mut()[f * 2] = 0.35;
                in_buf.as_raw_mut()[f * 2 + 1] = 0.35;
            }
            wg.handle_midi_event_impl(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: notes[(b / 10) % notes.len()],
                    velocity: 0.95,
                },
            });
        }
        let inputs = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::None,
            DataValue::Control(220.0),
            DataValue::Control(0.3),
            DataValue::Control(0.995),
            DataValue::Control(0.0),
            DataValue::Control(0.25),
            DataValue::Control(0.0),
            DataValue::Control(1.0),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        let out = wg.process_buffer(inputs, frames, &mut pool, &ctx);
        for pair in out[0]
            .as_audio()
            .expect("audio")
            .as_raw()
            .as_chunks::<2>()
            .0
        {
            all_l.push(pair[0]);
        }
        out.return_to_pool(&mut pool);
    }

    let dc = mean_dc(&all_l).abs();
    let peak = all_l.iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
    assert!(
        dc < 0.001,
        "M34.2a(4): Waveguide at feedback=0.995 under biased burst + pitch jumps must maintain |DC| < 0.001, got {dc:.5}"
    );
    assert!(
        peak > 0.05 && peak <= 0.89,
        "M34.2a(4): Waveguide peak must stay audible (>0.05) and within -1.0 dBFS headroom (<=0.89), got {peak:.4}"
    );

    // Settled trig/div cache check: once smoothers settle, 32 blocks (8,192 frames) must do 0 recomputes!
    let mut wg_settled = WaveguideNode::default();
    wg_settled.activate_impl(f64::from(SR_48K), frames);
    for b in 0..8 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let out = wg_settled.process_buffer(
            DataBatch::new(vec![DataValue::Audio(in_buf)]),
            frames,
            &mut pool,
            &ctx,
        );
        out.return_to_pool(&mut pool);
    }
    let count_before = wg_settled.coeff_recompute_count();
    for b in 8..40 {
        let ctx = ProcessContext::new(SR_48K, 2, (b * frames) as u64);
        let in_buf = pool.get_audio_buffer_zeroed(frames, 2);
        let out = wg_settled.process_buffer(
            DataBatch::new(vec![DataValue::Audio(in_buf)]),
            frames,
            &mut pool,
            &ctx,
        );
        out.return_to_pool(&mut pool);
    }
    let count_after = wg_settled.coeff_recompute_count();
    assert_eq!(
        count_before, count_after,
        "M34.2a(4c): Settled WaveguideNode across 32 blocks must perform 0 trig/division recomputes ({count_before} -> {count_after})"
    );
}
