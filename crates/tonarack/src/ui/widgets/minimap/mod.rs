mod dots;
mod wires;

use std::collections::HashMap;

use bevy::{prelude::*, ui::UiGlobalTransform};
use dots::{DotIconQuery, DotQuery, DotSyncStyle, sync_minimap_dots};
pub use dots::{MinimapDot, MinimapDotIcon, MinimapNodeEntry};
use vut::Interaction;
pub use wires::MinimapWireSegment;
use wires::{MinimapWireScratch, WireSegmentQuery, WireSyncStyle, sync_minimap_wires};

use crate::ui::{
    editor::GraphEditorWorld,
    interaction::InteractionState,
    theme::Theme,
    widgets::{Selected, keyboard::VirtualKeyboardRoot, node::NodeViewport},
};

const DEFAULT_MINIMAP_WIDTH: f32 = 204.0;
const DEFAULT_MINIMAP_HEIGHT: f32 = 128.0;
const COMPACT_MINIMAP_WIDTH: f32 = 132.0;
const COMPACT_MINIMAP_HEIGHT: f32 = 82.0;
const COMPACT_MINIMAP_BREAKPOINT_W_PX: f32 = 680.0;
const COMPACT_MINIMAP_BREAKPOINT_H_PX: f32 = 540.0;
const HUD_MINIMAP_RIGHT_PX: f32 = 14.0;
const HUD_MINIMAP_BOTTOM_PX: f32 = 14.0;
const COMPACT_MINIMAP_EDGE_PX: f32 = 10.0;
const MINIMAP_BORDER_PX: f32 = 0.8;
const MINIMAP_RADIUS_PX: f32 = 8.0;
const MINIMAP_HIDE_TINY_SPAN_PX: f32 = 240.0;
const MINIMAP_HIDE_LANDSCAPE_KB_HEIGHT_PX: f32 = 820.0;
const MINIMAP_Z_INDEX: i32 = 95;
const MINIMAP_DOT_Z_INDEX: i32 = 96;
const MIN_HUD_UI_SCALE: f32 = 0.20;
const MAX_HUD_UI_SCALE: f32 = 5.0;
const MIN_SCALE_FLOOR: f32 = 0.01;
const SCALE_SYNC_EPS: f32 = 1e-4;
const MINIMAP_PADDING_PX: f32 = 110.0;
const HEADLESS_FALLBACK_PAD_PX: f32 = 500.0;
const EMPTY_GRAPH_SPAN_PX: f32 = 1000.0;
const MINIMAP_MARGIN_PX: f32 = 4.0;
const FALLBACK_NODE_WIDTH_PX: f32 = 240.0;
const FALLBACK_NODE_HEIGHT_PX: f32 = 160.0;
const MIN_VALID_NODE_SIZE_PX: f32 = 20.0;
const CONTENT_PAD_X_RATIO: f32 = 0.08;
const CONTENT_PAD_Y_RATIO: f32 = 0.10;
const MIN_INNER_SIZE_PX: f32 = 10.0;
const VP_RECT_EDGE_INSET_PX: f32 = 2.0;
const VP_RECT_MIN_SPAN_PX: f32 = 12.0;
const VP_RECT_RADIUS_PX: f32 = 4.0;
const CONTENT_CONTAIN_TOLERANCE_PX: f32 = 2.0;
pub(super) const DIRTY_EPS: f32 = 0.05;

// Semi-translucent architectural drafting radar palette (zero brown, crisp graphite/silver selection).
const MINIMAP_SURFACE_BG: Color = crate::ui::theme::ThemePalette::LIGHT.minimap_bg;
const MINIMAP_BORDER_COLOR: Color = Theme::CHASSIS_BORDER;
const VIEWPORT_RECT_BORDER: Color = crate::ui::theme::ThemePalette::LIGHT.minimap_vp_border;
const VIEWPORT_RECT_BG: Color = crate::ui::theme::ThemePalette::LIGHT.minimap_vp_bg;

/// The Minimap widget component.
#[derive(Component, Debug, Default)]
pub struct Minimap;

/// Marker for the HUD-managed minimap instance whose size and margins stay invariant under `UiScale`.
#[derive(Component, Debug, Default)]
pub struct MinimapHudManaged;

/// The viewport rectangle indicator on the minimap.
#[derive(Component, Debug, Default)]
pub struct MinimapViewportRect;

/// Reusable scratch allocations and last-frame state for zero-idle-allocation minimap rendering.
#[derive(Debug, Default)]
pub struct MinimapScratch {
    node_rects: Vec<MinimapNodeEntry>,
    existing_dots: HashMap<Entity, Entity>,
    wire_scratch: MinimapWireScratch,
    initialized: bool,
    last_kb_visible: bool,
    last_dark: bool,
    last_scale: f32,
    last_world_zoom: f32,
    last_win_size: Vec2,
    last_bottom_px: f32,
    last_world_offset: Vec2,
    last_node_count: usize,
    last_dot_count: usize,
    last_wire_count: usize,
}

/// Spawns the architectural drafting radar minimap UI in the bottom-right corner on `OverlayCamera`.
pub fn spawn_minimap(
    mut commands: Commands,
    overlay_camera: Query<Entity, With<crate::ui::editor::OverlayCamera>>,
) {
    let Some(overlay_cam) = overlay_camera.iter().next() else {
        warn!("Minimap spawned before OverlayCamera!");
        return;
    };

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(HUD_MINIMAP_RIGHT_PX),
                bottom: Val::Px(HUD_MINIMAP_BOTTOM_PX),
                width: Val::Px(DEFAULT_MINIMAP_WIDTH),
                height: Val::Px(DEFAULT_MINIMAP_HEIGHT),
                border: UiRect::all(Val::Px(MINIMAP_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(MINIMAP_RADIUS_PX)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(MINIMAP_SURFACE_BG),
            BorderColor::from(MINIMAP_BORDER_COLOR),
            Minimap,
            MinimapHudManaged,
            Interaction::default(),
            bevy::ui::FocusPolicy::Block,
            GlobalZIndex(MINIMAP_Z_INDEX),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            UiTargetCamera(overlay_cam),
            bevy::camera::visibility::RenderLayers::layer(1),
        ))
        .with_children(|parent| {
            parent.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(VP_RECT_RADIUS_PX)),
                    ..default()
                },
                BorderColor::from(VIEWPORT_RECT_BORDER),
                BackgroundColor(VIEWPORT_RECT_BG),
                crate::ui::theme::FixedThemeSurface,
                MinimapViewportRect,
                GlobalZIndex(MINIMAP_DOT_Z_INDEX + 1),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                bevy::camera::visibility::RenderLayers::layer(1),
            ));
        });
}

/// Unified affine mapping between unscaled canvas world coordinates and unscaled minimap coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapTransform {
    pub bounds: Rect,
    pub scale: f32,
    pub offset: Vec2,
}

impl MinimapTransform {
    #[must_use]
    pub fn new(bounds: Rect, minimap_size: Vec2, margin: f32) -> Self {
        let inner_size =
            (minimap_size - Vec2::splat(margin * 2.0)).max(Vec2::splat(MIN_INNER_SIZE_PX));
        let bounds_size = bounds.size().max(Vec2::splat(MIN_INNER_SIZE_PX));
        let scale = (inner_size.x / bounds_size.x).min(inner_size.y / bounds_size.y);
        let drawn_size = bounds_size * scale;
        let offset = (inner_size - drawn_size) * 0.5 + Vec2::splat(margin);
        Self {
            bounds,
            scale,
            offset,
        }
    }

    #[must_use]
    pub fn world_to_minimap(&self, world_pt: Vec2) -> Vec2 {
        (world_pt - self.bounds.min) * self.scale + self.offset
    }

    #[must_use]
    pub fn minimap_to_world(&self, minimap_pt: Vec2) -> Vec2 {
        self.bounds.min + (minimap_pt - self.offset) / self.scale
    }
}

type MinimapEntityQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Node,
        &'static mut Visibility,
        Has<MinimapHudManaged>,
    ),
    (With<Minimap>, Without<GraphEditorWorld>),
>;
type ViewportRectQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static mut BackgroundColor,
        &'static mut BorderColor,
    ),
    (
        With<MinimapViewportRect>,
        Without<Minimap>,
        Without<MinimapDot>,
        Without<MinimapDotIcon>,
        Without<MinimapWireSegment>,
        Without<NodeViewport>,
        Without<GraphEditorWorld>,
    ),
>;
type NodeViewportQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Node,
        Option<&'static ComputedNode>,
        Option<&'static crate::core::module::ModuleTypeComponent>,
        Option<&'static crate::audio::graph::NodeId>,
    ),
    (
        With<NodeViewport>,
        Without<Minimap>,
        Without<MinimapDot>,
        Without<MinimapDotIcon>,
        Without<MinimapWireSegment>,
        Without<MinimapViewportRect>,
        Without<GraphEditorWorld>,
    ),
>;
type DirtyViewportQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        With<NodeViewport>,
        Without<Minimap>,
        Without<MinimapDot>,
        Without<MinimapDotIcon>,
        Without<MinimapWireSegment>,
        Without<MinimapViewportRect>,
        Without<GraphEditorWorld>,
        Or<(
            Added<NodeViewport>,
            Changed<Node>,
            Changed<ComputedNode>,
            Added<Selected>,
        )>,
    ),
>;
type MinimapInteractionQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static Node,
        Option<&'static Visibility>,
        Option<&'static UiGlobalTransform>,
        Option<&'static ComputedNode>,
    ),
    (With<Minimap>, Without<GraphEditorWorld>),
>;

type MinimapQueries<'w, 's> = (
    MinimapEntityQuery<'w, 's>,
    DotQuery<'w, 's>,
    DotIconQuery<'w, 's>,
    WireSegmentQuery<'w, 's>,
    ViewportRectQuery<'w, 's>,
    NodeViewportQuery<'w, 's>,
);

type MinimapFileBrowserQuery<'w, 's> = Query<
    'w,
    's,
    &'static Node,
    (
        With<crate::ui::file_browser::FileBrowserPanel>,
        Without<Minimap>,
        Without<MinimapDot>,
        Without<MinimapDotIcon>,
        Without<MinimapWireSegment>,
        Without<MinimapViewportRect>,
        Without<GraphEditorWorld>,
    ),
>;

/// Bundled parameters for zero-idle-allocation minimap synchronization.
#[derive(bevy::ecs::system::SystemParam)]
pub struct UpdateMinimapParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub queries: MinimapQueries<'w, 's>,
    pub dirty_nodes: DirtyViewportQuery<'w, 's>,
    pub removed_selected: RemovedComponents<'w, 's, Selected>,
    pub world_query: Query<'w, 's, &'static Node, (With<GraphEditorWorld>, Without<Minimap>)>,
    pub keyboard_query:
        Query<'w, 's, &'static Visibility, (With<VirtualKeyboardRoot>, Without<Minimap>)>,
    pub file_browser_query: MinimapFileBrowserQuery<'w, 's>,
    pub kb_sizing: Option<Res<'w, crate::ui::widgets::keyboard::KeyboardSizingState>>,
    pub window_query: Query<'w, 's, &'static Window>,
    pub ui_scale: Res<'w, UiScale>,
    pub interaction_state: Option<Res<'w, InteractionState>>,
    pub theme_mode: Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
    pub registry: Option<Res<'w, crate::core::module::ModuleRegistry>>,
    pub audio_graph: Option<Res<'w, crate::audio::graph::AudioGraph>>,
    pub selected_query: Query<'w, 's, Entity, With<Selected>>,
    pub scratch: Local<'s, MinimapScratch>,
}

impl std::fmt::Debug for UpdateMinimapParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateMinimapParams")
            .finish_non_exhaustive()
    }
}

/// Cached `UiScale` preventing idle mutations in [`sync_minimap_hud_scale`].
#[derive(Debug, Default)]
pub struct MinimapHudScaleCache {
    initialized: bool,
    last_scale: f32,
    last_kb_visible: bool,
    last_kb_h: f32,
}

const fn scale_px_val(v: Val, factor: f32) -> Val {
    match v {
        Val::Px(px) => Val::Px(px * factor),
        other => other,
    }
}

const fn scale_corner_val(c: bevy::ui::CornerRadius, factor: f32) -> bevy::ui::CornerRadius {
    bevy::ui::CornerRadius {
        x: scale_px_val(c.x, factor),
        y: scale_px_val(c.y, factor),
    }
}

const fn scale_radius_val(r: BorderRadius, factor: f32) -> BorderRadius {
    BorderRadius {
        top_left: scale_corner_val(r.top_left, factor),
        top_right: scale_corner_val(r.top_right, factor),
        bottom_right: scale_corner_val(r.bottom_right, factor),
        bottom_left: scale_corner_val(r.bottom_left, factor),
    }
}

type MinimapHudScaleQueries<'w, 's> = (
    Query<'w, 's, &'static mut Node, (With<Minimap>, With<MinimapHudManaged>)>,
    Query<
        'w,
        's,
        &'static mut Node,
        (
            Or<(
                With<MinimapDot>,
                With<MinimapDotIcon>,
                With<MinimapWireSegment>,
                With<MinimapViewportRect>,
            )>,
            Without<Minimap>,
        ),
    >,
);

const DESKTOP_MINIMAP_TOP_CLEARANCE_PX: f32 = 84.0;
const COMPACT_KB_GAP_PX: f32 = 18.0;
const COMPACT_MINIMAP_TOP_CLEARANCE_PX: f32 = 152.0;
const COMPACT_MINIMAP_MIN_BOTTOM_PX: f32 = 16.0;
const DEFAULT_FALLBACK_KEYBOARD_HEIGHT_PX: f32 = 220.0;
const HIDE_MINIMAP_WITH_KB_MAX_W_PX: f32 = 420.0;

/// Computes logical `(width, height, right, bottom)` for the HUD minimap across desktop and phone viewports.
#[must_use]
fn hud_minimap_box_logical(
    win_size: Vec2,
    kb_visible: bool,
    kb_height_px: f32,
) -> (f32, f32, f32, f32) {
    let is_compact = win_size.x > 0.0
        && (win_size.x < COMPACT_MINIMAP_BREAKPOINT_W_PX
            || (win_size.y > 0.0 && win_size.y < COMPACT_MINIMAP_BREAKPOINT_H_PX));
    if !is_compact {
        let bottom = if kb_visible && win_size.y > 0.0 {
            (kb_height_px + HUD_MINIMAP_BOTTOM_PX).min(
                (win_size.y - DEFAULT_MINIMAP_HEIGHT - DESKTOP_MINIMAP_TOP_CLEARANCE_PX)
                    .max(HUD_MINIMAP_BOTTOM_PX),
            )
        } else {
            HUD_MINIMAP_BOTTOM_PX
        };
        return (
            DEFAULT_MINIMAP_WIDTH,
            DEFAULT_MINIMAP_HEIGHT,
            HUD_MINIMAP_RIGHT_PX,
            bottom,
        );
    }
    let bottom = if kb_visible && win_size.x < COMPACT_MINIMAP_BREAKPOINT_W_PX {
        (kb_height_px + COMPACT_KB_GAP_PX).min(
            (win_size.y - COMPACT_MINIMAP_HEIGHT - COMPACT_MINIMAP_TOP_CLEARANCE_PX)
                .max(COMPACT_MINIMAP_MIN_BOTTOM_PX),
        )
    } else {
        COMPACT_MINIMAP_EDGE_PX
    };
    (
        COMPACT_MINIMAP_WIDTH,
        COMPACT_MINIMAP_HEIGHT,
        COMPACT_MINIMAP_EDGE_PX,
        bottom,
    )
}

/// Rescales the HUD-managed minimap container and its child rects/dots **before** `UiSystems::Layout`
/// on the exact frame `UiScale` changes so zooming never causes a 1-frame giant minimap flash.
pub fn sync_minimap_hud_scale(
    ui_scale: Res<UiScale>,
    window_q: Query<&Window, With<bevy::window::PrimaryWindow>>,
    keyboard_q: Query<&Visibility, (With<VirtualKeyboardRoot>, Without<Minimap>)>,
    kb_sizing: Option<Res<crate::ui::widgets::keyboard::KeyboardSizingState>>,
    added_q: Query<(), (Added<Minimap>, With<MinimapHudManaged>)>,
    (mut minimap_q, mut child_q): MinimapHudScaleQueries,
    mut cache: Local<MinimapHudScaleCache>,
) {
    let scale = ui_scale.0.clamp(MIN_HUD_UI_SCALE, MAX_HUD_UI_SCALE);
    let kb_visible = keyboard_q.iter().any(|v| *v == Visibility::Visible);
    let kb_h = kb_sizing
        .as_deref()
        .map_or(DEFAULT_FALLBACK_KEYBOARD_HEIGHT_PX, |s| s.current_height_px);
    if cache.initialized
        && (scale - cache.last_scale).abs() <= SCALE_SYNC_EPS
        && kb_visible == cache.last_kb_visible
        && (kb_h - cache.last_kb_h).abs() <= DIRTY_EPS
        && added_q.is_empty()
    {
        return;
    }
    let was_initialized = cache.initialized;
    let prev_scale = if was_initialized {
        cache.last_scale
    } else {
        scale
    };
    cache.initialized = true;
    cache.last_scale = scale;
    cache.last_kb_visible = kb_visible;
    cache.last_kb_h = kb_h;

    let win_size = window_q
        .iter()
        .next()
        .map_or(Vec2::ZERO, |w| Vec2::new(w.width(), w.height()));
    let hide_for_phone_kb =
        kb_visible && win_size.x > 0.0 && win_size.x < HIDE_MINIMAP_WITH_KB_MAX_W_PX;
    let target_display = if hide_for_phone_kb {
        Display::None
    } else {
        Display::Flex
    };
    let (mw, mh, mr, mb) = hud_minimap_box_logical(win_size, kb_visible, kb_h);

    let inv = 1.0 / scale;
    let target_w = Val::Px(mw * inv);
    let target_h = Val::Px(mh * inv);
    let target_r = Val::Px(mr * inv);
    let target_b = Val::Px(mb * inv);
    let target_border = UiRect::all(Val::Px(MINIMAP_BORDER_PX * inv));
    let target_radius = BorderRadius::all(Val::Px(MINIMAP_RADIUS_PX * inv));

    let mut had_managed = false;
    for mut minimap_node in &mut minimap_q {
        had_managed = true;
        if minimap_node.display != target_display
            || minimap_node.width != target_w
            || minimap_node.height != target_h
            || minimap_node.right != target_r
            || minimap_node.bottom != target_b
            || minimap_node.border != target_border
            || minimap_node.border_radius != target_radius
        {
            minimap_node.display = target_display;
            minimap_node.width = target_w;
            minimap_node.height = target_h;
            minimap_node.right = target_r;
            minimap_node.bottom = target_b;
            minimap_node.border = target_border;
            minimap_node.border_radius = target_radius;
        }
    }

    if was_initialized && had_managed && (prev_scale - scale).abs() > SCALE_SYNC_EPS {
        let ratio = prev_scale / scale;
        for mut child_node in &mut child_q {
            child_node.left = scale_px_val(child_node.left, ratio);
            child_node.top = scale_px_val(child_node.top, ratio);
            child_node.width = scale_px_val(child_node.width, ratio);
            child_node.height = scale_px_val(child_node.height, ratio);
            child_node.border = UiRect {
                left: scale_px_val(child_node.border.left, ratio),
                right: scale_px_val(child_node.border.right, ratio),
                top: scale_px_val(child_node.border.top, ratio),
                bottom: scale_px_val(child_node.border.bottom, ratio),
            };
            child_node.border_radius = scale_radius_val(child_node.border_radius, ratio);
        }
    }
}

pub fn update_minimap(params: UpdateMinimapParams) {
    let UpdateMinimapParams {
        mut commands,
        queries:
            (
                mut minimap_query,
                mut dot_query,
                mut dot_icon_query,
                mut wire_query,
                mut viewport_rect_query,
                node_query,
            ),
        dirty_nodes,
        mut removed_selected,
        world_query,
        keyboard_query,
        file_browser_query,
        kb_sizing,
        window_query,
        ui_scale,
        interaction_state,
        theme_mode,
        registry,
        audio_graph,
        selected_query,
        mut scratch,
    } = params;
    let mode = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();
    let is_dark = mode.is_dark();

    let had_deselect = removed_selected.read().count() > 0;
    let Some((minimap_entity, mut minimap_node, mut minimap_vis, is_hud_managed)) =
        minimap_query.iter_mut().next()
    else {
        return;
    };

    let scale = ui_scale.0.clamp(MIN_HUD_UI_SCALE, MAX_HUD_UI_SCALE);
    let world_zoom = interaction_state
        .as_deref()
        .map_or(ui_scale.0, |is| is.zoom_level)
        .max(MIN_SCALE_FLOOR);
    let win_size = window_query
        .iter()
        .next()
        .map_or(Vec2::ZERO, |w| Vec2::new(w.width(), w.height()));
    let kb_visible = keyboard_query.iter().any(|v| *v == Visibility::Visible);
    let files_open = file_browser_query
        .iter()
        .any(|n| n.display != Display::None);
    let kb_expanded = kb_sizing.as_deref().is_some_and(|s| s.live_expanded);
    let kb_h = kb_sizing.as_deref().map_or(220.0, |s| s.current_height_px);
    let (_, _, _, target_bottom_logical) = hud_minimap_box_logical(win_size, kb_visible, kb_h);
    // Keep minimap visible on both desktop and mobile portrait (floating above the keyboard),
    // hiding only on tiny viewports, when portrait Files fills the width, or under full-height live keys.
    let should_hide = is_hud_managed
        && win_size.x > 0.0
        && (win_size.x < MINIMAP_HIDE_TINY_SPAN_PX
            || (win_size.y > 0.0 && win_size.y < MINIMAP_HIDE_TINY_SPAN_PX)
            || (files_open && win_size.x < COMPACT_MINIMAP_BREAKPOINT_W_PX)
            || (kb_visible
                && (kb_expanded
                    || (win_size.y > 0.0 && win_size.y < MINIMAP_HIDE_LANDSCAPE_KB_HEIGHT_PX))));
    if should_hide {
        if *minimap_vis != Visibility::Hidden {
            *minimap_vis = Visibility::Hidden;
        }
        scratch.last_kb_visible = kb_visible;
        scratch.last_win_size = win_size;
        return;
    }
    if *minimap_vis == Visibility::Hidden {
        *minimap_vis = Visibility::Inherited;
    }

    let world_node = world_query.iter().next();
    let world_offset = world_node.map_or(Vec2::ZERO, |wn| {
        Vec2::new(val_px(wn.left, 0.0), val_px(wn.top, 0.0))
    });
    let node_count = node_query.iter().count();
    let dot_count = dot_query.iter().count();
    let wire_count = audio_graph.as_deref().map_or(0, |g| g.wires.len());
    let wires_changed = audio_graph.as_ref().is_some_and(Res::is_changed);

    let clean_idle = scratch.initialized
        && !had_deselect
        && !wires_changed
        && dirty_nodes.is_empty()
        && kb_visible == scratch.last_kb_visible
        && is_dark == scratch.last_dark
        && node_count == scratch.last_node_count
        && dot_count == scratch.last_dot_count
        && wire_count == scratch.last_wire_count
        && (scale - scratch.last_scale).abs() <= SCALE_SYNC_EPS
        && (world_zoom - scratch.last_world_zoom).abs() <= SCALE_SYNC_EPS
        && (target_bottom_logical - scratch.last_bottom_px).abs() <= DIRTY_EPS
        && (win_size - scratch.last_win_size).length_squared() <= DIRTY_EPS
        && (world_offset - scratch.last_world_offset).length_squared() <= DIRTY_EPS;
    if clean_idle {
        return;
    }

    let inv = 1.0 / scale;
    if is_hud_managed {
        let (mw, mh, mr, mb) = hud_minimap_box_logical(win_size, kb_visible, kb_h);
        let target_w = Val::Px(mw * inv);
        let target_h = Val::Px(mh * inv);
        let target_r = Val::Px(mr * inv);
        let target_b = Val::Px(mb * inv);
        let target_border = UiRect::all(Val::Px(MINIMAP_BORDER_PX * inv));
        let target_radius = BorderRadius::all(Val::Px(MINIMAP_RADIUS_PX * inv));
        if minimap_node.width != target_w
            || minimap_node.height != target_h
            || minimap_node.right != target_r
            || minimap_node.bottom != target_b
            || minimap_node.border != target_border
            || minimap_node.border_radius != target_radius
        {
            minimap_node.width = target_w;
            minimap_node.height = target_h;
            minimap_node.right = target_r;
            minimap_node.bottom = target_b;
            minimap_node.border = target_border;
            minimap_node.border_radius = target_radius;
        }
    }

    let minimap_size = Vec2::new(
        val_px(minimap_node.width, DEFAULT_MINIMAP_WIDTH),
        val_px(minimap_node.height, DEFAULT_MINIMAP_HEIGHT),
    );
    let scratch_ref = &mut *scratch;
    let content_bounds = fill_content_bounds(
        &node_query,
        ui_scale.0,
        registry.as_deref(),
        &mut scratch_ref.node_rects,
    );
    let viewport_rect = calculate_viewport_rect(world_node, &window_query, world_zoom);
    let total_bounds =
        calculate_minimap_bounds(content_bounds, viewport_rect, scratch_ref.node_rects.len());
    let margin = if viewport_rect.is_some() {
        MINIMAP_MARGIN_PX * if is_hud_managed { inv } else { 1.0 }
    } else {
        0.0
    };
    let transform = MinimapTransform::new(total_bounds, minimap_size, margin);

    let hud_inv = if is_hud_managed { inv } else { 1.0 };
    let wires_slice: &[crate::audio::graph::Wire] =
        audio_graph.as_deref().map_or(&[], |g| g.wires.as_slice());
    sync_minimap_wires(
        &mut commands,
        minimap_entity,
        &mut wire_query,
        &scratch_ref.node_rects,
        wires_slice,
        &mut scratch_ref.wire_scratch,
        WireSyncStyle {
            transform: &transform,
            hud_inv,
            is_dark,
        },
    );
    sync_minimap_dots(
        &mut commands,
        minimap_entity,
        (&mut dot_query, &mut dot_icon_query),
        &scratch_ref.node_rects,
        &mut scratch_ref.existing_dots,
        DotSyncStyle {
            transform: &transform,
            hud_inv,
            palette: &palette,
            is_dark,
        },
        &selected_query,
    );

    sync_viewport_rect(
        &mut viewport_rect_query,
        viewport_rect,
        content_bounds,
        &transform,
        minimap_size,
        hud_inv,
        &palette,
    );

    scratch_ref.initialized = true;
    scratch_ref.last_kb_visible = kb_visible;
    scratch_ref.last_dark = is_dark;
    scratch_ref.last_scale = scale;
    scratch_ref.last_world_zoom = world_zoom;
    scratch_ref.last_win_size = win_size;
    scratch_ref.last_bottom_px = target_bottom_logical;
    scratch_ref.last_world_offset = world_offset;
    scratch_ref.last_node_count = node_count;
    scratch_ref.last_dot_count = node_count;
    scratch_ref.last_wire_count = wire_count;
}

const fn val_px(val: Val, default: f32) -> f32 {
    if let Val::Px(v) = val { v } else { default }
}

fn fill_content_bounds(
    nodes: &NodeViewportQuery,
    ui_scale_factor: f32,
    registry: Option<&crate::core::module::ModuleRegistry>,
    node_rects: &mut Vec<MinimapNodeEntry>,
) -> Rect {
    let safe_scale = ui_scale_factor.max(MIN_SCALE_FLOOR);
    let mut min = Vec2::splat(f32::MAX);
    let mut max = Vec2::splat(f32::MIN);
    node_rects.clear();

    for (entity, node, computed, module_type_opt, node_id_opt) in nodes {
        let pos = Vec2::new(val_px(node.left, 0.0), val_px(node.top, 0.0));
        let size = if let Some(c) = computed {
            let inv_scale = if c.inverse_scale_factor > 0.0 {
                c.inverse_scale_factor
            } else {
                1.0 / safe_scale
            };
            let unscaled = c.size() * inv_scale;
            if unscaled.x > MIN_VALID_NODE_SIZE_PX && unscaled.y > MIN_VALID_NODE_SIZE_PX {
                unscaled
            } else {
                Vec2::new(
                    val_px(node.width, FALLBACK_NODE_WIDTH_PX),
                    val_px(node.height, FALLBACK_NODE_HEIGHT_PX),
                )
            }
        } else {
            Vec2::new(
                val_px(node.width, FALLBACK_NODE_WIDTH_PX),
                val_px(node.height, FALLBACK_NODE_HEIGHT_PX),
            )
        };

        let rect = Rect {
            min: pos,
            max: pos + size,
        };
        min = min.min(rect.min);
        max = max.max(rect.max);
        let icon_svg_path = registry
            .and_then(|reg| module_type_opt.and_then(|mt| reg.get(&mt.0)))
            .map(|module| module.icon_svg_path());
        let accent_color =
            module_type_opt.map(|mt| crate::ui::widgets::node::module_header_accent(&mt.0));
        node_rects.push(MinimapNodeEntry {
            entity,
            node_id: node_id_opt.map(|id| id.0),
            rect,
            icon_svg_path,
            accent_color,
        });
    }

    if node_rects.is_empty() {
        return Rect::from_center_size(Vec2::ZERO, Vec2::splat(EMPTY_GRAPH_SPAN_PX));
    }

    Rect { min, max }
}

#[cfg(test)]
fn calculate_content_bounds(
    nodes: &NodeViewportQuery,
    ui_scale: &UiScale,
) -> (Rect, Vec<(Entity, Rect)>) {
    let mut entries = Vec::new();
    let bounds = fill_content_bounds(nodes, ui_scale.0, None, &mut entries);
    let rects = entries.into_iter().map(|e| (e.entity, e.rect)).collect();
    (bounds, rects)
}

fn calculate_viewport_rect(
    world_node: Option<&Node>,
    window_query: &Query<&Window>,
    world_zoom: f32,
) -> Option<Rect> {
    let world_node = world_node?;
    let window = window_query.iter().next()?;
    let win_size = Vec2::new(window.width(), window.height());
    let scale = world_zoom.max(MIN_SCALE_FLOOR);

    let left = val_px(world_node.left, 0.0);
    let top = val_px(world_node.top, 0.0);
    let vp_min = Vec2::new(-left, -top);
    let vp_max = Vec2::new(win_size.x / scale - left, win_size.y / scale - top);

    Some(Rect {
        min: vp_min,
        max: vp_max,
    })
}

fn calculate_minimap_bounds(
    content_bounds: Rect,
    viewport_rect: Option<Rect>,
    node_count: usize,
) -> Rect {
    if node_count == 0 {
        return viewport_rect.unwrap_or(content_bounds);
    }

    if let Some(vp) = viewport_rect {
        let content_size = content_bounds.size().max(Vec2::splat(MIN_INNER_SIZE_PX));
        let pad_x = (content_size.x * CONTENT_PAD_X_RATIO).max(MINIMAP_PADDING_PX);
        let pad_y = (content_size.y * CONTENT_PAD_Y_RATIO).max(MINIMAP_PADDING_PX);

        let mut bounds = Rect {
            min: content_bounds.min - Vec2::new(pad_x, pad_y),
            max: content_bounds.max + Vec2::new(pad_x, pad_y),
        };

        let vp_center = vp.center();
        if !bounds.contains(vp_center) {
            bounds = Rect {
                min: bounds.min.min(vp_center - Vec2::splat(MINIMAP_PADDING_PX)),
                max: bounds.max.max(vp_center + Vec2::splat(MINIMAP_PADDING_PX)),
            };
        }
        bounds
    } else {
        Rect {
            min: content_bounds.min - Vec2::splat(HEADLESS_FALLBACK_PAD_PX),
            max: content_bounds.max + Vec2::splat(HEADLESS_FALLBACK_PAD_PX),
        }
    }
}

fn sync_viewport_rect(
    viewport_rect_query: &mut ViewportRectQuery,
    viewport_rect: Option<Rect>,
    content_bounds: Rect,
    transform: &MinimapTransform,
    minimap_size: Vec2,
    border_inv_scale: f32,
    palette: &crate::ui::theme::ThemePalette,
) {
    let Some(vp) = viewport_rect else {
        return;
    };

    let vp_min = transform.world_to_minimap(vp.min);
    let vp_max = transform.world_to_minimap(vp.max);

    let min_span = VP_RECT_MIN_SPAN_PX * border_inv_scale;
    let inset = VP_RECT_EDGE_INSET_PX * border_inv_scale;
    let left = vp_min
        .x
        .clamp(inset, (minimap_size.x - min_span - inset).max(inset));
    let top = vp_min
        .y
        .clamp(inset, (minimap_size.y - min_span - inset).max(inset));
    let right = vp_max.x.clamp(
        left + min_span,
        (minimap_size.x - inset).max(left + min_span),
    );
    let bottom = vp_max
        .y
        .clamp(top + min_span, (minimap_size.y - inset).max(top + min_span));
    let width = right - left;
    let height = bottom - top;
    // Suppress the redundant nested inner rectangle border whenever the entire patch already fits
    // inside the viewport (aspect-ratio independent), avoiding a double-box frame at fit zoom.
    let covers_entire_patch = vp.min.x <= content_bounds.min.x + CONTENT_CONTAIN_TOLERANCE_PX
        && vp.min.y <= content_bounds.min.y + CONTENT_CONTAIN_TOLERANCE_PX
        && vp.max.x >= content_bounds.max.x - CONTENT_CONTAIN_TOLERANCE_PX
        && vp.max.y >= content_bounds.max.y - CONTENT_CONTAIN_TOLERANCE_PX;
    let target_border = if covers_entire_patch {
        UiRect::ZERO
    } else {
        UiRect::all(Val::Px(1.0 * border_inv_scale))
    };
    let target_vp_border_col = if covers_entire_patch {
        BorderColor::from(Color::NONE)
    } else {
        BorderColor::from(palette.minimap_vp_border)
    };
    let target_vp_bg = if covers_entire_patch {
        Color::NONE
    } else {
        palette.minimap_vp_bg
    };

    for (mut node, mut bg, mut border_col) in viewport_rect_query {
        let changed = !matches!(node.left, Val::Px(v) if (v - left).abs() <= DIRTY_EPS)
            || !matches!(node.top, Val::Px(v) if (v - top).abs() <= DIRTY_EPS)
            || !matches!(node.width, Val::Px(v) if (v - width).abs() <= DIRTY_EPS)
            || !matches!(node.height, Val::Px(v) if (v - height).abs() <= DIRTY_EPS)
            || node.border != target_border;
        if changed {
            node.left = Val::Px(left);
            node.top = Val::Px(top);
            node.width = Val::Px(width);
            node.height = Val::Px(height);
            node.border = target_border;
        }
        if bg.0 != target_vp_bg {
            bg.0 = target_vp_bg;
        }
        if *border_col != target_vp_border_col {
            *border_col = target_vp_border_col;
        }
    }
}

type GraphWorldMutQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static GlobalTransform),
    (With<GraphEditorWorld>, Without<Minimap>),
>;

fn raw_minimap_local_coords(
    cursor_pos: Vec2,
    window_scale_factor: f32,
    ui_scale: f32,
    node: &Node,
    ugt: &UiGlobalTransform,
    computed: &ComputedNode,
) -> (Vec2, Vec2) {
    let win_scale = window_scale_factor.max(MIN_SCALE_FLOOR);
    let safe_ui_scale = ui_scale.max(MIN_SCALE_FLOOR);
    let physical_center = ugt.translation;
    let physical_size = computed.size();

    if physical_size.x > 0.0 && physical_size.y > 0.0 {
        let inv_scale = if computed.inverse_scale_factor > 0.0 {
            computed.inverse_scale_factor
        } else {
            1.0 / (win_scale * safe_ui_scale)
        };
        let physical_top_left = physical_center - physical_size * 0.5;
        let physical_cursor = cursor_pos * win_scale;
        (
            (physical_cursor - physical_top_left) * inv_scale,
            physical_size * inv_scale,
        )
    } else {
        let fallback_size = Vec2::new(
            val_px(node.width, DEFAULT_MINIMAP_WIDTH),
            val_px(node.height, DEFAULT_MINIMAP_HEIGHT),
        );
        let logical_center = physical_center / win_scale;
        let logical_top_left = logical_center - (fallback_size * safe_ui_scale) * 0.5;
        (
            (cursor_pos - logical_top_left) / safe_ui_scale,
            fallback_size,
        )
    }
}

/// Maps a logical window cursor into local `Val::Px` minimap coordinates.
///
/// Uses Bevy 0.20's physical [`UiGlobalTransform`] and [`ComputedNode`],
/// returning `None` when the cursor lies outside the minimap rectangle.
#[must_use]
fn compute_minimap_local_click(
    cursor_pos: Vec2,
    window_scale_factor: f32,
    ui_scale: f32,
    node: &Node,
    ugt: &UiGlobalTransform,
    computed: &ComputedNode,
) -> Option<(Vec2, Vec2)> {
    let (relative_click, minimap_size) = raw_minimap_local_coords(
        cursor_pos,
        window_scale_factor,
        ui_scale,
        node,
        ugt,
        computed,
    );

    if relative_click.x < 0.0
        || relative_click.x > minimap_size.x
        || relative_click.y < 0.0
        || relative_click.y > minimap_size.y
    {
        return None;
    }

    Some((relative_click, minimap_size))
}

fn resolve_minimap_pointer(
    cursor_logical: Vec2,
    window: &Window,
    scale: f32,
    node: &Node,
    ugt_opt: Option<&UiGlobalTransform>,
    computed_opt: Option<&ComputedNode>,
    clamp_outside: bool,
) -> Option<(Vec2, Vec2)> {
    if let (Some(ugt), Some(computed)) = (ugt_opt, computed_opt) {
        if clamp_outside {
            let (raw, size) = raw_minimap_local_coords(
                cursor_logical,
                window.scale_factor(),
                scale,
                node,
                ugt,
                computed,
            );
            Some((raw.clamp(Vec2::ZERO, size), size))
        } else {
            compute_minimap_local_click(
                cursor_logical,
                window.scale_factor(),
                scale,
                node,
                ugt,
                computed,
            )
        }
    } else {
        let unscaled_size = Vec2::new(
            val_px(node.width, DEFAULT_MINIMAP_WIDTH),
            val_px(node.height, DEFAULT_MINIMAP_HEIGHT),
        );
        let screen_size = unscaled_size * scale;
        let top_left_logical = Vec2::new(
            window.width() - screen_size.x - val_px(node.right, 0.0) * scale,
            window.height() - screen_size.y - val_px(node.bottom, 0.0) * scale,
        );
        let raw = (cursor_logical - top_left_logical) / scale;
        if clamp_outside {
            Some((raw.clamp(Vec2::ZERO, unscaled_size), unscaled_size))
        } else if raw.x >= 0.0
            && raw.x <= unscaled_size.x
            && raw.y >= 0.0
            && raw.y <= unscaled_size.y
        {
            Some((raw, unscaled_size))
        } else {
            None
        }
    }
}

#[cfg(feature = "std")]
type MinimapDropdownGuardQuery<'w, 's> = Query<
    'w,
    's,
    &'static Node,
    (
        Or<(
            With<crate::ui::top_panel::FileMenu>,
            With<crate::ui::top_panel::EditMenu>,
        )>,
        Without<GraphEditorWorld>,
    ),
>;

#[cfg(feature = "std")]
type MinimapOverlayGuard<'w, 's> = (
    Option<Res<'w, crate::ui::context_menu::ContextMenuState>>,
    Query<'w, 's, (), crate::ui::interaction::params::ModalOverlayFilter>,
    MinimapDropdownGuardQuery<'w, 's>,
);

#[cfg(not(feature = "std"))]
type MinimapOverlayGuard<'w, 's> = (
    Option<Res<'w, crate::ui::context_menu::ContextMenuState>>,
    Query<'w, 's, (), crate::ui::interaction::params::ModalOverlayFilter>,
);

/// Handles click and continuous pointer-drag panning on the minimap across `UiScale` and `HiDPI`.
pub fn handle_minimap_interaction(
    (interaction_query, is_hud_q): (
        MinimapInteractionQuery,
        Query<Has<MinimapHudManaged>, With<Minimap>>,
    ),
    (window_query, mouse_button): (Query<&Window>, Option<Res<ButtonInput<MouseButton>>>),
    (mut world_query, node_query): (GraphWorldMutQuery, NodeViewportQuery),
    (ui_scale, mut interaction_state): (Res<UiScale>, Option<ResMut<InteractionState>>),
    overlay_guard: MinimapOverlayGuard,
    mut drag_active: Local<bool>,
    mut node_rects: Local<Vec<MinimapNodeEntry>>,
) {
    #[cfg(feature = "std")]
    let dropdown_open = overlay_guard
        .2
        .iter()
        .any(|node| node.display != Display::None);
    #[cfg(not(feature = "std"))]
    let dropdown_open = false;
    if overlay_guard.0.as_deref().is_some_and(|cm| cm.is_open)
        || !overlay_guard.1.is_empty()
        || dropdown_open
    {
        *drag_active = false;
        return;
    }
    let Some((interaction, node, vis_opt, ugt_opt, computed_opt)) = interaction_query.iter().next()
    else {
        *drag_active = false;
        return;
    };
    if vis_opt == Some(&Visibility::Hidden) {
        *drag_active = false;
        return;
    }

    let mouse_held = mouse_button
        .as_ref()
        .is_some_and(|mb| mb.pressed(MouseButton::Left));
    let continuing_drag = *interaction != Interaction::Pressed && *drag_active && mouse_held;
    if *interaction != Interaction::Pressed && !continuing_drag {
        *drag_active = false;
        return;
    }

    let Some(window) = window_query.iter().next() else {
        return;
    };
    let Some(cursor_logical) = window.cursor_position() else {
        return;
    };

    let scale = ui_scale.0.clamp(MIN_HUD_UI_SCALE, MAX_HUD_UI_SCALE);
    let Some((relative_unscaled, minimap_size)) = resolve_minimap_pointer(
        cursor_logical,
        window,
        scale,
        node,
        ugt_opt,
        computed_opt,
        continuing_drag,
    ) else {
        return;
    };
    if *interaction == Interaction::Pressed {
        *drag_active = mouse_held;
    }

    let world_zoom = interaction_state
        .as_deref()
        .map_or(ui_scale.0, |is| is.zoom_level)
        .max(MIN_SCALE_FLOOR);
    let content_bounds = fill_content_bounds(&node_query, ui_scale.0, None, &mut node_rects);
    let world_node_opt = world_query.iter().next().map(|(n, _)| n);
    let viewport_rect = calculate_viewport_rect(world_node_opt, &window_query, world_zoom);
    let total_bounds = calculate_minimap_bounds(content_bounds, viewport_rect, node_rects.len());
    let is_hud_managed = is_hud_q.iter().next().is_some_and(|managed| managed);
    let margin = if viewport_rect.is_some() {
        MINIMAP_MARGIN_PX * if is_hud_managed { 1.0 / scale } else { 1.0 }
    } else {
        0.0
    };
    let transform = MinimapTransform::new(total_bounds, minimap_size, margin);
    let target_world_pos = transform.minimap_to_world(relative_unscaled);

    if let Some((mut world_node, _)) = world_query.iter_mut().next() {
        let eff_scale = ui_scale.0.max(MIN_SCALE_FLOOR);
        let target_left = (window.width() * 0.5) / eff_scale - target_world_pos.x;
        let target_top = (window.height() * 0.5) / eff_scale - target_world_pos.y;
        world_node.left = Val::Px(target_left);
        world_node.top = Val::Px(target_top);

        if let Some(ref mut state) = interaction_state {
            state.target_world_pan = None;
            state.user_has_navigated = true;
        }
    }
}

#[cfg(test)]
mod tests;
