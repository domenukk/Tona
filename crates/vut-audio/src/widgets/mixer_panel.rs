use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    environment::VutEnvironment,
    widget::Widget,
    widgets::scroll_view::{ScrollDirection, ScrollView},
};

use crate::widgets::channel_strip::ChannelStrip;

#[derive(Debug, Default)]
pub struct MixerPanel {
    pub strips: Vec<ChannelStrip>,
    pub master_strip: Option<ChannelStrip>,
}

impl MixerPanel {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            strips: Vec::new(),
            master_strip: None,
        }
    }

    #[must_use]
    pub fn strips(mut self, strips: Vec<ChannelStrip>) -> Self {
        self.strips = strips;
        self
    }

    #[must_use]
    pub fn master_strip(mut self, strip: ChannelStrip) -> Self {
        self.master_strip = Some(strip);
        self
    }
}

impl Widget for MixerPanel {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        parent
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::FlexStart,
                    align_items: AlignItems::Stretch,
                    padding: UiRect::all(Val::Px(10.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.1, 0.1, 0.1)),
            ))
            .with_children(|p| {
                // Scrollable track area
                p.spawn((Node {
                    flex_grow: 1.0,
                    height: Val::Percent(100.0),
                    ..default()
                },))
                    .with_children(|scroll_container| {
                        ScrollView::new()
                            .direction(ScrollDirection::Horizontal)
                            .children(self.strips)
                            .spawn(scroll_container, env);
                    });

                // Master strip pinned to the right
                if let Some(master) = self.master_strip {
                    p.spawn((Node {
                        height: Val::Percent(100.0),
                        margin: UiRect::left(Val::Px(10.0)),
                        border: UiRect::left(Val::Px(2.0)),
                        ..default()
                    },))
                        .with_children(|master_container| {
                            master.spawn(master_container, env);
                        });
                }
            })
            .id()
    }
}
