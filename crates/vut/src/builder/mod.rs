use alloc::borrow::Cow;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*, ui::UiTargetCamera};

use crate::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::TactilePalette,
    widget::{Widget, WidgetTuple},
};

/// Panel component.
#[derive(Debug)]
pub struct Panel<C: WidgetTuple = ()> {
    /// Modifier.
    pub modifier: Modifier,
    /// Children.
    pub children: C,
}

impl Default for Panel<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel<()> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            children: (),
        }
    }
}

impl<C: WidgetTuple> Panel<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Panel<C2> {
        Panel {
            modifier: self.modifier,
            children,
        }
    }
}

impl<C: WidgetTuple> HasModifier for Panel<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for Panel<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((Node::default(),));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });
        cmd.id()
    }
}

/// Row component.
#[derive(Debug)]
pub struct Row<C: WidgetTuple = ()> {
    /// Modifier.
    pub modifier: Modifier,
    /// Children.
    pub children: C,
}

impl Default for Row<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl Row<()> {
    /// Creates a new instance.
    #[must_use]
    pub fn new() -> Self {
        Self {
            modifier: Modifier::new().row(),
            children: (),
        }
    }

    /// Creates a horizontal row whose children are vertically centered on the same midline.
    #[must_use]
    pub fn center() -> Self {
        Self {
            modifier: Modifier::new().row().align_center(),
            children: (),
        }
    }

    /// Creates a space-between horizontal row whose children align on the vertical midline.
    #[must_use]
    pub fn between() -> Self {
        Self {
            modifier: Modifier::new().row().align_center().justify_between(),
            children: (),
        }
    }
}

impl<C: WidgetTuple> Row<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Row<C2> {
        Row {
            modifier: self.modifier,
            children,
        }
    }
}

impl<C: WidgetTuple> HasModifier for Row<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for Row<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((Node::default(),));
        self.modifier.apply(&mut cmd);
        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });
        cmd.id()
    }
}

/// Column component.
#[derive(Debug)]
pub struct Column<C: WidgetTuple = ()> {
    /// Modifier.
    pub modifier: Modifier,
    /// Children.
    pub children: C,
}

impl Default for Column<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl Column<()> {
    /// Creates a new instance.
    #[must_use]
    pub fn new() -> Self {
        Self {
            modifier: Modifier::new().column(),
            children: (),
        }
    }

    /// Creates a vertical column whose children are horizontally centered.
    #[must_use]
    pub fn center() -> Self {
        Self {
            modifier: Modifier::new().column().align_center(),
            children: (),
        }
    }
}

impl<C: WidgetTuple> Column<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Column<C2> {
        Column {
            modifier: self.modifier,
            children,
        }
    }
}

impl<C: WidgetTuple> HasModifier for Column<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for Column<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((Node::default(),));
        self.modifier.apply(&mut cmd);
        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });
        cmd.id()
    }
}

/// Viewport component.
#[derive(Debug)]
pub struct Viewport<C: WidgetTuple = ()> {
    /// Modifier.
    pub modifier: Modifier,
    /// Camera ID.
    pub camera_id: Entity,
    /// Children.
    pub children: C,
}

impl Viewport<()> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new(camera_id: Entity) -> Self {
        Self {
            modifier: Modifier::new(),
            camera_id,
            children: (),
        }
    }
}

impl<C: WidgetTuple> Viewport<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Viewport<C2> {
        Viewport {
            modifier: self.modifier,
            camera_id: self.camera_id,
            children,
        }
    }
}

impl<C: WidgetTuple> HasModifier for Viewport<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for Viewport<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            UiTargetCamera(self.camera_id),
            crate::viewport::SyncCameraViewport {
                target_cameras: vec![self.camera_id],
            },
        ));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });
        cmd.id()
    }
}

/// Card component.
#[derive(Debug)]
pub struct Card<H: WidgetTuple = (), B: WidgetTuple = ()> {
    /// Header.
    pub header: H,
    /// Bdy.
    pub bdy: B,
    /// Modifier.
    pub modifier: Modifier,
}

impl Default for Card<(), ()> {
    fn default() -> Self {
        Self::new()
    }
}

impl Card<(), ()> {
    /// Creates a new instance.
    #[must_use]
    pub fn new() -> Self {
        let modifier = Modifier::new()
            .bg_theme(TactilePalette::InsetGrey)
            .pad(10.0)
            .column();
        Self {
            header: (),
            bdy: (),
            modifier,
        }
    }
}

impl<H: WidgetTuple, B: WidgetTuple> Card<H, B> {
    /// Header.
    #[must_use]
    pub fn header<NH: WidgetTuple>(self, header: NH) -> Card<NH, B> {
        Card {
            header,
            bdy: self.bdy,
            modifier: self.modifier,
        }
    }

    /// Bdy.
    #[must_use]
    pub fn bdy<NB: WidgetTuple>(self, bdy: NB) -> Card<H, NB> {
        Card {
            header: self.header,
            bdy,
            modifier: self.modifier,
        }
    }
}

impl<H: WidgetTuple, B: WidgetTuple> HasModifier for Card<H, B> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<H: WidgetTuple, B: WidgetTuple> Widget for Card<H, B> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((Node {
            flex_direction: FlexDirection::Column,
            ..default()
        },));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|p| {
            self.header.spawn_all(p, env);
            self.bdy.spawn_all(p, env);
        });

        cmd.id()
    }
}

/// Label component.
#[derive(Debug)]
pub struct Label {
    /// Text (borrows static literals with zero heap allocation).
    pub text: Cow<'static, str>,
    /// Modifier.
    pub modifier: Modifier,
    /// Color.
    pub color: Color,
    /// Font size.
    pub font_size: f32,
}

impl Label {
    /// Creates a new instance.
    #[must_use]
    pub fn new(text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            text: text.into(),
            modifier: Modifier::new(),
            color: Color::WHITE,
            font_size: 14.0,
        }
    }

    /// Color.
    #[must_use]
    pub const fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
}

impl HasModifier for Label {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for Label {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Text::new(self.text.into_owned()),
            TextFont {
                font_size: FontSize::Px(self.font_size),
                ..default()
            },
            TextColor(self.color),
        ));
        self.modifier.apply(&mut cmd);
        cmd.id()
    }
}

/// Rich frag component.
#[derive(Debug, Clone)]
pub struct RichFrag {
    /// Text.
    pub text: String,
    /// Color.
    pub color: Color,
    /// Font size.
    pub font_size: f32,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
}

impl RichFrag {
    /// Creates a new instance.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: Color::WHITE,
            font_size: 14.0,
            bold: false,
            italic: false,
        }
    }

    /// Color.
    #[must_use]
    pub const fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Font size.
    #[must_use]
    pub const fn font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }

    /// Bold.
    #[must_use]
    pub const fn bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }

    /// Italic.
    #[must_use]
    pub const fn italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }
}

/// Rich text component.
#[derive(Debug)]
pub struct RichText {
    /// Frags.
    pub frags: Vec<RichFrag>,
    /// Modifier.
    pub modifier: Modifier,
}

impl Default for RichText {
    fn default() -> Self {
        Self::new()
    }
}

impl RichText {
    /// Creates a new instance.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            frags: alloc::vec![],
            modifier: Modifier::new(),
        }
    }

    /// Ich.
    #[must_use]
    pub fn rich(mut self, frags: Vec<RichFrag>) -> Self {
        self.frags.extend(frags);
        self
    }

    /// Parse.
    #[must_use]
    pub fn parse(mut self, text: &str) -> Self {
        let mut current_color = Color::WHITE;
        let current_size = 14.0;
        let mut bold = false;
        let mut italic = false;
        let mut remaining = text;

        while let Some(start_idx) = remaining.find('<') {
            if start_idx > 0 {
                let plain_text = &remaining[..start_idx];
                self.frags.push(RichFrag {
                    text: plain_text.to_owned(),
                    color: current_color,
                    font_size: current_size,
                    bold,
                    italic,
                });
            }

            remaining = &remaining[start_idx..];
            if let Some(end_idx) = remaining.find('>') {
                let tag = &remaining[1..end_idx];
                remaining = &remaining[end_idx + 1..];

                match tag {
                    "/color" => current_color = Color::WHITE,
                    "b" => bold = true,
                    "/b" => bold = false,
                    "i" => italic = true,
                    "/i" => italic = false,
                    _ if tag.starts_with("color=") => {
                        let color_str = &tag[6..];
                        current_color = match color_str {
                            "red" => Color::srgb(1.0, 0.0, 0.0),
                            "green" => Color::srgb(0.0, 1.0, 0.0),
                            "blue" => Color::srgb(0.0, 0.0, 1.0),
                            "yellow" => Color::srgb(1.0, 1.0, 0.0),
                            _ => Color::WHITE,
                        };
                    }
                    _ => {}
                }
            } else {
                break;
            }
        }

        if !remaining.is_empty() {
            self.frags.push(RichFrag {
                text: remaining.to_owned(),
                color: current_color,
                font_size: current_size,
                bold,
                italic,
            });
        }

        self
    }
}

impl HasModifier for RichText {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for RichText {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Text::new(""),
            TextFont {
                font_size: FontSize::Px(14.0),
                ..default()
            },
            TextColor(Color::WHITE),
        ));
        self.modifier.apply(&mut cmd);

        cmd.with_children(|b| {
            for frag in self.frags {
                b.spawn((
                    TextSpan::new(frag.text),
                    TextFont {
                        font_size: FontSize::Px(frag.font_size),
                        ..default()
                    },
                    TextColor(frag.color),
                ));
            }
        });

        cmd.id()
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::Color;

    use super::*;

    #[test]
    fn test_parse_rich_text() {
        let rt = RichText::new().parse("Hello <b>world</b> <color=red>red</color> <i>italic</i>");
        assert_eq!(rt.frags.len(), 6);

        assert_eq!(rt.frags[0].text, "Hello ");
        assert!(!rt.frags[0].bold);

        assert_eq!(rt.frags[1].text, "world");
        assert!(rt.frags[1].bold);

        assert_eq!(rt.frags[2].text, " ");
        assert!(!rt.frags[2].bold);

        assert_eq!(rt.frags[3].text, "red");
        assert_eq!(rt.frags[3].color, Color::srgb(1.0, 0.0, 0.0));

        assert_eq!(rt.frags[4].text, " ");
        assert!(!rt.frags[4].italic);

        assert_eq!(rt.frags[5].text, "italic");
        assert!(rt.frags[5].italic);
    }
}
