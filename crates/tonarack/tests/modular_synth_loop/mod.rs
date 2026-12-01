//! Telemetry queries, milestone invariant checks, and frame action choreography
//! for `modular_synth_loop_and_views_test`.

use std::collections::BTreeSet;

use bevy::{
    ecs::system::{RunSystemOnce, SystemParam},
    prelude::*,
    window::PrimaryWindow,
};
use tonarack::{
    audio::{graph::NodeId, music::Transport},
    core::{module::ModuleTypeComponent, state::TonaRackState},
    modules::{
        lfo::LfoScopePoint,
        universal_sequencer::{
            SequencerAutomationBar, SequencerCompactStepCell, SequencerLengthButton, SequencerRoot,
            SequencerStepButton, SequencerTrackButton, SequencerViewMode, SequencerViewModeButton,
            handle_sequencer_length_interactions, handle_track_interactions,
            handle_view_mode_interactions,
        },
        visualizer::VisualizerBar,
    },
    ui::{
        diagnostics_overlay::DiagnosticsOverlayState,
        editor::OverlayCamera,
        interaction::InteractionState,
        library_browser::{LibraryBrowserModal, spawn_library_browser_modal},
        top_panel::{
            BpmDecreaseButton, BpmDisplay, BpmIncreaseButton, EditMenu, FileMenu, TopPanel,
            TransportLoopBeatText, TransportLoopButton, TransportPlayPauseButton,
        },
        widgets::{
            Selected,
            cables_3d::Cable3d,
            documentation_modal::{DocumentationModal, spawn_documentation_modal},
            expansion::{NodeExpansion, ParameterItem},
            keyboard::{
                KeyboardChordModeButton, KeyboardHoldButton, KeyboardLayoutModeButton,
                KeyboardOctaveButton, KeyboardOctaveText, KeyboardToggleButton, VirtualKey,
                VirtualKeyboardRoot,
            },
            knob::{Knob, KnobLabelText},
            minimap::Minimap,
            node::NodeViewport,
            synth_pad::SynthMorphPad,
        },
    },
};
use vut::Interaction;

pub const COMPACT_WINDOW_W: f32 = 1280.0;
pub const COMPACT_WINDOW_H: f32 = 720.0;
pub const FULLHD_WINDOW_W: f32 = 1920.0;
pub const FULLHD_WINDOW_H: f32 = 1080.0;
pub const JITTER_EPSILON_PX: f32 = 0.75;
const ORBIT_RADIUS_X: f32 = 0.30;
const ORBIT_CENTER_X: f32 = 0.56;
const ORBIT_RADIUS_Y: f32 = 0.28;
const ORBIT_CENTER_Y: f32 = 0.42;
const HIGH_ZOOM_MODAL_TEST: f32 = 1.80;

#[derive(Resource, Default)]
pub struct LoopSuiteState {
    pub warmup: u32,
    pub vf: u32,
    pub awaiting_capture: bool,
    pub step_prepared: bool,
    pub observed_compact_steps: BTreeSet<usize>,
    pub loop_wrap_count: usize,
    pub last_playhead_step: Option<usize>,
    pub observed_beat_labels: BTreeSet<String>,
    pub top_panel_baseline_width: Option<f32>,
    pub max_top_panel_width_delta: f32,
    pub kb_hold_baseline_width: Option<f32>,
    pub kb_chord_baseline_width: Option<f32>,
    pub kb_mode_baseline_width: Option<f32>,
    pub max_kb_pill_width_delta: f32,
    pub visualizer_active_frames: u32,
    pub lfo_min_pct: f32,
    pub lfo_max_pct: f32,
    pub max_cable_rms: f32,
    pub paused_step_snapshot: Option<usize>,
    pub minimap_pan_before: Option<Vec2>,
    pub truncated_labels: Vec<String>,
}

#[derive(SystemParam)]
pub struct LoopTelemetryQueries<'w, 's> {
    pub transport: Option<Res<'w, Transport>>,
    pub top_panel: Query<'w, 's, &'static ComputedNode, With<TopPanel>>,
    pub beat_text: Query<'w, 's, &'static Text, With<TransportLoopBeatText>>,
    pub bpm_text: Query<'w, 's, &'static Text, With<BpmDisplay>>,
    pub vis_bars: Query<'w, 's, &'static Node, With<VisualizerBar>>,
    pub lfo_pts: Query<'w, 's, &'static Node, With<LfoScopePoint>>,
    pub cables: Query<'w, 's, &'static Cable3d>,
    pub kb_hold: Query<'w, 's, &'static ComputedNode, With<KeyboardHoldButton>>,
    pub kb_chord: Query<'w, 's, &'static ComputedNode, With<KeyboardChordModeButton>>,
    pub kb_mode: Query<'w, 's, &'static ComputedNode, With<KeyboardLayoutModeButton>>,
    pub kb_oct_text: Query<'w, 's, &'static Text, With<KeyboardOctaveText>>,
    pub kb_root: Query<'w, 's, &'static Node, With<VirtualKeyboardRoot>>,
    pub knob_labels: Query<'w, 's, &'static Text, With<KnobLabelText>>,
    pub compact_cells: Query<'w, 's, &'static SequencerCompactStepCell>,
    pub step_buttons: Query<'w, 's, &'static SequencerStepButton>,
    pub auto_bars: Query<'w, 's, &'static SequencerAutomationBar>,
    pub seq_root: Query<'w, 's, &'static Node, With<SequencerRoot>>,
    pub param_items: Query<'w, 's, (&'static ParameterItem, &'static Node)>,
    pub library_modal: Query<
        'w,
        's,
        (&'static bevy::ui::UiGlobalTransform, &'static ComputedNode),
        With<LibraryBrowserModal>,
    >,
    pub doc_modal: Query<'w, 's, Entity, With<DocumentationModal>>,
    pub viewports: Query<
        'w,
        's,
        (
            Entity,
            &'static ModuleTypeComponent,
            &'static NodeId,
            &'static bevy::ui::UiGlobalTransform,
            &'static ComputedNode,
        ),
        With<NodeViewport>,
    >,
    pub interaction: Option<Res<'w, InteractionState>>,
}

pub fn verify_final_loop_invariants(suite: &LoopSuiteState) {
    println!(
        "LOOP_SUMMARY steps_visited={}/16 wraps={} beat_labels={} vis_active_frames={} lfo_span={:.1}%..{:.1}% cable_rms_peak={:.3} top_bar_jitter={:.3}px kb_pill_jitter={:.3}px truncated={:?}",
        suite.observed_compact_steps.len(),
        suite.loop_wrap_count,
        suite.observed_beat_labels.len(),
        suite.visualizer_active_frames,
        suite.lfo_min_pct,
        suite.lfo_max_pct,
        suite.max_cable_rms,
        suite.max_top_panel_width_delta,
        suite.max_kb_pill_width_delta,
        suite.truncated_labels,
    );
    assert!(
        suite.observed_compact_steps.len() >= 14,
        "Sequencer playhead must sweep across the 16-step loop (saw {:?})",
        suite.observed_compact_steps
    );
    assert!(
        suite.loop_wrap_count >= 2,
        "Sequencer playhead must wrap seamlessly across multiple loop cycles (wraps={})",
        suite.loop_wrap_count
    );
    assert!(
        suite.observed_beat_labels.len() >= 8,
        "TopPanel Bar.Beat indicator must advance across beats (saw {:?})",
        suite.observed_beat_labels
    );
    assert!(
        suite.max_top_panel_width_delta <= JITTER_EPSILON_PX,
        "TopPanel width jittered by {:.3}px across BPM 95..140 and Bar.Beat loop wraps!",
        suite.max_top_panel_width_delta
    );
    assert!(
        suite.max_kb_pill_width_delta <= JITTER_EPSILON_PX,
        "VirtualKeyboard header pills jittered by {:.3}px across Hold/Chord/Mode changes!",
        suite.max_kb_pill_width_delta
    );
    assert!(
        suite.visualizer_active_frames >= 115,
        "Visualizer must remain smoothly active across playing loop frames (got {})",
        suite.visualizer_active_frames
    );
    assert!(
        suite.lfo_max_pct - suite.lfo_min_pct >= 25.0,
        "LFO scope must display live bipolar oscillation (span {:.1}..{:.1}%)",
        suite.lfo_min_pct,
        suite.lfo_max_pct
    );
    assert!(
        suite.max_cable_rms > 0.05,
        "Active patch cables must receive live non-zero signal energy (max={:.4})",
        suite.max_cable_rms
    );
    assert!(
        suite.truncated_labels.is_empty(),
        "Found truncated '..' knob labels: {:?}",
        suite.truncated_labels
    );
}

pub fn sample_frame_telemetry(
    suite: &mut LoopSuiteState,
    vf: u32,
    window: &Window,
    telem: &LoopTelemetryQueries,
) {
    if let Some(ref t) = telem.transport
        && t.is_playing
        && t.position_beats.is_finite()
    {
        let step = ((t.position_beats * 4.0).floor() as i64).rem_euclid(16) as usize;
        if let Some(prev) = suite.last_playhead_step
            && prev >= 12
            && step <= 3
        {
            suite.loop_wrap_count += 1;
        }
        suite.last_playhead_step = Some(step);
        suite.observed_compact_steps.insert(step);
    }

    if let Some(bt) = telem.beat_text.iter().next()
        && !bt.0.is_empty()
    {
        suite.observed_beat_labels.insert(bt.0.clone());
    }

    if (4..154).contains(&vf)
        && let Some(cn) = telem.top_panel.iter().next()
        && cn.size().x > 50.0
    {
        let w = cn.size().x;
        let base = *suite.top_panel_baseline_width.get_or_insert(w);
        suite.max_top_panel_width_delta = suite.max_top_panel_width_delta.max((w - base).abs());
    }

    if (122..=132).contains(&vf)
        && telem
            .kb_root
            .iter()
            .next()
            .is_some_and(|n| n.display == Display::Flex)
    {
        for (slot, size_opt) in [
            (
                &mut suite.kb_hold_baseline_width,
                telem.kb_hold.iter().next().map(ComputedNode::size),
            ),
            (
                &mut suite.kb_chord_baseline_width,
                telem.kb_chord.iter().next().map(ComputedNode::size),
            ),
            (
                &mut suite.kb_mode_baseline_width,
                telem.kb_mode.iter().next().map(ComputedNode::size),
            ),
        ] {
            if let Some(sz) = size_opt
                && sz.x > 10.0
            {
                let b = *slot.get_or_insert(sz.x);
                suite.max_kb_pill_width_delta = suite.max_kb_pill_width_delta.max((sz.x - b).abs());
            }
        }
    }

    let mut max_bar = 0.0_f32;
    for node in &telem.vis_bars {
        if let Val::Percent(p) = node.height {
            assert!(
                p.is_finite() && (0.0..=100.0).contains(&p),
                "Invalid Visualizer bar {p}"
            );
            max_bar = max_bar.max(p);
        }
    }
    if max_bar > 8.0 {
        suite.visualizer_active_frames += 1;
    }

    for node in &telem.lfo_pts {
        if let Val::Percent(b) = node.bottom {
            assert!(b.is_finite(), "Non-finite LFO scope bottom");
            suite.lfo_min_pct = suite.lfo_min_pct.min(b);
            suite.lfo_max_pct = suite.lfo_max_pct.max(b);
        }
    }

    for cable in &telem.cables {
        assert!(cable.rms_level.is_finite(), "Non-finite cable rms_level");
        suite.max_cable_rms = suite.max_cable_rms.max(cable.rms_level);
    }

    for lbl in &telem.knob_labels {
        if lbl.0.contains("..") && !suite.truncated_labels.contains(&lbl.0) {
            suite.truncated_labels.push(lbl.0.clone());
        }
    }

    verify_milestone_frame(suite, vf, window, telem);
}

fn verify_milestone_frame(
    suite: &mut LoopSuiteState,
    vf: u32,
    window: &Window,
    telem: &LoopTelemetryQueries,
) {
    match vf {
        6 => {
            assert!(
                telem.compact_cells.iter().count() >= 64,
                "Collapsed Universal Sequencer must mount 4x16 compact LED matrix"
            );
        }
        66 => {
            assert!(
                telem.seq_root.iter().any(|n| n.display == Display::Flex),
                "Expanded Universal Sequencer must reveal SequencerRoot"
            );
            assert!(
                telem.step_buttons.iter().count() >= 16,
                "Expanded Universal Sequencer must mount >= 16 step buttons"
            );
        }
        78 => {
            let step_count = telem.step_buttons.iter().count();
            assert!(
                step_count >= 128,
                "32-step Universal Sequencer mode must mount 4x32 step buttons (got {step_count})"
            );
        }
        88 => {
            let bar_count = telem.auto_bars.iter().count();
            assert!(
                bar_count >= 16,
                "Velocity mode must mount >= 16 live automation bars (got {bar_count})"
            );
        }
        102 => {
            let visible_poly_adsr = telem
                .param_items
                .iter()
                .filter(|(pi, n)| {
                    n.display == Display::Flex
                        && matches!(
                            pi.param_name.as_str(),
                            "attack" | "decay" | "sustain" | "release" | "resonance"
                        )
                })
                .count();
            assert!(
                visible_poly_adsr >= 4,
                "Expanded Poly Synth must reveal ADSR/resonance controls (visible={visible_poly_adsr})"
            );
        }
        115 => {
            suite.paused_step_snapshot = telem
                .transport
                .as_ref()
                .map(|t| ((t.position_beats * 4.0).floor() as i64).rem_euclid(16) as usize);
        }
        117 => {
            let now_step = telem
                .transport
                .as_ref()
                .map(|t| ((t.position_beats * 4.0).floor() as i64).rem_euclid(16) as usize);
            assert_eq!(
                telem.transport.as_ref().map(|t| t.is_playing),
                Some(false),
                "TransportPlayPauseButton must pause Transport"
            );
            assert_eq!(
                now_step, suite.paused_step_snapshot,
                "Sequencer playhead must freeze cleanly while paused"
            );
        }
        128 => {
            let oct = telem.kb_oct_text.iter().next().map(|t| t.0.as_str());
            assert_eq!(oct, Some("C5"), "Octave Up must shift keyboard root to C5");
        }
        131 => {
            let bpm = telem.bpm_text.iter().next().map(|t| t.0.as_str());
            assert!(
                bpm.is_some_and(|s| s != "120.0"),
                "BPM button must update BpmDisplay live (got {bpm:?})"
            );
        }
        142 => {
            assert!(
                !telem.doc_modal.is_empty(),
                "DocumentationModal must be open at vf=142"
            );
        }
        144 => {
            assert!(
                telem.doc_modal.is_empty(),
                "Escape key must dismiss DocumentationModal cleanly"
            );
        }
        148 => {
            if let (Some(before), Some(is)) =
                (suite.minimap_pan_before, telem.interaction.as_deref())
            {
                assert!(
                    (is.overview_pan - before).length() > 0.0 || is.user_has_navigated,
                    "Clicking/dragging Minimap must engage user viewport navigation"
                );
            }
        }
        162 => {
            let (ugt, cn) = telem
                .library_modal
                .iter()
                .next()
                .expect("LibraryBrowserModal open at 1280x720 high-zoom frame 162");
            let sz = cn.size();
            assert!(
                sz.x <= window.physical_width() as f32 + 2.0
                    && sz.y <= window.physical_height() as f32 + 2.0
                    && ugt.translation.x - sz.x * 0.5 >= -2.0
                    && ugt.translation.y - sz.y * 0.5 >= -2.0,
                "LibraryBrowserModal ({sz:?} at {:?}) must fit inside 1280x720 viewport even at 1.8x UiScale!",
                ugt.translation
            );
        }
        _ => {}
    }
    assert!(
        telem.viewports.iter().count() >= 4,
        "Expected active modular synth node cards at vf={vf}"
    );
}

fn press_entity_once<S, Marker>(world: &mut World, entity: Option<Entity>, system: S)
where
    S: IntoSystem<(), (), Marker> + 'static,
{
    if let Some(ent) = entity {
        if let Some(mut inter) = world.get_mut::<Interaction>(ent) {
            *inter = Interaction::Pressed;
        }
        world
            .run_system_once(system)
            .expect("run button handler system once");
        if let Some(mut inter) = world.get_mut::<Interaction>(ent) {
            *inter = Interaction::None;
        }
    }
}

fn press_button_once<M: Component, S, Marker>(world: &mut World, system: S)
where
    S: IntoSystem<(), (), Marker> + 'static,
{
    let btn = world.query_filtered::<Entity, With<M>>().iter(world).next();
    press_entity_once(world, btn, system);
}

fn mirror_bar1_notes_into_bar2(world: &mut World) {
    let Some(mut state) = world.get_resource_mut::<TonaRackState>() else {
        return;
    };
    for node in state.nodes.values_mut() {
        let Some(seq) = node
            .state
            .as_any_mut()
            .downcast_mut::<tonarack::core::data_model::SequencerState>()
        else {
            continue;
        };
        let pat_idx = seq.current_pattern_index;
        for track in &mut seq.sequencer_data.tracks {
            let Some(pat) = track.patterns.get_mut(pat_idx) else {
                continue;
            };
            pat.length = 32;
            let bar2: Vec<_> = pat
                .notes
                .iter()
                .filter(|n| n.step < 16.0)
                .map(|n| {
                    let mut dup = n.clone();
                    dup.step += 16.0;
                    dup
                })
                .collect();
            for n in bar2 {
                if !pat.notes.iter().any(|e| (e.step - n.step).abs() < 0.01) {
                    pat.add_note(n);
                }
            }
        }
    }
}

fn select_only_module(world: &mut World, target_name: Option<&str>) {
    let all_nodes: Vec<(Entity, String)> = world
        .query_filtered::<(Entity, &ModuleTypeComponent), With<NodeViewport>>()
        .iter(world)
        .map(|(e, mt)| (e, mt.0.clone()))
        .collect();
    let mut focused = None;
    for (ent, name) in all_nodes {
        let pick = target_name.is_some_and(|want| name == want && focused.is_none());
        if pick {
            focused = Some(ent);
            world.entity_mut(ent).insert(Selected);
            if let Some(mut exp) = world.get_mut::<NodeExpansion>(ent) {
                exp.user_selected = true;
                exp.target_expanded = true;
            }
        } else {
            world.entity_mut(ent).remove::<Selected>();
            if let Some(mut exp) = world.get_mut::<NodeExpansion>(ent) {
                exp.user_selected = false;
                exp.target_expanded = false;
            }
        }
    }
    if let Some(mut is) = world.get_resource_mut::<InteractionState>() {
        is.focused_node = focused;
    }
}

pub fn schedule_frame_actions(commands: &mut Commands, suite: &mut LoopSuiteState, vf: u32) {
    match vf {
        1 => {
            commands.queue(|world: &mut World| {
                let lfo_uuid = world
                    .query::<(&ModuleTypeComponent, &NodeId)>()
                    .iter(world)
                    .find(|(mt, _)| mt.0 == "LFO")
                    .map(|(_, id)| id.0);
                if let Some(uuid) = lfo_uuid {
                    if let Some(mut st) = world.get_resource_mut::<TonaRackState>()
                        && let Some(nd) = st.nodes.get_mut(&uuid)
                    {
                        nd.state
                            .set_parameter("rate", audio_engine::graph::DataValue::Control(2.5));
                    }
                    let knob_ents: Vec<Entity> = world
                        .query::<(Entity, &Knob)>()
                        .iter(world)
                        .filter(|(_, k)| k.param_name == "rate" && (k.value - 0.3).abs() < 0.1)
                        .map(|(e, _)| e)
                        .collect();
                    for ke in knob_ents {
                        if let Some(mut k) = world.get_mut::<Knob>(ke) {
                            k.value = 2.5;
                            k.effective_value = 2.5;
                        }
                    }
                    world.write_message(tonarack::core::events::AppEvent::ParameterChange {
                        node_id: uuid,
                        param_name: "rate".to_string(),
                        value: 2.5,
                    });
                }
            });
        }
        60 => {
            commands.queue(|world: &mut World| {
                select_only_module(world, Some("Universal Sequencer"));
            });
        }
        74 => {
            commands.queue(|world: &mut World| {
                let sy1 = world
                    .query::<(Entity, &SequencerTrackButton)>()
                    .iter(world)
                    .find(|(_, b)| b.index == 1)
                    .map(|(e, _)| e);
                press_entity_once(world, sy1, handle_track_interactions);
                let len32 = world
                    .query::<(Entity, &SequencerLengthButton)>()
                    .iter(world)
                    .find(|(_, b)| b.length == 32)
                    .map(|(e, _)| e);
                press_entity_once(world, len32, handle_sequencer_length_interactions);
                mirror_bar1_notes_into_bar2(world);
            });
        }
        84 => {
            commands.queue(|world: &mut World| {
                let len16 = world
                    .query::<(Entity, &SequencerLengthButton)>()
                    .iter(world)
                    .find(|(_, b)| b.length == 16)
                    .map(|(e, _)| e);
                press_entity_once(world, len16, handle_sequencer_length_interactions);
                let vel_btn = world
                    .query::<(Entity, &SequencerViewModeButton)>()
                    .iter(world)
                    .find(|(_, b)| b.mode == SequencerViewMode::Velocity)
                    .map(|(e, _)| e);
                press_entity_once(world, vel_btn, handle_view_mode_interactions);
            });
        }
        92 => {
            commands.queue(|world: &mut World| {
                select_only_module(world, Some("Poly Synth"));
            });
        }
        93..=111 => {
            let phase = ((vf - 93) as f32 / 18.0) * core::f32::consts::TAU;
            let nx = (ORBIT_CENTER_X + ORBIT_RADIUS_X * phase.cos()).clamp(0.08, 0.92);
            let ny = (ORBIT_CENTER_Y + ORBIT_RADIUS_Y * phase.sin()).clamp(0.06, 0.78);
            commands.queue(move |world: &mut World| {
                let cutoff_hz = tonarack::ui::widgets::synth_pad::cutoff_hz_from_norm_x(nx);
                let res = ny * 0.95;
                let poly_id = world
                    .query::<(&ModuleTypeComponent, &NodeId)>()
                    .iter(world)
                    .find(|(mt, _)| mt.0 == "Poly Synth")
                    .map(|(_, id)| id.0);
                for mut pad in world.query::<&mut SynthMorphPad>().iter_mut(world) {
                    pad.norm_x = nx;
                    pad.norm_y = ny;
                }
                if let Some(node_id) = poly_id {
                    world.write_message(tonarack::core::events::AppEvent::ParameterChange {
                        node_id,
                        param_name: "cutoff".to_string(),
                        value: cutoff_hz,
                    });
                    world.write_message(tonarack::core::events::AppEvent::ParameterChange {
                        node_id,
                        param_name: "resonance".to_string(),
                        value: res,
                    });
                }
            });
        }
        _ => schedule_hud_and_viewport_actions(commands, suite, vf),
    }
}

fn schedule_hud_and_viewport_actions(commands: &mut Commands, suite: &mut LoopSuiteState, vf: u32) {
    match vf {
        113 => {
            commands.queue(|world: &mut World| {
                select_only_module(world, None);
                press_button_once::<TransportPlayPauseButton, _, _>(
                    world,
                    tonarack::ui::top_panel::handle_top_panel_interactions,
                );
            });
        }
        119 => {
            commands.queue(|world: &mut World| {
                press_button_once::<TransportPlayPauseButton, _, _>(
                    world,
                    tonarack::ui::top_panel::handle_top_panel_interactions,
                );
                press_button_once::<TransportLoopButton, _, _>(
                    world,
                    tonarack::ui::top_panel::handle_top_panel_interactions,
                );
            });
        }
        120 => {
            commands.queue(|world: &mut World| {
                press_button_once::<TransportLoopButton, _, _>(
                    world,
                    tonarack::ui::top_panel::handle_top_panel_interactions,
                );
                press_button_once::<KeyboardToggleButton, _, _>(
                    world,
                    tonarack::ui::widgets::keyboard::handle_keyboard_toggle,
                );
            });
        }
        124 => {
            commands.queue(|world: &mut World| {
                press_button_once::<KeyboardHoldButton, _, _>(
                    world,
                    tonarack::ui::widgets::keyboard::handle_keyboard_performance_controls,
                );
                press_button_once::<KeyboardChordModeButton, _, _>(
                    world,
                    tonarack::ui::widgets::keyboard::handle_keyboard_performance_controls,
                );
            });
        }
        126 => {
            commands.queue(|world: &mut World| {
                press_button_once::<KeyboardLayoutModeButton, _, _>(
                    world,
                    tonarack::ui::widgets::keyboard::handle_keyboard_mode_toggle,
                );
                let oct_up = world
                    .query::<(Entity, &KeyboardOctaveButton)>()
                    .iter(world)
                    .find(|(_, b)| b.delta > 0)
                    .map(|(e, _)| e);
                press_entity_once(
                    world,
                    oct_up,
                    tonarack::ui::widgets::keyboard::handle_keyboard_performance_controls,
                );
                let vk_list: Vec<(Entity, KeyCode)> = world
                    .query::<(Entity, &VirtualKey)>()
                    .iter(world)
                    .map(|(e, vk)| (e, vk.key_code))
                    .collect();
                for (ent, key_code) in vk_list {
                    let hit = matches!(key_code, KeyCode::KeyZ | KeyCode::KeyE | KeyCode::F1);
                    if let Some(mut inter) = world.get_mut::<Interaction>(ent) {
                        *inter = if hit {
                            Interaction::Pressed
                        } else {
                            Interaction::None
                        };
                    }
                }
            });
        }
        130 => {
            commands.queue(|world: &mut World| {
                for (_, mut inter) in world
                    .query::<(&VirtualKey, &mut Interaction)>()
                    .iter_mut(world)
                {
                    *inter = Interaction::None;
                }
                let oct_down = world
                    .query::<(Entity, &KeyboardOctaveButton)>()
                    .iter(world)
                    .find(|(_, b)| b.delta < 0)
                    .map(|(e, _)| e);
                press_entity_once(
                    world,
                    oct_down,
                    tonarack::ui::widgets::keyboard::handle_keyboard_performance_controls,
                );
                press_button_once::<KeyboardHoldButton, _, _>(
                    world,
                    tonarack::ui::widgets::keyboard::handle_keyboard_performance_controls,
                );
                for _ in 0..5 {
                    press_button_once::<BpmDecreaseButton, _, _>(
                        world,
                        tonarack::ui::top_panel::handle_top_panel_interactions,
                    );
                }
            });
        }
        132 => {
            commands.queue(|world: &mut World| {
                for _ in 0..9 {
                    press_button_once::<BpmIncreaseButton, _, _>(
                        world,
                        tonarack::ui::top_panel::handle_top_panel_interactions,
                    );
                }
            });
        }
        134 => {
            commands.queue(|world: &mut World| {
                for _ in 0..4 {
                    press_button_once::<BpmDecreaseButton, _, _>(
                        world,
                        tonarack::ui::top_panel::handle_top_panel_interactions,
                    );
                }
                press_button_once::<KeyboardToggleButton, _, _>(
                    world,
                    tonarack::ui::widgets::keyboard::handle_keyboard_toggle,
                );
                for mut n in world
                    .query_filtered::<&mut Node, With<FileMenu>>()
                    .iter_mut(world)
                {
                    n.display = Display::Flex;
                }
                for mut n in world
                    .query_filtered::<&mut Node, With<EditMenu>>()
                    .iter_mut(world)
                {
                    n.display = Display::None;
                }
            });
        }
        138 => {
            commands.queue(|world: &mut World| {
                for mut n in world
                    .query_filtered::<&mut Node, Or<(With<FileMenu>, With<EditMenu>)>>()
                    .iter_mut(world)
                {
                    n.display = Display::None;
                }
            });
        }
        140 => {
            commands.queue(|world: &mut World| {
                let overlay_cam = world
                    .query_filtered::<Entity, With<OverlayCamera>>()
                    .iter(world)
                    .next();
                let asset_server = world.resource::<AssetServer>().clone();
                let doc_md = world
                    .resource::<tonarack::core::module::ModuleRegistry>()
                    .modules
                    .get("Poly Synth")
                    .map_or("# Poly Synth\n\nPolyphonic synthesizer.", |m| {
                        m.documentation()
                    })
                    .to_string();
                if let Some(overlay_cam) = overlay_cam {
                    let mut cmds = world.commands();
                    spawn_documentation_modal(
                        &mut cmds,
                        &asset_server,
                        "Poly Synth",
                        &doc_md,
                        overlay_cam,
                    );
                }
            });
        }
        143 => {
            commands.queue(|world: &mut World| {
                if let Some(mut kb) = world.get_resource_mut::<ButtonInput<KeyCode>>() {
                    kb.press(KeyCode::Escape);
                }
                world
                    .run_system_once(
                        tonarack::ui::widgets::documentation_modal::handle_doc_modal_interactions,
                    )
                    .expect("run handle_doc_modal_interactions");
                if let Some(mut kb) = world.get_resource_mut::<ButtonInput<KeyCode>>() {
                    kb.release(KeyCode::Escape);
                }
            });
        }
        146 => {
            commands.queue(|world: &mut World| {
                if let Some(mut diag) = world.get_resource_mut::<DiagnosticsOverlayState>() {
                    diag.visible = true;
                }
                let mm_center = world
                    .query_filtered::<(&bevy::ui::UiGlobalTransform, &ComputedNode), With<Minimap>>(
                    )
                    .iter(world)
                    .next()
                    .map(|(ugt, cn)| ugt.translation - Vec2::new(cn.size().x * 0.22, 0.0));
                if let Some(click_pt) = mm_center {
                    if let Some(mut is) = world.get_resource_mut::<InteractionState>() {
                        is.cursor_pos = click_pt;
                    }
                    for mut inter in world
                        .query_filtered::<&mut Interaction, With<Minimap>>()
                        .iter_mut(world)
                    {
                        *inter = Interaction::Pressed;
                    }
                }
            });
        }
        147 => {
            suite.minimap_pan_before = Some(Vec2::ZERO);
        }
        150 => {
            commands.queue(|world: &mut World| {
                for mut inter in world
                    .query_filtered::<&mut Interaction, With<Minimap>>()
                    .iter_mut(world)
                {
                    *inter = Interaction::None;
                }
                if let Some(mut diag) = world.get_resource_mut::<DiagnosticsOverlayState>() {
                    diag.visible = false;
                }
            });
        }
        158 => {
            commands.queue(|world: &mut World| {
                for mut w in world
                    .query_filtered::<&mut Window, With<PrimaryWindow>>()
                    .iter_mut(world)
                {
                    w.resolution.set(COMPACT_WINDOW_W, COMPACT_WINDOW_H);
                }
                if let Some(mut is) = world.get_resource_mut::<InteractionState>() {
                    is.user_has_navigated = true;
                    is.zoom_level = HIGH_ZOOM_MODAL_TEST;
                    is.target_zoom_level = HIGH_ZOOM_MODAL_TEST;
                }
                world.insert_resource(UiScale(HIGH_ZOOM_MODAL_TEST));
                let overlay_cam = world
                    .query_filtered::<Entity, With<OverlayCamera>>()
                    .iter(world)
                    .next();
                let asset_server = world.resource::<AssetServer>().clone();
                if let Some(overlay_cam) = overlay_cam {
                    let mut cmds = world.commands();
                    spawn_library_browser_modal(&mut cmds, &asset_server, overlay_cam);
                }
            });
        }
        166 => {
            commands.queue(|world: &mut World| {
                let modals: Vec<Entity> = world
                    .query_filtered::<Entity, With<LibraryBrowserModal>>()
                    .iter(world)
                    .collect();
                for m in modals {
                    world.entity_mut(m).despawn();
                }
                if let Some(mut is) = world.get_resource_mut::<InteractionState>() {
                    is.overview_pan = Vec2::ZERO;
                    is.target_world_pan = None;
                    is.user_has_navigated = false;
                }
                for mut w in world
                    .query_filtered::<&mut Window, With<PrimaryWindow>>()
                    .iter_mut(world)
                {
                    w.resolution.set(FULLHD_WINDOW_W, FULLHD_WINDOW_H);
                }
            });
        }
        _ => {}
    }
}
