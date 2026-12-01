//! Each detector gets a clean control signal that must not trigger and a signal with exactly
//! the injected fault that must trigger, mirroring `scripts/test_digital_artifacts.py`.

use alloc::{vec, vec::Vec};

use audio_engine::dsp::biquad::{BiquadCoeffs, Df2tBiquadState};
use fast_rands::{Rand, StdRand};

use super::{
    DigitalArtifactReadings, MAX_ISOLATED_CLICKS_PER_MINUTE, MAX_TOP_OCTAVE_EXCESS_DB,
    MAX_ZIPPER_SHARPNESS, NO_TOP_OCTAVE_ENERGY_DB, diagnostic_lines, measure_digital_artifacts,
};

const SAMPLE_RATE: f32 = 44_100.0;
const DURATION_SECONDS: f32 = 6.0;
const SAW_HZ: f32 = 110.0;
const SAW_AMPLITUDE: f32 = 0.25;
/// Additive partials up to Nyquist with a 4th-order Butterworth rolloff above 9 kHz
/// (an analog-style top end that keeps falling into the alias band).
const BRIGHT_PARTIALS: usize = 200;
const ROLLOFF_HZ: f32 = 9_000.0;
const ROLLOFF_ORDER: i32 = 8;
const NOISE_TO_NYQUIST_AMPLITUDE: f32 = 0.02;
/// Dense analog-style bed under the saw: white noise through a 4th-order Butterworth lowpass at
/// `ROLLOFF_HZ` (cascaded biquad Q values of the 4th-order Butterworth polynomial).
const BED_NOISE_AMPLITUDE: f32 = 0.05;
const BUTTERWORTH_4TH_ORDER_Q: [f32; 2] = [0.541_196, 1.306_563];
const CLICK_COUNT: usize = 12;
const CLICK_STEP: f32 = 0.4;
const ZIPPER_BLOCK: usize = 128;
const ZIPPER_GAIN_LOW: f32 = 0.55;
const SPUR_HZ: f32 = 15_873.0;
const SPUR_AMPLITUDE: f32 = 0.05;
const DARK_PARTIALS: usize = 20;
const NOISE_FLOOR_AMPLITUDE: f32 = 1e-4;
const INTERSAMPLE_TONE_FRACTION: f32 = 0.25;
const INTERSAMPLE_PHASE: f32 = core::f32::consts::FRAC_PI_4;
const INTERSAMPLE_AMPLITUDE: f32 = 1.3;
const NOISE_SEED: u64 = 20_261_021;

fn sample_count() -> usize {
    (DURATION_SECONDS * SAMPLE_RATE) as usize
}

fn white_noise(len: usize, amplitude: f32) -> Vec<f32> {
    let mut rng = StdRand::with_seed(NOISE_SEED);
    (0..len)
        .map(|_| amplitude * (rng.next_float() as f32 * 2.0 - 1.0))
        .collect()
}

/// Deterministic sine at `hz` synthesised in f64 with a wrapped phase accumulator (f32
/// `sin(2*pi*f*t)` loses the phase after a few seconds at 16 kHz and smears into junk).
fn sine(hz: f32, amplitude: f32) -> Vec<f32> {
    let increment = f64::from(hz) / f64::from(SAMPLE_RATE);
    let mut phase = 0.0_f64;
    (0..sample_count())
        .map(|_| {
            let value = (core::f64::consts::TAU * phase).sin() as f32 * amplitude;
            phase = (phase + increment).fract();
            value
        })
        .collect()
}

fn additive_saw(partials: usize) -> Vec<f32> {
    let mut mix = vec![0.0_f32; sample_count()];
    for k in 1..=partials {
        let partial_hz = SAW_HZ * k as f32;
        let rolloff = 1.0 / (1.0 + (partial_hz / ROLLOFF_HZ).powi(ROLLOFF_ORDER)).sqrt();
        for (acc, s) in mix
            .iter_mut()
            .zip(sine(partial_hz, SAW_AMPLITUDE * rolloff / k as f32))
        {
            *acc += s;
        }
    }
    mix
}

/// White noise rolled off like an analog top end: dense spectrum that keeps falling into the
/// alias band, so a flat white floor added on top shows up as top-octave excess.
fn analog_bed() -> Vec<f32> {
    let mut noise = white_noise(sample_count(), BED_NOISE_AMPLITUDE);
    for q in BUTTERWORTH_4TH_ORDER_Q {
        let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, ROLLOFF_HZ, q);
        let mut state = Df2tBiquadState::default();
        for sample in &mut noise {
            *sample = state.process(*sample, &coeffs);
        }
    }
    noise
}

fn bright_mix() -> Vec<f32> {
    additive_saw(BRIGHT_PARTIALS)
        .into_iter()
        .zip(analog_bed())
        .map(|(s, n)| s + n)
        .collect()
}

fn dark_pad() -> Vec<f32> {
    additive_saw(DARK_PARTIALS)
        .into_iter()
        .zip(white_noise(sample_count(), NOISE_FLOOR_AMPLITUDE))
        .map(|(s, n)| s + n)
        .collect()
}

fn readings(mono: &[f32]) -> DigitalArtifactReadings {
    measure_digital_artifacts(mono, mono, SAMPLE_RATE)
}

/// A full-scale tone at fs/4 sampled 45 degrees off-grid: sample peaks stay at 0.92 but the
/// reconstructed waveform peaks at 1.3 (+2.3 dBTP).
fn intersample_over_tone() -> Vec<f32> {
    (0..sample_count())
        .map(|i| {
            INTERSAMPLE_AMPLITUDE
                * (core::f32::consts::TAU * INTERSAMPLE_TONE_FRACTION * i as f32
                    + INTERSAMPLE_PHASE)
                    .sin()
        })
        .collect()
}

fn click_positions(len: usize) -> Vec<usize> {
    let margin = (0.5 * SAMPLE_RATE) as usize;
    (0..CLICK_COUNT)
        .map(|i| margin + (len - 2 * margin) * i / (CLICK_COUNT - 1))
        .collect()
}

#[test]
fn clean_saw_triggers_nothing() {
    let r = readings(&bright_mix());
    assert!(r.top_octave_excess_db <= MAX_TOP_OCTAVE_EXCESS_DB, "{r:?}");
    assert!(
        r.isolated_clicks_per_minute <= MAX_ISOLATED_CLICKS_PER_MINUTE,
        "{r:?}"
    );
    assert!(r.zipper_sharpness <= MAX_ZIPPER_SHARPNESS, "{r:?}");
    assert!(r.hf_spurs_hz.is_empty(), "{r:?}");
    assert!(!r.has_hard_defect());
    assert!(diagnostic_lines(&r)[0].starts_with("PASS:"));
}

#[test]
fn noise_to_nyquist_flattens_top_octave() {
    let mono: Vec<f32> = bright_mix()
        .into_iter()
        .zip(white_noise(sample_count(), NOISE_TO_NYQUIST_AMPLITUDE))
        .map(|(s, n)| s + n)
        .collect();
    let r = readings(&mono);
    assert!(r.top_octave_excess_db > MAX_TOP_OCTAVE_EXCESS_DB, "{r:?}");
    assert!(
        diagnostic_lines(&r)
            .iter()
            .any(|l| l.starts_with("WARN: Top octave"))
    );
}

#[test]
fn band_limited_tone_reports_no_top_octave_energy() {
    let r = readings(&additive_saw(DARK_PARTIALS));
    assert_eq!(r.top_octave_excess_db, NO_TOP_OCTAVE_ENERGY_DB);
}

#[test]
fn isolated_one_sample_steps_are_clicks() {
    let mut mono = bright_mix();
    for position in click_positions(mono.len()) {
        mono[position] += CLICK_STEP;
    }
    let r = readings(&mono);
    assert!(
        r.isolated_clicks_per_minute > MAX_ISOLATED_CLICKS_PER_MINUTE,
        "{r:?}"
    );
    assert_eq!(r.isolated_click_times_s.len(), CLICK_COUNT);
    assert!(r.has_hard_defect());
    assert!(
        diagnostic_lines(&r)
            .iter()
            .any(|l| l.starts_with("FAIL:") && l.contains("clicks"))
    );
}

#[test]
fn block_rate_gain_stepping_is_zipper() {
    let mono: Vec<f32> = bright_mix()
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            if (i / ZIPPER_BLOCK).is_multiple_of(2) {
                s * ZIPPER_GAIN_LOW
            } else {
                s
            }
        })
        .collect();
    let r = readings(&mono);
    assert!(r.zipper_sharpness > MAX_ZIPPER_SHARPNESS, "{r:?}");
    assert!(
        r.zipper_block == ZIPPER_BLOCK || r.zipper_block == 2 * ZIPPER_BLOCK,
        "{r:?}"
    );
    assert!(r.has_hard_defect());
}

#[test]
fn narrowband_hf_spur_is_reported_but_harmonic_combs_are_not() {
    assert!(
        readings(&dark_pad()).hf_spurs_hz.is_empty(),
        "expected empty"
    );
    let mono: Vec<f32> = dark_pad()
        .into_iter()
        .zip(sine(SPUR_HZ, SPUR_AMPLITUDE))
        .map(|(s, spur)| s + spur)
        .collect();
    let r = readings(&mono);
    let bin_hz = SAMPLE_RATE / 8192.0;
    assert!(
        r.hf_spurs_hz
            .iter()
            .any(|f| (f - SPUR_HZ).abs() < 2.0 * bin_hz),
        "expected the injected spur, got {:?}",
        r.hf_spurs_hz
    );
    assert!(
        !r.has_hard_defect(),
        "spurs are advisory, not a hard defect"
    );
    assert!(
        diagnostic_lines(&r)
            .iter()
            .any(|l| l.starts_with("NOTE: Narrowband HF spurs"))
    );
}

#[test]
fn true_peak_over_zero_dbtp_is_a_hard_defect() {
    let tone = intersample_over_tone();
    assert!(
        tone.iter().all(|s| s.abs() < 1.0),
        "sample peaks must stay below full scale"
    );
    let r = readings(&tone);
    assert!(r.true_peak_dbtp > 0.0, "{r:?}");
    assert!(r.has_hard_defect());
    assert!(
        diagnostic_lines(&r)
            .iter()
            .any(|l| l.starts_with("FAIL: Inter-sample true peak"))
    );
}

#[test]
fn short_buffers_are_unmeasurable_and_clean() {
    let short = additive_saw(DARK_PARTIALS)[..(0.5 * SAMPLE_RATE) as usize].to_vec();
    let r = readings(&short);
    assert!(!r.has_hard_defect(), "{r:?}");
    assert_eq!(r.top_octave_excess_db, NO_TOP_OCTAVE_ENERGY_DB);
    assert!(r.hf_spurs_hz.is_empty() && r.isolated_click_times_s.is_empty());
}
