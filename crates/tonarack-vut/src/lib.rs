//! Bridge between Tona and the VUT UI toolkit.
//!
//! Provides Tona-aware UI widgets and systems that connect
//! VUT's generic components with the audio engine state.

use bevy::prelude::*;

pub mod ui;

#[derive(Debug)]
pub struct TonaRackVutPlugin;

impl Plugin for TonaRackVutPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            vut::VutPlugin,
            vut_audio::VutAudioPlugin,
            ui::plugin::UiPlugin,
        ));
    }
}
