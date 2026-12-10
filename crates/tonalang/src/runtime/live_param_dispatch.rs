//! Deferred and immediate live parameter dispatch and automation superseding for [`AudioRuntime`].

use alloc::{
    borrow::Cow,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use audio_engine::{commands::AudioCommand, graph::NodeId};
use hashbrown::HashMap;

use super::{AudioRuntime, send_audio_command};
use crate::audio_engine_bridge::{resolve_canonical_module, translate_runtime_param_updates};

impl AudioRuntime {
    /// Dispatches [`AudioCommand::UpdateParam`] to `node_id` and synchronizes the `"center"`
    /// parameter of every upstream [`audio_engine::modules::ModMapNode`] feeding `(node_id, param)`.
    pub(crate) fn send_param_update_with_mod_maps(
        &self,
        node_id: NodeId,
        param: String,
        val: f32,
        tag: &'static str,
    ) {
        let sender = self.context.command_sender();
        let lower_param = param.to_ascii_lowercase();
        let cv_alias = crate::audio_engine_bridge::drum_params::drum_pad_cv_port_name(&lower_param)
            .filter(|alias| *alias != lower_param);
        send_audio_command!(
            sender,
            AudioCommand::UpdateParam(node_id, Cow::Owned(param), val),
            tag
        );
        for key in [Some((node_id, lower_param)), cv_alias.map(|a| (node_id, a))]
            .into_iter()
            .flatten()
        {
            if let Some(mm_ids) = self.mod_map_targets.get(&key) {
                for &mm_id in mm_ids {
                    let next_center = self.mod_map_sync.get(&mm_id).map_or(val, |sync| {
                        (val + sync.offset).clamp(sync.lower, sync.upper)
                    });
                    send_audio_command!(
                        sender,
                        AudioCommand::UpdateParam(
                            mm_id,
                            Cow::Borrowed(audio_engine::modules::mod_map::PARAM_CENTER),
                            next_center,
                        ),
                        tag
                    );
                }
            }
        }
    }

    pub(crate) fn flush_pending_live_commands(&mut self) {
        let cmd_rx = self.context.command_sender().receiver();
        let prev_rt = self.context.state.realtime_safety_checks;
        self.context.state.realtime_safety_checks = false;
        self.context.state.process_incoming_commands(&cmd_rx);
        self.context.state.realtime_safety_checks = prev_rt;
    }

    /// Updates a parameter or performance `macro` live in real time without recompiling.
    pub fn update_parameter_live(&mut self, target_name: &str, param_name: &str, value: f32) {
        if self.update_parameter_live_deferred(target_name, param_name, value) {
            self.flush_pending_live_commands();
        }
    }

    pub(crate) fn update_parameter_live_deferred(
        &mut self,
        target_name: &str,
        param_name: &str,
        value: f32,
    ) -> bool {
        if !value.is_finite() {
            return false;
        }
        if target_name.eq_ignore_ascii_case("master")
            || target_name.eq_ignore_ascii_case("out")
            || target_name.eq_ignore_ascii_case("metronome")
        {
            if param_name.eq_ignore_ascii_case("metronome_enabled") {
                self.set_metronome_enabled(value >= 0.5);
                return false;
            }
            if param_name.eq_ignore_ascii_case("metronome_volume_db") {
                self.set_metronome_volume_db(value);
                return false;
            }
        }

        let matched_macro = if self.macro_bindings.contains_key(target_name) {
            Some(target_name.to_string())
        } else if matches!(target_name, "macro" | "global")
            && self.macro_bindings.contains_key(param_name)
        {
            Some(param_name.to_string())
        } else {
            None
        };

        if let Some(macro_name) = matched_macro {
            let t = f64::from(value.clamp(0.0, 1.0));
            if let Some(bindings) = self.macro_bindings.get(&macro_name).cloned() {
                for binding in &bindings {
                    self.dispatch_macro_target_live(binding, t);
                }
                return true;
            }
            return false;
        }

        let (resolved_node_name, raw_effective_param, is_bpm) =
            self.resolve_live_target_names(target_name, param_name);
        let effective_param = if raw_effective_param.trim().eq_ignore_ascii_case("drv") {
            crate::evaluator::constants::PARAM_DRIVE.to_string()
        } else {
            raw_effective_param
        };

        if is_bpm {
            if value > 1.0 {
                self.bpm = f64::from(value);
                self.sync_engine_transport();
            }
            return false;
        }

        if let Some(node_id) = self.lookup_node_id_case_insensitive(&resolved_node_name) {
            self.apply_live_node_param_update_deferred(
                node_id,
                &resolved_node_name,
                effective_param,
                value,
            );
            return true;
        }
        false
    }

    fn supersede_active_live_automations(&mut self, resolved_node_name: &str, param_name: &str) {
        const LIVE_OVERRIDE_BEAT_EPS: f64 = 1.0e-9;
        if !self.is_running {
            return;
        }
        let has_automate_ev = self.has_automate_events();
        if self.automations.is_empty() && !has_automate_ev {
            return;
        }
        let canon_param =
            crate::evaluator::expressions::song_param_query::canonical_param_name(param_name)
                .into_owned();
        let companion_id = self
            .current_graph
            .as_ref()
            .and_then(|g| g.companion_filter_counterpart(resolved_node_name, &canon_param, false));
        let cur_beat = self.current_beat;
        let matches_target = |tid: &str| {
            tid.eq_ignore_ascii_case(resolved_node_name)
                || companion_id
                    .as_deref()
                    .is_some_and(|cid| tid.eq_ignore_ascii_case(cid))
        };
        for auto in &mut self.automations {
            let auto_canon = crate::evaluator::expressions::song_param_query::canonical_param_name(
                &auto.parameter,
            );
            if matches_target(&auto.target_id)
                && auto_canon.eq_ignore_ascii_case(&canon_param)
                && auto.drives_at(cur_beat)
            {
                auto.superseded_at_beat = auto.superseded_at_beat.min(cur_beat);
            }
        }
        if !has_automate_ev {
            return;
        }
        let next_idx = self.next_event_idx;
        let len_before = self.sorted_events.len();
        let mut idx = 0_usize;
        self.sorted_events.retain(|ev| {
            let cur = idx;
            idx += 1;
            if cur < next_idx || ev.event_type != crate::types::constants::EVENT_AUTOMATE {
                return true;
            }
            let start_b = ev
                .params
                .get(crate::types::constants::PARAM_START_BEAT)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(ev.time_in_beats);
            if start_b > cur_beat + LIVE_OVERRIDE_BEAT_EPS || !matches_target(&ev.target_id) {
                return true;
            }
            let ev_param = ev
                .params
                .get(crate::types::constants::PARAM_PARAMETER)
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            !crate::evaluator::expressions::song_param_query::canonical_param_name(ev_param)
                .eq_ignore_ascii_case(&canon_param)
        });
        if self.sorted_events.len() != len_before {
            self.invalidate_sorted_events_cache();
        }
    }

    fn apply_live_node_param_update_deferred(
        &mut self,
        node_id: NodeId,
        resolved_node_name: &str,
        effective_param: String,
        value: f32,
    ) {
        self.supersede_active_live_automations(resolved_node_name, &effective_param);
        let empty_params = HashMap::new();
        let (canonical_mod, node_params) = self
            .current_graph
            .as_ref()
            .and_then(|g| {
                g.nodes.get(resolved_node_name).or_else(|| {
                    g.nodes
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(resolved_node_name))
                        .map(|(_, v)| v)
                })
            })
            .map_or_else(
                || (String::new(), &empty_params),
                |cfg| (resolve_canonical_module(&cfg.module_type), &cfg.params),
            );

        let companion = self.companion_auto_filter_updates(
            resolved_node_name,
            &effective_param,
            f64::from(value),
        );
        let updates = if canonical_mod.is_empty() {
            vec![(effective_param, value)]
        } else {
            let effective_params = self.effective_fm_node_params(
                resolved_node_name,
                &canonical_mod,
                &effective_param,
                node_params,
            );
            let translated = translate_runtime_param_updates(
                &canonical_mod,
                effective_params.as_ref(),
                &effective_param,
                f64::from(value),
            );
            if translated.is_empty() {
                let fallback = crate::audio_engine_bridge::resolve_automatable_parameter(
                    &canonical_mod,
                    &effective_param,
                )
                .unwrap_or_else(|| {
                    crate::audio_engine_bridge::resolve_parameter_name(
                        &canonical_mod,
                        &effective_param,
                    )
                });
                vec![(fallback, value)]
            } else {
                translated
            }
        };

        let mut target_updates: Vec<(NodeId, String, f32)> =
            updates.into_iter().map(|(p, v)| (node_id, p, v)).collect();
        if let Some((af_id, af_updates)) = companion {
            target_updates.extend(af_updates.into_iter().map(|(p, v)| (af_id, p, v)));
        }
        for (target_nid, resolved_param, norm_val) in target_updates {
            self.locked_param_baselines
                .insert((target_nid, resolved_param.clone()), norm_val);
            self.active_step_locks
                .remove(&(target_nid, resolved_param.clone()));
            self.send_param_update_with_mod_maps(
                target_nid,
                resolved_param,
                norm_val,
                "update_parameter_live",
            );
        }
    }
}
