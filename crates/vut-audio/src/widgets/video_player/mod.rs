mod systems;
#[cfg(test)]
mod tests;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod worker;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    thread::JoinHandle,
};

use bevy::prelude::*;
use bevy_picking::prelude::{PointerButton, PointerClick};
pub use systems::{VideoPlayerParams, sync_video_markers, update_video_player};
use vut::{
    Button, Interaction,
    environment::VutEnvironment,
    signals::{Signal, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
    widgets::text_input::TextInput,
};

use crate::widgets::arrangement_timeline::PlaybackPosition;

pub(super) const DEFAULT_DURATION_FRAMES: u32 = 1000;
const DEFAULT_FPS: f32 = 24.0;
const DEFAULT_BPM: f32 = 120.0;
const DEFAULT_TRANSITION_FRAME: u32 = 100;
pub(super) const DEFAULT_TINT_COLOR: [f32; 4] = [0.1, 0.1, 0.1, 1.0];
const DISPLAY_WIDTH_PCT: f32 = 80.0;
const DISPLAY_HEIGHT_PCT: f32 = 70.0;
const DISPLAY_BORDER_PX: f32 = 2.0;
const DISPLAY_BG_COLOR: Color = Color::srgba(0.1, 0.1, 0.1, 1.0);
const TIMELINE_HEIGHT_PX: f32 = 20.0;
const TIMELINE_MARGIN_Y_PX: f32 = 10.0;
const TIMELINE_BORDER_PX: f32 = 1.0;
const TIMELINE_BG_COLOR: Color = Color::srgba(0.2, 0.2, 0.2, 1.0);
const PLAYHEAD_WIDTH_PX: f32 = 4.0;
const PLAYHEAD_COLOR: Color = Color::srgba(1.0, 0.0, 0.0, 1.0);
const ADD_BUTTON_WIDTH_PX: f32 = 120.0;
const ADD_BUTTON_HEIGHT_PX: f32 = 30.0;
const ADD_BUTTON_MARGIN_PX: f32 = 10.0;
const ADD_BUTTON_FONT_PX: f32 = 14.0;
const ADD_BUTTON_BG_COLOR: Color = Color::srgba(0.3, 0.3, 0.3, 1.0);
pub(super) const SECONDS_PER_MINUTE: f32 = 60.0;
pub(super) const VIDEO_LOOKAHEAD_FRAMES: u32 = 100;

pub(super) type VideoDataHandle = Arc<Mutex<Option<Result<VideoData, String>>>>;
pub(super) type FrameCacheHandle = Arc<Mutex<HashMap<u32, Vec<u8>>>>;

/// Returns whether the background worker needs a seek command to reach `current_frame`.
#[must_use]
pub(super) const fn should_seek_frame(
    current_frame: u32,
    frame_in_cache: bool,
    stream_frame: u32,
    last_seek_frame: Option<u64>,
) -> bool {
    if frame_in_cache {
        return false;
    }
    let lookahead_end = stream_frame.saturating_add(VIDEO_LOOKAHEAD_FRAMES);
    let outside_window = current_frame < stream_frame || current_frame > lookahead_end;
    if !outside_window {
        return false;
    }
    !matches!(last_seek_frame, Some(prev) if prev == current_frame as u64)
}

/// Converts a normalized video timeline progress (`0.0..=1.0`) to a timeline beat.
#[must_use]
pub(super) fn beat_for_progress(video_state: &VideoPlayerState, progress: f32) -> Option<f64> {
    if !progress.is_finite()
        || !video_state.fps.is_finite()
        || video_state.fps <= 0.0
        || !video_state.bpm.is_finite()
        || video_state.bpm <= 0.0
        || video_state.duration_frames == 0
    {
        return None;
    }
    let beats_per_sec = video_state.bpm / SECONDS_PER_MINUTE;
    let duration_seconds = video_state.duration_frames as f32 / video_state.fps;
    let total_beats = duration_seconds * beats_per_sec;
    let offset_beats = (video_state.offset_frames as f32 / video_state.fps) * beats_per_sec;
    let target = f64::from(progress) * f64::from(total_beats) + f64::from(offset_beats);
    target.is_finite().then_some(target)
}

/// A marker at a specific frame in the video.
#[derive(Debug, Clone, Reflect, Default)]
#[reflect(Default)]
pub struct VideoMarker {
    /// The name of the marker.
    pub name: String,
    /// The frame number of the marker.
    pub frame: u32,
}

/// Commands that can be sent to the video background worker.
#[derive(Debug)]
pub enum VideoCommand {
    /// Seek to a specific frame.
    Seek(u32),
    /// Stop the worker.
    Stop,
}

/// Data loaded from a video file, including dimensions and FPS.
#[derive(Debug, Clone)]
pub struct VideoData {
    /// Width of the video in pixels.
    pub width: u32,
    /// Height of the video in pixels.
    pub height: u32,
    /// Frames per second.
    pub fps: f32,
    /// Total duration in frames.
    pub duration_frames: u32,
    /// Current frame being read by the stream.
    pub current_stream_frame: u32,
}

/// RAII guard that stops and joins the background video decoder thread on drop.
#[derive(Debug)]
pub struct VideoWorkerGuard {
    pub(super) sender: mpsc::Sender<VideoCommand>,
    pub(super) handle: Option<JoinHandle<()>>,
}

impl Drop for VideoWorkerGuard {
    fn drop(&mut self) {
        if let Err(err) = self.sender.send(VideoCommand::Stop) {
            tracing::debug!("Video worker channel already closed on drop: {err}");
        }
        if let Some(handle) = self.handle.take()
            && let Err(panic_payload) = handle.join()
        {
            tracing::warn!("Video worker thread panicked during drop: {panic_payload:?}");
        }
    }
}

/// State for the video player widget.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct VideoPlayerState {
    /// Path to the video file.
    pub video_path: String,
    /// Current frame being displayed.
    pub current_frame: u32,
    /// Total duration of the video in frames.
    pub duration_frames: u32,
    /// Frames per second of the video.
    pub fps: f32,
    /// BPM of the project, used for marker color shading.
    pub bpm: f32,
    /// Offset in frames for scoring to picture.
    pub offset_frames: i32,
    /// List of markers in the video.
    pub markers: Vec<VideoMarker>,
    /// Handle to the texture used for displaying video frames.
    pub frame_texture: Option<Handle<Image>>,
    /// Current color of the background.
    pub current_color: [f32; 4],
    /// Target color of the background.
    pub target_color: [f32; 4],
    #[reflect(ignore)]
    pub video_data: VideoDataHandle,
    #[reflect(ignore)]
    pub frame_cache: FrameCacheHandle,
    #[reflect(ignore)]
    pub command_sender: Option<mpsc::Sender<VideoCommand>>,
    #[reflect(ignore)]
    pub worker_guard: Option<VideoWorkerGuard>,
    #[reflect(ignore)]
    pub last_seek_frame: Option<u64>,
    #[reflect(ignore)]
    pub loading_started: bool,
    /// Error message if loading failed.
    pub error: Option<String>,
}

impl Default for VideoPlayerState {
    fn default() -> Self {
        Self {
            video_path: String::new(),
            current_frame: 0,
            duration_frames: DEFAULT_DURATION_FRAMES,
            fps: DEFAULT_FPS,
            bpm: DEFAULT_BPM,
            offset_frames: 0,
            markers: vec![
                VideoMarker {
                    name: "Start".to_string(),
                    frame: 0,
                },
                VideoMarker {
                    name: "Transition".to_string(),
                    frame: DEFAULT_TRANSITION_FRAME,
                },
            ],
            frame_texture: None,
            current_color: DEFAULT_TINT_COLOR,
            target_color: DEFAULT_TINT_COLOR,
            video_data: Arc::new(Mutex::new(None)),
            frame_cache: Arc::new(Mutex::new(HashMap::new())),
            command_sender: None,
            worker_guard: None,
            last_seek_frame: None,
            loading_started: false,
            error: None,
        }
    }
}

impl VideoPlayerState {
    /// Loads markers from a string representation (`frame=N name=Name` per line).
    pub fn load_markers(&mut self, text: &str) {
        self.markers.clear();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            let mut parts = line.splitn(2, ' ');
            if let (Some(frame_part), Some(name_part)) = (parts.next(), parts.next())
                && let (Some(frame_str), Some(name_str)) = (
                    frame_part.strip_prefix("frame="),
                    name_part.strip_prefix("name="),
                )
                && let Ok(frame) = frame_str.parse::<u32>()
            {
                self.markers.push(VideoMarker {
                    name: name_str.to_string(),
                    frame,
                });
            }
        }
    }
}

/// Component tagging the main container of the video player.
#[derive(Component, Debug)]
pub struct VideoPlayerContainer;

/// Component tagging the background of the video frame display.
#[derive(Component, Debug)]
pub struct VideoFrameDisplayBg;

/// Component tagging the button to add a marker.
#[derive(Component, Debug)]
pub struct AddMarkerButton;

/// Component tagging the playhead on the video timeline.
#[derive(Component, Debug)]
pub struct VideoTimelinePlayhead;

/// Component tagging the video timeline frame container.
#[derive(Component, Debug)]
pub struct VideoTimelineFrame;

/// Component for marker visuals on the video timeline.
#[derive(Component, Debug)]
pub struct VideoTimelineMarker {
    /// The frame number this marker corresponds to.
    pub frame: u32,
}

/// A widget that plays video and allows marking frames.
#[derive(Debug)]
pub struct VideoPlayer {
    /// Modifier to apply to the widget.
    pub modifier: Modifier,
    /// Path to the video file to play.
    pub video_path: String,
}

impl VideoPlayer {
    /// Creates a new `VideoPlayer` with the given video path.
    #[must_use]
    pub const fn new(video_path: String) -> Self {
        Self {
            modifier: Modifier::new(),
            video_path,
        }
    }
}

impl HasModifier for VideoPlayer {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[inline]
const fn safe_inv_scale(computed: &ComputedNode) -> f32 {
    let inv = computed.inverse_scale_factor();
    if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    }
}

impl Widget for VideoPlayer {
    fn spawn(
        self,
        parent: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
        env: &VutEnvironment,
    ) -> Entity {
        let marker_name_signal = parent.commands().spawn(Signal::new(String::new())).id();

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
            VideoPlayerContainer,
            VideoPlayerState {
                video_path: self.video_path,
                ..default()
            },
        ));

        self.modifier.apply(&mut cmd);
        let container_entity = cmd.id();

        cmd.with_children(|b| {
            b.spawn((
                Node {
                    width: Val::Percent(DISPLAY_WIDTH_PCT),
                    height: Val::Percent(DISPLAY_HEIGHT_PCT),
                    border: UiRect::all(Val::Px(DISPLAY_BORDER_PX)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BorderColor::all(Color::BLACK),
                BackgroundColor(DISPLAY_BG_COLOR),
                VideoFrameDisplayBg,
            ));

            b.spawn((
                Node {
                    width: Val::Percent(DISPLAY_WIDTH_PCT),
                    height: Val::Px(TIMELINE_HEIGHT_PX),
                    margin: UiRect::vertical(Val::Px(TIMELINE_MARGIN_Y_PX)),
                    justify_content: JustifyContent::FlexStart,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(TIMELINE_BORDER_PX)),
                    ..default()
                },
                BackgroundColor(TIMELINE_BG_COLOR),
                BorderColor::all(Color::BLACK),
                VideoTimelineFrame,
                Interaction::default(),
            ))
            .observe(
                move |trigger: On<PointerClick>,
                      q_window: Query<&Window>,
                      q_node: Query<(
                    &GlobalTransform,
                    Option<&bevy::ui::UiGlobalTransform>,
                    &ComputedNode,
                )>,
                      mut timeline_q: Query<&mut PlaybackPosition>,
                      video_q: Query<&VideoPlayerState>| {
                    if trigger.button != PointerButton::Primary {
                        return;
                    }
                    let Some(window) = q_window.iter().next() else {
                        return;
                    };
                    let Some(cursor_pos) = window.cursor_position() else {
                        return;
                    };
                    let Ok((transform, ui_gt, node)) = q_node.get(trigger.entity) else {
                        return;
                    };
                    let Ok(video_state) = video_q.get(container_entity) else {
                        return;
                    };

                    let inv_scale = safe_inv_scale(node);
                    let size = node.size() * inv_scale;
                    if size.x <= f32::EPSILON {
                        return;
                    }
                    let center = if *transform == GlobalTransform::IDENTITY {
                        ui_gt.map_or(Vec2::ZERO, |gt| gt.translation * inv_scale)
                    } else {
                        transform.translation().truncate()
                    };
                    let top_left = center - size * 0.5;
                    let progress = ((cursor_pos.x - top_left.x) / size.x).clamp(0.0, 1.0);

                    if let Some(target_beat) = beat_for_progress(video_state, progress)
                        && let Some(mut playback_pos) = timeline_q.iter_mut().next()
                        && playback_pos.as_ref().0 != target_beat
                    {
                        playback_pos.0 = target_beat;
                    }
                },
            )
            .with_children(|timeline| {
                timeline.spawn((
                    Node {
                        width: Val::Px(PLAYHEAD_WIDTH_PX),
                        height: Val::Percent(100.0),
                        position_type: PositionType::Absolute,
                        left: Val::Percent(0.0),
                        ..default()
                    },
                    BackgroundColor(PLAYHEAD_COLOR),
                    VideoTimelinePlayhead,
                ));
            });

            TextInput::new()
                .placeholder("Marker name...")
                .bind(marker_name_signal)
                .spawn(b, env);

            b.spawn((
                Button,
                AddMarkerButton,
                Node {
                    width: Val::Px(ADD_BUTTON_WIDTH_PX),
                    height: Val::Px(ADD_BUTTON_HEIGHT_PX),
                    margin: UiRect::all(Val::Px(ADD_BUTTON_MARGIN_PX)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(ADD_BUTTON_BG_COLOR),
            ))
            .with_children(|btn| {
                btn.spawn((
                    Text::new("Add Marker"),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(ADD_BUTTON_FONT_PX),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ));
            })
            .observe(
                move |_trigger: On<PointerClick>,
                      mut video_q: Query<&mut VideoPlayerState>,
                      signal_q: Query<&Signal<String>>,
                      mut commands: Commands| {
                    if let Ok(mut video_state) = video_q.get_mut(container_entity) {
                        let current_frame = video_state.current_frame;
                        let mut marker_name = format!("Marker {}", video_state.markers.len() + 1);

                        if let Ok(signal) = signal_q.get(marker_name_signal)
                            && !signal.value.is_empty()
                        {
                            marker_name.clone_from(&signal.value);
                            commands.set_signal(marker_name_signal, String::new());
                        }

                        video_state.markers.push(VideoMarker {
                            name: marker_name,
                            frame: current_frame,
                        });
                    }
                },
            );
        });

        container_entity
    }
}
