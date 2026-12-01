use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{Interaction, environment::VutEnvironment, widget::Widget, widgets::encoder::Encoder};

/// State component for the `GranularWaveform` widget.
#[derive(Component, Debug, Default)]
pub struct GranularWaveformState {
    pub position: f32,
    pub length: f32,
}

#[derive(Component, Debug)]
pub struct GranularPlayhead;

/// A granular waveform display widget.
#[derive(Debug, Default)]
pub struct GranularWaveform {}

impl GranularWaveform {
    #[must_use]
    pub const fn new() -> Self {
        Self {}
    }
}

impl Widget for GranularWaveform {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(300.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(Color::srgb(0.08, 0.08, 0.09)),
            GranularWaveformState {
                position: 45.0,
                length: 100.0,
            },
        ));

        let widget_entity = cmd.id();

        cmd.with_children(|p| {
            // Waveform and Grains Display Area
            let mut wf_area_cmd = p.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(70.0),
                    position_type: PositionType::Relative,
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BorderColor::all(Color::srgb(0.2, 0.2, 0.25)),
                BackgroundColor(Color::srgb(0.1, 0.1, 0.12)),
                Interaction::None, // Needed for picking
            ));

            let wf_area_entity = wf_area_cmd.id();

            wf_area_cmd.observe(
                move |trigger: On<PointerDrag>,
                      mut query: Query<&mut GranularWaveformState>,
                      node_query: Query<&ComputedNode>,
                      mut playhead_query: Query<&mut Node, With<GranularPlayhead>>,
                      children_query: Query<&Children>| {
                    if let Ok(mut state) = query.get_mut(widget_entity)
                        && let Ok(computed_node) = node_query.get(wf_area_entity)
                    {
                        let width = computed_node.size().x.max(1.0);
                        let delta_pct = (trigger.delta.x / width) * 100.0;
                        state.position = (state.position + delta_pct).clamp(0.0, 100.0);

                        // Directly update the playhead node style
                        if let Ok(children) = children_query.get(wf_area_entity) {
                            for child in children {
                                if let Ok(mut playhead_node) = playhead_query.get_mut(*child) {
                                    playhead_node.left = Val::Percent(state.position);
                                }
                            }
                        }
                    }
                },
            );

            wf_area_cmd.with_children(|wf| {
                // Granular Waveform View
                wf.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(0.0),
                        top: Val::Percent(20.0),
                        width: Val::Percent(100.0),
                        height: Val::Percent(60.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.2, 0.4, 0.6, 0.3)),
                ));

                // Playhead Marker
                wf.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(45.0),
                        width: Val::Px(2.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.0, 1.0, 1.0, 0.8)),
                    GranularPlayhead,
                ));

                // Colorful Grain Sprites
                let grain_colors = [
                    Color::srgba(1.0, 0.5, 0.0, 0.8),
                    Color::srgba(0.8, 0.2, 0.5, 0.8),
                    Color::srgba(0.2, 0.8, 0.3, 0.8),
                    Color::srgba(0.9, 0.8, 0.1, 0.8),
                ];
                for i in 0..8 {
                    wf.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(30.0 + (i as f32 * 5.0)),
                            top: Val::Percent(40.0 + (i as f32 % 3.0) * 10.0),
                            width: Val::Px(5.0),
                            height: Val::Px(15.0),
                            ..default()
                        },
                        BackgroundColor(grain_colors[i % grain_colors.len()]),
                    ));
                }
            });

            // Grain Parameter Controls Area
            p.spawn((Node {
                width: Val::Percent(100.0),
                height: Val::Percent(30.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceEvenly,
                ..default()
            },))
                .with_children(|enc_row| {
                    Encoder::new("Size").spawn(enc_row, env);
                    Encoder::new("Density").spawn(enc_row, env);
                    Encoder::new("Position").spawn(enc_row, env);
                    Encoder::new("Scatter").spawn(enc_row, env);
                });
        });

        widget_entity
    }
}
