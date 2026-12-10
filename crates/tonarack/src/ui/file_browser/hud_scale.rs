//! Inverse-`UiScale` HUD scaling for the `FileBrowserPanel` sidebar across `0.20x..5.0x`.

use bevy::{prelude::*, window::PrimaryWindow};

use super::{
    FILE_BROWSER_MAX_WIDTH_PX, FILE_BROWSER_MIN_WIDTH_PX, FILE_BROWSER_PANEL_WIDTH,
    FileBrowserPanel, FileBrowserState,
};

/// Minimum allowed `UiScale` factor.
const MIN_BROWSER_UI_SCALE: f32 = 0.20;
/// Maximum allowed `UiScale` factor.
const MAX_BROWSER_UI_SCALE: f32 = 5.0;
/// Maximum viewport width below which `FileBrowserPanel` docks below `TopPanel` so mobile/compact
/// screens keep the transport & tool bar unobstructed.
pub(super) const TOP_BAR_CLEARANCE_VIEWPORT_WIDTH: f32 = 1060.0;
/// Viewport width below which `TopPanel` wraps into full-thumb touch rows (`144 px` clearance).
pub(super) const TWO_ROW_TOP_BAR_VIEWPORT_WIDTH: f32 = 700.0;
/// Top offset (logical screen px) reserving space for single-row `TopPanel` on compact displays.
pub(super) const COMPACT_TOP_BAR_OFFSET_PX: f32 = 58.0;
/// Approximate unscaled single-row width of `TopPanel` + right margin for desktop collision avoidance.
pub(super) const TOP_BAR_COLLISION_WIDTH_PX: f32 = 768.0;
/// Top offset (logical screen px) reserving space for the 2-row balanced `TopPanel` on portrait phones.
pub const PORTRAIT_TOP_BAR_OFFSET_PX: f32 = 104.0;
/// Horizontal & bottom inset (logical px) when `FileBrowserPanel` floats as a mobile portrait sheet.
const PORTRAIT_SHEET_INSET_PX: f32 = 8.0;
/// Rounded corner radius (logical px) of the mobile portrait `Files` floating sheet.
const PORTRAIT_SHEET_RADIUS_PX: f32 = 7.0;
/// Guaranteed canvas sliver left visible beside the `Files` drawer on narrow mobile screens.
const MIN_CANVAS_SLIVER_PX: f32 = 52.0;
/// Fallback window width in headless tests without a `PrimaryWindow`.
const DEFAULT_VIEWPORT_WIDTH: f32 = 1600.0;
/// Threshold guarding redundant scale updates.
const SCALE_UPDATE_EPS: f32 = 1e-4;
/// Baseline width of the `TextInput` caret inside the File Browser search bar.
const SEARCH_CURSOR_BASE_WIDTH_PX: f32 = 2.0;

/// Baseline (`UiScale == 1.0`) `Node` layout for zoom-invariant File Browser widgets.
#[derive(Component, Debug, Clone)]
pub struct FileBrowserBaseNode(pub Node);

/// Baseline (`UiScale == 1.0`) font size in logical pixels for zoom-invariant File Browser text.
#[derive(Component, Debug, Clone, Copy)]
pub struct FileBrowserBaseFont(pub f32);

/// Cached `(clamped_scale, viewport_width, desired_width, top_inset)` for zero-idle-churn File Browser scaling.
#[derive(Debug, Default)]
pub struct FileBrowserHudScaleState {
    last_scale: f32,
    last_viewport_width: f32,
    last_desired_width: f32,
    last_top_inset: f32,
}

pub(super) fn fb_node(node: Node) -> (Node, FileBrowserBaseNode) {
    let base = FileBrowserBaseNode(node.clone());
    (node, base)
}

pub(super) fn fb_font(font: &Handle<Font>, size_px: f32) -> (TextFont, FileBrowserBaseFont) {
    (
        TextFont {
            font: bevy::text::FontSource::Handle(font.clone()),
            font_size: bevy::text::FontSize::Px(size_px),
            ..default()
        },
        FileBrowserBaseFont(size_px),
    )
}

const fn scale_val_px(val: Val, scale: f32) -> Val {
    match val {
        Val::Px(v) => Val::Px(v * scale),
        other => other,
    }
}

const fn scale_ui_rect(rect: UiRect, scale: f32) -> UiRect {
    UiRect {
        left: scale_val_px(rect.left, scale),
        right: scale_val_px(rect.right, scale),
        top: scale_val_px(rect.top, scale),
        bottom: scale_val_px(rect.bottom, scale),
    }
}

const fn scale_corner_radius(corner: bevy::ui::CornerRadius, scale: f32) -> bevy::ui::CornerRadius {
    bevy::ui::CornerRadius {
        x: scale_val_px(corner.x, scale),
        y: scale_val_px(corner.y, scale),
    }
}

const fn scale_border_radius(radius: BorderRadius, scale: f32) -> BorderRadius {
    BorderRadius {
        top_left: scale_corner_radius(radius.top_left, scale),
        top_right: scale_corner_radius(radius.top_right, scale),
        bottom_right: scale_corner_radius(radius.bottom_right, scale),
        bottom_left: scale_corner_radius(radius.bottom_left, scale),
    }
}

fn sync_scaled_node(target: &mut Mut<'_, Node>, base: &Node, scale: f32, preserve_top: bool) {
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

type FileBrowserAddedFilter = Or<(
    Added<FileBrowserBaseNode>,
    Added<FileBrowserBaseFont>,
    Added<vut::widgets::text_input::TextInputState>,
)>;
type FileBrowserAddedQuery<'w, 's> = Query<'w, 's, (), FileBrowserAddedFilter>;
type FileBrowserPanelQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Node,
        &'static FileBrowserBaseNode,
        &'static FileBrowserState,
    ),
    With<FileBrowserPanel>,
>;
type FileBrowserChildQuery<'w, 's> =
    Query<'w, 's, (&'static mut Node, &'static FileBrowserBaseNode), Without<FileBrowserPanel>>;
type FileBrowserCursorQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<vut::widgets::text_input::TextInputCursorMarker>,
        Without<FileBrowserBaseNode>,
        Without<FileBrowserPanel>,
        Without<vut::widgets::text_input::TextInputState>,
    ),
>;
type FileBrowserNodeQueries<'w, 's> = (
    FileBrowserPanelQuery<'w, 's>,
    FileBrowserChildQuery<'w, 's>,
    FileBrowserCursorQuery<'w, 's>,
);
type UntaggedInputNodeQuery<'w, 's> = Query<
    'w,
    's,
    &'static Node,
    (
        With<vut::widgets::text_input::TextInputState>,
        Without<FileBrowserBaseNode>,
        Without<FileBrowserPanel>,
    ),
>;
type UntaggedFontQuery<'w, 's> = Query<'w, 's, &'static TextFont, Without<FileBrowserBaseFont>>;
type FileBrowserFontQueries<'w, 's> = (
    Query<'w, 's, (&'static mut TextFont, &'static FileBrowserBaseFont)>,
    UntaggedFontQuery<'w, 's>,
);
type FileBrowserUntaggedQueries<'w, 's> = (
    UntaggedInputNodeQuery<'w, 's>,
    Query<'w, 's, &'static Children>,
);

fn tag_file_browser_descendants_recursive(
    entity: Entity,
    children_q: &Query<&Children>,
    untagged_inputs: &UntaggedInputNodeQuery,
    untagged_fonts: &UntaggedFontQuery,
    cursor_q: &mut FileBrowserCursorQuery,
    commands: &mut Commands,
    inv_scale: f32,
) {
    if let Ok(input_node) = untagged_inputs.get(entity) {
        let base_node = input_node.clone();
        let base_for_apply = base_node.clone();
        commands
            .entity(entity)
            .insert(FileBrowserBaseNode(base_node))
            .entry::<Node>()
            .and_modify(move |mut node| {
                sync_scaled_node(&mut node, &base_for_apply, inv_scale, false);
            });
    }
    if let Ok(tf) = untagged_fonts.get(entity)
        && let bevy::text::FontSize::Px(base_px) = tf.font_size
    {
        let scaled_px = base_px * inv_scale;
        commands
            .entity(entity)
            .insert(FileBrowserBaseFont(base_px))
            .entry::<TextFont>()
            .and_modify(move |mut font| {
                font.font_size = bevy::text::FontSize::Px(scaled_px);
            });
    }
    if let Ok(mut cursor_node) = cursor_q.get_mut(entity) {
        let target_w = Val::Px(SEARCH_CURSOR_BASE_WIDTH_PX * inv_scale);
        if cursor_node.width != target_w {
            cursor_node.width = target_w;
        }
    }
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            tag_file_browser_descendants_recursive(
                child,
                children_q,
                untagged_inputs,
                untagged_fonts,
                cursor_q,
                commands,
                inv_scale,
            );
        }
    }
}

fn scale_descendant_cursors_recursive(
    entity: Entity,
    children_q: &Query<&Children>,
    cursor_q: &mut FileBrowserCursorQuery,
    inv_scale: f32,
) {
    if let Ok(mut cursor_node) = cursor_q.get_mut(entity) {
        let target_w = Val::Px(SEARCH_CURSOR_BASE_WIDTH_PX * inv_scale);
        if cursor_node.width != target_w {
            cursor_node.width = target_w;
        }
    }
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            scale_descendant_cursors_recursive(child, children_q, cursor_q, inv_scale);
        }
    }
}

/// Clamps a desired `FileBrowserPanel` width in logical pixels against both the configured
/// `[FILE_BROWSER_MIN_WIDTH_PX, FILE_BROWSER_MAX_WIDTH_PX]` drag bounds and the current window width.
#[must_use]
pub fn clamp_file_browser_screen_width(desired_px: f32, viewport_width: f32) -> f32 {
    let safe_vp = if viewport_width.is_finite() && viewport_width > 0.0 {
        viewport_width
    } else {
        DEFAULT_VIEWPORT_WIDTH
    };
    let max_for_vp = (safe_vp - MIN_CANVAS_SLIVER_PX).clamp(160.0, FILE_BROWSER_MAX_WIDTH_PX);
    let min_for_vp = FILE_BROWSER_MIN_WIDTH_PX.min(max_for_vp);
    let safe_desired = if desired_px.is_finite() {
        desired_px
    } else {
        FILE_BROWSER_PANEL_WIDTH
    };
    safe_desired.clamp(min_for_vp, max_for_vp)
}

/// Returns the default effective screen-space width of `FileBrowserPanel` for `viewport_width`.
#[must_use]
pub fn effective_file_browser_screen_width(viewport_width: f32) -> f32 {
    clamp_file_browser_screen_width(FILE_BROWSER_PANEL_WIDTH, viewport_width)
}

type FileBrowserViewportParams<'w, 's> = (
    Option<Res<'w, UiScale>>,
    Option<Res<'w, crate::ui::android_ux::MobileSafeInsets>>,
    Query<'w, 's, &'static Window, With<PrimaryWindow>>,
);

/// Scales `FileBrowserPanel` and all children (including `vut::TextInput` placeholder/text/node)
/// inversely with `UiScale` so it never overflows at high zoom or shrinks at overview zoom.
pub fn sync_file_browser_hud_scale(
    mut commands: Commands,
    (ui_scale, safe_insets, window_q): FileBrowserViewportParams,
    added_q: FileBrowserAddedQuery,
    (mut panel_q, mut child_q, mut cursor_q): FileBrowserNodeQueries,
    (mut font_q, untagged_fonts): FileBrowserFontQueries,
    (untagged_inputs, children_q): FileBrowserUntaggedQueries,
    mut state: Local<FileBrowserHudScaleState>,
) {
    let any_visible = panel_q
        .iter()
        .any(|(_, n, _, _)| n.display != Display::None);
    let newly_added = !added_q.is_empty();
    if !any_visible && !newly_added {
        return;
    }

    let clamped = ui_scale.map_or(1.0, |s| {
        s.0.clamp(MIN_BROWSER_UI_SCALE, MAX_BROWSER_UI_SCALE)
    });
    let top_inset_dp = safe_insets.as_deref().map_or(0.0, |i| i.top_dp);
    let viewport_w = window_q
        .iter()
        .next()
        .map_or(DEFAULT_VIEWPORT_WIDTH, |w| w.width().max(1.0));
    let desired_w = panel_q
        .iter()
        .next()
        .map_or(FILE_BROWSER_PANEL_WIDTH, |(_, _, _, fb_state)| {
            fb_state.desired_width_px
        });

    let metrics_changed = (clamped - state.last_scale).abs() > SCALE_UPDATE_EPS
        || (viewport_w - state.last_viewport_width).abs() > SCALE_UPDATE_EPS
        || (desired_w - state.last_desired_width).abs() > SCALE_UPDATE_EPS
        || (top_inset_dp - state.last_top_inset).abs() > SCALE_UPDATE_EPS;
    if !metrics_changed && !newly_added {
        return;
    }
    state.last_scale = clamped;
    state.last_viewport_width = viewport_w;
    state.last_desired_width = desired_w;
    state.last_top_inset = top_inset_dp;

    let inv_scale = 1.0 / clamped;
    let is_portrait_sheet = viewport_w < TWO_ROW_TOP_BAR_VIEWPORT_WIDTH;
    let screen_w = if is_portrait_sheet {
        (viewport_w - PORTRAIT_SHEET_INSET_PX * 2.0).max(180.0)
    } else {
        clamp_file_browser_screen_width(desired_w, viewport_w)
    };
    let docks_below_topbar = viewport_w < TOP_BAR_CLEARANCE_VIEWPORT_WIDTH
        || (screen_w + TOP_BAR_COLLISION_WIDTH_PX) > viewport_w;

    for (panel_entity, mut node, base, _) in &mut panel_q {
        sync_scaled_node(&mut node, &base.0, inv_scale, false);
        let target_left = if is_portrait_sheet {
            Val::Px(PORTRAIT_SHEET_INSET_PX * inv_scale)
        } else {
            Val::Px(0.0)
        };
        let target_w = Val::Px(screen_w * inv_scale);
        if node.left != target_left {
            node.left = target_left;
        }
        if node.width != target_w {
            node.width = target_w;
        }
        let target_top = if is_portrait_sheet {
            Val::Px((PORTRAIT_TOP_BAR_OFFSET_PX + top_inset_dp) * inv_scale)
        } else if docks_below_topbar {
            Val::Px((COMPACT_TOP_BAR_OFFSET_PX + top_inset_dp) * inv_scale)
        } else {
            Val::Px(top_inset_dp * inv_scale)
        };
        let (target_bottom, target_height) = if is_portrait_sheet {
            (Val::Px(PORTRAIT_SHEET_INSET_PX * inv_scale), Val::Auto)
        } else if docks_below_topbar {
            (Val::Px(0.0), Val::Auto)
        } else {
            (Val::Auto, Val::Percent(100.0))
        };
        if node.top != target_top {
            node.top = target_top;
        }
        if node.bottom != target_bottom {
            node.bottom = target_bottom;
        }
        if node.height != target_height {
            node.height = target_height;
        }
        if is_portrait_sheet {
            node.border = UiRect::all(Val::Px(1.5 * inv_scale));
            node.border_radius = BorderRadius::all(Val::Px(PORTRAIT_SHEET_RADIUS_PX * inv_scale));
        }
        if newly_added {
            tag_file_browser_descendants_recursive(
                panel_entity,
                &children_q,
                &untagged_inputs,
                &untagged_fonts,
                &mut cursor_q,
                &mut commands,
                inv_scale,
            );
        } else {
            scale_descendant_cursors_recursive(panel_entity, &children_q, &mut cursor_q, inv_scale);
        }
    }

    for (mut node, base) in &mut child_q {
        let preserve_scroll_top =
            base.0.position_type == PositionType::Absolute && node.top != Val::Px(0.0);
        sync_scaled_node(&mut node, &base.0, inv_scale, preserve_scroll_top);
    }

    for (mut font, base) in &mut font_q {
        let target = bevy::text::FontSize::Px(base.0 * inv_scale);
        if font.font_size != target {
            font.font_size = target;
        }
    }
}
