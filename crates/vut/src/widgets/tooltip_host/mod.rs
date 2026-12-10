use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::{PointerOut, PointerOver};

use crate::{environment::VutEnvironment, theme::TactilePalette, widget::Widget};

/// Position of the tooltip relative to the host widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TooltipPosition {
    /// Tooltip appears above the widget.
    Top,
    /// Tooltip appears below the widget.
    Bottom,
    /// Tooltip appears to the left of the widget.
    Left,
    /// Tooltip appears to the right of the widget.
    Right,
}

/// Marker component for a spawned tooltip node.
#[derive(Component, Debug)]
pub struct TooltipNode;

/// Wraps a widget and shows a tooltip on hover.
///
/// On `PointerOver`, spawns a small tooltip label near the widget.
/// On `PointerOut`, despawns the tooltip. The tooltip is spawned
/// as a sibling with absolute positioning.
///
/// # Example
///
/// ```
/// use vut::{
///     builder::Label,
///     widgets::tooltip_host::{TooltipHost, TooltipPosition},
/// };
///
/// let tooltip =
///     TooltipHost::new(Label::new("Save"), "Click to save").position(TooltipPosition::Bottom);
/// ```
#[derive(Debug)]
pub struct TooltipHost<W: Widget> {
    /// The widget to wrap with tooltip behavior.
    pub widget: W,
    /// The tooltip text to display on hover.
    pub text: String,
    /// Where the tooltip appears relative to the host.
    pub position: TooltipPosition,
}

impl<W: Widget> TooltipHost<W> {
    /// Creates a new `TooltipHost` wrapping the given widget.
    #[must_use]
    pub fn new(widget: W, text: impl Into<String>) -> Self {
        Self {
            widget,
            text: text.into(),
            position: TooltipPosition::Top,
        }
    }

    /// Sets the tooltip position.
    #[must_use]
    pub const fn position(mut self, position: TooltipPosition) -> Self {
        self.position = position;
        self
    }
}

impl<W: Widget> Widget for TooltipHost<W> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let tooltip_text = self.text.clone();
        let position = self.position;

        // Wrapper container
        let mut cmd = parent.spawn((
            Node::default(),
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Group)
                .hint(tooltip_text.clone()),
        ));

        // Spawn the wrapped widget
        cmd.with_children(|wrapper| {
            self.widget.spawn(wrapper, env);
        });

        let wrapper_entity = cmd.id();

        // On hover: spawn tooltip (skip in touch modality and deduplicate existing children)
        cmd.observe(
            move |_: On<'_, '_, PointerOver>,
                  modality: Option<Res<'_, crate::touch::InputModality>>,
                  tooltips: Query<'_, '_, (), With<TooltipNode>>,
                  children_q: Query<'_, '_, &Children>,
                  mut commands: Commands<'_, '_>| {
                if modality
                    .as_deref()
                    .copied()
                    .is_some_and(crate::touch::InputModality::suppress_hover)
                {
                    return;
                }
                match children_q.get(wrapper_entity) {
                    Ok(children) if children.iter().any(|c| tooltips.contains(c)) => return,
                    Ok(_) => {}
                    Err(err) => {
                        tracing::trace!(
                            ?wrapper_entity,
                            "TooltipHost wrapper has no children query entry: {err}"
                        );
                    }
                }
                let text = tooltip_text.clone();
                let node = tooltip_node(position);

                commands.entity(wrapper_entity).with_children(|p| {
                    p.spawn((
                        node,
                        BackgroundColor(Color::from(TactilePalette::ChassisDark)),
                        TooltipNode,
                    ))
                    .with_children(|tip| {
                        tip.spawn((
                            Text::new(text),
                            TextFont {
                                font_size: FontSize::Px(11.0),
                                ..default()
                            },
                            TextColor(Color::from(TactilePalette::ChassisWhite)),
                        ));
                    });
                });
            },
        );

        // On hover out: despawn tooltip
        cmd.observe(
            move |_: On<'_, '_, PointerOut>,
                  tooltips: Query<'_, '_, Entity, With<TooltipNode>>,
                  children_q: Query<'_, '_, &Children>,
                  mut commands: Commands<'_, '_>| {
                if let Ok(children) = children_q.get(wrapper_entity) {
                    for child in children {
                        if tooltips.get(*child).is_ok() {
                            commands.entity(*child).try_despawn();
                        }
                    }
                }
            },
        );

        wrapper_entity
    }
}

/// Builds the tooltip `Node` based on the desired position.
fn tooltip_node(position: TooltipPosition) -> Node {
    let mut node = Node {
        position_type: PositionType::Absolute,
        padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
        border_radius: BorderRadius::all(Val::Px(4.0)),
        ..default()
    };

    match position {
        TooltipPosition::Top => {
            node.bottom = Val::Percent(100.0);
            node.left = Val::Px(0.0);
            node.margin.bottom = Val::Px(4.0);
        }
        TooltipPosition::Bottom => {
            node.top = Val::Percent(100.0);
            node.left = Val::Px(0.0);
            node.margin.top = Val::Px(4.0);
        }
        TooltipPosition::Left => {
            node.right = Val::Percent(100.0);
            node.top = Val::Px(0.0);
            node.margin.right = Val::Px(4.0);
        }
        TooltipPosition::Right => {
            node.left = Val::Percent(100.0);
            node.top = Val::Px(0.0);
            node.margin.left = Val::Px(4.0);
        }
    }

    node
}
