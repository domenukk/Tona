//! Studio performance session runner.
//!
//! Executes an automated, interactive synthesizer performance inside Tona, cycling through
//! multiple sonic presets, dynamically sweeping filter cutoffs and effects,
//! triggering keyboard melody riffs, and panning/zooming across the modular synthesizer.

mod modal_demo;

use std::collections::HashSet;

use bevy::{
    app::AppExit,
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput, NativeKey},
    },
    prelude::*,
    window::WindowResolution,
};
use modal_demo::run_studio_modal_session;
use tonarack::{
    audio::music::Transport,
    core::events::AppEvent,
    ui::{
        editor::GraphEditorWorld,
        interaction::{InteractionMode, InteractionState},
        library::{LoadPresetEvent, Preset},
        widgets::knob::Knob,
    },
};

const WINDOW_WIDTH_PX: u32 = 1280;
const WINDOW_HEIGHT_PX: u32 = 720;
const TOTAL_SESSION_FRAMES: u32 = 1560;
const INITIAL_ANCHOR_X: f32 = 287.4;
const INITIAL_ANCHOR_Y: f32 = 113.1;

#[derive(Resource, Debug)]
pub(crate) struct SessionState {
    pub(crate) frame: u32,
    active_keys: HashSet<KeyCode>,
    anchor_x: f32,
    anchor_y: f32,
    unplugged_wire: Option<tonarack::audio::graph::Wire>,
    dragged_node_base_pos: Option<(tonarack::audio::graph::NodeId, Vec2)>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            frame: 0,
            active_keys: HashSet::new(),
            anchor_x: INITIAL_ANCHOR_X,
            anchor_y: INITIAL_ANCHOR_Y,
            unplugged_wire: None,
            dragged_node_base_pos: None,
        }
    }
}

fn main() {
    // SAFETY: Environment variables are configured single-threaded before any Bevy or windowing sub-systems initialize.
    unsafe {
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
        std::env::set_var("WINIT_X11_ANY_THREAD", "1");
        std::env::remove_var("TONARACK_HEADLESS");
    }

    let mut app = App::new();

    let mut module_registry = tonarack::core::module::ModuleRegistry::default();
    tonarack::register_default_modules(&mut module_registry);
    for module in module_registry.modules.values() {
        module.register_metadata();
        module.plugin(&mut app);
    }
    app.insert_resource(module_registry);

    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Tona Studio Performance Session".into(),
                    resolution: WindowResolution::new(WINDOW_WIDTH_PX, WINDOW_HEIGHT_PX)
                        .with_scale_factor_override(1.0),
                    resizable: false,
                    ..default()
                }),
                ..default()
            })
            .set(ImagePlugin::default_nearest())
            .set(bevy::winit::WinitPlugin {
                run_on_any_thread: true,
            })
            .set(AssetPlugin {
                file_path: tonarack::resolve_asset_dir(),
                ..default()
            }),
    );

    app.add_plugins(tonarack::GamePlugin);
    app.add_plugins(tonarack::audio::backend::CpalBackendPlugin);
    app.init_resource::<SessionState>();
    app.add_systems(
        Update,
        (run_studio_performance_session, run_studio_modal_session),
    );

    app.run();
}

#[derive(bevy::ecs::system::SystemParam)]
struct StudioInteractiveQueries<'w, 's> {
    pub audio_graph: Option<ResMut<'w, tonarack::audio::graph::AudioGraph>>,
    pub physics_query: Query<
        'w,
        's,
        (
            &'static tonarack::audio::graph::NodeId,
            &'static tonarack::audio::graph::NodeDefinitionComponent,
            &'static mut tonarack::ui::physics::NodePhysics,
        ),
    >,
}

#[derive(bevy::ecs::system::SystemParam)]
struct StudioSessionContext<'w, 's> {
    transport: Option<ResMut<'w, Transport>>,
    interaction: Option<ResMut<'w, InteractionState>>,
    state: Option<ResMut<'w, tonarack::core::state::TonaRackState>>,
    arrangement_view: Option<ResMut<'w, tonarack::ui::arrangement_view::ArrangementViewState>>,
    world_style_query: Query<'w, 's, &'static mut Node, With<GraphEditorWorld>>,
    knobs_query: Query<'w, 's, (&'static mut Knob, &'static ChildOf)>,
    node_id_query: Query<'w, 's, &'static tonarack::audio::graph::NodeId>,
    parent_query: Query<'w, 's, &'static ChildOf>,
}

fn run_studio_performance_session(
    mut commands: Commands,
    mut session: ResMut<SessionState>,
    mut ctx: StudioSessionContext<'_, '_>,
    mut interactive: StudioInteractiveQueries<'_, '_>,
    mut key_events: MessageWriter<KeyboardInput>,
    mut app_events: MessageWriter<AppEvent>,
    mut exit: MessageWriter<AppExit>,
) {
    session.frame += 1;
    let frame = session.frame;

    if let Some(ref mut t) = ctx.transport
        && !t.is_playing
    {
        t.is_playing = true;
    }

    if let Some(ref mut av) = ctx.arrangement_view {
        av.beat_width = 12.0;
    }
    if let Some(ref mut st) = ctx.state
        && let Some(arranger) =
            st.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
        && arranger.clips.is_empty()
    {
        populate_studio_arrangement_clips(arranger);
    }

    handle_preset_schedule(
        &mut commands,
        frame,
        &mut session,
        ctx.interaction.as_deref_mut(),
    );

    handle_keyboard_performance(frame, &mut session.active_keys, &mut key_events);

    handle_knob_sweeps(
        frame,
        &mut ctx.knobs_query,
        &ctx.node_id_query,
        &ctx.parent_query,
        &mut app_events,
    );

    handle_zoom_demonstration(frame, ctx.interaction.as_deref_mut());

    handle_cable_drag_demonstration(
        frame,
        &mut session,
        ctx.interaction.as_deref_mut(),
        ctx.state.as_deref_mut(),
        &mut interactive,
    );

    handle_node_drag_demonstration(
        frame,
        &mut session,
        ctx.state.as_deref_mut(),
        &mut interactive,
    );

    handle_camera_panning(frame, &session, &mut ctx.world_style_query);

    if frame >= TOTAL_SESSION_FRAMES {
        info!("Studio performance session completed successfully at frame {frame}");
        exit.write(AppExit::Success);
        if frame >= TOTAL_SESSION_FRAMES + 10 {
            std::process::exit(0);
        }
    }
}

fn handle_preset_schedule(
    commands: &mut Commands,
    frame: u32,
    session: &mut SessionState,
    interaction: Option<&mut InteractionState>,
) {
    match frame {
        10 => {
            info!("Session: Loading EurorackVibes");
            commands.write_message(LoadPresetEvent(Preset::EurorackVibes));
            if let Some(is) = interaction {
                is.zoom_level = 0.31;
                is.target_zoom_level = 0.31;
            }
            session.anchor_x = 287.4;
            session.anchor_y = 113.1;
        }
        160 => {
            info!("Session: Loading BassFace");
            commands.write_message(LoadPresetEvent(Preset::BassFace));
            if let Some(is) = interaction {
                is.zoom_level = 0.56;
                is.target_zoom_level = 0.56;
            }
            session.anchor_x = 430.8;
            session.anchor_y = 67.6;
        }
        300 => {
            info!("Session: Loading DuophonicLead");
            commands.write_message(LoadPresetEvent(Preset::DuophonicLead));
            if let Some(is) = interaction {
                is.zoom_level = 0.55;
                is.target_zoom_level = 0.55;
            }
            session.anchor_x = 272.5;
            session.anchor_y = 71.6;
        }
        440 => {
            info!("Session: Loading GenerativeDream");
            commands.write_message(LoadPresetEvent(Preset::GenerativeDream));
            if let Some(is) = interaction {
                is.zoom_level = 0.49;
                is.target_zoom_level = 0.49;
            }
            session.anchor_x = 323.5;
            session.anchor_y = 70.3;
        }
        580 => {
            info!("Session: Loading CyberpunkBass for industrial grit and punch");
            commands.write_message(LoadPresetEvent(Preset::CyberpunkBass));
            if let Some(is) = interaction {
                is.zoom_level = 0.56;
                is.target_zoom_level = 0.56;
            }
            session.anchor_x = 430.8;
            session.anchor_y = 67.6;
        }
        720 => {
            info!("Session: Loading EtherealPad for high-register sparkle");
            commands.write_message(LoadPresetEvent(Preset::EtherealPad));
            if let Some(is) = interaction {
                is.zoom_level = 0.55;
                is.target_zoom_level = 0.55;
            }
            session.anchor_x = 272.5;
            session.anchor_y = 71.6;
        }
        980 => {
            info!("Session: Loading DroneScape for deep atmospheric texture");
            commands.write_message(LoadPresetEvent(Preset::DroneScape));
            if let Some(is) = interaction {
                is.zoom_level = 0.55;
                is.target_zoom_level = 0.55;
            }
            session.anchor_x = 272.5;
            session.anchor_y = 71.6;
        }
        1180 => {
            info!("Session: Loading LeadScreamer for climatic high-intensity lead solo");
            commands.write_message(LoadPresetEvent(Preset::LeadScreamer));
            if let Some(is) = interaction {
                is.zoom_level = 0.56;
                is.target_zoom_level = 0.56;
            }
            session.anchor_x = 329.9;
            session.anchor_y = 67.6;
        }
        _ => {}
    }
}

fn handle_keyboard_performance(
    frame: u32,
    active_keys: &mut HashSet<KeyCode>,
    key_events: &mut MessageWriter<KeyboardInput>,
) {
    let mut desired_keys = HashSet::new();

    let beat_frame = frame % 32;
    if (0..12).contains(&beat_frame) {
        desired_keys.insert(KeyCode::KeyZ);
    }
    if (14..22).contains(&beat_frame) {
        desired_keys.insert(KeyCode::KeyC);
    }
    if (24..30).contains(&beat_frame) {
        desired_keys.insert(KeyCode::KeyB);
    }

    if (250..440).contains(&frame) {
        let arp_step = (frame / 8) % 4;
        match arp_step {
            0 => {
                desired_keys.insert(KeyCode::KeyQ);
            }
            1 => {
                desired_keys.insert(KeyCode::KeyE);
            }
            2 => {
                desired_keys.insert(KeyCode::KeyT);
            }
            3 => {
                desired_keys.insert(KeyCode::KeyU);
            }
            _ => {}
        }
    }

    if (580..720).contains(&frame) {
        let bass_step = (frame / 4) % 8;
        match bass_step {
            0 | 1 => {
                desired_keys.insert(KeyCode::KeyZ);
            }
            3 => {
                desired_keys.insert(KeyCode::KeyX);
            }
            4 | 5 => {
                desired_keys.insert(KeyCode::KeyC);
            }
            7 => {
                desired_keys.insert(KeyCode::KeyB);
            }
            _ => {}
        }
    }

    if (720..840).contains(&frame) {
        let pad_step = (frame / 6) % 6;
        match pad_step {
            0 => {
                desired_keys.insert(KeyCode::KeyE);
            }
            1 => {
                desired_keys.insert(KeyCode::KeyT);
            }
            2 | 5 => {
                desired_keys.insert(KeyCode::KeyU);
            }
            3 => {
                desired_keys.insert(KeyCode::KeyO);
            }
            4 => {
                desired_keys.insert(KeyCode::KeyP);
            }
            _ => {}
        }
    }

    if (980..1350).contains(&frame) {
        let drone_sub = (frame / 16) % 4;
        match drone_sub {
            0 | 1 => {
                desired_keys.insert(KeyCode::KeyZ);
            }
            2 => {
                desired_keys.insert(KeyCode::KeyX);
            }
            3 => {
                desired_keys.insert(KeyCode::KeyC);
            }
            _ => {}
        }
    }

    if (1350..1750).contains(&frame) {
        let lead_shred = (frame / 3) % 8;
        match lead_shred {
            0 => {
                desired_keys.insert(KeyCode::KeyQ);
            }
            1 => {
                desired_keys.insert(KeyCode::KeyW);
            }
            2 => {
                desired_keys.insert(KeyCode::KeyE);
            }
            3 => {
                desired_keys.insert(KeyCode::KeyT);
            }
            4 => {
                desired_keys.insert(KeyCode::KeyY);
            }
            5 => {
                desired_keys.insert(KeyCode::KeyU);
            }
            6 => {
                desired_keys.insert(KeyCode::KeyI);
            }
            7 => {
                desired_keys.insert(KeyCode::KeyO);
            }
            _ => {}
        }
    }

    for &key in desired_keys.difference(active_keys) {
        key_events.write(KeyboardInput {
            key_code: key,
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
            repeat: false,
            text: None,
        });
    }

    for &key in active_keys.difference(&desired_keys) {
        key_events.write(KeyboardInput {
            key_code: key,
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state: ButtonState::Released,
            window: Entity::PLACEHOLDER,
            repeat: false,
            text: None,
        });
    }

    *active_keys = desired_keys;
}

fn handle_knob_sweeps(
    frame: u32,
    knobs_query: &mut Query<(&mut Knob, &ChildOf)>,
    node_id_query: &Query<&tonarack::audio::graph::NodeId>,
    parent_query: &Query<&ChildOf>,
    app_events: &mut MessageWriter<AppEvent>,
) {
    if !frame.is_multiple_of(3) {
        return;
    }

    let time_sec = frame as f32 / 30.0;
    let sweep_norm = (0.5 + 0.45 * (time_sec * 1.5).sin()).clamp(0.01, 0.99);

    for (mut knob, parent) in knobs_query.iter_mut() {
        let is_target_param = knob.param_name.contains("cutoff")
            || knob.param_name.contains("freq")
            || knob.param_name.contains("decay")
            || knob.param_name.contains("drive")
            || knob.param_name.contains("rate");

        if !is_target_param {
            continue;
        }

        let mapped_val = if knob.param_name.contains("cutoff") || knob.param_name.contains("freq") {
            let min_f = knob.min.max(20.0);
            let max_f = knob.max.max(min_f + 10.0);
            min_f * (max_f / min_f).powf(sweep_norm)
        } else {
            knob.min + sweep_norm * (knob.max - knob.min)
        };

        knob.value = mapped_val;

        let mut current = parent.0;
        for _ in 0..10 {
            if let Ok(node_id) = node_id_query.get(current) {
                app_events.write(AppEvent::ParameterChange {
                    node_id: node_id.0,
                    param_name: knob.param_name.clone(),
                    value: mapped_val,
                });
                break;
            }
            if let Ok(p) = parent_query.get(current) {
                current = p.0;
            } else {
                break;
            }
        }
    }
}

fn handle_camera_panning(
    frame: u32,
    session: &SessionState,
    world_style_query: &mut Query<&mut Node, With<GraphEditorWorld>>,
) {
    if let Some(mut style) = world_style_query.iter_mut().next() {
        let t = frame as f32 * 0.04;
        let pan_x = (t * 0.5).sin() * 25.0;
        let pan_y = (t * 0.35).cos() * 15.0;

        style.left = Val::Px(session.anchor_x + pan_x);
        style.top = Val::Px(session.anchor_y + pan_y);
    }
}

fn handle_zoom_demonstration(frame: u32, interaction: Option<&mut InteractionState>) {
    let Some(is) = interaction else {
        return;
    };

    if (610..660).contains(&frame) {
        let progress = (frame - 610) as f32 / 50.0;
        let zoom = 0.56 + 0.22 * (progress * std::f32::consts::FRAC_PI_2).sin();
        is.zoom_level = zoom;
        is.target_zoom_level = zoom;
    } else if (660..710).contains(&frame) {
        let progress = (frame - 660) as f32 / 50.0;
        let zoom = 0.78 - 0.34 * (progress * std::f32::consts::FRAC_PI_2).sin();
        is.zoom_level = zoom;
        is.target_zoom_level = zoom;
    } else if (710..740).contains(&frame) {
        let progress = (frame - 710) as f32 / 30.0;
        let zoom = 0.44 + 0.12 * progress;
        is.zoom_level = zoom;
        is.target_zoom_level = zoom;
    }
}

fn handle_cable_drag_demonstration(
    frame: u32,
    session: &mut SessionState,
    interaction: Option<&mut InteractionState>,
    state: Option<&mut tonarack::core::state::TonaRackState>,
    interactive: &mut StudioInteractiveQueries<'_, '_>,
) {
    let Some(is) = interaction else {
        return;
    };

    if (70..130).contains(&frame) {
        let target_node = interactive
            .physics_query
            .iter()
            .find(|(_, d, _)| {
                !d.outputs.is_empty()
                    && (d.name.contains("Filter")
                        || d.name.contains("Synth")
                        || d.name.contains("Wavetable"))
            })
            .or_else(|| {
                interactive
                    .physics_query
                    .iter()
                    .find(|(_, d, _)| !d.outputs.is_empty())
            });

        if let Some((node_id, def, _)) = target_node {
            let source_pin = def.outputs[0].name.clone();
            let progress = (frame - 70) as f32 / 60.0;
            let cursor_x = 520.0 + progress * 200.0;
            let cursor_y = 320.0 + (progress * std::f32::consts::PI).sin() * 70.0;

            is.cursor_pos = Vec2::new(cursor_x, cursor_y);
            is.mode = InteractionMode::DraggingWire {
                source_node: *node_id,
                source_pin,
                source_entity: Entity::PLACEHOLDER,
            };
        }
    } else if frame == 130 {
        is.mode = InteractionMode::Idle;
    } else if frame == 1060 {
        if let Some(ref mut ag) = interactive.audio_graph
            && let Some(wire) = ag.wires.last().cloned()
        {
            session.unplugged_wire = Some(wire.clone());
            ag.wires.retain(|w| w != &wire);
            if let Some(st) = state {
                st.wires.retain(|w| {
                    !(w.source_node == wire.source_node.0
                        && w.source_port == wire.source_pin
                        && w.dest_node == wire.target_node.0
                        && w.dest_port == wire.target_pin)
                });
            }
            is.mode = InteractionMode::DraggingWire {
                source_node: wire.source_node,
                source_pin: wire.source_pin,
                source_entity: Entity::PLACEHOLDER,
            };
        }
    } else if (1061..1135).contains(&frame) {
        if let Some(ref wire) = session.unplugged_wire {
            let progress = (frame - 1060) as f32 / 75.0;
            let cursor_x = 540.0 + progress * 160.0;
            let cursor_y = 330.0 + (progress * std::f32::consts::PI * 1.5).sin() * 65.0;
            is.cursor_pos = Vec2::new(cursor_x, cursor_y);
            is.mode = InteractionMode::DraggingWire {
                source_node: wire.source_node,
                source_pin: wire.source_pin.clone(),
                source_entity: Entity::PLACEHOLDER,
            };
        }
    } else if frame == 1135 {
        if let Some(wire) = session.unplugged_wire.take() {
            if let Some(ref mut ag) = interactive.audio_graph {
                ag.wires.push(wire.clone());
            }
            if let Some(st) = state {
                st.wires.push(tonarack::core::state::WireData {
                    source_node: wire.source_node.0,
                    source_port: wire.source_pin,
                    dest_node: wire.target_node.0,
                    dest_port: wire.target_pin,
                    color: bevy::color::LinearRgba::rgb(1.0, 0.72, 0.2),
                });
            }
        }
        is.mode = InteractionMode::Idle;
    }
}

fn handle_node_drag_demonstration(
    frame: u32,
    session: &mut SessionState,
    state: Option<&mut tonarack::core::state::TonaRackState>,
    interactive: &mut StudioInteractiveQueries<'_, '_>,
) {
    if (1230..1390).contains(&frame) {
        if session.dragged_node_base_pos.is_none() {
            let target = interactive
                .physics_query
                .iter()
                .find(|(_, d, _)| {
                    d.name.contains("Filter")
                        || d.name.contains("Synth")
                        || d.name.contains("Oscillator")
                        || d.name.contains("Chorus")
                })
                .or_else(|| interactive.physics_query.iter().next())
                .map(|(id, _, phys)| (*id, phys.target_position));
            session.dragged_node_base_pos = target;
        }

        if let Some((target_id, base_pos)) = session.dragged_node_base_pos {
            let progress = (frame - 1230) as f32 / 160.0;
            let dx = 95.0 * (progress * std::f32::consts::TAU).sin();
            let dy = 45.0 * (progress * std::f32::consts::TAU * 2.0).sin();
            let new_pos = base_pos + Vec2::new(dx, dy);

            for (node_id, _, mut physics) in interactive.physics_query.iter_mut() {
                if *node_id == target_id {
                    physics.target_position = new_pos;
                    physics.current_position = new_pos;
                }
            }
            if let Some(st) = state
                && let Some(node_data) = st.nodes.get_mut(&target_id.0)
            {
                node_data.position = new_pos;
            }
        }
    } else if frame == 1390
        && let Some((target_id, base_pos)) = session.dragged_node_base_pos.take()
    {
        for (node_id, _, mut physics) in interactive.physics_query.iter_mut() {
            if *node_id == target_id {
                physics.target_position = base_pos;
                physics.current_position = base_pos;
            }
        }
        if let Some(st) = state
            && let Some(node_data) = st.nodes.get_mut(&target_id.0)
        {
            node_data.position = base_pos;
        }
    }
}

fn populate_studio_arrangement_clips(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
) {
    use audio_engine::data_model::arranger::{Clip, ClipData, WarpMode};

    let make_clip = |start_beat: f64, length_beats: f64, track_target: usize, name: &str| Clip {
        start_beat,
        length_beats,
        start_bar: (start_beat / 4.0) as u32,
        length_bars: (length_beats / 4.0).ceil() as u32,
        track_target,
        data: ClipData::String(name.to_string()),
        preset_override: None,
        detected_bpm: Some(120.0),
        target_duration_beats: Some(length_beats),
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        warp_mode: WarpMode::None,
        warp_markers: vec![],
        dynamic_length_variations: vec![],
        length_override: None,
        pitch_curve: None,
    };

    arranger.clips = vec![
        make_clip(0.0, 24.0, 0, "sub_boom.wav"),
        make_clip(26.0, 34.0, 0, "drum_break_120bpm.wav"),
        make_clip(62.0, 42.0, 0, "acoustic_kick.wav"),
        make_clip(8.0, 24.0, 1, "analog_bass_C2.wav"),
        make_clip(34.0, 36.0, 1, "fm_pluck_C3.wav"),
        make_clip(72.0, 32.0, 1, "cyberpunk_bass.wav"),
        make_clip(16.0, 28.0, 2, "synth_arp_120bpm.wav"),
        make_clip(48.0, 56.0, 2, "lead_screamer_solo.wav"),
        make_clip(0.0, 48.0, 3, "ambient_pad_chord.wav"),
        make_clip(52.0, 52.0, 3, "white_noise_sweep.wav"),
    ];
}
