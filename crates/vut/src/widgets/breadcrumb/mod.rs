//! Tokenized hierarchical `Breadcrumb` navigation bar with optional interactive
//! [`Navigator`](crate::Navigator) pop-to-depth segment links.

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut_core::{A11yRole, MIN_TOUCH_TARGET_PX, TextRole};

use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusActivate, next_auto_tab_index},
    navigator::NavigatePopToDepth,
    style::{HasModifier, Modifier},
    theme::{InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
    widget::Widget,
};

const SEPARATOR_GLYPH: &str = "/";

/// Hierarchical path bar rendering tokenized trail segments.
///
/// When bound via [`.bind_navigator(nav)`](Self::bind_navigator), clicking or keyboard-activating
/// any ancestor segment `i` pops `nav` directly back to `target_depth = i + 1` (respecting
/// [`NavigationPopGuard`](crate::NavigationPopGuard) and preserving forward redo history).
///
/// # Example
///
/// ```
/// use vut::widgets::breadcrumb::Breadcrumb;
///
/// let bc = Breadcrumb::new(&["Home", "Settings", "Network"]);
/// ```
#[derive(Debug)]
pub struct Breadcrumb {
    /// Layout & style modifier.
    pub modifier: Modifier,
    /// Ordered path labels from root (`0`) to active screen (`len - 1`).
    pub path: Vec<String>,
    /// Optional owning [`Navigator`](crate::Navigator) popped to `index + 1` when an ancestor segment is clicked.
    pub navigator: Option<Entity>,
}

impl Breadcrumb {
    /// Creates a new [`Breadcrumb`] from string slices.
    #[must_use]
    pub fn new(path: &[&str]) -> Self {
        Self {
            modifier: Modifier::new(),
            path: path.iter().map(|s| (*s).to_owned()).collect(),
            navigator: None,
        }
    }

    /// Creates a new [`Breadcrumb`] from owned strings.
    #[must_use]
    pub fn from_segments(segments: impl IntoIterator<Item = String>) -> Self {
        Self {
            modifier: Modifier::new(),
            path: segments.into_iter().collect(),
            navigator: None,
        }
    }

    /// Binds ancestor segments to pop `navigator` back to `segment_index + 1` on click/activation.
    #[must_use]
    pub const fn bind_navigator(mut self, navigator: Entity) -> Self {
        self.navigator = Some(navigator);
        self
    }
}

impl HasModifier for Breadcrumb {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for Breadcrumb {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let joined = self.path.join(" / ");
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Rem(0.45),
                ..default()
            },
            A11yNode::new(A11yRole::Navigation).label(format!("Breadcrumb: {joined}")),
            Name::new("Breadcrumb"),
        ));

        self.modifier.apply(&mut cmd);
        let path_len = self.path.len();
        let bound_nav = self.navigator;

        cmd.with_children(|root| {
            for (idx, segment) in self.path.into_iter().enumerate() {
                let is_last = idx == path_len.saturating_sub(1);
                if !is_last && let Some(nav) = bound_nav {
                    let target_depth = idx + 1;
                    let label_copy = segment.clone();
                    root.spawn((
                        Button,
                        Interaction::None,
                        Node {
                            padding: UiRect::axes(Val::Rem(0.4), Val::Rem(0.2)),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        TouchTargetMinimum {
                            pointer_min: Vec2::new(28.0, 24.0),
                            touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
                        },
                        ThemedStyle {
                            surface: Some(SurfaceRole::Transparent),
                            radius: Some(RadiusRole::Sm),
                            interactive_state_layer: true,
                            force_borderless: true,
                            ..default()
                        },
                        A11yNode::new(A11yRole::Button).label(label_copy),
                        next_auto_tab_index(),
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new(segment),
                            ThemedStyle {
                                ink: Some(InkRole::OnSurfaceMuted),
                                text_role: Some(TextRole::Label),
                                ..default()
                            },
                            Pickable::IGNORE,
                        ));
                    })
                    .observe(
                        move |trigger: On<'_, '_, PointerClick>,
                              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
                              mut commands: Commands<'_, '_>| {
                            if crate::touch::should_suppress_touch_click(
                                trigger.pointer.id,
                                trigger.entity,
                                arena.as_deref(),
                            ) {
                                return;
                            }
                            commands
                                .entity(nav)
                                .trigger(move |navigator| NavigatePopToDepth {
                                    navigator,
                                    target_depth,
                                });
                        },
                    )
                    .observe(
                        move |_t: On<'_, '_, FocusActivate>, mut commands: Commands<'_, '_>| {
                            commands
                                .entity(nav)
                                .trigger(move |navigator| NavigatePopToDepth {
                                    navigator,
                                    target_depth,
                                });
                        },
                    );
                } else {
                    let ink = if is_last {
                        InkRole::OnSurface
                    } else {
                        InkRole::OnSurfaceMuted
                    };
                    root.spawn((
                        Text::new(segment),
                        ThemedStyle {
                            ink: Some(ink),
                            text_role: Some(TextRole::Label),
                            ..default()
                        },
                    ));
                }

                if !is_last {
                    root.spawn((
                        Text::new(SEPARATOR_GLYPH),
                        ThemedStyle {
                            ink: Some(InkRole::OnSurfaceMuted),
                            text_role: Some(TextRole::Label),
                            ..default()
                        },
                        Pickable::IGNORE,
                    ));
                }
            }
        });

        cmd.id()
    }
}
