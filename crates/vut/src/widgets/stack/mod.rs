use alloc::vec::Vec;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::{Widget, WidgetTuple},
};

/// Navigation track for tracking which page index is active.
#[derive(Component, Debug, Default, Reflect)]
#[reflect(Component)]
pub struct StackState {
    /// The history of active pages.
    pub history: Vec<usize>,
    /// The current active page index.
    pub current_index: usize,
}

impl StackState {
    /// Pushes a new page index to the history and makes it current.
    pub fn push(&mut self, index: usize) {
        self.history.push(self.current_index);
        self.current_index = index;
    }

    /// Pops the previous page index from history and makes it current.
    pub fn pop(&mut self) {
        if let Some(prev) = self.history.pop() {
            self.current_index = prev;
        }
    }
}

/// Simple tuple stack layout.
/// Displays one child at a time based on `StackState`.
#[derive(Debug)]
pub struct Stack<C: WidgetTuple> {
    /// Modifier to apply to the stack container.
    pub modifier: Modifier,
    /// The children widgets in the stack.
    pub children: C,
    /// The initial page index to display.
    pub initial_page: usize,
}

impl Stack<()> {
    /// Creates a new empty `Stack`.
    #[must_use]
    pub fn new() -> Self {
        // Give the stack a relative position so children can be absolute and overlay
        let modifier = Modifier::new().relative().overflow_clip();

        Self {
            modifier,
            children: (),
            initial_page: 0,
        }
    }
}

impl Default for Stack<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: WidgetTuple> Stack<C> {
    /// Sets the children of the stack.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Stack<C2> {
        Stack {
            modifier: self.modifier,
            children,
            initial_page: self.initial_page,
        }
    }

    /// Sets the initial page index to display.
    #[must_use]
    pub const fn initial_page(mut self, page: usize) -> Self {
        self.initial_page = page;
        self
    }
}

impl<C: WidgetTuple> HasModifier for Stack<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Component tagging a child of a stack with its page index.
#[derive(Component, Debug)]
pub struct StackPage(pub usize);

impl<C: WidgetTuple> Widget for Stack<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Row,
                position_type: PositionType::Relative,
                overflow: Overflow::clip(),
                ..default()
            },
            StackState {
                history: alloc::vec![],
                current_index: self.initial_page,
            },
        ));

        self.modifier.apply(&mut cmd);
        let stack_id = cmd.id();

        cmd.with_children(|b| {
            self.children.spawn_all(b, env);
        });

        stack_id
    }
}

/// System that initializes `StackPage` components for children of a newly added `StackState`.
pub fn init_stack_pages(
    query: Query<'_, '_, (&StackState, &Children), Added<StackState>>,
    mut commands: Commands<'_, '_>,
    mut nodes: Query<'_, '_, &mut Node>,
) {
    for (state, children) in query.iter() {
        for (i, child) in children.iter().enumerate() {
            commands.entity(child).insert(StackPage(i));
            if let Ok(mut node) = nodes.get_mut(child) {
                node.position_type = PositionType::Absolute;
                node.width = Val::Percent(100.0);
                node.height = Val::Percent(100.0);
                if i == state.current_index {
                    node.display = Display::Flex;
                } else {
                    node.display = Display::None;
                }
            }
        }
    }
}

/// System that updates the visibility of stack pages when `StackState` changes.
pub fn update_stack_navigation(
    query: Query<'_, '_, (&StackState, &Children), Changed<StackState>>,
    mut pages: Query<'_, '_, (&StackPage, &mut Node, Entity)>,
    mut commands: Commands<'_, '_>,
) {
    for (state, children) in query.iter() {
        for child in children.iter() {
            if let Ok((page, mut node, entity)) = pages.get_mut(child) {
                if page.0 == state.current_index {
                    if node.display == Display::None {
                        node.display = Display::Flex;
                        let mut tracks = crate::animations::AnimationTracks::new(
                            crate::animations::AnimationTrack::new(
                                crate::animations::AnimationProperty::TranslateX,
                                50.0,
                                0.0,
                                0.2,
                                crate::animations::EaseCurve::CubicOut,
                            ),
                        );
                        tracks.add(crate::animations::AnimationTrack::new(
                            crate::animations::AnimationProperty::Opacity,
                            0.0,
                            1.0,
                            0.2,
                            crate::animations::EaseCurve::Linear,
                        ));
                        commands.entity(entity).insert(tracks);
                    }
                } else {
                    node.display = Display::None;
                }
            }
        }
    }
}
