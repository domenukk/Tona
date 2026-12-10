//! BPM arrow, drag, motion, and keyboard numeric entry handlers for `Universal Sequencer`.

use bevy::prelude::{
    ButtonInput, Changed, Entity, KeyCode, MessageReader, MouseButton, Query, Res, ResMut, With,
    format,
};
use vut::{DirectNumericEntry, Interaction, parse_direct_numeric_value};

use crate::modules::universal_sequencer::{
    BpmInteractionState, SequencerBpmArrow, SequencerBpmDisplay,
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

/// Starts a BPM drag or activates [`DirectNumericEntry`] on a short click of [`SequencerBpmDisplay`].
pub fn handle_bpm_drag(
    mut query: BpmDisplayQuery,
    mut entry_query: Query<&mut DirectNumericEntry, With<SequencerBpmDisplay>>,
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
            && let Ok(mut entry) = entry_query.get_mut(entity)
        {
            entry.active = true;
            entry.original_value = s.bpm;
            entry.buffer = format!("{:.1}", s.bpm);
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

/// Processes digit/enter/escape keyboard input for an active [`DirectNumericEntry`] on [`SequencerBpmDisplay`].
pub fn handle_bpm_input(
    mut query: Query<&mut DirectNumericEntry, With<SequencerBpmDisplay>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut tonarack_state: ResMut<crate::core::state::TonaRackState>,
) {
    for mut entry in &mut query {
        if !entry.active {
            continue;
        }
        let mut commit = false;
        let mut cancel = false;

        if keyboard.just_pressed(KeyCode::Enter) || keyboard.just_pressed(KeyCode::NumpadEnter) {
            commit = true;
        } else if keyboard.just_pressed(KeyCode::Escape) {
            cancel = true;
        } else if keyboard.just_pressed(KeyCode::Backspace) {
            entry.buffer.pop();
        } else {
            for key in keyboard.get_just_pressed() {
                match key {
                    KeyCode::Digit0 | KeyCode::Numpad0 => entry.buffer.push('0'),
                    KeyCode::Digit1 | KeyCode::Numpad1 => entry.buffer.push('1'),
                    KeyCode::Digit2 | KeyCode::Numpad2 => entry.buffer.push('2'),
                    KeyCode::Digit3 | KeyCode::Numpad3 => entry.buffer.push('3'),
                    KeyCode::Digit4 | KeyCode::Numpad4 => entry.buffer.push('4'),
                    KeyCode::Digit5 | KeyCode::Numpad5 => entry.buffer.push('5'),
                    KeyCode::Digit6 | KeyCode::Numpad6 => entry.buffer.push('6'),
                    KeyCode::Digit7 | KeyCode::Numpad7 => entry.buffer.push('7'),
                    KeyCode::Digit8 | KeyCode::Numpad8 => entry.buffer.push('8'),
                    KeyCode::Digit9 | KeyCode::Numpad9 => entry.buffer.push('9'),
                    KeyCode::Period | KeyCode::NumpadDecimal if !entry.buffer.contains('.') => {
                        entry.buffer.push('.');
                    }
                    _ => {}
                }
            }
        }

        if commit {
            if let Some(val) = parse_direct_numeric_value(&entry.buffer, MIN_BPM, MAX_BPM) {
                if let Some(global_settings) =
                    tonarack_state.get_global_mut::<crate::core::data_model::GlobalSettings>()
                {
                    global_settings.bpm = val;
                }
            } else {
                bevy::log::debug!("Ignoring invalid BPM input '{}'", entry.buffer);
            }
            entry.active = false;
            entry.buffer.clear();
        } else if cancel {
            let restored = entry.original_value;
            if let Some(global_settings) =
                tonarack_state.get_global_mut::<crate::core::data_model::GlobalSettings>()
            {
                global_settings.bpm = restored;
            }
            entry.active = false;
            entry.buffer.clear();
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

    #[test]
    fn test_handle_bpm_input_commits_and_cancels_direct_numeric_entry() {
        let mut app = App::new();
        app.init_resource::<crate::core::state::TonaRackState>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_systems(Update, handle_bpm_input);

        let display = app
            .world_mut()
            .spawn((
                SequencerBpmDisplay,
                DirectNumericEntry {
                    active: true,
                    buffer: "138.5".to_string(),
                    original_value: 120.0,
                },
            ))
            .id();

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();

        let bpm_after_commit = app
            .world()
            .resource::<crate::core::state::TonaRackState>()
            .get_global::<crate::core::data_model::GlobalSettings>()
            .unwrap()
            .bpm;
        assert!((bpm_after_commit - 138.5).abs() < 1e-4);
        assert!(
            !app.world()
                .get::<DirectNumericEntry>(display)
                .unwrap()
                .active
        );

        // Escape restores original_value and clears active state.
        {
            let mut entry = app
                .world_mut()
                .get_mut::<DirectNumericEntry>(display)
                .unwrap();
            entry.active = true;
            entry.original_value = 138.5;
            entry.buffer = "999".to_string();
        }
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.clear();
            keys.press(KeyCode::Escape);
        }
        app.update();

        let bpm_after_cancel = app
            .world()
            .resource::<crate::core::state::TonaRackState>()
            .get_global::<crate::core::data_model::GlobalSettings>()
            .unwrap()
            .bpm;
        assert!((bpm_after_cancel - 138.5).abs() < 1e-4);
        assert!(
            !app.world()
                .get::<DirectNumericEntry>(display)
                .unwrap()
                .active
        );
    }
}
