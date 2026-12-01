//! Multi-waveform oscillator module.
//!
//! This module provides the `OscillatorModule`, a versatile sound source
//! supporting multiple waveforms and a smooth, zero-crossing-locked CRT scope.

/// Oscillator node and its associated state, re-exported from the engine.
pub use audio_engine::modules::oscillator::{OscillatorNode, OscillatorState};
use bevy::prelude::*;

use crate::{
    audio::graph::GraphNode, core::module::TonaRackModule,
    modules::visualizer::visualization::prepare_visualization_node,
};

/// Number of horizontal columns rendered in the oscilloscope trace.
const OSC_SCOPE_POINT_COUNT: usize = 128;
/// Fixed circular sample buffer capacity (power-of-two, zero `Vec::drain` shifts).
const OSC_SCOPE_MAX_BUFFER: usize = 4096;
/// Audio-thread ring buffer capacity for oscillator visualization.
const OSC_RING_BUFFER_SIZE: usize = 4096;
/// Search window (in samples) scanned for rising zero-crossing triggers.
const OSC_TRIGGER_SEARCH_WINDOW: usize = 2048;
/// Negative arm threshold preventing noise chatter around zero crossings.
const OSC_TRIGGER_HYSTERESIS: f32 = 0.015;
/// Default display decimation stride (`2` samples/col = `256` samples = `5.33 ms` at `48 kHz`).
const OSC_STRIDE_SHORT: usize = 2;
/// Low-frequency display decimation stride (`4` samples/col = `512` samples = `10.67 ms` at `48 kHz`).
const OSC_STRIDE_LONG: usize = 4;
/// Measured waveform period threshold (in samples) above which [`OSC_STRIDE_LONG`] activates.
const OSC_LONG_PERIOD_THRESHOLD: usize = 220;
/// Minimum vertical stroke thickness as a percentage of the `60 px` scope height (`~2.2 px`).
const MIN_OSC_SCOPE_STROKE_PCT: f32 = 3.6;
/// Horizontal column overlap in percent so adjacent stroke segments fuse without hairline gaps.
const OSC_SCOPE_COL_OVERLAP_PCT: f32 = 0.16;
/// Full 100% UI span.
const FULL_PERCENT: f32 = 100.0;
/// Resting center-line percentage (`0.0` amplitude).
const SCOPE_CENTER_PCT: f32 = 50.0;
/// Vertical amplitude scale mapping `[-1.0, 1.0]` samples into `[8%, 92%]`.
const SCOPE_AMP_SCALE_PCT: f32 = 42.0;
/// Minimum clamped vertical percentage inside the scope container.
const SCOPE_MIN_PCT: f32 = 4.0;
/// Maximum clamped vertical percentage inside the scope container.
const SCOPE_MAX_PCT: f32 = 96.0;
/// Minimum percent change required to dirty a scope column `Node`.
const SCOPE_LAYOUT_EPS_PCT: f32 = 0.12;
/// Height of the oscillator scope viewport in pixels.
const OSC_SCOPE_HEIGHT_PX: f32 = 60.0;
/// Top margin above the scope container in pixels.
const OSC_SCOPE_MARGIN_TOP_PX: f32 = 10.0;
/// Bottom margin below the scope container in pixels.
const OSC_SCOPE_MARGIN_BOTTOM_PX: f32 = 8.0;
/// Inner padding of the scope container in pixels.
const OSC_SCOPE_PADDING_PX: f32 = 2.0;
/// Machined bezel border thickness around the recessed OLED scope bay.
const OSC_SCOPE_BORDER_PX: f32 = 1.0;
/// Corner radius of the scope container in pixels.
const OSC_SCOPE_RADIUS_PX: f32 = 4.5;
/// Decay multiplier applied to `live_rms` on frames with no newly read audio samples.
const IDLE_RMS_DECAY: f32 = 0.85;
/// Threshold below which a waveform window is treated as a calm center flatline.
const FLATLINE_SAMPLE_EPS: f32 = 1e-4;
/// Recessed jet-black OLED scope bay background.
const OSC_SCOPE_BG: Color = crate::ui::theme::Theme::OLED_BG;
/// Crisp technical emerald OLED trace color.
const OSC_SCOPE_TRACE_COLOR: Color = Color::srgb(0.06, 0.84, 0.56);

/// The `Oscillator` module provides basic periodic audio waveforms.
#[derive(Debug, Default)]
pub struct OscillatorModule;

const ICON_SVG_PATH: &str = "M2.5 12 C5.5 4 9.5 4 12 12 C14.5 20 18.5 20 21.5 12";

impl TonaRackModule for OscillatorModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(OscillatorNode::NODE_DOC, self.name())
    }

    fn name(&self) -> &'static str {
        "Oscillator"
    }

    fn category(&self) -> &'static str {
        "Source"
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(OscillatorNode::default())
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(OscillatorState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<OscillatorState>(
            self.name(),
            raw_json,
        )
    }

    fn setup_node_entity(&self, commands: &mut Commands, node_entity: Entity) {
        prepare_visualization_node(
            commands,
            node_entity,
            OscillatorNode::new,
            OSC_RING_BUFFER_SIZE,
        );
        commands
            .entity(node_entity)
            .insert(OscillatorScope::default());
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(commands, parent, &OscillatorNode::default());

        let col_step_pct = FULL_PERCENT / (OSC_SCOPE_POINT_COUNT as f32);
        let col_width_pct = col_step_pct + OSC_SCOPE_COL_OVERLAP_PCT;

        commands.entity(parent).with_children(|container| {
            container
                .spawn((
                    Node {
                        width: Val::Percent(FULL_PERCENT),
                        height: Val::Px(OSC_SCOPE_HEIGHT_PX),
                        min_height: Val::Px(OSC_SCOPE_HEIGHT_PX),
                        margin: UiRect {
                            top: Val::Px(OSC_SCOPE_MARGIN_TOP_PX),
                            bottom: Val::Px(OSC_SCOPE_MARGIN_BOTTOM_PX),
                            ..default()
                        },
                        padding: UiRect::all(Val::Px(OSC_SCOPE_PADDING_PX)),
                        border: UiRect::all(Val::Px(OSC_SCOPE_BORDER_PX)),
                        border_radius: BorderRadius::all(Val::Px(OSC_SCOPE_RADIUS_PX)),
                        overflow: Overflow::clip(),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BackgroundColor(OSC_SCOPE_BG),
                    BorderColor::from(crate::ui::theme::Theme::OLED_BORDER),
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                ))
                .with_children(|scope_root| {
                    for i in 0..OSC_SCOPE_POINT_COUNT {
                        scope_root.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Percent((i as f32) * col_step_pct),
                                bottom: Val::Percent(SCOPE_CENTER_PCT),
                                width: Val::Percent(col_width_pct),
                                height: Val::Percent(MIN_OSC_SCOPE_STROKE_PCT),
                                ..default()
                            },
                            BackgroundColor(OSC_SCOPE_TRACE_COLOR),
                            OscillatorScopePoint { index: i },
                            Transform::default(),
                            GlobalTransform::default(),
                            Visibility::default(),
                        ));
                    }
                });
        });
    }
}

/// Plugin to handle Oscillator visualization (oscilloscope display).
#[derive(Debug)]
pub struct OscillatorPlugin;

impl Plugin for OscillatorPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (prepare_oscillators, oscillator_scope_system));
        app.add_systems(
            PostUpdate,
            (prepare_oscillators, ApplyDeferred)
                .chain()
                .before(crate::audio::backend::sync_audio_graph),
        );
    }
}

/// State for the oscillator's circular sample ring, zero-crossing lock, and cached UI handles.
#[derive(Component, Default, Debug)]
pub struct OscillatorScope {
    /// Fixed-capacity `4096`-sample circular buffer of sanitized waveform samples.
    pub buffer: Vec<f32>,
    /// Last trigger distance from buffer tail for hysteresis phase stabilization.
    pub last_trigger: usize,
    /// Smoothed sanitized RMS amplitude of live samples (`0.0..=1.0`).
    pub live_rms: f32,
    /// Circular ring write cursor (`0..OSC_SCOPE_MAX_BUFFER`).
    write_pos: usize,
    /// Number of valid samples populated in `buffer` (`0..=OSC_SCOPE_MAX_BUFFER`).
    filled_len: usize,
    /// Reusable incoming read buffer (zero per-frame heap allocation).
    incoming_scratch: Vec<f32>,
    /// Cached scope point entities sorted by column index `0..128`.
    cached_points: Vec<(usize, Entity)>,
    /// True when the flat `50%` center trace is already applied to all columns.
    flatline_drawn: bool,
}

impl OscillatorScope {
    fn ingest_from_stream(
        &mut self,
        stream: &crate::modules::visualizer::visualization::AudioVisualizationStream,
    ) -> bool {
        if self.incoming_scratch.capacity() < OSC_SCOPE_MAX_BUFFER {
            self.incoming_scratch.reserve(OSC_SCOPE_MAX_BUFFER);
        }
        self.incoming_scratch.clear();
        crate::modules::visualizer::visualization::read_stream_to_buffer(
            stream,
            &mut self.incoming_scratch,
        );
        if self.incoming_scratch.is_empty() {
            return false;
        }

        if self.buffer.len() != OSC_SCOPE_MAX_BUFFER {
            let pre_existing: Vec<f32> = self.buffer.iter().copied().map(sanitize_sample).collect();
            self.buffer.clear();
            self.buffer.resize(OSC_SCOPE_MAX_BUFFER, 0.0);
            self.write_pos = 0;
            self.filled_len = 0;
            for s in pre_existing {
                self.push_ring_sample(s);
            }
        }

        let skip = self
            .incoming_scratch
            .len()
            .saturating_sub(OSC_SCOPE_MAX_BUFFER);
        let newest = &self.incoming_scratch[skip..];
        let mut energy_sum = 0.0f32;
        for &raw in newest {
            let s = sanitize_sample(raw);
            energy_sum += s * s;
            self.buffer[self.write_pos] = s;
            self.write_pos = (self.write_pos + 1) % OSC_SCOPE_MAX_BUFFER;
            if self.filled_len < OSC_SCOPE_MAX_BUFFER {
                self.filled_len += 1;
            }
        }
        let rms = (energy_sum / (newest.len() as f32)).sqrt().clamp(0.0, 1.0);
        self.live_rms = if rms.is_finite() { rms } else { 0.0 };
        self.incoming_scratch.clear();
        true
    }

    #[inline]
    fn push_ring_sample(&mut self, sample: f32) {
        self.buffer[self.write_pos] = sample;
        self.write_pos = (self.write_pos + 1) % OSC_SCOPE_MAX_BUFFER;
        if self.filled_len < OSC_SCOPE_MAX_BUFFER {
            self.filled_len += 1;
        }
    }

    #[inline]
    const fn effective_len(&self) -> usize {
        if self.filled_len > 0 {
            self.filled_len
        } else {
            self.buffer.len()
        }
    }

    #[inline]
    fn chronological_sample(&self, idx: usize) -> f32 {
        let len = self.effective_len();
        if idx >= len || self.buffer.is_empty() {
            return 0.0;
        }
        let raw = if self.filled_len == OSC_SCOPE_MAX_BUFFER
            && self.buffer.len() == OSC_SCOPE_MAX_BUFFER
        {
            self.buffer[(self.write_pos + idx) % OSC_SCOPE_MAX_BUFFER]
        } else {
            self.buffer[idx]
        };
        sanitize_sample(raw)
    }
}

/// Marker for an individual point in the scope display.
#[derive(Component, Debug)]
pub struct OscillatorScopePoint {
    index: usize,
}

type UnpreparedOscQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static crate::core::module::ModuleTypeComponent),
    (
        Added<crate::core::module::ModuleTypeComponent>,
        Without<crate::modules::visualizer::visualization::AudioVisualizationStream>,
    ),
>;

/// System that prepares newly added oscillators by injecting visualization streams.
pub fn prepare_oscillators(mut commands: Commands, query: UnpreparedOscQuery) {
    for (entity, module_type) in &query {
        if module_type.0 == "Oscillator" {
            prepare_visualization_node(
                &mut commands,
                entity,
                OscillatorNode::new,
                OSC_RING_BUFFER_SIZE,
            );
            commands.entity(entity).insert(OscillatorScope::default());
        }
    }
}

type OscillatorRootQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static crate::modules::visualizer::visualization::AudioVisualizationStream,
        &'static mut OscillatorScope,
        &'static Children,
        Has<crate::ui::widgets::blocks_lens::NodeBypassed>,
        Has<crate::ui::widgets::node::NodeCollapsed>,
    ),
>;

#[inline]
const fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

#[inline]
const fn sample_to_scope_pct(sample: f32) -> f32 {
    (SCOPE_CENTER_PCT + sanitize_sample(sample) * SCOPE_AMP_SCALE_PCT)
        .clamp(SCOPE_MIN_PCT, SCOPE_MAX_PCT)
}

/// Computes continuous vertical segment `(bottom_pct, height_pct)` connecting `pct_prev` and
/// `pct_curr` without dotted gaps on steep slopes, keeping flatline centered at exact `50.0%`.
#[inline]
const fn compute_continuous_stroke(pct_prev: f32, pct_curr: f32) -> (f32, f32) {
    let low = pct_prev.min(pct_curr);
    let span = (pct_curr - pct_prev).abs();
    let height = span.max(MIN_OSC_SCOPE_STROKE_PCT);
    let bottom = low.clamp(SCOPE_MIN_PCT, SCOPE_MAX_PCT - height);
    (bottom, height)
}

#[inline]
const fn val_pct_diff_exceeds(val: Val, target_pct: f32, eps: f32) -> bool {
    match val {
        Val::Percent(cur) => !cur.is_finite() || (cur - target_pct).abs() > eps,
        _ => true,
    }
}

fn apply_osc_scope_columns(
    cached_points: &[(usize, Entity)],
    col_pcts: &[f32; OSC_SCOPE_POINT_COUNT],
    points: &mut Query<(&mut Node, &OscillatorScopePoint)>,
) {
    for &(idx, entity) in cached_points {
        if idx >= OSC_SCOPE_POINT_COUNT {
            continue;
        }
        if let Ok((mut node, _)) = points.get_mut(entity) {
            let pct_curr = col_pcts[idx];
            let pct_prev = if idx > 0 { col_pcts[idx - 1] } else { pct_curr };
            let (bottom_pct, height_pct) = compute_continuous_stroke(pct_prev, pct_curr);
            if val_pct_diff_exceeds(node.bottom, bottom_pct, SCOPE_LAYOUT_EPS_PCT) {
                node.bottom = Val::Percent(bottom_pct);
            }
            if val_pct_diff_exceeds(node.height, height_pct, SCOPE_LAYOUT_EPS_PCT) {
                node.height = Val::Percent(height_pct);
            }
        }
    }
}

/// Finds a phase-stabilized rising zero-crossing index and adaptive display stride (`2` or `4`).
fn select_trigger_and_stride(
    scope: &mut OscillatorScope,
    crossings: &mut Vec<usize>,
) -> (usize, usize) {
    let len = scope.effective_len();
    let short_span = OSC_SCOPE_POINT_COUNT * OSC_STRIDE_SHORT;
    if len <= short_span {
        return (len.saturating_sub(OSC_SCOPE_POINT_COUNT), 1);
    }

    crossings.clear();
    let search_start = len.saturating_sub(OSC_TRIGGER_SEARCH_WINDOW);
    let search_limit = len.saturating_sub(short_span);
    let mut armed = false;
    for i in search_start..search_limit {
        let s0 = scope.chronological_sample(i);
        let s1 = scope.chronological_sample(i + 1);
        if s0 <= -OSC_TRIGGER_HYSTERESIS {
            armed = true;
        }
        if armed && s0 <= 0.0 && s1 > 0.0 {
            crossings.push(i + 1);
            armed = false;
        }
    }

    let measured_period = if crossings.len() >= 2 {
        crossings[crossings.len() - 1].saturating_sub(crossings[crossings.len() - 2])
    } else {
        0
    };
    let long_span = OSC_SCOPE_POINT_COUNT * OSC_STRIDE_LONG;
    let stride = if measured_period > OSC_LONG_PERIOD_THRESHOLD && len > long_span {
        OSC_STRIDE_LONG
    } else {
        OSC_STRIDE_SHORT
    };
    let span = OSC_SCOPE_POINT_COUNT * stride;
    let max_valid_start = len.saturating_sub(span);

    let target_tail_dist =
        if scope.last_trigger >= span && scope.last_trigger <= OSC_TRIGGER_SEARCH_WINDOW {
            scope.last_trigger
        } else {
            span
        };

    let chosen = crossings
        .iter()
        .copied()
        .filter(|&idx| idx <= max_valid_start)
        .min_by_key(|&idx| (len - idx).abs_diff(target_tail_dist));

    if let Some(trig_idx) = chosen {
        scope.last_trigger = len - trig_idx;
        (trig_idx, stride)
    } else {
        (max_valid_start, stride)
    }
}

fn populate_osc_point_cache(
    children: &Children,
    children_query: &Query<&Children>,
    points: &Query<(&mut Node, &OscillatorScopePoint)>,
    stack: &mut Vec<Entity>,
    out: &mut Vec<(usize, Entity)>,
) {
    out.clear();
    stack.clear();
    stack.extend_from_slice(children);
    while let Some(entity) = stack.pop() {
        if let Ok((_, point)) = points.get(entity) {
            out.push((point.index, entity));
        }
        if let Ok(grand_children) = children_query.get(entity) {
            stack.extend_from_slice(grand_children);
        }
    }
    out.sort_unstable_by_key(|&(idx, _)| idx);
}

/// System that updates the continuous oscilloscope UI trace from real audio data.
pub fn oscillator_scope_system(
    mut roots: OscillatorRootQuery,
    mut points: Query<(&mut Node, &OscillatorScopePoint)>,
    children_query: Query<&Children>,
    mut stack: Local<Vec<Entity>>,
    mut crossings_scratch: Local<Vec<usize>>,
) {
    for (stream, mut scope, children, is_bypassed, is_collapsed) in &mut roots {
        let read_any = scope.ingest_from_stream(stream);
        if !read_any && scope.live_rms > FLATLINE_SAMPLE_EPS {
            let next_rms = scope.live_rms * IDLE_RMS_DECAY;
            scope.live_rms = if next_rms > FLATLINE_SAMPLE_EPS {
                next_rms
            } else {
                0.0
            };
        }

        if is_collapsed {
            continue;
        }
        if is_bypassed && scope.flatline_drawn && !scope.cached_points.is_empty() {
            continue;
        }
        if !read_any && !is_bypassed && !scope.cached_points.is_empty() {
            continue;
        }

        let cache_invalid = scope.cached_points.is_empty()
            || scope
                .cached_points
                .iter()
                .any(|&(_, e)| !points.contains(e));
        if cache_invalid {
            populate_osc_point_cache(
                children,
                &children_query,
                &points,
                &mut stack,
                &mut scope.cached_points,
            );
        }

        let mut col_pcts = [SCOPE_CENTER_PCT; OSC_SCOPE_POINT_COUNT];
        let mut all_flat = true;
        if !is_bypassed && scope.effective_len() > 0 {
            let (read_index, stride) =
                select_trigger_and_stride(&mut scope, &mut crossings_scratch);
            let eff_len = scope.effective_len();
            let mut max_abs = 0.0f32;
            for (i, slot) in col_pcts.iter_mut().enumerate() {
                let sample_pos = read_index + i * stride;
                let s = if sample_pos < eff_len {
                    scope.chronological_sample(sample_pos)
                } else {
                    0.0
                };
                max_abs = max_abs.max(s.abs());
                *slot = sample_to_scope_pct(s);
            }
            all_flat = max_abs <= FLATLINE_SAMPLE_EPS;
            if all_flat {
                col_pcts.fill(SCOPE_CENTER_PCT);
            }
        }

        apply_osc_scope_columns(&scope.cached_points, &col_pcts, &mut points);
        scope.flatline_drawn = is_bypassed || all_flat;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_continuous_stroke_connects_steep_square_edge_and_centers_flatline() {
        let (flat_bottom, flat_height) =
            compute_continuous_stroke(SCOPE_CENTER_PCT, SCOPE_CENTER_PCT);
        assert_eq!(flat_bottom, SCOPE_CENTER_PCT);
        assert_eq!(flat_height, MIN_OSC_SCOPE_STROKE_PCT);

        let low_pct = sample_to_scope_pct(-1.0);
        let high_pct = sample_to_scope_pct(1.0);
        let (edge_bottom, edge_height) = compute_continuous_stroke(low_pct, high_pct);
        assert_eq!(edge_bottom, low_pct);
        assert!((edge_bottom + edge_height - high_pct).abs() < 1e-4);

        // Non-finite samples sanitize cleanly to 50% flatline without NaN.
        assert_eq!(sample_to_scope_pct(f32::NAN), SCOPE_CENTER_PCT);
    }

    #[test]
    fn test_adaptive_trigger_selects_long_stride_for_bass_sine() {
        let mut scope = OscillatorScope {
            buffer: vec![0.0; OSC_SCOPE_MAX_BUFFER],
            filled_len: OSC_SCOPE_MAX_BUFFER,
            ..Default::default()
        };
        // 80 Hz at 48 kHz -> 600-sample period (> 220 threshold -> stride = 4)
        for (i, slot) in scope
            .buffer
            .iter_mut()
            .enumerate()
            .take(OSC_SCOPE_MAX_BUFFER)
        {
            let phase = core::f32::consts::TAU * 80.0 * (i as f32) / 48_000.0;
            *slot = phase.sin();
        }
        let mut crossings = Vec::new();
        let (trig_idx, stride) = select_trigger_and_stride(&mut scope, &mut crossings);
        assert_eq!(stride, OSC_STRIDE_LONG);
        assert!(scope.chronological_sample(trig_idx) > 0.0);
        assert!(scope.chronological_sample(trig_idx - 1) <= 0.0);
    }
}
