use bevy::prelude::*;
use tracing::info;
use vut::{
    drag_drop::{AudioClipPayload, OnDrop},
    theme::ThemeTokens,
};

use super::{
    PIXELS_PER_BEAT,
    components::{ClipIndex, JustSplitClips},
    events::{
        CreateCompZone, CrossfadeClips, FlattenComp, LoopRegionDragged, QuantizeAudio,
        RulerClicked, SplitClip,
    },
    types::{
        ArrangementTimelineState, LoopRegion, PlaybackPosition, TimeStretchAlgorithm, TimelineClip,
    },
};

/// Minimum allowed clip duration (in beats) during resize and drag operations.
pub const MIN_CLIP_DURATION_BEATS: f64 = 0.25;
/// Minimum horizontal zoom factor used to prevent division by zero.
pub const MIN_ZOOM_X: f32 = 0.01;

/// Returns a finite, strictly positive horizontal zoom factor for drag/resize math.
#[must_use]
const fn sanitized_zoom_x(zoom_x: f32) -> f32 {
    if zoom_x.is_finite() {
        zoom_x.max(MIN_ZOOM_X)
    } else {
        1.0
    }
}

pub fn despawn_recursive(
    entity: Entity,
    commands: &mut Commands,
    children_query: &Query<&Children>,
) {
    if let Ok(children) = children_query.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_query);
        }
    }
    commands.entity(entity).try_despawn();
}

pub fn apply_auto_crossfade(clips: &mut [TimelineClip], target_idx: usize) {
    if target_idx >= clips.len() {
        return;
    }
    let track_index = clips[target_idx].track_index;
    let target_start = clips[target_idx].start_beat;
    let target_end = target_start + clips[target_idx].duration_beats;

    // Reset fades for the target clip
    clips[target_idx].fade_in = 0.0;
    clips[target_idx].fade_out = 0.0;

    for i in 0..clips.len() {
        if i == target_idx {
            continue;
        }
        if clips[i].track_index == track_index {
            let other_start = clips[i].start_beat;
            let other_end = other_start + clips[i].duration_beats;

            let overlap_start = target_start.max(other_start);
            let overlap_end = target_end.min(other_end);

            if overlap_start < overlap_end {
                let overlap_dur = overlap_end - overlap_start;
                if target_start < other_start {
                    clips[target_idx].fade_out = overlap_dur;
                    clips[i].fade_in = overlap_dur;
                } else {
                    clips[target_idx].fade_in = overlap_dur;
                    clips[i].fade_out = overlap_dur;
                }
            }
        }
    }
}

pub fn handle_left_resize(
    trigger: &mut On<PointerDrag>,
    q_clip: &mut Query<(&mut Node, &ClipIndex)>,
    q_parent: &Query<&ChildOf>,
    q_state: &mut Query<&mut ArrangementTimelineState>,
    timeline_entity: Entity,
) {
    trigger.propagate(false);
    if !trigger.delta.x.is_finite() {
        return;
    }
    if let Ok(parent) = q_parent.get(trigger.event_target()) {
        let clip_entity = parent.parent();
        if let Ok(mut state) = q_state.get_mut(timeline_entity)
            && let Ok((mut node, clip_index)) = q_clip.get_mut(clip_entity)
        {
            let zoom_x = sanitized_zoom_x(state.zoom_x);
            let delta_base = trigger.delta.x / zoom_x;
            let delta_beats = f64::from(delta_base / PIXELS_PER_BEAT);

            if let (Val::Px(_), Val::Px(_)) = (node.left, node.width) {
                if let Some(clip) = state.clips.get_mut(clip_index.0) {
                    let clip_end = clip.start_beat + clip.duration_beats;
                    let max_start = (clip_end - MIN_CLIP_DURATION_BEATS).max(0.0);
                    let new_start = (clip.start_beat + delta_beats).clamp(0.0, max_start);
                    let new_duration = (clip_end - new_start).max(MIN_CLIP_DURATION_BEATS);
                    clip.start_beat = new_start;
                    clip.duration_beats = new_duration;
                    node.left = Val::Px(new_start as f32 * PIXELS_PER_BEAT);
                    node.width = Val::Px(new_duration as f32 * PIXELS_PER_BEAT);
                }
                apply_auto_crossfade(&mut state.clips, clip_index.0);
            }
        }
    }
}

pub fn handle_right_resize(
    trigger: &mut On<PointerDrag>,
    q_clip: &mut Query<(&mut Node, &ClipIndex)>,
    q_parent: &Query<&ChildOf>,
    q_state: &mut Query<&mut ArrangementTimelineState>,
    timeline_entity: Entity,
) {
    trigger.propagate(false);
    if !trigger.delta.x.is_finite() {
        return;
    }
    if let Ok(parent) = q_parent.get(trigger.event_target()) {
        let clip_entity = parent.parent();
        if let Ok(mut state) = q_state.get_mut(timeline_entity)
            && let Ok((mut node, clip_index)) = q_clip.get_mut(clip_entity)
        {
            let zoom_x = sanitized_zoom_x(state.zoom_x);
            let delta_base = trigger.delta.x / zoom_x;
            let delta_beats = f64::from(delta_base / PIXELS_PER_BEAT);

            if let Val::Px(ref mut width) = node.width {
                if let Some(clip) = state.clips.get_mut(clip_index.0) {
                    clip.duration_beats =
                        (clip.duration_beats + delta_beats).max(MIN_CLIP_DURATION_BEATS);
                    *width = clip.duration_beats as f32 * PIXELS_PER_BEAT;
                }
                apply_auto_crossfade(&mut state.clips, clip_index.0);
            }
        }
    }
}

pub fn handle_clip_drag(
    trigger: &On<PointerDrag>,
    q_node: &mut Query<(&mut Node, &ClipIndex)>,
    q_state: &mut Query<&mut ArrangementTimelineState>,
    timeline_entity: Entity,
) {
    if !trigger.delta.x.is_finite() {
        return;
    }
    if let Ok(mut state) = q_state.get_mut(timeline_entity)
        && let Ok((mut node, clip_index)) = q_node.get_mut(trigger.entity)
        && let Val::Px(ref mut left) = node.left
    {
        let zoom_x = sanitized_zoom_x(state.zoom_x);
        let delta_base = trigger.delta.x / zoom_x;
        let delta_beats = f64::from(delta_base / PIXELS_PER_BEAT);

        if let Some(clip) = state.clips.get_mut(clip_index.0) {
            clip.start_beat = (clip.start_beat + delta_beats).max(0.0);
            clip.duration_beats = clip.duration_beats.max(MIN_CLIP_DURATION_BEATS);
            *left = clip.start_beat as f32 * PIXELS_PER_BEAT;
        }
        apply_auto_crossfade(&mut state.clips, clip_index.0);
    }
}

/// Handles the creation of a comp zone from a UI event.
pub fn handle_create_comp_zone(
    trigger: On<CreateCompZone>,
    mut q_state: Query<&mut ArrangementTimelineState>,
) {
    let event = trigger.event();
    let entity = event.target;
    if let Ok(mut state) = q_state.get_mut(entity)
        && let Some(comp_state) = state.track_comping.get_mut(event.track_index)
    {
        comp_state
            .active_zones
            .push(audio_engine::data_model::sequencer::CompZone {
                take_id: event.take_id.clone().into(),
                start_beat: event.start_beat,
                length_beats: event.length_beats,
                fade_in_beats: 0.0,
                fade_out_beats: 0.0,
                fade_curve: audio_engine::dsp::mixing::FadeCurve::default(),
            });
    }
}

/// Handles the flattening of a comp into a single audio clip.
#[cfg(any(target_arch = "wasm32", not(feature = "std")))]
pub fn handle_flatten_comp(
    trigger: On<FlattenComp>,
    _q_state: Query<&mut ArrangementTimelineState>,
) {
    warn!(
        track_index = trigger.event().track_index,
        "ArrangementTimeline::handle_flatten_comp requires native filesystem WAV I/O (unavailable on wasm32/no_std)"
    );
}

/// Handles the flattening of a comp into a single audio clip.
#[cfg(all(not(target_arch = "wasm32"), feature = "std"))]
pub fn handle_flatten_comp(
    trigger: On<FlattenComp>,
    mut q_state: Query<&mut ArrangementTimelineState>,
) {
    #[cfg(all(not(target_arch = "wasm32"), feature = "std"))]
    {
        use audio_engine::io::{
            BitDepth, DitherType,
            wav_io::{WavReader, WavWriter},
        };

        let event = trigger.event();
        let track_index = event.track_index;
        let timeline_entity = trigger.event_target();

        if let Ok(mut state) = q_state.get_mut(timeline_entity) {
            // Find clips on this track
            let mut clips_to_flatten = vec![];
            for clip in &state.clips {
                if clip.track_index == track_index {
                    clips_to_flatten.push(clip.clone());
                }
            }

            if clips_to_flatten.is_empty() {
                return;
            }

            // Determine the total length in beats
            let mut max_beat = 0.0;
            for clip in &clips_to_flatten {
                let end_beat = clip.start_beat + clip.duration_beats;
                if end_beat > max_beat {
                    max_beat = end_beat;
                }
            }

            if max_beat == 0.0 {
                return;
            }

            // Assume 120 BPM, 44100 sample rate, 1 channel
            let bpm = 120.0;
            let sample_rate = 44100;
            let beats_per_second = bpm / 60.0;
            let total_seconds = max_beat / beats_per_second;
            let total_samples = (total_seconds * f64::from(sample_rate)) as usize;

            let mut output_data = vec![0.0f32; total_samples];

            for clip in &clips_to_flatten {
                match WavReader::open(&clip.file_path) {
                    Ok(reader) => {
                        let samples = reader.read_samples();
                        let clip_start_seconds = clip.start_beat / beats_per_second;
                        let clip_start_sample =
                            (clip_start_seconds * f64::from(sample_rate)) as usize;

                        for (i, &sample) in samples.iter().enumerate() {
                            let out_idx = clip_start_sample + i;
                            if out_idx < output_data.len() {
                                output_data[out_idx] += sample;
                            }
                        }
                    }
                    Err(err) => {
                        tracing::error!("Failed to open clip file {}: {err}", clip.file_path);
                    }
                }
            }

            // Normalize
            let mut max_val = 0.0f32;
            for &s in &output_data {
                if s.abs() > max_val {
                    max_val = s.abs();
                }
            }
            if max_val > 1.0 {
                for s in &mut output_data {
                    *s /= max_val;
                }
            }

            let output_path = format!("autosaves/flattened_track_{track_index}.wav");
            if let Err(e) = std::fs::create_dir_all("autosaves") {
                tracing::error!("Failed to create autosaves directory: {:?}", e);
                return;
            }

            match std::fs::File::create(&output_path) {
                Ok(file) => {
                    match WavWriter::new(file, sample_rate, 1, DitherType::None, BitDepth::Float32)
                    {
                        Ok(mut writer) => {
                            if let Err(e) = writer.write_samples(&output_data) {
                                tracing::error!(
                                    "Failed to write samples to {}: {:?}",
                                    output_path,
                                    e
                                );
                                return;
                            }
                            if let Err(e) = writer.finalize() {
                                tracing::error!(
                                    "Failed to finalize wav file {}: {:?}",
                                    output_path,
                                    e
                                );
                                return;
                            }

                            // Update state
                            state.clips.retain(|clip| clip.track_index != track_index);

                            state.clips.push(TimelineClip {
                                track_index,
                                lane_index: 0,
                                start_beat: 0.0,
                                duration_beats: max_beat,
                                name: "Flattened Comp".to_string(),
                                color: ThemeTokens::default().primary,
                                file_path: output_path.clone(),
                                is_reversed: false,
                                warp_markers: vec![],
                                stretch_algorithm: TimeStretchAlgorithm::default(),
                                pitch_curve: None,
                                fade_in: 0.0,
                                fade_out: 0.0,
                            });

                            if let Some(comp_state) = state.track_comping.get_mut(track_index) {
                                comp_state.active_zones.clear();
                                comp_state.lanes.clear();
                            }

                            info!(
                                "Flattened comp for track {} to {}",
                                track_index, output_path
                            );
                        }
                        Err(e) => {
                            tracing::error!(
                                "Failed to create WavWriter for {}: {:?}",
                                output_path,
                                e
                            );
                        }
                    }
                }
                Err(e) => {
                    tracing::error!(
                        "Failed to create flattened comp file {}: {:?}",
                        output_path,
                        e
                    );
                }
            }
        }
    }
    #[cfg(any(target_arch = "wasm32", not(feature = "std")))]
    {
        tracing::debug!(
            track_index = trigger.event().track_index,
            timelines = q_state.iter().count(),
            "FlattenComp disk export is unavailable without host std filesystem"
        );
    }
}

/// Handles the ruler click event to update playback position.
pub fn handle_ruler_clicked(
    trigger: On<RulerClicked>,
    mut q_playback: Query<&mut PlaybackPosition>,
) {
    let event = trigger.event();
    if let Ok(mut playback_pos) = q_playback.get_mut(event.target) {
        playback_pos.0 = event.beat;
    }
}

/// Handles the loop region drag event to update loop start and end.
pub fn handle_loop_region_dragged(
    trigger: On<LoopRegionDragged>,
    mut q_loop: Query<&mut LoopRegion>,
) {
    let event = trigger.event();
    if let Ok(mut loop_region) = q_loop.get_mut(event.target) {
        let duration = loop_region.end - loop_region.start;

        loop_region.start += event.delta_beats;

        // Snap to grid (e.g. 0.25 beats)
        let grid_size = 0.25;
        loop_region.start = (loop_region.start / grid_size).round() * grid_size;

        loop_region.end = loop_region.start + duration;
    }
}

/// Handles the drop of an audio clip onto the timeline.
pub fn handle_clip_drop(
    trigger: On<OnDrop<AudioClipPayload>>,
    mut q_state: Query<(&mut ArrangementTimelineState, &GlobalTransform)>,
) {
    let event = trigger.event();
    if let Ok((mut state, transform)) = q_state.get_mut(event.entity) {
        let click_pos = event.position;
        let local_pos =
            transform
                .affine()
                .inverse()
                .transform_point3(Vec3::new(click_pos.x, click_pos.y, 0.0));

        let beat = local_pos.x / PIXELS_PER_BEAT;

        let track_y = local_pos.y;
        let mut current_y = 0.0;
        let mut track_index = 0;
        for (i, track) in state.tracks.iter().enumerate() {
            if track_y >= current_y && track_y < current_y + track.height {
                track_index = i;
                break;
            }
            current_y += track.height;
        }

        let new_clip = TimelineClip {
            track_index,
            lane_index: 0,
            start_beat: f64::from(beat),
            duration_beats: event.payload.duration_beats,
            name: "Dropped Clip".to_string(),
            color: ThemeTokens::default().secondary,
            file_path: event.payload.file_path.clone(),
            is_reversed: false,
            warp_markers: vec![],
            stretch_algorithm: TimeStretchAlgorithm::default(),
            pitch_curve: None,
            fade_in: 0.0,
            fade_out: 0.0,
        };

        state.clips.push(new_clip);
        info!(
            "Dropped clip {} at beat {:.2} on track {}",
            event.payload.file_path, beat, track_index
        );
    }
}

pub fn handle_split_clip(
    trigger: On<SplitClip>,
    mut q_state: Query<&mut ArrangementTimelineState>,
    mut just_split: ResMut<JustSplitClips>,
) {
    let event = trigger.event();
    if let Ok(mut state) = q_state.get_mut(event.target)
        && event.clip_index < state.clips.len()
    {
        let original = state.clips[event.clip_index].clone();
        let split_beat = event.beat;
        if split_beat > original.start_beat
            && split_beat < original.start_beat + original.duration_beats
        {
            just_split.0.push((original.track_index, split_beat));
            state.clips[event.clip_index].duration_beats = split_beat - original.start_beat;
            let mut right_clip = original.clone();
            right_clip.start_beat = split_beat;
            right_clip.duration_beats =
                original.duration_beats - (split_beat - original.start_beat);
            state.clips.push(right_clip);
        }
    }
}

pub fn handle_quantize_audio(
    trigger: On<QuantizeAudio>,
    mut q_state: Query<&mut ArrangementTimelineState>,
) {
    let event = trigger.event();
    if let Ok(mut state) = q_state.get_mut(event.target)
        && event.clip_index < state.clips.len()
    {
        let grid_size = 0.25;
        let start = state.clips[event.clip_index].start_beat;
        state.clips[event.clip_index].start_beat = (start / grid_size).round() * grid_size;
    }
}

pub fn handle_crossfade_clips(
    trigger: On<CrossfadeClips>,
    mut q_state: Query<&mut ArrangementTimelineState>,
) {
    let event = trigger.event();
    if let Ok(mut state) = q_state.get_mut(event.target) {
        apply_auto_crossfade(&mut state.clips, event.clip_index);
    }
}

#[cfg(test)]
mod tests {
    use vut::testing::VutTestHarness;

    use super::*;

    #[test]
    fn test_resize_and_drag_clamp_duration_and_guard_zero_zoom() {
        let mut harness = VutTestHarness::new();
        let timeline = harness
            .app
            .world_mut()
            .spawn(ArrangementTimelineState {
                zoom_x: 1.0,
                clips: vec![TimelineClip {
                    track_index: 0,
                    start_beat: 1.0,
                    duration_beats: 2.0,
                    ..default()
                }],
                ..default()
            })
            .id();

        let clip = harness
            .app
            .world_mut()
            .spawn((
                Node {
                    left: Val::Px(100.0),
                    width: Val::Px(200.0),
                    ..default()
                },
                ClipIndex(0),
            ))
            .observe(
                move |trigger: On<PointerDrag>,
                      mut q_node: Query<(&mut Node, &ClipIndex)>,
                      mut q_state: Query<&mut ArrangementTimelineState>| {
                    handle_clip_drag(&trigger, &mut q_node, &mut q_state, timeline);
                },
            )
            .id();

        let left_handle = harness
            .app
            .world_mut()
            .spawn(Node::default())
            .observe(
                move |mut trigger: On<PointerDrag>,
                      mut q_clip: Query<(&mut Node, &ClipIndex)>,
                      q_parent: Query<&ChildOf>,
                      mut q_state: Query<&mut ArrangementTimelineState>| {
                    handle_left_resize(
                        &mut trigger,
                        &mut q_clip,
                        &q_parent,
                        &mut q_state,
                        timeline,
                    );
                },
            )
            .id();

        let right_handle = harness
            .app
            .world_mut()
            .spawn(Node::default())
            .observe(
                move |mut trigger: On<PointerDrag>,
                      mut q_clip: Query<(&mut Node, &ClipIndex)>,
                      q_parent: Query<&ChildOf>,
                      mut q_state: Query<&mut ArrangementTimelineState>| {
                    handle_right_resize(
                        &mut trigger,
                        &mut q_clip,
                        &q_parent,
                        &mut q_state,
                        timeline,
                    );
                },
            )
            .id();

        harness
            .app
            .world_mut()
            .entity_mut(clip)
            .add_children(&[left_handle, right_handle]);

        // Huge rightward drag on left handle must clamp duration to MIN_CLIP_DURATION_BEATS.
        harness.simulate_drag(left_handle, Vec2::new(1000.0, 0.0));
        {
            let state = harness.get::<ArrangementTimelineState>(timeline);
            assert!(
                state.clips[0].duration_beats >= MIN_CLIP_DURATION_BEATS,
                "Left resize must clamp duration >= {MIN_CLIP_DURATION_BEATS}, got {}",
                state.clips[0].duration_beats
            );
            assert!((state.clips[0].start_beat - 2.75).abs() < 1e-6);
        }

        // Huge leftward drag on right handle must clamp duration >= MIN_CLIP_DURATION_BEATS.
        harness.simulate_drag(right_handle, Vec2::new(-1000.0, 0.0));
        {
            let state = harness.get::<ArrangementTimelineState>(timeline);
            assert!(
                state.clips[0].duration_beats >= MIN_CLIP_DURATION_BEATS,
                "Right resize must clamp duration >= {MIN_CLIP_DURATION_BEATS}, got {}",
                state.clips[0].duration_beats
            );
        }

        // Zero zoom_x must not divide by zero or produce NaN/Inf on drag or resize.
        harness
            .app
            .world_mut()
            .get_mut::<ArrangementTimelineState>(timeline)
            .unwrap()
            .zoom_x = 0.0;
        harness.simulate_drag(clip, Vec2::new(10.0, 0.0));
        harness.simulate_drag(right_handle, Vec2::new(5.0, 0.0));
        harness.simulate_drag(left_handle, Vec2::new(-5.0, 0.0));

        let state = harness.get::<ArrangementTimelineState>(timeline);
        assert!(state.clips[0].start_beat.is_finite());
        assert!(state.clips[0].duration_beats.is_finite());
        assert!(state.clips[0].start_beat >= 0.0);
        assert!(state.clips[0].duration_beats >= MIN_CLIP_DURATION_BEATS);
    }
}
