//! Round-2 adversarial QA tests (`ML.75-T`) for `Voice(gain:)` interactions:
//! - Lyric-sung `Voice` + `.vel(...)` ramp + `.accent(...)` + `.humanize(...)` in actual rendered audio,
//! - `Voice(gain:)` + `macro` initial value and `song { }` macro automation lane (no double-gain on `Sampler`),
//! - `Voice(gain:)` step-sequencing `lead.gain [0db -6db -12db 0db]` decibel conversion,
//! - `Voice(gain:)` `song { }` lane decibel perceptual interpolation (`SPEC.md` §11 & §13.4),
//! - `Voice` track cloning with `{ ... }` overrides (`SPEC.md` §8),
//! - `Voice(gain:)` section ramp behind downstream FX chain (`.eq(...).reverb(...)`).

use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{CompiledGraph, constants::PARAM_GAIN},
};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const TWO_SECONDS: f32 = 2.0;
const FOUR_SECONDS: f32 = 4.0;
const HALF_SECOND: f32 = 0.5;
const ONE_SECOND: f32 = 1.0;
const SILENCE_FLOOR_DB: f64 = -240.0;
const ENERGY_EPSILON: f64 = 1e-12;
const EXPECTED_MINUS_6DB: f64 = -6.020_6;
const GAIN_DB_TOLERANCE: f64 = 0.85;
const MIN_CRESCENDO_GAIN_DB: f64 = 6.0;
const MIN_RAMP_GAIN_RISE_DB: f64 = 8.0;
const MIN_TIMBRE_L2_DIFF: f32 = 0.02;
const MAX_SAMPLER_PORT_GAIN: f64 = 1.0;
const TARGET_LEAD: &str = "lead";

#[must_use]
fn compile_clean(script: &str) -> CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero compile diagnostics, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    res.graph
        .expect("Clean compilation must produce a CompiledGraph")
}

#[must_use]
fn render_stereo(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let graph = compile_clean(script);
    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.load_graph(graph, false);
    runtime.play();
    let frames = (SAMPLE_RATE_HZ * duration_secs) as usize;
    let (left, right) = runtime.process_block(frames);
    for (&l, &r) in left.iter().zip(right.iter()) {
        assert!(l.is_finite() && r.is_finite(), "Non-finite sample rendered");
    }
    (left, right)
}

#[must_use]
fn window_rms_db(left: &[f32], right: &[f32], start_sec: f32, end_sec: f32) -> f64 {
    let lo = ((start_sec * SAMPLE_RATE_HZ) as usize).min(left.len());
    let hi = ((end_sec * SAMPLE_RATE_HZ) as usize)
        .min(left.len())
        .max(lo + 1);
    let mut sum_sq = 0.0_f64;
    for (&l, &r) in left[lo..hi].iter().zip(&right[lo..hi]) {
        sum_sq += f64::midpoint(f64::from(l).powi(2), f64::from(r).powi(2));
    }
    let rms = (sum_sq / ((hi - lo) as f64)).sqrt();
    if rms > ENERGY_EPSILON {
        20.0 * rms.log10()
    } else {
        SILENCE_FLOOR_DB
    }
}

#[must_use]
fn rms_diff_f32(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "buffer lengths must match");
    let sum_sq: f64 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2))
        .sum();
    ((sum_sq / (a.len().max(1) as f64)).sqrt()) as f32
}

#[test]
fn lyric_voice_vel_ramp_accent_and_humanize_affect_rendered_audio() {
    // 1. `.vel(0.15 -> 1.0)` on a lyric-sung `Voice(gain: 1.5)` must produce an audible crescendo
    //    from beat 1 (`0.0..0.5 s` at 120 BPM) to beat 4 (`1.5..2.0 s`), not flat pre-baked 0.85!
    let crescendo_script = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 1.5)
#verse 1bar {
    lead [C4:4 C4:4 C4:4 C4:4]
        \"la la la la\"
    lead.vel(0.15 -> 1.0)
}
";
    let (cres_l, cres_r) = render_stereo(crescendo_script, TWO_SECONDS);
    let beat1_db = window_rms_db(&cres_l, &cres_r, 0.05, 0.45);
    let beat4_db = window_rms_db(&cres_l, &cres_r, 1.55, 1.95);
    let crescendo_rise_db = beat4_db - beat1_db;
    assert!(
        crescendo_rise_db >= MIN_CRESCENDO_GAIN_DB,
        "`lead.vel(0.15 -> 1.0)` on lyric-sung Voice updated event JSON but had zero effect on rendered audio: beat1={beat1_db:.2} dB, beat4={beat4_db:.2} dB (rise={crescendo_rise_db:+.2} dB, expected >= +{MIN_CRESCENDO_GAIN_DB:.1} dB)"
    );

    // 2. Combined interaction: gain ramp + `.accent(...)` + `.humanize(...)` on the same lyric `Voice`
    //    must differ acoustically from the un-humanized / un-accented baseline.
    let plain_script = "\
bpm: 120
seed: 7
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 1.0)
#verse 1bar {
    lead.gain 0.6 -> 1.6 over 1bar
    lead [C4@0.5:4 E4@0.5:4 G4@0.5:4 C5@0.5:4]
        \"la la la la\"
}
";
    let humanized_accent_script = "\
bpm: 120
seed: 7
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 1.0)
#verse 1bar {
    lead.gain 0.6 -> 1.6 over 1bar
    lead [C4@0.5:4 E4@0.5:4 G4@0.5:4 C5@0.5:4]
        \"la la la la\"
    lead.accent(every: 2, boost: 1.6)
    lead.humanize(timing: 18ms, vel: 0.15)
}
";
    let (plain_l, _) = render_stereo(plain_script, TWO_SECONDS);
    let (hum_l, _) = render_stereo(humanized_accent_script, TWO_SECONDS);
    assert_ne!(
        plain_l, hum_l,
        "`.accent(...)` + `.humanize(...)` on lyric-sung Voice produced bit-identical audio to un-accented/un-humanized Voice"
    );
}

#[test]
fn voice_gain_macro_and_macro_song_lane_do_not_double_apply_on_root_sampler() {
    let direct_half = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 0.5)
#v 1bar {
    lead [C4@0.25:4 E4@0.25:4 G4@0.25:4 C5@0.25:4]
        \"la la la la\"
}
";
    // `vox_lvl = 0.25` maps `[0.0..2.0]` linearly to `0.5` (`-6.02 dB`), so rendered level must
    // match `Voice(gain: 0.5)` (`db_direct`) within tolerance when declared in canonical SPEC §2 order.
    let macro_half = "\
bpm: 120
mastering: #raw
automix: false
macro vox_lvl = 0.25 { lead.gain: 0..2 }
lead = Voice(voice: #nova, model: #formant, gain: 1.0)
#v 1bar {
    lead [C4@0.25:4 E4@0.25:4 G4@0.25:4 C5@0.25:4]
        \"la la la la\"
}
";
    let (dir_l, dir_r) = render_stereo(direct_half, TWO_SECONDS);
    let (mac_l, mac_r) = render_stereo(macro_half, TWO_SECONDS);
    let db_direct = window_rms_db(&dir_l, &dir_r, 0.0, TWO_SECONDS);
    let db_macro = window_rms_db(&mac_l, &mac_r, 0.0, TWO_SECONDS);
    assert!(
        (db_macro - db_direct).abs() <= GAIN_DB_TOLERANCE,
        "`macro vox_lvl = 0.25 {{ lead.gain: 0..2 }}` failed to set Voice post-gain to 0.5: macro={db_macro:.2} dB vs direct Voice(gain: 0.5)={db_direct:.2} dB"
    );

    // At `vox_lvl = 1.0` (`lead.gain = 2.0`), root `Sampler` `lead` must keep port-legal `gain <= 1.0`.
    let macro_two = "\
bpm: 120
mastering: #raw
automix: false
macro vox_lvl = 1.0 { lead.gain: 0..2 }
lead = Voice(voice: #nova, model: #formant, gain: 1.0)
#v 1bar {
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"la la la la\"
}
";
    let graph_two = compile_clean(macro_two);
    let lead_node = graph_two
        .nodes
        .get(TARGET_LEAD)
        .expect("lead Sampler node exists");
    // No `gain` param means the Sampler keeps its port default (1.0), which is port-legal.
    if let Some(sampler_gain) = lead_node
        .params
        .get(PARAM_GAIN)
        .and_then(serde_json::Value::as_f64)
    {
        assert!(
            sampler_gain <= MAX_SAMPLER_PORT_GAIN,
            "`macro` targeting `lead.gain` wrote out-of-port-range gain {sampler_gain} (> 1.0) directly onto root `Sampler` node `lead`"
        );
    }
}

#[test]
fn voice_gain_step_sequence_with_db_literals_converts_db_to_linear() {
    let baseline_unity = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 0db)
#v 1bar {
    lead [C4@0.25:4 C4@0.25:4 C4@0.25:4 C4@0.25:4]
        \"la la la la\"
}
";
    let step_seq_db = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 1.0)
#v 1bar {
    lead.gain [0db -6db 0db -6db]
    lead [C4@0.25:4 C4@0.25:4 C4@0.25:4 C4@0.25:4]
        \"la la la la\"
}
";
    let (base_l, base_r) = render_stereo(baseline_unity, TWO_SECONDS);
    let (seq_l, seq_r) = render_stereo(step_seq_db, TWO_SECONDS);

    let base_b1_db = window_rms_db(&base_l, &base_r, 0.05, 0.45);
    let seq_b1_db = window_rms_db(&seq_l, &seq_r, 0.05, 0.45);
    let seq_b2_db = window_rms_db(&seq_l, &seq_r, 0.55, ONE_SECOND - 0.05);

    assert!(
        (seq_b1_db - base_b1_db).abs() <= GAIN_DB_TOLERANCE,
        "`lead.gain [0db -6db ...]` treated `0db` as linear `0.0` (silence) instead of unity `1.0`: seq_b1={seq_b1_db:.2} dB vs unity={base_b1_db:.2} dB"
    );
    assert!(
        ((seq_b2_db - seq_b1_db) - EXPECTED_MINUS_6DB).abs() <= GAIN_DB_TOLERANCE,
        "`lead.gain [0db -6db ...]` step 2 expected {EXPECTED_MINUS_6DB:.2} dB below step 1, got {:+.2} dB",
        seq_b2_db - seq_b1_db
    );
}

#[test]
fn voice_gain_song_lane_db_breakpoints_interpolate_per_db_not_linear() {
    // SPEC §11 & §13.4: between `-12db` at bar 1 (beat 0) and `0db` at bar 3 (beat 8) with `#lin`,
    // the exact midpoint at bar 2 (beat 4 = 2.0 s at 120 BPM) must sit at `-6.0 dB` (`0.5012` linear),
    // NOT linear midpoint `(0.2512 + 1.0) / 2 = 0.6256` (`-4.07 dB`).
    let unity_ref = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, vibrato: 0.0, gain: 0db)
#v 2bars {
    lead [C4@0.25:16 | C4@0.25:16]
        \"\"\"
        aah
        aah
        \"\"\"
}
song {
    #v
}
";
    let db_lane_script = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, vibrato: 0.0, gain: 0db)
#v 2bars {
    lead [C4@0.25:16 | C4@0.25:16]
        \"\"\"
        aah
        aah
        \"\"\"
}
song {
    #v
    lead.gain  1: -12db  3: 0db #lin
}
";
    let (ref_l, ref_r) = render_stereo(unity_ref, FOUR_SECONDS);
    let (lane_l, lane_r) = render_stereo(db_lane_script, FOUR_SECONDS);

    // Measure narrow window `[1.90 s .. 2.10 s]` centered on midpoint beat 4.0 (t = 2.00 s).
    let ref_mid_db = window_rms_db(&ref_l, &ref_r, 1.90, 2.10);
    let lane_mid_db = window_rms_db(&lane_l, &lane_r, 1.90, 2.10);
    let mid_delta_db = lane_mid_db - ref_mid_db;
    assert!(
        (mid_delta_db - (-6.0)).abs() <= GAIN_DB_TOLERANCE,
        "`song {{ lead.gain 1: -12db 3: 0db #lin }}` interpolated in linear amplitude ({mid_delta_db:+.2} dB at midpoint) instead of perceptual dB (-6.00 dB expected per SPEC §11 & §13.4)"
    );
}

#[test]
fn voice_clone_with_brace_overrides_updates_synthesized_vocal_config() {
    let base_vox_script = "\
bpm: 120
mastering: #raw
automix: false
vox = Voice(voice: #nova, model: #formant, formant: -8semitones, vibrato: 0.0)
#v 1bar {
    vox [A3:8 C4:8]
        \"one two\"
}
";
    let cloned_vox_script = "\
bpm: 120
mastering: #raw
automix: false
vox  = Voice(voice: #nova, model: #formant, formant: -8semitones, vibrato: 0.0)
vox2 = vox { formant: +8semitones, vibrato: 1.5 }
mix {
    vox  mute
}
#v 1bar {
    vox [A3:8 C4:8]
        \"one two\"
    vox2 [A3:8 C4:8]
        \"one two\"
}
";
    let (base_l, _) = render_stereo(base_vox_script, TWO_SECONDS);
    let (clone_l, _) = render_stereo(cloned_vox_script, TWO_SECONDS);
    let diff = rms_diff_f32(&base_l, &clone_l);
    assert!(
        diff >= MIN_TIMBRE_L2_DIFF,
        "`vox2 = vox {{ formant: +8semitones, vibrato: 1.5 }}` ignored brace overrides on cloned Voice and rendered identical vocal synthesis (rms_diff={diff:.6})"
    );
}

#[test]
fn voice_gain_section_ramp_with_downstream_fx_chain_scales_cleanly() {
    let script = "\
bpm: 120
mastering: #raw
automix: false
lead = Voice(voice: #nova, model: #formant, gain: 0.25)
    .eq(high: +1db)
    .reverb(mix: 0.08)
#verse 2bars {
    lead.gain 0.25 -> 2.0 over 2bars #lin
    lead [C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4 | C4@0.2:4 E4@0.2:4 G4@0.2:4 C5@0.2:4]
        \"\"\"
        la la la la
        la la la la
        \"\"\"
}
";
    let (left, right) = render_stereo(script, FOUR_SECONDS);
    let start_db = window_rms_db(&left, &right, 0.05, HALF_SECOND);
    let end_db = window_rms_db(&left, &right, 3.40, 3.90);
    let rise_db = end_db - start_db;
    assert!(
        rise_db >= MIN_RAMP_GAIN_RISE_DB,
        "`lead.gain 0.25 -> 2.0 over 2bars` behind `.eq().reverb()` expected >= +{MIN_RAMP_GAIN_RISE_DB:.1} dB rise, got {rise_db:+.2} dB (start={start_db:.2}, end={end_db:.2})"
    );
}
