//! Portal & overlay system for rendering widgets above parent clipping bounds.
//!
//! This module provides the infrastructure for tooltips, context menus, dropdowns,
//! modals, and toasts. A portal entity lives under the [`OverlayRoot`] while its
//! logical anchor stays in the normal flex tree, allowing content to escape overflow
//! clipping.

mod overlays;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
pub use overlays::{
    ContextMenu, DropdownSelect, Modal, ModalBackdrop, ModalContent, Toast, ToastTimer, Tooltip,
};

use crate::{
    environment::VutEnvironment,
    widget::{Widget, WidgetTuple},
};

/// Z-index for drag ghost visuals (just below overlay root).
pub const Z_DRAG_GHOST: i32 = 999;
/// Z-index for the overlay root and default portal content.
pub const Z_OVERLAY_ROOT: i32 = 1000;
/// Z-index for tooltip portals.
pub const Z_TOOLTIP: i32 = 2000;
/// Z-index for context-menu portals.
pub const Z_CONTEXT_MENU: i32 = 2500;
/// Z-index for dropdown-select portals.
pub const Z_DROPDOWN: i32 = 3000;
/// Z-index for modal backdrop portals.
pub const Z_MODAL: i32 = 4000;
/// Z-index for toast notification portals.
pub const Z_TOAST: i32 = 5000;

const PERCENT_SCALE: f32 = 100.0;
const VIEWPORT_EDGE_MARGIN_PX: f32 = 6.0;

/// Optional target camera attached to [`OverlayRoot`] (and inherited by all portals, modals,
/// dropdowns, tooltips, toasts, and focus highlights).
///
/// Essential for multi-camera 3D games, offscreen headless `Vulkan` captures, and diegetic
/// 3D UI screens (such as a handheld smartphone rendering its OS to a `RenderTarget::Image`).
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct OverlayCameraTarget(pub Option<Entity>);

/// Optional explicit logical viewport size (in pixels) used to clamp floating portals when
/// running headless or rendering into an offscreen [`OverlayCameraTarget`].
///
/// When `None`, portal clamping falls back to `PrimaryWindow` logical dimensions if present.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct OverlayViewportBounds(pub Option<Vec2>);

/// Root entity for all portal content.
///
/// Spawned at startup by [`VutPortalPlugin`]. Has absolute positioning, full
/// viewport size, and a high z-index so that all portal children render above
/// the normal UI tree.
#[derive(Component, Debug)]
pub struct OverlayRoot;

/// Defines how a portal positions itself relative to its anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PortalAnchor {
    /// Portal follows the global position of its logical parent entity.
    /// Inner component value.
    FollowParent {
        /// Logical pixel offset from the anchor's bottom-left corner.
        offset: Vec2,
    },
    /// Portal is at fixed screen coordinates.
    /// Inner component value.
    Fixed {
        /// Fixed logical viewport coordinates `(left, top)`.
        position: Vec2,
    },
    /// Portal is centered on screen.
    Centered,
}

/// Marker component on the logical anchor entity (stays in the flex tree).
/// Stores the [`Entity`] of the portal visual and the desired anchor mode.
#[derive(Component, Debug)]
pub struct PortalAnchorMarker {
    /// Portal entity.
    pub portal_entity: Entity,
    /// Anchor.
    pub anchor: PortalAnchor,
}

/// Marker component on the visual portal entity (lives under [`OverlayRoot`]).
/// Back-references the anchor so systems can correlate the two.
#[derive(Component, Debug)]
pub struct PortalContent {
    /// Anchor entity.
    pub anchor_entity: Entity,
}

/// Plugin that sets up the overlay root and portal position-sync system.
#[derive(Debug)]
pub struct VutPortalPlugin;

impl Plugin for VutPortalPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OverlayCameraTarget>();
        app.init_resource::<OverlayViewportBounds>();
        app.add_systems(Startup, setup_overlay_root);
        app.add_observer(on_portal_anchor_removed);
        app.add_systems(
            PostUpdate,
            (
                sync_overlay_camera_target.run_if(should_sync_overlay_camera),
                cleanup_orphaned_portals.run_if(any_with_component::<PortalContent>),
                attach_portals_to_root.run_if(any_with_component::<PortalContent>),
                sync_portal_positions.run_if(any_with_component::<PortalAnchorMarker>),
                handle_toast_timers.run_if(any_with_component::<ToastTimer>),
            )
                .chain()
                .after(bevy::ui::ui_layout_system),
        );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn should_sync_overlay_camera(
    target: Option<Res<'_, OverlayCameraTarget>>,
    added_roots: Query<'_, '_, (), Added<OverlayRoot>>,
) -> bool {
    target.as_ref().is_some_and(DetectChanges::is_changed) || !added_roots.is_empty()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn sync_overlay_camera_target(
    target: Option<Res<'_, OverlayCameraTarget>>,
    added_roots: Query<'_, '_, (), Added<OverlayRoot>>,
    roots: Query<'_, '_, (Entity, Option<&UiTargetCamera>), With<OverlayRoot>>,
    mut commands: Commands<'_, '_>,
) {
    let target_changed = target.as_ref().is_some_and(DetectChanges::is_changed);
    if !target_changed && added_roots.is_empty() {
        return;
    }
    let desired = target.as_deref().and_then(|t| t.0);
    for (root_entity, existing) in &roots {
        let current = existing.map(|c| c.0);
        if current == desired {
            continue;
        }
        match desired {
            Some(cam) => {
                commands.entity(root_entity).try_insert(UiTargetCamera(cam));
            }
            None => {
                commands.entity(root_entity).try_remove::<UiTargetCamera>();
            }
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_portal_anchor_removed(
    trigger: On<'_, '_, Remove<PortalAnchorMarker>>,
    anchors: Query<'_, '_, &PortalAnchorMarker>,
    mut commands: Commands<'_, '_>,
) {
    if let Ok(marker) = anchors.get(trigger.entity) {
        commands.entity(marker.portal_entity).try_despawn();
    }
}

fn cleanup_orphaned_portals(
    mut commands: Commands<'_, '_>,
    mut removed_anchors: RemovedComponents<'_, '_, PortalAnchorMarker>,
    added_portals: Query<'_, '_, (), Added<PortalContent>>,
    anchors: Query<'_, '_, (), With<PortalAnchorMarker>>,
    portals: Query<'_, '_, (Entity, &PortalContent)>,
) {
    if removed_anchors.read().count() == 0 && added_portals.is_empty() {
        return;
    }
    for (portal_entity, content) in &portals {
        if !anchors.contains(content.anchor_entity) {
            commands.entity(portal_entity).try_despawn();
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn setup_overlay_root(
    mut commands: Commands<'_, '_>,
    target: Option<Res<'_, OverlayCameraTarget>>,
) {
    let mut cmd = commands.spawn((
        OverlayRoot,
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(PERCENT_SCALE),
            height: Val::Percent(PERCENT_SCALE),
            ..default()
        },
        ZIndex(Z_OVERLAY_ROOT),
        Pickable::IGNORE,
        Name::new("OverlayRoot"),
    ));
    if let Some(cam) = target.as_deref().and_then(|t| t.0) {
        cmd.insert(UiTargetCamera(cam));
    }
}

fn attach_portals_to_root(
    mut commands: Commands<'_, '_>,
    root: Query<'_, '_, Entity, With<OverlayRoot>>,
    portals: Query<'_, '_, Entity, Added<PortalContent>>,
) {
    if let Some(root_entity) = root.iter().next() {
        for portal_entity in portals.iter() {
            commands.entity(root_entity).add_child(portal_entity);
        }
    }
}

#[inline]
const fn safe_inverse_scale_factor(computed: &ComputedNode) -> f32 {
    let inv = computed.inverse_scale_factor();
    if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    }
}

#[inline]
const fn sanitize_vec2(v: Vec2) -> Vec2 {
    Vec2::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
    )
}

type PortalAnchorSyncQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static PortalAnchorMarker,
        Option<&'static GlobalTransform>,
        Option<&'static UiGlobalTransform>,
        &'static ComputedNode,
    ),
>;

#[inline]
fn clamp_portal_origin(raw: Vec2, portal_size: Vec2, viewport: Option<Vec2>) -> Vec2 {
    let Some(vp) =
        viewport.filter(|v| v.x.is_finite() && v.y.is_finite() && v.x > 0.0 && v.y > 0.0)
    else {
        return raw;
    };
    let margin_x = VIEWPORT_EDGE_MARGIN_PX.min(vp.x * 0.25);
    let margin_y = VIEWPORT_EDGE_MARGIN_PX.min(vp.y * 0.25);
    let max_x = (vp.x - portal_size.x.max(0.0) - margin_x).max(margin_x);
    let max_y = (vp.y - portal_size.y.max(0.0) - margin_y).max(margin_y);
    Vec2::new(raw.x.clamp(margin_x, max_x), raw.y.clamp(margin_y, max_y))
}

fn resolve_ancestor_world_transform(
    anchor_ent: Entity,
    parents: &Query<'_, '_, &ChildOf>,
    ancestor_gt: &Query<'_, '_, &GlobalTransform>,
) -> Option<GlobalTransform> {
    let mut cur = parents.get(anchor_ent).map_or(None, |p| Some(p.0));
    let mut hops: u8 = 0;
    while let Some(a) = cur {
        if let Ok(gt) = ancestor_gt.get(a)
            && *gt != GlobalTransform::IDENTITY
        {
            return Some(*gt);
        }
        hops = hops.saturating_add(1);
        if hops > 16 {
            break;
        }
        cur = parents.get(a).map_or(None, |p| Some(p.0));
    }
    None
}

fn apply_fixed_portal_position(position: Vec2, portal_node: &mut Mut<'_, Node>) {
    let safe_pos = sanitize_vec2(position);
    let next_left = Val::Px(safe_pos.x);
    let next_top = Val::Px(safe_pos.y);
    let update_left =
        matches!(portal_node.as_ref().right, Val::Auto) && portal_node.as_ref().left != next_left;
    let update_top =
        matches!(portal_node.as_ref().bottom, Val::Auto) && portal_node.as_ref().top != next_top;
    if update_left || update_top {
        let node_mut = portal_node.as_mut();
        if update_left {
            node_mut.left = next_left;
        }
        if update_top {
            node_mut.top = next_top;
        }
    }
}

fn apply_centered_portal_position(portal_node: &mut Mut<'_, Node>) {
    let centered_margin = UiRect::all(Val::Auto);
    let node_ref = portal_node.as_ref();
    if !matches!(node_ref.left, Val::Auto)
        || !matches!(node_ref.right, Val::Auto)
        || !matches!(node_ref.top, Val::Auto)
        || !matches!(node_ref.bottom, Val::Auto)
        || node_ref.margin != centered_margin
    {
        let node_mut = portal_node.as_mut();
        node_mut.left = Val::Auto;
        node_mut.right = Val::Auto;
        node_mut.top = Val::Auto;
        node_mut.bottom = Val::Auto;
        node_mut.margin = centered_margin;
    }
}

type PortalDirtyFilter = Or<(
    Added<PortalAnchorMarker>,
    Changed<PortalAnchorMarker>,
    Changed<GlobalTransform>,
    Changed<UiGlobalTransform>,
    Changed<ComputedNode>,
)>;

type DirtyPortalContentFilter = (
    With<PortalContent>,
    Or<(Added<PortalContent>, Changed<ComputedNode>)>,
);

#[derive(bevy::ecs::system::SystemParam)]
struct PortalDirtyProbes<'w, 's> {
    anchors: Query<'w, 's, (), PortalDirtyFilter>,
    portals: Query<'w, 's, (), DirtyPortalContentFilter>,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn sync_portal_positions(
    anchors: PortalAnchorSyncQuery<'_, '_>,
    dirty: PortalDirtyProbes<'_, '_>,
    parents: Query<'_, '_, &ChildOf>,
    ancestor_gt: Query<'_, '_, &GlobalTransform>,
    mut portals: Query<'_, '_, (&mut Node, Option<&ComputedNode>), With<PortalContent>>,
    explicit_bounds: Option<Res<'_, OverlayViewportBounds>>,
    windows: Query<'_, '_, Ref<'_, Window>, With<bevy::window::PrimaryWindow>>,
) {
    if anchors.is_empty() {
        return;
    }
    let bounds_dirty = explicit_bounds
        .as_ref()
        .is_some_and(DetectChanges::is_changed)
        || windows.iter().any(|w| w.is_changed());
    if !bounds_dirty && dirty.anchors.is_empty() && dirty.portals.is_empty() {
        return;
    }
    let viewport = explicit_bounds.as_deref().and_then(|b| b.0).or_else(|| {
        windows
            .iter()
            .next()
            .map(|w| Vec2::new(w.width(), w.height()))
    });

    for (anchor_ent, marker, transform, ui_transform, computed) in anchors.iter() {
        let Ok((mut portal_node, portal_computed)) = portals.get_mut(marker.portal_entity) else {
            continue;
        };
        match marker.anchor {
            PortalAnchor::FollowParent { offset } => {
                let inv_scale = safe_inverse_scale_factor(computed);
                let logical_size = sanitize_vec2(computed.size() * inv_scale);
                let safe_offset = sanitize_vec2(offset);
                let world_tf = transform.copied().or_else(|| {
                    resolve_ancestor_world_transform(anchor_ent, &parents, &ancestor_gt)
                });
                let is_ui_space = world_tf.is_none_or(|gt| gt == GlobalTransform::IDENTITY);
                let center = if is_ui_space {
                    ui_transform.map_or(Vec2::ZERO, |ut| sanitize_vec2(ut.translation * inv_scale))
                } else if let Some(gt) = world_tf {
                    sanitize_vec2(gt.translation().truncate())
                } else {
                    Vec2::ZERO
                };
                let top_left = center - logical_size * 0.5;
                let raw_origin = Vec2::new(
                    top_left.x + safe_offset.x,
                    top_left.y + safe_offset.y + logical_size.y,
                );
                let portal_logical_size = portal_computed.map_or(Vec2::ZERO, |pc| {
                    sanitize_vec2(pc.size() * safe_inverse_scale_factor(pc))
                });
                let clamped = if is_ui_space && portal_logical_size.x > 0.0 && viewport.is_some() {
                    clamp_portal_origin(raw_origin, portal_logical_size, viewport)
                } else {
                    raw_origin
                };
                let next_left = Val::Px(clamped.x);
                let next_top = Val::Px(clamped.y);
                let node_ref = portal_node.as_ref();
                if node_ref.left != next_left || node_ref.top != next_top {
                    let node_mut = portal_node.as_mut();
                    node_mut.left = next_left;
                    node_mut.top = next_top;
                }
            }
            PortalAnchor::Fixed { position } => {
                apply_fixed_portal_position(position, &mut portal_node);
            }
            PortalAnchor::Centered => {
                apply_centered_portal_position(&mut portal_node);
            }
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn handle_toast_timers(
    mut commands: Commands<'_, '_>,
    time: Res<'_, Time>,
    mut q: Query<'_, '_, (Entity, &mut ToastTimer, Option<&PortalContent>)>,
) {
    for (entity, mut timer, content) in &mut q {
        if timer.timer.tick(time.delta()).just_finished() {
            commands.entity(entity).try_despawn();
            if let Some(c) = content {
                commands.entity(c.anchor_entity).try_despawn();
            }
        }
    }
}

/// Portal component.
#[derive(Debug)]
pub struct Portal<C: WidgetTuple> {
    /// Anchor.
    pub anchor: PortalAnchor,
    /// Children.
    pub children: C,
}

impl Portal<()> {
    /// Creates a new instance.
    #[must_use]
    pub const fn new(anchor: PortalAnchor) -> Self {
        Self {
            anchor,
            children: (),
        }
    }
}

impl<C: WidgetTuple> Portal<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> Portal<C2> {
        Portal {
            anchor: self.anchor,
            children,
        }
    }
}

impl<C: WidgetTuple> Widget for Portal<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let anchor_entity = parent
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(PERCENT_SCALE),
                    height: Val::Percent(PERCENT_SCALE),
                    ..default()
                },
                Name::new("PortalAnchor"),
            ))
            .id();

        let portal_entity = parent
            .commands()
            .spawn((
                PortalContent { anchor_entity },
                Node {
                    position_type: PositionType::Absolute,
                    display: Display::Flex,
                    ..default()
                },
                ZIndex(Z_OVERLAY_ROOT),
                Name::new("PortalContent"),
            ))
            .with_children(|portal| {
                self.children.spawn_all(portal, env);
            })
            .id();

        parent
            .commands()
            .entity(anchor_entity)
            .insert(PortalAnchorMarker {
                portal_entity,
                anchor: self.anchor,
            });

        anchor_entity
    }
}

/// Result of [`PortalBuilder::spawn`], providing access to both the anchor and
/// portal content entities for further customization (observers, extra components, etc.).
#[derive(Debug)]
pub struct PortalSpawned {
    /// The logical anchor entity that stays in the flex tree.
    pub anchor: Entity,
    /// The visual portal entity that will be reparented under [`OverlayRoot`].
    pub portal: Entity,
}

/// Builder that extracts the common anchor -> portal-content -> [`PortalAnchorMarker`]
/// wiring shared by all overlay types.
///
/// # Usage
///
/// ```
/// use bevy::prelude::*;
/// use vut::portal::{PortalAnchor, PortalBuilder};
/// # fn example(commands: &mut Commands) {
/// # commands.spawn_empty().with_children(|parent| {
/// let spawned = PortalBuilder::new("MyOverlay")
///     .anchor(PortalAnchor::FollowParent { offset: Vec2::ZERO })
///     .portal_node(Node {
///         display: Display::None,
///         ..default()
///     })
///     .portal_background(BackgroundColor(Color::BLACK))
///     .portal_z_index(ZIndex(2000))
///     .spawn(parent);
/// # });
/// # }
/// ```
#[derive(Debug)]
pub struct PortalBuilder {
    name: &'static str,
    anchor_mode: PortalAnchor,
    portal_node: Node,
    portal_background: Option<BackgroundColor>,
    portal_z_index: ZIndex,
    anchor_node: Node,
}

impl PortalBuilder {
    /// Creates a new builder with sensible defaults.
    #[must_use]
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            anchor_mode: PortalAnchor::FollowParent { offset: Vec2::ZERO },
            portal_node: Node {
                position_type: PositionType::Absolute,
                ..default()
            },
            portal_background: None,
            portal_z_index: ZIndex(Z_OVERLAY_ROOT),
            anchor_node: Node::default(),
        }
    }

    /// Sets the [`PortalAnchor`] mode.
    #[must_use]
    pub const fn anchor(mut self, anchor: PortalAnchor) -> Self {
        self.anchor_mode = anchor;
        self
    }

    /// Overrides the [`Node`] on the portal content entity.
    #[must_use]
    pub fn portal_node(mut self, node: Node) -> Self {
        self.portal_node = node;
        self
    }

    /// Sets a background color on the portal content entity.
    #[must_use]
    pub const fn portal_background(mut self, bg: BackgroundColor) -> Self {
        self.portal_background = Some(bg);
        self
    }

    /// Sets the z-index on the portal content entity.
    #[must_use]
    pub const fn portal_z_index(mut self, z: ZIndex) -> Self {
        self.portal_z_index = z;
        self
    }

    /// Overrides the [`Node`] on the anchor entity (default is `Node::default()`).
    #[must_use]
    pub fn anchor_node(mut self, node: Node) -> Self {
        self.anchor_node = node;
        self
    }

    /// Spawns the anchor and portal content entities, wires up [`PortalAnchorMarker`]
    /// and [`PortalContent`], and returns [`PortalSpawned`] for further customization.
    pub fn spawn(self, parent: &mut ChildSpawnerCommands<'_>) -> PortalSpawned {
        let anchor_name = alloc::format!("{}Anchor", self.name);

        let anchor = parent
            .spawn((self.anchor_node, Name::new(anchor_name)))
            .id();

        let portal_name = alloc::format!("{}Portal", self.name);
        let mut commands = parent.commands();
        let mut portal_cmd = commands.spawn((
            PortalContent {
                anchor_entity: anchor,
            },
            self.portal_node,
            self.portal_z_index,
            Name::new(portal_name),
        ));

        if let Some(bg) = self.portal_background {
            portal_cmd.insert(bg);
        }

        let portal = portal_cmd.id();

        parent.commands().entity(anchor).insert(PortalAnchorMarker {
            portal_entity: portal,
            anchor: self.anchor_mode,
        });

        PortalSpawned { anchor, portal }
    }

    /// Spawns the anchor and portal, populates portal children via a closure,
    /// and returns [`PortalSpawned`].
    pub fn spawn_with_children<F>(
        self,
        parent: &mut ChildSpawnerCommands<'_>,
        f: F,
    ) -> PortalSpawned
    where
        F: FnOnce(&mut ChildSpawnerCommands<'_>),
    {
        let spawned = self.spawn(parent);
        parent.commands().entity(spawned.portal).with_children(f);
        spawned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn despawning_portal_anchor_despawns_portal_content() {
        let mut app = App::new();
        app.add_observer(on_portal_anchor_removed);

        let anchor_entity = app.world_mut().spawn_empty().id();
        let portal_entity = app.world_mut().spawn(PortalContent { anchor_entity }).id();
        app.world_mut()
            .entity_mut(anchor_entity)
            .insert(PortalAnchorMarker {
                portal_entity,
                anchor: PortalAnchor::Centered,
            });

        assert!(app.world().get_entity(portal_entity).is_ok());
        app.world_mut().entity_mut(anchor_entity).despawn();
        app.world_mut().flush();
        assert!(app.world().get_entity(portal_entity).is_err());
    }

    #[test]
    fn sync_portal_positions_converts_hidpi_coords_and_skips_idle_writes() {
        let mut app = App::new();
        app.add_systems(Update, sync_portal_positions);

        let anchor = app.world_mut().spawn_empty().id();
        let portal = app
            .world_mut()
            .spawn((
                Node::default(),
                PortalContent {
                    anchor_entity: anchor,
                },
            ))
            .id();

        let computed = ComputedNode {
            size: Vec2::new(200.0, 80.0),
            inverse_scale_factor: 0.5,
            ..Default::default()
        };
        app.world_mut().entity_mut(anchor).insert((
            PortalAnchorMarker {
                portal_entity: portal,
                anchor: PortalAnchor::FollowParent {
                    offset: Vec2::new(4.0, 6.0),
                },
            },
            GlobalTransform::IDENTITY,
            UiGlobalTransform::from_xy(340.0, 200.0),
            computed,
        ));

        app.world_mut().run_schedule(Update);
        let node = app.world().get::<Node>(portal).unwrap();
        assert_eq!(node.left, Val::Px(124.0));
        assert_eq!(node.top, Val::Px(126.0));

        app.world_mut().clear_trackers();
        app.world_mut().run_schedule(Update);
        assert!(
            !app.world()
                .entity(portal)
                .get_ref::<Node>()
                .unwrap()
                .is_changed()
        );
    }
}
