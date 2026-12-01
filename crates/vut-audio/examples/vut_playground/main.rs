mod tabs;
#[cfg(all(test, feature = "test-harness"))]
mod tests;

use bevy::{
    prelude::*,
    window::{WindowMode, WindowResolution},
};
use tabs::{
    build_controls_tab, build_inspector_actions_tab, build_inspector_browsers_tab,
    build_inspector_export_tab, build_mixing_tab, build_modulation_tab, build_sequencers_tab,
};
use tracing::info;
use vut::{
    DockArea, HasModifier, Label, Modal, PortalAnchor, ScrollView, Signal, SplitDivider, SplitPane,
    SubWindow, SyncCameraViewport, Toast, VutEnvironment, VutPlugin, Widget, pct, theme,
    widgets::tabs::Tabs,
};
use vut_audio::widgets::{
    advanced_meter::MeterData, correlation_meter::CorrelationData, spectrum_analyzer::SpectrumData,
};

fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "VUT Workstation Playground".into(),
                resolution: WindowResolution::new(1600, 960).with_scale_factor_override(1.0),
                mode: WindowMode::Windowed,
                ..default()
            }),
            ..default()
        }))
        .add_plugins((VutPlugin, vut_audio::VutAudioPlugin))
        .add_systems(Startup, setup)
        .add_systems(Update, debug_signals)
        .run();
}

#[derive(Resource, Debug, Clone, Copy)]
pub struct PlaygroundSignals {
    pub left_tab: Entity,
    pub right_tab: Entity,
    pub seq_tab: Entity,
    pub vol: Entity,
    pub cutoff: Entity,
    pub res: Entity,
    pub osc: Entity,
    pub sync: Entity,
    pub play: Entity,
    pub stop: Entity,
    pub progress: Entity,
    pub meter: Entity,
    pub corr: Entity,
    pub spectrum: Entity,
    pub send_a: Entity,
    pub send_b: Entity,
}

#[must_use]
pub(crate) const fn default_meter_data() -> MeterData {
    MeterData {
        l_peak: 0.84,
        r_peak: 0.79,
        l_true_peak: 0.88,
        r_true_peak: 0.82,
        l_rms: 0.56,
        r_rms: 0.52,
        lufs_momentary: -11.4,
        lufs_short_term: -12.8,
        lufs_integrated: -13.5,
    }
}

#[must_use]
pub(crate) fn default_spectrum_data() -> SpectrumData {
    let mut bands = [0.0_f32; 32];
    for (idx, band) in bands.iter_mut().enumerate() {
        let norm = idx as f32 / 31.0;
        *band = (88.0 - norm * 52.0 + ((idx as f32 * 0.9).sin() * 14.0)).clamp(12.0, 96.0);
    }
    SpectrumData { bands }
}

fn setup_cameras(commands: &mut Commands) -> (Entity, Entity) {
    let camera1_id = commands
        .spawn((
            Camera2d,
            Camera {
                order: 0,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.05, 0.05, 0.06)),
                ..default()
            },
            bevy::ui::IsDefaultUiCamera,
        ))
        .id();

    let camera2_id = commands
        .spawn((
            Camera2d,
            Camera {
                order: 1,
                is_active: false,
                clear_color: ClearColorConfig::None,
                ..default()
            },
        ))
        .id();
    (camera1_id, camera2_id)
}

pub fn setup_signals(commands: &mut Commands) -> PlaygroundSignals {
    let left_tab = commands
        .spawn((Signal::new(0_usize), Name::new("LeftWorkstationTab")))
        .id();
    let right_tab = commands
        .spawn((Signal::new(0_usize), Name::new("RightInspectorTab")))
        .id();
    let seq_tab = commands
        .spawn((Signal::new(0_usize), Name::new("SequencerSubTab")))
        .id();
    let vol = commands
        .spawn((Signal::new(100.0_f32), Name::new("Volume")))
        .id();
    let cutoff = commands
        .spawn((Signal::new(0.5_f32), Name::new("Cutoff")))
        .id();
    let res = commands
        .spawn((Signal::new(0.3_f32), Name::new("Resonance")))
        .id();
    let osc = commands
        .spawn((Signal::new(0_usize), Name::new("Oscillator")))
        .id();
    let sync = commands
        .spawn((Signal::new(false), Name::new("Hard Sync")))
        .id();
    let play = commands.spawn((Signal::new(true), Name::new("Play"))).id();
    let stop = commands.spawn((Signal::new(false), Name::new("Stop"))).id();
    let progress = commands
        .spawn((Signal::new(0.65_f32), Name::new("Export Progress")))
        .id();
    let meter = commands
        .spawn((Signal::new(default_meter_data()), Name::new("Master Meter")))
        .id();
    let corr = commands
        .spawn((
            Signal::new(CorrelationData { value: 0.68 }),
            Name::new("Correlation"),
        ))
        .id();
    let spectrum = commands
        .spawn((Signal::new(default_spectrum_data()), Name::new("Spectrum")))
        .id();
    let send_a = commands
        .spawn((Signal::new(0.4_f32), Name::new("Send A")))
        .id();
    let send_b = commands
        .spawn((Signal::new(0.25_f32), Name::new("Send B")))
        .id();

    let sigs = PlaygroundSignals {
        left_tab,
        right_tab,
        seq_tab,
        vol,
        cutoff,
        res,
        osc,
        sync,
        play,
        stop,
        progress,
        meter,
        corr,
        spectrum,
        send_a,
        send_b,
    };
    commands.insert_resource(sigs);
    sigs
}

pub fn setup(mut commands: Commands) {
    let (camera1_id, camera2_id) = setup_cameras(&mut commands);
    let sigs = setup_signals(&mut commands);

    let overlay_root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                ..default()
            },
            BackgroundColor(theme::ThemeTokens::default().surface),
            Transform::default(),
            GlobalTransform::default(),
        ))
        .id();

    let env = VutEnvironment::new();

    commands.entity(overlay_root).with_children(|root| {
        let left_entity = SplitPane::new(camera1_id)
            .width(pct(62.0))
            .height(pct(100.0))
            .spawn(root, &env);

        root.commands().entity(left_entity).with_children(|lp| {
            let dock_entity = DockArea::new().spawn(lp, &env);
            lp.commands().entity(dock_entity).with_children(|dock| {
                let win_entity =
                    SubWindow::new("VUT WORKSTATION PLAYGROUND", overlay_root).spawn(dock, &env);
                dock.commands().entity(win_entity).with_children(|win| {
                    let scroll_entity = ScrollView::new().spawn(win, &env);
                    win.commands()
                        .entity(scroll_entity)
                        .with_children(|scroll| {
                            Tabs::new(&[
                                "1. Controls & Core",
                                "2. Timeline & Sequencers",
                                "3. Modulation & Pitch",
                                "4. Mixer & Metering",
                            ])
                            .bind(sigs.left_tab)
                            .children((
                                build_controls_tab(&sigs),
                                build_sequencers_tab(&sigs),
                                build_modulation_tab(),
                                build_mixing_tab(&sigs),
                            ))
                            .spawn(scroll, &env);
                        });
                });
            });
        });

        SplitDivider::new().spawn(root, &env);

        let right_entity = SplitPane::new(camera2_id)
            .width(pct(38.0))
            .height(pct(100.0))
            .spawn(root, &env);
        root.commands()
            .entity(right_entity)
            .insert(SyncCameraViewport {
                target_cameras: vec![camera2_id],
            });

        root.commands().entity(right_entity).with_children(|rp| {
            let dock_entity = DockArea::new().spawn(rp, &env);
            rp.commands().entity(dock_entity).with_children(|dock| {
                let win_entity =
                    SubWindow::new("INSPECTOR & BROWSERS", overlay_root).spawn(dock, &env);
                dock.commands().entity(win_entity).with_children(|win| {
                    let scroll_entity = ScrollView::new().spawn(win, &env);
                    win.commands()
                        .entity(scroll_entity)
                        .with_children(|scroll| {
                            Tabs::new(&[
                                "1. Browsers & Grid",
                                "2. Actions & Themes",
                                "3. Export & Video",
                            ])
                            .bind(sigs.right_tab)
                            .children((
                                build_inspector_browsers_tab(),
                                build_inspector_actions_tab(),
                                build_inspector_export_tab(&sigs),
                            ))
                            .spawn(scroll, &env);

                            Modal::new()
                                .show(false)
                                .children((Label::new("Modal Dialog Content"),))
                                .spawn(scroll, &env);
                            Toast::new("VUT Playground Ready")
                                .duration(5.0)
                                .spawn(scroll, &env);
                            vut::Portal::new(PortalAnchor::Fixed {
                                position: Vec2::new(1360.0, 4.0),
                            })
                            .children((Label::new("Floating Portal Badge"),))
                            .spawn(scroll, &env);
                        });
                });
            });
        });
    });
}

pub(crate) fn debug_signals(
    sig_f32: Query<(&Name, &Signal<f32>), Changed<Signal<f32>>>,
    sig_usize: Query<(&Name, &Signal<usize>), Changed<Signal<usize>>>,
    sig_bool: Query<(&Name, &Signal<bool>), Changed<Signal<bool>>>,
) {
    for (name, sig) in &sig_f32 {
        info!("{}: {}", name.as_str(), sig.value);
    }
    for (name, sig) in &sig_usize {
        info!("{}: {}", name.as_str(), sig.value);
    }
    for (name, sig) in &sig_bool {
        info!("{}: {}", name.as_str(), sig.value);
    }
}
