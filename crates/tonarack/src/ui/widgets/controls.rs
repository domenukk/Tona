use bevy::prelude::*;

pub use super::{
    DiscreteControl,
    knob::{Knob, spawn_knob},
    toggle::spawn_toggle,
};

/// Plugin for UI Controls (Knobs, Sliders).
/// Re-exports `KnobPlugin` and `SliderPlugin` functionality.
#[derive(Debug)]
pub struct ControlsPlugin;

impl Plugin for ControlsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((super::knob::KnobPlugin, super::meter::MeterPlugin));
    }
}
