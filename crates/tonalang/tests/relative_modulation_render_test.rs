//! Modulation cables modulate a parameter AROUND its set value (SPEC §0.4 / §10).
//!
//! Regression: `lfo -> crush.bits` used to wire the raw `±depth` LFO buffer straight into
//! parameter ports that treat a connected buffer as the absolute value, so `bits` became
//! `±0.5` and the render collapsed (~12 dB quieter / near silent). Each test renders the same
//! patch with and without the modulation cable (under `mastering: raw`, so no adaptive master
//! stage re-levels either render) and asserts that the modulated render (1) stays near the
//! unmodulated level and (2) genuinely varies over time.

use tonalang_test_support::{render_with_default_chain, rms_db};

const SAMPLE_RATE: f32 = 48_000.0;
const RENDER_SECS: f32 = 4.0;
/// Analysis window (100 ms) — short against the 1 Hz LFO period.
const WINDOW_FRAMES: usize = 4_800;
/// Skip the first half second (attack + smoother settling).
const SETTLE_FRAMES: usize = 24_000;
/// Max level deviation of the modulated render from the unmodulated one.
const MAX_LEVEL_DEVIATION_DB: f64 = 6.0;
/// Minimum spread (max − min over windows) of the per-window relative difference between the
/// modulated and unmodulated renders; proves the modulation moves over time.
const MIN_RELATIVE_DIFF_SPREAD: f64 = 0.2;
/// Minimum relative spread of the per-window RMS frequency for pitch-like modulation.
const MIN_FREQUENCY_RELATIVE_SPREAD: f64 = 0.5;

/// Builds a `mastering: #raw` patch: a held sine/saw note through `fx_decl`, optionally with
/// `modulation` lines appended.
fn patch(waveform: &str, fx_decl: &str, modulation: &str) -> String {
    format!(
        r#"
mastering: #raw
automix: off
bpm: 120
lead = PolySynth(waveform: #{waveform}, gain: 0.08, attack: 5ms, decay: 8s, sustain: 1.0, release: 50ms)
{fx_decl}
lead -> fx -> out
{modulation}
#a 2bars {{
    lead [A3:2bars].gate(1.0)
}}
"#
    )
}

/// Renders a patch and returns its left channel after the settle period.
fn render_left(script: &str) -> Vec<f32> {
    let (left, _right) = render_with_default_chain(script, SAMPLE_RATE, RENDER_SECS);
    left[SETTLE_FRAMES..].to_vec()
}

/// Per-window `rms(modulated − dry) / rms(dry)`.
fn windowed_relative_difference(dry: &[f32], modulated: &[f32]) -> Vec<f64> {
    dry.as_chunks::<WINDOW_FRAMES>()
        .0
        .iter()
        .zip(modulated.as_chunks::<WINDOW_FRAMES>().0.iter())
        .map(|(d, m)| {
            let diff_sq: f64 = d
                .iter()
                .zip(m)
                .map(|(a, b)| (f64::from(*b) - f64::from(*a)).powi(2))
                .sum();
            let dry_sq: f64 = d.iter().map(|a| f64::from(*a).powi(2)).sum();
            (diff_sq / dry_sq.max(f64::MIN_POSITIVE)).sqrt()
        })
        .collect()
}

/// Per-window RMS frequency in Hz, `sr / 2π · rms(x[n] − x[n−1]) / rms(x)`.
///
/// Unlike a zero-crossing count this is independent of the relative phase of the partials
/// (a ring modulator's two sidebands), so a slowly drifting phase cannot fake a sweep.
fn windowed_rms_frequency(signal: &[f32]) -> Vec<f64> {
    signal
        .as_chunks::<WINDOW_FRAMES>()
        .0
        .iter()
        .map(|w| {
            let slope_sq: f64 = w
                .windows(2)
                .map(|pair| (f64::from(pair[1]) - f64::from(pair[0])).powi(2))
                .sum();
            let level_sq: f64 = w.iter().map(|x| f64::from(*x).powi(2)).sum();
            let radians_per_sample = (slope_sq / level_sq.max(f64::MIN_POSITIVE)).sqrt();
            radians_per_sample * f64::from(SAMPLE_RATE) / core::f64::consts::TAU
        })
        .collect()
}

fn spread(values: &[f64]) -> f64 {
    let max = values.iter().copied().fold(f64::MIN, f64::max);
    let min = values.iter().copied().fold(f64::MAX, f64::min);
    max - min
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// Renders dry vs modulated, asserts the level stays near the dry level, and returns both.
fn render_pair_and_check_level(
    waveform: &str,
    fx_decl: &str,
    modulation: &str,
) -> (Vec<f32>, Vec<f32>) {
    let dry = render_left(&patch(waveform, fx_decl, ""));
    let modulated = render_left(&patch(waveform, fx_decl, modulation));
    let (dry_db, mod_db) = (rms_db(&dry), rms_db(&modulated));
    assert!(
        (mod_db - dry_db).abs() < MAX_LEVEL_DEVIATION_DB,
        "`{modulation}` must modulate around the set value: dry {dry_db:.1} dB vs modulated \
         {mod_db:.1} dB"
    );
    (dry, modulated)
}

#[test]
fn lfo_to_bitcrusher_bits_keeps_level_and_varies() {
    let (dry, modulated) = render_pair_and_check_level(
        "saw",
        "fx = Bitcrusher(bits: 8)",
        r#"l = Lfo(shape: #sine, rate: 1hz, depth: 0.5)
l -> fx.bits"#,
    );
    let diff = windowed_relative_difference(&dry, &modulated);
    assert!(
        spread(&diff) > MIN_RELATIVE_DIFF_SPREAD,
        "bit depth must move over time: {diff:?}"
    );
}

#[test]
fn lfo_to_amplifier_gain_is_tremolo_around_set_gain() {
    let (dry, modulated) = render_pair_and_check_level(
        "saw",
        "fx = Amplifier(gain: 1.0)",
        r#"l = Lfo(shape: #sine, rate: 1hz, depth: 0.5)
l -> fx.gain"#,
    );
    let diff = windowed_relative_difference(&dry, &modulated);
    assert!(
        spread(&diff) > MIN_RELATIVE_DIFF_SPREAD,
        "gain must swing around its set value: {diff:?}"
    );
}

#[test]
fn lfo_to_ring_modulator_frequency_sweeps_around_set_frequency() {
    let (dry, modulated) = render_pair_and_check_level(
        "sine",
        "fx = RingModulator(frequency: 440hz, mix: 1.0)",
        r#"l = Lfo(shape: #sine, rate: 1hz, depth: 0.5)
l -> fx.frequency"#,
    );
    let dry_hz = mean(&windowed_rms_frequency(&dry));
    let swept_hz = windowed_rms_frequency(&modulated);
    let lowest = swept_hz.iter().copied().fold(f64::MAX, f64::min);
    let highest = swept_hz.iter().copied().fold(f64::MIN, f64::max);
    assert!(
        lowest < dry_hz && dry_hz < highest,
        "carrier must sweep below and above its set 440 Hz (dry {dry_hz:.0} Hz RMS \
         frequency): {swept_hz:?}"
    );
    assert!(
        spread(&swept_hz) / mean(&swept_hz) > MIN_FREQUENCY_RELATIVE_SPREAD,
        "carrier frequency must sweep over time: {swept_hz:?}"
    );
}

#[test]
fn attenuverted_cable_scales_modulation_depth() {
    let fx_decl = "fx = Amplifier(gain: 1.0)";
    let lfo = "l = Lfo(shape: #sine, rate: 1hz, depth: 0.5)";
    let (dry, full) = render_pair_and_check_level("saw", fx_decl, &format!("{lfo}\nl -> fx.gain"));
    let (_, attenuated) =
        render_pair_and_check_level("saw", fx_decl, &format!("{lfo}\nl * 0.25 -> fx.gain"));
    let full_spread = spread(&windowed_relative_difference(&dry, &full));
    let attenuated_spread = spread(&windowed_relative_difference(&dry, &attenuated));
    assert!(
        attenuated_spread < full_spread,
        "`l * 0.25` must modulate less than `l`: {attenuated_spread:.3} vs {full_spread:.3}"
    );
    assert!(
        attenuated_spread > 0.0,
        "attenuated cable must still modulate"
    );
}

/// Regression: `fx.frequency` / `fx.freq` / `fx.pitch` on a node used to be evaluated as
/// note/number unit conversions (a bare 440 or 69), silently dropping the cable; meanwhile bogus
/// unit names (`hz`, `midi`) that are not declared parameters fail strictly.
#[test]
fn cables_to_frequency_and_pitch_named_ports_are_kept() {
    const VALID_PORTS: [(&str, &str); 3] = [
        (
            "fx = RingModulator(frequency: 440hz, mix: 1.0)",
            "frequency",
        ),
        ("fx = Exciter(freq: 3.2khz, drive: 0.3, mix: 0.25)", "freq"),
        (
            "fx = GrainDelay(time: 300ms, pitch: 0semitones, mix: 0.5)",
            "pitch",
        ),
    ];
    for (fx_decl, port) in VALID_PORTS {
        let script = patch(
            "sine",
            fx_decl,
            &format!(
                r#"l = Lfo(shape: #sine, rate: 1hz, depth: 0.5)
l -> fx.{port}"#
            ),
        );
        let res = tonalang::compile(&script);
        assert!(
            res.diagnostics.iter().all(|d| d.severity != "error"),
            "`l -> fx.{port}` failed with diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("patch must compile to a graph");
        assert!(
            graph.connections.iter().any(|c| c.source_id == "l"
                && c.target_id == "fx"
                && c.is_modulation
                && c.target_param.as_deref() == Some(port)),
            "`l -> fx.{port}` must produce a modulation cable: {:?}",
            graph.connections
        );
    }

    for bogus_port in ["hz", "midi"] {
        let script = patch(
            "sine",
            "fx = RingModulator(frequency: 440hz, mix: 1.0)",
            &format!(
                r#"l = Lfo(shape: #sine, rate: 1hz, depth: 0.5)
l -> fx.{bogus_port}"#
            ),
        );
        let res = tonalang::compile(&script);
        assert!(
            res.diagnostics.iter().any(|d| d.severity == "error"),
            "undeclared port `fx.{bogus_port}` must emit an error diagnostic"
        );
    }
}

/// A binding to an inline chain tail (`keys` is bound to its reverb stage) still routes a
/// `keys.pitch` cable to the chain's root generator, which owns the pitch.
#[test]
fn pitch_cable_on_chain_tail_binding_targets_root_generator() {
    let script = r"
mastering: #raw
bpm: 120
keys = Saw(decay: 800ms).reverb(0.4)
l = Lfo(shape: #sine, rate: 1hz, depth: 0.5)
l -> keys.pitch
#a 2bars {
    keys [A3:2bars].gate(1.0)
}
";
    let graph = tonalang::compile(script)
        .graph
        .expect("patch must compile to a graph");
    assert!(
        graph.connections.iter().any(|c| c.source_id == "l"
            && c.target_id == "keys"
            && c.is_modulation
            && c.target_param.as_deref() == Some("pitch")),
        "`l -> keys.pitch` must modulate the root PolySynth: {:?}",
        graph.connections
    );
}
