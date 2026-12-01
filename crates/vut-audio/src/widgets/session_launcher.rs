use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    Interaction,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// Status of a clip in the session launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect, Default)]
#[reflect(Default)]
pub enum ClipStatus {
    #[default]
    /// Clip is not playing.
    Stopped,
    /// Clip is currently playing.
    Playing,
    /// Clip is queued for playback.
    Queued,
    /// Clip is currently recording.
    Recording,
}

/// Represents a clip in the session launcher.
#[derive(Debug, Clone, PartialEq, Reflect, Default)]
#[reflect(Default)]
pub struct SessionClip {
    /// Index of the track this clip belongs to.
    pub track_index: usize,
    /// Index of the scene this clip belongs to.
    pub scene_index: usize,
    /// Name of the clip.
    pub name: String,
    /// Color of the clip in the UI.
    pub color: Color,
    /// Current playback status.
    pub status: ClipStatus,
    /// Sub-clip loop start position in beats.
    pub loop_start_beats: f64,
    /// Sub-clip loop end position in beats.
    pub loop_end_beats: f64,
    /// Whether sub-clip looping is enabled.
    pub loop_enabled: bool,
    /// Pitch offset in semitones.
    pub pitch_offset_semitones: f32,
}

/// Component for clip slot buttons in the session launcher.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct ClipSlotButton {
    /// Index of the track this slot belongs to.
    pub track_index: usize,
    /// Index of the scene this slot belongs to.
    pub scene_index: usize,
}

/// Component for empty clip slot buttons in the session launcher.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct EmptyClipSlotButton {
    /// Index of the track this slot belongs to.
    pub track_index: usize,
    /// Index of the scene this slot belongs to.
    pub scene_index: usize,
}

/// Component for scene launch buttons in the session launcher.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct SceneLaunchButton {
    /// Index of the scene to launch.
    pub scene_index: usize,
}

/// Component for quantization mode select button.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct QuantizationModeButton {
    /// Target quantization in beats.
    pub quantization_beats: f64,
}

/// State for the session launcher widget.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct SessionLauncherState {
    /// Number of tracks (columns).
    pub tracks: usize,
    /// Number of scenes (rows).
    pub scenes: usize,
    /// List of clips.
    pub clips: Vec<SessionClip>,
    /// Selected quantization mode in beats.
    pub quantization_beats: f64,
}

impl Default for SessionLauncherState {
    fn default() -> Self {
        Self {
            tracks: 4,
            scenes: 8,
            quantization_beats: 4.0,
            clips: vec![
                SessionClip {
                    track_index: 0,
                    scene_index: 0,
                    name: "Beat 1".to_string(),
                    color: Color::srgba(0.3, 0.6, 0.3, 1.0),
                    status: ClipStatus::Playing,
                    loop_start_beats: 0.0,
                    loop_end_beats: 4.0,
                    loop_enabled: true,
                    pitch_offset_semitones: 0.0,
                },
                SessionClip {
                    track_index: 1,
                    scene_index: 1,
                    name: "Bassline".to_string(),
                    color: Color::srgba(0.3, 0.3, 0.6, 1.0),
                    status: ClipStatus::Stopped,
                    loop_start_beats: 0.0,
                    loop_end_beats: 4.0,
                    loop_enabled: true,
                    pitch_offset_semitones: 0.0,
                },
                SessionClip {
                    track_index: 2,
                    scene_index: 2,
                    name: "Synth Lead".to_string(),
                    color: Color::srgba(0.6, 0.3, 0.3, 1.0),
                    status: ClipStatus::Queued,
                    loop_start_beats: 0.0,
                    loop_end_beats: 4.0,
                    loop_enabled: true,
                    pitch_offset_semitones: 0.0,
                },
            ],
        }
    }
}

/// A widget that displays a gridded matrix of scenes and clips.
#[derive(Debug)]
pub struct SessionLauncher {
    /// The modifier controlling size, padding, margin, and other layout properties.
    pub modifier: Modifier,
}

impl SessionLauncher {
    /// Creates a new `SessionLauncher`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }

    fn spawn_track_column(
        track_idx: usize,
        scenes: usize,
        clips: &[SessionClip],
        builder: &mut ChildSpawnerCommands,
    ) {
        builder
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                border: UiRect::horizontal(Val::Px(1.0)),
                ..default()
            })
            .with_children(|col| {
                // Track Header
                col.spawn((
                    Node {
                        height: Val::Px(40.0),
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::bottom(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.2, 0.2, 0.2, 1.0)),
                ))
                .with_children(|header| {
                    header.spawn((
                        Text::new(format!("Track {}", track_idx + 1)),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(12.0),
                            ..default()
                        },
                    ));
                });

                // Clip Slots
                for scene_idx in 0..scenes {
                    let clip = clips
                        .iter()
                        .find(|c| c.track_index == track_idx && c.scene_index == scene_idx);

                    let mut slot = col.spawn((
                        Node {
                            height: Val::Px(60.0),
                            width: Val::Percent(100.0),
                            border: UiRect::bottom(Val::Px(1.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.1, 0.1, 0.1, 1.0)),
                        Interaction::default(),
                    ));

                    if let Some(clip) = clip {
                        slot.insert(ClipSlotButton {
                            track_index: track_idx,
                            scene_index: scene_idx,
                        });
                        slot.insert(BackgroundColor(clip.color));
                        slot.with_children(|slot_node| {
                            slot_node.spawn((
                                Text::new(clip.name.clone()),
                                TextFont {
                                    font_size: bevy::text::FontSize::Px(12.0),
                                    ..default()
                                },
                            ));

                            // Playback status indicator
                            let indicator_color = match clip.status {
                                ClipStatus::Stopped => Color::srgba(0.5, 0.5, 0.5, 0.2),
                                ClipStatus::Playing => Color::srgba(0.2, 1.0, 0.2, 1.0),
                                ClipStatus::Queued => Color::srgba(1.0, 0.8, 0.0, 1.0),
                                ClipStatus::Recording => Color::srgba(1.0, 0.2, 0.2, 1.0),
                            };

                            slot_node.spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    top: Val::Px(4.0),
                                    right: Val::Px(4.0),
                                    width: Val::Px(8.0),
                                    height: Val::Px(8.0),
                                    ..default()
                                },
                                BackgroundColor(indicator_color),
                            ));
                        });
                    } else {
                        // Empty slot
                        slot.insert(EmptyClipSlotButton {
                            track_index: track_idx,
                            scene_index: scene_idx,
                        });
                        slot.with_children(|slot_node| {
                            slot_node.spawn((
                                Node {
                                    width: Val::Px(10.0),
                                    height: Val::Px(10.0),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.3, 0.3, 0.3, 0.5)),
                            ));
                        });
                    }
                }
            });
    }

    fn spawn_scene_column(scenes: usize, builder: &mut ChildSpawnerCommands) {
        builder
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                width: Val::Px(40.0),
                ..default()
            })
            .with_children(|col| {
                // Spacer for header row
                col.spawn(Node {
                    height: Val::Px(40.0),
                    width: Val::Percent(100.0),
                    ..default()
                });

                // Scene Launch Buttons
                for scene_idx in 0..scenes {
                    col.spawn((
                        Node {
                            height: Val::Px(60.0),
                            width: Val::Percent(100.0),
                            border: UiRect::bottom(Val::Px(1.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.25, 0.25, 0.25, 1.0)),
                        Interaction::default(),
                        SceneLaunchButton {
                            scene_index: scene_idx,
                        },
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new("▶"),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(12.0),
                                ..default()
                            },
                        ));
                    });
                }
            });
    }
}

impl Default for SessionLauncher {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for SessionLauncher {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for SessionLauncher {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let default_state = SessionLauncherState::default();
        let tracks = default_state.tracks;
        let scenes = default_state.scenes;
        let clips = default_state.clips.clone();

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
            default_state,
        ));

        self.modifier.apply(&mut cmd);

        cmd.with_children(|main_row| {
            // Spawn columns for each track
            for track_idx in 0..tracks {
                Self::spawn_track_column(track_idx, scenes, &clips, main_row);
            }

            // Rightmost column for Scene Launchers
            Self::spawn_scene_column(scenes, main_row);
        });

        cmd.id()
    }
}

/// Action triggered by the session launcher.
#[derive(bevy::prelude::Message, Debug, Clone)]
pub enum SessionLauncherAction {
    /// Play a specific clip.
    PlayClip {
        /// Index of the track.
        track_index: usize,
        /// Index of the scene.
        scene_index: usize,
    },
    /// Record a new clip.
    RecordClip {
        /// Index of the track.
        track_index: usize,
        /// Index of the scene.
        scene_index: usize,
    },
    /// Play all clips in a scene.
    PlayScene {
        /// Index of the scene.
        scene_index: usize,
    },
    /// Change quantization resolution.
    SetQuantization {
        /// Quantization in beats.
        beats: f64,
    },
}

/// System to handle interactions with session launcher buttons.
pub fn handle_session_launcher_interactions(
    clip_buttons: Query<(&ClipSlotButton, &Interaction), Changed<Interaction>>,
    empty_clip_buttons: Query<(&EmptyClipSlotButton, &Interaction), Changed<Interaction>>,
    scene_buttons: Query<(&SceneLaunchButton, &Interaction), Changed<Interaction>>,
    quant_buttons: Query<(&QuantizationModeButton, &Interaction), Changed<Interaction>>,
    mut event_writer: bevy::prelude::MessageWriter<SessionLauncherAction>,
) {
    for (button, interaction) in &clip_buttons {
        if *interaction == Interaction::Pressed {
            event_writer.write(SessionLauncherAction::PlayClip {
                track_index: button.track_index,
                scene_index: button.scene_index,
            });
        }
    }

    for (button, interaction) in &empty_clip_buttons {
        if *interaction == Interaction::Pressed {
            event_writer.write(SessionLauncherAction::RecordClip {
                track_index: button.track_index,
                scene_index: button.scene_index,
            });
        }
    }

    for (button, interaction) in &scene_buttons {
        if *interaction == Interaction::Pressed {
            event_writer.write(SessionLauncherAction::PlayScene {
                scene_index: button.scene_index,
            });
        }
    }

    for (button, interaction) in &quant_buttons {
        if *interaction == Interaction::Pressed {
            event_writer.write(SessionLauncherAction::SetQuantization {
                beats: button.quantization_beats,
            });
        }
    }
}
