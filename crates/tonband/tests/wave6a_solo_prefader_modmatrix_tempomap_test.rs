//! Wave 6A end-to-end integration tests covering:
//! 1. Graph-aware Solo-in-Place + `solo_safe` + folder hierarchy + `newly_muted_tracks`
//! 2. Pre-fader send at -inf (`gain = 0.0`) & zero-string pre-resolved fader indices
//! 3. `MultiChannelOutputMatrix` live routing inside `AudioThreadState::process`
//! 4. `ModulationRuntime` indexed LFO banks, true unmodulated base values, 3/4 time-sig sync,
//!    and live `ModulationTelemetrySnapshot` triple-buffer delivery
//! 5. Piecewise `TempoMap` beat <-> sample round-trip & live transport BPM switching
//! 6. Real `Read` / `Touch` / `Latch` / `Write` automation recording via `IpcCommand` gestures

use tonband::{
    commands::{AudioCommand, IpcCommand, RenderWire, TrackRoutingData},
    data_model::{
        AutomationCurve, AutomationLane, AutomationMode, AutomationPoint, CurveType, ParameterId,
    },
    engine::{AudioThreadState, CommandReceiver, modulation_runtime::ModulationLfoConfig},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, ExecutionUnit, GraphNode, NodeDefinition,
        NodeId, ParameterDefinition, PortDefinition, PortType, ProcessContext, TempoMap,
        TempoPoint,
    },
    modulation::{LfoWaveform, ModRoute, ModSourceId, ModTargetId, SyncSubdivision},
    routing::{
        OutputBusTarget, TrackAudibilitySpec, TrackHardwareRoute,
        compute_effective_track_audibility_with_transitions,
        compute_track_audibility_for_engine_with_transitions,
    },
    track::{SendRouting, Track, TrackInputRouting, TrackOutputRouting},
};

const TEST_SAMPLE_RATE_HZ: f64 = 48_000.0;
const BLOCK_FRAMES: usize = 128;
const STEREO_CHANNELS: usize = 2;
const QUAD_CHANNELS: usize = 4;

struct EmptyCmdRx;

impl CommandReceiver for EmptyCmdRx {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

fn audio_port(name: &str) -> PortDefinition {
    PortDefinition::new(name, vec![DataType::Audio], PortType::Mandatory, "")
}

#[derive(Debug)]
struct ConstantSourceNode {
    left: f32,
    right: f32,
}

impl GraphNode for ConstantSourceNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("ConstantSource"),
            inputs: vec![],
            outputs: vec![audio_port("out")],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        inputs.return_to_pool(pool);
        let ch = ctx.channels.clamp(1, STEREO_CHANNELS);
        let mut out = pool.get_audio_buffer_zeroed(frames, ch);
        let raw = out.as_raw_mut();
        for f in 0..frames {
            raw[f * ch] = self.left;
            if ch > 1 {
                raw[f * ch + 1] = self.right;
            }
        }
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        batch
    }
}

#[derive(Debug)]
struct IndexedFaderNode {
    gain: f32,
    mute: f32,
}

impl GraphNode for IndexedFaderNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("IndexedFader"),
            inputs: vec![audio_port("in")],
            outputs: vec![audio_port("out")],
        }
    }

    fn parameters(&self) -> Vec<ParameterDefinition> {
        vec![
            ParameterDefinition::new("gain", "Gain", 0.0, 2.0, 1.0),
            ParameterDefinition::new("mute", "Mute", 0.0, 1.0, 0.0),
        ]
    }

    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        match idx {
            0 => self.gain = value,
            1 => self.mute = value,
            _ => {}
        }
    }

    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        match idx {
            0 => Some(self.gain),
            1 => Some(self.mute),
            _ => None,
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let scale = if self.mute >= 0.5 { 0.0 } else { self.gain };
        let mut out = if let Some(DataValue::Audio(buf)) = inputs.take(0) {
            buf
        } else {
            pool.get_audio_buffer_zeroed(frames, ctx.channels.clamp(1, STEREO_CHANNELS))
        };
        for sample in out.as_raw_mut() {
            *sample *= scale;
        }
        inputs.return_to_pool(pool);
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        batch
    }
}

#[derive(Debug)]
struct AuxSinkNode {
    last_peak: f32,
}

impl GraphNode for AuxSinkNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("AuxSink"),
            inputs: vec![audio_port("in")],
            outputs: vec![audio_port("out")],
        }
    }

    fn process_buffer(
        &mut self,
        mut inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        let out = if let Some(DataValue::Audio(buf)) = inputs.take(0) {
            let mut peak = 0.0_f32;
            for &s in buf.as_raw() {
                peak = peak.max(s.abs());
            }
            self.last_peak = peak;
            buf
        } else {
            self.last_peak = 0.0;
            pool.get_audio_buffer_zeroed(frames, ctx.channels.clamp(1, STEREO_CHANNELS))
        };
        inputs.return_to_pool(pool);
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        batch
    }
}

#[derive(Debug)]
struct DualParamTrackingNode {
    params: [f32; 2],
    last_effective_param0: f32,
}

impl GraphNode for DualParamTrackingNode {
    tonband::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("DualParamTracking"),
            inputs: vec![],
            outputs: vec![audio_port("out")],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn parameters(&self) -> Vec<ParameterDefinition> {
        vec![
            ParameterDefinition::new("param_a", "Param A", 0.0, 1.0, 0.20),
            ParameterDefinition::new("param_b", "Param B", 0.0, 1.0, 0.85),
        ]
    }

    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if let Some(slot) = self.params.get_mut(idx as usize) {
            *slot = value;
        }
    }

    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        self.params.get(idx as usize).copied()
    }

    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        inputs.return_to_pool(pool);
        self.last_effective_param0 = ctx
            .param_slice(0)
            .and_then(|slice| slice.first().copied())
            .unwrap_or(self.params[0]);
        let mut out = pool.get_audio_buffer_zeroed(frames, ctx.channels.clamp(1, STEREO_CHANNELS));
        out.as_raw_mut().fill(self.last_effective_param0);
        let mut batch = pool.get_data_batch(1);
        batch.push(DataValue::Audio(out));
        batch
    }
}

#[test]
fn test_graph_aware_solo_in_place_upstream_downstream_solo_safe_and_folders() {
    const ID_KICK: usize = 0;
    const ID_BASS: usize = 1;
    const ID_DRUM_BUS: usize = 2;
    const ID_REVERB: usize = 3;
    const ID_MASTER: usize = 4;

    let reverb_node = NodeId::new();
    let kick_gen = NodeId::new();
    let bass_gen = NodeId::new();

    // Build engine Track structs:
    // Kick, Bass -> DrumBus -> Master; Kick --send--> ReverbReturn (solo_safe) -> Master.
    let mut kick = Track::new(ID_KICK, "Kick")
        .with_input(TrackInputRouting::Generator(kick_gen))
        .with_output(TrackOutputRouting::SubBus(ID_DRUM_BUS));
    kick.add_send(reverb_node, "in", 0.6, true, false, None);

    let bass = Track::new(ID_BASS, "Bass")
        .with_input(TrackInputRouting::Generator(bass_gen))
        .with_output(TrackOutputRouting::SubBus(ID_DRUM_BUS));

    let drum_bus = Track::new(ID_DRUM_BUS, "DrumBus").with_output(TrackOutputRouting::MasterBus);
    let reverb = Track::new(ID_REVERB, "ReverbReturn")
        .with_solo_safe(true)
        .with_fx(reverb_node)
        .with_output(TrackOutputRouting::MasterBus);
    let master = Track::new(ID_MASTER, "Master").with_solo_safe(true);

    // 1. Solo Kick: Kick, DrumBus, ReverbReturn, Master remain audible; Bass is muted & flagged!
    let mut solo_kick = kick.clone();
    solo_kick.solo = true;
    let tracks_kick_solo = [
        solo_kick,
        bass.clone(),
        drum_bus.clone(),
        reverb.clone(),
        master.clone(),
    ];
    let summary =
        compute_track_audibility_for_engine_with_transitions(&tracks_kick_solo, Some(&[true; 5]));
    let is_audible = |tid: usize| {
        summary
            .results
            .iter()
            .find(|r| r.track_id == tid)
            .map(|r| r.audible)
            .expect("track result present")
    };
    assert!(is_audible(ID_KICK), "Soloed Kick must stay audible");
    assert!(
        is_audible(ID_DRUM_BUS),
        "Downstream DrumBus carrying soloed Kick must stay audible"
    );
    assert!(
        is_audible(ID_REVERB),
        "Solo-safe ReverbReturn must stay audible"
    );
    assert!(is_audible(ID_MASTER), "Solo-safe Master must stay audible");
    assert!(!is_audible(ID_BASS), "Sibling Bass must be muted");
    assert_eq!(
        summary.newly_muted_tracks,
        vec![ID_BASS],
        "Bass must be flagged in newly_muted_tracks for MIDI All-Notes-Off"
    );

    // 2. Solo ReverbReturn: transitive upstream feeder Kick stays audible, Bass & DrumBus muted!
    let mut solo_reverb = reverb;
    solo_reverb.solo = true;
    let tracks_reverb_solo = [kick, bass, drum_bus, solo_reverb, master];
    let rev_summary =
        compute_track_audibility_for_engine_with_transitions(&tracks_reverb_solo, Some(&[true; 5]));
    let rev_audible = |tid: usize| {
        rev_summary
            .results
            .iter()
            .find(|r| r.track_id == tid)
            .map(|r| r.audible)
            .expect("track result present")
    };
    assert!(rev_audible(ID_REVERB), "Soloed ReverbReturn audible");
    assert!(
        rev_audible(ID_KICK),
        "Upstream feeder Kick must remain audible when ReverbReturn is soloed"
    );
    assert!(rev_audible(ID_MASTER), "Master audible");
    assert!(!rev_audible(ID_BASS), "Unconnected Bass muted");
    assert!(
        !rev_audible(ID_DRUM_BUS),
        "Dry DrumBus not feeding ReverbReturn must be muted"
    );

    // 3. Folder soloing: soloing a folder keeps all descendants audible; soloing child keeps ancestor.
    let folder_specs = vec![
        TrackAudibilitySpec {
            track_id: 10,
            muted: false,
            soloed: true,
            solo_safe: false,
            was_audible: true,
            parent_group: None,
            downstream_targets: vec![],
        },
        TrackAudibilitySpec {
            track_id: 11,
            muted: false,
            soloed: false,
            solo_safe: false,
            was_audible: true,
            parent_group: Some(10),
            downstream_targets: vec![],
        },
        TrackAudibilitySpec {
            track_id: 12,
            muted: false,
            soloed: false,
            solo_safe: false,
            was_audible: true,
            parent_group: None,
            downstream_targets: vec![],
        },
    ];
    let folder_summary = compute_effective_track_audibility_with_transitions(&folder_specs);
    assert!(folder_summary.results[0].audible, "Soloed folder audible");
    assert!(
        folder_summary.results[1].audible,
        "Child inside soloed folder must stay audible"
    );
    assert!(
        !folder_summary.results[2].audible,
        "Track outside folder muted"
    );
    assert_eq!(folder_summary.newly_muted_tracks, vec![12]);
}

#[test]
fn test_pre_fader_send_survives_zero_fader_gain_and_uses_indexed_fader_scale() {
    let mut state = AudioThreadState::new(STEREO_CHANNELS, TEST_SAMPLE_RATE_HZ);
    let src_id = NodeId::new();
    let fader_id = NodeId::new();
    let aux_id = NodeId::new();

    assert!(state.handle_command(AudioCommand::SpawnNode(
        src_id,
        Box::new(ConstantSourceNode {
            left: 0.8,
            right: 0.8,
        }),
    )));
    // Fader at 0.0 (-inf dB): main track output is completely silent!
    assert!(state.handle_command(AudioCommand::SpawnNode(
        fader_id,
        Box::new(IndexedFaderNode {
            gain: 0.0,
            mute: 0.0,
        }),
    )));
    assert!(state.handle_command(AudioCommand::SpawnNode(
        aux_id,
        Box::new(AuxSinkNode { last_peak: 0.0 }),
    )));

    // Verify off-RT fader parameter index caching populated gain=0, mute=1 cleanly.
    let fader_dense = state.node_id_to_dense[&fader_id];
    let cached_fader = state.node_fader_param_indices[fader_dense]
        .expect("fader parameter indices must be pre-resolved on spawn");
    assert_eq!(cached_fader.gain_param_idx, Some(0));
    assert_eq!(cached_fader.mute_param_idx, Some(1));

    // Register Track 1 with explicit pre-fader tap AND post-FX pre-fader send to aux_id.
    assert!(state.handle_command(AudioCommand::SetTrackPreFaderNode {
        track_id: 1,
        pre_fader_node: Some(src_id),
    }));
    assert!(
        state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
            TrackRoutingData {
                track_id: 1,
                input: None,
                output_node: Some(fader_id),
                output_routing: None,
                first_fx_node: None,
                sends: Some(vec![SendRouting {
                    target_node: aux_id,
                    target_port: String::from("in"),
                    amount: 0.75,
                    post_fx: true,
                    post_fader: false,
                    gain_node_id: Some(fader_id),
                }]),
            },
        )))
    );
    assert!(state.handle_command(AudioCommand::SetMasterOutput(Some(fader_id))));
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![RenderWire {
            source: src_id,
            source_port: 0,
            target: fader_id,
            target_port: 0,
            feedback: false,
        }],
        execution_order: vec![
            vec![ExecutionUnit::Node(src_id)],
            vec![ExecutionUnit::Node(fader_id)],
            vec![ExecutionUnit::Node(aux_id)],
        ],
        definitions: vec![],
        modulations: vec![],
    }));

    let rx = EmptyCmdRx;
    let mut main_out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    state.process(&mut main_out, None, &rx);

    let main_peak = main_out.iter().fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        main_peak < 1.0e-6,
        "Fader at 0.0 must silence main output, got peak={main_peak}"
    );

    let aux_dense = state.node_id_to_dense[&aux_id];
    let aux_peak = state.nodes[aux_dense]
        .as_ref()
        .and_then(|n| n.as_any().downcast_ref::<AuxSinkNode>())
        .expect("AuxSinkNode must exist")
        .last_peak;
    let expected_aux = 0.8 * 0.75;
    assert!(
        (aux_peak - expected_aux).abs() < 1.0e-4,
        "Pre-fader send must deliver full unattenuated signal ({expected_aux}) when fader=0.0, got {aux_peak}"
    );

    // Also verify automatic upstream fader-input tap works even WITHOUT explicit pre_fader_node_id!
    assert!(state.handle_command(AudioCommand::SetTrackPreFaderNode {
        track_id: 1,
        pre_fader_node: None,
    }));
    main_out.fill(0.0);
    state.process(&mut main_out, None, &rx);
    let aux_peak_auto = state.nodes[aux_dense]
        .as_ref()
        .and_then(|n| n.as_any().downcast_ref::<AuxSinkNode>())
        .expect("AuxSinkNode must exist")
        .last_peak;
    assert!(
        (aux_peak_auto - expected_aux).abs() < 1.0e-4,
        "Auto upstream pre-fader tap must also survive fader=0.0, expected {expected_aux}, got {aux_peak_auto}"
    );
}

#[test]
fn test_multichannel_output_matrix_live_channel_separation_in_process() {
    let mut state = AudioThreadState::new(QUAD_CHANNELS, TEST_SAMPLE_RATE_HZ);
    let main_src = NodeId::new();
    let cue_src = NodeId::new();

    assert!(state.handle_command(AudioCommand::SpawnNode(
        main_src,
        Box::new(ConstantSourceNode {
            left: 0.5,
            right: -0.5,
        }),
    )));
    assert!(state.handle_command(AudioCommand::SpawnNode(
        cue_src,
        Box::new(ConstantSourceNode {
            left: 0.8,
            right: 0.4,
        }),
    )));

    assert!(
        state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
            TrackRoutingData {
                track_id: 0,
                input: None,
                output_node: Some(main_src),
                output_routing: None,
                first_fx_node: None,
                sends: None,
            },
        )))
    );
    assert!(
        state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
            TrackRoutingData {
                track_id: 1,
                input: None,
                output_node: Some(cue_src),
                output_routing: None,
                first_fx_node: None,
                sends: None,
            },
        )))
    );
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![],
        execution_order: vec![vec![
            ExecutionUnit::Node(main_src),
            ExecutionUnit::Node(cue_src),
        ]],
        definitions: vec![],
        modulations: vec![],
    }));

    // Track 0 -> MasterStereo (ch 0/1), Track 1 -> CueMonitorStereo via pre-fader cue_solo (ch 2/3).
    state.output_matrix.set_track_route(TrackHardwareRoute {
        track_id: 0,
        target: OutputBusTarget::MasterStereo,
        fader_gain: 1.0,
        muted: false,
        cue_solo: false,
        cue_gain: 0.0,
    });
    state.output_matrix.set_track_route(TrackHardwareRoute {
        track_id: 1,
        target: OutputBusTarget::MasterStereo,
        fader_gain: 0.0,
        muted: false,
        cue_solo: true,
        cue_gain: 0.5,
    });

    let rx = EmptyCmdRx;
    let mut out_4ch = vec![0.0_f32; BLOCK_FRAMES * QUAD_CHANNELS];
    state.process(&mut out_4ch, None, &rx);

    for frame in out_4ch.as_chunks::<QUAD_CHANNELS>().0 {
        assert!(
            (frame[0] - 0.5).abs() < 1.0e-5,
            "ch0 mismatch: {}",
            frame[0]
        );
        assert!(
            (frame[1] - (-0.5)).abs() < 1.0e-5,
            "ch1 mismatch: {}",
            frame[1]
        );
        assert!(
            (frame[2] - 0.4).abs() < 1.0e-5,
            "ch2 Cue L mismatch: {}",
            frame[2]
        );
        assert!(
            (frame[3] - 0.2).abs() < 1.0e-5,
            "ch3 Cue R mismatch: {}",
            frame[3]
        );
    }
}

#[test]
fn test_modulation_runtime_indexed_lfos_true_base_values_3_4_time_sig_and_telemetry() {
    // 1. Verify musical time-signature-aware bar subdivision math.
    assert!((SyncSubdivision::OneBar.to_beats() - 4.0).abs() < 1.0e-12);
    assert!((SyncSubdivision::OneBar.to_beats_with_time_sig(3, 4) - 3.0).abs() < 1.0e-12);
    assert!((SyncSubdivision::OneBar.to_beats_with_time_sig(5, 4) - 5.0).abs() < 1.0e-12);
    assert!((SyncSubdivision::OneBar.to_beats_with_time_sig(7, 8) - 3.5).abs() < 1.0e-12);

    // 2. Configure LFO 0 (1 Hz) and LFO 3 (4 Hz) modulating two params with base values 0.20 & 0.85.
    let mut state = AudioThreadState::new(STEREO_CHANNELS, TEST_SAMPLE_RATE_HZ);
    let mut mod_rx = state
        .take_modulation_snapshot_consumer()
        .expect("modulation telemetry consumer must be available");

    let node_id = NodeId::new();
    assert!(state.handle_command(AudioCommand::SpawnNode(
        node_id,
        Box::new(DualParamTrackingNode {
            params: [0.20, 0.85],
            last_effective_param0: 0.20,
        }),
    )));
    let dense_id = state.node_id_to_dense[&node_id] as u32;
    assert!(state.handle_command(AudioCommand::SetMasterOutput(Some(node_id))));
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![],
        execution_order: vec![vec![ExecutionUnit::Node(node_id)]],
        definitions: vec![],
        modulations: vec![],
    }));

    assert!(
        !state.handle_command(AudioCommand::SetModulationLfoConfig(ModulationLfoConfig {
            lfo_index: 0,
            waveform: LfoWaveform::Sine,
            is_synced: false,
            sync_rate: SyncSubdivision::OneBar,
            free_frequency_hz: 1.0,
        },))
    );
    assert!(
        !state.handle_command(AudioCommand::SetModulationLfoConfig(ModulationLfoConfig {
            lfo_index: 3,
            waveform: LfoWaveform::Sine,
            is_synced: false,
            sync_rate: SyncSubdivision::OneBar,
            free_frequency_hz: 4.0,
        },))
    );
    assert!(
        !state.handle_command(AudioCommand::SetModulationRoute(ModRoute {
            source: ModSourceId::Lfo(0),
            target: ModTargetId {
                node_id: dense_id,
                param_index: 0,
            },
            amount: 0.15,
            is_bipolar: true,
            is_active: true,
        }))
    );
    assert!(
        !state.handle_command(AudioCommand::SetModulationRoute(ModRoute {
            source: ModSourceId::Lfo(3),
            target: ModTargetId {
                node_id: dense_id,
                param_index: 1,
            },
            amount: 0.10,
            is_bipolar: true,
            is_active: true,
        }))
    );

    let rx = EmptyCmdRx;
    let mut out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    let total_blocks = (TEST_SAMPLE_RATE_HZ as usize) / BLOCK_FRAMES; // 1.0 second

    let mut min_p0 = f32::MAX;
    let mut max_p0 = f32::MIN;
    let mut min_p1 = f32::MAX;
    let mut max_p1 = f32::MIN;
    let mut prev_sign_p0 = 0_i8;
    let mut prev_sign_p1 = 0_i8;
    let mut crossings_p0 = 0_usize;
    let mut crossings_p1 = 0_usize;

    for _ in 0..total_blocks {
        state.process(&mut out, None, &rx);
        let node = state.nodes[dense_id as usize]
            .as_ref()
            .and_then(|n| n.as_any().downcast_ref::<DualParamTrackingNode>())
            .expect("DualParamTrackingNode present");
        let p0 = node.params[0];
        let p1 = node.params[1];
        min_p0 = min_p0.min(p0);
        max_p0 = max_p0.max(p0);
        min_p1 = min_p1.min(p1);
        max_p1 = max_p1.max(p1);

        let sign0 = if p0 >= 0.20 { 1 } else { -1 };
        let sign1 = if p1 >= 0.85 { 1 } else { -1 };
        if prev_sign_p0 != 0 && sign0 != prev_sign_p0 {
            crossings_p0 += 1;
        }
        if prev_sign_p1 != 0 && sign1 != prev_sign_p1 {
            crossings_p1 += 1;
        }
        prev_sign_p0 = sign0;
        prev_sign_p1 = sign1;
    }

    // Param 0 oscillates around TRUE base 0.20 in [0.05, 0.35], NEVER around hardcoded 0.5!
    assert!(
        min_p0 < 0.08 && max_p0 > 0.32 && max_p0 < 0.36,
        "Param 0 should oscillate around true base 0.20 (+/-0.15), got [{min_p0}, {max_p0}]"
    );
    // Param 1 oscillates around TRUE base 0.85 in [0.75, 0.95], NEVER around hardcoded 0.5!
    assert!(
        min_p1 > 0.74 && min_p1 < 0.78 && max_p1 > 0.92 && max_p1 <= 0.96,
        "Param 1 should oscillate around true base 0.85 (+/-0.10), got [{min_p1}, {max_p1}]"
    );
    // LFO 3 (4 Hz) must cross its midpoint ~4x as often as LFO 0 (1 Hz).
    assert!(
        crossings_p1 >= crossings_p0 * 3 && crossings_p0 >= 1,
        "Expected LFO 3 (4 Hz, crossings={crossings_p1}) to run ~4x faster than LFO 0 (1 Hz, crossings={crossings_p0})"
    );

    // TripleBuffer ModulationTelemetrySnapshot must carry live arcs with true base values.
    assert!(mod_rx.refresh(), "ModulationTelemetrySnapshot must publish");
    let snap = mod_rx.read_buffer();
    assert_eq!(snap.active_entries().len(), 2);
    assert!((snap.active_entries()[0].base_value - 0.20).abs() < 1.0e-5);
    assert!((snap.active_entries()[1].base_value - 0.85).abs() < 1.0e-5);
}

#[test]
fn test_tempo_map_piecewise_roundtrip_and_live_transport_bpm_ramp() {
    let map = TempoMap::new(vec![
        TempoPoint {
            beat: 4.0,
            bpm: 150.0,
        },
        TempoPoint {
            beat: 0.0,
            bpm: 120.0,
        },
    ]);

    assert!((map.bpm_at_beat(0.0) - 120.0).abs() < 1.0e-5);
    assert!((map.bpm_at_beat(3.999) - 120.0).abs() < 1.0e-5);
    assert!((map.bpm_at_beat(4.0) - 150.0).abs() < 1.0e-5);
    assert!((map.bpm_at_beat(12.0) - 150.0).abs() < 1.0e-5);

    // Exact sample verification: 4 beats @ 120 BPM = 2.0s (96000), + 2 beats @ 150 BPM = 0.8s (38400).
    assert_eq!(map.beat_to_sample(4.0, TEST_SAMPLE_RATE_HZ), 96_000);
    assert_eq!(map.beat_to_sample(6.0, TEST_SAMPLE_RATE_HZ), 134_400);

    for &beat in &[0.0_f64, 1.5, 4.0, 5.25, 8.75, 16.0] {
        let s = map.beat_to_sample(beat, TEST_SAMPLE_RATE_HZ);
        let rt_beat = map.sample_to_beat(s, TEST_SAMPLE_RATE_HZ);
        let rt_sample = map.beat_to_sample(rt_beat, TEST_SAMPLE_RATE_HZ);
        assert!(
            rt_sample.abs_diff(s) <= 1,
            "Round-trip drift > 1 sample at beat {beat}: s={s}, rt_sample={rt_sample}"
        );
    }

    // Live AudioThreadState::process across beat 4.0 switches transport.bpm from 120.0 to 150.0.
    let mut state = AudioThreadState::new(STEREO_CHANNELS, TEST_SAMPLE_RATE_HZ);
    let src_id = NodeId::new();
    assert!(state.handle_command(AudioCommand::SpawnNode(
        src_id,
        Box::new(ConstantSourceNode {
            left: 0.25,
            right: 0.25,
        }),
    )));
    assert!(state.handle_command(AudioCommand::SetMasterOutput(Some(src_id))));
    assert!(state.handle_command(AudioCommand::UpdateTopology {
        wires: vec![],
        execution_order: vec![vec![ExecutionUnit::Node(src_id)]],
        definitions: vec![],
        modulations: vec![],
    }));
    assert!(!state.handle_command(AudioCommand::SetTempoMap(Some(map))));
    assert!(!state.handle_command(AudioCommand::SetTransportPlaying(true)));
    assert!((state.transport.bpm - 120.0).abs() < 1.0e-4);

    let rx = EmptyCmdRx;
    let mut out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    let mut saw_120 = false;
    let mut saw_150 = false;
    // 2.2 seconds @ 48 kHz crosses beat 4.0 cleanly (96,000 samples = 750 blocks of 128).
    for _ in 0..800 {
        state.process(&mut out, None, &rx);
        if state.transport.bar_beat < 3.9 && (state.transport.bpm - 120.0).abs() < 1.0e-3 {
            saw_120 = true;
        }
        if state.transport.bar_beat >= 4.0 && (state.transport.bpm - 150.0).abs() < 1.0e-3 {
            saw_150 = true;
        }
    }
    assert!(saw_120, "Transport must run at 120 BPM prior to beat 4.0");
    assert!(
        saw_150 && (state.transport.bpm - 150.0).abs() < 1.0e-3,
        "Transport must switch automatically to 150 BPM after beat 4.0, got bpm={} at beat={}",
        state.transport.bpm,
        state.transport.bar_beat
    );
}

#[test]
fn test_real_automation_recording_modes_read_touch_latch_write() {
    let make_state_with_curve = |mode: AutomationMode| -> (AudioThreadState, NodeId, u32) {
        let mut state = AudioThreadState::new(STEREO_CHANNELS, TEST_SAMPLE_RATE_HZ);
        let node_id = NodeId::new();
        assert!(state.handle_command(AudioCommand::SpawnNode(
            node_id,
            Box::new(DualParamTrackingNode {
                params: [0.30, 0.50],
                last_effective_param0: 0.30,
            }),
        )));
        let dense = state.node_id_to_dense[&node_id] as u32;
        assert!(state.handle_command(AudioCommand::SetMasterOutput(Some(node_id))));
        assert!(state.handle_command(AudioCommand::UpdateTopology {
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(node_id)]],
            definitions: vec![],
            modulations: vec![],
        }));

        // Existing automation curve pinned at 0.15 across beats 0..16.
        let curve = AutomationCurve {
            node_target: node_id,
            target_param: ParameterId::Custom("param_a".into()),
            lane: AutomationLane {
                points: vec![
                    AutomationPoint {
                        position_beats: 0.0,
                        value: 0.15,
                        curve: CurveType::Hold,
                    },
                    AutomationPoint {
                        position_beats: 16.0,
                        value: 0.15,
                        curve: CurveType::Hold,
                    },
                ],
                loop_start_idx: None,
                loop_end_idx: None,
            },
        };
        assert!(state.handle_command(AudioCommand::UpdateAutomation(vec![curve])));
        assert!(!state.handle_command(AudioCommand::SetAutomationMode {
            node_id: Some(node_id),
            mode,
        }));
        assert!(!state.handle_command(AudioCommand::SetTransportPlaying(true)));
        (state, node_id, dense)
    };

    let rx = EmptyCmdRx;
    let mut out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];

    // 1. Read mode: plays existing curve (0.15), records 0 points even across Begin/Set/EndGesture.
    {
        let (mut state, _, dense) = make_state_with_curve(AutomationMode::Read);
        state.process(&mut out, None, &rx);
        assert!((out[0] - 0.15).abs() < 1.0e-4, "Read must play curve 0.15");
        assert!(!state.handle_ipc_command(IpcCommand::BeginGesture {
            node_id: dense,
            param_idx: 0,
        }));
        assert!(!state.handle_ipc_command(IpcCommand::SetParam {
            node_id: dense,
            param_idx: 0,
            value: 0.77,
        }));
        state.process(&mut out, None, &rx);
        assert!(!state.handle_ipc_command(IpcCommand::EndGesture {
            node_id: dense,
            param_idx: 0,
        }));
        state.process(&mut out, None, &rx);
        assert!(
            state.drain_recorded_automation_points().is_empty(),
            "Read mode must record 0 points"
        );
    }

    // 2. Touch mode: records while held, releases override back to curve immediately after EndGesture.
    {
        let (mut state, node_id, dense) = make_state_with_curve(AutomationMode::Touch);
        state.process(&mut out, None, &rx);
        assert!(
            state.drain_recorded_automation_points().is_empty(),
            "Touch must not record before BeginGesture"
        );
        assert!((out[0] - 0.15).abs() < 1.0e-4);

        assert!(!state.handle_ipc_command(IpcCommand::BeginGesture {
            node_id: dense,
            param_idx: 0,
        }));
        assert!(!state.handle_ipc_command(IpcCommand::SetParam {
            node_id: dense,
            param_idx: 0,
            value: 0.82,
        }));
        state.process(&mut out, None, &rx);
        assert!(
            (out[0] - 0.82).abs() < 1.0e-4,
            "Touch must override curve while held, got {}",
            out[0]
        );
        assert!(!state.handle_ipc_command(IpcCommand::EndGesture {
            node_id: dense,
            param_idx: 0,
        }));
        let held_pts = state.drain_recorded_automation_points();
        assert!(
            held_pts.len() >= 2
                && held_pts
                    .iter()
                    .any(|p| p.node_id == node_id && (p.value - 0.82).abs() < 1e-4)
                && held_pts.last().is_some_and(|p| p.gesture_end),
            "Touch must record gesture points + final gesture_end marker, got {held_pts:?}"
        );

        // Next block after EndGesture must return to curve 0.15 and record 0 points!
        state.process(&mut out, None, &rx);
        assert!(
            (out[0] - 0.15).abs() < 1.0e-4,
            "Touch must release back to underlying curve 0.15 after EndGesture, got {}",
            out[0]
        );
        assert!(
            state.drain_recorded_automation_points().is_empty(),
            "Touch must stop recording after EndGesture"
        );
    }

    // 3. Latch mode: holds latched value & keeps recording AFTER EndGesture until transport stops.
    {
        let (mut state, _, dense) = make_state_with_curve(AutomationMode::Latch);
        assert!(!state.handle_ipc_command(IpcCommand::BeginGesture {
            node_id: dense,
            param_idx: 0,
        }));
        assert!(!state.handle_ipc_command(IpcCommand::SetParam {
            node_id: dense,
            param_idx: 0,
            value: 0.68,
        }));
        state.process(&mut out, None, &rx);
        assert!(!state.handle_ipc_command(IpcCommand::EndGesture {
            node_id: dense,
            param_idx: 0,
        }));
        let initial_pts = state.drain_recorded_automation_points();
        assert!(
            !initial_pts.is_empty() && initial_pts.iter().all(|p| !p.gesture_end),
            "Latch must NOT end gesture on EndGesture while playing"
        );

        // Process 3 blocks AFTER EndGesture: must stay latched at 0.68 and keep emitting points!
        for _ in 0..3 {
            state.process(&mut out, None, &rx);
            assert!(
                (out[0] - 0.68).abs() < 1.0e-4,
                "Latch must keep overriding curve at 0.68 after EndGesture, got {}",
                out[0]
            );
        }
        let post_end_pts = state.drain_recorded_automation_points();
        assert_eq!(
            post_end_pts.len(),
            3,
            "Latch must continue emitting recorded points after EndGesture, got {post_end_pts:?}"
        );

        // Stopping transport ends latch with gesture_end=true and clears override!
        assert!(!state.handle_ipc_command(IpcCommand::SetPlaying(false)));
        let stop_pts = state.drain_recorded_automation_points();
        assert!(
            stop_pts.len() == 1 && stop_pts[0].gesture_end,
            "Transport stop must close latch with gesture_end=true, got {stop_pts:?}"
        );
        assert!(
            !state.parameter_overrides[dense as usize][0],
            "Transport stop must clear latch override"
        );
    }

    // 4. Write mode: unconditionally records during playback even BEFORE any BeginGesture!
    {
        let (mut state, _, dense) = make_state_with_curve(AutomationMode::Write);
        for _ in 0..3 {
            state.process(&mut out, None, &rx);
            assert!(
                (out[0] - 0.30).abs() < 1.0e-4,
                "Write mode must overwrite old curve 0.15 with live value 0.30, got {}",
                out[0]
            );
        }
        let pre_touch_pts = state.drain_recorded_automation_points();
        let param0_count = pre_touch_pts.iter().filter(|p| p.param_index == 0).count();
        assert_eq!(
            param0_count, 3,
            "Write mode must record continuously before BeginGesture"
        );

        assert!(!state.handle_ipc_command(IpcCommand::SetPlaying(false)));
        assert!(!state.parameter_overrides[dense as usize][0]);
    }
}
