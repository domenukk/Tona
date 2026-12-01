use super::super::AudioThreadState;

impl AudioThreadState {
    pub fn process_incoming_ipc_commands(&mut self) -> bool {
        let Some(rx) = self.ipc_command_queue.take() else {
            return false;
        };
        let mut rebuild = false;
        let mut count = 0;
        while (count < super::MAX_COMMANDS_PER_BLOCK || !self.realtime_safety_checks)
            && let Some(cmd) = rx.pop()
        {
            rebuild |= self.handle_ipc_command(cmd);
            count += 1;
        }
        self.ipc_command_queue = Some(rx);
        rebuild
    }

    pub fn handle_ipc_command(&mut self, cmd: crate::commands::IpcCommand) -> bool {
        let rebuild = false;
        match cmd {
            crate::commands::IpcCommand::SetParam {
                node_id,
                param_idx,
                value,
            } => {
                let dense_id = node_id as usize;
                let mut bypass_changed = false;
                if let Some(node) = self.nodes.get_mut(dense_id).and_then(Option::as_mut) {
                    let was_bypassed = node.is_bypassed();
                    node.set_parameter_fast(param_idx, value);
                    bypass_changed = node.is_bypassed() != was_bypassed;
                }
                self.modulation_runtime
                    .update_tracked_base_param_value(dense_id, param_idx, value);
                self.on_automation_set_param(dense_id, param_idx, value);
                if bypass_changed {
                    self.compute_active_nodes_for_subsystems();
                }
                self.refresh_latency_compensation_if_changed();
            }
            crate::commands::IpcCommand::BeginGesture { node_id, param_idx } => {
                self.on_automation_begin_gesture(node_id as usize, param_idx);
            }
            crate::commands::IpcCommand::EndGesture { node_id, param_idx } => {
                self.on_automation_end_gesture(node_id as usize, param_idx);
            }
            crate::commands::IpcCommand::NoteOn {
                timing,
                channel,
                note,
                velocity,
            } => {
                let timed = crate::events::TimedMidiEvent {
                    timing,
                    event: crate::events::MidiEvent::NoteOn {
                        channel,
                        note,
                        velocity: velocity.clamp(0.0, 1.0),
                    },
                };
                self.dispatch_ipc_midi_event(timed);
            }
            crate::commands::IpcCommand::NoteOff {
                timing,
                channel,
                note,
            } => {
                let timed = crate::events::TimedMidiEvent {
                    timing,
                    event: crate::events::MidiEvent::NoteOff {
                        channel,
                        note,
                        velocity: 0.0,
                    },
                };
                self.dispatch_ipc_midi_event(timed);
            }
            crate::commands::IpcCommand::SetPlaying(playing) => {
                self.transport.playing = playing;
                if playing {
                    if let Some(ref map) = self.transport.tempo_map {
                        self.transport.bpm = map.bpm_at_beat(self.transport.position);
                    }
                } else {
                    self.on_transport_stopped_automation();
                }
            }
            crate::commands::IpcCommand::SetTempo(bpm) => {
                if bpm.is_finite() && bpm > 0.0 {
                    self.apply_transport_tempo_change(bpm);
                }
            }
            crate::commands::IpcCommand::Flush => {
                for node in self.nodes.iter_mut().flatten() {
                    node.flush();
                }
            }
        }
        if rebuild {
            self.pending_rebuild = true;
        }
        rebuild
    }

    fn dispatch_ipc_midi_event(&mut self, event: crate::events::TimedMidiEvent) {
        let mut routed_any = false;
        let node_count = self.nodes.len().min(self.dense_to_id.len());
        for dense_id in 0..node_count {
            let Some(node) = self.nodes[dense_id].as_ref() else {
                continue;
            };
            let accepts_midi = self
                .node_definitions
                .get(dense_id)
                .and_then(Option::as_ref)
                .is_some_and(|def| {
                    def.inputs
                        .iter()
                        .any(|port| port.data_types.contains(&crate::graph::DataType::Midi))
                });
            if accepts_midi || node.is_generator() {
                let node_id = self.dense_to_id[dense_id];
                self.inject_midi_event_in_place(node_id, event);
                routed_any = true;
            }
        }
        if !routed_any {
            for dense_id in 0..node_count {
                if self.nodes[dense_id].is_some() {
                    let node_id = self.dense_to_id[dense_id];
                    self.inject_midi_event_in_place(node_id, event);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, vec::Vec};

    use super::*;
    use crate::{
        commands::{AudioCommand, IpcCommand},
        graph::{
            AudioBufferPool, DataBatch, GraphNode, NodeDefinition, NodeId, ParameterDefinition,
            ProcessContext,
        },
    };

    #[derive(Debug)]
    struct ManyParamsNode {
        params: Vec<ParameterDefinition>,
    }

    impl GraphNode for ManyParamsNode {
        crate::impl_graph_node_as_any!();
        fn definition(&self) -> NodeDefinition {
            NodeDefinition::default()
        }
        fn parameters(&self) -> Vec<ParameterDefinition> {
            self.params.clone()
        }
        fn process_buffer(
            &mut self,
            inputs: DataBatch,
            _frames: usize,
            _pool: &mut AudioBufferPool,
            _ctx: &ProcessContext,
        ) -> DataBatch {
            inputs
        }
    }

    #[test]
    fn test_ipc_gesture_and_override_bounds_for_large_param_idx() {
        let mut state = AudioThreadState::new(2, 44100.0);
        let node_id = NodeId::new();
        let params: Vec<ParameterDefinition> = (0..48)
            .map(|i| {
                let name = alloc::format!("param_{i}");
                ParameterDefinition::new(name.clone(), name, 0.0, 1.0, 0.0)
            })
            .collect();
        state.handle_command(AudioCommand::SpawnNode(
            node_id,
            Box::new(ManyParamsNode { params }),
        ));

        // Out-of-bounds param_idx = 40 (>= MAX_NODE_PARAMS = 32) must not panic
        state.handle_ipc_command(IpcCommand::BeginGesture {
            node_id: 0,
            param_idx: 40,
        });
        state.handle_ipc_command(IpcCommand::EndGesture {
            node_id: 0,
            param_idx: 40,
        });
        state.handle_command(AudioCommand::SetParameterOverride {
            node_id,
            param_name: "param_40".into(),
            active: true,
        });

        // In-bounds param_idx = 5 (< 32) updates override flag properly
        state.handle_ipc_command(IpcCommand::BeginGesture {
            node_id: 0,
            param_idx: 5,
        });
        assert!(state.parameter_overrides[0][5]);
        state.handle_ipc_command(IpcCommand::EndGesture {
            node_id: 0,
            param_idx: 5,
        });
        assert!(!state.parameter_overrides[0][5]);
    }
}
