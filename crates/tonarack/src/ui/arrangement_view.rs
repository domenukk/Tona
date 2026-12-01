use bevy::prelude::*;
use vut::Interaction;

use crate::ui::theme::Theme;

pub const DEFAULT_BEAT_WIDTH: f32 = 100.0;
pub const DEFAULT_TRACK_HEIGHT: f32 = 30.0;
pub const DEFAULT_CLIP_LENGTH_BEATS: f64 = 4.0;
pub const ZOOM_STEP_MULTIPLIER: f32 = 0.1;
pub const MIN_BEAT_WIDTH: f32 = 10.0;
pub const MAX_BEAT_WIDTH: f32 = 1000.0;
pub const CROSSFADE_DURATION_BEATS: f64 = 0.1;
pub const CLIP_TOP_OFFSET: f32 = 3.0;
pub const CLIP_HEIGHT_PX: f32 = 24.0;
pub const PANEL_HEIGHT_PX: f32 = 240.0;
pub const PANEL_BOTTOM_OFFSET_PX: f32 = 50.0;
pub const PANEL_BORDER_TOP_PX: f32 = 2.0;
pub const GRID_ROW_HEIGHT_PX: f32 = 30.0;
pub const GRID_ROW_BORDER_PX: f32 = 1.0;
/// Width of the vertical playhead line in pixels.
pub const PLAYHEAD_WIDTH_PX: f32 = 2.0;

#[derive(Resource, Debug)]
pub struct ArrangementViewState {
    pub beat_width: f32,
    pub track_height: f32,
    pub dragging_clip: Option<(usize, f32, f32)>, // (clip_index, initial_cursor_x, initial_cursor_y)
    pub drag_start_beat: f64,
    pub drag_start_track: usize,
}

impl Default for ArrangementViewState {
    fn default() -> Self {
        Self {
            beat_width: DEFAULT_BEAT_WIDTH,
            track_height: DEFAULT_TRACK_HEIGHT,
            dragging_clip: None,
            drag_start_beat: 0.0,
            drag_start_track: 0,
        }
    }
}

#[derive(Component, Debug)]
pub struct ArrangementPanel;

#[derive(Component, Debug)]
pub struct ArrangementClip {
    pub start_beat: f32,
    pub duration_beats: f32,
    pub track_target: usize,
    pub index: usize,
}

pub fn setup_arrangement_view(mut commands: Commands) {
    commands
        .spawn((
            Node {
                display: Display::None,
                left: Val::Px(300.0),
                right: Val::Px(0.0),
                width: Val::Auto,
                height: Val::Px(PANEL_HEIGHT_PX),
                position_type: PositionType::Absolute,
                bottom: Val::Px(PANEL_BOTTOM_OFFSET_PX), // Space for Tape Transport below
                flex_direction: FlexDirection::Column,
                border: UiRect::top(Val::Px(PANEL_BORDER_TOP_PX)),
                ..default()
            },
            BackgroundColor(Theme::BACKGROUND_DARK),
            BorderColor::from(Theme::BORDER_NODE),
            ArrangementPanel,
            bevy::camera::visibility::RenderLayers::layer(1),
            GlobalZIndex(100),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|parent| {
            // Arrangement Grid
            parent
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        ..default()
                    },
                    ArrangementGrid,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|grid| {
                    for _ in 0u16..8 {
                        grid.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(GRID_ROW_HEIGHT_PX),
                                border: UiRect::bottom(Val::Px(GRID_ROW_BORDER_PX)),
                                ..default()
                            },
                            BorderColor::from(Color::srgba(1.0, 1.0, 1.0, 0.1)),
                        ));
                    }

                    // Vertical playhead overlay tracking `Transport::position_beats`.
                    grid.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            width: Val::Px(PLAYHEAD_WIDTH_PX),
                            height: Val::Percent(100.0),
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            ..default()
                        },
                        BackgroundColor(Theme::ACCENT_PRIMARY),
                        GlobalZIndex(101),
                        Playhead,
                    ));
                });
        });
}

#[derive(Component, Debug)]
pub struct ArrangementGrid;

/// Vertical line overlaying the arrangement grid that tracks the transport
/// playback position.
#[derive(Component, Debug)]
pub struct Playhead;

struct ExistingClip<'a> {
    entity: Entity,
    node: Mut<'a, Node>,
    clip: Mut<'a, ArrangementClip>,
    bg_color: Mut<'a, BackgroundColor>,
}

/// Calculates the width, left, and top UI values for an arrangement clip.
#[must_use]
pub fn calculate_clip_layout(
    clip: &audio_engine::data_model::arranger::Clip,
    beat_width: f32,
    track_height: f32,
) -> (Val, Val, Val) {
    let width = Val::Px(clip.length_beats as f32 * beat_width);
    let left = Val::Px(clip.start_beat as f32 * beat_width);
    let top = Val::Px(clip.track_target as f32 * track_height + CLIP_TOP_OFFSET);
    (width, left, top)
}

/// Formats the display label shown inside an arrangement clip block.
#[must_use]
fn format_clip_label(clip: &audio_engine::data_model::arranger::Clip, index: usize) -> String {
    match &clip.data {
        audio_engine::data_model::arranger::ClipData::String(s) => {
            s.rsplit('/').next().unwrap_or(s).to_string()
        }
        audio_engine::data_model::arranger::ClipData::Pattern(p) => {
            format!("Pattern {p}")
        }
        audio_engine::data_model::arranger::ClipData::Midi(_) => {
            format!("MIDI Clip {}", index + 1)
        }
        audio_engine::data_model::arranger::ClipData::Video(v) => {
            format!("Video: {v}")
        }
    }
}

pub fn sync_arrangement_view(
    mut commands: Commands,
    state: Res<crate::core::state::TonaRackState>,
    view_state: Res<ArrangementViewState>,
    grid_query: Query<Entity, With<ArrangementGrid>>,
    mut clip_query: Query<(
        Entity,
        &mut Node,
        &mut ArrangementClip,
        &mut BackgroundColor,
    )>,
    children_query: Query<&Children>,
    mut text_query: Query<&mut Text>,
) {
    let Some(arranger) = state.get_global::<audio_engine::data_model::arranger::ArrangerState>()
    else {
        return;
    };

    let mut existing_clips: Vec<ExistingClip> = clip_query
        .iter_mut()
        .map(|(entity, node, clip, bg_color)| ExistingClip {
            entity,
            node,
            clip,
            bg_color,
        })
        .collect();

    if let Some(grid_entity) = grid_query.iter().next() {
        for (i, clip) in arranger.clips.iter().enumerate() {
            let (width, left, top) =
                calculate_clip_layout(clip, view_state.beat_width, view_state.track_height);
            let clip_color = match clip.track_target % 4 {
                0 => Color::srgb(0.95, 0.45, 0.2),  // Warm Orange (Drums)
                1 => Color::srgb(0.2, 0.65, 0.95),  // Electric Blue (Bass)
                2 => Color::srgb(0.85, 0.35, 0.85), // Purple/Magenta (Lead)
                _ => Theme::TE_GREEN,               // Mint Green (Pads/FX)
            };
            let clip_label = format_clip_label(clip, i);

            if i < existing_clips.len() {
                // Update existing
                let item = &mut existing_clips[i];
                if item.node.width != width {
                    item.node.width = width;
                }
                if item.node.left != left {
                    item.node.left = left;
                }
                if item.node.top != top {
                    item.node.top = top;
                }
                if item.bg_color.0 != clip_color {
                    item.bg_color.0 = clip_color;
                }
                item.clip.start_beat = clip.start_beat as f32;
                item.clip.duration_beats = clip.length_beats as f32;
                item.clip.track_target = clip.track_target;
                item.clip.index = i;
                if let Ok(children) = children_query.get(item.entity) {
                    for &child in children {
                        if let Ok(mut text) = text_query.get_mut(child)
                            && **text != clip_label
                        {
                            (**text).clone_from(&clip_label);
                        }
                    }
                }
            } else {
                // Spawn new
                commands.entity(grid_entity).with_children(|grid| {
                    grid.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            width,
                            height: Val::Px(CLIP_HEIGHT_PX),
                            left,
                            top,
                            border_radius: BorderRadius::all(Val::Px(3.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            padding: UiRect::horizontal(Val::Px(6.0)),
                            align_items: AlignItems::Center,
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(clip_color),
                        BorderColor::from(Color::srgba(1.0, 1.0, 1.0, 0.28)),
                        ArrangementClip {
                            start_beat: clip.start_beat as f32,
                            duration_beats: clip.length_beats as f32,
                            track_target: clip.track_target,
                            index: i,
                        },
                        Interaction::default(),
                    ))
                    .with_children(|clip_node| {
                        clip_node.spawn((
                            Text::new(clip_label),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(10.0),
                                ..default()
                            },
                            TextColor(Color::srgb(0.06, 0.06, 0.08)),
                        ));
                    });
                });
            }
        }

        // Despawn excess
        if existing_clips.len() > arranger.clips.len() {
            for item in existing_clips.iter().skip(arranger.clips.len()) {
                crate::ui::despawn_with_children(&mut commands, item.entity, &children_query);
            }
        }
    }
}

/// Computes the playhead's left offset (in px) for a given beat position.
#[must_use]
pub fn calculate_playhead_left(position_beats: f64, beat_width: f32) -> f32 {
    (position_beats as f32 * beat_width).max(0.0)
}

/// Moves the playhead line to reflect the current transport position.
fn update_playhead(
    transport: Res<crate::audio::music::Transport>,
    view_state: Res<ArrangementViewState>,
    mut playhead_query: Query<&mut Node, With<Playhead>>,
) {
    let left = calculate_playhead_left(transport.position_beats, view_state.beat_width);
    for mut node in &mut playhead_query {
        node.left = Val::Px(left);
    }
}

#[derive(Debug)]
pub struct ArrangementPlugin;

impl Plugin for ArrangementPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BpmAnalysisChannel>();
        app.init_resource::<ArrangementViewState>();
        app.add_systems(Startup, setup_arrangement_view);
        app.add_systems(
            Update,
            (
                sync_arrangement_view,
                update_playhead,
                handle_arrangement_drag_and_zoom,
                handle_audio_drop,
                poll_bpm_analysis,
            ),
        );
    }
}

#[derive(Resource)]
struct BpmAnalysisChannel {
    sender: crossbeam_channel::Sender<(String, f32, f32)>,
    receiver: crossbeam_channel::Receiver<(String, f32, f32)>,
}

impl Default for BpmAnalysisChannel {
    fn default() -> Self {
        let (sender, receiver) = crossbeam_channel::unbounded();
        Self { sender, receiver }
    }
}

/// Supported audio file extensions for arrangement drag-and-drop.
const SUPPORTED_AUDIO_EXTENSIONS: &[&str] = &["wav", "mp3", "flac"];

/// Checks if the audio file extension is supported for arrangement drop (case-insensitive).
#[must_use]
pub fn is_supported_audio_ext(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            SUPPORTED_AUDIO_EXTENSIONS
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        })
}

/// Creates an initial arrangement clip for a dropped audio file.
#[must_use]
pub const fn create_initial_audio_clip(
    path_str: String,
) -> audio_engine::data_model::arranger::Clip {
    audio_engine::data_model::arranger::Clip {
        start_beat: 0.0,
        length_beats: DEFAULT_CLIP_LENGTH_BEATS,
        start_bar: 0,
        length_bars: 1,
        track_target: 0,
        data: audio_engine::data_model::arranger::ClipData::String(path_str),
        preset_override: None,
        detected_bpm: None,
        target_duration_beats: None,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        warp_mode: audio_engine::data_model::arranger::WarpMode::None,
        warp_markers: Vec::new(),
        pitch_curve: None,
        length_override: None,
        dynamic_length_variations: Vec::new(),
    }
}

/// Computes audio duration in seconds, returning `None` when `sample_rate == 0` or `channels == 0`.
#[must_use]
pub const fn compute_decoded_duration_secs(
    sample_count: usize,
    sample_rate: u32,
    channels: u32,
) -> Option<f32> {
    if sample_rate == 0 || channels == 0 {
        return None;
    }
    Some((sample_count as f32) / (sample_rate as f32) / (channels as f32))
}

/// Decodes an audio file and estimates its BPM and duration in seconds.
#[must_use]
pub fn analyze_audio_file_bpm(path: &std::path::Path) -> Option<(f32, f32)> {
    match crate::audio::decoder::decode_audio_file(path) {
        Ok(decoded) => {
            let duration_secs = compute_decoded_duration_secs(
                decoded.samples.len(),
                decoded.sample_rate,
                decoded.channels,
            )?;
            audio_engine::dsp::analysis::estimate_bpm_from_samples(
                &decoded.samples,
                decoded.sample_rate,
                decoded.channels,
            )
            .map(|bpm| (bpm, duration_secs))
        }
        Err(err) => {
            debug!("analyze_audio_file_bpm failed for {path:?}: {err}");
            None
        }
    }
}

fn handle_audio_drop(
    mut events: MessageReader<bevy::window::FileDragAndDrop>,
    channel: Res<BpmAnalysisChannel>,
    mut state: ResMut<crate::core::state::TonaRackState>,
    backend: Res<crate::audio::backend::AudioBackend>,
) {
    for event in events.read() {
        if let bevy::window::FileDragAndDrop::DroppedFile { path_buf, .. } = event
            && is_supported_audio_ext(path_buf)
        {
            info!("Dropped audio file in arranger: {:?}", path_buf);

            let path_str = path_buf.to_string_lossy().to_string();

            // Create a clip immediately
            if let Some(arranger) =
                state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
            {
                let new_clip = create_initial_audio_clip(path_str.clone());
                arranger.clips.push(new_clip);

                // Send update to audio thread
                if let Err(e) = backend.command_sender.send(
                    crate::audio::backend::AudioCommand::UpdateArranger(Box::new(arranger.clone())),
                ) {
                    warn!(
                        "ArrangementView: Failed to send UpdateArranger command to audio thread: {:?}",
                        e
                    );
                }
            }

            let sender = channel.sender.clone();
            let path_clone = path_buf.clone();

            // Spawn background thread for analysis
            std::thread::spawn(move || {
                if let Some((bpm, duration_secs)) = analyze_audio_file_bpm(&path_clone)
                    && let Err(e) = sender.send((path_str, bpm, duration_secs))
                {
                    warn!(
                        "ArrangementView: Failed to send BPM analysis result to Bevy channel: {:?}",
                        e
                    );
                }
            });
        }
    }
}

/// Applies BPM analysis results to the matching clip in the arranger state.
pub fn apply_bpm_analysis_to_arranger(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    path: &str,
    bpm: f32,
    duration_secs: f32,
) -> bool {
    let mut updated = false;
    for clip in &mut arranger.clips {
        if let audio_engine::data_model::arranger::ClipData::String(s) = &clip.data
            && s == path
        {
            clip.detected_bpm = Some(bpm);
            // Update length in beats based on detected BPM
            let length_beats = f64::from(duration_secs) * f64::from(bpm) / 60.0;
            clip.length_beats = length_beats;
            info!(
                "Updated clip for path {} with BPM: {}, length: {}",
                path, bpm, length_beats
            );
            updated = true;
        }
    }
    updated
}

fn poll_bpm_analysis(
    mut state: ResMut<crate::core::state::TonaRackState>,
    channel: Res<BpmAnalysisChannel>,
    backend: Res<crate::audio::backend::AudioBackend>,
) {
    while let Ok((path, bpm, duration_secs)) = channel.receiver.try_recv() {
        if let Some(arranger) =
            state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
            && apply_bpm_analysis_to_arranger(arranger, &path, bpm, duration_secs)
        {
            // Send update to audio thread
            if let Err(e) =
                backend
                    .command_sender
                    .send(crate::audio::backend::AudioCommand::UpdateArranger(
                        Box::new(arranger.clone()),
                    ))
            {
                warn!(
                    "ArrangementView: Failed to send UpdateArranger command to audio thread: {:?}",
                    e
                );
            }
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct ArrangementDragZoomParams<'w, 's> {
    state: ResMut<'w, crate::core::state::TonaRackState>,
    backend: Res<'w, crate::audio::backend::AudioBackend>,
    view_state: ResMut<'w, ArrangementViewState>,
    mouse_wheel: MessageReader<'w, 's, bevy::input::mouse::MouseWheel>,
    mouse_button: Res<'w, ButtonInput<MouseButton>>,
    windows: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    panel_query: Query<'w, 's, &'static Node, With<ArrangementPanel>>,
    query: Query<'w, 's, (&'static Interaction, &'static ArrangementClip)>,
    input_guard: crate::ui::keybindings::TextInputOrModalGuard<'w, 's>,
}

impl std::fmt::Debug for ArrangementDragZoomParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArrangementDragZoomParams")
            .finish_non_exhaustive()
    }
}

/// Calculates the new zoom beat width based on current beat width and wheel delta.
#[must_use]
pub fn calculate_new_zoom(current_beat_width: f32, wheel_delta: f32) -> f32 {
    (current_beat_width * (1.0 + wheel_delta * ZOOM_STEP_MULTIPLIER))
        .clamp(MIN_BEAT_WIDTH, MAX_BEAT_WIDTH)
}

/// Applies a sound swap (preset change) to a clip in the arranger state based on wheel delta.
pub fn apply_sound_swap(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    clip_index: usize,
    wheel_delta: f32,
) -> Option<u8> {
    const DEFAULT_CLIP_PRESET_INDEX: u8 = 0;
    let arranger_clip = arranger.clips.get_mut(clip_index)?;
    let current = arranger_clip
        .preset_override
        .unwrap_or(DEFAULT_CLIP_PRESET_INDEX);
    let new_preset = if wheel_delta > 0.0 {
        current.saturating_add(1)
    } else {
        current.saturating_sub(1)
    };
    arranger_clip.preset_override = Some(new_preset);
    Some(new_preset)
}

/// Slices a clip in the arranger state into two equal halves.
pub fn apply_clip_slice(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    clip_index: usize,
) -> bool {
    let Some(orig) = arranger.clips.get_mut(clip_index) else {
        return false;
    };
    let half = orig.length_beats * 0.5;
    orig.length_beats = half;
    let mut second = orig.clone();
    second.start_beat += half;
    second.length_beats = half;
    arranger.clips.push(second);
    true
}

/// Toggles crossfade on a clip in the arranger state between 0.0 and 0.1 beats.
pub fn toggle_clip_crossfade(
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    clip_index: usize,
) -> Option<f64> {
    let clip = arranger.clips.get_mut(clip_index)?;
    let fade = if clip.fade_in_beats == 0.0 {
        CROSSFADE_DURATION_BEATS
    } else {
        0.0
    };
    clip.fade_in_beats = fade;
    clip.fade_out_beats = fade;
    Some(fade)
}

/// Initiates dragging for a clip in the arrangement view.
pub fn initiate_clip_drag(
    view_state: &mut ArrangementViewState,
    arranger: &audio_engine::data_model::arranger::ArrangerState,
    clip_index: usize,
    cursor_pos: Vec2,
) -> bool {
    if clip_index < arranger.clips.len() {
        view_state.dragging_clip = Some((clip_index, cursor_pos.x, cursor_pos.y));
        view_state.drag_start_beat = arranger.clips[clip_index].start_beat;
        view_state.drag_start_track = arranger.clips[clip_index].track_target;
        true
    } else {
        false
    }
}

/// Updates the position of a dragging clip based on cursor movement.
pub fn update_clip_drag(
    view_state: &ArrangementViewState,
    arranger: &mut audio_engine::data_model::arranger::ArrangerState,
    cursor_pos: Vec2,
) -> bool {
    if let Some((idx, start_x, start_y)) = view_state.dragging_clip
        && idx < arranger.clips.len()
    {
        let dx = cursor_pos.x - start_x;
        let dy = cursor_pos.y - start_y;

        let beat_shift = f64::from(dx / view_state.beat_width);
        let track_shift = (dy / view_state.track_height).round() as i32;

        arranger.clips[idx].start_beat = (view_state.drag_start_beat + beat_shift).max(0.0);
        arranger.clips[idx].track_target =
            (view_state.drag_start_track as i32 + track_shift).max(0) as usize;
        return true;
    }
    false
}

/// Sends an arranger state update to the audio backend.
fn send_arranger_update(
    backend: &crate::audio::backend::AudioBackend,
    arranger: &audio_engine::data_model::arranger::ArrangerState,
) {
    if let Err(e) =
        backend
            .command_sender
            .send(crate::audio::backend::AudioCommand::UpdateArranger(
                Box::new(arranger.clone()),
            ))
    {
        warn!(
            "ArrangementView: Failed to send UpdateArranger command to audio thread: {:?}",
            e
        );
    }
}

/// Handles scroll-wheel sound swap on pressed clips.
fn handle_clip_sound_swap_interaction(
    state: &mut crate::core::state::TonaRackState,
    backend: &crate::audio::backend::AudioBackend,
    query: &Query<(&Interaction, &ArrangementClip)>,
    wheel_delta: f32,
) {
    for (interaction, clip) in query {
        if *interaction == Interaction::Pressed
            && let Some(arranger) =
                state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
            && let Some(new_preset) = apply_sound_swap(arranger, clip.index, wheel_delta)
        {
            info!(
                "Sound Swap: Updated clip at track {}, beat {} to preset {}",
                clip.track_target, clip.start_beat, new_preset
            );
            send_arranger_update(backend, arranger);
        }
    }
}

/// Handles S-key slicing on hovered/pressed clips.
fn handle_clip_slicing_interaction(
    state: &mut crate::core::state::TonaRackState,
    backend: &crate::audio::backend::AudioBackend,
    query: &Query<(&Interaction, &ArrangementClip)>,
) {
    for (interaction, clip) in query {
        if (*interaction == Interaction::Hovered || *interaction == Interaction::Pressed)
            && let Some(arranger) =
                state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
            && apply_clip_slice(arranger, clip.index)
        {
            send_arranger_update(backend, arranger);
            break;
        }
    }
}

/// Handles X-key crossfade toggle on hovered/pressed clips.
fn handle_clip_crossfade_interaction(
    state: &mut crate::core::state::TonaRackState,
    backend: &crate::audio::backend::AudioBackend,
    query: &Query<(&Interaction, &ArrangementClip)>,
) {
    for (interaction, clip) in query {
        if (*interaction == Interaction::Hovered || *interaction == Interaction::Pressed)
            && let Some(arranger) =
                state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
            && let Some(fade) = toggle_clip_crossfade(arranger, clip.index)
        {
            info!(
                "Crossfade triggered for clip at track {}, start_beat {} (fade: {})",
                clip.track_target, clip.start_beat, fade
            );
            send_arranger_update(backend, arranger);
        }
    }
}

/// Handles clip drag start, continue, and release.
fn handle_clip_dragging(
    state: &mut crate::core::state::TonaRackState,
    backend: &crate::audio::backend::AudioBackend,
    view_state: &mut ArrangementViewState,
    mouse_button: &ButtonInput<MouseButton>,
    query: &Query<(&Interaction, &ArrangementClip)>,
    cursor: Vec2,
) {
    // Drag start
    if mouse_button.just_pressed(MouseButton::Left) {
        for (interaction, clip) in query {
            if (*interaction == Interaction::Pressed || *interaction == Interaction::Hovered)
                && let Some(arranger) =
                    state.get_global::<audio_engine::data_model::arranger::ArrangerState>()
                && initiate_clip_drag(view_state, arranger, clip.index, cursor)
            {
                break;
            }
        }
    }

    // Dragging
    if mouse_button.pressed(MouseButton::Left)
        && let Some(arranger) =
            state.get_global_mut::<audio_engine::data_model::arranger::ArrangerState>()
    {
        update_clip_drag(view_state, arranger, cursor);
    }

    // Drag end
    if mouse_button.just_released(MouseButton::Left) && view_state.dragging_clip.is_some() {
        if let Some(arranger) =
            state.get_global::<audio_engine::data_model::arranger::ArrangerState>()
        {
            send_arranger_update(backend, arranger);
        }
        view_state.dragging_clip = None;
    }
}

pub fn handle_arrangement_drag_and_zoom(mut params: ArrangementDragZoomParams) {
    let panel_visible = params
        .panel_query
        .iter()
        .any(|node| node.display != Display::None);
    if !panel_visible || params.input_guard.is_blocking_shortcuts() {
        params.mouse_wheel.clear();
        if params.view_state.dragging_clip.is_some() {
            params.view_state.dragging_clip = None;
        }
        return;
    }

    let cursor_pos = params
        .windows
        .iter()
        .next()
        .and_then(bevy::window::Window::cursor_position);

    let mut wheel_delta = 0.0;
    for event in params.mouse_wheel.read() {
        wheel_delta += event.y;
    }

    if wheel_delta != 0.0
        && params.keys.any_pressed([
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
        ])
    {
        params.view_state.beat_width =
            calculate_new_zoom(params.view_state.beat_width, wheel_delta);
        return;
    }

    if wheel_delta != 0.0 {
        handle_clip_sound_swap_interaction(
            &mut params.state,
            &params.backend,
            &params.query,
            wheel_delta,
        );
    }

    let no_modifier = !params.keys.any_pressed([
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::AltLeft,
        KeyCode::AltRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
    ]);

    // Slice (unmodified S key, so Ctrl+S / Cmd+S Save never slices clips)
    if no_modifier && params.keys.just_pressed(KeyCode::KeyS) {
        handle_clip_slicing_interaction(&mut params.state, &params.backend, &params.query);
    }

    // Crossfade (unmodified X key, so Ctrl+X / Cmd+X Cut never toggles crossfade)
    if no_modifier && params.keys.just_pressed(KeyCode::KeyX) {
        handle_clip_crossfade_interaction(&mut params.state, &params.backend, &params.query);
    }

    if let Some(cursor) = cursor_pos {
        handle_clip_dragging(
            &mut params.state,
            &params.backend,
            &mut params.view_state,
            &params.mouse_button,
            &params.query,
            cursor,
        );
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use audio_engine::data_model::arranger::{ArrangerState, ClipData};

    use super::*;

    #[test]
    fn test_is_supported_audio_ext() {
        assert!(is_supported_audio_ext(&PathBuf::from("test.wav")));
        assert!(is_supported_audio_ext(&PathBuf::from("TEST.WAV")));
        assert!(is_supported_audio_ext(&PathBuf::from("test.mp3")));
        assert!(is_supported_audio_ext(&PathBuf::from("Track.Mp3")));
        assert!(is_supported_audio_ext(&PathBuf::from("test.flac")));
        assert!(is_supported_audio_ext(&PathBuf::from("LOOP.FLAC")));
        assert!(!is_supported_audio_ext(&PathBuf::from("test.txt")));
    }

    #[test]
    fn test_compute_decoded_duration_secs_guards_zero() {
        assert_eq!(compute_decoded_duration_secs(48_000, 0, 2), None);
        assert_eq!(compute_decoded_duration_secs(48_000, 48_000, 0), None);
        assert_eq!(compute_decoded_duration_secs(96_000, 48_000, 2), Some(1.0));
    }

    #[test]
    fn test_create_initial_audio_clip() {
        let clip = create_initial_audio_clip("assets/audio/test.wav".to_string());
        assert_eq!(clip.start_beat, 0.0);
        assert_eq!(clip.length_beats, DEFAULT_CLIP_LENGTH_BEATS);
        assert!(matches!(clip.data, ClipData::String(ref s) if s == "assets/audio/test.wav"));
    }

    #[test]
    fn test_analyze_audio_file_bpm() {
        // Test with invalid path
        let res = analyze_audio_file_bpm(&PathBuf::from("non_existent.wav"));
        assert!(res.is_none());

        // Test with valid path if it exists
        let valid_path = PathBuf::from("assets/audio/test_beep.wav");
        if valid_path.exists() {
            let res = analyze_audio_file_bpm(&valid_path);
            assert!(res.is_some());
        }
    }

    #[test]
    fn test_apply_bpm_analysis_to_arranger() {
        let mut arranger = ArrangerState {
            clips: vec![create_initial_audio_clip("test.wav".to_string())],
            ..Default::default()
        };
        let updated = apply_bpm_analysis_to_arranger(&mut arranger, "test.wav", 120.0, 2.0);
        assert!(updated);
        assert_eq!(arranger.clips[0].detected_bpm, Some(120.0));
        assert_eq!(arranger.clips[0].length_beats, 4.0); // 2.0 * 120 / 60 = 4.0

        // Test non-matching path
        let updated = apply_bpm_analysis_to_arranger(&mut arranger, "other.wav", 130.0, 2.0);
        assert!(!updated);
    }

    #[test]
    fn test_calculate_new_zoom() {
        let zoom = calculate_new_zoom(100.0, 1.0);
        assert_eq!(zoom, 110.0);
        let zoom_min = calculate_new_zoom(10.0, -10.0);
        assert_eq!(zoom_min, MIN_BEAT_WIDTH);
    }

    #[test]
    fn test_apply_sound_swap() {
        let mut arranger = ArrangerState {
            clips: vec![create_initial_audio_clip("test.wav".to_string())],
            ..Default::default()
        };
        let preset = apply_sound_swap(&mut arranger, 0, 1.0);
        assert_eq!(preset, Some(1));
        assert_eq!(arranger.clips[0].preset_override, Some(1));

        let preset = apply_sound_swap(&mut arranger, 0, -1.0);
        assert_eq!(preset, Some(0));
        assert_eq!(arranger.clips[0].preset_override, Some(0));

        let invalid = apply_sound_swap(&mut arranger, 99, 1.0);
        assert_eq!(invalid, None);
    }

    #[test]
    fn test_apply_clip_slice() {
        let mut arranger = ArrangerState {
            clips: vec![create_initial_audio_clip("test.wav".to_string())],
            ..Default::default()
        };
        let sliced = apply_clip_slice(&mut arranger, 0);
        assert!(sliced);
        assert_eq!(arranger.clips.len(), 2);
        assert_eq!(arranger.clips[0].length_beats, 2.0);
        assert_eq!(arranger.clips[1].start_beat, 2.0);
        assert_eq!(arranger.clips[1].length_beats, 2.0);

        let invalid = apply_clip_slice(&mut arranger, 99);
        assert!(!invalid);
    }

    #[test]
    fn test_toggle_clip_crossfade() {
        let mut arranger = ArrangerState {
            clips: vec![create_initial_audio_clip("test.wav".to_string())],
            ..Default::default()
        };
        let fade = toggle_clip_crossfade(&mut arranger, 0);
        assert_eq!(fade, Some(CROSSFADE_DURATION_BEATS));
        assert_eq!(arranger.clips[0].fade_in_beats, CROSSFADE_DURATION_BEATS);

        let fade = toggle_clip_crossfade(&mut arranger, 0);
        assert_eq!(fade, Some(0.0));
        assert_eq!(arranger.clips[0].fade_in_beats, 0.0);

        let invalid = toggle_clip_crossfade(&mut arranger, 99);
        assert_eq!(invalid, None);
    }

    #[test]
    fn test_initiate_and_update_clip_drag() {
        let mut arranger = ArrangerState {
            clips: vec![create_initial_audio_clip("test.wav".to_string())],
            ..Default::default()
        };
        let mut view_state = ArrangementViewState::default();

        let initiated = initiate_clip_drag(&mut view_state, &arranger, 0, Vec2::new(100.0, 30.0));
        assert!(initiated);
        assert!(view_state.dragging_clip.is_some());

        let updated = update_clip_drag(&view_state, &mut arranger, Vec2::new(200.0, 60.0));
        assert!(updated);
        assert_eq!(arranger.clips[0].start_beat, 1.0); // (200 - 100) / 100 = 1.0
        assert_eq!(arranger.clips[0].track_target, 1); // (60 - 30) / 30 = 1

        let invalid = initiate_clip_drag(&mut view_state, &arranger, 99, Vec2::new(100.0, 30.0));
        assert!(!invalid);
    }

    #[test]
    fn test_calculate_clip_layout() {
        let clip = create_initial_audio_clip("test.wav".to_string());
        let (width, left, top) =
            calculate_clip_layout(&clip, DEFAULT_BEAT_WIDTH, DEFAULT_TRACK_HEIGHT);
        assert_eq!(width, Val::Px(400.0));
        assert_eq!(left, Val::Px(0.0));
        assert_eq!(top, Val::Px(CLIP_TOP_OFFSET));
    }

    #[test]
    fn test_calculate_playhead_left() {
        // At beat 0 the playhead sits at the very left.
        assert_eq!(calculate_playhead_left(0.0, DEFAULT_BEAT_WIDTH), 0.0);
        // At beat 2 with 100px/beat the playhead is 200px from the left.
        assert_eq!(calculate_playhead_left(2.0, DEFAULT_BEAT_WIDTH), 200.0);
        // Negative positions are clamped to 0.
        assert_eq!(calculate_playhead_left(-5.0, DEFAULT_BEAT_WIDTH), 0.0);
    }

    #[test]
    fn test_sync_arrangement_view_updates_reused_clip_label() {
        let mut app = App::new();
        let mut state = crate::core::state::TonaRackState::default();
        state.insert_global(Box::new(ArrangerState {
            clips: vec![create_initial_audio_clip("assets/old_loop.wav".to_string())],
            ..Default::default()
        }));
        app.insert_resource(state);
        app.init_resource::<ArrangementViewState>();
        app.add_systems(Update, sync_arrangement_view);

        app.world_mut().spawn((Node::default(), ArrangementGrid));
        app.update();

        // Replace clip 0 data and sync again (reuses existing clip entity).
        {
            let mut state = app
                .world_mut()
                .resource_mut::<crate::core::state::TonaRackState>();
            let arranger = state
                .get_global_mut::<ArrangerState>()
                .expect("ArrangerState must exist");
            arranger.clips[0].data = ClipData::String("assets/new_kick.wav".to_string());
        }
        app.update();

        let labels: Vec<String> = app
            .world_mut()
            .query::<&Text>()
            .iter(app.world())
            .map(|t| t.as_str().to_string())
            .collect();
        assert_eq!(
            labels,
            vec!["new_kick.wav".to_string()],
            "Reused clip entity must update its child Text label"
        );
    }

    #[test]
    fn test_arrangement_shortcuts_ignored_when_hidden_or_modified() {
        let mut app = App::new();
        let mut state = crate::core::state::TonaRackState::default();
        state.insert_global(Box::new(ArrangerState {
            clips: vec![create_initial_audio_clip("loop.wav".to_string())],
            ..Default::default()
        }));
        app.insert_resource(state);
        app.insert_resource(crate::audio::backend::AudioBackend::default());
        app.init_resource::<ArrangementViewState>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        app.add_message::<bevy::input::mouse::MouseWheel>();
        app.add_systems(Update, handle_arrangement_drag_and_zoom);

        let panel = app
            .world_mut()
            .spawn((
                Node {
                    display: Display::None,
                    ..default()
                },
                ArrangementPanel,
            ))
            .id();
        app.world_mut().spawn((
            Interaction::Hovered,
            ArrangementClip {
                start_beat: 0.0,
                duration_beats: 4.0,
                track_target: 0,
                index: 0,
            },
        ));

        // 1. Hidden panel must ignore unmodified KeyS.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyS);
        app.update();
        assert_eq!(
            app.world()
                .resource::<crate::core::state::TonaRackState>()
                .get_global::<ArrangerState>()
                .unwrap()
                .clips
                .len(),
            1,
            "Hidden ArrangementPanel must ignore KeyS slice shortcut"
        );

        // 2. Visible panel must still ignore Ctrl+S (Save shortcut) and Super+X (Cut shortcut).
        app.world_mut().get_mut::<Node>(panel).unwrap().display = Display::Flex;
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(KeyCode::ControlLeft);
            keys.press(KeyCode::KeyS);
            keys.press(KeyCode::KeyX);
        }
        app.update();
        {
            let state = app.world().resource::<crate::core::state::TonaRackState>();
            let arranger = state.get_global::<ArrangerState>().unwrap();
            assert_eq!(arranger.clips.len(), 1, "Ctrl+S must not slice clips");
            assert_eq!(
                arranger.clips[0].fade_in_beats, 0.0,
                "Ctrl+X must not toggle clip crossfade"
            );
        }

        // 3. Visible panel with unmodified KeyS slices clip into two halves.
        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(KeyCode::KeyS);
        }
        app.update();
        assert_eq!(
            app.world()
                .resource::<crate::core::state::TonaRackState>()
                .get_global::<ArrangerState>()
                .unwrap()
                .clips
                .len(),
            2,
            "Visible ArrangementPanel must slice clip on unmodified KeyS"
        );
    }
}
