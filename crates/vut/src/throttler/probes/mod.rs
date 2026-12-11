//! Zero-allocation activity, resize/DPI/fold, reactive-data, low-rate-blink, and see-through
//! backdrop probes driving [`super::VutAppThrottler`].

use bevy::{
    ecs::message::MessageReader,
    input::{
        gamepad::GamepadEvent,
        keyboard::KeyboardInput,
        mouse::{MouseButtonInput, MouseMotion, MouseWheel},
        touch::TouchInput,
    },
    prelude::*,
    window::{
        AppLifecycle, CursorMoved, Ime, WindowFocused, WindowOccluded, WindowResized,
        WindowScaleFactorChanged, WindowThemeChanged,
    },
};
use vut_core::{MotionPolicy, PresencePhase, RedrawReason};

/// Wake interval (`500 ms` = `2 Hz`) for a focused text caret or `1 Hz` segment-clock colon when
/// no continuous animation is running — saves `~30x` GPU power versus `60 Hz` continuous rendering.
pub(super) const LOW_RATE_BLINK_WAKE_MS: u64 = 500;

/// Minimum absolute rotary encoder momentum velocity considered active (matches `encoder`).
const ENCODER_ACTIVE_VELOCITY_EPS: f32 = 0.005;
/// Minimum absolute fader momentum velocity considered active (matches `fader`).
const FADER_ACTIVE_VELOCITY_EPS: f32 = 10.0;

fn drain_any<M: Message>(reader: &mut Option<MessageReader<'_, '_, M>>) -> bool {
    reader.as_mut().is_some_and(|r| r.read().count() > 0)
}

#[inline]
fn node_is_visible(node: Option<&Node>, vis: Option<&InheritedVisibility>) -> bool {
    node.is_none_or(|n| n.display != Display::None) && vis.is_none_or(|iv| iv.get())
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct HardwareInputProbes<'w, 's> {
    mouse_motion: Option<MessageReader<'w, 's, MouseMotion>>,
    cursor_moved: Option<MessageReader<'w, 's, CursorMoved>>,
    keyboard: Option<MessageReader<'w, 's, KeyboardInput>>,
    mouse_buttons: Option<MessageReader<'w, 's, MouseButtonInput>>,
    mouse_wheel: Option<MessageReader<'w, 's, MouseWheel>>,
    pinch_gesture: Option<MessageReader<'w, 's, bevy::input::gestures::PinchGesture>>,
    touch: Option<MessageReader<'w, 's, TouchInput>>,
    ime: Option<MessageReader<'w, 's, Ime>>,
    gamepad: Option<MessageReader<'w, 's, GamepadEvent>>,
}

impl HardwareInputProbes<'_, '_> {
    pub(super) fn poll(&mut self) -> bool {
        let a = drain_any(&mut self.mouse_motion);
        let b = drain_any(&mut self.cursor_moved);
        let c = drain_any(&mut self.keyboard);
        let d = drain_any(&mut self.mouse_buttons);
        let e = drain_any(&mut self.mouse_wheel);
        let p = drain_any(&mut self.pinch_gesture);
        let f = drain_any(&mut self.touch);
        let g = drain_any(&mut self.ime);
        let h = drain_any(&mut self.gamepad);
        a || b || c || d || e || p || f || g || h
    }
}

#[derive(Clone, Copy)]
pub(super) struct LifecycleVisibilityState {
    pub(super) focused: bool,
    pub(super) occluded: bool,
    pub(super) suspended: bool,
}

impl Default for LifecycleVisibilityState {
    fn default() -> Self {
        Self {
            focused: true,
            occluded: false,
            suspended: false,
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct ViewportAndThemeProbes<'w, 's> {
    resized: Option<MessageReader<'w, 's, WindowResized>>,
    scale_changed: Option<MessageReader<'w, 's, WindowScaleFactorChanged>>,
    theme_changed: Option<MessageReader<'w, 's, WindowThemeChanged>>,
    window_focused: Option<MessageReader<'w, 's, WindowFocused>>,
    window_occluded: Option<MessageReader<'w, 's, WindowOccluded>>,
    app_lifecycle: Option<MessageReader<'w, 's, AppLifecycle>>,
    viewport: Option<Res<'w, crate::responsive::ViewportMetricsRes>>,
    host_env: Option<Res<'w, crate::responsive::HostEnvironment>>,
    host_insets: Option<Res<'w, crate::responsive::HostInsets>>,
    scale_settings: Option<Res<'w, crate::responsive::VutScaleSettings>>,
    ui_scale: Option<Res<'w, UiScale>>,
    active_theme: Option<Res<'w, crate::theme::ActiveTheme>>,
    blender: Option<Res<'w, crate::theme::ThemeBlenderRes>>,
    text_dir: Option<Res<'w, crate::responsive::TextDirectionRes>>,
    a11y: Option<Res<'w, crate::accessibility::A11yPreferencesRes>>,
}

impl ViewportAndThemeProbes<'_, '_> {
    /// Polls resize/DPI/fold, window focus/occlusion, app lifecycle, and theme/a11y invalidations
    /// without false-firing on initial insert.
    pub(super) fn poll(
        &mut self,
        initialized: &mut bool,
        lifecycle_state: &mut LifecycleVisibilityState,
    ) -> Option<RedrawReason> {
        let win_resized = drain_any(&mut self.resized);
        let dpi_changed = drain_any(&mut self.scale_changed);
        let os_theme_ev = drain_any(&mut self.theme_changed);
        let mut lifecycle_woke = false;
        if let Some(ref mut reader) = self.window_focused {
            for ev in reader.read() {
                if lifecycle_state.focused != ev.focused {
                    lifecycle_state.focused = ev.focused;
                    // Repaint once on both blur (to clear hover/drag/caret visuals) and focus regain.
                    lifecycle_woke = true;
                }
            }
        }
        if let Some(ref mut reader) = self.window_occluded {
            for ev in reader.read() {
                if lifecycle_state.occluded != ev.occluded {
                    lifecycle_state.occluded = ev.occluded;
                    if !ev.occluded {
                        lifecycle_woke = true;
                    }
                }
            }
        }
        if let Some(ref mut reader) = self.app_lifecycle {
            for ev in reader.read() {
                match *ev {
                    AppLifecycle::WillSuspend | AppLifecycle::Suspended => {
                        lifecycle_state.suspended = true;
                    }
                    AppLifecycle::WillResume | AppLifecycle::Running => {
                        if lifecycle_state.suspended {
                            lifecycle_state.suspended = false;
                            lifecycle_woke = true;
                        }
                    }
                    AppLifecycle::Idle => {}
                }
            }
        }
        let res_mod = |changed: bool, added: bool| changed && !added;
        let blender_initial = self.blender.as_deref().is_some_and(|b| b.0.enabled);

        if !*initialized {
            *initialized = true;
            if win_resized || dpi_changed || lifecycle_woke {
                return Some(RedrawReason::ViewportOrDpi);
            }
            if os_theme_ev || blender_initial {
                return Some(RedrawReason::ThemeOrA11y);
            }
            return None;
        }

        let blender_dirty = self
            .blender
            .as_ref()
            .is_some_and(|r| res_mod(r.is_changed(), r.is_added()) && r.0.enabled);
        let vp_dirty = win_resized
            || dpi_changed
            || lifecycle_woke
            || self
                .viewport
                .as_ref()
                .is_some_and(|r| res_mod(r.is_changed(), r.is_added()))
            || self
                .host_env
                .as_ref()
                .is_some_and(|r| res_mod(r.is_changed(), r.is_added()))
            || self
                .host_insets
                .as_ref()
                .is_some_and(|r| res_mod(r.is_changed(), r.is_added()))
            || self
                .scale_settings
                .as_ref()
                .is_some_and(|r| res_mod(r.is_changed(), r.is_added()))
            || self
                .ui_scale
                .as_ref()
                .is_some_and(|r| res_mod(r.is_changed(), r.is_added()));
        if vp_dirty {
            return Some(RedrawReason::ViewportOrDpi);
        }

        let theme_dirty = os_theme_ev
            || blender_dirty
            || self
                .active_theme
                .as_ref()
                .is_some_and(|r| res_mod(r.is_changed(), r.is_added()))
            || self
                .text_dir
                .as_ref()
                .is_some_and(|r| res_mod(r.is_changed(), r.is_added()))
            || self
                .a11y
                .as_ref()
                .is_some_and(|r| res_mod(r.is_changed(), r.is_added()));
        theme_dirty.then_some(RedrawReason::ThemeOrA11y)
    }
}

#[cfg(feature = "glass")]
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct SeeThroughBackdropProbe<'w, 's> {
    activity: Option<Res<'w, crate::surfaces::BackdropActivity>>,
    glass_cfg: Option<Res<'w, crate::surfaces::GlassConfig>>,
    active_theme: Option<Res<'w, crate::theme::ActiveTheme>>,
    a11y: Option<Res<'w, crate::accessibility::A11yPreferencesRes>>,
    glass_q: Query<
        'w,
        's,
        (
            &'static crate::surfaces::GlassSurface,
            Option<&'static Node>,
            Option<&'static InheritedVisibility>,
        ),
    >,
    see_through_q: Query<
        'w,
        's,
        (Option<&'static Node>, Option<&'static InheritedVisibility>),
        With<crate::surfaces::SeeThroughSurface>,
    >,
}

#[cfg(feature = "glass")]
impl SeeThroughBackdropProbe<'_, '_> {
    /// Returns `true` strictly when the layer below redrew AND at least one non-opaque translucent
    /// or frosted surface is visible to reveal it (opaque/hidden UIs stay asleep at `0 Hz`).
    pub(super) fn poll(&self, last_gen: &mut Option<u64>) -> bool {
        let Some(act) = self.activity.as_deref() else {
            return false;
        };
        let cur_gen = act.generation();
        let Some(prev_gen) = *last_gen else {
            *last_gen = Some(cur_gen);
            return false;
        };
        if cur_gen == prev_gen {
            return false;
        }
        *last_gen = Some(cur_gen);

        let a11y_opaque = self
            .a11y
            .as_deref()
            .is_some_and(|p| p.0.reduced_transparency);
        if self
            .see_through_q
            .iter()
            .any(|(n, v)| !a11y_opaque && node_is_visible(n, v))
        {
            return true;
        }

        let opaque_glass = a11y_opaque
            || self.glass_cfg.as_deref().is_some_and(|c| {
                matches!(
                    c.effective_quality(),
                    vut_core::GlassQuality::OpaqueFallback
                )
            });
        if opaque_glass {
            return false;
        }
        let theme_spec = self
            .active_theme
            .as_deref()
            .map(crate::theme::ActiveTheme::spec);
        self.glass_q.iter().any(|(surf, node_opt, vis_opt)| {
            if !node_is_visible(node_opt, vis_opt) || surf.opacity <= 0.01 {
                return false;
            }
            surf.spec.map_or_else(
                || theme_spec.is_none_or(|t| t.elevation(surf.elevation).glass.is_some()),
                |g| g.blur_px > 0.5 || g.tint.a < 0.995,
            )
        })
    }
}

type LegacyTrackFilter = Or<(
    With<crate::animations::AnimationTrack>,
    With<crate::animations::AnimationTracks>,
    With<crate::animations::AnimationSequence>,
)>;

#[derive(bevy::ecs::system::SystemParam)]
struct CoreSpringProbes<'w, 's> {
    tracks: Query<'w, 's, (), LegacyTrackFilter>,
    enters: Query<'w, 's, (), With<crate::animations::EnterMotion>>,
    springs: Query<'w, 's, &'static crate::animations::SpringTransform>,
    interaction: Query<'w, 's, &'static crate::animations::InteractionSpring>,
    colors: Query<'w, 's, &'static crate::animations::SpringColor>,
    keyframes: Query<
        'w,
        's,
        (
            &'static crate::animations::KeyframePlayer,
            Option<&'static Node>,
            Option<&'static InheritedVisibility>,
        ),
    >,
    indicators: Query<'w, 's, &'static crate::animations::SlidingIndicator>,
    presences: Query<'w, 's, &'static crate::animations::Presence>,
    numbers: Query<'w, 's, &'static crate::animations::AnimatedNumber>,
}

impl CoreSpringProbes<'_, '_> {
    fn any_active(&self, policy: MotionPolicy) -> bool {
        if !self.tracks.is_empty() || !self.enters.is_empty() {
            return true;
        }
        if self.springs.iter().any(|sp| !sp.is_settled())
            || self
                .interaction
                .iter()
                .any(|sp| sp.vel_scale.abs() > 1.0e-4 || sp.vel_y.abs() > 1.0e-3)
            || self.colors.iter().any(|sc| !sc.is_settled())
            || self.indicators.iter().any(|ind| !ind.is_settled())
            || self.numbers.iter().any(|num| !num.spring.is_settled())
        {
            return true;
        }
        if self.keyframes.iter().any(|(kf, n, v)| {
            let looping = matches!(
                kf.clip.playback,
                vut_core::KeyframePlayback::Loop | vut_core::KeyframePlayback::PingPong
            );
            (!looping || node_is_visible(n, v)) && kf.is_actively_animating(policy)
        }) {
            return true;
        }
        self.presences.iter().any(|pr| {
            !matches!(pr.phase, PresencePhase::Entered | PresencePhase::Exited)
                || !pr.progress.is_settled()
        })
    }
}

type SpinnerProbeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static crate::widgets::mobile::SpinnerState,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
        Option<&'static crate::surfaces::SubtreeOpacity>,
    ),
>;

#[cfg(feature = "glass")]
type GlassVibeProbeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static crate::surfaces::GlassVibe,
        Option<&'static crate::surfaces::GlassSurface>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

#[derive(bevy::ecs::system::SystemParam)]
struct WidgetMotionProbes<'w, 's> {
    scroll_states: Query<
        'w,
        's,
        (
            &'static crate::scroll::ScrollState,
            Option<&'static crate::scroll::ScrollBoundsCache>,
        ),
    >,
    widget_scrolls: Query<
        'w,
        's,
        (
            &'static crate::widgets::scroll_view::ScrollState,
            Option<&'static crate::widgets::scroll_view::ScrollConfig>,
        ),
    >,
    spinners: SpinnerProbeQuery<'w, 's>,
    shimmers: Query<
        'w,
        's,
        (
            &'static crate::surfaces::ShimmerSurface,
            Option<&'static Node>,
            Option<&'static InheritedVisibility>,
        ),
    >,
    contour_shaders: Query<
        'w,
        's,
        (
            &'static crate::surfaces::ContourSurface,
            Option<&'static Node>,
            Option<&'static InheritedVisibility>,
        ),
    >,
    #[cfg(feature = "glass")]
    vibes: GlassVibeProbeQuery<'w, 's>,
    toasts: Option<Res<'w, crate::widgets::mobile::ToastQueue>>,
    subtitles: Option<Res<'w, crate::widgets::hud::SubtitleQueue>>,
    resource_bars: Query<'w, 's, &'static crate::widgets::hud::ResourceBarState>,
    cooldowns: Query<'w, 's, &'static crate::widgets::hud::CooldownIconState>,
    auto_fades: Query<
        'w,
        's,
        (
            &'static crate::widgets::hud::HudAutoFade,
            &'static crate::surfaces::SubtreeOpacity,
        ),
    >,
    #[cfg(feature = "svg")]
    vectors: crate::vector::systems::ActiveVectorQuery<'w, 's>,
    encoder_momentum: Query<'w, 's, &'static crate::widgets::encoder::EncoderMomentum>,
    fader_momentum: Query<'w, 's, &'static crate::widgets::fader::FaderMomentum>,
    spatial_windows: Query<
        'w,
        's,
        (
            &'static crate::docking::spatial::WindowSpatial3d,
            Option<&'static Node>,
            Option<&'static InheritedVisibility>,
        ),
    >,
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct LowRateBlinkProbes<'w, 's> {
    focus_mgr: Option<Res<'w, crate::focus::FocusManager>>,
    touch_arena: Option<Res<'w, crate::touch::TouchGestureArena>>,
    long_presses: Query<'w, 's, &'static crate::events::LongPressTracker>,
    text_inputs: Query<
        'w,
        's,
        (Option<&'static Node>, Option<&'static InheritedVisibility>),
        With<crate::widgets::text_input::TextInputState>,
    >,
    clocks: Query<
        'w,
        's,
        (Option<&'static Node>, Option<&'static InheritedVisibility>),
        With<crate::widgets::hud::SegmentClockBlink>,
    >,
}

impl LowRateBlinkProbes<'_, '_> {
    /// Returns the coarse wake interval (`ms`) when a pending long-press hold, focused text caret,
    /// or `1 Hz` clock blink needs a scheduled wakeup without continuous polling.
    pub(super) fn next_wake_ms(&self, full_motion: bool, window_focused: bool) -> Option<u64> {
        let mut wake_ms: Option<u64> = None;
        if window_focused {
            if let Some(lp_ms) = self
                .touch_arena
                .as_deref()
                .and_then(crate::touch::TouchGestureArena::next_pending_long_press_ms)
            {
                wake_ms = Some(wake_ms.map_or(lp_ms, |prev| prev.min(lp_ms)));
            }
            for tracker in &self.long_presses {
                if !tracker.is_down {
                    continue;
                }
                let rem_u128 = tracker.timer.remaining().as_millis();
                let ms = match u64::try_from(rem_u128) {
                    Ok(v) => v.clamp(16, 10_000),
                    Err(err) => {
                        tracing::trace!("LongPressTracker remaining ms overflowed u64: {err}");
                        10_000
                    }
                };
                wake_ms = Some(wake_ms.map_or(ms, |prev| prev.min(ms)));
            }
        }
        if !full_motion {
            return wake_ms;
        }
        let focused_caret = window_focused
            && self
                .focus_mgr
                .as_deref()
                .and_then(|fm| fm.focused_entity)
                .is_some_and(
                    |e| matches!(self.text_inputs.get(e), Ok((n, v)) if node_is_visible(n, v)),
                );
        if focused_caret {
            return Some(wake_ms.map_or(LOW_RATE_BLINK_WAKE_MS, |prev| {
                prev.min(LOW_RATE_BLINK_WAKE_MS)
            }));
        }
        let active_clock = self.clocks.iter().any(|(n, v)| node_is_visible(n, v));
        if active_clock {
            Some(wake_ms.map_or(LOW_RATE_BLINK_WAKE_MS, |prev| {
                prev.min(LOW_RATE_BLINK_WAKE_MS)
            }))
        } else {
            wake_ms
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct ThrottlerAnimations<'w, 's> {
    core: CoreSpringProbes<'w, 's>,
    widgets: WidgetMotionProbes<'w, 's>,
    low_rate: LowRateBlinkProbes<'w, 's>,
    motion: Option<Res<'w, crate::animations::MotionSettings>>,
    a11y: Option<Res<'w, crate::accessibility::A11yPreferencesRes>>,
    #[cfg(feature = "svg")]
    svg_zoom_settle: Option<Res<'w, crate::vector::SvgZoomSettleState>>,
    #[cfg(feature = "glass")]
    glass_cfg: Option<Res<'w, crate::surfaces::GlassConfig>>,
    #[cfg(feature = "glass")]
    active_theme: Option<Res<'w, crate::theme::ActiveTheme>>,
}

impl ThrottlerAnimations<'_, '_> {
    pub(super) fn any_active(&self) -> bool {
        let policy = self
            .motion
            .as_deref()
            .map_or(MotionPolicy::Full, |m| m.policy);
        let a11y_reduced = self.a11y.as_deref().is_some_and(|p| p.0.reduced_motion);
        let full_motion = matches!(policy, MotionPolicy::Full) && !a11y_reduced;

        if self.core.any_active(policy) {
            return true;
        }
        if self
            .widgets
            .scroll_states
            .iter()
            .any(|(s, b)| s.is_moving_with_bounds(b))
            || self.widgets.widget_scrolls.iter().any(|(ws, cfg)| {
                let spring_on = cfg.is_none_or(|c| c.enable_spring);
                let overscrolled = spring_on
                    && (ws.offset.x > 0.25
                        || ws.offset.y > 0.25
                        || ws.offset.x < -ws.max_depth.x.max(0.0) - 0.25
                        || ws.offset.y < -ws.max_depth.y.max(0.0) - 0.25);
                ws.is_dragging || ws.velocity.length_squared() > 1.0 || overscrolled
            })
        {
            return true;
        }
        if full_motion
            && self.widgets.spinners.iter().any(|(s, n, v, op)| {
                crate::widgets::mobile::feedback_and_pickers::is_spinner_visibly_active(
                    *s, n, v, op,
                )
            })
        {
            return true;
        }
        if full_motion
            && self
                .widgets
                .shimmers
                .iter()
                .any(|(s, n, v)| node_is_visible(n, v) && s.opacity > 0.002 && s.strength > 0.001)
        {
            return true;
        }
        if full_motion
            && self.widgets.contour_shaders.iter().any(|(s, n, v)| {
                node_is_visible(n, v) && s.opacity > 0.01 && s.spec.gradient.is_animated()
            })
        {
            return true;
        }
        #[cfg(feature = "glass")]
        if full_motion && self.any_visible_glass_vibe() {
            return true;
        }
        if self
            .widgets
            .toasts
            .as_ref()
            .is_some_and(|q| q.active.is_some())
            || self
                .widgets
                .subtitles
                .as_ref()
                .is_some_and(|q| q.active.is_some())
            || self.widgets.resource_bars.iter().any(|b| b.animating)
            || self
                .widgets
                .cooldowns
                .iter()
                .any(|c| c.cooldown.remaining_secs > 0.0 || c.cooldown.ready_flash_secs > 0.0)
        {
            return true;
        }
        #[cfg(feature = "svg")]
        if self
            .svg_zoom_settle
            .as_deref()
            .is_some_and(crate::vector::SvgZoomSettleState::is_settling)
            || crate::vector::any_animated_vector_active(&self.widgets.vectors, policy)
        {
            return true;
        }
        if self
            .widgets
            .encoder_momentum
            .iter()
            .any(|m| m.velocity.is_finite() && m.velocity.abs() > ENCODER_ACTIVE_VELOCITY_EPS)
            || self
                .widgets
                .fader_momentum
                .iter()
                .any(|m| m.velocity.is_finite() && m.velocity.abs() > FADER_ACTIVE_VELOCITY_EPS)
        {
            return true;
        }
        if full_motion
            && self
                .widgets
                .spatial_windows
                .iter()
                .any(|(sp, n, v)| node_is_visible(n, v) && sp.is_animating())
        {
            return true;
        }
        let a11y_opaque = self
            .a11y
            .as_deref()
            .is_some_and(|prefs| prefs.0.reduced_transparency);
        self.widgets
            .auto_fades
            .iter()
            .any(|(fade, op)| fade.is_active(op.0, a11y_opaque))
    }

    pub(super) fn low_rate_wake_ms(&self, window_focused: bool) -> Option<u64> {
        let policy = self
            .motion
            .as_deref()
            .map_or(MotionPolicy::Full, |m| m.policy);
        let a11y_reduced = self.a11y.as_deref().is_some_and(|p| p.0.reduced_motion);
        self.low_rate.next_wake_ms(
            matches!(policy, MotionPolicy::Full) && !a11y_reduced,
            window_focused,
        )
    }

    #[cfg(feature = "glass")]
    fn any_visible_glass_vibe(&self) -> bool {
        if self.glass_cfg.as_deref().is_some_and(|c| {
            matches!(
                c.effective_quality(),
                vut_core::GlassQuality::OpaqueFallback
            )
        }) {
            return false;
        }
        let theme_spec = self
            .active_theme
            .as_deref()
            .map(crate::theme::ActiveTheme::spec);
        self.widgets.vibes.iter().any(|(v, surf_opt, n, vis)| {
            if v.kind == vut_core::GlassVibeKind::None
                || v.speed.abs() <= 1.0e-4
                || !node_is_visible(n, vis)
            {
                return false;
            }
            surf_opt.is_none_or(|s| {
                s.opacity > 0.01
                    && s.spec.map_or_else(
                        || {
                            theme_spec.map_or(18.0, |t| {
                                t.elevation(s.elevation).glass.map_or(0.0, |g| g.blur_px)
                            })
                        },
                        |g| g.blur_px,
                    ) > 0.5
            })
        })
    }
}
