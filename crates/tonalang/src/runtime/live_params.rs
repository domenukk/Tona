//! Pre-resolved, zero-allocation live parameter handles and batched updates for [`AudioRuntime`].
//!
//! Game engines and interactive hosts continuously modulate vehicle engines, rotors, weather, and
//! filter cutoffs every audio block or simulation tick. [`AudioRuntime::resolve_live_param`]
//! resolves direct node names, dotted inline FX selectors (e.g. `"surf_low.lpf"`, `"cutoff"`),
//! companion `{track}_filter` nodes, upstream `ModMapNode` centers, and SI-to-engine scaling
//! rules once per loaded graph epoch, allowing [`AudioRuntime::set_live_param`] to update live
//! DSP nodes in `O(1)` with zero heap allocations, zero graph walks, and zero command-channel
//! round-trips.

use alloc::{
    boxed::Box,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::graph::{DataValue, NodeId};

use super::{
    AudioRuntime, ModMapCenterSync,
    automation_cache::{
        CachedParamDispatchTarget, build_single_target, resolve_companion_filter_target,
    },
};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    evaluator::expressions::song_param_query::canonical_param_name,
    types::constants::{EVENT_AUTOMATE, MODULE_DRUM_MACHINE, MODULE_FM, PARAM_PARAMETER},
};

#[derive(Debug, Clone)]
struct LiveDirectTarget {
    dense_id: usize,
    target: CachedParamDispatchTarget,
    mod_map_dense: Box<[(usize, Option<ModMapCenterSync>)]>,
}

/// Pre-resolved handle targeting a node parameter, dotted inline FX stage, macro, or global `bpm`
/// on a loaded [`AudioRuntime`] graph epoch.
///
/// Construct once after [`AudioRuntime::load_graph`] via [`AudioRuntime::resolve_live_param`] and
/// apply repeatedly with [`AudioRuntime::set_live_param`] for zero-allocation real-time control.
#[derive(Debug, Clone)]
pub struct LiveParamHandle {
    graph_epoch: u64,
    automation_epoch: u64,
    is_bpm: bool,
    use_fallback: bool,
    has_matching_automation: bool,
    fallback_target: Box<str>,
    fallback_param: Box<str>,
    direct_targets: [Option<LiveDirectTarget>; 2],
}

impl LiveParamHandle {
    /// Returns the [`AudioRuntime`] graph epoch this handle was resolved against.
    #[must_use]
    pub const fn graph_epoch(&self) -> u64 {
        self.graph_epoch
    }

    /// Returns `true` when [`AudioRuntime::set_live_param`] can execute on the `O(1)` zero-alloc
    /// direct DSP write path (without falling back to macro, drum multi-pad, FM fanout, or
    /// automation superseding).
    #[must_use]
    pub const fn uses_direct_fast_path(&self) -> bool {
        !self.use_fallback && !self.has_matching_automation
    }
}

fn graph_has_matching_automation(
    runtime: &AudioRuntime,
    resolved_node_name: &str,
    param_name: &str,
) -> bool {
    if runtime.automations.is_empty() && !runtime.sorted_events_has_automate_snapshot() {
        return false;
    }
    let canon_param = canonical_param_name(param_name);
    let companion_id = runtime
        .current_graph
        .as_ref()
        .and_then(|g| g.companion_filter_counterpart(resolved_node_name, &canon_param, false));
    let matches_target = |tid: &str| {
        tid.eq_ignore_ascii_case(resolved_node_name)
            || companion_id
                .as_deref()
                .is_some_and(|cid| tid.eq_ignore_ascii_case(cid))
    };
    if runtime.automations.iter().any(|auto| {
        matches_target(&auto.target_id)
            && canonical_param_name(&auto.parameter).eq_ignore_ascii_case(&canon_param)
    }) {
        return true;
    }
    runtime.sorted_events.iter().any(|ev| {
        if ev.event_type != EVENT_AUTOMATE || !matches_target(&ev.target_id) {
            return false;
        }
        let ev_param = ev
            .params
            .get(PARAM_PARAMETER)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        canonical_param_name(ev_param).eq_ignore_ascii_case(&canon_param)
    })
}

fn build_direct_target(
    runtime: &AudioRuntime,
    target: CachedParamDispatchTarget,
) -> Option<LiveDirectTarget> {
    let dense_id = *runtime
        .context
        .state
        .node_id_to_dense
        .get(&target.node_id)?;
    let mut mod_map_dense = Vec::with_capacity(target.mod_map_ids.len());
    for &mm_id in &target.mod_map_ids {
        if let Some(&mm_dense) = runtime.context.state.node_id_to_dense.get(&mm_id) {
            let sync = runtime.mod_map_sync.get(&mm_id).copied();
            mod_map_dense.push((mm_dense, sync));
        }
    }
    Some(LiveDirectTarget {
        dense_id,
        target,
        mod_map_dense: mod_map_dense.into_boxed_slice(),
    })
}

fn apply_direct_target(runtime: &mut AudioRuntime, dt: &LiveDirectTarget, value: f32) -> bool {
    let scaled = dt.target.scale_value(f64::from(value));
    if !runtime.locked_param_baselines.is_empty()
        && let Some(slot) = runtime
            .locked_param_baselines
            .get_mut(&dt.target.baseline_key)
    {
        *slot = scaled;
    }

    let state = &mut runtime.context.state;
    if !state.set_node_parameter_direct(
        dt.dense_id,
        dt.target.node_id,
        dt.target.param_cow.as_ref(),
        scaled,
    ) {
        return false;
    }

    for &(mm_dense, sync_opt) in &dt.mod_map_dense {
        let next_center = sync_opt.map_or(scaled, |sync| {
            (scaled + sync.offset).clamp(sync.lower, sync.upper)
        });
        if let Some(Some(mm_node)) = state.nodes.get_mut(mm_dense) {
            mm_node.set_parameter(
                audio_engine::modules::mod_map::PARAM_CENTER,
                DataValue::Control(next_center),
            );
        }
    }
    true
}

impl AudioRuntime {
    /// Pre-resolves `(target_name, param_name)` against the currently loaded graph into an `O(1)`
    /// [`LiveParamHandle`] for zero-allocation real-time updates via [`Self::set_live_param`].
    ///
    /// Supports direct node names (`"shaft_1"`, `"freq"`), dotted inline FX chain selectors
    /// (`"surf_low.lpf"`, `"cutoff"`), performance macros, and global `"bpm"`. Returns `None`
    /// when no matching target exists in the loaded graph.
    #[must_use]
    pub fn resolve_live_param(
        &self,
        target_name: &str,
        param_name: &str,
    ) -> Option<LiveParamHandle> {
        let epoch = self.graph_epoch;
        let automation_epoch = self.automation_epoch;

        // Special metronome controls & performance macros use the canonical fallback path.
        if (target_name.eq_ignore_ascii_case("master")
            || target_name.eq_ignore_ascii_case("out")
            || target_name.eq_ignore_ascii_case("metronome"))
            && (param_name.eq_ignore_ascii_case("metronome_enabled")
                || param_name.eq_ignore_ascii_case("metronome_volume_db"))
        {
            return Some(LiveParamHandle {
                graph_epoch: epoch,
                automation_epoch,
                is_bpm: false,
                use_fallback: true,
                has_matching_automation: false,
                fallback_target: target_name.into(),
                fallback_param: param_name.into(),
                direct_targets: [None, None],
            });
        }

        if self.macro_bindings.contains_key(target_name)
            || (matches!(target_name, "macro" | "global")
                && self.macro_bindings.contains_key(param_name))
        {
            return Some(LiveParamHandle {
                graph_epoch: epoch,
                automation_epoch,
                is_bpm: false,
                use_fallback: true,
                has_matching_automation: false,
                fallback_target: target_name.into(),
                fallback_param: param_name.into(),
                direct_targets: [None, None],
            });
        }

        let (resolved_node_name, raw_effective_param, is_bpm) =
            self.resolve_live_target_names(target_name, param_name);
        if is_bpm {
            return Some(LiveParamHandle {
                graph_epoch: epoch,
                automation_epoch,
                is_bpm: true,
                use_fallback: false,
                has_matching_automation: false,
                fallback_target: resolved_node_name.into_boxed_str(),
                fallback_param: raw_effective_param.into_boxed_str(),
                direct_targets: [None, None],
            });
        }

        let effective_param = if raw_effective_param.trim().eq_ignore_ascii_case("drv") {
            crate::evaluator::constants::PARAM_DRIVE.to_string()
        } else {
            raw_effective_param
        };

        let node_id = self.lookup_node_id_case_insensitive(&resolved_node_name)?;
        let canonical_mod = self
            .current_graph
            .as_ref()
            .and_then(|g| {
                g.nodes.get(&resolved_node_name).or_else(|| {
                    g.nodes
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(&resolved_node_name))
                        .map(|(_, v)| v)
                })
            })
            .map_or_else(String::new, |cfg| {
                resolve_canonical_module(&cfg.module_type)
            });

        let is_dynamic_module = canonical_mod.is_empty()
            || canonical_mod == MODULE_DRUM_MACHINE
            || (canonical_mod == MODULE_FM
                && (effective_param.trim().eq_ignore_ascii_case("algo")
                    || effective_param.trim().eq_ignore_ascii_case("algorithm")
                    || effective_param.trim().eq_ignore_ascii_case("index")
                    || effective_param.trim().eq_ignore_ascii_case("mod_index")
                    || effective_param.trim().eq_ignore_ascii_case("fm_depth")
                    || effective_param.trim().eq_ignore_ascii_case("depth")));

        let has_matching_automation =
            graph_has_matching_automation(self, &resolved_node_name, &effective_param);

        let direct_targets = if is_dynamic_module {
            [None, None]
        } else {
            let primary = build_single_target(self, node_id, &canonical_mod, &effective_param)
                .and_then(|t| build_direct_target(self, t));
            let companion =
                resolve_companion_filter_target(self, &resolved_node_name, &effective_param)
                    .and_then(|t| build_direct_target(self, t));
            [primary, companion]
        };

        let use_fallback = is_dynamic_module || direct_targets[0].is_none();

        Some(LiveParamHandle {
            graph_epoch: epoch,
            automation_epoch,
            is_bpm: false,
            use_fallback,
            has_matching_automation,
            fallback_target: target_name.into(),
            fallback_param: param_name.into(),
            direct_targets,
        })
    }

    /// Applies `value` to a pre-resolved [`LiveParamHandle`] in `O(1)` time.
    ///
    /// Executes with zero heap allocations and zero command-channel overhead whenever the handle
    /// is valid for the active graph epoch and targets a non-automated, non-step-locked node
    /// parameter. Returns `false` if `value` is non-finite or `handle` belongs to a stale graph
    /// epoch (callers should re-resolve after [`Self::load_graph`]).
    pub fn set_live_param(&mut self, handle: &LiveParamHandle, value: f32) -> bool {
        if !value.is_finite() || handle.graph_epoch != self.graph_epoch {
            return false;
        }
        if handle.is_bpm {
            if value > 1.0 {
                self.bpm = f64::from(value);
                self.sync_engine_transport();
            }
            return true;
        }
        if !handle.use_fallback
            && !handle.has_matching_automation
            && handle.automation_epoch == self.automation_epoch
            && self.active_step_locks.is_empty()
        {
            let mut applied = false;
            for dt in handle.direct_targets.iter().flatten() {
                applied |= apply_direct_target(self, dt, value);
            }
            return applied;
        }
        self.update_parameter_live(&handle.fallback_target, &handle.fallback_param, value);
        true
    }

    /// Applies a slice of `(target_name, param_name, value)` live parameter updates and flushes
    /// pending engine commands once at the end of the batch.
    pub fn update_parameters_live_batch(&mut self, updates: &[(&str, &str, f32)]) {
        if updates.is_empty() {
            return;
        }
        let mut needs_flush = false;
        for &(target_name, param_name, value) in updates {
            needs_flush |= self.update_parameter_live_deferred(target_name, param_name, value);
        }
        if needs_flush {
            self.flush_pending_live_commands();
        }
    }

    pub(crate) fn lookup_node_id_case_insensitive(&self, node_name: &str) -> Option<NodeId> {
        self.name_to_node_id.get(node_name).copied().or_else(|| {
            self.name_to_node_id
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(node_name))
                .map(|(_, &id)| id)
        })
    }

    pub(crate) fn resolve_live_target_names(
        &self,
        target_name: &str,
        param_name: &str,
    ) -> (String, String, bool) {
        let trimmed_target = target_name.trim();
        let trimmed_param = param_name.trim();
        if trimmed_param.eq_ignore_ascii_case("bpm") || trimmed_target.eq_ignore_ascii_case("bpm") {
            return (
                crate::types::constants::NODE_MASTER.to_string(),
                String::from("bpm"),
                true,
            );
        }
        self.current_graph
            .as_ref()
            .and_then(|g| g.resolve_query_target(target_name, param_name))
            .map_or_else(
                || (trimmed_target.to_string(), trimmed_param.to_string(), false),
                |(node_name, _canon, raw_param, bpm)| (node_name, raw_param, bpm),
            )
    }
}
