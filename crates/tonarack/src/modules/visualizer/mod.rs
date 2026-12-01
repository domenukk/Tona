//! Real-time audio spectrum visualization.
//!
//! Provides `VisualizerModule`, displaying a smooth, `dt`-stable 32-band
//! Hann-windowed audio spectrum with peak-hold exponential decay.

#[cfg(feature = "all_nodes")]
mod fft;
/// `visualization` module.
pub mod visualization;

#[cfg(feature = "all_nodes")]
use audio_engine::graph::GraphNode;
/// Visualizer node and its associated state, re-exported from the engine.
#[cfg(feature = "all_nodes")]
pub use audio_engine::modules::visualizer::{VisualizerNode, VisualizerState};
use bevy::prelude::*;
#[cfg(feature = "all_nodes")]
pub use fft::smooth_visualizer_bands;
#[cfg(feature = "all_nodes")]
use fft::{
    FFT_SIZE, LIVE_SIGNAL_EPSILON, MAX_FFT_SAMPLE_ABS, decay_stale_target_bands,
    process_visualizer_fft_at_sr, sanitize_band_pct, sanitize_dt,
};

/// Number of logarithmic spectrum bands rendered by the visualizer (`20 Hz..20 kHz`).
pub const VISUALIZER_BAND_COUNT: usize = 32;
/// Minimum rendered bar height in percent.
pub const MIN_VIS_BAR_PCT: f32 = 2.0;
/// Maximum rendered bar height in percent.
pub const MAX_VIS_BAR_PCT: f32 = 98.0;
/// Maximum clamped frame delta-time (in seconds) for exponential visualizer smoothing.
pub const MAX_VIS_DT_SECS: f32 = 0.25;
/// Grace window (in seconds) after the last live FFT frame before target bands decay.
pub const STALE_GRACE_SECS: f64 = 0.18;
/// Peak indicator hold time (in seconds) before smooth exponential release begins.
pub const PEAK_HOLD_SECS: f32 = 0.28;

#[cfg(feature = "all_nodes")]
const VIS_RING_BUFFER_SIZE: usize = 8192;
#[cfg(feature = "all_nodes")]
const PEAK_DECAY_RATE: f32 = 6.5;
#[cfg(feature = "all_nodes")]
const VIS_LAYOUT_EPSILON_PCT: f32 = 0.55;
#[cfg(feature = "all_nodes")]
const MIN_VIS_UI_COMMIT_INTERVAL_SECS: f64 = 1.0 / 30.0;
#[cfg(feature = "all_nodes")]
const VIS_CONVERGED_EPSILON_PCT: f32 = 0.05;
#[cfg(feature = "all_nodes")]
const MAX_PEAK_BOTTOM_PCT: f32 = 99.0;
#[cfg(feature = "all_nodes")]
const VIS_CONTAINER_WIDTH_PX: f32 = 220.0;
#[cfg(feature = "all_nodes")]
const VIS_CONTAINER_HEIGHT_PX: f32 = 110.0;
#[cfg(feature = "all_nodes")]
const VIS_CONTAINER_PADDING_PX: f32 = 5.0;
#[cfg(feature = "all_nodes")]
const VIS_CONTAINER_BORDER_PX: f32 = 1.0;
#[cfg(feature = "all_nodes")]
const VIS_CONTAINER_RADIUS_PX: f32 = 4.5;
#[cfg(feature = "all_nodes")]
const VIS_COLUMN_WIDTH_PCT: f32 = 2.8;
#[cfg(feature = "all_nodes")]
const FULL_PERCENT: f32 = 100.0;
#[cfg(feature = "all_nodes")]
const VIS_COLUMN_MARGIN_X_PX: f32 = 0.5;
#[cfg(feature = "all_nodes")]
const VIS_BAR_RADIUS_PX: f32 = 1.5;
#[cfg(feature = "all_nodes")]
const VIS_PEAK_HEIGHT_PX: f32 = 2.0;
#[cfg(feature = "all_nodes")]
const VIS_CONTAINER_BG: Color = crate::ui::theme::Theme::OLED_BG;
#[cfg(feature = "all_nodes")]
const VIS_PEAK_COLOR: Color = Color::srgba(0.94, 0.97, 1.0, 0.86);

/// Precision industrial 32-band spectrum gradient
/// (`Signal Orange #FF4F00 -> Amber #F59E0B -> Technical Emerald #10B981 -> Cobalt #2563EB -> Ice #60A5FA`).
#[cfg(feature = "all_nodes")]
const STUDIO_BAND_GRADIENT_STOPS: [[f32; 3]; 5] = [
    [1.000, 0.310, 0.000],
    [0.961, 0.620, 0.043],
    [0.063, 0.725, 0.506],
    [0.145, 0.388, 0.922],
    [0.376, 0.647, 0.980],
];

#[cfg(feature = "all_nodes")]
#[must_use]
fn studio_band_color(band: u8) -> Color {
    let max_idx = (VISUALIZER_BAND_COUNT - 1) as f32;
    let t = (f32::from(band) / max_idx).clamp(0.0, 1.0);
    let segments = (STUDIO_BAND_GRADIENT_STOPS.len() - 1) as f32;
    let scaled = t * segments;
    let seg_idx = (scaled.floor() as usize).min(STUDIO_BAND_GRADIENT_STOPS.len() - 2);
    let frac = scaled - (seg_idx as f32);
    let c0 = STUDIO_BAND_GRADIENT_STOPS[seg_idx];
    let c1 = STUDIO_BAND_GRADIENT_STOPS[seg_idx + 1];
    Color::srgb(
        c0[0] + (c1[0] - c0[0]) * frac,
        c0[1] + (c1[1] - c0[1]) * frac,
        c0[2] + (c1[2] - c0[2]) * frac,
    )
}

/// Plugin for the visualizer module.
#[derive(Debug)]
pub struct VisualizerPlugin;

impl Plugin for VisualizerPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "all_nodes")]
        {
            app.add_systems(Update, visualizer_system);
            app.add_systems(
                PostUpdate,
                (prepare_visualizers, ApplyDeferred)
                    .chain()
                    .before(crate::audio::backend::sync_audio_graph),
            );
        }
        #[cfg(not(feature = "all_nodes"))]
        core::hint::black_box(app);
    }
}

/// Component holding the sliding `2048`-sample ring history, smoothed bands, and cached UI handles.
#[derive(Component, Debug)]
pub struct VisualizerBuffer {
    /// Incoming chunk staging buffer populated from [`visualization::AudioVisualizationStream`].
    pub audio_data: Vec<f32>,
    /// Smoothed frequency band heights (`[2.0, 98.0]%`) for UI display.
    pub smoothed_bands: [f32; VISUALIZER_BAND_COUNT],
    /// Target frequency band heights (`[2.0, 98.0]%`) updated by the FFT analyzer.
    pub target_bands: [f32; VISUALIZER_BAND_COUNT],
    /// Last elapsed time (in seconds) a live non-silent FFT updated `target_bands`.
    pub last_update_time: f64,
    /// Per-band peak-hold remaining timer (in seconds) before smooth exponential decay.
    pub peak_hold_timers: [f32; VISUALIZER_BAND_COUNT],
    pub(super) history_ring: Vec<f32>,
    pub(super) history_write_pos: usize,
    pub(super) history_filled: usize,
    cached_ui_entities: Vec<Entity>,
    pub(super) last_ui_commit_time: f64,
    pub(super) initialized: bool,
    pub(super) settled_at_rest: bool,
}

impl Default for VisualizerBuffer {
    fn default() -> Self {
        Self {
            audio_data: Vec::new(),
            smoothed_bands: [MIN_VIS_BAR_PCT; VISUALIZER_BAND_COUNT],
            target_bands: [MIN_VIS_BAR_PCT; VISUALIZER_BAND_COUNT],
            last_update_time: 0.0,
            peak_hold_timers: [0.0; VISUALIZER_BAND_COUNT],
            history_ring: Vec::new(),
            history_write_pos: 0,
            history_filled: 0,
            cached_ui_entities: Vec::new(),
            last_ui_commit_time: -1.0,
            initialized: false,
            settled_at_rest: false,
        }
    }
}

impl VisualizerBuffer {
    /// Returns normalized live spectral energy in `[0.0, 1.0]` for audio-reactive cable highlights.
    #[must_use]
    pub fn normalized_live_energy(&self) -> f32 {
        let span = MAX_VIS_BAR_PCT - MIN_VIS_BAR_PCT;
        if span <= 0.0 {
            return 0.0;
        }
        let mut max_norm = 0.0f32;
        for &b in &self.smoothed_bands {
            if b.is_finite() {
                max_norm = max_norm.max(((b - MIN_VIS_BAR_PCT) / span).clamp(0.0, 1.0));
            }
        }
        max_norm
    }

    #[cfg(feature = "all_nodes")]
    pub(super) fn ingest_incoming_samples(&mut self) -> bool {
        if self.audio_data.is_empty() {
            return false;
        }
        if self.history_ring.len() != FFT_SIZE {
            self.history_ring.resize(FFT_SIZE, 0.0);
            self.history_write_pos = 0;
            self.history_filled = 0;
        }

        let skip = self.audio_data.len().saturating_sub(FFT_SIZE);
        let slice = &self.audio_data[skip..];
        let mut saw_live = false;
        for &raw in slice {
            let s = if raw.is_finite() {
                raw.clamp(-MAX_FFT_SAMPLE_ABS, MAX_FFT_SAMPLE_ABS)
            } else {
                0.0
            };
            if s.abs() > LIVE_SIGNAL_EPSILON {
                saw_live = true;
            }
            self.history_ring[self.history_write_pos] = s;
            self.history_write_pos = (self.history_write_pos + 1) % FFT_SIZE;
        }
        self.history_filled = self
            .history_filled
            .saturating_add(slice.len())
            .min(FFT_SIZE);
        self.audio_data.clear();
        saw_live
    }
}

/// The `Visualizer` module provides visual feedback of frequency content.
#[cfg(feature = "all_nodes")]
#[derive(Debug, Clone, Default)]
pub struct VisualizerModule;

const ICON_SVG_PATH: &str = "M3 5 H21 V19 H3 Z M5 12 L8 12 L10 8 L13 16 L15.5 10 L17.5 12 L19 12";

#[cfg(feature = "all_nodes")]
impl crate::core::module::TonaRackModule for VisualizerModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Visualizer"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(VisualizerState {})
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<VisualizerState>(
            self.name(),
            raw_json,
        )
    }

    fn category(&self) -> &'static str {
        "Visualization"
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(VisualizerNode::NODE_DOC, self.name())
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(VisualizerNode::new(None))
    }

    fn setup_node_entity(&self, commands: &mut Commands, node_entity: Entity) {
        self::visualization::prepare_visualization_node(
            commands,
            node_entity,
            VisualizerNode::new,
            VIS_RING_BUFFER_SIZE,
        );
        commands
            .entity(node_entity)
            .insert(VisualizerBuffer::default());
    }

    fn build_ui(&self, commands: &mut Commands, root: Entity) {
        commands.entity(root).with_children(|parent| {
            parent
                .spawn((
                    Node {
                        width: Val::Px(VIS_CONTAINER_WIDTH_PX),
                        height: Val::Px(VIS_CONTAINER_HEIGHT_PX),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::FlexEnd,
                        justify_content: JustifyContent::SpaceBetween,
                        padding: UiRect::all(Val::Px(VIS_CONTAINER_PADDING_PX)),
                        border: UiRect::all(Val::Px(VIS_CONTAINER_BORDER_PX)),
                        border_radius: BorderRadius::all(Val::Px(VIS_CONTAINER_RADIUS_PX)),
                        ..default()
                    },
                    BackgroundColor(VIS_CONTAINER_BG),
                    BorderColor::from(crate::ui::theme::Theme::OLED_BORDER),
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                ))
                .with_children(|container| {
                    for i in 0..(VISUALIZER_BAND_COUNT as u8) {
                        let band_color = studio_band_color(i);
                        container
                            .spawn((
                                Node {
                                    width: Val::Percent(VIS_COLUMN_WIDTH_PCT),
                                    height: Val::Percent(FULL_PERCENT),
                                    flex_direction: FlexDirection::Column,
                                    justify_content: JustifyContent::FlexEnd,
                                    margin: UiRect::horizontal(Val::Px(VIS_COLUMN_MARGIN_X_PX)),
                                    ..default()
                                },
                                Transform::default(),
                                GlobalTransform::default(),
                                Visibility::default(),
                            ))
                            .with_children(|column| {
                                column.spawn((
                                    Node {
                                        width: Val::Percent(FULL_PERCENT),
                                        height: Val::Percent(MIN_VIS_BAR_PCT),
                                        border_radius: BorderRadius::all(Val::Px(
                                            VIS_BAR_RADIUS_PX,
                                        )),
                                        ..default()
                                    },
                                    BackgroundColor(band_color),
                                    VisualizerBar { band: i },
                                    Transform::default(),
                                    GlobalTransform::default(),
                                    Visibility::default(),
                                ));

                                column.spawn((
                                    Node {
                                        width: Val::Percent(FULL_PERCENT),
                                        height: Val::Px(VIS_PEAK_HEIGHT_PX),
                                        position_type: PositionType::Absolute,
                                        bottom: Val::Percent(MIN_VIS_BAR_PCT),
                                        ..default()
                                    },
                                    BackgroundColor(VIS_PEAK_COLOR),
                                    VisualizerPeak {
                                        band: i,
                                        value: MIN_VIS_BAR_PCT,
                                    },
                                    Transform::default(),
                                    GlobalTransform::default(),
                                    Visibility::default(),
                                ));
                            });
                    }
                });
        });
    }
}

#[derive(Component, Debug, Default, Clone, Copy)]
/// Component tracking the peak-hold height of a frequency band indicator.
pub struct VisualizerPeak {
    /// The frequency band index (`0..32`).
    pub band: u8,
    /// The current peak value (`2.0..=99.0`).
    pub value: f32,
}

#[derive(Component, Debug, Default, Clone, Copy)]
/// Component for a single bar in the visualizer UI.
pub struct VisualizerBar {
    /// The frequency band index (`0..32`).
    pub band: u8,
}

#[cfg(feature = "all_nodes")]
type UnpreparedVisualizerQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static crate::core::module::ModuleTypeComponent),
    (
        Added<crate::core::module::ModuleTypeComponent>,
        Without<self::visualization::AudioVisualizationStream>,
    ),
>;

/// Detects newly added `Visualizer` entities and injects the `RingBuffer` stream.
#[cfg(feature = "all_nodes")]
pub fn prepare_visualizers(mut commands: Commands, query: UnpreparedVisualizerQuery) {
    for (entity, module_type) in &query {
        if module_type.0 == "Visualizer" {
            self::visualization::prepare_visualization_node(
                &mut commands,
                entity,
                VisualizerNode::new,
                VIS_RING_BUFFER_SIZE,
            );
            commands.entity(entity).insert(VisualizerBuffer::default());
        }
    }
}

#[cfg(feature = "all_nodes")]
type VisualizerComponents<'a> = (
    &'a mut Node,
    Option<&'a VisualizerBar>,
    Option<&'a mut VisualizerPeak>,
);

#[cfg(feature = "all_nodes")]
type VisualizerQuery<'w, 's> =
    Query<'w, 's, VisualizerComponents<'static>, Or<(With<VisualizerBar>, With<VisualizerPeak>)>>;

#[cfg(feature = "all_nodes")]
type VisualizerRootQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static self::visualization::AudioVisualizationStream,
        Option<&'static Children>,
        &'static mut VisualizerBuffer,
        Has<crate::ui::widgets::node::NodeCollapsed>,
    ),
>;

#[cfg(feature = "all_nodes")]
#[inline]
const fn val_pct_diff_exceeds(val: Val, target_pct: f32, eps: f32) -> bool {
    match val {
        Val::Percent(cur) => !cur.is_finite() || (cur - target_pct).abs() > eps,
        _ => true,
    }
}

#[cfg(feature = "all_nodes")]
fn bands_converged_at_rest(buffer: &VisualizerBuffer) -> bool {
    buffer
        .target_bands
        .iter()
        .chain(buffer.smoothed_bands.iter())
        .all(|&v| (v - MIN_VIS_BAR_PCT).abs() <= VIS_CONVERGED_EPSILON_PCT)
}

#[cfg(feature = "all_nodes")]
fn update_visualizer_ui_entities(
    buffer: &mut VisualizerBuffer,
    components: &mut VisualizerQuery,
    safe_dt: f32,
    peak_decay_factor: f32,
) -> bool {
    let mut any_peak_above_rest = false;
    let cached_len = buffer.cached_ui_entities.len();
    for cached_idx in 0..cached_len {
        let entity = buffer.cached_ui_entities[cached_idx];
        let Ok((mut node, bar_opt, peak_opt)) = components.get_mut(entity) else {
            continue;
        };

        if let Some(bar) = bar_opt
            && let Some(&val) = buffer.smoothed_bands.get(usize::from(bar.band))
        {
            let clamped = sanitize_band_pct(val);
            if val_pct_diff_exceeds(node.height, clamped, VIS_LAYOUT_EPSILON_PCT) {
                node.height = Val::Percent(clamped);
            }
        }

        let Some(mut peak) = peak_opt else {
            continue;
        };
        let band_idx = usize::from(peak.band);
        let Some(&val) = buffer.smoothed_bands.get(band_idx) else {
            continue;
        };
        let current_mag = sanitize_band_pct(val);
        let prev_peak = if peak.value.is_finite() {
            peak.value.clamp(0.0, MAX_PEAK_BOTTOM_PCT)
        } else {
            MIN_VIS_BAR_PCT
        };

        if current_mag >= prev_peak {
            peak.value = current_mag;
            buffer.peak_hold_timers[band_idx] = PEAK_HOLD_SECS;
        } else if buffer.peak_hold_timers[band_idx] > 0.0 {
            buffer.peak_hold_timers[band_idx] =
                (buffer.peak_hold_timers[band_idx] - safe_dt).max(0.0);
            peak.value = prev_peak;
        } else {
            peak.value = current_mag + (prev_peak - current_mag) * peak_decay_factor;
        }

        let display_val = peak.value.clamp(MIN_VIS_BAR_PCT, MAX_PEAK_BOTTOM_PCT);
        if display_val - MIN_VIS_BAR_PCT > VIS_CONVERGED_EPSILON_PCT
            || buffer.peak_hold_timers[band_idx] > 0.0
        {
            any_peak_above_rest = true;
        }
        if val_pct_diff_exceeds(node.bottom, display_val, VIS_LAYOUT_EPSILON_PCT) {
            node.bottom = Val::Percent(display_val);
        }
    }
    any_peak_above_rest
}

#[cfg(feature = "all_nodes")]
fn populate_visualizer_ui_cache(
    root_children: &Children,
    children_query: &Query<&Children>,
    components: &VisualizerQuery,
    stack: &mut Vec<Entity>,
    out: &mut Vec<Entity>,
) {
    out.clear();
    stack.clear();
    stack.extend_from_slice(root_children);
    while let Some(entity) = stack.pop() {
        if components.contains(entity) {
            out.push(entity);
        }
        if let Ok(grand_children) = children_query.get(entity) {
            stack.extend_from_slice(grand_children);
        }
    }
}

/// System to update visualizer bars and peak-hold indicators from live audio streams.
#[cfg(feature = "all_nodes")]
pub fn visualizer_system(
    mut roots: VisualizerRootQuery,
    children_query: Query<&Children>,
    mut components: VisualizerQuery,
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
    time: Res<Time>,
    mut stack: Local<Vec<Entity>>,
) {
    let live_sample_rate = backend.as_deref().map_or(
        audio_engine::constants::DEFAULT_SAMPLE_RATE,
        crate::audio::backend::AudioBackend::live_sample_rate_hz,
    );
    let safe_dt = sanitize_dt(time.delta_secs());
    let raw_elapsed = time.elapsed_secs_f64();
    let current_time = if raw_elapsed.is_finite() {
        raw_elapsed
    } else {
        0.0
    };

    for (stream, children_opt, mut buffer, is_collapsed) in &mut roots {
        if buffer.audio_data.capacity() < FFT_SIZE {
            buffer.audio_data.reserve(FFT_SIZE);
        }
        let prev_len = buffer.audio_data.len();
        self::visualization::read_stream_to_buffer(stream, &mut buffer.audio_data);
        let read_any = buffer.audio_data.len() != prev_len;

        if !buffer.initialized {
            buffer.initialized = true;
            buffer.last_update_time = current_time;
            buffer.target_bands.fill(MIN_VIS_BAR_PCT);
            buffer.smoothed_bands.fill(MIN_VIS_BAR_PCT);
            buffer.peak_hold_timers.fill(0.0);
            if !read_any {
                continue;
            }
        }

        let ui_due = buffer.last_ui_commit_time < 0.0
            || current_time <= 0.0
            || (current_time - buffer.last_ui_commit_time) >= MIN_VIS_UI_COMMIT_INTERVAL_SECS;

        if read_any {
            if ui_due {
                process_visualizer_fft_at_sr(&mut buffer, current_time, live_sample_rate);
            } else {
                // Keep draining incoming samples into the rolling 2048-sample ring without
                // allocating an FFT spectrum between 30 Hz UI commits.
                if buffer.ingest_incoming_samples() {
                    buffer.last_update_time = current_time;
                    buffer.settled_at_rest = false;
                }
            }
        } else if buffer.settled_at_rest {
            continue;
        }

        if current_time - buffer.last_update_time > STALE_GRACE_SECS {
            decay_stale_target_bands(&mut buffer, safe_dt);
        }
        smooth_visualizer_bands(&mut buffer, safe_dt);

        let Some(children) = children_opt.filter(|c| !is_collapsed && !c.is_empty()) else {
            buffer.settled_at_rest = !read_any && bands_converged_at_rest(&buffer);
            continue;
        };

        if buffer.cached_ui_entities.is_empty()
            || buffer
                .cached_ui_entities
                .iter()
                .any(|&e| !components.contains(e))
        {
            populate_visualizer_ui_cache(
                children,
                &children_query,
                &components,
                &mut stack,
                &mut buffer.cached_ui_entities,
            );
        }

        if !ui_due {
            continue;
        }
        let ui_dt =
            if buffer.last_ui_commit_time >= 0.0 && current_time > buffer.last_ui_commit_time {
                sanitize_dt((current_time - buffer.last_ui_commit_time) as f32)
            } else {
                safe_dt
            };
        let ui_peak_decay = (-PEAK_DECAY_RATE * ui_dt).exp();
        buffer.last_ui_commit_time = current_time;

        let any_peak_active =
            update_visualizer_ui_entities(&mut buffer, &mut components, ui_dt, ui_peak_decay);
        buffer.settled_at_rest = !read_any && !any_peak_active && bands_converged_at_rest(&buffer);
    }
}

#[cfg(all(test, feature = "all_nodes"))]
mod tests {
    use super::*;

    const TEST_INITIAL_BAND_PCT: f32 = 10.0;
    const TEST_TARGET_BAND_PCT: f32 = 85.0;
    const TEST_HIGH_SWING_PCT: f32 = 92.0;
    const TEST_LOW_SWING_PCT: f32 = 8.0;
    const TEST_LARGE_SW_RENDER_DT_SECS: f32 = 0.65;
    const TEST_STABILITY_STEPS: usize = 240;

    #[test]
    fn smooth_visualizer_bands_stays_bounded_under_large_software_render_dt() {
        let mut buf = VisualizerBuffer::default();
        buf.smoothed_bands.fill(TEST_INITIAL_BAND_PCT);
        buf.target_bands.fill(TEST_TARGET_BAND_PCT);

        for step in 0..TEST_STABILITY_STEPS {
            buf.target_bands[0] = if step % 2 == 0 {
                TEST_HIGH_SWING_PCT
            } else {
                TEST_LOW_SWING_PCT
            };
            smooth_visualizer_bands(&mut buf, TEST_LARGE_SW_RENDER_DT_SECS);
            for (idx, &v) in buf.smoothed_bands.iter().enumerate() {
                assert!(
                    v.is_finite() && (MIN_VIS_BAR_PCT..=MAX_VIS_BAR_PCT).contains(&v),
                    "Band {idx} diverged at step {step}: {v}"
                );
            }
        }
    }
}
