//! BPM arrow, drag, motion, and keyboard numeric entry handlers for `Universal Sequencer`.

use bevy::prelude::{
    ButtonInput, Changed, Commands, Entity, KeyCode, MessageReader, MouseButton, Query, Res,
    ResMut, With, format,
};
use vut::Interaction;

use crate::modules::universal_sequencer::{
    BpmInputBuffer, BpmInteractionState, SequencerBpmArrow, SequencerBpmDisplay,
};

type BpmDisplayQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction),
    (With<SequencerBpmDisplay>, Changed<Interaction>),
>;

const MIN_BPM: f32 = 1.0;
const MAX_BPM: f32 = 999.0;
const BPM_ARROW_STEP: f32 = 1.0;
const BPM_CLICK_THRESHOLD_PX: f32 = 2.0;
const BPM_MOTION_EPS_PX: f32 = 0.001;
const BPM_DRAG_SCALE: f32 = 0.5;

/// Increments or decrements global BPM when a [`SequencerBpmArrow`] is clicked.
pub fn handle_bpm_arrows(
    query: Query<(&Interaction, &SequencerBpmArrow), Changed<Interaction>>,
    mut state: ResMut<crate::core::state::TonaRackState>,
) {
    if !query
        .iter()
        .any(|(interaction, _)| *interaction == Interaction::Pressed)
    {
        return;
    }

    let Some(global_settings) = state.get_global_mut::<crate::core::data_model::GlobalSettings>()
    else {
        return;
    };

    for (interaction, arrow) in &query {
        if *interaction == Interaction::Pressed {
            if arrow.increment {
                global_settings.bpm = (global_settings.bpm + BPM_ARROW_STEP).min(MAX_BPM);
            } else {
                global_settings.bpm = (global_settings.bpm - BPM_ARROW_STEP).max(MIN_BPM);
            }
        }
    }
}

/// Starts a BPM drag or enters text-input mode on a short click of [`SequencerBpmDisplay`].
pub fn handle_bpm_drag(
    mut commands: Commands,
    mut query: BpmDisplayQuery,
    mut state: ResMut<BpmInteractionState>,
    tonarack_state: Res<crate::core::state::TonaRackState>,
    input: Res<ButtonInput<MouseButton>>,
) {
    for (entity, interaction) in &mut query {
        if *interaction == Interaction::Pressed {
            state.dragging = Some(entity);
            if let Some(s) = tonarack_state.get_global::<crate::core::data_model::GlobalSettings>()
            {
                state.start_val = s.bpm;
            }
            state.accumulated_drag = 0.0;
        }
    }

    if input.just_released(MouseButton::Left)
        && let Some(entity) = state.dragging
    {
        state.dragging = None;
        if state.accumulated_drag.abs() < BPM_CLICK_THRESHOLD_PX
            && let Some(s) = tonarack_state.get_global::<crate::core::data_model::GlobalSettings>()
        {
            commands
                .entity(entity)
                .insert(BpmInputBuffer(format!("{:.1}", s.bpm)));
        }
    }
}

/// Applies vertical mouse motion to global BPM while dragging [`SequencerBpmDisplay`].
pub fn handle_bpm_motion(
    mut state: ResMut<BpmInteractionState>,
    mut motion_events: MessageReader<bevy::input::mouse::MouseMotion>,
    mut tonarack_state: ResMut<crate::core::state::TonaRackState>,
) {
    if state.dragging.is_some() {
        let mut delta = 0.0;
        for ev in motion_events.read() {
            delta -= ev.delta.y;
        }

        if delta.abs() > BPM_MOTION_EPS_PX {
            state.accumulated_drag += delta;

            if let Some(global_settings) =
                tonarack_state.get_global_mut::<crate::core::data_model::GlobalSettings>()
            {
                let new_val = (state.start_val + state.accumulated_drag * BPM_DRAG_SCALE)
                    .clamp(MIN_BPM, MAX_BPM);
                global_settings.bpm = new_val;
            }
        }
    }
}

/// Processes digit/enter/escape keyboard input for an active [`BpmInputBuffer`].
pub fn handle_bpm_input(
    mut commands: Commands,
    mut query: Query<(Entity, &mut BpmInputBuffer), With<SequencerBpmDisplay>>,
    keyboard: ResMut<ButtonInput<KeyCode>>,
    mut tonarack_state: ResMut<crate::core::state::TonaRackState>,
) {
    for (entity, mut buffer) in &mut query {
        let mut commit = false;
        let mut cancel = false;

        if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::NumpadEnter) {
            commit = true;
        } else if keyboard.just_pressed(KeyCode::Escape) {
            cancel = true;
        } else if keyboard.just_pressed(KeyCode::Backspace) {
            buffer.0.pop();
        } else {
            for key in keyboard.get_just_pressed() {
                match key {
                    KeyCode::Digit0 | KeyCode::Numpad0 => buffer.0.push('0'),
                    KeyCode::Digit1 | KeyCode::Numpad1 => buffer.0.push('1'),
                    KeyCode::Digit2 | KeyCode::Numpad2 => buffer.0.push('2'),
                    KeyCode::Digit3 | KeyCode::Numpad3 => buffer.0.push('3'),
                    KeyCode::Digit4 | KeyCode::Numpad4 => buffer.0.push('4'),
                    KeyCode::Digit5 | KeyCode::Numpad5 => buffer.0.push('5'),
                    KeyCode::Digit6 | KeyCode::Numpad6 => buffer.0.push('6'),
                    KeyCode::Digit7 | KeyCode::Numpad7 => buffer.0.push('7'),
                    KeyCode::Digit8 | KeyCode::Numpad8 => buffer.0.push('8'),
                    KeyCode::Digit9 | KeyCode::Numpad9 => buffer.0.push('9'),
                    KeyCode::Period | KeyCode::NumpadDecimal if !buffer.0.contains('.') => {
                        buffer.0.push('.');
                    }
                    _ => {}
                }
            }
        }

        if commit {
            match buffer.0.parse::<f32>() {
                Ok(val) if val.is_finite() => {
                    if let Some(global_settings) =
                        tonarack_state.get_global_mut::<crate::core::data_model::GlobalSettings>()
                    {
                        global_settings.bpm = val.clamp(MIN_BPM, MAX_BPM);
                    }
                }
                Ok(_) => bevy::log::debug!("Ignoring non-finite BPM input '{}'", buffer.0),
                Err(err) => bevy::log::debug!("Ignoring invalid BPM input '{}': {err}", buffer.0),
            }
            commands.entity(entity).remove::<BpmInputBuffer>();
        } else if cancel {
            commands.entity(entity).remove::<BpmInputBuffer>();
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::{App, DetectChanges, Update, Vec2};

    use super::*;

    #[test]
    fn test_handle_bpm_arrows_does_not_mutate_tonarack_state_when_idle() {
        let mut app = App::new();
        app.init_resource::<crate::core::state::TonaRackState>();
        app.add_systems(Update, handle_bpm_arrows);

        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);

        let state_ref = app
            .world()
            .get_resource_ref::<crate::core::state::TonaRackState>()
            .unwrap();
        assert!(
            !state_ref.is_changed(),
            "handle_bpm_arrows must not mark TonaRackState as changed on idle frames"
        );
    }

    #[test]
    fn test_handle_bpm_motion_accumulates_from_zero() {
        let mut app = App::new();
        app.init_resource::<crate::core::state::TonaRackState>();
        app.add_message::<bevy::input::mouse::MouseMotion>();
        let entity = app.world_mut().spawn_empty().id();
        app.insert_resource(BpmInteractionState {
            dragging: Some(entity),
            start_val: 120.0,
            accumulated_drag: 0.0,
        });
        app.add_systems(Update, handle_bpm_motion);

        app.world_mut()
            .write_message(bevy::input::mouse::MouseMotion {
                delta: Vec2::new(0.0, -10.0),
            });
        app.update();

        let bpm = app
            .world()
            .resource::<crate::core::state::TonaRackState>()
            .get_global::<crate::core::data_model::GlobalSettings>()
            .unwrap()
            .bpm;
        assert!(
            (bpm - 125.0).abs() < 1e-4,
            "Dragging BPM up by 10px from 120.0 should set BPM to 125.0, got {bpm}"
        );
    }
}
