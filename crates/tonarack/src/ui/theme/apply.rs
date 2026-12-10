//! Zero-idle-cost reactive synchronization from [`WorkspaceThemeMode`] to every UI surface.

use bevy::prelude::*;

use super::{Theme, ThemePalette, WorkspaceThemeMode};
use crate::ui::widgets::{node::NodeHeaderAccent, svg_icons::SvgIcon};

/// Tolerance when matching known sRGB palette swatches across Light <-> Dark transitions.
const COLOR_MATCH_EPS: f32 = 0.022;
/// Minimum alpha threshold rejecting fully transparent nodes during palette remapping.
const MIN_VISIBLE_ALPHA: f32 = 0.02;

#[cfg(target_arch = "wasm32")]
const HTML_BG_LIGHT_CSS: &str = "#d7d8d5";
#[cfg(target_arch = "wasm32")]
const HTML_BG_DARK_CSS: &str = "#121110";

/// Synchronizes the host page `background-color` and `data-theme` attribute on `wasm32`.
#[cfg(target_arch = "wasm32")]
pub fn sync_html_theme_background(mode: WorkspaceThemeMode) {
    let css_bg = if mode.is_dark() {
        HTML_BG_DARK_CSS
    } else {
        HTML_BG_LIGHT_CSS
    };
    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
        if let Some(root) = doc.document_element()
            && let Err(err) = root.set_attribute("data-theme", mode.as_storage_str())
        {
            debug!("Theme data-theme sync skipped: {err:?}");
        }
        if let Some(body) = doc.body()
            && let Err(err) = body.set_attribute("style", &format!("background-color:{css_bg}"))
        {
            debug!("Theme body background sync skipped: {err:?}");
        }
    }
}

/// No-op host HTML synchronization on native desktop targets.
#[cfg(not(target_arch = "wasm32"))]
pub const fn sync_html_theme_background(_: WorkspaceThemeMode) {}

#[inline]
fn rgb_close(a: Color, b: Color) -> bool {
    let sa = a.to_srgba();
    let sb = b.to_srgba();
    (sa.red - sb.red).abs() <= COLOR_MATCH_EPS
        && (sa.green - sb.green).abs() <= COLOR_MATCH_EPS
        && (sa.blue - sb.blue).abs() <= COLOR_MATCH_EPS
}

#[inline]
fn rgba_close(a: Color, b: Color) -> bool {
    let sa = a.to_srgba();
    let sb = b.to_srgba();
    rgb_close(a, b) && (sa.alpha - sb.alpha).abs() <= 0.14
}

#[inline]
fn with_preserved_alpha(target: Color, orig: Color) -> Color {
    let st = target.to_srgba();
    let so = orig.to_srgba();
    let alpha = if (st.alpha - 1.0).abs() > 0.01 {
        st.alpha
    } else {
        so.alpha
    };
    Color::srgba(st.red, st.green, st.blue, alpha)
}

/// Remaps a surface/keycap [`BackgroundColor`] token from `src` to `dst`.
///
/// Leaves recessed OLED displays, encoder dials, white/black piano keys, and signal accents untouched.
#[must_use]
pub fn remap_surface_bg(color: Color, src: &ThemePalette, dst: &ThemePalette) -> Option<Color> {
    let s = color.to_srgba();
    if s.alpha < MIN_VISIBLE_ALPHA {
        return None;
    }
    if s.alpha < 0.99 {
        if rgba_close(color, src.modal_backdrop) {
            return Some(dst.modal_backdrop);
        }
        if rgba_close(color, src.minimap_node) {
            return Some(dst.minimap_node);
        }
        if rgba_close(color, src.group_frame_bg) {
            return Some(dst.group_frame_bg);
        }
        if rgba_close(color, src.group_header_bg) {
            return Some(dst.group_header_bg);
        }
        if rgba_close(color, src.top_bar_bg) {
            return Some(dst.top_bar_bg);
        }
        if rgba_close(color, src.minimap_bg) {
            return Some(dst.minimap_bg);
        }
        if rgba_close(color, src.top_bar_active_bg) {
            return Some(dst.top_bar_active_bg);
        }
    }
    // Preserve ivory-white piano keys (`PIANO_WHITE_REST_BG = 0.98, 0.98, 0.965`) and pure white.
    if s.red >= 0.965 && s.green >= 0.965 && s.blue >= 0.955 {
        return None;
    }
    let pairs: [(Color, Color); 12] = [
        (src.chassis_surface, dst.chassis_surface),
        (src.chassis_header, dst.chassis_header),
        (src.bypassed_surface, dst.bypassed_surface),
        (src.bypassed_header, dst.bypassed_header),
        (src.card_surface_bg, dst.card_surface_bg),
        (src.search_well_bg, dst.search_well_bg),
        (src.top_bar_btn_idle, dst.top_bar_btn_idle),
        (src.chassis_keycap, dst.chassis_keycap),
        (src.top_bar_btn_hover, dst.top_bar_btn_hover),
        (src.chassis_keycap_hover, dst.chassis_keycap_hover),
        (src.card_hover_bg, dst.card_hover_bg),
        (src.top_bar_btn_pressed, dst.top_bar_btn_pressed),
    ];
    let mut best_match: Option<(f32, Color)> = None;
    for (from_c, to_c) in pairs {
        if rgb_close(color, from_c) {
            let sf = from_c.to_srgba();
            let dist =
                (s.red - sf.red).abs() + (s.green - sf.green).abs() + (s.blue - sf.blue).abs();
            if best_match.is_none_or(|(best_d, _)| dist < best_d) {
                best_match = Some((dist, to_c));
            }
        }
    }
    best_match.map(|(_, to_c)| with_preserved_alpha(to_c, color))
}

/// Remaps a border token from `src` palette to `dst` palette while preserving category header
/// accents, selected node orange borders, and signal port rims.
#[must_use]
pub fn remap_border_color(color: Color, src: &ThemePalette, dst: &ThemePalette) -> Option<Color> {
    let s = color.to_srgba();
    if s.alpha < MIN_VISIBLE_ALPHA {
        return None;
    }
    if rgba_close(color, src.group_frame_border) {
        return Some(dst.group_frame_border);
    }
    let pairs: [(Color, Color); 4] = [
        (src.chassis_border, dst.chassis_border),
        (src.chassis_seam, dst.chassis_seam),
        (src.bypassed_border, dst.bypassed_border),
        (src.oled_border, dst.oled_border),
    ];
    let mut best_match: Option<(f32, Color)> = None;
    for (from_c, to_c) in pairs {
        if rgb_close(color, from_c) {
            let sf = from_c.to_srgba();
            let dist =
                (s.red - sf.red).abs() + (s.green - sf.green).abs() + (s.blue - sf.blue).abs();
            if best_match.is_none_or(|(best_d, _)| dist < best_d) {
                best_match = Some((dist, to_c));
            }
        }
    }
    best_match.map(|(_, to_c)| with_preserved_alpha(to_c, color))
}

/// Remaps a text/icon ink token from `src` palette to `dst` palette while keeping bright OLED
/// readouts (`TEXT_PRIMARY = 0.95, 0.96, 0.97` & `Color::WHITE`) and chromatic accents intact.
#[must_use]
pub fn remap_ink_color(color: Color, src: &ThemePalette, dst: &ThemePalette) -> Option<Color> {
    let s = color.to_srgba();
    if s.alpha < MIN_VISIBLE_ALPHA {
        return None;
    }
    let pairs: [(Color, Color); 4] = [
        (src.ink_primary, dst.ink_primary),
        (src.ink_secondary, dst.ink_secondary),
        (src.ink_muted, dst.ink_muted),
        (src.inline_code_ink, dst.inline_code_ink),
    ];
    let mut best_match: Option<(f32, Color)> = None;
    for (from_c, to_c) in pairs {
        if rgb_close(color, from_c) {
            let sf = from_c.to_srgba();
            let dist =
                (s.red - sf.red).abs() + (s.green - sf.green).abs() + (s.blue - sf.blue).abs();
            if best_match.is_none_or(|(best_d, _)| dist < best_d) {
                best_match = Some((dist, to_c));
            }
        }
    }
    best_match.map(|(_, to_c)| with_preserved_alpha(to_c, color))
}

/// Marker placed on piano white-key labels so they stay dark charcoal ink even in Dark Mode.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FixedLightSurfaceInk;

/// Marker placed on fixed-finish hardware deck elements (drum pads, piano keys, recessed OLED
/// headers) so Light <-> Dark remapping never alters their authentic physical materials.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct FixedThemeSurface;

/// Records an entity's original Light-mode [`BackgroundColor`] when remapped to Dark Mode.
#[derive(Component, Debug, Clone, Copy)]
pub struct ThemeRemappedBg(Color);

/// Records an entity's original Light-mode [`BorderColor`] when remapped to Dark Mode.
#[derive(Component, Debug, Clone, Copy)]
pub struct ThemeRemappedBorder(BorderColor);

/// Records an entity's original Light-mode [`TextColor`] when remapped to Dark Mode.
#[derive(Component, Debug, Clone, Copy)]
pub struct ThemeRemappedInk(Color);

/// Records an entity's original Light-mode [`SvgIcon`] color when remapped to Dark Mode.
#[derive(Component, Debug, Clone, Copy)]
pub struct ThemeRemappedIconColor(Color);

#[derive(Debug, Default)]
pub struct AppliedThemeCache {
    initialized: bool,
    last_mode: WorkspaceThemeMode,
}

type BgSyncItem = (
    Entity,
    &'static mut BackgroundColor,
    Option<&'static ThemeRemappedBg>,
);
type BorderSyncItem = (
    Entity,
    &'static mut BorderColor,
    Option<&'static NodeHeaderAccent>,
    Option<&'static ThemeRemappedBorder>,
);
type TextSyncItem = (
    Entity,
    &'static mut TextColor,
    Has<FixedLightSurfaceInk>,
    Option<&'static ThemeRemappedInk>,
);
type TextSyncFilter = Without<vut::widgets::text_input::TextInputCursorMarker>;
type IconSyncItem = (
    Entity,
    &'static mut SvgIcon,
    Option<&'static mut crate::ui::top_panel::ThemeToggleIcon>,
    Has<FixedThemeSurface>,
    Option<&'static ThemeRemappedIconColor>,
);

type BgParamSet<'w, 's> = ParamSet<
    'w,
    's,
    (
        Query<
            'static,
            'static,
            BgSyncItem,
            (Without<FixedThemeSurface>, Without<vut::theme::ThemedColor>),
        >,
        Query<
            'static,
            'static,
            (Entity, &'static mut BackgroundColor),
            (
                Added<BackgroundColor>,
                Without<FixedThemeSurface>,
                Without<vut::theme::ThemedColor>,
            ),
        >,
    ),
>;
type BorderParamSet<'w, 's> = ParamSet<
    'w,
    's,
    (
        Query<'static, 'static, BorderSyncItem, Without<FixedThemeSurface>>,
        Query<
            'static,
            'static,
            (
                Entity,
                &'static mut BorderColor,
                Option<&'static NodeHeaderAccent>,
            ),
            (Added<BorderColor>, Without<FixedThemeSurface>),
        >,
    ),
>;
type TextParamSet<'w, 's> = ParamSet<
    'w,
    's,
    (
        Query<'static, 'static, TextSyncItem, (TextSyncFilter, Without<FixedThemeSurface>)>,
        Query<
            'static,
            'static,
            (Entity, &'static mut TextColor, Has<FixedLightSurfaceInk>),
            (TextSyncFilter, Added<TextColor>, Without<FixedThemeSurface>),
        >,
    ),
>;
type IconParamSet<'w, 's> = ParamSet<
    'w,
    's,
    (
        Query<'static, 'static, IconSyncItem>,
        Query<
            'static,
            'static,
            (Entity, &'static mut SvgIcon),
            (Added<SvgIcon>, Without<FixedThemeSurface>),
        >,
    ),
>;

fn apply_border_remap(
    border: &mut BorderColor,
    keep_top_accent: Option<&NodeHeaderAccent>,
    src: &ThemePalette,
    dst: &ThemePalette,
) -> bool {
    let mut changed = false;
    if keep_top_accent.is_none()
        && let Some(c) = remap_border_color(border.top, src, dst)
    {
        border.top = c;
        changed = true;
    }
    if let Some(c) = remap_border_color(border.right, src, dst) {
        border.right = c;
        changed = true;
    }
    if let Some(c) = remap_border_color(border.bottom, src, dst) {
        border.bottom = c;
        changed = true;
    }
    if let Some(c) = remap_border_color(border.left, src, dst) {
        border.left = c;
        changed = true;
    }
    changed
}

/// Applies [`WorkspaceThemeMode`] to `BackgroundCamera`, VUT tokens, and all UI surfaces.
///
/// Tracks remapped light-origin entities with marker components so dark hardware surfaces (encoder
/// dials, black piano keys, drum pads, OLED bays) never collide or lighten when toggling back.
pub fn apply_workspace_theme_system(
    mut commands: Commands,
    mode: Res<WorkspaceThemeMode>,
    mut cache: Local<AppliedThemeCache>,
    mut bg_cam_q: Query<&mut Camera, With<crate::ui::editor::BackgroundCamera>>,
    (mut bg_set, mut border_set): (BgParamSet, BorderParamSet),
    (mut text_set, mut icon_set): (TextParamSet, IconParamSet),
    mut vut_theme: Option<ResMut<vut::theme::ThemeTokens>>,
) {
    let current = *mode;
    let mode_switched = !cache.initialized || cache.last_mode != current;

    if !mode_switched && !current.is_dark() {
        return;
    }

    let prev_mode = if cache.initialized {
        cache.last_mode
    } else {
        WorkspaceThemeMode::Light
    };
    cache.initialized = true;
    cache.last_mode = current;

    let dst = current.palette();
    let light = ThemePalette::LIGHT;

    if mode_switched {
        for mut cam in &mut bg_cam_q {
            cam.clear_color = ClearColorConfig::Custom(dst.workbench_mat);
        }
        if let Some(ref mut vt) = vut_theme {
            vt.surface = dst.search_well_bg;
            vt.surface_dim = dst.search_well_bg;
            vt.surface_bright = dst.chassis_surface;
            vt.surface_container = dst.chassis_keycap;
            vt.surface_container_high = dst.chassis_keycap_hover;
            vt.on_surface = dst.ink_primary;
            vt.on_surface_variant = dst.ink_secondary;
            vt.outline = dst.chassis_border;
            vt.outline_variant = dst.chassis_seam;
            vt.primary = Theme::ACCENT_PRIMARY;
            vt.focus_ring = Theme::ACCENT_PRIMARY;
        }
        if prev_mode != current {
            if current.is_dark() {
                for (ent, mut bg, remapped) in &mut bg_set.p0() {
                    if remapped.is_none()
                        && let Some(mapped) = remap_surface_bg(bg.0, &light, &dst)
                    {
                        let orig = bg.0;
                        bg.0 = mapped;
                        commands.entity(ent).insert(ThemeRemappedBg(orig));
                    }
                }
                for (ent, mut border, accent, remapped) in &mut border_set.p0() {
                    if remapped.is_none() {
                        let orig = *border;
                        if apply_border_remap(&mut border, accent, &light, &dst) {
                            commands.entity(ent).insert(ThemeRemappedBorder(orig));
                        }
                    }
                }
                for (ent, mut tc, fixed_light, remapped) in &mut text_set.p0() {
                    if !fixed_light
                        && remapped.is_none()
                        && let Some(mapped) = remap_ink_color(tc.0, &light, &dst)
                    {
                        let orig = tc.0;
                        tc.0 = mapped;
                        commands.entity(ent).insert(ThemeRemappedInk(orig));
                    }
                }
            } else {
                for (ent, mut bg, remapped) in &mut bg_set.p0() {
                    if let Some(orig) = remapped {
                        bg.0 = orig.0;
                        commands.entity(ent).remove::<ThemeRemappedBg>();
                    }
                }
                for (ent, mut border, _, remapped) in &mut border_set.p0() {
                    if let Some(orig) = remapped {
                        *border = orig.0;
                        commands.entity(ent).remove::<ThemeRemappedBorder>();
                    }
                }
                for (ent, mut tc, _, remapped) in &mut text_set.p0() {
                    if let Some(orig) = remapped {
                        tc.0 = orig.0;
                        commands.entity(ent).remove::<ThemeRemappedInk>();
                    }
                }
            }
        }
        let theme_icon_kind = if current.is_dark() {
            crate::ui::widgets::svg_icons::SvgIconKind::ThemeSun
        } else {
            crate::ui::widgets::svg_icons::SvgIconKind::ThemeMoon
        };
        for (ent, mut icon, is_theme_btn, fixed_theme, remapped) in &mut icon_set.p0() {
            if is_theme_btn.is_some() && icon.kind != theme_icon_kind {
                icon.kind = theme_icon_kind;
            }
            if !fixed_theme && prev_mode != current {
                if current.is_dark() {
                    if remapped.is_none()
                        && let Some(mapped) = remap_ink_color(icon.color, &light, &dst)
                    {
                        let orig = icon.color;
                        icon.color = mapped;
                        commands.entity(ent).insert(ThemeRemappedIconColor(orig));
                    }
                } else if let Some(orig) = remapped {
                    icon.color = orig.0;
                    commands.entity(ent).remove::<ThemeRemappedIconColor>();
                }
            }
        }
        return;
    }

    // Incremental Dark Mode hydration for newly spawned modules, popups, dropdowns, and modals.
    for (ent, mut bg) in &mut bg_set.p1() {
        if let Some(mapped) = remap_surface_bg(bg.0, &light, &dst) {
            let orig = bg.0;
            bg.0 = mapped;
            commands.entity(ent).insert(ThemeRemappedBg(orig));
        }
    }
    for (ent, mut border, accent) in &mut border_set.p1() {
        let orig = *border;
        if apply_border_remap(&mut border, accent, &light, &dst) {
            commands.entity(ent).insert(ThemeRemappedBorder(orig));
        }
    }
    for (ent, mut tc, fixed_light) in &mut text_set.p1() {
        if !fixed_light && let Some(mapped) = remap_ink_color(tc.0, &light, &dst) {
            let orig = tc.0;
            tc.0 = mapped;
            commands.entity(ent).insert(ThemeRemappedInk(orig));
        }
    }
    for (ent, mut icon) in &mut icon_set.p1() {
        if !rgb_close(icon.color, Theme::ACCENT_PRIMARY)
            && let Some(mapped) = remap_ink_color(icon.color, &light, &dst)
        {
            let orig = icon.color;
            icon.color = mapped;
            commands.entity(ent).insert(ThemeRemappedIconColor(orig));
        }
    }
}

type VutThemedEntityQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static vut::theme::ThemedColor,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut TextColor>,
        Option<&'static mut BorderColor>,
    ),
    Without<FixedThemeSurface>,
>;

type VutTextInputCursorQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut BackgroundColor,
    (
        With<vut::widgets::text_input::TextInputCursorMarker>,
        Without<vut::theme::ThemedColor>,
        Without<FixedThemeSurface>,
    ),
>;

/// Synchronizes VUT widgets carrying [`vut::theme::ThemedColor`] (such as `vut::TextInput`
/// search inputs) with [`WorkspaceThemeMode`] on mode switches and widget spawn.
pub fn sync_vut_themed_surfaces(
    mode: Res<WorkspaceThemeMode>,
    added_q: Query<(), Added<vut::theme::ThemedColor>>,
    added_cursor_q: Query<(), Added<vut::widgets::text_input::TextInputCursorMarker>>,
    mut themed_q: VutThemedEntityQuery,
    mut cursor_q: VutTextInputCursorQuery,
    mut last_mode: Local<Option<WorkspaceThemeMode>>,
) {
    let current = *mode;
    let switched = *last_mode != Some(current);
    if !switched && added_q.is_empty() && added_cursor_q.is_empty() {
        return;
    }
    *last_mode = Some(current);
    let dst = current.palette();

    for mut bg in &mut cursor_q {
        if bg.0 != dst.ink_primary {
            bg.0 = dst.ink_primary;
        }
    }

    for (token, bg_opt, tc_opt, border_opt) in &mut themed_q {
        match token {
            vut::theme::ThemedColor::BackgroundSurface
            | vut::theme::ThemedColor::BackgroundSurfaceDim => {
                if let Some(mut bg) = bg_opt
                    && bg.0 != dst.search_well_bg
                {
                    bg.0 = dst.search_well_bg;
                }
                if let Some(mut border) = border_opt {
                    let expected = BorderColor::from(dst.chassis_border);
                    if *border != expected {
                        *border = expected;
                    }
                }
            }
            vut::theme::ThemedColor::BackgroundSurfaceBright => {
                if let Some(mut bg) = bg_opt
                    && bg.0 != dst.chassis_surface
                {
                    bg.0 = dst.chassis_surface;
                }
            }
            vut::theme::ThemedColor::BackgroundSurfaceContainer => {
                if let Some(mut bg) = bg_opt
                    && bg.0 != dst.chassis_keycap
                {
                    bg.0 = dst.chassis_keycap;
                }
            }
            vut::theme::ThemedColor::BackgroundSurfaceContainerHigh => {
                if let Some(mut bg) = bg_opt
                    && bg.0 != dst.chassis_keycap_hover
                {
                    bg.0 = dst.chassis_keycap_hover;
                }
            }
            vut::theme::ThemedColor::TextOnSurface => {
                if let Some(mut tc) = tc_opt
                    && tc.0 != dst.ink_primary
                {
                    tc.0 = dst.ink_primary;
                }
            }
            vut::theme::ThemedColor::TextOnSurfaceVariant => {
                if let Some(mut tc) = tc_opt
                    && tc.0 != dst.ink_secondary
                {
                    tc.0 = dst.ink_secondary;
                }
            }
            vut::theme::ThemedColor::BorderOutline => {
                if let Some(mut border) = border_opt {
                    let expected = BorderColor::from(dst.chassis_border);
                    if *border != expected {
                        *border = expected;
                    }
                }
            }
            vut::theme::ThemedColor::BorderOutlineVariant => {
                if let Some(mut border) = border_opt {
                    let expected = BorderColor::from(dst.chassis_seam);
                    if *border != expected {
                        *border = expected;
                    }
                }
            }
            _ => {}
        }
    }
}
