use bevy::prelude::*;

/// Timer component to delay screenshot capture.
#[derive(Component, Debug)]
pub struct ScreenshotTimer(Timer);

/// Spawns a screenshot timer.
pub fn setup_screenshot_timer(mut commands: Commands) {
    commands.spawn(ScreenshotTimer(Timer::from_seconds(0.5, TimerMode::Once)));
}

/// Triggers screenshot logic.
pub fn trigger_screenshot(
    mut commands: Commands,
    mut query: Query<(Entity, &mut ScreenshotTimer)>,
    time: Res<Time>,
) {
    for (entity, mut timer) in &mut query {
        timer.0.tick(time.delta());
        if timer.0.just_finished() {
            info!("Triggering screenshot capture...");
            // Bevy 0.17+ Screenshot API
            commands
                .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(
                    "screenshot.png",
                ));
            commands.entity(entity).try_despawn();
        }
    }
}
