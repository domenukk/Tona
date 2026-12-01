use bevy::prelude::*;

use super::{InputPort, MidiReceiver, SignalValue, Wire};

#[derive(Debug)]
/// Plugin for handling module wiring logic.
pub struct WiringPlugin;

impl Plugin for WiringPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, (update_wiring, update_midi_wiring));
    }
}

fn update_wiring(wires: Query<&Wire>, mut q_signals: Query<&mut SignalValue>) {
    for wire in wires.iter() {
        // Get source value first (copying f32)
        let source_val = if let Ok(signal) = q_signals.get(wire.source_port) {
            signal.value
        } else {
            continue;
        };

        // Write to dest
        if let Ok(mut dest_signal) = q_signals.get_mut(wire.dest_port) {
            dest_signal.value = source_val;
        }
    }
}

fn update_midi_wiring(
    wires: Query<&Wire>,
    mut q_midi: Query<(Entity, &mut MidiReceiver)>,
    q_inputs: Query<&InputPort>,
) {
    // 1. Clear all Input Ports' MIDI buffers (avoid DerefMut when already empty)
    for (entity, mut receiver) in &mut q_midi {
        if q_inputs.get(entity).is_ok() && !receiver.events.is_empty() {
            receiver.events.clear();
        }
    }

    // 2. Propagate events from Source to Dest without intermediate Vec allocations
    for wire in wires.iter() {
        match q_midi.get_many_mut([wire.source_port, wire.dest_port]) {
            Ok([source_receiver, mut dest_receiver]) => {
                if !source_receiver.1.events.is_empty() {
                    dest_receiver
                        .1
                        .events
                        .extend(source_receiver.1.events.iter().cloned());
                }
            }
            Err(err) => {
                trace!(
                    "Skipping MIDI wire {:?}->{:?} without receiver pair: {err}",
                    wire.source_port, wire.dest_port
                );
            }
        }
    }
}
