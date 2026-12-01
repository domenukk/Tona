use bevy::prelude::*;
use vut::{Interaction, theme::ThemeTokens};

use super::{CLIP_HEIGHT_PX, DEFAULT_TRACK_HEIGHT_PX, TOP_PADDING_PX, despawn_recursive};
use crate::widgets::arrangement_timeline::{
    PIXELS_PER_BEAT,
    components::{ClipIndex, LiveRecordingClipMarker, LiveWaveformBar, TimelineContent},
    types::{ArrangementTimelineState, PlaybackPosition},
};

const LIVE_CLIP_ALPHA: f32 = 0.5;
const LIVE_WAVEFORM_BAR_COUNT: usize = 20;
const LIVE_BAR_WIDTH_PX: f32 = 2.0;
const LIVE_BAR_INITIAL_HEIGHT_PCT: f32 = 50.0;
const LIVE_BAR_MARGIN_X_PX: f32 = 1.0;
const LIVE_BAR_ALPHA: f32 = 0.8;
const LIVE_PEAK_SCALE_PCT: f32 = 90.0;
const LIVE_PEAK_MIN_PCT: f32 = 4.0;

const CLIP_PRESSED_SCALE: f32 = 0.95;
const CLIP_PRESSED_Y: f32 = 2.0;
const CLIP_HOVERED_SCALE: f32 = 1.02;
const CLIP_HOVERED_Y: f32 = -1.0;
const CLIP_REST_SCALE: f32 = 1.0;
const CLIP_REST_Y: f32 = 0.0;
const CLIP_ANIM_RATE: f32 = 15.0;
const CLIP_ANIM_SNAP_EPSILON: f32 = 1e-4;

pub fn update_live_recording_clips(
    mut commands: Commands,
    timeline_q: Query<(&ArrangementTimelineState, &PlaybackPosition)>,
    content_q: Query<Entity, With<TimelineContent>>,
    mut live_clips_q: Query<(Entity, &mut Node, &LiveRecordingClipMarker)>,
    children_q: Query<&Children>,
) {
    let Some(content_entity) = content_q.iter().next() else {
        return;
    };
    let Some((state, playback)) = timeline_q.iter().next() else {
        return;
    };

    if !state.is_master_recording {
        for (entity, _, _) in &live_clips_q {
            despawn_recursive(entity, &mut commands, &children_q);
        }
        return;
    }

    let Some(start_beat) = state.recording_start_beat.filter(|b| b.is_finite()) else {
        return;
    };
    let current_beat = if playback.0.is_finite() {
        playback.0
    } else {
        start_beat
    };
    let duration = (current_beat - start_beat).max(0.0);
    let left_px = start_beat as f32 * PIXELS_PER_BEAT;
    let width_px = duration as f32 * PIXELS_PER_BEAT;
    let theme = ThemeTokens::default();

    for (i, track) in state.tracks.iter().enumerate() {
        if !track.is_recording {
            if let Some((entity, _, _)) = live_clips_q.iter().find(|(_, _, c)| c.track_index == i) {
                despawn_recursive(entity, &mut commands, &children_q);
            }
            continue;
        }

        let mut top = TOP_PADDING_PX;
        for track_idx in 0..i {
            top += state
                .tracks
                .get(track_idx)
                .map_or(DEFAULT_TRACK_HEIGHT_PX, |t| {
                    if t.height.is_finite() {
                        t.height
                    } else {
                        DEFAULT_TRACK_HEIGHT_PX
                    }
                });
        }

        let next_w = Val::Px(width_px);
        let next_l = Val::Px(left_px);
        let next_t = Val::Px(top);

        if let Some((_, mut node, _)) = live_clips_q.iter_mut().find(|(_, _, c)| c.track_index == i)
        {
            let node_ref = node.as_ref();
            if node_ref.width != next_w || node_ref.left != next_l || node_ref.top != next_t {
                node.width = next_w;
                node.left = next_l;
                node.top = next_t;
            }
        } else {
            let live_bg = theme.error.with_alpha(LIVE_CLIP_ALPHA);
            commands.entity(content_entity).with_children(|parent| {
                parent
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: next_l,
                            top: next_t,
                            width: next_w,
                            height: Val::Px(CLIP_HEIGHT_PX),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            flex_direction: FlexDirection::Row,
                            ..default()
                        },
                        BackgroundColor(live_bg),
                        LiveRecordingClipMarker {
                            track_index: i,
                            start_beat,
                        },
                        Interaction::default(),
                    ))
                    .with_children(|clip_node| {
                        for j in 0..LIVE_WAVEFORM_BAR_COUNT {
                            clip_node.spawn((
                                Node {
                                    width: Val::Px(LIVE_BAR_WIDTH_PX),
                                    height: Val::Percent(LIVE_BAR_INITIAL_HEIGHT_PCT),
                                    margin: UiRect::horizontal(Val::Px(LIVE_BAR_MARGIN_X_PX)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(1.0, 1.0, 1.0, LIVE_BAR_ALPHA)),
                                LiveWaveformBar(j),
                            ));
                        }
                    });
            });
        }
    }
}

/// Real-time peak levels (`0.0..=1.0`) captured for live recording clip waveform bars.
#[derive(Resource, Debug, Default, Clone)]
pub struct LiveRecordingPeaks {
    pub peaks: Vec<f32>,
}

pub fn update_live_waveform_bars(
    peaks: Option<Res<LiveRecordingPeaks>>,
    mut query: Query<(&mut Node, &LiveWaveformBar)>,
) {
    let Some(peaks) = peaks else {
        return;
    };
    if !peaks.is_changed() || peaks.peaks.is_empty() {
        return;
    }
    for (mut node, bar) in &mut query {
        if let Some(&peak) = peaks.peaks.get(bar.0) {
            let safe_peak = if peak.is_finite() {
                peak.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let next_height =
                Val::Percent((safe_peak * LIVE_PEAK_SCALE_PCT).max(LIVE_PEAK_MIN_PCT));
            if node.as_ref().height != next_height {
                node.height = next_height;
            }
        }
    }
}

type ClipAnimQuery<'w, 's> =
    Query<'w, 's, (&'static Interaction, &'static mut Transform), With<ClipIndex>>;

/// Smoothly interpolates clip hover/press feedback, snapping cleanly on convergence and bypassing
/// `DerefMut` on settled clips for zero idle `Changed<Transform>` mutations.
pub fn update_timeline_clip_animations(time: Res<Time>, mut query: ClipAnimQuery) {
    let raw_dt = time.delta_secs();
    let safe_dt = if raw_dt.is_finite() {
        raw_dt.max(0.0)
    } else {
        0.0
    };
    let alpha = 1.0 - (-CLIP_ANIM_RATE * safe_dt).exp();

    for (interaction, mut transform) in &mut query {
        let (target_scale, target_y) = match interaction {
            Interaction::Pressed => (CLIP_PRESSED_SCALE, CLIP_PRESSED_Y),
            Interaction::Hovered => (CLIP_HOVERED_SCALE, CLIP_HOVERED_Y),
            Interaction::None => (CLIP_REST_SCALE, CLIP_REST_Y),
        };
        let target_scale_vec = Vec3::splat(target_scale);
        let tf_ref = transform.as_ref();
        let cur_scale = tf_ref.scale;
        let cur_y = tf_ref.translation.y;

        if !cur_scale.is_finite() || !cur_y.is_finite() {
            let tf_mut = transform.as_mut();
            tf_mut.scale = target_scale_vec;
            tf_mut.translation.y = target_y;
            continue;
        }
        if cur_scale == target_scale_vec && cur_y == target_y {
            continue;
        }

        let scale_close = (cur_scale.x - target_scale).abs() <= CLIP_ANIM_SNAP_EPSILON
            && (cur_scale.y - target_scale).abs() <= CLIP_ANIM_SNAP_EPSILON
            && (cur_scale.z - target_scale).abs() <= CLIP_ANIM_SNAP_EPSILON;
        let y_close = (cur_y - target_y).abs() <= CLIP_ANIM_SNAP_EPSILON;
        if scale_close && y_close {
            let tf_mut = transform.as_mut();
            tf_mut.scale = target_scale_vec;
            tf_mut.translation.y = target_y;
            continue;
        }
        if safe_dt <= 0.0 {
            continue;
        }

        let raw_scale = cur_scale.lerp(target_scale_vec, alpha);
        let next_scale = if (raw_scale.x - target_scale).abs() <= CLIP_ANIM_SNAP_EPSILON {
            target_scale_vec
        } else {
            raw_scale
        };
        let raw_y = cur_y + (target_y - cur_y) * alpha;
        let next_y = if (raw_y - target_y).abs() <= CLIP_ANIM_SNAP_EPSILON {
            target_y
        } else {
            raw_y
        };

        if next_scale != cur_scale || next_y != cur_y {
            let tf_mut = transform.as_mut();
            tf_mut.scale = next_scale;
            tf_mut.translation.y = next_y;
        }
    }
}
