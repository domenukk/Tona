//! Integration and regression verification tests for:
//! - `F6.2`: Automatic PDC refresh on runtime node latency changes (`UpdateParam` and control-port updates
//!   on `CompressorNode` `lookahead` and `SaturationNode` `oversample`).
//! - `F3.5`: `CompressorNode` click-free `lookahead` changes and continuous delay-line writing across
//!   `lookahead = 0` and `sc_listen` toggles.

use tonband::{
    AudioThreadState,
    commands::{AudioCommand, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, ExecutionUnit, GraphNode, NodeDefinition,
        NodeId, PortDefinition, PortType, ProcessContext,
    },
    modules::{
        compressor::{CompressorNode, PARAM_LOOKAHEAD, PARAM_RATIO, PARAM_SC_LISTEN, PARAM_THRESH},
        mixer::{MixerNode, MixerState},
        mult::MultNode,
        saturation::SaturationNode,
    },
};

/// Periodic impulse train generator that emits a unit impulse (`1.0`) every `period_frames` frames.
#[derive(Debug)]
struct PeriodicImpulseNode {
    period_frames: usize,
    frame_counter: usize,
}

impl PeriodicImpulseNode {
    const fn new(period_frames: usize) -> Self {
        Self {
            period_frames,
            frame_counter: 0,
        }
    }
}

impl GraphNode for PeriodicImpulseNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "PeriodicImpulse".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let channels = ctx.channels.max(1);
        let mut out = pool.get_audio_buffer(frames, channels);
        let raw = out.as_raw_mut();
        raw.fill(0.0);
        for f in 0..frames {
            if self.frame_counter.is_multiple_of(self.period_frames) {
                for ch in 0..channels {
                    raw[f * channels + ch] = 0.5;
                }
            }
            self.frame_counter += 1;
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        inputs.return_to_pool(pool);
        batch
    }
}

/// Helper to run one block on `AudioThreadState` after queuing any pending commands.
fn process_block_with_commands(
    state: &mut AudioThreadState,
    commands: Vec<AudioCommand>,
    frames: usize,
    channels: usize,
) -> Vec<f32> {
    let (tx, rx) = crossbeam_channel::unbounded();
    for cmd in commands {
        tx.send(cmd).expect("send command");
    }
    let mut output = vec![0.0f32; frames * channels];
    state.process(&mut output, None, &rx);
    output
}

#[test]
fn test_f6_2_pdc_refreshes_on_compressor_lookahead_update_param() {
    let sr = 48_000.0;
    let channels = 1;
    let block_frames = 512;
    let mut state = AudioThreadState::new(channels, sr);

    let imp_id = NodeId::new();
    let mult_id = NodeId::new();
    let comp_id = NodeId::new();
    let mixer_id = NodeId::new();

    let mut comp = CompressorNode::default();
    comp.activate(sr, block_frames);
    comp.set_parameter(PARAM_THRESH, DataValue::Control(0.0));
    comp.set_parameter(PARAM_RATIO, DataValue::Control(1.0));
    comp.set_parameter(PARAM_LOOKAHEAD, DataValue::Control(0.0));

    let mut mixer = MixerNode::default();
    mixer.apply_state(&MixerState {
        channels: 2,
        gains: vec![1.0, 1.0],
        master_gain: 1.0,
        ..Default::default()
    });
    let mixer_def = mixer.definition();
    let in0_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in0")
        .expect("Mixer in0 port");
    let in1_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in1")
        .expect("Mixer in1 port");

    let setup_cmds = vec![
        AudioCommand::SpawnNode(imp_id, Box::new(PeriodicImpulseNode::new(block_frames))),
        AudioCommand::SpawnNode(mult_id, Box::new(MultNode::default())),
        AudioCommand::SpawnNode(comp_id, Box::new(comp)),
        AudioCommand::SpawnNode(mixer_id, Box::new(mixer)),
        AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: imp_id,
                    source_port: 0,
                    target: mult_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: mult_id,
                    source_port: 0,
                    target: comp_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: comp_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: in0_port,
                    feedback: false,
                },
                RenderWire {
                    source: mult_id,
                    source_port: 1,
                    target: mixer_id,
                    target_port: in1_port,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(imp_id)],
                vec![ExecutionUnit::Node(mult_id)],
                vec![ExecutionUnit::Node(comp_id)],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: vec![],
        },
        AudioCommand::SetMasterOutput(Some(mixer_id)),
    ];

    // Block 0: lookahead = 0.0 ms -> both branches arrive at frame 0 with summed peak ~1.0 (2 * 0.5).
    let out_block0 = process_block_with_commands(&mut state, setup_cmds, block_frames, channels);
    assert!(
        (out_block0[0] - 1.0).abs() < 0.02,
        "Block 0 (lookahead=0ms) expected summed peak ~1.0 at sample 0, got {}",
        out_block0[0]
    );

    // Send UpdateParam(comp_id, "lookahead", 5.0) (240 samples at 48 kHz) without a topology rebuild.
    let out_block1 = process_block_with_commands(
        &mut state,
        vec![AudioCommand::UpdateParam(
            comp_id,
            PARAM_LOOKAHEAD.into(),
            5.0,
        )],
        block_frames,
        channels,
    );

    // Expected latency at 48 kHz for 5.0 ms is 240 samples.
    let expected_lag = 240usize;
    let peak_at_240 = out_block1[expected_lag];
    let non_zero_peaks: Vec<(usize, f32)> = out_block1
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, v)| v.abs() > 0.05)
        .collect();

    assert_eq!(
        non_zero_peaks.len(),
        1,
        "Expected exactly 1 aligned impulse peak after UpdateParam(lookahead=5.0ms), found peaks: {non_zero_peaks:?}"
    );
    assert_eq!(
        non_zero_peaks[0].0, expected_lag,
        "Impulse peak must land at sample {expected_lag}, got {}",
        non_zero_peaks[0].0
    );
    assert!(
        (peak_at_240 - 1.0).abs() < 0.02,
        "Expected single summed peak ~1.0 (2x dry 0.5) at sample {expected_lag}, got {peak_at_240}"
    );
}

#[test]
fn test_f6_2_pdc_refreshes_on_saturation_oversample_update_param() {
    let sr = 48_000.0;
    let channels = 1;
    let block_frames = 256;
    let mut state = AudioThreadState::new(channels, sr);

    let imp_id = NodeId::new();
    let mult_id = NodeId::new();
    let sat_id = NodeId::new();
    let mixer_id = NodeId::new();

    let mut sat = SaturationNode::default();
    sat.activate(sr, block_frames);
    sat.set_parameter("drive", DataValue::Control(0.0));
    sat.set_parameter("mix", DataValue::Control(0.0));
    sat.set_parameter("oversample", DataValue::Control(0.0));
    assert_eq!(sat.latency_samples(), 0);

    let mut mixer = MixerNode::default();
    mixer.apply_state(&MixerState {
        channels: 2,
        gains: vec![1.0, 1.0],
        master_gain: 1.0,
        ..Default::default()
    });
    let mixer_def = mixer.definition();
    let in0_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in0")
        .expect("Mixer in0 port");
    let in1_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in1")
        .expect("Mixer in1 port");

    let setup_cmds = vec![
        AudioCommand::SpawnNode(imp_id, Box::new(PeriodicImpulseNode::new(block_frames))),
        AudioCommand::SpawnNode(mult_id, Box::new(MultNode::default())),
        AudioCommand::SpawnNode(sat_id, Box::new(sat)),
        AudioCommand::SpawnNode(mixer_id, Box::new(mixer)),
        AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: imp_id,
                    source_port: 0,
                    target: mult_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: mult_id,
                    source_port: 0,
                    target: sat_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: sat_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: in0_port,
                    feedback: false,
                },
                RenderWire {
                    source: mult_id,
                    source_port: 1,
                    target: mixer_id,
                    target_port: in1_port,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(imp_id)],
                vec![ExecutionUnit::Node(mult_id)],
                vec![ExecutionUnit::Node(sat_id)],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: vec![],
        },
        AudioCommand::SetMasterOutput(Some(mixer_id)),
    ];

    // Block 0: oversample = 0.0 -> latency is 0, peak is at sample 0.
    let out_block0 = process_block_with_commands(&mut state, setup_cmds, block_frames, channels);
    let (argmax0, &max0) = out_block0
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .expect("non-empty output");
    assert_eq!(argmax0, 0);
    assert!(
        (max0 - 1.0).abs() < 0.02,
        "Expected ~1.0 at sample 0, got {max0}"
    );

    // Switch SaturationNode oversample 0.0 -> 1.0 (latency becomes 2 samples).
    let out_block1 = process_block_with_commands(
        &mut state,
        vec![AudioCommand::UpdateParam(sat_id, "oversample".into(), 1.0)],
        block_frames,
        channels,
    );

    // With PDC refreshed, the dry branch (0.5) is delayed by 2 samples so it no longer appears at sample 0,
    // and instead lands at sample 2 alongside the oversampled SaturationNode output (> 0.52 combined).
    let (argmax1, &max1) = out_block1
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .expect("non-empty output");
    assert_eq!(
        argmax1, 2,
        "Expected aligned peak at sample 2 (Saturation 2x oversample latency), got sample {argmax1}"
    );
    assert!(
        max1 > 0.52,
        "Expected constructively summed peak > 0.52 at sample 2, got {max1} (sample 0 was {})",
        out_block1[0]
    );
    assert!(
        out_block1[0].abs() < 0.01,
        "Dry branch (0.5) must be delayed by 2 samples and not leak undelayed at sample 0, got {}",
        out_block1[0]
    );
}

#[test]
fn test_f3_5_compressor_click_free_lookahead_and_sc_listen_transitions() {
    let sr = 48_000.0f32;
    let channels = 2usize;
    let block_frames = 256usize;
    let freq_hz = 200.0f32;
    let amp = 0.5f32;

    let mut comp = CompressorNode::default();
    comp.activate(f64::from(sr), block_frames);
    comp.set_parameter(PARAM_THRESH, DataValue::Control(0.0));
    comp.set_parameter(PARAM_RATIO, DataValue::Control(1.0));
    comp.set_parameter(PARAM_LOOKAHEAD, DataValue::Control(0.0));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(sr, channels, 0);

    let mut sample_idx = 0usize;
    let mut all_left = Vec::new();
    let mut all_right = Vec::new();

    let mut render_blocks = |comp: &mut CompressorNode, num_blocks: usize, lookahead_ms: f32| {
        for _ in 0..num_blocks {
            let mut audio_in = pool.get_audio_buffer(block_frames, channels);
            let raw = audio_in.as_raw_mut();
            for f in 0..block_frames {
                let phase = core::f32::consts::TAU * freq_hz * ((sample_idx + f) as f32) / sr;
                let s = amp * phase.sin();
                raw[f * channels] = s;
                raw[f * channels + 1] = s;
            }
            sample_idx += block_frames;

            let mut batch = pool.get_data_batch(14);
            batch.push(DataValue::Audio(audio_in)); // 0: in_signal
            batch.push(DataValue::None); // 1: sidechain
            batch.push(DataValue::Control(0.0)); // 2: thresh
            batch.push(DataValue::Control(1.0)); // 3: ratio
            batch.push(DataValue::Control(20.0)); // 4: attack
            batch.push(DataValue::Control(200.0)); // 5: release
            batch.push(DataValue::Control(0.0)); // 6: makeup
            batch.push(DataValue::Control(0.0)); // 7: knee
            batch.push(DataValue::Control(0.0)); // 8: auto_makeup
            batch.push(DataValue::Control(0.0)); // 9: detection_mode
            batch.push(DataValue::Control(10.0)); // 10: rms_window_ms
            batch.push(DataValue::Control(lookahead_ms)); // 11: lookahead
            batch.push(DataValue::Control(0.0)); // 12: sidechain_hpf
            batch.push(DataValue::Control(20.0)); // 13: sc_hpf_hz

            let out_batch = comp.process_buffer(batch, block_frames, &mut pool, &ctx);
            let out_buf = out_batch[0].as_audio().expect("audio output");
            let out_raw = out_buf.as_raw();
            for f in 0..block_frames {
                all_left.push(out_raw[f * channels]);
                all_right.push(out_raw[f * channels + 1]);
            }
            out_batch.return_to_pool(&mut pool);
        }
    };

    // 1. Start at lookahead = 0.0 ms for 4 blocks (warms delay buffer even while lookahead == 0).
    render_blocks(&mut comp, 4, 0.0);
    // 2. Switch lookahead 0.0 ms -> 3.3 ms (non-period-multiple of 200 Hz!) for 4 blocks.
    render_blocks(&mut comp, 4, 3.3);
    // 3. Switch lookahead 3.3 ms -> 5.0 ms for 4 blocks.
    render_blocks(&mut comp, 4, 5.0);
    // 4. Switch lookahead 5.0 ms -> 10.0 ms for 4 blocks.
    render_blocks(&mut comp, 4, 10.0);
    // 5. Toggle sc_listen ON (1.0) for 3 blocks (768 samples, non-multiple of 240-sample period).
    comp.set_parameter(PARAM_SC_LISTEN, DataValue::Control(1.0));
    render_blocks(&mut comp, 3, 10.0);
    // 6. Toggle sc_listen OFF (0.0) for 4 blocks (verifies no stale ring-buffer burst!).
    comp.set_parameter(PARAM_SC_LISTEN, DataValue::Control(0.0));
    render_blocks(&mut comp, 4, 10.0);

    let max_second_diff = |sig: &[f32]| -> (usize, f32) {
        let mut worst_idx = 0usize;
        let mut worst_val = 0.0f32;
        for i in 2..sig.len() {
            let d2 = (sig[i] - 2.0 * sig[i - 1] + sig[i - 2]).abs();
            if d2 > worst_val {
                worst_val = d2;
                worst_idx = i;
            }
        }
        (worst_idx, worst_val)
    };

    let (idx_l, max_d2_l) = max_second_diff(&all_left);
    let (idx_r, max_d2_r) = max_second_diff(&all_right);

    assert!(
        max_d2_l < 0.01,
        "Left channel max |Δ²y| = {max_d2_l:.6} at sample {idx_l} exceeds 0.01 click threshold"
    );
    assert!(
        max_d2_r < 0.01,
        "Right channel max |Δ²y| = {max_d2_r:.6} at sample {idx_r} exceeds 0.01 click threshold"
    );
    assert_eq!(comp.latency_samples(), 480);
}

#[derive(Debug)]
struct ConstantControlNode {
    value: f32,
}

impl GraphNode for ConstantControlNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if name == "value"
            && let Some(v) = value.as_control()
        {
            self.value = v;
        }
    }

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "ConstantControl".into(),
            inputs: vec![],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Control],
                PortType::Mandatory,
                "",
            )],
        }
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Control(self.value));
        inputs.return_to_pool(pool);
        batch
    }
}

#[test]
fn test_f6_2_pdc_refreshes_on_control_port_latency_change() {
    let sr = 48_000.0;
    let channels = 1;
    let block_frames = 512;
    let mut state = AudioThreadState::new(channels, sr);

    let imp_id = NodeId::new();
    let mult_id = NodeId::new();
    let ctrl_id = NodeId::new();
    let comp_id = NodeId::new();
    let mixer_id = NodeId::new();

    let mut comp = CompressorNode::default();
    comp.activate(sr, block_frames);
    comp.set_parameter(PARAM_THRESH, DataValue::Control(0.0));
    comp.set_parameter(PARAM_RATIO, DataValue::Control(1.0));
    let lookahead_port = comp
        .definition()
        .inputs
        .iter()
        .position(|p| p.name == PARAM_LOOKAHEAD)
        .expect("Compressor lookahead input port");

    let mut mixer = MixerNode::default();
    mixer.apply_state(&MixerState {
        channels: 2,
        gains: vec![1.0, 1.0],
        master_gain: 1.0,
        ..Default::default()
    });
    let mixer_def = mixer.definition();
    let in0_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in0")
        .expect("Mixer in0 port");
    let in1_port = mixer_def
        .inputs
        .iter()
        .position(|p| p.name == "in1")
        .expect("Mixer in1 port");

    let setup_cmds = vec![
        AudioCommand::SpawnNode(imp_id, Box::new(PeriodicImpulseNode::new(block_frames))),
        AudioCommand::SpawnNode(mult_id, Box::new(MultNode::default())),
        AudioCommand::SpawnNode(ctrl_id, Box::new(ConstantControlNode { value: 0.0 })),
        AudioCommand::SpawnNode(comp_id, Box::new(comp)),
        AudioCommand::SpawnNode(mixer_id, Box::new(mixer)),
        AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![
                RenderWire {
                    source: imp_id,
                    source_port: 0,
                    target: mult_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: ctrl_id,
                    source_port: 0,
                    target: comp_id,
                    target_port: lookahead_port,
                    feedback: false,
                },
                RenderWire {
                    source: mult_id,
                    source_port: 0,
                    target: comp_id,
                    target_port: 0,
                    feedback: false,
                },
                RenderWire {
                    source: comp_id,
                    source_port: 0,
                    target: mixer_id,
                    target_port: in0_port,
                    feedback: false,
                },
                RenderWire {
                    source: mult_id,
                    source_port: 1,
                    target: mixer_id,
                    target_port: in1_port,
                    feedback: false,
                },
            ],
            execution_order: vec![
                vec![ExecutionUnit::Node(imp_id), ExecutionUnit::Node(ctrl_id)],
                vec![ExecutionUnit::Node(mult_id)],
                vec![ExecutionUnit::Node(comp_id)],
                vec![ExecutionUnit::Node(mixer_id)],
            ],
            definitions: vec![],
        },
        AudioCommand::SetMasterOutput(Some(mixer_id)),
    ];

    let out_block0 = process_block_with_commands(&mut state, setup_cmds, block_frames, channels);
    assert_eq!(out_block0.len(), block_frames);
    // Change the upstream control source node (not comp_id directly!) to output 5.0 ms.
    // Block 1 updates comp's lookahead via its control input port during process_buffer.
    let out_block1 = process_block_with_commands(
        &mut state,
        vec![AudioCommand::UpdateParam(ctrl_id, "value".into(), 5.0)],
        block_frames,
        channels,
    );
    assert_eq!(out_block1.len(), block_frames);
    // Block 2: ensure_allocations(_, false) refreshes PDC before rendering!
    let out_block2 = process_block_with_commands(&mut state, vec![], block_frames, channels);
    assert!(
        (out_block2[240] - 1.0).abs() < 0.02,
        "Expected single aligned peak ~1.0 at sample 240 after control-port lookahead change, got {}",
        out_block2[240]
    );
}
