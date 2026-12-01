//! `M41.7` integration tests verifying mid-song `meter` changes (`LensMeterMap` / `SongMeterMap`)
//! across `song { }` automation lane mutations (`upsert`/`set_curve`/`delete`/touch commit),
//! `eval_song_macro_automation_lane`, and odd-meter (`7/8`, `5/8`) compilation & audio rendering.

use tonalang::{
    compile,
    lens::{
        extract_document_lens,
        track_stems::{
            SongAutomationPointSpec, commit_touch_automation_envelope_with_curves_in_source,
            delete_song_automation_point_by_target, set_song_automation_curve_by_target,
            upsert_song_automation_point_by_target,
        },
        workspace::LensMeterMap,
    },
    runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const RENDER_DURATION_SECS: f32 = 8.0;
const BEAT_TOL: f64 = 1.0e-3;
const HZ_TOL: f64 = 2.0;

const CUTOFF_BAR_1_HZ: f64 = 400.0;
const CUTOFF_BAR_4_HZ: f64 = 1_600.0;
const CUTOFF_BAR_5_HZ: f64 = 3_200.0;
const CUTOFF_UPDATED_BAR_4_HZ: f64 = 2_400.0;

const BEAT_BAR_1: f64 = 0.0;
const BEAT_BAR_3_7_8: f64 = 8.0;
const BEAT_BAR_4_7_8: f64 = 11.5;
const BEAT_BAR_5_5_8: f64 = 15.0;
const BEAT_BAR_6_5_8: f64 = 17.5;

const EARLY_RMS_START_SECS: f32 = 0.05;
const EARLY_RMS_END_SECS: f32 = 0.45;
const POST_BAR4_RMS_START_SECS: f32 = 5.80;
const POST_BAR4_RMS_END_SECS: f32 = 6.30;
const SILENCE_MAX_RMS: f32 = 1.0e-4;
const AUDIBLE_MIN_RMS: f32 = 0.01;

#[must_use]
fn window_rms(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let i0 = ((start_sec * SAMPLE_RATE_HZ) as usize).min(samples.len());
    let i1 = ((end_sec * SAMPLE_RATE_HZ) as usize).min(samples.len());
    if i1 <= i0 {
        return 0.0;
    }
    let slice = &samples[i0..i1];
    let energy: f64 = slice.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (energy / (slice.len() as f64)).sqrt() as f32
}

#[test]
fn m41_7_song_automation_upsert_curve_delete_and_touch_honor_mid_song_meter_map() {
    // Bar 1..3: 4/4 (8.0 beats). Bar 3..5: 7/8 (3.5 beats/bar -> Bar 4 = 11.5, Bar 5 = 15.0).
    // Bar 5+: 5/8 (2.5 beats/bar -> Bar 6 = 17.5).
    let base_src = "bpm: 120\nmeter: 4/4\nlead = PolySynth(cutoff: 400hz)\n\
        #main 6bars {\n    lead [C4 ~ ~ ~]\n}\n\
        song {\n\
            #main\n\
            meter 1: 4/4  3: 7/8  5: 5/8\n\
            lead.cutoff 1: 400hz  4: 1600hz #lin\n\
        }\n";

    // 1. Upsert a new automation point at Bar 5 downbeat (`beat = 15.0`, NOT 16.0!).
    let with_bar5 = upsert_song_automation_point_by_target(
        base_src,
        "lead.cutoff",
        None,
        BEAT_BAR_5_5_8,
        CUTOFF_BAR_5_HZ,
        Some("#exp"),
    );
    assert!(
        with_bar5.contains("4: 1600hz") && with_bar5.contains("5: 3200hz #exp"),
        "Upserting at beat 15.0 under `1: 4/4  3: 7/8  5: 5/8` must preserve `4: 1600hz` (beat 11.5) \
         and write `5: 3200hz #exp`, got:\n{with_bar5}"
    );

    // 2. Update existing point at beat 11.5 (Bar 4) by proximity without duplicating it.
    let updated_bar4 = upsert_song_automation_point_by_target(
        &with_bar5,
        "lead.cutoff",
        None,
        BEAT_BAR_4_7_8,
        CUTOFF_UPDATED_BAR_4_HZ,
        None,
    );
    let compiled = compile(&updated_bar4);
    assert!(
        !compiled
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "Updated mid-song meter automation script must compile cleanly: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let c_bar1 = graph
        .param_at_beat("lead", "cutoff", BEAT_BAR_1)
        .expect("cutoff at bar 1");
    let c_bar4 = graph
        .param_at_beat("lead", "cutoff", BEAT_BAR_4_7_8)
        .expect("cutoff at bar 4 (beat 11.5)");
    let c_bar5 = graph
        .param_at_beat("lead", "cutoff", BEAT_BAR_5_5_8)
        .expect("cutoff at bar 5 (beat 15.0)");
    assert!((c_bar1 - CUTOFF_BAR_1_HZ).abs() < HZ_TOL);
    assert!(
        (c_bar4 - CUTOFF_UPDATED_BAR_4_HZ).abs() < HZ_TOL,
        "Expected 2400 Hz at beat 11.5 (Bar 4), got {c_bar4}"
    );
    assert!(
        (c_bar5 - CUTOFF_BAR_5_HZ).abs() < HZ_TOL,
        "Expected 3200 Hz at beat 15.0 (Bar 5), got {c_bar5}"
    );

    // 3. Update curve tag on segment 1 (`#step`) and delete middle point (`point_index = 1`).
    let curved = set_song_automation_curve_by_target(&updated_bar4, "lead.cutoff", 1, "#step");
    assert!(
        curved.contains("4: 2400hz #step"),
        "set_song_automation_curve_by_target must keep Bar 4 intact with #step, got:\n{curved}"
    );
    let deleted = delete_song_automation_point_by_target(&curved, "lead.cutoff", 1);
    assert!(
        !deleted.contains("2400hz")
            && !deleted.contains("2.4khz")
            && (deleted.contains("3.2khz") || deleted.contains("3200hz")),
        "Deleting point_index 1 must remove Bar 4 while preserving Bar 5, got:\n{deleted}"
    );

    // 4. Touch automation commit at `[0.0, 11.5, 17.5]` -> Bars `1`, `4`, `6`!
    let touch_specs = [
        SongAutomationPointSpec {
            beat: BEAT_BAR_1,
            value: CUTOFF_BAR_1_HZ,
            curve_tag: None,
        },
        SongAutomationPointSpec {
            beat: BEAT_BAR_4_7_8,
            value: CUTOFF_BAR_4_HZ,
            curve_tag: Some(String::from("#lin")),
        },
        SongAutomationPointSpec {
            beat: BEAT_BAR_6_5_8,
            value: CUTOFF_BAR_5_HZ,
            curve_tag: Some(String::from("#exp")),
        },
    ];
    let touch_committed = commit_touch_automation_envelope_with_curves_in_source(
        base_src,
        "lead.cutoff",
        &touch_specs,
    );
    let meter_map = LensMeterMap::from_source_and_song(&touch_committed, None);
    let lens = extract_document_lens(&touch_committed);
    assert!(
        !lens.instruments.is_empty()
            && (meter_map.bpb_at_beat(BEAT_BAR_3_7_8) - 3.5).abs() < BEAT_TOL
            && (meter_map.bpb_at_beat(BEAT_BAR_5_5_8) - 2.5).abs() < BEAT_TOL,
        "LensMeterMap must report 3.5 bpb at beat 8.0 and 2.5 bpb at beat 15.0"
    );
    assert!(
        (touch_committed.contains("4: 1.6khz") || touch_committed.contains("4: 1600hz"))
            && (touch_committed.contains("6: 3.2khz") || touch_committed.contains("6: 3200hz")),
        "Touch automation envelope must map beats 11.5->Bar 4 and 17.5->Bar 6, got:\n{touch_committed}"
    );
}

#[test]
fn m41_7_macro_automation_lane_evaluates_at_exact_mid_song_meter_beats_and_renders_audio() {
    // At 120 BPM (2 beats/sec):
    // Bar 1..3 (4/4): beats 0.0..8.0 (0.0s..4.0s).
    // Bar 3..4 (7/8): beats 8.0..11.5 (4.0s..5.75s).
    // Bar 4 downbeat = beat 11.5 (5.75s)! Under broken flat `opening_bpb = 4.0`, `4:` landed at
    // beat 12.0 (6.00s) — leaving beats 11.5..12.0 (5.75s..6.00s) muted at `-infdb`!
    let src = "bpm: 120\nmeter: 4/4\nmastering: #raw\nautomix: off\n\
        macro gate_m = 0.0 {\n    syn.gain: -infdb..0db\n}\n\
        syn = Synth()\n\
        #bed 6bars {\n    syn [C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~  C4 ~ ~ ~]\n}\n\
        song {\n\
            #bed\n\
            meter 1: 4/4  3: 7/8\n\
            gate_m 1: 0.0  4: 1.0 #step\n\
        }\n";

    let compiled = compile(src);
    assert!(
        !compiled
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "Macro mid-song meter script must compile without errors: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");

    // Before beat 11.5 (`11.25`), macro must still hold `0.0` (`-infdb` -> linear `0.0`).
    let gain_before_bar4 = graph
        .param_at_beat("syn", "gain", 11.25)
        .expect("syn.gain at beat 11.25");
    // At beat 11.6 (between 11.5 and 12.0!), macro MUST already be `1.0` (`0db` -> linear `1.0`)!
    let gain_at_11_6 = graph
        .param_at_beat("syn", "gain", 11.6)
        .expect("syn.gain at beat 11.6 (inside Bar 4 of 7/8)");
    assert!(
        gain_before_bar4 < 1.0e-4 && (gain_at_11_6 - 1.0).abs() < 1.0e-3,
        "Macro lane `4: 1.0 #step` under `1: 4/4  3: 7/8` must step at beat 11.5 (not 12.0): \
         gain@11.25={gain_before_bar4}, gain@11.6={gain_at_11_6}"
    );

    // Verify real AudioRuntime DSP output opens at 5.75s (beat 11.5)!
    let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_graph(graph, false);
    let (left, _) = rt.render_offline(RENDER_DURATION_SECS);
    let early_rms = window_rms(&left, EARLY_RMS_START_SECS, EARLY_RMS_END_SECS);
    let post_bar4_rms = window_rms(&left, POST_BAR4_RMS_START_SECS, POST_BAR4_RMS_END_SECS);
    assert!(
        early_rms < SILENCE_MAX_RMS && post_bar4_rms > AUDIBLE_MIN_RMS,
        "Rendered audio must stay silent before Bar 4 and sound immediately after beat 11.5 (5.75s): \
         early_rms={early_rms:.6}, post_bar4_rms={post_bar4_rms:.6}"
    );
}
