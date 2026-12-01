//! Mix block evaluation: channel strip fader gains, stereo panning, post-fader sends,
//! mute silencing, and master fader level (`SPEC.md` §10).

extern crate alloc;

use alloc::{format, string::ToString};

use hashbrown::HashMap;

use crate::{
    ast::{MixBlock, MixRow},
    evaluator::{Environment, Evaluator, RuntimeValue},
    types::{
        AudioConnection, AudioNodeConfig,
        constants::{
            MODULE_AMPLIFIER, NODE_MASTER, NODE_OUT, PARAM_GAIN, PARAM_MUTED, PARAM_PAN,
            is_terminal_node,
        },
    },
};

impl Evaluator {
    /// Stores the parsed `MixBlock` on the evaluator and records initial master fader gain.
    pub(crate) fn eval_mix_block(&mut self, mix_block: &MixBlock, _env: &mut Environment) {
        self.mix_block = Some(mix_block.clone());
        if let Some(master_row) = mix_block.rows.iter().find(|r| r.is_master()) {
            self.mix_master_gain_db = master_row.gain_db;
        }
    }

    /// Lowers the declarative `mix { }` block into audio channel strips, stereo pans,
    /// and post-fader sends.
    pub(crate) fn apply_mix_block(&mut self, env: &Environment) {
        let Some(mix_block) = self.mix_block.clone() else {
            return;
        };

        // Extract any master fader gain
        for row in &mix_block.rows {
            if row.is_master() {
                if let Some(db) = row.gain_db {
                    self.mix_master_gain_db = Some(db);
                }
                continue;
            }

            self.apply_mix_row(row, env);
        }
    }

    /// Applies fader gain, pan, mute, and post-fader sends for an individual track or bus row.
    fn apply_mix_row(&mut self, row: &MixRow, env: &Environment) {
        let target_id = row.target.trim();
        if target_id.is_empty() || target_id == "master" {
            return;
        }
        let is_declared_channel = self.nodes.contains_key(target_id)
            || self.nodes.keys().any(|k| k.eq_ignore_ascii_case(target_id))
            || env.get(target_id).is_some()
            || env
                .values()
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case(target_id));
        if !is_declared_channel {
            self.emit_strict_diag(
                format!(
                    "Unknown channel '{target_id}' in 'mix {{ }}'; declare '{target_id} = ...' before mixing it."
                ),
                row.loc.line,
                row.loc.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
            return;
        }
        if let Some(val) = env.get(target_id)
            && !matches!(val, RuntimeValue::NodeRef(_))
            && !self.nodes.contains_key(target_id)
        {
            return;
        }
        for send in row.sends() {
            let bus_name = send.bus.trim();
            if !bus_name.is_empty()
                && !self.nodes.contains_key(bus_name)
                && !self.nodes.keys().any(|k| k.eq_ignore_ascii_case(bus_name))
                && env.get(bus_name).is_none()
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown return bus '{bus_name}' in 'mix {{ }}' send on '{target_id}'."
                    ),
                    row.loc.line,
                    row.loc.column,
                    crate::types::constants::SEVERITY_ERROR,
                    None,
                    None,
                );
            }
        }

        // Provision target node if not already declared in self.nodes
        crate::evaluator::routing_graph::ensure_node_provisioned(
            target_id,
            &mut self.nodes,
            &mut self.connections,
            true,
        );

        let is_muted = row.is_muted();
        let fader_gain_db = row.gain_db;
        let fader_gain_lin = if is_muted {
            0.0
        } else if let Some(db) = fader_gain_db {
            if !db.is_finite() || db <= -119.9 {
                0.0
            } else {
                f64::from(audio_engine::fast_math::db_to_linear(db as f32))
            }
        } else {
            1.0
        };

        let pan_val = row.pan().unwrap_or(0.0) as f32;
        let strip_id = format!("{target_id}_strip");

        // Silence scheduled note events for muted tracks and their root generator
        if is_muted {
            let root_id = crate::evaluator::routing_graph::find_root_generator(
                target_id,
                &self.nodes,
                &self.connections,
            );
            self.events
                .retain(|e| e.target_id != target_id && e.target_id != root_id);
            if let Some(node) = self.nodes.get_mut(target_id) {
                node.params
                    .insert(PARAM_MUTED.to_string(), serde_json::json!(true));
            }
            if root_id != target_id
                && let Some(root_node) = self.nodes.get_mut(&root_id)
            {
                root_node
                    .params
                    .insert(PARAM_MUTED.to_string(), serde_json::json!(true));
            }
        }

        // Build or update the channel strip Amplifier node
        let mut params = HashMap::new();
        params.insert(PARAM_GAIN.to_string(), serde_json::json!(fader_gain_lin));
        if row.pan().is_some() {
            let root_id = crate::evaluator::routing_graph::find_root_generator(
                target_id,
                &self.nodes,
                &self.connections,
            );
            if let Some(root_node) = self.nodes.get_mut(&root_id) {
                root_node
                    .params
                    .entry("keyboard_pan".to_string())
                    .or_insert_with(|| serde_json::json!(0.0));
            }
        }
        if pan_val.abs() > 1e-6 {
            params.insert(PARAM_PAN.to_string(), serde_json::json!(pan_val));
        }
        if is_muted {
            params.insert(PARAM_MUTED.to_string(), serde_json::json!(true));
        }
        if let Some(color) = row.color() {
            params.insert("color".to_string(), serde_json::json!(color));
            if let Some(target_node) = self.nodes.get_mut(target_id) {
                target_node
                    .params
                    .insert("color".to_string(), serde_json::json!(color));
            }
        }

        let strip_node = AudioNodeConfig {
            id: strip_id.clone(),
            module_type: MODULE_AMPLIFIER.to_string(),
            params,
        };
        self.nodes.insert(strip_id.clone(), strip_node);
        self.explicitly_routed_sources.insert(strip_id.clone());

        // Identify track insert chain tail: from environment binding if available,
        // then walk any post-binding inline insert stages via `find_chain_tail`.
        let bound_id = match env.get(target_id) {
            Some(RuntimeValue::NodeRef(id)) => id.as_str(),
            _ => target_id,
        };
        let tail_id = if self.nodes.contains_key(bound_id) {
            self.find_owned_inline_tail(bound_id, env)
        } else {
            bound_id.to_string()
        };

        // Only replace existing return edges for the specific send targets explicitly
        // overridden in `row.sends()`, preserving unrelated declared `space`/`echo`/`dist` routes.
        let overridden_sends: alloc::vec::Vec<&str> = row
            .sends()
            .map(|s| s.bus.trim())
            .filter(|b| !b.is_empty())
            .collect();
        if !overridden_sends.is_empty() {
            self.connections.retain(|c| {
                !((c.source_id == target_id || c.source_id == tail_id)
                    && overridden_sends
                        .iter()
                        .any(|bus| c.target_id.eq_ignore_ascii_case(bus)))
            });
        }

        // Retarget outgoing connections from tail_id onto strip_id (except connections to strip_id itself)
        let mut had_terminal_or_bus_out = false;
        for conn in &mut self.connections {
            if conn.source_id == tail_id
                && !conn.is_modulation
                && conn.target_param.is_none()
                && conn.target_id != strip_id
                && !conn.target_id.contains("_send_")
                && !conn.target_id.starts_with("send_")
            {
                conn.source_id.clone_from(&strip_id);
                had_terminal_or_bus_out = true;
            }
        }

        // If target_id != tail_id, also retarget any terminal connections from target_id to strip_id
        if target_id != tail_id {
            for conn in &mut self.connections {
                if conn.source_id == target_id
                    && !conn.is_modulation
                    && conn.target_param.is_none()
                    && conn.target_id != strip_id
                    && !conn.target_id.contains("_send_")
                    && !conn.target_id.starts_with("send_")
                    && (is_terminal_node(&conn.target_id) || conn.target_id == NODE_OUT)
                {
                    conn.source_id.clone_from(&strip_id);
                    had_terminal_or_bus_out = true;
                }
            }
        }

        // Wire tail_id into strip_id
        if tail_id != strip_id
            && !self
                .connections
                .iter()
                .any(|c| c.source_id == tail_id && c.target_id == strip_id)
        {
            self.connections
                .push(AudioConnection::audio(&tail_id, &strip_id));
        }

        // Ensure strip_id has an outgoing connection to NODE_OUT if it doesn't already connect anywhere
        if !had_terminal_or_bus_out
            && !self.connections.iter().any(|c| {
                c.source_id == strip_id
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && !c.target_id.contains("_send_")
                    && !c.target_id.starts_with("send_")
            })
        {
            self.connections
                .push(AudioConnection::audio(&strip_id, NODE_OUT));
        }

        // Route post-fader sends from the channel strip output to designated return buses
        for send in row.sends() {
            let send_bus = send.bus.trim();
            if send_bus.is_empty() {
                continue;
            }

            let bound_bus_id = match env.get(send_bus) {
                Some(RuntimeValue::NodeRef(id)) if self.nodes.contains_key(id) => id.clone(),
                _ => crate::evaluator::routing_graph::ensure_return_send_bus_provisioned(
                    send_bus,
                    &mut self.nodes,
                    &mut self.connections,
                ),
            };

            let send_lin = if is_muted {
                0.0
            } else {
                f64::from(audio_engine::fast_math::db_to_linear(send.gain_db as f32))
            };

            let send_id = format!("{target_id}_send_{send_bus}");
            let mut send_params = HashMap::new();
            send_params.insert(PARAM_GAIN.to_string(), serde_json::Value::from(send_lin));

            self.nodes.insert(
                send_id.clone(),
                AudioNodeConfig {
                    id: send_id.clone(),
                    module_type: MODULE_AMPLIFIER.to_string(),
                    params: send_params,
                },
            );
            self.explicitly_routed_sources.insert(send_id.clone());

            // Post-fader send taps from the strip output
            if !self
                .connections
                .iter()
                .any(|c| c.source_id == strip_id && c.target_id == send_id)
            {
                self.connections
                    .push(AudioConnection::audio(&strip_id, &send_id));
            }

            // Connect send to return bus / FX chain entry
            let return_root = crate::evaluator::routing_graph::find_root_generator(
                &bound_bus_id,
                &self.nodes,
                &self.connections,
            );
            let resolved_entry = if return_root == bound_bus_id {
                self.resolve_audio_chain_entry(&bound_bus_id, &send_id)
            } else {
                return_root
            };
            let target_sink = if self.nodes.contains_key(&resolved_entry) {
                resolved_entry.as_str()
            } else {
                bound_bus_id.as_str()
            };

            if !self
                .connections
                .iter()
                .any(|c| c.source_id == send_id && c.target_id == target_sink)
            {
                self.connections
                    .push(AudioConnection::audio(&send_id, target_sink));
            }
        }
    }

    /// Sets the master fader gain on `__automix` or via an interposed `__master_fader` stage.
    pub(crate) fn finalize_mix_master_gain(&mut self) {
        let Some(gain_db) = self.mix_master_gain_db else {
            return;
        };

        let lin = f64::from(audio_engine::fast_math::db_to_linear(gain_db as f32));
        if let Some(mixer) = self.nodes.get_mut("__automix") {
            mixer
                .params
                .insert("master_gain".to_string(), serde_json::json!(lin));
            return;
        }

        let mut terminals: alloc::vec::Vec<alloc::string::String> = self
            .connections
            .iter()
            .filter(|conn| !conn.is_modulation && is_terminal_node(&conn.target_id))
            .map(|conn| conn.target_id.clone())
            .collect();
        if terminals.is_empty() {
            terminals.extend(self.nodes.keys().filter(|k| is_terminal_node(k)).cloned());
        }
        terminals.sort();
        terminals.dedup();

        let single_terminal = terminals.len() == 1;
        for term in terminals {
            let fader_id = if term == NODE_MASTER || single_terminal {
                "__master_fader".to_string()
            } else {
                format!("__master_fader_{term}")
            };
            let mut params = HashMap::new();
            params.insert(PARAM_GAIN.to_string(), serde_json::json!(lin));

            self.nodes.insert(
                fader_id.clone(),
                AudioNodeConfig {
                    id: fader_id.clone(),
                    module_type: MODULE_AMPLIFIER.to_string(),
                    params,
                },
            );

            for conn in &mut self.connections {
                if conn.target_id == term && conn.source_id != fader_id && !conn.is_modulation {
                    conn.target_id.clone_from(&fader_id);
                }
            }

            self.connections
                .push(AudioConnection::audio(&fader_id, &term));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        compile, format_script,
        lens::{
            extract_document_lens,
            mix::{TrackMixMutation, materialize_and_update_mix},
        },
    };

    #[test]
    fn regression_muting_track_in_mix_block_never_emits_diagnostics_or_drops_bpm() {
        let dnb_script = "\
bpm: 174
root: F2
scale: #minor

chorus = Chorus(rate: 0.8hz, depth: 0.82, mix: 0.72)
sub = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.15)
lead = PolySynth(waveform: #saw, cutoff: 1450hz, res: 0.45, detune: 0.18, drive: 0.35, sustain: 0.88, gain: 1.25)
kick = Drum(#kick, punch: 0.85)
snare = Drum(#snare, snap: 0.40)
hat = Drum(#hat_closed)
lead > chorus

#intro 4bars {
    kick [x _ _ _  _ _ _ _  _ _ x _  _ _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat [x x x x  x x x x  x x x x  x x x x]
    sub [F1 _ _ _  F1 _ Ab1 _].vel(0.92)
    lead [F3 Ab3 C4 Eb4  C4 Ab3 F3 C3].vel(0.85)
}

#drop 4bars {
    kick [X _ _ _  _ _ _ _  _ _ X _  _ _ _ _]
    snare [_ _ _ _  X _ _ x  _ _ _ _  X _ x*2 x*4]
    hat [x o x o  x o x*2 _  x o x o  x o x*2 _]
    sub [F1 F1 Ab1 F1  Bb1 Bb1 C2 Eb2].vel(0.95)
    lead [F4 Eb4 C4 Ab3  Bb3 C4 Ab3 F3].vel(0.92)
}
";
        let initial_lens = extract_document_lens(dnb_script);
        assert_eq!(initial_lens.bpm, 174.0);
        assert!(initial_lens.diagnostics.is_empty(), "expected empty");

        let mut mutation = TrackMixMutation::mute(true);
        mutation.volume_db = Some(-3.5);
        mutation.color = Some(String::from("#FF5500"));

        let mutated = materialize_and_update_mix(dnb_script, "kick", &mutation, &initial_lens)
            .expect("materialize_and_update_mix should succeed");
        let formatted = format_script(&mutated);
        assert_eq!(
            format_script(&formatted),
            formatted,
            "tona_fmt must be idempotent after mix block mutation"
        );

        let compiled = compile(&formatted);
        assert!(
            compiled.diagnostics.is_empty(),
            "muting a track and setting color in mix block must emit 0 diagnostics, got: {:?}",
            compiled.diagnostics
        );
        let graph = compiled
            .graph
            .as_ref()
            .expect("compiled graph must be present after muting a track");
        assert!(
            (graph.bpm - 174.0).abs() < 1e-6,
            "BPM must stay at 174.0 (never drop to 128.0 / half-time), got {}",
            graph.bpm
        );
        assert!(
            (graph.loop_length_beats - 32.0).abs() < 1e-6,
            "loop_length_beats must stay at 32.0 beats when one track is muted, got {}",
            graph.loop_length_beats
        );

        let updated_lens = extract_document_lens(&formatted);
        assert_eq!(updated_lens.bpm, 174.0);
        assert!(updated_lens.diagnostics.is_empty(), "expected empty");
        assert!(
            updated_lens.mix_rows.iter().any(|r| r.target == "kick"
                && r.props
                    .iter()
                    .any(|p| matches!(p, crate::ast::MixProp::Mute { .. }))),
            "updated lens must report kick as muted in mix_rows"
        );
    }

    #[test]
    fn master_bus_alias_with_mix_block_reuses_single_master_bus_terminal() {
        let script = "\
bpm: 112
master = MasterBus(loudness_off: 1, balance_off: 1)
kick = Drum(#kick)
mix {
    kick -1.0db
}
#intro 2bars {
    kick [X _ X _] * 2
}
";
        let compiled = compile(script);
        assert!(compiled.diagnostics.is_empty(), "expected empty");
        let graph = compiled.graph.expect("compiled graph");
        let (serialized, name_map) =
            crate::audio_engine_bridge::compile_to_serialized_graph(&graph);
        let master_id = name_map.get("master").copied().expect("master node id");
        let out_id = name_map.get("out").copied().expect("out node id");
        assert_eq!(
            master_id, out_id,
            "declaring `master = MasterBus(...)` with `mix {{}}` must bind `out` to the same MasterBus node"
        );
        let master_bus_count = serialized
            .nodes
            .values()
            .filter(|n| n.module_type == "MasterBus")
            .count();
        assert_eq!(
            master_bus_count, 1,
            "serialized graph must contain exactly one MasterBus node"
        );
        let master_node = serialized.nodes.get(&out_id).expect("serialized MasterBus");
        assert_eq!(
            master_node.parameters.get("loudness_off").copied(),
            Some(1.0),
            "MasterBus terminal must preserve user-configured loudness_off: 1"
        );
    }

    #[test]
    fn master_fader_preserves_independent_routing_on_multi_output_graphs() {
        use hashbrown::HashMap;

        use crate::{
            evaluator::Evaluator,
            types::{
                AudioConnection, AudioNodeConfig,
                constants::{MODULE_MASTER_BUS, MODULE_POLY_SYNTH},
            },
        };

        let mut eval = Evaluator::new();
        for (id, mod_type) in [
            ("lead_a", MODULE_POLY_SYNTH),
            ("lead_b", MODULE_POLY_SYNTH),
            ("out", MODULE_MASTER_BUS),
            ("dac", MODULE_MASTER_BUS),
        ] {
            eval.nodes.insert(
                id.to_string(),
                AudioNodeConfig {
                    id: id.to_string(),
                    module_type: mod_type.to_string(),
                    params: HashMap::new(),
                },
            );
        }
        eval.connections
            .push(AudioConnection::audio("lead_a", "out"));
        eval.connections
            .push(AudioConnection::audio("lead_b", "dac"));
        eval.mix_master_gain_db = Some(-6.0);

        eval.finalize_mix_master_gain();

        let expected_lin = f64::from(audio_engine::fast_math::db_to_linear(-6.0_f32));
        let out_fader = eval
            .nodes
            .get("__master_fader")
            .expect("expected __master_fader for primary out terminal");
        let dac_fader = eval
            .nodes
            .get("__master_fader_dac")
            .expect("expected independent __master_fader_dac for secondary dac terminal");

        let out_gain = out_fader
            .params
            .get("gain")
            .and_then(serde_json::Value::as_f64)
            .expect("out fader gain");
        let dac_gain = dac_fader
            .params
            .get("gain")
            .and_then(serde_json::Value::as_f64)
            .expect("dac fader gain");
        assert!((out_gain - expected_lin).abs() < 1e-5);
        assert!((dac_gain - expected_lin).abs() < 1e-5);

        let has_edge = |src: &str, tgt: &str| {
            eval.connections
                .iter()
                .any(|c| !c.is_modulation && c.source_id == src && c.target_id == tgt)
        };
        assert!(
            has_edge("lead_a", "__master_fader") && has_edge("__master_fader", "out"),
            "lead_a must route exclusively through __master_fader -> out, connections: {:?}",
            eval.connections
        );
        assert!(
            has_edge("lead_b", "__master_fader_dac") && has_edge("__master_fader_dac", "dac"),
            "lead_b must route exclusively through __master_fader_dac -> dac, connections: {:?}",
            eval.connections
        );
        assert!(
            !has_edge("lead_b", "__master_fader") && !has_edge("lead_a", "__master_fader_dac"),
            "multi-output master faders must not cross-mix independent terminal sinks: {:?}",
            eval.connections
        );

        // Single-output compiled graph keeps the exact `__master_fader` node ID.
        let single_compiled = compile(
            "automix: off\nbpm: 120\nlead = Saw()\nlead > out\nmix {\n    master -6.0db\n}\n#a 1bar {\n    lead [C4 _ _ _]\n}\n",
        );
        assert!(single_compiled.diagnostics.is_empty(), "expected empty");
        let single_graph = single_compiled.graph.expect("single-output graph");
        assert!(single_graph.nodes.contains_key("__master_fader"));
    }
}
