use audio_engine::status::StatusUpdate;
use bevy::prelude::*;
use tonarack::audio::{
    backend::{AudioBackend, AudioCommand},
    graph::NodeId,
};
use uuid::Uuid;
use vut::{
    environment::VutEnvironment,
    signals::{OnChange, Signal, SignalCommandsExt},
    widget::Widget,
};
use vut_audio::widgets::{
    advanced_meter::MeterData, channel_strip::ChannelStrip, correlation_meter::CorrelationData,
    spectrum_analyzer::SpectrumData,
};

/// Sentinel index used for the master track in the mixer.
const MASTER_TRACK_INDEX: usize = 9999;
/// Floor in dB/LUFS mapped to `0.0` on normalized `[0.0, 1.0]` meter bars.
const METER_DB_FLOOR: f32 = 60.0;

/// Sanitizes and normalizes a dB/LUFS reading onto `[0.0, 1.0]`, returning `0.0` for non-finite values.
#[must_use]
const fn normalize_meter_db(db: f32) -> f32 {
    if db.is_finite() {
        ((db + METER_DB_FLOOR) / METER_DB_FLOOR).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Component to associate a meter signal with a specific `NodeId`.
#[derive(Component, Debug)]
pub struct MeterSignalForNode(pub NodeId);

/// Component to associate a spectrum signal with a specific `NodeId`.
#[derive(Component, Debug)]
pub struct SpectrumSignalForNode(pub NodeId);

/// Component to associate a correlation signal with a specific `NodeId`.
#[derive(Component, Debug)]
pub struct CorrelationSignalForNode(pub NodeId);

/// Component to mark a spectrum signal that needs `NodeId` assignment.
#[derive(Component, Debug)]
pub struct NeedsSpectrumNodeIdAssignment;

/// Component to mark a correlation signal that needs `NodeId` assignment.
#[derive(Component, Debug)]
pub struct NeedsCorrelationNodeIdAssignment;

/// Component to associate a mute signal with a specific track index.
#[derive(Component, Debug)]
pub struct TrackMuteSignal(pub usize);

/// Component to associate a solo signal with a specific track index.
#[derive(Component, Debug)]
pub struct TrackSoloSignal(pub usize);

/// Component to associate a volume signal with a specific track index.
#[derive(Component, Debug)]
pub struct TrackVolumeSignal(pub usize);

/// Component to associate a pan signal with a specific track index.
#[derive(Component, Debug)]
pub struct TrackPanSignal(pub usize);

/// Component to associate an arm signal with a specific track index.
#[derive(Component, Debug)]
pub struct TrackArmSignal(pub usize);

/// Component to associate a freeze signal with a specific track index.
#[derive(Component, Debug)]
pub struct TrackFreezeSignal(pub usize);

/// Plugin to manage the mixer UI and its interactions with the audio backend.
#[derive(Debug)]
pub struct MixerPlugin;

impl Plugin for MixerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_test_mixer).add_systems(
            Update,
            (
                update_meter_signals,
                update_analysis_signals,
                assign_node_id_to_signals,
                sync_track_signals_from_state,
            ),
        );
    }
}

fn spawn_test_mixer(mut commands: Commands, state: Res<tonarack::core::state::TonaRackState>) {
    let env = VutEnvironment::default();

    let sequencer_state = state.get_global::<tonarack::core::data_model::SequencerState>();
    let track_count = sequencer_state.map_or(16, |s| s.sequencer_data.tracks.len());

    let mut strips = Vec::new();

    for i in 0..track_count {
        let track_node_id = NodeId(Uuid::from_u128(i as u128));

        let initial_mute = sequencer_state
            .is_some_and(|s| s.sequencer_data.tracks.get(i).is_some_and(|t| t.muted));
        let initial_solo = sequencer_state
            .is_some_and(|s| s.sequencer_data.tracks.get(i).is_some_and(|t| t.soloed));
        let initial_volume = sequencer_state
            .and_then(|s| s.sequencer_data.tracks.get(i).map(|t| t.volume))
            .unwrap_or(0.8);
        let initial_pan = sequencer_state
            .and_then(|s| s.sequencer_data.tracks.get(i).map(|t| t.pan))
            .unwrap_or(0.0);
        let initial_arm = sequencer_state
            .is_some_and(|s| s.sequencer_data.tracks.get(i).is_some_and(|t| t.armed));

        let config = TrackStripConfig {
            index: i,
            node_id: track_node_id,
            initial_mute,
            initial_solo,
            initial_volume,
            initial_pan,
            initial_arm,
            initial_freeze: false,
        };
        let strip = spawn_track_strip(&mut commands, &config);
        strips.push(strip);
    }

    let master_node_id = NodeId(Uuid::from_u128(MASTER_TRACK_INDEX as u128));
    let master_config = TrackStripConfig {
        index: MASTER_TRACK_INDEX,
        node_id: master_node_id,
        initial_mute: false,
        initial_solo: false,
        initial_volume: 0.8,
        initial_pan: 0.0,
        initial_arm: false,
        initial_freeze: false,
    };
    let mut master_strip = spawn_track_strip(&mut commands, &master_config);
    master_strip.label = "Master".to_string();

    let mixer_panel = vut_audio::widgets::mixer_panel::MixerPanel::new()
        .strips(strips)
        .master_strip(master_strip);

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(50.0),
                top: Val::Px(50.0),
                width: Val::Percent(80.0),
                height: Val::Percent(50.0),
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            Name::new("MixerContainer"),
        ))
        .with_children(|p| {
            mixer_panel.spawn(p, &env);
        });
}

struct TrackStripConfig {
    index: usize,
    node_id: NodeId,
    initial_mute: bool,
    initial_solo: bool,
    initial_volume: f32,
    initial_pan: f32,
    initial_arm: bool,
    initial_freeze: bool,
}

struct TrackSignals {
    index: usize,
    node_id: NodeId,
    vol: Entity,
    pan: Entity,
    mute: Entity,
    solo: Entity,
    arm: Entity,
    freeze: Entity,
    sends: Vec<Entity>,
}

fn spawn_track_strip(commands: &mut Commands, config: &TrackStripConfig) -> ChannelStrip {
    let i = config.index;
    let track_node_id = config.node_id;
    let initial_volume = config.initial_volume;
    let initial_pan = config.initial_pan;
    let initial_mute = config.initial_mute;
    let initial_solo = config.initial_solo;
    let initial_arm = config.initial_arm;

    let vol_signal = commands
        .spawn((
            Signal::new(initial_volume),
            TrackVolumeSignal(i),
            Name::new(format!("Signal_Track_{i}_Vol")),
        ))
        .id();
    let pan_signal = commands
        .spawn((
            Signal::new(initial_pan),
            TrackPanSignal(i),
            Name::new(format!("Signal_Track_{i}_Pan")),
        ))
        .id();
    let mute_signal = commands
        .spawn((
            Signal::new(initial_mute),
            TrackMuteSignal(i),
            Name::new(format!("Signal_Track_{i}_Mute")),
        ))
        .id();
    let solo_signal = commands
        .spawn((
            Signal::new(initial_solo),
            TrackSoloSignal(i),
            Name::new(format!("Signal_Track_{i}_Solo")),
        ))
        .id();
    let arm_signal = commands
        .spawn((
            Signal::new(initial_arm),
            TrackArmSignal(i),
            Name::new(format!("Signal_Track_{i}_Arm")),
        ))
        .id();
    let freeze_signal = commands
        .spawn((
            Signal::new(config.initial_freeze),
            TrackFreezeSignal(i),
            Name::new(format!("Signal_Track_{i}_Freeze")),
        ))
        .id();
    let meter_signal = commands
        .spawn((
            Signal::new(MeterData::default()),
            MeterSignalForNode(track_node_id),
            Name::new(format!("Signal_Track_{i}_Meter")),
        ))
        .id();
    let first_aux_send = commands
        .spawn((
            Signal::new(0.0f32),
            Name::new(format!("Signal_Track_{i}_SendA")),
        ))
        .id();
    let second_aux_send = commands
        .spawn((
            Signal::new(0.0f32),
            Name::new(format!("Signal_Track_{i}_SendB")),
        ))
        .id();

    let mut strip = ChannelStrip::new(format!("Track {i}"))
        .state_key_prefix(format!("Track{i}"))
        .fader_bind(vol_signal)
        .pan_bind(pan_signal)
        .mute_bind(mute_signal)
        .solo_bind(solo_signal)
        .arm_bind(arm_signal)
        .freeze_bind(freeze_signal)
        .meter_bind(meter_signal)
        .send_binds(vec![first_aux_send, second_aux_send]);

    if i == MASTER_TRACK_INDEX {
        let correlation_signal = commands
            .spawn((
                Signal::new(CorrelationData::default()),
                CorrelationSignalForNode(track_node_id),
                Name::new("Signal_Master_Correlation"),
            ))
            .id();
        strip = strip.correlation_bind(correlation_signal);
    }

    observe_signals(
        commands,
        &TrackSignals {
            index: i,
            node_id: track_node_id,
            vol: vol_signal,
            pan: pan_signal,
            mute: mute_signal,
            solo: solo_signal,
            arm: arm_signal,
            freeze: freeze_signal,
            sends: vec![first_aux_send, second_aux_send],
        },
    );

    strip
}

fn observe_signals(commands: &mut Commands, signals: &TrackSignals) {
    observe_core_signals(commands, signals);
    observe_aux_signals(commands, signals);
}

fn observe_core_signals(commands: &mut Commands, signals: &TrackSignals) {
    let i = signals.index;
    let track_node_id = signals.node_id;
    let vol_signal = signals.vol;
    let pan_signal = signals.pan;

    commands.entity(vol_signal).observe(
        move |trigger: bevy::prelude::On<OnChange<f32>>, backend: Res<AudioBackend>| {
            let val = trigger.new_value;
            debug!("Track {i} Volume changed to: {val}");
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                track_node_id.into(),
                "gain".into(),
                val,
            )) {
                error!("Failed to send gain update: {e:?}");
            }
        },
    );

    // Observe Pan Signal changes
    commands.entity(pan_signal).observe(
        move |trigger: bevy::prelude::On<OnChange<f32>>, backend: Res<AudioBackend>| {
            let val = trigger.new_value;
            debug!("Track {} Pan changed to: {}", i, val);

            // Send to audio thread
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                track_node_id.into(),
                "pan".into(),
                val,
            )) {
                error!("Failed to send pan update: {:?}", e);
            }
        },
    );
}

fn observe_aux_signals(commands: &mut Commands, signals: &TrackSignals) {
    let i = signals.index;
    let track_node_id = signals.node_id;
    let mute_signal = signals.mute;
    let solo_signal = signals.solo;
    let arm_signal = signals.arm;
    let freeze_signal = signals.freeze;

    commands.entity(freeze_signal).observe(
        move |trigger: bevy::prelude::On<OnChange<bool>>,
              mut app_events: bevy::ecs::message::MessageWriter<
            tonarack::core::events::AppEvent,
        >| {
            let val = trigger.new_value;
            debug!("Track {i} Freeze changed to: {val}");
            app_events.write(tonarack::core::events::AppEvent::TrackFreezeToggle {
                track_id: i,
                freeze: val,
            });
        },
    );

    commands.entity(mute_signal).observe(
        move |trigger: bevy::prelude::On<OnChange<bool>>, backend: Res<AudioBackend>| {
            let val = if trigger.new_value { 1.0 } else { 0.0 };
            debug!("Track {i} Mute changed to: {val}");
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                track_node_id.into(),
                "mute".into(),
                val,
            )) {
                error!("Failed to send mute update: {e:?}");
            }
        },
    );

    commands.entity(solo_signal).observe(
        move |trigger: bevy::prelude::On<OnChange<bool>>, backend: Res<AudioBackend>| {
            let val = if trigger.new_value { 1.0 } else { 0.0 };
            debug!("Track {i} Solo changed to: {val}");
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                track_node_id.into(),
                "solo".into(),
                val,
            )) {
                error!("Failed to send solo update: {e:?}");
            }
        },
    );

    commands.entity(arm_signal).observe(
        move |trigger: bevy::prelude::On<OnChange<bool>>,
              mut state: ResMut<tonarack::core::state::TonaRackState>| {
            let val = trigger.new_value;
            debug!("Track {i} Arm changed to: {val}");
            if let Some(sequencer_state) =
                state.get_global_mut::<tonarack::core::data_model::SequencerState>()
            {
                if let Some(track) = sequencer_state.sequencer_data.tracks.get_mut(i) {
                    track.armed = val;
                }
                if val {
                    sequencer_state.active_track_index = i;
                }
            }
        },
    );

    let first_aux_send = signals.sends[0];
    commands.entity(first_aux_send).observe(
        move |trigger: bevy::prelude::On<OnChange<f32>>, backend: Res<AudioBackend>| {
            let val = trigger.new_value;
            debug!("Track {i} Send A changed to: {val}");
            let param_name = format!("aux1_send{i}");
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                track_node_id.into(),
                param_name.into(),
                val,
            )) {
                error!("Failed to send aux1_send update: {e:?}");
            }
        },
    );

    let second_aux_send = signals.sends[1];
    commands.entity(second_aux_send).observe(
        move |trigger: bevy::prelude::On<OnChange<f32>>, backend: Res<AudioBackend>| {
            let val = trigger.new_value;
            debug!("Track {i} Send B changed to: {val}");
            let param_name = format!("aux2_send{i}");
            if let Err(e) = backend.command_sender.try_send(AudioCommand::UpdateParam(
                track_node_id.into(),
                param_name.into(),
                val,
            )) {
                error!("Failed to send aux2_send update: {e:?}");
            }
        },
    );
}

/// System to update meter signals from audio engine status updates.
pub fn update_meter_signals(
    mut status_reader: bevy::ecs::message::MessageReader<
        tonarack::audio::backend::StatusUpdateEvent,
    >,
    q_signals: Query<(Entity, &MeterSignalForNode, &Signal<MeterData>)>,
    mut commands: Commands,
) {
    use std::collections::HashMap;

    struct LufsUpdate {
        momentary: f32,
        short_term: f32,
        integrated: f32,
    }

    struct NodeUpdate {
        lufs: Option<LufsUpdate>,
        peak: Option<f32>,
    }

    let mut updates: HashMap<audio_engine::graph::NodeId, NodeUpdate> = HashMap::new();

    for event in status_reader.read() {
        match &event.0 {
            StatusUpdate::Lufs {
                node_id,
                integrated,
                momentary,
                short_term,
            } => {
                let entry = updates.entry(*node_id).or_insert(NodeUpdate {
                    lufs: None,
                    peak: None,
                });
                entry.lufs = Some(LufsUpdate {
                    momentary: *momentary,
                    short_term: *short_term,
                    integrated: *integrated,
                });
            }
            StatusUpdate::TruePeak(node_id, peak) => {
                let entry = updates.entry(*node_id).or_insert(NodeUpdate {
                    lufs: None,
                    peak: None,
                });
                entry.peak = Some(*peak);
            }
            _ => {}
        }
    }

    for (entity, node_ref, signal) in &q_signals {
        let engine_node_id = audio_engine::graph::NodeId(node_ref.0.0);
        if let Some(update) = updates.get(&engine_node_id) {
            let mut new_meter_data = signal.value.clone();
            let has_lufs = update.lufs.is_some();
            let has_peak = update.peak.is_some();

            if let Some(lufs) = &update.lufs {
                let m = lufs.momentary;
                let s = lufs.short_term;
                let i = lufs.integrated;
                new_meter_data.lufs_momentary = m;
                new_meter_data.lufs_short_term = s;
                new_meter_data.lufs_integrated = i;
                let clamped = normalize_meter_db(m);
                new_meter_data.l_rms = clamped;
                new_meter_data.r_rms = clamped;
            }

            if let Some(v) = update.peak {
                let clamped = normalize_meter_db(v);
                new_meter_data.l_peak = clamped;
                new_meter_data.r_peak = clamped;
                new_meter_data.l_true_peak = v;
                new_meter_data.r_true_peak = v;
            }

            if has_lufs || has_peak {
                commands.set_signal(entity, new_meter_data);
            }
        }
    }
}

/// System to update spectrum and correlation signals from audio engine status updates.
pub fn update_analysis_signals(
    mut status_reader: bevy::ecs::message::MessageReader<
        tonarack::audio::backend::StatusUpdateEvent,
    >,
    q_spectrum: Query<(Entity, &SpectrumSignalForNode, &Signal<SpectrumData>)>,
    q_correlation: Query<(Entity, &CorrelationSignalForNode, &Signal<CorrelationData>)>,
    mut commands: Commands,
) {
    use std::collections::HashMap;
    let mut spectrum_updates: HashMap<audio_engine::graph::NodeId, SpectrumData> = HashMap::new();
    let mut correlation_updates: HashMap<audio_engine::graph::NodeId, f32> = HashMap::new();

    for event in status_reader.read() {
        match &event.0 {
            StatusUpdate::SpectrumData(node_id, bands) => {
                spectrum_updates.insert(*node_id, SpectrumData { bands: *bands });
            }
            StatusUpdate::Correlation(node_id, value) => {
                correlation_updates.insert(*node_id, *value);
            }
            _ => {}
        }
    }

    for (entity, node_ref, signal) in &q_spectrum {
        let engine_node_id = audio_engine::graph::NodeId(node_ref.0.0);
        if let Some(data) = spectrum_updates.get(&engine_node_id)
            && signal.value != *data
        {
            commands.set_signal(entity, data.clone());
        }
    }

    for (entity, node_ref, signal) in &q_correlation {
        let engine_node_id = audio_engine::graph::NodeId(node_ref.0.0);
        if let Some(val) = correlation_updates.get(&engine_node_id)
            && (signal.value.value - *val).abs() > f32::EPSILON
        {
            commands.set_signal(entity, CorrelationData { value: *val });
        }
    }
}

/// System to assign `NodeId` to signals that need it by traversing up the hierarchy.
pub fn assign_node_id_to_signals(
    mut commands: Commands,
    q_spectrum: Query<(Entity, &ChildOf), With<NeedsSpectrumNodeIdAssignment>>,
    q_correlation: Query<(Entity, &ChildOf), With<NeedsCorrelationNodeIdAssignment>>,
    q_parents: Query<&ChildOf>,
    q_node_id: Query<&NodeId>,
) {
    let mut process_queue = Vec::new();

    for (entity, parent) in &q_spectrum {
        process_queue.push((entity, parent.0, true));
    }
    for (entity, parent) in &q_correlation {
        process_queue.push((entity, parent.0, false));
    }

    for (entity, parent, is_spectrum) in process_queue {
        let mut current_parent = parent;
        let mut node_id = None;

        // Traverse up hierarchy to find NodeId
        loop {
            if let Ok(id) = q_node_id.get(current_parent) {
                node_id = Some(*id);
                break;
            }
            if let Ok(p) = q_parents.get(current_parent) {
                current_parent = p.0;
            } else {
                break;
            }
        }

        if let Some(id) = node_id {
            if is_spectrum {
                commands
                    .entity(entity)
                    .remove::<NeedsSpectrumNodeIdAssignment>();
                commands.entity(entity).insert(SpectrumSignalForNode(id));
            } else {
                commands
                    .entity(entity)
                    .remove::<NeedsCorrelationNodeIdAssignment>();
                commands.entity(entity).insert(CorrelationSignalForNode(id));
            }
        }
    }
}

/// System to sync track signals from `SequencerState`.
pub fn sync_track_signals_from_state(
    state: Res<tonarack::core::state::TonaRackState>,
    q_mute: Query<(Entity, &TrackMuteSignal, &Signal<bool>)>,
    q_solo: Query<(Entity, &TrackSoloSignal, &Signal<bool>)>,
    q_volume: Query<(Entity, &TrackVolumeSignal, &Signal<f32>)>,
    q_pan: Query<(Entity, &TrackPanSignal, &Signal<f32>)>,
    q_arm: Query<(Entity, &TrackArmSignal, &Signal<bool>)>,
    mut commands: Commands,
) {
    if !state.is_changed() {
        return;
    }
    if let Some(sequencer_state) = state.get_global::<tonarack::core::data_model::SequencerState>()
    {
        for (entity, signal_ref, signal) in &q_mute {
            if let Some(track) = sequencer_state.sequencer_data.tracks.get(signal_ref.0)
                && signal.value != track.muted
            {
                commands.set_signal(entity, track.muted);
            }
        }
        for (entity, signal_ref, signal) in &q_solo {
            if let Some(track) = sequencer_state.sequencer_data.tracks.get(signal_ref.0)
                && signal.value != track.soloed
            {
                commands.set_signal(entity, track.soloed);
            }
        }
        for (entity, signal_ref, signal) in &q_volume {
            if let Some(track) = sequencer_state.sequencer_data.tracks.get(signal_ref.0)
                && (signal.value - track.volume).abs() > f32::EPSILON
            {
                commands.set_signal(entity, track.volume);
            }
        }
        for (entity, signal_ref, signal) in &q_pan {
            if let Some(track) = sequencer_state.sequencer_data.tracks.get(signal_ref.0)
                && (signal.value - track.pan).abs() > f32::EPSILON
            {
                commands.set_signal(entity, track.pan);
            }
        }
        for (entity, signal_ref, signal) in &q_arm {
            if let Some(track) = sequencer_state.sequencer_data.tracks.get(signal_ref.0)
                && signal.value != track.armed
            {
                commands.set_signal(entity, track.armed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use audio_engine::status::StatusUpdate;
    use tonarack::audio::{backend::StatusUpdateEvent, graph::NodeId};
    use uuid::Uuid;
    use vut_audio::widgets::{advanced_meter::MeterData, channel_strip::ChannelStrip};

    use super::*;

    #[test]
    fn test_mixer_meter_rendering_extreme_values() {
        let mut app = App::new();
        app.add_message::<StatusUpdateEvent>();

        let node_id = NodeId(Uuid::new_v4());
        let entity = app
            .world_mut()
            .spawn((
                MeterSignalForNode(node_id),
                Signal::new(MeterData::default()),
            ))
            .id();

        let mut writer_system = IntoSystem::into_system(
            move |mut writer: bevy::ecs::message::MessageWriter<StatusUpdateEvent>| {
                writer.write(StatusUpdateEvent(StatusUpdate::Lufs {
                    node_id: audio_engine::graph::NodeId(node_id.0),
                    integrated: f32::NAN,
                    momentary: f32::INFINITY,
                    short_term: f32::NEG_INFINITY,
                }));
                writer.write(StatusUpdateEvent(StatusUpdate::TruePeak(
                    audio_engine::graph::NodeId(node_id.0),
                    f32::NAN,
                )));
            },
        );
        writer_system.initialize(app.world_mut());
        writer_system.run((), app.world_mut()).unwrap();
        writer_system.apply_deferred(app.world_mut());

        let mut update_system = IntoSystem::into_system(update_meter_signals);
        update_system.initialize(app.world_mut());
        update_system.run((), app.world_mut()).unwrap();
        update_system.apply_deferred(app.world_mut());

        let signal = app.world().get::<Signal<MeterData>>(entity).unwrap();

        assert!(signal.value.lufs_momentary.is_infinite());
        assert!(
            signal.value.lufs_short_term.is_infinite()
                && signal.value.lufs_short_term.is_sign_negative()
        );
        assert!(signal.value.lufs_integrated.is_nan());
        assert!(signal.value.l_true_peak.is_nan());
        assert!(signal.value.r_true_peak.is_nan());
    }

    #[test]
    fn test_channel_strip_resizing_limits() {
        // Validate that channel strips have strict minimum widths to prevent
        // layout collapse during window resize
        let strip = ChannelStrip::new("TestStrip");

        // Verify resizing limits on the modifier are set correctly
        assert!(
            matches!(strip.modifier.width_val(), Val::Px(w) if w > 0.0),
            "Channel strip must have a fixed positive pixel width"
        );
        assert!(
            matches!(strip.modifier.height_val(), Val::Px(h) if h > 0.0),
            "Channel strip must have a fixed positive pixel height"
        );
    }

    #[test]
    fn test_meter_non_finite_values_sanitized_for_peak_and_rms() {
        let mut app = App::new();
        app.add_message::<StatusUpdateEvent>();
        app.add_systems(Update, update_meter_signals);

        let node_id = NodeId(Uuid::new_v4());
        let entity = app
            .world_mut()
            .spawn((
                MeterSignalForNode(node_id),
                Signal::new(MeterData::default()),
            ))
            .id();

        for (bad_lufs, bad_peak) in [
            (f32::NAN, f32::NAN),
            (f32::INFINITY, f32::INFINITY),
            (f32::NEG_INFINITY, f32::NEG_INFINITY),
        ] {
            app.world_mut()
                .write_message(StatusUpdateEvent(StatusUpdate::Lufs {
                    node_id: audio_engine::graph::NodeId(node_id.0),
                    integrated: bad_lufs,
                    momentary: bad_lufs,
                    short_term: bad_lufs,
                }));
            app.world_mut()
                .write_message(StatusUpdateEvent(StatusUpdate::TruePeak(
                    audio_engine::graph::NodeId(node_id.0),
                    bad_peak,
                )));
            app.update();

            let meter = &app.world().get::<Signal<MeterData>>(entity).unwrap().value;
            assert!(meter.l_peak.is_finite() && meter.l_peak == 0.0);
            assert!(meter.r_peak.is_finite() && meter.r_peak == 0.0);
            assert!(meter.l_rms.is_finite() && meter.l_rms == 0.0);
            assert!(meter.r_rms.is_finite() && meter.r_rms == 0.0);
        }

        // Valid finite dB reading (-30.0 dB -> 0.5 normalized).
        app.world_mut()
            .write_message(StatusUpdateEvent(StatusUpdate::TruePeak(
                audio_engine::graph::NodeId(node_id.0),
                -30.0,
            )));
        app.update();
        let meter = &app.world().get::<Signal<MeterData>>(entity).unwrap().value;
        assert!((meter.l_peak - 0.5).abs() < 1e-6);
        assert!((meter.r_peak - 0.5).abs() < 1e-6);
    }
}
