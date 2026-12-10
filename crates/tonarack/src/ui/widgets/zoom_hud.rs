//! Compact bottom-left Zoom & Fit HUD (`-`, `100%`, `+`, `[Fit]`) and keyboard zoom shortcuts.

use std::fmt::Write;

use bevy::prelude::*;
use vut::{Button, Interaction};

use crate::ui::{
    editor::{GraphEditorWorld, OverlayCamera},
    file_browser::{FileBrowserPanel, FileBrowserState, clamp_file_browser_screen_width},
    interaction::InteractionState,
    keybindings::TextInputOrModalGuard,
    library::frame_graph_to_viewport,
    theme::{Theme, WorkspaceThemeMode},
    widgets::keyboard::VirtualKeyboardRoot,
};

const ZOOM_HUD_Z_INDEX: i32 = 95;
const ZOOM_HUD_EDGE_PX: f32 = 14.0;
const ZOOM_HUD_KB_GAP_PX: f32 = 10.0;
const ZOOM_HUD_SIDEBAR_GAP_PX: f32 = 12.0;
const ZOOM_HUD_HEIGHT_PX: f32 = 30.0;
const ZOOM_HUD_PAD_X_PX: f32 = 4.0;
const ZOOM_HUD_GAP_PX: f32 = 2.0;
const ZOOM_HUD_RADIUS_PX: f32 = 7.0;
const ZOOM_BTN_HEIGHT_PX: f32 = 24.0;
const ZOOM_STEP_BTN_WIDTH_PX: f32 = 26.0;
const ZOOM_PCT_BTN_WIDTH_PX: f32 = 48.0;
const ZOOM_FIT_BTN_WIDTH_PX: f32 = 26.0;
const ZOOM_BTN_RADIUS_PX: f32 = 5.0;
const ZOOM_HUD_FONT_PX: f32 = 11.5;
const ZOOM_HUD_STEP_FONT_PX: f32 = 14.0;
/// Minimum clamped `UiScale` factor for zoom-invariant HUD sizing.
pub const MIN_HUD_UI_SCALE: f32 = 0.20;
/// Maximum clamped `UiScale` factor for zoom-invariant HUD sizing.
pub const MAX_HUD_UI_SCALE: f32 = 5.0;
const ZOOM_MIN: f32 = 0.20;
const ZOOM_MAX: f32 = 5.0;
const ZOOM_STEP_FACTOR: f32 = 1.25;
const ZOOM_RESET_LEVEL: f32 = 1.0;
const ZOOM_HUD_GUARD_PAD_PX: f32 = 6.0;
const SCALE_EPS: f32 = 1e-4;
const POS_EPS: f32 = 0.25;

/// Total logical width of the bottom-left Zoom HUD pill (`-`, `100%`, `+`, `Fit`).
const ZOOM_HUD_TOTAL_WIDTH_PX: f32 = (ZOOM_HUD_PAD_X_PX * 2.0)
    + (ZOOM_STEP_BTN_WIDTH_PX * 2.0)
    + ZOOM_PCT_BTN_WIDTH_PX
    + ZOOM_FIT_BTN_WIDTH_PX
    + (ZOOM_HUD_GAP_PX * 3.0);

/// Computes the screen-logical `left` coordinate (px) of [`ZoomHudRoot`].
#[must_use]
pub fn zoom_hud_left(fb_open_width_px: f32) -> f32 {
    if fb_open_width_px > 0.0 {
        (fb_open_width_px + ZOOM_HUD_SIDEBAR_GAP_PX).max(ZOOM_HUD_EDGE_PX)
    } else {
        ZOOM_HUD_EDGE_PX
    }
}

/// Computes the vertical keyboard clearance (logical px) needed for [`ZoomHudRoot`].
///
/// Keeps the pill anchored at the bottom-left edge whenever the centered keyboard deck sits
/// completely to the right of `hud_left_px + ZOOM_HUD_TOTAL_WIDTH_PX`, lifting it only when the
/// two rectangles would actually overlap horizontally.
#[must_use]
pub fn effective_keyboard_avoidance_height(
    hud_left_px: f32,
    kb_left_px: f32,
    kb_height_px: f32,
) -> f32 {
    if kb_height_px <= 10.0 {
        return 0.0;
    }
    let hud_right_with_gap = hud_left_px + ZOOM_HUD_TOTAL_WIDTH_PX + ZOOM_HUD_SIDEBAR_GAP_PX;
    if kb_left_px >= hud_right_with_gap {
        0.0
    } else {
        kb_height_px
    }
}

/// Resolves a keyboard root node's screen-logical `left` offset (px) from its [`Node::left`] style
/// and current [`UiScale`] factor.
#[must_use]
pub fn resolve_keyboard_left_px(kb_left: Val, win_width_px: f32, ui_scale: f32) -> f32 {
    match kb_left {
        Val::Px(v) => v * ui_scale,
        Val::Percent(p) => win_width_px * (p * 0.01),
        _ => 0.0,
    }
}

/// Computes logical `(left_px, bottom_px)` placement for [`ZoomHudRoot`].
#[must_use]
pub fn zoom_hud_origin(fb_open_width_px: f32, kb_height_px: f32) -> (f32, f32) {
    let target_left = zoom_hud_left(fb_open_width_px);
    let target_bottom = if kb_height_px > 10.0 {
        kb_height_px + ZOOM_HUD_KB_GAP_PX
    } else {
        ZOOM_HUD_EDGE_PX
    };
    (target_left, target_bottom)
}

/// Returns `true` when `cursor_pos` (top-left logical px) falls over [`ZoomHudRoot`].
#[must_use]
pub fn is_cursor_over_zoom_hud(
    cursor_pos: Vec2,
    window_size: Vec2,
    fb_open_width_px: f32,
    kb_height_px: f32,
) -> bool {
    let (left, bottom) = zoom_hud_origin(fb_open_width_px, kb_height_px);
    let min_x = (left - ZOOM_HUD_GUARD_PAD_PX).max(0.0);
    let max_x = left + ZOOM_HUD_TOTAL_WIDTH_PX + ZOOM_HUD_GUARD_PAD_PX;
    let max_y = (window_size.y - bottom + ZOOM_HUD_GUARD_PAD_PX).min(window_size.y);
    let min_y = (window_size.y - bottom - ZOOM_HUD_HEIGHT_PX - ZOOM_HUD_GUARD_PAD_PX).max(0.0);
    cursor_pos.x >= min_x && cursor_pos.x <= max_x && cursor_pos.y >= min_y && cursor_pos.y <= max_y
}

/// Root container for the bottom-left Zoom & Fit HUD pill.
#[derive(Component, Debug, Default)]
pub struct ZoomHudRoot;

/// Fixed-width zoom percentage readout text inside [`ZoomHudRoot`].
#[derive(Component, Debug, Default)]
pub struct ZoomHudPercentText;

/// Action executed when a button in [`ZoomHudRoot`] is pressed.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomHudAction {
    /// Step zoom out around viewport center.
    ZoomOut,
    /// Reset zoom cleanly to 100% (`1.0x`) around viewport center.
    ResetOneToOne,
    /// Step zoom in around viewport center.
    ZoomIn,
    /// Fit the full patch cleanly inside the viewport.
    FitPatch,
}

/// Baseline (`UiScale == 1.0`) layout metrics for zoom-invariant [`ZoomHudRoot`] nodes.
#[derive(Component, Debug, Clone)]
pub struct ZoomHudBaseNode(pub Node);

/// Baseline (`UiScale == 1.0`) font size for zoom-invariant [`ZoomHudRoot`] text.
#[derive(Component, Debug, Clone, Copy)]
pub struct ZoomHudBaseFont(pub f32);

struct ZoomBtnSpec<'a> {
    font: &'a Handle<Font>,
    label: &'a str,
    icon: Option<crate::ui::widgets::svg_icons::SvgIconKind>,
    width_px: f32,
    font_px: f32,
    action: ZoomHudAction,
    is_percent: bool,
    text_color: Color,
}

/// Spawns the compact, borderless bottom-left Zoom Controls HUD (`-`, `100%`, `+`, `Fit`).
pub fn spawn_zoom_hud(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    overlay_camera: Query<Entity, With<OverlayCamera>>,
) {
    let Some(overlay_cam) = overlay_camera.iter().next() else {
        return;
    };
    let main_font = asset_server.load(Theme::font_main());
    let mono_font = asset_server.load(Theme::font_mono());
    let palette = WorkspaceThemeMode::Dark.palette();

    let root_node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(ZOOM_HUD_EDGE_PX),
        bottom: Val::Px(ZOOM_HUD_EDGE_PX),
        height: Val::Px(ZOOM_HUD_HEIGHT_PX),
        padding: UiRect::horizontal(Val::Px(ZOOM_HUD_PAD_X_PX)),
        column_gap: Val::Px(ZOOM_HUD_GAP_PX),
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Center,
        border_radius: BorderRadius::all(Val::Px(ZOOM_HUD_RADIUS_PX)),
        ..default()
    };

    commands
        .spawn((
            Name::new("ZoomControlsHud"),
            ZoomHudRoot,
            root_node.clone(),
            ZoomHudBaseNode(root_node),
            BackgroundColor(palette.top_bar_bg),
            Interaction::default(),
            bevy::ui::FocusPolicy::Block,
            GlobalZIndex(ZOOM_HUD_Z_INDEX),
            UiTargetCamera(overlay_cam),
            bevy::camera::visibility::RenderLayers::layer(1),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
        ))
        .with_children(|parent| {
            let specs = [
                ZoomBtnSpec {
                    font: &main_font,
                    label: "",
                    icon: Some(crate::ui::widgets::svg_icons::SvgIconKind::CollapseMinus),
                    width_px: ZOOM_STEP_BTN_WIDTH_PX,
                    font_px: ZOOM_HUD_STEP_FONT_PX,
                    action: ZoomHudAction::ZoomOut,
                    is_percent: false,
                    text_color: palette.ink_primary,
                },
                ZoomBtnSpec {
                    font: &mono_font,
                    label: "100%",
                    icon: None,
                    width_px: ZOOM_PCT_BTN_WIDTH_PX,
                    font_px: ZOOM_HUD_FONT_PX,
                    action: ZoomHudAction::ResetOneToOne,
                    is_percent: true,
                    text_color: palette.ink_primary,
                },
                ZoomBtnSpec {
                    font: &main_font,
                    label: "",
                    icon: Some(crate::ui::widgets::svg_icons::SvgIconKind::ExpandPlus),
                    width_px: ZOOM_STEP_BTN_WIDTH_PX,
                    font_px: ZOOM_HUD_STEP_FONT_PX,
                    action: ZoomHudAction::ZoomIn,
                    is_percent: false,
                    text_color: palette.ink_primary,
                },
                ZoomBtnSpec {
                    font: &main_font,
                    label: "",
                    icon: Some(crate::ui::widgets::svg_icons::SvgIconKind::FitFrame),
                    width_px: ZOOM_FIT_BTN_WIDTH_PX,
                    font_px: ZOOM_HUD_STEP_FONT_PX,
                    action: ZoomHudAction::FitPatch,
                    is_percent: false,
                    text_color: palette.ink_primary,
                },
            ];
            for spec in specs {
                spawn_zoom_btn(parent, spec);
            }
        });
}

fn spawn_zoom_btn(parent: &mut ChildSpawnerCommands, spec: ZoomBtnSpec<'_>) {
    let btn_node = Node {
        width: Val::Px(spec.width_px),
        height: Val::Px(ZOOM_BTN_HEIGHT_PX),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        border_radius: BorderRadius::all(Val::Px(ZOOM_BTN_RADIUS_PX)),
        ..default()
    };
    parent
        .spawn((
            Button,
            spec.action,
            btn_node.clone(),
            ZoomHudBaseNode(btn_node),
            BackgroundColor(Color::NONE),
            bevy::camera::visibility::RenderLayers::layer(1),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
        ))
        .with_children(|btn| {
            if let Some(icon_kind) = spec.icon {
                let icon_size = 10.5;
                let icon_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
                    btn,
                    icon_kind,
                    icon_size,
                    spec.text_color,
                );
                let icon_node = Node {
                    width: Val::Px(icon_size),
                    height: Val::Px(icon_size),
                    flex_shrink: 0.0,
                    ..default()
                };
                btn.commands().entity(icon_ent).insert((
                    ZoomHudBaseNode(icon_node),
                    bevy::camera::visibility::RenderLayers::layer(1),
                ));
            } else {
                let mut text_ent = btn.spawn((
                    Text::new(spec.label),
                    TextFont {
                        font: bevy::text::FontSource::Handle(spec.font.clone()),
                        font_size: bevy::text::FontSize::Px(spec.font_px),
                        ..default()
                    },
                    ZoomHudBaseFont(spec.font_px),
                    TextColor(spec.text_color),
                    Pickable::IGNORE,
                    bevy::camera::visibility::RenderLayers::layer(1),
                ));
                if spec.is_percent {
                    text_ent.insert(ZoomHudPercentText);
                }
            }
        });
}

fn step_zoom_around_center(
    interaction: &mut InteractionState,
    window: Option<&Window>,
    next_zoom: f32,
) {
    let center = window.map_or(Vec2::new(640.0, 400.0), |w| {
        Vec2::new(w.width() * 0.5, w.height() * 0.5)
    });
    interaction.user_has_navigated = true;
    interaction.target_world_pan = None;
    interaction.zoom_focal_pos = Some(center);
    interaction.target_zoom_level = next_zoom.clamp(ZOOM_MIN, ZOOM_MAX);
}

type ZoomBtnInteractionQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, Interaction>,
        &'static ZoomHudAction,
        &'static mut BackgroundColor,
    ),
    With<Button>,
>;

#[derive(bevy::ecs::system::SystemParam)]
pub struct ZoomControlParams<'w, 's> {
    pub btn_q: ZoomBtnInteractionQuery<'w, 's>,
    pub keyboard: Res<'w, ButtonInput<KeyCode>>,
    pub guard: TextInputOrModalGuard<'w, 's>,
    pub interaction: Option<ResMut<'w, InteractionState>>,
    pub tonarack_state: Option<Res<'w, crate::core::state::TonaRackState>>,
    pub window_q: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    pub world_q: Query<'w, 's, &'static mut Node, With<GraphEditorWorld>>,
    pub theme_mode: Option<Res<'w, WorkspaceThemeMode>>,
}

impl std::fmt::Debug for ZoomControlParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZoomControlParams").finish_non_exhaustive()
    }
}

/// Handles clicks on the bottom-left Zoom HUD and keyboard zoom/fit/reset shortcuts (`+`/`-`/`0`/`1`).
pub fn handle_zoom_hud_and_shortcuts(mut params: ZoomControlParams) {
    let palette = WorkspaceThemeMode::resolve(params.theme_mode.as_deref()).palette();
    let mut triggered: Option<ZoomHudAction> = None;

    for (inter, action, mut bg) in &mut params.btn_q {
        let want_bg = match *inter {
            Interaction::Pressed => {
                if inter.is_changed() {
                    triggered = Some(*action);
                }
                palette.top_bar_btn_pressed
            }
            Interaction::Hovered => palette.top_bar_btn_hover,
            Interaction::None => Color::NONE,
        };
        if bg.0 != want_bg {
            bg.0 = want_bg;
        }
    }

    if triggered.is_none() && !params.guard.is_blocking_shortcuts() {
        let alt_held = params
            .keyboard
            .any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
        let shift_held = params
            .keyboard
            .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        if !alt_held {
            if params
                .keyboard
                .any_just_pressed([KeyCode::Equal, KeyCode::NumpadAdd])
            {
                triggered = Some(ZoomHudAction::ZoomIn);
            } else if params
                .keyboard
                .any_just_pressed([KeyCode::Minus, KeyCode::NumpadSubtract])
            {
                triggered = Some(ZoomHudAction::ZoomOut);
            } else if !shift_held
                && params
                    .keyboard
                    .any_just_pressed([KeyCode::Digit0, KeyCode::Numpad0])
            {
                triggered = Some(ZoomHudAction::FitPatch);
            } else if !shift_held
                && params
                    .keyboard
                    .any_just_pressed([KeyCode::Digit1, KeyCode::Numpad1])
            {
                triggered = Some(ZoomHudAction::ResetOneToOne);
            }
        }
    }

    let win = params.window_q.iter().next();
    let Some(action) = triggered else {
        return;
    };

    match action {
        ZoomHudAction::ZoomIn => {
            if let Some(ref mut interaction) = params.interaction {
                let next = interaction.target_zoom_level * ZOOM_STEP_FACTOR;
                step_zoom_around_center(interaction, win, next);
            }
        }
        ZoomHudAction::ZoomOut => {
            if let Some(ref mut interaction) = params.interaction {
                let next = interaction.target_zoom_level / ZOOM_STEP_FACTOR;
                step_zoom_around_center(interaction, win, next);
            }
        }
        ZoomHudAction::ResetOneToOne => {
            if let Some(ref mut interaction) = params.interaction {
                step_zoom_around_center(interaction, win, ZOOM_RESET_LEVEL);
            }
        }
        ZoomHudAction::FitPatch => {
            if let (Some(state), Some(window)) = (params.tonarack_state.as_deref(), win)
                && let Some(bounds) = crate::ui::library::calculate_graph_bounds(state)
            {
                frame_graph_to_viewport(
                    bounds,
                    window,
                    &mut params.interaction,
                    &mut params.world_q,
                );
            }
        }
    }
}

/// Portrait phone viewport width threshold applying compact `0.88x` Zoom HUD scale.
const ZOOM_HUD_MOBILE_MAX_W_PX: f32 = 640.0;
const ZOOM_HUD_MOBILE_FIT: f32 = 0.88;

#[derive(Default, Debug)]
pub struct ZoomHudScaleCache {
    last_inv: f32,
    last_eff: f32,
    last_left: f32,
    last_bottom: f32,
    last_pct: i32,
    last_dark: Option<bool>,
}

const fn scale_val_px(val: Val, scale: f32) -> Val {
    match val {
        Val::Px(v) => Val::Px(v * scale),
        other => other,
    }
}

type ZoomHudFileBrowserQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Node, &'static FileBrowserState),
    (With<FileBrowserPanel>, Without<ZoomHudBaseNode>),
>;

type ZoomHudNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static ZoomHudBaseNode,
        Has<ZoomHudRoot>,
    ),
>;

type ZoomHudFontQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut TextFont,
        &'static ZoomHudBaseFont,
        &'static mut TextColor,
    ),
>;

type ZoomHudKeyboardQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Visibility,
        &'static Node,
        Option<&'static ComputedNode>,
    ),
    (With<VirtualKeyboardRoot>, Without<ZoomHudBaseNode>),
>;

#[derive(bevy::ecs::system::SystemParam)]
pub struct ZoomHudSyncParams<'w, 's> {
    pub ui_scale: Option<Res<'w, UiScale>>,
    pub safe_insets: Option<Res<'w, crate::ui::android_ux::MobileSafeInsets>>,
    pub interaction: Option<Res<'w, InteractionState>>,
    pub theme_mode: Option<Res<'w, WorkspaceThemeMode>>,
    pub window_q: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    pub kb_q: ZoomHudKeyboardQuery<'w, 's>,
    pub fb_q: ZoomHudFileBrowserQuery<'w, 's>,
    pub node_q: ZoomHudNodeQuery<'w, 's>,
    pub root_bg_q: Query<'w, 's, &'static mut BackgroundColor, With<ZoomHudRoot>>,
    pub font_q: ZoomHudFontQuery<'w, 's>,
    pub icon_q: Query<
        'w,
        's,
        (
            &'static mut crate::ui::widgets::svg_icons::SvgIcon,
            Option<&'static mut ImageNode>,
        ),
        With<ZoomHudBaseNode>,
    >,
    pub pct_q: Query<'w, 's, &'static mut Text, With<ZoomHudPercentText>>,
    pub cache: Local<'s, ZoomHudScaleCache>,
}

impl std::fmt::Debug for ZoomHudSyncParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZoomHudSyncParams").finish_non_exhaustive()
    }
}

/// Keeps [`ZoomHudRoot`] zoom-invariant across `UiScale`, updates its `%` readout, and avoids
/// overlapping the open Virtual Keyboard or File Browser sidebar.
pub fn sync_zoom_hud_scale_and_readout(mut params: ZoomHudSyncParams) {
    let scale = params
        .ui_scale
        .as_ref()
        .map_or(1.0, |s| s.0.clamp(MIN_HUD_UI_SCALE, MAX_HUD_UI_SCALE));
    let inv = 1.0 / scale;
    let zoom = params.interaction.as_ref().map_or(1.0, |is| is.zoom_level);
    let pct = (zoom * 100.0).round() as i32;
    let mode = WorkspaceThemeMode::resolve(params.theme_mode.as_deref());
    let is_dark = mode.is_dark();

    let win = params.window_q.iter().next();
    let dpi = win.map_or(1.0, |w| w.scale_factor().max(0.1));
    let win_w = win.map_or(1280.0, Window::width);
    let insets = match params.safe_insets.as_deref() {
        Some(v) => *v,
        None => crate::ui::android_ux::MobileSafeInsets::default(),
    };
    let mobile_fit = if win_w > 0.0 && win_w < ZOOM_HUD_MOBILE_MAX_W_PX {
        ZOOM_HUD_MOBILE_FIT
    } else {
        1.0
    };
    let eff = inv * mobile_fit;

    let fb_open_w = params
        .fb_q
        .iter()
        .find(|(n, _)| n.display == Display::Flex)
        .map_or(0.0, |(_, st)| {
            clamp_file_browser_screen_width(st.desired_width_px, win_w)
        });
    let hud_left = zoom_hud_left(fb_open_w) + insets.left_dp;
    let kb_h = params
        .kb_q
        .iter()
        .next()
        .map_or(0.0, |(vis, kb_node, comp)| {
            if *vis == Visibility::Hidden {
                0.0
            } else {
                let raw_h = comp.map_or(0.0, |c| c.size().y / dpi);
                let kb_left = resolve_keyboard_left_px(kb_node.left, win_w, scale);
                effective_keyboard_avoidance_height(hud_left, kb_left, raw_h)
            }
        });
    let (raw_left, raw_bottom) = zoom_hud_origin(fb_open_w, kb_h);
    let target_left = raw_left + insets.left_dp;
    let target_bottom = raw_bottom + insets.bottom_dp;

    if pct != params.cache.last_pct {
        for mut txt in &mut params.pct_q {
            txt.0.clear();
            if let Err(err) = write!(&mut txt.0, "{pct}%") {
                debug!("Failed formatting zoom percent text: {err}");
            }
        }
        params.cache.last_pct = pct;
    }

    let geometry_dirty = (inv - params.cache.last_inv).abs() > SCALE_EPS
        || (eff - params.cache.last_eff).abs() > SCALE_EPS
        || (target_left - params.cache.last_left).abs() > POS_EPS
        || (target_bottom - params.cache.last_bottom).abs() > POS_EPS;
    let theme_dirty = params.cache.last_dark != Some(is_dark);

    if !geometry_dirty && !theme_dirty {
        return;
    }
    params.cache.last_inv = inv;
    params.cache.last_eff = eff;
    params.cache.last_left = target_left;
    params.cache.last_bottom = target_bottom;
    params.cache.last_dark = Some(is_dark);

    let palette = mode.palette();
    if theme_dirty {
        for mut bg in &mut params.root_bg_q {
            bg.0 = palette.top_bar_bg;
        }
    }
    if geometry_dirty {
        for (mut node, base, is_root) in &mut params.node_q {
            node.width = scale_val_px(base.0.width, eff);
            node.height = scale_val_px(base.0.height, eff);
            node.column_gap = scale_val_px(base.0.column_gap, eff);
            node.padding = UiRect {
                left: scale_val_px(base.0.padding.left, eff),
                right: scale_val_px(base.0.padding.right, eff),
                top: scale_val_px(base.0.padding.top, eff),
                bottom: scale_val_px(base.0.padding.bottom, eff),
            };
            node.border_radius = BorderRadius {
                top_left: bevy::ui::CornerRadius {
                    x: scale_val_px(base.0.border_radius.top_left.x, eff),
                    y: scale_val_px(base.0.border_radius.top_left.y, eff),
                },
                top_right: bevy::ui::CornerRadius {
                    x: scale_val_px(base.0.border_radius.top_right.x, eff),
                    y: scale_val_px(base.0.border_radius.top_right.y, eff),
                },
                bottom_left: bevy::ui::CornerRadius {
                    x: scale_val_px(base.0.border_radius.bottom_left.x, eff),
                    y: scale_val_px(base.0.border_radius.bottom_left.y, eff),
                },
                bottom_right: bevy::ui::CornerRadius {
                    x: scale_val_px(base.0.border_radius.bottom_right.x, eff),
                    y: scale_val_px(base.0.border_radius.bottom_right.y, eff),
                },
            };
            if is_root {
                node.left = Val::Px(target_left * inv);
                node.bottom = Val::Px(target_bottom * inv);
            }
        }
    }
    for (mut font, base, mut col) in &mut params.font_q {
        if geometry_dirty {
            font.font_size = bevy::text::FontSize::Px(base.0 * eff);
        }
        if theme_dirty {
            col.0 = palette.ink_primary;
        }
    }
    if theme_dirty {
        for (mut icon, img_opt) in &mut params.icon_q {
            icon.color = palette.ink_primary;
            if let Some(mut img) = img_opt {
                img.color = palette.ink_primary;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zoom_shortcuts_step_zoom_in_out_and_reset() {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<InteractionState>()
            .add_systems(Update, handle_zoom_hud_and_shortcuts);

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Equal);
        app.update();
        let after_in = app.world().resource::<InteractionState>().target_zoom_level;
        assert!(
            (after_in - 1.25).abs() < 1e-4,
            "Expected 1.25x, got {after_in}"
        );

        {
            let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            kb.reset_all();
            kb.press(KeyCode::Minus);
        }
        app.update();
        let after_out = app.world().resource::<InteractionState>().target_zoom_level;
        assert!(
            (after_out - 1.0).abs() < 1e-4,
            "Expected 1.0x after zoom out, got {after_out}"
        );

        // Zoom in again, then confirm KeyF does NOT hijack musical QWERTY input and Digit1 resets to 1.0x.
        {
            let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            kb.reset_all();
            kb.press(KeyCode::Equal);
        }
        app.update();
        let zoomed = app.world().resource::<InteractionState>().target_zoom_level;
        assert!((zoomed - 1.25).abs() < 1e-4);

        {
            let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            kb.reset_all();
            kb.press(KeyCode::KeyF);
        }
        app.update();
        assert!(
            (app.world().resource::<InteractionState>().target_zoom_level - zoomed).abs() < 1e-4,
            "KeyF belongs to musical QWERTY note F and must not alter zoom"
        );

        {
            let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            kb.reset_all();
            kb.press(KeyCode::Digit1);
        }
        app.update();
        let reset = app.world().resource::<InteractionState>().target_zoom_level;
        assert!(
            (reset - 1.0).abs() < 1e-4,
            "Expected Digit1 to reset zoom to 1.0x, got {reset}"
        );
    }

    #[test]
    fn test_zoom_hud_guard_tracks_open_sidebar_and_keyboard() {
        let ws = Vec2::new(1440.0, 900.0);
        assert!(is_cursor_over_zoom_hud(
            Vec2::new(60.0, 875.0),
            ws,
            0.0,
            0.0
        ));
        assert!(!is_cursor_over_zoom_hud(
            Vec2::new(360.0, 875.0),
            ws,
            0.0,
            0.0
        ));
        assert!(is_cursor_over_zoom_hud(
            Vec2::new(360.0, 675.0),
            ws,
            300.0,
            200.0
        ));
    }

    #[test]
    fn test_zoom_hud_stays_bottom_left_when_keyboard_does_not_overlap_horizontally() {
        let hud_left = zoom_hud_left(0.0);
        // Wide desktop: centered keyboard starts well past the right edge of the Zoom HUD pill.
        let non_overlapping_h = effective_keyboard_avoidance_height(hud_left, 420.0, 260.0);
        assert!(
            non_overlapping_h.abs() < 1e-4,
            "Expected 0.0 avoidance when keyboard is clear of Zoom HUD, got {non_overlapping_h}"
        );
        let (_, bottom_clear) = zoom_hud_origin(0.0, non_overlapping_h);
        assert!(
            (bottom_clear - ZOOM_HUD_EDGE_PX).abs() < 1e-4,
            "Expected Zoom HUD pinned to bottom edge {ZOOM_HUD_EDGE_PX}, got {bottom_clear}"
        );

        // Narrow viewport or full-width keyboard: keyboard reaches into the Zoom HUD span.
        let overlapping_h = effective_keyboard_avoidance_height(hud_left, 40.0, 260.0);
        assert!((overlapping_h - 260.0).abs() < 1e-4);

        // Open sidebar shifts Zoom HUD right into the keyboard's horizontal span -> lifts cleanly.
        let shifted_left = zoom_hud_left(300.0);
        let shifted_h = effective_keyboard_avoidance_height(shifted_left, 420.0, 260.0);
        assert!((shifted_h - 260.0).abs() < 1e-4);
    }
}
