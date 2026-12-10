//! Multi-touch pan/pinch gesture bridge (`TouchGestureArena`-aware) and `KeepAwake` energy-saving
//! synchronization for `vut-audio` DAW editors.

use bevy::prelude::*;
#[cfg(feature = "throttler")]
use vut::KeepAwake;
use vut::touch::{TouchGestureArena, TouchGestureMessage};

use crate::widgets::{
    arrangement_timeline::ArrangementTimelineState, piano_roll::PianoRollState,
    pitch_editor::PitchEditorState, score_editor::ScoreEditorState,
};

const SCORE_MIN_ZOOM_X: f32 = 16.0;
const SCORE_MAX_ZOOM_X: f32 = 240.0;
#[cfg(feature = "throttler")]
const INTERP_SETTLE_EPS: f32 = 0.05;

#[inline]
fn safe_inv_scale(computed: &ComputedNode) -> f32 {
    let raw = computed.inverse_scale_factor();
    if raw.is_finite() && raw > f32::EPSILON {
        raw
    } else {
        1.0
    }
}

#[inline]
fn node_is_visible(node: Option<&Node>, vis: Option<&InheritedVisibility>) -> bool {
    node.is_none_or(|n| n.display != Display::None) && vis.is_none_or(|iv| iv.get())
}

#[inline]
fn point_hits_editor(
    pos: Vec2,
    bounds_opt: Option<(&ComputedNode, &UiGlobalTransform)>,
    node_opt: Option<&Node>,
    vis_opt: Option<&InheritedVisibility>,
) -> bool {
    if !pos.is_finite() || !node_is_visible(node_opt, vis_opt) {
        return false;
    }
    let Some((computed, gt)) = bounds_opt else {
        return true;
    };
    let inv = safe_inv_scale(computed);
    let size = computed.size() * inv;
    if !size.is_finite() || size.x <= 0.5 || size.y <= 0.5 {
        return false;
    }
    let center = gt.translation * inv;
    if !center.is_finite() {
        return false;
    }
    let tl = center - size * 0.5;
    let br = tl + size;
    pos.x >= tl.x && pos.x <= br.x && pos.y >= tl.y && pos.y <= br.y
}

#[inline]
fn clamp_zoom(val: f32, min_z: f32, max_z: f32) -> f32 {
    let lo = if min_z.is_finite() && min_z > f32::EPSILON {
        min_z
    } else {
        1.0
    };
    let hi = if max_z.is_finite() && max_z >= lo {
        max_z
    } else {
        lo * 8.0
    };
    if val.is_finite() {
        val.clamp(lo, hi)
    } else {
        lo
    }
}

type TimelineTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut ArrangementTimelineState,
        Option<(&'static ComputedNode, &'static UiGlobalTransform)>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

type PianoRollTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut PianoRollState,
        Option<(&'static ComputedNode, &'static UiGlobalTransform)>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

type PitchEditorTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut PitchEditorState,
        Option<(&'static ComputedNode, &'static UiGlobalTransform)>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

type ScoreEditorTouchQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut ScoreEditorState,
        Option<(&'static ComputedNode, &'static UiGlobalTransform)>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

/// Bundled DAW editor queries for [`handle_daw_editor_touch_gestures`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct DawEditorTouchQueries<'w, 's> {
    timelines: TimelineTouchQuery<'w, 's>,
    piano_rolls: PianoRollTouchQuery<'w, 's>,
    pitch_editors: PitchEditorTouchQuery<'w, 's>,
    score_editors: ScoreEditorTouchQuery<'w, 's>,
}

impl core::fmt::Debug for DawEditorTouchQueries<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DawEditorTouchQueries")
            .finish_non_exhaustive()
    }
}

/// Applies multi-touch pan (`DragMoved`) and pinch-zoom (`Pinch`) gestures to visible DAW editors.
///
/// Reads from [`TouchGestureArena`] and updates `ArrangementTimeline`, `PianoRoll`,
/// `PitchEditor`, and `ScoreEditor` while respecting exclusive per-pointer claims held by sliders,
/// faders, and encoders.
pub fn handle_daw_editor_touch_gestures(
    mut gestures: MessageReader<'_, '_, TouchGestureMessage>,
    mut arena: Option<ResMut<'_, TouchGestureArena>>,
    mut editors: DawEditorTouchQueries<'_, '_>,
) {
    if gestures.is_empty() {
        return;
    }
    if editors.timelines.is_empty()
        && editors.piano_rolls.is_empty()
        && editors.pitch_editors.is_empty()
        && editors.score_editors.is_empty()
    {
        gestures.clear();
        return;
    }

    for gesture in gestures.read() {
        match *gesture {
            TouchGestureMessage::DragMoved {
                pointer,
                position,
                delta,
                ..
            } => {
                if !delta.is_finite() {
                    continue;
                }
                for (ent, mut st, bounds, node, vis) in &mut editors.timelines {
                    let owned = arena
                        .as_deref()
                        .is_some_and(|a| a.owner_of(pointer) == Some(ent));
                    if arena
                        .as_deref()
                        .is_some_and(|a| a.is_claimed_by_other(pointer, ent))
                        || (!owned && !point_hits_editor(position, bounds, node, vis))
                    {
                        continue;
                    }
                    st.offset += delta;
                    st.target_offset = st.offset;
                    if let Some(a) = arena.as_deref_mut() {
                        a.claim_pointer(pointer, ent);
                    }
                }
                for (ent, mut st, bounds, node, vis) in &mut editors.piano_rolls {
                    let owned = arena
                        .as_deref()
                        .is_some_and(|a| a.owner_of(pointer) == Some(ent));
                    if arena
                        .as_deref()
                        .is_some_and(|a| a.is_claimed_by_other(pointer, ent))
                        || (!owned && !point_hits_editor(position, bounds, node, vis))
                    {
                        continue;
                    }
                    st.offset += delta;
                    if let Some(a) = arena.as_deref_mut() {
                        a.claim_pointer(pointer, ent);
                    }
                }
                for (ent, mut st, bounds, node, vis) in &mut editors.pitch_editors {
                    let owned = arena
                        .as_deref()
                        .is_some_and(|a| a.owner_of(pointer) == Some(ent));
                    if arena
                        .as_deref()
                        .is_some_and(|a| a.is_claimed_by_other(pointer, ent))
                        || (!owned && !point_hits_editor(position, bounds, node, vis))
                    {
                        continue;
                    }
                    st.offset += delta;
                    if let Some(a) = arena.as_deref_mut() {
                        a.claim_pointer(pointer, ent);
                    }
                }
                for (ent, mut st, bounds, node, vis) in &mut editors.score_editors {
                    let owned = arena
                        .as_deref()
                        .is_some_and(|a| a.owner_of(pointer) == Some(ent));
                    if arena
                        .as_deref()
                        .is_some_and(|a| a.is_claimed_by_other(pointer, ent))
                        || (!owned && !point_hits_editor(position, bounds, node, vis))
                    {
                        continue;
                    }
                    st.offset += delta;
                    if let Some(a) = arena.as_deref_mut() {
                        a.claim_pointer(pointer, ent);
                    }
                }
            }
            TouchGestureMessage::Pinch {
                scale_ratio,
                pan_delta,
                focal_point,
            } => {
                if !scale_ratio.is_finite() || scale_ratio <= f32::EPSILON {
                    continue;
                }
                let pan = if pan_delta.is_finite() {
                    pan_delta
                } else {
                    Vec2::ZERO
                };
                for (_, mut st, bounds, node, vis) in &mut editors.timelines {
                    if !point_hits_editor(focal_point, bounds, node, vis) {
                        continue;
                    }
                    let next = clamp_zoom(st.zoom_x * scale_ratio, st.min_zoom_x, st.max_zoom_x);
                    st.zoom_x = next;
                    st.target_zoom_x = next;
                    st.offset += pan;
                    st.target_offset = st.offset;
                }
                for (_, mut st, bounds, node, vis) in &mut editors.piano_rolls {
                    if !point_hits_editor(focal_point, bounds, node, vis) {
                        continue;
                    }
                    st.zoom_x = clamp_zoom(st.zoom_x * scale_ratio, st.min_zoom_x, st.max_zoom_x);
                    st.zoom_y = clamp_zoom(st.zoom_y * scale_ratio, st.min_zoom_y, st.max_zoom_y);
                    st.offset += pan;
                }
                for (_, mut st, bounds, node, vis) in &mut editors.pitch_editors {
                    if !point_hits_editor(focal_point, bounds, node, vis) {
                        continue;
                    }
                    st.zoom_x = clamp_zoom(st.zoom_x * scale_ratio, st.min_zoom_x, st.max_zoom_x);
                    st.zoom_y = clamp_zoom(st.zoom_y * scale_ratio, st.min_zoom_y, st.max_zoom_y);
                    st.offset += pan;
                }
                for (_, mut st, bounds, node, vis) in &mut editors.score_editors {
                    if !point_hits_editor(focal_point, bounds, node, vis) {
                        continue;
                    }
                    st.zoom_x =
                        clamp_zoom(st.zoom_x * scale_ratio, SCORE_MIN_ZOOM_X, SCORE_MAX_ZOOM_X);
                    st.offset += pan;
                }
            }
            _ => {}
        }
    }
}

#[cfg(feature = "throttler")]
type TimelineKeepAwakeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ArrangementTimelineState,
        Option<&'static KeepAwake>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

/// Synchronizes [`KeepAwake`] on [`ArrangementTimelineState`] entities so active live recording
/// and smooth zoom/pan interpolation keep the frame loop awake, while idle DAW views park at `0 Hz`.
#[cfg(feature = "throttler")]
pub fn sync_timeline_keep_awake(
    timelines: TimelineKeepAwakeQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    for (entity, state, awake_opt, node, vis) in &timelines {
        let visible = node_is_visible(node, vis);
        let recording = state.is_master_recording || state.tracks.iter().any(|t| t.is_recording);
        let interpolating = (state.zoom_x - state.target_zoom_x).abs() > INTERP_SETTLE_EPS
            || state.offset.distance_squared(state.target_offset)
                > INTERP_SETTLE_EPS * INTERP_SETTLE_EPS;
        let needs_awake = visible && (recording || interpolating);
        match (needs_awake, awake_opt.is_some()) {
            (true, false) => {
                commands.entity(entity).try_insert(KeepAwake);
            }
            (false, true) => {
                commands.entity(entity).try_remove::<KeepAwake>();
            }
            (true, true) | (false, false) => {}
        }
    }
}
