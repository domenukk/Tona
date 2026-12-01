use bevy::prelude::*;
use vut::Interaction;

use crate::widgets::arrangement_timeline::{
    components::TimelineContainer, types::ArrangementTimelineState,
};

/// Zoom sensitivity per scroll wheel tick.
const ZOOM_SPEED: f32 = 0.1;
/// Pan speed in pixels per scroll wheel tick.
const SCROLL_SPEED: f32 = 20.0;

pub fn handle_timeline_input(
    mut timeline_q: Query<(&mut ArrangementTimelineState, &Interaction), With<TimelineContainer>>,
    mut scroll_evr: bevy::prelude::MessageReader<bevy::input::mouse::MouseWheel>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
) {
    let mut wheel_y = 0.0;
    let mut wheel_x = 0.0;
    for ev in scroll_evr.read() {
        wheel_y += ev.y;
        wheel_x += ev.x;
    }

    if wheel_y == 0.0 && wheel_x == 0.0 {
        return;
    }

    let is_ctrl = keys
        .as_ref()
        .is_some_and(|k| k.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]));
    let is_shift = keys
        .as_ref()
        .is_some_and(|k| k.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]));

    for (mut state, interaction) in &mut timeline_q {
        if *interaction == Interaction::Hovered {
            if is_ctrl {
                let old_zoom = state.target_zoom_x;
                state.target_zoom_x *= 1.0 + wheel_y * ZOOM_SPEED;
                state.target_zoom_x = state
                    .target_zoom_x
                    .clamp(state.min_zoom_x, state.max_zoom_x);
                state.target_offset.x *= state.target_zoom_x / old_zoom;
            } else if is_shift {
                state.target_offset.x += wheel_y * SCROLL_SPEED;
            } else {
                state.target_offset.y += wheel_y * SCROLL_SPEED;
                state.target_offset.x += wheel_x * SCROLL_SPEED;
            }
        }
    }
}
