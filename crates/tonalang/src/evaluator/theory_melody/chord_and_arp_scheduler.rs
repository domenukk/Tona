//! Chord progression, arpeggiator, and bass-walk event schedulers.

use super::{
    ArpParams, ChordParams, DEFAULT_NOTE_GATE, EVENT_NOTE_ON, EuclidParams, HashMap,
    PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY, RenderSink, RuntimeValue, ScheduledEvent,
    ToString, Vec, clamp_humanized_event_time, compute_groove_and_swing_at_offset,
    parse_musical_division, parse_note, resolve_chord_notes,
};
use crate::{
    evaluator::velocity_overshoot::clamp_note_velocity,
    parser::patterns::{PARAM_STEP_SPAN, runtime_step_length_spec},
};

/// Evaluates chords method on a poly synth node.
pub fn schedule_chords(
    target_id: &str,
    chords_arr: &[RuntimeValue],
    root: &str,
    scale: &str,
    params: ChordParams<'_>,
    sink: RenderSink<'_>,
) {
    let ChordParams {
        raw_step,
        gate,
        gates,
        vels,
        groove,
        swing,
        humanize,
        duration_beats,
        velocity,
        repeat_override,
        loop_offset: current_loop_offset,
        time_scale: current_time_scale,
    } = params;
    let RenderSink {
        rng,
        events,
        max_duration,
    } = sink;
    if chords_arr.is_empty() {
        return;
    }

    let chord_count = chords_arr.len();
    let has_step_span = chords_arr.iter().any(|it| {
        matches!(
            it,
            RuntimeValue::ParamLocked { params, .. } if params.contains_key(PARAM_STEP_SPAN)
        )
    });
    let is_sixteenth_grid = raw_step.is_none()
        && (has_step_span
            || (chord_count >= 16
                && chords_arr.iter().any(|it| {
                    matches!(
                        it,
                        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s)
                            if matches!(s.trim(), "_" | "." | "~" | "-")
                    )
                })));
    let step_dur = raw_step.map_or_else(
        || {
            if is_sixteenth_grid {
                0.25 / current_time_scale
            } else {
                (duration_beats / (chord_count as f64)).min(4.0 / current_time_scale)
            }
        },
        |r| parse_musical_division(r) / current_time_scale,
    );
    let item_step_durs: Vec<f64> = chords_arr
        .iter()
        .map(|it| runtime_step_length_spec(it).to_beats(step_dur, current_time_scale))
        .collect();
    let prog_duration: f64 = item_step_durs.iter().sum::<f64>().max(0.01);
    let repeat_count = repeat_override
        .unwrap_or_else(|| (duration_beats / prog_duration).round().max(1.0) as usize);
    let default_chord_gate = gate.unwrap_or(0.85);

    let mut last_event_indices: Vec<usize> = Vec::new();
    for rep in 0..repeat_count {
        let rep_offset = current_loop_offset + (rep as f64) * prog_duration;
        let mut cumulative_step_offset = 0.0_f64;
        for (i, chord_item) in chords_arr.iter().enumerate() {
            let item_dur = item_step_durs[i];
            let base_step_offset = cumulative_step_offset;
            cumulative_step_offset += item_dur;
            let mut chord_gate = gates
                .filter(|g| !g.is_empty())
                .map_or(default_chord_gate, |g| g[i % g.len()]);
            let mut chord_strum_beats = 0.0_f64;
            let mut chord_prob: Option<f64> = None;
            let mut chord_nudge_beats = 0.0_f64;
            let mut chord_data = chord_item;
            let mut chord_vel = velocity;
            let mut chord_locks: HashMap<alloc::string::String, RuntimeValue> = HashMap::new();
            while let RuntimeValue::ParamLocked { base, params } = chord_data {
                if let Some(g_lock) = params.get("gate") {
                    chord_gate = g_lock.as_f64();
                }
                if let Some(s_lock) = params.get("strum").or_else(|| params.get("spread")) {
                    chord_strum_beats = s_lock.as_f64().max(0.0);
                }
                if let Some(p_lock) = params
                    .get("prob")
                    .or_else(|| params.get("probability"))
                    .or_else(|| params.get("chance"))
                {
                    chord_prob.get_or_insert(p_lock.as_f64());
                }
                if let Some(n_lock) = params.get("nudge").or_else(|| params.get("offset")) {
                    chord_nudge_beats = n_lock.as_f64();
                }
                if let Some(v_lock) = params
                    .get("velocity")
                    .or_else(|| params.get("vel"))
                    .or_else(|| params.get("vol"))
                {
                    if params.contains_key(super::pattern_transforms::PARAM_VEL_DIRECT) {
                        chord_vel = v_lock.as_f64();
                    } else {
                        chord_vel *= v_lock.as_f64();
                    }
                }
                for (k, v) in params {
                    if !super::pattern_transforms::is_internal_step_param_key(k) {
                        chord_locks.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                chord_data = base.as_ref();
            }

            if let Some(raw_prob) = chord_prob {
                let p = raw_prob.clamp(0.0, 1.0);
                if p <= 0.0 || (p < 1.0 && !rng.gen_bool(p)) {
                    last_event_indices.clear();
                    continue;
                }
            }

            let mut resolved: Vec<f64> = Vec::new();
            match chord_data {
                RuntimeValue::Array(note_items) => {
                    if let Some(RuntimeValue::ParamLocked { params, .. }) = note_items.first()
                        && let Some(v_lock) = params.get("velocity").or_else(|| params.get("vel"))
                    {
                        chord_vel *= v_lock.as_f64();
                    }
                    for item in note_items {
                        let raw_item = match item {
                            RuntimeValue::ParamLocked { base, .. } => base.as_ref(),
                            other => other,
                        };
                        match raw_item {
                            RuntimeValue::Number(n) if *n > 0.0 => resolved.push(*n),
                            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                                if let Some(note) = parse_note(s) {
                                    resolved.push(note.midi);
                                } else {
                                    let ch_notes = resolve_chord_notes(s, root, scale);
                                    resolved.extend(ch_notes);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                    let trimmed = s.trim();
                    if matches!(trimmed, "~" | "-") {
                        for &idx in &last_event_indices {
                            if let Some(ev) = events.get_mut(idx)
                                && let Some(dur) = ev.params.get_mut(PARAM_DURATION_BEATS)
                            {
                                let extended = dur.as_f64().unwrap_or(0.0) + item_dur;
                                *dur = serde_json::json!(extended);
                            }
                        }
                        continue;
                    }
                    if matches!(trimmed, "_" | ".") || trimmed.eq_ignore_ascii_case("rest") {
                        last_event_indices.clear();
                        continue;
                    }
                    resolved = resolve_chord_notes(s, root, scale);
                }
                RuntimeValue::Number(n) => {
                    if *n > 0.0 {
                        resolved.push(*n);
                    }
                }
                _ => {
                    let s = chord_data.as_str();
                    resolved = resolve_chord_notes(&s, root, scale);
                }
            }

            if resolved.is_empty() || chord_vel <= 0.0 {
                last_event_indices.clear();
            } else {
                let (sw_dt, gr_vel) = compute_groove_and_swing_at_offset(
                    base_step_offset,
                    step_dur,
                    current_time_scale,
                    swing,
                    groove,
                );
                let nudge_beats = chord_nudge_beats;
                let mut hit_offset = base_step_offset + sw_dt + nudge_beats;
                if humanize > 0.0 {
                    hit_offset += (rng.next_f64() * 2.0 - 1.0) * humanize * 0.02 * item_dur;
                }

                let step_vel_mult = if let Some(v_arr) = vels.filter(|v| !v.is_empty()) {
                    v_arr[i % v_arr.len()] * (0.5 + 0.5 * gr_vel)
                } else {
                    gr_vel
                };
                let contoured_vel = chord_vel * step_vel_mult;
                let final_vel = if humanize > 0.0 {
                    clamp_note_velocity(
                        contoured_vel * (1.0 + (rng.next_f64() * 2.0 - 1.0) * humanize * 0.20),
                    )
                } else {
                    clamp_note_velocity(contoured_vel)
                };

                let raw_event_time = rep_offset + hit_offset;
                let event_time = if humanize > 0.0 || nudge_beats < 0.0 {
                    clamp_humanized_event_time(raw_event_time, current_loop_offset)
                } else {
                    raw_event_time.max(0.0)
                };
                if event_time < current_loop_offset + duration_beats {
                    let mut normalized_locks: HashMap<alloc::string::String, serde_json::Value> =
                        HashMap::new();
                    for (k, v) in &chord_locks {
                        let (norm_k, norm_v) =
                            crate::evaluator::Evaluator::normalize_param_lock_entry(k, v);
                        if norm_k != *k {
                            normalized_locks.insert(k.clone(), v.to_json_val());
                        }
                        normalized_locks.insert(norm_k, norm_v);
                    }
                    last_event_indices.clear();
                    if chord_strum_beats > 0.0 {
                        let total_dur = item_dur * chord_gate;
                        for (n_idx, &note_midi) in resolved.iter().enumerate() {
                            let delay_beats = (n_idx as f64) * chord_strum_beats;
                            let note_time = event_time + delay_beats;
                            let note_dur = (total_dur - delay_beats).max(0.05);
                            let note_vel = clamp_note_velocity(
                                final_vel * (0.88 + 0.03 * (n_idx as f64).min(5.0)),
                            );
                            let mut params = normalized_locks.clone();
                            params.insert(PARAM_NOTE.to_string(), serde_json::json!(note_midi));
                            params.insert(
                                PARAM_DURATION_BEATS.to_string(),
                                serde_json::json!(note_dur),
                            );
                            params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(note_vel));
                            events.push(ScheduledEvent {
                                time_in_beats: note_time,
                                target_id: target_id.to_string(),
                                event_type: EVENT_NOTE_ON.to_string(),
                                params,
                                source_spans: alloc::vec::Vec::new(),
                            });
                            last_event_indices.push(events.len() - 1);
                        }
                    } else {
                        let mut params = normalized_locks;
                        params.insert("notes".to_string(), serde_json::json!(resolved));
                        params.insert(
                            PARAM_DURATION_BEATS.to_string(),
                            serde_json::json!(item_dur * chord_gate),
                        );
                        params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(final_vel));

                        events.push(ScheduledEvent {
                            time_in_beats: event_time,
                            target_id: target_id.to_string(),
                            event_type: "play_chord".to_string(),
                            params,
                            source_spans: alloc::vec::Vec::new(),
                        });
                        last_event_indices.push(events.len() - 1);
                    }
                }
            }
        }
    }
    let effective_span = repeat_override.map_or(duration_beats, |r| (r as f64) * prog_duration);
    *max_duration = max_duration.max(current_loop_offset + effective_span);
}

struct ArpChordWindow {
    start_beat: f64,
    end_beat: f64,
    sequence: Vec<f64>,
    vel_mult: f64,
}

fn extract_arp_voicing_notes(val: &RuntimeValue, root: &str, scale: &str) -> (Vec<f64>, f64) {
    let mut cur = val;
    let mut vel_mult = 1.0_f64;
    while let RuntimeValue::ParamLocked { base, params } = cur {
        if let Some(v) = params
            .get("velocity")
            .or_else(|| params.get("vel"))
            .or_else(|| params.get("vol"))
        {
            vel_mult *= v.as_f64();
        }
        cur = base.as_ref();
    }
    match cur {
        RuntimeValue::Number(n) => {
            if *n > 0.0 {
                (alloc::vec![*n], vel_mult)
            } else {
                (Vec::new(), vel_mult)
            }
        }
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let trimmed = s.trim();
            if matches!(trimmed, "_" | "." | "~" | "-" | "" | "rest") {
                (Vec::new(), vel_mult)
            } else if let Some(n) = parse_note(trimmed) {
                (alloc::vec![n.midi], vel_mult)
            } else {
                (resolve_chord_notes(trimmed, root, scale), vel_mult)
            }
        }
        RuntimeValue::Array(items) => {
            let mut notes = Vec::new();
            for item in items {
                let (sub_notes, _) = extract_arp_voicing_notes(item, root, scale);
                notes.extend(sub_notes);
            }
            (notes, vel_mult)
        }
        _ => (Vec::new(), vel_mult),
    }
}

fn is_arp_chord_step_element(item: &RuntimeValue, root: &str, scale: &str) -> bool {
    let mut cur = item;
    while let RuntimeValue::ParamLocked { base, params } = cur {
        if params.contains_key("chord_cluster") {
            return true;
        }
        cur = base.as_ref();
    }
    match cur {
        RuntimeValue::Array(_) => true,
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let trimmed = s.trim();
            !matches!(trimmed, "_" | "." | "~" | "-" | "" | "rest")
                && parse_note(trimmed).is_none()
                && !resolve_chord_notes(trimmed, root, scale).is_empty()
        }
        _ => false,
    }
}

/// Expands `base_notes` across `octaves` using the requested arpeggiator direction mode.
#[must_use]
pub fn build_arp_sequence(base_notes: &[f64], octaves: usize, mode_lower: &str) -> Vec<f64> {
    let oct_count = octaves.clamp(1, 4);
    let mut pool = Vec::with_capacity(base_notes.len() * oct_count);
    for oct in 0..oct_count {
        for &note in base_notes {
            pool.push(note + (oct as f64) * 12.0);
        }
    }
    match mode_lower {
        "down" => {
            pool.sort_by(|a, b| b.partial_cmp(a).unwrap_or(core::cmp::Ordering::Equal));
            pool
        }
        "updown" | "up_down" => {
            pool.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            let mut down = pool.clone();
            down.reverse();
            if down.len() > 2 {
                down.remove(0);
                down.pop();
            }
            pool.extend(down);
            pool
        }
        "random" | "as_played" => pool,
        "converge" => {
            pool.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            let mut sequence = Vec::with_capacity(pool.len());
            let mut left = 0;
            let mut right = pool.len().saturating_sub(1);
            while left <= right {
                sequence.push(pool[left]);
                if left != right {
                    sequence.push(pool[right]);
                }
                left += 1;
                right = right.saturating_sub(1);
            }
            sequence
        }
        "diverge" => {
            pool.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            let mut sequence = Vec::with_capacity(pool.len());
            if !pool.is_empty() {
                let mut left = (pool.len() - 1) / 2;
                let mut right = pool.len() / 2;
                loop {
                    sequence.push(pool[left]);
                    if left != right {
                        sequence.push(pool[right]);
                    }
                    if left == 0 && right + 1 >= pool.len() {
                        break;
                    }
                    left = left.saturating_sub(1);
                    if right + 1 < pool.len() {
                        right += 1;
                    }
                }
            }
            sequence
        }
        _ => {
            pool.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
            pool
        }
    }
}

fn build_arp_windows(
    notes_val: &RuntimeValue,
    (root, scale, mode_lower): (&str, &str, &str),
    octaves: usize,
    duration_beats: f64,
    current_time_scale: f64,
) -> (Vec<ArpChordWindow>, f64, bool) {
    let mut outer_cur = notes_val;
    let mut outer_is_cluster = false;
    let mut outer_vel_mult = 1.0_f64;
    while let RuntimeValue::ParamLocked { base, params } = outer_cur {
        if params.contains_key("chord_cluster") {
            outer_is_cluster = true;
        }
        if let Some(v) = params
            .get("velocity")
            .or_else(|| params.get("vel"))
            .or_else(|| params.get("vol"))
        {
            outer_vel_mult *= v.as_f64();
        }
        outer_cur = base.as_ref();
    }

    if !outer_is_cluster
        && let RuntimeValue::Array(arr) = outer_cur
        && arr.len() >= 2
        && arr
            .iter()
            .any(|it| is_arp_chord_step_element(it, root, scale))
    {
        let has_step_span = arr.iter().any(|it| {
            matches!(
                it,
                RuntimeValue::ParamLocked { params, .. } if params.contains_key(PARAM_STEP_SPAN)
            )
        });
        let default_chord_dur = if has_step_span {
            0.25 / current_time_scale
        } else {
            (duration_beats / (arr.len() as f64)).min(4.0 / current_time_scale)
        };
        let mut windows: Vec<ArpChordWindow> = Vec::with_capacity(arr.len());
        let mut cursor = 0.0_f64;
        for item in arr {
            let item_dur =
                runtime_step_length_spec(item).to_beats(default_chord_dur, current_time_scale);
            let mut raw = item;
            while let RuntimeValue::ParamLocked { base, .. } = raw {
                raw = base.as_ref();
            }
            if let RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) = raw {
                let trimmed = s.trim();
                if matches!(trimmed, "~" | "-") {
                    if let Some(last) = windows.last_mut() {
                        last.end_beat += item_dur;
                    }
                    cursor += item_dur;
                    continue;
                }
                if matches!(trimmed, "_" | "." | "rest") {
                    windows.push(ArpChordWindow {
                        start_beat: cursor,
                        end_beat: cursor + item_dur,
                        sequence: Vec::new(),
                        vel_mult: outer_vel_mult,
                    });
                    cursor += item_dur;
                    continue;
                }
            }
            let (mut notes, item_vel_mult) = extract_arp_voicing_notes(item, root, scale);
            if notes.is_empty() {
                notes.push(60.0);
            }
            windows.push(ArpChordWindow {
                start_beat: cursor,
                end_beat: cursor + item_dur,
                sequence: build_arp_sequence(&notes, octaves, mode_lower),
                vel_mult: outer_vel_mult * item_vel_mult,
            });
            cursor += item_dur;
        }
        return (windows, cursor.max(0.01), true);
    }

    let (mut base_notes, single_vel_mult) = extract_arp_voicing_notes(notes_val, root, scale);
    if base_notes.is_empty() {
        base_notes.push(60.0);
    }
    let sequence = build_arp_sequence(&base_notes, octaves, mode_lower);
    let win_dur = duration_beats.max(0.01);
    (
        alloc::vec![ArpChordWindow {
            start_beat: 0.0,
            end_beat: win_dur,
            sequence,
            vel_mult: single_vel_mult,
        }],
        win_dur,
        false,
    )
}

/// Evaluates high-precision arpeggiation with OP-XY groove features.
pub fn schedule_arpeggiation(
    target_id: &str,
    notes_val: &RuntimeValue,
    root: &str,
    scale: &str,
    mode_str: &str,
    params: ArpParams<'_>,
    sink: RenderSink<'_>,
) {
    let ArpParams {
        raw_step,
        octaves,
        gate,
        gates,
        vels,
        groove,
        humanize,
        swing,
        chance,
        ratchet_prob,
        duration_beats,
        base_velocity,
        loop_offset: current_loop_offset,
        time_scale: current_time_scale,
    } = params;
    let RenderSink {
        rng,
        events,
        max_duration,
    } = sink;

    let mode_lower = mode_str
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':')
        .to_ascii_lowercase();
    let (windows, prog_duration, is_multi_window) = build_arp_windows(
        notes_val,
        (root, scale, &mode_lower),
        octaves,
        duration_beats,
        current_time_scale,
    );
    if windows.is_empty() || (!is_multi_window && windows[0].sequence.is_empty()) {
        return;
    }

    // 4. Generate scheduled note events
    let step_dur = parse_musical_division(raw_step) / current_time_scale;
    let total_steps = (duration_beats / step_dur).floor() as usize;

    for step_idx in 0..total_steps {
        // Step probability / chance check
        if chance < 0.999 && rng.next_f64() > chance {
            continue;
        }

        let step_base = (step_idx as f64) * step_dur;
        let (sw_dt, gr_vel) = compute_groove_and_swing_at_offset(
            step_base,
            step_dur,
            current_time_scale,
            swing,
            groove,
        );
        let mut step_offset = step_base + sw_dt;
        if humanize > 0.0 {
            let jitter = (rng.next_f64() - 0.5) * 0.03 * humanize * step_dur;
            step_offset += jitter;
        }

        let event_time = if humanize > 0.0 {
            clamp_humanized_event_time(current_loop_offset + step_offset, current_loop_offset)
        } else {
            (current_loop_offset + step_offset).max(0.0)
        };
        if event_time >= current_loop_offset + duration_beats {
            break;
        }

        let (sequence, seq_step_idx, chord_vel_mult) = if is_multi_window {
            let wrapped = step_base.rem_euclid(prog_duration);
            let Some(win) = windows
                .iter()
                .find(|w| wrapped >= w.start_beat - 1e-6 && wrapped < w.end_beat - 1e-6)
                .or_else(|| windows.last())
            else {
                continue;
            };
            if win.sequence.is_empty() {
                continue;
            }
            let local_idx = ((wrapped - win.start_beat).max(0.0) / step_dur).round() as usize;
            (&win.sequence, local_idx, win.vel_mult)
        } else {
            (&windows[0].sequence, step_idx, windows[0].vel_mult)
        };

        let midi_note = if mode_lower == "random" {
            let idx = rng.gen_range(0, sequence.len());
            sequence[idx]
        } else {
            sequence[seq_step_idx % sequence.len()]
        };

        // Dynamic humanized velocity, groove contour & cycling velocity array
        let step_vel_mult = if let Some(v_arr) = vels.filter(|v| !v.is_empty()) {
            v_arr[step_idx % v_arr.len()] * (0.5 + 0.5 * gr_vel)
        } else {
            gr_vel
        };
        let mut vel = base_velocity * chord_vel_mult * step_vel_mult;
        if humanize > 0.0 {
            let vel_rand = (rng.next_f64() - 0.5) * 0.35 * humanize;
            vel = (vel + vel_rand).clamp(0.1, 1.0);
        }
        let is_accent = rng.next_f64() < (0.20 * humanize);
        if is_accent {
            vel = (vel * 1.25).min(1.0);
        }
        vel = clamp_note_velocity(vel);

        // Ratchet check (OP-XY style micro retrigger)
        let step_gate = gates
            .filter(|g| !g.is_empty())
            .map_or(gate, |g| g[step_idx % g.len()]);
        let is_ratchet = ratchet_prob > 0.0 && rng.next_f64() < ratchet_prob;
        let sub_hits = if is_ratchet { 2 } else { 1 };
        let sub_step = (step_dur * step_gate) / (sub_hits as f64);

        for hit in 0..sub_hits {
            let hit_time = event_time + (hit as f64) * sub_step;
            let mut params = HashMap::new();
            params.insert(PARAM_NOTE.to_string(), serde_json::json!(midi_note));
            params.insert(
                PARAM_DURATION_BEATS.to_string(),
                serde_json::json!(sub_step * DEFAULT_NOTE_GATE),
            );
            params.insert(
                PARAM_VELOCITY.to_string(),
                serde_json::json!(if hit == 0 { vel } else { vel * 0.75 }),
            );
            params.insert("accent".to_string(), serde_json::json!(is_accent));

            events.push(ScheduledEvent {
                time_in_beats: hit_time,
                target_id: target_id.to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params,
                source_spans: alloc::vec::Vec::new(),
            });
        }
    }

    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

/// Evaluates Euclidean rhythm scheduling for drum/synth nodes.
pub fn schedule_euclidean(
    target_id: &str,
    params: EuclidParams<'_>,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let EuclidParams {
        hits,
        steps,
        rotation,
        raw_step,
        groove,
        swing,
        note,
        velocity,
        duration_beats,
        loop_offset: current_loop_offset,
        time_scale: current_time_scale,
    } = params;
    let mut pattern = audio_engine::modules::euclidean::generate_euclidean(hits, steps);
    if pattern.is_empty() {
        return;
    }
    if rotation > 0 {
        let rot = rotation % pattern.len();
        pattern.rotate_left(rot);
    }

    let step_dur = parse_musical_division(raw_step) / current_time_scale;
    let total_steps = (duration_beats / step_dur).floor() as usize;

    for step_idx in 0..total_steps {
        if pattern[step_idx % pattern.len()] {
            let step_base = (step_idx as f64) * step_dur;
            let (sw, gr_vel) = compute_groove_and_swing_at_offset(
                step_base,
                step_dur,
                current_time_scale,
                swing,
                groove,
            );
            let event_time = current_loop_offset + step_base + sw;
            let hit_velocity = clamp_note_velocity(velocity * gr_vel);
            if event_time < current_loop_offset + duration_beats {
                let mut params = HashMap::new();
                params.insert(PARAM_NOTE.to_string(), serde_json::json!(note));
                params.insert(
                    PARAM_DURATION_BEATS.to_string(),
                    serde_json::json!(step_dur * 0.85),
                );
                params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(hit_velocity));

                events.push(ScheduledEvent {
                    time_in_beats: event_time,
                    target_id: target_id.to_string(),
                    event_type: EVENT_NOTE_ON.to_string(),
                    params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        }
    }

    *max_duration = max_duration.max(current_loop_offset + duration_beats);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evaluator::Rng;

    #[test]
    fn test_schedule_chords_and_arp_emit_events() {
        let mut rng = Rng::new(12345);
        let mut events = Vec::new();
        let mut max_dur = 0.0;
        let chords = alloc::vec![
            RuntimeValue::Str("Fm".to_string()),
            RuntimeValue::Str("Db".to_string())
        ];
        schedule_chords(
            "pad",
            &chords,
            "F3",
            "minor",
            ChordParams {
                raw_step: Some(2.0),
                gate: Some(0.85),
                gates: None,
                vels: None,
                groove: None,
                swing: None,
                humanize: 0.0,
                duration_beats: 4.0,
                velocity: 0.8,
                repeat_override: None,
                loop_offset: 0.0,
                time_scale: 1.0,
            },
            RenderSink {
                rng: &mut rng,
                events: &mut events,
                max_duration: &mut max_dur,
            },
        );
        assert_eq!(events.len(), 2);
        assert!((max_dur - 4.0).abs() < 1e-6);
    }

    #[test]
    fn test_schedule_chords_respects_rests_and_ties() {
        let mut rng = Rng::new(12345);
        let mut events = Vec::new();
        let mut max_dur = 0.0;
        let chords = alloc::vec![
            RuntimeValue::NodeRef("_".to_string()),
            RuntimeValue::Array(alloc::vec![
                RuntimeValue::NodeRef("F3".to_string()),
                RuntimeValue::NodeRef("Ab3".to_string()),
                RuntimeValue::NodeRef("C4".to_string()),
            ]),
            RuntimeValue::NodeRef("-".to_string()),
            RuntimeValue::NodeRef("_".to_string()),
        ];
        schedule_chords(
            "stab",
            &chords,
            "F",
            "phrygian",
            ChordParams {
                raw_step: Some(1.0),
                gate: Some(0.5),
                gates: None,
                vels: None,
                groove: None,
                swing: None,
                humanize: 0.0,
                duration_beats: 4.0,
                velocity: 0.8,
                repeat_override: Some(1),
                loop_offset: 0.0,
                time_scale: 1.0,
            },
            RenderSink {
                rng: &mut rng,
                events: &mut events,
                max_duration: &mut max_dur,
            },
        );
        assert_eq!(
            events.len(),
            1,
            "Expected only 1 chord event (rests skipped, tie extended), got {}",
            events.len()
        );
        assert!((events[0].time_in_beats - 1.0).abs() < 1e-6);
        let dur = events[0].params[PARAM_DURATION_BEATS]
            .as_f64()
            .unwrap_or(0.0);
        assert!(
            (dur - 1.5).abs() < 1e-6,
            "Expected tied duration 0.5 + 1.0 = 1.5 beats, got {dur}"
        );
    }

    #[test]
    fn test_schedule_euclidean_groove_and_swing_zero_override() {
        let mut swung_events = Vec::new();
        let mut max_dur = 0.0;
        schedule_euclidean(
            "perc",
            EuclidParams {
                hits: 4,
                steps: 4,
                rotation: 0,
                raw_step: 1.0 / 16.0,
                groove: Some("vintage_swing"),
                swing: None,
                note: 60.0,
                velocity: 0.8,
                duration_beats: 1.0,
                loop_offset: 0.0,
                time_scale: 1.0,
            },
            &mut swung_events,
            &mut max_dur,
        );
        assert_eq!(swung_events.len(), 4);
        let expected_vintage_swing_step1 = 0.25 + 0.16 * (2.0 / 3.0) * 0.25;
        assert!(
            (swung_events[1].time_in_beats - expected_vintage_swing_step1).abs() < 1e-9,
            "Expected #vintage_swing swing on schedule_euclidean when swing is None, got {}",
            swung_events[1].time_in_beats
        );

        let mut straight_events = Vec::new();
        let mut straight_max_dur = 0.0;
        schedule_euclidean(
            "perc",
            EuclidParams {
                hits: 4,
                steps: 4,
                rotation: 0,
                raw_step: 1.0 / 16.0,
                groove: Some("vintage_swing"),
                swing: Some(0.0),
                note: 60.0,
                velocity: 0.8,
                duration_beats: 1.0,
                loop_offset: 0.0,
                time_scale: 1.0,
            },
            &mut straight_events,
            &mut straight_max_dur,
        );
        assert_eq!(straight_events.len(), 4);
        assert!(
            (straight_events[1].time_in_beats - 0.25).abs() < 1e-9,
            "Explicit swing: Some(0.0) must override #vintage_swing swing to 0.25, got {}",
            straight_events[1].time_in_beats
        );

        let eval_global = crate::compile(
            "bpm: 120\ngroove: #vintage_swing\nswing: 0.0\nperc = Drum(#perc)\n#a 1beat {\n    perc [x(4, 4)]\n}\n",
        );
        let global_graph = eval_global.graph.expect("compiled global euclid graph");
        let global_evs: Vec<_> = global_graph
            .events
            .iter()
            .filter(|e| e.target_id == "perc" && e.event_type == EVENT_NOTE_ON)
            .collect();
        assert_eq!(global_evs.len(), 4);
        assert!((global_evs[1].time_in_beats - 0.25).abs() < 1e-9);

        let eval_local = crate::compile(
            "bpm: 120\ngroove: #vintage_swing\nperc = Drum(#perc)\n#a 1beat {\n    perc [x(4, 4)].swing(0.0)\n}\n",
        );
        let local_graph = eval_local.graph.expect("compiled local euclid graph");
        let local_evs: Vec<_> = local_graph
            .events
            .iter()
            .filter(|e| e.target_id == "perc" && e.event_type == EVENT_NOTE_ON)
            .collect();
        assert_eq!(local_evs.len(), 4);
        assert!((local_evs[1].time_in_beats - 0.25).abs() < 1e-9);
    }
}
