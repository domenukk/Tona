use bevy::prelude::*;
use vut::{
    Interaction,
    environment::VutEnvironment,
    signals::{OnChange, Signal},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
    widgets::text_input::TextInput,
};

/// State for the custom envelope editor, containing points, tensions, and loop regions.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct CustomEnvelopeState {
    pub points: Vec<Vec2>,
    pub tensions: Vec<f32>,
    pub loop_start: Option<usize>,
    pub loop_end: Option<usize>,
    pub open_popover: Option<usize>,
}

impl Default for CustomEnvelopeState {
    fn default() -> Self {
        Self {
            points: vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(0.2, 1.0),
                Vec2::new(0.5, 0.5),
                Vec2::new(1.0, 0.0),
            ],
            tensions: vec![0.0, 0.0, 0.0],
            loop_start: Some(1),
            loop_end: Some(2),
            open_popover: None,
        }
    }
}

/// Component marking a visual representation of a curve point.
#[derive(Component, Debug)]
pub struct EnvelopePointView {
    pub index: usize,
}

/// Component marking a visual representation of a tension handle.
#[derive(Component, Debug)]
pub struct EnvelopeTensionHandleView {
    pub index: usize,
}

/// Component marking the popover for precise editing.
#[derive(Component, Debug)]
pub struct CustomEnvelopePopoverMarker {
    pub index: usize,
}

/// The Custom Envelope widget.
#[derive(Debug)]
pub struct CustomEnvelope {
    pub modifier: Modifier,
}

impl CustomEnvelope {
    /// Creates a new Custom Envelope widget.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl Default for CustomEnvelope {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for CustomEnvelope {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for CustomEnvelope {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let default_state = CustomEnvelopeState::default();

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(200.0),
                position_type: PositionType::Relative,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BorderColor::all(Color::srgb(0.3, 0.3, 0.3)),
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
            default_state,
            Interaction::default(),
        ));

        let container_id = cmd.id();

        cmd.observe(
            move |trigger: On<PointerClick>,
                  q_window: Query<&Window>,
                  q_node: Query<(&GlobalTransform, &ComputedNode)>,
                  mut q_state: Query<&mut CustomEnvelopeState>| {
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

                    // Adjust loop indices if necessary
                    if let Some(start) = state.loop_start
                        && insert_idx <= start
                    {
                        state.loop_start = Some(start + 1);
                    }
                    if let Some(end) = state.loop_end
                        && insert_idx <= end
                    {
                        state.loop_end = Some(end + 1);
                    }
                }
            },
        );

        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// System to render the custom envelope based on its state.
pub fn render_custom_envelope(
    mut commands: Commands,
    envelope_q: Query<(Entity, &CustomEnvelopeState), Changed<CustomEnvelopeState>>,
    children_q: Query<&Children>,
    popover_q: Query<&CustomEnvelopePopoverMarker>,
) {
    for (container_id, state) in &envelope_q {
        // Find existing popover if any
        let mut existing_popover: Option<(Entity, usize)> = None;
        if let Ok(children) = children_q.get(container_id) {
            for child in children.iter() {
                if let Ok(marker) = popover_q.get(child) {
                    existing_popover = Some((child, marker.index));
                }
            }
        }

        // Despawn old children, except popover if it matches the current open one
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

        // Despawn popover if it shouldn't be open
        if state.open_popover.is_none()
            && let Some((pop_entity, _)) = existing_popover
        {
            despawn_recursive(pop_entity, &mut commands, &children_q);
        }

        // Spawn new children
        commands.entity(container_id).with_children(|builder| {
            // Render Loop Region
            if let (Some(start_idx), Some(end_idx)) = (state.loop_start, state.loop_end)
                && let (Some(start_pt), Some(end_pt)) = (state.points.get(start_idx), state.points.get(end_idx))
            {
                builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(start_pt.x * 100.0),
                        bottom: Val::Percent(0.0),
                        width: Val::Percent((end_pt.x - start_pt.x) * 100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.0, 1.0, 0.0, 0.1)),
                ));
            }

            // Draw curves between points
            for i in 0..state.tensions.len() {
                let p0 = state.points[i];
                let p2 = state.points[i + 1];
                let tension = state.tensions[i];

                let p1 = (p0 + p2) * 0.5 + Vec2::new(0.0, tension);

                // Spawn dots along the curve
                let num_dots = 20;
                for step in 0..=num_dots {
                    let t = step as f32 / num_dots as f32;
                    let t_inv = 1.0 - t;
                    let pos = t_inv * t_inv * p0 + 2.0 * t_inv * t * p1 + t * t * p2;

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

            // Draw points
            for (i, point) in state.points.iter().enumerate() {
                let is_loop_bound = Some(i) == state.loop_start || Some(i) == state.loop_end;
                let color = if is_loop_bound {
                    Color::srgba(0.2, 1.0, 0.2, 1.0)
                } else {
                    Color::srgba(0.9, 0.9, 0.9, 1.0)
                };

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
                    BackgroundColor(color),
                    Interaction::default(),
                    EnvelopePointView { index: i },
                ))
                .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut CustomEnvelopeState>| {
                    if let Ok(mut state) = q_state.get_mut(container_id) {
                        let min_x = if i > 0 { state.points[i-1].x } else { 0.0 };
                        let max_x = if i < state.points.len() - 1 { state.points[i+1].x } else { 1.0 };

                        if let Some(p) = state.points.get_mut(i) {
                            p.x += trigger.delta.x * 0.001;
                            p.y -= trigger.delta.y * 0.001;
                            p.x = p.x.clamp(0.0, 1.0);
                            p.y = p.y.clamp(0.0, 1.0);
                            p.x = p.x.clamp(min_x, max_x);
                        }
                    }
                })
                .observe(move |trigger: On<PointerClick>, mut q_state: Query<&mut CustomEnvelopeState>| {
                    if trigger.button == PointerButton::Secondary
                        && let Ok(mut state) = q_state.get_mut(container_id)
                    {
                        state.open_popover = Some(i);
                    }
                });
            }

            // Draw tension handles
            for i in 0..state.tensions.len() {
                let p0 = state.points[i];
                let p2 = state.points[i + 1];
                let tension = state.tensions[i];

                let p1 = (p0 + p2) * 0.5 + Vec2::new(0.0, tension);
                let pos = 0.25 * p0 + 0.5 * p1 + 0.25 * p2;

                builder.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(pos.x * 100.0),
                        bottom: Val::Percent(pos.y * 100.0),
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
                    EnvelopeTensionHandleView { index: i },
                ))
                .observe(move |trigger: On<PointerDrag>, mut q_state: Query<&mut CustomEnvelopeState>| {
                    if let Ok(mut state) = q_state.get_mut(container_id)
                        && let Some(t) = state.tensions.get_mut(i)
                    {
                        *t -= trigger.delta.y * 0.01;
                        *t = t.clamp(-1.0, 1.0);
                    }
                });
            }

            // Spawn popover if needed and doesn't exist
            if let Some(open_idx) = state.open_popover {
                let should_spawn = match existing_popover {
                    None => true,
                    Some((_, idx)) => idx != open_idx,
                };

                if should_spawn && let Some(point) = state.points.get(open_idx) {
                        builder.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Percent(point.x * 100.0),
                                bottom: Val::Percent(point.y * 100.0),
                                width: Val::Px(150.0),
                                height: Val::Px(100.0),
                                margin: UiRect {
                                    left: Val::Px(10.0),
                                    bottom: Val::Px(10.0),
                                    ..default()
                                },
                                flex_direction: FlexDirection::Column,
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.1, 0.1, 0.1, 0.9)),
                            Interaction::default(),
                            CustomEnvelopePopoverMarker { index: open_idx },
                        ))
                        .with_children(|popover_builder| {
                            let signal_entity = popover_builder.spawn(Signal::new(format!("{:.2}", point.y))).id();

                            // Value input
                            TextInput::new()
                                .initial_value(format!("{:.2}", point.y))
                                .validation(vut::widgets::text_input::InputValidation::Numeric)
                                .bind(signal_entity)
                                .spawn(popover_builder, &VutEnvironment::default());

                            // Set Loop Start
                            popover_builder.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Px(20.0),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.2, 0.5, 0.2, 1.0)),
                                Interaction::default(),
                            ))
                            .with_children(|btn| {
                                btn.spawn(Text::new("Set Loop Start"));
                            })
                            .observe(move |trigger: On<PointerClick>, mut q_state: Query<&mut CustomEnvelopeState>| {
                                if trigger.button == PointerButton::Primary
                                    && let Ok(mut state) = q_state.get_mut(container_id) {
                                        state.loop_start = Some(open_idx);
                                        state.open_popover = None;
                                    }
                            });

                            // Set Loop End
                            popover_builder.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Px(20.0),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.5, 0.2, 0.2, 1.0)),
                                Interaction::default(),
                            ))
                            .with_children(|btn| {
                                btn.spawn(Text::new("Set Loop End"));
                            })
                            .observe(move |trigger: On<PointerClick>, mut q_state: Query<&mut CustomEnvelopeState>| {
                                if trigger.button == PointerButton::Primary
                                    && let Ok(mut state) = q_state.get_mut(container_id) {
                                        state.loop_end = Some(open_idx);
                                        state.open_popover = None;
                                    }
                            });

                            // Delete button
                            popover_builder.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Px(20.0),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.3, 0.1, 0.1, 1.0)),
                                Interaction::default(),
                            ))
                            .with_children(|btn| {
                                btn.spawn(Text::new("Delete"));
                            })
                            .observe(move |trigger: On<PointerClick>, mut q_state: Query<&mut CustomEnvelopeState>| {
                                if trigger.button == PointerButton::Primary
                                    && let Ok(mut state) = q_state.get_mut(container_id)
                                        && state.points.len() > 2 {
                                            state.points.remove(open_idx);
                                            let remove_idx = open_idx.min(state.tensions.len() - 1);
                                            state.tensions.remove(remove_idx);
                                            state.open_popover = None;

                                            // Reset loop indices if they point to removed or invalid indices
                                            if state.loop_start == Some(open_idx) {
                                                state.loop_start = None;
                                            } else if let Some(start) = state.loop_start
                                                && start > open_idx
                                            {
                                                state.loop_start = Some(start - 1);
                                            }

                                            if state.loop_end == Some(open_idx) {
                                                state.loop_end = None;
                                            } else if let Some(end) = state.loop_end
                                                && end > open_idx
                                            {
                                                state.loop_end = Some(end - 1);
                                            }
                                        }
                            });

                            // Observe signal changes
                            let popover_owner = popover_builder.target_entity();
                            vut::signals::SignalCommandsExt::observe_signal_scoped(
                                &mut popover_builder.commands(),
                                signal_entity,
                                popover_owner,
                                move |trigger: On<OnChange<String>>, mut q_state: Query<&mut CustomEnvelopeState>| {
                                    match trigger.new_value.parse::<f32>() {
                                        Ok(val) if val.is_finite() => {
                                            if let Ok(mut state) = q_state.get_mut(container_id)
                                                && let Some(p) = state.points.get_mut(open_idx)
                                            {
                                                p.y = val.clamp(0.0, 1.0);
                                            }
                                        }
                                        Ok(non_finite) => {
                                            bevy::log::debug!(
                                                "Ignoring non-finite custom envelope point input {non_finite}"
                                            );
                                        }
                                        Err(err) => {
                                            bevy::log::debug!(
                                                "Ignoring non-numeric custom envelope point input {:?}: {err}",
                                                trigger.new_value
                                            );
                                        }
                                    }
                                }
                            );
                        });
                    }
            }
        });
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
