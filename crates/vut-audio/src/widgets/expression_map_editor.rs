//! Expression map editor widget for managing articulations and key switch mappings.
//!
//! Provides CRUD operations for articulations, key switch mapping assignment,
//! and visual keyboard overlay showing which keys trigger which articulations.

use audio_engine::data_model::expression_map::{
    Articulation, ArticulationTrigger, ExpressionMap, KeyswitchMode,
};
use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
    widgets::{machined_button::MachinedButton, text_input::TextInput},
};

/// Total number of MIDI notes (0–127).
const MIDI_NOTE_COUNT: usize = 128;

/// Returns the note name for a MIDI note number (e.g., 60 → "C4").
#[must_use]
pub fn midi_note_name(note: u8) -> String {
    const NOTE_NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = (note as i8 / 12) - 1;
    let name = NOTE_NAMES[note as usize % 12];
    format!("{name}{octave}")
}

/// A snapshot of which MIDI notes are mapped to which articulations.
/// Used for the visual keyboard overlay.
#[derive(Debug, Clone)]
pub struct KeyboardOverlay {
    /// For each MIDI note (0–127), the articulation name mapped to it (if any).
    pub note_mappings: [Option<String>; MIDI_NOTE_COUNT],
}

impl Default for KeyboardOverlay {
    fn default() -> Self {
        Self {
            note_mappings: std::array::from_fn(|_| None),
        }
    }
}

impl KeyboardOverlay {
    /// Builds an overlay from an expression map's current articulations.
    #[must_use]
    pub fn from_expression_map(map: &ExpressionMap) -> Self {
        let mut overlay = Self::default();
        for articulation in &map.articulations {
            if let ArticulationTrigger::KeySwitch { note } = &articulation.trigger
                && (*note as usize) < MIDI_NOTE_COUNT
            {
                overlay.note_mappings[*note as usize] = Some(articulation.name.clone());
            }
        }
        overlay
    }

    /// Returns the articulation name mapped to the given MIDI note, if any.
    #[must_use]
    pub fn articulation_at(&self, note: u8) -> Option<&str> {
        self.note_mappings
            .get(note as usize)
            .and_then(|n| n.as_deref())
    }

    /// Returns the number of mapped notes.
    #[must_use]
    pub fn mapped_count(&self) -> usize {
        self.note_mappings.iter().filter(|n| n.is_some()).count()
    }
}

/// Extended operations on `ExpressionMap` for the editor.
pub trait ExpressionMapEditorOps {
    /// Adds a new articulation and returns its index.
    fn add_new_articulation(&mut self, name: impl Into<String>, note: u8) -> usize;

    /// Edits the name of the articulation at `index`. Returns `true` on success.
    fn edit_articulation_name(&mut self, index: usize, new_name: impl Into<String>) -> bool;

    /// Edits the key switch note of the articulation at `index`. Returns `true` on success.
    fn edit_key_switch(&mut self, index: usize, note: u8) -> bool;

    /// Deletes the articulation at `index`. Returns `true` on success.
    fn delete_articulation(&mut self, index: usize) -> bool;

    /// Returns a summary of all articulations as (name, trigger description) pairs.
    fn articulation_summary(&self) -> Vec<(String, String)>;

    /// Checks if a MIDI note is already used as a key switch by another articulation.
    fn is_note_used(&self, note: u8) -> bool;

    /// Finds the index of the articulation with a given name, if any.
    fn find_by_name(&self, name: &str) -> Option<usize>;
}

impl ExpressionMapEditorOps for ExpressionMap {
    fn add_new_articulation(&mut self, name: impl Into<String>, note: u8) -> usize {
        let idx = self.articulations.len();
        self.add_articulation(Articulation {
            name: name.into(),
            trigger: ArticulationTrigger::KeySwitch { note },
            color_index: idx % 8,
            note_offset: 0,
            velocity_offset: 0,
            mode: KeyswitchMode::Latch,
        });
        idx
    }

    fn edit_articulation_name(&mut self, index: usize, new_name: impl Into<String>) -> bool {
        if let Some(art) = self.articulations.get_mut(index) {
            art.name = new_name.into();
            true
        } else {
            false
        }
    }

    fn edit_key_switch(&mut self, index: usize, note: u8) -> bool {
        if let Some(art) = self.articulations.get_mut(index) {
            art.trigger = ArticulationTrigger::KeySwitch { note };
            true
        } else {
            false
        }
    }

    fn delete_articulation(&mut self, index: usize) -> bool {
        if index < self.articulations.len() {
            self.articulations.remove(index);
            // Adjust active_articulation
            match self.active_articulation {
                Some(active) if active == index => self.active_articulation = None,
                Some(active) if active > index => {
                    self.active_articulation = Some(active - 1);
                }
                _ => {}
            }
            true
        } else {
            false
        }
    }

    fn articulation_summary(&self) -> Vec<(String, String)> {
        self.articulations
            .iter()
            .map(|a| {
                let trigger_desc = match &a.trigger {
                    ArticulationTrigger::KeySwitch { note } => {
                        format!("Key: {} ({})", midi_note_name(*note), note)
                    }
                    ArticulationTrigger::ProgramChange { program } => {
                        format!("PC: {program}")
                    }
                    ArticulationTrigger::ControlChange {
                        cc,
                        min_value,
                        max_value,
                    } => {
                        format!("CC{cc}: {min_value}-{max_value}")
                    }
                    ArticulationTrigger::KeySwitchZone {
                        low_note,
                        high_note,
                    } => {
                        format!(
                            "Zone: {}-{}",
                            midi_note_name(*low_note),
                            midi_note_name(*high_note)
                        )
                    }
                    ArticulationTrigger::VelocityLayer {
                        min_velocity,
                        max_velocity,
                    } => {
                        format!("Vel: {min_velocity}-{max_velocity}")
                    }
                    ArticulationTrigger::CcThreshold { cc, threshold } => {
                        format!("CC{cc} >= {threshold}")
                    }
                };
                (a.name.clone(), trigger_desc)
            })
            .collect()
    }

    fn is_note_used(&self, note: u8) -> bool {
        self.articulations
            .iter()
            .any(|a| matches!(&a.trigger, ArticulationTrigger::KeySwitch { note: n } if *n == note))
    }

    fn find_by_name(&self, name: &str) -> Option<usize> {
        self.articulations.iter().position(|a| a.name == name)
    }
}

/// Formats a trigger description for display.
#[must_use]
pub fn format_trigger(trigger: &ArticulationTrigger) -> String {
    match trigger {
        ArticulationTrigger::KeySwitch { note } => {
            format!("{} (MIDI {})", midi_note_name(*note), note)
        }
        ArticulationTrigger::ProgramChange { program } => {
            format!("PC {program}")
        }
        ArticulationTrigger::ControlChange {
            cc,
            min_value,
            max_value,
        } => {
            format!("CC{cc} [{min_value}–{max_value}]")
        }
        ArticulationTrigger::KeySwitchZone {
            low_note,
            high_note,
        } => {
            format!(
                "Zone: {}–{}",
                midi_note_name(*low_note),
                midi_note_name(*high_note)
            )
        }
        ArticulationTrigger::VelocityLayer {
            min_velocity,
            max_velocity,
        } => {
            format!("Vel: {min_velocity}–{max_velocity}")
        }
        ArticulationTrigger::CcThreshold { cc, threshold } => {
            format!("CC{cc} >= {threshold}")
        }
    }
}

#[derive(Debug)]
pub struct ExpressionMapEditor {
    pub modifier: Modifier,
}

impl ExpressionMapEditor {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl Default for ExpressionMapEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for ExpressionMapEditor {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[derive(Component, Debug)]
pub struct ExpressionMapEditorState {
    pub map: ExpressionMap,
}

impl Widget for ExpressionMapEditor {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let add_articulation_signal = parent.spawn(vut::signals::Signal::new(false)).id();
        let add_btn = MachinedButton::new("Add Articulation").bind(add_articulation_signal);

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
            ExpressionMapEditorState {
                map: ExpressionMap::new("New Map"),
            },
            Name::new("ExpressionMapEditor"),
        ));

        self.modifier.apply(&mut cmd);
        let editor_id = cmd.id();

        cmd.with_children(|b| {
            b.spawn((
                Text::new("Expression Map Editor"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(18.0),
                    ..default()
                },
                TextColor(ThemeTokens::default().resolve(&ThemedColor::TextOnSurface)),
            ));

            let name_input = TextInput::new().placeholder("Map Name");
            name_input.spawn(b, env);

            add_btn.spawn(b, env);

            b.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    margin: UiRect::top(Val::Px(10.0)),
                    ..default()
                },
                Name::new("ArticulationsList"),
            ));
        });

        vut::signals::SignalCommandsExt::observe_signal_scoped(
            &mut cmd.commands(),
            add_articulation_signal,
            editor_id,
            move |_trigger: On<vut::signals::OnChange<bool>>,
                  mut q_state: Query<&mut ExpressionMapEditorState>| {
                if let Ok(mut state) = q_state.get_mut(editor_id) {
                    state.map.add_articulation(Articulation {
                        name: "New Articulation".to_string(),
                        trigger: ArticulationTrigger::KeySwitch { note: 24 }, // Default to C0
                        color_index: 0,
                        note_offset: 0,
                        velocity_offset: 0,
                        mode: KeyswitchMode::Latch,
                    });
                }
            },
        );

        editor_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_map() -> ExpressionMap {
        let mut map = ExpressionMap::new("Test Map");
        map.add_new_articulation("Staccato", 24); // C1
        map.add_new_articulation("Legato", 25); // C#1
        map.add_new_articulation("Pizzicato", 26); // D1
        map
    }

    #[test]
    fn test_midi_note_name() {
        assert_eq!(midi_note_name(0), "C-1");
        assert_eq!(midi_note_name(60), "C4");
        assert_eq!(midi_note_name(69), "A4");
        assert_eq!(midi_note_name(127), "G9");
        assert_eq!(midi_note_name(24), "C1");
    }

    #[test]
    fn test_add_articulation() {
        let mut map = ExpressionMap::new("Test");
        let idx = map.add_new_articulation("Staccato", 24);
        assert_eq!(idx, 0);
        assert_eq!(map.articulations.len(), 1);
        assert_eq!(map.articulations[0].name, "Staccato");
        assert_eq!(
            map.articulations[0].trigger,
            ArticulationTrigger::KeySwitch { note: 24 }
        );
    }

    #[test]
    fn test_edit_articulation_name() {
        let mut map = sample_map();
        assert!(map.edit_articulation_name(0, "Spiccato"));
        assert_eq!(map.articulations[0].name, "Spiccato");

        // Invalid index
        assert!(!map.edit_articulation_name(99, "Nope"));
    }

    #[test]
    fn test_edit_key_switch() {
        let mut map = sample_map();
        assert!(map.edit_key_switch(1, 48));
        assert_eq!(
            map.articulations[1].trigger,
            ArticulationTrigger::KeySwitch { note: 48 }
        );

        // Invalid index
        assert!(!map.edit_key_switch(99, 0));
    }

    #[test]
    fn test_delete_articulation() {
        let mut map = sample_map();
        assert_eq!(map.articulations.len(), 3);

        assert!(map.delete_articulation(1)); // Remove "Legato"
        assert_eq!(map.articulations.len(), 2);
        assert_eq!(map.articulations[0].name, "Staccato");
        assert_eq!(map.articulations[1].name, "Pizzicato");

        // Out of bounds
        assert!(!map.delete_articulation(10));
    }

    #[test]
    fn test_delete_adjusts_active_articulation() {
        let mut map = sample_map();
        map.active_articulation = Some(2); // Pizzicato is active

        map.delete_articulation(0); // Remove Staccato
        // Active should shift from 2 to 1
        assert_eq!(map.active_articulation, Some(1));

        map.active_articulation = Some(0);
        map.delete_articulation(0); // Remove what was Legato
        assert!(map.active_articulation.is_none());
    }

    #[test]
    fn test_articulation_summary() {
        let map = sample_map();
        let summary = map.articulation_summary();
        assert_eq!(summary.len(), 3);
        assert_eq!(summary[0].0, "Staccato");
        assert!(summary[0].1.contains("C1"));
        assert_eq!(summary[1].0, "Legato");
    }

    #[test]
    fn test_is_note_used() {
        let map = sample_map();
        assert!(map.is_note_used(24));
        assert!(map.is_note_used(25));
        assert!(!map.is_note_used(60));
    }

    #[test]
    fn test_find_by_name() {
        let map = sample_map();
        assert_eq!(map.find_by_name("Legato"), Some(1));
        assert_eq!(map.find_by_name("NonExistent"), None);
    }

    #[test]
    fn test_keyboard_overlay() {
        let map = sample_map();
        let overlay = KeyboardOverlay::from_expression_map(&map);

        assert_eq!(overlay.mapped_count(), 3);
        assert_eq!(overlay.articulation_at(24), Some("Staccato"));
        assert_eq!(overlay.articulation_at(25), Some("Legato"));
        assert_eq!(overlay.articulation_at(26), Some("Pizzicato"));
        assert_eq!(overlay.articulation_at(60), None);
    }

    #[test]
    fn test_keyboard_overlay_empty_map() {
        let map = ExpressionMap::new("Empty");
        let overlay = KeyboardOverlay::from_expression_map(&map);
        assert_eq!(overlay.mapped_count(), 0);
    }

    #[test]
    fn test_format_trigger() {
        assert_eq!(
            format_trigger(&ArticulationTrigger::KeySwitch { note: 60 }),
            "C4 (MIDI 60)"
        );
        assert_eq!(
            format_trigger(&ArticulationTrigger::ProgramChange { program: 5 }),
            "PC 5"
        );
        assert_eq!(
            format_trigger(&ArticulationTrigger::ControlChange {
                cc: 1,
                min_value: 0,
                max_value: 63
            }),
            "CC1 [0–63]"
        );
    }
}
