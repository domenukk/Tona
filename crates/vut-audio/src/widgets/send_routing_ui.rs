use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    environment::VutEnvironment,
    widget::Widget,
    widgets::{encoder::Encoder, toggle_switch::ToggleSwitch},
};

/// A widget representing Send Routing (e.g. Send A, Send B) for a channel.
#[derive(Debug, Default)]
pub struct SendRoutingUi {
    pub num_sends: usize,
    pub state_key_prefix: Option<String>,
    pub binds: Vec<Entity>,
}

impl SendRoutingUi {
    #[must_use]
    pub const fn new(num_sends: usize) -> Self {
        Self {
            num_sends,
            state_key_prefix: None,
            binds: Vec::new(),
        }
    }

    #[must_use]
    pub fn state_key_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.state_key_prefix = Some(prefix.into());
        self
    }

    #[must_use]
    pub fn binds(mut self, binds: Vec<Entity>) -> Self {
        self.binds = binds;
        self
    }
}

impl Widget for SendRoutingUi {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        parent
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    margin: UiRect::top(Val::Px(4.0)),
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|p| {
                for i in 0..self.num_sends {
                    let Ok(send_letter) = u8::try_from(i % 26) else {
                        tracing::warn!("Send index modulo 26 out of u8 range: {i}");
                        continue;
                    };

                    p.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            margin: UiRect::bottom(Val::Px(4.0)),
                            ..default()
                        },
                        Transform::default(),
                        GlobalTransform::default(),
                        Visibility::default(),
                        InheritedVisibility::default(),
                        ViewVisibility::default(),
                    ))
                    .with_children(|send_row| {
                        // Send Encoder
                        let label = format!("S {}", (b'A' + send_letter) as char);
                        let mut encoder = Encoder::new(&label).min(0.0).max(1.0);
                        if let Some(sig) = self.binds.get(i) {
                            encoder = encoder.bind(*sig);
                        }
                        if let Some(prefix) = &self.state_key_prefix {
                            encoder = encoder.state_key(format!("{prefix}_send_{i}"));
                        }
                        encoder.spawn(send_row, env);

                        // Pre/Post toggle
                        let mut toggle = ToggleSwitch::new("P/P");
                        if let Some(prefix) = &self.state_key_prefix {
                            toggle = toggle.state_key(format!("{prefix}_send_{i}_pre"));
                        }
                        toggle.spawn(send_row, env);
                    });
                }
            })
            .id()
    }
}
