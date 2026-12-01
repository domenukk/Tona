//! Contextual idle auto-fade (`HudAutoFade`) for game HUD clusters, banners, and status widgets.

use bevy::prelude::*;

use crate::{accessibility::A11yPreferencesRes, surfaces::SubtreeOpacity};

/// Contextual idle auto-fade controller driving [`SubtreeOpacity`] and optional [`Visibility`]
/// culling with zero ECS churn when settled.
///
/// Holds at `active_opacity` for `hold_secs` after spawn or [`Self::wake`], then smoothly fades
/// toward `idle_opacity`. Stays crisp at `active_opacity` while `pinned_awake` is `true` (combat,
/// alerts, low vitals, driving, or active prompts), and promotes to `1.0` opaque whenever
/// `force_opaque` or `A11yPreferencesRes::reduced_transparency` is enabled.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(SubtreeOpacity, Visibility)]
pub struct HudAutoFade {
    /// Target opacity while awake or pinned (`0.0..=1.0`).
    pub active_opacity: f32,
    /// Target opacity after `hold_secs` of inactivity (`0.0..=1.0`).
    pub idle_opacity: f32,
    /// Seconds to hold `active_opacity` before beginning idle fade-out (`>= 0.0`).
    pub hold_secs: f32,
    /// Opacity recovery rate per second when waking up (`> 0.0`).
    pub fade_in_rate: f32,
    /// Opacity decay rate per second when fading to idle (`> 0.0`).
    pub fade_out_rate: f32,
    /// Accumulated idle time in seconds since spawn or last [`Self::wake`].
    pub elapsed_idle_secs: f32,
    /// Keeps this element awake at `active_opacity` while `true`.
    pub pinned_awake: bool,
    /// Forces `1.0` opaque visibility and disables idle fade-out on this element.
    pub force_opaque: bool,
    /// Automatically sets [`Visibility::Hidden`] when opacity reaches `<= 0.002` for zero GPU cost.
    pub hide_when_transparent: bool,
}

impl Default for HudAutoFade {
    fn default() -> Self {
        Self::ambient_dim(4.5, 0.35)
    }
}

impl HudAutoFade {
    /// Creates an auto-fade controller holding for `hold_secs` before fading to `idle_opacity`.
    #[must_use]
    pub const fn new(hold_secs: f32, idle_opacity: f32) -> Self {
        let clamped_idle = if idle_opacity < 0.0 {
            0.0
        } else if idle_opacity > 1.0 {
            1.0
        } else {
            idle_opacity
        };
        Self {
            active_opacity: 1.0,
            idle_opacity: clamped_idle,
            hold_secs: if hold_secs > 0.0 { hold_secs } else { 0.0 },
            fade_in_rate: 7.5,
            fade_out_rate: 1.8,
            elapsed_idle_secs: 0.0,
            pinned_awake: false,
            force_opaque: false,
            hide_when_transparent: clamped_idle <= 0.002,
        }
    }

    /// Transient HUD banner / readout fading completely to `0.0` (`Visibility::Hidden`) when idle.
    #[must_use]
    pub const fn transient(hold_secs: f32) -> Self {
        Self::new(hold_secs, 0.0)
    }

    /// Ambient HUD cluster dimming smoothly to `idle_opacity` (`> 0.0`) during calm exploration.
    #[must_use]
    pub const fn ambient_dim(hold_secs: f32, idle_opacity: f32) -> Self {
        Self::new(hold_secs, idle_opacity)
    }

    /// Overrides fade-in and fade-out speeds (opacity units per second).
    #[must_use]
    pub const fn with_rates(mut self, fade_in_rate: f32, fade_out_rate: f32) -> Self {
        self.fade_in_rate = if fade_in_rate > 0.05 {
            fade_in_rate
        } else {
            0.05
        };
        self.fade_out_rate = if fade_out_rate > 0.05 {
            fade_out_rate
        } else {
            0.05
        };
        self
    }

    /// Sets initial `pinned_awake` state.
    #[must_use]
    pub const fn pinned(mut self, pinned_awake: bool) -> Self {
        self.pinned_awake = pinned_awake;
        self
    }

    /// Sets initial `force_opaque` override.
    #[must_use]
    pub const fn opaque(mut self, force_opaque: bool) -> Self {
        self.force_opaque = force_opaque;
        self
    }

    /// Resets the inactivity timer so this element wakes smoothly back to `active_opacity`.
    pub const fn wake(&mut self) {
        if self.elapsed_idle_secs > 0.0 {
            self.elapsed_idle_secs = 0.0;
        }
    }

    /// Updates `pinned_awake` without spurious change-detection churn; starts a fresh hold window
    /// when unpinning (`true -> false`).
    pub const fn set_pinned_awake(&mut self, pinned: bool) {
        if self.pinned_awake != pinned {
            self.pinned_awake = pinned;
            if !pinned {
                self.elapsed_idle_secs = 0.0;
            }
        }
    }

    /// Updates `force_opaque` without spurious change-detection churn.
    pub const fn set_force_opaque(&mut self, opaque: bool) {
        if self.force_opaque != opaque {
            self.force_opaque = opaque;
        }
    }

    /// Returns `true` while this auto-fade timer is still counting down its hold window or
    /// actively fading toward its target opacity.
    #[must_use]
    pub fn is_active(&self, current_opacity: f32, a11y_reduced_transparency: bool) -> bool {
        let force_opaque = self.force_opaque || a11y_reduced_transparency;
        let hold = if self.hold_secs.is_finite() {
            self.hold_secs.max(0.0)
        } else {
            0.0
        };
        let elapsed = if self.elapsed_idle_secs.is_finite() {
            self.elapsed_idle_secs.max(0.0)
        } else {
            0.0
        };
        if !force_opaque && !self.pinned_awake && elapsed < hold {
            return true;
        }
        let target = if force_opaque {
            1.0
        } else if self.pinned_awake || elapsed < hold {
            if self.active_opacity.is_finite() {
                self.active_opacity.clamp(0.0, 1.0)
            } else {
                1.0
            }
        } else if self.idle_opacity.is_finite() {
            self.idle_opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cur = if current_opacity.is_finite() {
            current_opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        (cur - target).abs() > 1e-4
    }
}

/// Advances [`HudAutoFade`] timers and smoothly drives [`SubtreeOpacity`] with zero settled churn.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_hud_auto_fade(
    time: Option<Res<'_, Time>>,
    a11y: Option<Res<'_, A11yPreferencesRes>>,
    mut query: Query<'_, '_, (&mut HudAutoFade, &mut SubtreeOpacity, &mut Visibility)>,
) {
    let raw_dt = time.as_deref().map_or(1.0 / 60.0, Time::delta_secs);
    let dt = if raw_dt.is_finite() {
        raw_dt.clamp(0.0, 0.25)
    } else {
        0.0
    };
    let a11y_opaque = a11y
        .as_deref()
        .is_some_and(|prefs| prefs.0.reduced_transparency);
    let reduced_motion = a11y.as_deref().is_some_and(|prefs| prefs.0.reduced_motion);

    for (mut fade, mut subtree_op, mut vis) in &mut query {
        let cfg = *fade.as_ref();
        let hold = if cfg.hold_secs.is_finite() {
            cfg.hold_secs.max(0.0)
        } else {
            0.0
        };
        let active_op = if cfg.active_opacity.is_finite() {
            cfg.active_opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let idle_op = if cfg.idle_opacity.is_finite() {
            cfg.idle_opacity.clamp(0.0, 1.0)
        } else {
            0.0
        };

        let mut next_elapsed = if cfg.elapsed_idle_secs.is_finite() {
            cfg.elapsed_idle_secs.max(0.0)
        } else {
            0.0
        };
        let force_opaque = cfg.force_opaque || a11y_opaque;
        if !force_opaque && !cfg.pinned_awake && next_elapsed < hold && dt > 0.0 {
            next_elapsed = (next_elapsed + dt).min(hold);
            fade.elapsed_idle_secs = next_elapsed;
        }

        let target = if force_opaque {
            1.0
        } else if cfg.pinned_awake || next_elapsed < hold {
            active_op
        } else {
            idle_op
        };

        let cur = if subtree_op.as_ref().0.is_finite() {
            subtree_op.as_ref().0.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let next_op = if (cur - target).abs() <= 1e-4 || reduced_motion {
            target
        } else if target > cur {
            let rate = if cfg.fade_in_rate.is_finite() {
                cfg.fade_in_rate.max(0.05)
            } else {
                7.5
            };
            (cur + rate * dt).min(target)
        } else {
            let rate = if cfg.fade_out_rate.is_finite() {
                cfg.fade_out_rate.max(0.05)
            } else {
                1.8
            };
            (cur - rate * dt).max(target)
        };

        if (subtree_op.as_ref().0 - next_op).abs() > 1e-4 {
            subtree_op.0 = next_op;
        }

        if cfg.hide_when_transparent {
            if next_op <= 0.002 && !force_opaque {
                if *vis.as_ref() != Visibility::Hidden {
                    *vis = Visibility::Hidden;
                }
            } else if *vis.as_ref() == Visibility::Hidden {
                *vis = Visibility::Inherited;
            }
        }
    }
}
