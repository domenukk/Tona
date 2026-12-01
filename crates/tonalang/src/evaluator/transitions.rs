//! Automated, Generative Transitions Between Musical Sections.
//!
//! Generates professional transition builds, risers, drops, tape stops, wash-outs,
//! drum rolls, drop-out silence gaps, and downlifter impacts between song sections:
//! - `#riser` / `#build`: Snare accelerando roll + HPF rise + 1-beat drop silence gap + crash impact.
//! - `#wash_out` / `#wash`: Highpass sweep + reverb/delay ambient explosion into breakdown.
//! - `#tape_stop`: Vinyl turntable brake deceleration into drop.
//! - `#filter_drop`: Dark lowpass closing filter sweep down to sub frequencies.
//! - `#glitch`: Beat-repeat stutter slice breakdown before next section downbeat.
//! - `#break`: Mutes melodic instruments in the final bar for a solo drum turnaround.
//! - `#impact` / `#downlifter`: 808 sub dive + crash downlifter impact on section downbeat.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        constants::{
            CURVE_EXPONENTIAL, CURVE_LINEAR, EVENT_NOTE_ON, LEGATO_GATE, MODULE_DRUM_MACHINE,
            NODE_ACID, NODE_BASS, NODE_CLAP, NODE_KEYS, NODE_LEAD, NODE_MASTER, NODE_PAD,
            NODE_PERC, NODE_SUB, PARAM_CUTOFF, PARAM_DURATION_BEATS, PARAM_GAIN, PARAM_HPF_CUTOFF,
            PARAM_MIX, PARAM_NOTE, PARAM_PITCH, PARAM_VELOCITY, SAMPLE_ANALOG_KICK_909,
            SAMPLE_CRISP_SNARE_808,
        },
        events_scheduling::schedule_automation,
        punch_in_fx::{schedule_dj_filter, schedule_stutter, schedule_wash},
        rhythm_macros::schedule_snare_roll,
    },
    types::{AudioConnection, AudioNodeConfig, ScheduledEvent},
};

/// Timing envelope for a generated section transition.
#[derive(Debug, Clone, Copy)]
pub struct TransitionTiming {
    pub transition_dur_beats: f64,
    pub section_start_beat: f64,
    pub section_dur_beats: f64,
}

/// Schedules a generated transition leading up to the end of a section (or into the next section).
pub fn schedule_section_transition(
    style: &str,
    timing: TransitionTiming,
    nodes: &mut HashMap<String, AudioNodeConfig>,
    connections: &mut Vec<AudioConnection>,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let TransitionTiming {
        transition_dur_beats,
        section_start_beat,
        section_dur_beats,
    } = timing;
    let style_clean = style.trim_start_matches('#').to_ascii_lowercase();
    let trans_dur = transition_dur_beats.clamp(1.0, section_dur_beats);
    let transition_start = section_start_beat + section_dur_beats - trans_dur;
    let next_section_downbeat = section_start_beat + section_dur_beats;

    // Find or provision drum/snare/master nodes
    let snare_id = find_or_provision_node(
        SAMPLE_CRISP_SNARE_808,
        MODULE_DRUM_MACHINE,
        nodes,
        connections,
    );
    let kick_id = find_node_with_substring(SAMPLE_ANALOG_KICK_909, nodes);
    let synth_nodes = find_melodic_nodes(nodes);

    match style_clean.as_str() {
        "riser" | "build" | "snare_build" | "climax" => {
            // 1. Snare Accelerating Crescendo Roll (e.g. 16 to 32 hits with exponential velocity ramp)
            let hits = if trans_dur >= 8.0 { 32 } else { 16 };
            schedule_snare_roll(
                &snare_id,
                crate::evaluator::rhythm_macros::RollSpec {
                    hits,
                    roll_dur: trans_dur - 0.5, // leave 0.5 beat silence gap before drop!
                    accel: true,
                    velocity: LEGATO_GATE,
                    loop_offset: transition_start,
                },
                events,
                max_duration,
            );

            // 2. High-pass filter riser on all melodic synths (sweeping up to 1200Hz)
            for synth_id in &synth_nodes {
                schedule_automation(
                    synth_id,
                    PARAM_HPF_CUTOFF,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: 20.0,
                        to: 1200.0,
                        duration_beats: trans_dur - 0.5,
                        curve: CURVE_EXPONENTIAL,
                    },
                    transition_start,
                    events,
                    max_duration,
                );
                // Reset HPF back to open at downbeat of new section
                schedule_automation(
                    synth_id,
                    PARAM_HPF_CUTOFF,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: 1200.0,
                        to: 20.0,
                        duration_beats: 0.1,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
            }

            // 3. Tension Drop-Out Gap: Mute kick & sub in the last 0.5 - 1.0 beat before downbeat!
            let gap_start = next_section_downbeat - 0.75;
            events.retain(|e| {
                if let Some(ref k) = kick_id
                    && e.target_id == *k
                    && e.time_in_beats >= gap_start
                    && e.time_in_beats < next_section_downbeat
                {
                    return false;
                }
                !((e.target_id.contains(NODE_SUB) || e.target_id.contains(NODE_BASS))
                    && e.time_in_beats >= gap_start
                    && e.time_in_beats < next_section_downbeat)
            });

            // 4. Downbeat Impact: Crash / Reverb Burst on next section downbeat
            schedule_impact_hit(&snare_id, next_section_downbeat, events, max_duration);
        }

        "wash_out" | "wash" | "ambient_wash" | "space_wash" => {
            for synth_id in &synth_nodes {
                let restore_cutoff = nodes
                    .get(synth_id)
                    .and_then(|n| n.params.get(PARAM_CUTOFF))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(18000.0);
                schedule_wash(synth_id, trans_dur, transition_start, events, max_duration);
                schedule_automation(
                    synth_id,
                    PARAM_CUTOFF,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: restore_cutoff,
                        to: restore_cutoff,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
                schedule_automation(
                    synth_id,
                    PARAM_MIX,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: 0.0,
                        to: 0.0,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
            }
            schedule_wash(
                NODE_MASTER,
                trans_dur,
                transition_start,
                events,
                max_duration,
            );
            schedule_automation(
                NODE_MASTER,
                PARAM_CUTOFF,
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: 18000.0,
                    to: 18000.0,
                    duration_beats: 0.05,
                    curve: CURVE_LINEAR,
                },
                next_section_downbeat,
                events,
                max_duration,
            );
            schedule_automation(
                NODE_MASTER,
                PARAM_MIX,
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: 0.0,
                    to: 0.0,
                    duration_beats: 0.05,
                    curve: CURVE_LINEAR,
                },
                next_section_downbeat,
                events,
                max_duration,
            );
        }

        "tape_stop" | "vinyl_brake" | "spin_down" => {
            // Turntable brake on the last 1.5 beats
            let stop_dur = trans_dur.min(2.0);
            let stop_start = next_section_downbeat - stop_dur;
            for synth_id in &synth_nodes {
                let restore_cutoff = nodes
                    .get(synth_id)
                    .and_then(|n| n.params.get(PARAM_CUTOFF))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(18000.0);
                let restore_gain = nodes
                    .get(synth_id)
                    .and_then(|n| n.params.get(PARAM_GAIN))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                crate::evaluator::punch_in_fx::schedule_tape_stop_with_baseline(
                    synth_id,
                    stop_dur - 0.1,
                    CURVE_EXPONENTIAL,
                    stop_start,
                    (restore_cutoff, restore_gain, false),
                    events,
                    max_duration,
                );
                schedule_automation(
                    synth_id,
                    PARAM_PITCH,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: 1.0,
                        to: 1.0,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
                schedule_automation(
                    synth_id,
                    PARAM_CUTOFF,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: restore_cutoff,
                        to: restore_cutoff,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
                schedule_automation(
                    synth_id,
                    PARAM_GAIN,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: restore_gain,
                        to: restore_gain,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
            }
            if let Some(ref k) = kick_id {
                let restore_cutoff = nodes
                    .get(k)
                    .and_then(|n| n.params.get(PARAM_CUTOFF))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(18000.0);
                let restore_gain = nodes
                    .get(k)
                    .and_then(|n| n.params.get(PARAM_GAIN))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0);
                crate::evaluator::punch_in_fx::schedule_tape_stop_with_baseline(
                    k,
                    stop_dur - 0.1,
                    CURVE_EXPONENTIAL,
                    stop_start,
                    (restore_cutoff, restore_gain, false),
                    events,
                    max_duration,
                );
                schedule_automation(
                    k,
                    PARAM_PITCH,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: 1.0,
                        to: 1.0,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
                schedule_automation(
                    k,
                    PARAM_CUTOFF,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: restore_cutoff,
                        to: restore_cutoff,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
                schedule_automation(
                    k,
                    PARAM_GAIN,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: restore_gain,
                        to: restore_gain,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
            }
        }

        "filter_drop" | "lpf_drop" | "dive" => {
            for synth_id in &synth_nodes {
                let restore_cutoff = nodes
                    .get(synth_id)
                    .and_then(|n| n.params.get(PARAM_CUTOFF))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(18000.0);
                schedule_automation(
                    synth_id,
                    PARAM_CUTOFF,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: 4000.0,
                        to: 200.0,
                        duration_beats: trans_dur,
                        curve: CURVE_EXPONENTIAL,
                    },
                    transition_start,
                    events,
                    max_duration,
                );
                schedule_automation(
                    synth_id,
                    PARAM_CUTOFF,
                    crate::evaluator::events_scheduling::AutomationCurve {
                        from: restore_cutoff,
                        to: restore_cutoff,
                        duration_beats: 0.05,
                        curve: CURVE_LINEAR,
                    },
                    next_section_downbeat,
                    events,
                    max_duration,
                );
            }
        }

        "glitch" | "stutter" | "beat_repeat" => {
            schedule_stutter(
                &snare_id,
                0.03125, // 1/32nd note micro-loop
                trans_dur,
                0.3,
                transition_start,
                events,
                max_duration,
            );
            for synth_id in &synth_nodes {
                schedule_stutter(
                    synth_id,
                    0.0625, // 1/16th note repeat
                    trans_dur,
                    0.2,
                    transition_start,
                    events,
                    max_duration,
                );
            }
        }

        "break" | "drum_solo" | "drop_out" => {
            // Mute all non-drum melodic nodes during the final bar
            for synth_id in &synth_nodes {
                events.retain(|e| {
                    if e.target_id == *synth_id {
                        !(e.time_in_beats >= transition_start
                            && e.time_in_beats < next_section_downbeat)
                    } else {
                        true
                    }
                });
            }
        }

        "impact" | "downlifter" | "sub_drop" => {
            schedule_impact_hit(&snare_id, next_section_downbeat, events, max_duration);
            for synth_id in &synth_nodes {
                schedule_dj_filter(
                    synth_id,
                    0.8,
                    0.0,
                    trans_dur.min(4.0),
                    next_section_downbeat,
                    events,
                    max_duration,
                );
            }
        }

        _ => {
            // Default generic build riser
            schedule_snare_roll(
                &snare_id,
                crate::evaluator::rhythm_macros::RollSpec {
                    hits: 16,
                    roll_dur: trans_dur,
                    accel: true,
                    velocity: 0.9,
                    loop_offset: transition_start,
                },
                events,
                max_duration,
            );
        }
    }

    *max_duration = max_duration.max(next_section_downbeat);
}

#[inline]
fn schedule_impact_hit(
    target_id: &str,
    beat: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let mut params = HashMap::new();
    params.insert(PARAM_NOTE.to_string(), serde_json::json!(49.0)); // Crash cymbal note
    params.insert(PARAM_DURATION_BEATS.to_string(), serde_json::json!(2.0));
    params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(1.0));

    events.push(ScheduledEvent {
        time_in_beats: beat,
        target_id: target_id.to_string(),
        event_type: EVENT_NOTE_ON.to_string(),
        params,
        source_spans: alloc::vec::Vec::new(),
    });
    *max_duration = max_duration.max(beat + 2.0);
}

#[inline]
fn find_or_provision_node(
    name: &str,
    default_module: &str,
    nodes: &mut HashMap<String, AudioNodeConfig>,
    connections: &mut Vec<AudioConnection>,
) -> String {
    if let Some(found) = find_node_with_substring(name, nodes) {
        return found;
    }
    let node_id = name.to_string();
    nodes.insert(
        node_id.clone(),
        AudioNodeConfig {
            id: node_id.clone(),
            module_type: default_module.to_string(),
            params: HashMap::new(),
        },
    );
    connections.push(AudioConnection {
        source_id: node_id.clone(),
        source_port: None,
        target_id: NODE_MASTER.to_string(),
        is_modulation: false,
        target_param: None,
        mod_amount: None,
        mod_offset: None,
        mod_via: None,
    });
    node_id
}

#[inline]
fn find_node_with_substring(
    name: &str,
    nodes: &HashMap<String, AudioNodeConfig>,
) -> Option<String> {
    if nodes.contains_key(name) {
        return Some(name.to_string());
    }
    let mut matches: Vec<String> = nodes
        .keys()
        .filter(|id| id.to_ascii_lowercase().contains(name))
        .cloned()
        .collect();
    matches.sort();
    matches.into_iter().next()
}

#[inline]
fn find_melodic_nodes(nodes: &HashMap<String, AudioNodeConfig>) -> Vec<String> {
    let mut results = Vec::new();
    for (id, config) in nodes {
        let m = config.module_type.to_ascii_lowercase();
        let name = id.to_ascii_lowercase();
        if id != NODE_MASTER
            && !name.contains(SAMPLE_ANALOG_KICK_909)
            && !name.contains(SAMPLE_CRISP_SNARE_808)
            && !name.contains(NODE_CLAP)
            && !name.contains("hat")
            && !name.contains(NODE_PERC)
            && !name.contains("drum")
            && (m.contains("synth")
                || m.contains("poly")
                || m.contains("sampler")
                || m.contains(NODE_LEAD)
                || m.contains(NODE_PAD)
                || m.contains(NODE_BASS)
                || m.contains(NODE_ACID)
                || m.contains(NODE_KEYS))
        {
            results.push(id.clone());
        }
    }
    if results.is_empty() {
        for (id, _) in nodes {
            if id != NODE_MASTER
                && !id.contains(SAMPLE_ANALOG_KICK_909)
                && !id.contains(SAMPLE_CRISP_SNARE_808)
                && !id.contains("hat")
            {
                results.push(id.clone());
            }
        }
    }
    results.sort();
    results
}
