//! Energy-saving reactive frame pacer (`VutAppThrottler`).
//!
//! Eliminates needless CPU/GPU redraws by sleeping when UI is settled and waking strictly on
//! hardware input, window/DPI/fold resize, reactive `Signal`/`Bind` data diffs, theme/a11y changes,
//! visible animations, low-rate caret/clock blinks, or underlying redraws beneath visible
//! see-through / frosted surfaces.

mod probes;

use core::time::Duration;

use bevy::{
    prelude::*,
    window::RequestRedraw,
    winit::{UpdateMode, WinitSettings},
};
use probes::{
    HardwareInputProbes, LifecycleVisibilityState, ThrottlerAnimations, ViewportAndThemeProbes,
};
use vut_core::{PowerPacingPolicy, RedrawReason};

/// Marker component to force the application to remain in `Continuous` update mode.
///
/// Add this to entities that require continuous rendering (e.g. live oscilloscope, active brush)
/// and remove it when they come to rest to allow the app to sleep at `0 Hz`.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct KeepAwake;

/// Tracks overall app activity and steers `WinitSettings` to eliminate needless redraws.
#[derive(Resource, Debug)]
pub struct VutAppThrottler {
    /// Seconds of inactivity before `ReactiveLowPower` / `AdaptiveRefresh` parks the loop.
    pub max_idle_secs: f32,
    /// Accumulated seconds without input or active animations.
    pub idle_timer_secs: f32,
    /// Active cross-platform power and frame-pacing policy.
    pub policy: PowerPacingPolicy,
    pending_reason: Option<RedrawReason>,
    pending_settle_frames: u8,
    last_reason: RedrawReason,
}

impl Default for VutAppThrottler {
    fn default() -> Self {
        Self {
            max_idle_secs: 2.0,
            idle_timer_secs: 0.0,
            policy: PowerPacingPolicy::default(),
            pending_reason: None,
            pending_settle_frames: 1,
            last_reason: RedrawReason::Settling,
        }
    }
}

impl VutAppThrottler {
    /// Creates a strict zero-redraw event-driven throttler (`0 Hz` sleep as soon as UI settles).
    #[must_use]
    pub const fn event_driven() -> Self {
        Self {
            max_idle_secs: 0.0,
            idle_timer_secs: 0.0,
            policy: PowerPacingPolicy::event_driven(),
            pending_reason: None,
            pending_settle_frames: 2,
            last_reason: RedrawReason::Settling,
        }
    }

    /// Wakes the application out of low-power sleep (`idle_timer_secs = 0.0`).
    pub const fn wake_up(&mut self) {
        self.wake_for(RedrawReason::DataChanged);
    }

    /// Wakes the application for a specific [`RedrawReason`], queuing exact layout/render settle
    /// frames under [`PowerPacingPolicy::EventDriven`].
    pub const fn wake_for(&mut self, reason: RedrawReason) {
        self.idle_timer_secs = 0.0;
        self.pending_reason = Some(reason);
        let settle = match self.policy {
            PowerPacingPolicy::EventDriven { settle_frames, .. } => {
                if settle_frames == 0 {
                    1
                } else if settle_frames > 8 {
                    8
                } else {
                    settle_frames
                }
            }
            _ => 2,
        };
        if self.pending_settle_frames < settle {
            self.pending_settle_frames = settle;
        }
    }

    /// Diagnostic reason from the most recent throttler tick.
    #[inline]
    #[must_use]
    pub const fn last_reason(&self) -> RedrawReason {
        self.last_reason
    }

    /// Returns `true` when the event loop is parked in low-power / `0 Hz` sleep (including
    /// coarse low-rate caret/clock timer waits).
    #[inline]
    #[must_use]
    pub const fn is_parked(&self) -> bool {
        matches!(
            self.last_reason,
            RedrawReason::Idle | RedrawReason::LowRateTimer { .. }
        )
    }

    /// Configures a cross-platform [`PowerPacingPolicy`].
    pub const fn set_policy(&mut self, policy: PowerPacingPolicy) {
        self.policy = policy;
        match policy {
            PowerPacingPolicy::Continuous => {}
            PowerPacingPolicy::EventDriven { settle_frames, .. } => {
                self.max_idle_secs = 0.0;
                self.pending_settle_frames = if settle_frames == 0 { 1 } else { settle_frames };
            }
            PowerPacingPolicy::ReactiveLowPower {
                idle_timeout_secs, ..
            }
            | PowerPacingPolicy::AdaptiveRefresh {
                idle_timeout_secs, ..
            } => {
                self.max_idle_secs = idle_timeout_secs;
            }
        }
    }
}

/// Wakes [`VutAppThrottler`] and queues a window [`RequestRedraw`] when reactive data mutates.
pub(crate) fn wake_world_for_data(world: &mut World) {
    let mut should_request = false;
    if let Some(mut throttler) = world.get_resource_mut::<VutAppThrottler>() {
        should_request = throttler.is_parked();
        throttler.wake_for(RedrawReason::DataChanged);
    }
    if should_request && world.contains_resource::<Messages<RequestRedraw>>() {
        world.write_message(RequestRedraw);
    }
}

/// Plugin registering [`VutAppThrottler`] and its reactive redraw/sleep controller.
#[derive(Debug)]
pub struct VutThrottlerPlugin;

impl Plugin for VutThrottlerPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "std")]
        if !app.world().contains_resource::<WinitSettings>() {
            app.init_resource::<WinitSettings>();
        }
        app.add_message::<RequestRedraw>();
        app.init_resource::<VutAppThrottler>();
        app.add_systems(Update, update_throttler);
    }
}

#[derive(Default)]
struct ThrottlerLocalState {
    vp_theme_initialized: bool,
    lifecycle: LifecycleVisibilityState,
    #[cfg(feature = "glass")]
    last_backdrop_gen: Option<u64>,
}

fn set_winit_modes_if_changed(
    winit_settings: &mut Option<ResMut<'_, WinitSettings>>,
    focused: UpdateMode,
    unfocused: Option<UpdateMode>,
) {
    let Some(settings) = winit_settings.as_mut() else {
        return;
    };
    if settings.as_ref().focused_mode != focused {
        settings.focused_mode = focused;
    }
    if let Some(unf) = unfocused
        && settings.as_ref().unfocused_mode != unf
    {
        settings.unfocused_mode = unf;
    }
}

fn set_reason_if_changed(throttler: &mut ResMut<'_, VutAppThrottler>, reason: RedrawReason) {
    if throttler.as_ref().last_reason != reason {
        throttler.last_reason = reason;
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct WakeEventProbes<'w, 's> {
    hw_inputs: HardwareInputProbes<'w, 's>,
    vp_theme: ViewportAndThemeProbes<'w, 's>,
    #[cfg(feature = "glass")]
    backdrop: probes::SeeThroughBackdropProbe<'w, 's>,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn update_throttler(
    time: Res<'_, Time>,
    mut local: Local<'_, ThrottlerLocalState>,
    mut wakes: WakeEventProbes<'_, '_>,
    mut throttler: ResMut<'_, VutAppThrottler>,
    animations: ThrottlerAnimations<'_, '_>,
    keep_awake: Query<'_, '_, (), With<KeepAwake>>,
    mut winit_settings: Option<ResMut<'_, WinitSettings>>,
) {
    // Always drain hardware & window cursors so stale messages never replay across 2-frame buffers.
    let local_state = &mut *local;
    let input_active = wakes.hw_inputs.poll();
    let env_reason = wakes.vp_theme.poll(
        &mut local_state.vp_theme_initialized,
        &mut local_state.lifecycle,
    );
    #[cfg(feature = "glass")]
    let backdrop_active = wakes.backdrop.poll(&mut local_state.last_backdrop_gen);
    #[cfg(not(feature = "glass"))]
    let backdrop_active = false;

    let queued_reason = if throttler.as_ref().pending_reason.is_some() {
        throttler.pending_reason.take()
    } else {
        None
    };

    let trigger_reason = if input_active {
        Some(RedrawReason::UserInput)
    } else if env_reason.is_some() {
        env_reason
    } else if backdrop_active {
        Some(RedrawReason::SeeThroughBackdrop)
    } else {
        queued_reason
    };

    let policy = throttler.as_ref().policy;
    if matches!(policy, PowerPacingPolicy::Continuous) {
        if throttler.as_ref().idle_timer_secs != 0.0 {
            throttler.idle_timer_secs = 0.0;
        }
        set_reason_if_changed(&mut throttler, RedrawReason::KeepAwake);
        set_winit_modes_if_changed(&mut winit_settings, UpdateMode::Continuous, None);
        return;
    }

    let hidden_in_background = local.lifecycle.suspended || local.lifecycle.occluded;
    let window_focused = local.lifecycle.focused;

    // Strict zero-redraw `EventDriven` mode: zero arbitrary multi-second tail burn!
    if let PowerPacingPolicy::EventDriven {
        settle_frames,
        max_sleep_ms,
    } = policy
    {
        let park_dur = Duration::from_millis(max_sleep_ms.max(1));
        let unfocus_mode = Some(UpdateMode::reactive_low_power(park_dur));
        if hidden_in_background {
            if throttler.as_ref().pending_settle_frames != 0 {
                throttler.pending_settle_frames = 0;
            }
            set_reason_if_changed(&mut throttler, RedrawReason::Idle);
            set_winit_modes_if_changed(
                &mut winit_settings,
                UpdateMode::reactive_low_power(park_dur),
                unfocus_mode,
            );
            return;
        }
        if !keep_awake.is_empty() {
            set_reason_if_changed(&mut throttler, RedrawReason::KeepAwake);
            set_winit_modes_if_changed(&mut winit_settings, UpdateMode::Continuous, unfocus_mode);
            return;
        }
        if let Some(reason) = trigger_reason {
            let need = settle_frames.clamp(1, 8);
            if throttler.as_ref().idle_timer_secs != 0.0 {
                throttler.idle_timer_secs = 0.0;
            }
            throttler.pending_settle_frames = need.saturating_sub(1);
            set_reason_if_changed(&mut throttler, reason);
            set_winit_modes_if_changed(&mut winit_settings, UpdateMode::Continuous, unfocus_mode);
            return;
        }
        if animations.any_active() {
            if throttler.as_ref().pending_settle_frames < 1 {
                throttler.pending_settle_frames = 1;
            }
            set_reason_if_changed(&mut throttler, RedrawReason::Animation);
            set_winit_modes_if_changed(&mut winit_settings, UpdateMode::Continuous, unfocus_mode);
            return;
        }
        if throttler.as_ref().pending_settle_frames > 0 {
            throttler.pending_settle_frames -= 1;
            set_reason_if_changed(&mut throttler, RedrawReason::Settling);
            set_winit_modes_if_changed(&mut winit_settings, UpdateMode::Continuous, unfocus_mode);
            return;
        }
        if let Some(blink_ms) = animations.low_rate_wake_ms(window_focused) {
            let eff_ms = blink_ms.min(max_sleep_ms).max(16);
            set_reason_if_changed(
                &mut throttler,
                RedrawReason::LowRateTimer {
                    next_wake_ms: eff_ms,
                },
            );
            set_winit_modes_if_changed(
                &mut winit_settings,
                UpdateMode::reactive_low_power(Duration::from_millis(eff_ms)),
                unfocus_mode,
            );
            return;
        }
        set_reason_if_changed(&mut throttler, RedrawReason::Idle);
        set_winit_modes_if_changed(
            &mut winit_settings,
            UpdateMode::reactive_low_power(park_dur),
            unfocus_mode,
        );
        return;
    }

    let (idle_wait, unfocused_wait) = match policy {
        PowerPacingPolicy::Continuous | PowerPacingPolicy::EventDriven { .. } => {
            (Duration::ZERO, Duration::from_secs(1))
        }
        PowerPacingPolicy::ReactiveLowPower {
            idle_wait_ms,
            unfocused_wait_ms,
            ..
        } => (
            Duration::from_millis(idle_wait_ms.max(1)),
            Duration::from_millis(unfocused_wait_ms.max(1)),
        ),
        PowerPacingPolicy::AdaptiveRefresh { idle_hz, .. } => {
            let hz = f64::from(idle_hz.max(1));
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "Frame interval in ms is strictly in 1..=1000"
            )]
            let interval_ms = ((1000.0 / hz).round() as u64).max(1);
            (
                Duration::from_millis(interval_ms),
                Duration::from_millis((interval_ms * 4).max(250)),
            )
        }
    };
    let unfocus_mode = Some(UpdateMode::reactive_low_power(unfocused_wait));
    if hidden_in_background {
        set_reason_if_changed(&mut throttler, RedrawReason::Idle);
        set_winit_modes_if_changed(
            &mut winit_settings,
            UpdateMode::reactive_low_power(unfocused_wait),
            unfocus_mode,
        );
        return;
    }

    if let Some(reason) = trigger_reason {
        if throttler.as_ref().idle_timer_secs != 0.0 {
            throttler.idle_timer_secs = 0.0;
        }
        set_reason_if_changed(&mut throttler, reason);
        set_winit_modes_if_changed(&mut winit_settings, UpdateMode::Continuous, unfocus_mode);
        return;
    }

    let has_animations = animations.any_active();
    let is_awake = !keep_awake.is_empty();
    if has_animations || is_awake {
        if throttler.as_ref().idle_timer_secs != 0.0 {
            throttler.idle_timer_secs = 0.0;
        }
        let why = if is_awake {
            RedrawReason::KeepAwake
        } else {
            RedrawReason::Animation
        };
        set_reason_if_changed(&mut throttler, why);
        set_winit_modes_if_changed(&mut winit_settings, UpdateMode::Continuous, unfocus_mode);
        return;
    }

    // Avoid mutating `VutAppThrottler` on already-parked frames (zero resource change-tick churn).
    let max_idle = throttler.as_ref().max_idle_secs;
    if throttler.as_ref().idle_timer_secs <= max_idle {
        let dt = time.delta_secs();
        if dt > 0.0 {
            throttler.idle_timer_secs += dt;
        }
    }

    if throttler.as_ref().idle_timer_secs > max_idle {
        if let Some(blink_ms) = animations.low_rate_wake_ms(window_focused) {
            let blink_dur = Duration::from_millis(blink_ms).max(idle_wait);
            let next_wake_ms = u64::try_from(blink_dur.as_millis()).unwrap_or(blink_ms);
            set_reason_if_changed(&mut throttler, RedrawReason::LowRateTimer { next_wake_ms });
            set_winit_modes_if_changed(
                &mut winit_settings,
                UpdateMode::reactive_low_power(blink_dur),
                unfocus_mode,
            );
        } else {
            set_reason_if_changed(&mut throttler, RedrawReason::Idle);
            set_winit_modes_if_changed(
                &mut winit_settings,
                UpdateMode::reactive_low_power(idle_wait),
                unfocus_mode,
            );
        }
    } else {
        set_reason_if_changed(&mut throttler, RedrawReason::Settling);
        set_winit_modes_if_changed(&mut winit_settings, UpdateMode::Continuous, unfocus_mode);
    }
}

#[cfg(test)]
mod tests {
    use bevy::{
        ecs::system::RunSystemOnce,
        input::{ButtonState, InputPlugin, keyboard::KeyboardInput, mouse::MouseMotion},
    };

    use super::*;
    use crate::animations::AnimationTrack;

    fn setup_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(InputPlugin);
        app.init_resource::<WinitSettings>();
        app.init_resource::<VutAppThrottler>();
        app.add_systems(Update, update_throttler);
        app
    }

    #[test]
    fn test_throttler_idle_timeout() {
        let mut app = setup_app();

        // Initial state
        {
            let throttler = app.world().resource::<VutAppThrottler>();
            assert_eq!(throttler.idle_timer_secs, 0.0);

            let winit_settings = app.world().resource::<WinitSettings>();
            assert_eq!(winit_settings.focused_mode, UpdateMode::Continuous);
        }

        // Run one frame with no input
        app.update();

        // Manually set idle timer to simulate time passing
        {
            let mut throttler = app.world_mut().resource_mut::<VutAppThrottler>();
            throttler.idle_timer_secs = 3.0;
        }
        app.update();

        {
            let throttler = app.world().resource::<VutAppThrottler>();
            assert!(
                (throttler.idle_timer_secs - 3.0).abs() < 0.4,
                "Expected idle_timer_secs to be close to 3.0, got {}",
                throttler.idle_timer_secs
            );

            let winit_settings = app.world().resource::<WinitSettings>();
            assert_eq!(
                winit_settings.focused_mode,
                UpdateMode::reactive_low_power(Duration::from_millis(100))
            );
        }
    }

    #[test]
    fn test_throttler_wake_on_input() {
        let mut app = setup_app();

        // Set to idle state
        {
            let mut throttler = app.world_mut().resource_mut::<VutAppThrottler>();
            throttler.idle_timer_secs = 3.0;
            let mut winit_settings = app.world_mut().resource_mut::<WinitSettings>();
            winit_settings.focused_mode =
                UpdateMode::reactive_low_power(Duration::from_millis(100));
        }

        app.world_mut()
            .run_system_once(|mut writer: MessageWriter<'_, MouseMotion>| {
                writer.write(MouseMotion {
                    delta: Vec2::new(1.0, 1.0),
                });
            })
            .expect("send mouse motion");

        app.update();

        {
            let throttler = app.world().resource::<VutAppThrottler>();
            assert_eq!(throttler.idle_timer_secs, 0.0);

            let winit_settings = app.world().resource::<WinitSettings>();
            assert_eq!(winit_settings.focused_mode, UpdateMode::Continuous);
        }
    }

    #[test]
    fn test_throttler_keep_awake() {
        let mut app = setup_app();

        // Spawn entity with KeepAwake
        app.world_mut().spawn(KeepAwake);

        // Set to near idle state
        {
            let mut throttler = app.world_mut().resource_mut::<VutAppThrottler>();
            throttler.idle_timer_secs = 1.9;
        }

        app.update();

        {
            let throttler = app.world().resource::<VutAppThrottler>();
            // Should reset to 0 because KeepAwake was detected
            assert!(
                throttler.idle_timer_secs < 0.1,
                "Expected idle_timer_secs to be close to 0.0, got {}",
                throttler.idle_timer_secs
            );

            let winit_settings = app.world().resource::<WinitSettings>();
            assert_eq!(winit_settings.focused_mode, UpdateMode::Continuous);
        }
    }

    #[test]
    fn test_throttler_wake_on_keyboard_input() {
        let mut app = setup_app();
        app.add_message::<KeyboardInput>();

        // Set to idle state
        {
            let mut throttler = app.world_mut().resource_mut::<VutAppThrottler>();
            throttler.idle_timer_secs = 3.0;
            let mut winit_settings = app.world_mut().resource_mut::<WinitSettings>();
            winit_settings.focused_mode =
                UpdateMode::reactive_low_power(Duration::from_millis(100));
        }

        app.world_mut()
            .resource_mut::<Messages<KeyboardInput>>()
            .write(KeyboardInput {
                key_code: KeyCode::KeyA,
                logical_key: bevy::input::keyboard::Key::Character("a".into()),
                text: Some("a".into()),
                state: ButtonState::Pressed,
                window: Entity::PLACEHOLDER,
                repeat: false,
            });

        app.update();

        {
            let throttler = app.world().resource::<VutAppThrottler>();
            assert_eq!(throttler.idle_timer_secs, 0.0);

            let winit_settings = app.world().resource::<WinitSettings>();
            assert_eq!(winit_settings.focused_mode, UpdateMode::Continuous);
        }
    }

    #[test]
    fn test_throttler_animation_keeps_awake() {
        let mut app = setup_app();

        // Spawn entity with AnimationTrack
        app.world_mut().spawn(AnimationTrack::new(
            crate::animations::AnimationProperty::Width,
            0.0,
            100.0,
            1.0,
            crate::animations::EaseCurve::Linear,
        ));

        // Set to near idle state
        {
            let mut throttler = app.world_mut().resource_mut::<VutAppThrottler>();
            throttler.idle_timer_secs = 1.9;
        }

        app.update();

        {
            let throttler = app.world().resource::<VutAppThrottler>();
            // Should reset to 0 because AnimationTrack was detected
            assert!(
                throttler.idle_timer_secs < 0.1,
                "Expected idle_timer_secs to be close to 0.0, got {}",
                throttler.idle_timer_secs
            );

            let winit_settings = app.world().resource::<WinitSettings>();
            assert_eq!(winit_settings.focused_mode, UpdateMode::Continuous);
        }
    }

    #[test]
    fn test_throttler_disabled_theme_blender_does_not_leak_continuous_wakes() {
        let mut app = setup_app();
        app.insert_resource(VutAppThrottler::event_driven());
        app.init_resource::<crate::theme::ThemeBlenderRes>();
        // Settle initial startup frames (frame 0..=3).
        for _ in 0..4 {
            app.update();
        }
        assert!(
            app.world().resource::<VutAppThrottler>().is_parked(),
            "Disabled ThemeBlenderRes must allow EventDriven throttler to park at 0 Hz"
        );
        // Mutating ThemeBlenderRes while disabled must not keep the app permanently awake.
        {
            let mut blender = app
                .world_mut()
                .resource_mut::<crate::theme::ThemeBlenderRes>();
            blender.0.enabled = false;
        }
        app.update();
        assert!(
            app.world().resource::<VutAppThrottler>().is_parked(),
            "Touching disabled ThemeBlenderRes must not trigger idle redraw wake"
        );
    }
}
