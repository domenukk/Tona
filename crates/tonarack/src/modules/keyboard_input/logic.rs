use audio_engine::{
    NodeId,
    events::{MidiEvent, TimedMidiEvent},
};
use bevy::{
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
};

use crate::audio::backend::AudioCommand;

/// Minimum selectable base octave (`C1`) on the virtual keyboard.
pub const MIN_KEYBOARD_OCTAVE: i32 = 1;
/// Maximum selectable base octave (`C6`) on the virtual keyboard.
pub const MAX_KEYBOARD_OCTAVE: i32 = 6;
/// Fixed reference MIDI note (`C4 = 60`) for drum pad offsets (`-24..-8` -> `36..51`).
const DRUM_PAD_REFERENCE_NOTE: i32 = 60;
/// Single-note interval slice for `KeyboardChordMode::Off`.
const CHORD_INTERVALS_OFF: [i32; 1] = [0];
/// Minor 7th chord intervals (`Root, b3, 5, b7`).
const CHORD_INTERVALS_MIN7: [i32; 4] = [0, 3, 7, 10];
/// Major 7th chord intervals (`Root, 3, 5, 7`).
const CHORD_INTERVALS_MAJ7: [i32; 4] = [0, 4, 7, 11];
/// Suspended 4th chord intervals (`Root, 4, 5, 8ve`).
const CHORD_INTERVALS_SUS4: [i32; 4] = [0, 5, 7, 12];
/// Power 5th + Octave chord intervals (`Root, 5, 8ve`).
const CHORD_INTERVALS_POWER5: [i32; 3] = [0, 7, 12];

/// One-finger smart chord mode for the virtual touch/QWERTY keyboard.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardChordMode {
    /// Single note (`[0]`).
    #[default]
    Off,
    /// Minor 7th chord (`[0, 3, 7, 10]`).
    Min7,
    /// Major 7th chord (`[0, 4, 7, 11]`).
    Maj7,
    /// Suspended 4th chord (`[0, 5, 7, 12]`).
    Sus4,
    /// Power 5th + Octave (`[0, 7, 12]`).
    Power5,
}

impl KeyboardChordMode {
    /// Cycles to the next chord voicing mode.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Min7,
            Self::Min7 => Self::Maj7,
            Self::Maj7 => Self::Sus4,
            Self::Sus4 => Self::Power5,
            Self::Power5 => Self::Off,
        }
    }

    /// Returns the display label shown on the keyboard header pill.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Chord",
            Self::Min7 => "Min7",
            Self::Maj7 => "Maj7",
            Self::Sus4 => "Sus4",
            Self::Power5 => "5th",
        }
    }

    /// Returns the semitone intervals relative to the root key.
    #[must_use]
    pub const fn intervals(self) -> &'static [i32] {
        match self {
            Self::Off => &CHORD_INTERVALS_OFF,
            Self::Min7 => &CHORD_INTERVALS_MIN7,
            Self::Maj7 => &CHORD_INTERVALS_MAJ7,
            Self::Sus4 => &CHORD_INTERVALS_SUS4,
            Self::Power5 => &CHORD_INTERVALS_POWER5,
        }
    }
}

/// Explicit destination steering mode for virtual and physical keyboard MIDI events.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardMidiTarget {
    /// Smart default: patched `Keyboard Input` nodes if present, else drums -> `Drum Machine`/`Sampler`
    /// and melodic keys -> melodic synths & `Note to Freq`.
    #[default]
    Auto,
    /// Routes exclusively to currently selected MIDI-capable module(s) on the canvas.
    Selected,
    /// Routes directly to one chosen module instance in the active patch.
    Node(NodeId),
}

/// Resource mapping computer keyboard keys and touch pads to MIDI notes.
#[derive(Resource, Debug)]
pub struct KeyboardMidiMap {
    /// Map of `KeyCode` -> MIDI Note semitone offset from base C (`0` = C of `base_octave`).
    pub key_map: std::collections::HashMap<KeyCode, i32>,
    /// The `base_octave` (`1..=6`, default `4` for `C4`).
    pub base_octave: i32,
    /// The `velocity` (`0.0..=1.0`).
    pub velocity: f32,
    /// Most recent melodic MIDI note triggered via keyboard/touch pads.
    pub last_active_note: Option<u8>,
    /// Active one-finger smart chord mode.
    pub chord_mode: KeyboardChordMode,
    /// Explicit MIDI target destination selected on the keyboard deck.
    pub target_mode: KeyboardMidiTarget,
    /// Whether sustain/hold latch is enabled on melodic keys.
    pub hold_latch: bool,
    /// Currently latched MIDI notes when `hold_latch` is active.
    pub latched_notes: Vec<u8>,
    /// Tracks exact MIDI notes triggered by each currently held `KeyCode`.
    pub active_key_notes: std::collections::HashMap<KeyCode, Vec<u8>>,
    /// Tracks exact target nodes that received `NoteOn` for each held `KeyCode` so target/selection
    /// switches mid-hold still route `NoteOff` to the original destination(s).
    active_key_targets: std::collections::HashMap<KeyCode, Vec<NodeId>>,
    /// Tracks exact target nodes that received `NoteOn` for `latched_notes`.
    latched_targets: Vec<NodeId>,
}

impl Default for KeyboardMidiMap {
    fn default() -> Self {
        let mut map = std::collections::HashMap::new();

        // Row 1 (Bottom, Octave 0 relative)
        map.insert(KeyCode::KeyZ, 0); // C
        map.insert(KeyCode::KeyA, 0); // C (Touch keyboard row 2)
        map.insert(KeyCode::KeyS, 1); // C#
        map.insert(KeyCode::KeyX, 2); // D
        map.insert(KeyCode::KeyD, 3); // D#
        map.insert(KeyCode::KeyC, 4); // E
        map.insert(KeyCode::KeyV, 5); // F
        map.insert(KeyCode::KeyF, 5); // F (Touch keyboard row 2)
        map.insert(KeyCode::KeyG, 6); // F#
        map.insert(KeyCode::KeyB, 7); // G
        map.insert(KeyCode::KeyH, 8); // G#
        map.insert(KeyCode::KeyN, 9); // A
        map.insert(KeyCode::KeyJ, 10); // A#
        map.insert(KeyCode::KeyM, 11); // B
        map.insert(KeyCode::Comma, 12); // C (+1)
        map.insert(KeyCode::KeyK, 12); // C (+1, Touch keyboard row 2)

        // Row 2 (Top, Octave +1 relative)
        map.insert(KeyCode::KeyQ, 12); // C
        map.insert(KeyCode::Digit2, 13); // C#
        map.insert(KeyCode::KeyW, 14); // D
        map.insert(KeyCode::Digit3, 15); // D#
        map.insert(KeyCode::KeyE, 16); // E
        map.insert(KeyCode::KeyR, 17); // F
        map.insert(KeyCode::Digit5, 18); // F#
        map.insert(KeyCode::KeyT, 19); // G
        map.insert(KeyCode::Digit6, 20); // G#
        map.insert(KeyCode::KeyY, 21); // A
        map.insert(KeyCode::Digit7, 22); // A#
        map.insert(KeyCode::KeyU, 23); // B
        map.insert(KeyCode::KeyI, 24); // C (+2)

        // 4x4 Drum Pads (F1..=F16 -> GM Drum notes 36..=51)
        let pad_keys = [
            KeyCode::F1,
            KeyCode::F2,
            KeyCode::F3,
            KeyCode::F4,
            KeyCode::F5,
            KeyCode::F6,
            KeyCode::F7,
            KeyCode::F8,
            KeyCode::F9,
            KeyCode::F10,
            KeyCode::F11,
            KeyCode::F12,
            KeyCode::F13,
            KeyCode::F14,
            KeyCode::F15,
            KeyCode::F16,
        ];
        for (idx, key) in pad_keys.into_iter().enumerate() {
            map.insert(key, -24 + idx as i32);
        }

        Self {
            key_map: map,
            base_octave: 4, // C4
            velocity: 0.8,
            last_active_note: None,
            chord_mode: KeyboardChordMode::Off,
            target_mode: KeyboardMidiTarget::Auto,
            hold_latch: false,
            latched_notes: Vec::new(),
            active_key_notes: std::collections::HashMap::new(),
            active_key_targets: std::collections::HashMap::new(),
            latched_targets: Vec::new(),
        }
    }
}

impl KeyboardMidiMap {
    /// Shifts `base_octave` by `delta`, clamped to `[MIN_KEYBOARD_OCTAVE, MAX_KEYBOARD_OCTAVE]`.
    pub fn shift_octave(&mut self, delta: i32) -> i32 {
        self.base_octave =
            (self.base_octave + delta).clamp(MIN_KEYBOARD_OCTAVE, MAX_KEYBOARD_OCTAVE);
        self.base_octave
    }

    /// Resolves the MIDI notes (`0..=127`) and `(notes, is_drum_pad)` for `key_code`.
    #[must_use]
    pub fn resolve_notes_for_key(&self, key_code: KeyCode) -> Option<(Vec<u8>, bool)> {
        let &semitone_offset = self.key_map.get(&key_code)?;
        let is_drum_pad = semitone_offset < 0;
        if is_drum_pad {
            let note_val = DRUM_PAD_REFERENCE_NOTE + semitone_offset;
            if !(0..=127).contains(&note_val) {
                return None;
            }
            return Some((vec![note_val as u8], true));
        }

        let root_note = 12 * (self.base_octave + 1) + semitone_offset;
        if !(0..=127).contains(&root_note) {
            return None;
        }
        let notes: Vec<u8> = self
            .chord_mode
            .intervals()
            .iter()
            .filter_map(|&iv| {
                let n = root_note + iv;
                (0..=127).contains(&n).then_some(n as u8)
            })
            .collect();
        if notes.is_empty() {
            None
        } else {
            Some((notes, false))
        }
    }
}

/// Melodic instrument and pitch modules eligible for automatic QWERTY MIDI routing.
const MELODIC_QWERTY_MODULES: &[&str] = &[
    "Poly Synth",
    "Synth",
    "Note to Freq",
    "Wavetable",
    "Sampler",
    "PitchLock",
    "Tona",
    "Additive",
    "FM",
    "Granular Sampler",
    "Arpeggiator",
    "Howler",
    "Resonator",
    "Waveguide",
    "Tuning",
    "Tuning Fork",
    "ModalSynth",
    "VectorSynth",
    "ChordResonator",
    "Chordifier",
];

/// Returns `true` if `module_name` can receive live keyboard/pad MIDI messages.
#[must_use]
pub fn is_midi_targetable_module(module_name: &str) -> bool {
    module_name == "Keyboard Input"
        || module_name == "Drum Machine"
        || MELODIC_QWERTY_MODULES.contains(&module_name)
}

/// Lists all live MIDI-targetable nodes in `state` sorted stably by `(display_label, uuid)`.
#[must_use]
pub fn list_midi_targetable_nodes(
    state: &crate::core::state::TonaRackState,
) -> Vec<(NodeId, String)> {
    let mut items: Vec<(NodeId, String)> = state
        .nodes
        .iter()
        .filter_map(|(uuid, data)| {
            let mname = data.state.module_name();
            if !is_midi_targetable_module(mname) {
                return None;
            }
            let pretty = crate::ui::widgets::node::format_module_display_name(mname).into_owned();
            Some((NodeId(*uuid), pretty))
        })
        .collect();
    items.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.0.cmp(&b.0.0)));
    items
}

/// Formats a compact header pill label (`"To: Auto"`, `"To: Sel"`, `"To: Poly"`) for `target`.
#[must_use]
pub fn format_keyboard_target_label(
    target: KeyboardMidiTarget,
    state: Option<&crate::core::state::TonaRackState>,
) -> String {
    match target {
        KeyboardMidiTarget::Auto => {
            if state.is_some_and(|st| {
                st.nodes
                    .values()
                    .any(|nd| nd.state.module_name() == "Keyboard Input")
            }) {
                "To: Key In".to_string()
            } else {
                "To: Auto".to_string()
            }
        }
        KeyboardMidiTarget::Selected => "To: Sel".to_string(),
        KeyboardMidiTarget::Node(nid) => {
            let Some(st) = state else {
                return "To: Auto".to_string();
            };
            let Some(data) = st.nodes.get(&nid.0) else {
                return "To: Auto".to_string();
            };
            let raw =
                crate::ui::widgets::node::format_module_display_name(data.state.module_name());
            let base = match raw.as_ref() {
                "Drum Machine" => "Drums".to_string(),
                "Poly Synth" => "Poly".to_string(),
                "Note to Freq" => "Note->Hz".to_string(),
                "Granular Sampler" => "Granular".to_string(),
                "Keyboard Input" => "Key In".to_string(),
                "Arpeggiator" => "Arp".to_string(),
                "Tuning Fork" => "Fork".to_string(),
                other => other.chars().take(8).collect(),
            };
            let peers: Vec<NodeId> = list_midi_targetable_nodes(st)
                .into_iter()
                .filter(|(_, label)| label == raw.as_ref())
                .map(|(id, _)| id)
                .collect();
            if peers.len() > 1
                && let Some(idx) = peers.iter().position(|&id| id == nid)
            {
                format!("To: {base} #{}", idx + 1)
            } else {
                format!("To: {base}")
            }
        }
    }
}

/// Resolves target `NodeId`s honoring explicit [`KeyboardMidiTarget`] steering with safe `Auto` fallback.
#[must_use]
pub fn resolve_steered_keyboard_midi_targets(
    state: &crate::core::state::TonaRackState,
    is_drum_pad: bool,
    target_mode: KeyboardMidiTarget,
    selected_ids: &[NodeId],
) -> Vec<NodeId> {
    match target_mode {
        KeyboardMidiTarget::Node(nid) => {
            if state.nodes.contains_key(&nid.0) {
                return vec![nid];
            }
        }
        KeyboardMidiTarget::Selected => {
            let sel: Vec<NodeId> = selected_ids
                .iter()
                .copied()
                .filter(|nid| {
                    state
                        .nodes
                        .get(&nid.0)
                        .is_some_and(|d| is_midi_targetable_module(d.state.module_name()))
                })
                .collect();
            if !sel.is_empty() {
                return sel;
            }
        }
        KeyboardMidiTarget::Auto => {}
    }
    resolve_keyboard_midi_targets(state, is_drum_pad)
}

/// Resolves target `NodeId`s for default automatic keyboard/touch MIDI dispatch.
#[must_use]
pub fn resolve_keyboard_midi_targets(
    state: &crate::core::state::TonaRackState,
    is_drum_pad: bool,
) -> Vec<NodeId> {
    let explicit_keyboard_nodes: Vec<NodeId> = state
        .nodes
        .iter()
        .filter_map(|(uuid, data)| {
            (data.state.module_name() == "Keyboard Input").then_some(NodeId(*uuid))
        })
        .collect();
    if !explicit_keyboard_nodes.is_empty() {
        return explicit_keyboard_nodes;
    }
    if is_drum_pad {
        let drum_targets: Vec<NodeId> = state
            .nodes
            .iter()
            .filter_map(|(uuid, data)| {
                matches!(
                    data.state.module_name(),
                    "Drum Machine"
                        | "Sampler"
                        | "KickSynth"
                        | "HiHatSynth"
                        | "SnareSynth"
                        | "ClapSynth"
                )
                .then_some(NodeId(*uuid))
            })
            .collect();
        if !drum_targets.is_empty() {
            return drum_targets;
        }
    }
    state
        .nodes
        .iter()
        .filter_map(|(uuid, data)| {
            let name = data.state.module_name();
            let matches_role = if is_drum_pad {
                matches!(name, "Poly Synth" | "Synth")
            } else {
                MELODIC_QWERTY_MODULES.contains(&name)
            };
            matches_role.then_some(NodeId(*uuid))
        })
        .collect()
}

/// Releases all currently latched notes in `map.latched_notes` and sends `NoteOff` to melodic targets.
pub fn release_latched_keyboard_notes(
    map: &mut KeyboardMidiMap,
    state: Option<&crate::core::state::TonaRackState>,
    backend: Option<&crate::audio::backend::AudioBackend>,
) {
    if map.latched_notes.is_empty() {
        return;
    }
    let notes_to_release = std::mem::take(&mut map.latched_notes);
    let recorded_targets = std::mem::take(&mut map.latched_targets);
    let (Some(st), Some(be)) = (state, backend) else {
        return;
    };
    let targets = if recorded_targets.is_empty() {
        resolve_steered_keyboard_midi_targets(st, false, map.target_mode, &[])
    } else {
        recorded_targets
    };
    let events: Vec<TimedMidiEvent> = notes_to_release
        .into_iter()
        .map(|note| TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        })
        .collect();
    for target_node in targets {
        if let Err(e) = be.command_sender.send(AudioCommand::SendNodeMessage(
            target_node,
            audio_engine::graph::GraphMessage::MidiEvent(events.clone()),
        )) {
            bevy::log::warn!(
                "Failed to send latched NoteOff to {:?}: {:?}",
                target_node,
                e
            );
        }
    }
}

#[cfg(feature = "std")]
type KeyboardDropdownGuardQuery<'w, 's> = Query<
    'w,
    's,
    &'static Node,
    Or<(
        With<crate::ui::top_panel::FileMenu>,
        With<crate::ui::top_panel::EditMenu>,
    )>,
>;

/// System parameter checking whether a modal overlay, dropdown, modifier chord, or text input currently owns keyboard focus.
#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct KeyboardModalBlockGuard<'w, 's> {
    /// Global module search / context menu modal state.
    pub context_menu: Option<Res<'w, crate::ui::context_menu::ContextMenuState>>,
    /// Active modal overlays (Library Browser, Documentation, File Selector, Export Settings).
    pub modals: Query<'w, 's, (), crate::ui::interaction::params::ModalOverlayFilter>,
    /// Open top-bar dropdown menus (`FileMenu` / `EditMenu`).
    #[cfg(feature = "std")]
    pub dropdown_menus: KeyboardDropdownGuardQuery<'w, 's>,
    /// Active BPM direct numeric entry state on `TopPanel`.
    #[cfg(feature = "std")]
    pub bpm_edit: Option<Res<'w, crate::ui::top_panel::BpmDirectEditState>>,
    /// Active knob/fader direct numeric entry badges.
    pub direct_entries: Query<'w, 's, &'static vut::widgets::input_control::DirectNumericEntry>,
    /// Keyboard modifier state so `Ctrl`/`Cmd`/`Alt`/`Shift` shortcuts never trigger musical MIDI notes.
    pub keyboard_buttons: Option<Res<'w, ButtonInput<KeyCode>>>,
    /// VUT focus manager tracking focused widgets.
    pub focus_manager: Option<Res<'w, vut::FocusManager>>,
    /// VUT text input widgets.
    pub text_inputs: Query<'w, 's, (), With<vut::TextInputState>>,
    /// Library browser search input focus state.
    pub library_search_focus:
        Query<'w, 's, &'static crate::ui::library_browser::LibrarySearchFocus>,
    /// Selected canvas nodes for `KeyboardMidiTarget::Selected` steering.
    pub selected_nodes:
        Query<'w, 's, &'static crate::audio::graph::NodeId, With<crate::ui::widgets::Selected>>,
}

impl KeyboardModalBlockGuard<'_, '_> {
    /// Returns `true` when musical QWERTY note-on audition must be suppressed.
    #[must_use]
    pub fn blocks_musical_qwerty(&self) -> bool {
        if self.context_menu.as_ref().is_some_and(|cm| cm.is_open) {
            return true;
        }
        if !self.modals.is_empty() {
            return true;
        }
        #[cfg(feature = "std")]
        if self
            .dropdown_menus
            .iter()
            .any(|node| node.display != Display::None)
        {
            return true;
        }
        #[cfg(feature = "std")]
        if self.bpm_edit.as_deref().is_some_and(|b| b.editing) {
            return true;
        }
        if vut::widgets::input_control::is_any_direct_numeric_entry_active(&self.direct_entries) {
            return true;
        }
        if self.keyboard_buttons.as_deref().is_some_and(|kb| {
            kb.any_pressed([
                KeyCode::ControlLeft,
                KeyCode::ControlRight,
                KeyCode::SuperLeft,
                KeyCode::SuperRight,
                KeyCode::AltLeft,
                KeyCode::AltRight,
                KeyCode::ShiftLeft,
                KeyCode::ShiftRight,
            ])
        }) {
            return true;
        }
        if self.library_search_focus.iter().any(|f| f.0) {
            return true;
        }
        self.focus_manager
            .as_ref()
            .and_then(|fm| fm.focused_entity)
            .is_some_and(|entity| self.text_inputs.contains(entity))
    }
}

/// System to handle keyboard input and send MIDI events to the "Keyboard Input" node.
pub fn keyboard_to_midi_system(
    _: Commands,
    mut key_evr: MessageReader<KeyboardInput>,
    mut map: ResMut<KeyboardMidiMap>,
    state: Res<crate::core::state::TonaRackState>,
    backend: Res<crate::audio::backend::AudioBackend>,
    modal_guard: KeyboardModalBlockGuard<'_, '_>,
) {
    if let KeyboardMidiTarget::Node(nid) = map.target_mode
        && !state.nodes.contains_key(&nid.0)
    {
        map.target_mode = KeyboardMidiTarget::Auto;
    }
    if key_evr.is_empty() {
        return;
    }
    let suppress_note_on = modal_guard.blocks_musical_qwerty();
    let selected_ids: Vec<NodeId> = modal_guard
        .selected_nodes
        .iter()
        .map(|n| NodeId(n.0))
        .collect();
    for ev in key_evr.read() {
        let Some((resolved_notes, is_drum_pad)) = map.resolve_notes_for_key(ev.key_code) else {
            continue;
        };
        let mut targets = resolve_steered_keyboard_midi_targets(
            &state,
            is_drum_pad,
            map.target_mode,
            &selected_ids,
        );
        let mut timed_events = Vec::new();

        match ev.state {
            ButtonState::Pressed => {
                if suppress_note_on || ev.repeat {
                    continue;
                }
                if !is_drum_pad {
                    map.last_active_note = resolved_notes.first().copied();
                    if map.hold_latch {
                        let prev_latched_targets = if map.latched_targets.is_empty() {
                            targets.clone()
                        } else {
                            map.latched_targets.clone()
                        };
                        let mut latch_offs = Vec::new();
                        for &old_note in &map.latched_notes {
                            if !resolved_notes.contains(&old_note)
                                || prev_latched_targets != targets
                            {
                                latch_offs.push(TimedMidiEvent {
                                    timing: 0,
                                    event: MidiEvent::NoteOff {
                                        channel: 0,
                                        note: old_note,
                                        velocity: 0.0,
                                    },
                                });
                            }
                        }
                        if !latch_offs.is_empty() {
                            for prev_target in prev_latched_targets {
                                if let Err(e) =
                                    backend
                                        .command_sender
                                        .try_send(AudioCommand::SendNodeMessage(
                                            prev_target,
                                            audio_engine::graph::GraphMessage::MidiEvent(
                                                latch_offs.clone(),
                                            ),
                                        ))
                                {
                                    bevy::log::warn!(
                                        "Failed to release latched NoteOff on {prev_target:?}: {e:?}"
                                    );
                                }
                            }
                        }
                        map.latched_notes.clone_from(&resolved_notes);
                        map.latched_targets.clone_from(&targets);
                    }
                }
                map.active_key_notes
                    .insert(ev.key_code, resolved_notes.clone());
                map.active_key_targets.insert(ev.key_code, targets.clone());
                for note_u8 in resolved_notes {
                    timed_events.push(TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: note_u8,
                            velocity: map.velocity,
                        },
                    });
                }
            }
            ButtonState::Released => {
                if let Some(orig_targets) = map.active_key_targets.remove(&ev.key_code)
                    && !orig_targets.is_empty()
                {
                    targets = orig_targets;
                }
                let notes_to_release = if let Some(held) = map.active_key_notes.remove(&ev.key_code)
                {
                    held
                } else if suppress_note_on {
                    continue;
                } else {
                    resolved_notes
                };
                if !is_drum_pad && map.hold_latch {
                    continue;
                }
                for note_u8 in notes_to_release {
                    // Smart-chord overlap protection: only emit NoteOff when no other currently
                    // held key still holds this MIDI pitch.
                    let still_held = map
                        .active_key_notes
                        .values()
                        .any(|notes| notes.contains(&note_u8));
                    if !still_held {
                        timed_events.push(TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note: note_u8,
                                velocity: 0.0,
                            },
                        });
                    }
                }
            }
        }

        if timed_events.is_empty() {
            continue;
        }
        for target_node in targets {
            if let Err(e) = backend.command_sender.send(AudioCommand::SendNodeMessage(
                target_node,
                audio_engine::graph::GraphMessage::MidiEvent(timed_events.clone()),
            )) {
                bevy::log::warn!("Failed to send MIDI event to {:?}: {:?}", target_node, e);
            }
        }
    }
}

/// Releases all currently held QWERTY notes whenever the application window loses focus
/// (e.g. Alt-Tab) so voices never hang indefinitely on missed key-up events.
pub fn flush_keyboard_notes_on_focus_loss(
    mut focus_evr: MessageReader<bevy::window::WindowFocused>,
    mut map: ResMut<KeyboardMidiMap>,
    state: Res<crate::core::state::TonaRackState>,
    backend: Res<crate::audio::backend::AudioBackend>,
) {
    let lost_focus = focus_evr.read().any(|ev| !ev.focused);
    if !lost_focus || map.active_key_notes.is_empty() {
        return;
    }
    let mut target_notes: std::collections::HashMap<NodeId, Vec<u8>> =
        std::collections::HashMap::new();
    let mut fallback_notes = Vec::new();
    let map_ref = &mut *map;
    for (key, held) in map_ref.active_key_notes.drain() {
        if let Some(orig_targets) = map_ref.active_key_targets.remove(&key)
            && !orig_targets.is_empty()
        {
            for t in orig_targets {
                let entry = target_notes.entry(t).or_default();
                for &n in &held {
                    if !entry.contains(&n) {
                        entry.push(n);
                    }
                }
            }
        } else {
            for n in held {
                if !fallback_notes.contains(&n) {
                    fallback_notes.push(n);
                }
            }
        }
    }
    map_ref.active_key_targets.clear();
    for (target_node, notes) in target_notes {
        let events: Vec<TimedMidiEvent> = notes
            .into_iter()
            .map(|note| TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note,
                    velocity: 0.0,
                },
            })
            .collect();
        if let Err(e) = backend
            .command_sender
            .try_send(AudioCommand::SendNodeMessage(
                target_node,
                audio_engine::graph::GraphMessage::MidiEvent(events),
            ))
        {
            bevy::log::warn!("Failed to flush NoteOff on focus loss to {target_node:?}: {e:?}");
        }
    }
    let notes = fallback_notes;
    if notes.is_empty() {
        return;
    }
    let events: Vec<TimedMidiEvent> = notes
        .into_iter()
        .map(|note| TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        })
        .collect();
    for (&uuid, node_data) in &state.nodes {
        if is_midi_targetable_module(node_data.state.module_name())
            && let Err(e) = backend.command_sender.send(AudioCommand::SendNodeMessage(
                NodeId(uuid),
                audio_engine::graph::GraphMessage::MidiEvent(events.clone()),
            ))
        {
            bevy::log::warn!("Failed flushing focus-loss NoteOff to {uuid}: {e}");
        }
    }
}

/// `KeyboardMusicPlugin` struct.
#[derive(Debug)]
pub struct KeyboardMusicPlugin;

impl Plugin for KeyboardMusicPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<KeyboardInput>()
            .add_message::<bevy::window::WindowFocused>()
            .init_resource::<KeyboardMidiMap>()
            .add_systems(
                Update,
                (flush_keyboard_notes_on_focus_loss, keyboard_to_midi_system),
            );
    }
}

#[cfg(test)]
mod tests {
    use vut::Interaction;

    use super::*;

    #[test]
    fn test_chord_mode_octave_shift_and_drum_pad_invariance() {
        let mut map = KeyboardMidiMap::default();
        assert_eq!(map.base_octave, 4);
        assert_eq!(
            map.resolve_notes_for_key(KeyCode::KeyZ),
            Some((vec![60], false))
        );
        assert_eq!(
            map.resolve_notes_for_key(KeyCode::F1),
            Some((vec![36], true))
        );

        // Shift octave up to C5 (5) and select Min7 chord mode
        assert_eq!(map.shift_octave(1), 5);
        map.chord_mode = map.chord_mode.next();
        assert_eq!(map.chord_mode, KeyboardChordMode::Min7);
        assert_eq!(
            map.resolve_notes_for_key(KeyCode::KeyZ),
            Some((vec![72, 75, 79, 82], false))
        );
        // Drum pad F1 must stay at GM Kick 36 regardless of melodic base_octave or chord_mode
        assert_eq!(
            map.resolve_notes_for_key(KeyCode::F1),
            Some((vec![36], true))
        );
    }

    #[test]
    fn test_touch_glissando_across_virtual_keys() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Touches>()
            .add_message::<KeyboardInput>()
            .add_systems(
                Update,
                crate::ui::widgets::keyboard::update_virtual_keyboard,
            );

        let key_c4 = app
            .world_mut()
            .spawn((
                crate::ui::widgets::keyboard::VirtualKey {
                    key_code: KeyCode::KeyZ,
                    note_index: 100,
                    color: Srgba::WHITE,
                },
                BackgroundColor::default(),
                BorderColor::default(),
                Interaction::Pressed,
            ))
            .id();
        let key_d4 = app
            .world_mut()
            .spawn((
                crate::ui::widgets::keyboard::VirtualKey {
                    key_code: KeyCode::KeyX,
                    note_index: 101,
                    color: Srgba::WHITE,
                },
                BackgroundColor::default(),
                BorderColor::default(),
                Interaction::None,
            ))
            .id();

        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();

        // Slide finger/pointer off C4 onto D4 (Hovered while pointer remains held)
        *app.world_mut().get_mut::<Interaction>(key_c4).unwrap() = Interaction::None;
        *app.world_mut().get_mut::<Interaction>(key_d4).unwrap() = Interaction::Hovered;
        app.update();

        let d4_border = app.world().get::<BorderColor>(key_d4).unwrap();
        assert_eq!(
            *d4_border,
            BorderColor::from(crate::ui::theme::Theme::ACCENT_PRIMARY),
            "Glissando-hovered key D4 must light up active accent border while pointer is held"
        );
        let c4_border = app.world().get::<BorderColor>(key_c4).unwrap();
        assert_ne!(
            *c4_border,
            BorderColor::from(crate::ui::theme::Theme::ACCENT_PRIMARY),
            "Previous key C4 must release when finger slides onto D4"
        );
    }

    #[test]
    fn test_key_z_does_not_trigger_musical_notes_when_context_menu_open() {
        use audio_engine::engine::CommandReceiver;
        use bevy::input::keyboard::{Key, NativeKey};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::ui::context_menu::ContextMenuState>()
            .init_resource::<crate::core::state::TonaRackState>()
            .add_plugins(KeyboardMusicPlugin)
            .add_systems(
                Update,
                crate::ui::context_menu::systems::handle_context_menu_input,
            );

        let tx = audio_engine::queues::CommandQueue::new();
        let rx = tx.clone();
        app.insert_resource(crate::audio::backend::AudioBackend {
            command_sender: tx,
            ..Default::default()
        });
        {
            let mut st = app
                .world_mut()
                .resource_mut::<crate::core::state::TonaRackState>();
            st.nodes.insert(
                uuid::Uuid::new_v4(),
                crate::core::state::NodeData {
                    name: None,
                    group_id: None,
                    position: Vec2::ZERO,
                    state: Box::<crate::modules::keyboard_input::KeyboardInputState>::default(),
                    metadata: crate::core::state::NodeMetadata::default(),
                },
            );
        }

        // Open the global module search modal and type 'z' (KeyZ).
        {
            let mut cm = app
                .world_mut()
                .resource_mut::<crate::ui::context_menu::ContextMenuState>();
            cm.is_open = true;
            cm.context = crate::ui::context_menu::MenuContext::Global;
        }
        let press_id = app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyZ,
            logical_key: Key::Character("z".into()),
            state: ButtonState::Pressed,
            repeat: false,
            window: Entity::PLACEHOLDER,
            text: Some("z".into()),
        });
        let release_id = app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyZ,
            logical_key: Key::Character("z".into()),
            state: ButtonState::Released,
            repeat: false,
            window: Entity::PLACEHOLDER,
            text: None,
        });
        assert_ne!(press_id, release_id);
        app.update();

        assert_eq!(
            app.world()
                .resource::<crate::ui::context_menu::ContextMenuState>()
                .search_query,
            "z",
            "Module search modal must capture 'z' while open"
        );
        assert!(
            rx.try_receive().is_none(),
            "KeyZ must NOT emit any musical MIDI command while ContextMenuState.is_open == true"
        );
        assert_eq!(
            app.world().resource::<KeyboardMidiMap>().last_active_note,
            None
        );

        // Close the modal: now pressing KeyZ MUST trigger MIDI note 60 (C4).
        app.world_mut()
            .resource_mut::<crate::ui::context_menu::ContextMenuState>()
            .is_open = false;
        let closed_press_id = app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyZ,
            logical_key: Key::Unidentified(NativeKey::Unidentified),
            state: ButtonState::Pressed,
            repeat: false,
            window: Entity::PLACEHOLDER,
            text: None,
        });
        assert_ne!(closed_press_id, release_id);
        app.update();

        assert_eq!(
            app.world().resource::<KeyboardMidiMap>().last_active_note,
            Some(60),
            "KeyZ must trigger C4 (60) once ContextMenuState.is_open == false"
        );
        assert!(
            rx.try_receive().is_some(),
            "AudioBackend must receive MidiEvent NoteOn once modal is closed"
        );
    }

    #[test]
    fn test_library_search_focus_blocks_qwerty_and_melodic_modules_route() {
        use audio_engine::engine::CommandReceiver;

        assert!(MELODIC_QWERTY_MODULES.contains(&"Additive"));
        assert!(MELODIC_QWERTY_MODULES.contains(&"FM"));
        assert!(MELODIC_QWERTY_MODULES.contains(&"Granular Sampler"));
        assert!(MELODIC_QWERTY_MODULES.contains(&"Arpeggiator"));
        assert!(MELODIC_QWERTY_MODULES.contains(&"Howler"));
        assert!(MELODIC_QWERTY_MODULES.contains(&"Resonator"));
        assert!(MELODIC_QWERTY_MODULES.contains(&"Waveguide"));
        assert!(MELODIC_QWERTY_MODULES.contains(&"Tuning Fork"));

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::core::state::TonaRackState>()
            .add_plugins(KeyboardMusicPlugin);

        let tx = audio_engine::queues::CommandQueue::new();
        let rx = tx.clone();
        app.insert_resource(crate::audio::backend::AudioBackend {
            command_sender: tx,
            ..Default::default()
        });
        app.world_mut()
            .resource_mut::<crate::core::state::TonaRackState>()
            .nodes
            .insert(
                uuid::Uuid::new_v4(),
                crate::core::state::NodeData {
                    name: None,
                    group_id: None,
                    position: Vec2::ZERO,
                    state: Box::<crate::modules::keyboard_input::KeyboardInputState>::default(),
                    metadata: crate::core::state::NodeMetadata::default(),
                },
            );

        app.world_mut()
            .spawn(crate::ui::library_browser::LibrarySearchFocus(true));

        let msg_id = app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyZ,
            logical_key: bevy::input::keyboard::Key::Character("z".into()),
            state: ButtonState::Pressed,
            repeat: false,
            window: Entity::PLACEHOLDER,
            text: Some("z".into()),
        });
        assert!(msg_id.is_some());
        app.update();

        assert!(
            rx.try_receive().is_none(),
            "KeyZ must NOT emit MIDI while LibrarySearchFocus(true) is active"
        );
    }
}
