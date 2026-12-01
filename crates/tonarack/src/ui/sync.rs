use std::{
    borrow::Borrow,
    collections::HashMap,
    hash::{Hash, Hasher},
};

use audio_engine::graph::DataValue;
use bevy::{ecs::system::SystemParam, prelude::*};
use uuid::Uuid;

use crate::{
    audio::graph::NodeId,
    core::state::TonaRackState,
    ui::widgets::{controls::Knob, meter::LevelMeter, radio_group::RadioGroup, toggle::Toggle},
};

/// Maximum parent hierarchy depth traversed when resolving a widget's owning `NodeId`.
const MAX_ANCESTOR_SEARCH_DEPTH: usize = 6;
/// Minimum absolute delta required to update a synced UI control or transport BPM value.
const SYNC_VALUE_EPSILON: f32 = 0.001;
/// Threshold converting normalized control values (`0.0`/`1.0`) to boolean `Toggle` state.
const TOGGLE_ON_THRESHOLD: f32 = 0.5;

/// Trait enabling zero-allocation `(Uuid, &str)` lookups into [`AnimatedParameterValues`].
pub trait AnimParamKeyBorrow {
    fn node_uuid(&self) -> Uuid;
    fn param_name(&self) -> &str;
}

impl AnimParamKeyBorrow for (Uuid, String) {
    fn node_uuid(&self) -> Uuid {
        self.0
    }
    fn param_name(&self) -> &str {
        &self.1
    }
}

impl AnimParamKeyBorrow for (Uuid, &str) {
    fn node_uuid(&self) -> Uuid {
        self.0
    }
    fn param_name(&self) -> &str {
        self.1
    }
}

impl<'a> Borrow<dyn AnimParamKeyBorrow + 'a> for (Uuid, String) {
    fn borrow(&self) -> &(dyn AnimParamKeyBorrow + 'a) {
        self
    }
}

impl PartialEq for dyn AnimParamKeyBorrow + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.node_uuid() == other.node_uuid() && self.param_name() == other.param_name()
    }
}

impl Eq for dyn AnimParamKeyBorrow + '_ {}

impl Hash for dyn AnimParamKeyBorrow + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.node_uuid().hash(state);
        self.param_name().hash(state);
    }
}

/// Holds real-time animated parameter values for UI display.
#[derive(Resource, Default, Debug)]
pub struct AnimatedParameterValues(pub HashMap<(Uuid, String), f32>);

impl AnimatedParameterValues {
    /// Looks up an animated parameter value by `(Uuid, &str)` without allocating a `String`.
    #[must_use]
    pub fn get_value(&self, node_id: Uuid, param_name: &str) -> Option<f32> {
        if self.0.is_empty() {
            return None;
        }
        let key = (node_id, param_name);
        self.0.get(&key as &dyn AnimParamKeyBorrow).copied()
    }

    /// Updates an animated parameter in-place without allocating `String` once the key exists.
    pub fn set_value(&mut self, node_id: Uuid, param_name: &str, value: f32) {
        let key = (node_id, param_name);
        if let Some(slot) = self.0.get_mut(&key as &dyn AnimParamKeyBorrow) {
            *slot = value;
        } else {
            self.0.insert((node_id, param_name.to_string()), value);
        }
    }
}

/// Component caching the owning `NodeId` UUID for a UI control to eliminate hierarchy traversal.
#[derive(Debug, Component)]
pub struct CachedNodeId(pub Uuid);

type UnhydratedControlFilter = (
    Without<CachedNodeId>,
    Or<(With<Knob>, With<Toggle>, With<RadioGroup>, With<LevelMeter>)>,
);

/// Queries required for attaching `CachedNodeId` onto newly spawned UI widgets.
#[derive(SystemParam, Debug)]
pub struct UiSyncQueries<'w, 's> {
    /// Unhydrated parameter controls (`Knob`, `Toggle`, `RadioGroup`, `LevelMeter`).
    pub controls: Query<'w, 's, (Entity, &'static ChildOf), UnhydratedControlFilter>,
    /// Query for parent hierarchy links.
    pub parents: Query<'w, 's, &'static ChildOf>,
    /// Query for owning DSP node IDs.
    pub node_ids: Query<'w, 's, &'static NodeId>,
}

/// Hydrates newly spawned `Knob`, `Toggle`, `RadioGroup`, and `LevelMeter` widgets with `CachedNodeId`.
pub fn hydrate_cached_node_ids(mut commands: Commands, queries: UiSyncQueries) {
    if queries.controls.is_empty() {
        return;
    }
    let UiSyncQueries {
        controls,
        parents,
        node_ids,
    } = queries;

    let get_node_id = |start_entity: Entity| -> Option<Uuid> {
        let mut current = start_entity;
        for _ in 0..MAX_ANCESTOR_SEARCH_DEPTH {
            if let Ok(node_id) = node_ids.get(current) {
                return Some(node_id.0);
            }
            if let Ok(parent) = parents.get(current) {
                current = parent.0;
            } else {
                break;
            }
        }
        None
    };

    for (entity, parent) in &controls {
        if let Some(uuid) = get_node_id(parent.0) {
            commands.entity(entity).insert(CachedNodeId(uuid));
        }
    }
}

type SyncKnobQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Knob,
        &'static CachedNodeId,
        Option<&'static vut::widgets::UserManipulating>,
        Option<&'static vut::widgets::encoder::EncoderMomentum>,
    ),
>;

type SyncToggleQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Toggle,
        &'static CachedNodeId,
        Option<&'static vut::widgets::UserManipulating>,
    ),
>;

type SyncRadioQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut RadioGroup,
        &'static CachedNodeId,
        Option<&'static vut::widgets::UserManipulating>,
    ),
>;

fn resolve_param_value(
    node_uuid: Uuid,
    param_name: &str,
    node_data: &crate::core::state::NodeData,
    animated: &AnimatedParameterValues,
) -> Option<f32> {
    animated.get_value(node_uuid, param_name).or_else(|| {
        match node_data.state.get_parameter(param_name) {
            Some(DataValue::Control(v)) => Some(v),
            _ => None,
        }
    })
}

/// Syncs `Knob`, `Toggle`, `RadioGroup`, and `LevelMeter` widgets from `TonaRackState` and
/// `AnimatedParameterValues` with zero per-widget heap allocations.
pub fn sync_ui_from_state(
    mut knobs: SyncKnobQuery,
    (mut toggles, mut radios): (SyncToggleQuery, SyncRadioQuery),
    mut meters: Query<(&mut LevelMeter, &CachedNodeId)>,
    state: Res<TonaRackState>,
    animated_values: Res<AnimatedParameterValues>,
) {
    if !state.is_changed() && !animated_values.is_changed() {
        return;
    }

    for (mut knob, cached_id, user_manip, momentum) in &mut knobs {
        if user_manip.is_some() || momentum.is_some_and(|m| m.velocity.abs() > 0.0) {
            continue;
        }
        if let Some(node_data) = state.nodes.get(&cached_id.0)
            && let Some(v) =
                resolve_param_value(cached_id.0, &knob.param_name, node_data, &animated_values)
            && (knob.value - v).abs() > SYNC_VALUE_EPSILON
        {
            knob.value = v;
            knob.effective_value = v;
        }
    }

    for (mut toggle, cached_id, user_manip) in &mut toggles {
        if user_manip.is_some() || toggle.is_changed() {
            continue;
        }
        if let Some(node_data) = state.nodes.get(&cached_id.0)
            && let Some(v) =
                resolve_param_value(cached_id.0, &toggle.param_name, node_data, &animated_values)
        {
            let next_bool = v > TOGGLE_ON_THRESHOLD;
            if toggle.value != next_bool {
                toggle.value = next_bool;
            }
        }
    }

    for (mut radio, cached_id, user_manip) in &mut radios {
        if user_manip.is_some() || radio.is_changed() || radio.options.is_empty() {
            continue;
        }
        if let Some(node_data) = state.nodes.get(&cached_id.0)
            && let Some(v) =
                resolve_param_value(cached_id.0, &radio.param_name, node_data, &animated_values)
            && v.is_finite()
        {
            let next_idx = (v.round().max(0.0) as usize).min(radio.options.len() - 1);
            if radio.selected_index != next_idx {
                radio.selected_index = next_idx;
            }
        }
    }

    for (mut meter, cached_id) in &mut meters {
        if let Some(node_data) = state.nodes.get(&cached_id.0)
            && let Some(v) =
                resolve_param_value(cached_id.0, &meter.param_name, node_data, &animated_values)
            && v.is_finite()
            && (meter.current_db - v).abs() > SYNC_VALUE_EPSILON
        {
            meter.current_db = v;
        }
    }
}

/// Tracks the last `GlobalSettings::bpm` and `TimelineState::playing` values observed inside
/// [`TonaRackState`] so unrelated node mutations never revert live [`crate::audio::music::Transport`]
/// edits.
#[derive(Default, Debug, Clone, Copy)]
pub struct GlobalSyncSnapshot {
    initialized: bool,
    bpm: Option<f32>,
    playing: Option<bool>,
}

/// Bidirectionally syncs `GlobalSettings` (BPM) and `TimelineState` (`playing`) between
/// [`TonaRackState`] and [`crate::audio::music::Transport`].
pub fn sync_global_settings(
    mut state: ResMut<TonaRackState>,
    mut transport: ResMut<crate::audio::music::Transport>,
    mut last_state: Local<GlobalSyncSnapshot>,
) {
    if !state.is_changed() && !transport.is_changed() {
        return;
    }

    let state_bpm = state
        .get_global::<crate::core::data_model::GlobalSettings>()
        .map(|s| s.bpm)
        .filter(|bpm| bpm.is_finite());
    let state_playing = state
        .get_global::<audio_engine::modules::timeline::TimelineState>()
        .map(|t| t.playing);

    let state_bpm_changed = !last_state.initialized
        || match (last_state.bpm, state_bpm) {
            (Some(prev), Some(curr)) => (curr - prev).abs() > SYNC_VALUE_EPSILON,
            (None, Some(_)) => true,
            _ => false,
        };
    let state_playing_changed = !last_state.initialized
        || match (last_state.playing, state_playing) {
            (Some(prev), Some(curr)) => prev != curr,
            (None, Some(_)) => true,
            _ => false,
        };

    if state.is_changed()
        && state_bpm_changed
        && let Some(bpm) = state_bpm
        && (transport.bpm - bpm).abs() > SYNC_VALUE_EPSILON
    {
        transport.bpm = bpm;
    } else if transport.is_changed()
        && transport.bpm.is_finite()
        && state_bpm.is_none_or(|bpm| (transport.bpm - bpm).abs() > SYNC_VALUE_EPSILON)
    {
        if let Some(settings) = state.get_global_mut::<crate::core::data_model::GlobalSettings>() {
            settings.bpm = transport.bpm;
        } else {
            state.insert_global(Box::new(crate::core::data_model::GlobalSettings {
                bpm: transport.bpm,
                ..Default::default()
            }));
        }
    }

    if state.is_changed()
        && state_playing_changed
        && let Some(playing) = state_playing
        && transport.is_playing != playing
    {
        transport.is_playing = playing;
    } else if transport.is_changed()
        && state_playing.is_none_or(|playing| transport.is_playing != playing)
    {
        if let Some(timeline) =
            state.get_global_mut::<audio_engine::modules::timeline::TimelineState>()
        {
            timeline.playing = transport.is_playing;
        } else {
            state.insert_global(Box::new(audio_engine::modules::timeline::TimelineState {
                playing: transport.is_playing,
                ..Default::default()
            }));
        }
    }

    last_state.initialized = true;
    last_state.bpm = state
        .get_global::<crate::core::data_model::GlobalSettings>()
        .map(|s| s.bpm)
        .filter(|bpm| bpm.is_finite());
    last_state.playing = state
        .get_global::<audio_engine::modules::timeline::TimelineState>()
        .map(|t| t.playing);
}

/// Cleans up orphan animation parameter entries for nodes removed from `TonaRackState`.
pub fn cleanup_orphan_animated_parameters(
    state: Res<TonaRackState>,
    mut animated_values: ResMut<AnimatedParameterValues>,
) {
    if !state.is_changed() || animated_values.0.is_empty() {
        return;
    }
    if animated_values
        .0
        .keys()
        .any(|(node_id, _)| !state.nodes.contains_key(node_id))
    {
        animated_values
            .0
            .retain(|(node_id, _), _| state.nodes.contains_key(node_id));
    }
}
