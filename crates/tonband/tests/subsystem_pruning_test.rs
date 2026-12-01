use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use tonband::{
    NodeSubsystemRole, RenderSubsystemMask,
    commands::{AudioCommand, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, ExecutionUnit, GraphNode, NodeDefinition,
        NodeId, PortDefinition, ProcessContext,
    },
    modules::{midi_output::MidiOutputNode, oscillator::OscillatorNode},
    offline_renderer::OfflineRenderContext,
};

#[derive(Debug)]
struct CountingRoleNode {
    role: NodeSubsystemRole,
    bypassed: bool,
    process_calls: Arc<AtomicUsize>,
    gain: f32,
}

impl CountingRoleNode {
    const fn new(role: NodeSubsystemRole, process_calls: Arc<AtomicUsize>, gain: f32) -> Self {
        Self {
            role,
            bypassed: false,
            process_calls,
            gain,
        }
    }
}

impl GraphNode for CountingRoleNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "CountingRoleNode".into(),
            inputs: vec![PortDefinition::new(
                "in",
                vec![DataType::Audio],
                tonband::graph::PortType::Optional,
                "Audio in",
            )],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                tonband::graph::PortType::Optional,
                "Audio out",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) -> DataBatch {
        self.process_calls.fetch_add(1, Ordering::Relaxed);
        let mut out = pool.get_data_batch(1);
        let mut iter = inputs.into_inner().into_iter();
        if let Some(DataValue::Audio(in_buf)) = iter.next() {
            for extra in iter {
                extra.recycle(pool);
            }
            if (self.gain - 1.0).abs() < f32::EPSILON {
                out.push(DataValue::Audio(in_buf));
            } else {
                let mut scaled = in_buf.clone_with_pool(pool);
                for sample in scaled.as_raw_mut().iter_mut() {
                    *sample *= self.gain;
                }
                in_buf.recycle(pool);
                out.push(DataValue::Audio(scaled));
            }
        } else {
            for extra in iter {
                extra.recycle(pool);
            }
            let mut gen_buf = pool.get_audio_buffer(frames, context.channels.max(1));
            gen_buf.as_raw_mut().fill(0.25 * self.gain);
            out.push(DataValue::Audio(gen_buf));
        }
        out
    }

    fn reset(&mut self) {}

    fn is_generator(&self) -> bool {
        true
    }

    fn subsystem_role(&self) -> NodeSubsystemRole {
        self.role
    }

    fn is_bypassed(&self) -> bool {
        self.bypassed
    }

    fn set_bypass(&mut self, bypassed: bool) {
        self.bypassed = bypassed;
    }
}

#[test]
fn test_headless_audio_only_prunes_video_and_external_subgraphs() {
    let mut ctx = OfflineRenderContext::new(48_000.0, 2)
        .with_subsystem_mask(RenderSubsystemMask::HEADLESS_AUDIO_ONLY);

    let osc_id = NodeId::new();
    let audio_fx_id = NodeId::new();
    let master_id = NodeId::new();

    let video_src_id = NodeId::new();
    let video_fx_id = NodeId::new();
    let video_sink_id = NodeId::new();

    let ext_src_id = NodeId::new();
    let midi_out_id = NodeId::new();

    let ui_src_id = NodeId::new();
    let vis_id = NodeId::new();

    let audio_fx_calls = Arc::new(AtomicUsize::new(0));
    let master_calls = Arc::new(AtomicUsize::new(0));
    let video_src_calls = Arc::new(AtomicUsize::new(0));
    let video_fx_calls = Arc::new(AtomicUsize::new(0));
    let video_sink_calls = Arc::new(AtomicUsize::new(0));
    let ext_src_calls = Arc::new(AtomicUsize::new(0));
    let ui_src_calls = Arc::new(AtomicUsize::new(0));
    let vis_calls = Arc::new(AtomicUsize::new(0));

    let sender = ctx.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            osc_id,
            Box::new(OscillatorNode::default()),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            audio_fx_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::PureProcessor,
                audio_fx_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            master_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::AudioSink,
                master_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();

    // Exclusive video subgraph: video_src -> video_fx -> video_sink
    sender
        .send(AudioCommand::SpawnNode(
            video_src_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::PureProcessor,
                video_src_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            video_fx_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::PureProcessor,
                video_fx_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            video_sink_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::VideoSink,
                video_sink_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();

    // Exclusive external signal subgraph: ext_src -> midi_out
    sender
        .send(AudioCommand::SpawnNode(
            ext_src_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::PureProcessor,
                ext_src_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            midi_out_id,
            Box::new(MidiOutputNode::default()),
        ))
        .unwrap();

    // Exclusive UI telemetry subgraph: ui_src -> visualizer
    sender
        .send(AudioCommand::SpawnNode(
            ui_src_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::PureProcessor,
                ui_src_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            vis_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::UiTelemetrySink,
                vis_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(master_id)))
        .unwrap();

    let wires = vec![
        RenderWire {
            source: osc_id,
            source_port: 0,
            target: audio_fx_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: audio_fx_id,
            source_port: 0,
            target: master_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: video_src_id,
            source_port: 0,
            target: video_fx_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: video_fx_id,
            source_port: 0,
            target: video_sink_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: ext_src_id,
            source_port: 0,
            target: midi_out_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: ui_src_id,
            source_port: 0,
            target: vis_id,
            target_port: 0,
            feedback: false,
        },
    ];

    sender
        .send(AudioCommand::UpdateTopology {
            wires,
            execution_order: vec![
                vec![
                    ExecutionUnit::Node(osc_id),
                    ExecutionUnit::Node(video_src_id),
                    ExecutionUnit::Node(ext_src_id),
                    ExecutionUnit::Node(ui_src_id),
                ],
                vec![
                    ExecutionUnit::Node(audio_fx_id),
                    ExecutionUnit::Node(video_fx_id),
                    ExecutionUnit::Node(midi_out_id),
                    ExecutionUnit::Node(vis_id),
                ],
                vec![
                    ExecutionUnit::Node(master_id),
                    ExecutionUnit::Node(video_sink_id),
                ],
            ],
            definitions: vec![],
            modulations: vec![],
        })
        .unwrap();

    let samples = ctx.render(0.05, |_| {});
    assert_ne!(samples.len(), 0);

    assert!(
        audio_fx_calls.load(Ordering::Relaxed) > 0,
        "Active audio FX node must execute during HEADLESS_AUDIO_ONLY render"
    );
    assert!(
        master_calls.load(Ordering::Relaxed) > 0,
        "Master AudioSink node must execute during HEADLESS_AUDIO_ONLY render"
    );
    assert_eq!(
        video_src_calls.load(Ordering::Relaxed),
        0,
        "Upstream video_src node must be pruned in HEADLESS_AUDIO_ONLY mode"
    );
    assert_eq!(
        video_fx_calls.load(Ordering::Relaxed),
        0,
        "Upstream video_fx node must be pruned in HEADLESS_AUDIO_ONLY mode"
    );
    assert_eq!(
        video_sink_calls.load(Ordering::Relaxed),
        0,
        "VideoSink node must be pruned in HEADLESS_AUDIO_ONLY mode"
    );
    assert_eq!(
        ext_src_calls.load(Ordering::Relaxed),
        0,
        "Upstream ext_src feeding MidiOutputNode must be pruned in HEADLESS_AUDIO_ONLY mode"
    );
    assert_eq!(
        ui_src_calls.load(Ordering::Relaxed),
        0,
        "Upstream ui_src feeding UiTelemetrySink must be pruned in HEADLESS_AUDIO_ONLY mode"
    );
    assert_eq!(
        vis_calls.load(Ordering::Relaxed),
        0,
        "UiTelemetrySink node must be pruned in HEADLESS_AUDIO_ONLY mode"
    );

    let active = ctx
        .state
        .active_nodes
        .as_ref()
        .expect("active_nodes bitmask must be populated when subsystems are masked");
    assert!(active[ctx.state.node_id_to_dense[&osc_id]]);
    assert!(active[ctx.state.node_id_to_dense[&audio_fx_id]]);
    assert!(active[ctx.state.node_id_to_dense[&master_id]]);
    assert!(!active[ctx.state.node_id_to_dense[&video_src_id]]);
    assert!(!active[ctx.state.node_id_to_dense[&video_fx_id]]);
    assert!(!active[ctx.state.node_id_to_dense[&video_sink_id]]);
    assert!(!active[ctx.state.node_id_to_dense[&ext_src_id]]);
    assert!(!active[ctx.state.node_id_to_dense[&midi_out_id]]);
    assert!(!active[ctx.state.node_id_to_dense[&ui_src_id]]);
    assert!(!active[ctx.state.node_id_to_dense[&vis_id]]);
}

#[test]
fn test_inline_visualizer_and_osc_tap_zero_copy_bypass_when_disabled() {
    let mut ctx = OfflineRenderContext::new(48_000.0, 2)
        .with_subsystem_mask(RenderSubsystemMask::HEADLESS_AUDIO_ONLY);

    let src_id = NodeId::new();
    let inline_vis_id = NodeId::new();
    let inline_ext_id = NodeId::new();
    let inline_video_id = NodeId::new();
    let sink_id = NodeId::new();

    let src_calls = Arc::new(AtomicUsize::new(0));
    let vis_calls = Arc::new(AtomicUsize::new(0));
    let ext_calls = Arc::new(AtomicUsize::new(0));
    let video_calls = Arc::new(AtomicUsize::new(0));
    let sink_calls = Arc::new(AtomicUsize::new(0));

    let sender = ctx.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            src_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::PureProcessor,
                src_calls.clone(),
                2.0,
            )),
        ))
        .unwrap();
    // If any of these inline taps actually ran process_buffer, they would multiply the signal by 0.0!
    // Because their subsystems are disabled, zero-copy passthrough must bypass them untouched.
    sender
        .send(AudioCommand::SpawnNode(
            inline_vis_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::UiTelemetrySink,
                vis_calls.clone(),
                0.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            inline_ext_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::ExternalSignalSink,
                ext_calls.clone(),
                0.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            inline_video_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::VideoSink,
                video_calls.clone(),
                0.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            sink_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::AudioSink,
                sink_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();

    sender
        .send(AudioCommand::SetMasterOutput(Some(sink_id)))
        .unwrap();

    let wires = vec![
        RenderWire {
            source: src_id,
            source_port: 0,
            target: inline_vis_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: inline_vis_id,
            source_port: 0,
            target: inline_ext_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: inline_ext_id,
            source_port: 0,
            target: inline_video_id,
            target_port: 0,
            feedback: false,
        },
        RenderWire {
            source: inline_video_id,
            source_port: 0,
            target: sink_id,
            target_port: 0,
            feedback: false,
        },
    ];

    sender
        .send(AudioCommand::UpdateTopology {
            wires,
            execution_order: vec![
                vec![ExecutionUnit::Node(src_id)],
                vec![ExecutionUnit::Node(inline_vis_id)],
                vec![ExecutionUnit::Node(inline_ext_id)],
                vec![ExecutionUnit::Node(inline_video_id)],
                vec![ExecutionUnit::Node(sink_id)],
            ],
            definitions: vec![],
            modulations: vec![],
        })
        .unwrap();

    let output = ctx.render(0.02, |_| {});
    assert!(src_calls.load(Ordering::Relaxed) > 0);
    assert!(sink_calls.load(Ordering::Relaxed) > 0);
    assert_eq!(
        vis_calls.load(Ordering::Relaxed),
        0,
        "Inline UiTelemetrySink must be zero-copy bypassed without calling process_buffer"
    );
    assert_eq!(
        ext_calls.load(Ordering::Relaxed),
        0,
        "Inline ExternalSignalSink must be zero-copy bypassed without calling process_buffer"
    );
    assert_eq!(
        video_calls.load(Ordering::Relaxed),
        0,
        "Inline VideoSink must be zero-copy bypassed without calling process_buffer"
    );

    // Verify that the 0.25 * 2.0 = 0.50 DC signal passed straight through all 3 disabled inline taps to master output
    let max_sample = output.iter().copied().fold(0.0_f32, f32::max);
    assert!(
        (max_sample - 0.50).abs() < 1e-5,
        "Expected unaltered passthrough amplitude 0.50, got {max_sample}"
    );
}

#[test]
fn test_dynamic_set_subsystem_mask_and_node_bypass_recomputes_reachability() {
    let mut ctx = OfflineRenderContext::new(48_000.0, 2)
        .with_subsystem_mask(RenderSubsystemMask::HEADLESS_AUDIO_ONLY);

    let audio_id = NodeId::new();
    let video_src_id = NodeId::new();
    let video_sink_id = NodeId::new();

    let audio_calls = Arc::new(AtomicUsize::new(0));
    let video_src_calls = Arc::new(AtomicUsize::new(0));
    let video_sink_calls = Arc::new(AtomicUsize::new(0));

    let sender = ctx.command_sender();
    sender
        .send(AudioCommand::SpawnNode(
            audio_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::AudioSink,
                audio_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            video_src_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::PureProcessor,
                video_src_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SpawnNode(
            video_sink_id,
            Box::new(CountingRoleNode::new(
                NodeSubsystemRole::VideoSink,
                video_sink_calls.clone(),
                1.0,
            )),
        ))
        .unwrap();
    sender
        .send(AudioCommand::SetMasterOutput(Some(audio_id)))
        .unwrap();

    sender
        .send(AudioCommand::UpdateTopology {
            wires: vec![RenderWire {
                source: video_src_id,
                source_port: 0,
                target: video_sink_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![
                    ExecutionUnit::Node(audio_id),
                    ExecutionUnit::Node(video_src_id),
                ],
                vec![ExecutionUnit::Node(video_sink_id)],
            ],
            definitions: vec![],
            modulations: vec![],
        })
        .unwrap();

    // Phase 1: HEADLESS_AUDIO_ONLY -> video subgraph pruned
    ctx.render(0.01, |_| {});
    assert!(audio_calls.load(Ordering::Relaxed) > 0);
    assert_eq!(video_src_calls.load(Ordering::Relaxed), 0);
    assert_eq!(video_sink_calls.load(Ordering::Relaxed), 0);

    // Phase 2: Dynamically enable VIDEO_OUT via AudioCommand::SetSubsystemMask
    sender
        .send(AudioCommand::SetSubsystemMask(
            RenderSubsystemMask::OFFLINE_AUDIO_VIDEO,
        ))
        .unwrap();
    ctx.render(0.01, |_| {});
    let v_src_after_enable = video_src_calls.load(Ordering::Relaxed);
    let v_sink_after_enable = video_sink_calls.load(Ordering::Relaxed);
    assert!(
        v_src_after_enable > 0 && v_sink_after_enable > 0,
        "Enabling VIDEO_OUT must activate both video_sink and its upstream video_src"
    );

    // Phase 3: Dynamically bypass the terminal video_sink -> upstream video_src must also be pruned!
    sender
        .send(AudioCommand::SetNodeBypass(video_sink_id, true))
        .unwrap();
    ctx.render(0.01, |_| {});
    assert_eq!(
        video_src_calls.load(Ordering::Relaxed),
        v_src_after_enable,
        "Bypassing terminal VideoSink must prune its exclusive upstream video_src node"
    );
    assert_eq!(
        video_sink_calls.load(Ordering::Relaxed),
        v_sink_after_enable,
        "Bypassed terminal VideoSink must not execute"
    );

    // Phase 4: Un-bypass terminal video_sink -> both resume executing
    sender
        .send(AudioCommand::SetNodeBypass(video_sink_id, false))
        .unwrap();
    ctx.render(0.01, |_| {});
    assert!(
        video_src_calls.load(Ordering::Relaxed) > v_src_after_enable,
        "Un-bypassing VideoSink must re-activate upstream video_src"
    );
    assert!(
        video_sink_calls.load(Ordering::Relaxed) > v_sink_after_enable,
        "Un-bypassing VideoSink must resume VideoSink execution"
    );
}
