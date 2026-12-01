use bevy::{
    input::{mouse::MouseMotion, touch::Touches},
    prelude::*,
};

/// Shared input calculations for widget interactions.
#[derive(Resource, Default, Debug)]
pub struct WidgetInputDelta {
    /// The calculated delta for the current frame (screen space, Y-down usually, but we might normalize).
    pub delta: Vec2,
    /// Whether the interaction was released this frame.
    pub released: bool,
    /// Current view scale (e.g. from `GraphCamera`).
    pub scale: f32,
    /// Shift key pressed (for precision).
    pub precision_mode: bool,
}

/// Calculates input delta and state common to all widgets.
pub fn update_widget_input_delta(
    mut delta_state: ResMut<WidgetInputDelta>,
    mouse_button: Res<ButtonInput<MouseButton>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut mouse_motion: MessageReader<MouseMotion>,
    touches: Res<Touches>,
    camera_query: Query<&Projection, With<crate::ui::editor::GraphCamera>>,
) {
    // 1. Calculate Cursor/Touch Delta
    let mut cursor_delta = Vec2::ZERO;
    for event in mouse_motion.read() {
        cursor_delta += event.delta;
    }

    let mouse_released = mouse_button.just_released(MouseButton::Left);
    let touch_released = touches.any_just_released();
    delta_state.released = mouse_released || touch_released;

    // Use Manual Delta for Mouse (better in browser), Touches for Touch
    let mut drag_delta = Vec2::ZERO;

    // If mouse button is held, use cursor delta
    if mouse_button.pressed(MouseButton::Left) {
        drag_delta += cursor_delta;
    }

    if let Some(touch) = touches.iter().next() {
        drag_delta += touch.delta();
    }

    delta_state.delta = drag_delta;

    // 2. Detect Scale (GraphCamera)
    delta_state.scale = if let Some(Projection::Orthographic(ortho)) = camera_query.iter().next() {
        ortho.scale
    } else {
        1.0
    };

    // 3. Precision Mode
    delta_state.precision_mode = keyboard.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
}

/// Updates the global cursor position resource when the window cursor moves.
pub fn update_cursor_position(
    windows: Query<&Window>,
    mut interaction_state: ResMut<crate::ui::interaction::InteractionState>,
) {
    let Some(window) = windows.iter().next() else {
        return;
    };
    let Some(cursor_pos) = window.cursor_position() else {
        return;
    };

    if interaction_state.last_window_cursor != Some(cursor_pos) {
        interaction_state.last_window_cursor = Some(cursor_pos);
        interaction_state.cursor_pos = cursor_pos;
    }
}

/// Plugin for handling shared widget interaction logic.
#[derive(Debug)]
pub struct WidgetInteractionsPlugin;

impl Plugin for WidgetInteractionsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WidgetInputDelta>()
            .add_systems(Update, (update_widget_input_delta, update_cursor_position));
    }
}
