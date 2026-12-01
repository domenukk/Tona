use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::Interaction;

use crate::widgets::piano_roll::types::{
    CcLanesContainer, MpeLaneMarker, MpePitchBendStalkView, MpePressureStalkView,
    MpeSlideStalkView, NoteView, NotesContainer, PianoKeysContent, PianoRollContainer,
    PianoRollContent, PianoRollNote, PianoRollState, VelocityStalkView, VelocityStalksContent,
};

/// Half-range offset to convert Bevy 0.20 center-origin `[-0.5, +0.5]` cursor coordinates into `[0.0, 1.0]`.
const CURSOR_CENTER_OFFSET: f32 = 0.5;
/// Default horizontal zoom in pixels per beat when state zoom is non-positive.
const DEFAULT_ZOOM_X_PX: f32 = 100.0;
/// Default vertical zoom in pixels per semitone row when state zoom is non-positive.
const DEFAULT_ZOOM_Y_PX: f32 = 20.0;
/// Highest valid MIDI pitch (`0..=127`).
const MAX_MIDI_NOTE_F32: f32 = 127.0;
/// Default duration (in beats) for newly created notes.
const DEFAULT_NEW_NOTE_DURATION_BEATS: f64 = 1.0;
/// Tolerance (in beats) when matching a spawned note by `(pitch, start_beat, duration)` on right-click delete.
const NOTE_MATCH_EPSILON_BEATS: f64 = 1e-6;

/// Converts Bevy 0.20 center-origin `[-0.5, +0.5]` cursor coordinates into top-to-bottom `[0.0, 1.0]` UV space.
#[must_use]
pub const fn normalized_cursor_to_top_left_uv(pos: Vec2) -> Vec2 {
    Vec2::new(
        (pos.x + CURSOR_CENTER_OFFSET).clamp(0.0, 1.0),
        (pos.y + CURSOR_CENTER_OFFSET).clamp(0.0, 1.0),
    )
}

/// Maps a center-origin normalized cursor position and logical grid size onto `(start_beat, midi_pitch)`.
#[must_use]
pub fn cursor_to_note_placement(
    norm_pos: Vec2,
    logical_size: Vec2,
    zoom_x: f32,
    zoom_y: f32,
) -> (f64, u8) {
    let uv = normalized_cursor_to_top_left_uv(norm_pos);
    let effective_zoom_x = if zoom_x <= 0.0 {
        DEFAULT_ZOOM_X_PX
    } else {
        zoom_x
    };
    let effective_zoom_y = if zoom_y <= 0.0 {
        DEFAULT_ZOOM_Y_PX
    } else {
        zoom_y
    };
    let local_x = uv.x * logical_size.x.max(0.0);
    let local_y = uv.y * logical_size.y.max(0.0);
    let start_beat = f64::from(local_x / effective_zoom_x);
    let note_y = local_y / effective_zoom_y;
    let note_pitch = (MAX_MIDI_NOTE_F32 - note_y).clamp(0.0, MAX_MIDI_NOTE_F32) as u8;
    (start_beat, note_pitch)
}

pub fn spawn_left_column(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            Node {
                width: Val::Px(60.0),
                height: Val::Percent(100.0),
                overflow: Overflow::clip(),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(Color::srgba(0.15, 0.15, 0.15, 1.0)),
        ))
        .with_children(|keys_container| {
            keys_container
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(-1180.0),
                        width: Val::Percent(100.0),
                        height: Val::Px(2560.0),
                        ..default()
                    },
                    PianoKeysContent,
                ))
                .with_children(|keys| {
                    for note in (52_u8..=75_u8).rev() {
                        let semitone = note % 12;
                        let is_black = matches!(semitone, 1 | 3 | 6 | 8 | 10);
                        let key_bg = if is_black {
                            Color::srgb(0.14, 0.14, 0.16)
                        } else {
                            Color::srgb(0.82, 0.82, 0.84)
                        };
                        let mut key_cmd = keys.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                top: Val::Px(f32::from(127 - note) * 20.0),
                                left: Val::Px(0.0),
                                width: Val::Percent(if is_black { 68.0 } else { 100.0 }),
                                height: Val::Px(19.0),
                                align_items: AlignItems::Center,
                                padding: UiRect::left(Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(key_bg),
                        ));
                        if semitone == 0 {
                            let octave = (i32::from(note) / 12) - 1;
                            key_cmd.with_children(|k| {
                                k.spawn((
                                    Text::new(format!("C{octave}")),
                                    TextFont {
                                        font_size: bevy::text::FontSize::Px(10.0),
                                        ..default()
                                    },
                                    TextColor(Color::srgb(0.1, 0.1, 0.1)),
                                ));
                            });
                        }
                    }
                });
        });
}

fn spawn_notes_grid(right_col_builder: &mut ChildSpawnerCommands, piano_roll_container_id: Entity) {
    right_col_builder.spawn((
        Node {
            width: Val::Percent(100.0),
            flex_grow: 0.7,
            overflow: Overflow::clip(),
            ..default()
        },
    ))
    .with_children(|grid_container| {
        let mut content = grid_container.spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(-1180.0),
                width: Val::Px(5000.0), // Large width
                height: Val::Px(2560.0), // 128 notes * 20px
                ..default()
            },
            PianoRollContent,
            Interaction::default(),
            bevy::ui::RelativeCursorPosition::default(),
        ));

        content.observe(move |trigger: On<PointerClick>,
            query: Query<(&bevy::ui::RelativeCursorPosition, &ComputedNode)>,
            mut commands: Commands| {
            if trigger.event().button == bevy::prelude::PointerButton::Primary
                && let Ok((rel_pos, node)) = query.get(trigger.entity)
                && let Some(norm_pos) = rel_pos.normalized
            {
                let logical_size = node.size() * node.inverse_scale_factor();
                commands.queue(move |world: &mut World| {
                    if let Some(mut state) = world.get_mut::<PianoRollState>(piano_roll_container_id) {
                        let (start_beat, note_pitch) = cursor_to_note_placement(
                            norm_pos,
                            logical_size,
                            state.zoom_x,
                            state.zoom_y,
                        );

                        state.notes.push(PianoRollNote {
                            note: note_pitch,
                            start_beat,
                            duration_beats: DEFAULT_NEW_NOTE_DURATION_BEATS,
                            ..Default::default()
                        });
                    }
                });
            }
        });

        content.with_children(|notes_builder| {
            notes_builder.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                NotesContainer,
            )).with_children(|container| {
                let default_state = PianoRollState::default();
                for (i, note) in default_state.notes.iter().enumerate() {
                    let note_pitch = note.note;
                    let note_start_beat = note.start_beat;
                    let note_duration = note.duration_beats;
                    container.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(note.start_beat as f32 * DEFAULT_ZOOM_X_PX),
                            top: Val::Px(f32::from(127 - note.note) * DEFAULT_ZOOM_Y_PX),
                            width: Val::Px(note.duration_beats as f32 * DEFAULT_ZOOM_X_PX),
                            height: Val::Px(DEFAULT_ZOOM_Y_PX),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.2, 0.6, 0.9, 1.0)),
                        Interaction::default(),
                        NoteView { index: i },
                    ))
                    .observe(move |trigger: On<PointerClick>, mut commands: Commands, mut q_state: Query<&mut PianoRollState>| {
                        if trigger.event().button == bevy::prelude::PointerButton::Secondary
                            && let Ok(mut state) = q_state.get_mut(piano_roll_container_id)
                        {
                            if let Some(pos) = state.notes.iter().position(|n| {
                                n.note == note_pitch
                                    && (n.start_beat - note_start_beat).abs()
                                        <= NOTE_MATCH_EPSILON_BEATS
                                    && (n.duration_beats - note_duration).abs()
                                        <= NOTE_MATCH_EPSILON_BEATS
                            }) {
                                state.notes.remove(pos);
                            }
                            commands.entity(trigger.entity).try_despawn();
                        }
                    })
                    .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut PianoRollState>| {
                        if let Ok(mut state) = q_state.get_mut(piano_roll_container_id) {
                            let zoom_x = if state.zoom_x <= 0.0 {
                                DEFAULT_ZOOM_X_PX
                            } else {
                                state.zoom_x
                            };
                            let zoom_y = state.zoom_y;
                            if let Some(n) = state.notes.get_mut(i) {
                                n.start_beat += f64::from(trigger.delta.x / zoom_x);
                                n.start_beat = n.start_beat.max(0.0);
                                n.note = calculate_drag_pitch(n.note, trigger.delta.y, zoom_y);
                            }
                        }
                    });
                }
            });
        });
    });
}

/// Calculates pitch transposition based on vertical mouse drag delta.
///
/// Moving mouse up (negative `delta_y`) increases note pitch; moving down (positive `delta_y`) decreases note pitch.
/// Pitch is clamped to valid MIDI range 0..=127.
#[must_use]
pub fn calculate_drag_pitch(current_note: u8, delta_y: f32, zoom_y: f32) -> u8 {
    let effective_zoom = if zoom_y <= 0.0 {
        DEFAULT_ZOOM_Y_PX
    } else {
        zoom_y
    };
    let pitch_delta = -delta_y / effective_zoom;
    let new_note = (f32::from(current_note) + pitch_delta).round();
    new_note.clamp(0.0, MAX_MIDI_NOTE_F32) as u8
}

fn spawn_velocity_lane(
    lanes_container: &mut ChildSpawnerCommands,
    default_state: &PianoRollState,
    piano_roll_container_id: Entity,
) {
    lanes_container
        .spawn((Node {
            width: Val::Percent(100.0),
            height: Val::Px(40.0),
            ..default()
        },))
        .with_children(|vel_lane| {
            let mut content = vel_lane.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(5000.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                VelocityStalksContent,
            ));
            content.with_children(|stalks_builder| {
                for (i, note) in default_state.notes.iter().enumerate() {
                    stalks_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(note.start_beat as f32 * default_state.zoom_x),
                        bottom: Val::Px(0.0),
                        width: Val::Px(10.0),
                        height: Val::Percent(note.velocity * 100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.2, 0.6, 0.9, 1.0)),
                    Interaction::default(),
                    VelocityStalkView { index: i },
                ))
                .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut PianoRollState>| {
                    if let Ok(mut state) = q_state.get_mut(piano_roll_container_id)
                        && let Some(n) = state.notes.get_mut(i)
                    {
                        n.velocity -= trigger.delta.y / 100.0;
                        n.velocity = n.velocity.clamp(0.0, 1.0);
                    }
                });
                }
            });
        });
}

fn spawn_probability_lane(
    lanes_container: &mut ChildSpawnerCommands,
    default_state: &PianoRollState,
) {
    lanes_container
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(30.0),
                border: UiRect::top(Val::Px(1.0)),
                ..default()
            },
            BorderColor::all(Color::srgba(0.3, 0.3, 0.3, 1.0)),
        ))
        .with_children(|prob_lane| {
            prob_lane.spawn((
                Text::new("Probability"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(10.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            for note in &default_state.notes {
                prob_lane.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(note.start_beat as f32 * default_state.zoom_x),
                        bottom: Val::Px(0.0),
                        width: Val::Px(10.0),
                        height: Val::Percent(note.probability * 100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.8, 0.2, 0.8, 1.0)),
                ));
            }
        });
}

fn spawn_ratchet_lane(lanes_container: &mut ChildSpawnerCommands, default_state: &PianoRollState) {
    lanes_container
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(30.0),
                border: UiRect::top(Val::Px(1.0)),
                ..default()
            },
            BorderColor::all(Color::srgba(0.3, 0.3, 0.3, 1.0)),
        ))
        .with_children(|ratch_lane| {
            ratch_lane.spawn((
                Text::new("Ratchet"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(10.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            for note in &default_state.notes {
                ratch_lane.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(note.start_beat as f32 * default_state.zoom_x),
                        bottom: Val::Px(0.0),
                        width: Val::Px(10.0),
                        height: Val::Percent(f32::from(note.ratchet_count) * 25.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.9, 0.5, 0.1, 1.0)),
                ));
            }
        });
}

fn spawn_mpe_pressure_lane(
    lanes_container: &mut ChildSpawnerCommands,
    default_state: &PianoRollState,
    piano_roll_container_id: Entity,
) {
    lanes_container
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(40.0),
                border: UiRect::top(Val::Px(1.0)),
                display: if default_state.mpe_enabled {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BorderColor::all(Color::srgba(0.3, 0.3, 0.3, 1.0)),
            MpeLaneMarker,
        ))
        .with_children(|lane| {
            lane.spawn((
                Text::new("MPE Pressure"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(10.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            let mut content = lane.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(5000.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                VelocityStalksContent,
            ));
            content.with_children(|stalks_builder| {
                for (i, note) in default_state.notes.iter().enumerate() {
                    stalks_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(note.start_beat as f32 * default_state.zoom_x),
                        bottom: Val::Px(0.0),
                        width: Val::Px(10.0),
                        height: Val::Percent(note.pressure * 100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.8, 0.8, 0.8, 1.0)),
                    Interaction::default(),
                    MpePressureStalkView { index: i },
                ))
                .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut PianoRollState>| {
                    if let Ok(mut state) = q_state.get_mut(piano_roll_container_id)
                        && let Some(n) = state.notes.get_mut(i)
                    {
                        n.pressure -= trigger.delta.y / 100.0;
                        n.pressure = n.pressure.clamp(0.0, 1.0);
                    }
                });
                }
            });
        });
}

fn spawn_mpe_slide_lane(
    lanes_container: &mut ChildSpawnerCommands,
    default_state: &PianoRollState,
    piano_roll_container_id: Entity,
) {
    lanes_container
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(40.0),
                border: UiRect::top(Val::Px(1.0)),
                display: if default_state.mpe_enabled {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BorderColor::all(Color::srgba(0.3, 0.3, 0.3, 1.0)),
            MpeLaneMarker,
        ))
        .with_children(|lane| {
            lane.spawn((
                Text::new("MPE Slide"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(10.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            let mut content = lane.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(5000.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                VelocityStalksContent,
            ));
            content.with_children(|stalks_builder| {
                for (i, note) in default_state.notes.iter().enumerate() {
                    stalks_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(note.start_beat as f32 * default_state.zoom_x),
                        bottom: Val::Px(0.0),
                        width: Val::Px(10.0),
                        height: Val::Percent(note.slide * 100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.0, 1.0, 1.0, 1.0)),
                    Interaction::default(),
                    MpeSlideStalkView { index: i },
                ))
                .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut PianoRollState>| {
                    if let Ok(mut state) = q_state.get_mut(piano_roll_container_id)
                        && let Some(n) = state.notes.get_mut(i)
                    {
                        n.slide -= trigger.delta.y / 100.0;
                        n.slide = n.slide.clamp(0.0, 1.0);
                    }
                });
                }
            });
        });
}

fn spawn_mpe_pitch_bend_lane(
    lanes_container: &mut ChildSpawnerCommands,
    default_state: &PianoRollState,
    piano_roll_container_id: Entity,
) {
    lanes_container
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(40.0),
                border: UiRect::top(Val::Px(1.0)),
                display: if default_state.mpe_enabled {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BorderColor::all(Color::srgba(0.3, 0.3, 0.3, 1.0)),
            MpeLaneMarker,
        ))
        .with_children(|lane| {
            lane.spawn((
                Text::new("MPE Pitch Bend"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(10.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            let mut content = lane.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(5000.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                VelocityStalksContent,
            ));
            content.with_children(|stalks_builder| {
                for (i, note) in default_state.notes.iter().enumerate() {
                    stalks_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(note.start_beat as f32 * default_state.zoom_x),
                        bottom: Val::Px(20.0), // center it since pitch bend is bipolar
                        width: Val::Px(10.0),
                        height: Val::Px(note.pitch_bend * 20.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(1.0, 0.5, 0.0, 1.0)),
                    Interaction::default(),
                    MpePitchBendStalkView { index: i },
                ))
                .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut PianoRollState>| {
                    if let Ok(mut state) = q_state.get_mut(piano_roll_container_id)
                        && let Some(n) = state.notes.get_mut(i)
                    {
                        n.pitch_bend -= trigger.delta.y / 20.0;
                        n.pitch_bend = n.pitch_bend.clamp(-1.0, 1.0);
                    }
                });
                }
            });
        });
}

pub fn spawn_right_column(parent: &mut ChildSpawnerCommands) -> Entity {
    let mut right_col = parent.spawn((
        Node {
            flex_grow: 1.0,
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            ..default()
        },
        Interaction::default(),
        PianoRollState::default(),
        PianoRollContainer,
    ));

    let piano_roll_container_id = right_col.id();

    right_col.with_children(|right_col_builder| {
        spawn_notes_grid(right_col_builder, piano_roll_container_id);

        right_col_builder
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 0.3,
                    flex_direction: FlexDirection::Column,
                    border: UiRect::top(Val::Px(1.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BorderColor::all(Color::BLACK),
                BackgroundColor(Color::srgba(0.1, 0.1, 0.1, 1.0)),
            ))
            .with_children(|lanes_container| {
                let default_state = PianoRollState::default();

                spawn_velocity_lane(lanes_container, &default_state, piano_roll_container_id);
                spawn_probability_lane(lanes_container, &default_state);
                spawn_ratchet_lane(lanes_container, &default_state);
                spawn_mpe_pressure_lane(lanes_container, &default_state, piano_roll_container_id);
                spawn_mpe_slide_lane(lanes_container, &default_state, piano_roll_container_id);
                spawn_mpe_pitch_bend_lane(lanes_container, &default_state, piano_roll_container_id);

                // CC Lanes Container
                lanes_container.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Column,
                        border: UiRect::top(Val::Px(1.0)),
                        ..default()
                    },
                    BorderColor::all(Color::srgba(0.3, 0.3, 0.3, 1.0)),
                    CcLanesContainer,
                ));
            });
    });

    piano_roll_container_id
}
