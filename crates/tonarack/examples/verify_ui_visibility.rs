use bevy::prelude::*;
use tonarack::GamePlugin;

fn main() {
    App::new()
        .add_plugins(DefaultPlugins)
        .add_plugins(GamePlugin)
        .add_systems(Startup, setup_test_ui)
        .add_systems(Update, screenshot_and_verify)
        .run();
}

#[derive(Component)]
struct TestUiNode;

fn setup_test_ui(mut commands: Commands) {
    // Spawn a distinct red square at top-left to verify UI rendering
    commands.spawn((
        Node {
            width: Val::Px(100.0),
            height: Val::Px(100.0),
            position_type: PositionType::Absolute,
            left: Val::Px(10.0),
            top: Val::Px(10.0),
            ..default()
        },
        BackgroundColor(Color::srgb(1.0, 0.0, 0.0)),
        ZIndex(999), // Ensure it's on top
        TestUiNode,
    ));
}

fn screenshot_and_verify(mut frame_count: Local<u32>, mut exit: MessageWriter<AppExit>) {
    *frame_count += 1;

    // Just run for a bit to let user see
    if *frame_count == 300 {
        println!("Test finished. If you saw a red square, UI is working.");
        exit.write(AppExit::Success);
    }
}
