use bevy::prelude::*;

fn main() {
    let mut app = App::new();
    // Default plugins but with runner overrided to test event pump
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Pump Test".into(),
            ..default()
        }),
        ..default()
    }));

    app.set_runner(|mut app| {
        println!("Custom Runner Started!");
        // Overriding WinitRunner means winit events aren't pumped,
        // so the window won't receive OS events during these manual ticks.
        for i in 0..10 {
            println!("Tick {i}");
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        println!("Custom Runner End!");
        AppExit::Success
    });

    app.run();
}
