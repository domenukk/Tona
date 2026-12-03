//! Backdrop mip-pyramid synchronization and `GlassMaterialKey` helpers for [`super`].

use core::num::NonZeroU8;

use bevy::prelude::*;
use vut_core::{GlassQuality, GlassVibeKind, MotionPolicy, ThemeSpec};

use super::{
    BackdropBlurHandle, CameraBackdropBlur, GlassConfig, GlassSurface, GlassUniform, GlassVibe,
    clamped_backdrop_mip_count, create_backdrop_mip_image,
};
use crate::{animations::MotionSettings, surfaces::intern::quantize_vec4_bits, theme::ActiveTheme};

/// Minimum panel opacity required for a [`GlassSurface`] to sample or refresh backdrop blur.
pub(super) const MIN_ACTIVE_GLASS_OPACITY: f32 = 0.01;

/// Minimum blur radius in logical pixels required to activate Dual-Kawase backdrop blur.
pub(super) const MIN_ACTIVE_BLUR_PX: f32 = 0.5;

/// Default blur radius in logical pixels when no [`ActiveTheme`] resource is present.
pub(super) const DEFAULT_UNTHEMED_BLUR_PX: f32 = 18.0;

/// Frame interval used by [`BackdropRefreshMode::half_rate`] (refresh every 2nd moving frame).
const HALF_RATE_INTERVAL_FRAMES: u8 = 2;

/// Policy governing when the Dual-Kawase backdrop blur mip pyramid is re-rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackdropRefreshMode {
    /// Energy-saving automatic mode (default): re-blurs immediately whenever a camera, `ClearColor`,
    /// non-UI 2D/3D scene transform/visibility/sprite, viewport/DPI size, or
    /// [`BackdropActivity::mark_dirty`] changes while glass is visible, and reuses the cached
    /// blurred pyramid at `0.0 ms` GPU cost when glass is hidden or only UI above a static backdrop
    /// redraws.
    #[default]
    Auto,
    /// Frame-throttled automatic mode for continuous-motion 3D scenes: refreshes at most once every
    /// `interval_frames` rendered frames while glass is visible and the scene is moving (always
    /// refreshing immediately on initial show, viewport/DPI resize, and final resting frame), and
    /// skips all blur passes when the backdrop is static or glass is hidden.
    Throttled {
        /// Minimum number of rendered frames between consecutive Dual-Kawase pyramid updates.
        interval_frames: NonZeroU8,
    },
    /// Re-blurs on every rendered frame that has visible glass (for custom render-graph passes that
    /// do not call [`BackdropActivity::mark_dirty`]).
    Continuous,
    /// Re-blurs strictly on viewport/DPI/config changes or explicit [`BackdropActivity::mark_dirty`].
    Manual,
}

impl BackdropRefreshMode {
    /// Returns a [`BackdropRefreshMode::Throttled`] policy refreshing at most every
    /// `interval_frames` frames (values of `0` clamp to `1`).
    #[inline]
    #[must_use]
    pub const fn throttled(interval_frames: u8) -> Self {
        let clamped = match NonZeroU8::new(interval_frames) {
            Some(nz) => nz,
            None => NonZeroU8::MIN,
        };
        Self::Throttled {
            interval_frames: clamped,
        }
    }

    /// Half-rate automatic refresh (`interval_frames = 2`, e.g. `30 Hz` blur on a `60 Hz` loop).
    #[inline]
    #[must_use]
    pub const fn half_rate() -> Self {
        Self::throttled(HALF_RATE_INTERVAL_FRAMES)
    }

    /// Minimum rendered-frame spacing between consecutive backdrop blur passes.
    #[inline]
    #[must_use]
    pub const fn min_interval_frames(self) -> u8 {
        match self {
            Self::Throttled { interval_frames } => interval_frames.get(),
            Self::Auto | Self::Continuous | Self::Manual => 1,
        }
    }
}

/// Returns `true` when `surf` is currently visible, non-opaque, and requests active backdrop blur.
#[inline]
pub(super) fn is_glass_surface_active_blur(
    surf: &GlassSurface,
    node_opt: Option<&Node>,
    vis_opt: Option<&InheritedVisibility>,
    default_theme: Option<&ThemeSpec>,
) -> bool {
    if node_opt.is_some_and(|n| n.display == Display::None)
        || vis_opt.is_some_and(|v| !v.get())
        || surf.opacity <= MIN_ACTIVE_GLASS_OPACITY
    {
        return false;
    }
    let blur_px = surf.spec.map_or_else(
        || {
            default_theme.map_or(DEFAULT_UNTHEMED_BLUR_PX, |t| {
                t.elevation(surf.elevation).glass.map_or(0.0, |g| g.blur_px)
            })
        },
        |g| g.blur_px,
    );
    blur_px > MIN_ACTIVE_BLUR_PX
}

/// Tracks whether the scene layer beneath see-through / frosted UI surfaces changed this frame.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackdropActivity {
    /// Active backdrop invalidation strategy (`Auto` by default).
    pub mode: BackdropRefreshMode,
    generation: u64,
    reopen_generation: u64,
    manual_stamp: u64,
}

impl Default for BackdropActivity {
    fn default() -> Self {
        Self::new(BackdropRefreshMode::Auto)
    }
}

impl BackdropActivity {
    /// Creates a [`BackdropActivity`] configured with `mode`.
    #[must_use]
    pub const fn new(mode: BackdropRefreshMode) -> Self {
        Self {
            mode,
            generation: 1,
            reopen_generation: 0,
            manual_stamp: 0,
        }
    }

    /// Signals that an underlying custom canvas, video frame, or compute layer redrew and any
    /// visible see-through / frosted glass surfaces above it should refresh.
    pub const fn mark_dirty(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.manual_stamp = self.generation;
    }

    /// Monotonic invalidation counter bumped whenever the underlying backdrop changes.
    #[inline]
    #[must_use]
    pub const fn generation(self) -> u64 {
        self.generation
    }

    /// Combined invalidation token consumed by the Dual-Kawase blur cache, advancing on both live
    /// backdrop mutations and hidden-to-visible glass modal reopen transitions.
    #[inline]
    #[must_use]
    pub const fn blur_generation(self) -> u64 {
        self.generation.wrapping_add(self.reopen_generation)
    }

    #[inline]
    pub(super) const fn bump_auto(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    #[inline]
    pub(super) const fn bump_reopen(&mut self) {
        self.reopen_generation = self.reopen_generation.wrapping_add(1);
    }
}

/// Marker component declaring that a non-glass translucent UI node shows a live layer underneath
/// and should wake event-driven rendering when [`BackdropActivity`] invalidates while visible.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct SeeThroughSurface;

type DirtySceneQuery<'w, 's> = Query<
    'w,
    's,
    (),
    (
        Without<Node>,
        Without<UiGlobalTransform>,
        Or<(
            Added<GlobalTransform>,
            Changed<GlobalTransform>,
            Changed<InheritedVisibility>,
            Changed<Camera>,
            Changed<Sprite>,
        )>,
    ),
>;

type ActiveGlassProbeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static GlassSurface,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

type ActiveSeeThroughProbeQuery<'w, 's> = Query<
    'w,
    's,
    (Option<&'static Node>, Option<&'static InheritedVisibility>),
    With<SeeThroughSurface>,
>;

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct BackdropSurfaceVisibility<'w, 's> {
    active_theme: Option<Res<'w, ActiveTheme>>,
    glass_q: ActiveGlassProbeQuery<'w, 's>,
    see_through_q: ActiveSeeThroughProbeQuery<'w, 's>,
}

impl BackdropSurfaceVisibility<'_, '_> {
    fn has_any_visible_consumer(&self, quality: GlassQuality) -> bool {
        let see_through_visible = self.see_through_q.iter().any(|(node_opt, vis_opt)| {
            node_opt.is_none_or(|n| n.display != Display::None) && vis_opt.is_none_or(|v| v.get())
        });
        if see_through_visible {
            return true;
        }
        if matches!(quality, GlassQuality::OpaqueFallback) {
            return false;
        }
        let default_theme = self.active_theme.as_deref().map(ActiveTheme::spec);
        self.glass_q.iter().any(|(surf, node_opt, vis_opt)| {
            is_glass_surface_active_blur(surf, node_opt, vis_opt, default_theme)
        })
    }
}

/// Bumps [`BackdropActivity`] strictly when at least one visible blurred [`GlassSurface`] or
/// [`SeeThroughSurface`] is active and a non-UI 2D/3D entity, camera, sprite material, or
/// `ClearColor` mutated this frame. Skips the 3D scene scan entirely when all glass panels are
/// hidden or in opaque fallback mode, and bumps once when a panel transitions from hidden to
/// visible so newly opened modals always capture a fresh backdrop pyramid.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn detect_backdrop_scene_changes(
    mut activity: ResMut<'_, BackdropActivity>,
    mut had_active_surface: Local<'_, bool>,
    clear_color: Option<Res<'_, ClearColor>>,
    config: Res<'_, GlassConfig>,
    surfaces: BackdropSurfaceVisibility<'_, '_>,
    dirty_scene: DirtySceneQuery<'_, '_>,
    mut sprite_mats: Option<MessageReader<'_, '_, AssetEvent<ColorMaterial>>>,
) {
    let spr_dirty = sprite_mats.as_mut().is_some_and(|r| r.read().count() > 0);
    if !matches!(
        activity.as_ref().mode,
        BackdropRefreshMode::Auto | BackdropRefreshMode::Throttled { .. }
    ) {
        *had_active_surface = false;
        return;
    }
    if !surfaces.has_any_visible_consumer(config.effective_quality()) {
        *had_active_surface = false;
        return;
    }
    if !*had_active_surface {
        *had_active_surface = true;
        activity.bump_reopen();
        let clear_dirty = clear_color.as_ref().is_some_and(DetectChanges::is_changed);
        if config.is_changed() || clear_dirty || spr_dirty || !dirty_scene.is_empty() {
            activity.bump_auto();
        }
        return;
    }
    let clear_dirty = clear_color.as_ref().is_some_and(DetectChanges::is_changed);
    if config.is_changed() || clear_dirty || spr_dirty || !dirty_scene.is_empty() {
        activity.bump_auto();
    }
}

type VibeAnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut GlassVibe,
        Option<&'static GlassSurface>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

/// Advances active [`GlassVibe`] optical phases strictly for visible, non-opaque glass panels.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn animate_glass_vibes(
    time: Option<Res<'_, Time>>,
    config: Res<'_, GlassConfig>,
    active_theme: Option<Res<'_, ActiveTheme>>,
    motion: Option<Res<'_, MotionSettings>>,
    mut vibes: VibeAnimQuery<'_, '_>,
) {
    if matches!(config.effective_quality(), GlassQuality::OpaqueFallback) {
        return;
    }
    if motion
        .as_deref()
        .is_some_and(|m| m.policy != MotionPolicy::Full)
    {
        return;
    }
    let dt = time
        .as_deref()
        .map_or(0.0, |t| t.delta_secs().clamp(0.0, 0.1));
    if dt <= 0.0 {
        return;
    }
    let theme_spec = active_theme.as_deref().map(ActiveTheme::spec);
    for (mut vibe, surf_opt, node_opt, vis_opt) in &mut vibes {
        if vibe.kind == GlassVibeKind::None || vibe.speed.abs() <= 1.0e-4 {
            continue;
        }
        if let Some(s) = surf_opt {
            if !is_glass_surface_active_blur(s, node_opt, vis_opt, theme_spec) {
                continue;
            }
        } else if node_opt.is_some_and(|n| n.display == Display::None)
            || vis_opt.is_some_and(|v| !v.get())
        {
            continue;
        }
        vibe.phase_secs = (vibe.phase_secs + dt * vibe.speed).rem_euclid(10_000.0);
    }
}

/// Canonical interning key for static [`super::GlassUiMaterial`] panels sharing identical backdrop
/// and uniform values (`phase_secs == 0.0`, no active `GlassVibe` animation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlassMaterialKey {
    backdrop_id: AssetId<Image>,
    tint: [u32; 4],
    rim_start: [u32; 4],
    rim_end: [u32; 4],
    optics: [u32; 4],
    flags: [u32; 4],
    vibes: [u32; 4],
    tilt: [u32; 4],
    contour_meta: [u32; 4],
    contour_params: [u32; 4],
}

impl GlassMaterialKey {
    /// Builds a bit-exact interning key from `(backdrop_id, uniform)`.
    #[inline]
    #[must_use]
    pub const fn from_parts(backdrop_id: AssetId<Image>, uniform: &GlassUniform) -> Self {
        Self {
            backdrop_id,
            tint: quantize_vec4_bits(uniform.tint),
            rim_start: quantize_vec4_bits(uniform.rim_start),
            rim_end: quantize_vec4_bits(uniform.rim_end),
            optics: quantize_vec4_bits(uniform.optics),
            flags: quantize_vec4_bits(uniform.flags),
            vibes: quantize_vec4_bits(uniform.vibes),
            tilt: quantize_vec4_bits(uniform.tilt),
            contour_meta: quantize_vec4_bits(uniform.contour_meta),
            contour_params: quantize_vec4_bits(uniform.contour_params),
        }
    }
}

pub(super) fn sync_camera_backdrop_pyramids(
    cameras: &Query<'_, '_, (Entity, &Camera, Option<&CameraBackdropBlur>)>,
    shared_bd: &BackdropBlurHandle,
    images: &mut Assets<Image>,
    desired_mips: u32,
    camera_handles: &mut Vec<(Entity, Handle<Image>)>,
    commands: &mut Commands<'_, '_>,
) -> (Option<Entity>, bool) {
    let mut primary_cam: Option<Entity> = None;
    let mut best_area = 0_u32;
    for (cam_ent, cam, _) in cameras {
        if cam.is_active {
            let area = cam
                .physical_viewport_size()
                .map_or(1, |s| s.x.saturating_mul(s.y));
            if primary_cam.is_none() || area > best_area {
                best_area = area;
                primary_cam = Some(cam_ent);
            }
        }
    }

    let mut backdrop_changed = false;
    for (cam_ent, cam, existing_bd) in cameras {
        if !cam.is_active {
            continue;
        }
        let is_primary = Some(cam_ent) == primary_cam;
        let handle = if let Some(cb) = existing_bd {
            cb.0.clone()
        } else if is_primary {
            let h = shared_bd.0.clone();
            commands
                .entity(cam_ent)
                .insert(CameraBackdropBlur(h.clone()));
            backdrop_changed = true;
            h
        } else {
            let sz = cam.physical_viewport_size().unwrap_or(UVec2::splat(8));
            let h = images.add(create_backdrop_mip_image(
                (sz.x >> 1).max(2),
                (sz.y >> 1).max(2),
                desired_mips,
            ));
            commands
                .entity(cam_ent)
                .insert(CameraBackdropBlur(h.clone()));
            backdrop_changed = true;
            h
        };

        if let Some(sz) = cam.physical_viewport_size()
            && sz.x >= 4
            && sz.y >= 4
        {
            let half_w = (sz.x >> 1).max(2);
            let half_h = (sz.y >> 1).max(2);
            let expected_mips = clamped_backdrop_mip_count(half_w, half_h, desired_mips);
            let needs_resize = images.get(&handle).is_some_and(|img| {
                img.texture_descriptor.size.width != half_w
                    || img.texture_descriptor.size.height != half_h
                    || img.texture_descriptor.mip_level_count != expected_mips
            });
            if needs_resize && let Some(mut img) = images.get_mut(&handle) {
                *img = create_backdrop_mip_image(half_w, half_h, expected_mips);
                backdrop_changed = true;
            }
        }
        camera_handles.push((cam_ent, handle));
    }

    (primary_cam, backdrop_changed)
}
