//! Performance diagnostics overlay rendered on `OverlayCamera` (`RenderLayers::layer(1)`).
//!
//! Renders real-time FPS, entity count, DSP load, and cable count in a fixed-width
//! monospace zoom-invariant HUD panel. Press **Shift+F3** to show/hide.

use bevy::{
    camera::visibility::RenderLayers,
    diagnostic::{DiagnosticsStore, EntityCountDiagnosticsPlugin, FrameTimeDiagnosticsPlugin},
    prelude::*,
};

use crate::{
    audio::backend::AudioBackend,
    ui::{
        editor::OverlayCamera,
        file_browser::{FileBrowserPanel, FileBrowserState, clamp_file_browser_screen_width},
        theme::Theme,
    },
};

/// Marker for the diagnostics overlay root entity.
#[derive(Component, Debug)]
pub struct DiagnosticsOverlay;

/// Marker for diagnostics monospace line font scaling under `UiScale`.
#[derive(Component, Debug)]
struct DiagnosticsLineText;

#[derive(Component, Debug)]
struct FpsText;

#[derive(Component, Debug)]
struct EntityCountText;

#[derive(Component, Debug)]
struct DspLoadText;

#[derive(Component, Debug)]
struct CableCountText;

/// Resource tracking whether the overlay is visible.
#[derive(Resource, Debug, Default)]
pub struct DiagnosticsOverlayState {
    /// Whether the overlay is currently visible.
    pub visible: bool,
}

const DIAG_FONT_SIZE: f32 = 11.5;
const DIAG_EDGE_OFFSET: f32 = 12.0;
/// Vertical offset placing `DiagnosticsOverlay` cleanly above bottom-left `ZoomHUD`.
const DIAG_BOTTOM_OFFSET_PX: f32 = 54.0;
const DIAG_PAD_X: f32 = 10.0;
const DIAG_PAD_Y: f32 = 7.0;
const DIAG_ROW_GAP: f32 = 2.0;
const DIAG_RADIUS: f32 = 7.0;
/// Fixed width so numeric readout updates never cause container jitter.
const DIAG_FIXED_WIDTH: f32 = 216.0;
const DIAG_BG: Color = Color::srgba(0.08, 0.085, 0.098, 0.88);
/// Global Z-index placing the diagnostics HUD above modals (`300..=320`).
pub const DIAG_OVERLAY_Z_INDEX: i32 = 400;
const DIAG_UPDATE_INTERVAL: f64 = 0.25;
const MIN_DIAG_UI_SCALE: f32 = 0.20;
const MAX_DIAG_UI_SCALE: f32 = 5.0;
const SCALE_SYNC_EPS: f32 = 1e-4;

/// Plugin registering diagnostics metrics and the toggleable overlay HUD.
#[derive(Debug)]
pub struct DiagnosticsOverlayPlugin;

impl Plugin for DiagnosticsOverlayPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(FrameTimeDiagnosticsPlugin::default())
            .add_plugins(EntityCountDiagnosticsPlugin::default())
            .init_resource::<DiagnosticsOverlayState>()
            .add_systems(Startup, spawn_diagnostics_overlay)
            .add_systems(
                Update,
                (
                    bind_diagnostics_overlay_camera,
                    toggle_diagnostics_overlay,
                    sync_diagnostics_hud_scale.after(toggle_diagnostics_overlay),
                    update_diagnostics_text,
                ),
            );
    }
}

/// Spawns the diagnostics overlay UI hierarchy (hidden by default).
fn spawn_diagnostics_overlay(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    overlay_cam_q: Query<Entity, With<OverlayCamera>>,
) {
    let font = asset_server.load(Theme::font_mono());

    let mut root = commands.spawn((
        Name::new("DiagnosticsOverlay"),
        DiagnosticsOverlay,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(DIAG_EDGE_OFFSET),
            bottom: Val::Px(DIAG_BOTTOM_OFFSET_PX),
            width: Val::Px(DIAG_FIXED_WIDTH),
            flex_direction: FlexDirection::Column,
            padding: UiRect::axes(Val::Px(DIAG_PAD_X), Val::Px(DIAG_PAD_Y)),
            row_gap: Val::Px(DIAG_ROW_GAP),
            border_radius: BorderRadius::all(Val::Px(DIAG_RADIUS)),
            ..default()
        },
        BackgroundColor(DIAG_BG),
        RenderLayers::layer(1),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        GlobalZIndex(DIAG_OVERLAY_Z_INDEX),
        Visibility::Hidden,
    ));
    if let Some(cam) = overlay_cam_q.iter().next() {
        root.insert(UiTargetCamera(cam));
    } else {
        debug!("DiagnosticsOverlay spawned before OverlayCamera; deferring UiTargetCamera bind");
    }

    root.with_children(|parent| {
        spawn_diag_line(parent, &font, FpsText);
        spawn_diag_line(parent, &font, EntityCountText);
        spawn_diag_line(parent, &font, DspLoadText);
        spawn_diag_line(parent, &font, CableCountText);
    });
}

/// Attaches `UiTargetCamera(OverlayCamera)` once if `OverlayCamera` spawned after this plugin.
fn bind_diagnostics_overlay_camera(
    mut commands: Commands,
    unbound_q: Query<Entity, (With<DiagnosticsOverlay>, Without<UiTargetCamera>)>,
    overlay_cam_q: Query<Entity, With<OverlayCamera>>,
) {
    if unbound_q.is_empty() {
        return;
    }
    if let Some(cam) = overlay_cam_q.iter().next() {
        for entity in &unbound_q {
            commands.entity(entity).insert(UiTargetCamera(cam));
        }
    }
}

fn spawn_diag_line(parent: &mut ChildSpawnerCommands, font: &Handle<Font>, marker: impl Component) {
    parent.spawn((
        Text::new("---"),
        TextLayout::no_wrap(),
        TextFont {
            font: bevy::text::FontSource::Handle(font.clone()),
            font_size: bevy::text::FontSize::Px(DIAG_FONT_SIZE),
            ..Default::default()
        },
        TextColor(Theme::TE_GREEN),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
        DiagnosticsLineText,
        marker,
    ));
}

fn toggle_diagnostics_overlay(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<DiagnosticsOverlayState>,
    mut query: Query<&mut Visibility, With<DiagnosticsOverlay>>,
) {
    let shift_held = keyboard.pressed(KeyCode::ShiftLeft) || keyboard.pressed(KeyCode::ShiftRight);
    if shift_held && keyboard.just_pressed(KeyCode::F3) {
        state.visible = !state.visible;
    }
    if state.is_changed() {
        let target = if state.visible {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        for mut vis in &mut query {
            if *vis != target {
                *vis = target;
            }
        }
    }
}

#[derive(Debug, Default)]
struct DiagLayoutCache {
    last_scale: f32,
    last_left_offset: f32,
}

type DiagFileBrowserQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Node, &'static FileBrowserState),
    (With<FileBrowserPanel>, Without<DiagnosticsOverlay>),
>;

/// Keeps the diagnostics panel fixed-size in screen space regardless of graph zoom `UiScale` and
/// shifts it clear of the open `FileBrowserPanel` sidebar so nothing overlaps.
fn sync_diagnostics_hud_scale(
    state: Res<DiagnosticsOverlayState>,
    ui_scale: Option<Res<UiScale>>,
    window_q: Query<&Window, With<bevy::window::PrimaryWindow>>,
    fb_q: DiagFileBrowserQuery,
    mut root_q: Query<&mut Node, With<DiagnosticsOverlay>>,
    mut line_q: Query<&mut TextFont, With<DiagnosticsLineText>>,
    mut cache: Local<DiagLayoutCache>,
) {
    if !state.visible {
        return;
    }
    let clamped = ui_scale.map_or(1.0, |s| s.0.clamp(MIN_DIAG_UI_SCALE, MAX_DIAG_UI_SCALE));
    let win_w = window_q.iter().next().map_or(1280.0, Window::width);
    let fb_open_w = fb_q
        .iter()
        .find(|(n, _)| n.display == Display::Flex)
        .map_or(0.0, |(_, st)| {
            clamp_file_browser_screen_width(st.desired_width_px, win_w)
        });
    let left_offset = fb_open_w + DIAG_EDGE_OFFSET;
    if (clamped - cache.last_scale).abs() <= SCALE_SYNC_EPS
        && (left_offset - cache.last_left_offset).abs() <= SCALE_SYNC_EPS
    {
        return;
    }
    cache.last_scale = clamped;
    cache.last_left_offset = left_offset;
    let inv = 1.0 / clamped;

    for mut node in &mut root_q {
        node.left = Val::Px(left_offset * inv);
        node.bottom = Val::Px(DIAG_BOTTOM_OFFSET_PX * inv);
        node.width = Val::Px(DIAG_FIXED_WIDTH * inv);
        node.padding = UiRect::axes(Val::Px(DIAG_PAD_X * inv), Val::Px(DIAG_PAD_Y * inv));
        node.row_gap = Val::Px(DIAG_ROW_GAP * inv);
        node.border_radius = BorderRadius::all(Val::Px(DIAG_RADIUS * inv));
    }
    let target_font = bevy::text::FontSize::Px(DIAG_FONT_SIZE * inv);
    for mut font in &mut line_q {
        if font.font_size != target_font {
            font.font_size = target_font;
        }
    }
}

type FpsTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        With<FpsText>,
        Without<EntityCountText>,
        Without<DspLoadText>,
        Without<CableCountText>,
    ),
>;
type EntityTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        With<EntityCountText>,
        Without<FpsText>,
        Without<DspLoadText>,
        Without<CableCountText>,
    ),
>;
type DspTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        With<DspLoadText>,
        Without<FpsText>,
        Without<EntityCountText>,
        Without<CableCountText>,
    ),
>;
type CableTextQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Text,
    (
        With<CableCountText>,
        Without<FpsText>,
        Without<EntityCountText>,
        Without<DspLoadText>,
    ),
>;

#[derive(bevy::ecs::system::SystemParam)]
struct DiagnosticsParams<'w, 's> {
    state: Res<'w, DiagnosticsOverlayState>,
    diagnostics: Res<'w, DiagnosticsStore>,
    backend: Option<Res<'w, AudioBackend>>,
    cable_query: Query<'w, 's, (), With<crate::ui::widgets::cables_3d::Cable3d>>,
    fps_text: FpsTextQuery<'w, 's>,
    entity_text: EntityTextQuery<'w, 's>,
    dsp_text: DspTextQuery<'w, 's>,
    cable_text: CableTextQuery<'w, 's>,
    time: Res<'w, Time>,
}

fn set_text_if_changed(text: &mut Mut<'_, Text>, next: String) {
    if text.0 != next {
        text.0 = next;
    }
}

fn update_diagnostics_text(mut params: DiagnosticsParams, mut last_update: Local<f64>) {
    if !params.state.visible {
        return;
    }

    let now = params.time.elapsed_secs_f64();
    if now - *last_update < DIAG_UPDATE_INTERVAL {
        return;
    }
    *last_update = now;

    if let Some(mut text) = params.fps_text.iter_mut().next() {
        let fps = params
            .diagnostics
            .get(&FrameTimeDiagnosticsPlugin::FPS)
            .and_then(bevy::diagnostic::Diagnostic::smoothed)
            .unwrap_or(0.0);
        set_text_if_changed(&mut text, format!("FPS      {fps:6.1}"));
    }

    if let Some(mut text) = params.entity_text.iter_mut().next() {
        let count = params
            .diagnostics
            .get(&EntityCountDiagnosticsPlugin::ENTITY_COUNT)
            .and_then(bevy::diagnostic::Diagnostic::value)
            .unwrap_or(0.0);
        set_text_if_changed(&mut text, format!("Entities {:6}", count as u32));
    }

    if let Some(mut text) = params.dsp_text.iter_mut().next() {
        let next = if let Some(ref backend) = params.backend {
            let micros = backend
                .diagnostics
                .last_dsp_micros
                .load(std::sync::atomic::Ordering::Relaxed);
            let overloads = backend
                .diagnostics
                .high_load_count
                .load(std::sync::atomic::Ordering::Relaxed);
            format!("DSP {micros:5}us  XRun {overloads}")
        } else {
            "DSP         N/A".to_string()
        };
        set_text_if_changed(&mut text, next);
    }

    if let Some(mut text) = params.cable_text.iter_mut().next() {
        let count = params.cable_query.iter().count();
        set_text_if_changed(&mut text, format!("Cables   {count:6}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_overlay_state_default_is_hidden() {
        let state = DiagnosticsOverlayState::default();
        assert!(!state.visible);
    }

    #[test]
    fn diagnostics_overlay_state_toggles() {
        let mut state = DiagnosticsOverlayState::default();
        state.visible = !state.visible;
        assert!(state.visible);
        state.visible = !state.visible;
        assert!(!state.visible);
    }

    #[test]
    fn diagnostics_overlay_targets_overlay_camera_layer_1_at_z400() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .add_systems(Startup, spawn_diagnostics_overlay);

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
        app.update();

        let (z_index, layers, target_cam) = app
            .world_mut()
            .query_filtered::<(
                &GlobalZIndex,
                &bevy::camera::visibility::RenderLayers,
                &UiTargetCamera,
            ), With<DiagnosticsOverlay>>()
            .single(app.world())
            .expect(
                "DiagnosticsOverlay should have GlobalZIndex, RenderLayers, and UiTargetCamera",
            );

        assert_eq!(z_index.0, DIAG_OVERLAY_Z_INDEX);
        assert_eq!(DIAG_OVERLAY_Z_INDEX, 400);
        assert_eq!(*layers, bevy::camera::visibility::RenderLayers::layer(1));
        assert_eq!(target_cam.0, overlay_cam);
    }
}
