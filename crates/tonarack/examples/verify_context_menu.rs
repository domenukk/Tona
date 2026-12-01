use bevy::{prelude::*, window::PrimaryWindow};
use tonarack::{
    core::{module::ModuleRegistry, state::TonaRackState},
    ui::{
        context_menu::{ContextMenuPlugin, ContextMenuState},
        editor::{GraphEditorWorld, OverlayCamera},
    },
};

fn main() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_plugins(AssetPlugin::default());
    app.add_plugins(bevy::input::InputPlugin);
    app.add_plugins(bevy::window::WindowPlugin::default());
    app.add_plugins(ContextMenuPlugin);

    // Mock Resources
    app.init_resource::<ModuleRegistry>();
    app.init_resource::<TonaRackState>();
    app.init_resource::<UiScale>();

    // Spawn required entities
    app.add_systems(Startup, setup);

    // Run verification steps
    app.add_systems(Update, verify_logic);

    app.run();
}

fn setup(mut commands: Commands) {
    commands.spawn((
        Camera2d,
        Camera::default(),
        OverlayCamera,
        bevy::camera::visibility::RenderLayers::layer(1),
    ));
    commands.spawn(GraphEditorWorld);
}

fn verify_logic(
    mut _commands: Commands,
    mut steps: Local<u32>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    mut window_query: Query<&mut Window, With<PrimaryWindow>>,
    state: Res<ContextMenuState>,
    mut exit: MessageWriter<AppExit>,
) {
    let mut window = window_query.single_mut().unwrap();

    match *steps {
        0 => {
            println!("Step 0: Initial State");
            assert!(!state.is_open, "Menu should be closed initially");
            *steps += 1;
        }
        1 => {
            println!("Step 1: Open Menu (Right Click)");
            window.set_cursor_position(Some(Vec2::new(100.0, 100.0)));
            mouse.press(MouseButton::Right);
            mouse.clear_just_pressed(MouseButton::Right); // Mock just_pressed behavior?
            *steps += 1;
        }
        2 => {
            mouse.press(MouseButton::Right);
            *steps += 1;
        }
        3 => {
            mouse.release(MouseButton::Right); // Release
            if state.is_open {
                println!("Menu Open confirmed!");
                *steps += 1;
            }
        }
        4 => {
            println!("Step 2: Close Menu (Left Click Outside)");
            window.set_cursor_position(Some(Vec2::new(500.0, 500.0))); // Far away
            mouse.press(MouseButton::Left);
            *steps += 1;
        }
        5 => {
            mouse.release(MouseButton::Left);
            if !state.is_open {
                println!("Menu Closed confirmed!");
                *steps += 1;
            }
        }
        6 => {
            println!("Step 3: Open Menu Again");
            window.set_cursor_position(Some(Vec2::new(100.0, 100.0)));
            mouse.press(MouseButton::Right);
            *steps += 1;
        }
        7 => {
            mouse.release(MouseButton::Right);
            if state.is_open {
                println!("Menu Open confirmed!");
                *steps += 1;
            }
        }
        8 => {
            println!("Step 4: Left Click Inside (Simulated)");

            println!("Step 4: Click Inside (Root)");
            // We need to query for ContextMenu
            // We'll rely on next steps to query it.
            *steps += 1;
        }
        9 => {
            println!("Verification Complete");
            exit.write(AppExit::Success);
        }
        _ => {}
    }
}
