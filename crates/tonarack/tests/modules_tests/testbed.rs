use bevy::{app::ScheduleRunnerPlugin, prelude::*};

pub struct ModuleTestbed {
    pub app: App,
}

impl std::fmt::Debug for ModuleTestbed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModuleTestbed").finish()
    }
}

impl Default for ModuleTestbed {
    fn default() -> Self {
        Self::new()
    }
}

impl ModuleTestbed {
    #[must_use]
    pub fn new() -> Self {
        let mut app = App::new();
        app.init_resource::<tonarack::ui::interaction::InteractionState>();
        app.add_plugins(MinimalPlugins.set(ScheduleRunnerPlugin::run_once()));
        app.add_plugins(AssetPlugin::default());
        app.add_plugins(bevy::input::InputPlugin);
        app.add_plugins(bevy::a11y::AccessibilityPlugin);

        // Init Assets
        app.init_asset::<Image>();
        app.init_asset::<Shader>();
        app.init_asset::<Mesh>(); // Usually needed for UI meshes
        app.init_asset::<ColorMaterial>(); // For UI material
        app.init_asset::<Font>();

        // Add plugins
        app.add_plugins(bevy::text::TextPlugin);
        app.init_resource::<UiScale>();

        // Mock window events
        app.add_message::<bevy::window::WindowResized>();
        app.add_message::<bevy::window::WindowCreated>();
        app.add_message::<bevy::window::WindowScaleFactorChanged>();
        app.add_message::<bevy::window::WindowBackendScaleFactorChanged>();
        app.add_message::<bevy::window::WindowFocused>();
        app.add_message::<bevy::window::WindowMoved>();
        app.add_message::<bevy::window::WindowThemeChanged>();
        app.add_message::<bevy::window::WindowOccluded>();
        app.add_message::<bevy::window::WindowDestroyed>();
        app.add_message::<bevy::window::WindowClosing>();

        // Mock picking resources
        app.init_resource::<bevy::picking::hover::HoverMap>();
        app.init_resource::<bevy::picking::events::PointerState>();
        app.add_message::<bevy::picking::pointer::PointerInput>();
        app.add_message::<bevy::picking::backend::PointerHits>();

        Self { app }
    }

    pub fn update(&mut self) {
        self.app.update();
    }
}
