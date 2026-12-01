//! Zero-flash pre-layout conditional widgets ([`If`], [`IfElse`]) and O(N) keyed list
//! reconciliation ([`ForKeyed`]).

pub mod for_keyed;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
pub use for_keyed::ForKeyed;

use crate::{
    environment::VutEnvironment,
    signals::{OnChange, Signal},
    widget::Widget,
};

/// Two-branch conditional metadata synchronized before `UiSystems::Layout` on frame 0.
#[derive(Component, Debug)]
pub struct ConditionalBranch {
    /// Condition signal entity (`Signal<bool>`).
    pub condition_entity: Entity,
    /// True branch entity.
    pub true_child: Entity,
    /// Optional false branch entity.
    pub false_child: Option<Entity>,
}

/// Zero-wrapper single-branch conditional visibility component.
///
/// Attached directly onto the target widget entity and synchronized before `UiSystems::Layout`
/// on frame 0 (zero extra wrapper entities, zero 1-frame flash).
#[derive(Component, Debug, Clone, Copy)]
pub struct ConditionalVisibility {
    /// Condition signal entity (`Signal<bool>`).
    pub condition_entity: Entity,
}

/// Plugin registering frame-0 pre-layout conditional synchronization.
#[derive(Debug)]
pub struct VutConditionalsPlugin;

impl Plugin for VutConditionalsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            (
                sync_initial_conditionals.run_if(any_with_component::<ConditionalBranch>),
                sync_initial_conditional_visibility
                    .run_if(any_with_component::<ConditionalVisibility>),
            )
                .before(bevy::ui::UiSystems::Layout),
        );
    }
}

/// Renders `true_widget` if the condition signal is `true`, otherwise renders `false_widget`.
#[derive(Debug)]
pub struct IfElse<W1: Widget, W2: Widget> {
    /// Condition signal entity.
    pub condition: Entity,
    /// Widget displayed when condition is `true`.
    pub true_widget: W1,
    /// Widget displayed when condition is `false`.
    pub false_widget: W2,
}

impl<W1: Widget, W2: Widget> IfElse<W1, W2> {
    /// Creates a two-branch conditional widget from `Entity` or `SignalId<bool>`.
    pub fn new(condition: impl Into<Entity>, true_widget: W1, false_widget: W2) -> Self {
        Self {
            condition: condition.into(),
            true_widget,
            false_widget,
        }
    }

    /// Creates an [`IfElse`] from a 2-element `vut!` tuple list.
    pub fn from_tuple(
        condition: impl Into<Entity>,
        list: crate::widget::Cons<W1, crate::widget::Cons<W2, crate::widget::Nil>>,
    ) -> Self {
        Self::new(condition, list.0, list.1.0)
    }
}

impl<W1: Widget, W2: Widget> Widget for IfElse<W1, W2> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((Node::default(), Name::new("IfElseContainer")));
        let container = cmd.id();
        let condition_entity = self.condition;

        let mut branch_ids = None;

        cmd.with_children(|p| {
            let true_id = self.true_widget.spawn(p, env);
            let false_id = self.false_widget.spawn(p, env);
            branch_ids = Some((true_id, false_id));

            crate::signals::SignalCommandsExt::observe_signal_scoped(
                &mut p.commands(),
                condition_entity,
                container,
                move |trigger: On<'_, '_, OnChange<bool>>, mut query: Query<'_, '_, &mut Node>| {
                    let is_true = trigger.new_value;
                    if let Ok(mut true_node) = query.get_mut(true_id) {
                        true_node.display = if is_true {
                            Display::Flex
                        } else {
                            Display::None
                        };
                    }
                    if let Ok(mut false_node) = query.get_mut(false_id) {
                        false_node.display = if is_true {
                            Display::None
                        } else {
                            Display::Flex
                        };
                    }
                },
            );
        });

        if let Some((true_id, false_id)) = branch_ids {
            cmd.insert(ConditionalBranch {
                condition_entity,
                true_child: true_id,
                false_child: Some(false_id),
            });
        } else {
            tracing::warn!("IfElse container {container:?} failed to spawn branch children");
        }

        container
    }
}

/// Renders `widget` directly when `condition` is `true` with **zero** extra wrapper entities and
/// **zero** 1-frame layout flash (toggles `Node::display` directly before `UiSystems::Layout`).
#[derive(Debug)]
pub struct If<W: Widget> {
    condition: Entity,
    widget: W,
}

impl<W: Widget> If<W> {
    /// Creates a zero-wrapper single-branch conditional widget from `Entity` or `SignalId<bool>`.
    pub fn new(condition: impl Into<Entity>, widget: W) -> Self {
        Self {
            condition: condition.into(),
            widget,
        }
    }

    /// Creates an [`If`] from a 1-element `vut!` tuple list.
    pub fn from_tuple(
        condition: impl Into<Entity>,
        list: crate::widget::Cons<W, crate::widget::Nil>,
    ) -> Self {
        Self::new(condition, list.0)
    }
}

impl<W: Widget> Widget for If<W> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let target_id = self.widget.spawn(parent, env);
        let condition_entity = self.condition;
        parent
            .commands()
            .entity(target_id)
            .insert(ConditionalVisibility { condition_entity });
        crate::signals::SignalCommandsExt::observe_signal_scoped(
            &mut parent.commands(),
            condition_entity,
            target_id,
            move |trigger: On<'_, '_, OnChange<bool>>, mut query: Query<'_, '_, &mut Node>| {
                if let Ok(mut node) = query.get_mut(target_id) {
                    let target_display = if trigger.new_value {
                        Display::Flex
                    } else {
                        Display::None
                    };
                    if node.as_ref().display != target_display {
                        node.display = target_display;
                    }
                }
            },
        );
        target_id
    }
}

fn sync_initial_conditionals(
    query: Query<'_, '_, &ConditionalBranch, Added<ConditionalBranch>>,
    sig_query: Query<'_, '_, &Signal<bool>>,
    mut node_query: Query<'_, '_, &mut Node>,
) {
    for branch in query.iter() {
        if let Ok(sig) = sig_query.get(branch.condition_entity) {
            let is_true = sig.value;
            if let Ok(mut true_node) = node_query.get_mut(branch.true_child) {
                true_node.display = if is_true {
                    Display::Flex
                } else {
                    Display::None
                };
            }
            if let Some(false_child) = branch.false_child
                && let Ok(mut false_node) = node_query.get_mut(false_child)
            {
                false_node.display = if is_true {
                    Display::None
                } else {
                    Display::Flex
                };
            }
        }
    }
}

fn sync_initial_conditional_visibility(
    query: Query<'_, '_, (Entity, &ConditionalVisibility), Added<ConditionalVisibility>>,
    sig_query: Query<'_, '_, &Signal<bool>>,
    mut node_query: Query<'_, '_, &mut Node>,
) {
    for (entity, cond) in &query {
        if let Ok(sig) = sig_query.get(cond.condition_entity)
            && let Ok(mut node) = node_query.get_mut(entity)
        {
            let target_display = if sig.value {
                Display::Flex
            } else {
                Display::None
            };
            if node.as_ref().display != target_display {
                node.display = target_display;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{builder::Label, signals::SignalWorldExt};

    #[test]
    fn if_spawns_zero_wrapper_entities_and_hides_before_layout_on_frame_zero() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, VutConditionalsPlugin));

        let visible_sig = app.world_mut().spawn_signal(false);
        let env = VutEnvironment::new();
        let root = app.world_mut().spawn(Node::default()).id();
        let mut spawned = Entity::PLACEHOLDER;

        app.world_mut().commands().entity(root).with_children(|p| {
            spawned = If::new(visible_sig, Label::new("Alert")).spawn(p, &env);
        });
        app.update();

        // Direct child of root (no IfElseContainer or NilWidget wrapper entities!)
        assert_eq!(
            app.world()
                .get::<Children>(root)
                .expect("root children")
                .len(),
            1
        );
        assert!(app.world().get::<Text>(spawned).is_some());
        assert_eq!(
            app.world().get::<Node>(spawned).expect("node").display,
            Display::None
        );
    }
}
