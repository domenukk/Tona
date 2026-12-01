use core::time::Duration;

use bevy::{
    input::{
        keyboard::KeyboardInput,
        mouse::{MouseButtonInput, MouseMotion, MouseWheel},
    },
    winit::{UpdateMode, WinitSettings},
};
use vut::{
    testing::VutTestHarness,
    throttler::{KeepAwake, VutAppThrottler, VutThrottlerPlugin},
};

fn setup_throttler_test() -> VutTestHarness {
    let mut harness = VutTestHarness::new();
    harness.app.add_plugins(VutThrottlerPlugin);
    harness.app.init_resource::<WinitSettings>();

    // Register messages required by throttler
    harness.app.add_message::<MouseMotion>();
    harness.app.add_message::<KeyboardInput>();
    harness.app.add_message::<MouseButtonInput>();
    harness.app.add_message::<MouseWheel>();

    harness.tick(1);
    harness
}

#[test]
fn test_throttler_goes_to_low_power() {
    let mut harness = setup_throttler_test();

    // Mutate throttler to simulate idle
    {
        let mut throttler = harness.app.world_mut().resource_mut::<VutAppThrottler>();
        throttler.idle_timer_secs = 2.5; // > max_idle_secs (2.0)
    }

    harness.tick(1);

    let settings = harness.app.world().resource::<WinitSettings>();
    assert_eq!(
        settings.focused_mode,
        UpdateMode::reactive_low_power(Duration::from_millis(100))
    );
}

#[test]
fn test_throttler_wake_up() {
    let mut harness = setup_throttler_test();

    // Set to low power first
    {
        let mut throttler = harness.app.world_mut().resource_mut::<VutAppThrottler>();
        throttler.idle_timer_secs = 2.5;
    }
    harness.tick(1);

    // Verify it is low power
    let settings = harness.app.world().resource::<WinitSettings>();
    assert_eq!(
        settings.focused_mode,
        UpdateMode::reactive_low_power(Duration::from_millis(100))
    );

    // Wake up
    {
        let mut throttler = harness.app.world_mut().resource_mut::<VutAppThrottler>();
        throttler.wake_up();
    }

    harness.tick(1);

    // Verify it is Continuous again
    let settings = harness.app.world().resource::<WinitSettings>();
    assert_eq!(settings.focused_mode, UpdateMode::Continuous);
}

#[test]
fn test_throttler_keep_awake() {
    let mut harness = setup_throttler_test();

    // Spawn KeepAwake entity
    harness.app.world_mut().spawn(KeepAwake);

    // Mutate throttler to simulate idle time passing
    {
        let mut throttler = harness.app.world_mut().resource_mut::<VutAppThrottler>();
        throttler.idle_timer_secs = 2.5;
    }

    harness.tick(1);

    // Should still be Continuous because of KeepAwake
    let settings = harness.app.world().resource::<WinitSettings>();
    assert_eq!(settings.focused_mode, UpdateMode::Continuous);
}

#[test]
fn test_throttler_zero_idle_churn_in_continuous_and_stays_awake_during_auto_fade() {
    let mut harness = setup_throttler_test();

    // 1. Continuous mode must produce zero WinitSettings / VutAppThrottler change ticks once settled.
    harness
        .app
        .world_mut()
        .resource_mut::<VutAppThrottler>()
        .set_policy(vut_core::PowerPacingPolicy::Continuous);
    harness.tick(1);
    harness.app.world_mut().clear_trackers();
    harness.tick(3);
    assert!(
        !harness.app.world().is_resource_changed::<WinitSettings>(),
        "Steady Continuous mode must not churn WinitSettings"
    );
    assert!(
        !harness.app.world().is_resource_changed::<VutAppThrottler>(),
        "Steady Continuous mode must not churn VutAppThrottler"
    );

    // 2. ReactiveLowPower stays Continuous while a HudAutoFade is actively fading, then sleeps once settled.
    harness
        .app
        .world_mut()
        .resource_mut::<VutAppThrottler>()
        .set_policy(vut_core::PowerPacingPolicy::default());
    let fader = harness
        .app
        .world_mut()
        .spawn((vut::HudAutoFade::transient(0.5), vut::SubtreeOpacity(1.0)))
        .id();
    harness
        .app
        .world_mut()
        .resource_mut::<VutAppThrottler>()
        .idle_timer_secs = 3.0;
    harness.tick(1);
    assert_eq!(
        harness.app.world().resource::<WinitSettings>().focused_mode,
        UpdateMode::Continuous,
        "Active HudAutoFade must keep ReactiveLowPower awake"
    );

    // Mark auto-fade settled at idle_opacity = 0.0 -> throttler drops to low-power sleep.
    {
        let mut fade = harness
            .app
            .world_mut()
            .get_mut::<vut::HudAutoFade>(fader)
            .expect("fader");
        fade.elapsed_idle_secs = 0.5;
    }
    harness
        .app
        .world_mut()
        .get_mut::<vut::SubtreeOpacity>(fader)
        .expect("opacity")
        .0 = 0.0;
    harness
        .app
        .world_mut()
        .resource_mut::<VutAppThrottler>()
        .idle_timer_secs = 3.0;
    harness.tick(1);
    assert_eq!(
        harness.app.world().resource::<WinitSettings>().focused_mode,
        UpdateMode::reactive_low_power(Duration::from_millis(100))
    );
}
