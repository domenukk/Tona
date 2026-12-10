//! Inverse-`UiScale` HUD scaling for `LibraryBrowserModal` and shared `ModalHudBase*` overlays.

use bevy::{prelude::*, window::PrimaryWindow};

pub use super::LibraryBrowserWindow;
#[cfg(not(feature = "std"))]
use super::LibraryPresetItem;
use super::{
    BROWSER_MAX_SCREEN_HEIGHT, BROWSER_PADDING, BROWSER_VIEWPORT_HEIGHT_RATIO,
    BROWSER_VIEWPORT_WIDTH_RATIO, BROWSER_WINDOW_WIDTH, CARD_WIDTH, GRID_COLUMNS, GRID_GAP,
    GRID_PAD_X, LibraryPresetsScrollArea, presets_grid_content_height_for_cols,
};
use crate::ui::widgets::scroll_container::ScrollContainer;

/// Minimum `UiScale` value clamped when computing shared modal inverse HUD scale.
pub const HUD_UI_SCALE_MIN: f32 = 0.20;
/// Maximum `UiScale` value clamped when computing shared modal inverse HUD scale.
pub const HUD_UI_SCALE_MAX: f32 = 4.0;
/// Minimum allowed `UiScale` factor when computing `LibraryBrowserModal` inverse scaling.
pub(super) const MIN_MODAL_UI_SCALE: f32 = 0.20;
/// Maximum allowed `UiScale` factor when computing `LibraryBrowserModal` inverse scaling.
pub(super) const MAX_MODAL_UI_SCALE: f32 = 5.0;
/// Default fallback viewport dimensions when no `PrimaryWindow` is present.
const DEFAULT_VIEWPORT_SIZE: Vec2 = Vec2::new(1600.0, 900.0);
/// Floating-point threshold guarding redundant modal rescale passes.
const SCALE_SYNC_EPS: f32 = 1e-4;
/// Minimum screen-space card width kept on multi-column viewports.
const MIN_CARD_SCREEN_WIDTH: f32 = 160.0;
/// Extra horizontal slack preventing float-rounding wrap in the preset grid.
const GRID_ROUNDING_SLACK_PX: f32 = 6.0;
/// Narrow mobile viewport breakpoint (`< 640px`) using `94%` width and responsive 1- or 2-column layout.
const MOBILE_BROWSER_BREAKPOINT_W_PX: f32 = 640.0;
/// Portrait phone breakpoint (`< 460px`) switching to a single full-width preset card column.
const SINGLE_COL_BREAKPOINT_W_PX: f32 = 460.0;
/// Viewport width ratio (`94%`) applied on narrow mobile viewports (`< 640px`).
const MOBILE_BROWSER_WIDTH_RATIO: f32 = 0.94;
/// Compact dialog padding (`14px`) applied on narrow mobile viewports (`< 640px`).
const MOBILE_BROWSER_PADDING_PX: f32 = 14.0;
/// Column count used on medium narrow viewports (`460px..640px`).
const TWO_GRID_COLUMNS: usize = 2;
/// Column count used on portrait phone viewports (`< 460px`).
const ONE_GRID_COLUMN: usize = 1;

/// Computes the inverse HUD scale factor `1.0 / ui_scale.clamp(0.20, 4.0)`.
#[must_use]
pub fn inverse_hud_scale(ui_scale: Option<&UiScale>) -> f32 {
    1.0 / ui_scale.map_or(1.0, |s| s.0.clamp(HUD_UI_SCALE_MIN, HUD_UI_SCALE_MAX))
}

/// Baseline (`UiScale == 1.0`) `Node` layout metrics for zoom-invariant modal HUD elements.
#[derive(Component, Debug, Clone)]
pub struct ModalHudBaseNode {
    /// Unscaled baseline `Node` layout metrics at `UiScale == 1.0`.
    pub node: Node,
    /// When `true`, leaves `Node::top` untouched during rescaling so `ScrollContainer` offsets stay intact.
    pub preserve_top: bool,
}

impl ModalHudBaseNode {
    /// Creates a baseline node record that scales all pixel metrics including `top`.
    #[must_use]
    pub const fn new(node: Node) -> Self {
        Self {
            node,
            preserve_top: false,
        }
    }

    /// Creates a baseline node record for scrollable inner content whose `top` is managed by `ScrollContainer`.
    #[must_use]
    pub const fn scrollable_content(node: Node) -> Self {
        Self {
            node,
            preserve_top: true,
        }
    }
}

/// Baseline (`UiScale == 1.0`) pixel font size for zoom-invariant modal HUD text.
#[derive(Component, Debug, Clone, Copy)]
pub struct ModalHudBaseFont(pub f32);

/// Baseline (`UiScale == 1.0`) `Node` metrics for zoom-invariant Preset Library widgets.
#[derive(Component, Debug, Clone)]
pub struct LibraryBaseNode(pub Node);

/// Baseline (`UiScale == 1.0`) pixel font size for zoom-invariant Preset Library text.
#[derive(Component, Debug, Clone, Copy)]
pub struct LibraryBaseFont(pub f32);

/// Baseline (`UiScale == 1.0`) content height for `LibraryPresetsScrollArea`.
#[derive(Component, Debug, Clone, Copy)]
pub struct LibraryScrollBaseHeight(pub f32);

/// Alias preserving compatibility with `LibraryBaseContentHeight` scroll-height queries.
pub type LibraryBaseContentHeight = LibraryScrollBaseHeight;

/// Cached `(clamped_scale, viewport_size)` state for zero-idle-churn modal scaling.
#[derive(Debug, Default)]
pub struct LibraryHudScaleState {
    last_scale: f32,
    last_viewport: Vec2,
    last_expanded: bool,
}

/// Scales a pixel `Val` by `scale`, leaving percentage and auto values untouched.
#[must_use]
pub const fn scale_val_px(val: Val, scale: f32) -> Val {
    match val {
        Val::Px(v) => Val::Px(v * scale),
        other => other,
    }
}

/// Scales all pixel edges of a `UiRect` by `scale`.
#[must_use]
pub const fn scale_ui_rect(rect: UiRect, scale: f32) -> UiRect {
    UiRect {
        left: scale_val_px(rect.left, scale),
        right: scale_val_px(rect.right, scale),
        top: scale_val_px(rect.top, scale),
        bottom: scale_val_px(rect.bottom, scale),
    }
}

#[must_use]
const fn scale_corner_radius(corner: bevy::ui::CornerRadius, scale: f32) -> bevy::ui::CornerRadius {
    bevy::ui::CornerRadius {
        x: scale_val_px(corner.x, scale),
        y: scale_val_px(corner.y, scale),
    }
}

#[must_use]
const fn scale_border_radius(radius: BorderRadius, scale: f32) -> BorderRadius {
    BorderRadius {
        top_left: scale_corner_radius(radius.top_left, scale),
        top_right: scale_corner_radius(radius.top_right, scale),
        bottom_right: scale_corner_radius(radius.bottom_right, scale),
        bottom_left: scale_corner_radius(radius.bottom_left, scale),
    }
}

/// Returns a copy of `base` with all pixel metrics scaled by `scale`.
#[must_use]
pub fn scaled_node_px(base: &Node, scale: f32) -> Node {
    let mut scaled = base.clone();
    scaled.left = scale_val_px(base.left, scale);
    scaled.right = scale_val_px(base.right, scale);
    scaled.top = scale_val_px(base.top, scale);
    scaled.bottom = scale_val_px(base.bottom, scale);
    scaled.width = scale_val_px(base.width, scale);
    scaled.height = scale_val_px(base.height, scale);
    scaled.min_width = scale_val_px(base.min_width, scale);
    scaled.min_height = scale_val_px(base.min_height, scale);
    scaled.max_width = scale_val_px(base.max_width, scale);
    scaled.max_height = scale_val_px(base.max_height, scale);
    scaled.margin = scale_ui_rect(base.margin, scale);
    scaled.padding = scale_ui_rect(base.padding, scale);
    scaled.border = scale_ui_rect(base.border, scale);
    scaled.row_gap = scale_val_px(base.row_gap, scale);
    scaled.column_gap = scale_val_px(base.column_gap, scale);
    scaled.border_radius = scale_border_radius(base.border_radius, scale);
    scaled
}

/// Creates a `(Node, ModalHudBaseNode)` bundle pre-scaled by `inv_scale`.
#[must_use]
pub fn modal_hud_node(base: Node, inv_scale: f32) -> (Node, ModalHudBaseNode) {
    let scaled = scaled_node_px(&base, inv_scale);
    (scaled, ModalHudBaseNode::new(base))
}

/// Creates a `(Node, ModalHudBaseNode)` bundle for scrollable content whose `top` is managed by `ScrollContainer`.
#[must_use]
pub fn modal_hud_scroll_content(base: Node, inv_scale: f32) -> (Node, ModalHudBaseNode) {
    let scaled = scaled_node_px(&base, inv_scale);
    (scaled, ModalHudBaseNode::scrollable_content(base))
}

/// Creates a `(TextFont, ModalHudBaseFont)` bundle pre-scaled by `inv_scale`.
#[must_use]
pub fn modal_hud_font(
    font: Handle<Font>,
    size_px: f32,
    inv_scale: f32,
) -> (TextFont, ModalHudBaseFont) {
    (
        TextFont {
            font: bevy::text::FontSource::Handle(font),
            font_size: bevy::text::FontSize::Px(size_px * inv_scale),
            ..default()
        },
        ModalHudBaseFont(size_px),
    )
}

pub(super) fn lib_node(base: Node, inv_scale: f32) -> (Node, LibraryBaseNode) {
    let scaled = scaled_node_px(&base, inv_scale);
    (scaled, LibraryBaseNode(base))
}

pub(super) fn lib_font(
    font: &Handle<Font>,
    size_px: f32,
    inv_scale: f32,
) -> (TextFont, LibraryBaseFont) {
    (
        TextFont {
            font: bevy::text::FontSource::Handle(font.clone()),
            font_size: bevy::text::FontSize::Px(size_px * inv_scale),
            ..default()
        },
        LibraryBaseFont(size_px),
    )
}

fn sync_scaled_node_metrics(
    target: &mut Mut<'_, Node>,
    base: &Node,
    scale: f32,
    preserve_top: bool,
) {
    let left = scale_val_px(base.left, scale);
    let right = scale_val_px(base.right, scale);
    let top = if preserve_top {
        target.top
    } else {
        scale_val_px(base.top, scale)
    };
    let bottom = scale_val_px(base.bottom, scale);
    let width = scale_val_px(base.width, scale);
    let height = scale_val_px(base.height, scale);
    let min_width = scale_val_px(base.min_width, scale);
    let min_height = scale_val_px(base.min_height, scale);
    let max_width = scale_val_px(base.max_width, scale);
    let max_height = scale_val_px(base.max_height, scale);
    let margin = scale_ui_rect(base.margin, scale);
    let padding = scale_ui_rect(base.padding, scale);
    let border = scale_ui_rect(base.border, scale);
    let row_gap = scale_val_px(base.row_gap, scale);
    let column_gap = scale_val_px(base.column_gap, scale);
    let border_radius = scale_border_radius(base.border_radius, scale);

    if target.left != left
        || target.right != right
        || target.top != top
        || target.bottom != bottom
        || target.width != width
        || target.height != height
        || target.min_width != min_width
        || target.min_height != min_height
        || target.max_width != max_width
        || target.max_height != max_height
        || target.margin != margin
        || target.padding != padding
        || target.border != border
        || target.row_gap != row_gap
        || target.column_gap != column_gap
        || target.border_radius != border_radius
    {
        target.left = left;
        target.right = right;
        target.top = top;
        target.bottom = bottom;
        target.width = width;
        target.height = height;
        target.min_width = min_width;
        target.min_height = min_height;
        target.max_width = max_width;
        target.max_height = max_height;
        target.margin = margin;
        target.padding = padding;
        target.border = border;
        target.row_gap = row_gap;
        target.column_gap = column_gap;
        target.border_radius = border_radius;
    }
}

type ModalHudAddedQuery<'w, 's> = Query<
    'w,
    's,
    (),
    Or<(
        Added<ModalHudBaseNode>,
        Added<ModalHudBaseFont>,
        Added<LibraryScrollBaseHeight>,
    )>,
>;

/// Cached inverse HUD scale and viewport width for zero-idle-churn shared modal rescaling.
#[derive(Debug, Default, Clone, Copy)]
pub struct ModalHudScaleCache {
    last_inv_scale: f32,
    last_viewport_w: f32,
}

type ModalHudNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static ModalHudBaseNode,
        Has<crate::ui::top_panel::ExportSettingsModalWindow>,
    ),
>;

type ModalHudViewportInputs<'w, 's> = (
    Option<Res<'w, UiScale>>,
    Query<'w, 's, &'static Window, With<PrimaryWindow>>,
);

/// Keeps shared [`ModalHudBaseNode`] and [`ModalHudBaseFont`] overlays zoom-invariant across `UiScale`,
/// skipping idle frames when scale, viewport width, and overlay hierarchy are unchanged.
pub fn sync_modal_hud_scale(
    (ui_scale, window_q): ModalHudViewportInputs,
    added_q: ModalHudAddedQuery,
    dialog_q: Query<(), With<LibraryBrowserWindow>>,
    mut node_q: ModalHudNodeQuery,
    mut font_q: Query<(&mut TextFont, &ModalHudBaseFont)>,
    mut scroll_q: LibraryScrollQuery,
    mut cache: Local<ModalHudScaleCache>,
) {
    let has_standalone_scroll = dialog_q.is_empty() && !scroll_q.is_empty();
    if node_q.is_empty() && font_q.is_empty() && !has_standalone_scroll {
        return;
    }
    let inv_scale = inverse_hud_scale(ui_scale.as_deref());
    let viewport_w = window_q
        .iter()
        .next()
        .map_or(DEFAULT_VIEWPORT_SIZE.x, |w| w.width().max(1.0));
    if (inv_scale - cache.last_inv_scale).abs() <= SCALE_SYNC_EPS
        && (viewport_w - cache.last_viewport_w).abs() <= SCALE_SYNC_EPS
        && added_q.is_empty()
    {
        return;
    }
    cache.last_inv_scale = inv_scale;
    cache.last_viewport_w = viewport_w;

    let clamped_export_w =
        crate::ui::top_panel::export_modal_width_for_viewport(viewport_w) * inv_scale;
    for (mut node, base, is_export_win) in &mut node_q {
        sync_scaled_node_metrics(&mut node, &base.node, inv_scale, base.preserve_top);
        if is_export_win && node.width != Val::Px(clamped_export_w) {
            node.width = Val::Px(clamped_export_w);
        }
    }
    for (mut font, base) in &mut font_q {
        let target = bevy::text::FontSize::Px(base.0 * inv_scale);
        if font.font_size != target {
            font.font_size = target;
        }
    }
    if has_standalone_scroll {
        for (mut scroll, base_h) in &mut scroll_q {
            let target_h = Some(base_h.0 * inv_scale);
            if scroll.content_height != target_h {
                scroll.content_height = target_h;
            }
        }
    }
}

type LibraryAddedFilter = Or<(
    Added<LibraryBaseNode>,
    Added<LibraryBaseFont>,
    Added<LibraryBrowserWindow>,
    Changed<LibraryScrollBaseHeight>,
)>;

#[cfg(feature = "std")]
type GridCardMarker = super::LibraryGridCard;
#[cfg(not(feature = "std"))]
type GridCardMarker = LibraryPresetItem;

type LibraryChildNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static LibraryBaseNode,
        Has<GridCardMarker>,
    ),
    Without<LibraryBrowserWindow>,
>;

type LibraryScrollQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ScrollContainer,
        &'static LibraryScrollBaseHeight,
    ),
    With<LibraryPresetsScrollArea>,
>;

const EXPANDED_BROWSER_MAX_WIDTH: f32 = 1380.0;
const EXPANDED_BROWSER_MAX_HEIGHT: f32 = 920.0;
const EXPANDED_CARD_MAX_WIDTH: f32 = 440.0;
const TOP_BAR_CLEARANCE_MIN_VIEWPORT_H: f32 = 560.0;
const TOP_BAR_VERTICAL_INSET_PX: f32 = 144.0;
const TOP_BAR_MIN_DIALOG_HEIGHT_PX: f32 = 360.0;

/// Keeps `LibraryBrowserModal` zoom-invariant and clamped cleanly within `92% × 88%` of the
/// viewport across `1280×720`, `1600×900`, and `1920×1080` at any `UiScale` in `0.20x..5.0x`.
pub fn sync_library_browser_hud_scale(
    (ui_scale, size_state): (Option<Res<UiScale>>, Option<Res<super::LibrarySizeState>>),
    window_q: Query<&Window, With<PrimaryWindow>>,
    added_q: Query<(), LibraryAddedFilter>,
    mut dialog_q: Query<(&mut Node, &LibraryBaseNode), With<LibraryBrowserWindow>>,
    (mut child_q, mut scroll_q): (LibraryChildNodeQuery, LibraryScrollQuery),
    mut font_q: Query<(&mut TextFont, &LibraryBaseFont)>,
    mut state: Local<LibraryHudScaleState>,
) {
    if dialog_q.is_empty() {
        return;
    }

    let expanded = size_state.as_deref().is_some_and(|s| s.expanded);
    let clamped = ui_scale.map_or(1.0, |s| s.0.clamp(MIN_MODAL_UI_SCALE, MAX_MODAL_UI_SCALE));
    let viewport = window_q.iter().next().map_or(DEFAULT_VIEWPORT_SIZE, |w| {
        Vec2::new(w.width().max(1.0), w.height().max(1.0))
    });

    let metrics_changed = (clamped - state.last_scale).abs() > SCALE_SYNC_EPS
        || (viewport - state.last_viewport).length_squared() > SCALE_SYNC_EPS
        || expanded != state.last_expanded;
    if !metrics_changed && added_q.is_empty() {
        return;
    }

    let prev_inv = if state.last_scale > 0.0 {
        1.0 / state.last_scale
    } else {
        1.0
    };
    state.last_scale = clamped;
    state.last_viewport = viewport;
    state.last_expanded = expanded;

    let inv_scale = 1.0 / clamped;
    let is_mobile = viewport.x < MOBILE_BROWSER_BREAKPOINT_W_PX;
    let width_ratio = if expanded || is_mobile {
        MOBILE_BROWSER_WIDTH_RATIO
    } else {
        BROWSER_VIEWPORT_WIDTH_RATIO
    };
    let height_ratio = if expanded {
        0.92
    } else {
        BROWSER_VIEWPORT_HEIGHT_RATIO
    };
    let eff_padding = if is_mobile {
        MOBILE_BROWSER_PADDING_PX
    } else {
        BROWSER_PADDING
    };
    let cols = if viewport.x < SINGLE_COL_BREAKPOINT_W_PX {
        ONE_GRID_COLUMN
    } else if is_mobile {
        TWO_GRID_COLUMNS
    } else {
        GRID_COLUMNS
    };

    let max_w = if expanded {
        EXPANDED_BROWSER_MAX_WIDTH
    } else {
        BROWSER_WINDOW_WIDTH
    };
    let max_h = if expanded {
        EXPANDED_BROWSER_MAX_HEIGHT
    } else {
        BROWSER_MAX_SCREEN_HEIGHT
    };
    let dialog_screen_w = max_w.min(viewport.x * width_ratio);
    let top_bar_clearance_h = if !expanded && viewport.y >= TOP_BAR_CLEARANCE_MIN_VIEWPORT_H {
        (viewport.y - TOP_BAR_VERTICAL_INSET_PX).max(TOP_BAR_MIN_DIALOG_HEIGHT_PX)
    } else {
        viewport.y * height_ratio
    };
    let dialog_screen_h = (viewport.y * height_ratio)
        .min(top_bar_clearance_h)
        .min(max_h);

    let inner_grid_w = (dialog_screen_w
        - eff_padding * 2.0
        - GRID_PAD_X * 2.0
        - GRID_GAP * ((cols - 1) as f32)
        - GRID_ROUNDING_SLACK_PX)
        .max(MIN_CARD_SCREEN_WIDTH);
    let max_card_w = if expanded {
        EXPANDED_CARD_MAX_WIDTH
    } else {
        CARD_WIDTH
    };
    let card_screen_w = if cols == ONE_GRID_COLUMN {
        inner_grid_w
    } else {
        (inner_grid_w / cols as f32).clamp(MIN_CARD_SCREEN_WIDTH, max_card_w)
    };

    for (mut node, base) in &mut dialog_q {
        sync_scaled_node_metrics(&mut node, &base.0, inv_scale, false);
        let target_w = Val::Px(dialog_screen_w * inv_scale);
        let target_h = Val::Px(dialog_screen_h * inv_scale);
        let target_max_w = Val::Px(viewport.x * width_ratio * inv_scale);
        let target_max_h = Val::Px(viewport.y * height_ratio * inv_scale);
        let target_pad = UiRect::all(Val::Px(eff_padding * inv_scale));
        if node.width != target_w
            || node.height != target_h
            || node.max_width != target_max_w
            || node.max_height != target_max_h
            || node.padding != target_pad
        {
            node.width = target_w;
            node.height = target_h;
            node.max_width = target_max_w;
            node.max_height = target_max_h;
            node.padding = target_pad;
        }
    }

    let mut visible_card_count = 0usize;
    for (mut node, base, is_card) in &mut child_q {
        let preserve_top =
            !is_card && base.0.position_type == PositionType::Absolute && node.top != Val::Px(0.0);
        sync_scaled_node_metrics(&mut node, &base.0, inv_scale, preserve_top);
        if is_card {
            if node.display != Display::None {
                visible_card_count += 1;
            }
            let target_card_w = Val::Px(card_screen_w * inv_scale);
            if node.width != target_card_w {
                node.width = target_card_w;
            }
        }
    }

    for (mut scroll, base_h) in &mut scroll_q {
        let unscaled_h = if cols == GRID_COLUMNS {
            base_h.0
        } else {
            presets_grid_content_height_for_cols(visible_card_count, cols)
        };
        let target_content_h = unscaled_h * inv_scale;
        if scroll.content_height != Some(target_content_h) {
            scroll.content_height = Some(target_content_h);
        }
        if metrics_changed && prev_inv > 0.0 && scroll.scroll_offset != 0.0 {
            scroll.scroll_offset *= inv_scale / prev_inv;
        }
    }

    let font_mult = if expanded { 1.16 } else { 1.0 };
    for (mut font, base) in &mut font_q {
        let target_size = bevy::text::FontSize::Px(base.0 * font_mult * inv_scale);
        if font.font_size != target_size {
            font.font_size = target_size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_inverse_hud_scale_clamps_bounds() {
        assert!((inverse_hud_scale(None) - 1.0).abs() < 1e-6);
        assert!((inverse_hud_scale(Some(&UiScale(2.0))) - 0.5).abs() < 1e-6);
        assert!((inverse_hud_scale(Some(&UiScale(0.5))) - 2.0).abs() < 1e-6);
        assert!((inverse_hud_scale(Some(&UiScale(0.01))) - 5.0).abs() < 1e-6);
        assert!((inverse_hud_scale(Some(&UiScale(10.0))) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn test_sync_modal_hud_scale_preserves_scroll_content_top() {
        let mut app = App::new();
        app.insert_resource(UiScale(2.0)).add_systems(
            Update,
            (sync_modal_hud_scale, sync_library_browser_hud_scale),
        );

        let scrolled = app
            .world_mut()
            .spawn(modal_hud_scroll_content(
                Node {
                    top: Val::Px(0.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    ..default()
                },
                1.0,
            ))
            .id();
        app.world_mut()
            .get_mut::<Node>(scrolled)
            .expect("scrolled Node")
            .top = Val::Px(-120.0);

        app.world_mut()
            .spawn((lib_node(Node::default(), 1.0), LibraryBrowserWindow));

        let scroll_area = app
            .world_mut()
            .spawn((
                ScrollContainer {
                    content_height: Some(600.0),
                    ..default()
                },
                LibraryScrollBaseHeight(600.0),
                LibraryPresetsScrollArea,
            ))
            .id();

        app.update();

        let node = app.world().get::<Node>(scrolled).expect("scrolled Node");
        assert_eq!(
            node.top,
            Val::Px(-120.0),
            "Scrollable modal content top offset must be preserved across HUD rescale"
        );
        assert_eq!(node.padding, UiRect::all(Val::Px(5.0)));

        let scroll = app
            .world()
            .get::<ScrollContainer>(scroll_area)
            .expect("ScrollContainer");
        assert_eq!(scroll.content_height, Some(300.0));
    }
}
