use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    Interaction, environment::VutEnvironment, style::HasModifier, widget::Widget,
    widgets::text_input::TextInput,
};

/// Command palette widget component.
#[derive(Debug, Default)]
pub struct CommandPaletteWidget;

impl CommandPaletteWidget {
    /// Creates a new instance.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

/// Command palette marker component.
#[derive(Component, Debug)]
pub struct CommandPaletteMarker;

/// Command list marker component.
#[derive(Component, Debug)]
pub struct CommandListMarker;

impl Widget for CommandPaletteWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::top(Val::Px(40.0)),
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.6)),
            CommandPaletteMarker,
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Dialog)
                .label("Command Palette")
                .modal(true),
            Interaction::default(),
        ));

        let entity = cmd.id();

        cmd.with_children(|p| {
            p.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Px(600.0),
                    max_width: Val::Percent(96.0),
                    height: Val::Px(400.0),
                    max_height: Val::Percent(92.0),
                    padding: UiRect::all(Val::Px(10.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.12, 0.12, 0.12)),
            ))
            .with_children(|inner| {
                // Search Input
                TextInput::new()
                    .placeholder("Type a command...")
                    .width(Val::Percent(100.0))
                    .height(Val::Px(50.0))
                    .spawn(inner, env);

                // Result List
                inner
                    .spawn((
                        Node {
                            flex_direction: FlexDirection::Column,
                            width: Val::Percent(100.0),
                            margin: UiRect::top(Val::Px(10.0)),
                            flex_grow: 1.0,
                            ..default()
                        },
                        CommandListMarker,
                        crate::accessibility::A11yNode::new(
                            crate::accessibility::A11yRole::ListBox,
                        )
                        .label("Commands"),
                    ))
                    .with_children(|list| {
                        let default_cmds = vec![
                            "Add Audio Track",
                            "Add MIDI Track",
                            "Export Audio",
                            "Open Settings",
                            "Toggle Metronome",
                        ];
                        for c in default_cmds {
                            list.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    padding: UiRect::all(Val::Px(10.0)),
                                    justify_content: JustifyContent::FlexStart,
                                    margin: UiRect::bottom(Val::Px(2.0)),
                                    ..default()
                                },
                                crate::touch::TouchTargetMinimum {
                                    pointer_min: Vec2::new(120.0, 36.0),
                                    touch_min: Vec2::new(120.0, vut_core::MIN_TOUCH_TARGET_PX),
                                },
                                crate::accessibility::A11yNode::new(
                                    crate::accessibility::A11yRole::ListBoxOption,
                                )
                                .label(c),
                                BackgroundColor(Color::srgb(0.15, 0.15, 0.15)),
                                Interaction::default(), // Hoverable
                                CommandListItemMarker(c.to_owned()),
                            ))
                            .with_children(|btn| {
                                btn.spawn((
                                    Text::new(c),
                                    TextColor(Color::WHITE),
                                    TextFont {
                                        font_size: FontSize::Px(16.0),
                                        ..default()
                                    },
                                ));
                            });
                        }
                    });
            });
        });

        entity
    }
}

/// Command list item marker component.
#[derive(Component, Debug)]
pub struct CommandListItemMarker(pub String);

/// Update command palette filter.
pub fn update_command_palette_filter(
    mut query: Query<'_, '_, (&CommandListItemMarker, &mut Node)>,
    text_input_q: Query<'_, '_, &crate::widgets::text_input::TextInputState>,
) {
    let Some(state) = text_input_q.iter().next() else {
        return;
    };
    let search = state.value.to_lowercase();

    for (item, mut node) in &mut query {
        if search.is_empty() || item.0.to_lowercase().contains(&search) {
            if node.display == Display::None {
                node.display = Display::Flex;
            }
        } else if node.display != Display::None {
            node.display = Display::None;
        }
    }
}
