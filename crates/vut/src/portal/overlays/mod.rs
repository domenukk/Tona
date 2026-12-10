use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use super::{PortalAnchor, PortalBuilder, Z_CONTEXT_MENU, Z_DROPDOWN, Z_MODAL, Z_TOAST, Z_TOOLTIP};
use crate::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    widget::{Widget, WidgetTuple},
};

const TOOLTIP_OFFSET_Y_PX: f32 = -30.0;
const TOOLTIP_PAD_X_PX: f32 = 10.0;
const TOOLTIP_PAD_Y_PX: f32 = 5.0;
const TOOLTIP_RADIUS_PX: f32 = 6.0;
const TOOLTIP_FONT_PX: f32 = 12.0;
const DROPDOWN_OFFSET_Y_PX: f32 = 15.0;
const MODAL_PADDING_PX: f32 = 20.0;
const MODAL_RADIUS_PX: f32 = 12.0;
const PERCENT_SCALE: f32 = 100.0;
const TOAST_DEFAULT_SECS: f32 = 3.0;
const TOAST_INSET_PX: f32 = 24.0;
const TOAST_PAD_X_PX: f32 = 16.0;
const TOAST_PAD_Y_PX: f32 = 10.0;
const TOAST_RADIUS_PX: f32 = 8.0;
const TOAST_FONT_PX: f32 = 14.0;

/// Tooltip component.
#[derive(Debug)]
pub struct Tooltip<W: Widget> {
    /// Target.
    pub target: W,
    /// Text.
    pub text: String,
}

impl<W: Widget> Tooltip<W> {
    /// Creates a new instance.
    #[must_use]
    pub fn new(target: W, text: impl Into<String>) -> Self {
        Self {
            target,
            text: text.into(),
        }
    }
}

impl<W: Widget> Widget for Tooltip<W> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let tip_text = self.text.clone();
        let a11y_tip = self.text;

        let spawned = PortalBuilder::new("Tooltip")
            .anchor(PortalAnchor::FollowParent {
                offset: Vec2::new(0.0, TOOLTIP_OFFSET_Y_PX),
            })
            .portal_node(Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                padding: UiRect::axes(Val::Px(TOOLTIP_PAD_X_PX), Val::Px(TOOLTIP_PAD_Y_PX)),
                border_radius: BorderRadius::all(Val::Px(TOOLTIP_RADIUS_PX)),
                ..default()
            })
            .portal_z_index(ZIndex(Z_TOOLTIP))
            .spawn_with_children(parent, |cmd| {
                cmd.spawn((
                    Text::new(tip_text),
                    TextFont {
                        font_size: FontSize::Px(TOOLTIP_FONT_PX),
                        ..default()
                    },
                    ThemedStyle::text(vut_core::TextRole::Caption, InkRole::OnInverse),
                    Pickable::IGNORE,
                ));
            });

        parent.commands().entity(spawned.portal).insert((
            Pickable::IGNORE,
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Tooltip)
                .label(a11y_tip),
            ThemedStyle {
                surface: Some(SurfaceRole::Inverse),
                radius: Some(RadiusRole::Sm),
                elevation: Some(3),
                ..default()
            },
        ));

        parent
            .commands()
            .entity(spawned.anchor)
            .with_children(|cmd| {
                self.target.spawn(cmd, env);
            });

        let portal_content = spawned.portal;

        parent.commands().entity(spawned.anchor).observe(
            move |_: On<'_, '_, PointerOver>, mut visibility: Query<'_, '_, &mut Node>| {
                if let Ok(mut node) = visibility.get_mut(portal_content)
                    && node.as_ref().display != Display::Flex
                {
                    node.display = Display::Flex;
                }
            },
        );

        parent.commands().entity(spawned.anchor).observe(
            move |_: On<'_, '_, PointerOut>, mut visibility: Query<'_, '_, &mut Node>| {
                if let Ok(mut node) = visibility.get_mut(portal_content)
                    && node.as_ref().display != Display::None
                {
                    node.display = Display::None;
                }
            },
        );

        spawned.anchor
    }
}

/// Context menu component.
#[derive(Debug)]
pub struct ContextMenu<W: Widget, C: WidgetTuple> {
    /// Target.
    pub target: W,
    /// Menu.
    pub menu: C,
}

impl<W: Widget, C: WidgetTuple> ContextMenu<W, C> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new(target: W, menu: C) -> Self {
        Self { target, menu }
    }
}

impl<W: Widget, C: WidgetTuple> Widget for ContextMenu<W, C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let spawned = PortalBuilder::new("ContextMenu")
            .anchor(PortalAnchor::FollowParent { offset: Vec2::ZERO })
            .portal_node(Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(6.0)),
                ..default()
            })
            .portal_z_index(ZIndex(Z_CONTEXT_MENU))
            .spawn_with_children(parent, |cmd| {
                self.menu.spawn_all(cmd, env);
            });
        parent.commands().entity(spawned.portal).insert((
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Menu)
                .label("Context Menu"),
            ThemedStyle {
                surface: Some(SurfaceRole::ContainerHigh),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                elevation: Some(3),
                ..default()
            },
        ));

        parent
            .commands()
            .entity(spawned.anchor)
            .with_children(|cmd| {
                self.target.spawn(cmd, env);
            });

        let portal_content = spawned.portal;

        parent.commands().entity(spawned.anchor).observe(
            move |trigger: On<'_, '_, PointerClick>,
                  arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                  mut visibility: Query<'_, '_, &mut Node>| {
                if crate::touch::should_suppress_touch_click(
                    trigger.pointer.id,
                    trigger.entity,
                    arena.as_deref(),
                ) {
                    return;
                }
                if trigger.event().button == PointerButton::Secondary
                    && let Ok(mut node) = visibility.get_mut(portal_content)
                {
                    node.display = if node.display == Display::None {
                        Display::Flex
                    } else {
                        Display::None
                    };
                }
            },
        );

        spawned.anchor
    }
}

/// Dropdown select component.
#[derive(Debug)]
pub struct DropdownSelect<W: Widget, C: WidgetTuple> {
    /// Target.
    pub target: W,
    /// Dropdown.
    pub dropdown: C,
}

impl<W: Widget, C: WidgetTuple> DropdownSelect<W, C> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new(target: W, dropdown: C) -> Self {
        Self { target, dropdown }
    }
}

impl<W: Widget, C: WidgetTuple> Widget for DropdownSelect<W, C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let spawned = PortalBuilder::new("Dropdown")
            .anchor(PortalAnchor::FollowParent {
                offset: Vec2::new(0.0, DROPDOWN_OFFSET_Y_PX),
            })
            .portal_node(Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(6.0)),
                ..default()
            })
            .portal_z_index(ZIndex(Z_DROPDOWN))
            .spawn_with_children(parent, |cmd| {
                self.dropdown.spawn_all(cmd, env);
            });
        parent.commands().entity(spawned.portal).insert((
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Menu)
                .label("Context Menu"),
            ThemedStyle {
                surface: Some(SurfaceRole::ContainerHigh),
                border: Some(BorderRole::OutlineSubtle),
                radius: Some(RadiusRole::Md),
                elevation: Some(3),
                ..default()
            },
        ));

        parent
            .commands()
            .entity(spawned.anchor)
            .with_children(|cmd| {
                self.target.spawn(cmd, env);
            });

        let portal_content = spawned.portal;

        parent.commands().entity(spawned.anchor).observe(
            move |trigger: On<'_, '_, PointerClick>,
                  arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                  mut visibility: Query<'_, '_, &mut Node>| {
                if crate::touch::should_suppress_touch_click(
                    trigger.pointer.id,
                    trigger.entity,
                    arena.as_deref(),
                ) {
                    return;
                }
                if trigger.event().button == PointerButton::Primary
                    && let Ok(mut node) = visibility.get_mut(portal_content)
                {
                    node.display = if node.display == Display::None {
                        Display::Flex
                    } else {
                        Display::None
                    };
                }
            },
        );

        spawned.anchor
    }
}

/// Modal component.
#[derive(Debug)]
pub struct Modal<C: WidgetTuple = ()> {
    /// Modifier.
    pub modifier: Modifier,
    /// Children.
    pub children: C,
    /// Show.
    pub show: bool,
}

impl Default for Modal<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl Modal<()> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
            children: (),
            show: false,
        }
    }
}

impl<C: WidgetTuple> Modal<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Modal<C2> {
        Modal {
            modifier: self.modifier,
            children,
            show: self.show,
        }
    }

    /// Show.
    #[must_use]
    pub const fn show(mut self, visible: bool) -> Self {
        self.show = visible;
        self
    }
}

impl<C: WidgetTuple> HasModifier for Modal<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Modal backdrop component.
#[derive(Component, Debug)]
pub struct ModalBackdrop;

/// Modal content component.
#[derive(Component, Debug)]
pub struct ModalContent;

impl<C: WidgetTuple> Widget for Modal<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let display = if self.show {
            Display::Flex
        } else {
            Display::None
        };

        let spawned = PortalBuilder::new("Modal")
            .anchor(PortalAnchor::Centered)
            .portal_node(Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(PERCENT_SCALE),
                height: Val::Percent(PERCENT_SCALE),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                display,
                ..default()
            })
            .portal_z_index(ZIndex(Z_MODAL))
            .spawn(parent);

        parent
            .commands()
            .entity(spawned.portal)
            .insert((
                ModalBackdrop,
                ThemedStyle {
                    surface: Some(SurfaceRole::Scrim),
                    ..default()
                },
                bevy::ui::FocusPolicy::Block,
            ))
            .with_children(|backdrop| {
                let contoured = self.modifier.has_non_rect_contour();
                let safe_pad = self
                    .modifier
                    .effective_contour()
                    .map_or([0.0; 4], |c| c.safe_content_padding(120.0));
                let mut content_cmd = backdrop.spawn((
                    ModalContent,
                    Node {
                        flex_direction: FlexDirection::Column,
                        padding: UiRect {
                            left: Val::Px(MODAL_PADDING_PX + safe_pad[0]),
                            right: Val::Px(MODAL_PADDING_PX + safe_pad[1]),
                            top: Val::Px(MODAL_PADDING_PX + safe_pad[2]),
                            bottom: Val::Px(MODAL_PADDING_PX + safe_pad[3]),
                        },
                        border_radius: if contoured {
                            BorderRadius::ZERO
                        } else {
                            BorderRadius::all(Val::Px(MODAL_RADIUS_PX))
                        },
                        ..default()
                    },
                    if contoured {
                        ThemedStyle {
                            force_borderless: true,
                            ..default()
                        }
                    } else {
                        ThemedStyle {
                            surface: Some(SurfaceRole::ContainerHigh),
                            border: Some(BorderRole::OutlineSubtle),
                            radius: Some(RadiusRole::Lg),
                            elevation: Some(4),
                            ..default()
                        }
                    },
                    crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Dialog)
                        .label("Modal Dialog")
                        .modal(true),
                    bevy::ui::FocusPolicy::Block,
                    Name::new("ModalContent"),
                ));
                self.modifier.apply(&mut content_cmd);
                if contoured && self.modifier.skin_spec().is_none() {
                    content_cmd
                        .entry::<crate::surfaces::ContourSurface>()
                        .and_modify(|mut surf| {
                            surf.surface_role = SurfaceRole::ContainerHigh;
                        });
                }

                content_cmd.with_children(|content| {
                    self.children.spawn_all(content, env);
                });
            });

        spawned.anchor
    }
}

/// Toast component.
#[derive(Debug)]
pub struct Toast {
    /// Message.
    pub message: String,
    /// Duration secs.
    pub duration_secs: f32,
}

impl Toast {
    /// Creates a new instance.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            duration_secs: TOAST_DEFAULT_SECS,
        }
    }

    /// Duration.
    #[must_use]
    pub const fn duration(mut self, secs: f32) -> Self {
        self.duration_secs = secs;
        self
    }
}

/// Toast timer component.
#[derive(Component, Debug)]
pub struct ToastTimer {
    /// Timer.
    pub timer: Timer,
}

impl Widget for Toast {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let duration = if self.duration_secs.is_finite() {
            self.duration_secs.max(0.0)
        } else {
            TOAST_DEFAULT_SECS
        };

        let spawned = PortalBuilder::new("Toast")
            .anchor(PortalAnchor::Fixed {
                position: Vec2::ZERO,
            })
            .portal_node(Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(TOAST_INSET_PX),
                right: Val::Px(TOAST_INSET_PX),
                padding: UiRect::axes(Val::Px(TOAST_PAD_X_PX), Val::Px(TOAST_PAD_Y_PX)),
                border_radius: BorderRadius::all(Val::Px(TOAST_RADIUS_PX)),
                ..default()
            })
            .portal_z_index(ZIndex(Z_TOAST))
            .spawn(parent);

        parent
            .commands()
            .entity(spawned.portal)
            .insert((
                ToastTimer {
                    timer: Timer::from_seconds(duration, TimerMode::Once),
                },
                crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Alert)
                    .label(self.message.clone())
                    .live(crate::accessibility::A11yLivePriority::Polite),
                ThemedStyle {
                    surface: Some(SurfaceRole::Inverse),
                    radius: Some(RadiusRole::Md),
                    elevation: Some(4),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|toast| {
                toast.spawn((
                    Text::new(self.message),
                    TextFont {
                        font_size: FontSize::Px(TOAST_FONT_PX),
                        ..default()
                    },
                    ThemedStyle::text(vut_core::TextRole::Label, InkRole::OnInverse),
                    Pickable::IGNORE,
                ));
            });

        spawned.anchor
    }
}
