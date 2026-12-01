//! Live parameter automation gesture and `Read` / `Touch` / `Latch` / `Write` recording
//! handlers on [`super::AudioThreadState`].

use super::{AudioThreadState, NodeId};

impl AudioThreadState {
    fn ensure_param_automation_slot(&mut self, dense_id: crate::graph::DenseNodeId) {
        if dense_id >= self.param_automation_states.len() {
            self.param_automation_states.resize(
                dense_id + 1,
                [crate::data_model::ParamAutomationState::default();
                    crate::graph::context::MAX_NODE_PARAMS],
            );
        }
    }

    pub(crate) fn handle_set_automation_mode(
        &mut self,
        node_id: Option<NodeId>,
        mode: crate::data_model::AutomationMode,
    ) {
        if let Some(id) = node_id {
            if let Some(dense_id) = self.resolve_dense_id(id) {
                if dense_id >= self.node_automation_modes.len() {
                    self.node_automation_modes.resize(dense_id + 1, None);
                }
                self.node_automation_modes[dense_id] = Some(mode);
                if mode != crate::data_model::AutomationMode::Read {
                    self.ensure_param_automation_slot(dense_id);
                }
            } else {
                crate::logging::warn!("SetAutomationMode: NodeId {id:?} not found");
            }
        } else {
            self.global_automation_mode = mode;
            if mode != crate::data_model::AutomationMode::Read && !self.nodes.is_empty() {
                self.ensure_param_automation_slot(self.nodes.len() - 1);
            }
        }
    }

    pub(crate) fn on_automation_begin_gesture(
        &mut self,
        dense_id: crate::graph::DenseNodeId,
        param_idx: u32,
    ) {
        let p_idx = param_idx as usize;
        if p_idx >= crate::graph::context::MAX_NODE_PARAMS {
            return;
        }
        self.ensure_param_automation_slot(dense_id);
        if let Some(slot) = self
            .parameter_overrides
            .get_mut(dense_id)
            .and_then(|arr| arr.get_mut(p_idx))
        {
            *slot = true;
        }
        let mode = self.effective_automation_mode(dense_id);
        let live_val = self
            .nodes
            .get(dense_id)
            .and_then(Option::as_ref)
            .and_then(|node| node.get_parameter_fast(param_idx));
        if let Some(state) = self
            .param_automation_states
            .get_mut(dense_id)
            .and_then(|arr| arr.get_mut(p_idx))
        {
            state.gesture_active = true;
            if let Some(v) = live_val
                && !state.has_held_value
            {
                state.held_value = v;
                state.has_held_value = true;
            }
            if mode == crate::data_model::AutomationMode::Latch && self.transport.playing {
                state.latched = true;
            }
        }
    }

    pub(crate) fn on_automation_set_param(
        &mut self,
        dense_id: crate::graph::DenseNodeId,
        param_idx: u32,
        value: f32,
    ) {
        let p_idx = param_idx as usize;
        if p_idx >= crate::graph::context::MAX_NODE_PARAMS {
            return;
        }
        let mode = self.effective_automation_mode(dense_id);
        let mut should_record = false;
        let mut should_override = false;

        if let Some(state) = self
            .param_automation_states
            .get_mut(dense_id)
            .and_then(|arr| arr.get_mut(p_idx))
        {
            state.held_value = value;
            state.has_held_value = true;
            if self.transport.playing {
                match mode {
                    crate::data_model::AutomationMode::Read => {}
                    crate::data_model::AutomationMode::Touch => {
                        should_record = state.gesture_active;
                    }
                    crate::data_model::AutomationMode::Latch => {
                        if state.gesture_active || state.latched {
                            state.latched = true;
                            should_override = true;
                            should_record = true;
                        }
                    }
                    crate::data_model::AutomationMode::Write => {
                        should_override = true;
                        should_record = true;
                    }
                }
            }
        }

        if should_override
            && let Some(slot) = self
                .parameter_overrides
                .get_mut(dense_id)
                .and_then(|arr| arr.get_mut(p_idx))
        {
            *slot = true;
        }

        if should_record && let Some(&real_node_id) = self.dense_to_id.get(dense_id) {
            let pushed =
                self.automation_recorder
                    .push_point(crate::data_model::RecordedAutomationPoint {
                        node_id: real_node_id,
                        param_index: param_idx.min(u32::from(u16::MAX)) as u16,
                        beat: self.transport.position,
                        value,
                        gesture_end: false,
                    });
            if !pushed {
                crate::logging::debug!("AutomationRecorder dropped SetParam point");
            }
        }
    }

    pub(crate) fn on_automation_end_gesture(
        &mut self,
        dense_id: crate::graph::DenseNodeId,
        param_idx: u32,
    ) {
        let p_idx = param_idx as usize;
        if p_idx >= crate::graph::context::MAX_NODE_PARAMS {
            return;
        }
        let mode = self.effective_automation_mode(dense_id);
        let mut keep_override = false;
        let mut emit_end_value: Option<f32> = None;

        if let Some(state) = self
            .param_automation_states
            .get_mut(dense_id)
            .and_then(|arr| arr.get_mut(p_idx))
        {
            let was_active = state.gesture_active;
            state.gesture_active = false;
            match mode {
                crate::data_model::AutomationMode::Latch
                    if self.transport.playing && state.latched =>
                {
                    keep_override = true;
                }
                crate::data_model::AutomationMode::Touch
                    if self.transport.playing && was_active =>
                {
                    emit_end_value = Some(state.held_value);
                }
                crate::data_model::AutomationMode::Write if self.transport.playing => {
                    keep_override = true;
                    if was_active {
                        emit_end_value = Some(state.held_value);
                    }
                }
                _ => {}
            }
        }

        if !keep_override
            && let Some(slot) = self
                .parameter_overrides
                .get_mut(dense_id)
                .and_then(|arr| arr.get_mut(p_idx))
        {
            *slot = false;
        }

        if let Some(val) = emit_end_value
            && let Some(&real_node_id) = self.dense_to_id.get(dense_id)
        {
            let pushed =
                self.automation_recorder
                    .push_point(crate::data_model::RecordedAutomationPoint {
                        node_id: real_node_id,
                        param_index: param_idx.min(u32::from(u16::MAX)) as u16,
                        beat: self.transport.position,
                        value: val,
                        gesture_end: true,
                    });
            if !pushed {
                crate::logging::debug!("AutomationRecorder dropped EndGesture point");
            }
        }
    }

    pub(crate) fn on_transport_stopped_automation(&mut self) {
        let beat = self.transport.position;
        let node_count = self.param_automation_states.len();
        for dense_id in 0..node_count {
            let mode = self.effective_automation_mode(dense_id);
            let real_node_id = self.dense_to_id.get(dense_id).copied();
            for p_idx in 0..crate::graph::context::MAX_NODE_PARAMS {
                let state = &mut self.param_automation_states[dense_id][p_idx];
                let was_latched = state.latched;
                let held_val = state.held_value;
                state.latched = false;
                if was_latched && let Some(node_id) = real_node_id {
                    let pushed = self.automation_recorder.push_point(
                        crate::data_model::RecordedAutomationPoint {
                            node_id,
                            param_index: p_idx as u16,
                            beat,
                            value: held_val,
                            gesture_end: true,
                        },
                    );
                    if !pushed {
                        crate::logging::debug!("AutomationRecorder dropped stop-latch point");
                    }
                }
                if (was_latched || mode == crate::data_model::AutomationMode::Write)
                    && !state.gesture_active
                    && let Some(slot) = self
                        .parameter_overrides
                        .get_mut(dense_id)
                        .and_then(|arr| arr.get_mut(p_idx))
                {
                    *slot = false;
                }
            }
        }
    }

    /// Runs once per audio sub-block before node processing while playing: enforces `Latch`/`Write`
    /// overrides and captures live `Touch`/`Latch`/`Write` automation points into `automation_recorder`.
    pub(crate) fn prepare_and_record_automation_for_subblock(&mut self) {
        if !self.transport.playing {
            return;
        }
        let beat = self.transport.position;
        let node_count = self.nodes.len().min(self.param_automation_states.len());
        for dense_id in 0..node_count {
            if self.nodes[dense_id].is_none() {
                continue;
            }
            let mode = self.effective_automation_mode(dense_id);
            if mode == crate::data_model::AutomationMode::Read {
                continue;
            }
            let Some(&real_node_id) = self.dense_to_id.get(dense_id) else {
                continue;
            };
            match mode {
                crate::data_model::AutomationMode::Read => {}
                crate::data_model::AutomationMode::Touch => {
                    for p_idx in 0..crate::graph::context::MAX_NODE_PARAMS {
                        let state = self.param_automation_states[dense_id][p_idx];
                        if state.gesture_active {
                            if let Some(slot) = self
                                .parameter_overrides
                                .get_mut(dense_id)
                                .and_then(|arr| arr.get_mut(p_idx))
                            {
                                *slot = true;
                            }
                            let val = if state.has_held_value {
                                state.held_value
                            } else if let Some(Some(node)) = self.nodes.get(dense_id) {
                                node.get_parameter_fast(p_idx as u32).unwrap_or(0.0)
                            } else {
                                0.0
                            };
                            let pushed = self.automation_recorder.push_point(
                                crate::data_model::RecordedAutomationPoint {
                                    node_id: real_node_id,
                                    param_index: p_idx as u16,
                                    beat,
                                    value: val,
                                    gesture_end: false,
                                },
                            );
                            if !pushed {
                                crate::logging::debug!("AutomationRecorder dropped Touch point");
                            }
                        }
                    }
                }
                crate::data_model::AutomationMode::Latch => {
                    for p_idx in 0..crate::graph::context::MAX_NODE_PARAMS {
                        let state = self.param_automation_states[dense_id][p_idx];
                        if state.latched || state.gesture_active {
                            if let Some(slot) = self
                                .parameter_overrides
                                .get_mut(dense_id)
                                .and_then(|arr| arr.get_mut(p_idx))
                            {
                                *slot = true;
                            }
                            let val = if state.has_held_value {
                                state.held_value
                            } else if let Some(Some(node)) = self.nodes.get(dense_id) {
                                node.get_parameter_fast(p_idx as u32).unwrap_or(0.0)
                            } else {
                                0.0
                            };
                            if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
                                node.set_parameter_fast(p_idx as u32, val);
                            }
                            let pushed = self.automation_recorder.push_point(
                                crate::data_model::RecordedAutomationPoint {
                                    node_id: real_node_id,
                                    param_index: p_idx as u16,
                                    beat,
                                    value: val,
                                    gesture_end: false,
                                },
                            );
                            if !pushed {
                                crate::logging::debug!("AutomationRecorder dropped Latch point");
                            }
                        }
                    }
                }
                crate::data_model::AutomationMode::Write => {
                    let declared_count = self
                        .node_param_counts
                        .get(dense_id)
                        .map_or(0, |&count| count as usize);
                    let limit = declared_count.min(crate::graph::context::MAX_NODE_PARAMS);
                    for p_idx in 0..crate::graph::context::MAX_NODE_PARAMS {
                        let state = self.param_automation_states[dense_id][p_idx];
                        let in_declared = p_idx < limit;
                        let has_auto_lane = self
                            .node_parameter_automations
                            .get(dense_id)
                            .and_then(Option::as_ref)
                            .is_some_and(|list| {
                                list.iter().any(|&(l_idx, _)| l_idx as usize == p_idx)
                            });
                        if !(in_declared
                            || has_auto_lane
                            || state.has_held_value
                            || state.gesture_active)
                        {
                            continue;
                        }
                        if let Some(slot) = self
                            .parameter_overrides
                            .get_mut(dense_id)
                            .and_then(|arr| arr.get_mut(p_idx))
                        {
                            *slot = true;
                        }
                        let val_opt = if state.has_held_value {
                            Some(state.held_value)
                        } else {
                            self.nodes
                                .get(dense_id)
                                .and_then(Option::as_ref)
                                .and_then(|node| node.get_parameter_fast(p_idx as u32))
                        };
                        if let Some(val) = val_opt {
                            if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
                                node.set_parameter_fast(p_idx as u32, val);
                            }
                            let pushed = self.automation_recorder.push_point(
                                crate::data_model::RecordedAutomationPoint {
                                    node_id: real_node_id,
                                    param_index: p_idx as u16,
                                    beat,
                                    value: val,
                                    gesture_end: false,
                                },
                            );
                            if !pushed {
                                crate::logging::debug!("AutomationRecorder dropped Write point");
                            }
                        }
                    }
                }
            }
        }
    }
}
