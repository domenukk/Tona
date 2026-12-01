use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{environment::VutEnvironment, widget::Widget};

/// State for the follow actions widget.
#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
pub struct FollowActionsState {
    /// Action A description string.
    pub action_a: String,
    /// Action B description string.
    pub action_b: String,
    /// Probability chance weight for Action A.
    pub chance_a: f32,
    /// Probability chance weight for Action B.
    pub chance_b: f32,
}

impl Default for FollowActionsState {
    fn default() -> Self {
        Self {
            action_a: "Next".to_string(),
            action_b: "Repeat".to_string(),
            chance_a: 0.7,
            chance_b: 0.3,
        }
    }
}

/// Action triggered by the follow actions widget.
#[derive(bevy::prelude::Message, Debug, Clone)]
pub enum FollowActionsAction {
    /// Update follow action probability weights.
    UpdateWeights {
        /// Weight for Action A.
        chance_a: f32,
        /// Weight for Action B.
        chance_b: f32,
    },
}

#[derive(Debug, Default)]
pub struct FollowActionsWidget;

impl FollowActionsWidget {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Widget for FollowActionsWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let state = FollowActionsState::default();
        let chance_a_str = format!("{:.0}%", state.chance_a * 100.0);
        let chance_b_str = format!("{:.0}%", state.chance_b * 100.0);

        parent
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.2, 0.2, 0.2)),
                state,
            ))
            .with_children(|p| {
                p.spawn((
                    Text::new("Follow Actions"),
                    TextColor(Color::WHITE),
                    Node {
                        margin: UiRect::bottom(Val::Px(10.0)),
                        ..default()
                    },
                ));

                // Action Group A
                p.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        margin: UiRect::bottom(Val::Px(5.0)),
                        padding: UiRect::all(Val::Px(5.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.25, 0.25, 0.25)),
                ))
                .with_children(|row| {
                    row.spawn((Text::new("Action A"), TextColor(Color::srgb(0.8, 0.8, 0.8))));
                    row.spawn((Text::new("Next"), TextColor(Color::WHITE)));
                    row.spawn((Text::new("1:0:0"), TextColor(Color::srgb(0.8, 0.8, 0.8)))); // Duration
                    row.spawn((
                        Text::new(chance_a_str),
                        TextColor(Color::srgba(0.0, 1.0, 0.5, 1.0)),
                    )); // Probability
                });

                // Action Group B
                p.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        margin: UiRect::bottom(Val::Px(5.0)),
                        padding: UiRect::all(Val::Px(5.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.25, 0.25, 0.25)),
                ))
                .with_children(|row| {
                    row.spawn((Text::new("Action B"), TextColor(Color::srgb(0.8, 0.8, 0.8))));
                    row.spawn((Text::new("Repeat"), TextColor(Color::WHITE)));
                    row.spawn((Text::new("1:0:0"), TextColor(Color::srgb(0.8, 0.8, 0.8))));
                    row.spawn((
                        Text::new(chance_b_str),
                        TextColor(Color::srgba(0.0, 1.0, 0.5, 1.0)),
                    ));
                });

                // Linked mode toggle
                p.spawn((Node {
                    margin: UiRect::top(Val::Px(10.0)),
                    ..default()
                },))
                    .with_children(|row| {
                        row.spawn((
                            Text::new("Linked: ON"),
                            TextColor(Color::srgb(0.5, 0.5, 0.5)),
                        ));
                    });
            })
            .id()
    }
}
