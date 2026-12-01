//! Responsive viewport metrics, safe-area & virtual-keyboard insets, quantized fluid `RemSize`,
//! container-query breakpoints with hysteresis, BiDi/RTL layout mirroring, and localized `VutStrings`.

use bevy::{
    prelude::*,
    text::RemSize,
    window::{PrimaryWindow, WindowTheme, WindowThemeChanged},
};
use vut_core::{
    ColorScheme, ContainerBreakpoint, DensityMode, DensityTokens, DisplayFold, HeightClass,
    SafeAreaInsets, SoftwareKeyboardInset, TextDirection, ViewportBreakpointState, ViewportMetrics,
    VutStrings, WidthClass, compute_fluid_rem_size,
};

use crate::{accessibility::A11yPreferencesRes, theme::SelectThemeId};

/// Live viewport classification, safe areas, and virtual keyboard occlusion resource.
#[derive(Resource, Debug, Clone, Default)]
pub struct ViewportMetricsRes(pub ViewportMetrics);

/// Optional manual safe-area, keyboard, & foldable hinge feed (populated by mobile/web/foldable host bridges).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct HostInsets {
    /// Hardware notch / cutout / gesture bar / TV overscan insets.
    pub safe_area: SafeAreaInsets,
    /// Active virtual soft keyboard inset.
    pub keyboard: SoftwareKeyboardInset,
    /// Optional foldable display crease or dual-screen hinge descriptor.
    pub fold: Option<DisplayFold>,
}

/// Opt-in automatic OS dark/light theme synchronization via Bevy's `Window::window_theme` and
/// `WindowThemeChanged` (works across desktop, mobile, and web `prefers-color-scheme`).
///
/// Disabled by default (`enabled: false`) so explicit manual theme selection is never overridden
/// unless the host calls [`SystemThemeSync::follow_system`].
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct SystemThemeSync {
    /// When `true`, automatically dispatches [`SelectThemeId`] whenever the OS color scheme changes.
    pub enabled: bool,
    /// Preset ID selected when OS reports light mode (default: `"mobile_native_light"`).
    pub light_preset: String,
    /// Preset ID selected when OS reports dark mode (default: `"mobile_native_dark"`).
    pub dark_preset: String,
    /// Last applied OS color scheme (`None` until first sync).
    pub last_scheme: Option<ColorScheme>,
}

impl Default for SystemThemeSync {
    fn default() -> Self {
        Self {
            enabled: false,
            light_preset: String::from("mobile_native_light"),
            dark_preset: String::from("mobile_native_dark"),
            last_scheme: None,
        }
    }
}

impl SystemThemeSync {
    /// Creates an enabled system-theme follower mapping OS light/dark mode to `light_preset`/`dark_preset`.
    #[must_use]
    pub fn follow_system(light_preset: impl Into<String>, dark_preset: impl Into<String>) -> Self {
        Self {
            enabled: true,
            light_preset: light_preset.into(),
            dark_preset: dark_preset.into(),
            last_scheme: None,
        }
    }
}

/// Unified host-pushed OS environment bridge for mobile (Android/iOS), Web, and desktop embeds.
///
/// Any non-`None` field pushed by a host bridge is synced lazily (only when [`HostEnvironment`]
/// changes) into [`HostInsets`], [`A11yPreferencesRes`], `RemSize`, [`TextDirectionRes`], and
/// [`SystemThemeSync`].
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct HostEnvironment {
    /// Optional OS dynamic font scale (`1.0` normal, Android `fontScale`, iOS Dynamic Type).
    pub text_scale: Option<f32>,
    /// Optional OS color scheme override (falls back to `Window::window_theme` when `None`).
    pub color_scheme: Option<ColorScheme>,
    /// Optional OS `prefers-reduced-motion` override.
    pub reduced_motion: Option<bool>,
    /// Optional OS `prefers-reduced-transparency` override.
    pub reduced_transparency: Option<bool>,
    /// Optional OS high-contrast accessibility override.
    pub high_contrast: Option<bool>,
    /// Optional OS layout/text direction (`Ltr` / `Rtl`).
    pub text_direction: Option<TextDirection>,
    /// Optional safe-area insets override.
    pub safe_area: Option<SafeAreaInsets>,
    /// Optional software-keyboard inset override.
    pub keyboard: Option<SoftwareKeyboardInset>,
    /// Optional foldable display hinge/posture descriptor (`Some(None)` clears on fold close).
    pub fold: Option<Option<DisplayFold>>,
}

/// Global text & layout direction (`Ltr` or `Rtl`).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextDirectionRes(pub TextDirection);

/// User-settable runtime UI/HUD scale controller optionally synchronizing Bevy's [`UiScale`].
///
/// Disabled (`sync_ui_scale: false`) by default so existing apps preserve `UiScale(1.0)` unless
/// explicitly opted in; when enabled, lazily writes clamped `user_scale * viewport_scale`
/// onto [`UiScale`] with zero idle change-detection churn.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct VutScaleSettings {
    /// Player- or user-chosen UI scale multiplier (`0.75..=1.75`, default `1.0`).
    pub user_scale: f32,
    /// Optional automatic viewport multiplier (e.g., `1.15` on 1080p+, `1.0` on 720p/mobile).
    pub viewport_scale: f32,
    /// Minimum allowed combined [`UiScale`] floor.
    pub min_scale: f32,
    /// Maximum allowed combined [`UiScale`] ceiling.
    pub max_scale: f32,
    /// When `true`, [`VutResponsivePlugin`] synchronizes the effective scale into Bevy's [`UiScale`].
    pub sync_ui_scale: bool,
}

impl Default for VutScaleSettings {
    fn default() -> Self {
        Self {
            user_scale: 1.0,
            viewport_scale: 1.0,
            min_scale: 0.75,
            max_scale: 1.75,
            sync_ui_scale: false,
        }
    }
}

impl VutScaleSettings {
    /// Computes the sanitized, clamped effective UI scale factor (`0.5..=2.5` hard safety bounds).
    #[must_use]
    pub fn effective_scale(self) -> f32 {
        let lo = if self.min_scale.is_finite() {
            self.min_scale.clamp(0.5, 2.0)
        } else {
            0.75
        };
        let hi = if self.max_scale.is_finite() {
            self.max_scale.clamp(lo, 2.5)
        } else {
            1.75
        };
        let u = if self.user_scale.is_finite() && self.user_scale > 0.0 {
            self.user_scale
        } else {
            1.0
        };
        let v = if self.viewport_scale.is_finite() && self.viewport_scale > 0.0 {
            self.viewport_scale
        } else {
            1.0
        };
        (u * v).clamp(lo, hi)
    }
}

/// Pluggable localized UI chrome strings resource.
#[derive(Resource, Debug, Clone, Default)]
pub struct VutStringsRes(pub VutStrings);

/// Active density mode resource (auto-adapts to `Touch` when touch input is active).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActiveDensity(pub DensityMode);

/// Component tracking a container's own responsive [`WidthClass`] with `4 px` hysteresis.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct ContainerQuery {
    /// Current hysteresis-filtered breakpoint state.
    pub state: ContainerBreakpoint,
}

/// Internal marker inserted while an `AdaptiveScaffold` delegates bottom safe area to its docked `NavigationBar`.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct DelegateBottomSafeArea;

/// Marker component automatically applying [`SafeAreaInsets`] (and optional soft-keyboard clearance).
#[derive(Component, Debug, Clone, Copy)]
pub struct SafeAreaNode {
    /// Base extra padding added on top of safe-area insets (logical px).
    pub base_padding: f32,
    /// When `true`, also lifts bottom padding above [`SoftwareKeyboardInset`].
    pub avoid_keyboard: bool,
}

impl Default for SafeAreaNode {
    fn default() -> Self {
        Self {
            base_padding: 0.0,
            avoid_keyboard: true,
        }
    }
}

/// Marker component that automatically switches `FlexDirection::Row` ↔ `RowReverse` under RTL.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct RtlMirrorRow;

/// Marker component automatically switching `FlexDirection::Row` (wide) ↔ `Column` (narrow).
///
/// Supports both global viewport breakpoints ([`Self::row_at`]) and per-element container-width
/// queries ([`Self::container`]) with `6 dp` hysteresis so inner `SplitPane`s and `SubWindow`s
/// collapse cleanly to a single column when dragged smaller without edge chatter.
#[derive(Component, Debug, Clone, Copy)]
pub struct ResponsiveStack {
    /// Minimum global viewport [`WidthClass`] for horizontal `Row` layout (when `container_min_dp` is `None`).
    pub row_at: WidthClass,
    /// Optional minimum *own-container* width in logical `dp` for `Row` layout (supersedes `row_at`).
    pub container_min_dp: Option<f32>,
}

impl Default for ResponsiveStack {
    fn default() -> Self {
        Self::row_at(WidthClass::Medium)
    }
}

impl ResponsiveStack {
    /// Switches `Column` ↔ `Row` based on the global viewport [`WidthClass`].
    #[must_use]
    pub const fn row_at(class: WidthClass) -> Self {
        Self {
            row_at: class,
            container_min_dp: None,
        }
    }

    /// Switches `Column` ↔ `Row` based on this container's own rendered logical width (`min_dp`).
    #[must_use]
    pub const fn container(min_dp: f32) -> Self {
        let m = if min_dp.is_finite() && min_dp > 60.0 {
            min_dp
        } else {
            480.0
        };
        Self {
            row_at: WidthClass::Medium,
            container_min_dp: Some(m),
        }
    }
}

/// Zero-churn responsive display toggle showing/hiding a node across viewport size classes.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResponsiveVisibility {
    /// Inclusive minimum [`WidthClass`] required to display (`Display::Flex`).
    pub min_width: Option<WidthClass>,
    /// Inclusive maximum [`WidthClass`] allowed to display (`Display::Flex`).
    pub max_width: Option<WidthClass>,
    /// Inclusive minimum [`HeightClass`] required to display (`Display::Flex`).
    pub min_height: Option<HeightClass>,
}

impl ResponsiveVisibility {
    /// Displays only at or above `min_class` (hides on narrower screens).
    #[must_use]
    pub const fn from_width(min_class: WidthClass) -> Self {
        Self {
            min_width: Some(min_class),
            max_width: None,
            min_height: None,
        }
    }

    /// Displays strictly below `hide_at` (e.g. `below_width(Medium)` = phone/compact-only).
    #[must_use]
    pub const fn below_width(hide_at: WidthClass) -> Self {
        let max_w = match hide_at {
            WidthClass::Compact | WidthClass::Medium => Some(WidthClass::Compact),
            WidthClass::Expanded => Some(WidthClass::Medium),
            WidthClass::Large => Some(WidthClass::Expanded),
            WidthClass::UltraWide => Some(WidthClass::Large),
        };
        Self {
            min_width: None,
            max_width: max_w,
            min_height: None,
        }
    }

    /// Evaluates whether this node should be displayed for `(width_class, height_class)`.
    #[must_use]
    pub fn matches(self, width_class: WidthClass, height_class: HeightClass) -> bool {
        self.min_width.is_none_or(|lo| width_class >= lo)
            && self.max_width.is_none_or(|hi| width_class <= hi)
            && self.min_height.is_none_or(|hlo| height_class >= hlo)
    }
}

/// Plugin registering responsive viewport metrics, fluid `RemSize`, safe areas, container queries,
/// and RTL row mirroring.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutResponsivePlugin;

impl Plugin for VutResponsivePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ViewportMetricsRes>()
            .init_resource::<HostInsets>()
            .init_resource::<HostEnvironment>()
            .init_resource::<SystemThemeSync>()
            .init_resource::<TextDirectionRes>()
            .init_resource::<VutScaleSettings>()
            .init_resource::<VutStringsRes>()
            .init_resource::<ActiveDensity>()
            .init_resource::<RemSize>()
            .init_resource::<UiScale>()
            .add_message::<WindowThemeChanged>()
            .add_message::<SelectThemeId>()
            .add_systems(
                PreUpdate,
                (
                    sync_host_environment_and_system_theme,
                    sync_viewport_metrics_and_rem,
                    sync_safe_area_and_responsive_nodes.run_if(has_safe_area_or_responsive_stack),
                    sync_rtl_mirror_rows.run_if(should_sync_rtl_mirror_rows),
                )
                    .chain(),
            )
            .add_systems(
                PostUpdate,
                (
                    update_container_queries.run_if(any_with_component::<ContainerQuery>),
                    sync_container_responsive_stacks.run_if(any_with_component::<ResponsiveStack>),
                )
                    .after(bevy::ui::ui_layout_system),
            );
    }
}

type ResponsiveNodeFilter = Or<(
    With<SafeAreaNode>,
    With<ResponsiveStack>,
    With<ResponsiveVisibility>,
)>;

fn has_safe_area_or_responsive_stack(q: Query<'_, '_, (), ResponsiveNodeFilter>) -> bool {
    !q.is_empty()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn should_sync_rtl_mirror_rows(
    dir: Res<'_, TextDirectionRes>,
    added_q: Query<'_, '_, (), Added<RtlMirrorRow>>,
) -> bool {
    dir.is_changed() || !added_q.is_empty()
}

const fn window_theme_to_scheme(theme: WindowTheme) -> ColorScheme {
    match theme {
        WindowTheme::Light => ColorScheme::Light,
        WindowTheme::Dark => ColorScheme::Dark,
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct HostEnvSyncParams<'w, 's> {
    host_env: Res<'w, HostEnvironment>,
    theme_sync: ResMut<'w, SystemThemeSync>,
    host_insets: ResMut<'w, HostInsets>,
    a11y_prefs: Option<ResMut<'w, A11yPreferencesRes>>,
    text_dir: ResMut<'w, TextDirectionRes>,
    window_q: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    theme_events: MessageReader<'w, 's, WindowThemeChanged>,
    select_theme: MessageWriter<'w, SelectThemeId>,
}

fn sync_host_environment_and_system_theme(mut ctx: HostEnvSyncParams<'_, '_>) {
    if ctx.host_env.is_changed() {
        if let Some(sa) = ctx.host_env.safe_area
            && ctx.host_insets.as_ref().safe_area != sa
        {
            ctx.host_insets.safe_area = sa;
        }
        if let Some(kb) = ctx.host_env.keyboard
            && ctx.host_insets.as_ref().keyboard != kb
        {
            ctx.host_insets.keyboard = kb;
        }
        if let Some(fold_opt) = ctx.host_env.fold
            && ctx.host_insets.as_ref().fold != fold_opt
        {
            ctx.host_insets.fold = fold_opt;
        }
        if let Some(dir) = ctx.host_env.text_direction
            && ctx.text_dir.as_ref().0 != dir
        {
            ctx.text_dir.0 = dir;
        }
        if let Some(ref mut prefs) = ctx.a11y_prefs {
            if let Some(scale) = ctx.host_env.text_scale {
                let clamped = if scale.is_finite() {
                    scale.clamp(0.5, 3.0)
                } else {
                    1.0
                };
                if (prefs.as_ref().0.text_scale - clamped).abs() > 1e-4 {
                    prefs.0.text_scale = clamped;
                }
            }
            if let Some(rm) = ctx.host_env.reduced_motion
                && prefs.as_ref().0.reduced_motion != rm
            {
                prefs.0.reduced_motion = rm;
            }
            if let Some(rt) = ctx.host_env.reduced_transparency
                && prefs.as_ref().0.reduced_transparency != rt
            {
                prefs.0.reduced_transparency = rt;
            }
            if let Some(hc) = ctx.host_env.high_contrast
                && prefs.as_ref().0.high_contrast != hc
            {
                prefs.0.high_contrast = hc;
            }
        }
    }

    let mut latest_event_scheme: Option<ColorScheme> = None;
    for ev in ctx.theme_events.read() {
        latest_event_scheme = Some(window_theme_to_scheme(ev.theme));
    }

    if !ctx.theme_sync.enabled {
        return;
    }

    let resolved_scheme = ctx
        .host_env
        .color_scheme
        .or(latest_event_scheme)
        .or_else(|| {
            ctx.window_q
                .iter()
                .next()
                .and_then(|w| w.window_theme)
                .map(window_theme_to_scheme)
        });

    if let Some(scheme) = resolved_scheme
        && ctx.theme_sync.last_scheme != Some(scheme)
    {
        ctx.theme_sync.last_scheme = Some(scheme);
        let preset_id = match scheme {
            ColorScheme::Light => ctx.theme_sync.light_preset.clone(),
            ColorScheme::Dark => ctx.theme_sync.dark_preset.clone(),
        };
        ctx.select_theme.write(SelectThemeId(preset_id));
    }
}

/// Computes current resolved [`DensityTokens`] from [`ActiveDensity`] and touch modality.
#[must_use]
pub const fn current_density_tokens(density: DensityMode, is_touch: bool) -> DensityTokens {
    DensityTokens::for_mode(density, is_touch)
}

/// Bundled read-only scale & accessibility inputs for [`sync_viewport_metrics_and_rem`].
#[derive(bevy::ecs::system::SystemParam)]
struct ViewportScaleInputs<'w> {
    host_insets: Res<'w, HostInsets>,
    a11y_prefs: Option<Res<'w, A11yPreferencesRes>>,
    scale_settings: Option<Res<'w, VutScaleSettings>>,
}

#[derive(Default)]
struct ViewportSyncLocal {
    last_scaled_size: Option<[f32; 2]>,
    last_unscaled_headless: Option<[f32; 2]>,
    bp_state: ViewportBreakpointState,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn sync_viewport_metrics_and_rem(
    window_q: Query<'_, '_, &Window, With<PrimaryWindow>>,
    inputs: ViewportScaleInputs<'_>,
    mut ui_scale: Option<ResMut<'_, UiScale>>,
    mut metrics: ResMut<'_, ViewportMetricsRes>,
    mut rem_size: Option<ResMut<'_, RemSize>>,
    mut overlay_bounds: Option<ResMut<'_, crate::portal::OverlayViewportBounds>>,
    mut local: Local<'_, ViewportSyncLocal>,
) {
    if let (Some(settings), Some(scale_res)) = (inputs.scale_settings.as_deref(), ui_scale.as_mut())
        && settings.sync_ui_scale
    {
        let desired = settings.effective_scale();
        if (scale_res.as_ref().0 - desired).abs() > 1e-4 {
            scale_res.0 = desired;
        }
    }

    let active_ui_scale = ui_scale.as_deref().map_or(1.0, |u| {
        if u.0.is_finite() {
            u.0.clamp(0.25, 4.0)
        } else {
            1.0
        }
    });
    let inv_ui_scale = 1.0 / active_ui_scale;

    let (mut next, has_window) = if let Ok(win) = window_q.single() {
        (
            ViewportMetrics::from_window_scaled(
                win.width(),
                win.height(),
                win.scale_factor(),
                active_ui_scale,
            ),
            true,
        )
    } else {
        // Headless / offscreen path: preserve raw window size across live `UiScale` updates while
        // honoring direct mutations to `ViewportMetricsRes.0`.
        let cur = metrics.as_ref().0;
        let base_unscaled = if (cur.ui_scale - 1.0).abs() <= 1.0e-4 {
            let b = cur.logical_size;
            local.last_unscaled_headless = Some(b);
            b
        } else {
            local.last_unscaled_headless.unwrap_or([
                cur.logical_size[0] * cur.ui_scale,
                cur.logical_size[1] * cur.ui_scale,
            ])
        };
        (
            ViewportMetrics::from_window_scaled(
                base_unscaled[0],
                base_unscaled[1],
                cur.scale_factor,
                active_ui_scale,
            ),
            false,
        )
    };

    // Stabilize breakpoint classes with 6 dp hysteresis so 1 px resize jitter causes 0 churn.
    let (stable_w, stable_h) = local
        .bp_state
        .resolve(next.logical_size[0], next.logical_size[1]);
    next.width_class = stable_w;
    next.height_class = stable_h;

    let sa = inputs.host_insets.safe_area;
    next.safe_area = SafeAreaInsets {
        top: sa.top * inv_ui_scale,
        right: sa.right * inv_ui_scale,
        bottom: sa.bottom * inv_ui_scale,
        left: sa.left * inv_ui_scale,
    };
    next.keyboard = SoftwareKeyboardInset {
        height_px: inputs.host_insets.keyboard.height_px * inv_ui_scale,
        animating: inputs.host_insets.keyboard.animating,
    };
    next.fold = inputs
        .host_insets
        .fold
        .map(|f| f.scaled_by_inv_ui_scale(inv_ui_scale));

    if metrics.as_ref().0 != next {
        metrics.0 = next;
    }

    let scaled_vp = next.logical_size;
    let size_updated = match local.last_scaled_size {
        None => {
            local.last_scaled_size = Some(scaled_vp);
            false
        }
        Some([prev_w, prev_h])
            if prev_w.to_bits() != scaled_vp[0].to_bits()
                || prev_h.to_bits() != scaled_vp[1].to_bits() =>
        {
            local.last_scaled_size = Some(scaled_vp);
            true
        }
        Some(_) => false,
    };

    if let Some(ref mut bounds) = overlay_bounds {
        let should_sync = has_window || bounds.as_ref().0.is_none() || size_updated;
        if should_sync {
            let sz = Some(Vec2::new(scaled_vp[0], scaled_vp[1]));
            if bounds.as_ref().0 != sz {
                bounds.0 = sz;
            }
        }
    }

    if let Some(ref mut rem) = rem_size {
        let text_scale = inputs.a11y_prefs.as_deref().map_or(1.0, |p| p.0.text_scale);
        let desired = compute_fluid_rem_size(&next, text_scale);
        if (rem.as_ref().0 - desired).abs() > 1e-3 {
            rem.0 = desired;
        }
    }
}

type AddedResponsiveFilter = Or<(
    Added<SafeAreaNode>,
    Added<ResponsiveStack>,
    Added<ResponsiveVisibility>,
)>;

type ResponsiveNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static SafeAreaNode>,
        Has<DelegateBottomSafeArea>,
        Option<&'static ResponsiveStack>,
        Option<&'static ResponsiveVisibility>,
        &'static mut Node,
        Option<&'static mut Visibility>,
    ),
    ResponsiveNodeFilter,
>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn sync_safe_area_and_responsive_nodes(
    metrics: Res<'_, ViewportMetricsRes>,
    dir: Res<'_, TextDirectionRes>,
    added_any: Query<'_, '_, (), AddedResponsiveFilter>,
    mut nodes: ResponsiveNodeQuery<'_, '_>,
) {
    let global_dirty = metrics.is_changed() || dir.is_changed();
    if !global_dirty && added_any.is_empty() {
        return;
    }
    let sa = metrics.0.safe_area;
    let kb_h = metrics.0.keyboard.height_px.max(0.0);
    let is_rtl = dir.0.is_rtl();
    let w_class = metrics.0.width_class;
    let h_class = metrics.0.height_class;

    for (safe_opt, delegate_bottom, stack_opt, vis_opt, mut node, mut bevy_vis) in &mut nodes {
        if let Some(vis_rule) = vis_opt {
            let shown = vis_rule.matches(w_class, h_class);
            let want = if shown { Display::Flex } else { Display::None };
            if node.as_ref().display != want {
                node.display = want;
            }
            let want_v = if shown {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if let Some(ref mut v) = bevy_vis
                && *v.as_ref() != want_v
            {
                **v = want_v;
            }
        }
        if let Some(cfg) = safe_opt {
            let base = cfg.base_padding.max(0.0);
            let bottom = if delegate_bottom {
                base
            } else if cfg.avoid_keyboard {
                base + sa.bottom.max(kb_h)
            } else {
                base + sa.bottom.max(0.0)
            };
            let next_pad = UiRect {
                left: Val::Px(base + sa.left.max(0.0)),
                right: Val::Px(base + sa.right.max(0.0)),
                top: Val::Px(base + sa.top.max(0.0)),
                bottom: Val::Px(bottom),
            };
            if node.as_ref().padding != next_pad {
                node.padding = next_pad;
            }
        }
        if let Some(stack) = stack_opt
            && stack.container_min_dp.is_none()
        {
            let desired = if w_class >= stack.row_at {
                if is_rtl {
                    FlexDirection::RowReverse
                } else {
                    FlexDirection::Row
                }
            } else {
                FlexDirection::Column
            };
            if node.as_ref().flex_direction != desired {
                node.flex_direction = desired;
            }
        }
    }
}

type DirtyContainerStackFilter = Or<(Added<ResponsiveStack>, Changed<ComputedNode>)>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn sync_container_responsive_stacks(
    dir: Res<'_, TextDirectionRes>,
    dirty: Query<'_, '_, (), DirtyContainerStackFilter>,
    mut stacks: Query<'_, '_, (&ResponsiveStack, &ComputedNode, &mut Node)>,
) {
    if !dir.is_changed() && dirty.is_empty() {
        return;
    }
    let row_dir = if dir.0.is_rtl() {
        FlexDirection::RowReverse
    } else {
        FlexDirection::Row
    };
    let hyst = vut_core::VIEWPORT_HYSTERESIS_DP;

    for (stack, computed, mut node) in &mut stacks {
        let Some(min_dp) = stack.container_min_dp else {
            continue;
        };
        let inv = {
            let v = computed.inverse_scale_factor();
            if v.is_finite() && v > f32::EPSILON {
                v
            } else {
                1.0
            }
        };
        let w = computed.size().x * inv;
        if w <= 1.0 {
            continue;
        }
        let cur_is_row = matches!(
            node.as_ref().flex_direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let next_is_row = if cur_is_row {
            w >= min_dp - hyst
        } else {
            w >= min_dp + hyst
        };
        let desired = if next_is_row {
            row_dir
        } else {
            FlexDirection::Column
        };
        if node.as_ref().flex_direction != desired {
            node.flex_direction = desired;
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn sync_rtl_mirror_rows(
    dir: Res<'_, TextDirectionRes>,
    mut last_dir: Local<'_, Option<TextDirection>>,
    mut q: Query<'_, '_, &mut Node, With<RtlMirrorRow>>,
    added_q: Query<'_, '_, (), Added<RtlMirrorRow>>,
    mut all_rows: Query<'_, '_, &mut Node, Without<RtlMirrorRow>>,
    mut text_layouts: Query<'_, '_, &mut TextLayout>,
) {
    let dir_transitioned = match *last_dir {
        None => {
            *last_dir = Some(dir.0);
            dir.0.is_rtl()
        }
        Some(prev) if prev != dir.0 => {
            *last_dir = Some(dir.0);
            true
        }
        Some(_) => false,
    };
    if !dir_transitioned && added_q.is_empty() {
        return;
    }
    let is_rtl = dir.0.is_rtl();
    let desired = if is_rtl {
        FlexDirection::RowReverse
    } else {
        FlexDirection::Row
    };
    for mut node in &mut q {
        if node.as_ref().flex_direction != desired {
            node.flex_direction = desired;
        }
    }
    // Only flip standard Row containers & text alignment on an actual LTR <-> RTL transition
    // (never overwriting intentional right-aligned HUD readouts on initial LTR Frame 0).
    if dir_transitioned {
        let from_dir = if is_rtl {
            FlexDirection::Row
        } else {
            FlexDirection::RowReverse
        };
        for mut node in &mut all_rows {
            if node.as_ref().flex_direction == from_dir {
                node.flex_direction = desired;
            }
        }
        let target_justify = if is_rtl {
            Justify::Right
        } else {
            Justify::Left
        };
        let from_justify = if is_rtl {
            Justify::Left
        } else {
            Justify::Right
        };
        for mut tl in &mut text_layouts {
            if tl.as_ref().justify == from_justify {
                tl.justify = target_justify;
            }
        }
    }
}

type DirtyContainerQueryFilter = Or<(Added<ContainerQuery>, Changed<ComputedNode>)>;

fn update_container_queries(
    mut q: Query<'_, '_, (&ComputedNode, &mut ContainerQuery), DirtyContainerQueryFilter>,
) {
    for (computed, mut cq) in &mut q {
        let inv = {
            let v = computed.inverse_scale_factor();
            if v.is_finite() && v > f32::EPSILON {
                v
            } else {
                1.0
            }
        };
        let logical_w = computed.size().x * inv;
        if logical_w > 0.0 {
            let mut probe = cq.as_ref().state;
            if probe.update(logical_w) {
                cq.state = probe;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_environment_and_system_theme_sync_drive_a11y_and_theme_selection() {
        let mut app = App::new();
        app.init_resource::<A11yPreferencesRes>()
            .add_plugins(VutResponsivePlugin);
        app.insert_resource(SystemThemeSync::follow_system(
            "mobile_native_light",
            "mobile_native_dark",
        ));
        app.insert_resource(HostEnvironment {
            text_scale: Some(1.35),
            color_scheme: Some(ColorScheme::Light),
            reduced_motion: Some(true),
            reduced_transparency: Some(true),
            high_contrast: Some(false),
            text_direction: Some(TextDirection::Rtl),
            safe_area: Some(SafeAreaInsets {
                top: 44.0,
                right: 0.0,
                bottom: 34.0,
                left: 0.0,
            }),
            keyboard: None,
            fold: None,
        });

        app.update();

        let prefs = app.world().resource::<A11yPreferencesRes>().0;
        assert!((prefs.text_scale - 1.35).abs() < 1e-4);
        assert!(prefs.reduced_motion);
        assert!(prefs.reduced_transparency);
        assert_eq!(
            app.world().resource::<TextDirectionRes>().0,
            TextDirection::Rtl
        );
        assert_eq!(app.world().resource::<HostInsets>().safe_area.top, 44.0);

        let msgs = app.world().resource::<Messages<SelectThemeId>>();
        let selected: Vec<String> = msgs.get_cursor().read(msgs).map(|m| m.0.clone()).collect();
        assert_eq!(selected, vec![String::from("mobile_native_light")]);

        // Switching to Dark dispatches the dark preset exactly once.
        app.world_mut()
            .resource_mut::<HostEnvironment>()
            .color_scheme = Some(ColorScheme::Dark);
        app.update();
        let msgs2 = app.world().resource::<Messages<SelectThemeId>>();
        let selected2: Vec<String> = msgs2
            .get_cursor()
            .read(msgs2)
            .map(|m| m.0.clone())
            .collect();
        assert_eq!(
            selected2.last().map(String::as_str),
            Some("mobile_native_dark")
        );
    }

    #[test]
    fn scale_settings_syncs_ui_scale_and_scales_overlay_viewport_bounds() {
        let mut app = App::new();
        app.init_resource::<UiScale>()
            .init_resource::<crate::portal::OverlayViewportBounds>()
            .add_plugins(VutResponsivePlugin);
        app.world_mut().resource_mut::<ViewportMetricsRes>().0 =
            ViewportMetrics::from_logical(1920.0, 1080.0, 1.0);
        app.insert_resource(VutScaleSettings {
            user_scale: 1.25,
            viewport_scale: 1.0,
            sync_ui_scale: true,
            ..VutScaleSettings::default()
        });
        app.update();

        let ui_scale = app.world().resource::<UiScale>().0;
        assert!((ui_scale - 1.25).abs() < 1e-4);
        let bounds = app
            .world()
            .resource::<crate::portal::OverlayViewportBounds>()
            .0
            .expect("overlay bounds");
        assert!(
            (bounds.x - 1536.0).abs() < 0.5,
            "expected 1920/1.25, got {bounds:?}"
        );
        assert!(
            (bounds.y - 864.0).abs() < 0.5,
            "expected 1080/1.25, got {bounds:?}"
        );
    }
}
