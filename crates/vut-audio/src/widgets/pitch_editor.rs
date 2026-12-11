use bevy::{
    ecs::hierarchy::{ChildSpawnerCommands, Children},
    prelude::*,
};
use serde::{Deserialize, Serialize};
use tracing::info;
use vut::{
    Interaction,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// Represents a single pitch blob in the pitch editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Reflect, Default)]
#[reflect(Default)]
pub struct PitchBlob {
    /// Start time of the blob in beats.
    pub start_beat: f64,
    /// Duration of the blob in beats.
    pub duration_beats: f64,
    /// Pitch in semitones (e.g., 60.0 is Middle C).
    pub pitch_semitones: f32,
}

/// Event triggered when pitch blobs are updated.
#[derive(bevy::prelude::EntityEvent, Message, Debug, Clone)]
pub struct UpdatePitchAutomationEvent {
    #[event_target]
    pub target: Entity,
    pub blobs: Vec<PitchBlob>,
}

/// View component for a pitch blob.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct PitchBlobView {
    /// Index of the blob in the state.
    pub index: usize,
}

/// State for the Pitch Editor widget.
#[derive(Component, Debug, Serialize, Deserialize, Reflect)]
#[reflect(Component)]
pub struct PitchEditorState {
    /// List of pitch blobs to edit.
    pub blobs: Vec<PitchBlob>,
    /// Horizontal zoom (pixels per beat).
    pub zoom_x: f32,
    /// Vertical zoom (pixels per semitone).
    pub zoom_y: f32,
    /// View offset for panning.
    pub offset: Vec2,
    /// Minimum horizontal zoom.
    pub min_zoom_x: f32,
    /// Maximum horizontal zoom.
    pub max_zoom_x: f32,
    /// Minimum vertical zoom.
    pub min_zoom_y: f32,
    /// Maximum vertical zoom.
    pub max_zoom_y: f32,
    /// Target node in the audio engine.
    #[reflect(ignore)]
    #[serde(skip)]
    pub node_target: Option<audio_engine::graph::NodeId>,
    /// Index of the clip being edited in the timeline.
    pub clip_index: Option<usize>,
    /// Index of the clip currently loaded in the editor.
    pub loaded_clip_index: Option<usize>,
}

impl Default for PitchEditorState {
    fn default() -> Self {
        Self {
            blobs: vec![
                PitchBlob {
                    start_beat: 0.0,
                    duration_beats: 1.0,
                    pitch_semitones: 60.0,
                },
                PitchBlob {
                    start_beat: 1.0,
                    duration_beats: 1.0,
                    pitch_semitones: 62.0,
                },
                PitchBlob {
                    start_beat: 2.0,
                    duration_beats: 2.0,
                    pitch_semitones: 64.0,
                },
            ],
            zoom_x: 100.0,
            zoom_y: 20.0,
            offset: Vec2::ZERO,
            min_zoom_x: 10.0,
            max_zoom_x: 500.0,
            min_zoom_y: 5.0,
            max_zoom_y: 50.0,
            node_target: None,
            clip_index: None,
            loaded_clip_index: None,
        }
    }
}

/// Marker component for the pitch editor content area.
#[derive(Component, Debug)]
pub struct PitchEditorContent;

/// Marker component for the pitch editor keys area.
#[derive(Component, Debug)]
pub struct PitchKeysContent;

/// Marker component for the pitch editor container.
#[derive(Component, Debug)]
pub struct PitchEditorContainer;

/// Marker component for the pitch editor waveform.
#[derive(Component, Debug)]
pub struct PitchEditorWaveform;

/// The Pitch Editor widget.
#[derive(Debug)]
pub struct PitchEditor {
    /// Modifier for styling the widget.
    pub modifier: Modifier,
    /// Index of the clip being edited in the timeline.
    pub clip_index: Option<usize>,
}

impl PitchEditor {
    /// Creates a new Pitch Editor widget.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            clip_index: None,
        }
    }

    /// Sets the clip index for the pitch editor.
    #[must_use]
    pub const fn clip_index(mut self, index: Option<usize>) -> Self {
        self.clip_index = index;
        self
    }
}

impl Default for PitchEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for PitchEditor {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn spawn_left_column(parent: &mut ChildSpawnerCommands) {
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
                        top: Val::Px(-1220.0),
                        width: Val::Percent(100.0),
                        height: Val::Px(2560.0),
                        ..default()
                    },
                    PitchKeysContent,
                ))
                .with_children(|keys| {
                    for note in (56_u8..=68_u8).rev() {
                        let semitone = note % 12;
                        let is_black = matches!(semitone, 1 | 3 | 6 | 8 | 10);
                        let key_bg = if is_black {
                            Color::srgb(0.14, 0.14, 0.16)
                        } else {
                            Color::srgb(0.80, 0.80, 0.82)
                        };
                        keys.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                top: Val::Px(f32::from(127 - note) * 20.0),
                                left: Val::Px(0.0),
                                width: Val::Percent(if is_black { 68.0 } else { 100.0 }),
                                height: Val::Px(19.0),
                                ..default()
                            },
                            BackgroundColor(key_bg),
                        ));
                    }
                });
        });
}

fn spawn_right_column(parent: &mut ChildSpawnerCommands, clip_index: Option<usize>) -> Entity {
    let mut right_col = parent.spawn((
        Node {
            flex_grow: 1.0,
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            ..default()
        },
        Interaction::default(),
        PitchEditorState {
            clip_index,
            ..default()
        },
        PitchEditorContainer,
    ));

    let pitch_editor_container_id = right_col.id();

    right_col.with_children(|right_col_builder| {
        right_col_builder
            .spawn((Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                overflow: Overflow::clip(),
                ..default()
            },))
            .with_children(|grid_container| {
                let mut content = grid_container.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(-1220.0),
                        width: Val::Px(5000.0),
                        height: Val::Px(2560.0),
                        ..default()
                    },
                    PitchEditorContent,
                ));

                content.with_children(|content_builder| {
                    // Waveform envelope guide band
                    content_builder.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(0.0),
                            top: Val::Percent(40.0),
                            width: Val::Percent(100.0),
                            height: Val::Percent(20.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.2, 0.4, 0.6, 0.3)),
                    ));
                });
            });
    });

    pitch_editor_container_id
}

impl Widget for PitchEditor {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
        ));

        self.modifier.apply(&mut cmd);

        let mut pitch_editor_container_id = Entity::PLACEHOLDER;

        cmd.with_children(|b| {
            spawn_left_column(b);
            pitch_editor_container_id = spawn_right_column(b, self.clip_index);
        });

        let id_clone = pitch_editor_container_id;
        cmd.commands().entity(pitch_editor_container_id).observe(
            move |trigger: On<PointerDrag>, mut q: Query<&mut PitchEditorState>| {
                if let Ok(mut state) = q.get_mut(id_clone) {
                    state.offset += trigger.delta;
                }
            },
        );

        cmd.id()
    }
}

type PitchEditorContentFilter = (With<PitchEditorContent>, Without<PitchKeysContent>);
type PitchKeysContentFilter = (With<PitchKeysContent>, Without<PitchEditorContent>);

/// System to sync pitch editor state with the selected clip in the timeline.
pub fn sync_pitch_editor_with_clip(
    mut state_q: Query<&mut PitchEditorState>,
    timeline_q: Query<&crate::widgets::arrangement_timeline::types::ArrangementTimelineState>,
) {
    let Some(mut state) = state_q.iter_mut().next() else {
        return;
    };
    let Some(timeline) = timeline_q.iter().next() else {
        return;
    };

    if state.clip_index != state.loaded_clip_index {
        if let Some(clip_idx) = state.clip_index {
            if let Some(clip) = timeline.clips.get(clip_idx) {
                if let Some(pitch_curve) = &clip.pitch_curve {
                    let mut blobs = Vec::new();
                    let points = &pitch_curve.lane.points;
                    for i in (0..points.len()).step_by(2) {
                        if i + 1 < points.len() {
                            let p1 = &points[i];
                            let p2 = &points[i + 1];
                            blobs.push(PitchBlob {
                                start_beat: p1.position_beats,
                                duration_beats: p2.position_beats - p1.position_beats,
                                pitch_semitones: p1.value,
                            });
                        }
                    }
                    state.blobs = blobs;
                    info!("Loaded {} blobs from clip {}", state.blobs.len(), clip_idx);
                } else {
                    state.blobs = Vec::new();
                    info!("Clip {} has no pitch curve", clip_idx);
                }
            }
        } else {
            state.blobs = Vec::new();
        }
        state.loaded_clip_index = state.clip_index;
    }
}

/// System to update the view of the pitch editor based on state.
type PitchContentViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
        &'static mut Node,
    ),
    PitchEditorContentFilter,
>;

type PitchKeysViewQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
        &'static mut Node,
    ),
    PitchKeysContentFilter,
>;

pub fn update_pitch_editor_view(
    pitch_editor_q: Query<
        &PitchEditorState,
        (With<PitchEditorContainer>, Changed<PitchEditorState>),
    >,
    mut content_q: PitchContentViewQuery,
    mut keys_q: PitchKeysViewQuery,
) {
    for state in &pitch_editor_q {
        let sx = state.zoom_x / 100.0;
        let sy = state.zoom_y / 20.0;
        let content_scale = Vec3::new(sx, sy, 1.0);
        let content_ui_scale = Vec2::new(sx, sy);
        let content_ui_tr = Val2::px(state.offset.x, state.offset.y);
        let content_left = Val::Px(state.offset.x);
        let content_top = Val::Px(-1220.0 + state.offset.y);
        for (transform_opt, ui_tf_opt, mut node) in &mut content_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.x.to_bits() != state.offset.x.to_bits()
                    || tf_ref.translation.y.to_bits() != state.offset.y.to_bits()
                    || tf_ref.scale != content_scale
                {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.x = state.offset.x;
                    tf_mut.translation.y = state.offset.y;
                    tf_mut.scale = content_scale;
                }
            }
            if let Some(mut ui_tf) = ui_tf_opt
                && (ui_tf.as_ref().translation != content_ui_tr
                    || ui_tf.as_ref().scale != content_ui_scale)
            {
                ui_tf.translation = content_ui_tr;
                ui_tf.scale = content_ui_scale;
            }
            if node.as_ref().left != content_left || node.as_ref().top != content_top {
                let n = node.as_mut();
                n.left = content_left;
                n.top = content_top;
            }
        }

        let keys_scale = Vec3::new(1.0, sy, 1.0);
        let keys_ui_scale = Vec2::new(1.0, sy);
        let keys_ui_y = Val::Px(state.offset.y);
        for (transform_opt, ui_tf_opt, mut node) in &mut keys_q {
            if let Some(mut transform) = transform_opt {
                let tf_ref = transform.as_ref();
                if tf_ref.translation.y.to_bits() != state.offset.y.to_bits()
                    || tf_ref.scale != keys_scale
                {
                    let tf_mut = transform.as_mut();
                    tf_mut.translation.y = state.offset.y;
                    tf_mut.scale = keys_scale;
                }
            }
            if let Some(mut ui_tf) = ui_tf_opt
                && (ui_tf.as_ref().translation.y != keys_ui_y
                    || ui_tf.as_ref().scale != keys_ui_scale)
            {
                ui_tf.translation.y = keys_ui_y;
                ui_tf.scale = keys_ui_scale;
            }
            if node.as_ref().top != content_top {
                node.top = content_top;
            }
        }
    }
}

/// System to handle input for the pitch editor.
pub fn handle_pitch_editor_input(
    mut pitch_editor_q: Query<(&mut PitchEditorState, &Interaction), With<PitchEditorContainer>>,
    mut scroll_evr: bevy::prelude::MessageReader<bevy::input::mouse::MouseWheel>,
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

    let is_ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let is_shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);

    for (mut state, interaction) in &mut pitch_editor_q {
        if *interaction == Interaction::Hovered {
            if is_ctrl {
                let zoom_speed = 0.1;
                if is_shift {
                    let old_zoom = state.zoom_y;
                    state.zoom_y *= 1.0 + wheel_y * zoom_speed;
                    state.zoom_y = state.zoom_y.clamp(state.min_zoom_y, state.max_zoom_y);
                    state.offset.y *= state.zoom_y / old_zoom;
                } else {
                    let old_zoom = state.zoom_x;
                    state.zoom_x *= 1.0 + wheel_y * zoom_speed;
                    state.zoom_x = state.zoom_x.clamp(state.min_zoom_x, state.max_zoom_x);
                    state.offset.x *= state.zoom_x / old_zoom;
                }
            } else if is_shift {
                state.offset.x += wheel_y * 20.0;
            } else {
                state.offset.y += wheel_y * 20.0;
                state.offset.x += wheel_x * 20.0;
            }
        }
    }
}

/// System to update the elements of the pitch editor when state changes.
pub fn update_pitch_editor_elements(
    pitch_editor_q: Query<&PitchEditorState, Changed<PitchEditorState>>,
    mut blob_q: Query<(&PitchBlobView, &mut Node)>,
) {
    let base_zoom_x = 100.0;
    let base_zoom_y = 20.0;
    for state in &pitch_editor_q {
        for (blob_view, mut node) in &mut blob_q {
            if let Some(blob) = state.blobs.get(blob_view.index) {
                {
                    node.left = Val::Px(blob.start_beat as f32 * base_zoom_x);
                    node.width = Val::Px(blob.duration_beats as f32 * base_zoom_x);
                    node.top = Val::Px((127.0 - blob.pitch_semitones) * base_zoom_y);
                }
            }
        }
    }
}

/// System to trigger `UpdatePitchAutomationEvent` strictly when `state.blobs` changes (skipping pure zoom/pan frames).
pub fn trigger_pitch_automation_update(
    pitch_editor_q: Query<(Entity, &PitchEditorState), Changed<PitchEditorState>>,
    mut prev_blobs: Local<Vec<(Entity, Vec<PitchBlob>)>>,
    mut commands: Commands,
) {
    for (entity, state) in &pitch_editor_q {
        if let Some((_, last)) = prev_blobs.iter_mut().find(|(e, _)| *e == entity) {
            if *last == state.blobs {
                continue;
            }
            last.clone_from(&state.blobs);
        } else {
            prev_blobs.push((entity, state.blobs.clone()));
        }
        commands.trigger(UpdatePitchAutomationEvent {
            target: entity,
            blobs: state.blobs.clone(),
        });
    }
}

/// Helper function to despawn entities recursively.
fn despawn_recursive(entity: Entity, commands: &mut Commands, children_q: &Query<&Children>) {
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_q);
        }
    }
    commands.entity(entity).try_despawn();
}

/// System to rebuild pitch editor blobs strictly when `state.blobs` changes (zero entity churn on zoom/pan).
pub fn rebuild_pitch_editor_blobs(
    mut commands: Commands,
    state_q: Query<(Entity, &PitchEditorState), Changed<PitchEditorState>>,
    content_q: Query<(Entity, &PitchEditorContent)>,
    blob_q: Query<Entity, With<PitchBlobView>>,
    waveform_q: Query<Entity, With<PitchEditorWaveform>>,
    children_q: Query<&Children>,
    mut prev_blobs: Local<Vec<(Entity, Vec<PitchBlob>)>>,
) {
    let Some((content_entity, _)) = content_q.iter().next() else {
        return;
    };

    for (container_entity, state) in &state_q {
        if let Some((_, last)) = prev_blobs.iter_mut().find(|(e, _)| *e == container_entity) {
            if *last == state.blobs && !blob_q.is_empty() {
                continue;
            }
            last.clone_from(&state.blobs);
        } else {
            prev_blobs.push((container_entity, state.blobs.clone()));
        }
        // Despawn old blobs
        for blob_entity in &blob_q {
            despawn_recursive(blob_entity, &mut commands, &children_q);
        }

        // Despawn old waveform and lines
        for wf_entity in &waveform_q {
            despawn_recursive(wf_entity, &mut commands, &children_q);
        }

        // Spawn note-envelope waveform bars derived from active pitch blobs
        let blobs_snapshot = state.blobs.clone();
        commands.entity(content_entity).with_children(|wf_builder| {
            let num_bars = 100;
            for i in 0..num_bars {
                let beat = f64::from(i) * 0.1;
                let active_blob = blobs_snapshot
                    .iter()
                    .find(|b| beat >= b.start_beat && beat < b.start_beat + b.duration_beats);
                let val = if let Some(blob) = active_blob {
                    let rel = ((beat - blob.start_beat) / blob.duration_beats.max(0.001))
                        .clamp(0.0, 1.0) as f32;
                    let edge_taper = (rel.min(1.0 - rel) * 4.0).clamp(0.25, 1.0);
                    40.0 * edge_taper
                } else {
                    2.0
                };
                wf_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(i as f32 * 10.0),
                        bottom: Val::Percent(50.0 - val / 2.0),
                        width: Val::Px(8.0),
                        height: Val::Px(val * 2.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.2, 0.4, 0.6, 0.15)),
                    PitchEditorWaveform,
                ));
            }
        });

        // Spawn new blobs
        commands.entity(content_entity).with_children(|blobs_builder| {
            for (i, blob) in state.blobs.iter().enumerate() {
                blobs_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(blob.start_beat as f32 * 100.0), // Use base zoom
                        top: Val::Px((127.0 - blob.pitch_semitones) * 20.0),
                        width: Val::Px(blob.duration_beats as f32 * 100.0),
                        height: Val::Px(20.0),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BorderColor::all(Color::BLACK),
                    BackgroundColor(Color::srgba(0.2, 0.8, 0.4, 1.0)),
                    Interaction::default(),
                    PitchBlobView { index: i },
                ))
                .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut PitchEditorState>| {
                    if let Ok(mut state) = q_state.get_mut(container_entity) {
                        let zoom_x = state.zoom_x;
                        let zoom_y = state.zoom_y;
                        if let Some(b) = state.blobs.get_mut(i) {
                            b.start_beat += f64::from(trigger.delta.x / zoom_x);
                            b.pitch_semitones -= trigger.delta.y / zoom_y;
                            b.start_beat = b.start_beat.max(0.0);
                            b.pitch_semitones = b.pitch_semitones.clamp(0.0, 127.0);
                        }
                    }
                })
                .with_children(|blob_node| {
                    // Resize handle on the right edge
                    blob_node.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            right: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Px(5.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.3)),
                        Interaction::default(),
                    ))
                    .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut PitchEditorState>| {
                        if let Ok(mut state) = q_state.get_mut(container_entity) {
                            let zoom_x = state.zoom_x;
                            if let Some(b) = state.blobs.get_mut(i) {
                                let delta_beats = trigger.delta.x / zoom_x;
                                b.duration_beats += f64::from(delta_beats);
                                b.duration_beats = b.duration_beats.max(0.1);
                            }
                        }
                    });

                    // Pitch curve line inside the blob
                    blob_node.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(0.0),
                            top: Val::Percent(50.0),
                            width: Val::Percent(100.0),
                            height: Val::Px(2.0),
                            ..default()
                        },
                        BackgroundColor(Color::WHITE),
                    ));
                });
            }

            // Spawn lines between blobs to represent the curve
            for i in 0..state.blobs.len().saturating_sub(1) {
                let b1 = &state.blobs[i];
                let b2 = &state.blobs[i + 1];

                let x1 = b1.start_beat as f32 * 100.0 + b1.duration_beats as f32 * 100.0;
                let y1 = (127.0 - b1.pitch_semitones) * 20.0 + 10.0; // center of blob vertically

                let x2 = b2.start_beat as f32 * 100.0;
                let y2 = (127.0 - b2.pitch_semitones) * 20.0 + 10.0;

                let width = x2 - x1;
                let height = y2 - y1;
                let length = width.hypot(height);
                let angle = height.atan2(width);

                let mx = f32::midpoint(x1, x2);
                let my = f32::midpoint(y1, y2);

                blobs_builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(mx - length / 2.0),
                        top: Val::Px(my - 1.0),
                        width: Val::Px(length),
                        height: Val::Px(2.0),
                        ..default()
                    },
                    Transform::from_rotation(Quat::from_rotation_z(angle)),
                    BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.5)),
                    PitchEditorWaveform, // Reusing marker for cleanup
                ));
            }
        });
    }
}
