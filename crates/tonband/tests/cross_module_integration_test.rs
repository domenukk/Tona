//! Cross-Module Integration Fidelity Tests (R4)
//!
//! These tests exercise multi-module signal chains through the **real graph
//! executor** (scheduler, wire routing, buffer management) via
//! `OfflineRenderContext`. Unlike the `signal_chain_fidelity_test.rs` tests
//! that manually chain `process_buffer` calls, these tests verify that the
//! full engine pipeline (topology layers, parallel dispatch, command queue)
//! correctly routes audio between modules.
//!
//! Coverage:
//!   1. Three-module signal chain via graph executor
//!   2. Realistic multi-module chains (synth, effects, dynamics)
//!   3. Parallel vs sequential determinism
//!   4. Graph rewiring mid-playback (no clicks/pops)
//!   5. Rapid rewiring stability (stress test)

#![cfg(feature = "all_modules")]

use tonband::{
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, NodeId, Transport},
    modules::{
        compressor::CompressorNode, delay::DelayNode, distortion::DistortionNode, eq::EqNode,
        filter_selection::FilterSelectionNode, limiter::LimiterNode, noise::NoiseNode,
        poly_synth::PolySynthNode, reverb::ReverbNode,
    },
    offline_renderer::OfflineRenderContext,
};

/// Injects a `NoteOn` event so that a `PolySynthNode` starts producing audio.
fn trigger_synth_note(
    sender: &tonband::offline_renderer::OfflineCommandSender,
    node: NodeId,
    note: u8,
) {
    sender
        .send(AudioCommand::InjectMidi(
            node,
            vec![tonband::events::TimedMidiEvent {
                timing: 0,
                event: tonband::events::MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: 100.0 / 127.0,
                },
            }],
        ))
        .unwrap();
}

/// Asserts every sample in `buf` is finite (no NaN / Inf).
fn assert_all_finite(buf: &[f32], label: &str) {
    for (i, &s) in buf.iter().enumerate() {
        assert!(
            s.is_finite(),
            "{label}: non-finite sample at index {i}: {s}"
        );
    }
}

/// Returns `true` when the buffer contains at least one sample whose absolute
/// value exceeds `threshold`.
fn has_signal(buf: &[f32], threshold: f32) -> bool {
    buf.iter().any(|&s| s.abs() > threshold)
}

/// Sets up transport to playing and designates a master output node.
fn start_playback(sender: &tonband::offline_renderer::OfflineCommandSender, master_node: NodeId) {
    sender
        .send(AudioCommand::SetMasterOutput(Some(master_node)))
        .unwrap();
    sender.send(AudioCommand::ForceRebuild).unwrap();
    sender
        .send(AudioCommand::UpdateTransport(Transport {
            playing: true,
            ..Default::default()
        }))
        .unwrap();
}

/// Verifies a 3-node chain (`PolySynth` → `Filter` → `Delay`) produces non-silent,
/// finite output when routed through the real graph executor.
#[test]
fn test_three_module_chain_via_graph_executor() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    // --- Spawn nodes ---
    let synth_id = NodeId::new();
    let filter_id = NodeId::new();
    let delay_id = NodeId::new();

    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(PolySynthNode::new(4)),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            filter_id,
            Box::new(FilterSelectionNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            delay_id,
            Box::new(DelayNode::default()),
        ))
        .unwrap();

    // --- Trigger notes ---
    trigger_synth_note(&sender, synth_id, 60);
    trigger_synth_note(&sender, synth_id, 64);
    trigger_synth_note(&sender, synth_id, 67);

    // --- Wiring: Synth → Filter → Delay ---
    let wires = vec![
        RenderWire {
            source: synth_id,
            source_port: 0,
            target: filter_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: filter_id,
            source_port: 0,
            target: delay_id,
            target_port: 0,
            feedback: false,
        },
    ];

    let execution_order = vec![
        vec![ExecutionUnit::Node(synth_id)],
        vec![ExecutionUnit::Node(filter_id)],
        vec![ExecutionUnit::Node(delay_id)],
    ];

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires,
            execution_order,
            definitions: Vec::new(),
        })
        .unwrap();

    // Delay is the last node → master output
    start_playback(&sender, delay_id);

    // --- Render several blocks ---
    let num_blocks = 8;
    let block_duration = 0.05; // 50 ms
    let sample_rate = 44_100.0_f64;
    let channels = 2_usize;
    let expected_samples_per_block = (block_duration * sample_rate).ceil() as usize * channels;

    let mut all_output: Vec<f32> = Vec::new();
    for _ in 0..num_blocks {
        let buffer = ctx.render(block_duration, |_| {});
        assert_all_finite(&buffer, "three_module_chain");
        assert_eq!(
            buffer.len(),
            expected_samples_per_block,
            "Output length mismatch"
        );
        all_output.extend_from_slice(&buffer);
    }

    // The synth is triggered → chain should produce non-silent output.
    assert!(
        has_signal(&all_output, 1e-6),
        "Three-module chain output is completely silent"
    );
}

/// Builds a linear chain of nodes via the graph executor, designates the
/// last node as master output, and returns the rendered buffer.
fn build_and_render_chain(
    nodes: Vec<(NodeId, Box<dyn tonband::graph::GraphNode>)>,
    pre_commands: impl FnOnce(&tonband::offline_renderer::OfflineCommandSender),
    blocks: usize,
    block_duration: f64,
) -> Vec<f32> {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    // Spawn all chain nodes
    let mut node_ids = Vec::new();
    for (id, node) in nodes {
        sender.send(AudioCommand::SpawnNode(id, node)).unwrap();
        node_ids.push(id);
    }

    // Pre-commands (e.g. trigger notes)
    pre_commands(&sender);

    // Build wiring: linear chain
    let mut wires = Vec::new();
    for i in 0..node_ids.len().saturating_sub(1) {
        wires.push(RenderWire {
            source: node_ids[i],
            source_port: 0,
            target: node_ids[i + 1],
            target_port: 0,
            feedback: false,
        });
    }

    // Execution order: one node per layer (strict sequential topology)
    let execution_order: Vec<Vec<ExecutionUnit>> = node_ids
        .iter()
        .map(|&id| vec![ExecutionUnit::Node(id)])
        .collect();

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires,
            execution_order,
            definitions: Vec::new(),
        })
        .unwrap();

    // Last node in chain is master output
    let master = *node_ids.last().expect("chain must have at least one node");
    start_playback(&sender, master);

    let mut output = Vec::new();
    for _ in 0..blocks {
        let buf = ctx.render(block_duration, |_| {});
        output.extend_from_slice(&buf);
    }
    output
}

/// Basic synth chain: `PolySynth` → Filter → Delay → Output.
#[test]
fn test_realistic_chain_basic_synth() {
    let synth_id = NodeId::new();
    let filter_id = NodeId::new();
    let delay_id = NodeId::new();

    let output = build_and_render_chain(
        vec![
            (synth_id, Box::new(PolySynthNode::new(4))),
            (filter_id, Box::new(FilterSelectionNode::default())),
            (delay_id, Box::new(DelayNode::default())),
        ],
        |sender| {
            trigger_synth_note(sender, synth_id, 60);
            trigger_synth_note(sender, synth_id, 67);
        },
        8,
        0.05,
    );

    assert_all_finite(&output, "basic_synth_chain");
    assert!(
        has_signal(&output, 1e-6),
        "Basic synth chain produced silent output"
    );
}

/// Effects chain: `PolySynth` → Distortion → Reverb → Limiter → Output.
#[test]
fn test_realistic_chain_effects() {
    let synth_id = NodeId::new();
    let dist_id = NodeId::new();
    let reverb_id = NodeId::new();
    let limiter_id = NodeId::new();

    let output = build_and_render_chain(
        vec![
            (synth_id, Box::new(PolySynthNode::new(4))),
            (dist_id, Box::new(DistortionNode::default())),
            (reverb_id, Box::new(ReverbNode::default())),
            (limiter_id, Box::new(LimiterNode::default())),
        ],
        |sender| {
            trigger_synth_note(sender, synth_id, 48);
            trigger_synth_note(sender, synth_id, 55);
        },
        8,
        0.05,
    );

    assert_all_finite(&output, "effects_chain");
    assert!(
        has_signal(&output, 1e-6),
        "Effects chain produced silent output"
    );
}

/// Dynamics chain: Noise → Compressor → EQ → Output.
#[test]
fn test_realistic_chain_dynamics() {
    let noise_id = NodeId::new();
    let comp_id = NodeId::new();
    let eq_id = NodeId::new();

    let output = build_and_render_chain(
        vec![
            (noise_id, Box::new(NoiseNode::default())),
            (comp_id, Box::new(CompressorNode::default())),
            (eq_id, Box::new(EqNode::default())),
        ],
        |_sender| {
            // NoiseNode generates signal without MIDI
        },
        8,
        0.05,
    );

    assert_all_finite(&output, "dynamics_chain");
    assert!(
        has_signal(&output, 1e-6),
        "Dynamics chain produced silent output"
    );
}

/// Parallel and sequential renders of the same topology must produce
/// identical output (per-node buffers eliminate shared mutable state).
#[test]
fn test_parallel_vs_sequential_determinism() {
    // We need a graph that has enough weight per layer to trigger parallel
    // execution (MIN_WEIGHT_FOR_PARALLEL_LAYER = 16). Use multiple synths in
    // the same layer, all wiring to a single output node.
    let render = |parallel: bool| -> Vec<f32> {
        let mut ctx = OfflineRenderContext::new(44_100.0, 2);
        ctx.state.parallel_enabled = parallel;
        let sender = ctx.command_sender();

        // 4 synths in the first layer → weight should exceed threshold
        let mut synth_ids = Vec::new();
        let mut layer0 = Vec::new();
        for i in 0..4 {
            let id = NodeId::new();
            sender
                .send(AudioCommand::SpawnNode(id, Box::new(PolySynthNode::new(8))))
                .unwrap();
            // Trigger the same notes so both runs produce identical input
            for note in [60u8, 64, 67, 72] {
                sender
                    .send(AudioCommand::InjectMidi(
                        id,
                        vec![tonband::events::TimedMidiEvent {
                            timing: 0,
                            event: tonband::events::MidiEvent::NoteOn {
                                channel: 0,
                                note: note + i as u8,
                                velocity: 80.0 / 127.0,
                            },
                        }],
                    ))
                    .unwrap();
            }
            synth_ids.push(id);
            layer0.push(ExecutionUnit::Node(id));
        }

        // Verify determinism of the first synth's output across execution modes.
        let master_id = synth_ids[0];

        // Independent generators in one layer to trigger parallel dispatch.
        sender
            .send(AudioCommand::UpdateTopology {
                modulations: vec![],
                wires: vec![],
                execution_order: vec![layer0],
                definitions: Vec::new(),
            })
            .unwrap();

        start_playback(&sender, master_id);

        let mut output = Vec::new();
        for _ in 0..6 {
            output.extend_from_slice(&ctx.render(0.05, |_| {}));
        }
        output
    };

    let sequential = render(false);
    let parallel = render(true);

    assert_eq!(
        sequential.len(),
        parallel.len(),
        "Output lengths differ: sequential={} vs parallel={}",
        sequential.len(),
        parallel.len()
    );

    // Ensure neither run was trivially silent (both should produce signal).
    assert!(
        has_signal(&sequential, 1e-6),
        "Sequential output is completely silent — determinism test is vacuous"
    );
    assert!(
        has_signal(&parallel, 1e-6),
        "Parallel output is completely silent — determinism test is vacuous"
    );

    // With per-node buffers and deterministic scheduling, outputs should match.
    // Allow a very small epsilon for potential floating-point reordering.
    let max_diff: f32 = sequential
        .iter()
        .zip(parallel.iter())
        .map(|(&s, &p)| (s - p).abs())
        .fold(0.0_f32, f32::max);

    assert!(
        max_diff < 1e-4,
        "Parallel vs sequential output differs by {max_diff} (expected near-identical)"
    );
}

/// Inserts a Filter mid-playback via `UpdateTopology` and verifies no
/// clicks/pops at the transition and that signal resumes afterward.
#[test]
fn test_graph_rewiring_mid_playback() {
    let mut ctx = OfflineRenderContext::new(48_000.0, 2);
    let sender = ctx.command_sender();

    let synth_id = NodeId::new();

    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(PolySynthNode::new(4)),
        ))
        .unwrap();

    // Trigger a sustained note (sine-like, smooth)
    trigger_synth_note(&sender, synth_id, 60);

    // Initial topology: Synth only (it is the master output)
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(synth_id)]],
            definitions: Vec::new(),
        })
        .unwrap();

    start_playback(&sender, synth_id);

    // --- Phase 1: Render before rewiring ---
    let out_before = ctx.render(0.1, |_| {});
    assert_all_finite(&out_before, "rewiring_before");
    assert!(
        has_signal(&out_before, 1e-6),
        "Output before rewiring is silent"
    );

    // --- Rewire: insert Filter after Synth; Filter becomes new master output ---
    let filter_id = NodeId::new();
    sender
        .send(AudioCommand::SpawnNode(
            filter_id,
            Box::new(FilterSelectionNode::default()),
        ))
        .unwrap();

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: synth_id,
                source_port: 0,
                target: filter_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(synth_id)],
                vec![ExecutionUnit::Node(filter_id)],
            ],
            definitions: Vec::new(),
        })
        .unwrap();

    // Update master output to filter
    sender
        .send(AudioCommand::SetMasterOutput(Some(filter_id)))
        .unwrap();

    // --- Phase 2: Render immediately after rewiring ---
    let out_after = ctx.render(0.1, |_| {});
    assert_all_finite(&out_after, "rewiring_after");

    // Max sample-to-sample delta at the rewiring boundary must stay low.
    let mut max_delta = 0.0_f32;
    if !out_after.is_empty() {
        let prev = out_before.last().copied().unwrap_or(0.0);
        // Check the first few samples of the post-rewiring block
        let check_len = out_after.len().min(256);
        let mut running = prev;
        for &s in &out_after[..check_len] {
            let d = (s - running).abs();
            if d > max_delta {
                max_delta = d;
            }
            running = s;
        }
    }
    assert!(
        max_delta < 0.5,
        "Rewiring produced a click/pop: max sample delta = {max_delta}"
    );

    // Verify output resumes after rewiring.
    let mut post_rewire_signal = false;
    for _ in 0..4 {
        let buf = ctx.render(0.05, |_| {});
        assert_all_finite(&buf, "post_rewiring");
        if has_signal(&buf, 1e-6) {
            post_rewire_signal = true;
        }
    }
    assert!(
        post_rewire_signal,
        "Output did not resume after graph rewiring"
    );
}

/// Stress-tests rapid topology changes (add/remove nodes between renders)
/// to verify no panics or NaN output.
#[test]
fn test_rapid_rewiring_stability() {
    let mut ctx = OfflineRenderContext::new(44_100.0, 2);
    let sender = ctx.command_sender();

    // Base node: an oscillator-style synth
    let synth_id = NodeId::new();

    sender
        .send(AudioCommand::SpawnNode(
            synth_id,
            Box::new(PolySynthNode::new(4)),
        ))
        .unwrap();

    trigger_synth_note(&sender, synth_id, 60);
    trigger_synth_note(&sender, synth_id, 64);

    // Initial simple topology: synth as master output
    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(synth_id)]],
            definitions: Vec::new(),
        })
        .unwrap();

    start_playback(&sender, synth_id);

    // Initial render to establish audio
    let buf = ctx.render(0.05, |_| {});
    assert_all_finite(&buf, "rapid_rewiring_initial");

    // Track dynamically added FX nodes
    let mut fx_nodes: Vec<NodeId> = Vec::new();

    // 20 iterations of rapid topology changes
    for i in 0..20 {
        // Every other iteration: add a new FX node
        if i % 2 == 0 {
            let fx_id = NodeId::new();
            let node: Box<dyn tonband::graph::GraphNode> = match i % 6 {
                2 => Box::new(DelayNode::default()),
                4 => Box::new(ReverbNode::default()),
                _ => Box::new(FilterSelectionNode::default()),
            };
            sender.send(AudioCommand::SpawnNode(fx_id, node)).unwrap();
            fx_nodes.push(fx_id);
        }

        // Every 5th iteration and when we have nodes: remove the oldest FX
        if i % 5 == 0 && fx_nodes.len() > 2 {
            let removed = fx_nodes.remove(0);
            sender.send(AudioCommand::DespawnNode(removed)).unwrap();
        }

        // Rebuild topology with current set of FX nodes
        let mut wires = Vec::new();
        let mut exec_order = Vec::new();

        // Synth in first layer
        exec_order.push(vec![ExecutionUnit::Node(synth_id)]);

        // Build the chain and determine master output
        let current_master = if fx_nodes.is_empty() {
            // Direct: synth is master output
            synth_id
        } else {
            // Chain: Synth → FX[0] → FX[1] → ... (last FX is master output)
            wires.push(RenderWire {
                source: synth_id,
                source_port: 0,
                target: fx_nodes[0],
                target_port: 0,
                feedback: false,
            });
            for w in 0..fx_nodes.len().saturating_sub(1) {
                wires.push(RenderWire {
                    source: fx_nodes[w],
                    source_port: 0,
                    target: fx_nodes[w + 1],
                    target_port: 0,
                    feedback: false,
                });
            }

            // FX nodes in the middle layers (one per layer for deterministic ordering)
            for &fx_id in &fx_nodes {
                exec_order.push(vec![ExecutionUnit::Node(fx_id)]);
            }

            *fx_nodes.last().unwrap()
        };

        sender
            .send(AudioCommand::UpdateTopology {
                modulations: vec![],
                wires,
                execution_order: exec_order,
                definitions: Vec::new(),
            })
            .unwrap();

        // Update master output to the current tail of the chain
        sender
            .send(AudioCommand::SetMasterOutput(Some(current_master)))
            .unwrap();

        // Render a short block after each topology change
        let buf = ctx.render(0.02, |_| {});
        assert_all_finite(&buf, &format!("rapid_rewiring_iteration_{i}"));
    }

    // Final render to make sure the engine is still stable
    for block in 0..4 {
        let buf = ctx.render(0.05, |_| {});
        assert_all_finite(&buf, &format!("rapid_rewiring_final_{block}"));
    }
}
