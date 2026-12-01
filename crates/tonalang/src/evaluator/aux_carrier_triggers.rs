//! Bus send/event normalization and song-level idle auxiliary carrier/modulator trigger injection.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};

use super::{
    EVENT_NOTE_ON, EVENT_PLAY_CHORD, Evaluator, MODULE_POLY_SYNTH, MODULE_SAMPLER,
    PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY, ScheduledEvent, routing_graph,
};
use crate::{
    theory::{parse_note, resolve_chord_notes},
    types::constants::{EVENT_NOTE_GLIDE, MODULE_AUDIO_CLIP, MODULE_GRANULAR},
};

const MIN_AUX_CHORD_MIDI: f64 = 48.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
const MIDDLE_C_MIDI: f64 = 60.0;
const FALLBACK_TONIC_MIDI: f64 = 55.0;
const MIN_CLAMP_TONIC_MIDI: f64 = 36.0;
const MAX_CLAMP_TONIC_MIDI: f64 = 67.0;
const MINOR_THIRD_ST: f64 = 3.0;
const PERFECT_FIFTH_ST: f64 = 7.0;
const DEFAULT_AUX_VELOCITY: f64 = 0.88;
const DEFAULT_EVENT_DUR_BEATS: f64 = 1.0;
const MIN_TILE_DUR_BEATS: f64 = 0.01;
const MIN_SAMPLE_LOOP_BEATS: f64 = 0.25;
const TIME_EPS: f64 = 1.0e-6;
const FULL_RETURN_MIX: f64 = 1.0;

#[must_use]
#[inline]
fn lift_midi_note_to_min_c3(midi: f64) -> f64 {
    if !midi.is_finite() || midi >= MIN_AUX_CHORD_MIDI {
        return midi;
    }
    let octaves = libm::ceil((MIN_AUX_CHORD_MIDI - midi) / SEMITONES_PER_OCTAVE);
    let lifted = midi + octaves * SEMITONES_PER_OCTAVE;
    if lifted < MIN_AUX_CHORD_MIDI {
        lifted + SEMITONES_PER_OCTAVE
    } else {
        lifted
    }
}

impl Evaluator {
    /// Routes `_send_` connections into the entry stage of the target Return Bus or FX chain
    /// and defaults Return Bus / pure-send FX chain stages to `mix: 1.0` (`ML.1`, `R51-F02`).
    pub(crate) fn normalize_return_buses_and_sends(&mut self) {
        let bus_roots: HashSet<String> = self
            .nodes
            .iter()
            .filter(|(_, cfg)| cfg.params.contains_key("bus_members"))
            .map(|(id, _)| id.clone())
            .collect();
        let current_conns = self.connections.clone();
        let mut send_entry_updates: Vec<(usize, String)> = Vec::new();
        for (idx, conn) in current_conns.iter().enumerate() {
            if !conn.is_modulation && conn.source_id.contains("_send_") {
                let root = routing_graph::find_root_generator(
                    &conn.target_id,
                    &self.nodes,
                    &current_conns,
                );
                if bus_roots.contains(&root) {
                    send_entry_updates.push((idx, root));
                } else if root == conn.target_id {
                    let entry = self.resolve_audio_chain_entry(&conn.target_id, &conn.source_id);
                    if entry != conn.target_id && self.nodes.contains_key(&entry) {
                        send_entry_updates.push((idx, entry));
                    }
                }
            }
        }
        for (idx, new_tgt) in send_entry_updates {
            if let Some(conn) = self.connections.get_mut(idx) {
                conn.target_id = new_tgt;
            }
        }

        let mut return_roots: Vec<(String, bool)> = self
            .nodes
            .iter()
            .filter_map(|(id, cfg)| {
                let members = cfg.params.get("bus_members")?.as_array()?;
                members.is_empty().then(|| (id.clone(), false))
            })
            .collect();
        for (id, cfg) in &self.nodes {
            if cfg.params.contains_key("bus_members")
                || routing_graph::is_generator_module(&cfg.module_type)
            {
                continue;
            }
            let has_send_in = self
                .connections
                .iter()
                .any(|c| !c.is_modulation && c.target_id == *id && c.source_id.contains("_send_"));
            let has_direct_in = self.connections.iter().any(|c| {
                !c.is_modulation
                    && c.target_param.is_none()
                    && c.target_id == *id
                    && !c.source_id.contains("_send_")
            });
            if has_send_in && !has_direct_in && !return_roots.iter().any(|(r, _)| r == id) {
                return_roots.push((id.clone(), true));
            }
        }
        for (root_id, include_head) in return_roots {
            if include_head
                && self.node_declares_param(&root_id, "mix")
                && let Some(head_cfg) = self.nodes.get_mut(&root_id)
            {
                head_cfg
                    .params
                    .entry("mix".to_string())
                    .or_insert_with(|| serde_json::Value::from(FULL_RETURN_MIX));
            }
            let mut cur = root_id;
            let mut visited = HashSet::new();
            while visited.insert(cur.clone()) {
                let next_opt = self
                    .connections
                    .iter()
                    .find(|c| {
                        c.source_id == cur
                            && !c.is_modulation
                            && c.target_param.is_none()
                            && !crate::types::constants::is_terminal_node(&c.target_id)
                    })
                    .map(|c| c.target_id.clone());
                let Some(next_id) = next_opt else {
                    break;
                };
                if let Some(node_cfg) = self.nodes.get_mut(&next_id) {
                    node_cfg
                        .params
                        .entry("mix".to_string())
                        .or_insert_with(|| serde_json::Value::from(FULL_RETURN_MIX));
                }
                cur = next_id;
            }
        }
    }

    pub(crate) fn expand_bus_member_events(&mut self) {
        let bus_map: HashMap<String, Vec<String>> = self
            .nodes
            .iter()
            .filter_map(|(id, cfg)| {
                let members = cfg.params.get("bus_members")?.as_array()?;
                let list: Vec<String> = members
                    .iter()
                    .filter_map(|v| v.as_str().map(ToString::to_string))
                    .collect();
                (!list.is_empty()).then_some((id.clone(), list))
            })
            .collect();

        if bus_map.is_empty() {
            return;
        }

        let prev_events = core::mem::take(&mut self.events);
        let mut expanded = Vec::with_capacity(prev_events.len());
        for evt in prev_events {
            if (evt.event_type == EVENT_NOTE_ON || evt.event_type == EVENT_NOTE_GLIDE)
                && let Some(members) = bus_map.get(&evt.target_id)
            {
                for member_id in members {
                    let mut cloned_evt = evt.clone();
                    cloned_evt.target_id.clone_from(member_id);
                    if evt.event_type == EVENT_NOTE_ON && self.is_drum_target(member_id) {
                        let midi = self.resolve_target_default_midi(member_id);
                        cloned_evt
                            .params
                            .insert(PARAM_NOTE.to_string(), serde_json::Value::from(midi));
                    }
                    expanded.push(cloned_evt);
                }
            } else {
                expanded.push(evt);
            }
        }
        self.events = expanded;
    }

    /// Schedules playback triggers for idle auxiliary `carrier` / `modulator` generators
    /// (such as `.vocoder(carrier: resample(...))` or `.vocoder(carrier: Saw())`) across the
    /// active playback windows of their downstream host track.
    pub(crate) fn inject_song_idle_aux_carrier_triggers(&mut self) {
        let mut pairs: Vec<(String, String)> = Vec::new();
        for conn in &self.connections {
            if !conn.is_modulation
                && matches!(conn.target_param.as_deref(), Some("carrier" | "modulator"))
            {
                let aux_root = routing_graph::find_root_generator(
                    &conn.source_id,
                    &self.nodes,
                    &self.connections,
                );
                let host_root = routing_graph::find_root_generator(
                    &conn.target_id,
                    &self.nodes,
                    &self.connections,
                );
                let pair = (aux_root, host_root);
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
        }
        if pairs.is_empty() {
            return;
        }

        let chord_notes = self.default_song_aux_carrier_chord_notes();
        for (aux_root, host_root) in pairs {
            let has_triggers = self.events.iter().any(|e| {
                e.target_id == aux_root
                    && matches!(e.event_type.as_str(), EVENT_NOTE_ON | EVENT_PLAY_CHORD)
            });
            if has_triggers {
                continue;
            }
            let Some((canon_aux, sample_loop_beats)) = self.nodes.get(&aux_root).and_then(|n| {
                routing_graph::is_generator_module(&n.module_type).then(|| {
                    let canon =
                        crate::audio_engine_bridge::resolve_canonical_module(&n.module_type);
                    let loop_beats = n
                        .params
                        .get("sample_duration_beats")
                        .and_then(serde_json::Value::as_f64)
                        .filter(|&b| b >= MIN_SAMPLE_LOOP_BEATS);
                    (canon, loop_beats)
                })
            }) else {
                continue;
            };

            let windows = self.collect_host_playback_windows(&host_root);
            for (win_start, win_end) in windows {
                self.emit_aux_carrier_window_events(
                    &aux_root,
                    &canon_aux,
                    sample_loop_beats,
                    (win_start, win_end),
                    &chord_notes,
                );
            }
        }
    }

    #[must_use]
    fn default_song_aux_carrier_chord_notes(&self) -> Vec<f64> {
        let tonic_sym = if self.scale.to_ascii_lowercase().contains("min") {
            "i"
        } else {
            "I"
        };
        let mut chord_notes = resolve_chord_notes(tonic_sym, &self.root, &self.scale);
        if chord_notes.is_empty() {
            let base = parse_note(&self.root)
                .map_or(FALLBACK_TONIC_MIDI, |n| n.midi)
                .clamp(MIN_CLAMP_TONIC_MIDI, MAX_CLAMP_TONIC_MIDI);
            chord_notes = alloc::vec![base, base + MINOR_THIRD_ST, base + PERFECT_FIFTH_ST];
        }
        for m in &mut chord_notes {
            *m = lift_midi_note_to_min_c3(*m);
        }
        chord_notes
    }

    #[must_use]
    fn collect_host_playback_windows(&self, host_root: &str) -> Vec<(f64, f64)> {
        let mut targets = alloc::vec![host_root.to_string()];
        if let Some(members) = self
            .nodes
            .get(host_root)
            .and_then(|cfg| cfg.params.get("bus_members"))
            .and_then(serde_json::Value::as_array)
        {
            for m in members {
                if let Some(s) = m.as_str()
                    && !targets.iter().any(|t| t == s)
                {
                    targets.push(s.to_string());
                }
            }
        }

        let mut spans: Vec<(f64, f64)> = self
            .events
            .iter()
            .filter(|e| {
                targets.contains(&e.target_id)
                    && matches!(
                        e.event_type.as_str(),
                        EVENT_NOTE_ON | EVENT_PLAY_CHORD | EVENT_NOTE_GLIDE
                    )
            })
            .map(|e| {
                let dur = e
                    .params
                    .get(PARAM_DURATION_BEATS)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(DEFAULT_EVENT_DUR_BEATS)
                    .max(MIN_TILE_DUR_BEATS);
                (e.time_in_beats, e.time_in_beats + dur)
            })
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));

        let merge_gap = self.beats_per_bar.max(DEFAULT_EVENT_DUR_BEATS);
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for (start, end) in spans {
            if let Some(last) = merged.last_mut()
                && start <= last.1 + merge_gap + TIME_EPS
            {
                if end > last.1 {
                    last.1 = end;
                }
            } else {
                merged.push((start, end));
            }
        }
        merged
    }

    fn emit_aux_carrier_window_events(
        &mut self,
        aux_root: &str,
        canon_aux: &str,
        sample_loop_beats: Option<f64>,
        (win_start, win_end): (f64, f64),
        chord_notes: &[f64],
    ) {
        let total_dur = (win_end - win_start).max(MIN_TILE_DUR_BEATS);
        let is_unpitched_sample = matches!(
            canon_aux,
            MODULE_SAMPLER | MODULE_GRANULAR | MODULE_AUDIO_CLIP
        );
        if is_unpitched_sample {
            let step_beats = sample_loop_beats
                .unwrap_or(total_dur)
                .max(MIN_TILE_DUR_BEATS);
            let tile_count = libm::ceil((total_dur - TIME_EPS).max(MIN_TILE_DUR_BEATS) / step_beats)
                .max(DEFAULT_EVENT_DUR_BEATS) as usize;
            for tile_idx in 0..tile_count {
                let cursor = win_start + (tile_idx as f64) * step_beats;
                let seg_dur = (win_end - cursor).min(step_beats).max(MIN_TILE_DUR_BEATS);
                let params = HashMap::from([
                    (
                        PARAM_NOTE.to_string(),
                        serde_json::Value::from(MIDDLE_C_MIDI),
                    ),
                    (
                        PARAM_DURATION_BEATS.to_string(),
                        serde_json::Value::from(seg_dur),
                    ),
                    (
                        PARAM_VELOCITY.to_string(),
                        serde_json::Value::from(DEFAULT_AUX_VELOCITY),
                    ),
                ]);
                self.events.push(ScheduledEvent {
                    time_in_beats: cursor,
                    target_id: aux_root.to_string(),
                    event_type: EVENT_NOTE_ON.to_string(),
                    params,
                    source_spans: Vec::new(),
                });
            }
            return;
        }

        let mut params = HashMap::from([
            (
                PARAM_DURATION_BEATS.to_string(),
                serde_json::Value::from(total_dur),
            ),
            (
                PARAM_VELOCITY.to_string(),
                serde_json::Value::from(DEFAULT_AUX_VELOCITY),
            ),
        ]);
        if canon_aux == MODULE_POLY_SYNTH {
            let notes_json: Vec<serde_json::Value> = chord_notes
                .iter()
                .copied()
                .map(serde_json::Value::from)
                .collect();
            params.insert("notes".to_string(), serde_json::Value::Array(notes_json));
            self.events.push(ScheduledEvent {
                time_in_beats: win_start,
                target_id: aux_root.to_string(),
                event_type: EVENT_PLAY_CHORD.to_string(),
                params,
                source_spans: Vec::new(),
            });
        } else {
            let note = chord_notes.first().copied().unwrap_or(MIDDLE_C_MIDI);
            params.insert(PARAM_NOTE.to_string(), serde_json::Value::from(note));
            self.events.push(ScheduledEvent {
                time_in_beats: win_start,
                target_id: aux_root.to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params,
                source_spans: Vec::new(),
            });
        }
    }

    pub(crate) fn clone_downstream_chain_stages(
        &mut self,
        dst_name: &str,
        root_id: &str,
        tail_id: &str,
        is_fx_only_chain: bool,
        cloned_voice_gain: Option<&serde_json::Value>,
        stem_fn: fn(&str, &str) -> String,
    ) -> (String, Vec<String>, HashMap<String, String>) {
        let mut prev_dst = dst_name.to_string();
        let mut cloned_stages = alloc::vec![dst_name.to_string()];
        let mut cur_src = root_id.to_string();
        let mut old_to_new = HashMap::from([(root_id.to_string(), dst_name.to_string())]);
        let auto_f_src = alloc::format!("{root_id}{}", super::AUTO_FILTER_SUFFIX);
        let tail_id = if root_id == tail_id && self.nodes.contains_key(&auto_f_src) {
            auto_f_src.as_str()
        } else {
            tail_id
        };
        if root_id == tail_id {
            return (prev_dst, cloned_stages, old_to_new);
        }
        let mut visited = HashSet::new();
        visited.insert(cur_src.clone());
        let voice_gain_tag = crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG;
        while let Some(next_src) = self
            .connections
            .iter()
            .find(|c| {
                c.source_id == cur_src
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && !crate::types::constants::is_terminal_node(&c.target_id)
            })
            .map(|c| c.target_id.clone())
        {
            if !visited.insert(next_src.clone()) {
                break;
            }
            let Some(mut fx_node) = self.nodes.get(&next_src).cloned() else {
                break;
            };
            let is_voice_gain = next_src.contains(voice_gain_tag);
            if is_voice_gain && let Some(g_val) = cloned_voice_gain {
                fx_node.params.insert(
                    crate::types::constants::PARAM_GAIN.to_string(),
                    g_val.clone(),
                );
            }
            let fx_dst_id = if next_src == auto_f_src {
                alloc::format!("{dst_name}{}", super::AUTO_FILTER_SUFFIX)
            } else if is_voice_gain {
                let id = alloc::format!("{dst_name}{voice_gain_tag}{}", self.inline_counter);
                self.inline_counter += 1;
                id
            } else {
                let stem = if next_src == tail_id && is_fx_only_chain {
                    fx_node.module_type.to_ascii_lowercase()
                } else {
                    stem_fn(&next_src, root_id)
                };
                let prefix_id = if is_fx_only_chain {
                    prev_dst.as_str()
                } else {
                    dst_name
                };
                let id = alloc::format!("{prefix_id}_{stem}_{}", self.inline_counter);
                self.inline_counter += 1;
                id
            };
            self.nodes.insert(
                fx_dst_id.clone(),
                crate::types::AudioNodeConfig {
                    id: fx_dst_id.clone(),
                    module_type: fx_node.module_type,
                    params: fx_node.params,
                },
            );
            self.connect_audio_nodes(&prev_dst, &fx_dst_id);
            old_to_new.insert(next_src.clone(), fx_dst_id.clone());
            cloned_stages.push(fx_dst_id.clone());
            prev_dst = fx_dst_id;
            if next_src == tail_id {
                break;
            }
            cur_src = next_src;
        }
        (prev_dst, cloned_stages, old_to_new)
    }

    #[must_use]
    pub(crate) fn collect_fx_chain_stage_ids(&self, tail_id: &str) -> Vec<String> {
        const MAX_INLINE_CHAIN_HOPS: usize = 32;
        let entry = self.resolve_audio_chain_entry(tail_id, "");
        if entry == tail_id {
            return alloc::vec![tail_id.to_string()];
        }
        let mut rev_stages = alloc::vec![tail_id.to_string()];
        let mut cur = tail_id;
        for _ in 0..MAX_INLINE_CHAIN_HOPS {
            if cur == entry {
                break;
            }
            let Some(prev) = self
                .connections
                .iter()
                .find(|c| {
                    c.target_id == cur
                        && !c.is_modulation
                        && c.target_param.is_none()
                        && c.source_port.is_none()
                        && !c.source_id.contains("_send_")
                        && !c.source_id.ends_with("_strip")
                })
                .map(|c| c.source_id.as_str())
            else {
                break;
            };
            rev_stages.push(prev.to_string());
            cur = prev;
        }
        rev_stages.reverse();
        rev_stages
    }

    #[must_use]
    pub(crate) fn fx_stage_accepts_bare_override(
        &self,
        stage_id: &str,
        param: &str,
        env: &super::Environment,
    ) -> bool {
        if Self::removed_dotted_or_leaf_param_replacement(param).is_some() {
            return false;
        }
        let Some(node) = self.nodes.get(stage_id) else {
            return false;
        };
        let norm_lower = param.trim().to_ascii_lowercase();
        let norm_p = match norm_lower.as_str() {
            "drv" => crate::evaluator::constants::PARAM_DRIVE,
            "res" => crate::types::constants::PARAM_RESONANCE,
            "lpf" | "hpf" => crate::types::constants::PARAM_CUTOFF,
            other => other,
        };
        if self.node_declares_param(stage_id, param) || self.node_declares_param(stage_id, norm_p) {
            return true;
        }
        if matches!(
            norm_p,
            "gain"
                | "gain_db"
                | "volume_db"
                | "pan"
                | "mix"
                | "mute"
                | "muted"
                | "solo"
                | "soloed"
                | "bypass"
                | "arm"
                | "armed"
                | "color"
                | "bus_members"
                | "send_level"
        ) {
            return false;
        }
        let canon = Self::resolve_canonical_module_in_env(&node.module_type, env);
        Self::is_valid_param_in_env(&node.module_type, param, env)
            || Self::is_valid_param(&canon, param)
    }

    #[must_use]
    pub(crate) fn select_fx_chain_bare_override_stage<'a>(
        &self,
        stages: &'a [String],
        param: &str,
        env: &super::Environment,
    ) -> Option<&'a String> {
        if Self::removed_dotted_or_leaf_param_replacement(param).is_some() {
            return None;
        }
        let norm_lower = param.trim().to_ascii_lowercase();
        let norm_p = match norm_lower.as_str() {
            "drv" => crate::evaluator::constants::PARAM_DRIVE,
            "res" => crate::types::constants::PARAM_RESONANCE,
            "cut" | "lpf" | "hpf" => crate::types::constants::PARAM_CUTOFF,
            other => other,
        };
        if let Some(tier1) = stages.iter().rev().find(|sid| {
            let declares =
                self.node_declares_param(sid, param) || self.node_declares_param(sid, norm_p);
            declares
                && self.nodes.get(*sid).is_some_and(|node| {
                    let canon = Self::resolve_canonical_module_in_env(&node.module_type, env);
                    let resolved_p =
                        crate::audio_engine_bridge::resolve_parameter_name(&canon, norm_p);
                    node.params.keys().any(|pk| {
                        pk.eq_ignore_ascii_case(param)
                            || pk.eq_ignore_ascii_case(norm_p)
                            || pk.eq_ignore_ascii_case(&resolved_p)
                    })
                })
        }) {
            return Some(tier1);
        }
        if let Some(tier2) = stages.iter().rev().find(|sid| {
            self.node_declares_param(sid, param) || self.node_declares_param(sid, norm_p)
        }) {
            return Some(tier2);
        }
        stages
            .iter()
            .rev()
            .find(|sid| self.fx_stage_accepts_bare_override(sid, param, env))
    }

    pub(crate) fn route_fx_chain_override_maps(
        &mut self,
        cloned_stages: &[String],
        is_fx_only_chain: bool,
        cfg: &HashMap<String, super::Expression>,
        env: &super::Environment,
    ) -> Vec<(String, HashMap<String, super::Expression>)> {
        let Some(first_stage) = cloned_stages.first() else {
            return Vec::new();
        };
        if !is_fx_only_chain || cloned_stages.len() <= 1 {
            if is_fx_only_chain {
                if cfg
                    .keys()
                    .any(|k| matches!(k.trim().to_ascii_lowercase().as_str(), "drv" | "drive"))
                    && !self
                        .node_declares_param(first_stage, crate::evaluator::constants::PARAM_DRIVE)
                {
                    self.promote_lowpass_node_to_ladder(first_stage);
                }
                let norm_cfg = self.normalize_single_fx_stage_override_map(first_stage, cfg);
                return alloc::vec![(first_stage.clone(), norm_cfg)];
            }
            return alloc::vec![(first_stage.clone(), cfg.clone())];
        }
        let tail_stage = cloned_stages.last().unwrap_or(first_stage).clone();
        let mut per_stage: Vec<(String, HashMap<String, super::Expression>)> = cloned_stages
            .iter()
            .map(|s| (s.clone(), HashMap::new()))
            .collect();
        for (k, v) in cfg {
            let (target_stage, effective_key) = if let Some((stage_sel, leaf)) = k.rsplit_once('.')
            {
                let norm_leaf = match leaf.trim().to_ascii_lowercase().as_str() {
                    "drv" => Some(crate::evaluator::constants::PARAM_DRIVE),
                    "res" => Some(crate::types::constants::PARAM_RESONANCE),
                    _ => None,
                };
                let key_out =
                    norm_leaf.map_or_else(|| k.clone(), |nl| alloc::format!("{stage_sel}.{nl}"));
                (tail_stage.clone(), key_out)
            } else {
                let matched = self
                    .select_fx_chain_bare_override_stage(cloned_stages, k, env)
                    .cloned()
                    .unwrap_or_else(|| tail_stage.clone());
                let norm_bare = match k.trim().to_ascii_lowercase().as_str() {
                    "drv" => Some(crate::evaluator::constants::PARAM_DRIVE),
                    "res" => Some(crate::types::constants::PARAM_RESONANCE),
                    "lpf" | "hpf" => Some(crate::types::constants::PARAM_CUTOFF),
                    _ => None,
                };
                if norm_bare == Some(crate::evaluator::constants::PARAM_DRIVE)
                    && !self.node_declares_param(&matched, crate::evaluator::constants::PARAM_DRIVE)
                {
                    self.promote_lowpass_node_to_ladder(&matched);
                }
                let key_out = match norm_bare {
                    Some(nb) if self.node_declares_param(&matched, nb) => nb.to_string(),
                    _ => k.clone(),
                };
                (matched, key_out)
            };
            if let Some((_, map)) = per_stage.iter_mut().find(|(s, _)| *s == target_stage) {
                map.insert(effective_key, v.clone());
            }
        }
        per_stage.retain(|(_, map)| !map.is_empty());
        per_stage
    }

    #[must_use]
    pub(crate) fn find_owned_inline_tail(
        &self,
        start_id: &str,
        env: &super::Environment,
    ) -> String {
        let start_root =
            routing_graph::find_root_generator(start_id, &self.nodes, &self.connections);
        let mut other_entries = HashSet::new();
        for bound_val in env.values().values() {
            if let super::RuntimeValue::NodeRef(bound_id) = bound_val {
                let bound_root =
                    routing_graph::find_root_generator(bound_id, &self.nodes, &self.connections);
                if bound_root == start_root || bound_id == start_id {
                    continue;
                }
                other_entries.insert(bound_id.clone());
                let entry = self.resolve_audio_chain_entry(bound_id, "");
                if entry != start_id && entry != start_root {
                    other_entries.insert(entry);
                }
            }
        }
        let mut current = start_id.to_string();
        let mut visited = HashSet::new();
        while visited.insert(current.clone()) {
            let next_opt = self
                .connections
                .iter()
                .find(|c| {
                    c.source_id == current
                        && !c.is_modulation
                        && c.target_param.is_none()
                        && !crate::types::constants::is_terminal_node(&c.target_id)
                        && !c.target_id.contains("_send_")
                        && !other_entries.contains(&c.target_id)
                        && is_inline_owned_stage_id(&start_root, &current, &c.target_id)
                        && !self.nodes.get(&c.target_id).is_some_and(|n| {
                            routing_graph::is_non_audio_sink_module(&n.module_type)
                                || routing_graph::is_generator_module(&n.module_type)
                                || n.params.contains_key("bus_members")
                                || Self::is_anonymous_module_node_id(&c.target_id, &n.module_type)
                        })
                        && self
                            .connections
                            .iter()
                            .filter(|inc| {
                                inc.target_id == c.target_id
                                    && !inc.is_modulation
                                    && inc.target_param.is_none()
                                    && !inc.source_id.contains("_send_")
                                    && !inc.source_id.ends_with("_strip")
                            })
                            .nth(1)
                            .is_none()
                })
                .map(|c| c.target_id.clone());
            if let Some(next_id) = next_opt {
                current = next_id;
            } else {
                break;
            }
        }
        current
    }

    fn route_companion_filter_env_automations(&mut self) {
        let mut mapper_roots: Vec<String> = Vec::new();
        let mut fenv_roots: Vec<String> = Vec::new();
        for evt in &self.events {
            if evt.event_type != crate::types::constants::EVENT_AUTOMATE {
                continue;
            }
            let Some(root_cfg) = self.nodes.get(&evt.target_id) else {
                continue;
            };
            let canon = crate::audio_engine_bridge::resolve_canonical_module(&root_cfg.module_type);
            if !Self::uses_companion_filter_env(&canon) {
                continue;
            }
            let Some(p_str) = evt
                .params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
            else {
                continue;
            };
            if matches!(p_str, "filter_env_amount" | "filter_env" | "env_mod")
                && !mapper_roots.contains(&evt.target_id)
            {
                mapper_roots.push(evt.target_id.clone());
            } else if matches!(
                p_str,
                "filter_attack" | "filter_decay" | "filter_sustain" | "filter_release"
            ) && !fenv_roots.contains(&evt.target_id)
            {
                fenv_roots.push(evt.target_id.clone());
            }
        }
        for r in &fenv_roots {
            let fenv_id = alloc::format!(
                "{r}{}",
                crate::evaluator::statements::preset_overrides::AUTO_FILTER_ENV_SUFFIX
            );
            if !self.nodes.contains_key(&fenv_id) {
                let af_id = alloc::format!("{r}{}", super::AUTO_FILTER_SUFFIX);
                if self.nodes.contains_key(&af_id) {
                    let _id = self.upsert_companion_fenv_node(r);
                }
            }
        }
        let mut mapper_map: HashMap<String, String> = HashMap::new();
        for r in &mapper_roots {
            let map_id = self.ensure_companion_filter_env_mapper(r);
            mapper_map.insert(r.clone(), map_id);
        }
        self.retarget_companion_filter_env_events(&mapper_map);
    }

    fn retarget_companion_filter_env_events(&mut self, mapper_map: &HashMap<String, String>) {
        for evt in &mut self.events {
            if evt.event_type != crate::types::constants::EVENT_AUTOMATE {
                continue;
            }
            let Some(p_str) = evt
                .params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
            else {
                continue;
            };
            if let Some(map_id) = mapper_map.get(&evt.target_id)
                && matches!(
                    p_str.as_str(),
                    "filter_env_amount" | "filter_env" | "env_mod"
                )
            {
                evt.target_id.clone_from(map_id);
                evt.params
                    .insert("parameter".to_string(), serde_json::Value::from("scale"));
                for k in ["from", "to"] {
                    if let Some(v) = evt.params.get(k).and_then(serde_json::Value::as_f64) {
                        let scaled = Self::scale_companion_fenv_mod_amount(v);
                        evt.params
                            .insert(k.to_string(), serde_json::Value::from(scaled));
                    }
                }
                continue;
            }
            let mapped_env_p = match p_str.as_str() {
                "filter_attack" => Some("attack"),
                "filter_decay" => Some("decay"),
                "filter_sustain" => Some("sustain"),
                "filter_release" => Some("release"),
                _ => None,
            };
            if let Some(env_p) = mapped_env_p {
                let fenv_id = alloc::format!(
                    "{}{}",
                    evt.target_id,
                    crate::evaluator::statements::preset_overrides::AUTO_FILTER_ENV_SUFFIX
                );
                if self.nodes.contains_key(&fenv_id) {
                    evt.target_id = fenv_id;
                    evt.params
                        .insert("parameter".to_string(), serde_json::Value::from(env_p));
                    if let Some(v) = evt.params.remove(&p_str) {
                        evt.params.insert(env_p.to_string(), v);
                    }
                }
            }
        }
    }

    /// Mirrors scheduled note events (`EVENT_NOTE_ON` / `EVENT_PLAY_CHORD`) from modulated
    /// target tracks onto upstream `MODULE_ENVELOPE` (`Adsr(...)`) modulators via a dedicated
    /// audio-rate `{env_id}_gate` step signal so `EnvelopeNode` holds its gate across multi-block
    /// note durations (`R51-F03`, `R53-F02`).
    pub(crate) fn mirror_envelope_modulator_triggers(&mut self) {
        self.route_companion_filter_env_automations();
        let env_ids: Vec<String> = self
            .nodes
            .iter()
            .filter_map(|(id, cfg)| {
                let canon = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
                (canon == audio_engine::modules::names::MODULE_ENVELOPE).then(|| id.clone())
            })
            .collect();
        if env_ids.is_empty() {
            return;
        }
        let mut gate_events: Vec<ScheduledEvent> = Vec::new();
        for env_id in env_ids {
            let has_explicit_gate = self.events.iter().any(|e| {
                e.target_id == env_id && e.event_type != crate::types::constants::EVENT_AUTOMATE
            }) || self.connections.iter().any(|c| {
                c.target_id == env_id
                    && !c.is_modulation
                    && matches!(c.target_param.as_deref(), None | Some("gate"))
            });
            if has_explicit_gate {
                continue;
            }
            let host_targets = self.collect_envelope_host_generators(&env_id);
            if !host_targets.is_empty() {
                self.attach_envelope_modulator_gate_windows(
                    &env_id,
                    &host_targets,
                    &mut gate_events,
                );
            }
        }
        self.events.extend(gate_events);
    }

    fn attach_envelope_modulator_gate_windows(
        &mut self,
        env_id: &str,
        host_targets: &HashSet<String>,
        gate_events: &mut Vec<ScheduledEvent>,
    ) {
        const EVENT_TIME_QUANT_US: f64 = 1_000_000.0;
        const GATE_LOW: f64 = 0.0;
        const GATE_HIGH: f64 = 1.0;
        const RETRIG_FRAC: f64 = 0.05;
        const MAX_RETRIG_BEATS: f64 = 0.004;
        const MIN_GATE_BEATS: f64 = 1.0e-4;
        const TIME_EPS: f64 = 1.0e-6;
        const LFO_SQUARE_SHAPE: f64 = 2.0;

        let mut seen: HashSet<(i64, i64)> = HashSet::new();
        let mut windows: Vec<(f64, f64)> = Vec::new();
        for evt in &self.events {
            if !host_targets.contains(&evt.target_id)
                || !matches!(
                    evt.event_type.as_str(),
                    EVENT_NOTE_ON | EVENT_PLAY_CHORD | "chords"
                )
            {
                continue;
            }
            let dur = evt
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(DEFAULT_EVENT_DUR_BEATS);
            let dedup_key = (
                (evt.time_in_beats * EVENT_TIME_QUANT_US).round() as i64,
                (dur * EVENT_TIME_QUANT_US).round() as i64,
            );
            if dur > GATE_LOW && seen.insert(dedup_key) {
                windows.push((evt.time_in_beats, dur));
            }
        }
        if windows.is_empty() {
            return;
        }
        windows.sort_by(|a, b| a.0.total_cmp(&b.0));
        let gate_id = alloc::format!("{env_id}_gate");
        self.nodes.insert(
            gate_id.clone(),
            crate::types::AudioNodeConfig {
                id: gate_id.clone(),
                module_type: audio_engine::modules::names::MODULE_LFO.to_string(),
                params: HashMap::from([
                    ("rate".to_string(), serde_json::Value::from(GATE_LOW)),
                    (
                        "shape".to_string(),
                        serde_json::Value::from(LFO_SQUARE_SHAPE),
                    ),
                    ("depth".to_string(), serde_json::Value::from(GATE_LOW)),
                ]),
            },
        );
        self.explicitly_routed_sources.insert(gate_id.clone());
        self.connections.push(crate::types::AudioConnection {
            source_id: gate_id.clone(),
            source_port: None,
            target_id: env_id.to_string(),
            is_modulation: true,
            target_param: Some("gate".to_string()),
            mod_amount: Some(GATE_HIGH),
            mod_offset: None,
            mod_via: None,
        });
        let mut dummy_loop_dur = GATE_LOW;
        for (idx, &(t_on, dur)) in windows.iter().enumerate() {
            let next_on = windows.get(idx + 1).map(|w| w.0);
            let retrig_gap = (dur * RETRIG_FRAC).min(MAX_RETRIG_BEATS);
            let t_off = match next_on {
                Some(nt) if nt <= t_on + dur + TIME_EPS => {
                    (nt - retrig_gap).max(t_on + MIN_GATE_BEATS)
                }
                _ => t_on + dur,
            };
            crate::evaluator::events_scheduling::schedule_automation(
                &gate_id,
                "depth",
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: GATE_HIGH,
                    to: GATE_HIGH,
                    duration_beats: (t_off - t_on).max(GATE_LOW),
                    curve: crate::types::constants::CURVE_STEP,
                },
                t_on,
                gate_events,
                &mut dummy_loop_dur,
            );
            crate::evaluator::events_scheduling::schedule_automation(
                &gate_id,
                "depth",
                crate::evaluator::events_scheduling::AutomationCurve {
                    from: GATE_LOW,
                    to: GATE_LOW,
                    duration_beats: GATE_LOW,
                    curve: crate::types::constants::CURVE_STEP,
                },
                t_off,
                gate_events,
                &mut dummy_loop_dur,
            );
        }
    }

    #[must_use]
    fn collect_envelope_host_generators(&self, env_id: &str) -> HashSet<String> {
        const MAX_MOD_HOPS: usize = 16;
        let mut hosts = HashSet::new();
        if let Some(stem) = env_id
            .strip_suffix(crate::evaluator::statements::preset_overrides::AUTO_FILTER_ENV_SUFFIX)
            && self
                .nodes
                .get(stem)
                .is_some_and(|cfg| routing_graph::is_generator_module(&cfg.module_type))
        {
            hosts.insert(stem.to_string());
        }
        let mut frontier = alloc::vec![env_id.to_string()];
        let mut visited_mod: HashSet<String> = HashSet::from([env_id.to_string()]);
        let mut modulated_targets = Vec::new();
        for _ in 0..MAX_MOD_HOPS {
            let mut next_frontier = Vec::new();
            for src in &frontier {
                for conn in &self.connections {
                    if conn.source_id != *src {
                        continue;
                    }
                    let tgt_is_ctrl = self.nodes.get(&conn.target_id).is_some_and(|n| {
                        let c =
                            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type);
                        !c.is_empty()
                            && crate::audio_engine_bridge::is_control_or_utility_module(&c)
                            && c != crate::types::constants::MODULE_MIXER
                    });
                    if tgt_is_ctrl {
                        if visited_mod.insert(conn.target_id.clone()) {
                            next_frontier.push(conn.target_id.clone());
                        }
                    } else if conn.is_modulation {
                        modulated_targets.push(conn.target_id.clone());
                    }
                }
            }
            if next_frontier.is_empty() {
                break;
            }
            frontier = next_frontier;
        }
        let mut audio_queue = modulated_targets;
        let mut visited_audio = HashSet::new();
        while let Some(tgt) = audio_queue.pop() {
            if !visited_audio.insert(tgt.clone()) {
                continue;
            }
            let root = routing_graph::find_root_generator(&tgt, &self.nodes, &self.connections);
            if let Some(cfg) = self.nodes.get(&root) {
                if let Some(members) = cfg
                    .params
                    .get("bus_members")
                    .and_then(serde_json::Value::as_array)
                {
                    for m in members {
                        if let Some(s) = m.as_str() {
                            hosts.insert(s.to_string());
                        }
                    }
                    hosts.insert(root);
                    continue;
                }
                if routing_graph::is_generator_module(&cfg.module_type) {
                    hosts.insert(root);
                    continue;
                }
            }
            for conn in &self.connections {
                if !conn.is_modulation
                    && conn.target_param.is_none()
                    && (conn.target_id == tgt || conn.target_id == root)
                {
                    audio_queue.push(conn.source_id.clone());
                }
            }
        }
        hosts
    }
}

#[must_use]
fn is_inline_owned_stage_id(start_root: &str, current: &str, target_id: &str) -> bool {
    if target_id.ends_with(super::AUTO_FILTER_SUFFIX)
        || target_id
            .contains(crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG)
        || target_id.starts_with(&alloc::format!("{current}_"))
        || target_id.starts_with(&alloc::format!("{start_root}_"))
    {
        return true;
    }
    let Some((prefix, digits)) = target_id.rsplit_once('_') else {
        return false;
    };
    !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
        && prefix.rsplit_once('_').is_some_and(|(owner, _)| {
            owner
                .rsplit_once('_')
                .is_some_and(|(_, d)| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
        })
}
