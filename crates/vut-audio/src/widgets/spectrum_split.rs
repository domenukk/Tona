use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerDrag;
use vut::{
    Interaction,
    environment::VutEnvironment,
    widget::Widget,
    widgets::{encoder::Encoder, machined_button::MachinedButton},
};

/// State component for the `SpectrumSplit` widget.
#[derive(Component, Debug, Default)]
pub struct SpectrumSplitState {
    pub splits: [f32; 3],
    pub thresholds: [f32; 3],
}

#[derive(Component, Debug)]
pub struct SplitLine;

#[derive(Component, Debug)]
pub struct ThresholdLine;

/// A spectrum split view widget.
#[derive(Debug, Default)]
pub struct SpectrumSplit {}

impl SpectrumSplit {
    #[must_use]
    pub const fn new() -> Self {
        Self {}
    }
}

impl Widget for SpectrumSplit {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(250.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(Color::srgb(0.08, 0.08, 0.08)),
            SpectrumSplitState {
                splits: [25.0, 50.0, 75.0],
                thresholds: [40.0, 40.0, 40.0],
            },
        ));

        let widget_entity = cmd.id();

        cmd.with_children(|p| {
            // Main Spectrum Split View
            let mut split_view_cmd = p.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(60.0),
                    flex_direction: FlexDirection::Row,
                    position_type: PositionType::Relative,
                    ..default()
                },
                BackgroundColor(Color::srgb(0.1, 0.1, 0.12)),
            ));

            let split_view_entity = split_view_cmd.id();

            split_view_cmd.with_children(|split_view| {
                // Background Spectrum representation
                split_view.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        position_type: PositionType::Absolute,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.2, 0.3, 0.5, 0.2)),
                ));

                // Vertical Neon Lines (Band Splitters)
                for (i, split_pos) in [25.0, 50.0, 75.0].into_iter().enumerate() {
                    let mut line = split_view.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(split_pos),
                            width: Val::Px(4.0), // wider for easier picking
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.0, 1.0, 0.8, 0.9)),
                        Interaction::None,
                        SplitLine,
                    ));

                    let line_entity = line.id();

                    line.observe(
                        move |trigger: On<PointerDrag>,
                              mut state_q: Query<&mut SpectrumSplitState>,
                              node_q: Query<&ComputedNode>,
                              mut line_q: Query<&mut Node, With<SplitLine>>| {
                                if let Ok(parent_node) = node_q.get(split_view_entity) {
                                    let parent_width = parent_node.size().x.max(1.0);
                                    let delta_pct = (trigger.delta.x / parent_width) * 100.0;

                                    if let Ok(mut state) = state_q.get_mut(widget_entity) {
                                        state.splits[i] = (state.splits[i] + delta_pct).clamp(0.0, 100.0);
                                        if let Ok(mut node) = line_q.get_mut(line_entity) {
                                            node.left = Val::Percent(state.splits[i]);
                                        }
                                    }
                                }
                        }
                    );
                }

                // Horizontal Threshold Lines
                for (i, split_pos) in [25.0, 50.0, 75.0].into_iter().enumerate() {
                    let mut hline = split_view.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(split_pos - 25.0),
                            top: Val::Percent(40.0), // Initial band threshold level
                            width: Val::Percent(25.0),
                            height: Val::Px(4.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(1.0, 0.2, 0.2, 0.8)),
                        Interaction::None,
                        ThresholdLine,
                    ));

                    let hline_entity = hline.id();

                    hline.observe(
                        move |trigger: On<PointerDrag>,
                              mut state_q: Query<&mut SpectrumSplitState>,
                              node_q: Query<&ComputedNode>,
                              mut line_q: Query<&mut Node, With<ThresholdLine>>| {
                                if let Ok(parent_node) = node_q.get(split_view_entity) {
                                    let parent_height = parent_node.size().y.max(1.0);
                                    let delta_pct = (trigger.delta.y / parent_height) * 100.0;

                                    if let Ok(mut state) = state_q.get_mut(widget_entity) {
                                        state.thresholds[i] = (state.thresholds[i] + delta_pct).clamp(0.0, 100.0);
                                        if let Ok(mut node) = line_q.get_mut(hline_entity) {
                                            node.top = Val::Percent(state.thresholds[i]);
                                        }
                                    }
                                }
                        }
                    );
                }
            });

            // Per-Band Controls
            p.spawn((Node {
                width: Val::Percent(100.0),
                height: Val::Percent(40.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceEvenly,
                align_items: AlignItems::Center,
                ..default()
            },))
                .with_children(|band_controls| {
                    for i in 0..4 {
                        band_controls
                            .spawn((Node {
                                flex_direction: FlexDirection::Column,
                                align_items: AlignItems::Center,
                                margin: UiRect::horizontal(Val::Px(5.0)),
                                ..default()
                            },))
                            .with_children(|band| {
                                // Band label
                                band.spawn((
                                    Text::new(format!("Band {}", i + 1)),
                                    TextFont {
                                        font_size: bevy::text::FontSize::Px(10.0),
                                        ..default()
                                    },
                                    TextColor(Color::srgba(0.7, 0.7, 0.7, 1.0)),
                                    Node {
                                        margin: UiRect::bottom(Val::Px(2.0)),
                                        ..default()
                                    },
                                ));
                                // Band Actions
                                band.spawn((Node {
                                    flex_direction: FlexDirection::Row,
                                    margin: UiRect::bottom(Val::Px(4.0)),
                                    ..default()
                                },))
                                    .with_children(|actions| {
                                        MachinedButton::new("S").spawn(actions, env);
                                        MachinedButton::new("M").spawn(actions, env);
                                    });

                                // Band Settings
                                band.spawn((Node {
                                    flex_direction: FlexDirection::Row,
                                    ..default()
                                },))
                                    .with_children(|settings| {
                                        Encoder::new("Thresh").spawn(settings, env);
                                        Encoder::new("Ratio").spawn(settings, env);
                                        Encoder::new("Att").spawn(settings, env);
                                        Encoder::new("Rel").spawn(settings, env);
                                    });
                            });
                    }
                });
        });

        widget_entity
    }
}
