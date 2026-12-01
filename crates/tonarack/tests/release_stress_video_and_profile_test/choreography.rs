//! Bevy frame-profiler hooks, 8-phase interactive choreography driver, and per-frame assertions.

use std::{
    f32::consts::{PI, TAU},
    time::{Duration, Instant},
};

use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use tonarack::{
    audio::{
        backend::{allow_audio_recording_samples, wait_for_recorded_samples_drain},
        graph::{DataValue, NodeId, Wire, WireConnected},
    },
    core::{events::AppEvent, state::TonaRackState},
    ui::{
        editor::effective_graph_zoom,
        interaction::{InteractionMode, InteractionState},
        library::{calculate_graph_bounds, frame_graph_to_viewport},
        ui_actions::spawn_connection,
        undo::{AddNodeCommand, RemoveConnectionCommand, RemoveNodeCommand},
    },
};

use super::{reporting::write_ppm, *};

fn viewport_current_position(
    viewports: &ViewportNodeQuery,
    entity_opt: Option<Entity>,
) -> Option<Vec2> {
    let ent = entity_opt?;
    let Ok((_, _, _, phys, ..)) = viewports.get(ent) else {
        return None;
    };
    Some(phys.current_position)
}
// Bevy Profiler & Choreography Systems
// =============================================================================

pub fn begin_frame_profile(mut profiler: ResMut<FrameProfiler>) {
    profiler.measured_phase = None;
    profiler.frame_start_instant = Instant::now();
    profiler.frame_start_alloc = AllocSnapshot::capture();
}

pub fn end_frame_profile(mut profiler: ResMut<FrameProfiler>) {
    if let Some(phase) = profiler.measured_phase.take()
        && !profiler.harness_overhead
    {
        let engine_dt_ms = profiler.frame_start_instant.elapsed().as_secs_f64() * MS_PER_SEC;
        let allocs = AllocSnapshot::capture().delta_since(&profiler.frame_start_alloc);
        profiler.samples.push(FrameSample {
            phase,
            engine_dt_ms,
            allocs,
        });
    }
    profiler.harness_overhead = false;
}

pub fn drive_stress_suite(
    mut commands: Commands,
    mut suite: ResMut<StressSuiteState>,
    mut profiler: ResMut<FrameProfiler>,
    mut queries: StressSystemQueries,
) {
    match suite.stage {
        FrameStage::Warmup => step_warmup(&mut suite, &mut queries),
        FrameStage::ExecuteAndMeasure => {
            if profiler.harness_overhead {
                return;
            }
            let vf = suite.vf;
            if vf >= TOTAL_VIDEO_FRAMES {
                suite.stage = FrameStage::Done;
                return;
            }
            refresh_added_node_entity(&mut suite, &queries.viewports);
            drive_choreography_step(vf, &mut commands, &mut suite, &mut queries);
            profiler.measured_phase = Some(StressPhase::from_frame(vf));
            allow_audio_recording_samples(HALF_VIDEO_FRAME_SAMPLES);
            suite.stage = FrameStage::SettleAndCapture;
        }
        FrameStage::SettleAndCapture => {
            profiler.harness_overhead = true;
            let vf = suite.vf;
            allow_audio_recording_samples(HALF_VIDEO_FRAME_SAMPLES);
            wait_for_recorded_samples_drain(Duration::from_millis(AUDIO_DRAIN_MAX_WAIT_MS));
            refresh_added_node_entity(&mut suite, &queries.viewports);
            sample_and_verify_frame(vf, &mut suite, &queries);
            commands.spawn(Screenshot::primary_window());
            suite.stage = FrameStage::AwaitingScreenshot;
        }
        FrameStage::AwaitingScreenshot | FrameStage::Done => {}
    }
}

fn step_warmup(suite: &mut StressSuiteState, queries: &mut StressSystemQueries) {
    suite.warmup_ticks += 1;
    if suite.warmup_ticks == WARMUP_REFRAME_TICK
        && let Some(window) = queries.window.iter().next()
    {
        let bounds =
            calculate_graph_bounds(&queries.tonarack_state).unwrap_or(FALLBACK_GRAPH_BOUNDS);
        frame_graph_to_viewport(
            bounds,
            window,
            &mut queries.interaction,
            &mut queries.world_style,
        );
    }
    if suite.warmup_ticks < WARMUP_FRAMES {
        return;
    }
    if let Some(ref mut transport) = queries.transport {
        transport.is_playing = true;
        transport.bpm = EXPECTED_BPM;
        transport.loop_enabled = false;
    }
    capture_baseline_anchors(suite, queries);
    suite.stage = FrameStage::ExecuteAndMeasure;
}

fn capture_baseline_anchors(suite: &mut StressSuiteState, queries: &StressSystemQueries) {
    let viewport_count = queries.viewports.iter().count();
    assert!(
        viewport_count >= MIN_EURORACK_BASELINE_NODES,
        "Expected >= {MIN_EURORACK_BASELINE_NODES} Eurorack Vibes nodes, got {viewport_count}"
    );
    assert_eq!(
        queries.tonarack_state.nodes.len(),
        viewport_count,
        "TonaRackState node count must match NodeViewport count after warmup"
    );
    suite.verifications.baseline_node_count = viewport_count;
    suite.verifications.baseline_wire_count = queries.audio_graph.wires.len();

    for (entity, node_id, mod_type, ..) in &queries.viewports {
        match mod_type.0.as_str() {
            MODULE_MIXER if suite.mixer_node_id.is_none() => {
                suite.mixer_node_id = Some(*node_id);
                suite.mixer_entity = Some(entity);
            }
            MODULE_REVERB if suite.reverb_entity.is_none() => suite.reverb_entity = Some(entity),
            MODULE_LADDER_FILTER if suite.ladder_node_id.is_none() => {
                suite.ladder_node_id = Some(*node_id);
                suite.ladder_entity = Some(entity);
            }
            _ => {}
        }
    }
    assert!(
        suite.mixer_node_id.is_some()
            && suite.mixer_entity.is_some()
            && suite.reverb_entity.is_some()
            && suite.ladder_node_id.is_some()
            && suite.ladder_entity.is_some(),
        "Eurorack Vibes must contain Mixer, Reverb, and Ladder Filter modules"
    );

    if let Some(ref is) = queries.interaction {
        suite.overview_zoom = if is.overview_zoom > MIN_VALID_OVERVIEW_ZOOM {
            is.overview_zoom
        } else {
            is.zoom_level
        };
        suite.overview_pan = is.overview_pan;
    }
    if suite.overview_pan == Vec2::ZERO
        && let Some(world_node) = queries.world_style.iter().next()
    {
        suite.overview_pan = Vec2::new(
            val_px_or_zero(world_node.left),
            val_px_or_zero(world_node.top),
        );
    }
}

fn refresh_added_node_entity(suite: &mut StressSuiteState, viewports: &ViewportNodeQuery) {
    if suite.added_node_entity.is_some() {
        return;
    }
    let Some(added_id) = suite.added_node_id else {
        return;
    };
    if let Some((entity, ..)) = viewports.iter().find(|(_, id, ..)| **id == added_id) {
        suite.added_node_entity = Some(entity);
    }
}

fn drive_choreography_step(
    vf: u32,
    commands: &mut Commands,
    suite: &mut StressSuiteState,
    queries: &mut StressSystemQueries,
) {
    match vf {
        PHASE_1_START => schedule_add_amplifier_node(commands, suite, queries),
        PHASE_2_START..=VF_DRAG_REVERB_RELEASE => drive_node_drag(vf, suite, queries),
        PHASE_3_START..=VF_ZOOM_OUT_END => drive_zoom_step(vf, suite, queries),
        PHASE_4_START..=VF_PAN_END => drive_pan_step(vf, suite, queries),
        PHASE_5_START => connect_amplifier_to_mixer(commands, suite, queries),
        VF_DISCONNECT_CABLE => disconnect_amplifier_from_mixer(commands, suite),
        PHASE_6_START..=VF_KNOB_SWEEP_END => drive_knob_sweep(vf, suite, queries),
        VF_REMOVE_NODE => schedule_remove_amplifier_node(commands, suite, queries),
        _ => {}
    }
}

fn schedule_add_amplifier_node(
    commands: &mut Commands,
    suite: &mut StressSuiteState,
    queries: &StressSystemQueries,
) {
    let mixer_pos =
        viewport_current_position(&queries.viewports, suite.mixer_entity).unwrap_or(Vec2::ZERO);
    let spawn_pos = mixer_pos + ADDED_NODE_SPAWN_OFFSET;
    let added_id = NodeId::new();
    let world_root = queries.world_entity_res.as_ref().map(|r| r.0);
    suite.added_node_id = Some(added_id);

    push_undo_command(commands, move |world| {
        let parent = resolve_world_root(world, world_root);
        AddNodeCommand::new(added_id, MODULE_AMPLIFIER.to_string(), spawn_pos, parent)
    });
}

fn drive_node_drag(vf: u32, suite: &mut StressSuiteState, queries: &mut StressSystemQueries) {
    let Some(ref mut interaction) = queries.interaction else {
        return;
    };
    match vf {
        PHASE_2_START => {
            suite.added_drag_origin =
                viewport_current_position(&queries.viewports, suite.added_node_entity);
        }
        VF_DRAG_REVERB_START => {
            suite.reverb_drag_origin =
                viewport_current_position(&queries.viewports, suite.reverb_entity);
        }
        _ => {}
    }

    if (PHASE_2_START..=VF_DRAG_ADDED_END).contains(&vf)
        && let (Some(ent), Some(origin)) = (suite.added_node_entity, suite.added_drag_origin)
    {
        let progress = (vf - PHASE_2_START) as f32 / (VF_DRAG_ADDED_END - PHASE_2_START) as f32;
        let offset = Vec2::new(
            -DRAG_ADDED_ARC_X_PX * (progress * PI).sin(),
            DRAG_ADDED_ARC_Y_PX * (progress * TAU).sin(),
        );
        apply_drag_frame(
            interaction,
            ent,
            origin + offset,
            &mut queries.viewports,
            &mut queries.tonarack_state,
        );
    } else if (VF_DRAG_REVERB_START..=VF_DRAG_REVERB_END).contains(&vf)
        && let (Some(ent), Some(origin)) = (suite.reverb_entity, suite.reverb_drag_origin)
    {
        let progress =
            (vf - VF_DRAG_REVERB_START) as f32 / (VF_DRAG_REVERB_END - VF_DRAG_REVERB_START) as f32;
        let offset = Vec2::new(
            DRAG_REVERB_ARC_X_PX * (progress * PI).sin(),
            -DRAG_REVERB_ARC_Y_PX * (progress * PI).sin(),
        );
        apply_drag_frame(
            interaction,
            ent,
            origin + offset,
            &mut queries.viewports,
            &mut queries.tonarack_state,
        );
    } else if matches!(vf, VF_DRAG_ADDED_RELEASE | VF_DRAG_REVERB_RELEASE) {
        interaction.dragging_node = None;
    }
}

fn apply_drag_frame(
    interaction: &mut InteractionState,
    entity: Entity,
    pos: Vec2,
    viewports: &mut ViewportNodeQuery,
    state: &mut TonaRackState,
) {
    interaction.mode = InteractionMode::Idle;
    interaction.dragging_node = Some(entity);
    if let Ok((_, node_id, _, mut phys, mut node, ..)) = viewports.get_mut(entity) {
        phys.current_position = pos;
        phys.target_position = pos;
        phys.velocity = Vec2::ZERO;
        node.left = Val::Px(pos.x);
        node.top = Val::Px(pos.y);
        if let Some(node_data) = state.nodes.get_mut(&node_id.0) {
            node_data.position = pos;
        }
    }
}

fn drive_zoom_step(vf: u32, suite: &StressSuiteState, queries: &mut StressSystemQueries) {
    let Some(ref mut is) = queries.interaction else {
        return;
    };
    is.user_has_navigated = true;
    is.zoom_focal_pos = Some(Vec2::new(
        WINDOW_WIDTH_PX as f32 * HALF,
        WINDOW_HEIGHT_PX as f32 * HALF,
    ));
    if vf <= VF_KEY_ZOOMED_IN {
        let t = ((vf - PHASE_3_START) as f32 / (VF_ZOOM_IN_RAMP_END - PHASE_3_START) as f32)
            .clamp(0.0, 1.0);
        is.target_world_pan = None;
        is.target_zoom_level = suite.overview_zoom + (ZOOM_IN_TARGET - suite.overview_zoom) * t;
    } else {
        let t = ((vf - VF_ZOOM_OUT_START) as f32
            / (VF_ZOOM_OUT_RAMP_END - VF_ZOOM_OUT_START) as f32)
            .clamp(0.0, 1.0);
        is.target_zoom_level = ZOOM_IN_TARGET + (suite.overview_zoom - ZOOM_IN_TARGET) * t;
        is.target_world_pan = Some(suite.overview_pan);
    }
}

fn drive_pan_step(vf: u32, suite: &StressSuiteState, queries: &mut StressSystemQueries) {
    let progress = (vf - PHASE_4_START) as f32 / (VF_PAN_END - PHASE_4_START) as f32;
    let dx = PAN_EXCURSION_X_PX * (progress * TAU).sin();
    let dy = PAN_EXCURSION_Y_PX * (progress * PAN_FIGURE8_Y_FREQ_MULT * TAU).sin();
    let target = suite.overview_pan + Vec2::new(dx, dy);

    if let Some(ref mut is) = queries.interaction {
        is.user_has_navigated = true;
        is.target_world_pan = None;
    }
    if let Some(mut world_node) = queries.world_style.iter_mut().next() {
        world_node.left = Val::Px(target.x);
        world_node.top = Val::Px(target.y);
    }
}

fn connect_amplifier_to_mixer(
    commands: &mut Commands,
    suite: &StressSuiteState,
    queries: &mut StressSystemQueries,
) {
    let (Some(amp_id), Some(mixer_id)) = (suite.added_node_id, suite.mixer_node_id) else {
        panic!("Missing Amplifier or Mixer NodeId during Phase 5 cable connect");
    };
    let replaced = spawn_connection(
        &mut queries.audio_graph,
        &mut queries.tonarack_state,
        amp_id,
        PIN_OUT.to_string(),
        mixer_id,
        PIN_IN3.to_string(),
    );
    assert!(
        replaced.is_none(),
        "Expected Mixer:{PIN_IN3} to be unoccupied on {EXPECTED_PRESET_NAME}"
    );
    commands.write_message(WireConnected(Wire {
        source_node: amp_id,
        source_pin: PIN_OUT.to_string(),
        target_node: mixer_id,
        target_pin: PIN_IN3.to_string(),
    }));
}

fn disconnect_amplifier_from_mixer(commands: &mut Commands, suite: &StressSuiteState) {
    let (Some(amp_id), Some(mixer_id)) = (suite.added_node_id, suite.mixer_node_id) else {
        panic!("Missing Amplifier or Mixer NodeId during Phase 5 cable disconnect");
    };
    push_undo_command(commands, move |_| {
        RemoveConnectionCommand::new(amp_id, PIN_OUT.to_string(), mixer_id, PIN_IN3.to_string())
    });
}

fn drive_knob_sweep(vf: u32, suite: &StressSuiteState, queries: &mut StressSystemQueries) {
    let (Some(ladder_id), Some(ladder_ent)) = (suite.ladder_node_id, suite.ladder_entity) else {
        return;
    };
    let progress = (vf - PHASE_6_START) as f32 / (VF_KNOB_SWEEP_END - PHASE_6_START) as f32;
    let cutoff_hz = if progress <= HALF {
        LADDER_CUTOFF_START_HZ + (LADDER_CUTOFF_LOW_HZ - LADDER_CUTOFF_START_HZ) * (progress / HALF)
    } else {
        LADDER_CUTOFF_LOW_HZ
            + (LADDER_CUTOFF_FINAL_HZ - LADDER_CUTOFF_LOW_HZ) * ((progress - HALF) / HALF)
    };
    queries.app_events.write(AppEvent::ParameterChange {
        node_id: ladder_id.0,
        param_name: PARAM_CUTOFF.to_string(),
        value: cutoff_hz,
    });
    for (knob_ent, mut knob) in &mut queries.knobs {
        if knob.param_name == PARAM_CUTOFF && has_ancestor(knob_ent, ladder_ent, &queries.parents) {
            knob.value = cutoff_hz;
            knob.effective_value = cutoff_hz;
        }
    }
}

fn schedule_remove_amplifier_node(
    commands: &mut Commands,
    suite: &StressSuiteState,
    queries: &StressSystemQueries,
) {
    let amp_id = suite
        .added_node_id
        .expect("Missing added Amplifier NodeId during Phase 6 removal");
    let world_root = queries.world_entity_res.as_ref().map(|r| r.0);
    push_undo_command(commands, move |world| {
        let parent = resolve_world_root(world, world_root);
        RemoveNodeCommand::new(amp_id, MODULE_AMPLIFIER.to_string(), parent)
    });
}

fn sample_and_verify_frame(vf: u32, suite: &mut StressSuiteState, queries: &StressSystemQueries) {
    let transport = queries
        .transport
        .as_deref()
        .expect("Transport resource must exist during stress run");
    assert!(
        transport.is_playing,
        "Frame {vf}: Transport stopped playing"
    );
    assert!(
        (transport.bpm - EXPECTED_BPM).abs() < BPM_TOLERANCE,
        "Frame {vf}: Expected BPM ~{EXPECTED_BPM}, got {}",
        transport.bpm
    );
    assert!(
        transport.position_beats.is_finite(),
        "Frame {vf}: Transport::position_beats became non-finite"
    );
    suite.transport_beats.push(transport.position_beats);

    if (PHASE_2_START..=VF_DRAG_ADDED_END).contains(&vf)
        && let (Some(ent), Some(origin)) = (suite.added_node_entity, suite.added_drag_origin)
        && let Ok((_, _, _, phys, ..)) = queries.viewports.get(ent)
    {
        suite.verifications.max_added_node_drag_px = suite
            .verifications
            .max_added_node_drag_px
            .max(phys.current_position.distance(origin));
    }
    if (VF_DRAG_REVERB_START..=VF_DRAG_REVERB_END).contains(&vf)
        && let (Some(ent), Some(origin)) = (suite.reverb_entity, suite.reverb_drag_origin)
        && let Ok((_, _, _, phys, ..)) = queries.viewports.get(ent)
    {
        suite.verifications.max_reverb_drag_px = suite
            .verifications
            .max_reverb_drag_px
            .max(phys.current_position.distance(origin));
    }
    if let Some(ref is) = queries.interaction {
        suite.verifications.peak_zoom_level =
            suite.verifications.peak_zoom_level.max(is.zoom_level);
    }
    if (PHASE_4_START..=VF_PAN_END).contains(&vf)
        && let Some(world_node) = queries.world_style.iter().next()
    {
        let pan = Vec2::new(
            val_px_or_zero(world_node.left),
            val_px_or_zero(world_node.top),
        );
        suite.verifications.max_pan_excursion_px = suite
            .verifications
            .max_pan_excursion_px
            .max(pan.distance(suite.overview_pan));
    }
    verify_phase_milestones(vf, suite, queries);
}

fn verify_phase_milestones(vf: u32, suite: &mut StressSuiteState, queries: &StressSystemQueries) {
    match vf {
        VF_VERIFY_NODE_ADDED => {
            let added_ent = suite
                .added_node_entity
                .expect("Phase 1: Added Amplifier entity must exist");
            let expected = suite.verifications.baseline_node_count + 1;
            assert_eq!(queries.viewports.iter().count(), expected);
            assert_eq!(queries.tonarack_state.nodes.len(), expected);
            assert_no_overlap_for_entity(added_ent, &queries.viewports);
            suite.verifications.node_added_verified = true;
        }
        VF_DRAG_REVERB_RELEASE => {
            assert!(
                suite.verifications.max_added_node_drag_px >= MIN_NODE_DRAG_DISTANCE_PX
                    && suite.verifications.max_reverb_drag_px >= MIN_NODE_DRAG_DISTANCE_PX,
                "Phase 2 drag distances too small: amp={:.1}px reverb={:.1}px",
                suite.verifications.max_added_node_drag_px,
                suite.verifications.max_reverb_drag_px
            );
            suite.verifications.node_moved_verified = true;
        }
        VF_KEY_ZOOMED_IN => {
            let zoom = queries
                .interaction
                .as_ref()
                .expect("InteractionState")
                .zoom_level;
            let effective_zoom =
                effective_graph_zoom(queries.ui_scale.0, queries.scaler_tf.iter().next());
            assert!(
                zoom >= ZOOM_IN_VERIFY_MIN,
                "Phase 3 zoom-in {zoom:.3}x < {ZOOM_IN_VERIFY_MIN}x"
            );
            assert!(
                (effective_zoom - zoom).abs() < ZOOM_RETURN_TOLERANCE,
                "Phase 3 effective zoom ({effective_zoom:.3}) drifted from zoom_level ({zoom:.3})"
            );
            suite.zoom_in_verified = true;
        }
        VF_KEY_ZOOMED_OUT => {
            let zoom = queries
                .interaction
                .as_ref()
                .expect("InteractionState")
                .zoom_level;
            assert!(
                suite.zoom_in_verified
                    && (zoom - suite.overview_zoom).abs() <= ZOOM_RETURN_TOLERANCE,
                "Phase 3 zoom-out {zoom:.3}x did not return to overview {:.3}x",
                suite.overview_zoom
            );
            suite.verifications.zoom_verified = true;
        }
        VF_PAN_END => {
            assert!(
                suite.verifications.max_pan_excursion_px >= MIN_PAN_EXCURSION_VERIFY_PX,
                "Phase 4 pan excursion {:.1}px < {MIN_PAN_EXCURSION_VERIFY_PX}px",
                suite.verifications.max_pan_excursion_px
            );
            if let Some(world_node) = queries.world_style.iter().next() {
                let err = Vec2::new(
                    val_px_or_zero(world_node.left),
                    val_px_or_zero(world_node.top),
                )
                .distance(suite.overview_pan);
                assert!(
                    err <= MAX_PAN_RETURN_ERROR_PX,
                    "Phase 4 pan return error {err:.2}px"
                );
            }
            suite.verifications.pan_verified = true;
        }
        VF_KEY_CABLE_CONNECTED => verify_cable_connected_and_mixer_growth(suite, queries),
        VF_KEY_CABLE_DISCONNECTED => verify_cable_disconnected(suite, queries),
        VF_VERIFY_KNOB_SWEPT => verify_ladder_cutoff_swept(suite, queries),
        VF_KEY_NODE_REMOVED => verify_node_removed(suite, queries),
        VF_FINAL_FRAME => {
            assert_eq!(
                queries.viewports.iter().count(),
                suite.verifications.baseline_node_count,
                "Phase 7 final node count must equal baseline"
            );
            if let Some(ref font_atlases) = queries.font_atlases {
                suite.verifications.font_atlas_keys = font_atlases.len();
                if let Some(ref images) = queries.images {
                    suite.verifications.font_atlas_bytes = font_atlases.total_bytes(images);
                }
            }
        }
        _ => {}
    }
}

fn verify_cable_connected_and_mixer_growth(
    suite: &mut StressSuiteState,
    queries: &StressSystemQueries,
) {
    let (Some(amp_id), Some(mixer_id), Some(mixer_ent)) =
        (suite.added_node_id, suite.mixer_node_id, suite.mixer_entity)
    else {
        panic!("Missing Amplifier/Mixer handles for Phase 5 verification");
    };
    assert!(
        has_amp_mixer_wire(&queries.audio_graph, amp_id, mixer_id),
        "Phase 5: AudioGraph.wires missing Amplifier:{PIN_OUT} -> Mixer:{PIN_IN3}"
    );
    assert!(
        has_amp_mixer_cable(&queries.cables, amp_id, mixer_id),
        "Phase 5: Cable3d missing for Amplifier:{PIN_OUT} -> Mixer:{PIN_IN3}"
    );
    let in4_visible = queries.ports.iter().any(|(port, node)| {
        port.node_id == mixer_id
            && port.is_input
            && port.pin_id == PIN_IN4
            && node.display != Display::None
    });
    assert!(
        in4_visible,
        "Phase 5: Mixer must auto-grow visible '{PIN_IN4}' spare port"
    );
    let gain3_visible = queries.param_items.iter().any(|(ent, item, node)| {
        item.param_name == PARAM_GAIN3
            && node.display != Display::None
            && has_ancestor(ent, mixer_ent, &queries.parents)
    });
    assert!(
        gain3_visible,
        "Phase 5: Collapsed Mixer must auto-reveal '{PARAM_GAIN3}' (Gain 3) knob"
    );
    suite.verifications.cable_connected_verified = true;
}

fn verify_cable_disconnected(suite: &mut StressSuiteState, queries: &StressSystemQueries) {
    let (Some(amp_id), Some(mixer_id)) = (suite.added_node_id, suite.mixer_node_id) else {
        panic!("Missing Amplifier/Mixer NodeIds for Phase 5 disconnect verification");
    };
    assert!(
        !has_amp_mixer_wire(&queries.audio_graph, amp_id, mixer_id),
        "Phase 5: Disconnected wire remained in AudioGraph.wires"
    );
    assert!(
        !has_amp_mixer_cable(&queries.cables, amp_id, mixer_id),
        "Phase 5: Disconnected Cable3d did not despawn"
    );
    suite.verifications.cable_disconnected_verified = true;
}

fn verify_ladder_cutoff_swept(suite: &mut StressSuiteState, queries: &StressSystemQueries) {
    let ladder_id = suite.ladder_node_id.expect("Ladder Filter NodeId");
    match queries
        .tonarack_state
        .nodes
        .get(&ladder_id.0)
        .and_then(|nd| nd.state.get_parameter(PARAM_CUTOFF))
    {
        Some(DataValue::Control(val)) => {
            assert!(
                (val - LADDER_CUTOFF_FINAL_HZ).abs() <= LADDER_CUTOFF_VERIFY_EPS,
                "Phase 6: Ladder Filter cutoff {val:.1} Hz != {LADDER_CUTOFF_FINAL_HZ} Hz"
            );
            suite.verifications.knob_tweaked_verified = true;
        }
        other => panic!("Phase 6: Unexpected Ladder Filter cutoff value: {other:?}"),
    }
}

fn verify_node_removed(suite: &mut StressSuiteState, queries: &StressSystemQueries) {
    let amp_id = suite.added_node_id.expect("Added Amplifier NodeId");
    let baseline_n = suite.verifications.baseline_node_count;
    assert_eq!(queries.viewports.iter().count(), baseline_n);
    assert_eq!(queries.tonarack_state.nodes.len(), baseline_n);
    assert!(!queries.tonarack_state.nodes.contains_key(&amp_id.0));
    assert!(!queries.viewports.iter().any(|(_, id, ..)| *id == amp_id));
    assert_eq!(
        queries.audio_graph.wires.len(),
        suite.verifications.baseline_wire_count
    );
    suite.verifications.node_removed_verified = true;
}

fn assert_no_overlap_for_entity(target: Entity, viewports: &ViewportNodeQuery) {
    let Ok((_, _, target_mod, _, _, target_ugt, target_cn)) = viewports.get(target) else {
        panic!("Target entity {target:?} missing from NodeViewport query");
    };
    let target_scale = target_ugt
        .as_daffine2()
        .matrix2
        .x_axis
        .length()
        .max(MIN_TRANSFORM_SCALE_EPS) as f32;
    let target_size = target_cn.size() * target_scale;
    assert!(
        target_size.x > MIN_COMPUTED_CARD_EXTENT_PX && target_size.y > MIN_COMPUTED_CARD_EXTENT_PX,
        "Added node '{}' has zero computed layout size: {target_size:?}",
        target_mod.0
    );
    for (other_ent, _, other_mod, _, _, other_ugt, other_cn) in viewports {
        let other_scale = other_ugt
            .as_daffine2()
            .matrix2
            .x_axis
            .length()
            .max(MIN_TRANSFORM_SCALE_EPS) as f32;
        let other_size = other_cn.size() * other_scale;
        if other_ent == target
            || other_size.x <= MIN_COMPUTED_CARD_EXTENT_PX
            || other_size.y <= MIN_COMPUTED_CARD_EXTENT_PX
        {
            continue;
        }
        let ox = f32::midpoint(target_size.x, other_size.x)
            - (target_ugt.translation.x - other_ugt.translation.x).abs();
        let oy = f32::midpoint(target_size.y, other_size.y)
            - (target_ugt.translation.y - other_ugt.translation.y).abs();
        assert!(
            !(ox > OVERLAP_TOLERANCE_PX && oy > OVERLAP_TOLERANCE_PX),
            "Physics failed to separate '{}' from '{}' (overlap={ox:.1}x{oy:.1}px)",
            target_mod.0,
            other_mod.0
        );
    }
}

pub fn on_stress_screenshot_captured(
    trigger: On<ScreenshotCaptured>,
    mut suite: ResMut<StressSuiteState>,
    mut profiler: ResMut<FrameProfiler>,
    shared_out: Res<SharedRunOutput>,
    mut exit: MessageWriter<AppExit>,
) {
    profiler.harness_overhead = true;
    let img = trigger
        .event()
        .image
        .clone()
        .try_into_dynamic()
        .expect("convert screenshot to DynamicImage");

    let vf = suite.vf;
    write_ppm(&img, &suite.frames_dir.join(format!("frame_{vf:04}.ppm")));
    if let Some(keyframe_name) = keyframe_name_for(vf) {
        let png_path = suite.artifact_dir.join(keyframe_name);
        img.save(&png_path)
            .unwrap_or_else(|e| panic!("save keyframe {}: {e}", png_path.display()));
        println!("STRESS_KEYFRAME saved: {}", png_path.display());
    }

    suite.vf += 1;
    if suite.vf >= TOTAL_VIDEO_FRAMES {
        suite.stage = FrameStage::Done;
        let captured = CapturedRunData {
            frame_samples: profiler.samples.clone(),
            transport_beats: suite.transport_beats.clone(),
            verifications: suite.verifications.clone(),
        };
        {
            let mut slot = shared_out.0.lock().expect("lock SharedRunOutput");
            *slot = Some(captured);
        }
        exit.write(AppExit::Success);
    } else {
        suite.stage = FrameStage::ExecuteAndMeasure;
    }
}

// =============================================================================
