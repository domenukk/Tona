//! Physics-based GPU motion: 4-lane SIMD [`SpringTransform`], tabular [`AnimatedNumber`],
//! [`Presence`] enter/exit choreography, post-layout [`FlipLayout`] glides, and [`MotionSettings`].

use core::fmt::Write as _;

use bevy::prelude::*;
use vut_core::{
    FlipDelta, MotionPolicy, MotionPreset, OpacityEnvelope, PresencePhase, SimdVec4,
    SpringPropagator, SpringSpec, SpringState, SpringVec4, TextDirection,
};

use crate::surfaces::SubtreeOpacity;

/// Minimum safe visual scale preventing degenerate singular matrices in `UiTransform`.
pub const MIN_MOTION_SCALE: f32 = 0.01;

/// Global motion accessibility policy resource (`Full`, `Reduced`, or `None`).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MotionSettings {
    /// Active motion policy (synced automatically from `A11yPreferencesRes.0.reduced_motion`).
    pub policy: MotionPolicy,
}

/// Optional deterministic timestep override (`None` in live apps; `Some(1.0 / fps)` for
/// frame-exact offline video recording immune to host scheduler jitter).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct MotionClockOverride {
    /// Fixed positive frame step in seconds when deterministic stepping is enabled.
    pub fixed_dt_secs: Option<f32>,
}

/// Velocity-preserving analytical spring driving GPU `UiTransform` translation, 2D scale, and
/// rotation with zero Taffy layout reflow.
///
/// Steps `(tx, ty, scale, scale_y)` simultaneously via a single 4-lane hardware SIMD
/// [`SpringVec4`] FMA across CPU cores (`Query::par_iter_mut()`), performing zero `DerefMut`
/// writes once settled.
#[derive(Component, Debug, Clone, Copy)]
#[require(UiTransform)]
pub struct SpringTransform {
    /// Horizontal translation spring (logical px).
    pub tx: SpringState,
    /// Vertical translation spring (logical px).
    pub ty: SpringState,
    /// Primary (X or uniform) scale spring (`1.0` rest).
    pub scale: SpringState,
    /// Vertical scale spring (`1.0` rest; tracks `scale` on uniform calls or independent on 2D FLIP/hero).
    pub scale_y: SpringState,
    /// Rotation spring in radians (`0.0` rest).
    pub rotation: SpringState,
    /// Perceptual spring tuning `(response_secs, damping_ratio)`.
    pub spec: SpringSpec,
    /// When `true`, `scale_y` steps independently from `scale` (2D aspect-ratio FLIP/hero morphs).
    pub anisotropic_scale: bool,
}

impl Default for SpringTransform {
    fn default() -> Self {
        Self::settled(SpringSpec::SMOOTH)
    }
}

impl SpringTransform {
    /// Constructs a settled spring transform at identity.
    #[must_use]
    pub const fn settled(spec: SpringSpec) -> Self {
        Self {
            tx: SpringState::settled(0.0),
            ty: SpringState::settled(0.0),
            scale: SpringState::settled(1.0),
            scale_y: SpringState::settled(1.0),
            rotation: SpringState::settled(0.0),
            spec,
            anisotropic_scale: false,
        }
    }

    /// Constructs a spring starting at `initial_offset` and gliding to `(0, 0)`.
    #[must_use]
    pub const fn from_offset(initial_offset: Vec2, spec: SpringSpec) -> Self {
        Self {
            tx: SpringState {
                value: initial_offset.x,
                velocity: 0.0,
                target: 0.0,
            },
            ty: SpringState {
                value: initial_offset.y,
                velocity: 0.0,
                target: 0.0,
            },
            ..Self::settled(spec)
        }
    }

    /// Constructs a spring starting at `initial_scale` and settling to `1.0`.
    #[must_use]
    pub const fn from_scale(initial_scale: f32, spec: SpringSpec) -> Self {
        Self {
            scale: SpringState {
                value: initial_scale,
                velocity: 0.0,
                target: 1.0,
            },
            scale_y: SpringState {
                value: initial_scale,
                velocity: 0.0,
                target: 1.0,
            },
            ..Self::settled(spec)
        }
    }

    /// Constructs a 2D FLIP/hero spring gliding from `(offset, initial_scale)` to identity.
    #[must_use]
    pub const fn from_flip_2d(offset: Vec2, initial_scale: Vec2, spec: SpringSpec) -> Self {
        Self {
            tx: SpringState {
                value: offset.x,
                velocity: 0.0,
                target: 0.0,
            },
            ty: SpringState {
                value: offset.y,
                velocity: 0.0,
                target: 0.0,
            },
            scale: SpringState {
                value: initial_scale.x,
                velocity: 0.0,
                target: 1.0,
            },
            scale_y: SpringState {
                value: initial_scale.y,
                velocity: 0.0,
                target: 1.0,
            },
            rotation: SpringState::settled(0.0),
            spec,
            anisotropic_scale: true,
        }
    }

    /// Retargets translation mid-flight without losing velocity.
    pub const fn retarget_offset(&mut self, offset: Vec2) {
        self.tx.retarget(offset.x);
        self.ty.retarget(offset.y);
    }

    /// Injects a 2D translation velocity impulse in logical `px/s` (e.g., fling release).
    pub const fn impulse_offset(&mut self, velocity_px_per_sec: Vec2) {
        self.tx.impulse(velocity_px_per_sec.x);
        self.ty.impulse(velocity_px_per_sec.y);
    }

    /// Retargets uniform scale mid-flight without losing velocity.
    pub const fn retarget_scale(&mut self, scale: f32) {
        self.scale.retarget(scale);
        self.scale_y.retarget(scale);
        self.anisotropic_scale = false;
    }

    /// Retargets independent 2D `(sx, sy)` scale mid-flight without losing velocity.
    pub const fn retarget_scale_2d(&mut self, scale: Vec2) {
        self.scale.retarget(scale.x);
        self.scale_y.retarget(scale.y);
        self.anisotropic_scale = true;
    }

    /// Retargets rotation (in radians) mid-flight without losing angular velocity.
    pub const fn retarget_rotation(&mut self, radians: f32) {
        self.rotation.retarget(radians);
    }

    /// Returns `true` when all axes are settled (produces zero `UiTransform` writes when idle).
    #[must_use]
    pub const fn is_settled(&self) -> bool {
        self.tx.is_settled()
            && self.ty.is_settled()
            && self.scale.is_settled()
            && (!self.anisotropic_scale || self.scale_y.is_settled())
            && self.rotation.is_settled()
    }

    /// Steps `(tx, ty, scale, scale_y)` in one 128-bit hardware SIMD FMA + `rotation`.
    #[inline]
    pub fn step_simd_with_propagator(&mut self, prop: SpringPropagator) {
        let sy_val = if self.anisotropic_scale {
            self.scale_y.value
        } else {
            self.scale.value
        };
        let sy_vel = if self.anisotropic_scale {
            self.scale_y.velocity
        } else {
            self.scale.velocity
        };
        let sy_tgt = if self.anisotropic_scale {
            self.scale_y.target
        } else {
            self.scale.target
        };
        let mut pack = SpringVec4 {
            value: SimdVec4::new(self.tx.value, self.ty.value, self.scale.value, sy_val),
            velocity: SimdVec4::new(
                self.tx.velocity,
                self.ty.velocity,
                self.scale.velocity,
                sy_vel,
            ),
            target: SimdVec4::new(self.tx.target, self.ty.target, self.scale.target, sy_tgt),
        };
        pack.step_with_propagator(prop);
        self.tx.value = pack.value.x;
        self.ty.value = pack.value.y;
        self.scale.value = pack.value.z;
        self.scale_y.value = pack.value.w;
        self.tx.velocity = pack.velocity.x;
        self.ty.velocity = pack.velocity.y;
        self.scale.velocity = pack.velocity.z;
        self.scale_y.velocity = pack.velocity.w;
        self.tx.target = pack.target.x;
        self.ty.target = pack.target.y;
        self.scale.target = pack.target.z;
        self.scale_y.target = pack.target.w;
        self.rotation.step_with_propagator(prop);
    }

    /// Resolves the current GPU [`UiTransform`] corresponding to the spring state.
    #[inline]
    #[must_use]
    pub fn current_ui_transform(&self) -> UiTransform {
        let sx = self.scale.value.max(MIN_MOTION_SCALE);
        let sy = if self.anisotropic_scale {
            self.scale_y.value.max(MIN_MOTION_SCALE)
        } else {
            sx
        };
        UiTransform {
            translation: Val2::px(self.tx.value, self.ty.value),
            scale: Vec2::new(sx, sy),
            rotation: Rot2::radians(self.rotation.value),
        }
    }
}

/// Smoothly rolling numeric text counter with zero-jitter tabular formatting.
#[derive(Component, Debug, Clone)]
pub struct AnimatedNumber {
    /// Underlying spring state.
    pub spring: SpringState,
    /// Spring dynamics.
    pub spec: SpringSpec,
    /// Leading prefix (e.g., `"$"` or `"+"`).
    pub prefix: String,
    /// Trailing suffix (e.g., `" km/h"` or `"%"`).
    pub suffix: String,
    /// Decimal precision (`0..=4`).
    pub decimals: u8,
    pub(crate) last_rendered: String,
}

impl AnimatedNumber {
    /// Creates an animated tabular numeric display starting at `initial`.
    #[must_use]
    pub const fn new(initial: f32) -> Self {
        Self {
            spring: SpringState::settled(initial),
            spec: SpringSpec::SNAPPY,
            prefix: String::new(),
            suffix: String::new(),
            decimals: 0,
            last_rendered: String::new(),
        }
    }

    /// Overrides the spring tuning.
    #[must_use]
    pub const fn spring(mut self, spec: SpringSpec) -> Self {
        self.spec = spec;
        self
    }

    /// Sets formatted decimal precision (`0..=4`).
    #[must_use]
    pub const fn decimals(mut self, decimals: u8) -> Self {
        self.decimals = if decimals > 4 { 4 } else { decimals };
        self
    }

    /// Sets leading prefix string.
    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// Sets trailing suffix string.
    #[must_use]
    pub fn with_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.suffix = suffix.into();
        self
    }

    /// Updates the numeric target mid-flight.
    pub const fn set_target(&mut self, target: f32) {
        self.spring.retarget(target);
    }
}

/// Enter / exit presence orchestrator for routes, modals, drawers, sheets, toasts, and lists.
///
/// Drives GPU `UiTransform` + [`SubtreeOpacity`] through a configurable [`OpacityEnvelope`] with
/// optional stagger `delay_secs` and zero Taffy layout reflow while in flight.
#[derive(Component, Debug, Clone, Copy)]
#[require(UiTransform)]
pub struct Presence {
    /// Desired logical visibility (`true` = open/mounted, `false` = animate out then hide/despawn).
    pub visible: bool,
    /// Current lifecycle phase.
    pub phase: PresencePhase,
    /// Animated normalized progress (`0.0` hidden .. `1.0` fully visible).
    pub progress: SpringState,
    /// Spring specification for enter/exit transitions.
    pub spec: SpringSpec,
    /// Translation offset when hidden (`0.0` progress), e.g., `(0, 14)` slide-up card.
    pub hidden_offset: Vec2,
    /// Scale when hidden (`0.96` pop-in modal, `1.0` pure slide).
    pub hidden_scale: f32,
    /// Opacity choreography envelope (prevents ghosting during route transitions).
    pub envelope: OpacityEnvelope,
    /// Remaining entrance delay in seconds (for staggered lists/grids; `0.0` = immediate).
    pub delay_secs: f32,
    /// When `true`, despawns the entity once `PresencePhase::Exited` is reached.
    pub despawn_on_exit: bool,
}

impl Presence {
    /// Settled visible presence with default tuning (ready to animate future exits/routes).
    #[must_use]
    pub const fn entered(spec: SpringSpec) -> Self {
        Self {
            visible: true,
            phase: PresencePhase::Entered,
            progress: SpringState::settled(1.0),
            spec,
            hidden_offset: Vec2::ZERO,
            hidden_scale: 1.0,
            envelope: OpacityEnvelope::Standard,
            delay_secs: 0.0,
            despawn_on_exit: false,
        }
    }

    /// Pure calm opacity fade (`0.0 <-> 1.0`).
    #[must_use]
    pub const fn fade(visible: bool) -> Self {
        Self::with_geometry(visible, Vec2::ZERO, 1.0, SpringSpec::SMOOTH)
    }

    /// Subtle upward rise + fade (`10 px`).
    #[must_use]
    pub const fn fade_up(visible: bool) -> Self {
        Self::with_geometry(visible, Vec2::new(0.0, 10.0), 1.0, SpringSpec::SMOOTH)
    }

    /// Crisp popover/chip pop (`0.96 -> 1.0`, `+6 px`).
    #[must_use]
    pub const fn pop(visible: bool) -> Self {
        Self::with_geometry(visible, Vec2::new(0.0, 6.0), 0.96, SpringSpec::SNAPPY)
    }

    /// Modal pop + fade presence (`scale 0.96 -> 1.0`, `offset (0, 8) -> (0, 0)`).
    #[must_use]
    pub const fn modal(visible: bool) -> Self {
        Self::with_geometry(visible, Vec2::new(0.0, 8.0), 0.96, SpringSpec::SMOOTH)
    }

    /// Slide-in sheet/drawer presence from `hidden_offset`.
    #[must_use]
    pub const fn slide(visible: bool, hidden_offset: Vec2) -> Self {
        Self::with_geometry(visible, hidden_offset, 1.0, SpringSpec::GENTLE)
    }

    /// Builds a one-shot entering [`Presence`] from a declarative [`MotionPreset`].
    #[must_use]
    pub fn entering_preset(
        preset: MotionPreset,
        direction: TextDirection,
        policy: MotionPolicy,
    ) -> Self {
        if matches!(policy, MotionPolicy::None) {
            return Self::entered(preset.spring);
        }
        let (off, scale, delay) = preset.resolve(direction, policy);
        Self {
            visible: true,
            phase: PresencePhase::Entering,
            progress: SpringState {
                value: 0.0,
                velocity: 0.0,
                target: 1.0,
            },
            spec: preset.spring,
            hidden_offset: Vec2::new(off[0], off[1]),
            hidden_scale: scale,
            envelope: preset.envelope,
            delay_secs: delay,
            despawn_on_exit: false,
        }
    }

    const fn with_geometry(
        visible: bool,
        hidden_offset: Vec2,
        hidden_scale: f32,
        spec: SpringSpec,
    ) -> Self {
        let init = if visible { 1.0 } else { 0.0 };
        Self {
            visible,
            phase: if visible {
                PresencePhase::Entered
            } else {
                PresencePhase::Exited
            },
            progress: SpringState::settled(init),
            spec,
            hidden_offset,
            hidden_scale,
            envelope: OpacityEnvelope::Standard,
            delay_secs: 0.0,
            despawn_on_exit: false,
        }
    }

    /// Overrides the spring specification.
    #[must_use]
    pub const fn with_spring(mut self, spec: SpringSpec) -> Self {
        self.spec = spec;
        self
    }

    /// Overrides the [`OpacityEnvelope`].
    #[must_use]
    pub const fn with_envelope(mut self, envelope: OpacityEnvelope) -> Self {
        self.envelope = envelope;
        self
    }

    /// Sets an initial entrance delay in seconds (for staggered lists).
    #[must_use]
    pub const fn with_delay(mut self, delay_secs: f32) -> Self {
        self.delay_secs = if delay_secs.is_finite() && delay_secs > 0.0 {
            delay_secs
        } else {
            0.0
        };
        self
    }

    /// Configures automatic entity despawn once exit completes.
    #[must_use]
    pub const fn with_despawn_on_exit(mut self, despawn: bool) -> Self {
        self.despawn_on_exit = despawn;
        self
    }

    /// Returns the initial `(UiTransform, SubtreeOpacity)` matching the current `progress`.
    #[must_use]
    pub fn evaluate_visuals(&self, policy: MotionPolicy) -> (UiTransform, SubtreeOpacity) {
        let p = self.progress.value.clamp(0.0, 1.0);
        let spatial_t = if matches!(policy, MotionPolicy::Full) {
            p
        } else {
            1.0
        };
        let off = self.hidden_offset * (1.0 - spatial_t);
        let sc = (self.hidden_scale + (1.0 - self.hidden_scale) * spatial_t).max(MIN_MOTION_SCALE);
        let alpha = self.envelope.eval(p);
        (
            UiTransform {
                translation: Val2::px(off.x, off.y),
                scale: Vec2::splat(sc),
                rotation: Rot2::IDENTITY,
            },
            SubtreeOpacity(alpha),
        )
    }
}

/// Post-layout FLIP transition marker gliding an entity smoothly via GPU `UiTransform` whenever
/// Taffy moves or resizes it (zero relayouts during settle, zero idle churn).
#[derive(Component, Debug, Clone, Copy)]
#[require(UiTransform)]
pub struct FlipLayout {
    /// Last observed logical `[cx, cy, w, h]`.
    pub last_rect: Option<[f32; 4]>,
    /// Spring spec for the FLIP settle glide.
    pub spec: SpringSpec,
    /// When `true`, also smoothly morphs 2D `(width, height)` changes via `UiTransform::scale`.
    pub animate_scale: bool,
}

impl Default for FlipLayout {
    fn default() -> Self {
        Self::new()
    }
}

impl FlipLayout {
    /// Position-only FLIP glide (`SpringSpec::SMOOTH`, preserves crisp unscaled text).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            last_rect: None,
            spec: SpringSpec::SMOOTH,
            animate_scale: false,
        }
    }

    /// Full 2D position + size FLIP glide (`(dx, dy, sx, sy)`, ideal for pills, cards, & media).
    #[must_use]
    pub const fn scaled() -> Self {
        Self {
            last_rect: None,
            spec: SpringSpec::SNAPPY,
            animate_scale: true,
        }
    }

    /// Overrides the settle [`SpringSpec`].
    #[must_use]
    pub const fn with_spring(mut self, spec: SpringSpec) -> Self {
        self.spec = spec;
        self
    }
}

/// Resolves the active motion delta-time in seconds, honoring [`MotionClockOverride`] when set,
/// then unscaled `Time<Real>`, and finally `Time`.
#[inline]
pub(crate) fn motion_dt_secs(
    clock_override: Option<&MotionClockOverride>,
    real_time: Option<&Time<Real>>,
    virt_time: Option<&Time>,
) -> f32 {
    if let Some(ov) = clock_override
        && let Some(fixed) = ov.fixed_dt_secs
        && fixed.is_finite()
        && fixed > 0.0
    {
        return fixed;
    }
    if let Some(rt) = real_time {
        let d = rt.delta_secs();
        if d.is_finite() && d > 0.0 {
            return d;
        }
    }
    virt_time.map_or(0.0, |t| {
        let d = t.delta_secs();
        if d.is_finite() && d > 0.0 { d } else { 0.0 }
    })
}

#[inline]
pub(crate) const fn spring_axis_exact_settled(s: &SpringState) -> bool {
    s.velocity == 0.0 && s.value.to_bits() == s.target.to_bits()
}

#[inline]
pub(crate) fn cached_propagator(
    cache: &mut [Option<(SpringSpec, SpringPropagator)>; 4],
    cursor: &mut usize,
    spec: SpringSpec,
    dt: f32,
    policy: MotionPolicy,
) -> Option<SpringPropagator> {
    if let Some(p) = cache
        .iter()
        .flatten()
        .find_map(|&(k, p)| (k == spec).then_some(p))
    {
        return Some(p);
    }
    let p = spec.propagator(dt, policy)?;
    if let Some(slot) = cache.get_mut(*cursor & 3) {
        *slot = Some((spec, p));
    }
    *cursor = cursor.wrapping_add(1);
    Some(p)
}

/// Advances all [`SpringTransform`] components in parallel across CPU cores (`par_iter_mut`)
/// using 4-lane hardware SIMD [`SpringVec4`] arithmetic, with zero idle writes once settled.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_spring_transforms(
    clock_override: Option<Res<'_, MotionClockOverride>>,
    real_time: Option<Res<'_, Time<Real>>>,
    virt_time: Option<Res<'_, Time>>,
    settings: Res<'_, MotionSettings>,
    mut q: Query<'_, '_, (&mut SpringTransform, &mut UiTransform)>,
) {
    let dt = motion_dt_secs(
        clock_override.as_deref(),
        real_time.as_deref(),
        virt_time.as_deref(),
    );
    if dt <= 0.0 {
        return;
    }
    let policy = settings.policy;

    q.par_iter_mut().for_each(|(mut spring, mut ui_tf)| {
        let s_ref = spring.as_ref();
        if spring_axis_exact_settled(&s_ref.tx)
            && spring_axis_exact_settled(&s_ref.ty)
            && spring_axis_exact_settled(&s_ref.scale)
            && (!s_ref.anisotropic_scale || spring_axis_exact_settled(&s_ref.scale_y))
            && spring_axis_exact_settled(&s_ref.rotation)
        {
            return;
        }
        if s_ref.is_settled() {
            return;
        }
        let Some(prop) = s_ref.spec.propagator(dt, policy) else {
            return;
        };
        let sp = spring.as_mut();
        sp.step_simd_with_propagator(prop);
        let next_tf = sp.current_ui_transform();
        if *ui_tf.as_ref() != next_tf {
            *ui_tf = next_tf;
        }
    });
}

/// Steps [`AnimatedNumber`] readouts and updates `Text` strictly when the formatted string changes
/// (zero per-frame heap allocation once settled or unchanged).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_animated_numbers(
    clock_override: Option<Res<'_, MotionClockOverride>>,
    real_time: Option<Res<'_, Time<Real>>>,
    virt_time: Option<Res<'_, Time>>,
    settings: Res<'_, MotionSettings>,
    mut scratch: Local<'_, String>,
    mut q: Query<'_, '_, (&mut AnimatedNumber, &mut Text)>,
) {
    let dt = motion_dt_secs(
        clock_override.as_deref(),
        real_time.as_deref(),
        virt_time.as_deref(),
    );
    let policy = settings.policy;
    let mut cache: [Option<(SpringSpec, SpringPropagator)>; 4] = [None; 4];
    let mut cursor = 0usize;
    for (mut num, mut text) in &mut q {
        let num_ref = num.as_ref();
        if spring_axis_exact_settled(&num_ref.spring) && !num_ref.last_rendered.is_empty() {
            continue;
        }
        let settled = num_ref.spring.is_settled();
        if settled && !num_ref.last_rendered.is_empty() {
            continue;
        }
        if !settled
            && dt > 0.0
            && let Some(prop) = cached_propagator(&mut cache, &mut cursor, num_ref.spec, dt, policy)
        {
            num.spring.step_with_propagator(prop);
        }
        let prec = usize::from(num.as_ref().decimals.min(4));
        let val = num.as_ref().spring.value;
        scratch.clear();
        match write!(
            &mut *scratch,
            "{}{val:.prec$}{}",
            num.as_ref().prefix,
            num.as_ref().suffix
        ) {
            Ok(()) => {
                if num.as_ref().last_rendered != *scratch {
                    num.last_rendered.clone_from(&scratch);
                    if text.as_ref().0 != *scratch {
                        text.0.clone_from(&scratch);
                    }
                }
            }
            Err(err) => {
                tracing::warn!("AnimatedNumber formatting failed: {err}");
            }
        }
    }
}

/// Marker keeping a settled `visible = false` [`Presence`] visible in layout (e.g. a dimmed
/// `PageTransitionSpec::modal_sheet()` underlay behind an active modal route).
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct RetainVisibleOnExit;

type PresenceQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Presence,
        Option<&'static mut Node>,
        Option<&'static mut UiTransform>,
        Option<&'static mut SubtreeOpacity>,
        Has<RetainVisibleOnExit>,
    ),
>;

/// Drives [`Presence`] enter/exit springs (including stagger delays and [`OpacityEnvelope`] curves),
/// disabling picking during exit and hiding/despawning strictly after completion.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_presence_transitions(
    clock_override: Option<Res<'_, MotionClockOverride>>,
    real_time: Option<Res<'_, Time<Real>>>,
    virt_time: Option<Res<'_, Time>>,
    settings: Res<'_, MotionSettings>,
    mut q: PresenceQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let dt = motion_dt_secs(
        clock_override.as_deref(),
        real_time.as_deref(),
        virt_time.as_deref(),
    );
    let policy = settings.policy;
    let mut cache: [Option<(SpringSpec, SpringPropagator)>; 4] = [None; 4];
    let mut cursor = 0usize;

    for (entity, mut pres, node_opt, tf_opt, op_opt, retain_vis) in &mut q {
        let target = if pres.visible { 1.0 } else { 0.0 };
        if (pres.as_ref().progress.target - target).abs() > 1e-4 {
            pres.progress.retarget(target);
            pres.delay_secs = 0.0;
            if pres.visible {
                pres.phase = PresencePhase::Entering;
                if let Some(mut node) = node_opt
                    && node.as_ref().display == Display::None
                {
                    node.display = Display::Flex;
                }
                commands.entity(entity).insert(Pickable::default());
            } else {
                pres.phase = PresencePhase::Exiting;
                commands.entity(entity).insert(Pickable::IGNORE);
            }
        } else if matches!(
            pres.as_ref().phase,
            PresencePhase::Entered | PresencePhase::Exited
        ) && pres.as_ref().progress.is_settled()
            && pres.as_ref().delay_secs <= 0.0
        {
            if !pres.as_ref().visible
                && !retain_vis
                && let Some(mut node) = node_opt
                && node.as_ref().display != Display::None
            {
                node.display = Display::None;
            }
            continue;
        } else if pres.visible
            && let Some(mut node) = node_opt
            && node.as_ref().display == Display::None
        {
            node.display = Display::Flex;
        }

        // Honor stagger delay on entrance (bypassed under Reduced/None).
        let mut step_dt = dt;
        if pres.as_ref().delay_secs > 0.0 {
            if matches!(policy, MotionPolicy::Full) {
                if step_dt < pres.as_ref().delay_secs {
                    pres.delay_secs -= step_dt;
                    let (hold_tf, hold_op) = pres.as_ref().evaluate_visuals(policy);
                    write_presence_visuals(entity, hold_tf, hold_op, tf_opt, op_opt, &mut commands);
                    continue;
                }
                step_dt -= pres.as_ref().delay_secs;
            }
            pres.delay_secs = 0.0;
        }

        let spec = pres.spec;
        let settled =
            if let Some(prop) = cached_propagator(&mut cache, &mut cursor, spec, step_dt, policy) {
                pres.progress.step_with_propagator(prop)
            } else {
                pres.progress.is_settled()
            };

        let (next_tf, next_op) = pres.as_ref().evaluate_visuals(policy);
        write_presence_visuals(entity, next_tf, next_op, tf_opt, op_opt, &mut commands);

        if settled {
            if pres.visible {
                pres.phase = PresencePhase::Entered;
            } else {
                pres.phase = PresencePhase::Exited;
                if pres.despawn_on_exit {
                    commands.entity(entity).try_despawn();
                } else if !retain_vis {
                    commands.entity(entity).queue(|mut e: EntityWorldMut<'_>| {
                        if let Some(mut n) = e.get_mut::<Node>() {
                            n.display = Display::None;
                        }
                    });
                }
            }
        }
    }
}

fn write_presence_visuals(
    entity: Entity,
    next_tf: UiTransform,
    next_op: SubtreeOpacity,
    tf_opt: Option<Mut<'_, UiTransform>>,
    op_opt: Option<Mut<'_, SubtreeOpacity>>,
    commands: &mut Commands<'_, '_>,
) {
    if let Some(mut tf) = tf_opt {
        if *tf.as_ref() != next_tf {
            *tf = next_tf;
        }
    } else {
        commands.entity(entity).insert(next_tf);
    }
    if let Some(mut op) = op_opt {
        if (op.as_ref().0 - next_op.0).abs() > 1e-4 {
            op.0 = next_op.0;
        }
    } else {
        commands.entity(entity).insert(next_op);
    }
}

/// Dirty change-detection filter for [`update_flip_layouts`].
pub type FlipLayoutDirtyFilter = Or<(
    Added<FlipLayout>,
    Changed<ComputedNode>,
    Changed<UiGlobalTransform>,
)>;

/// Query selecting dirty [`FlipLayout`] entities for [`update_flip_layouts`].
pub type FlipLayoutNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut FlipLayout,
        &'static ComputedNode,
        &'static mut UiTransform,
        &'static mut UiGlobalTransform,
        Option<&'static ChildOf>,
        Option<&'static mut SpringTransform>,
    ),
    FlipLayoutDirtyFilter,
>;

/// Post-layout parent-relative FLIP detector for [`FlipLayout`] nodes.
///
/// Measures geometry relative to each node's parent container so moving/centering an ancestor
/// window, collapsing a sidebar, or continuously dragging a resize edge never introduces laggy
/// drift or edge clipping, while discrete sibling insertions, reorders, and grid column reflows
/// glide smoothly via GPU `UiTransform` with zero relayouts or idle churn.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_flip_layouts(
    settings: Res<'_, MotionSettings>,
    parent_geom: Query<'_, '_, (&ComputedNode, &UiGlobalTransform), Without<FlipLayout>>,
    mut q: FlipLayoutNodeQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    for (entity, mut flip, computed, mut ui_tf, mut ui_gt, child_of_opt, spring_opt) in &mut q {
        let inv = {
            let v = computed.inverse_scale_factor();
            if v.is_finite() && v > f32::EPSILON {
                v
            } else {
                1.0
            }
        };
        let sz = computed.size() * inv;
        if sz.x <= 0.5 || sz.y <= 0.5 {
            continue;
        }
        let active_offset = spring_opt
            .as_deref()
            .map_or(Vec2::ZERO, |sp| Vec2::new(sp.tx.value, sp.ty.value));
        let self_tl = ui_gt.translation * inv - active_offset - sz * 0.5;
        let rel_tl = if let Some(co) = child_of_opt
            && let Ok((p_cn, p_gt)) = parent_geom.get(co.parent())
        {
            let p_inv = {
                let pv = p_cn.inverse_scale_factor();
                if pv.is_finite() && pv > f32::EPSILON {
                    pv
                } else {
                    inv
                }
            };
            self_tl - (p_gt.translation * p_inv - p_cn.size() * p_inv * 0.5)
        } else {
            self_tl
        };
        let with_scale = flip.as_ref().animate_scale;
        let anchor = if with_scale {
            rel_tl + sz * 0.5
        } else {
            rel_tl
        };
        let cur = [anchor.x, anchor.y, sz.x, sz.y];
        let Some(prev) = flip.as_ref().last_rect else {
            flip.last_rect = Some(cur);
            continue;
        };
        // Track smooth frame-by-frame fractional track stretching synchronously (zero rubber-band
        // lag while dragging a window border), while animating real row/column/sibling reflows.
        let dw = cur[2] - prev[2];
        let dy_raw = prev[1] - cur[1];
        let dx_raw = prev[0] - cur[0];
        if !with_scale
            && dy_raw.abs() < 1.5
            && (0.25..=28.0).contains(&dw.abs())
            && dx_raw.abs() <= dw.abs() * 4.5 + 2.0
        {
            flip.last_rect = Some(cur);
            continue;
        }
        let delta = FlipDelta::between(prev, cur);
        if !delta.is_significant() {
            continue;
        }
        let spec = flip.as_ref().spec;
        flip.last_rect = Some(cur);

        if !matches!(settings.policy, MotionPolicy::Full) {
            continue;
        }

        // Apply inverted transform onto BOTH `UiTransform` and post-layout `UiGlobalTransform`
        // this exact frame so the renderer never flashes 1 un-inverted frame at `cur`.
        let next_tf = if let Some(mut sp) = spring_opt {
            sp.tx.value += delta.dx;
            sp.ty.value += delta.dy;
            sp.tx.retarget(0.0);
            sp.ty.retarget(0.0);
            if with_scale {
                sp.scale.value = (sp.scale.value * delta.sx).clamp(0.1, 10.0);
                sp.scale_y.value = (sp.scale_y.value * delta.sy).clamp(0.1, 10.0);
                sp.retarget_scale_2d(Vec2::ONE);
            }
            sp.current_ui_transform()
        } else {
            let sp = if with_scale {
                SpringTransform::from_flip_2d(
                    Vec2::new(delta.dx, delta.dy),
                    Vec2::new(delta.sx, delta.sy),
                    spec,
                )
            } else {
                SpringTransform::from_offset(Vec2::new(delta.dx, delta.dy), spec)
            };
            let tf = sp.current_ui_transform();
            commands.entity(entity).insert(sp);
            tf
        };
        *ui_tf = next_tf;
        let phys_delta = Vec2::new(delta.dx, delta.dy) / inv;
        let base_aff: bevy::math::Affine2 = (*ui_gt.as_ref()).into();
        *ui_gt = UiGlobalTransform::from(bevy::math::Affine2 {
            matrix2: base_aff.matrix2,
            translation: base_aff.translation + phys_delta,
        });
        // Shift descendant `UiGlobalTransform`s for this frame so child text/icons never lead by 1 frame.
        commands.queue(move |world: &mut World| {
            shift_descendant_ui_global_transforms(world, entity, phys_delta);
        });
    }
}

fn shift_descendant_ui_global_transforms(world: &mut World, root: Entity, phys_delta: Vec2) {
    let Some(kids) = world.get::<Children>(root).map(|c| c.to_vec()) else {
        return;
    };
    for kid in kids {
        if let Some(mut gt) = world.get_mut::<UiGlobalTransform>(kid) {
            let aff: bevy::math::Affine2 = (*gt.as_ref()).into();
            *gt = UiGlobalTransform::from(bevy::math::Affine2 {
                matrix2: aff.matrix2,
                translation: aff.translation + phys_delta,
            });
        }
        shift_descendant_ui_global_transforms(world, kid, phys_delta);
    }
}
