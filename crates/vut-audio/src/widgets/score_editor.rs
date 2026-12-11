use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    Interaction,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// Clef used for rendering the score.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect, Default)]
pub enum ScoreClef {
    #[default]
    Treble,
    Bass,
}

/// Default velocity for newly created notes (matches `NoteEvent::default()`).
const DEFAULT_NOTE_VELOCITY: f32 = 0.8;

/// Represents a note or rest in the score editor.
#[derive(Debug, Clone, PartialEq, Reflect)]
#[reflect(Default)]
pub struct ScoreNote {
    /// MIDI pitch of the note.
    pub pitch: u8,
    /// Start time of the note in beats.
    pub start_beat: f64,
    /// Duration of the note in beats.
    pub duration_beats: f64,
    /// Note velocity (0.0 to 1.0).
    pub velocity: f32,
    /// Whether this is a rest instead of a note.
    pub is_rest: bool,
}

impl Default for ScoreNote {
    fn default() -> Self {
        Self {
            pitch: 60,
            start_beat: 0.0,
            duration_beats: 1.0,
            velocity: DEFAULT_NOTE_VELOCITY,
            is_rest: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub struct TimeSignature {
    pub numerator: u32,
    pub denominator: u32,
}

impl Default for TimeSignature {
    fn default() -> Self {
        Self {
            numerator: 4,
            denominator: 4,
        }
    }
}

/// State for the score editor widget.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct ScoreEditorState {
    /// List of notes in the score.
    pub notes: Vec<ScoreNote>,
    /// Horizontal zoom level (pixels per beat).
    pub zoom_x: f32,
    /// Current scroll offset.
    pub offset: Vec2,
    /// Active clef for display.
    pub clef: ScoreClef,
    /// Time signature for rendering.
    pub time_signature: TimeSignature,
}

impl Default for ScoreEditorState {
    fn default() -> Self {
        Self {
            notes: vec![
                ScoreNote {
                    pitch: 60, // Middle C
                    start_beat: 0.0,
                    duration_beats: 1.0,
                    velocity: DEFAULT_NOTE_VELOCITY,
                    is_rest: false,
                },
                ScoreNote {
                    pitch: 64, // E4
                    start_beat: 1.0,
                    duration_beats: 1.0,
                    velocity: DEFAULT_NOTE_VELOCITY,
                    is_rest: false,
                },
                ScoreNote {
                    pitch: 67, // G4
                    start_beat: 2.0,
                    duration_beats: 1.0,
                    velocity: DEFAULT_NOTE_VELOCITY,
                    is_rest: false,
                },
                ScoreNote {
                    pitch: 72, // C5
                    start_beat: 3.0,
                    duration_beats: 2.0,
                    velocity: DEFAULT_NOTE_VELOCITY,
                    is_rest: false,
                },
                ScoreNote {
                    pitch: 0,
                    start_beat: 5.0,
                    duration_beats: 1.0,
                    velocity: DEFAULT_NOTE_VELOCITY,
                    is_rest: true,
                },
            ],
            zoom_x: 100.0, // pixels per beat
            offset: Vec2::ZERO,
            clef: ScoreClef::Treble,
            time_signature: TimeSignature::default(),
        }
    }
}

/// Marker component for the content area of the score editor.
#[derive(Component, Debug)]
pub struct ScoreEditorContent;

/// Marker component for the container of the score editor.
#[derive(Component, Debug)]
pub struct ScoreEditorContainer;

/// Marker component for a rendered note view.
#[derive(Component, Debug)]
pub struct NoteView {
    /// Index of the note in the state.
    pub index: usize,
}

/// A widget for editing musical scores.
#[derive(Debug)]
pub struct ScoreEditor {
    /// Style modifier for the score editor.
    pub modifier: Modifier,
}

impl ScoreEditor {
    /// Creates a new `ScoreEditor`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl Default for ScoreEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for ScoreEditor {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

const STAFF_LINE_HEIGHT: f32 = 2.0;
const STAFF_SPACE_HEIGHT: f32 = 10.0; // Distance between lines
const NOTE_HEAD_HEIGHT: f32 = 10.0; // Matches staff space
const NOTE_HEAD_WIDTH: f32 = 14.0;
const MIDDLE_C_Y: f32 = 150.0; // Baseline Y position for Middle C in Treble clef

/// Maps diatonic scale degrees (0..6) to chromatic semitone offsets within an octave.
const DIATONIC_TO_CHROMATIC: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];

/// Calculate the vertical position of a note based on its pitch and clef.
fn calculate_note_y(pitch: u8, clef: ScoreClef) -> f32 {
    // Treble clef mapping: C4 (60) is below staff, D4 (62) is +1, E4 (64) is bottom line.
    // Mapping is simplified: every whole step roughly equals 1 staff space.

    // Map white keys to diatonic positions.
    let octave = i32::from(pitch / 12) - 1;
    let pitch_class = pitch % 12;

    // Diatonic position (C=0, D=1, E=2, F=3, G=4, A=5, B=6)
    let diatonic_class = match pitch_class {
        2 | 3 => 1,  // D, D#
        4 => 2,      // E
        5 | 6 => 3,  // F, F#
        7 | 8 => 4,  // G, G#
        9 | 10 => 5, // A, A#
        11 => 6,     // B
        _ => 0,      // C, C#
    };

    let mut diatonic_position = (octave - 4) * 7 + diatonic_class;

    // Bass clef is two octaves lower than treble — shift the reference point
    // so that the same staff lines map to the correct pitches.
    if clef == ScoreClef::Bass {
        diatonic_position += 12; // Shift up so lower notes map to the visible staff range
    }

    // Y moves UP (negative Y) as pitch increases.
    // Middle C is at MIDDLE_C_Y.
    MIDDLE_C_Y - (diatonic_position as f32 * STAFF_SPACE_HEIGHT * 0.5)
}

fn spawn_staff(parent: &mut ChildSpawnerCommands) {
    // Spawn 5 lines for the staff
    parent
        .spawn((Node {
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            width: Val::Percent(100.0),
            height: Val::Px((5.0 * STAFF_LINE_HEIGHT) + (4.0 * STAFF_SPACE_HEIGHT)),
            position_type: PositionType::Absolute,
            top: Val::Px(100.0), // F5 line is top, E4 line is bottom.
            ..default()
        },))
        .with_children(|staff_builder| {
            for _ in 0..5 {
                staff_builder.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(STAFF_LINE_HEIGHT),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.3, 0.3, 0.3, 1.0)),
                ));
            }
        });
}

impl Widget for ScoreEditor {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
            Interaction::default(),
            ScoreEditorState::default(),
            ScoreEditorContainer,
        ));

        self.modifier.apply(&mut cmd);

        let score_editor_container_id = cmd.id();

        cmd.with_children(|b| {
            let mut content = b.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(5000.0), // Large width
                    height: Val::Percent(100.0),
                    ..default()
                },
                ScoreEditorContent,
            ));

            let default_state = ScoreEditorState::default();

            content.with_children(|content_builder| {
                // Background click to add notes
                content_builder.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        position_type: PositionType::Absolute,
                        ..default()
                    },
                    Interaction::default(),
                ))
                .observe(move |trigger: On<PointerClick>, mut q_state: Query<&mut ScoreEditorState>| {
                    if let Ok(mut state) = q_state.get_mut(score_editor_container_id)
                        && let Some(pos) = trigger.hit.position
                    {
                        // Convert click Y to a diatonic offset from middle C.
                        let diatonic_offset = ((MIDDLE_C_Y - pos.y) / (STAFF_SPACE_HEIGHT * 0.5)).round() as i32;
                        let octave_offset = diatonic_offset.div_euclid(7);
                        let step = diatonic_offset.rem_euclid(7) as usize;
                        let pitch = (60 + octave_offset * 12 + DIATONIC_TO_CHROMATIC[step]).clamp(0, 127) as u8;
                        let start_beat = pos.x / state.zoom_x;

                        state.notes.push(ScoreNote {
                            pitch,
                            start_beat: f64::from(start_beat).max(0.0),
                            duration_beats: 1.0,
                            velocity: DEFAULT_NOTE_VELOCITY,
                            is_rest: false,
                        });
                    }
                });

                spawn_staff(content_builder);

                // Render Time Signature
                content_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(20.0),
                        top: Val::Px(100.0),
                        height: Val::Px(50.0),
                        flex_direction: FlexDirection::Column,
                        justify_content: JustifyContent::SpaceAround,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                )).with_children(|ts_builder| {
                    ts_builder.spawn((
                        Text::new(default_state.time_signature.numerator.to_string()),
                        TextFont { font_size: bevy::text::FontSize::Px(20.0), ..default() },
                        TextColor(Color::BLACK),
                    ));
                    ts_builder.spawn((
                        Text::new(default_state.time_signature.denominator.to_string()),
                        TextFont { font_size: bevy::text::FontSize::Px(20.0), ..default() },
                        TextColor(Color::BLACK),
                    ));
                });

                // Notes will be spawned dynamically by the update system to handle additions/deletions.
                // We'll initially spawn the default notes here anyway for immediate rendering.
                for (i, note) in default_state.notes.iter().enumerate() {
                    let y_pos = calculate_note_y(note.pitch, default_state.clef);

                    if note.is_rest {
                        content_builder.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px((note.start_beat as f32).clamp(0.0, f32::MAX) * default_state.zoom_x),
                                top: Val::Px(120.0), // Center of staff
                                width: Val::Px(10.0),
                                height: Val::Px(20.0),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.5, 0.5, 0.5, 1.0)),
                            Interaction::default(),
                            NoteView { index: i },
                        ));
                    } else {
                        // Note head (oval)
                        content_builder.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px((note.start_beat as f32).clamp(0.0, f32::MAX) * default_state.zoom_x),
                                top: Val::Px(y_pos - (NOTE_HEAD_HEIGHT / 2.0)),
                                width: Val::Px(NOTE_HEAD_WIDTH),
                                height: Val::Px(NOTE_HEAD_HEIGHT),
                                border_radius: BorderRadius::all(Val::Percent(50.0)),
                                ..default()
                            },
                            BackgroundColor(Color::BLACK),
                            Interaction::default(),
                            NoteView { index: i },
                        ))
                        .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut ScoreEditorState>| {
                            if let Ok(mut state) = q_state.get_mut(score_editor_container_id) {
                                let zoom_x = state.zoom_x;
                                if let Some(n) = state.notes.get_mut(i) {
                                    // Move horizontal (time)
                                    let delta_beats = trigger.delta.x / zoom_x;
                                    n.start_beat += f64::from(delta_beats);
                                    if n.start_beat < 0.0 {
                                        n.start_beat = 0.0;
                                    }

                                    // Move vertical (pitch) using proper diatonic mapping.
                                    let diatonic_steps = -(trigger.delta.y / (STAFF_SPACE_HEIGHT * 0.5)).round() as i32;
                                    if diatonic_steps != 0 {
                                        // Convert current pitch to diatonic, shift, convert back.
                                        let cur_octave = i32::from(n.pitch) / 12;
                                        let cur_class = i32::from(n.pitch) % 12;
                                        // Find closest diatonic step for current pitch class.
                                        let cur_diatonic = DIATONIC_TO_CHROMATIC.iter()
                                            .enumerate()
                                            .min_by_key(|&(_, &c)| (c - cur_class).abs())
                                            .map_or(0, |(d, _)| d as i32);
                                        let total_diatonic = cur_octave * 7 + cur_diatonic + diatonic_steps;
                                        let new_octave = total_diatonic.div_euclid(7);
                                        let new_step = total_diatonic.rem_euclid(7) as usize;
                                        let new_pitch = (new_octave * 12 + DIATONIC_TO_CHROMATIC[new_step]).clamp(0, 127);
                                        n.pitch = new_pitch.clamp(0, 127) as u8;
                                    }
                                }
                            }
                        })
                        .with_children(|note_builder| {
                            // Stem
                            note_builder.spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    right: Val::Px(0.0),
                                    bottom: Val::Px(NOTE_HEAD_HEIGHT / 2.0),
                                    width: Val::Px(2.0),
                                    height: Val::Px(30.0),
                                    ..default()
                                },
                                BackgroundColor(Color::BLACK),
                            ));
                        });
                    }
                }
            });
        });

        // Add observer for panning the canvas
        let id_clone = score_editor_container_id;
        cmd.commands().entity(score_editor_container_id).observe(
            move |trigger: On<PointerDrag>, mut q: Query<&mut ScoreEditorState>| {
                // Drag logic relies on event bubbling.
                if let Ok(mut state) = q.get_mut(id_clone) {
                    state.offset += trigger.delta;
                }
            },
        );

        cmd.id()
    }
}

/// System that updates the transform of the score editor content based on state offset.
pub fn update_score_editor_view(
    score_editor_q: Query<
        &ScoreEditorState,
        (With<ScoreEditorContainer>, Changed<ScoreEditorState>),
    >,
    mut content_q: Query<
        (Option<&mut Transform>, Option<&mut UiTransform>),
        With<ScoreEditorContent>,
    >,
) {
    for state in &score_editor_q {
        let next_ui_tr = Val2::px(state.offset.x, state.offset.y);
        for (transform_opt, ui_tf_opt) in &mut content_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.x.to_bits() != state.offset.x.to_bits()
                    || tf_ref.translation.y.to_bits() != state.offset.y.to_bits()
                {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.x = state.offset.x;
                    tf_mut.translation.y = state.offset.y;
                }
            }
            if let Some(mut ui_tf) = ui_tf_opt
                && ui_tf.as_ref().translation != next_ui_tr
            {
                ui_tf.translation = next_ui_tr;
            }
        }
    }
}

/// System that updates note positions when state changes.
pub fn update_score_editor_elements(
    score_editor_q: Query<&ScoreEditorState, Changed<ScoreEditorState>>,
    mut note_q: Query<(&NoteView, &mut Node)>,
) {
    for state in &score_editor_q {
        for (note_view, mut node) in &mut note_q {
            if let Some(note) = state.notes.get(note_view.index) {
                let next_left =
                    Val::Px((note.start_beat as f32).clamp(0.0, f32::MAX) * state.zoom_x);
                if node.as_ref().left != next_left {
                    node.left = next_left;
                }
                if !note.is_rest {
                    let y_pos = calculate_note_y(note.pitch, state.clef);
                    let next_top = Val::Px(y_pos - (NOTE_HEAD_HEIGHT / 2.0));
                    if node.as_ref().top != next_top {
                        node.top = next_top;
                    }
                }
            }
        }
    }
}

/// System that handles input for the score editor (panning and zooming).
pub fn handle_score_editor_input(
    mut score_editor_q: Query<(&mut ScoreEditorState, &Interaction), With<ScoreEditorContainer>>,
    mut scroll_evr: MessageReader<bevy::input::mouse::MouseWheel>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    let mut wheel_y = 0.0;
    let mut wheel_x = 0.0;
    for ev in scroll_evr.read() {
        wheel_y += ev.y;
        wheel_x += ev.x;
    }

    if wheel_y == 0.0 && wheel_x == 0.0 {
        return;
    }

    let is_shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);

    for (mut state, interaction) in &mut score_editor_q {
        if *interaction == Interaction::Hovered {
            if is_shift {
                state.offset.x += wheel_y * 20.0;
            } else {
                state.offset.y += wheel_y * 20.0;
                state.offset.x += wheel_x * 20.0;
            }
        }
    }
}

/// System that syncs `SequencerState` to `ScoreEditorState` only when `SequencerState` changed
/// and the note list actually differs (avoiding feedback loops and idle change-detection churn).
pub fn sync_sequencer_to_score_editor(
    sequencer_state: Option<Res<audio_engine::data_model::sequencer::state::SequencerState>>,
    mut score_editor_q: Query<&mut ScoreEditorState>,
    mut scratch: Local<Vec<ScoreNote>>,
) {
    let Some(sequencer_state) = sequencer_state else {
        return;
    };
    if !sequencer_state.is_changed() {
        return;
    }
    let track_idx = sequencer_state.active_track_index;
    let pattern_idx = sequencer_state.current_pattern_index;
    let Some(track) = sequencer_state.sequencer_data.tracks.get(track_idx) else {
        return;
    };
    let Some(pattern) = track.patterns.get(pattern_idx) else {
        return;
    };
    scratch.clear();
    for note_event in pattern.active_notes() {
        scratch.push(ScoreNote {
            pitch: note_event.note,
            start_beat: f64::from(note_event.step) / 4.0,
            duration_beats: f64::from(note_event.duration) / 4.0,
            velocity: note_event.velocity,
            is_rest: false,
        });
    }

    let added_empty = sequencer_state.is_added() && scratch.is_empty();
    for mut score_state in &mut score_editor_q {
        if added_empty && score_state.is_changed() && !score_state.as_ref().notes.is_empty() {
            continue;
        }
        if score_state.as_ref().notes != *scratch {
            score_state.notes.clone_from(&scratch);
        }
    }
}

fn score_notes_match_pattern(
    score_notes: &[ScoreNote],
    pattern: &audio_engine::data_model::sequencer::pattern::Pattern,
) -> bool {
    let mut non_rest = score_notes.iter().filter(|n| !n.is_rest);
    let active = pattern.active_notes();
    for ev in active {
        let Some(sn) = non_rest.next() else {
            return false;
        };
        let step = (sn.start_beat * 4.0).clamp(0.0, f64::from(f32::MAX)) as f32;
        let duration = (sn.duration_beats * 4.0).clamp(0.0, f64::from(f32::MAX)) as f32;
        if ev.note != sn.pitch
            || ev.step.to_bits() != step.to_bits()
            || ev.duration.to_bits() != duration.to_bits()
            || ev.velocity.to_bits() != sn.velocity.to_bits()
        {
            return false;
        }
    }
    non_rest.next().is_none()
}

/// System that syncs `ScoreEditorState` back to `SequencerState` when notes change, skipping
/// pure pan/zoom updates so touching the viewport never clears/rebuilds audio sequencer patterns.
pub fn sync_score_editor_to_sequencer(
    score_editor_q: Query<&ScoreEditorState, Changed<ScoreEditorState>>,
    sequencer_state: Option<ResMut<audio_engine::data_model::sequencer::state::SequencerState>>,
) {
    let Some(mut sequencer_state) = sequencer_state else {
        return;
    };
    let track_idx = sequencer_state.as_ref().active_track_index;
    let pattern_idx = sequencer_state.as_ref().current_pattern_index;

    for score_state in &score_editor_q {
        let already_matches = sequencer_state
            .as_ref()
            .sequencer_data
            .tracks
            .get(track_idx)
            .and_then(|t| t.patterns.get(pattern_idx))
            .is_some_and(|p| score_notes_match_pattern(&score_state.notes, p));
        if already_matches {
            continue;
        }
        if let Some(track) = sequencer_state
            .as_mut()
            .sequencer_data
            .tracks
            .get_mut(track_idx)
            && let Some(pattern) = track.patterns.get_mut(pattern_idx)
        {
            pattern.clear();

            for note in &score_state.notes {
                if !note.is_rest {
                    pattern.add_note(audio_engine::data_model::sequencer::NoteEvent {
                        step: (note.start_beat * 4.0).clamp(0.0, f64::from(f32::MAX)) as f32,
                        note: note.pitch,
                        duration: (note.duration_beats * 4.0).clamp(0.0, f64::from(f32::MAX))
                            as f32,
                        velocity: note.velocity,
                        ..Default::default()
                    });
                }
            }
        }
    }
}
