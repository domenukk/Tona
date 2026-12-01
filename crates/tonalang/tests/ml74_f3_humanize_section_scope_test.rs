//! `ML.74-F3` Defect 3 (Gate R): `.humanize(...)` must only affect events belonging to the active
//! section/scope it is called in, never clamping or perturbing timestamps/velocities of events from
//! earlier (or later) sections.

use tonalang::{
    compile,
    types::{CompiledGraph, ScheduledEvent},
};

const BPM_120: f64 = 120.0;
const SECTION_ONE_END_BEAT: f64 = 4.0;
const HUMANIZE_TIMING_MS: f64 = 12.0;
const MAX_TIMING_BEATS_AT_120_BPM: f64 = (HUMANIZE_TIMING_MS / 1_000.0) * (BPM_120 / 60.0);
const TIMING_EPSILON: f64 = 1e-9;

fn compile_clean(script: &str) -> CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    res.graph
        .expect("Clean compilation must yield a CompiledGraph")
}

fn note_events_for<'a>(graph: &'a CompiledGraph, target_id: &str) -> Vec<&'a ScheduledEvent> {
    let mut evs: Vec<&ScheduledEvent> = graph
        .events
        .iter()
        .filter(|e| e.target_id == target_id && e.event_type == "note_on")
        .collect();
    evs.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
    evs
}

#[test]
fn humanize_in_second_section_keeps_first_section_bit_identical_and_bounds_second_section() {
    let baseline_script = r#"
bpm: 120
mastering: #raw

lead = Saw().reverb(0.2)

#first 1bar {
    lead [C4 E4 G4 C5  D4 F4 A4 D5  E4 G4 B4 E5  C4 G3 E3 C3]
}

#second 1bar {
    lead [G4 E4 C4 G3  A4 F4 D4 A3  B4 G4 E4 B3  C5 G4 E4 C4]
}
"#;
    let humanized_script = r#"
bpm: 120
mastering: #raw

lead = Saw().reverb(0.2)

#first 1bar {
    lead [C4 E4 G4 C5  D4 F4 A4 D5  E4 G4 B4 E5  C4 G3 E3 C3]
}

#second 1bar {
    lead [G4 E4 C4 G3  A4 F4 D4 A3  B4 G4 E4 B3  C5 G4 E4 C4]
    lead.humanize(timing: 12ms, vel: 0.08)
}
"#;

    let base_graph = compile_clean(baseline_script);
    let hum_graph = compile_clean(humanized_script);

    let base_evs = note_events_for(&base_graph, "lead");
    let hum_evs = note_events_for(&hum_graph, "lead");
    assert_eq!(base_evs.len(), 32);
    assert_eq!(hum_evs.len(), 32);

    // First section (events 0..16, beats 0.0..4.0): timestamps and velocities must be bit-identical.
    for idx in 0..16 {
        assert_eq!(
            hum_evs[idx].time_in_beats.to_bits(),
            base_evs[idx].time_in_beats.to_bits(),
            "Section 1 event {idx} time_in_beats was mutated by section 2 humanize ({} vs {})",
            hum_evs[idx].time_in_beats,
            base_evs[idx].time_in_beats
        );
        let hum_vel = hum_evs[idx].params["velocity"].as_f64().expect("velocity");
        let base_vel = base_evs[idx].params["velocity"].as_f64().expect("velocity");
        assert_eq!(
            hum_vel.to_bits(),
            base_vel.to_bits(),
            "Section 1 event {idx} velocity was mutated by section 2 humanize"
        );
    }

    // Second section (events 16..32, beats >= 4.0): must move by > 0 on at least one step and <= 12ms on all steps.
    let mut moved_any = false;
    for idx in 16..32 {
        let t_base = base_evs[idx].time_in_beats;
        let t_hum = hum_evs[idx].time_in_beats;
        assert!(
            t_hum >= SECTION_ONE_END_BEAT,
            "Section 2 event {idx} fell before section start {SECTION_ONE_END_BEAT}: {t_hum}"
        );
        let delta = (t_hum - t_base).abs();
        if delta > TIMING_EPSILON {
            moved_any = true;
        }
        assert!(
            delta <= MAX_TIMING_BEATS_AT_120_BPM + TIMING_EPSILON,
            "Section 2 event {idx} moved by {delta:.6} beats, exceeding max {MAX_TIMING_BEATS_AT_120_BPM:.6} beats (12ms at 120 BPM)"
        );
    }
    assert!(
        moved_any,
        "Expected `lead.humanize(timing: 12ms, vel: 0.08)` in #second to displace second-section events"
    );
}

#[test]
fn humanize_across_inherited_sections_and_subwindows_never_clamps_prior_sections() {
    // 1. Inherited section `#second < #first` when `#first` calls `.humanize(...)` (and `#second`
    //    re-evaluates `#first` at `current_loop_offset = 4.0`).
    let single_sec_script = r#"
bpm: 120
mastering: #raw

keys = Saw()

#first 1bar {
    keys [C4 E4 G4 C5  D4 F4 A4 D5  E4 G4 B4 E5  C4 G3 E3 C3]
    keys.humanize(timing: 12ms, vel: 0.06)
}
"#;
    let inherited_two_sec_script = r#"
bpm: 120
mastering: #raw

keys = Saw()

#first 1bar {
    keys [C4 E4 G4 C5  D4 F4 A4 D5  E4 G4 B4 E5  C4 G3 E3 C3]
    keys.humanize(timing: 12ms, vel: 0.06)
}

#second 1bar < #first {
}
"#;
    let single_graph = compile_clean(single_sec_script);
    let inh_graph = compile_clean(inherited_two_sec_script);
    let single_evs = note_events_for(&single_graph, "keys");
    let inh_evs = note_events_for(&inh_graph, "keys");
    assert_eq!(single_evs.len(), 16);
    assert_eq!(inh_evs.len(), 32);

    for idx in 0..16 {
        assert_eq!(
            inh_evs[idx].time_in_beats.to_bits(),
            single_evs[idx].time_in_beats.to_bits(),
            "Inherited #second < #first corrupted #first event {idx} ({} vs {})",
            inh_evs[idx].time_in_beats,
            single_evs[idx].time_in_beats
        );
    }

    // 2. Sub-window `every(1bar)` calling `.humanize(...)` inside `#second` must not clamp or
    //    perturb `#first` events (`0.0..4.0`) or earlier `every` pass events.
    let every_base_script = r#"
bpm: 120
mastering: #raw

keys = Saw()

#first 1bar {
    keys [C4:4 E4:4 G4:4 C5:4]
}

#second 2bars {
    every(1bar) {
        keys [D4:4 F4:4 A4:4 D5:4]
    }
}
"#;
    let every_hum_script = r#"
bpm: 120
mastering: #raw

keys = Saw()

#first 1bar {
    keys [C4:4 E4:4 G4:4 C5:4]
}

#second 2bars {
    every(1bar) {
        keys [D4:4 F4:4 A4:4 D5:4]
        keys.humanize(timing: 12ms, vel: 0.08)
    }
}
"#;
    let every_base = compile_clean(every_base_script);
    let every_hum = compile_clean(every_hum_script);
    let eb_evs = note_events_for(&every_base, "keys");
    let eh_evs = note_events_for(&every_hum, "keys");
    assert_eq!(eb_evs.len(), 12);
    assert_eq!(eh_evs.len(), 12);

    for idx in 0..4 {
        assert_eq!(
            eh_evs[idx].time_in_beats.to_bits(),
            eb_evs[idx].time_in_beats.to_bits(),
            "`every(1bar)` with `.humanize(...)` in #second corrupted #first event {idx} ({} vs {})",
            eh_evs[idx].time_in_beats,
            eb_evs[idx].time_in_beats
        );
    }
}
