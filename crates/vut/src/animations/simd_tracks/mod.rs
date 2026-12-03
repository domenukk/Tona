//! 4-lane hardware SIMD [`SpringColor`], declarative [`KeyframePlayer`], and zero-relayout GPU
//! [`SlidingIndicator`] (shared by `SegmentedControl`, `Tabs`, `NavigationBar`, `NavigationRail`).

use bevy::{
    prelude::*,
    ui::{ComputedNode, UiGlobalTransform},
};
use vut_core::{
    KeyframeClip, MotionPolicy, RgbaColor, SimdVec4, SpringOklaba, SpringSpec, SpringVec4,
};

use super::motion_v2::{MIN_MOTION_SCALE, MotionClockOverride, MotionSettings, motion_dt_secs};
use crate::surfaces::SubtreeOpacity;

/// Base reference size (`px`) of an unscaled [`SlidingIndicator`] quad before GPU `UiTransform::scale`.
pub const SLIDING_INDICATOR_REF_PX: f32 = 64.0;

/// UI color component driven by a perceptual [`SpringColor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorTarget {
    /// Drives `BackgroundColor`.
    #[default]
    Background,
    /// Drives all four edges of `BorderColor`.
    Border,
    /// Drives `TextColor`.
    Text,
    /// Drives `ImageNode::color` (GPU vertex/fragment tint).
    ImageTint,
}

/// 4-lane hardware SIMD perceptual `OKLab + alpha` color spring component.
///
/// Steps `[L, a, b, alpha]` via [`SpringOklaba`] in parallel across CPU cores (`par_iter_mut`)
/// with zero muddy sRGB midpoints and zero `DerefMut` writes once settled.
#[derive(Component, Debug, Clone, Copy)]
pub struct SpringColor {
    /// Underlying 4-lane SIMD perceptual `OKLab` spring.
    pub spring: SpringOklaba,
    /// Target UI color component on the same entity.
    pub target_kind: ColorTarget,
}

impl SpringColor {
    /// Creates a background color spring starting settled at `initial`.
    #[must_use]
    pub fn background(initial: Color, spec: SpringSpec) -> Self {
        Self::new(initial, ColorTarget::Background, spec)
    }

    /// Creates a border color spring starting settled at `initial`.
    #[must_use]
    pub fn border(initial: Color, spec: SpringSpec) -> Self {
        Self::new(initial, ColorTarget::Border, spec)
    }

    /// Creates a text color spring starting settled at `initial`.
    #[must_use]
    pub fn text(initial: Color, spec: SpringSpec) -> Self {
        Self::new(initial, ColorTarget::Text, spec)
    }

    /// Creates a GPU `ImageNode` tint spring starting settled at `initial`.
    #[must_use]
    pub fn image_tint(initial: Color, spec: SpringSpec) -> Self {
        Self::new(initial, ColorTarget::ImageTint, spec)
    }

    /// Creates a color spring targeting `target_kind`.
    #[must_use]
    pub fn new(initial: Color, target_kind: ColorTarget, spec: SpringSpec) -> Self {
        Self {
            spring: SpringOklaba::new(bevy_to_rgba(initial), spec),
            target_kind,
        }
    }

    /// Creates a background color spring transitioning immediately from `from` to `to`.
    #[must_use]
    pub fn transition_bg(from: Color, to: Color, spec: SpringSpec) -> Self {
        let mut s = Self::background(from, spec);
        s.retarget(to);
        s
    }

    /// Smoothly retargets to `next` while preserving perceptual `OKLab` velocity.
    #[inline]
    pub fn retarget(&mut self, next: Color) {
        self.spring.retarget(bevy_to_rgba(next));
    }

    /// Snaps immediately to `next` with zero velocity.
    #[inline]
    pub fn snap(&mut self, next: Color) {
        self.spring.snap(bevy_to_rgba(next));
    }

    /// Returns `true` when all 4 perceptual color channels have settled.
    #[inline]
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.spring.is_settled()
    }
}

/// Declarative multi-stop GPU `UiTransform` + [`SubtreeOpacity`] timeline player.
///
/// Evaluates [`KeyframeClip`] stops using 4-lane hardware SIMD across CPU cores (`par_iter_mut`),
/// halting automatically when one-shot clips finish so `VutAppThrottler` sleeps at `0 Hz`.
#[derive(Component, Debug, Clone)]
#[require(UiTransform)]
pub struct KeyframePlayer {
    /// Keyframe timeline specification.
    pub clip: KeyframeClip,
    /// Elapsed playback time in seconds.
    pub elapsed_secs: f32,
    /// Playback rate multiplier (`1.0` = nominal).
    pub speed: f32,
    /// Whether playback is currently active.
    pub playing: bool,
    applied_final: bool,
}

impl KeyframePlayer {
    /// Creates an active [`KeyframePlayer`] running `clip` from `t = 0.0`.
    #[must_use]
    pub const fn new(clip: KeyframeClip) -> Self {
        Self {
            clip,
            elapsed_secs: 0.0,
            speed: 1.0,
            playing: true,
            applied_final: false,
        }
    }

    /// Sets a positive playback rate multiplier.
    #[must_use]
    pub const fn speed(mut self, speed: f32) -> Self {
        self.speed = if speed.is_finite() && speed > 0.01 {
            speed
        } else {
            1.0
        };
        self
    }

    /// Restarts the clip cleanly from `t = 0.0`.
    pub const fn restart(&mut self) {
        self.elapsed_secs = 0.0;
        self.playing = true;
        self.applied_final = false;
    }

    /// Returns `true` when actively advancing under `policy`.
    #[must_use]
    pub fn is_actively_animating(&self, policy: MotionPolicy) -> bool {
        self.playing && self.clip.is_active_at(self.elapsed_secs, policy)
    }
}

/// Visual shape mode for a GPU [`SlidingIndicator`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SlidingIndicatorKind {
    /// Full-item rounded background selection pill (`SegmentedControl`, expanded desktop `Sidebar`).
    Pill,
    /// Centered stadium capsule cradling a navigation item's leading icon (`NavigationBar`, `NavigationRail`).
    IconPill {
        /// Capsule width in logical `dp` (e.g. `56.0` on bottom bars, `52.0` on compact rails).
        width_px: f32,
        /// Capsule height in logical `dp` (e.g. `30.0` on bottom bars, `28.0` on compact rails).
        height_px: f32,
        /// Vertical offset from the item's top edge to the capsule's top edge in logical `dp`.
        top_inset_px: f32,
    },
    /// Crisp bottom accent bar of `thickness_px` anchored along the active tab's bottom edge (`Tabs`).
    BottomBar {
        /// Bar height in logical `px` (typically `2.0..=3.0`).
        thickness_px: f32,
    },
}

/// Marker attached to each selectable item inside a widget owning a [`SlidingIndicator`].
#[derive(Component, Debug, Clone, Copy)]
pub struct SlidingIndicatorItem {
    /// Owning container entity (`SegmentedControl`, `Tabs` bar, `NavigationBar`, or `NavigationRail`).
    pub owner: Entity,
    /// Zero-based item index.
    pub index: usize,
}

/// Zero-relayout 4-lane SIMD + GPU `UiTransform` gliding active indicator.
///
/// Tracks `[tx, ty, width_px, height_px]` in one 128-bit SIMD [`SpringVec4`], gliding smoothly on
/// active-item switches while staying pixel-locked (`0.0 px` lag) across live window resizes,
/// foldable transitions, and container hide/show toggles, with zero ECS writes once settled.
#[derive(Component, Debug, Clone, Copy)]
#[require(UiTransform)]
pub struct SlidingIndicator {
    /// Container entity whose [`SlidingIndicatorItem`] children define target slots.
    pub owner: Entity,
    /// Desired active item index.
    pub active_index: usize,
    /// Indicator geometry kind (`Pill`, `IconPill`, or `BottomBar`).
    pub kind: SlidingIndicatorKind,
    /// Perceptual spring tuning (`SpringSpec::SNAPPY` default).
    pub spec: SpringSpec,
    /// 4-lane SIMD spring holding `[tx_px, ty_px, width_px, height_px]` relative to top-left of `owner`.
    pub rect_spring: SpringVec4,
    /// `true` once frame-0 layout geometry has snapped into place.
    pub initialized: bool,
    last_active_index: usize,
    last_kind: SlidingIndicatorKind,
    was_visible: bool,
}

impl SlidingIndicator {
    /// Creates a new uninitialized pill indicator tracking `owner` at `active_index`.
    #[must_use]
    pub const fn pill(owner: Entity, active_index: usize) -> Self {
        Self {
            owner,
            active_index,
            kind: SlidingIndicatorKind::Pill,
            spec: SpringSpec::SNAPPY,
            rect_spring: SpringVec4::settled_array([
                0.0,
                0.0,
                SLIDING_INDICATOR_REF_PX,
                SLIDING_INDICATOR_REF_PX,
            ]),
            initialized: false,
            last_active_index: active_index,
            last_kind: SlidingIndicatorKind::Pill,
            was_visible: false,
        }
    }

    /// Creates a sleek stadium capsule indicator centered behind the active item's top icon slot.
    #[must_use]
    pub const fn icon_pill(
        owner: Entity,
        active_index: usize,
        width_px: f32,
        height_px: f32,
        top_inset_px: f32,
    ) -> Self {
        let kind = SlidingIndicatorKind::IconPill {
            width_px,
            height_px,
            top_inset_px,
        };
        Self {
            owner,
            active_index,
            kind,
            spec: SpringSpec::SNAPPY,
            rect_spring: SpringVec4::settled_array([0.0, 0.0, width_px, height_px]),
            initialized: false,
            last_active_index: active_index,
            last_kind: kind,
            was_visible: false,
        }
    }

    /// Creates a new bottom-bar indicator (`Tabs` active underline) of `thickness_px`.
    #[must_use]
    pub const fn bottom_bar(owner: Entity, active_index: usize, thickness_px: f32) -> Self {
        let kind = SlidingIndicatorKind::BottomBar { thickness_px };
        Self {
            owner,
            active_index,
            kind,
            spec: SpringSpec::SNAPPY,
            rect_spring: SpringVec4::settled_array([
                0.0,
                0.0,
                SLIDING_INDICATOR_REF_PX,
                thickness_px,
            ]),
            initialized: false,
            last_active_index: active_index,
            last_kind: kind,
            was_visible: false,
        }
    }

    /// Returns `true` when initialized and all 4 SIMD lanes have settled.
    #[inline]
    #[must_use]
    pub fn is_settled(&self) -> bool {
        !self.initialized || self.rect_spring.is_settled()
    }
}

#[inline]
fn bevy_to_rgba(c: Color) -> RgbaColor {
    let s = c.to_srgba();
    RgbaColor::new(s.red, s.green, s.blue, s.alpha)
}

#[inline]
const fn rgba_to_bevy(c: RgbaColor) -> Color {
    Color::srgba(c.r, c.g, c.b, c.a)
}

type SpringColorQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SpringColor,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut BorderColor>,
        Option<&'static mut TextColor>,
        Option<&'static mut ImageNode>,
    ),
>;

/// Advances all [`SpringColor`] components in parallel across CPU cores via 4-lane hardware SIMD.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_spring_colors(
    clock_override: Option<Res<'_, MotionClockOverride>>,
    real_time: Option<Res<'_, Time<Real>>>,
    virt_time: Option<Res<'_, Time>>,
    settings: Res<'_, MotionSettings>,
    mut query: SpringColorQuery<'_, '_>,
) {
    let dt = motion_dt_secs(
        clock_override.as_deref(),
        real_time.as_deref(),
        virt_time.as_deref(),
    );
    if dt <= 0.0 && !matches!(settings.policy, MotionPolicy::None) {
        return;
    }
    let policy = settings.policy;

    query
        .par_iter_mut()
        .for_each(|(mut sc, bg_opt, bc_opt, tc_opt, img_opt)| {
            if sc.as_ref().spring.is_exact_settled() {
                return;
            }
            sc.spring.step(dt, policy);
            let next = rgba_to_bevy(sc.as_ref().spring.current_rgba());
            match sc.as_ref().target_kind {
                ColorTarget::Background => {
                    if let Some(mut bg) = bg_opt
                        && bg.as_ref().0 != next
                    {
                        bg.0 = next;
                    }
                }
                ColorTarget::Border => {
                    let desired = BorderColor::all(next);
                    if let Some(mut bc) = bc_opt
                        && *bc.as_ref() != desired
                    {
                        *bc = desired;
                    }
                }
                ColorTarget::Text => {
                    if let Some(mut tc) = tc_opt
                        && tc.as_ref().0 != next
                    {
                        tc.0 = next;
                    }
                }
                ColorTarget::ImageTint => {
                    if let Some(mut img) = img_opt
                        && img.as_ref().color != next
                    {
                        img.color = next;
                    }
                }
            }
        });
}

type KeyframePlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut KeyframePlayer,
        &'static mut UiTransform,
        Option<&'static mut SubtreeOpacity>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

/// Advances all [`KeyframePlayer`] timelines in parallel across CPU cores using 4-lane SIMD
/// [`MotionPose::lerp`](vut_core::MotionPose::lerp) and GPU `UiTransform`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_keyframe_players(
    clock_override: Option<Res<'_, MotionClockOverride>>,
    real_time: Option<Res<'_, Time<Real>>>,
    virt_time: Option<Res<'_, Time>>,
    settings: Res<'_, MotionSettings>,
    mut query: KeyframePlayerQuery<'_, '_>,
) {
    let dt = motion_dt_secs(
        clock_override.as_deref(),
        real_time.as_deref(),
        virt_time.as_deref(),
    );
    let policy = settings.policy;

    query
        .par_iter_mut()
        .for_each(|(mut player, mut tf, op_opt, node_opt, vis_opt)| {
            let p_ref = player.as_ref();
            if !p_ref.playing && p_ref.applied_final {
                return;
            }
            // Energy saver: freeze looping keyframes while occluded/hidden (zero CPU/GPU churn).
            if matches!(
                p_ref.clip.playback,
                vut_core::KeyframePlayback::Loop | vut_core::KeyframePlayback::PingPong
            ) && (node_opt.is_some_and(|n| n.display == Display::None)
                || vis_opt.is_some_and(|v| !v.get()))
            {
                return;
            }
            let still_active = p_ref.clip.is_active_at(p_ref.elapsed_secs, policy);
            if !still_active && p_ref.applied_final {
                return;
            }
            let next_elapsed = if still_active && dt > 0.0 {
                p_ref.elapsed_secs + dt * p_ref.speed
            } else {
                p_ref.elapsed_secs
            };
            let pose = p_ref.clip.sample_at(next_elapsed, policy);
            let finished = !p_ref.clip.is_active_at(next_elapsed, policy);

            let pl = player.as_mut();
            pl.elapsed_secs = next_elapsed;
            if finished {
                if matches!(pl.clip.playback, vut_core::KeyframePlayback::Once) {
                    pl.playing = false;
                }
                pl.applied_final = true;
            } else {
                pl.applied_final = false;
            }

            let next_tf = UiTransform {
                translation: Val2::px(pose.offset[0], pose.offset[1]),
                scale: Vec2::new(
                    pose.scale[0].max(MIN_MOTION_SCALE),
                    pose.scale[1].max(MIN_MOTION_SCALE),
                ),
                rotation: Rot2::radians(pose.rotation),
            };
            if *tf.as_ref() != next_tf {
                *tf = next_tf;
            }
            if let Some(mut op) = op_opt
                && (op.as_ref().0 - pose.opacity).abs() > 1e-4
            {
                op.0 = pose.opacity;
            }
        });
}

#[inline]
fn logical_center_and_size(
    computed: &ComputedNode,
    gt: &UiGlobalTransform,
) -> Option<(Vec2, Vec2)> {
    let raw_inv = computed.inverse_scale_factor();
    let inv = if raw_inv.is_finite() && raw_inv > f32::EPSILON {
        raw_inv
    } else {
        1.0
    };
    let sz = computed.size() * inv;
    if sz.x <= 0.5 || sz.y <= 0.5 {
        return None;
    }
    Some((gt.translation * inv, sz))
}

/// Applies `[x, y, w, h]` onto an out-of-flow absolute indicator node: GPU `UiTransform::translation`
/// drives position while leaf `(width, height)` keeps pill corners crisp with zero sibling reflow.
#[inline]
fn apply_indicator_rect(
    rect: SimdVec4,
    owner_tl: Vec2,
    inv_scale: f32,
    node: &mut Mut<'_, Node>,
    ui_tf: &mut Mut<'_, UiTransform>,
    ui_gt_opt: Option<&mut Mut<'_, UiGlobalTransform>>,
) {
    let w = rect.z.max(1.0);
    let h = rect.w.max(1.0);
    let next_w = Val::Px(w);
    let next_h = Val::Px(h);
    if node.as_ref().width != next_w || node.as_ref().height != next_h {
        node.width = next_w;
        node.height = next_h;
    }
    let next_tf = UiTransform {
        translation: Val2::px(rect.x, rect.y),
        scale: Vec2::ONE,
        rotation: Rot2::IDENTITY,
    };
    if *ui_tf.as_ref() != next_tf {
        **ui_tf = next_tf;
    }
    // Synchronize post-layout `UiGlobalTransform` on this exact frame so resizes, fold switches,
    // and unhides never trail the active icon/label by even 1 frame.
    if let Some(ui_gt) = ui_gt_opt
        && inv_scale > f32::EPSILON
    {
        let phys_center = (owner_tl + Vec2::new(rect.x + w * 0.5, rect.y + h * 0.5)) / inv_scale;
        let cur_aff: bevy::math::Affine2 = (**ui_gt).into();
        if (cur_aff.translation - phys_center).length_squared() > 1.0e-3 {
            **ui_gt = UiGlobalTransform::from(bevy::math::Affine2 {
                matrix2: cur_aff.matrix2,
                translation: phys_center,
            });
        }
    }
}

type IndicatorOwnerGeomQuery<'w, 's> = Query<
    'w,
    's,
    (
        Ref<'static, ComputedNode>,
        Ref<'static, UiGlobalTransform>,
        Option<Ref<'static, Node>>,
        Option<Ref<'static, InheritedVisibility>>,
    ),
    Without<SlidingIndicator>,
>;

type IndicatorNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SlidingIndicator,
        &'static mut Node,
        &'static mut UiTransform,
        &'static mut Visibility,
        Option<&'static mut UiGlobalTransform>,
    ),
>;

type DirtyGeomFilter = Or<(
    Changed<ComputedNode>,
    Changed<UiGlobalTransform>,
    Changed<Node>,
)>;

/// Motion-clock bundle passed into [`update_sliding_indicators`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct IndicatorClock<'w> {
    clock_override: Option<Res<'w, MotionClockOverride>>,
    real_time: Option<Res<'w, Time<Real>>>,
    virt_time: Option<Res<'w, Time>>,
    settings: Res<'w, MotionSettings>,
}

impl core::fmt::Debug for IndicatorClock<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("IndicatorClock")
            .field("policy", &self.settings.policy)
            .finish_non_exhaustive()
    }
}

#[inline]
fn resolve_indicator_goal(kind: SlidingIndicatorKind, rel_tl: Vec2, item_size: Vec2) -> SimdVec4 {
    match kind {
        SlidingIndicatorKind::Pill => SimdVec4::new(rel_tl.x, rel_tl.y, item_size.x, item_size.y),
        SlidingIndicatorKind::IconPill {
            width_px,
            height_px,
            top_inset_px,
        } => {
            let pw = width_px.min(item_size.x).max(16.0);
            let ph = height_px.min(item_size.y).max(12.0);
            let px = rel_tl.x + (item_size.x - pw) * 0.5;
            let py = rel_tl.y + top_inset_px.clamp(0.0, (item_size.y - ph).max(0.0));
            SimdVec4::new(px, py, pw, ph)
        }
        SlidingIndicatorKind::BottomBar { thickness_px } => {
            let h = thickness_px.clamp(1.5, 6.0);
            SimdVec4::new(rel_tl.x, rel_tl.y + item_size.y - h, item_size.x, h)
        }
    }
}

/// Synchronizes and steps all [`SlidingIndicator`] pills/underlines in `PostUpdate` after layout.
///
/// Glides smoothly via 4-lane hardware SIMD [`SpringVec4`] on active-item switches while snapping
/// in-phase (`0.0 px` lag) on first mount, container hide/show, layout-mode switches, and live
/// window/fold/DPI resizes, skipping completely in `O(1)` on settled frames.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_sliding_indicators(
    clock: IndicatorClock<'_>,
    geom_q: IndicatorOwnerGeomQuery<'_, '_>,
    dirty_item_q: Query<
        '_,
        '_,
        (),
        (
            With<SlidingIndicatorItem>,
            Without<SlidingIndicator>,
            DirtyGeomFilter,
        ),
    >,
    items_q: Query<'_, '_, (Entity, &SlidingIndicatorItem)>,
    mut indicators: IndicatorNodeQuery<'_, '_>,
) {
    if indicators.is_empty() {
        return;
    }
    let items_shifted = !dirty_item_q.is_empty() || clock.settings.is_changed();
    let dt = motion_dt_secs(
        clock.clock_override.as_deref(),
        clock.real_time.as_deref(),
        clock.virt_time.as_deref(),
    );
    let policy = clock.settings.policy;

    for (mut ind, mut node, mut ui_tf, mut vis, mut ui_gt_opt) in &mut indicators {
        let owner = ind.as_ref().owner;
        let Ok((owner_cn, owner_gt, owner_node_opt, owner_vis_opt)) = geom_q.get(owner) else {
            continue;
        };
        let owner_shifted = owner_cn.is_changed()
            || owner_gt.is_changed()
            || owner_node_opt
                .as_ref()
                .is_some_and(DetectChanges::is_changed)
            || owner_vis_opt
                .as_ref()
                .is_some_and(DetectChanges::is_changed);
        if !items_shifted
            && !owner_shifted
            && ind.as_ref().initialized
            && !ind.is_changed()
            && ind.as_ref().rect_spring.is_exact_settled()
        {
            continue;
        }
        let owner_shown = owner_node_opt
            .as_deref()
            .is_none_or(|n| n.display != Display::None)
            && owner_vis_opt.as_deref().is_none_or(|iv| iv.get());
        let owner_box = owner_shown
            .then(|| logical_center_and_size(&owner_cn, &owner_gt))
            .flatten();
        let Some((owner_center, owner_size)) = owner_box else {
            if ind.as_ref().was_visible {
                ind.was_visible = false;
            }
            continue;
        };
        let inv = {
            let v = owner_cn.inverse_scale_factor();
            if v.is_finite() && v > f32::EPSILON {
                v
            } else {
                1.0
            }
        };
        let owner_tl = owner_center - owner_size * 0.5;
        let active_idx = ind.as_ref().active_index;
        let kind = ind.as_ref().kind;

        let mut target_rect: Option<SimdVec4> = None;
        for (item_ent, marker) in &items_q {
            if marker.owner == owner
                && marker.index == active_idx
                && let Ok((item_cn, item_gt, _, _)) = geom_q.get(item_ent)
                && let Some((item_center, item_size)) = logical_center_and_size(&item_cn, &item_gt)
            {
                let rel_tl = item_center - item_size * 0.5 - owner_tl;
                target_rect = Some(resolve_indicator_goal(kind, rel_tl, item_size));
                break;
            }
        }
        let Some(goal) = target_rect else {
            continue;
        };

        let just_shown = !ind.as_ref().initialized || !ind.as_ref().was_visible;
        let kind_changed = ind.as_ref().last_kind != kind;
        let selection_changed = ind.as_ref().last_active_index != active_idx;

        if just_shown || kind_changed || !matches!(policy, MotionPolicy::Full) {
            let needs_write = just_shown
                || kind_changed
                || (ind.as_ref().rect_spring.value - goal).length_squared() > 1e-4;
            if needs_write {
                ind.rect_spring.snap(goal);
                ind.initialized = true;
                ind.was_visible = true;
                ind.last_active_index = active_idx;
                ind.last_kind = kind;
                apply_indicator_rect(
                    goal,
                    owner_tl,
                    inv,
                    &mut node,
                    &mut ui_tf,
                    ui_gt_opt.as_mut(),
                );
            }
            if *vis.as_ref() != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
            continue;
        }

        if *vis.as_ref() != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }

        if selection_changed {
            ind.last_active_index = active_idx;
            ind.rect_spring.retarget(goal);
        } else {
            // Same active item, container resized/reflowed: keep indicator 100% locked to the
            // item's frame (shifting any simultaneous in-flight tab transition by the exact delta)
            // so icons and labels never drift outside their active pill during resize or fold!
            let shift = goal - ind.as_ref().rect_spring.target;
            if shift.length_squared() > 1e-4 {
                if ind.as_ref().rect_spring.is_exact_settled() {
                    ind.rect_spring.snap(goal);
                    apply_indicator_rect(
                        goal,
                        owner_tl,
                        inv,
                        &mut node,
                        &mut ui_tf,
                        ui_gt_opt.as_mut(),
                    );
                    continue;
                }
                ind.rect_spring.value += shift;
                ind.rect_spring.target = goal;
            }
        }

        if ind.as_ref().rect_spring.is_exact_settled() {
            continue;
        }
        let spec = ind.as_ref().spec;
        if dt > 0.0 {
            ind.rect_spring.step(dt, spec, policy);
        }
        let cur = ind.as_ref().rect_spring.value;
        apply_indicator_rect(
            cur,
            owner_tl,
            inv,
            &mut node,
            &mut ui_tf,
            ui_gt_opt.as_mut(),
        );
    }
}
