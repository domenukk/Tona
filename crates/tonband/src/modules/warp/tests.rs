//! Unit and spectral accuracy tests for `WarpNode` and `Beats`, `Complex`, and `Complex Pro` kernels.

use alloc::{sync::Arc, vec};

use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode};

const SAMPLE_RATE: f64 = 44100.0;
const FRAMES: usize = 256;

/// Computes exact DFT magnitude at a specific target frequency in Hz using Hann windowing.
fn measure_dft_magnitude_at_freq(signal: &[f32], freq_hz: f32, sample_rate: f32) -> f32 {
    let n = signal.len();
    if n == 0 {
        return 0.0;
    }
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    let omega = core::f64::consts::TAU * f64::from(freq_hz) / f64::from(sample_rate);
    let inv_n = 1.0 / (n as f64);
    for (i, &s) in signal.iter().enumerate() {
        let w = 0.5 - 0.5 * libm::cos(core::f64::consts::TAU * (i as f64) * inv_n);
        let angle = omega * (i as f64);
        let ws = f64::from(s) * w;
        re += ws * libm::cos(angle);
        im -= ws * libm::sin(angle);
    }
    (libm::hypot(re, im) * 4.0 * inv_n) as f32
}

/// Finds the frequency in `[min_hz, max_hz]` with maximum DFT magnitude (0.25 Hz step resolution).
fn find_peak_frequency(
    signal: &[f32],
    min_hz: f32,
    max_hz: f32,
    step_hz: f32,
    sample_rate: f32,
) -> (f32, f32) {
    let mut best_freq = min_hz;
    let mut best_mag = 0.0f32;
    let steps = ((max_hz - min_hz) / step_hz).round() as usize;
    for step in 0..=steps {
        let f = (step as f32).mul_add(step_hz, min_hz);
        let m = measure_dft_magnitude_at_freq(signal, f, sample_rate);
        if m > best_mag {
            best_mag = m;
            best_freq = f;
        }
    }
    (best_freq, best_mag)
}

#[test]
fn test_warp_kernels_processing() {
    let mut granular = BeatSyncGranularWarpKernel::new(512);
    let mut complex = ComplexPolyphonicPhaseVocoderKernel::new();
    let mut formant = FormantTextureWarpKernel::new();

    let input = vec![0.5_f32; 512];
    let mut output = vec![0.0_f32; 512];

    granular.process_block(&input, &mut output, (1.0, 1.0), (1.0, 1.0), false);
    assert!(output.iter().any(|&x| x.abs() > 0.0));

    output.fill(0.0);
    complex.process_block(&input, &mut output, (1.0, 1.0), (1.0, 1.0), false);
    assert!(output.iter().all(|x| x.is_finite()));

    output.fill(0.0);
    formant.process_block(&input, &mut output, (1.0, 1.0), (1.0, 1.0), true);
    assert!(output.iter().all(|x| x.is_finite()));
}

#[test]
fn test_warp_node_default() {
    let node = WarpNode::default();
    assert_eq!(node.pitch, 0.0);
    assert_eq!(node.warp_mode, 0.0);
    assert_eq!(node.grain_size, 50.0);
    assert_eq!(node.source_bpm, 120.0);
    assert_eq!(node.warp_markers.len(), 0);
}

#[test]
fn test_map_beat_to_sample_no_markers() {
    let sample = map_beat_to_sample(&[], 1.0, 120.0, 44100.0);
    assert_eq!(sample, 22050.0);

    let sample_2 = map_beat_to_sample(&[], 2.0, 120.0, 44100.0);
    assert_eq!(sample_2, 44100.0);
}

#[test]
fn test_map_beat_to_sample_piecewise_linear() {
    let markers = vec![
        WarpMarker {
            sample_offset: 0,
            beat_offset: 0.0,
        },
        WarpMarker {
            sample_offset: 22050,
            beat_offset: 1.0,
        },
        WarpMarker {
            sample_offset: 66150,
            beat_offset: 2.0,
        },
    ];

    assert_eq!(map_beat_to_sample(&markers, 0.0, 120.0, 44100.0), 0.0);
    assert_eq!(map_beat_to_sample(&markers, 0.5, 120.0, 44100.0), 11025.0);
    assert_eq!(map_beat_to_sample(&markers, 1.0, 120.0, 44100.0), 22050.0);
    assert_eq!(map_beat_to_sample(&markers, 1.5, 120.0, 44100.0), 44100.0);
    assert_eq!(map_beat_to_sample(&markers, 2.0, 120.0, 44100.0), 66150.0);
}

#[test]
fn test_map_beat_to_sample_extrapolation() {
    let markers = vec![
        WarpMarker {
            sample_offset: 22050,
            beat_offset: 1.0,
        },
        WarpMarker {
            sample_offset: 44100,
            beat_offset: 2.0,
        },
    ];

    let before = map_beat_to_sample(&markers, 0.0, 120.0, 44100.0);
    assert!((before - 0.0).abs() < 1e-4, "Expected ~0, got {before}");

    let after = map_beat_to_sample(&markers, 3.0, 120.0, 44100.0);
    assert!(
        (after - 66150.0).abs() < 1e-4,
        "Expected ~66150, got {after}"
    );
}

#[test]
fn test_warp_node_process_silence_when_no_data() {
    let mut node = WarpNode::default();
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    let batch = DataBatch::default();
    let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output buffer");
    };

    assert!(out_buf.is_silent() || out_buf.as_raw().iter().all(|&s| s == 0.0));
}

#[test]
fn test_warp_node_process_with_sample_data() {
    let mut node = WarpNode::default();
    let sample_data = vec![0.5_f32; 44100 * 2];
    node.sample_data = Some(Arc::new(sample_data));

    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    let batch = DataBatch::default();
    let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output buffer");
    };

    assert_eq!(out_buf.frames(), FRAMES);
    assert_eq!(out_buf.channels(), 2);
}

#[test]
fn test_warp_node_mode_switching() {
    let mut node = WarpNode::default();
    let sample_data = vec![0.5_f32; 44100 * 2];
    node.sample_data = Some(Arc::new(sample_data));
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    let gran_ptr_before = node.kernels[0].granular.input_ring.as_ptr();
    let pv_ptr_before = node.kernels[0].phase_vocoder.input_ring.as_ptr();

    node.warp_mode = 0.0;
    let out0 = node.process_buffer(DataBatch::default(), FRAMES, &mut pool, &ctx);
    assert!(!out0.is_empty());
    assert_eq!(node.kernels[0].active_mode, WarpAlgorithmMode::Beats);

    node.warp_mode = 2.0;
    let out2 = node.process_buffer(DataBatch::default(), FRAMES, &mut pool, &ctx);
    assert!(!out2.is_empty());
    assert_eq!(node.kernels[0].active_mode, WarpAlgorithmMode::Texture);
    assert!((node.kernels[0].phase_vocoder.formant_preserve_amount - 1.0).abs() < 1e-6);
    assert!(node.kernels[0].phase_vocoder.enable_texture_floor);

    node.warp_mode = 3.0;
    let out3 = node.process_buffer(DataBatch::default(), FRAMES, &mut pool, &ctx);
    assert!(!out3.is_empty());
    assert_eq!(node.kernels[0].active_mode, WarpAlgorithmMode::RePitch);

    node.warp_mode = 4.0;
    let out4 = node.process_buffer(DataBatch::default(), FRAMES, &mut pool, &ctx);
    assert!(!out4.is_empty());
    assert_eq!(node.kernels[0].active_mode, WarpAlgorithmMode::Complex);
    assert!(node.kernels[0].phase_vocoder.formant_preserve_amount.abs() < 1e-6);
    assert!(!node.kernels[0].phase_vocoder.enable_texture_floor);

    node.warp_mode = 5.0;
    let out5 = node.process_buffer(DataBatch::default(), FRAMES, &mut pool, &ctx);
    assert!(!out5.is_empty());
    assert_eq!(node.kernels[0].active_mode, WarpAlgorithmMode::ComplexPro);
    assert!((node.kernels[0].phase_vocoder.formant_preserve_amount - 1.0).abs() < 1e-6);
    assert!(node.kernels[0].phase_vocoder.enable_texture_floor);

    // Control port resetting pitch and warp_mode back to 0.0
    node.pitch = 7.0;
    let reset_batch = DataBatch::new(alloc::vec![
        DataValue::Audio(pool.get_audio_buffer_zeroed(FRAMES, 2)),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
    ]);
    let out_reset = node.process_buffer(reset_batch, FRAMES, &mut pool, &ctx);
    assert!(!out_reset.is_empty());
    assert_eq!(node.pitch, 0.0);
    assert_eq!(node.warp_mode, 0.0);
    assert_eq!(node.kernels[0].active_mode, WarpAlgorithmMode::Beats);
    assert_eq!(
        node.kernels[0].granular.input_ring.as_ptr(),
        gran_ptr_before
    );
    assert_eq!(
        node.kernels[0].phase_vocoder.input_ring.as_ptr(),
        pv_ptr_before
    );
}

#[test]
fn test_warp_node_process_before_start_beat_outputs_silence() {
    let mut node = WarpNode::default();
    let sample_data = vec![1.0_f32; 44100 * 2];
    node.sample_data = Some(Arc::new(sample_data));
    node.start_beat = 4.0;

    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, SAMPLE_RATE);

    let batch = DataBatch::new(alloc::vec![
        DataValue::Audio(pool.get_audio_buffer_zeroed(FRAMES, 2)),
        DataValue::Control(0.0),
    ]);

    let out = node.process_buffer(batch, FRAMES, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected audio output buffer");
    };

    assert!(
        out_buf.is_silent() || out_buf.as_raw().iter().all(|&s| s == 0.0),
        "Playback before start_beat must output silence"
    );
}

#[test]
fn test_granular_warp_kernel_large_phase_accumulation() {
    let mut granular = BeatSyncGranularWarpKernel::new(512);
    granular.read_phase = 20_000_000.0_f32;

    let input = vec![0.5_f32; 512];
    let mut output = vec![0.0_f32; 512];

    granular.process_block(&input, &mut output, (1.0, 1.0), (1.0, 1.0), false);
    assert!(
        granular.read_phase.is_finite(),
        "read_phase must remain finite"
    );
    assert!(
        granular.read_phase < (granular.input_ring.len() as f32),
        "read_phase must be bounded modulo ring buffer length"
    );
}

#[test]
fn test_warp_beats_mode_time_stretch_decoupled_from_pitch() {
    let sr = 44100.0f32;
    let total_samples = 16384usize;
    let target_f0 = 440.0f32;

    // Bandlimited 440 Hz harmonic sawtooth (3 harmonics) + periodic smooth bass drum pulse
    let mut input = vec![0.0f32; total_samples];
    for (n, s) in input.iter_mut().enumerate() {
        let t = (n as f32) / sr;
        let saw_440 = 0.35 * libm::sinf(core::f32::consts::TAU * target_f0 * t)
            + 0.12 * libm::sinf(core::f32::consts::TAU * (target_f0 * 2.0) * t)
            + 0.06 * libm::sinf(core::f32::consts::TAU * (target_f0 * 3.0) * t);
        let beat_phase = (n % 8192) as f32 / sr;
        let drum_env = libm::expf(-beat_phase * 35.0) * (1.0 - libm::expf(-beat_phase * 400.0));
        let drum = 0.15 * drum_env * libm::sinf(core::f32::consts::TAU * 90.0 * beat_phase);
        *s = saw_440 + drum;
    }

    let mut kernel = BeatSyncGranularWarpKernel::new(2048);
    kernel.set_loop_mode(TransientLoopMode::Forward);
    let mut output = vec![0.0f32; total_samples];

    // Time-stretch by 1.75x while keeping pitch_semitones = 0.0 (pitch_ratio = 1.0)
    let time_ratio = 1.75f32;
    let pitch_ratio = 1.0f32;
    kernel.process_block(
        &input,
        &mut output,
        (time_ratio, time_ratio),
        (pitch_ratio, pitch_ratio),
        false,
    );

    // Measure fundamental frequency in steady-state window [2048..14336]
    let analysis_slice = &output[2048..14336];
    let (peak_freq, peak_mag) = find_peak_frequency(analysis_slice, 200.0, 800.0, 0.2, sr);

    assert!(
        (peak_freq - target_f0).abs() <= 1.0,
        "Expected 440.0 +- 1.0 Hz when time_ratio=1.75 and pitch_semitones=0.0, got {peak_freq:.2} Hz (mag={peak_mag:.4})"
    );
    assert!(
        peak_mag > 0.15,
        "Expected strong 440 Hz tone, got {peak_mag}"
    );

    // Verify zero rectangular-wrap click discontinuities across the stretched signal
    let mut max_step = 0.0f32;
    for w in analysis_slice.windows(2) {
        let diff = (w[1] - w[0]).abs();
        if diff > max_step {
            max_step = diff;
        }
    }
    assert!(
        max_step < 0.25,
        "Expected smooth Hann crossfades with max |y[n] - y[n-1]| < 0.25, got {max_step:.4}"
    );
}

#[test]
fn test_warp_complex_2048_chord_phase_coherence() {
    let sr = 44100.0f32;
    let total_samples = 24576usize;

    // C-major triad: C4 (261.63 Hz), E4 (329.63 Hz), G4 (392.00 Hz)
    let f_c4 = 261.6256f32;
    let f_e4 = 329.6276f32;
    let f_g4 = 391.9954f32;

    let mut input = vec![0.0f32; total_samples];
    for (n, s) in input.iter_mut().enumerate() {
        let t = (n as f32) / sr;
        *s = 0.30
            * (libm::sinf(core::f32::consts::TAU * f_c4 * t)
                + libm::sinf(core::f32::consts::TAU * f_e4 * t)
                + libm::sinf(core::f32::consts::TAU * f_g4 * t));
    }

    // Shift by +7 semitones (perfect fifth -> G4, B4, D5) at time_ratio = 1.0
    let pitch_ratio = libm::powf(2.0, 7.0 / 12.0);
    let expected_g4 = f_c4 * pitch_ratio; // ~391.995 Hz
    let expected_b4 = f_e4 * pitch_ratio; // ~493.883 Hz
    let expected_d5 = f_g4 * pitch_ratio; // ~587.330 Hz

    let mut kernel = ComplexPolyphonicPhaseVocoderKernel::new();
    let out_len = 12288usize;
    let mut output = vec![0.0f32; out_len];
    kernel.process_block(
        &input,
        &mut output,
        (1.0, 1.0),
        (pitch_ratio, pitch_ratio),
        false,
    );

    let steady = &output[2048..10240];

    let (peak_1, mag_1) =
        find_peak_frequency(steady, expected_g4 - 25.0, expected_g4 + 25.0, 0.25, sr);
    let (peak_2, mag_2) =
        find_peak_frequency(steady, expected_b4 - 25.0, expected_b4 + 25.0, 0.25, sr);
    let (peak_3, mag_3) =
        find_peak_frequency(steady, expected_d5 - 25.0, expected_d5 + 25.0, 0.25, sr);

    assert!(
        (peak_1 - expected_g4).abs() <= 2.0,
        "Shifted C4->G4 peak expected {expected_g4:.2} +- 2.0 Hz, got {peak_1:.2} Hz"
    );
    assert!(
        (peak_2 - expected_b4).abs() <= 2.0,
        "Shifted E4->B4 peak expected {expected_b4:.2} +- 2.0 Hz, got {peak_2:.2} Hz"
    );
    assert!(
        (peak_3 - expected_d5).abs() <= 2.0,
        "Shifted G4->D5 peak expected {expected_d5:.2} +- 2.0 Hz, got {peak_3:.2} Hz"
    );

    // Measure off-peak noise floor far from the three shifted triad partials
    let noise_mag = (measure_dft_magnitude_at_freq(steady, 200.0, sr)
        + measure_dft_magnitude_at_freq(steady, 310.0, sr)
        + measure_dft_magnitude_at_freq(steady, 442.0, sr)
        + measure_dft_magnitude_at_freq(steady, 750.0, sr)
        + measure_dft_magnitude_at_freq(steady, 900.0, sr))
        * 0.2;
    let signal_mag = (mag_1 + mag_2 + mag_3) / 3.0;
    let snr_db = 20.0 * libm::log10f(signal_mag / noise_mag.max(1e-7));
    assert!(
        snr_db > 35.0,
        "Expected phase-locked triad SNR > 35.0 dB, got {snr_db:.2} dB"
    );
}

/// Synthetic "ah" vowel: `F1 = 730 Hz` (`sigma = 90 Hz`), `F2 = 1090 Hz` (`sigma = 100 Hz`).
const VOWEL_F0_HZ: f32 = 120.0;
const VOWEL_F1_HZ: f32 = 730.0;
const VOWEL_F1_SIGMA_HZ: f32 = 90.0;
const VOWEL_F2_HZ: f32 = 1090.0;
const VOWEL_F2_SIGMA_HZ: f32 = 100.0;
const VOWEL_F2_RELATIVE_GAIN: f32 = 0.85;
const VOWEL_SPECTRAL_FLOOR: f32 = 0.02;
const VOWEL_NUM_HARMONICS: u32 = 25;
const VOWEL_OUTPUT_GAIN: f32 = 0.15;
const VOWEL_NUM_SAMPLES: usize = 24576;
/// Formant search bands (Hz) and center tolerances (Hz) shared by the analysis and output checks.
const F1_BAND_HZ: (f32, f32) = (500.0, 920.0);
const F2_BAND_HZ: (f32, f32) = (930.0, 1350.0);
const F1_TOLERANCE_HZ: f32 = 80.0;
const F2_TOLERANCE_HZ: f32 = 100.0;

/// Vocal-tract amplitude of the synthetic vowel at `freq_hz`.
fn vowel_envelope(freq_hz: f32) -> f32 {
    let d1 = (freq_hz - VOWEL_F1_HZ) / VOWEL_F1_SIGMA_HZ;
    let d2 = (freq_hz - VOWEL_F2_HZ) / VOWEL_F2_SIGMA_HZ;
    libm::expf(-0.5 * d1 * d1)
        + VOWEL_F2_RELATIVE_GAIN * libm::expf(-0.5 * d2 * d2)
        + VOWEL_SPECTRAL_FLOOR
}

/// Synthesizes the harmonic "ah" vowel on a `VOWEL_F0_HZ` fundamental.
fn synthesize_vowel(sample_rate: f32) -> alloc::vec::Vec<f32> {
    let mut input = vec![0.0f32; VOWEL_NUM_SAMPLES];
    for (n, s) in input.iter_mut().enumerate() {
        let t = (n as f32) / sample_rate;
        let mut sum = 0.0f32;
        for h in 1..=VOWEL_NUM_HARMONICS {
            let freq = (h as f32) * VOWEL_F0_HZ;
            sum += vowel_envelope(freq) * libm::sinf(core::f32::consts::TAU * freq * t);
        }
        *s = sum * VOWEL_OUTPUT_GAIN;
    }
    input
}

/// Amplitude-squared weighted centroid frequency of `(freq_hz, amplitude)` partials inside `band`.
fn band_power_centroid_hz(partials: &[(f32, f32)], band: (f32, f32)) -> f32 {
    let mut weighted = 0.0f32;
    let mut total = 0.0f32;
    for &(freq, amp) in partials {
        if freq >= band.0 && freq <= band.1 {
            weighted += freq * amp * amp;
            total += amp * amp;
        }
    }
    assert!(total > 0.0, "no partials inside band {band:?}");
    weighted / total
}

/// Largest amplitude of the partials inside `band`.
fn band_peak_amplitude(partials: &[(f32, f32)], band: (f32, f32)) -> f32 {
    partials
        .iter()
        .filter(|(freq, _)| *freq >= band.0 && *freq <= band.1)
        .map(|(_, amp)| *amp)
        .fold(0.0f32, f32::max)
}

#[test]
fn test_complex_pro_cepstral_envelope_resolves_vowel_formants() {
    // Envelope-to-harmonic-tip tolerance at the two formant-peak harmonics (`720 Hz`, `1080 Hz`).
    const FORMANT_PEAK_TOLERANCE_RATIO: f32 = 0.9;
    // The True-Envelope never dips below any resolved harmonic tip by more than `-1 dB`.
    const UPPER_ENVELOPE_MIN_RATIO: f32 = 0.89;
    const FIRST_CHECKED_HARMONIC: u32 = 3;
    const LAST_CHECKED_HARMONIC: u32 = 10;
    const ANALYSIS_FRAME_OFFSET: usize = 4096;
    const ARGMAX_TOLERANCE_BINS: f32 = 2.0;

    let sr = 44100.0f32;
    let bin_hz = sr / (PV_FFT_SIZE as f32);
    let input = synthesize_vowel(sr);
    let mut pv = ComplexPolyphonicPhaseVocoderKernel::new();
    for n in 0..PV_FFT_SIZE {
        pv.fft_re[n] = input[ANALYSIS_FRAME_OFFSET + n] * pv.window[n];
        pv.fft_im[n] = 0.0;
    }
    let (bit_rev, tw_re, tw_im) = (
        pv.bit_rev.clone(),
        pv.twiddle_re.clone(),
        pv.twiddle_im.clone(),
    );
    complex_pv::run_radix2_fft_2048(
        &mut pv.fft_re,
        &mut pv.fft_im,
        &bit_rev,
        &tw_re,
        &tw_im,
        false,
    );
    for k in 0..PV_NUM_BINS {
        pv.mag[k] = libm::hypotf(pv.fft_re[k], pv.fft_im[k]);
    }
    let mag = pv.mag.clone();
    let mut env = vec![0.0f32; PV_NUM_BINS];
    extract_cepstral_spectral_envelope_with_fft(
        &mag,
        &mut env,
        &mut pv.env_scratch,
        &mut pv.fft_re,
        &mut pv.fft_im,
        |re, im, inverse| {
            complex_pv::run_radix2_fft_2048(re, im, &bit_rev, &tw_re, &tw_im, inverse);
        },
    );

    let argmax_hz = |band: (f32, f32)| -> f32 {
        let k_min = (band.0 / bin_hz) as usize;
        let k_max = (band.1 / bin_hz) as usize;
        let best = (k_min..=k_max).fold(k_min, |best, k| if env[k] > env[best] { k } else { best });
        (best as f32) * bin_hz
    };
    let f1 = argmax_hz(F1_BAND_HZ);
    let f2 = argmax_hz(F2_BAND_HZ);
    assert!(
        (f1 - VOWEL_F1_HZ).abs() <= ARGMAX_TOLERANCE_BINS * bin_hz,
        "Analysis envelope F1 expected {VOWEL_F1_HZ} Hz, got {f1:.1} Hz"
    );
    assert!(
        (f2 - VOWEL_F2_HZ).abs() <= ARGMAX_TOLERANCE_BINS * bin_hz,
        "Analysis envelope F2 expected {VOWEL_F2_HZ} Hz, got {f2:.1} Hz"
    );

    for h in FIRST_CHECKED_HARMONIC..=LAST_CHECKED_HARMONIC {
        let k = (((h as f32) * VOWEL_F0_HZ) / bin_hz).round() as usize;
        assert!(
            env[k] >= UPPER_ENVELOPE_MIN_RATIO * mag[k],
            "Envelope {:.2} dips below harmonic {h} tip {:.2} at bin {k}",
            env[k],
            mag[k]
        );
    }
    for formant_peak_hz in [720.0f32, 1080.0] {
        let k = (formant_peak_hz / bin_hz).round() as usize;
        let ratio = env[k] / mag[k];
        assert!(
            (FORMANT_PEAK_TOLERANCE_RATIO..=(1.0 / FORMANT_PEAK_TOLERANCE_RATIO)).contains(&ratio),
            "Envelope/harmonic ratio at {formant_peak_hz} Hz expected ~1.0, got {ratio:.3}"
        );
    }
}

#[test]
fn test_warp_complex_pro_formant_preservation() {
    // Pitch shift +12 semitones (`pitch_ratio = 2.0` -> 240 Hz fundamental), `formant_preserve = 1.0`.
    const PITCH_RATIO: f32 = 2.0;
    const SHIFTED_F0_HZ: f32 = VOWEL_F0_HZ * PITCH_RATIO;
    const SHIFTED_F0_TOLERANCE_HZ: f32 = 5.0;
    const OUTPUT_LEN: usize = 10240;
    const STEADY_RANGE: core::ops::Range<usize> = 2048..8192;
    const NUM_OUTPUT_HARMONICS: u32 = 12;
    /// Half-width (Hz) of the fine peak search around each shifted harmonic.
    const HARMONIC_SEARCH_HALF_WIDTH_HZ: f32 = 10.0;
    const HARMONIC_SEARCH_STEP_HZ: f32 = 0.5;
    /// Preserved formant harmonics must dominate the octave-up harmonics that an unpreserved
    /// (pitch-following) envelope would boost instead: ideal ratio `~50x`, unpreserved `~0.02x`.
    const FORMANT_DOMINANCE_RATIO: f32 = 4.0;
    /// Band of harmonics (`1440..=2400 Hz`) where an unpreserved envelope would place `F1`/`F2`.
    const OCTAVE_UP_BAND_HZ: (f32, f32) = (1400.0, 2450.0);

    let sr = 44100.0f32;
    let input = synthesize_vowel(sr);
    let mut kernel = FormantTextureWarpKernel::new();
    let mut output = vec![0.0f32; OUTPUT_LEN];
    kernel.process_block(
        &input,
        &mut output,
        (1.0, 1.0),
        (PITCH_RATIO, PITCH_RATIO),
        true,
    );
    let steady = &output[STEADY_RANGE];

    let (shifted_f0, _) = find_peak_frequency(
        steady,
        SHIFTED_F0_HZ - 40.0,
        SHIFTED_F0_HZ + 40.0,
        HARMONIC_SEARCH_STEP_HZ,
        sr,
    );
    assert!(
        (shifted_f0 - SHIFTED_F0_HZ).abs() <= SHIFTED_F0_TOLERANCE_HZ,
        "Expected shifted fundamental at {SHIFTED_F0_HZ} Hz, got {shifted_f0:.1} Hz"
    );

    // The pitch-shifted output is harmonic at 240 Hz spacing, so its vocal-tract envelope is only
    // observable at the shifted harmonics: measure each partial exactly (sub-Hz peak search) instead
    // of sampling the 21.5 Hz STFT grid, whose up to -9 dB off-grid bias and 4-bin peak bridging
    // (insufficient for the 11-bin harmonic spacing) previously produced ripple rather than envelope.
    let partials: alloc::vec::Vec<(f32, f32)> = (1..=NUM_OUTPUT_HARMONICS)
        .map(|h| {
            let target = SHIFTED_F0_HZ * (h as f32);
            find_peak_frequency(
                steady,
                target - HARMONIC_SEARCH_HALF_WIDTH_HZ,
                target + HARMONIC_SEARCH_HALF_WIDTH_HZ,
                HARMONIC_SEARCH_STEP_HZ,
                sr,
            )
        })
        .collect();

    let measured_f1 = band_power_centroid_hz(&partials, F1_BAND_HZ);
    let measured_f2 = band_power_centroid_hz(&partials, F2_BAND_HZ);
    assert!(
        (measured_f1 - VOWEL_F1_HZ).abs() <= F1_TOLERANCE_HZ,
        "Expected preserved F1 at {VOWEL_F1_HZ} +- {F1_TOLERANCE_HZ} Hz, got {measured_f1:.1} Hz"
    );
    assert!(
        (measured_f2 - VOWEL_F2_HZ).abs() <= F2_TOLERANCE_HZ,
        "Expected preserved F2 at {VOWEL_F2_HZ} +- {F2_TOLERANCE_HZ} Hz, got {measured_f2:.1} Hz"
    );

    let f1_peak = band_peak_amplitude(&partials, F1_BAND_HZ);
    let f2_peak = band_peak_amplitude(&partials, F2_BAND_HZ);
    let octave_up_peak = band_peak_amplitude(&partials, OCTAVE_UP_BAND_HZ);
    let loudest = partials.iter().map(|(_, amp)| *amp).fold(0.0f32, f32::max);
    assert!(
        f1_peak >= loudest,
        "F1 harmonic ({f1_peak:.4}) must be the loudest output partial (loudest {loudest:.4})"
    );
    assert!(
        f1_peak > FORMANT_DOMINANCE_RATIO * octave_up_peak,
        "F1 harmonic {f1_peak:.4} must dominate octave-up band peak {octave_up_peak:.4}"
    );
    assert!(
        f2_peak > FORMANT_DOMINANCE_RATIO * octave_up_peak,
        "F2 harmonic {f2_peak:.4} must dominate octave-up band peak {octave_up_peak:.4}"
    );
}

#[test]
fn test_warp_node_all_6_modes_produce_distinct_acoustic_signatures() {
    let sr = 44100.0f32;
    let total_frames = 16384usize;
    let mut stereo_pcm = vec![0.0f32; total_frames * 2];
    for i in 0..total_frames {
        let t = (i as f32) / sr;
        let s = 0.45 * libm::sinf(core::f32::consts::TAU * 220.0 * t)
            + 0.25 * libm::sinf(core::f32::consts::TAU * 440.0 * t)
            + 0.15 * libm::sinf(core::f32::consts::TAU * 880.0 * t);
        stereo_pcm[i * 2] = s;
        stereo_pcm[i * 2 + 1] = s;
    }
    let shared_pcm = Arc::new(stereo_pcm);

    let mut mode_outputs: alloc::vec::Vec<alloc::vec::Vec<f32>> = alloc::vec::Vec::new();
    for mode_idx in 0..=5 {
        let mut node = WarpNode {
            sample_data: Some(Arc::clone(&shared_pcm)),
            channels: 2,
            sample_rate: sr,
            source_bpm: 120.0,
            target_bpm: 96.0, // time_ratio = 1.25 != 1.0
            pitch: 5.0,       // +5 semitones != 0.0
            warp_mode: mode_idx as f32,
            grain_size: 40.0,
            transient_loop_mode: 2.0,
            ..Default::default()
        };

        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(2, f64::from(sr));
        let mut batch = DataBatch::default();
        batch.push(DataValue::Audio(pool.get_audio_buffer_zeroed(4096, 1)));
        batch.push(DataValue::Control(5.0));
        batch.push(DataValue::Control(mode_idx as f32));
        batch.push(DataValue::Control(40.0));
        batch.push(DataValue::Control(2.0));

        let out = node.process_buffer(batch, 4096, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output for warp_mode {mode_idx}");
        };
        let mono: alloc::vec::Vec<f32> = buf
            .as_raw()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| c[0])
            .collect();
        let energy: f32 = mono.iter().map(|&x| x * x).sum();
        assert!(
            energy > 1.0,
            "Mode {mode_idx} must produce non-silent warped output, got energy {energy}"
        );
        mode_outputs.push(mono);
    }

    for a in 0..6 {
        for b in (a + 1)..6 {
            let max_diff = mode_outputs[a]
                .iter()
                .zip(mode_outputs[b].iter())
                .map(|(&x, &y)| (x - y).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff > 1e-3,
                "Warp modes {a} and {b} must produce pairwise-distinct waveforms (max_diff={max_diff})"
            );
        }
    }
}

#[test]
fn test_warp_node_piecewise_warp_markers_lock_transients_to_beats_in_process() {
    let sr = 44100.0f32;
    let total_src_frames = 88200usize;
    let mut stereo_pcm = vec![0.0f32; total_src_frames * 2];
    let src_transients = [0usize, 19800, 46200, 66150];
    for &onset in &src_transients {
        for i in 0..64 {
            let env = 1.0 - (i as f32) / 64.0;
            let val = if i % 2 == 0 { 0.95 * env } else { -0.95 * env };
            stereo_pcm[(onset + i) * 2] = val;
            stereo_pcm[(onset + i) * 2 + 1] = val;
        }
    }

    let mut node = WarpNode {
        sample_data: Some(Arc::new(stereo_pcm)),
        channels: 2,
        sample_rate: sr,
        source_bpm: 120.0,
        target_bpm: 120.0,
        warp_mode: WarpAlgorithmMode::Beats as u8 as f32,
        piecewise_warp_map: Some(PiecewiseWarpMap::new(vec![
            PiecewiseWarpMarker {
                source_sample_frame: 0,
                timeline_beat: 0.0,
            },
            PiecewiseWarpMarker {
                source_sample_frame: 19800,
                timeline_beat: 1.0,
            },
            PiecewiseWarpMarker {
                source_sample_frame: 46200,
                timeline_beat: 2.0,
            },
            PiecewiseWarpMarker {
                source_sample_frame: 66150,
                timeline_beat: 3.0,
            },
        ])),
        ..Default::default()
    };

    let render_frames = 70_000usize;
    let mut pool = AudioBufferPool::new();
    let ctx = crate::test_utils::make_context(2, f64::from(sr));
    let out = node.process_buffer(DataBatch::default(), render_frames, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out.get(0) else {
        panic!("Expected warped output buffer");
    };
    let raw = out_buf.as_raw();

    let expected_beat_frames = [0usize, 22050, 44100, 66150];
    for (beat_idx, &expected_frame) in expected_beat_frames.iter().enumerate() {
        let search_start = expected_frame.saturating_sub(512);
        let search_end = (expected_frame + 512).min(render_frames);
        let mut peak_frame = search_start;
        let mut peak_amp = 0.0f32;
        for f in search_start..search_end {
            let amp = raw[f * 2].abs();
            if amp > peak_amp {
                peak_amp = amp;
                peak_frame = f;
            }
        }
        assert!(
            peak_amp > 0.3,
            "Beat {beat_idx} transient must have strong peak amplitude, got {peak_amp}"
        );
        assert!(
            peak_frame.abs_diff(expected_frame) <= 32,
            "Beat {beat_idx} transient expected at frame {expected_frame} +- 32, got {peak_frame}"
        );
    }
}
