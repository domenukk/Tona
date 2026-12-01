//! Ungated real-time native desktop CPAL + Vulkan live audio stress test.
//!
//! Launches the full windowed Vulkan modular synth with live CPAL audio output
//! (no frame-synced recording gate) and injects real-time UI workloads across
//! 16 seconds of wall-clock playback: menus, documentation/library modals,
//! diagnostics overlay, window resizes, zoom/pan, expanded sequencer + Poly Synth
//! morph orbit, BPM/Loop edits, and virtual keyboard play. Asserts zero dropped
//! audio capture chunks, zero high-DSP-load callbacks, zero queue drops, and
//! contiguous non-silent 48 kHz stereo PCM output.
#![cfg(not(target_os = "macos"))]

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use bevy::{
    ecs::system::RunSystemOnce,
    prelude::*,
    window::{PresentMode, PrimaryWindow, WindowMode, WindowResolution},
};
use serde::Serialize;
use tonarack::{
    audio::{backend::AudioBackend, graph::NodeId},
    core::module::ModuleTypeComponent,
    modules::universal_sequencer::{
        SequencerLengthButton, SequencerTrackButton, SequencerViewMode, SequencerViewModeButton,
        handle_sequencer_length_interactions, handle_track_interactions,
        handle_view_mode_interactions,
    },
    ui::{
        diagnostics_overlay::DiagnosticsOverlayState,
        editor::OverlayCamera,
        interaction::InteractionState,
        library_browser::{LibraryBrowserModal, spawn_library_browser_modal},
        top_panel::{
            BpmDecreaseButton, BpmIncreaseButton, EditMenu, FileMenu, TransportLoopButton,
        },
        widgets::{
            Selected,
            documentation_modal::{
                DocumentationModal, handle_doc_modal_interactions, spawn_documentation_modal,
            },
            expansion::NodeExpansion,
            keyboard::{
                KeyboardChordModeButton, KeyboardHoldButton, KeyboardLayoutModeButton,
                KeyboardOctaveButton, KeyboardToggleButton, VirtualKey,
                handle_keyboard_mode_toggle, handle_keyboard_performance_controls,
                handle_keyboard_toggle,
            },
            minimap::Minimap,
            node::NodeViewport,
            synth_pad::{SynthMorphPad, cutoff_hz_from_norm_x},
        },
    },
};
use vut::Interaction;

const INIT_WINDOW_W: u32 = 1600;
const INIT_WINDOW_H: u32 = 900;
const COMPACT_WINDOW_W: f32 = 1280.0;
const COMPACT_WINDOW_H: f32 = 720.0;
const FULLHD_WINDOW_W: f32 = 1920.0;
const FULLHD_WINDOW_H: f32 = 1080.0;
const TEST_DURATION_SECS: f64 = 16.0;
const WARMUP_FRAMES: u32 = 20;
const MIN_EXPECTED_AUDIO_SECS: f64 = 12.0;
const MAX_POST_ONSET_ZERO_RUN_SAMPLES: usize = 64;
const ONSET_AMP_THRESHOLD: f32 = 0.005;
const SILENCE_EPS: f32 = 1.0e-7;
const HIGH_ZOOM_LEVEL: f32 = 1.75;
const LOW_ZOOM_LEVEL: f32 = 0.80;
const DEFAULT_ZOOM_LEVEL: f32 = 1.0;

#[derive(Debug, Clone, Serialize)]
struct RecordedPhase {
    name: &'static str,
    start_s: f64,
    end_s: f64,
}

#[derive(Debug, Serialize)]
struct LiveDesktopAuditEvents {
    target: &'static str,
    sample_rate_hz: f32,
    duration_s: f64,
    high_load_count: u32,
    last_dsp_micros: u32,
    dropped_capture_chunks: u64,
    dropped_ack_count: u64,
    dropped_nack_count: u64,
    phases: Vec<RecordedPhase>,
}

#[derive(Debug, Default, Clone, Copy)]
struct FinalAuditHealth {
    completed: bool,
    high_load_count: u32,
    dropped_capture_chunks: u64,
    dropped_acks: u64,
    dropped_nacks: u64,
}

#[derive(Resource)]
struct LiveStressState {
    warmup_frames: u32,
    started_at: Option<Instant>,
    completed_step: usize,
    phases: Vec<RecordedPhase>,
    active_phase_idx: Option<usize>,
    finished: bool,
    events_path: Option<PathBuf>,
    final_health: Arc<Mutex<FinalAuditHealth>>,
}

impl LiveStressState {
    const fn new(events_path: Option<PathBuf>, final_health: Arc<Mutex<FinalAuditHealth>>) -> Self {
        Self {
            warmup_frames: 0,
            started_at: None,
            completed_step: 0,
            phases: Vec::new(),
            active_phase_idx: None,
            finished: false,
            events_path,
            final_health,
        }
    }

    fn enter_phase(&mut self, name: &'static str, now_s: f64) {
        if let Some(prev) = self.active_phase_idx
            && let Some(p) = self.phases.get_mut(prev)
        {
            p.end_s = now_s;
        }
        self.phases.push(RecordedPhase {
            name,
            start_s: now_s,
            end_s: now_s,
        });
        self.active_phase_idx = Some(self.phases.len() - 1);
    }

    fn finish_active_phase(&mut self, now_s: f64) {
        if let Some(prev) = self.active_phase_idx.take()
            && let Some(p) = self.phases.get_mut(prev)
        {
            p.end_s = now_s;
        }
    }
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

fn run_stress_step(commands: &mut Commands, step: usize) {
    match step {
        1 => commands.queue(|world: &mut World| {
            for mut n in world
                .query_filtered::<&mut Node, With<FileMenu>>()
                .iter_mut(world)
            {
                n.display = Display::Flex;
            }
            if let Some(mut diag) = world.get_resource_mut::<DiagnosticsOverlayState>() {
                diag.visible = true;
            }
        }),
        2 => commands.queue(|world: &mut World| {
            for mut n in world
                .query_filtered::<&mut Node, With<FileMenu>>()
                .iter_mut(world)
            {
                n.display = Display::None;
            }
            for mut n in world
                .query_filtered::<&mut Node, With<EditMenu>>()
                .iter_mut(world)
            {
                n.display = Display::Flex;
            }
            let overlay_cam = world
                .query_filtered::<Entity, With<OverlayCamera>>()
                .iter(world)
                .next();
            let asset_server = world.resource::<AssetServer>().clone();
            if let Some(cam) = overlay_cam {
                let mut cmds = world.commands();
                spawn_library_browser_modal(&mut cmds, &asset_server, cam);
            }
        }),
        3 => commands.queue(|world: &mut World| {
            for mut n in world
                .query_filtered::<&mut Node, With<EditMenu>>()
                .iter_mut(world)
            {
                n.display = Display::None;
            }
            let libs: Vec<Entity> = world
                .query_filtered::<Entity, With<LibraryBrowserModal>>()
                .iter(world)
                .collect();
            for e in libs {
                world.entity_mut(e).despawn();
            }
            let overlay_cam = world
                .query_filtered::<Entity, With<OverlayCamera>>()
                .iter(world)
                .next();
            let asset_server = world.resource::<AssetServer>().clone();
            if let Some(cam) = overlay_cam {
                let mut cmds = world.commands();
                spawn_documentation_modal(
                    &mut cmds,
                    &asset_server,
                    "Poly Synth",
                    "# Poly Synth\n\nLive desktop audio stress test documentation modal.",
                    cam,
                );
            }
        }),
        4 => commands.queue(|world: &mut World| {
            if let Some(mut kb) = world.get_resource_mut::<ButtonInput<KeyCode>>() {
                kb.press(KeyCode::Escape);
            }
            world
                .run_system_once(handle_doc_modal_interactions)
                .expect("close doc modal");
            if let Some(mut kb) = world.get_resource_mut::<ButtonInput<KeyCode>>() {
                kb.release(KeyCode::Escape);
            }
            let docs: Vec<Entity> = world
                .query_filtered::<Entity, With<DocumentationModal>>()
                .iter(world)
                .collect();
            for e in docs {
                world.entity_mut(e).despawn();
            }
            if let Some(mut diag) = world.get_resource_mut::<DiagnosticsOverlayState>() {
                diag.visible = false;
            }
        }),
        5 => commands.queue(|world: &mut World| {
            for mut w in world
                .query_filtered::<&mut Window, With<PrimaryWindow>>()
                .iter_mut(world)
            {
                w.resolution.set(COMPACT_WINDOW_W, COMPACT_WINDOW_H);
            }
            if let Some(mut is) = world.get_resource_mut::<InteractionState>() {
                is.user_has_navigated = true;
                is.zoom_level = HIGH_ZOOM_LEVEL;
                is.target_zoom_level = HIGH_ZOOM_LEVEL;
            }
            let mm_center = world
                .query_filtered::<(&bevy::ui::UiGlobalTransform, &ComputedNode), With<Minimap>>()
                .iter(world)
                .next()
                .map(|(ugt, cn)| ugt.translation - Vec2::new(cn.size().x * 0.20, 0.0));
            if let Some(pt) = mm_center {
                if let Some(mut is) = world.get_resource_mut::<InteractionState>() {
                    is.cursor_pos = pt;
                }
                for mut inter in world
                    .query_filtered::<&mut Interaction, With<Minimap>>()
                    .iter_mut(world)
                {
                    *inter = Interaction::Pressed;
                }
            }
        }),
        6 => commands.queue(|world: &mut World| {
            for mut inter in world
                .query_filtered::<&mut Interaction, With<Minimap>>()
                .iter_mut(world)
            {
                *inter = Interaction::None;
            }
            for mut w in world
                .query_filtered::<&mut Window, With<PrimaryWindow>>()
                .iter_mut(world)
            {
                w.resolution.set(FULLHD_WINDOW_W, FULLHD_WINDOW_H);
            }
            if let Some(mut is) = world.get_resource_mut::<InteractionState>() {
                is.zoom_level = LOW_ZOOM_LEVEL;
                is.target_zoom_level = LOW_ZOOM_LEVEL;
            }
        }),
        7 => commands.queue(|world: &mut World| {
            for mut w in world
                .query_filtered::<&mut Window, With<PrimaryWindow>>()
                .iter_mut(world)
            {
                w.resolution.set(INIT_WINDOW_W as f32, INIT_WINDOW_H as f32);
            }
            if let Some(mut is) = world.get_resource_mut::<InteractionState>() {
                is.zoom_level = DEFAULT_ZOOM_LEVEL;
                is.target_zoom_level = DEFAULT_ZOOM_LEVEL;
                is.overview_pan = Vec2::ZERO;
                is.user_has_navigated = false;
            }
        }),
        8 => commands.queue(|world: &mut World| {
            select_only_module(world, Some("Universal Sequencer"));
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
        }),
        9 => commands.queue(|world: &mut World| {
            let len16 = world
                .query::<(Entity, &SequencerLengthButton)>()
                .iter(world)
                .find(|(_, b)| b.length == 16)
                .map(|(e, _)| e);
            press_entity_once(world, len16, handle_sequencer_length_interactions);
            let vel = world
                .query::<(Entity, &SequencerViewModeButton)>()
                .iter(world)
                .find(|(_, b)| b.mode == SequencerViewMode::Velocity)
                .map(|(e, _)| e);
            press_entity_once(world, vel, handle_view_mode_interactions);
            select_only_module(world, Some("Poly Synth"));
        }),
        10 => commands.queue(|world: &mut World| {
            select_only_module(world, None);
            for _ in 0..6 {
                press_button_once::<BpmIncreaseButton, _, _>(
                    world,
                    tonarack::ui::top_panel::handle_top_panel_interactions,
                );
            }
            press_button_once::<TransportLoopButton, _, _>(
                world,
                tonarack::ui::top_panel::handle_top_panel_interactions,
            );
            press_button_once::<KeyboardToggleButton, _, _>(world, handle_keyboard_toggle);
        }),
        11 => commands.queue(|world: &mut World| {
            press_button_once::<TransportLoopButton, _, _>(
                world,
                tonarack::ui::top_panel::handle_top_panel_interactions,
            );
            press_button_once::<KeyboardHoldButton, _, _>(
                world,
                handle_keyboard_performance_controls,
            );
            press_button_once::<KeyboardChordModeButton, _, _>(
                world,
                handle_keyboard_performance_controls,
            );
            press_button_once::<KeyboardLayoutModeButton, _, _>(world, handle_keyboard_mode_toggle);
            let oct_up = world
                .query::<(Entity, &KeyboardOctaveButton)>()
                .iter(world)
                .find(|(_, b)| b.delta > 0)
                .map(|(e, _)| e);
            press_entity_once(world, oct_up, handle_keyboard_performance_controls);
            let keys: Vec<(Entity, KeyCode)> = world
                .query::<(Entity, &VirtualKey)>()
                .iter(world)
                .map(|(e, vk)| (e, vk.key_code))
                .collect();
            for (ent, kc) in keys {
                if let Some(mut inter) = world.get_mut::<Interaction>(ent) {
                    *inter = if matches!(kc, KeyCode::KeyZ | KeyCode::KeyE | KeyCode::F1) {
                        Interaction::Pressed
                    } else {
                        Interaction::None
                    };
                }
            }
        }),
        12 => commands.queue(|world: &mut World| {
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
            press_entity_once(world, oct_down, handle_keyboard_performance_controls);
            press_button_once::<KeyboardHoldButton, _, _>(
                world,
                handle_keyboard_performance_controls,
            );
            press_button_once::<KeyboardToggleButton, _, _>(world, handle_keyboard_toggle);
            for _ in 0..6 {
                press_button_once::<BpmDecreaseButton, _, _>(
                    world,
                    tonarack::ui::top_panel::handle_top_panel_interactions,
                );
            }
        }),
        _ => {}
    }
}

fn drive_live_desktop_stress(
    mut commands: Commands,
    mut state: ResMut<LiveStressState>,
    backend: Res<AudioBackend>,
    mut exit: MessageWriter<AppExit>,
) {
    if state.finished {
        return;
    }
    if state.warmup_frames < WARMUP_FRAMES {
        state.warmup_frames += 1;
        return;
    }
    let started_at = *state.started_at.get_or_insert_with(Instant::now);
    let elapsed_s = started_at.elapsed().as_secs_f64();

    let schedule: &[(usize, f64, Option<&'static str>)] = &[
        (0, 0.0, Some("01_desktop_steady_play")),
        (1, 2.5, Some("02_desktop_menus_and_modals")),
        (2, 3.3, None),
        (3, 4.1, None),
        (4, 4.8, None),
        (5, 5.2, Some("03_desktop_window_resizes_and_zoom")),
        (6, 6.2, None),
        (7, 7.2, None),
        (8, 8.0, Some("04_desktop_sequencer_and_morph_pad")),
        (9, 9.4, None),
        (10, 11.0, Some("05_desktop_bpm_loop_and_keys")),
        (11, 11.9, None),
        (12, 13.0, Some("06_desktop_steady_tail")),
    ];

    for &(step_id, trigger_s, phase_opt) in schedule {
        if state.completed_step <= step_id && elapsed_s >= trigger_s {
            if let Some(phase_name) = phase_opt {
                state.enter_phase(phase_name, elapsed_s);
            }
            if step_id > 0 {
                run_stress_step(&mut commands, step_id);
            }
            state.completed_step = step_id + 1;
        }
    }

    // Continuous Poly Synth morph pad orbit during phase 04 (`9.5s..10.9s`).
    if (9.5..10.9).contains(&elapsed_s) {
        let phase = ((elapsed_s - 9.5) / 1.4) as f32 * core::f32::consts::TAU;
        let nx = (0.56 + 0.30 * phase.cos()).clamp(0.08, 0.92);
        let ny = (0.42 + 0.28 * phase.sin()).clamp(0.06, 0.78);
        commands.queue(move |world: &mut World| {
            let cutoff_hz = cutoff_hz_from_norm_x(nx);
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

    if elapsed_s >= TEST_DURATION_SECS {
        state.finish_active_phase(elapsed_s);
        let snap = backend.health_snapshot();
        match state.final_health.lock() {
            Ok(mut guard) => {
                *guard = FinalAuditHealth {
                    completed: true,
                    high_load_count: snap.high_load_count,
                    dropped_capture_chunks: snap.dropped_capture_chunks,
                    dropped_acks: snap.dropped_ack_count,
                    dropped_nacks: snap.dropped_nack_count,
                };
            }
            Err(err) => {
                bevy::log::error!("Failed locking final desktop audit health: {err}");
            }
        }
        let report = LiveDesktopAuditEvents {
            target: "desktop_native_cpal",
            sample_rate_hz: backend.live_sample_rate_hz(),
            duration_s: elapsed_s,
            high_load_count: snap.high_load_count,
            last_dsp_micros: snap.last_dsp_micros,
            dropped_capture_chunks: snap.dropped_capture_chunks,
            dropped_ack_count: snap.dropped_ack_count,
            dropped_nack_count: snap.dropped_nack_count,
            phases: state.phases.clone(),
        };
        println!(
            "DESKTOP_LIVE_AUDIT sr={:.0}Hz duration={:.2}s high_load={} last_dsp={}us dropped_capture={} dropped_ack={} dropped_nack={}",
            report.sample_rate_hz,
            report.duration_s,
            report.high_load_count,
            report.last_dsp_micros,
            report.dropped_capture_chunks,
            report.dropped_ack_count,
            report.dropped_nack_count,
        );
        if let Some(ref ev_path) = state.events_path {
            if let Some(parent) = ev_path.parent() {
                std::fs::create_dir_all(parent).expect("create desktop events dir");
            }
            let json = serde_json::to_string_pretty(&report).expect("serialize desktop audit json");
            std::fs::write(ev_path, json).expect("write desktop events json");
        }
        state.finished = true;
        exit.write(AppExit::Success);
    }
}

fn verify_recorded_desktop_wav(wav_path: &Path) {
    let bytes = std::fs::read(wav_path).expect("read recorded desktop WAV");
    assert!(
        bytes.len() > 44,
        "Recorded desktop WAV too small: {} bytes",
        bytes.len()
    );
    let sample_rate = u32::from_le_bytes(bytes[24..28].try_into().expect("sr bytes"));
    let channels = u16::from_le_bytes(bytes[22..24].try_into().expect("ch bytes")) as usize;
    assert!(
        sample_rate >= 44_100,
        "Unexpected sample rate {sample_rate}"
    );
    assert_eq!(channels, 2, "Expected stereo desktop WAV");

    // Locate `data` chunk (handles optional `fact` chunk in IEEE-float WAV).
    let mut offset = 12usize;
    let mut data_slice: Option<&[u8]> = None;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(
            bytes[offset + 4..offset + 8]
                .try_into()
                .expect("chunk size"),
        ) as usize;
        let body_start = offset + 8;
        let body_end = (body_start + size).min(bytes.len());
        if id == b"data" {
            data_slice = Some(&bytes[body_start..body_end]);
            break;
        }
        offset = body_end + (size & 1);
    }
    let data = data_slice.expect("WAV missing data chunk");
    let samples: Vec<f32> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect();
    let total_frames = samples.len() / channels;
    let duration_s = total_frames as f64 / f64::from(sample_rate);
    assert!(
        duration_s >= MIN_EXPECTED_AUDIO_SECS,
        "Expected >= {MIN_EXPECTED_AUDIO_SECS:.1}s live audio, got {duration_s:.2}s"
    );
    let mut non_finite = 0usize;
    let mut onset_idx = None;
    let mut peak = 0.0_f32;
    for (idx, &s) in samples.iter().enumerate() {
        if !s.is_finite() {
            non_finite += 1;
            continue;
        }
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        if onset_idx.is_none() && a >= ONSET_AMP_THRESHOLD {
            onset_idx = Some(idx);
        }
    }
    assert_eq!(non_finite, 0, "Found {non_finite} non-finite samples");
    assert!(peak > 0.05, "Desktop WAV peak too quiet: {peak}");
    let onset = onset_idx.expect("Desktop WAV never reached audible onset");

    let mut cur_zero = 0usize;
    let mut max_zero = 0usize;
    for &s in &samples[onset..] {
        if s.abs() < SILENCE_EPS {
            cur_zero += 1;
            if cur_zero > max_zero {
                max_zero = cur_zero;
            }
        } else {
            cur_zero = 0;
        }
    }
    assert!(
        max_zero <= MAX_POST_ONSET_ZERO_RUN_SAMPLES,
        "Desktop WAV had a post-onset zero-run of {max_zero} samples (max allowed {MAX_POST_ONSET_ZERO_RUN_SAMPLES})"
    );
}

#[test]
fn test_desktop_live_cpal_audio_zero_glitch_under_interactive_stress() {
    if std::env::var_os("DISPLAY").is_none() {
        println!("Skipping windowed desktop live audio stress test because DISPLAY is unset");
        return;
    }

    let wav_path = std::env::var_os("TONARACK_RECORD_AUDIO_PATH").map_or_else(
        || {
            std::env::temp_dir().join(format!(
                "tona_desktop_live_audio_{}.wav",
                std::process::id()
            ))
        },
        PathBuf::from,
    );
    let events_path = std::env::var_os("TONA_LIVE_EVENTS_PATH").map(PathBuf::from);
    if let Some(parent) = wav_path.parent() {
        std::fs::create_dir_all(parent).expect("create desktop wav dir");
    }

    // SAFETY: Configured prior to Bevy App initialization on this test process.
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
        std::env::remove_var("TONARACK_HEADLESS");
        std::env::remove_var("TONARACK_NO_CPAL");
        std::env::set_var("TONARACK_INITIAL_PRESET", "Eurorack Vibes");
        std::env::set_var("TONARACK_RECORD_AUDIO_PATH", &wav_path);
    }

    let mut app = App::new();
    let mut registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    for module in registry.modules.values() {
        module.register_metadata();
        module.plugin(&mut app);
    }
    app.insert_resource(registry);
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Tona Desktop Live Audio Stress Test".into(),
                    resolution: WindowResolution::new(INIT_WINDOW_W, INIT_WINDOW_H)
                        .with_scale_factor_override(1.0),
                    present_mode: PresentMode::AutoVsync,
                    mode: WindowMode::Windowed,
                    ..default()
                }),
                ..default()
            })
            .set(ImagePlugin::default_nearest())
            .set(bevy::winit::WinitPlugin {
                run_on_any_thread: true,
            }),
    );
    let final_health = Arc::new(Mutex::new(FinalAuditHealth::default()));
    app.add_plugins(tonarack::GamePlugin);
    app.add_plugins(tonarack::audio::backend::CpalBackendPlugin);
    app.insert_resource(LiveStressState::new(events_path, Arc::clone(&final_health)));
    app.add_systems(
        Update,
        drive_live_desktop_stress
            .after(tonarack::ui::interaction::handle_interactions)
            .after(tonarack::ui::editor::sync_graph_scale)
            .after(tonarack::core::handlers::handle_app_events),
    );

    app.run();
    drop(app);

    let health = *final_health.lock().expect("lock final desktop health");
    assert!(health.completed, "Desktop live stress test exited early");
    assert_eq!(
        health.dropped_capture_chunks, 0,
        "Live desktop audio capture dropped {} chunks",
        health.dropped_capture_chunks
    );
    assert_eq!(
        health.high_load_count, 0,
        "Live desktop CPAL thread exceeded 80% real-time DSP budget {} times",
        health.high_load_count
    );
    assert_eq!(
        health.dropped_acks, 0,
        "Dropped {} command ACKs",
        health.dropped_acks
    );
    assert_eq!(
        health.dropped_nacks, 0,
        "Dropped {} command NACKs",
        health.dropped_nacks
    );
    verify_recorded_desktop_wav(&wav_path);
}
