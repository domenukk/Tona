use bevy::prelude::*;

use super::{KnobDemoQueries, KnobDemoState};

const MODULE_MIXER: &str = "Mixer";
const MODULE_LFO: &str = "LFO";
const MODULE_TONALANG: &str = "Tona";
const MODULE_UNIVERSAL_SEQUENCER: &str = "Universal Sequencer";
const MODULE_DRUM_MACHINE: &str = "Drum Machine";
const MODULE_OUTPUT: &str = "Output";

const PARAM_RATE: &str = "rate";
const PIN_OUT: &str = "out";
const PIN_OUT1: &str = "out1";
const PIN_IN: &str = "in";
const PIN_IN3: &str = "in3";
const PIN_IN4: &str = "in4";
const PIN_AUX_IN: &str = "aux_in";
const PIN_STEM_SYNTH: &str = "stem_synth";

const TONALANG_SPAWN_POS: Vec2 = Vec2::new(480.0, 825.0);
const DEMO_LFO_TARGET_RATE_HZ: f32 = 3.0;
const DEMO_LFO_INITIAL_RATE_HZ: f32 = 0.3;
const DEMO_LFO_RATE_MATCH_EPSILON: f32 = 0.05;

const FALLBACK_SRC_SCREEN_POS: Vec2 = Vec2::new(410.0, 740.0);
const FALLBACK_DST_SCREEN_POS: Vec2 = Vec2::new(960.0, 620.0);
const DRAG_START_SENTINEL_DIVISOR: f32 = 2.0;
const MIDPOINT_LERP_T: f32 = 0.5;
const ENDPOINT_LERP_T: f32 = 1.0;

const VF_STEM_DRAG_START: u32 = 95;
const VF_STEM_DRAG_MID: u32 = 96;
const VF_STEM_DRAG_HOVER: u32 = 97;
const VF_STEM_CONNECT: u32 = 98;
const VF_MIXER_AUX_CONNECT: u32 = 99;

pub fn spawn_tonalang_into_graph(
    commands: &mut Commands,
    demo: &mut KnobDemoState,
    modules_query: &Query<(Entity, &tonarack::core::module::ModuleTypeComponent)>,
    kq: &KnobDemoQueries,
) {
    let mut mixer_nid = None;
    let mut lfo_nid = None;
    let mut drum_nid = None;
    let mut output_nid = None;
    for (ent, mod_type) in modules_query.iter() {
        if let Ok(nid) = kq.node_ids.get(ent) {
            match mod_type.0.as_str() {
                MODULE_MIXER if mixer_nid.is_none() => mixer_nid = Some(*nid),
                MODULE_LFO if lfo_nid.is_none() => lfo_nid = Some(*nid),
                MODULE_DRUM_MACHINE if drum_nid.is_none() => drum_nid = Some(*nid),
                MODULE_OUTPUT if output_nid.is_none() => output_nid = Some(*nid),
                _ => {}
            }
        }
    }
    let vs_id = tonarack::audio::graph::NodeId::new();
    demo.tonalang_node_id = Some(vs_id);
    demo.mixer_node_id = mixer_nid;

    commands.queue(move |world: &mut World| {
        let world_root = world
            .query_filtered::<Entity, With<tonarack::ui::editor::GraphEditorWorld>>()
            .iter(world)
            .next();
        world.resource_scope(
            |world, mut state: Mut<tonarack::core::state::TonaRackState>| {
                state.nodes.insert(
                    vs_id.0,
                    tonarack::core::state::NodeData {
                        state: Box::new(tonarack::modules::tonalang::TonalangState::default()),
                        position: TONALANG_SPAWN_POS,
                        metadata: tonarack::core::state::NodeMetadata::new(),
                        group_id: None,
                        name: Some(MODULE_TONALANG.to_string()),
                    },
                );
                world.resource_scope(
                    |world, registry: Mut<tonarack::core::module::ModuleRegistry>| {
                        world.resource_scope(|world, asset_server: Mut<AssetServer>| {
                            let mut cmds = world.commands();
                            tonarack::ui::ui_actions::spawn_node_core(
                                &mut cmds,
                                &asset_server,
                                tonarack::ui::ui_actions::SpawnNodeParams::<
                                    std::collections::hash_map::RandomState,
                                > {
                                    registry: &registry,
                                    name: MODULE_TONALANG,
                                    display_name: Some(MODULE_TONALANG),
                                    pos: TONALANG_SPAWN_POS,
                                    node_id: vs_id,
                                    parent: world_root,
                                    initial_settings: None,
                                    node_data: None,
                                },
                            );
                        });
                    },
                );
                if let Some(l_id) = lfo_nid {
                    world.write_message(tonarack::core::events::AppEvent::ParameterChange {
                        node_id: l_id.0,
                        param_name: PARAM_RATE.to_string(),
                        value: DEMO_LFO_TARGET_RATE_HZ,
                    });
                    let mut q_knobs = world.query::<&mut tonarack::ui::widgets::knob::Knob>();
                    for mut k in q_knobs.iter_mut(world) {
                        if k.param_name == PARAM_RATE
                            && (k.value - DEMO_LFO_INITIAL_RATE_HZ).abs()
                                < DEMO_LFO_RATE_MATCH_EPSILON
                        {
                            k.value = DEMO_LFO_TARGET_RATE_HZ;
                            k.default_value = DEMO_LFO_TARGET_RATE_HZ;
                        }
                    }
                }
                if let Some(d_id) = drum_nid {
                    for (param, val) in [("pad2_tone", 0.32), ("pad3_tone", 0.32)] {
                        world.write_message(tonarack::core::events::AppEvent::ParameterChange {
                            node_id: d_id.0,
                            param_name: param.to_string(),
                            value: val,
                        });
                    }
                }
                if let Some(o_id) = output_nid {
                    world.write_message(tonarack::core::events::AppEvent::ParameterChange {
                        node_id: o_id.0,
                        param_name: "gain".to_string(),
                        value: 0.85,
                    });
                }
                if let Some(m_id) = mixer_nid {
                    for (param, val) in [
                        ("gain3", 0.55),
                        ("gain4", 0.55),
                        ("pan1", -0.22),
                        ("pan2", -0.16),
                        ("pan3", 0.28),
                        ("pan4", -0.22),
                        ("eq_low0", 0.44),
                        ("eq_low1", 0.40),
                        ("eq_low2", 0.40),
                        ("eq_low3", 0.40),
                        ("eq_low4", 0.40),
                        ("eq_high0", 0.72),
                        ("eq_high1", 0.84),
                        ("eq_high2", 0.86),
                        ("eq_high3", 0.84),
                        ("eq_high4", 0.84),
                    ] {
                        world.write_message(tonarack::core::events::AppEvent::ParameterChange {
                            node_id: m_id.0,
                            param_name: param.to_string(),
                            value: val,
                        });
                    }
                    world.resource_scope(
                        |world, mut graph: Mut<tonarack::audio::graph::AudioGraph>| {
                            assert!(
                                tonarack::ui::ui_actions::spawn_connection(
                                    &mut graph,
                                    &mut state,
                                    vs_id,
                                    PIN_OUT.to_string(),
                                    m_id,
                                    PIN_IN3.to_string(),
                                )
                                .is_none()
                            );
                            world.write_message(tonarack::audio::graph::WireConnected(
                                tonarack::audio::graph::Wire {
                                    source_node: vs_id,
                                    source_pin: PIN_OUT.to_string(),
                                    target_node: m_id,
                                    target_pin: PIN_IN3.to_string(),
                                },
                            ));
                        },
                    );
                }
            },
        );
    });
}

pub type PortNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static tonarack::ui::widgets::ports::Port,
        &'static Node,
    ),
    (
        Without<tonarack::ui::editor::GraphEditorWorld>,
        Without<tonarack::ui::widgets::node::NodeViewport>,
        Without<tonarack::ui::widgets::expansion::ParameterItem>,
        Without<tonarack::ui::widgets::node::NodeBody>,
        Without<tonarack::modules::visualizer::VisualizerBar>,
    ),
>;

pub fn verify_dynamic_n_plus_1_ports(
    audio_graph: &tonarack::audio::graph::AudioGraph,
    modules_query: &Query<(Entity, &tonarack::core::module::ModuleTypeComponent)>,
    port_query: &PortNodeQuery,
    kq: &KnobDemoQueries,
) {
    let mut seen_src = std::collections::HashSet::new();
    let mut seen_dst = std::collections::HashSet::new();
    for w in &audio_graph.wires {
        assert!(
            seen_src.insert((w.source_node, w.source_pin.as_str())),
            "Output port {:?}:'{}' must never be connected more than once",
            w.source_node,
            w.source_pin
        );
        assert!(
            seen_dst.insert((w.target_node, w.target_pin.as_str())),
            "Input port {:?}:'{}' must never be connected more than once",
            w.target_node,
            w.target_pin
        );
    }

    for (ent, mod_type) in modules_query.iter() {
        let Ok(nid) = kq.node_ids.get(ent) else {
            continue;
        };
        if !matches!(
            mod_type.0.as_str(),
            MODULE_MIXER | MODULE_UNIVERSAL_SEQUENCER | MODULE_TONALANG | MODULE_DRUM_MACHINE
        ) {
            continue;
        }
        let connected_out_pins: std::collections::HashSet<&str> = audio_graph
            .wires
            .iter()
            .filter(|w| w.source_node == *nid)
            .map(|w| w.source_pin.as_str())
            .collect();
        let visible_out_ports = port_query
            .iter()
            .filter(|(_, p, n)| p.node_id == *nid && !p.is_input && n.display != Display::None)
            .count();
        assert_eq!(
            visible_out_ports,
            connected_out_pins.len() + 1,
            "Module '{}' ({:?}) must expose strictly N+1 output ports (connected={}, visible={})",
            mod_type.0,
            nid,
            connected_out_pins.len(),
            visible_out_ports
        );

        if mod_type.0 == MODULE_MIXER {
            let connected_in_pins: std::collections::HashSet<&str> = audio_graph
                .wires
                .iter()
                .filter(|w| w.target_node == *nid)
                .map(|w| w.target_pin.as_str())
                .collect();
            let visible_in_ports = port_query
                .iter()
                .filter(|(_, p, n)| p.node_id == *nid && p.is_input && n.display != Display::None)
                .count();
            assert_eq!(
                visible_in_ports,
                connected_in_pins.len() + 1,
                "Mixer ({:?}) must expose strictly N+1 input ports (connected={}, visible={})",
                nid,
                connected_in_pins.len(),
                visible_in_ports
            );
        }
    }
}

pub fn drive_stem_routing_step(
    vf: u32,
    commands: &mut Commands,
    demo: &KnobDemoState,
    is: &mut tonarack::ui::interaction::InteractionState,
    pvm: Option<&tonarack::ui::widgets::cables_3d::PortVisualMap>,
    cam_opt: Option<(&Camera, &GlobalTransform, &Projection)>,
    (audio_graph, tonarack_state, port_query): (
        &mut tonarack::audio::graph::AudioGraph,
        &mut tonarack::core::state::TonaRackState,
        &PortNodeQuery,
    ),
) {
    let (Some(vs_id), Some(m_id), Some(pvm), Some((cam, cam_gt, _))) =
        (demo.tonalang_node_id, demo.mixer_node_id, pvm, cam_opt)
    else {
        return;
    };
    let src_screen =
        pvm.get_port(vs_id, PIN_STEM_SYNTH)
            .map_or(FALLBACK_SRC_SCREEN_POS, |(p, _)| {
                cam.world_to_viewport(cam_gt, *p)
                    .unwrap_or(FALLBACK_SRC_SCREEN_POS)
            });
    let dst_screen = pvm
        .get_port(m_id, PIN_IN4)
        .map_or(FALLBACK_DST_SCREEN_POS, |(p, _)| {
            cam.world_to_viewport(cam_gt, *p)
                .unwrap_or(FALLBACK_DST_SCREEN_POS)
        });

    match vf {
        VF_STEM_DRAG_START => {
            let src_entity = port_query
                .iter()
                .find_map(|(e, p, _)| {
                    (p.node_id == vs_id && p.pin_id == PIN_STEM_SYNTH).then_some(e)
                })
                .unwrap_or(Entity::PLACEHOLDER);
            is.cursor_pos = src_screen;
            is.drag_start_screen_pos = Some(Vec2::splat(f32::MAX / DRAG_START_SENTINEL_DIVISOR));
            is.detached_port = None;
            is.mode = tonarack::ui::interaction::InteractionMode::DraggingWire {
                source_node: vs_id,
                source_pin: PIN_STEM_SYNTH.to_string(),
                source_entity: src_entity,
            };
        }
        VF_STEM_DRAG_MID | VF_STEM_DRAG_HOVER => {
            let t = if vf == VF_STEM_DRAG_MID {
                MIDPOINT_LERP_T
            } else {
                ENDPOINT_LERP_T
            };
            is.cursor_pos = src_screen.lerp(dst_screen, t);
            if vf == VF_STEM_DRAG_HOVER {
                is.hovered_port = Some((m_id, PIN_IN4.to_string()));
            }
        }
        VF_STEM_CONNECT => {
            assert!(
                tonarack::ui::ui_actions::spawn_connection(
                    audio_graph,
                    tonarack_state,
                    vs_id,
                    PIN_STEM_SYNTH.to_string(),
                    m_id,
                    PIN_IN4.to_string(),
                )
                .is_none()
            );
            commands.write_message(tonarack::audio::graph::WireConnected(
                tonarack::audio::graph::Wire {
                    source_node: vs_id,
                    source_pin: PIN_STEM_SYNTH.to_string(),
                    target_node: m_id,
                    target_pin: PIN_IN4.to_string(),
                },
            ));
            is.mode = tonarack::ui::interaction::InteractionMode::Idle;
            is.hovered_port = None;
            is.detached_port = None;
        }
        VF_MIXER_AUX_CONNECT => {
            // Also connect Mixer's N+1 spare output ("out1") into Output's spare input ("aux_in")
            // so Mixer has 2 connected outputs ("out", "out1") and spawns "out2" as its 3rd (N+1) port!
            let target_id = tonarack_state
                .nodes
                .iter()
                .find_map(|(id, n)| {
                    (n.state.module_name() == MODULE_OUTPUT)
                        .then_some(tonarack::audio::graph::NodeId(*id))
                })
                .unwrap_or(vs_id);
            let target_pin = if target_id == vs_id {
                PIN_IN
            } else {
                PIN_AUX_IN
            };
            assert!(
                tonarack::ui::ui_actions::spawn_connection(
                    audio_graph,
                    tonarack_state,
                    m_id,
                    PIN_OUT1.to_string(),
                    target_id,
                    target_pin.to_string(),
                )
                .is_none()
            );
            commands.write_message(tonarack::audio::graph::WireConnected(
                tonarack::audio::graph::Wire {
                    source_node: m_id,
                    source_pin: PIN_OUT1.to_string(),
                    target_node: target_id,
                    target_pin: target_pin.to_string(),
                },
            ));
        }
        _ => {}
    }
}

const GLISSANDO_PIANO_KEYS: [KeyCode; 15] = [
    KeyCode::KeyQ,
    KeyCode::KeyW,
    KeyCode::KeyE,
    KeyCode::KeyR,
    KeyCode::KeyT,
    KeyCode::KeyY,
    KeyCode::KeyU,
    KeyCode::KeyI,
    KeyCode::KeyE,
    KeyCode::KeyT,
    KeyCode::KeyU,
    KeyCode::KeyI,
    KeyCode::KeyB,
    KeyCode::KeyN,
    KeyCode::KeyM,
];

pub fn drive_synth_performance_demo(vf: u32, commands: &mut Commands, kq: &mut KnobDemoQueries) {
    use tonarack::ui::widgets::{
        keyboard::{KeyboardChordModeButton, KeyboardHoldButton},
        synth_pad::{SynthAuditionButton, SynthCharacterPreset, SynthMorphPad, SynthPatchButton},
    };

    let target_preset = match vf {
        102 => Some(SynthCharacterPreset::Acid),
        109 => Some(SynthCharacterPreset::Reese),
        116 => Some(SynthCharacterPreset::Pluck),
        123 => Some(SynthCharacterPreset::Pad),
        130 => Some(SynthCharacterPreset::Lead),
        _ => None,
    };
    if let Some(preset) = target_preset {
        commands.queue(move |world: &mut World| {
            let mut q = world.query::<(Entity, &SynthPatchButton, &mut vut::Interaction)>();
            let mut matched = None;
            for (ent, btn, mut inter) in q.iter_mut(world) {
                if btn.preset == preset {
                    *inter = vut::Interaction::Pressed;
                    matched = Some(ent);
                    break;
                }
            }
            if let Some(ent) = matched {
                bevy::ecs::system::RunSystemOnce::run_system_once(
                    &mut *world,
                    tonarack::ui::widgets::synth_pad::handle_synth_patch_buttons,
                )
                .expect("run handle_synth_patch_buttons");
                if let Some(mut inter) = world.get_mut::<vut::Interaction>(ent) {
                    *inter = vut::Interaction::None;
                }
            }
        });
    }

    let audition_active = matches!(vf, 103..=107 | 127..=132);
    if matches!(vf, 103 | 108 | 127 | 133) {
        commands.queue(move |world: &mut World| {
            let mut q = world.query_filtered::<&mut vut::Interaction, With<SynthAuditionButton>>();
            for mut inter in q.iter_mut(world) {
                *inter = if audition_active {
                    vut::Interaction::Pressed
                } else {
                    vut::Interaction::None
                };
            }
            bevy::ecs::system::RunSystemOnce::run_system_once(
                &mut *world,
                tonarack::ui::widgets::synth_pad::handle_synth_audition_button,
            )
            .expect("run handle_synth_audition_button");
        });
    }

    if (104..=128).contains(&vf) {
        let phase = (vf - 104) as f32 / 24.0;
        let norm_x = (0.54 + 0.34 * phase).clamp(0.32, 0.90);
        let norm_y = (0.44 - 0.14 * (phase * core::f32::consts::TAU).cos()).clamp(0.20, 0.64);
        let still_dragging = vf < 128;
        commands.queue(move |world: &mut World| {
            let mut q = world.query::<&mut SynthMorphPad>();
            for mut pad in q.iter_mut(world) {
                pad.norm_x = norm_x;
                pad.norm_y = norm_y;
                pad.is_dragging = still_dragging;
            }
        });
    }

    if matches!(vf, 103 | 126) {
        commands.queue(move |world: &mut World| {
            let mut q = world.query_filtered::<&mut vut::Interaction, With<KeyboardHoldButton>>();
            for mut inter in q.iter_mut(world) {
                *inter = vut::Interaction::Pressed;
            }
            bevy::ecs::system::RunSystemOnce::run_system_once(
                &mut *world,
                tonarack::ui::widgets::keyboard::handle_keyboard_performance_controls,
            )
            .expect("run handle_keyboard_performance_controls");
            let mut q2 = world.query_filtered::<&mut vut::Interaction, With<KeyboardHoldButton>>();
            for mut inter in q2.iter_mut(world) {
                *inter = vut::Interaction::None;
            }
        });
    }

    if matches!(vf, 108 | 122) {
        commands.queue(move |world: &mut World| {
            let mut q =
                world.query_filtered::<&mut vut::Interaction, With<KeyboardChordModeButton>>();
            for mut inter in q.iter_mut(world) {
                *inter = vut::Interaction::Pressed;
            }
            bevy::ecs::system::RunSystemOnce::run_system_once(
                &mut *world,
                tonarack::ui::widgets::keyboard::handle_keyboard_performance_controls,
            )
            .expect("run handle_keyboard_performance_controls");
            let mut q2 =
                world.query_filtered::<&mut vut::Interaction, With<KeyboardChordModeButton>>();
            for mut inter in q2.iter_mut(world) {
                *inter = vut::Interaction::None;
            }
        });
    }

    if (101..=148).contains(&vf) {
        let step_idx = ((vf - 101) as usize) % GLISSANDO_PIANO_KEYS.len();
        let lead_key = GLISSANDO_PIANO_KEYS[step_idx];
        let octave_key = GLISSANDO_PIANO_KEYS[(step_idx + 7) % GLISSANDO_PIANO_KEYS.len()];
        let include_octave = vf < 108;
        let drum_pad_key = match (vf / 4) % 4 {
            0 => KeyCode::F1,
            1 => KeyCode::F2,
            2 => KeyCode::F3,
            _ => KeyCode::F5,
        };
        for (ent, vkey) in kq.virtual_keys_q.iter() {
            let should_press = vkey.key_code == lead_key
                || (include_octave && vkey.key_code == octave_key)
                || vkey.key_code == drum_pad_key;
            commands.entity(ent).insert(if should_press {
                vut::Interaction::Pressed
            } else {
                vut::Interaction::None
            });
        }
    } else if vf == 149 {
        for (ent, _) in kq.virtual_keys_q.iter() {
            commands.entity(ent).insert(vut::Interaction::None);
        }
    }
}

pub fn screenshot_test_root() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("tona_ui_screenshot_{}", std::process::id()))
}

pub fn artifact_dir() -> std::path::PathBuf {
    std::env::var("TONA_ARTIFACT_DIR").map_or_else(
        |_| screenshot_test_root().join("artifacts"),
        std::path::PathBuf::from,
    )
}

pub fn video_frames_dir() -> std::path::PathBuf {
    screenshot_test_root().join("video_frames")
}

pub fn default_audio_wav_path() -> std::path::PathBuf {
    screenshot_test_root().join("overhaul_audio.wav")
}

pub fn preset_screenshots_dir() -> std::path::PathBuf {
    artifact_dir().join("screenshots")
}

pub fn prepare_screenshot_dirs() {
    let frames = video_frames_dir();
    if frames.is_dir()
        && let Err(err) = std::fs::remove_dir_all(&frames)
    {
        eprintln!("Warning: Failed to clear {}: {err}", frames.display());
    }
    std::fs::create_dir_all(&frames).expect("create temp video frames dir");
    std::fs::create_dir_all(artifact_dir()).expect("create artifact dir");
}

pub fn cleanup_screenshot_test_temp() {
    let root = screenshot_test_root();
    if root.exists()
        && let Err(err) = std::fs::remove_dir_all(&root)
    {
        eprintln!(
            "Warning: Failed to remove temp screenshot dir {}: {err}",
            root.display()
        );
    }
    let autosave = std::path::Path::new("autosaves/autosave.json");
    if autosave.is_file() {
        if let Err(err) = std::fs::remove_file(autosave) {
            eprintln!("Warning: Failed to remove test autosave.json: {err}");
        }
        if let Err(err) = std::fs::remove_dir("autosaves")
            && err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("Warning: Failed to remove autosaves dir: {err}");
        }
    }
}
