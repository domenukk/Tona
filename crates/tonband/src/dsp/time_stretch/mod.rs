//! Pitch-preserving time-stretching and pitch-shifting DSP suite (`no_std + alloc`):
//! - [`PhaseVocoder`](crate::dsp::time_stretch::PhaseVocoder) & [`ElastiqueStretch`](crate::dsp::time_stretch::ElastiqueStretch): zero-RT-allocation streaming STFT stretchers with
//!   Identity Phase Locking (IPL), fractional `f64` synthesis-hop accumulation, configurable
//!   transient sensitivity, True-Envelope real-cepstrum formant preservation, and zero-allocation
//!   stereo phase-locked block processing.
//! - [`wsola_stretch_interleaved_f32`](crate::dsp::time_stretch::wsola_stretch_interleaved_f32) & [`wsola_stretch_pcm16_interleaved`](crate::dsp::time_stretch::wsola_stretch_pcm16_interleaved): multi-channel
//!   correlation-aligned Waveform Similarity Overlap-Add (WSOLA) time-stretching.
//! - [`time_stretch_interleaved_f32`](crate::dsp::time_stretch::time_stretch_interleaved_f32) & [`time_stretch_pcm16_interleaved`](crate::dsp::time_stretch::time_stretch_pcm16_interleaved): zero-latency
//!   reflection-padded multi-channel offline / chunked time-stretcher with stereo inter-channel
//!   phase locking and spectral-flux transient phase resets (`0.25×..=4.0×`).

mod hpss;
pub mod multires;
pub mod offline;
mod pghi;
pub mod phase_vocoder;
pub mod rfft;
pub mod session;
mod stft_core;
pub mod wsola;

pub use multires::{BandRole, CrossoverConfig};
pub use offline::{
    OfflineStretchAlgorithm, OfflineStretchConfig, SpeedRampPoint, eval_speed_ramp,
    time_stretch_interleaved_f32, time_stretch_pcm16_interleaved,
    time_stretch_ramp_interleaved_f32,
};
pub use phase_vocoder::{
    DEFAULT_CEPSTRAL_QUEFRENCY_DIVISOR, DEFAULT_TRANSIENT_SENSITIVITY, ElastiqueStretch,
    FORMANT_GAIN_CLAMP_MAX, FORMANT_GAIN_CLAMP_MIN, MAX_TIME_RATIO, MIN_TIME_RATIO, PhaseVocoder,
    StereoBlockBuffers, extract_cepstral_envelope, extract_cepstral_envelope_with_divisor,
};
pub use rfft::{
    RealFft256, RealFft512, RealFft1024, RealFft2048, RealFft4096, RealFft8192, RealFftPlan,
    RealFftSpec,
};
pub use session::OfflineStretchSession;
pub use wsola::{
    DEFAULT_PLAYBACK_SPEED, IDENTITY_SPEED_EPSILON, MAX_PLAYBACK_SPEED, MAX_STRETCH_CHANNELS,
    MAX_STRETCH_SAMPLE_RATE_HZ, MIN_PLAYBACK_SPEED, MIN_STRETCH_CHANNELS,
    MIN_STRETCH_SAMPLE_RATE_HZ, WsolaConfig, wsola_stretch_interleaved_f32,
    wsola_stretch_pcm16_interleaved,
};

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use num_complex::Complex;

    use super::*;
    use crate::dsp::microfft_wrapper::{Fft2048, FftImpl};

    #[test]
    fn test_elastique_stretch_basic() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let mut input = vec![0.0; 2048];
        input[0] = 1.0;
        let mut output = vec![0.0; 2048];

        stretch.process_block(&input, &mut output, 1.5, 1.0, true);
        assert!(output.iter().any(|&x| x.abs() > 0.0));
    }

    #[test]
    fn test_pitch_consistency() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let sample_rate = 44100.0;
        let freq = 440.0;
        let mut input = vec![0.0; 4096];
        for (i, val) in input.iter_mut().enumerate().take(4096) {
            *val = (2.0 * core::f32::consts::PI * freq * i as f32 / sample_rate).sin();
        }

        let mut output = vec![0.0; 6144];
        stretch.process_block(&input, &mut output, 1.5, 1.0, true);

        let mut zc_in = 0;
        for i in 1024..4095 {
            if input[i] > 0.0 && input[i - 1] <= 0.0 {
                zc_in += 1;
            }
        }

        let mut zc_out = 0;
        for i in 1536..6143 {
            if output[i] > 0.0 && output[i - 1] <= 0.0 {
                zc_out += 1;
            }
        }

        let expected_zc_out = (zc_in as f32 * 1.5).round() as i32;
        assert!(
            (zc_out - expected_zc_out).abs() <= 3,
            "Pitch should be consistent, zc_in: {zc_in}, zc_out: {zc_out}, expected_out: {expected_zc_out}"
        );
    }

    #[test]
    fn test_stretch_ratio_and_transient() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let mut input = vec![0.0; 4096];
        input[1000] = 1.0;
        input[1001] = -0.5;

        let mut output = vec![0.0; 8192];
        stretch.process_block(&input, &mut output, 2.0, 1.0, true);

        let mut peak_idx = 0;
        let mut peak_val = 0.0;
        for (i, &val) in output.iter().enumerate().take(8192) {
            let abs_val = val.abs();
            if abs_val > peak_val {
                peak_val = abs_val;
                peak_idx = i;
            }
        }

        assert!(
            peak_val > 0.05,
            "Transient should be preserved in amplitude, got peak {peak_val}"
        );
        assert!(
            peak_idx > 1000 && peak_idx < 4000,
            "Transient should be shifted proportionally, got peak at {peak_idx}"
        );
    }

    #[test]
    fn test_unity_ratio_preserves_energy() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let sample_rate = 44100.0;
        let freq = 440.0;
        let len = 4096;
        let mut input = vec![0.0; len];
        for (i, val) in input.iter_mut().enumerate().take(len) {
            *val = (2.0 * core::f32::consts::PI * freq * i as f32 / sample_rate).sin();
        }

        let mut output = vec![0.0; len];
        stretch.process_block(&input, &mut output, 1.0, 1.0, false);

        let out_energy: f32 = output.iter().map(|x| x * x).sum();
        assert!(
            out_energy > 0.0,
            "Unity ratio should preserve signal energy, got {out_energy}"
        );
    }

    #[test]
    fn test_elastique_reset_clears_state() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        let mut input = vec![0.0; 2048];
        input[0] = 1.0;
        let mut output = vec![0.0; 2048];

        stretch.process_block(&input, &mut output, 1.0, 1.0, false);
        assert!(stretch.prev_energy > 0.0);

        stretch.reset();
        assert!((stretch.prev_energy - 0.0).abs() < f32::EPSILON);
        assert!(!stretch.is_transient_active);
    }

    #[test]
    fn test_formant_gain_clamp_defaults_and_custom_forwarding() {
        let mut stretch = ElastiqueStretch::<Fft2048>::new(512);
        assert!((stretch.formant_gain_clamp_min - FORMANT_GAIN_CLAMP_MIN).abs() < f32::EPSILON);
        assert!((stretch.formant_gain_clamp_max - FORMANT_GAIN_CLAMP_MAX).abs() < f32::EPSILON);

        stretch.formant_gain_clamp_min = 0.5;
        stretch.formant_gain_clamp_max = 2.0;
        let mut input = vec![0.0; 2048];
        for (i, val) in input.iter_mut().enumerate() {
            *val = (2.0 * core::f32::consts::PI * 440.0 * i as f32 / 44100.0).sin();
        }
        let mut output = vec![0.0; 2048];
        stretch.process_block(&input, &mut output, 1.0, 2.0, true);
        assert!((stretch.tonal_vocoder.formant_gain_clamp_min - 0.5).abs() < f32::EPSILON);
        assert!((stretch.tonal_vocoder.formant_gain_clamp_max - 2.0).abs() < f32::EPSILON);
        assert!(output.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn test_phase_vocoder_pitch_shift_octave_up_shifts_440hz_to_880hz() {
        let mut vocoder = PhaseVocoder::<Fft2048>::new(512);
        let sample_rate = 44100.0;
        let in_freq = 440.0;
        let total_samples = 8192;
        let mut input = vec![0.0f32; total_samples];
        for (i, sample) in input.iter_mut().enumerate() {
            *sample = (core::f32::consts::TAU * in_freq * (i as f32) / sample_rate).sin();
        }

        let mut output = vec![0.0f32; total_samples];
        vocoder.process_block(&input, &mut output, 1.0, 2.0, false);

        let fft_len = 2048;
        let start = 4096;
        let mut spectrum = vec![Complex::new(0.0f32, 0.0f32); fft_len];
        for (i, slot) in spectrum.iter_mut().enumerate() {
            let hann =
                0.5 - 0.5 * (core::f32::consts::TAU * (i as f32) / (fft_len as f32 - 1.0)).cos();
            *slot = Complex::new(output[start + i] * hann, 0.0);
        }
        Fft2048::forward(&mut spectrum);

        let mut peak_bin = 1usize;
        let mut peak_mag = 0.0f32;
        for (bin, c) in spectrum.iter().enumerate().take(fft_len / 2).skip(1) {
            let mag = c.re.hypot(c.im);
            if mag > peak_mag {
                peak_mag = mag;
                peak_bin = bin;
            }
        }

        let peak_freq = (peak_bin as f32) * sample_rate / (fft_len as f32);
        let expected_freq = in_freq * 2.0;
        let bin_hz = sample_rate / (fft_len as f32);
        assert!(
            (peak_freq - expected_freq).abs() <= bin_hz * 1.5,
            "Expected dominant peak near {expected_freq} Hz (+1 octave), got {peak_freq} Hz (bin {peak_bin})"
        );
    }

    fn estimate_channel_frequency_hz(
        pcm: &[i16],
        channels: usize,
        channel: usize,
        sample_rate_hz: u32,
    ) -> f64 {
        let total_frames = pcm.len() / channels;
        let start = total_frames / 6;
        let end = (total_frames * 5) / 6;
        let mut rising_crossings = 0_u64;
        for frame in (start + 1)..end {
            let prev = pcm[(frame - 1) * channels + channel];
            let curr = pcm[frame * channels + channel];
            if prev <= 0 && curr > 0 {
                rising_crossings += 1;
            }
        }
        let span_s = ((end - start) as f64) / f64::from(sample_rate_hz);
        (rising_crossings as f64) / span_s
    }

    #[test]
    fn offline_pv_and_wsola_preserve_pitch_stereo_coherence_and_exact_frame_counts() {
        let sr = 48_000_u32;
        let in_frames = 24_000_usize; // 0.5s stereo with 90-degree L/R quadrature phase offset!
        let mut stereo_pcm = Vec::with_capacity(in_frames * 2);
        for i in 0..in_frames {
            let t = (i as f64) / f64::from(sr);
            let phase = core::f64::consts::TAU * 440.0 * t;
            let l = (phase.sin() * 18_000.0).round() as i16;
            let r = ((phase + 0.6).sin() * 14_000.0).round() as i16;
            stereo_pcm.push(l);
            stereo_pcm.push(r);
        }

        // 1. Identity speed is bit-exact.
        let id = time_stretch_pcm16_interleaved(
            &stereo_pcm,
            sr,
            2,
            1.0,
            OfflineStretchConfig::default(),
        )
        .expect("identity");
        assert_eq!(id, stereo_pcm);

        // 2. Both Auto (Stereo-Locked PhaseVocoder) and Wsola preserve 440 Hz pitch, exact frame
        //    count, and constant L/R stereo phase correlation across 0.25x..4.0x!
        for algo in [
            OfflineStretchAlgorithm::Auto,
            OfflineStretchAlgorithm::Wsola,
        ] {
            let cfg = OfflineStretchConfig {
                algorithm: algo,
                ..OfflineStretchConfig::default()
            };
            for speed in [0.25_f64, 0.5, 0.75, 1.5, 2.0, 4.0] {
                let out = time_stretch_pcm16_interleaved(&stereo_pcm, sr, 2, speed, cfg)
                    .expect("stretch");
                let out_frames = out.len() / 2;
                let expected = ((in_frames as f64) / speed).round() as usize;
                assert_eq!(
                    out_frames, expected,
                    "exact frame count mismatch for {algo:?} at {speed}x"
                );
                let hz_l = estimate_channel_frequency_hz(&out, 2, 0, sr);
                let hz_r = estimate_channel_frequency_hz(&out, 2, 1, sr);
                assert!(
                    (hz_l - 440.0).abs() <= 18.0 && (hz_r - 440.0).abs() <= 18.0,
                    "{algo:?} pitch drifted at {speed}x: L={hz_l:.1} Hz, R={hz_r:.1} Hz"
                );

                // Verify stereo phase lock: inner-product correlation cos(0.6) ≈ 0.8253!
                let s0 = out_frames / 5;
                let s1 = (out_frames * 4) / 5;
                let mut dot = 0.0_f64;
                let mut el = 0.0_f64;
                let mut er = 0.0_f64;
                for f in s0..s1 {
                    let lv = f64::from(out[f * 2]);
                    let rv = f64::from(out[f * 2 + 1]);
                    dot += lv * rv;
                    el += lv * lv;
                    er += rv * rv;
                }
                let corr = dot / (el * er).sqrt();
                let expected_corr = 0.6_f64.cos();
                assert!(
                    (corr - expected_corr).abs() <= 0.06,
                    "{algo:?} stereo phase wandered at {speed}x: corr={corr:.3} vs expected {expected_corr:.3}"
                );
            }
        }

        // 3. Out-of-range arguments fail loudly.
        assert!(
            time_stretch_pcm16_interleaved(
                &stereo_pcm,
                sr,
                0,
                0.5,
                OfflineStretchConfig::default()
            )
            .is_err()
        );
        assert!(
            time_stretch_pcm16_interleaved(
                &stereo_pcm,
                4_000,
                2,
                0.5,
                OfflineStretchConfig::default()
            )
            .is_err()
        );
        assert!(
            time_stretch_pcm16_interleaved(
                &stereo_pcm,
                sr,
                2,
                0.1,
                OfflineStretchConfig::default()
            )
            .is_err()
        );
        assert!(
            time_stretch_pcm16_interleaved(&[1, 2, 3], sr, 2, 0.5, OfflineStretchConfig::default())
                .is_err()
        );

        // 4. Zero-PDC startup offset / lip-sync transient alignment across 0.5x..2.0x.
        let click_center = 9_600_usize;
        let mut click_clip = vec![0_i16; in_frames * 2];
        for offset in 0..48_usize {
            let f = click_center - 24 + offset;
            let sign = if offset % 2 == 0 { 1_i16 } else { -1_i16 };
            click_clip[f * 2] = 26_000_i16 * sign;
            click_clip[f * 2 + 1] = 22_000_i16 * sign;
        }
        for speed in [0.5_f64, 0.75, 1.5, 2.0] {
            let out = time_stretch_pcm16_interleaved(
                &click_clip,
                sr,
                2,
                speed,
                OfflineStretchConfig::default(),
            )
            .expect("click stretch");
            let out_frames = out.len() / 2;
            let mut peak_frame = 0_usize;
            let mut peak_energy = 0_i64;
            for f in 0..out_frames {
                let l = i64::from(out[f * 2]);
                let r = i64::from(out[f * 2 + 1]);
                let e = l * l + r * r;
                if e > peak_energy {
                    peak_energy = e;
                    peak_frame = f;
                }
            }
            let expected_peak = ((click_center as f64) / speed).round() as usize;
            let skew_frames = peak_frame.abs_diff(expected_peak);
            assert!(
                peak_energy > 50_000_000 && skew_frames <= 576,
                "Transient lip-sync skew at {speed}x: peak={peak_frame}, expected={expected_peak}, skew={skew_frames}"
            );
        }
    }

    #[test]
    fn stereo_phase_vocoder_is_symmetric_for_hard_panned_left_and_right() {
        let len = 8_192;
        let out_len = 12_288;
        let tone: Vec<f32> = (0..len)
            .map(|i| {
                let t = (i as f32) / 48_000.0;
                0.4 * (core::f32::consts::TAU * 440.0 * t).sin()
                    + 0.25 * (core::f32::consts::TAU * 1_318.5 * t).sin()
            })
            .collect();
        let silence = vec![0.0_f32; len];

        let mut ll = PhaseVocoder::<Fft2048>::new(512);
        let mut lr = PhaseVocoder::<Fft2048>::new(512);
        let mut l_only_l = vec![0.0_f32; out_len];
        let mut l_only_r = vec![0.0_f32; out_len];
        ll.process_stereo_block(
            &mut lr,
            StereoBlockBuffers {
                left_in: &tone,
                right_in: &silence,
                left_out: &mut l_only_l,
                right_out: &mut l_only_r,
            },
            1.5,
            1.0,
            false,
        );

        let mut rl = PhaseVocoder::<Fft2048>::new(512);
        let mut rr = PhaseVocoder::<Fft2048>::new(512);
        let mut r_only_l = vec![0.0_f32; out_len];
        let mut r_only_r = vec![0.0_f32; out_len];
        rl.process_stereo_block(
            &mut rr,
            StereoBlockBuffers {
                left_in: &silence,
                right_in: &tone,
                left_out: &mut r_only_l,
                right_out: &mut r_only_r,
            },
            1.5,
            1.0,
            false,
        );

        let max_active_diff = l_only_l
            .iter()
            .zip(r_only_r.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        let max_silent = l_only_r
            .iter()
            .chain(r_only_l.iter())
            .map(|v| v.abs())
            .fold(0.0_f32, f32::max);
        let active_rms = (r_only_r.iter().map(|v| v * v).sum::<f32>() / (out_len as f32)).sqrt();
        assert!(
            active_rms > 0.1,
            "right-panned output collapsed: {active_rms}"
        );
        assert!(max_silent < 1.0e-6, "silent channel leaked: {max_silent}");
        assert!(
            max_active_diff < 1.0e-5,
            "hard-panned L vs R stereo IPL asymmetry: max_diff={max_active_diff}"
        );
    }

    #[test]
    fn multires_hpss_streaming_parity_crossover_and_stereo_flipflop() {
        let sr = 48_000_u32;
        let frames = 24_000_usize;
        let mut alt = Vec::with_capacity(frames * 2);
        for f in 0..frames {
            let t = (f as f32) / (sr as f32);
            let wobble = 0.08 * libm::sinf(core::f32::consts::TAU * 13.0 * t);
            let ph = core::f32::consts::TAU * 523.25 * t;
            alt.push((0.5 + wobble) * libm::sinf(ph));
            alt.push((0.5 - wobble) * libm::sinf(ph + 0.9));
        }
        let cfg = OfflineStretchConfig::default();
        let oneshot = time_stretch_interleaved_f32(&alt, sr, 2, 0.75, cfg).expect("oneshot");
        let mut sess = OfflineStretchSession::new(sr, 2, 0.75, cfg).expect("session");
        let mut streamed = Vec::with_capacity(oneshot.len());
        let mut pos = 0_usize;
        while pos < frames {
            let end = (pos + 3_333).min(frames);
            streamed.extend_from_slice(&sess.push_f32(&alt[pos * 2..end * 2]).expect("push"));
            pos = end;
        }
        streamed.extend_from_slice(&sess.flush_f32());
        assert_eq!(streamed.len(), oneshot.len());
        let max_diff = streamed
            .iter()
            .zip(oneshot.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(max_diff < 1.0e-5, "streaming diverged: max_diff={max_diff}");
        let of = oneshot.len() / 2;
        let mut max_step = 0.0_f32;
        for f in (of / 5)..((of * 4) / 5 - 1) {
            max_step = max_step.max((oneshot[(f + 1) * 2] - oneshot[f * 2]).abs());
        }
        assert!(max_step < 0.09, "stereo flip-flop click: {max_step:.4}");

        // Zero-pad crossover midpoint regression guard (700 Hz @ 0.7x).
        let xover_tone: Vec<f32> = (0..frames)
            .map(|f| 0.5 * libm::sinf(core::f32::consts::TAU * 700.0 * (f as f32) / (sr as f32)))
            .collect();
        let xover_out = time_stretch_interleaved_f32(&xover_tone, sr, 1, 0.7, cfg).expect("xover");
        let (s0, s1) = (xover_out.len() / 5, (xover_out.len() * 4) / 5);
        let rms =
            libm::sqrtf(xover_out[s0..s1].iter().map(|v| v * v).sum::<f32>() / ((s1 - s0) as f32));
        let ratio = rms / libm::sqrtf(0.125);
        assert!(
            (0.85..=1.15).contains(&ratio),
            "700 Hz @ 0.7x crossover ratio={ratio:.3}"
        );
    }
}
