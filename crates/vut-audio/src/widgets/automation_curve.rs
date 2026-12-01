use bevy::prelude::*;
use vut::{
    Interaction,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// Control parameters for 4-parameter cubic Bezier interpolation (`control_x1, control_y1, control_x2, control_y2`)
/// matching `audio_engine`'s `CurveType::Bezier`.
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(Default)]
pub struct BezierControlPoints {
    pub control_x1: f32,
    pub control_y1: f32,
    pub control_x2: f32,
    pub control_y2: f32,
}

impl Default for BezierControlPoints {
    fn default() -> Self {
        Self {
            control_x1: 0.25,
            control_y1: 0.25,
            control_x2: 0.75,
            control_y2: 0.75,
        }
    }
}

/// State for the automation curve editor, containing points, tensions, and cubic Bezier control parameters.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct AutomationCurveState {
    pub points: Vec<Vec2>,
    pub tensions: Vec<f32>,
    pub beziers: Vec<BezierControlPoints>,
    pub open_popover: Option<usize>,
}

impl Default for AutomationCurveState {
    fn default() -> Self {
        Self {
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(0.5, 0.5),
                Vec2::new(1.0, 1.0),
            ],
            tensions: vec![0.0, 0.0],
            beziers: vec![
                BezierControlPoints::default(),
                BezierControlPoints::default(),
            ],
            open_popover: None,
        }
    }
}

/// Component marking a visual representation of a curve point.
#[derive(Component, Debug)]
pub struct CurvePointView {
    pub index: usize,
}

/// Component marking a visual representation of a tension handle.
#[derive(Component, Debug)]
pub struct TensionHandleView {
    pub index: usize,
}

/// Component marking a visual representation of a cubic Bezier control handle.
#[derive(Component, Debug)]
pub struct BezierHandleView {
    pub segment_index: usize,
    pub handle_index: usize,
}

/// Evaluates a 2D cubic Bezier curve point B(t) given endpoints P0, P3 and control points P1, P2.
#[must_use]
pub fn evaluate_cubic_bezier_2d(p0: Vec2, p1: Vec2, p2: Vec2, p3: Vec2, t: f32) -> Vec2 {
    let t_inv = 1.0 - t;
    let t_inv2 = t_inv * t_inv;
    let t_inv3 = t_inv2 * t_inv;
    let t2 = t * t;
    let t3 = t2 * t;
    t_inv3 * p0 + 3.0 * t_inv2 * t * p1 + 3.0 * t_inv * t2 * p2 + t3 * p3
}

/// The Automation Curve widget.
#[derive(Debug)]
pub struct AutomationCurve {
    pub modifier: Modifier,
}

impl AutomationCurve {
    /// Creates a new Automation Curve widget.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl Default for AutomationCurve {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for AutomationCurve {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for AutomationCurve {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let default_state = AutomationCurveState::default();

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
            default_state,
            Interaction::default(),
        ));

        let container_id = cmd.id();

        cmd.observe(
            move |trigger: On<PointerClick>,
                  q_window: Query<&Window>,
                  q_node: Query<(&GlobalTransform, &ComputedNode)>,
                  mut q_state: Query<&mut AutomationCurveState>| {
                // Only add point on left click on the background
                if trigger.button != PointerButton::Primary {
                    return;
                }

                let Some(window) = q_window.iter().next() else {
                    return;
                };
                let Some(cursor_pos) = window.cursor_position() else {
                    return;
                };

                let Ok((transform, node)) = q_node.get(trigger.entity) else {
                    return;
                };
                let size = node.size();
                let center = transform.translation().truncate();
                let top_left = center - size / 2.0;

                let rel_pos = (cursor_pos - top_left) / size;
                let rel_pos = rel_pos.clamp(Vec2::ZERO, Vec2::ONE);

                let val_x = rel_pos.x;
                let val_y = 1.0 - rel_pos.y;

                if let Ok(mut state) = q_state.get_mut(container_id) {
                    if state.open_popover.is_some() {
                        state.open_popover = None;
                        return;
                    }
                    let insert_idx = state
                        .points
                        .iter()
                        .position(|p| p.x > val_x)
                        .unwrap_or(state.points.len());
                    state.points.insert(insert_idx, Vec2::new(val_x, val_y));
                    let tension_idx = insert_idx.min(state.tensions.len());
                    state.tensions.insert(tension_idx, 0.0);
                    let bez_idx = insert_idx.min(state.beziers.len());
                    state
                        .beziers
                        .insert(bez_idx, BezierControlPoints::default());
                }
            },
        );

        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// Component marking the popover for precise editing.
#[derive(Component, Debug)]
pub struct AutomationCurvePopoverMarker {
    pub index: usize,
}

/// System to render the automation curve based on its state, updating nodes in-place to prevent DOM churn.
pub fn render_automation_curve(
    mut commands: Commands,
    curve_q: Query<(Entity, &AutomationCurveState), Changed<AutomationCurveState>>,
    children_q: Query<&Children>,
    popover_q: Query<&AutomationCurvePopoverMarker>,
    _point_views_q: Query<&CurvePointView>,
) {
    for (container_id, state) in &curve_q {
        // Find existing popover if any
        let mut existing_popover: Option<(Entity, usize)> = None;
        if let Ok(children) = children_q.get(container_id) {
            for child in children.iter() {
                if let Ok(marker) = popover_q.get(child) {
                    existing_popover = Some((child, marker.index));
                }
            }
        }

        // Despawn popover if it shouldn't be open
        if state.open_popover.is_none()
            && let Some((pop_entity, _)) = existing_popover
        {
            despawn_recursive(pop_entity, &mut commands, &children_q);
        }

        // Spawn popover entity if requested in state.open_popover
        if let Some(open_idx) = state.open_popover
            && existing_popover.map(|(_, idx)| idx) != Some(open_idx)
        {
            if let Some((pop_entity, _)) = existing_popover {
                despawn_recursive(pop_entity, &mut commands, &children_q);
            }
            let point = state.points.get(open_idx).copied().unwrap_or(Vec2::ZERO);
            commands.entity(container_id).with_children(|builder| {
                builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(point.x * 100.0),
                        bottom: Val::Percent(point.y * 100.0),
                        width: Val::Px(120.0),
                        height: Val::Px(60.0),
                        ..default()
                    },
                    AutomationCurvePopoverMarker { index: open_idx },
                ));
            });
        }

        let structural_change = true; // Always re-render curve dots & handles when state changes
        if structural_change {
            // Despawn old children, except popover if matching
            if let Ok(children) = children_q.get(container_id) {
                for child in children.iter() {
                    if let Some((pop_entity, _)) = existing_popover
                        && child == pop_entity
                        && let Some(open_idx) = state.open_popover
                        && let Ok(marker) = popover_q.get(child)
                        && marker.index == open_idx
                    {
                        continue;
                    }
                    despawn_recursive(child, &mut commands, &children_q);
                }
            }

            // Spawn new points, bezier handles, and curve dots
            commands.entity(container_id).with_children(|builder| {
                let num_segments = state.points.len().saturating_sub(1);

                // Draw curves between points using 4-parameter cubic Bezier
                for i in 0..num_segments {
                    let p0 = state.points[i];
                    let p3 = state.points[i + 1];
                    let bez = state.beziers.get(i).copied().unwrap_or_else(BezierControlPoints::default);

                    let p1 = p0 + Vec2::new((p3.x - p0.x) * bez.control_x1, (p3.y - p0.y) * bez.control_y1);
                    let p2 = p0 + Vec2::new((p3.x - p0.x) * bez.control_x2, (p3.y - p0.y) * bez.control_y2);

                    let num_dots = 20;
                    for step in 0..=num_dots {
                        let t = step as f32 / num_dots as f32;
                        let pos = evaluate_cubic_bezier_2d(p0, p1, p2, p3, t);

                        builder.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Percent(pos.x * 100.0),
                                bottom: Val::Percent(pos.y * 100.0),
                                width: Val::Px(2.0),
                                height: Val::Px(2.0),
                                margin: UiRect {
                                    left: Val::Px(-1.0),
                                    bottom: Val::Px(-1.0),
                                    ..default()
                                },
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.7, 0.7, 0.7, 1.0)),
                        ));
                    }
                }

                // Draw curve points
                for (i, point) in state.points.iter().enumerate() {
                    builder.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(point.x * 100.0),
                            bottom: Val::Percent(point.y * 100.0),
                            width: Val::Px(10.0),
                            height: Val::Px(10.0),
                            margin: UiRect {
                                left: Val::Px(-5.0),
                                bottom: Val::Px(-5.0),
                                ..default()
                            },
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.9, 0.9, 0.9, 1.0)),
                        Interaction::default(),
                        CurvePointView { index: i },
                    ))
                    .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut AutomationCurveState>| {
                        if let Ok(mut state) = q_state.get_mut(container_id) {
                            let min_x = if i > 0 { state.points[i - 1].x } else { 0.0 };
                            let max_x = if i < state.points.len() - 1 { state.points[i + 1].x } else { 1.0 };

                            if let Some(p) = state.points.get_mut(i) {
                                p.x += trigger.delta.x * 0.001;
                                p.y -= trigger.delta.y * 0.001;
                                p.x = p.x.clamp(0.0, 1.0);
                                p.y = p.y.clamp(0.0, 1.0);
                                p.x = p.x.clamp(min_x, max_x);
                            }
                        }
                    })
                    .observe(move |trigger: On<PointerClick>, mut q_state: Query<&mut AutomationCurveState>| {
                        if trigger.button == PointerButton::Secondary
                            && let Ok(mut state) = q_state.get_mut(container_id)
                        {
                            state.open_popover = Some(i);
                        }
                    });
                }

                // Draw Bezier control handles (both C1 and C2 for 4-parameter editing)
                for i in 0..num_segments {
                    let p0 = state.points[i];
                    let p3 = state.points[i + 1];
                    let bez = state.beziers.get(i).copied().unwrap_or_else(BezierControlPoints::default);

                    let p1 = p0 + Vec2::new((p3.x - p0.x) * bez.control_x1, (p3.y - p0.y) * bez.control_y1);
                    let p2 = p0 + Vec2::new((p3.x - p0.x) * bez.control_x2, (p3.y - p0.y) * bez.control_y2);

                    // Handle 1 (C1)
                    builder.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(p1.x * 100.0),
                            bottom: Val::Percent(p1.y * 100.0),
                            width: Val::Px(8.0),
                            height: Val::Px(8.0),
                            margin: UiRect {
                                left: Val::Px(-4.0),
                                bottom: Val::Px(-4.0),
                                ..default()
                            },
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.2, 0.6, 0.9, 1.0)),
                        Interaction::default(),
                        TensionHandleView { index: i },
                        BezierHandleView {
                            segment_index: i,
                            handle_index: 1,
                        },
                    ))
                    .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut AutomationCurveState>| {
                        if let Ok(mut state) = q_state.get_mut(container_id) {
                            if let Some(bez) = state.beziers.get_mut(i) {
                                bez.control_x1 = (bez.control_x1 + trigger.delta.x * 0.002).clamp(0.0, 1.0);
                                bez.control_y1 = (bez.control_y1 - trigger.delta.y * 0.002).clamp(0.0, 1.0);
                            }
                            if let Some(t) = state.tensions.get_mut(i) {
                                *t -= trigger.delta.y * 0.01;
                                *t = t.clamp(-1.0, 1.0);
                            }
                        }
                    });

                    // Handle 2 (C2)
                    builder.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(p2.x * 100.0),
                            bottom: Val::Percent(p2.y * 100.0),
                            width: Val::Px(8.0),
                            height: Val::Px(8.0),
                            margin: UiRect {
                                left: Val::Px(-4.0),
                                bottom: Val::Px(-4.0),
                                ..default()
                            },
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.9, 0.4, 0.2, 1.0)),
                        Interaction::default(),
                        BezierHandleView {
                            segment_index: i,
                            handle_index: 2,
                        },
                    ))
                    .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut AutomationCurveState>| {
                        if let Ok(mut state) = q_state.get_mut(container_id)
                            && let Some(bez) = state.beziers.get_mut(i)
                        {
                            bez.control_x2 =
                                (bez.control_x2 + trigger.delta.x * 0.002).clamp(0.0, 1.0);
                            bez.control_y2 =
                                (bez.control_y2 - trigger.delta.y * 0.002).clamp(0.0, 1.0);
                        }
                    });
                }
            });
        }
    }
}

fn despawn_recursive(entity: Entity, commands: &mut Commands, children_query: &Query<&Children>) {
    if let Ok(children) = children_query.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_query);
        }
    }
    commands.entity(entity).try_despawn();
}
