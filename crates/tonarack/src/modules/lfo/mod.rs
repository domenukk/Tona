//! Low-frequency oscillator (LFO) module.
//!
//! This module provides the `LfoModule`, which generates sub-audio rate
//! modulation signals with a continuous `1.0 s` rolling CRT oscilloscope trace.

use std::collections::HashMap;

/// LFO node and its associated state, re-exported from the engine.
pub use audio_engine::modules::lfo::{LfoNode, LfoState};
use bevy::prelude::*;

#[cfg(feature = "std")]
use crate::modules::visualizer::visualization::prepare_visualization_node;
use crate::{audio::graph::GraphNode, core::module::TonaRackModule};

/// Number of horizontal columns rendered in the LFO scope.
const LFO_SCOPE_POINT_COUNT: usize = 128;
/// Fixed rolling window length (`1.0 s` at `48 kHz`) eliminating horizontal scale squash and `Vec::drain`.
const LFO_SCOPE_WINDOW_SAMPLES: usize = 48_000;
/// Audio-thread ring buffer capacity for LFO visualization.
#[cfg(feature = "std")]
const LFO_RING_BUFFER_SIZE: usize = 4096;
/// Initial capacity for the per-scope incoming chunk buffer.
const LFO_SCRATCH_CAPACITY: usize = 4096;
/// Number of recent tail samples inspected when estimating live LFO output energy.
const LFO_LIVE_RMS_TAIL_SAMPLES: usize = 512;
/// Minimum vertical stroke thickness as a percentage of the `46 px` scope height (`~3.9 px`).
const MIN_LFO_SCOPE_STROKE_PCT: f32 = 8.5;
/// Horizontal column overlap in percent so adjacent segments form a seamless continuous trace.
const LFO_SCOPE_COL_OVERLAP_PCT: f32 = 0.36;
/// Full 100% UI span.
const FULL_PERCENT: f32 = 100.0;
/// Center-line percentage (`0.0` signal level).
const SCOPE_CENTER_PCT: f32 = 50.0;
/// Vertical scale mapping `[-1.0, 1.0]` samples into `[8%, 92%]`.
const SCOPE_AMP_SCALE_PCT: f32 = 42.0;
/// Lower vertical clamp percentage inside the scope container.
const SCOPE_MIN_PCT: f32 = 4.0;
/// Upper vertical clamp percentage inside the scope container.
const SCOPE_MAX_PCT: f32 = 96.0;
/// Minimum percent delta required to write a layout update to Taffy.
const SCOPE_LAYOUT_EPS_PCT: f32 = 0.55;
/// Minimum interval (seconds) between Taffy `Node` layout commits for smooth 30 Hz CRT trace.
const MIN_LFO_UI_COMMIT_INTERVAL_SECS: f64 = 1.0 / 30.0;
/// Height of the LFO scope viewport in pixels.
const LFO_SCOPE_HEIGHT_PX: f32 = 46.0;
/// Minimum width of the LFO scope viewport in pixels.
const LFO_SCOPE_MIN_WIDTH_PX: f32 = 132.0;
/// Top margin above the LFO scope viewport in pixels.
const LFO_SCOPE_MARGIN_TOP_PX: f32 = 3.0;
/// Bottom margin below the LFO scope viewport in pixels.
const LFO_SCOPE_MARGIN_BOTTOM_PX: f32 = 4.0;
/// Inner padding of the LFO scope viewport in pixels.
const LFO_SCOPE_PADDING_PX: f32 = 2.0;
/// Machined bezel border thickness around the recessed OLED LFO scope bay.
const LFO_SCOPE_BORDER_PX: f32 = 1.0;
/// Corner radius of the LFO scope viewport in pixels.
const LFO_SCOPE_RADIUS_PX: f32 = 4.5;
/// Decimation stride (`4x` = `4.0 s` rolling history) for sub-1 Hz LFO rates (`0.10..0.90 Hz`).
const LFO_SLOW_DECIMATE_STRIDE: usize = 4;
/// Rate threshold (Hz) below which the 4-second decimated ring is displayed so full cycles appear.
const LFO_SLOW_RATE_THRESHOLD_HZ: f32 = 0.90;
/// Default LFO waveform index (`0` = Sine).
const LFO_DEFAULT_SHAPE_INDEX: u8 = 0;
/// Recessed jet-black OLED scope bay background.
const LFO_SCOPE_BG: Color = crate::ui::theme::Theme::OLED_BG;
/// Crisp technical cobalt-ice OLED trace color.
const LFO_SCOPE_TRACE_COLOR: Color = Color::srgb(0.36, 0.78, 1.0);
/// Bipolar phosphor fill under the LFO curve toward the `0V` center axis.
const LFO_SCOPE_FILL_COLOR: Color = Color::srgba(0.24, 0.68, 1.0, 0.19);
/// Subtle `0V` center-axis hairline color.
const LFO_ZERO_AXIS_COLOR: Color = Color::srgba(0.66, 0.76, 0.90, 0.16);
/// Glowing live modulation output dot color on the right edge of the scope.
const LFO_LIVE_DOT_COLOR: Color = Color::srgb(0.88, 0.97, 1.0);
/// Active waveform button background inside the compact LFO shape strip.
const LFO_SHAPE_ACTIVE_BG: Color = Color::srgb(0.20, 0.44, 0.74);

const LFO_SHAPE_SPECS: [(u8, crate::ui::widgets::svg_icons::SvgIconKind); 5] = [
    (0, crate::ui::widgets::svg_icons::SvgIconKind::WaveSine),
    (1, crate::ui::widgets::svg_icons::SvgIconKind::WaveTriangle),
    (2, crate::ui::widgets::svg_icons::SvgIconKind::WaveSquare),
    (3, crate::ui::widgets::svg_icons::SvgIconKind::WaveSaw),
    (4, crate::ui::widgets::svg_icons::SvgIconKind::WaveNoise),
];

/// Compact 1-tap LFO waveform selector button (`0=Sine, 1=Tri, 2=Sqr, 3=Saw, 4=Rand`).
#[derive(Component, Debug, Clone, Copy)]
pub struct LfoShapeQuickButton {
    pub shape_index: u8,
}

/// Bipolar fill bar (`0..128`, even indices) between `50%` center and the live LFO sample.
#[derive(Component, Debug, Clone, Copy)]
pub struct LfoScopeFillBar {
    pub index: usize,
}

/// Live instantaneous modulation dot pinned to the right edge of the LFO scope.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct LfoLiveHeadDot;

/// The `LFO` module provides cyclic modulation signals.
#[derive(Debug, Default)]
pub struct LfoModule;

const ICON_SVG_PATH: &str =
    "M2.5 12 C5.5 5 9 5 11.5 12 C14 19 17.5 19 20.5 12 M18.5 9.5 L21 12 L18.5 14.5";

impl TonaRackModule for LfoModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "LFO"
    }

    fn category(&self) -> &'static str {
        "Modulation"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(LfoState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<LfoState>(self.name(), raw_json)
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(LfoNode::default())
    }

    #[cfg(feature = "std")]
    fn setup_node_entity(&self, commands: &mut Commands, node_entity: Entity) {
        prepare_visualization_node(commands, node_entity, LfoNode::new, LFO_RING_BUFFER_SIZE);
        commands.entity(node_entity).insert(LfoScope::default());
    }

    #[cfg(not(feature = "std"))]
    fn setup_node_entity(&self, _: &mut Commands, _: Entity) {}

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );

        let col_step_pct = FULL_PERCENT / (LFO_SCOPE_POINT_COUNT as f32);
        let col_width_pct = col_step_pct + LFO_SCOPE_COL_OVERLAP_PCT;

        commands.entity(parent).with_children(|container| {
            // Compact 1-tap vector SVG waveform selector strip (Sine / Tri / Sqr / Saw / Noise)
            container
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(3.0),
                        margin: UiRect::top(Val::Px(4.0)),
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                ))
                .with_children(|strip| {
                    for (idx, icon_kind) in LFO_SHAPE_SPECS {
                        let is_default = idx == 0;
                        strip
                            .spawn((
                                vut::Button,
                                Node {
                                    width: Val::Px(22.0),
                                    height: Val::Px(18.0),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border: UiRect::all(Val::Px(1.0)),
                                    border_radius: BorderRadius::all(Val::Px(3.5)),
                                    ..default()
                                },
                                BackgroundColor(if is_default {
                                    LFO_SHAPE_ACTIVE_BG
                                } else {
                                    crate::ui::theme::Theme::CHASSIS_KEYCAP
                                }),
                                BorderColor::from(crate::ui::theme::Theme::CHASSIS_BORDER),
                                LfoShapeQuickButton { shape_index: idx },
                                vut::Interaction::None,
                                bevy::ui::FocusPolicy::Block,
                                Transform::default(),
                                GlobalTransform::default(),
                            ))
                            .with_children(|btn| {
                                let fg = if is_default {
                                    Color::WHITE
                                } else {
                                    crate::ui::theme::Theme::INK_PRIMARY
                                };
                                let ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
                                    btn, icon_kind, 11.5, fg,
                                );
                                if is_default {
                                    btn.commands()
                                        .entity(ent)
                                        .insert(crate::ui::theme::FixedThemeSurface);
                                }
                            });
                    }
                });

            container
                .spawn((
                    Node {
                        width: Val::Percent(FULL_PERCENT),
                        min_width: Val::Px(LFO_SCOPE_MIN_WIDTH_PX),
                        height: Val::Px(LFO_SCOPE_HEIGHT_PX),
                        min_height: Val::Px(LFO_SCOPE_HEIGHT_PX),
                        margin: UiRect {
                            top: Val::Px(LFO_SCOPE_MARGIN_TOP_PX),
                            bottom: Val::Px(LFO_SCOPE_MARGIN_BOTTOM_PX),
                            ..default()
                        },
                        padding: UiRect::all(Val::Px(LFO_SCOPE_PADDING_PX)),
                        border: UiRect::all(Val::Px(LFO_SCOPE_BORDER_PX)),
                        border_radius: BorderRadius::all(Val::Px(LFO_SCOPE_RADIUS_PX)),
                        overflow: Overflow::clip(),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BackgroundColor(LFO_SCOPE_BG),
                    BorderColor::from(crate::ui::theme::Theme::OLED_BORDER),
                    crate::ui::theme::FixedThemeSurface,
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                ))
                .with_children(|scope_root| {
                    // Subtle 0V bipolar center axis line
                    scope_root.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Percent(SCOPE_CENTER_PCT),
                            width: Val::Percent(FULL_PERCENT),
                            height: Val::Px(1.0),
                            ..default()
                        },
                        BackgroundColor(LFO_ZERO_AXIS_COLOR),
                        crate::ui::theme::FixedThemeSurface,
                        Pickable::IGNORE,
                        Transform::default(),
                        GlobalTransform::default(),
                        Visibility::default(),
                    ));

                    // Bipolar translucent phosphor fill bars (every 2nd column = 64 smooth bars)
                    let fill_step_pct = FULL_PERCENT / 64.0;
                    for fi in 0..64 {
                        let col_idx = fi * 2;
                        let init_pct = sample_to_scope_pct(
                            (std::f32::consts::TAU * (col_idx as f32 / 127.0) * 1.25).sin(),
                        );
                        let low = init_pct.min(SCOPE_CENTER_PCT);
                        let h = (init_pct - SCOPE_CENTER_PCT).abs().max(1.0);
                        scope_root.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Percent((fi as f32) * fill_step_pct),
                                bottom: Val::Percent(low),
                                width: Val::Percent(fill_step_pct + 0.2),
                                height: Val::Percent(h),
                                ..default()
                            },
                            BackgroundColor(LFO_SCOPE_FILL_COLOR),
                            crate::ui::theme::FixedThemeSurface,
                            LfoScopeFillBar { index: col_idx },
                            Pickable::IGNORE,
                            Transform::default(),
                            GlobalTransform::default(),
                            Visibility::default(),
                        ));
                    }

                    // Crisp continuous trace segments (seeded with analytical wave before audio arrives)
                    for i in 0..LFO_SCOPE_POINT_COUNT {
                        let init_curr = sample_to_scope_pct(
                            (std::f32::consts::TAU * (i as f32 / 127.0) * 1.25).sin(),
                        );
                        let init_prev = if i > 0 {
                            sample_to_scope_pct(
                                (std::f32::consts::TAU * ((i - 1) as f32 / 127.0) * 1.25).sin(),
                            )
                        } else {
                            init_curr
                        };
                        let (b0, h0) = compute_lfo_stroke(init_prev, init_curr);
                        scope_root.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Percent((i as f32) * col_step_pct),
                                bottom: Val::Percent(b0),
                                width: Val::Percent(col_width_pct),
                                height: Val::Percent(h0),
                                border_radius: BorderRadius::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(LFO_SCOPE_TRACE_COLOR),
                            crate::ui::theme::FixedThemeSurface,
                            LfoScopePoint { index: i },
                            Pickable::IGNORE,
                            Transform::default(),
                            GlobalTransform::default(),
                            Visibility::default(),
                        ));
                    }

                    // Glowing live output modulation puck on the right edge
                    scope_root.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            right: Val::Px(2.0),
                            bottom: Val::Percent(SCOPE_CENTER_PCT),
                            width: Val::Px(5.5),
                            height: Val::Px(5.5),
                            margin: UiRect::bottom(Val::Px(-2.75)),
                            border_radius: BorderRadius::all(Val::Percent(50.0)),
                            ..default()
                        },
                        BackgroundColor(LFO_LIVE_DOT_COLOR),
                        crate::ui::theme::FixedThemeSurface,
                        LfoLiveHeadDot,
                        Pickable::IGNORE,
                        Transform::default(),
                        GlobalTransform::default(),
                        Visibility::default(),
                    ));
                });
        });
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(LfoNode::NODE_DOC, self.name())
    }
}

/// Plugin to handle LFO visualization.
#[derive(Debug)]
pub struct LfoPlugin;

impl Plugin for LfoPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "std")]
        {
            app.add_systems(Update, (handle_lfo_shape_quick_buttons, lfo_scope_system));
            app.add_systems(
                PostUpdate,
                (prepare_lfos, ApplyDeferred)
                    .chain()
                    .before(crate::audio::backend::sync_audio_graph),
            );
        }
        #[cfg(not(feature = "std"))]
        app.add_systems(Update, (handle_lfo_shape_quick_buttons, lfo_scope_system));
    }
}

/// Rolling modulation sample buffer for an LFO node.
#[derive(Component, Default, Debug)]
pub struct LfoScope {
    /// Rolling `48_000`-sample modulation waveform buffer.
    pub buffer: Vec<f32>,
}

/// Marker for a single column in the LFO oscilloscope UI.
#[derive(Component, Debug)]
pub struct LfoScopePoint {
    /// Zero-based column index (`0..128`).
    pub index: usize,
}

/// Per-entity ring cursor and cached UI point handles for [`lfo_scope_system`].
#[derive(Debug, Default)]
pub struct LfoScopeRuntime {
    write_cursor: usize,
    slow_write_cursor: usize,
    decimate_counter: usize,
    ring_active: bool,
    slow_seeded: bool,
    bypassed_flatline_drawn: bool,
    rendered_once: bool,
    last_ui_commit_time: f64,
    slow_buffer: Vec<f32>,
    incoming_scratch: Vec<f32>,
    cached_points: Vec<(usize, Entity)>,
    cached_fills: Vec<(usize, Entity)>,
    cached_head_dot: Option<Entity>,
}

/// Computes normalized live signal activity (`0.0..=1.0`) from an [`LfoScope`] buffer.
#[must_use]
pub(crate) fn lfo_scope_live_level(scope: &LfoScope) -> f32 {
    if scope.buffer.is_empty() {
        return 0.0;
    }
    let step = (scope.buffer.len() / LFO_LIVE_RMS_TAIL_SAMPLES).max(1);
    let mut sum_sq = 0.0f32;
    let mut count = 0usize;
    for &s in scope.buffer.iter().step_by(step) {
        let clean = sanitize_sample(s);
        sum_sq += clean * clean;
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        (sum_sq / (count as f32)).sqrt().clamp(0.0, 1.0)
    }
}

/// Wrapper map storing per-entity [`LfoScopeRuntime`] state without exposing an implicit hasher.
#[derive(Debug, Default)]
pub struct LfoScopeRuntimeMap(HashMap<Entity, LfoScopeRuntime>);

#[cfg(feature = "std")]
type UnpreparedLfoQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static crate::core::module::ModuleTypeComponent),
    (
        Added<crate::core::module::ModuleTypeComponent>,
        Without<crate::modules::visualizer::visualization::AudioVisualizationStream>,
    ),
>;

/// Injects visualization ring buffers onto newly spawned `LFO` entities.
#[cfg(feature = "std")]
pub fn prepare_lfos(mut commands: Commands, query: UnpreparedLfoQuery) {
    for (entity, module_type) in &query {
        if module_type.0 == "LFO" {
            prepare_visualization_node(&mut commands, entity, LfoNode::new, LFO_RING_BUFFER_SIZE);
            commands.entity(entity).insert(LfoScope::default());
        }
    }
}

type LfoRootQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static crate::audio::graph::NodeId>,
        &'static crate::modules::visualizer::visualization::AudioVisualizationStream,
        &'static mut LfoScope,
        &'static Children,
        Has<crate::ui::widgets::blocks_lens::NodeBypassed>,
        Has<crate::ui::widgets::node::NodeCollapsed>,
    ),
>;

#[inline]
fn eval_analytical_lfo_wave(shape: u8, phase: f32) -> f32 {
    let p = phase.rem_euclid(1.0);
    match shape {
        1 => 1.0 - 4.0 * (p - 0.5).abs(),
        2 => {
            if p < 0.5 {
                0.85
            } else {
                -0.85
            }
        }
        3 => 2.0 * p - 1.0,
        4 => ((p * 8.0).floor() * 1.618).sin() * 0.85,
        _ => (std::f32::consts::TAU * p).sin(),
    }
}

type LfoShapeChangedQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static vut::Interaction,
        &'static LfoShapeQuickButton,
    ),
    Changed<vut::Interaction>,
>;

type LfoShapeAllBtnsQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static LfoShapeQuickButton,
        &'static mut BackgroundColor,
        &'static Children,
    ),
>;

type LfoShapeRes<'w> = (
    Option<Res<'w, crate::core::state::TonaRackState>>,
    Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
);

/// Handles 1-tap vector waveform button presses on LFO cards and syncs active shape styling.
pub fn handle_lfo_shape_quick_buttons(
    changed_q: LfoShapeChangedQuery,
    mut all_btns: LfoShapeAllBtnsQuery,
    mut icon_q: Query<&mut crate::ui::widgets::svg_icons::SvgIcon>,
    mut radios_q: Query<(Entity, &mut crate::ui::widgets::radio_group::RadioGroup)>,
    (node_id_q, parent_q): (Query<&crate::audio::graph::NodeId>, Query<&ChildOf>),
    (tonarack_state, theme_mode): LfoShapeRes,
    mut app_events: MessageWriter<crate::core::events::AppEvent>,
) {
    let mut pressed: Vec<(crate::audio::graph::NodeId, u8)> = Vec::new();
    for (ent, inter, btn) in &changed_q {
        if *inter == vut::Interaction::Pressed
            && let Some(nid) = crate::ui::widgets::find_node_id(ent, &node_id_q, &parent_q)
        {
            pressed.push((nid, btn.shape_index));
        }
    }

    for (nid, shape_idx) in &pressed {
        app_events.write(crate::core::events::AppEvent::ParameterChange {
            node_id: nid.0,
            param_name: "shape".to_string(),
            value: f32::from(*shape_idx),
        });
        for (r_ent, mut radio) in &mut radios_q {
            if radio.param_name == "shape"
                && crate::ui::widgets::find_node_id(r_ent, &node_id_q, &parent_q) == Some(*nid)
            {
                radio.selected_index =
                    usize::from(*shape_idx).min(radio.options.len().saturating_sub(1));
            }
        }
    }

    let state_changed = tonarack_state
        .as_ref()
        .is_some_and(DetectChanges::is_changed)
        || theme_mode.as_ref().is_some_and(DetectChanges::is_changed);
    if pressed.is_empty() && !state_changed {
        return;
    }

    let palette = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();
    for (btn_ent, btn, mut bg, children) in &mut all_btns {
        let Some(nid) = crate::ui::widgets::find_node_id(btn_ent, &node_id_q, &parent_q) else {
            continue;
        };
        let active_shape = pressed
            .iter()
            .find_map(|&(p_nid, s)| (p_nid == nid).then_some(s))
            .or_else(|| {
                tonarack_state
                    .as_deref()
                    .and_then(|st| st.nodes.get(&nid.0))
                    .and_then(|nd| nd.state.as_any().downcast_ref::<LfoState>())
                    .map(|ls| ls.shape.round().clamp(0.0, 6.0) as u8)
            })
            .unwrap_or(LFO_DEFAULT_SHAPE_INDEX);
        let is_sel = btn.shape_index == active_shape;
        let want_bg = if is_sel {
            LFO_SHAPE_ACTIVE_BG
        } else {
            palette.chassis_keycap
        };
        if bg.0 != want_bg {
            bg.0 = want_bg;
        }
        let want_fg = if is_sel {
            Color::WHITE
        } else {
            palette.ink_primary
        };
        for &ch in children {
            if let Ok(mut svg) = icon_q.get_mut(ch)
                && svg.color != want_fg
            {
                svg.color = want_fg;
            }
        }
    }
}

#[inline]
const fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

#[inline]
const fn sample_to_scope_pct(sample: f32) -> f32 {
    (SCOPE_CENTER_PCT + sanitize_sample(sample) * SCOPE_AMP_SCALE_PCT)
        .clamp(SCOPE_MIN_PCT, SCOPE_MAX_PCT)
}

#[inline]
const fn compute_lfo_stroke(pct_prev: f32, pct_curr: f32) -> (f32, f32) {
    let low = pct_prev.min(pct_curr);
    let span = (pct_curr - pct_prev).abs();
    let height = span.max(MIN_LFO_SCOPE_STROKE_PCT);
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

type LfoScopeChildNodesQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        Option<&'static LfoScopePoint>,
        Option<&'static LfoScopeFillBar>,
        Has<LfoLiveHeadDot>,
    ),
>;

fn apply_lfo_scope_columns(
    rt: &LfoScopeRuntime,
    col_pcts: &[f32; LFO_SCOPE_POINT_COUNT],
    child_nodes: &mut LfoScopeChildNodesQuery,
) {
    for &(idx, entity) in &rt.cached_points {
        if idx >= LFO_SCOPE_POINT_COUNT {
            continue;
        }
        if let Ok((mut node, _, _, _)) = child_nodes.get_mut(entity) {
            let pct_curr = col_pcts[idx];
            let pct_prev = if idx > 0 { col_pcts[idx - 1] } else { pct_curr };
            let (bottom_pct, height_pct) = compute_lfo_stroke(pct_prev, pct_curr);
            if val_pct_diff_exceeds(node.bottom, bottom_pct, SCOPE_LAYOUT_EPS_PCT) {
                node.bottom = Val::Percent(bottom_pct);
            }
            if val_pct_diff_exceeds(node.height, height_pct, SCOPE_LAYOUT_EPS_PCT) {
                node.height = Val::Percent(height_pct);
            }
        }
    }

    for &(idx, entity) in &rt.cached_fills {
        if idx >= LFO_SCOPE_POINT_COUNT {
            continue;
        }
        if let Ok((mut node, _, _, _)) = child_nodes.get_mut(entity) {
            let pct = col_pcts[idx];
            let low = pct.min(SCOPE_CENTER_PCT);
            let h = (pct - SCOPE_CENTER_PCT).abs().max(0.8);
            if val_pct_diff_exceeds(node.bottom, low, SCOPE_LAYOUT_EPS_PCT) {
                node.bottom = Val::Percent(low);
            }
            if val_pct_diff_exceeds(node.height, h, SCOPE_LAYOUT_EPS_PCT) {
                node.height = Val::Percent(h);
            }
        }
    }

    if let Some(dot_ent) = rt.cached_head_dot
        && let Ok((mut node, _, _, _)) = child_nodes.get_mut(dot_ent)
    {
        let head_pct = col_pcts[LFO_SCOPE_POINT_COUNT - 1];
        if val_pct_diff_exceeds(node.bottom, head_pct, SCOPE_LAYOUT_EPS_PCT) {
            node.bottom = Val::Percent(head_pct);
        }
    }
}

fn ingest_lfo_samples(
    stream: &crate::modules::visualizer::visualization::AudioVisualizationStream,
    scope: &mut LfoScope,
    rt: &mut LfoScopeRuntime,
) -> bool {
    if rt.incoming_scratch.capacity() < LFO_SCRATCH_CAPACITY {
        rt.incoming_scratch.reserve(LFO_SCRATCH_CAPACITY);
    }
    rt.incoming_scratch.clear();
    crate::modules::visualizer::visualization::read_stream_to_buffer(
        stream,
        &mut rt.incoming_scratch,
    );
    if rt.incoming_scratch.is_empty() {
        return false;
    }

    if !rt.ring_active || scope.buffer.len() != LFO_SCOPE_WINDOW_SAMPLES {
        let seed_len = scope.buffer.len().min(LFO_SCOPE_WINDOW_SAMPLES);
        let seed_start = scope.buffer.len().saturating_sub(seed_len);
        let mut ring = vec![0.0f32; LFO_SCOPE_WINDOW_SAMPLES];
        for (dst, &src) in ring.iter_mut().zip(&scope.buffer[seed_start..]) {
            *dst = sanitize_sample(src);
        }
        scope.buffer = ring;
        rt.write_cursor = seed_len % LFO_SCOPE_WINDOW_SAMPLES;
        rt.ring_active = true;
    }
    if rt.slow_buffer.len() != LFO_SCOPE_WINDOW_SAMPLES {
        rt.slow_buffer = vec![0.0f32; LFO_SCOPE_WINDOW_SAMPLES];
        rt.slow_write_cursor = 0;
        rt.decimate_counter = 0;
    }

    let skip = rt
        .incoming_scratch
        .len()
        .saturating_sub(LFO_SCOPE_WINDOW_SAMPLES);
    for &raw in &rt.incoming_scratch[skip..] {
        let clean = sanitize_sample(raw);
        scope.buffer[rt.write_cursor] = clean;
        rt.write_cursor = (rt.write_cursor + 1) % LFO_SCOPE_WINDOW_SAMPLES;
        if rt.decimate_counter == 0 {
            rt.slow_buffer[rt.slow_write_cursor] = clean;
            rt.slow_write_cursor = (rt.slow_write_cursor + 1) % LFO_SCOPE_WINDOW_SAMPLES;
        }
        rt.decimate_counter = (rt.decimate_counter + 1) % LFO_SLOW_DECIMATE_STRIDE;
    }
    rt.incoming_scratch.clear();
    true
}

fn seed_slow_buffer_analytically(rt: &mut LfoScopeRuntime, rate_hz: f32, depth: f32, shape: u8) {
    if rt.slow_seeded {
        return;
    }
    if rt.slow_buffer.len() != LFO_SCOPE_WINDOW_SAMPLES {
        rt.slow_buffer = vec![0.0f32; LFO_SCOPE_WINDOW_SAMPLES];
    }
    let window_secs = LFO_SLOW_DECIMATE_STRIDE as f32;
    let cycles = (rate_hz.max(0.15) * window_secs).max(1.1);
    let amp = depth.clamp(0.0, 1.0);
    for (i, slot) in rt.slow_buffer.iter_mut().enumerate() {
        let t = i as f32 / (LFO_SCOPE_WINDOW_SAMPLES as f32);
        *slot = eval_analytical_lfo_wave(shape, t * cycles - cycles) * amp;
    }
    rt.slow_write_cursor = 0;
    rt.slow_seeded = true;
}

fn sample_lfo_column(scope: &LfoScope, rt: &LfoScopeRuntime, col_idx: usize) -> f32 {
    let buf_len = scope.buffer.len();
    if buf_len == 0 {
        return 0.0;
    }
    let last_col = LFO_SCOPE_POINT_COUNT.saturating_sub(1).max(1);
    if rt.ring_active && buf_len == LFO_SCOPE_WINDOW_SAMPLES {
        let rel = (col_idx * (LFO_SCOPE_WINDOW_SAMPLES - 1)) / last_col;
        let idx = (rt.write_cursor + rel) % LFO_SCOPE_WINDOW_SAMPLES;
        sanitize_sample(scope.buffer[idx])
    } else if buf_len >= LFO_SCOPE_POINT_COUNT {
        let idx = (col_idx * (buf_len - 1)) / last_col;
        sanitize_sample(scope.buffer[idx])
    } else if col_idx < buf_len {
        sanitize_sample(scope.buffer[col_idx])
    } else {
        0.0
    }
}

fn sample_slow_lfo_column(rt: &LfoScopeRuntime, col_idx: usize) -> f32 {
    if rt.slow_buffer.len() != LFO_SCOPE_WINDOW_SAMPLES {
        return 0.0;
    }
    let last_col = LFO_SCOPE_POINT_COUNT.saturating_sub(1).max(1);
    let rel = (col_idx * (LFO_SCOPE_WINDOW_SAMPLES - 1)) / last_col;
    let idx = (rt.slow_write_cursor + rel) % LFO_SCOPE_WINDOW_SAMPLES;
    sanitize_sample(rt.slow_buffer[idx])
}

fn populate_lfo_point_cache(
    children: &Children,
    children_query: &Query<&Children>,
    child_nodes: &LfoScopeChildNodesQuery,
    stack: &mut Vec<Entity>,
    rt: &mut LfoScopeRuntime,
) {
    rt.cached_points.clear();
    rt.cached_fills.clear();
    rt.cached_head_dot = None;
    stack.clear();
    stack.extend_from_slice(children);
    while let Some(entity) = stack.pop() {
        if let Ok((_, pt_opt, fill_opt, is_dot)) = child_nodes.get(entity) {
            if let Some(point) = pt_opt {
                rt.cached_points.push((point.index, entity));
            }
            if let Some(fill) = fill_opt {
                rt.cached_fills.push((fill.index, entity));
            }
            if is_dot {
                rt.cached_head_dot = Some(entity);
            }
        }
        if let Ok(grand_children) = children_query.get(entity) {
            stack.extend_from_slice(grand_children);
        }
    }
    rt.cached_points.sort_unstable_by_key(|&(idx, _)| idx);
    rt.cached_fills.sort_unstable_by_key(|&(idx, _)| idx);
}

/// Updates the rolling LFO oscilloscope display (adaptive `4.0 s` window for sub-1 Hz LFOs, `1.0 s`
/// for faster rates) with bipolar phosphor fill, continuous trace, and live output puck.
pub fn lfo_scope_system(
    mut roots: LfoRootQuery,
    mut child_nodes: LfoScopeChildNodesQuery,
    children_query: Query<&Children>,
    tonarack_state: Option<Res<crate::core::state::TonaRackState>>,
    time: Option<Res<Time>>,
    mut stack: Local<Vec<Entity>>,
    mut runtimes: Local<LfoScopeRuntimeMap>,
) {
    let now_secs = time.as_deref().map_or(0.0, Time::elapsed_secs_f64).max(0.0);
    runtimes.0.retain(|&entity, _| roots.contains(entity));

    for (root_entity, nid_opt, stream, mut scope, children, is_bypassed, is_collapsed) in &mut roots
    {
        let rt = runtimes.0.entry(root_entity).or_default();
        let (rate_hz, depth, shape) = nid_opt
            .and_then(|nid| tonarack_state.as_deref()?.nodes.get(&nid.0))
            .and_then(|nd| nd.state.as_any().downcast_ref::<LfoState>())
            .map_or((1.0, 1.0, 0), |ls| {
                (ls.rate, ls.depth, ls.shape.round().clamp(0.0, 6.0) as u8)
            });
        if rate_hz < LFO_SLOW_RATE_THRESHOLD_HZ && !rt.slow_seeded {
            seed_slow_buffer_analytically(rt, rate_hz, depth, shape);
        }

        let read_any = ingest_lfo_samples(stream, &mut scope, rt);

        if is_collapsed {
            continue;
        }
        if is_bypassed && rt.bypassed_flatline_drawn && !rt.cached_points.is_empty() {
            continue;
        }
        let needs_initial_seed_draw =
            !rt.rendered_once && (!scope.buffer.is_empty() || rt.slow_seeded);
        if !read_any && !is_bypassed && !rt.bypassed_flatline_drawn && !needs_initial_seed_draw {
            continue;
        }
        let bypass_transition = is_bypassed != rt.bypassed_flatline_drawn;
        let ui_due = !rt.rendered_once
            || bypass_transition
            || now_secs <= 0.0
            || (now_secs - rt.last_ui_commit_time) >= MIN_LFO_UI_COMMIT_INTERVAL_SECS;
        if !ui_due {
            continue;
        }
        rt.last_ui_commit_time = now_secs;

        let cache_invalid = rt.cached_points.is_empty()
            || rt
                .cached_points
                .iter()
                .any(|&(_, e)| !child_nodes.contains(e));
        if cache_invalid {
            populate_lfo_point_cache(children, &children_query, &child_nodes, &mut stack, rt);
        }

        let use_slow = rate_hz < LFO_SLOW_RATE_THRESHOLD_HZ
            && rt.slow_buffer.len() == LFO_SCOPE_WINDOW_SAMPLES;
        let mut col_pcts = [SCOPE_CENTER_PCT; LFO_SCOPE_POINT_COUNT];
        if !is_bypassed && (!scope.buffer.is_empty() || use_slow) {
            for (i, slot) in col_pcts.iter_mut().enumerate() {
                let raw = if use_slow {
                    sample_slow_lfo_column(rt, i)
                } else {
                    sample_lfo_column(&scope, rt, i)
                };
                *slot = sample_to_scope_pct(raw);
            }
        }

        apply_lfo_scope_columns(rt, &col_pcts, &mut child_nodes);

        rt.bypassed_flatline_drawn = is_bypassed;
        rt.rendered_once = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lfo_ring_window_keeps_fixed_1s_timebase_and_sanitizes_nan() {
        let (producer, cons) = rtrb::RingBuffer::new(16);
        let stream = crate::modules::visualizer::visualization::AudioVisualizationStream {
            consumer: std::sync::Mutex::new(cons),
        };
        assert!(!producer.is_abandoned());
        let mut scope = LfoScope::default();
        let mut rt = LfoScopeRuntime::default();

        // Simulate ring ingestion of 256 samples (sub-second chunk must not fill all 128 cols).
        scope.buffer = vec![0.0; LFO_SCOPE_WINDOW_SAMPLES];
        rt.ring_active = true;
        for (i, slot) in scope.buffer.iter_mut().enumerate().take(256) {
            *slot = if i == 10 { f32::NAN } else { 0.8 };
        }
        rt.write_cursor = 256;

        // Oldest columns (still zero-initialized ahead of cursor) stay at center 0.0,
        // newest column (127 -> write_cursor + 47_999 == 255) shows the live 0.8 sample.
        assert_eq!(sample_lfo_column(&scope, &rt, 0), 0.0);
        assert!((sample_lfo_column(&scope, &rt, LFO_SCOPE_POINT_COUNT - 1) - 0.8).abs() < 1e-5);
        assert!(!ingest_lfo_samples(&stream, &mut scope, &mut rt));
        assert!(!producer.is_abandoned());
    }
}
