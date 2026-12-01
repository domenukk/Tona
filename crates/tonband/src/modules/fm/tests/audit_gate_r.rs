use super::FmSynthNode;
use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext},
};

const SAMPLE_RATE_48K: f32 = 48_000.0;
const STEREO_CHANNELS: usize = 2;
const BLOCK_FRAMES: usize = 256;
const LARGE_BLOCK_FRAMES: usize = 512;
const FULL_VELOCITY: f32 = 1.0;
const WIDE_OPEN_CUTOFF_HZ: f32 = 20_000.0;
const MIDI_CH_0: u8 = 0;
const NOTE_C2: u8 = 36;
const NOTE_F2: u8 = 41;
const NOTE_C3: u8 = 48;
const NOTE_C4: u8 = 60;
const NOTE_F4: u8 = 65;
const NOTE_C6: u8 = 84;

fn render_fm_mono(
    synth: &mut FmSynthNode,
    pool: &mut AudioBufferPool,
    total_frames: usize,
    scheduled_midi: &[(usize, MidiEvent)],
) -> alloc::vec::Vec<f32> {
    let ctx = ProcessContext::new(SAMPLE_RATE_48K, STEREO_CHANNELS, 0);
    let mut mono = alloc::vec::Vec::with_capacity(total_frames);
    let mut rendered = 0usize;
    while rendered < total_frames {
        let frames = (total_frames - rendered).min(BLOCK_FRAMES);
        let mut midi_buf = pool.get_midi_buffer();
        for &(abs_frame, ref ev) in scheduled_midi {
            if abs_frame >= rendered && abs_frame < rendered + frames {
                midi_buf.as_vec_mut().push(TimedMidiEvent {
                    timing: (abs_frame - rendered) as u32,
                    event: *ev,
                });
            }
        }
        let mut inp = pool.get_data_batch(1);
        inp.0.as_vec_mut().push(DataValue::Midi(midi_buf));
        let out = synth.process_buffer(inp, frames, pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected FM audio output buffer");
        };
        mono.extend(buf.as_raw().iter().step_by(STEREO_CHANNELS).copied());
        out.return_to_pool(pool);
        rendered += frames;
    }
    mono
}

fn goertzel_complex(samples: &[f32], freq_hz: f32, sample_rate: f32) -> (f64, f64) {
    let n = samples.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    let omega = core::f64::consts::TAU * (freq_hz as f64) / (sample_rate as f64);
    let cos_w = libm::cos(omega);
    let sin_w = libm::sin(omega);
    let coeff = 2.0 * cos_w;
    let mut s1 = 0.0_f64;
    let mut s2 = 0.0_f64;
    let inv_n = 1.0 / (n as f64);
    for (i, &x) in samples.iter().enumerate() {
        let hann = 0.5 - 0.5 * libm::cos(core::f64::consts::TAU * (i as f64) * inv_n);
        let s0 = (x as f64) * hann + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let scale = 2.0 / (n as f64);
    let re = (s1 - s2 * cos_w) * scale;
    let im = (s2 * sin_w) * scale;
    (re, im)
}

fn goertzel_mag(samples: &[f32], freq_hz: f32, sample_rate: f32) -> f32 {
    let (re, im) = goertzel_complex(samples, freq_hz, sample_rate);
    libm::sqrt(re * re + im * im) as f32
}

fn wrap_radians_pi(angle: f64) -> f64 {
    let mut a = libm::fmod(angle, core::f64::consts::TAU);
    if a > core::f64::consts::PI {
        a -= core::f64::consts::TAU;
    } else if a < -core::f64::consts::PI {
        a += core::f64::consts::TAU;
    }
    a
}

fn estimate_zero_crossing_freq_hz(samples: &[f32], sample_rate: f32) -> f32 {
    let mut crossings = alloc::vec::Vec::new();
    for i in 1..samples.len() {
        let prev = samples[i - 1];
        let curr = samples[i];
        if prev <= 0.0 && curr > 0.0 {
            let denom = curr - prev;
            let frac = if denom.abs() > 1e-12 {
                (-prev / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            crossings.push((i - 1) as f32 + frac);
        }
    }
    if crossings.len() < 2 {
        return 0.0;
    }
    let span = crossings[crossings.len() - 1] - crossings[0];
    let periods = (crossings.len() - 1) as f32;
    if span <= 0.0 {
        0.0
    } else {
        sample_rate * periods / span
    }
}

#[test]
fn test_fm_u64_phase_lock_eliminates_sustained_harmonic_drift() {
    const TOTAL_SECONDS: usize = 7;
    const EARLY_START_FRAME: usize = 24_000; // 0.5 s
    const LATE_START_FRAME: usize = 312_000; // 6.5 s
    const WINDOW_LEN: usize = 16_384;
    const F4_HZ: f32 = 349.228_24;
    const MAX_HARMONIC_DRIFT_RATIO: f32 = 0.005;
    const MAX_PHASE_INVARIANT_DRIFT_RAD: f64 = 0.015;

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut synth = FmSynthNode::new(1);
    GraphNode::set_parameter(&mut synth, "algo", DataValue::Control(2.0));
    GraphNode::set_parameter(&mut synth, "carrier_1", DataValue::Control(1.0));
    GraphNode::set_parameter(&mut synth, "carrier_2", DataValue::Control(0.84));
    GraphNode::set_parameter(&mut synth, "fm_depth", DataValue::Control(0.34));
    GraphNode::set_parameter(&mut synth, "feedback", DataValue::Control(0.05));
    GraphNode::set_parameter(
        &mut synth,
        "cutoff",
        DataValue::Control(WIDE_OPEN_CUTOFF_HZ),
    );

    let ratios = [1.0_f32, 2.0, 3.0, 4.0];
    let levels = [0.98_f32, 0.84, 0.58, 0.26];
    for idx in 0..4 {
        let op = idx + 1;
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_ratio"),
            DataValue::Control(ratios[idx]),
        );
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_level"),
            DataValue::Control(levels[idx]),
        );
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_attack"),
            DataValue::Control(0.001),
        );
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_decay"),
            DataValue::Control(0.010),
        );
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_sustain"),
            DataValue::Control(1.0),
        );
    }

    let midi = [(
        0usize,
        MidiEvent::NoteOn {
            channel: MIDI_CH_0,
            note: NOTE_F4,
            velocity: FULL_VELOCITY,
        },
    )];
    let mono = render_fm_mono(
        &mut synth,
        &mut pool,
        (SAMPLE_RATE_48K as usize) * TOTAL_SECONDS,
        &midi,
    );
    crate::buffer_pool::set_allow_pool_expansion(false);

    let early = &mono[EARLY_START_FRAME..EARLY_START_FRAME + WINDOW_LEN];
    let late = &mono[LATE_START_FRAME..LATE_START_FRAME + WINDOW_LEN];
    let (re1_e, im1_e) = goertzel_complex(early, F4_HZ, SAMPLE_RATE_48K);
    let (re1_l, im1_l) = goertzel_complex(late, F4_HZ, SAMPLE_RATE_48K);
    let h1_ref = (libm::sqrt(re1_e * re1_e + im1_e * im1_e) as f32).max(1e-6);
    let ang1_early = libm::atan2(im1_e, re1_e);
    let ang1_late = libm::atan2(im1_l, re1_l);

    let mut max_drift_ratio = 0.0_f32;
    let mut max_phase_drift_rad = 0.0_f64;
    for harmonic in 2..=6 {
        let freq = F4_HZ * (harmonic as f32);
        let (re_e, im_e) = goertzel_complex(early, freq, SAMPLE_RATE_48K);
        let (re_l, im_l) = goertzel_complex(late, freq, SAMPLE_RATE_48K);
        let mag_early = libm::sqrt(re_e * re_e + im_e * im_e) as f32;
        let mag_late = libm::sqrt(re_l * re_l + im_l * im_l) as f32;
        let drift = (mag_late - mag_early).abs() / h1_ref;
        max_drift_ratio = max_drift_ratio.max(drift);
        if mag_early > h1_ref * 0.05 {
            let inv_early = libm::atan2(im_e, re_e) - (harmonic as f64) * ang1_early;
            let inv_late = libm::atan2(im_l, re_l) - (harmonic as f64) * ang1_late;
            let phase_drift = wrap_radians_pi(inv_late - inv_early).abs();
            max_phase_drift_rad = max_phase_drift_rad.max(phase_drift);
        }
    }
    assert!(
        max_drift_ratio < MAX_HARMONIC_DRIFT_RATIO
            && max_phase_drift_rad < MAX_PHASE_INVARIANT_DRIFT_RAD,
        "1:2:3:4 integer-ratio FM harmonics drifted across 6.5 s sustain: mag_drift={max_drift_ratio}, phase_drift={max_phase_drift_rad:.4} rad (limit {MAX_PHASE_INVARIANT_DRIFT_RAD} rad)"
    );
}

#[test]
fn test_fm_high_register_c6_feedback_and_carson_aliasing_suppression() {
    const TOTAL_FRAMES: usize = 24_576;
    const ANALYSIS_START: usize = 8_192;
    const ANALYSIS_LEN: usize = 16_384;
    const C6_HZ: f32 = 1_046.502_3;
    const SUB_F0_MIN_BIN_HZ: f32 = 80.0;
    const SUB_F0_MAX_RATIO: f32 = 0.85;
    const MAX_SUB_F0_ALIAS_DB: f32 = -42.0;

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut synth = FmSynthNode::new(1);
    GraphNode::set_parameter(&mut synth, "algo", DataValue::Control(2.0));
    GraphNode::set_parameter(&mut synth, "carrier_1", DataValue::Control(1.0));
    GraphNode::set_parameter(&mut synth, "carrier_2", DataValue::Control(0.85));
    GraphNode::set_parameter(&mut synth, "fm_depth", DataValue::Control(0.80));
    GraphNode::set_parameter(&mut synth, "feedback", DataValue::Control(0.30));
    GraphNode::set_parameter(
        &mut synth,
        "cutoff",
        DataValue::Control(WIDE_OPEN_CUTOFF_HZ),
    );
    let ratios = [1.0_f32, 2.0, 3.0, 4.0];
    let levels = [0.98_f32, 0.84, 0.58, 0.26];
    for idx in 0..4 {
        let op = idx + 1;
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_ratio"),
            DataValue::Control(ratios[idx]),
        );
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_level"),
            DataValue::Control(levels[idx]),
        );
        GraphNode::set_parameter(
            &mut synth,
            &alloc::format!("op{op}_sustain"),
            DataValue::Control(1.0),
        );
    }

    let midi = [(
        0usize,
        MidiEvent::NoteOn {
            channel: MIDI_CH_0,
            note: NOTE_C6,
            velocity: FULL_VELOCITY,
        },
    )];
    let mono = render_fm_mono(&mut synth, &mut pool, TOTAL_FRAMES, &midi);
    crate::buffer_pool::set_allow_pool_expansion(false);

    let seg = &mono[ANALYSIS_START..ANALYSIS_START + ANALYSIS_LEN];
    let bin_hz = SAMPLE_RATE_48K / (ANALYSIS_LEN as f32);
    let min_bin = (SUB_F0_MIN_BIN_HZ / bin_hz).ceil() as usize;
    let max_sub_bin = ((C6_HZ * SUB_F0_MAX_RATIO) / bin_hz).floor() as usize;

    let mut sub_power = 0.0_f64;
    for bin in min_bin..=max_sub_bin {
        let mag = goertzel_mag(seg, (bin as f32) * bin_hz, SAMPLE_RATE_48K) as f64;
        sub_power += mag * mag;
    }
    let mut harm_power = 0.0_f64;
    for h in 1..=20 {
        let f = C6_HZ * (h as f32);
        if f < SAMPLE_RATE_48K * 0.48 {
            let mag = goertzel_mag(seg, f, SAMPLE_RATE_48K) as f64;
            harm_power += mag * mag;
        }
    }
    assert!(harm_power > 1e-6, "C6 output must contain harmonic energy");
    let alias_db = 10.0 * libm::log10((sub_power / harm_power).max(1e-18)) as f32;
    assert!(
        alias_db < MAX_SUB_F0_ALIAS_DB,
        "High-register C6 feedback/FM aliased sub-f0 foldover too loud: {alias_db:.2} dBc (must be < {MAX_SUB_F0_ALIAS_DB} dBc)"
    );
}

#[test]
fn test_fm_glide_portamento_slews_consecutive_notes() {
    const GLIDE_SECONDS: f32 = 0.042;
    const NOTE2_START_FRAME: usize = 9_600; // 200 ms
    const TOTAL_FRAMES: usize = 19_200; // 400 ms
    const MID_GLIDE_START: usize = NOTE2_START_FRAME + 240; // +5 ms
    const MID_GLIDE_END: usize = NOTE2_START_FRAME + 1_440; // +30 ms
    const SETTLED_START: usize = NOTE2_START_FRAME + 5_760; // +120 ms
    const SETTLED_END: usize = NOTE2_START_FRAME + 8_640; // +180 ms
    const F2_HZ: f32 = 87.307_06;
    const C3_HZ: f32 = 130.812_79;
    const MIN_MID_GLIDE_HZ: f32 = F2_HZ + 6.0;
    const MAX_MID_GLIDE_HZ: f32 = C3_HZ - 6.0;
    const SETTLED_TOLERANCE_HZ: f32 = 1.5;

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut synth = FmSynthNode::new(1);
    let has_glide_param = GraphNode::parameters(&synth)
        .iter()
        .any(|p| p.name == "glide");
    assert!(
        has_glide_param,
        "FmSynthNode::parameters must expose 'glide'"
    );
    GraphNode::set_parameter(&mut synth, "glide", DataValue::Control(GLIDE_SECONDS));
    assert_eq!(
        GraphNode::get_parameter(&synth, "glide"),
        Some(DataValue::Control(GLIDE_SECONDS))
    );
    GraphNode::set_parameter(&mut synth, "fm_depth", DataValue::Control(0.0));
    GraphNode::set_parameter(&mut synth, "feedback", DataValue::Control(0.0));
    GraphNode::set_parameter(&mut synth, "op1_level", DataValue::Control(1.0));
    GraphNode::set_parameter(&mut synth, "op1_attack", DataValue::Control(0.001));
    GraphNode::set_parameter(&mut synth, "op1_sustain", DataValue::Control(1.0));
    GraphNode::set_parameter(
        &mut synth,
        "cutoff",
        DataValue::Control(WIDE_OPEN_CUTOFF_HZ),
    );

    let midi = [
        (
            0usize,
            MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_F2,
                velocity: FULL_VELOCITY,
            },
        ),
        (
            NOTE2_START_FRAME,
            MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_C3,
                velocity: FULL_VELOCITY,
            },
        ),
    ];
    let mono = render_fm_mono(&mut synth, &mut pool, TOTAL_FRAMES, &midi);
    crate::buffer_pool::set_allow_pool_expansion(false);

    let mid_freq =
        estimate_zero_crossing_freq_hz(&mono[MID_GLIDE_START..MID_GLIDE_END], SAMPLE_RATE_48K);
    let settled_freq =
        estimate_zero_crossing_freq_hz(&mono[SETTLED_START..SETTLED_END], SAMPLE_RATE_48K);
    assert!(
        (MIN_MID_GLIDE_HZ..=MAX_MID_GLIDE_HZ).contains(&mid_freq),
        "With glide=42ms, F2->C3 pitch at +5..30ms must be slewing in [{MIN_MID_GLIDE_HZ:.1}, {MAX_MID_GLIDE_HZ:.1}] Hz, got {mid_freq:.2} Hz"
    );
    assert!(
        (settled_freq - C3_HZ).abs() <= SETTLED_TOLERANCE_HZ,
        "After 120ms, F2->C3 glide must converge to {C3_HZ:.2} Hz, got {settled_freq:.2} Hz"
    );
}

#[test]
fn test_fm_continuous_carrier_weights_and_override_zero() {
    const RENDER_FRAMES: usize = 8_192;
    const STEADY_START: usize = 2_048;
    const CARRIER_WEIGHT_HIGH: f32 = 0.84;
    const CARRIER_WEIGHT_LOW: f32 = 0.30;
    const WEIGHT_TOLERANCE: f32 = 0.03;

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let measure_carrier2_rms = |c2_weight: f32, pool: &mut AudioBufferPool| -> f32 {
        let mut synth = FmSynthNode::new(1);
        GraphNode::set_parameter(&mut synth, "algo", DataValue::Control(2.0));
        GraphNode::set_parameter(&mut synth, "fm_depth", DataValue::Control(0.0));
        GraphNode::set_parameter(&mut synth, "feedback", DataValue::Control(0.0));
        GraphNode::set_parameter(&mut synth, "op1_level", DataValue::Control(0.0));
        GraphNode::set_parameter(&mut synth, "op2_level", DataValue::Control(0.9));
        GraphNode::set_parameter(&mut synth, "op2_attack", DataValue::Control(0.001));
        GraphNode::set_parameter(&mut synth, "op2_sustain", DataValue::Control(1.0));
        GraphNode::set_parameter(&mut synth, "carrier_1", DataValue::Control(0.0));
        GraphNode::set_parameter(&mut synth, "carrier_2", DataValue::Control(c2_weight));
        GraphNode::set_parameter(
            &mut synth,
            "cutoff",
            DataValue::Control(WIDE_OPEN_CUTOFF_HZ),
        );
        let midi = [(
            0usize,
            MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_F2,
                velocity: FULL_VELOCITY,
            },
        )];
        let mono = render_fm_mono(&mut synth, pool, RENDER_FRAMES, &midi);
        let seg = &mono[STEADY_START..];
        let mean_sq =
            seg.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / (seg.len() as f64);
        libm::sqrt(mean_sq) as f32
    };

    let rms_full = measure_carrier2_rms(1.0, &mut pool);
    let rms_84 = measure_carrier2_rms(CARRIER_WEIGHT_HIGH, &mut pool);
    let rms_30 = measure_carrier2_rms(CARRIER_WEIGHT_LOW, &mut pool);
    let rms_zero = measure_carrier2_rms(0.0, &mut pool);

    // Also verify carrier_1: 0.0 mutes algorithm 0's default carrier 1
    let mut muted_c1 = FmSynthNode::new(1);
    GraphNode::set_parameter(&mut muted_c1, "algo", DataValue::Control(0.0));
    GraphNode::set_parameter(&mut muted_c1, "carrier_1", DataValue::Control(0.0));
    GraphNode::set_parameter(&mut muted_c1, "op1_level", DataValue::Control(1.0));
    GraphNode::set_parameter(&mut muted_c1, "op1_sustain", DataValue::Control(1.0));
    let muted_mono = render_fm_mono(
        &mut muted_c1,
        &mut pool,
        RENDER_FRAMES,
        &[(
            0usize,
            MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_F2,
                velocity: FULL_VELOCITY,
            },
        )],
    );
    crate::buffer_pool::set_allow_pool_expansion(false);

    let peak_muted = muted_mono.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak_muted < 1e-6,
        "Explicit carrier_1 = 0.0 must mute carrier 1, got peak={peak_muted}"
    );
    assert!(
        rms_full > 0.05,
        "Full carrier_2 must produce audible output"
    );
    assert!(rms_zero < 1e-6, "carrier_2 = 0.0 must be silent");

    let ratio_84 = rms_84 / rms_full;
    let ratio_30 = rms_30 / rms_full;
    assert!(
        (ratio_84 - CARRIER_WEIGHT_HIGH).abs() <= WEIGHT_TOLERANCE,
        "carrier_2 = {CARRIER_WEIGHT_HIGH} must scale amplitude continuously, got ratio {ratio_84}"
    );
    assert!(
        (ratio_30 - CARRIER_WEIGHT_LOW).abs() <= WEIGHT_TOLERANCE,
        "carrier_2 = {CARRIER_WEIGHT_LOW} must scale amplitude continuously (not quantize to 0), got ratio {ratio_30}"
    );
}

#[test]
fn test_fm_cutoff_smoother_and_audio_modulation_zipper_free() {
    const BASE_CUTOFF_HZ: f32 = 900.0;
    const DARK_CUTOFF_HZ: f32 = 220.0;
    const BRIGHT_CUTOFF_HZ: f32 = 8_000.0;
    const MIN_AUDIO_MOD_BRIGHTNESS_RATIO: f32 = 2.5;
    const MAX_STEP_BOUNDARY_DIFF_RATIO: f32 = 2.0;
    const C4_PERIOD_SAMPLES: usize = 183;

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_48K, STEREO_CHANNELS, 0);

    // 1. Intra-block Audio modulation on port 1 (cutoff): first half -1.0 (dark), second half +1.0 (bright)
    let mut synth = FmSynthNode::new(1);
    GraphNode::set_parameter(&mut synth, "algo", DataValue::Control(2.0));
    GraphNode::set_parameter(&mut synth, "fm_depth", DataValue::Control(0.65));
    GraphNode::set_parameter(&mut synth, "feedback", DataValue::Control(0.15));
    GraphNode::set_parameter(&mut synth, "cutoff", DataValue::Control(BASE_CUTOFF_HZ));
    GraphNode::set_parameter(&mut synth, "op1_attack", DataValue::Control(0.001));
    GraphNode::set_parameter(&mut synth, "op1_sustain", DataValue::Control(1.0));
    GraphNode::set_parameter(&mut synth, "op2_attack", DataValue::Control(0.001));
    GraphNode::set_parameter(&mut synth, "op2_sustain", DataValue::Control(1.0));

    // Warm up voice for 2 blocks at -1.0 modulation
    for block_idx in 0..2 {
        let mut midi = pool.get_midi_buffer();
        if block_idx == 0 {
            midi.as_vec_mut().push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: MIDI_CH_0,
                    note: NOTE_C4,
                    velocity: FULL_VELOCITY,
                },
            });
        }
        let mut mod_buf = pool.get_audio_buffer(LARGE_BLOCK_FRAMES, 1);
        mod_buf.as_raw_mut().fill(-1.0);
        let mut inp = pool.get_data_batch(2);
        inp.0.as_vec_mut().push(DataValue::Midi(midi));
        inp.0.as_vec_mut().push(DataValue::Audio(mod_buf));
        let out = synth.process_buffer(inp, LARGE_BLOCK_FRAMES, &mut pool, &ctx);
        out.return_to_pool(&mut pool);
    }

    // Single 512-frame block where modulation ramps from -1.0 (frames 0..128) to +1.0 (frames 256..512)
    let mut mod_buf = pool.get_audio_buffer(LARGE_BLOCK_FRAMES, 1);
    for (idx, sample) in mod_buf.as_raw_mut().iter_mut().enumerate() {
        *sample = if idx < 128 {
            -1.0
        } else if idx < 256 {
            -1.0 + 2.0 * ((idx - 128) as f32 / 128.0)
        } else {
            1.0
        };
    }
    let mut inp = pool.get_data_batch(2);
    inp.0
        .as_vec_mut()
        .push(DataValue::Midi(pool.get_midi_buffer()));
    inp.0.as_vec_mut().push(DataValue::Audio(mod_buf));
    let out = synth.process_buffer(inp, LARGE_BLOCK_FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(buf)) = out.get(0) else {
        panic!("Expected FM audio buffer");
    };
    let mono: alloc::vec::Vec<f32> = buf
        .as_raw()
        .iter()
        .step_by(STEREO_CHANNELS)
        .copied()
        .collect();
    out.return_to_pool(&mut pool);

    let hf_rms = |slice: &[f32]| -> f32 {
        let sum_sq: f64 = slice
            .windows(2)
            .map(|w| {
                let d = (w[1] - w[0]) as f64;
                d * d
            })
            .sum();
        libm::sqrt(sum_sq / (slice.len().saturating_sub(1).max(1) as f64)) as f32
    };
    let dark_hf = hf_rms(&mono[16..112]).max(1e-6);
    let bright_hf = hf_rms(&mono[384..504]);
    assert!(
        bright_hf / dark_hf >= MIN_AUDIO_MOD_BRIGHTNESS_RATIO,
        "Intra-block Audio modulation on Fm.cutoff must open filter within block: bright_hf={bright_hf}, dark_hf={dark_hf}"
    );

    // 2. Control step from 220 Hz to 8000 Hz at block boundary must ramp via smoother without step spike
    let mut last_dark = 0.0_f32;
    for _ in 0..4 {
        let mut step_inp_dark = pool.get_data_batch(2);
        step_inp_dark
            .0
            .as_vec_mut()
            .push(DataValue::Midi(pool.get_midi_buffer()));
        step_inp_dark
            .0
            .as_vec_mut()
            .push(DataValue::Control(DARK_CUTOFF_HZ));
        let out_dark = synth.process_buffer(step_inp_dark, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(dark_b)) = out_dark.get(0) else {
            panic!("Expected dark block");
        };
        last_dark = dark_b.as_raw()[(BLOCK_FRAMES - 1) * STEREO_CHANNELS];
        out_dark.return_to_pool(&mut pool);
    }

    let mut bright_mono = alloc::vec::Vec::with_capacity(BLOCK_FRAMES * 4);
    for _ in 0..4 {
        let mut step_inp_bright = pool.get_data_batch(2);
        step_inp_bright
            .0
            .as_vec_mut()
            .push(DataValue::Midi(pool.get_midi_buffer()));
        step_inp_bright
            .0
            .as_vec_mut()
            .push(DataValue::Control(BRIGHT_CUTOFF_HZ));
        let out_bright = synth.process_buffer(step_inp_bright, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(bright_b)) = out_bright.get(0) else {
            panic!("Expected bright block");
        };
        bright_mono.extend(bright_b.as_raw().iter().step_by(STEREO_CHANNELS).copied());
        out_bright.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);

    let boundary_diff = (bright_mono[0] - last_dark).abs();
    let early_hf = hf_rms(&bright_mono[0..C4_PERIOD_SAMPLES]);
    let settled_start = BLOCK_FRAMES * 3;
    let settled_hf =
        hf_rms(&bright_mono[settled_start..settled_start + C4_PERIOD_SAMPLES]).max(1e-6);
    assert!(
        early_hf < settled_hf * 0.85,
        "Smoothed cutoff step must ramp over ~5ms (early_hf={early_hf} should be < 0.85 * settled_hf={settled_hf})"
    );
    let max_steady_diff = bright_mono[settled_start..settled_start + C4_PERIOD_SAMPLES]
        .windows(2)
        .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()))
        .max(1e-5);
    assert!(
        boundary_diff <= max_steady_diff * MAX_STEP_BOUNDARY_DIFF_RATIO,
        "Cutoff step boundary jump {boundary_diff} exceeded smooth limit vs steady diff {max_steady_diff}"
    );
}

#[test]
fn test_fm_depth_c1_logarithmic_modulation_index_mapping() {
    use super::super::{FM_DEPTH_UNITY_KNEE, map_fm_depth_to_phase_cycles};

    const RENDER_FRAMES: usize = 12_288;
    const ANALYSIS_START: usize = 4_096;
    const ANALYSIS_LEN: usize = 8_192;
    const C2_HZ: f32 = 65.406_39;
    const DEPTH_LOW: f32 = 0.34;
    const DEPTH_UNIT: f32 = 1.0;
    const DEPTH_MID: f32 = 3.0;
    const DEPTH_HIGH: f32 = 8.0;
    const MAX_CENTROID_AT_DEPTH_8_HZ: f32 = 1_350.0;
    const C1_EPS: f32 = 1.0e-3;

    // Verify exact mathematical contract: 1:1 on [0, 1] and C1-continuous 1 + ln(d) on (1, 10]
    assert_eq!(map_fm_depth_to_phase_cycles(-1.0), 0.0);
    assert_eq!(map_fm_depth_to_phase_cycles(0.0), 0.0);
    assert!((map_fm_depth_to_phase_cycles(DEPTH_LOW) - DEPTH_LOW).abs() < 1e-6);
    assert!((map_fm_depth_to_phase_cycles(FM_DEPTH_UNITY_KNEE) - 1.0).abs() < 1e-6);
    assert!(
        (map_fm_depth_to_phase_cycles(DEPTH_HIGH) - (1.0 + libm::logf(DEPTH_HIGH))).abs() < 1e-6
    );
    let slope_left =
        (map_fm_depth_to_phase_cycles(1.0) - map_fm_depth_to_phase_cycles(1.0 - C1_EPS)) / C1_EPS;
    let slope_right =
        (map_fm_depth_to_phase_cycles(1.0 + C1_EPS) - map_fm_depth_to_phase_cycles(1.0)) / C1_EPS;
    assert!(
        (slope_left - 1.0).abs() < 2e-3 && (slope_right - 1.0).abs() < 2e-3,
        "fm_depth mapping must be C1-smooth at knee 1.0: left_slope={slope_left}, right_slope={slope_right}"
    );

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let measure_centroid_hz = |depth: f32, pool: &mut AudioBufferPool| -> f32 {
        let mut synth = FmSynthNode::new(1);
        GraphNode::set_parameter(&mut synth, "algo", DataValue::Control(0.0));
        GraphNode::set_parameter(&mut synth, "fm_depth", DataValue::Control(depth));
        GraphNode::set_parameter(&mut synth, "feedback", DataValue::Control(0.0));
        GraphNode::set_parameter(&mut synth, "op1_ratio", DataValue::Control(1.0));
        GraphNode::set_parameter(&mut synth, "op1_level", DataValue::Control(1.0));
        GraphNode::set_parameter(&mut synth, "op1_sustain", DataValue::Control(1.0));
        GraphNode::set_parameter(&mut synth, "op2_ratio", DataValue::Control(1.0));
        GraphNode::set_parameter(&mut synth, "op2_level", DataValue::Control(1.0));
        GraphNode::set_parameter(&mut synth, "op2_sustain", DataValue::Control(1.0));
        GraphNode::set_parameter(&mut synth, "op3_level", DataValue::Control(0.0));
        GraphNode::set_parameter(&mut synth, "op4_level", DataValue::Control(0.0));
        GraphNode::set_parameter(
            &mut synth,
            "cutoff",
            DataValue::Control(WIDE_OPEN_CUTOFF_HZ),
        );

        let midi = [(
            0usize,
            MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_C2,
                velocity: FULL_VELOCITY,
            },
        )];
        let mono = render_fm_mono(&mut synth, pool, RENDER_FRAMES, &midi);
        let seg = &mono[ANALYSIS_START..ANALYSIS_START + ANALYSIS_LEN];
        let mut weighted_freq = 0.0_f64;
        let mut total_mag = 0.0_f64;
        for h in 1..=80 {
            let f = C2_HZ * (h as f32);
            let mag = goertzel_mag(seg, f, SAMPLE_RATE_48K) as f64;
            weighted_freq += (f as f64) * mag;
            total_mag += mag;
        }
        (weighted_freq / total_mag.max(1e-12)) as f32
    };

    let c_low = measure_centroid_hz(DEPTH_LOW, &mut pool);
    let c_unit = measure_centroid_hz(DEPTH_UNIT, &mut pool);
    let c_mid = measure_centroid_hz(DEPTH_MID, &mut pool);
    let c_high = measure_centroid_hz(DEPTH_HIGH, &mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);

    assert!(
        c_low < c_unit && c_unit < c_mid && c_mid < c_high,
        "fm_depth mapping must remain strictly monotonic: centroids {c_low:.1} -> {c_unit:.1} -> {c_mid:.1} -> {c_high:.1} Hz"
    );
    assert!(
        c_high < MAX_CENTROID_AT_DEPTH_8_HZ,
        "fm_depth = 8.0 must map logarithmically (1 + ln(d) = 3.08 cycles) rather than exploding to broadband noise: centroid={c_high:.1} Hz (max {MAX_CENTROID_AT_DEPTH_8_HZ} Hz)"
    );
}

#[test]
fn test_compute_operator_phase_incs_u64_harmonic_lock_and_inharmonic_wrap() {
    let base_freq = 440.0_f32;
    let inv_2x_sr = 1.0_f32 / 96_000.0_f32;
    let ratios = [1.0_f32, 2.0, 3.5, 0.0];
    let offsets = [0.0_f32, 0.0, 7.25, -24.0];
    let (incs_u64, incs_f32) =
        super::algorithms::compute_operator_phase_incs_u64(base_freq, inv_2x_sr, ratios, offsets);
    assert_eq!(incs_u64[1], incs_u64[0].wrapping_mul(2));
    for k in 0..4 {
        let norm = f64::from(incs_f32[k]);
        let wrapped = norm - libm::floor(norm);
        let want = (wrapped * 18_446_744_073_709_551_616.0) as u64;
        let diff = incs_u64[k].abs_diff(want);
        assert!(
            diff <= (1_u64 << 42),
            "op {k} u64 phase increment mismatch: got {}, want {want}, diff={diff}",
            incs_u64[k]
        );
    }
}
