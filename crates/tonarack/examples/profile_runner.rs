use std::time::Duration;

use bevy::prelude::*;
use tonarack::create_app;

#[derive(Resource)]
struct ProfileTimer(Timer);

fn main() {
    let mut app = create_app(true);
    app.insert_resource(ProfileTimer(Timer::new(
        Duration::from_secs(30),
        TimerMode::Once,
    )));
    app.add_systems(Update, countdown_system);
    app.add_systems(Startup, || {
        println!("Profiling started... Running for 30 seconds.");
    });
    app.run();
}

fn countdown_system(
    time: Res<Time>,
    mut timer: ResMut<ProfileTimer>,
    mut app_exit: MessageWriter<AppExit>,
) {
    timer.0.tick(time.delta());
    if timer.0.is_finished() {
        println!("Profiling finished. Exiting.");
        app_exit.write(AppExit::Success);
    }
}
