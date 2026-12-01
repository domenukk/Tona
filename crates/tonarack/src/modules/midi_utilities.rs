//! MIDI pitch to frequency conversion utilities.
//!
//! Provides `NoteToFrequencyModule`, converting MIDI note numbers into frequencies
//! in Hertz with fixed-width monospace readouts (zero horizontal layout jitter).

/// Pitch to frequency node and its associated state, re-exported from the engine.
pub use audio_engine::modules::midi_utilities::{NoteToFrequencyNode, NoteToFrequencyState};
use bevy::{
    prelude::*,
    ui::{FocusPolicy, UiRect},
};

use crate::{audio::graph::GraphNode, ui::theme::Theme};

/// Marker component for the live note name badge on `Note to Freq` nodes.
#[derive(Component, Debug, Default)]
pub struct NoteToFreqDisplayText;

/// Marker component for the live frequency (Hz) readout on `Note to Freq` nodes.
#[derive(Component, Debug, Default)]
pub struct NoteToFreqHzText;

/// Marker component for each semitone key bar (`0..12`) in the 12-key chromatic octave strip.
#[derive(Component, Debug, Clone, Copy)]
pub struct NoteToFreqKeyBar {
    /// Semitone index within the octave (`0 = C` .. `11 = B`).
    pub semitone: u8,
}

const SEMITONES_PER_OCTAVE: u8 = 12;
const MIDI_NOTE_NAMES: [&str; SEMITONES_PER_OCTAVE as usize] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const DEFAULT_IDLE_MIDI_NOTE: u8 = 69;

/// Fixed total width of the header readout row and mini piano keybed.
const PITCH_ROW_WIDTH_PX: f32 = 136.0;
/// Fixed width of the active note badge preventing `C4 <-> C#4` horizontal jitter.
const NOTE_BADGE_WIDTH_PX: f32 = 34.0;
/// Vector arrow size sitting between the MIDI note pill and Hz frequency readout.
const ARROW_ICON_SIZE_PX: f32 = 12.0;
/// Fixed width of the Hz readout preventing `65.4 Hz <-> 1046.5 Hz` jitter or overflow.
const HZ_READOUT_WIDTH_PX: f32 = 68.0;
const CARD_ROW_GAP_PX: f32 = 4.5;
const CARD_PAD_X_PX: f32 = 7.0;
const CARD_PAD_Y_PX: f32 = 5.5;
const CARD_BORDER_PX: f32 = 1.0;
const CARD_RADIUS_PX: f32 = 5.0;
const HEADER_COL_GAP_PX: f32 = 4.0;
const NOTE_BADGE_PAD_Y_PX: f32 = 2.0;
const NOTE_FONT_SIZE_PX: f32 = 11.5;
const HZ_FONT_SIZE_PX: f32 = 11.0;
const STRIP_HEIGHT_PX: f32 = 26.0;
const STRIP_PAD_PX: f32 = 2.0;
const STRIP_RADIUS_PX: f32 = 3.5;
const WHITE_KEY_WIDTH_PX: f32 = 17.8;
const WHITE_KEY_GAP_PX: f32 = 1.2;
const WHITE_KEY_HEIGHT_PX: f32 = 22.0;
const BLACK_KEY_WIDTH_PX: f32 = 11.2;
const BLACK_KEY_HEIGHT_PX: f32 = 13.5;
const KEY_RADIUS_PX: f32 = 2.0;
const AUDITION_BASE_MIDI_NOTE: u8 = 60;
const AUDITION_VELOCITY: f32 = 0.84;

const fn is_sharp_semitone(semitone: u8) -> bool {
    matches!(semitone, 1 | 3 | 6 | 8 | 10)
}

const NOTE_BADGE_BG_IDLE: Color = Color::srgb(0.18, 0.21, 0.27);
const NOTE_BADGE_BG_GATE: Color = Color::srgb(0.84, 0.54, 0.14);
const NOTE_TEXT_COLOR_IDLE: Color = Color::srgb(0.96, 0.97, 0.99);
const ARROW_ICON_COLOR: Color = Color::srgb(0.66, 0.72, 0.80);
const HZ_TEXT_COLOR: Color = Color::srgb(0.95, 0.97, 1.0);
const STRIP_BG: Color = Color::srgb(0.06, 0.07, 0.09);
const KEY_ACTIVE_BG: Color = Color::srgb(0.94, 0.64, 0.20);
const KEY_LATCHED_BG: Color = Color::srgb(0.76, 0.52, 0.22);
const KEY_NATURAL_IDLE_BG: Color = Color::srgb(0.90, 0.92, 0.94);
const KEY_SHARP_IDLE_BG: Color = Color::srgb(0.12, 0.14, 0.18);
const CAPTION_TEXT_COLOR: Color = Color::srgb(0.72, 0.78, 0.88);
const CAPTION_FONT_SIZE_PX: f32 = 9.5;
const CAPTION_LABEL: &str = "MIDI -> Hz + Gate";

/// Tracks an interactive key audition click/tap directly on a `Note to Freq` module's mini piano.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct NoteToFreqAuditionState {
    pub active_key: Option<(Entity, crate::audio::graph::NodeId, u8)>,
    pub last_auditioned_note: Option<u8>,
}

/// Marker component for the rounded note pill background inside `Note to Freq`.
#[derive(Component, Debug, Default)]
pub struct NoteToFreqBadgeBg;

/// The `NoteToFreq` module handles MIDI pitch-to-Hertz conversion.
#[derive(Default, Debug)]
pub struct NoteToFrequencyModule;

const ICON_SVG_PATH: &str = "M4 16 A2 1.8 0 1 0 8 16 A2 1.8 0 1 0 4 16 M8 16 V6 L11 7.5 M11 12 H15 M13.5 10 L15.5 12 L13.5 14 M17 12 C18 8 19.5 8 20.5 12 C21 14 21.5 14 22 12";

impl crate::core::module::TonaRackModule for NoteToFrequencyModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(NoteToFrequencyNode::NODE_DOC, self.name())
    }

    fn name(&self) -> &'static str {
        "Note to Freq"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(NoteToFrequencyState)
    }

    fn category(&self) -> &'static str {
        "Utilities"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(NoteToFrequencyNode::default())
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );

        let mut note_text_entity = Entity::PLACEHOLDER;
        let mut hz_text_entity = Entity::PLACEHOLDER;

        commands.entity(parent).with_children(|p| {
            p.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(CARD_ROW_GAP_PX),
                    padding: UiRect::axes(Val::Px(CARD_PAD_X_PX), Val::Px(CARD_PAD_Y_PX)),
                    border: UiRect::all(Val::Px(CARD_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(CARD_RADIUS_PX)),
                    ..default()
                },
                BackgroundColor(Theme::OLED_BG),
                BorderColor::from(Theme::OLED_BORDER),
                crate::ui::theme::FixedThemeSurface,
                Pickable::IGNORE,
                FocusPolicy::Pass,
                Transform::default(),
                GlobalTransform::default(),
            ))
            .with_children(|card| {
                let (nt, ht) = spawn_pitch_header_row(card);
                note_text_entity = nt;
                hz_text_entity = ht;
                spawn_chromatic_key_strip(card);
            });
        });

        commands.queue(move |world: &mut World| {
            let Some(bold_font) = world
                .get_resource::<AssetServer>()
                .map(|assets| assets.load(Theme::font_main()))
            else {
                return;
            };
            for ent in [note_text_entity, hz_text_entity] {
                if let Some(mut tf) = world.get_mut::<TextFont>(ent) {
                    tf.font = bevy::text::FontSource::Handle(bold_font.clone());
                }
            }
        });
    }
}

fn spawn_pitch_header_row(card: &mut ChildSpawnerCommands) -> (Entity, Entity) {
    let mut note_ent = Entity::PLACEHOLDER;
    let mut hz_ent = Entity::PLACEHOLDER;

    card.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: Val::Px(HEADER_COL_GAP_PX),
            width: Val::Px(PITCH_ROW_WIDTH_PX),
            ..default()
        },
        Pickable::IGNORE,
        FocusPolicy::Pass,
    ))
    .with_children(|row| {
        row.spawn((
            Node {
                width: Val::Px(NOTE_BADGE_WIDTH_PX),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::vertical(Val::Px(NOTE_BADGE_PAD_Y_PX)),
                border: UiRect::ZERO,
                border_radius: BorderRadius::all(Val::Px(STRIP_RADIUS_PX)),
                flex_shrink: 0.0,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(NOTE_BADGE_BG_IDLE),
            crate::ui::theme::FixedThemeSurface,
            NoteToFreqBadgeBg,
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ))
        .with_children(|pill| {
            note_ent = pill
                .spawn((
                    Text::new("A4"),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(NOTE_FONT_SIZE_PX),
                        ..default()
                    },
                    TextLayout::no_wrap(),
                    TextColor(NOTE_TEXT_COLOR_IDLE),
                    crate::ui::theme::FixedThemeSurface,
                    crate::ui::widgets::node::NodeDisplayText,
                    NoteToFreqDisplayText,
                    Pickable::IGNORE,
                    FocusPolicy::Pass,
                ))
                .id();
        });

        let arrow_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
            row,
            crate::ui::widgets::svg_icons::SvgIconKind::ArrowRight,
            ARROW_ICON_SIZE_PX,
            ARROW_ICON_COLOR,
        );
        row.commands()
            .entity(arrow_ent)
            .insert(crate::ui::theme::FixedThemeSurface);

        hz_ent = row
            .spawn((
                Node {
                    width: Val::Px(HZ_READOUT_WIDTH_PX),
                    flex_shrink: 0.0,
                    overflow: Overflow::clip(),
                    ..default()
                },
                Text::new("440.0 Hz"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(HZ_FONT_SIZE_PX),
                    ..default()
                },
                TextLayout::new(Justify::Right, LineBreak::NoWrap),
                TextColor(HZ_TEXT_COLOR),
                crate::ui::theme::FixedThemeSurface,
                NoteToFreqHzText,
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ))
            .id();
    });

    (note_ent, hz_ent)
}

fn spawn_chromatic_key_strip(card: &mut ChildSpawnerCommands) {
    const WHITE_SEMITONES: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
    // Exact horizontal centers (px from left of keybed) for C#, D#, F#, G#, A# over 7 white keys
    const SHARP_SPECS: [(u8, f32); 5] = [(1, 15.2), (3, 34.2), (6, 72.2), (8, 91.2), (10, 110.2)];

    card.spawn((
        Node {
            position_type: PositionType::Relative,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::FlexStart,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: Val::Px(WHITE_KEY_GAP_PX),
            width: Val::Px(PITCH_ROW_WIDTH_PX),
            height: Val::Px(STRIP_HEIGHT_PX),
            padding: UiRect::all(Val::Px(STRIP_PAD_PX)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(STRIP_RADIUS_PX)),
            ..default()
        },
        BackgroundColor(STRIP_BG),
        BorderColor::from(Color::srgb(0.20, 0.23, 0.30)),
        crate::ui::theme::FixedThemeSurface,
        Pickable::IGNORE,
        FocusPolicy::Pass,
    ))
    .with_children(|strip| {
        // 7 interactive ivory white piano keys (C4..B4)
        for semitone in WHITE_SEMITONES {
            let idle_bg = if semitone == DEFAULT_IDLE_MIDI_NOTE % SEMITONES_PER_OCTAVE {
                KEY_LATCHED_BG
            } else {
                KEY_NATURAL_IDLE_BG
            };
            strip.spawn((
                vut::Button,
                Node {
                    width: Val::Px(WHITE_KEY_WIDTH_PX),
                    height: Val::Px(WHITE_KEY_HEIGHT_PX),
                    border_radius: BorderRadius::bottom(Val::Px(KEY_RADIUS_PX)),
                    ..default()
                },
                BackgroundColor(idle_bg),
                crate::ui::theme::FixedThemeSurface,
                NoteToFreqKeyBar { semitone },
                vut::Interaction::None,
                FocusPolicy::Block,
            ));
        }

        // 5 recessed interactive ebony sharp keys overlaid at authentic piano spacing
        for (semitone, left_px) in SHARP_SPECS {
            strip.spawn((
                vut::Button,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(left_px),
                    top: Val::Px(STRIP_PAD_PX),
                    width: Val::Px(BLACK_KEY_WIDTH_PX),
                    height: Val::Px(BLACK_KEY_HEIGHT_PX),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::bottom(Val::Px(KEY_RADIUS_PX)),
                    ..default()
                },
                BackgroundColor(KEY_SHARP_IDLE_BG),
                BorderColor::from(Color::srgb(0.05, 0.06, 0.08)),
                crate::ui::theme::FixedThemeSurface,
                NoteToFreqKeyBar { semitone },
                vut::Interaction::None,
                FocusPolicy::Block,
            ));
        }
    });

    // Self-explanatory micro-caption clarifying MIDI-to-CV pitch (Hz) + Gate conversion & audition strip
    card.spawn((
        Text::new(CAPTION_LABEL),
        TextFont {
            font_size: bevy::text::FontSize::Px(CAPTION_FONT_SIZE_PX),
            ..default()
        },
        TextLayout::no_wrap(),
        TextColor(CAPTION_TEXT_COLOR),
        crate::ui::theme::FixedThemeSurface,
        Pickable::IGNORE,
        FocusPolicy::Pass,
    ));
}

/// Dispatches live MIDI NoteOn/NoteOff into `Note to Freq` when a user taps its mini piano keys.
pub fn handle_note_to_freq_key_audition(
    mut audition: ResMut<NoteToFreqAuditionState>,
    keys_q: Query<(Entity, &vut::Interaction, &NoteToFreqKeyBar)>,
    changed_q: Query<(), (Changed<vut::Interaction>, With<NoteToFreqKeyBar>)>,
    (mouse_btn, touches): (Option<Res<ButtonInput<MouseButton>>>, Option<Res<Touches>>),
    (node_id_q, parent_q): (Query<&crate::audio::graph::NodeId>, Query<&ChildOf>),
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
) {
    if audition.active_key.is_none() && changed_q.is_empty() {
        return;
    }
    let pointer_released = mouse_btn
        .as_deref()
        .is_none_or(|m| !m.pressed(MouseButton::Left))
        && touches.as_deref().is_none_or(|t| t.iter().next().is_none());

    // Prefer sharp keys (spawned later, higher semitones checked when pressed)
    let mut newly_pressed: Option<(Entity, crate::audio::graph::NodeId, u8)> = None;
    if !pointer_released {
        for (ent, inter, key) in &keys_q {
            if *inter == vut::Interaction::Pressed
                && let Some(nid) = crate::ui::widgets::find_node_id(ent, &node_id_q, &parent_q)
            {
                let note = AUDITION_BASE_MIDI_NOTE + key.semitone;
                if newly_pressed.is_none() || is_sharp_semitone(key.semitone) {
                    newly_pressed = Some((ent, nid, note));
                }
            }
        }
    }

    if newly_pressed == audition.active_key {
        return;
    }

    if let Some((_, prev_nid, prev_note)) = audition.active_key.take()
        && let Some(ref be) = backend
        && let Err(err) =
            be.command_sender
                .send(crate::audio::backend::AudioCommand::SendNodeMessage(
                    prev_nid.into(),
                    audio_engine::graph::GraphMessage::MidiEvent(vec![
                        audio_engine::events::TimedMidiEvent {
                            timing: 0,
                            event: audio_engine::events::MidiEvent::NoteOff {
                                channel: 0,
                                note: prev_note,
                                velocity: 0.0,
                            },
                        },
                    ]),
                ))
    {
        warn!("Failed sending NoteOff to NoteToFreq {prev_nid:?}: {err:?}");
    }

    if let Some((ent, nid, note)) = newly_pressed {
        audition.active_key = Some((ent, nid, note));
        audition.last_auditioned_note = Some(note);
        if let Some(ref be) = backend
            && let Err(err) =
                be.command_sender
                    .send(crate::audio::backend::AudioCommand::SendNodeMessage(
                        nid.into(),
                        audio_engine::graph::GraphMessage::MidiEvent(vec![
                            audio_engine::events::TimedMidiEvent {
                                timing: 0,
                                event: audio_engine::events::MidiEvent::NoteOn {
                                    channel: 0,
                                    note,
                                    velocity: AUDITION_VELOCITY,
                                },
                            },
                        ]),
                    ))
        {
            warn!("Failed sending NoteOn to NoteToFreq {nid:?}: {err:?}");
        }
    }
}

type AddedPitchDisplayFilter = Or<(
    Added<NoteToFreqDisplayText>,
    Added<NoteToFreqHzText>,
    Added<NoteToFreqKeyBar>,
    Added<NoteToFreqBadgeBg>,
)>;

type SequencerPitchSources<'w> = (
    Option<Res<'w, crate::audio::music::Transport>>,
    Option<Res<'w, crate::audio::graph::AudioGraph>>,
    Option<Res<'w, crate::core::state::TonaRackState>>,
);

/// Resolves the live MIDI note currently triggered by a playing `Universal Sequencer` wired into
/// any `Note to Freq` node, if present.
fn resolve_live_sequenced_note(
    transport: Option<&crate::audio::music::Transport>,
    graph: Option<&crate::audio::graph::AudioGraph>,
    state: Option<&crate::core::state::TonaRackState>,
) -> Option<(u8, bool)> {
    let (tr, gr, st) = (transport?, graph?, state?);
    if !tr.is_playing {
        return None;
    }
    for wire in &gr.wires {
        let is_n2f_target = st
            .nodes
            .get(&wire.target_node.0)
            .is_some_and(|nd| nd.state.module_name() == "Note to Freq");
        if !is_n2f_target {
            continue;
        }
        let Some(src_nd) = st.nodes.get(&wire.source_node.0) else {
            continue;
        };
        let Some(seq) = src_nd
            .state
            .as_any()
            .downcast_ref::<audio_engine::data_model::SequencerState>()
        else {
            continue;
        };
        let Some(row) =
            crate::modules::universal_sequencer::ports::extract_compact_track_row_from_pin(
                &wire.source_pin,
            )
        else {
            continue;
        };
        let track_idx =
            crate::modules::universal_sequencer::resolve_sequencer_track_index(seq, row);
        let Some(track) = seq.sequencer_data.tracks.get(track_idx) else {
            continue;
        };
        if track.muted {
            continue;
        }
        let Some(pattern) = track.patterns.get(seq.current_pattern_index) else {
            continue;
        };
        let pat_len = pattern.length.max(1);
        let step_in_pat = (tr.current_step % pat_len) as f32;
        if let Some(hit) = pattern
            .active_notes()
            .iter()
            .find(|n| n.trigger && (n.step - step_in_pat).abs() < 0.5)
        {
            return Some((hit.note, true));
        }
        let mut best: Option<(f32, u8)> = None;
        for n in pattern.active_notes() {
            if n.trigger && n.step <= step_in_pat && best.is_none_or(|(s, _)| n.step > s) {
                best = Some((n.step, n.note));
            }
        }
        if let Some((_, p)) = best {
            return Some((p, false));
        }
    }
    None
}

type PitchDisplayTextQueries<'w, 's> = (
    Query<'w, 's, &'static mut Text, (With<NoteToFreqDisplayText>, Without<NoteToFreqHzText>)>,
    Query<'w, 's, &'static mut Text, (With<NoteToFreqHzText>, Without<NoteToFreqDisplayText>)>,
);

type PitchInputSources<'w> = (
    Option<Res<'w, crate::modules::keyboard_input::logic::KeyboardMidiMap>>,
    Option<Res<'w, NoteToFreqAuditionState>>,
);

/// Updates `NoteToFreqDisplayText`, `NoteToFreqHzText`, and the 12-key chromatic octave strip.
pub fn update_note_to_freq_display(
    (midi_map, audition): PitchInputSources,
    (transport, audio_graph, tonarack_state): SequencerPitchSources,
    added_widgets: Query<(), AddedPitchDisplayFilter>,
    (mut note_texts, mut hz_texts): PitchDisplayTextQueries,
    mut key_bars: Query<(&NoteToFreqKeyBar, &mut BackgroundColor), Without<NoteToFreqBadgeBg>>,
    mut badge_bgs: Query<
        &mut BackgroundColor,
        (With<NoteToFreqBadgeBg>, Without<NoteToFreqKeyBar>),
    >,
    mut last_step: Local<Option<Option<usize>>>,
) {
    if note_texts.is_empty() && hz_texts.is_empty() && key_bars.is_empty() && badge_bgs.is_empty() {
        return;
    }
    let cur_step = transport
        .as_deref()
        .filter(|t| t.is_playing)
        .map(|t| t.current_step);
    let step_changed = *last_step != Some(cur_step);
    let map_changed = midi_map.as_ref().is_some_and(DetectChanges::is_changed)
        || audition.as_ref().is_some_and(DetectChanges::is_changed);
    if !map_changed && !step_changed && added_widgets.is_empty() {
        return;
    }
    *last_step = Some(cur_step);

    let direct_audition = audition
        .as_deref()
        .and_then(|a| a.active_key.map(|(_, _, n)| n));
    let active_held_note: Option<u8> = direct_audition.or_else(|| {
        midi_map.as_deref().and_then(|m| {
            let is_gate_active =
                !m.active_key_notes.is_empty() || (m.hold_latch && !m.latched_notes.is_empty());
            if is_gate_active {
                m.last_active_note
                    .or_else(|| m.active_key_notes.values().flatten().copied().next())
                    .or_else(|| m.latched_notes.last().copied())
            } else {
                None
            }
        })
    });

    let seq_note = if active_held_note.is_none() {
        resolve_live_sequenced_note(
            transport.as_deref(),
            audio_graph.as_deref(),
            tonarack_state.as_deref(),
        )
    } else {
        None
    };

    let (readout_note, is_gated) = if let Some(held) = active_held_note {
        (held, true)
    } else if let Some((sn, gated)) = seq_note {
        (sn, gated)
    } else {
        (
            audition
                .as_deref()
                .and_then(|a| a.last_auditioned_note)
                .or_else(|| midi_map.as_deref().and_then(|m| m.last_active_note))
                .unwrap_or(DEFAULT_IDLE_MIDI_NOTE),
            false,
        )
    };

    let semitone = readout_note % SEMITONES_PER_OCTAVE;
    let note_name = MIDI_NOTE_NAMES[semitone as usize];
    let octave = (i32::from(readout_note) / i32::from(SEMITONES_PER_OCTAVE)) - 1;
    let raw_freq = audio_engine::fast_math::midi_note_to_freq(readout_note);
    let freq = if raw_freq.is_finite() {
        raw_freq
    } else {
        440.0
    };
    let note_label = format!("{note_name}{octave}");
    let hz_label = format!("{freq:.1} Hz");

    for mut text in &mut note_texts {
        if text.0 != note_label {
            text.0.clone_from(&note_label);
        }
    }
    for mut text in &mut hz_texts {
        if text.0 != hz_label {
            text.0.clone_from(&hz_label);
        }
    }

    let badge_color = if is_gated {
        NOTE_BADGE_BG_GATE
    } else {
        NOTE_BADGE_BG_IDLE
    };
    for mut bg in &mut badge_bgs {
        if bg.0 != badge_color {
            bg.0 = badge_color;
        }
    }

    for (key, mut bg) in &mut key_bars {
        let target_bg = if key.semitone == semitone {
            if is_gated {
                KEY_ACTIVE_BG
            } else {
                KEY_LATCHED_BG
            }
        } else if is_sharp_semitone(key.semitone) {
            KEY_SHARP_IDLE_BG
        } else {
            KEY_NATURAL_IDLE_BG
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_to_freq_highlights_latched_and_active_semitone() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(crate::modules::keyboard_input::logic::KeyboardMidiMap::default())
            .add_systems(Update, update_note_to_freq_display);

        let note_txt = app
            .world_mut()
            .spawn((NoteToFreqDisplayText, Text::new("A4")))
            .id();
        let hz_txt = app
            .world_mut()
            .spawn((NoteToFreqHzText, Text::new("440.0 Hz")))
            .id();
        let badge = app
            .world_mut()
            .spawn((NoteToFreqBadgeBg, BackgroundColor(NOTE_BADGE_BG_IDLE)))
            .id();
        let d_key = app
            .world_mut()
            .spawn((
                NoteToFreqKeyBar { semitone: 2 },
                BackgroundColor(KEY_NATURAL_IDLE_BG),
            ))
            .id();

        // Latch MIDI note 62 (D4 -> 293.7 Hz, semitone 2).
        app.world_mut()
            .resource_mut::<crate::modules::keyboard_input::logic::KeyboardMidiMap>()
            .last_active_note = Some(62);
        app.update();

        assert_eq!(app.world().get::<Text>(note_txt).expect("note").0, "D4");
        assert_eq!(app.world().get::<Text>(hz_txt).expect("hz").0, "293.7 Hz");
        assert_eq!(
            app.world().get::<BackgroundColor>(badge).expect("badge").0,
            NOTE_BADGE_BG_IDLE
        );
        assert_eq!(
            app.world().get::<BackgroundColor>(d_key).expect("d_key").0,
            KEY_LATCHED_BG
        );
    }
}
