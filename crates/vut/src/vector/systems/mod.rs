//! Zero-idle-churn ECS synchronization and playback systems for [`SvgSurface`] and [`AnimatedVectorPlayer`].

use bevy::{prelude::*, ui::ComputedNode};
use vut_core::{MotionPolicy, TextDirection, VectorPlayback};

use super::{
    AnimatedVectorPlayer, SvgAsset, SvgRasterCache, SvgSource, SvgSurface,
    raster::{
        SvgCacheKey, color_to_rgba8, rasterize_svg_bytes, rasterize_vector_document,
        sanitize_raster_dims, upload_animated_frame,
    },
};
use crate::{
    Interaction,
    animations::MotionSettings,
    responsive::TextDirectionRes,
    signals::{OnChange, Signal, SignalCommandsExt},
    surfaces::SubtreeOpacity,
    theme::{ActiveTheme, InheritedThemeScope, InkRole, ThemeScope, ThemeScopeTable},
};

/// Maximum frame delta clamped when stepping vector animations (`100 ms`).
const MAX_ANIM_DT_SECS: f32 = 0.10;
/// Minimum timeline duration for controlled toggle/hover scrub transitions (`140 ms`).
const MIN_SCRUB_DUR_SECS: f32 = 0.14;

type SvgNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut SvgSurface,
        Ref<'static, ComputedNode>,
        &'static mut ImageNode,
        Option<Ref<'static, SubtreeOpacity>>,
        Option<Ref<'static, InheritedThemeScope>>,
    ),
>;

/// Tracks continuous [`UiScale`] zoom sweeps for deferred crisp SVG re-rasterization.
///
/// Allows static [`SvgSurface`] widgets to stretch their already-bound GPU textures during active
/// multi-frame zoom animations (with octave LOD steps past `2x`) and crisp-rasterize once at
/// exact 1:1 physical pixels when zoom settles.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct SvgZoomSettleState {
    last_ui_scale_bits: Option<u32>,
    consecutive_scale_frames: u8,
    settle_frames_remaining: u8,
}

impl SvgZoomSettleState {
    /// Returns `true` while a deferred crisp 1:1 SVG re-rasterization is awaiting [`UiScale`] settle.
    #[inline]
    #[must_use]
    pub const fn is_settling(&self) -> bool {
        self.settle_frames_remaining > 0
    }
}

/// Internal system parameter bundling theme, scope, [`UiScale`], and text-direction lookups for vector widgets.
#[derive(bevy::ecs::system::SystemParam)]
pub struct SvgThemeEnv<'w, 's> {
    active_theme: Option<Res<'w, ActiveTheme>>,
    registry: Option<Res<'w, crate::theme::ThemeRegistryRes>>,
    scope_table: Option<Res<'w, ThemeScopeTable>>,
    scopes: Query<'w, 's, &'static ThemeScope>,
    parents: Query<'w, 's, &'static ChildOf>,
    changed_scopes: Query<'w, 's, Entity, Changed<ThemeScope>>,
    direction: Option<Res<'w, TextDirectionRes>>,
    ui_scale: Option<Res<'w, UiScale>>,
}

impl core::fmt::Debug for SvgThemeEnv<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SvgThemeEnv").finish_non_exhaustive()
    }
}

/// Internal system parameter bundling clock, deterministic override, [`MotionSettings`], and modality.
#[derive(bevy::ecs::system::SystemParam)]
pub struct SvgAnimClock<'w> {
    clock_override: Option<Res<'w, crate::animations::MotionClockOverride>>,
    real_time: Option<Res<'w, Time<Real>>>,
    virt_time: Option<Res<'w, Time>>,
    motion: Option<Res<'w, MotionSettings>>,
    modality: Option<Res<'w, crate::touch::InputModality>>,
}

impl core::fmt::Debug for SvgAnimClock<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SvgAnimClock").finish_non_exhaustive()
    }
}

impl SvgThemeEnv<'_, '_> {
    fn is_global_dirty(&self) -> bool {
        self.active_theme
            .as_ref()
            .is_some_and(DetectChanges::is_changed)
            || !self.changed_scopes.is_empty()
            || self
                .direction
                .as_ref()
                .is_some_and(DetectChanges::is_changed)
    }

    fn is_rtl(&self) -> bool {
        self.direction
            .as_deref()
            .is_some_and(|d| d.0 == TextDirection::Rtl)
    }

    fn resolve_ink(
        &self,
        entity: Entity,
        ink: Option<InkRole>,
        color_override: Option<Color>,
        scope: Option<&InheritedThemeScope>,
    ) -> Color {
        if let Some(c) = color_override {
            return c;
        }
        let Some(role) = ink else {
            return Color::WHITE;
        };
        let Some(active) = self.active_theme.as_deref() else {
            return Color::WHITE;
        };
        let global = active.spec();
        let spec = if let (Some(inh), Some(tbl)) = (scope, self.scope_table.as_deref())
            && inh.0 != 0
        {
            crate::theme::resolve_entity_theme_fast(Some(inh), global, tbl)
        } else if let Some(reg) = self.registry.as_deref() {
            crate::theme::resolve_entity_theme(entity, global, &reg.0, &self.parents, &self.scopes)
        } else {
            global
        };
        let rgba = crate::theme::ThemedStyle::resolve_ink(role, spec);
        Color::srgba(rgba.r, rgba.g, rgba.b, rgba.a)
    }
}

/// Synchronizes static and asset-backed [`SvgSurface`] widgets with [`SvgRasterCache`].
///
/// Runs zero rasterizations and performs zero `DerefMut` writes on steady frames.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_svg_surfaces(
    env: SvgThemeEnv<'_, '_>,
    mut asset_events: Option<MessageReader<'_, '_, AssetEvent<SvgAsset>>>,
    svg_assets: Option<Res<'_, Assets<SvgAsset>>>,
    mut images: ResMut<'_, Assets<Image>>,
    mut cache: ResMut<'_, SvgRasterCache>,
    mut zoom_settle: Option<ResMut<'_, SvgZoomSettleState>>,
    mut query: SvgNodeQuery<'_, '_>,
) {
    let cur_scale_bits = crate::touch::sanitize_ui_scale(env.ui_scale.as_deref()).to_bits();
    let (continuous_zoom_in_flight, just_settled) = if let Some(ref mut zs) = zoom_settle {
        let scale_changed = match zs.as_ref().last_ui_scale_bits {
            None => {
                zs.last_ui_scale_bits = Some(cur_scale_bits);
                false
            }
            Some(prev) if prev != cur_scale_bits => {
                zs.last_ui_scale_bits = Some(cur_scale_bits);
                zs.consecutive_scale_frames =
                    zs.as_ref().consecutive_scale_frames.saturating_add(1);
                true
            }
            Some(_) => {
                if zs.as_ref().consecutive_scale_frames != 0 {
                    zs.consecutive_scale_frames = 0;
                }
                false
            }
        };
        let in_flight = scale_changed && zs.as_ref().consecutive_scale_frames >= 2;
        let settled_now = !scale_changed && zs.as_ref().settle_frames_remaining == 1;
        if !scale_changed && zs.as_ref().settle_frames_remaining > 0 {
            zs.settle_frames_remaining -= 1;
        }
        (in_flight, settled_now)
    } else {
        (false, false)
    };

    let assets_changed = asset_events.as_mut().is_some_and(|r| r.read().count() > 0);
    let global_dirty = env.is_global_dirty() || assets_changed;
    let is_rtl = env.is_rtl();
    let mut deferred_any = false;

    for (entity, mut surf, computed, mut img_node, sub_op, scope) in &mut query {
        let local_dirty = surf.is_changed()
            || computed.is_changed()
            || sub_op.as_ref().is_some_and(DetectChanges::is_changed)
            || scope.as_ref().is_some_and(DetectChanges::is_changed);
        let settle_dirty = just_settled && surf.as_ref().last_key.is_some();
        if !global_dirty && !local_dirty && !settle_dirty {
            continue;
        }
        let s_ref = surf.as_ref();
        let flip_x = s_ref.mirror_in_rtl && is_rtl;
        let alpha = (s_ref.opacity * sub_op.as_deref().map_or(1.0, |o| o.0)).clamp(0.0, 1.0);
        let ink_color = env.resolve_ink(entity, s_ref.ink, s_ref.color_override, scope.as_deref());
        let gpu_tintable = s_ref.source.is_gpu_tintable();
        let desired_tint = if gpu_tintable {
            let s = ink_color.to_srgba();
            Color::srgba(s.red, s.green, s.blue, (s.alpha * alpha).clamp(0.0, 1.0))
        } else {
            Color::srgba(1.0, 1.0, 1.0, alpha)
        };
        if img_node.as_ref().flip_x != flip_x {
            img_node.flip_x = flip_x;
        }
        if img_node.as_ref().color != desired_tint {
            img_node.color = desired_tint;
        }

        let Some((w, h)) = sanitize_raster_dims(computed.content_box().size()) else {
            continue;
        };
        let cc = if gpu_tintable {
            [u8::MAX; 4]
        } else {
            color_to_rgba8(ink_color)
        };
        let content_hash = match &s_ref.source {
            SvgSource::Markup { hash, .. }
            | SvgSource::Bytes { hash, .. }
            | SvgSource::Document { hash, .. } => *hash,
            SvgSource::Asset(handle) => {
                let Some(asset) = svg_assets.as_deref().and_then(|a| a.get(handle)) else {
                    continue;
                };
                asset.content_hash
            }
        };
        let key = SvgCacheKey {
            content_hash,
            width_px: w,
            height_px: h,
            current_color: cc,
            fit: s_ref.fit,
        };
        if s_ref.last_key == Some(key) && images.contains(&img_node.as_ref().image) {
            continue;
        }

        // During multi-frame smooth `UiScale` zoom sweeps, avoid re-parsing XML and CPU-rasterizing
        // every intermediate 1-px step unless already cached or crossing a 2x octave boundary.
        if continuous_zoom_in_flight
            && !cache.contains_live(&key, &images)
            && let Some(prev_key) = s_ref.last_key
            && prev_key.content_hash == key.content_hash
            && prev_key.current_color == key.current_color
            && prev_key.fit == key.fit
            && images.contains(&img_node.as_ref().image)
        {
            #[expect(
                clippy::cast_precision_loss,
                reason = "Clamped u32 <= 2048 is exact in f32"
            )]
            let rw = (w as f32) / (prev_key.width_px.max(1) as f32);
            #[expect(
                clippy::cast_precision_loss,
                reason = "Clamped u32 <= 2048 is exact in f32"
            )]
            let rh = (h as f32) / (prev_key.height_px.max(1) as f32);
            deferred_any = true;
            if (0.5..=2.0).contains(&rw) && (0.5..=2.0).contains(&rh) {
                continue;
            }
        }

        let fit = s_ref.fit;
        let handle_opt = cache.get_or_insert(key, &mut images, || match &s_ref.source {
            SvgSource::Markup { svg, .. } => rasterize_svg_bytes(svg.as_bytes(), w, h, cc, fit),
            SvgSource::Bytes { data, .. } => rasterize_svg_bytes(data, w, h, cc, fit),
            SvgSource::Document { doc, .. } => rasterize_vector_document(doc, w, h, cc, fit),
            SvgSource::Asset(h_asset) => {
                let asset = svg_assets.as_deref()?.get(h_asset)?;
                rasterize_svg_bytes(&asset.bytes, w, h, cc, fit)
            }
        });
        if let Some(handle) = handle_opt {
            if img_node.as_ref().image != handle {
                img_node.image = handle;
            }
            surf.last_key = Some(key);
        }
    }

    if deferred_any
        && let Some(ref mut zs) = zoom_settle
        && zs.as_ref().settle_frames_remaining != 2
    {
        zs.settle_frames_remaining = 2;
    }
}

type AnimPlayerNodeState = (
    Option<&'static Node>,
    Option<&'static InheritedVisibility>,
    Option<Ref<'static, Interaction>>,
    Option<Ref<'static, SubtreeOpacity>>,
    Option<Ref<'static, InheritedThemeScope>>,
);

type AnimPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut AnimatedVectorPlayer,
        Ref<'static, ComputedNode>,
        &'static mut ImageNode,
        Option<&'static mut UiTransform>,
        AnimPlayerNodeState,
    ),
>;

/// Advances and renders active [`AnimatedVectorPlayer`] instances.
///
/// Automatically routes single-group transform/opacity animations (`can_use_gpu_compositor`)
/// onto a 100% pure-GPU fast path (`SvgRasterCache` shared texture + GPU `UiTransform` + tint,
/// zero per-frame CPU rasterization or texture upload), and runs multi-node/morph/trim timelines
/// through a zero-clone `evaluate_*_into` + SIMD `tiny_skia` pipeline with `0 Hz` idle settle.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_animated_vectors(
    clock: SvgAnimClock<'_>,
    env: SvgThemeEnv<'_, '_>,
    svg_assets: Option<Res<'_, Assets<SvgAsset>>>,
    mut images: ResMut<'_, Assets<Image>>,
    mut cache: ResMut<'_, SvgRasterCache>,
    mut posed_scratch: Local<'_, vut_core::VectorDocument>,
    mut query: AnimPlayerQuery<'_, '_>,
) {
    let raw_dt = crate::animations::motion_v2::motion_dt_secs(
        clock.clock_override.as_deref(),
        clock.real_time.as_deref(),
        clock.virt_time.as_deref(),
    );
    let dt = raw_dt.clamp(0.0, MAX_ANIM_DT_SECS);
    let motion_changed = clock.motion.as_ref().is_some_and(DetectChanges::is_changed);
    let modality_changed = clock
        .modality
        .as_ref()
        .is_some_and(DetectChanges::is_changed);
    let suppress_hover = clock
        .modality
        .as_deref()
        .is_some_and(|m| m.suppress_hover());
    let policy = clock
        .motion
        .as_deref()
        .map_or(MotionPolicy::Full, |m| m.policy);
    let global_dirty = env.is_global_dirty() || motion_changed || modality_changed;
    let is_rtl = env.is_rtl();

    for (
        entity,
        mut player,
        computed,
        mut img_node,
        ui_tf_opt,
        (node_opt, vis_opt, interaction, sub_op, scope),
    ) in &mut query
    {
        // Fast O(1) idle-settled skip: avoids Arc::clone, tree-walking `uses_only_current_color`,
        // `evaluate_*_into`, and full `content_hash` hashing on static frames (WASM/WebGPU win).
        let local_dirty = player.is_changed()
            || computed.is_changed()
            || sub_op.as_ref().is_some_and(DetectChanges::is_changed)
            || scope.as_ref().is_some_and(DetectChanges::is_changed)
            || (player.as_ref().play_on_hover
                && interaction.as_ref().is_some_and(DetectChanges::is_changed));
        if !global_dirty
            && !local_dirty
            && player.as_ref().animation.is_some()
            && player.as_ref().last_pose_key.is_some()
            && !player.as_ref().is_actively_animating(policy)
            && images.contains(&img_node.as_ref().image)
        {
            continue;
        }
        // Energy saver: skip occluded/hidden looping vector animations (zero CPU raster or GPU writes).
        let is_occluded = node_opt.is_some_and(|n| n.display == Display::None)
            || vis_opt.is_some_and(|v| !v.get())
            || sub_op.as_deref().is_some_and(|o| o.0 <= 0.002);
        if is_occluded
            && matches!(
                player.as_ref().playback,
                VectorPlayback::Loop | VectorPlayback::PingPong
            )
            && player.as_ref().last_pose_key.is_some()
        {
            continue;
        }
        // Hydrate async `.svg` asset when ready.
        if player.as_ref().animation.is_none()
            && let Some(ref h_asset) = player.as_ref().asset
            && let Some(asset) = svg_assets.as_deref().and_then(|a| a.get(h_asset))
        {
            if let Some(ref anim) = asset.animation {
                player.animation = Some(anim.clone());
                player.playback = anim.playback;
            } else {
                match core::str::from_utf8(&asset.bytes) {
                    Ok(utf8) => match vut_core::AnimatedVector::from_svg_str(utf8) {
                        Ok(parsed) => {
                            player.animation = Some(alloc::sync::Arc::new(parsed));
                        }
                        Err(err) => {
                            tracing::debug!(
                                ?entity,
                                "Failed to parse SVG asset into AnimatedVector: {err}"
                            );
                        }
                    },
                    Err(err) => {
                        tracing::trace!(
                            ?entity,
                            "Skipping AnimatedVector hydration for binary SVGZ asset: {err}"
                        );
                    }
                }
            }
        }

        // Hover-scrub target update without redundant writes (suppress sticky touch hover).
        if player.as_ref().play_on_hover
            && let Some(inter_ref) = interaction.as_deref()
        {
            let desired = match *inter_ref {
                Interaction::Pressed => 1.0,
                Interaction::Hovered if !suppress_hover => 1.0,
                Interaction::Hovered | Interaction::None => 0.0,
            };
            if player.as_ref().target_progress != Some(desired) {
                player.target_progress = Some(desired);
            }
        }

        let flip_x = player.as_ref().mirror_in_rtl && is_rtl;
        let base_alpha =
            (player.as_ref().opacity * sub_op.as_deref().map_or(1.0, |o| o.0)).clamp(0.0, 1.0);
        if img_node.as_ref().flip_x != flip_x {
            img_node.flip_x = flip_x;
        }

        let Some(anim) = player.as_ref().animation.clone() else {
            continue;
        };

        // Advance time or spring-smoothed controlled progress strictly when non-settled.
        step_player_clock(&mut player, &anim, dt, policy);

        let Some((w, h)) = sanitize_raster_dims(computed.content_box().size()) else {
            continue;
        };
        let p_ref = player.as_ref();
        let ink_color = env.resolve_ink(entity, p_ref.ink, p_ref.color_override, scope.as_deref());
        let gpu_tintable = anim.document.uses_only_current_color();
        let cc = if gpu_tintable {
            [u8::MAX; 4]
        } else {
            color_to_rgba8(ink_color)
        };

        // Pure-GPU zero-raster compositor fast path: rasterize static base document ONCE into
        // `SvgRasterCache` and drive rotation/scale/translation/opacity/color strictly on the GPU!
        if let Some(mut ui_tf) = ui_tf_opt
            && let Some(gpu) = anim.sample_gpu_compositor(
                p_ref.elapsed_secs,
                p_ref.playback,
                p_ref.current_progress,
                policy,
            )
        {
            let base_hash = anim.document.content_hash();
            let base_key = (base_hash, w, h, cc, p_ref.fit);
            if p_ref.last_pose_key != Some(base_key) || !images.contains(&img_node.as_ref().image) {
                promote_settled_to_cache(
                    &mut player,
                    &mut img_node,
                    &anim.document,
                    base_key,
                    &mut images,
                    &mut cache,
                );
            }
            let rtl_sign = if flip_x { -1.0 } else { 1.0 };
            let next_tf = UiTransform {
                translation: Val2::percent(gpu.translate_pct[0] * rtl_sign, gpu.translate_pct[1]),
                scale: Vec2::new(
                    gpu.scale[0].max(crate::animations::MIN_MOTION_SCALE),
                    gpu.scale[1].max(crate::animations::MIN_MOTION_SCALE),
                ),
                rotation: Rot2::radians(gpu.rotation_rad * rtl_sign),
            };
            if *ui_tf.as_ref() != next_tf {
                *ui_tf = next_tf;
            }
            let eff_a = (base_alpha * gpu.opacity).clamp(0.0, 1.0);
            let gpu_tint = if gpu_tintable {
                let s = ink_color.to_srgba();
                Color::srgba(s.red, s.green, s.blue, (s.alpha * eff_a).clamp(0.0, 1.0))
            } else {
                Color::srgba(1.0, 1.0, 1.0, eff_a)
            };
            if img_node.as_ref().color != gpu_tint {
                img_node.color = gpu_tint;
            }
            continue;
        }

        let desired_tint = if gpu_tintable {
            let s = ink_color.to_srgba();
            Color::srgba(
                s.red,
                s.green,
                s.blue,
                (s.alpha * base_alpha).clamp(0.0, 1.0),
            )
        } else {
            Color::srgba(1.0, 1.0, 1.0, base_alpha)
        };
        if img_node.as_ref().color != desired_tint {
            img_node.color = desired_tint;
        }

        // Zero-clone SIMD path-morph / trim / multi-layer evaluation reusing `posed_scratch`.
        if matches!(p_ref.playback, VectorPlayback::Controlled) {
            anim.evaluate_progress_into(p_ref.current_progress, &mut posed_scratch);
        } else {
            anim.evaluate_with_playback_into(
                p_ref.elapsed_secs,
                p_ref.playback,
                policy,
                &mut posed_scratch,
            );
        }
        let pose_hash = posed_scratch.content_hash();
        let pose_key = (pose_hash, w, h, cc, p_ref.fit);
        if p_ref.last_pose_key == Some(pose_key) && images.contains(&img_node.as_ref().image) {
            continue;
        }

        // Update a single persistent `Handle<Image>` in place (`queue.write_texture`) so Bevy's UI
        // extractor never drops a frame switching between freshly inserted `AssetId<Image>`s and
        // continuous `bind_progress` scrubs never churn the shared static `SvgRasterCache`.
        let fit = p_ref.fit;
        if let Some(pixmap) = rasterize_vector_document(&posed_scratch, w, h, cc, fit) {
            let handle = upload_animated_frame(&mut player.private_image, &mut images, pixmap);
            if img_node.as_ref().image != handle {
                img_node.image = handle;
            }
            player.last_pose_key = Some(pose_key);
        }
    }
}

fn promote_settled_to_cache(
    player: &mut Mut<'_, AnimatedVectorPlayer>,
    img_node: &mut Mut<'_, ImageNode>,
    posed: &vut_core::VectorDocument,
    pose_key: (u64, u32, u32, [u8; 4], vut_core::SvgFitMode),
    images: &mut Assets<Image>,
    cache: &mut SvgRasterCache,
) {
    let (content_hash, width_px, height_px, current_color, fit) = pose_key;
    let cache_key = SvgCacheKey {
        content_hash,
        width_px,
        height_px,
        current_color,
        fit,
    };
    if let Some(shared) = cache.get_or_insert(cache_key, images, || {
        rasterize_vector_document(posed, width_px, height_px, current_color, fit)
    }) {
        if img_node.as_ref().image != shared {
            img_node.image = shared;
        }
        if let Some(old_priv) = player.private_image.take() {
            drop(images.remove(&old_priv));
        }
        player.last_pose_key = Some(pose_key);
    }
}

fn step_player_clock(
    player: &mut Mut<'_, AnimatedVectorPlayer>,
    anim: &vut_core::AnimatedVector,
    dt: f32,
    policy: MotionPolicy,
) {
    let p_ref = player.as_ref();
    if matches!(p_ref.playback, VectorPlayback::Controlled) {
        if let Some(target) = p_ref.target_progress {
            let mut sp = vut_core::SpringState {
                value: p_ref.current_progress,
                velocity: p_ref.progress_velocity,
                target,
            };
            if sp.is_settled() {
                if (p_ref.current_progress - target).abs() > 0.0 || p_ref.progress_velocity != 0.0 {
                    player.current_progress = target;
                    player.progress_velocity = 0.0;
                }
                return;
            }
            if matches!(policy, MotionPolicy::None) {
                player.current_progress = target;
                player.progress_velocity = 0.0;
                return;
            }
            if dt <= 0.0 {
                return;
            }
            let response = (anim.duration_secs.max(MIN_SCRUB_DUR_SECS) / p_ref.speed.max(0.05))
                .clamp(0.08, 1.5);
            let spec = vut_core::SpringSpec::new(response, 1.0);
            sp.step(dt, spec, policy);
            player.current_progress = sp.value.clamp(0.0, 1.0);
            player.progress_velocity = sp.velocity;
        }
        return;
    }

    if !p_ref.is_actively_animating(policy) || dt <= 0.0 {
        return;
    }
    let delta = dt * p_ref.speed;
    match p_ref.playback {
        VectorPlayback::Once => {
            let next = (p_ref.elapsed_secs + delta).min(anim.duration_secs);
            player.elapsed_secs = next;
            if next >= anim.duration_secs {
                player.playing = false;
            }
        }
        VectorPlayback::Loop => {
            let span = anim.duration_secs.max(0.001);
            player.elapsed_secs = (p_ref.elapsed_secs + delta).rem_euclid(span);
        }
        VectorPlayback::PingPong => {
            let span = (anim.duration_secs * 2.0).max(0.002);
            player.elapsed_secs = (p_ref.elapsed_secs + delta).rem_euclid(span);
        }
        VectorPlayback::Controlled => {}
    }
}

/// Query tuple used by [`any_animated_vector_active`] to skip hidden/occluded vector timelines.
pub type ActiveVectorQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static AnimatedVectorPlayer,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
        Option<&'static SubtreeOpacity>,
    ),
>;

/// Returns `true` when any *visible* [`AnimatedVectorPlayer`] is actively advancing under `policy`.
#[must_use]
pub fn any_animated_vector_active(
    players: &ActiveVectorQuery<'_, '_>,
    policy: MotionPolicy,
) -> bool {
    players.iter().any(|(p, node_opt, vis_opt, sub_op)| {
        node_opt.is_none_or(|n| n.display != Display::None)
            && vis_opt.is_none_or(|iv| iv.get())
            && sub_op.is_none_or(|o| o.0 > 0.002)
            && p.is_actively_animating(policy)
    })
}

pub(super) fn attach_animated_vector_bindings(
    commands: &mut Commands<'_, '_>,
    owner: Entity,
    bind_toggle: Option<Entity>,
    bind_progress: Option<Entity>,
) {
    if let Some(sig) = bind_toggle {
        // Hydrate initial boolean value on frame 0 without animating from the wrong state.
        commands.queue(move |world: &mut World| {
            let init = world.get::<Signal<bool>>(sig).map(|s| s.value);
            if let (Some(val), Some(mut player)) =
                (init, world.get_mut::<AnimatedVectorPlayer>(owner))
            {
                let p = if val { 1.0 } else { 0.0 };
                player.set_progress(p);
            }
        });
        commands.observe_signal_scoped(
            sig,
            owner,
            move |trigger: On<'_, '_, OnChange<bool>>,
                  mut players: Query<'_, '_, &mut AnimatedVectorPlayer>,
                  #[cfg(feature = "throttler")] mut throttler: Option<
                ResMut<'_, crate::throttler::VutAppThrottler>,
            >| {
                if let Ok(mut p) = players.get_mut(owner) {
                    p.animate_to_progress(if trigger.new_value { 1.0 } else { 0.0 });
                    #[cfg(feature = "throttler")]
                    if let Some(ref mut t) = throttler {
                        t.wake_up();
                    }
                }
            },
        );
    }

    if let Some(sig) = bind_progress {
        commands.queue(move |world: &mut World| {
            let init = world.get::<Signal<f32>>(sig).map(|s| s.value);
            if let (Some(val), Some(mut player)) =
                (init, world.get_mut::<AnimatedVectorPlayer>(owner))
            {
                player.set_progress(val);
            }
        });
        commands.observe_signal_scoped(
            sig,
            owner,
            move |trigger: On<'_, '_, OnChange<f32>>,
                  mut players: Query<'_, '_, &mut AnimatedVectorPlayer>,
                  #[cfg(feature = "throttler")] mut throttler: Option<
                ResMut<'_, crate::throttler::VutAppThrottler>,
            >| {
                if let Ok(mut p) = players.get_mut(owner) {
                    p.set_progress(trigger.new_value);
                    #[cfg(feature = "throttler")]
                    if let Some(ref mut t) = throttler {
                        t.wake_up();
                    }
                }
            },
        );
    }
}
