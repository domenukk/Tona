use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_picking::prelude::{PointerButton, PointerClick};
use tracing::{error, warn};
use vut::Interaction;

use super::{
    DEFAULT_TINT_COLOR, SECONDS_PER_MINUTE, VideoCommand, VideoFrameDisplayBg, VideoMarker,
    VideoPlayerState, VideoTimelineFrame, VideoTimelineMarker, VideoTimelinePlayhead,
    beat_for_progress, should_seek_frame,
};
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
use super::{VideoWorkerGuard, worker::video_worker};
use crate::widgets::arrangement_timeline::PlaybackPosition;

const DEFAULT_VIDEO_WIDTH: u32 = 320;
const DEFAULT_VIDEO_HEIGHT: u32 = 240;
const RGBA_CHANNELS: usize = 4;
const OPAQUE_ALPHA_U8: u8 = 255;
const BYTE_CHANNEL_SCALE: f32 = 255.0;
const PERCENT_SCALE: f32 = 100.0;
const COLOR_SMOOTHING_RATE: f32 = 2.0;
const COLOR_SNAP_EPSILON: f32 = 1e-5;
const MARKER_HASH_MODULUS: u32 = 255;
const MARKER_GREEN_MULTIPLIER: u32 = 2;
const MARKER_BLUE_MULTIPLIER: u32 = 3;
const MARKER_WIDTH_PX: f32 = 4.0;
const MARKER_COLOR: Color = Color::srgba(0.0, 1.0, 0.0, 0.8);

type SyncedMarkersSnapshot = Option<(Entity, u32, Vec<(u32, String)>)>;

#[derive(SystemParam)]
pub struct VideoPlayerParams<'w, 's> {
    pub timeline_q: Query<'w, 's, &'static PlaybackPosition>,
    pub video_q: Query<'w, 's, &'static mut VideoPlayerState>,
    pub playhead_q: Query<'w, 's, &'static mut Node, With<VideoTimelinePlayhead>>,
    pub images: ResMut<'w, Assets<Image>>,
    pub bg_entity_q: Query<'w, 's, Entity, With<VideoFrameDisplayBg>>,
}

impl core::fmt::Debug for VideoPlayerParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VideoPlayerParams").finish_non_exhaustive()
    }
}

fn update_video_params(video_state: &mut Mut<'_, VideoPlayerState>) {
    let mut error_to_set = None;
    let new_video_params = match video_state.as_ref().video_data.lock() {
        Ok(lock) => match lock.as_ref() {
            Some(Ok(data)) => Some((data.fps, data.duration_frames)),
            Some(Err(err)) => {
                error_to_set = Some(err.clone());
                None
            }
            None => None,
        },
        Err(err) => {
            warn!("Video metadata mutex poisoned in update_video_params: {err}");
            None
        }
    };

    if let Some(err) = error_to_set
        && video_state.as_ref().error.as_deref() != Some(err.as_str())
    {
        video_state.error = Some(err);
    }

    if let Some((fps, duration)) = new_video_params {
        if fps.is_finite() && fps > 0.0 && video_state.as_ref().fps != fps {
            video_state.fps = fps;
        }
        if duration > 0 && video_state.as_ref().duration_frames != duration {
            video_state.duration_frames = duration;
        }
    }
}

#[cfg(not(feature = "video"))]
const VIDEO_FEATURE_DISABLED_MSG: &str =
    "Video decoding is disabled: enable the opt-in `vut-audio/video` Cargo feature";

#[cfg(all(feature = "video", target_arch = "wasm32"))]
const VIDEO_WASM_UNSUPPORTED_MSG: &str =
    "Local file background video decoding is unavailable on wasm32 targets";

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
fn start_loading_worker(video_state: &mut Mut<'_, VideoPlayerState>) {
    if !video_state.as_ref().loading_started && !video_state.as_ref().video_path.is_empty() {
        video_state.loading_started = true;
        let path = video_state.video_path.clone();
        let video_data_arc = video_state.video_data.clone();
        let frame_cache = video_state.frame_cache.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            video_worker(path, rx, frame_cache, video_data_arc);
        });
        video_state.worker_guard = Some(VideoWorkerGuard {
            sender: tx.clone(),
            handle: Some(handle),
        });
        video_state.command_sender = Some(tx);
    }
}

#[cfg(all(feature = "video", target_arch = "wasm32"))]
fn start_loading_worker(video_state: &mut Mut<'_, VideoPlayerState>) {
    if !video_state.as_ref().loading_started && !video_state.as_ref().video_path.is_empty() {
        video_state.loading_started = true;
        video_state.error = Some(String::from(VIDEO_WASM_UNSUPPORTED_MSG));
        warn!(
            path = %video_state.video_path,
            "{VIDEO_WASM_UNSUPPORTED_MSG}"
        );
        match video_state.video_data.lock() {
            Ok(mut guard) => *guard = Some(Err(String::from(VIDEO_WASM_UNSUPPORTED_MSG))),
            Err(err) => {
                error!("Video metadata mutex poisoned while reporting wasm32 state: {err}");
            }
        }
    }
}

#[cfg(not(feature = "video"))]
fn start_loading_worker(video_state: &mut Mut<'_, VideoPlayerState>) {
    if !video_state.as_ref().loading_started && !video_state.as_ref().video_path.is_empty() {
        video_state.loading_started = true;
        video_state.error = Some(String::from(VIDEO_FEATURE_DISABLED_MSG));
        warn!(
            path = %video_state.video_path,
            "{VIDEO_FEATURE_DISABLED_MSG}"
        );
        match video_state.video_data.lock() {
            Ok(mut guard) => *guard = Some(Err(String::from(VIDEO_FEATURE_DISABLED_MSG))),
            Err(err) => {
                error!("Video metadata mutex poisoned while reporting feature state: {err}");
            }
        }
    }
}

fn update_playhead_and_color(
    video_state: &mut Mut<'_, VideoPlayerState>,
    current_frame: u32,
    delta_secs: f32,
    playhead_q: &mut Query<&mut Node, With<VideoTimelinePlayhead>>,
) {
    let duration_frames = video_state.as_ref().duration_frames;
    let progress = if duration_frames > 0 {
        (current_frame as f32 / duration_frames as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let next_left = Val::Percent(progress * PERCENT_SCALE);

    for mut playhead_node in playhead_q {
        if playhead_node.as_ref().left != next_left {
            playhead_node.left = next_left;
        }
    }

    let target_color = video_state
        .as_ref()
        .markers
        .iter()
        .filter(|m| m.frame <= current_frame)
        .max_by_key(|m| m.frame)
        .map_or(DEFAULT_TINT_COLOR, get_marker_color);

    if video_state.as_ref().target_color != target_color {
        video_state.target_color = target_color;
    }

    let safe_dt = if delta_secs.is_finite() {
        delta_secs.max(0.0)
    } else {
        0.0
    };
    let alpha = 1.0 - (-COLOR_SMOOTHING_RATE * safe_dt).exp();
    let prev_color = video_state.as_ref().current_color;
    let mut next_color = prev_color;
    for (cur, tgt) in next_color.iter_mut().zip(target_color) {
        let base = if cur.is_finite() { *cur } else { tgt };
        let diff = tgt - base;
        *cur = if diff.abs() <= COLOR_SNAP_EPSILON {
            tgt
        } else {
            (base + diff * alpha).clamp(0.0, 1.0)
        };
    }
    if next_color != prev_color {
        video_state.current_color = next_color;
    }
}

fn build_blank_frame_image(width: u32, height: u32) -> Image {
    Image::new_fill(
        bevy::render::render_resource::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        &[0, 0, 0, OPAQUE_ALPHA_U8],
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    )
}

fn get_or_create_frame_texture(
    video_state: &mut Mut<'_, VideoPlayerState>,
    commands: &mut Commands,
    images: &mut ResMut<Assets<Image>>,
    bg_entity_q: &Query<Entity, With<VideoFrameDisplayBg>>,
    target_width: u32,
    target_height: u32,
) -> Handle<Image> {
    if let Some(existing) = &video_state.as_ref().frame_texture {
        let size_matches = images.get(existing).is_none_or(|image| {
            image.texture_descriptor.size.width == target_width
                && image.texture_descriptor.size.height == target_height
        });
        if size_matches {
            return existing.clone();
        }
    }

    let handle = images.add(build_blank_frame_image(target_width, target_height));
    video_state.frame_texture = Some(handle.clone());
    if let Some(bg_entity) = bg_entity_q.iter().next() {
        commands
            .entity(bg_entity)
            .insert(ImageNode::new(handle.clone()));
    }
    handle
}

fn update_frame_data(
    video_state: &mut Mut<'_, VideoPlayerState>,
    image: &mut Image,
    current_frame: u32,
    target_width: u32,
    target_height: u32,
    color: [u8; 3],
) {
    let expected_len = (target_width as usize)
        .saturating_mul(target_height as usize)
        .saturating_mul(RGBA_CHANNELS);

    let frame_in_cache = match video_state.as_ref().frame_cache.lock() {
        Ok(lock) => {
            if let Some(frame_data) = lock.get(&current_frame) {
                if let Some(dst) = image.data.as_mut()
                    && dst.len() == frame_data.len()
                    && dst.len() == expected_len
                {
                    dst.copy_from_slice(frame_data);
                }
                true
            } else {
                false
            }
        }
        Err(err) => {
            warn!("Video frame cache mutex poisoned in update_frame_data: {err}");
            false
        }
    };

    if frame_in_cache {
        if video_state.as_ref().last_seek_frame.is_some() {
            video_state.last_seek_frame = None;
        }
    } else if let Some(dst) = image.data.as_mut()
        && dst.len() == expected_len
    {
        let desired = [color[0], color[1], color[2], OPAQUE_ALPHA_U8];
        if dst.as_chunks::<4>().0.iter().any(|px| *px != desired) {
            for pixel in dst.as_chunks_mut::<4>().0 {
                *pixel = desired;
            }
        }
    }

    let stream_frame = match video_state.as_ref().video_data.lock() {
        Ok(lock) => match lock.as_ref() {
            Some(Ok(data)) => Some(data.current_stream_frame),
            _ => None,
        },
        Err(err) => {
            warn!("Video metadata mutex poisoned during seek check: {err}");
            None
        }
    };

    if let Some(stream_frame) = stream_frame
        && should_seek_frame(
            current_frame,
            frame_in_cache,
            stream_frame,
            video_state.as_ref().last_seek_frame,
        )
    {
        video_state.last_seek_frame = Some(u64::from(current_frame));
        let send_err = video_state
            .as_ref()
            .command_sender
            .as_ref()
            .and_then(|sender| sender.send(VideoCommand::Seek(current_frame)).err());
        if let Some(err) = send_err {
            error!("Failed to send Seek command to video worker: {err:?}");
            video_state.error = Some("Video worker thread died unexpectedly".into());
        }
    }
}

pub fn update_video_player(mut commands: Commands, time: Res<Time>, mut params: VideoPlayerParams) {
    let Some(timeline_state) = params.timeline_q.iter().next() else {
        return;
    };
    let beat_pos = if timeline_state.0.is_finite() {
        timeline_state.0
    } else {
        0.0
    };

    for mut video_state in &mut params.video_q {
        if video_state.as_ref().error.is_some() {
            continue;
        }

        update_video_params(&mut video_state);
        start_loading_worker(&mut video_state);

        let fps = video_state.as_ref().fps;
        let bpm = video_state.as_ref().bpm;
        let beats_per_sec = f64::from(bpm) / f64::from(SECONDS_PER_MINUTE);
        let current_frame = if fps.is_finite()
            && fps > 0.0
            && beats_per_sec.is_finite()
            && beats_per_sec > f64::EPSILON
        {
            let raw_frame = ((beat_pos / beats_per_sec) * f64::from(fps)) as i64;
            raw_frame
                .saturating_sub(i64::from(video_state.as_ref().offset_frames))
                .max(0) as u32
        } else {
            0
        };

        if video_state.as_ref().current_frame != current_frame {
            video_state.current_frame = current_frame;
        }

        update_playhead_and_color(
            &mut video_state,
            current_frame,
            time.delta_secs(),
            &mut params.playhead_q,
        );

        let cur_col = video_state.as_ref().current_color;
        let rgb = [
            (cur_col[0].clamp(0.0, 1.0) * BYTE_CHANNEL_SCALE) as u8,
            (cur_col[1].clamp(0.0, 1.0) * BYTE_CHANNEL_SCALE) as u8,
            (cur_col[2].clamp(0.0, 1.0) * BYTE_CHANNEL_SCALE) as u8,
        ];

        let loaded_dimensions = match video_state.as_ref().video_data.lock() {
            Ok(lock) => match lock.as_ref() {
                Some(Ok(d)) if d.width > 0 && d.height > 0 => Some((d.width, d.height)),
                _ => None,
            },
            Err(err) => {
                warn!("Video metadata mutex poisoned reading dimensions: {err}");
                None
            }
        };

        let (target_width, target_height) =
            loaded_dimensions.unwrap_or((DEFAULT_VIDEO_WIDTH, DEFAULT_VIDEO_HEIGHT));

        let handle = get_or_create_frame_texture(
            &mut video_state,
            &mut commands,
            &mut params.images,
            &params.bg_entity_q,
            target_width,
            target_height,
        );

        if let Some(mut image) = params.images.get_mut(&handle) {
            update_frame_data(
                &mut video_state,
                &mut image,
                current_frame,
                target_width,
                target_height,
                rgb,
            );
        }
    }
}

fn get_marker_color(marker: &VideoMarker) -> [f32; 4] {
    let hash = marker
        .name
        .bytes()
        .fold(0u32, |acc, b| acc.wrapping_add(u32::from(b)));

    let r = (hash % MARKER_HASH_MODULUS) as f32 / BYTE_CHANNEL_SCALE;
    let g = (hash.wrapping_mul(MARKER_GREEN_MULTIPLIER) % MARKER_HASH_MODULUS) as f32
        / BYTE_CHANNEL_SCALE;
    let b = (hash.wrapping_mul(MARKER_BLUE_MULTIPLIER) % MARKER_HASH_MODULUS) as f32
        / BYTE_CHANNEL_SCALE;

    [r, g, b, 1.0]
}

const fn marker_left_percent(frame: u32, duration_frames: u32) -> f32 {
    (frame as f32 / duration_frames as f32).clamp(0.0, 1.0) * PERCENT_SCALE
}

/// Synchronizes `VideoTimelineMarker` child nodes to `VideoPlayerState::markers` only when the
/// marker list or `duration_frames` actually changes.
pub fn sync_video_markers(
    mut commands: Commands,
    video_q: Query<(Entity, &VideoPlayerState), Changed<VideoPlayerState>>,
    timeline_q: Query<Entity, With<VideoTimelineFrame>>,
    marker_visuals_q: Query<Entity, With<VideoTimelineMarker>>,
    mut last_synced: Local<SyncedMarkersSnapshot>,
) {
    let Some((video_entity, video_state)) = video_q.iter().next() else {
        return;
    };
    let Some(timeline_entity) = timeline_q.iter().next() else {
        return;
    };

    let duration_frames = video_state.duration_frames;
    let unchanged = last_synced.as_ref().is_some_and(|(ent, dur, prev)| {
        *ent == video_entity
            && *dur == duration_frames
            && prev.len() == video_state.markers.len()
            && prev
                .iter()
                .zip(&video_state.markers)
                .all(|((f, n), m)| *f == m.frame && n == &m.name)
    });
    if unchanged {
        return;
    }

    let snapshot: Vec<(u32, String)> = video_state
        .markers
        .iter()
        .map(|m| (m.frame, m.name.clone()))
        .collect();
    *last_synced = Some((video_entity, duration_frames, snapshot));

    for entity in &marker_visuals_q {
        commands.entity(entity).try_despawn();
    }

    if duration_frames == 0 {
        return;
    }

    commands.entity(timeline_entity).with_children(|timeline| {
        for marker in &video_state.markers {
            let marker_frame = marker.frame;
            let left_pct = marker_left_percent(marker_frame, duration_frames);

            timeline
                .spawn((
                    Node {
                        width: Val::Px(MARKER_WIDTH_PX),
                        height: Val::Percent(PERCENT_SCALE),
                        position_type: PositionType::Absolute,
                        left: Val::Percent(left_pct),
                        ..default()
                    },
                    BackgroundColor(MARKER_COLOR),
                    VideoTimelineMarker {
                        frame: marker_frame,
                    },
                    Interaction::default(),
                ))
                .observe(
                    move |trigger: On<PointerClick>,
                          mut playback_q: Query<&mut PlaybackPosition>,
                          player_q: Query<&VideoPlayerState>| {
                        if trigger.button != PointerButton::Primary {
                            return;
                        }
                        if let Ok(state) = player_q.get(video_entity)
                            && state.duration_frames > 0
                            && let Some(target_beat) = beat_for_progress(
                                state,
                                marker_frame as f32 / state.duration_frames as f32,
                            )
                            && let Some(mut playback_pos) = playback_q.iter_mut().next()
                            && playback_pos.as_ref().0 != target_beat
                        {
                            playback_pos.0 = target_beat;
                        }
                    },
                );
        }
    });
}
