use alloc::{collections::BTreeMap, string::String, vec::Vec};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// State key component.
#[derive(Component, Debug, Clone)]
pub struct StateKey(pub String);

/// The centralized, serializable state of the VUT UI.
#[derive(Resource, Debug, Clone, Serialize, Deserialize, Default)]
pub struct VutState {
    /// Windows.
    pub windows: BTreeMap<String, SerializedWindow>,
    /// Values.
    pub values: BTreeMap<String, SerializedValue>,
    /// Split panes.
    pub split_panes: BTreeMap<String, SerializedSplitPane>,
    /// Persisted [`Navigator`](crate::Navigator) / [`SplitNavigator`](crate::SplitNavigator) URI route stacks.
    #[serde(default)]
    pub routes: BTreeMap<String, String>,
}

/// Serialized window component.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SerializedWindow {
    /// Is open.
    pub is_open: bool,
    /// Minimum width.
    pub min_width: f32,
    /// Minimum height.
    pub min_height: f32,
    /// Dock target.
    pub dock_target: Option<String>,
    /// Position x.
    pub pos_x: Option<f32>,
    /// Position y.
    pub pos_y: Option<f32>,
}

/// Serialized split pane component.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SerializedSplitPane {
    /// Segment flex grows.
    pub segment_flex_grows: Vec<f32>,
}

/// Serialized value enumeration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum SerializedValue {
    /// `Float` variant.
    Float(f32),
    /// `Bool` variant.
    Bool(bool),
    /// `Usize` variant.
    Usize(usize),
    /// `String` variant.
    String(String),
}

/// Dispatched by the application to push a new value DOWN to a vut widget.
#[derive(EntityEvent, Debug, Clone)]
pub struct PushStateKey {
    /// Target.
    #[event_target]
    pub target: Entity,
    /// Key.
    pub key: String,
    /// Value.
    pub value: SerializedValue,
}

/// Dispatched by a vut widget to push a changed value UP to the `VutState`.
#[derive(Event, Debug, Clone)]
pub struct SaveStateKey {
    /// Key.
    pub key: String,
    /// Value.
    pub value: SerializedValue,
}

/// Dispatched by a window to push its mutated position/dock state UP.
#[derive(Event, Debug, Clone)]
pub struct SaveWindowState {
    /// Key.
    pub key: String,
    /// State.
    pub state: SerializedWindow,
}

/// Push split pane state component.
#[derive(EntityEvent, Debug, Clone)]
pub struct PushSplitPaneState {
    /// Target.
    #[event_target]
    pub target: Entity,
    /// Key.
    pub key: String,
    /// State.
    pub state: SerializedSplitPane,
}

/// Save split pane state component.
#[derive(Event, Debug, Clone)]
pub struct SaveSplitPaneState {
    /// Key.
    pub key: String,
    /// State.
    pub state: SerializedSplitPane,
}

/// Dispatched by a [`Navigator`](crate::Navigator) or [`SplitNavigator`](crate::SplitNavigator)
/// configured with `.persist_routes(...)` whenever its active route stack changes.
#[derive(Event, Debug, Clone, PartialEq, Eq)]
pub struct SaveRouteState {
    /// Persistence key inside [`VutState::routes`].
    pub key: String,
    /// Encoded slash-delimited URI path (`/seg0/seg1/...`).
    pub uri_path: String,
}

/// Dispatched by the application to push window state DOWN.
#[derive(EntityEvent, Debug, Clone)]
pub struct PushWindowState {
    /// Target.
    #[event_target]
    pub target: Entity,
    /// Key.
    pub key: String,
    /// State.
    pub state: SerializedWindow,
}

/// Vut persistence plugin component.
#[derive(Debug)]
pub struct VutPersistencePlugin;

impl Plugin for VutPersistencePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VutState>();
        app.add_observer(handle_save_state_key);
        app.add_observer(handle_save_window_state);
        app.add_observer(handle_save_split_pane_state);
        app.add_observer(handle_save_route_state);
        app.add_systems(
            Update,
            sync_initial_state.run_if(any_with_component::<StateKey>),
        );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn handle_save_route_state(trigger: On<'_, '_, SaveRouteState>, mut state: ResMut<'_, VutState>) {
    let event = trigger.event();
    if state
        .as_ref()
        .routes
        .get(&event.key)
        .is_some_and(|cur| cur == &event.uri_path)
    {
        return;
    }
    if let Some(existing) = state.routes.get_mut(&event.key) {
        existing.clone_from(&event.uri_path);
    } else {
        state
            .routes
            .insert(event.key.clone(), event.uri_path.clone());
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn handle_save_state_key(trigger: On<'_, '_, SaveStateKey>, mut state: ResMut<'_, VutState>) {
    let event = trigger.event();
    if state
        .as_ref()
        .values
        .get(&event.key)
        .is_some_and(|cur| cur == &event.value)
    {
        return;
    }
    if let Some(existing) = state.values.get_mut(&event.key) {
        existing.clone_from(&event.value);
    } else {
        state.values.insert(event.key.clone(), event.value.clone());
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn handle_save_window_state(trigger: On<'_, '_, SaveWindowState>, mut state: ResMut<'_, VutState>) {
    let event = trigger.event();
    if state
        .as_ref()
        .windows
        .get(&event.key)
        .is_some_and(|cur| cur == &event.state)
    {
        return;
    }
    if let Some(existing) = state.windows.get_mut(&event.key) {
        existing.clone_from(&event.state);
    } else {
        state.windows.insert(event.key.clone(), event.state.clone());
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn handle_save_split_pane_state(
    trigger: On<'_, '_, SaveSplitPaneState>,
    mut state: ResMut<'_, VutState>,
) {
    let event = trigger.event();
    if state
        .as_ref()
        .split_panes
        .get(&event.key)
        .is_some_and(|cur| cur == &event.state)
    {
        return;
    }
    if let Some(existing) = state.split_panes.get_mut(&event.key) {
        existing.clone_from(&event.state);
    } else {
        state
            .split_panes
            .insert(event.key.clone(), event.state.clone());
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn sync_initial_state(
    mut commands: Commands<'_, '_>,
    query: Query<'_, '_, (Entity, &StateKey), Added<StateKey>>,
    state: Res<'_, VutState>,
) {
    for (entity, key) in query.iter() {
        if let Some(val) = state.values.get(&key.0) {
            commands.trigger(PushStateKey {
                target: entity,
                key: key.0.clone(),
                value: val.clone(),
            });
        }
        if let Some(win) = state.windows.get(&key.0) {
            commands.trigger(PushWindowState {
                target: entity,
                key: key.0.clone(),
                state: win.clone(),
            });
        }
        if let Some(pane) = state.split_panes.get(&key.0) {
            commands.trigger(PushSplitPaneState {
                target: entity,
                key: key.0.clone(),
                state: pane.clone(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vut_state_serialization() {
        let mut state = VutState::default();
        state
            .values
            .insert("fader_1".to_owned(), SerializedValue::Float(0.5));
        state.windows.insert(
            "synth_1".to_owned(),
            SerializedWindow {
                is_open: true,
                min_width: 200.0,
                min_height: 150.0,
                dock_target: None,
                pos_x: None,
                pos_y: None,
            },
        );
        state.split_panes.insert(
            "main_split".to_owned(),
            SerializedSplitPane {
                segment_flex_grows: vec![1.0, 2.0],
            },
        );

        let json = serde_json::to_string(&state).unwrap();
        let loaded: VutState = serde_json::from_str(&json).unwrap();

        assert_eq!(loaded.windows.len(), 1);
        assert!(loaded.windows["synth_1"].is_open);
        assert!((loaded.windows["synth_1"].min_width - 200.0).abs() <= f32::EPSILON);

        match loaded.values["fader_1"] {
            SerializedValue::Float(v) => assert!((v - 0.5).abs() <= f32::EPSILON),
            _ => panic!("Expected float"),
        }

        assert_eq!(loaded.split_panes["main_split"].segment_flex_grows.len(), 2);
    }
}
