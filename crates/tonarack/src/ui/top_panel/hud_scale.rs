//! Inverse-`UiScale` HUD scaling and offline render progress synchronization for `TopPanel`.

use bevy::prelude::*;
use vut::Interaction;

use super::{ICON_BUTTON_RADIUS_PX, RenderProgressText};
use crate::ui::theme::Theme;

/// Minimum zoom scale clamped during `TopPanel` inverse HUD scaling.
const MIN_HUD_UI_SCALE: f32 = 0.20;
/// Maximum zoom scale clamped during `TopPanel` inverse HUD scaling.
const MAX_HUD_UI_SCALE: f32 = 5.0;
/// Epsilon for detecting `UiScale` changes.
const UI_SCALE_CHANGE_EPS: f32 = 1e-5;
/// Right margin applied to `RenderProgressText` while active.
const RENDER_PROGRESS_RIGHT_MARGIN_PX: f32 = 12.0;
/// Cassette width/height spawned when offline bounce finishes.
const CASSETTE_WIDTH_PX: f32 = 100.0;
const CASSETTE_HEIGHT_PX: f32 = 60.0;
const CASSETTE_TOP_MARGIN_PX: f32 = 10.0;
const PERCENT_SCALE: f32 = 100.0;

#[derive(Component, Debug)]
pub struct OfflineRenderTask {
    pub receiver: crossbeam_channel::Receiver<f32>,
    pub task: bevy::tasks::Task<()>,
}

#[derive(Component, Debug)]
pub struct SpawnCassetteOnComplete {
    pub parent: Entity,
}

/// Baseline (`UiScale == 1.0`) `Node` metrics for zoom-invariant `TopPanel` HUD elements.
#[derive(Component, Debug, Clone)]
pub struct TopPanelBaseNode(pub Node);

impl TopPanelBaseNode {
    #[must_use]
    pub fn square(size_px: f32) -> Self {
        Self(Node {
            width: Val::Px(size_px),
            height: Val::Px(size_px),
            flex_shrink: 0.0,
            ..default()
        })
    }
}

/// Baseline (`UiScale == 1.0`) pixel font size for zoom-invariant `TopPanel` HUD text.
#[derive(Component, Debug, Clone, Copy)]
pub struct TopPanelBaseFont(pub f32);

pub(super) fn top_panel_node(node: Node) -> (Node, TopPanelBaseNode) {
    let base = TopPanelBaseNode(node.clone());
    (node, base)
}

pub(super) fn top_panel_font(font: &Handle<Font>, size_px: f32) -> (TextFont, TopPanelBaseFont) {
    (
        TextFont {
            font: bevy::text::FontSource::Handle(font.clone()),
            font_size: bevy::text::FontSize::Px(size_px),
            ..Default::default()
        },
        TopPanelBaseFont(size_px),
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

fn sync_scaled_node_px(target: &mut Mut<'_, Node>, base: &Node, scale: f32) {
    let left = scale_val_px(base.left, scale);
    let right = scale_val_px(base.right, scale);
    let top = scale_val_px(base.top, scale);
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

type TopPanelAddedQuery<'w, 's> =
    Query<'w, 's, (), Or<(Added<TopPanelBaseNode>, Added<TopPanelBaseFont>)>>;

/// Default desktop logical width assumed when no `PrimaryWindow` is mounted (headless unit tests).
const DEFAULT_TOP_PANEL_VIEWPORT_W: f32 = 1600.0;
/// Unscaled single-row horizontal width of `TopPanel` (labeled icon keycaps + beat & BPM readouts).
const TOP_PANEL_BASE_WIDTH_PX: f32 = 740.0;
/// Narrow portrait viewport threshold below which `TopPanel` wraps into 2 full-size touch rows.
const TOP_PANEL_WRAP_PORTRAIT_MAX_W_PX: f32 = 700.0;
/// Minimum horizontal margin preserved on narrow mobile portrait screens (`4 px` each side).
const TOP_PANEL_MOBILE_MARGIN_PX: f32 = 8.0;
/// Tight top offset and inner padding on wrapped mobile portrait screens to maximize canvas/keybed height.
const PORTRAIT_TOP_OFFSET_PX: f32 = 4.0;
const PORTRAIT_PAD_X_PX: f32 = 4.0;
const PORTRAIT_PAD_Y_PX: f32 = 4.0;
const PORTRAIT_ROW_GAP_PX: f32 = 3.0;
const PORTRAIT_COL_GAP_PX: f32 = 3.0;
/// Floor on single-row tablet/landscape fit factor so buttons stay comfortably tappable (`>= 33 px`).
const MIN_TOP_PANEL_MOBILE_FIT: f32 = 0.88;
/// Natural horizontal width of the wider row in 2-row wrapped mobile portrait mode so `390 px` phones render at `1.0x`.
const PORTRAIT_TWO_ROW_BASE_WIDTH_PX: f32 = 356.0;
/// Maximum scale factor for 2-row wrapped mobile portrait mode (full `1.0x` crisp touch targets).
const PORTRAIT_TWO_ROW_TOUCH_SCALE: f32 = 1.0;
/// Minimum scale factor for 2-row wrapped mobile portrait mode so narrow phones never clip `Guide`.
const MIN_PORTRAIT_TWO_ROW_FIT: f32 = 0.38;
/// Minimum width floor for wrapped portrait `TopPanel` container.
const MIN_PORTRAIT_WRAP_WIDTH_PX: f32 = 160.0;
/// Half-multiplier for centering `TopPanel` horizontally on narrow portrait screens.
const HALF_CENTER_FACTOR: f32 = 0.5;

/// Cached `(effective_scale, viewport_w, safe_insets)` state preventing redundant idle-frame HUD rescaling.
#[derive(Debug, Default)]
pub struct TopPanelScaleCache {
    last_effective_scale: f32,
    last_viewport_w: f32,
    last_safe_insets: crate::ui::android_ux::MobileSafeInsets,
}

type TopPanelScalableNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static TopPanelBaseNode,
        Has<super::TopPanel>,
        Has<super::TopPanelDivider>,
        Has<super::TopPanelRowGroup>,
        Has<super::TopPanelTransportGroup>,
        Has<super::TopPanelFlexButton>,
        Has<super::TopPanelTooltip>,
    ),
>;

/// Keeps `TopPanel` metrics and fonts zoom-invariant across `[0.20, 5.0]`, wrapping into two
/// generous touch-sized rows on narrow portrait phones and respecting display-cutout safe insets.
pub fn sync_top_panel_hud_scale(
    (ui_scale, safe_insets): (
        Option<Res<UiScale>>,
        Option<Res<crate::ui::android_ux::MobileSafeInsets>>,
    ),
    window_q: Query<&Window, With<bevy::window::PrimaryWindow>>,
    added_q: TopPanelAddedQuery,
    mut node_q: TopPanelScalableNodeQuery,
    mut font_q: Query<(&mut TextFont, &TopPanelBaseFont)>,
    mut cache: Local<TopPanelScaleCache>,
) {
    let clamped = ui_scale.map_or(1.0, |s| s.0.clamp(MIN_HUD_UI_SCALE, MAX_HUD_UI_SCALE));
    let insets = match safe_insets.as_deref() {
        Some(v) => *v,
        None => crate::ui::android_ux::MobileSafeInsets::default(),
    };
    let horiz_inset = insets.left_dp + insets.right_dp;
    let viewport_w = window_q
        .iter()
        .next()
        .map_or(DEFAULT_TOP_PANEL_VIEWPORT_W, Window::width);
    let usable_w = (viewport_w - horiz_inset).max(0.0);
    let wrap_portrait = viewport_w > 0.0 && usable_w < TOP_PANEL_WRAP_PORTRAIT_MAX_W_PX;
    let mobile_fit = if wrap_portrait {
        ((usable_w - TOP_PANEL_MOBILE_MARGIN_PX) / PORTRAIT_TWO_ROW_BASE_WIDTH_PX)
            .clamp(MIN_PORTRAIT_TWO_ROW_FIT, PORTRAIT_TWO_ROW_TOUCH_SCALE)
    } else if usable_w > 0.0 {
        ((usable_w - TOP_PANEL_MOBILE_MARGIN_PX) / TOP_PANEL_BASE_WIDTH_PX)
            .clamp(MIN_TOP_PANEL_MOBILE_FIT, 1.0)
    } else {
        1.0
    };
    let eff_scale = mobile_fit / clamped;
    if (eff_scale - cache.last_effective_scale).abs() <= UI_SCALE_CHANGE_EPS
        && (viewport_w - cache.last_viewport_w).abs() <= UI_SCALE_CHANGE_EPS
        && insets == cache.last_safe_insets
        && added_q.is_empty()
    {
        return;
    }
    cache.last_effective_scale = eff_scale;
    cache.last_viewport_w = viewport_w;
    cache.last_safe_insets = insets;

    let inv_scale = 1.0 / clamped;
    for (
        mut node,
        base,
        is_root,
        is_divider,
        is_row_group,
        is_transport_group,
        is_flex_btn,
        is_tooltip,
    ) in &mut node_q
    {
        sync_scaled_node_px(&mut node, &base.0, eff_scale);
        if is_tooltip {
            node.left = scale_val_px(base.0.left, inv_scale);
            node.right = scale_val_px(base.0.right, inv_scale);
            node.top = scale_val_px(base.0.top, inv_scale);
        }
        if is_divider {
            let target_display = if wrap_portrait {
                Display::None
            } else {
                Display::Flex
            };
            if node.display != target_display {
                node.display = target_display;
            }
        }
        if is_transport_group {
            node.flex_grow = if wrap_portrait { 1.0 } else { 0.0 };
            if wrap_portrait {
                node.column_gap = Val::Px(PORTRAIT_COL_GAP_PX * eff_scale);
            }
        }
        if is_flex_btn {
            if wrap_portrait {
                node.flex_grow = 1.0;
                node.width = Val::Auto;
                node.padding = UiRect::horizontal(Val::Px(2.0 * eff_scale));
            } else {
                node.flex_grow = base.0.flex_grow;
            }
        }
        if is_row_group {
            let (want_w, want_justify) = if wrap_portrait {
                (Val::Percent(100.0), JustifyContent::FlexStart)
            } else {
                (Val::Auto, JustifyContent::FlexStart)
            };
            if node.width != want_w || node.justify_content != want_justify {
                node.width = want_w;
                node.justify_content = want_justify;
            }
            if wrap_portrait {
                node.column_gap = Val::Px(PORTRAIT_COL_GAP_PX * eff_scale);
            }
        }
        if is_root {
            if wrap_portrait {
                let wrap_w =
                    (usable_w - TOP_PANEL_MOBILE_MARGIN_PX).max(MIN_PORTRAIT_WRAP_WIDTH_PX);
                let left_margin =
                    insets.left_dp + (usable_w - wrap_w).max(0.0) * HALF_CENTER_FACTOR;
                let right_margin =
                    insets.right_dp + (usable_w - wrap_w).max(0.0) * HALF_CENTER_FACTOR;
                let exact_w = Val::Px(wrap_w / clamped);
                node.flex_direction = FlexDirection::Column;
                node.top = Val::Px(PORTRAIT_TOP_OFFSET_PX * eff_scale + insets.top_dp / clamped);
                node.left = Val::Px(left_margin / clamped);
                node.right = Val::Px(right_margin / clamped);
                node.width = exact_w;
                node.max_width = exact_w;
                node.padding = UiRect::axes(
                    Val::Px(PORTRAIT_PAD_X_PX * eff_scale),
                    Val::Px(PORTRAIT_PAD_Y_PX * eff_scale),
                );
                node.row_gap = Val::Px(PORTRAIT_ROW_GAP_PX * eff_scale);
            } else {
                if insets.top_dp > 0.0
                    && let Val::Px(base_top) = base.0.top
                {
                    node.top = Val::Px(base_top * eff_scale + insets.top_dp / clamped);
                }
                node.flex_direction = FlexDirection::Row;
                node.left = Val::Auto;
                if insets.right_dp > 0.0
                    && let Val::Px(base_right) = base.0.right
                {
                    node.right = Val::Px(base_right * eff_scale + insets.right_dp / clamped);
                }
                node.width = Val::Auto;
                node.max_width = Val::Auto;
            }
        }
    }
    for (mut font, base) in &mut font_q {
        let target_size = bevy::text::FontSize::Px(base.0 * eff_scale);
        if font.font_size != target_size {
            font.font_size = target_size;
        }
    }
}

#[cfg(feature = "std")]
type ExternalRenderHandlerFilter = Or<(
    With<crate::audio::freeze::FrozenTask>,
    With<crate::audio::persistence::flatten::FlattenTask>,
    With<crate::audio::persistence::freeze::FreezeTrackTask>,
)>;

/// High-contrast warning color for rejection/error status toasts in `TopPanel`.
#[cfg(feature = "std")]
const STATUS_TOAST_WARNING_COLOR: Color = Color::srgb(0.98, 0.42, 0.38);

type RenderProgressTextQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Text,
        &'static mut Node,
        &'static mut TopPanelBaseNode,
        Option<&'static mut TextColor>,
    ),
    With<RenderProgressText>,
>;

/// Duration (seconds) that `"Render Complete"` remains visible on `TopPanel` before auto-hiding.
const RENDER_COMPLETE_DISPLAY_SECS: f64 = 2.5;

type RenderProgressTiming<'w, 's> = (
    Option<Res<'w, UiScale>>,
    Option<Res<'w, Time>>,
    Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
    Local<'s, Option<f64>>,
);

/// Polls active [`OfflineRenderTask`]s and auto-hides [`RenderProgressText`] cleanly after completion.
pub fn update_render_progress(
    mut commands: Commands,
    mut tasks: Query<(
        Entity,
        &mut OfflineRenderTask,
        Option<&SpawnCassetteOnComplete>,
    )>,
    #[cfg(feature = "std")] external_handlers: Query<(), ExternalRenderHandlerFilter>,
    mut text_q: RenderProgressTextQuery,
    (ui_scale, time, theme_mode, mut completed_at): RenderProgressTiming,
    #[cfg(feature = "std")] mut status_toast: Option<
        ResMut<crate::audio::persistence::PersistenceStatusToast>,
    >,
) {
    let now = time.as_deref().map_or(0.0, Time::elapsed_secs_f64);
    let inv_scale = 1.0 / ui_scale.map_or(1.0, |s| s.0.clamp(MIN_HUD_UI_SCALE, MAX_HUD_UI_SCALE));
    let info_color = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref())
        .palette()
        .ink_secondary;
    if tasks.is_empty() {
        #[cfg(feature = "std")]
        if let Some(ref mut toast) = status_toast
            && let Some((msg, started_at)) = toast.active.clone()
        {
            if now - started_at < crate::audio::persistence::STATUS_TOAST_DURATION_SECS {
                let want_color = match toast.severity {
                    crate::audio::persistence::StatusToastSeverity::Warning => {
                        STATUS_TOAST_WARNING_COLOR
                    }
                    crate::audio::persistence::StatusToastSeverity::Info => info_color,
                };
                for (mut text, mut node, mut base, color_opt) in &mut text_q {
                    if text.0 != msg {
                        text.0.clone_from(&msg);
                    }
                    if let Some(mut tc) = color_opt
                        && tc.0 != want_color
                    {
                        tc.0 = want_color;
                    }
                    set_render_progress_visible(&mut node, &mut base, true, inv_scale);
                }
                return;
            }
            toast.active = None;
            toast.severity = crate::audio::persistence::StatusToastSeverity::Info;
            for (mut text, mut node, mut base, color_opt) in &mut text_q {
                text.0.clear();
                if let Some(mut tc) = color_opt
                    && tc.0 != info_color
                {
                    tc.0 = info_color;
                }
                set_render_progress_visible(&mut node, &mut base, false, inv_scale);
            }
            return;
        }
        let expired = completed_at.is_some_and(|t| now - t >= RENDER_COMPLETE_DISPLAY_SECS);
        for (mut text, mut node, mut base, color_opt) in &mut text_q {
            if let Some(mut tc) = color_opt
                && tc.0 != info_color
            {
                tc.0 = info_color;
            }
            if expired && !text.0.is_empty() {
                text.0.clear();
                *completed_at = None;
            }
            if text.0.is_empty() && node.display != Display::None {
                node.display = Display::None;
                node.margin = UiRect::ZERO;
                base.0.display = Display::None;
                base.0.margin = UiRect::ZERO;
            }
        }
        return;
    }
    *completed_at = None;

    for (entity, mut render_task, spawn_cassette) in &mut tasks {
        let mut last_progress = None;
        while let Ok(progress) = render_task.receiver.try_recv() {
            last_progress = Some(progress);
        }

        if let Some((mut text, mut node, mut base, _)) = text_q.iter_mut().next()
            && let Some(p) = last_progress
        {
            let percent = (p * PERCENT_SCALE) as u32;
            let next = format!("Rendering: {percent}%");
            if text.0 != next {
                text.0 = next;
            }
            set_render_progress_visible(&mut node, &mut base, true, inv_scale);
        }

        #[cfg(feature = "std")]
        let has_external_handler = external_handlers.contains(entity);
        #[cfg(not(feature = "std"))]
        let has_external_handler = false;

        if has_external_handler {
            if render_task.task.is_finished()
                && let Some((mut text, mut node, mut base, _)) = text_q.iter_mut().next()
            {
                text.0 = "Render Complete".to_string();
                set_render_progress_visible(&mut node, &mut base, true, inv_scale);
            }
            continue;
        }

        if bevy::tasks::block_on(futures_lite::future::poll_once(&mut render_task.task)) == Some(())
        {
            commands.entity(entity).try_despawn();
            *completed_at = Some(now);
            if let Some((mut text, mut node, mut base, _)) = text_q.iter_mut().next() {
                text.0 = "Render Complete".to_string();
                set_render_progress_visible(&mut node, &mut base, true, inv_scale);
            }
            if let Some(spawn_cassette) = spawn_cassette {
                spawn_completed_cassette(&mut commands, spawn_cassette.parent);
            }
        }
    }
}

const fn set_render_progress_visible(
    node: &mut Node,
    base: &mut TopPanelBaseNode,
    visible: bool,
    inv_scale: f32,
) {
    let target_display = if visible {
        Display::Flex
    } else {
        Display::None
    };
    let base_margin = if visible {
        UiRect::right(Val::Px(RENDER_PROGRESS_RIGHT_MARGIN_PX))
    } else {
        UiRect::ZERO
    };
    base.0.display = target_display;
    base.0.margin = base_margin;
    node.display = target_display;
    node.margin = scale_ui_rect(base_margin, inv_scale);
}

fn spawn_completed_cassette(commands: &mut Commands, parent: Entity) {
    commands.entity(parent).with_children(|p| {
        p.spawn((
            Node {
                width: Val::Px(CASSETTE_WIDTH_PX),
                height: Val::Px(CASSETTE_HEIGHT_PX),
                margin: UiRect::top(Val::Px(CASSETTE_TOP_MARGIN_PX)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(Val::Px(ICON_BUTTON_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Theme::CASSETTE_BG),
            Interaction::default(),
        ))
        .observe(
            |_: On<bevy_picking::prelude::PointerClick>,
             #[cfg(target_arch = "wasm32")] last_export: Option<
                Res<crate::audio::persistence::LastWebExportCache>,
            >| {
                #[cfg(target_arch = "wasm32")]
                {
                    if let Some(cached) = last_export.as_deref().and_then(|c| c.last.as_ref()) {
                        crate::ui::file_dialog_web::trigger_web_binary_download(
                            &cached.filename,
                            cached.mime_type,
                            &cached.bytes,
                        );
                    } else {
                        warn!("No cached web audio bounce available to download from Cassette");
                    }
                }
                #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("WAV File", &["wav"])
                    .set_file_name("master_bounce.wav")
                    .save_file()
                {
                    let temp_path = std::env::temp_dir().join("tona_export.wav");
                    if !temp_path.exists() {
                        warn!(
                            "Export file not found at {temp_path:?}. Please render/export first."
                        );
                        rfd::MessageDialog::new()
                            .set_title("Export Not Found")
                            .set_description(
                                "No rendered audio found. Please export/render your project first.",
                            )
                            .set_level(rfd::MessageLevel::Warning)
                            .show();
                    } else if let Err(e) = std::fs::copy(&temp_path, &path) {
                        error!("Failed to copy export file: {e}");
                    } else {
                        info!("File saved successfully to {path:?}");
                    }
                }
            },
        )
        .with_children(|cassette| {
            cassette.spawn((Text::new("Cassette"), TextColor(Theme::TEXT_DARK)));
        });
    });
}
