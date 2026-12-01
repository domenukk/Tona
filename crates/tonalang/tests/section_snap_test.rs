//! SPEC §10: `node.param = value` inside a later section snaps the parameter at that section's
//! start, overriding a ramp that finished there.
//!
//! Regression: the in-section assignment only rewrote the node's static (song-wide) value and no
//! event was scheduled, while the preceding `20.hz -> 520.hz` ramp left the high-pass at 520 Hz,
//! so the snapped section stayed thin (~15 dB quieter).

use tonalang::types::constants::EVENT_AUTOMATE;
use tonalang_test_support::{render_with_default_chain, rms_db};

const SAMPLE_RATE: f32 = 48_000.0;
/// Three 4/4 bars at 120 bpm.
const RENDER_SECS: f32 = 6.0;
const BAR_SECS: f32 = 2.0;
/// Section `c` (the snapped one) starts at bar 3 = beat 8.
const SNAP_SECTION_INDEX: usize = 2;
const SNAP_BEAT: f64 = 8.0;
const SNAPPED_CUTOFF_HZ: f64 = 20.0;
/// The snapped section must sound like the un-filtered opening section.
const MAX_SNAPPED_LEVEL_DEVIATION_DB: f64 = 3.0;
/// Without the snap the section stays high-passed at 520 Hz and is far quieter.
const MIN_SNAP_LEVEL_GAIN_DB: f64 = 6.0;

/// Kick through a high-pass: bar 1 open, bar 2 ramps the cutoff up, bar 3 runs `section_c`.
fn script(section_c: &str) -> String {
    format!(
        r"automix: false
mastering: #raw
bpm: 120
kick = Drum(type: #kick, pitch: 0.3, decay: 0.3, gain: 0.9)
hp = HighPass(cutoff: 20hz, q: 0.707)
kick -> hp -> out
#a 1bar {{
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
}}
#b 1bar {{
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hp.cutoff 20hz -> 520hz over 1bar #exp
}}
#c 1bar {{
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    {section_c}
}}
"
    )
}

/// RMS level (dB) of bar `index` of a render.
fn bar_level_db(signal: &[f32], index: usize) -> f64 {
    let bar_frames = (BAR_SECS * SAMPLE_RATE) as usize;
    rms_db(&signal[index * bar_frames..(index + 1) * bar_frames])
}

#[test]
fn section_snap_schedules_an_automation_at_the_section_start() {
    let graph = tonalang::compile(&script("hp.cutoff = 20hz"))
        .graph
        .expect("script must compile");
    let snap = graph
        .events
        .iter()
        .find(|e| {
            e.target_id == "hp" && e.event_type == EVENT_AUTOMATE && e.time_in_beats == SNAP_BEAT
        })
        .unwrap_or_else(|| panic!("no snap event at beat {SNAP_BEAT}: {:?}", graph.events));
    assert_eq!(
        snap.params.get("to").and_then(serde_json::Value::as_f64),
        Some(SNAPPED_CUTOFF_HZ)
    );
}

#[test]
fn section_snap_overrides_the_finished_ramp() {
    let (snapped, _) =
        render_with_default_chain(&script("hp.cutoff = 20hz"), SAMPLE_RATE, RENDER_SECS);
    let (unsnapped, _) = render_with_default_chain(&script(""), SAMPLE_RATE, RENDER_SECS);
    let open_db = bar_level_db(&snapped, 0);
    let snapped_db = bar_level_db(&snapped, SNAP_SECTION_INDEX);
    let unsnapped_db = bar_level_db(&unsnapped, SNAP_SECTION_INDEX);
    assert!(
        (snapped_db - open_db).abs() < MAX_SNAPPED_LEVEL_DEVIATION_DB,
        "`hp.cutoff = 20hz` must reopen the filter: bar 1 {open_db:.1} dB vs bar 3 {snapped_db:.1} dB"
    );
    assert!(
        snapped_db - unsnapped_db > MIN_SNAP_LEVEL_GAIN_DB,
        "the snap must undo the ramp's 520 Hz high-pass: snapped {snapped_db:.1} dB vs \
         unsnapped {unsnapped_db:.1} dB"
    );
}
