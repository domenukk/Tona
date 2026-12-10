//! Generic, type-safe drag & drop framework for VUT widgets.
//!
//! Provides [`DraggableSource`] and [`DropTarget`] components with typed
//! payloads, along with [`OnDrop`] and `OnDragCancelled` events. A ghost
//! visual follows the pointer during an active drag.

use core::marker::PhantomData;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};

use crate::{environment::VutEnvironment, widget::Widget};

fn despawn_recursive(
    entity: Entity,
    commands: &mut Commands<'_, '_>,
    children_query: &Query<'_, '_, &Children>,
) {
    if let Ok(children) = children_query.get(entity) {
        for child in children {
            despawn_recursive(*child, commands, children_query);
        }
    }
    commands.entity(entity).try_despawn();
}

// Components

/// Marks an entity as a draggable source with a typed payload.
///
/// When the entity is dragged onto a matching [`DropTarget<T>`] an [`OnDrop<T>`]
/// event is fired. If the drag ends without landing on a valid target,
/// `OnDragCancelled<T>` is emitted instead.
#[derive(Component, Debug)]
pub struct DraggableSource<T: Send + Sync + 'static> {
    /// Payload.
    pub payload: T,
}

impl<T: Send + Sync + 'static> DraggableSource<T> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new(payload: T) -> Self {
        Self { payload }
    }
}

/// Marks an entity as a valid drop target for a specific payload type.
#[derive(Component, Debug)]
#[require(crate::bounds::CachedLogicalBounds)]
pub struct DropTarget<T: Send + Sync + 'static> {
    marker: PhantomData<T>,
}

impl<T: Send + Sync + 'static> DropTarget<T> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            marker: PhantomData,
        }
    }
}

impl<T: Send + Sync + 'static> Default for DropTarget<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Audio clip payload component.
#[derive(Debug, Clone, Reflect)]
pub struct AudioClipPayload {
    /// File path.
    pub file_path: String,
    /// Start beat.
    pub start_beat: f64,
    /// Duration beats.
    pub duration_beats: f64,
}

// Events

/// Fired when a draggable is dropped onto a valid [`DropTarget`].
#[derive(bevy::prelude::EntityEvent, Debug, Clone)]
pub struct OnDrop<T: Send + Sync + 'static> {
    /// Payload.
    pub payload: T,
    /// Source entity.
    pub source_entity: Entity,
    /// Entity.
    pub entity: Entity,
    /// Position.
    pub position: Vec2,
}

/// Fired when a drag fails (not dropped on a valid target).
#[derive(bevy::prelude::EntityEvent, Debug, Clone)]
pub struct OnDragFailed<T: Send + Sync + 'static> {
    /// Payload.
    pub payload: T,
    /// Entity.
    pub entity: Entity,
}

// Internal state

/// Internal state tracking an active drag operation.
#[derive(Component, Debug)]
pub struct ActiveDrag {
    /// Source entity.
    pub source_entity: Entity,
    /// Ghost entity.
    pub ghost_entity: Option<Entity>,
    /// Start position.
    pub start_position: Vec2,
}

/// Marker for the ghost visual that follows the pointer during drag.
#[derive(Component, Debug)]
pub struct DragGhost;

/// Configuration for drag behavior. Attach alongside a [`DraggableSource`] to
/// customise dead-zone, ghost visibility, and ghost opacity.
#[derive(Component, Debug, Clone)]
pub struct DragConfig {
    /// Minimum distance (in logical pixels) before drag initiates.
    pub dead_zone: f32,
    /// Whether to show a ghost visual during the drag.
    pub show_ghost: bool,
    /// Ghost opacity (`0.0` – `1.0`).
    pub ghost_opacity: f32,
}

impl Default for DragConfig {
    fn default() -> Self {
        Self {
            dead_zone: 5.0,
            show_ghost: true,
            ghost_opacity: 0.6,
        }
    }
}

/// Marker indicating this entity is currently being dragged.
#[derive(Component, Debug)]
pub struct Dragging;

/// Marker indicating a drop target is currently being hovered during a drag.
#[derive(Component, Debug)]
pub struct DragOver;

/// Marker to indicate a draggable was successfully dropped on a valid target.
#[derive(Component, Debug)]
pub struct DroppedOnTarget;

// Plugin

/// Component attached to ghosts that should be despawned after their snap-back animation completes.
#[derive(Component, Debug)]
pub struct DespawnAfterAnimation;

/// Plugin for the drag & drop system.
///
/// Registers generic drag systems using Bevy observers on individual entities
/// rather than global systems, matching VUT's existing pattern.
#[derive(Debug)]
pub struct VutDragDropPlugin;

impl Plugin for VutDragDropPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            despawn_after_animation.run_if(any_with_component::<DespawnAfterAnimation>),
        );
    }
}

fn despawn_after_animation(
    mut commands: Commands<'_, '_>,
    query: Query<
        '_,
        '_,
        Entity,
        (
            With<DespawnAfterAnimation>,
            Without<crate::animations::AnimationTracks>,
        ),
    >,
    children_query: Query<'_, '_, &Children>,
) {
    for entity in &query {
        despawn_recursive(entity, &mut commands, &children_query);
    }
}

// Widget extension trait

/// Wrapper widget rendering a [`DraggableSource`].
#[derive(Debug)]
pub struct DraggableWidget<W, T: Clone + Send + Sync + 'static> {
    /// Widget.
    pub widget: W,
    /// Payload.
    pub payload: T,
}

impl<W: Widget, T: Clone + Send + Sync + 'static> Widget for DraggableWidget<W, T> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let entity = self.widget.spawn(parent, env);
        let mut commands = parent.commands();
        let mut entity_commands = commands.entity(entity);
        make_entity_draggable(&mut entity_commands, self.payload);
        entity
    }
}

/// Wrapper widget rendering a [`DropTarget`].
#[derive(Debug)]
pub struct DropTargetWidget<W, T: Send + Sync + 'static> {
    /// Widget.
    pub widget: W,
    /// Marker.
    pub marker: PhantomData<T>,
}

impl<W: Widget, T: Clone + Send + Sync + 'static> Widget for DropTargetWidget<W, T> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let entity = self.widget.spawn(parent, env);
        parent
            .commands()
            .entity(entity)
            .insert(DropTarget::<T>::new())
            .observe(
                |trigger: On<'_, '_, PointerDragEnter>,
                 mut commands: Commands<'_, '_>,
                 sources: Query<'_, '_, &DraggableSource<T>>| {
                    if sources.contains(trigger.event().dragged) {
                        commands.entity(trigger.entity).insert(DragOver);
                    }
                },
            )
            .observe(
                |trigger: On<'_, '_, PointerDragLeave>,
                 mut commands: Commands<'_, '_>,
                 sources: Query<'_, '_, &DraggableSource<T>>| {
                    if sources.contains(trigger.event().dragged) {
                        commands.entity(trigger.entity).remove::<DragOver>();
                    }
                },
            )
            .observe(
                |trigger: On<'_, '_, OnDrop<T>>, mut commands: Commands<'_, '_>| {
                    commands.entity(trigger.entity).remove::<DragOver>();
                },
            );
        entity
    }
}

/// Extension trait adding drag & drop capabilities to any VUT widget.
pub trait DragDropExt: Widget + Sized {
    /// Makes this widget draggable with a typed payload.
    ///
    /// The payload is cloned into a [`DraggableSource<T>`] component and a
    /// default [`DragConfig`] is attached.
    #[must_use]
    fn draggable<T: Clone + Send + Sync + 'static>(self, payload: T) -> DraggableWidget<Self, T> {
        DraggableWidget {
            widget: self,
            payload,
        }
    }

    /// Makes this widget a drop target for a specific payload type.
    #[must_use]
    fn drop_target<T: Clone + Send + Sync + 'static>(self) -> DropTargetWidget<Self, T> {
        DropTargetWidget {
            widget: self,
            marker: PhantomData,
        }
    }
}

// Blanket implementation — every Widget gets this for free.
impl<W: Widget> DragDropExt for W {}

impl<W: crate::style::HasModifier, T: Clone + Send + Sync + 'static> crate::style::HasModifier
    for DraggableWidget<W, T>
{
    fn modifier_mut(&mut self) -> &mut crate::style::Modifier {
        self.widget.modifier_mut()
    }
}

impl<W: crate::style::HasModifier, T: Send + Sync + 'static> crate::style::HasModifier
    for DropTargetWidget<W, T>
{
    fn modifier_mut(&mut self) -> &mut crate::style::Modifier {
        self.widget.modifier_mut()
    }
}

// Convenience: manual drag setup via observers

/// Spawns a ghost entity under an overlay parent for visual drag feedback.
///
/// Call this from your own `PointerDragStart` observer if you need a custom
/// ghost. Returns the spawned ghost [`Entity`].
pub fn spawn_drag_ghost(
    commands: &mut Commands<'_, '_>,
    position: Vec2,
    size: Vec2,
    opacity: f32,
) -> Entity {
    commands
        .spawn((
            DragGhost,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(position.x),
                top: Val::Px(position.y),
                width: Val::Px(size.x),
                height: Val::Px(size.y),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.4, 0.6, 1.0, opacity)),
            ZIndex(crate::portal::Z_DRAG_GHOST),
            Pickable::IGNORE,
            Name::new("DragGhost"),
        ))
        .id()
}

/// Updates the position of an existing drag ghost entity to follow the pointer.
pub const fn update_drag_ghost_position(node: &mut Node, position: Vec2) {
    node.left = Val::Px(position.x);
    node.top = Val::Px(position.y);
}

const DEFAULT_DRAG_GHOST_SIZE: Vec2 = Vec2::new(100.0, 50.0);

type DraggableStartQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static DragConfig,
        Option<&'static ComputedNode>,
        Option<&'static UiGlobalTransform>,
        Option<&'static GlobalTransform>,
    ),
>;

fn on_draggable_start(
    mut trigger: On<'_, '_, PointerDragStart>,
    mut commands: Commands<'_, '_>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    query: DraggableStartQuery<'_, '_>,
    root_query: Query<'_, '_, Entity, With<crate::portal::OverlayRoot>>,
    mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
) {
    if !crate::touch::claim_touch_drag(trigger.pointer.id, trigger.entity, arena.as_deref_mut()) {
        return;
    }
    trigger.propagate(false);
    if let Ok((config, computed_opt, ugt_opt, gt_opt)) = query.get(trigger.entity) {
        let (position, size) = computed_opt
            .zip(ugt_opt)
            .and_then(|(c, ugt)| crate::touch::logical_node_rect(c, ugt))
            .unwrap_or_else(|| {
                let fallback_pos = gt_opt.map_or(Vec2::ZERO, |gt| gt.translation().truncate());
                (fallback_pos, DEFAULT_DRAG_GHOST_SIZE)
            });
        let ghost_entity = if config.show_ghost {
            let ghost = spawn_drag_ghost(&mut commands, position, size, config.ghost_opacity);
            if let Some(root) = root_query.iter().next() {
                commands.entity(root).add_child(ghost);
            }
            Some(ghost)
        } else {
            None
        };
        if let Some(ref mut hw) = haptics {
            hw.write(crate::touch::HapticRequest(
                vut_core::HapticEvent::LightImpact,
            ));
        }
        commands.entity(trigger.entity).insert(ActiveDrag {
            source_entity: trigger.entity,
            ghost_entity,
            start_position: position,
        });
        commands.entity(trigger.entity).insert(Dragging);
        commands.entity(trigger.entity).remove::<DroppedOnTarget>();
    }
}

fn on_draggable_move(
    mut trigger: On<'_, '_, PointerDrag>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    mut ghosts: Query<'_, '_, &mut Node, With<DragGhost>>,
    query: Query<'_, '_, &ActiveDrag>,
) {
    if !crate::touch::claim_touch_drag(trigger.pointer.id, trigger.entity, arena.as_deref_mut()) {
        return;
    }
    trigger.propagate(false);
    if let Ok(active_drag) = query.get(trigger.entity)
        && let Some(ghost) = active_drag.ghost_entity
        && let Ok(mut node) = ghosts.get_mut(ghost)
    {
        update_drag_ghost_position(&mut node, trigger.pointer.position);
    }
}

type DropTargetHitQuery<'w, 's, T> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static crate::bounds::CachedLogicalBounds>,
        Option<&'static GlobalTransform>,
        Option<&'static UiGlobalTransform>,
        &'static ComputedNode,
        &'static Node,
    ),
    With<DropTarget<T>>,
>;

fn find_hit_drop_target<T: Send + Sync + 'static>(
    pointer_pos: Vec2,
    targets_query: &DropTargetHitQuery<'_, '_, T>,
) -> Option<Entity> {
    for (target_entity, cached, transform, ui_gt, comp_node, ui_node) in targets_query.iter() {
        if let Some(bounds) = cached
            && bounds.valid
        {
            if bounds.contains_point(pointer_pos) {
                return Some(target_entity);
            }
            continue;
        }
        let bounds = crate::bounds::CachedLogicalBounds::from_layout(comp_node, ui_gt, transform);
        if bounds.valid {
            if bounds.contains_point(pointer_pos) {
                return Some(target_entity);
            }
            continue;
        }
        if let Some(gt) = transform {
            let size = match (ui_node.width, ui_node.height) {
                (Val::Px(w), Val::Px(h)) => Vec2::new(w, h),
                _ => Vec2::ZERO,
            };
            let center = gt.translation().truncate();
            let half_size = size * 0.5;
            let min = center - half_size;
            let max = center + half_size;
            if pointer_pos.x >= min.x
                && pointer_pos.x <= max.x
                && pointer_pos.y >= min.y
                && pointer_pos.y <= max.y
            {
                return Some(target_entity);
            }
        }
    }
    None
}

fn animate_ghost_snap_back(
    ghost: Entity,
    start_position: Vec2,
    ghost_query: &Query<'_, '_, &Node>,
    children_query: &Query<'_, '_, &Children>,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok(node) = ghost_query.get(ghost) {
        let current_left = match node.left {
            Val::Px(x) => x,
            _ => 0.0,
        };
        let current_top = match node.top {
            Val::Px(y) => y,
            _ => 0.0,
        };

        let mut tracks =
            crate::animations::AnimationTracks::new(crate::animations::AnimationTrack::new(
                crate::animations::AnimationProperty::Left,
                current_left,
                start_position.x,
                0.3,
                crate::animations::EaseCurve::CubicOut,
            ));
        tracks.add(crate::animations::AnimationTrack::new(
            crate::animations::AnimationProperty::Top,
            current_top,
            start_position.y,
            0.3,
            crate::animations::EaseCurve::CubicOut,
        ));
        commands
            .entity(ghost)
            .insert((tracks, DespawnAfterAnimation));
    } else {
        despawn_recursive(ghost, commands, children_query);
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_draggable_end<T: Clone + Send + Sync + 'static>(
    trigger: On<'_, '_, PointerDragEnd>,
    mut commands: Commands<'_, '_>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    query: Query<'_, '_, (&ActiveDrag, &DraggableSource<T>)>,
    ghost_query: Query<'_, '_, &Node>,
    children_query: Query<'_, '_, &Children>,
    targets_query: DropTargetHitQuery<'_, '_, T>,
) {
    if let Some(a) = arena.as_deref_mut() {
        a.release_owner(trigger.entity);
    }
    let Ok((active, source)) = query.get(trigger.entity) else {
        return;
    };
    let pointer_pos = trigger.pointer.position;
    let source_entity = trigger.entity;
    let hit_target = find_hit_drop_target(pointer_pos, &targets_query);

    if let Some(ghost) = active.ghost_entity {
        if let Some(target) = hit_target {
            commands.entity(target).trigger(move |id| OnDrop {
                payload: source.payload.clone(),
                source_entity,
                entity: id,
                position: pointer_pos,
            });
            commands.entity(source_entity).insert(DroppedOnTarget);
            despawn_recursive(ghost, &mut commands, &children_query);
        } else {
            commands.trigger(OnDragFailed {
                payload: source.payload.clone(),
                entity: trigger.entity,
            });
            animate_ghost_snap_back(
                ghost,
                active.start_position,
                &ghost_query,
                &children_query,
                &mut commands,
            );
        }
    }
    commands.entity(trigger.entity).remove::<ActiveDrag>();
    commands.entity(trigger.entity).remove::<Dragging>();
}

/// Makes an entity draggable with a typed payload by attaching required components and observers.
pub fn make_entity_draggable<T: Clone + Send + Sync + 'static>(
    commands: &mut EntityCommands<'_>,
    payload: T,
) {
    commands
        .insert(DraggableSource::new(payload))
        .insert(DragConfig::default())
        .observe(on_draggable_start)
        .observe(on_draggable_move)
        .observe(on_draggable_end::<T>);
}

/// Makes an entity a drop target for a specific payload type by attaching required components and observers.
pub fn make_entity_drop_target<T: Clone + Send + Sync + 'static>(
    commands: &mut EntityCommands<'_>,
) {
    commands
        .insert(DropTarget::<T>::new())
        .observe(
            |trigger: On<'_, '_, PointerDragEnter>,
             mut commands: Commands<'_, '_>,
             sources: Query<'_, '_, &DraggableSource<T>>| {
                if sources.contains(trigger.event().dragged) {
                    commands.entity(trigger.entity).insert(DragOver);
                }
            },
        )
        .observe(
            |trigger: On<'_, '_, PointerDragLeave>,
             mut commands: Commands<'_, '_>,
             sources: Query<'_, '_, &DraggableSource<T>>| {
                if sources.contains(trigger.event().dragged) {
                    commands.entity(trigger.entity).remove::<DragOver>();
                }
            },
        )
        .observe(
            |trigger: On<'_, '_, OnDrop<T>>, mut commands: Commands<'_, '_>| {
                commands.entity(trigger.entity).remove::<DragOver>();
            },
        );
}
