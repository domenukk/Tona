//! Spectral-envelope formant-shift scaling (`Voice(formant: ±N)`) and conformance tests for the
//! `WORLD` (`CheapTrick` + `D4C`) harmonic-plus-noise singing vocoder.

use super::VoiceSynthConfig;

/// Threshold in semitones below which `formant_shift` is treated as neutral (`0.0 st`).
const FORMANT_SHIFT_EPSILON_ST: f32 = 1.0e-4;
/// Neutral unity formant multiplier (`0.0 st`).
pub(super) const UNITY_FORMANT_SCALE: f32 = 1.0;
/// Minimum clamped formant shift in semitones (`-2` octaves).
const MIN_FORMANT_SHIFT_SEMITONES: f32 = -24.0;
/// Maximum clamped formant shift in semitones (`+2` octaves).
const MAX_FORMANT_SHIFT_SEMITONES: f32 = 24.0;

/// Extracts the user-configured formant shift multiplier (`2^(shift_st / 12)`) for neural
/// speech singing resynthesis without re-applying [`super::super::VoicePreset::formant_scale`].
#[must_use]
pub(super) fn psola_formant_scale_from_config(config: &VoiceSynthConfig) -> f32 {
    let primary_st = if config.formant_shift.is_finite() {
        config.formant_shift
    } else {
        0.0
    };
    let secondary_st = if config.formant_shift_semitones.is_finite() {
        config.formant_shift_semitones
    } else {
        0.0
    };
    let shift_st = if primary_st.abs() > FORMANT_SHIFT_EPSILON_ST {
        primary_st
    } else {
        secondary_st
    };
    if shift_st.abs() <= FORMANT_SHIFT_EPSILON_ST {
        UNITY_FORMANT_SCALE
    } else {
        crate::fast_math::semitone_ratio(
            shift_st.clamp(MIN_FORMANT_SHIFT_SEMITONES, MAX_FORMANT_SHIFT_SEMITONES),
        )
    }
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec, vec::Vec};

    use super::{
        super::{
            PhraseNoteTarget, SungSyllableNote, VoiceSynthConfig, WsolaPhraseOptions,
            render_continuous_phrase_wsola, render_continuous_phrase_wsola_with_options,
            render_notes_with_ferrislm_td_psola,
        },
        UNITY_FORMANT_SCALE, psola_formant_scale_from_config,
    };
    use crate::pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin};

    const TEST_SR: f32 = 24_000.0;
    const SPOKEN_F0_HZ: f32 = 195.0;
    const SUNG_A3_MIDI: u8 = 57;
    const SUNG_A3_HZ: f32 = 220.0;
    const SUNG_A4_MIDI: u8 = 69;
    const SUNG_A4_HZ: f32 = 440.0;
    const SPEECH_DURATION_SEC: f32 = 0.45;
    const SUNG_DURATION_SEC: f32 = 0.60;
    const SPEECH_FADE_SEC: f32 = 0.025;
    const SPEECH_PEAK: f32 = 0.60;
    const MAX_HARMONIC_HZ: f32 = 5_000.0;
    const MAX_HARMONIC_COUNT: u32 = 128;
    const VOWEL_A_FORMANTS: [(f32, f32); 3] = [(800.0, 80.0), (1_200.0, 100.0), (2_500.0, 150.0)];
    const SHIFT_DOWN_ST: f32 = -6.0;
    const SHIFT_UP_ST: f32 = 6.0;
    const ANALYSIS_START_FRAC: f32 = 0.28;
    const ANALYSIS_END_FRAC: f32 = 0.72;
    const YIN_MIN_HZ: f32 = 80.0;
    const YIN_MAX_HZ: f32 = 1_000.0;
    const CENTS_PER_OCTAVE: f32 = 1_200.0;
    const MAX_PITCH_ERROR_CENTS: f32 = 20.0;
    const MIN_CENTROID_SHIFT_HZ: f32 = 90.0;
    const MIN_F1_PEAK_SHIFT_HZ: f32 = 120.0;
    const CENTROID_MAX_HARMONIC: u32 = 18;
    const F1_BAND_MIN_HZ: f32 = 350.0;
    const F1_BAND_MAX_HZ: f32 = 1_500.0;

    fn synth_spoken_vowel() -> Vec<f32> {
        let n = (SPEECH_DURATION_SEC * TEST_SR) as usize;
        let fade = (SPEECH_FADE_SEC * TEST_SR) as usize;
        let harmonics: Vec<(f32, f32)> = (1..=MAX_HARMONIC_COUNT)
            .map(|h| (h as f32, h as f32 * SPOKEN_F0_HZ))
            .take_while(|&(_, f)| f < MAX_HARMONIC_HZ)
            .map(|(h, f)| {
                let env: f32 = VOWEL_A_FORMANTS
                    .iter()
                    .map(|&(c, bw)| {
                        let r = f / c;
                        let d = f * bw / (c * c);
                        1.0 / libm::sqrtf((1.0 - r * r) * (1.0 - r * r) + d * d)
                    })
                    .product();
                (f, env / h)
            })
            .collect();
        let mut out: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / TEST_SR;
                harmonics
                    .iter()
                    .map(|&(f, a)| a * libm::sinf(core::f32::consts::TAU * f * t))
                    .sum::<f32>()
            })
            .collect();
        let peak = out.iter().fold(1.0e-9_f32, |m, &x| m.max(x.abs()));
        for (i, sample) in out.iter_mut().enumerate() {
            let edge = i.min(n - 1 - i);
            let env = if edge < fade {
                0.5 * (1.0 - libm::cosf(core::f32::consts::PI * edge as f32 / fade as f32))
            } else {
                1.0
            };
            *sample *= SPEECH_PEAK * env / peak;
        }
        out
    }

    fn render_mono_note_with_formant(src: &[f32], midi_note: u8, shift_st: f32) -> Vec<f32> {
        let total_frames = libm::roundf(SUNG_DURATION_SEC * TEST_SR) as usize;
        let config = VoiceSynthConfig {
            vibrato_depth: 0.0,
            formant_shift: shift_st,
            formant_shift_semitones: shift_st,
            sample_rate: TEST_SR,
            text: String::from("aah"),
            ..VoiceSynthConfig::default()
        };
        let notes = [SungSyllableNote {
            text: String::from("aah"),
            midi_note,
            start_sec: 0.0,
            duration_sec: SUNG_DURATION_SEC,
            velocity: 1.0,
        }];
        let raw_slices = [src.to_vec()];
        let mut left = vec![0.0_f32; total_frames];
        let mut right = vec![0.0_f32; total_frames];
        let mut slices = Vec::new();
        let mut syllables = Vec::new();
        render_notes_with_ferrislm_td_psola(
            &config,
            &notes,
            &raw_slices,
            TEST_SR,
            (&mut left, &mut right),
            (&mut slices, &mut syllables),
        );
        left.iter()
            .zip(&right)
            .map(|(&l, &r)| f32::midpoint(l, r))
            .collect()
    }

    fn dft_power_at(window: &[f32], freq_hz: f32) -> f32 {
        let n = window.len() as f32;
        let (re, im) = window
            .iter()
            .enumerate()
            .fold((0.0_f32, 0.0_f32), |(re, im), (i, &x)| {
                let hann = 0.5 * (1.0 - libm::cosf(core::f32::consts::TAU * i as f32 / n));
                let phase = core::f32::consts::TAU * freq_hz * i as f32 / TEST_SR;
                (
                    re + x * hann * libm::cosf(phase),
                    im - x * hann * libm::sinf(phase),
                )
            });
        re * re + im * im
    }

    fn harmonic_centroid_and_f1_peak(window: &[f32], f0_hz: f32) -> (f32, f32) {
        let mut weighted_freq = 0.0_f32;
        let mut total_power = 0.0_f32;
        let mut f1_weighted_freq = 0.0_f32;
        let mut f1_total_power = 0.0_f32;
        for h in 1..=CENTROID_MAX_HARMONIC {
            let freq = (h as f32) * f0_hz;
            if freq >= 0.45 * TEST_SR {
                break;
            }
            let power = dft_power_at(window, freq);
            weighted_freq += freq * power;
            total_power += power;
            if (F1_BAND_MIN_HZ..=F1_BAND_MAX_HZ).contains(&freq) {
                f1_weighted_freq += freq * power;
                f1_total_power += power;
            }
        }
        let centroid = weighted_freq / total_power.max(1.0e-12);
        let f1_center = f1_weighted_freq / f1_total_power.max(1.0e-12);
        (centroid, f1_center)
    }

    #[test]
    fn formant_zero_semitones_is_bit_identical_to_unshifted_wsola() {
        let src = synth_spoken_vowel();
        let dst_len = libm::roundf(SUNG_DURATION_SEC * TEST_SR) as usize;
        let default_cfg = VoiceSynthConfig::default();
        assert_eq!(
            psola_formant_scale_from_config(&default_cfg).to_bits(),
            UNITY_FORMANT_SCALE.to_bits()
        );

        let target = PhraseNoteTarget {
            d0: 0,
            d1: dst_len,
            start_hz: SUNG_A4_HZ,
            target_hz: SUNG_A4_HZ,
            glide_dur_sec: 0.0,
            velocity: 1.0,
        };
        let baseline = render_continuous_phrase_wsola(
            &src,
            &[(0, src.len(), 0, dst_len)],
            &[target],
            dst_len,
            TEST_SR,
            0.0,
            false,
        );
        let shifted_zero = render_continuous_phrase_wsola_with_options(
            &src,
            &[(0, src.len(), 0, dst_len)],
            &[target],
            dst_len,
            WsolaPhraseOptions {
                sr: TEST_SR,
                vibrato_st: 0.0,
                formant_scale: psola_formant_scale_from_config(&default_cfg),
                breathiness: 0.0,
                is_melisma_only: false,
            },
        );
        assert_eq!(baseline.len(), shifted_zero.len());
        assert!(
            baseline
                .iter()
                .zip(&shifted_zero)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "formant = 0 st must remain bit-identical to unshifted output"
        );
    }

    #[test]
    fn formant_shift_moves_spectral_centroid_and_f1_peak_while_preserving_sung_pitch() {
        let src = synth_spoken_vowel();

        for (midi_note, target_hz) in [(SUNG_A3_MIDI, SUNG_A3_HZ), (SUNG_A4_MIDI, SUNG_A4_HZ)] {
            let down = render_mono_note_with_formant(&src, midi_note, SHIFT_DOWN_ST);
            let neutral = render_mono_note_with_formant(&src, midi_note, 0.0);
            let up = render_mono_note_with_formant(&src, midi_note, SHIFT_UP_ST);

            for (label, sig) in [("-6st", &down), ("0st", &neutral), ("+6st", &up)] {
                let lo = (sig.len() as f32 * ANALYSIS_START_FRAC) as usize;
                let hi = (sig.len() as f32 * ANALYSIS_END_FRAC) as usize;
                let detected_f0 = detect_pitch_yin(
                    &sig[lo..hi],
                    TEST_SR,
                    YIN_MIN_HZ,
                    YIN_MAX_HZ,
                    DEFAULT_YIN_THRESHOLD,
                )
                .expect("formant-shifted vowel must remain pitched");
                let cents_err = (CENTS_PER_OCTAVE * libm::log2f(detected_f0 / target_hz)).abs();
                assert!(
                    cents_err <= MAX_PITCH_ERROR_CENTS,
                    "MIDI {midi_note} ({target_hz} Hz) at {label}: detected {detected_f0:.2} Hz ({cents_err:.2} cents > {MAX_PITCH_ERROR_CENTS})"
                );
            }

            if midi_note == SUNG_A3_MIDI {
                let lo = (neutral.len() as f32 * ANALYSIS_START_FRAC) as usize;
                let hi = (neutral.len() as f32 * ANALYSIS_END_FRAC) as usize;
                let (centroid_down, f1_down) =
                    harmonic_centroid_and_f1_peak(&down[lo..hi], target_hz);
                let (centroid_zero, f1_zero) =
                    harmonic_centroid_and_f1_peak(&neutral[lo..hi], target_hz);
                let (centroid_up, f1_up) = harmonic_centroid_and_f1_peak(&up[lo..hi], target_hz);

                assert!(
                    centroid_down + MIN_CENTROID_SHIFT_HZ <= centroid_zero
                        && centroid_up >= centroid_zero + MIN_CENTROID_SHIFT_HZ,
                    "spectral centroid must move down for -st and up for +st: down={centroid_down:.1} Hz, 0st={centroid_zero:.1} Hz, up={centroid_up:.1} Hz"
                );
                assert!(
                    f1_down + MIN_F1_PEAK_SHIFT_HZ <= f1_zero
                        && f1_up >= f1_zero + MIN_F1_PEAK_SHIFT_HZ,
                    "F1 resonance center must move down for -st and up for +st: down={f1_down:.1} Hz, 0st={f1_zero:.1} Hz, up={f1_up:.1} Hz"
                );
            }
        }
    }
}
