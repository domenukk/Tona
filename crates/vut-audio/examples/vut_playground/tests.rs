use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use vut::{
    DockAreaState, EncoderState, FaderState, MachinedButtonState, NavigatorHost, RadioGroupState,
    ScrollState, SplitPaneState, SubWindowState, TextInputState,
    portal::{ModalBackdrop, PortalAnchorMarker, PortalContent, ToastTimer},
    signals::SignalCommandsExt,
    widgets::{
        badge::BadgeOverlay,
        chip::ChipState,
        command_palette::CommandPaletteMarker,
        grid::GridState,
        progress::ProgressBarState,
        stack::StackState,
        tabs::{TabButton, TabsState},
        toggle_switch::ToggleSwitchState,
        tooltip_host::TooltipNode,
        virtual_list::VirtualListState,
        xy_pad::XyPadState,
        zoomable_view::ZoomState,
    },
};
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
use vut_audio::widgets::video_player::VideoPlayerState;
use vut_audio::{
    AdvancedMeterState, ArrangementTimelineState, AutomationCurveState, ChannelStripState,
    PianoRollState, SessionLauncherState, TransportBarState,
    testing::VutTestHarness,
    widgets::{
        arcade_record_button::ArcadeRecordState,
        automation_curve::{CurvePointView, TensionHandleView},
        correlation_meter::CorrelationMeterState,
        custom_envelope::CustomEnvelopeState,
        export_dialog::ExportDialogState,
        expression_map_editor::ExpressionMapEditorState,
        file_browser::FileBrowserState,
        follow_actions::FollowActionsState,
        granular_waveform::GranularWaveformState,
        groove_box::GrooveBoxState,
        microtonal_scale::MicrotonalScaleState,
        modular_grid::ModularGridCanvas,
        pitch_editor::PitchEditorState,
        plugin_manager::PluginManagerState,
        score_editor::ScoreEditorState,
        spectrum_analyzer::SpectrumAnalyzerState,
        spectrum_split::SpectrumSplitState,
    },
};

use super::*;

#[test]
fn test_all_playground_ui_elements_spawn_and_interact() {
    let mut harness = VutTestHarness::new_full();
    harness.app.add_systems(Startup, setup);
    harness.tick(3);

    assert_eq!(harness.query_entities::<SplitPaneState>().len(), 2);
    assert_eq!(harness.query_entities::<DockAreaState>().len(), 2);
    assert_eq!(harness.query_entities::<SubWindowState>().len(), 2);
    assert!(!harness.query_entities::<ScrollState>().is_empty());
    assert!(!harness.query_entities::<TabsState>().is_empty());
    assert!(!harness.query_entities::<GridState>().is_empty());
    assert!(!harness.query_entities::<StackState>().is_empty());
    assert!(!harness.query_entities::<ZoomState>().is_empty());
    assert!(!harness.query_entities::<VirtualListState>().is_empty());
    assert!(!harness.query_entities::<NavigatorHost>().is_empty());

    let encoders = harness.query_entities::<EncoderState>();
    let faders = harness.query_entities::<FaderState>();
    let buttons = harness.query_entities::<MachinedButtonState>();
    let toggles = harness.query_entities::<ToggleSwitchState>();
    let radios = harness.query_entities::<RadioGroupState>();
    let inputs = harness.query_entities::<TextInputState>();
    let xypads = harness.query_entities::<XyPadState>();
    let arcades = harness.query_entities::<ArcadeRecordState>();
    let chips = harness.query_entities::<ChipState>();
    let progresses = harness.query_entities::<ProgressBarState>();
    let badges = harness.query_entities::<BadgeOverlay>();
    let portals = harness.query_entities::<PortalAnchorMarker>();
    let modals = harness.query_entities::<ModalBackdrop>();
    let toasts = harness.query_entities::<ToastTimer>();

    assert!(!encoders.is_empty(), "Encoders must spawn");
    assert!(!faders.is_empty(), "Faders must spawn");
    assert!(!buttons.is_empty(), "MachinedButtons must spawn");
    assert!(!toggles.is_empty(), "ToggleSwitches must spawn");
    assert!(!radios.is_empty(), "RadioGroups must spawn");
    assert!(!inputs.is_empty(), "TextInputs must spawn");
    assert!(!xypads.is_empty(), "XyPads must spawn");
    assert!(!arcades.is_empty(), "ArcadeRecordButtons must spawn");
    assert!(!chips.is_empty(), "Chips must spawn");
    assert!(!progresses.is_empty(), "ProgressBars must spawn");
    assert!(!badges.is_empty(), "Badges must spawn");
    assert!(!portals.is_empty(), "Portals must spawn");
    assert!(!modals.is_empty(), "Modals must spawn");
    assert!(!toasts.is_empty(), "Toasts must spawn");

    let cutoff_sig = harness.app.world().resource::<PlaygroundSignals>().cutoff;
    let cutoff_encoder = encoders
        .iter()
        .copied()
        .find(|&e| {
            harness
                .app
                .world()
                .get::<vut::widgets::encoder::EncoderBindSignal>(e)
                .is_some_and(|b| b.0 == cutoff_sig)
        })
        .expect("Cutoff encoder must exist");
    let tooltip_wrapper = harness
        .app
        .world()
        .get::<ChildOf>(cutoff_encoder)
        .expect("Encoder is wrapped in TooltipHost")
        .parent();
    harness
        .app
        .world_mut()
        .entity_mut(tooltip_wrapper)
        .trigger(|entity| bevy::prelude::PointerOver {
            entity,
            pointer: bevy::picking::events::Pointer::new(
                bevy::picking::pointer::PointerId::Mouse,
                bevy::picking::pointer::Location {
                    target: bevy_camera::RenderTarget::Window(bevy::window::WindowRef::Primary)
                        .normalize(Some(Entity::PLACEHOLDER))
                        .unwrap(),
                    position: Vec2::ZERO,
                },
            ),
            hit: bevy::picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
        });
    harness.tick(2);
    assert!(
        !harness.query_entities::<TooltipNode>().is_empty(),
        "Hovering TooltipHost must spawn TooltipNode"
    );

    assert!(!harness.query_entities::<TransportBarState>().is_empty());
    assert!(
        !harness
            .query_entities::<ArrangementTimelineState>()
            .is_empty()
    );
    assert!(!harness.query_entities::<SessionLauncherState>().is_empty());
    assert!(!harness.query_entities::<PianoRollState>().is_empty());
    assert!(!harness.query_entities::<GrooveBoxState>().is_empty());
    assert!(!harness.query_entities::<AutomationCurveState>().is_empty());
    assert!(!harness.query_entities::<CustomEnvelopeState>().is_empty());
    assert!(!harness.query_entities::<PitchEditorState>().is_empty());
    assert!(!harness.query_entities::<ScoreEditorState>().is_empty());
    assert!(
        !harness
            .query_entities::<ExpressionMapEditorState>()
            .is_empty()
    );
    assert!(!harness.query_entities::<MicrotonalScaleState>().is_empty());

    assert!(!harness.query_entities::<ChannelStripState>().is_empty());
    assert!(!harness.query_entities::<AdvancedMeterState>().is_empty());
    assert!(!harness.query_entities::<CorrelationMeterState>().is_empty());
    assert!(!harness.query_entities::<SpectrumAnalyzerState>().is_empty());
    assert!(!harness.query_entities::<SpectrumSplitState>().is_empty());
    assert!(!harness.query_entities::<GranularWaveformState>().is_empty());
    assert!(!harness.query_entities::<ModularGridCanvas>().is_empty());
    assert!(!harness.query_entities::<PluginManagerState>().is_empty());
    assert!(!harness.query_entities::<FileBrowserState>().is_empty());
    assert!(!harness.query_entities::<CommandPaletteMarker>().is_empty());
    assert!(!harness.query_entities::<FollowActionsState>().is_empty());
    assert!(!harness.query_entities::<ExportDialogState>().is_empty());
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    assert!(!harness.query_entities::<VideoPlayerState>().is_empty());

    let btn_entity = buttons[0];
    let initial_btn = harness.get::<MachinedButtonState>(btn_entity).is_on;
    harness.simulate_click(btn_entity);
    harness.tick(2);
    assert_eq!(
        harness.get::<MachinedButtonState>(btn_entity).is_on,
        !initial_btn,
        "MachinedButton click must toggle state"
    );

    let toggle_entity = toggles[0];
    let initial_toggle = harness.get::<ToggleSwitchState>(toggle_entity).is_on;
    harness.simulate_click(toggle_entity);
    harness.tick(2);
    assert_eq!(
        harness.get::<ToggleSwitchState>(toggle_entity).is_on,
        !initial_toggle,
        "ToggleSwitch click must toggle state"
    );

    let chip_entity = chips[0];
    let initial_chip = harness.get::<ChipState>(chip_entity).selected;
    harness.simulate_click(chip_entity);
    harness.tick(2);
    assert_eq!(
        harness.get::<ChipState>(chip_entity).selected,
        !initial_chip,
        "Chip click must toggle selection"
    );

    let enc_entity = encoders[0];
    let initial_enc = harness.get::<EncoderState>(enc_entity).current;
    harness.simulate_drag(enc_entity, Vec2::new(0.0, -40.0));
    harness.tick(2);
    assert_ne!(
        harness.get::<EncoderState>(enc_entity).current,
        initial_enc,
        "Encoder drag must update value"
    );

    let fader_entity = faders[0];
    let initial_fader = harness.get::<FaderState>(fader_entity).current;
    harness.simulate_drag(fader_entity, Vec2::new(0.0, -35.0));
    harness.tick(2);
    assert_ne!(
        harness.get::<FaderState>(fader_entity).current,
        initial_fader,
        "Fader drag must update value"
    );

    let tabs_entity = harness.query_entities::<TabsState>()[0];
    let tab_buttons = harness.query_entities::<TabButton>();
    assert!(tab_buttons.len() >= 2);
    let target_tb = tab_buttons
        .into_iter()
        .find(|&tb| {
            harness.get::<TabButton>(tb).index == 1
                && core::iter::successors(Some(tb), |&cur| {
                    harness.app.world().get::<ChildOf>(cur).map(|c| c.0)
                })
                .any(|anc| anc == tabs_entity)
        })
        .expect("TabButton(1) belonging to tabs_entity");
    harness.simulate_click(target_tb);
    harness.tick(2);
    assert_eq!(
        harness.get::<TabsState>(tabs_entity).active,
        1,
        "Clicking TabButton(1) must switch active tab to 1"
    );

    let curve_entity = harness.query_entities::<AutomationCurveState>()[0];
    let tension_handle = harness.query_entities::<TensionHandleView>()[0];
    harness.simulate_drag(tension_handle, Vec2::new(0.0, -25.0));
    harness.tick(2);
    assert!(
        harness.get::<AutomationCurveState>(curve_entity).tensions[0].abs() > 0.0,
        "Dragging tension handle must update curve tension"
    );
    let curve_point = harness.query_entities::<CurvePointView>()[1];
    harness.simulate_right_click(curve_point);
    harness.tick(2);

    let meter_sig = harness.query_entities::<Signal<MeterData>>()[0];
    harness.app.world_mut().commands().set_signal(
        meter_sig,
        MeterData {
            l_peak: 0.91,
            r_peak: 0.84,
            l_true_peak: 0.93,
            r_true_peak: 0.86,
            l_rms: 0.55,
            r_rms: 0.52,
            lufs_momentary: -12.5,
            lufs_short_term: -13.8,
            lufs_integrated: -14.2,
        },
    );
    harness.tick(2);
    let meter_entities = harness.query_entities::<AdvancedMeterState>();
    assert!(
        meter_entities
            .iter()
            .any(|&e| (harness.get::<AdvancedMeterState>(e).data.l_peak - 0.91).abs() < 1e-5),
        "AdvancedMeter bound to MeterData signal must update l_peak"
    );
}

#[derive(Clone, Copy, Debug)]
struct PlaygroundShotPhase {
    filename: &'static str,
    left_tab: usize,
    right_tab: usize,
    seq_tab: usize,
    sync_on: bool,
    open_dropdown: bool,
    show_modal: bool,
}

const PLAYGROUND_PHASES: &[PlaygroundShotPhase] = &[
    PlaygroundShotPhase {
        filename: "vut_01_controls_and_browsers.png",
        left_tab: 0,
        right_tab: 0,
        seq_tab: 0,
        sync_on: false,
        open_dropdown: false,
        show_modal: false,
    },
    PlaygroundShotPhase {
        filename: "vut_02_controls_active_and_dropdown.png",
        left_tab: 0,
        right_tab: 0,
        seq_tab: 0,
        sync_on: true,
        open_dropdown: true,
        show_modal: false,
    },
    PlaygroundShotPhase {
        filename: "vut_03_arrangement_and_actions.png",
        left_tab: 1,
        right_tab: 1,
        seq_tab: 0,
        sync_on: false,
        open_dropdown: false,
        show_modal: false,
    },
    PlaygroundShotPhase {
        filename: "vut_04_session_launcher_and_export.png",
        left_tab: 1,
        right_tab: 2,
        seq_tab: 1,
        sync_on: false,
        open_dropdown: false,
        show_modal: false,
    },
    PlaygroundShotPhase {
        filename: "vut_05_piano_roll.png",
        left_tab: 1,
        right_tab: 0,
        seq_tab: 2,
        sync_on: false,
        open_dropdown: false,
        show_modal: false,
    },
    PlaygroundShotPhase {
        filename: "vut_06_score_editor.png",
        left_tab: 1,
        right_tab: 1,
        seq_tab: 3,
        sync_on: false,
        open_dropdown: false,
        show_modal: false,
    },
    PlaygroundShotPhase {
        filename: "vut_07_modulation_and_pitch.png",
        left_tab: 2,
        right_tab: 2,
        seq_tab: 0,
        sync_on: false,
        open_dropdown: false,
        show_modal: false,
    },
    PlaygroundShotPhase {
        filename: "vut_08_mixer_meters_and_modal.png",
        left_tab: 3,
        right_tab: 0,
        seq_tab: 0,
        sync_on: false,
        open_dropdown: false,
        show_modal: true,
    },
];

#[derive(Resource, Default)]
struct VisualTestController {
    phase_idx: usize,
    frames_in_phase: u32,
    taking_screenshot: bool,
    completed_phases: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

fn drive_visual_test(
    mut commands: Commands,
    mut ctrl: ResMut<VisualTestController>,
    sigs: Option<Res<PlaygroundSignals>>,
    window_q: Query<Entity, With<bevy::window::PrimaryWindow>>,
    mut portal_q: Query<(&Name, &mut Node), (With<PortalContent>, Without<ModalBackdrop>)>,
    mut modal_q: Query<&mut Node, With<ModalBackdrop>>,
) {
    if ctrl.taking_screenshot || ctrl.phase_idx >= PLAYGROUND_PHASES.len() {
        return;
    }
    let Some(sigs) = sigs else {
        return;
    };
    ctrl.frames_in_phase += 1;
    let phase = PLAYGROUND_PHASES[ctrl.phase_idx];

    if ctrl.frames_in_phase == 2 {
        commands.set_signal(sigs.left_tab, phase.left_tab);
        commands.set_signal(sigs.right_tab, phase.right_tab);
        commands.set_signal(sigs.seq_tab, phase.seq_tab);
        commands.set_signal(sigs.sync, phase.sync_on);
        commands.set_signal(sigs.cutoff, if phase.sync_on { 0.82_f32 } else { 0.48_f32 });
        commands.set_signal(sigs.res, if phase.sync_on { 0.68_f32 } else { 0.32_f32 });
        commands.set_signal(sigs.vol, if phase.sync_on { 112.0_f32 } else { 96.0_f32 });
        commands.set_signal(sigs.osc, usize::from(phase.sync_on));
        commands.set_signal(sigs.meter, default_meter_data());
        commands.set_signal(sigs.spectrum, default_spectrum_data());

        for (name, mut p_node) in &mut portal_q {
            if name.as_str() == "DropdownPortal" {
                p_node.display = if phase.open_dropdown {
                    Display::Flex
                } else {
                    Display::None
                };
            }
        }
        for mut m_node in &mut modal_q {
            m_node.display = if phase.show_modal {
                Display::Flex
            } else {
                Display::None
            };
        }
    }

    let settle_frames = if ctrl.phase_idx == 0 { 35 } else { 18 };
    if ctrl.frames_in_phase >= settle_frames
        && let Some(window) = window_q.iter().next()
    {
        commands.spawn(Screenshot::window(window));
        ctrl.taking_screenshot = true;
    }
}

fn on_visual_screenshot_captured(
    trigger: On<ScreenshotCaptured>,
    mut ctrl: ResMut<VisualTestController>,
    mut exit: MessageWriter<bevy::app::AppExit>,
) {
    if ctrl.phase_idx >= PLAYGROUND_PHASES.len() {
        return;
    }
    let phase = PLAYGROUND_PHASES[ctrl.phase_idx];
    let img = trigger
        .event()
        .image
        .clone()
        .try_into_dynamic()
        .expect("Convert screenshot to DynamicImage");

    let rgba = img.to_rgba8();
    assert!(
        rgba.width() >= 1000 && rgba.height() >= 500,
        "Unexpected screenshot dimensions: {}x{}",
        rgba.width(),
        rgba.height()
    );

    let out_dir = match std::env::var("VUT_SCREENSHOT_DIR") {
        Ok(dir) => dir,
        Err(_var_err) => std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../artifacts/screenshots")
            .to_string_lossy()
            .to_string(),
    };
    std::fs::create_dir_all(&out_dir).expect("create screenshot output dir");
    let dest = std::path::Path::new(&out_dir).join(phase.filename);
    img.save(&dest).expect("save screenshot PNG");

    let mut non_bg_pixels = 0_usize;
    let first_pixel = rgba.get_pixel(0, 0).0;
    for px in rgba.pixels() {
        if px.0 != first_pixel {
            non_bg_pixels += 1;
        }
    }
    println!(
        "Saved VUT playground screenshot: {} ({} non-bg pixels)",
        dest.display(),
        non_bg_pixels
    );
    assert!(
        non_bg_pixels > 20_000,
        "Screenshot {} appears blank or nearly uniform (only {} non-bg pixels)",
        phase.filename,
        non_bg_pixels
    );

    ctrl.phase_idx += 1;
    ctrl.completed_phases
        .store(ctrl.phase_idx, std::sync::atomic::Ordering::SeqCst);
    ctrl.frames_in_phase = 0;
    ctrl.taking_screenshot = false;

    if ctrl.phase_idx >= PLAYGROUND_PHASES.len() {
        exit.write(bevy::app::AppExit::Success);
    }
}

#[test]
#[cfg(not(target_os = "macos"))]
fn test_playground_visual_screenshots_and_layout() {
    if std::env::var("DISPLAY").is_err() && std::env::var("WAYLAND_DISPLAY").is_err() {
        return;
    }

    let completed_phases = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "VUT Playground Visual Verification".into(),
                    resolution: WindowResolution::new(1600, 960).with_scale_factor_override(1.0),
                    mode: WindowMode::Windowed,
                    ..default()
                }),
                ..default()
            })
            .set(bevy::winit::WinitPlugin {
                run_on_any_thread: true,
            }),
    );
    app.add_plugins((VutPlugin, vut_audio::VutAudioPlugin));
    app.insert_resource(VisualTestController {
        completed_phases: std::sync::Arc::clone(&completed_phases),
        ..default()
    });
    app.add_systems(Startup, setup);
    app.add_systems(Update, (debug_signals, drive_visual_test));
    app.add_observer(on_visual_screenshot_captured);
    app.run();
    assert_eq!(
        completed_phases.load(std::sync::atomic::Ordering::SeqCst),
        PLAYGROUND_PHASES.len(),
        "All 8 visual screenshot phases must complete"
    );
}
