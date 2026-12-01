//! Modular Grid widget for sound design.
//!
//! This widget represents a modular environment where nodes can be placed and connected,
//! equivalent to Max for Live, The Grid, or Patcher.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    animations::PopOnMount,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::Widget,
};

/// A widget that displays a modular sound design environment.
#[derive(Debug, Default)]
pub struct ModularGrid {
    /// The modifier controlling size, padding, margin, and other layout properties.
    pub modifier: Modifier,
    pub nodes: Vec<String>,
}

/// Marker for the Sampler node in the modular grid.
#[derive(Component, Debug)]
pub struct SamplerNodeMarker;

/// Marker for the canvas area in the modular grid.
#[derive(Component, Debug)]
pub struct ModularGridCanvas;

/// Local state component tracking if a modular grid node is bypassed.
#[derive(Component, Debug, Default)]
pub struct NodeBypassState {
    pub is_bypassed: bool,
}

impl ModularGrid {
    /// Creates a new `ModularGrid`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            nodes: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_nodes(mut self, nodes: Vec<String>) -> Self {
        self.nodes = nodes;
        self
    }
}

impl HasModifier for ModularGrid {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for ModularGrid {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BorderColor::all(Color::srgb(0.3, 0.3, 0.3)),
            BackgroundColor(Color::srgb(0.1, 0.1, 0.1)),
        ));

        self.modifier.apply(&mut cmd);

        let entity = cmd.id();

        cmd.with_children(|p| {
            // Header
            p.spawn((
                Text::new("Modular Grid (Sound Design)"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(16.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                Node {
                    margin: UiRect::bottom(Val::Px(10.0)),
                    ..default()
                },
            ));

            // Canvas area
            p.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::all(Val::Px(8.0)),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceAround,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BorderColor::all(Color::srgb(0.2, 0.2, 0.2)),
                BackgroundColor(Color::srgb(0.05, 0.05, 0.05)),
                ModularGridCanvas,
            ))
            .with_children(|canvas| {
                for (i, node_name) in self.nodes.iter().enumerate() {
                    let is_sampler = node_name.to_lowercase() == "sampler";
                    let color = if is_sampler {
                        vut::theme::ThemeTokens::default().warning
                    } else if i % 2 == 0 {
                        vut::theme::ThemeTokens::default().secondary
                    } else {
                        vut::theme::ThemeTokens::default().tertiary
                    };

                    let mut node_cmd = canvas.spawn((
                        Node {
                            width: Val::Px(120.0),
                            height: Val::Px(80.0),
                            border: UiRect::all(Val::Px(2.0)),
                            border_radius: BorderRadius::all(Val::Px(8.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            margin: UiRect::all(Val::Px(10.0)),
                            ..default()
                        },
                        BorderColor::all(color),
                        BackgroundColor(Color::srgb(0.15, 0.15, 0.2)),
                        PopOnMount { duration: 0.3 },
                    ));

                    if is_sampler {
                        node_cmd.insert(SamplerNodeMarker);
                    }

                    node_cmd.with_children(|node| {
                        node.spawn((
                            Text::new(node_name.clone()),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(14.0),
                                ..default()
                            },
                            TextColor(Color::WHITE),
                        ));
                    });
                }
            });
        });

        entity
    }
}
