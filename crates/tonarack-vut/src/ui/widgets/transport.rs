use audio_engine::commands::AudioCommand;
use bevy::prelude::*;
use tonarack::audio::{backend::AudioBackend, music::Transport};
use vut::signals::{OnChange, Signal, SignalCommandsExt};

/// Creates an `audio_engine::graph::Transport` snapshot from the current Bevy
/// `Transport` resource. Call sites can override individual fields with struct
/// update syntax.
fn transport_snapshot(transport: &Transport) -> audio_engine::graph::Transport {
    audio_engine::graph::Transport {
        playing: transport.is_playing,
        recording: transport.is_recording,
        bpm: transport.bpm,
        position: transport.position_beats,
        loop_enabled: transport.loop_enabled,
        loop_start: transport.loop_start,
        loop_end: transport.loop_end,
        ..Default::default()
    }
}

#[derive(Resource, Debug)]
pub struct TransportSignals {
    pub play: Entity,
    pub pause: Entity,
    pub stop: Entity,
    pub record: Entity,
    pub position: Entity,
    pub bpm: Entity,
    pub metronome: Entity,
    pub loop_region: Entity,
}

#[derive(Debug)]
pub struct TransportPlugin;

impl Plugin for TransportPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PreRollState>()
            .add_systems(Startup, setup_transport_signals)
            .add_systems(Update, sync_transport_to_signals)
            .add_systems(Update, handle_metronome_flash)
            .add_systems(Update, update_pre_roll)
            .add_observer(handle_play_change)
            .add_observer(handle_pause_change)
            .add_observer(handle_stop_change)
            .add_observer(handle_record_change)
            .add_observer(handle_loop_change);
    }
}

fn setup_transport_signals(mut commands: Commands) {
    let play = commands.spawn(Signal::new(false)).id();
    let pause = commands.spawn(Signal::new(false)).id();
    let stop = commands.spawn(Signal::new(false)).id();
    let record = commands.spawn(Signal::new(false)).id();
    let position = commands.spawn(Signal::new("001.01.00".to_string())).id();
    let bpm = commands.spawn(Signal::new("120.0".to_string())).id();
    let metronome = commands.spawn(Signal::new(false)).id();
    let loop_region = commands.spawn(Signal::new(false)).id();

    commands.insert_resource(TransportSignals {
        play,
        pause,
        stop,
        record,
        position,
        bpm,
        metronome,
        loop_region,
    });
}

fn sync_transport_to_signals(
    transport: Res<Transport>,
    signals: Res<TransportSignals>,
    mut commands: Commands,
) {
    if transport.is_changed() {
        commands.set_signal(signals.play, transport.is_playing);
        commands.set_signal(signals.record, transport.is_recording);
        commands.set_signal(signals.loop_region, transport.loop_enabled);

        // Format position: Bars.Beats.Ticks (assuming 4/4)
        let position_beats = transport.position_beats;
        let bar = (position_beats / 4.0).floor() as usize + 1;
        let beat = (position_beats % 4.0).floor() as usize + 1;
        let ticks = ((position_beats % 1.0) * 100.0).floor() as usize;
        let pos_str = format!("{bar:03}.{beat:02}.{ticks:02}");

        commands.set_signal(signals.position, pos_str);
        commands.set_signal(signals.bpm, format!("{:.1}", transport.bpm));
    }
}

fn handle_play_change(
    trigger: On<OnChange<bool>>,
    signals: Res<TransportSignals>,
    backend: Res<AudioBackend>,
    transport: Res<Transport>,
) {
    if trigger.target != signals.play {
        return;
    }
    if trigger.new_value && !transport.is_playing {
        let t = audio_engine::graph::Transport {
            playing: true,
            ..transport_snapshot(&transport)
        };

        if let Err(e) = backend
            .command_sender
            .send(AudioCommand::UpdateTransport(t))
        {
            warn!(
                "Transport widget: Failed to send UpdateTransport command to audio thread: {:?}",
                e
            );
        }
    }
}

fn handle_pause_change(
    trigger: On<OnChange<bool>>,
    signals: Res<TransportSignals>,
    backend: Res<AudioBackend>,
    transport: Res<Transport>,
) {
    if trigger.target != signals.pause {
        return;
    }
    if trigger.new_value && transport.is_playing {
        let t = audio_engine::graph::Transport {
            playing: false,
            ..transport_snapshot(&transport)
        };

        if let Err(e) = backend
            .command_sender
            .send(AudioCommand::UpdateTransport(t))
        {
            error!("Failed to send UpdateTransport command: {:?}", e);
        }
    }
}

fn handle_stop_change(
    trigger: On<OnChange<bool>>,
    signals: Res<TransportSignals>,
    backend: Res<AudioBackend>,
    transport: Res<Transport>,
) {
    if trigger.target != signals.stop {
        return;
    }
    if trigger.new_value {
        let t = audio_engine::graph::Transport {
            playing: false,
            recording: false,
            position: 0.0,
            ..transport_snapshot(&transport)
        };

        if let Err(e) = backend
            .command_sender
            .send(AudioCommand::UpdateTransport(t))
        {
            error!("Failed to send UpdateTransport command: {:?}", e);
        }
    }
}

fn handle_record_change(
    trigger: On<OnChange<bool>>,
    signals: Res<TransportSignals>,
    mut pre_roll: ResMut<PreRollState>,
    backend: Res<AudioBackend>,
    transport: Res<Transport>,
) {
    if trigger.target != signals.record {
        return;
    }
    if trigger.new_value != transport.is_recording {
        if trigger.new_value {
            pre_roll.active = true;
            pre_roll.countdown = 3.0;
        } else {
            let t = audio_engine::graph::Transport {
                recording: false,
                ..transport_snapshot(&transport)
            };

            if let Err(e) = backend
                .command_sender
                .send(AudioCommand::UpdateTransport(t))
            {
                error!("Failed to send UpdateTransport command: {:?}", e);
            }
        }
    }
}

fn handle_loop_change(
    trigger: On<OnChange<bool>>,
    signals: Res<TransportSignals>,
    backend: Res<AudioBackend>,
    transport: Res<Transport>,
) {
    if trigger.target != signals.loop_region {
        return;
    }
    if trigger.new_value != transport.loop_enabled {
        let t = audio_engine::graph::Transport {
            loop_enabled: trigger.new_value,
            ..transport_snapshot(&transport)
        };

        if let Err(e) = backend
            .command_sender
            .send(AudioCommand::UpdateTransport(t))
        {
            error!("Failed to send UpdateTransport command: {:?}", e);
        }
    }
}

fn handle_metronome_flash(
    transport: Res<Transport>,
    mut metronome_query: Query<
        &mut BackgroundColor,
        With<vut_audio::widgets::transport_bar::MetronomeLight>,
    >,
    time: Res<Time>,
    mut metronome_flash: Local<f32>,
    mut last_step: Local<usize>,
) {
    if transport.is_playing {
        let current_step = transport.current_step;
        if current_step != *last_step {
            if current_step.is_multiple_of(4) {
                *metronome_flash = 1.0;
            } else {
                *metronome_flash = 0.5;
            }
            *last_step = current_step;
        }
    } else {
        *metronome_flash = 0.0;
    }

    *metronome_flash = (*metronome_flash - time.delta_secs() * 5.0).max(0.0);

    let is_downbeat = transport.current_step.is_multiple_of(4);
    let base_color = if is_downbeat {
        Color::srgba(0.2, 1.0, 0.2, 1.0) // Green
    } else {
        Color::srgba(1.0, 1.0, 1.0, 1.0) // White/Grey
    };

    let flash_intensity = *metronome_flash;
    let srgba = base_color.to_srgba();
    let color = Color::srgba(
        srgba.red * flash_intensity + 0.1,
        srgba.green * flash_intensity + 0.1,
        srgba.blue * flash_intensity + 0.1,
        1.0,
    );

    for mut bg in &mut metronome_query {
        *bg = BackgroundColor(color);
    }
}

#[derive(Resource, Debug, Default)]
pub struct PreRollState {
    pub countdown: f32,
    pub active: bool,
}

fn update_pre_roll(
    mut pre_roll: ResMut<PreRollState>,
    time: Res<Time>,
    backend: Res<AudioBackend>,
    transport: Res<Transport>,
    signals: Res<TransportSignals>,
    mut commands: Commands,
) {
    if pre_roll.active {
        pre_roll.countdown -= time.delta_secs();
        if pre_roll.countdown <= 0.0 {
            pre_roll.active = false;
            let t = audio_engine::graph::Transport {
                recording: true,
                ..transport_snapshot(&transport)
            };

            if let Err(e) = backend
                .command_sender
                .send(AudioCommand::UpdateTransport(t))
            {
                error!("Failed to send UpdateTransport command: {:?}", e);
            }
        } else {
            commands.set_signal(
                signals.position,
                format!("REC IN {:.1}", pre_roll.countdown),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transport_observers_ignore_unrelated_signals() {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.init_resource::<AudioBackend>();
        app.init_resource::<Transport>();
        app.add_plugins(TransportPlugin);

        let unrelated_signal = app.world_mut().spawn(Signal::new(false)).id();
        app.update();

        let cmd_rx = app
            .world()
            .resource::<AudioBackend>()
            .command_sender
            .clone();
        while cmd_rx.pop().is_some() {}

        // Trigger OnChange<bool> on an unrelated signal entity
        app.world_mut().trigger(OnChange {
            target: unrelated_signal,
            new_value: true,
        });
        app.update();

        assert!(
            cmd_rx.pop().is_none(),
            "Unrelated Signal<bool> must not trigger TransportPlugin observers"
        );
        assert!(
            !app.world().resource::<PreRollState>().active,
            "Unrelated Signal<bool> must not activate PreRollState"
        );

        // Now trigger OnChange<bool> on signals.play
        let play_entity = app.world().resource::<TransportSignals>().play;
        app.world_mut().trigger(OnChange {
            target: play_entity,
            new_value: true,
        });
        app.update();

        let cmd = cmd_rx
            .pop()
            .expect("signals.play must trigger handle_play_change");
        assert!(matches!(
            cmd,
            AudioCommand::UpdateTransport(ref t) if t.playing
        ));
        assert!(
            cmd_rx.pop().is_none(),
            "signals.play must only trigger handle_play_change, not stop/loop/record"
        );
    }
}
