use bevy::{
    ecs::system::SystemParam,
    input::mouse::{MouseMotion, MouseWheel},
    prelude::*,
    ui::ComputedNode,
};
use vut::Interaction;

use super::state::InteractionState;
use crate::ui::{
    editor::{GraphCamera, GraphEditorWorld},
    widgets::{
        Selected,
        node::{NodeHeader, NodeViewport},
        ports::Port,
    },
};

/// Query filter matching active modal overlays that block background graph zoom/pan.
#[cfg(feature = "std")]
pub type ModalOverlayFilter = Or<(
    With<crate::ui::library_browser::LibraryBrowserModal>,
    With<crate::ui::widgets::documentation_modal::DocumentationModal>,
    With<crate::ui::widgets::file_selector::FileSelectorModal>,
    With<crate::ui::top_panel::ExportSettingsModal>,
)>;

/// Query filter matching active modal overlays that block background graph zoom/pan.
#[cfg(not(feature = "std"))]
pub type ModalOverlayFilter = Or<(
    With<crate::ui::library_browser::LibraryBrowserModal>,
    With<crate::ui::widgets::documentation_modal::DocumentationModal>,
    With<crate::ui::widgets::file_selector::FileSelectorModal>,
)>;

type InteractionNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Node,
        &'static GlobalTransform,
        Option<&'static ComputedNode>,
        &'static Interaction,
        Option<&'static mut crate::ui::physics::NodePhysics>,
        &'static crate::audio::graph::NodeId,
        &'static ViewVisibility,
    ),
    (With<NodeViewport>, Without<GraphEditorWorld>),
>;

type InteractionCameraQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Camera,
        &'static GlobalTransform,
        &'static mut Transform,
        &'static mut Projection,
    ),
    (With<GraphCamera>, Without<GraphEditorWorld>),
>;

type InteractionTrashQuery<'w, 's> = Query<
    'w,
    's,
    (&'static GlobalTransform, &'static ComputedNode),
    (
        With<crate::ui::editor::TrashZone>,
        Without<GraphEditorWorld>,
    ),
>;

type InteractionOverlayCameraQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Camera,
        &'static GlobalTransform,
        &'static mut Transform,
        &'static mut Projection,
    ),
    (
        With<crate::ui::editor::OverlayCamera>,
        Without<GraphCamera>,
        Without<crate::ui::editor::CableCamera>,
        Without<GraphEditorWorld>,
    ),
>;

type InteractionCableCameraQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Projection,
    (
        With<crate::ui::editor::CableCamera>,
        Without<GraphCamera>,
        Without<crate::ui::editor::OverlayCamera>,
    ),
>;

type InteractionWorldQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static mut Transform,
        &'static GlobalTransform,
    ),
    (
        With<GraphEditorWorld>,
        Without<GraphCamera>,
        Without<NodeViewport>,
        Without<crate::ui::editor::OverlayCamera>,
    ),
>;

type PortQueryItem = (
    Entity,
    &'static Interaction,
    &'static Port,
    &'static GlobalTransform,
    Option<&'static bevy::ui::UiGlobalTransform>,
    Option<&'static Node>,
    Option<&'static ComputedNode>,
);
type PortQueryFilter = (Without<NodeViewport>, Without<GraphEditorWorld>);

type UiButtonBlockQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction, Option<&'static Visibility>),
    (
        Or<(
            With<vut::Button>,
            With<crate::ui::widgets::node::CollapseToggle>,
        )>,
        Without<crate::ui::editor::GraphEditorCanvas>,
        Without<NodeViewport>,
        Without<NodeHeader>,
        Without<Port>,
    ),
>;

type CollapsedNodeIdQuery<'w, 's> = Query<
    'w,
    's,
    &'static crate::audio::graph::NodeId,
    (
        With<NodeViewport>,
        With<crate::ui::widgets::node::NodeCollapsed>,
    ),
>;

type VirtualKeyboardHoverQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Visibility,
        &'static Node,
        Option<&'static bevy::ui::RelativeCursorPosition>,
        Option<&'static ComputedNode>,
        Option<&'static bevy::ui::UiGlobalTransform>,
    ),
    (
        With<crate::ui::widgets::keyboard::VirtualKeyboardRoot>,
        Without<GraphEditorWorld>,
        Without<NodeViewport>,
    ),
>;

#[cfg(feature = "std")]
type DropdownMenuDisplayQuery<'w, 's> = Query<
    'w,
    's,
    &'static Node,
    (
        Or<(
            With<crate::ui::top_panel::FileMenu>,
            With<crate::ui::top_panel::EditMenu>,
        )>,
        Without<GraphEditorWorld>,
        Without<NodeViewport>,
    ),
>;

type MinimapBoundsQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static Visibility>,
        Option<&'static ComputedNode>,
        Option<&'static bevy::ui::UiGlobalTransform>,
    ),
    (
        With<crate::ui::widgets::minimap::Minimap>,
        Without<GraphEditorWorld>,
        Without<NodeViewport>,
    ),
>;

type SelectionActionBarBoundsQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Node,
        Option<&'static ComputedNode>,
        Option<&'static bevy::ui::UiGlobalTransform>,
    ),
    (
        With<crate::ui::selection_tools::SelectionActionBar>,
        Without<GraphEditorWorld>,
        Without<NodeViewport>,
    ),
>;

/// HUD overlays whose screen bounds and display state guard background canvas input.
#[cfg(feature = "std")]
pub type HudOverlayGuards<'w, 's> = (
    DropdownMenuDisplayQuery<'w, 's>,
    MinimapBoundsQuery<'w, 's>,
    SelectionActionBarBoundsQuery<'w, 's>,
);

/// HUD overlays whose screen bounds and display state guard background canvas input.
#[cfg(not(feature = "std"))]
pub type HudOverlayGuards<'w, 's> = (
    MinimapBoundsQuery<'w, 's>,
    SelectionActionBarBoundsQuery<'w, 's>,
);

/// Optional canvas tool, theme, live keyboard resize, and active widget-drag state read by `GraphInteractions`.
pub type InteractionModeResources<'w, 's> = (
    Option<Res<'w, crate::ui::theme::CanvasToolMode>>,
    Option<Res<'w, crate::ui::theme::WorkspaceThemeMode>>,
    Option<Res<'w, crate::ui::widgets::keyboard::KeyboardSizingState>>,
    Query<'w, 's, (), With<vut::widgets::UserManipulating>>,
);

#[derive(SystemParam)]
pub struct GraphInteractions<'w, 's> {
    /// Commands buffer.
    pub commands: Commands<'w, 's>,
    /// Global interaction state.
    pub state: ResMut<'w, InteractionState>,
    /// Main application state.
    pub tonarack_state: ResMut<'w, crate::core::state::TonaRackState>,
    /// Query for node headers.
    pub header_query:
        Query<'w, 's, (Entity, &'static Interaction, &'static ChildOf), With<NodeHeader>>,
    /// Query for ports.
    pub definition_query: Query<
        'w,
        's,
        (
            &'static crate::audio::graph::NodeId,
            &'static crate::audio::graph::NodeDefinitionComponent,
        ),
    >,
    pub port_query: Query<'w, 's, PortQueryItem, PortQueryFilter>,
    /// Cached visual positions of port circles in world space.
    pub port_visual_map: Option<Res<'w, crate::ui::widgets::cables_3d::PortVisualMap>>,
    /// Query for the graph canvas.
    pub canvas_query:
        Query<'w, 's, &'static Interaction, With<crate::ui::editor::GraphEditorCanvas>>,
    /// Query for nodes.
    pub node_query: InteractionNodeQuery<'w, 's>,
    /// Per-pointer picking hits (`entity -> HitData`, incl. depth). Used to
    /// determine which entity is *actually* topmost under the cursor so that
    /// pressing an interactive widget inside a node body does not also drag the
    /// node. Sourced from `HoverMap` (rather than `PointerInteraction`) because
    /// its inner map and `HitData` fields are public, so it can be populated
    /// directly in headless tests. `Option` so systems still run when the
    /// picking plugins are absent (callers then fall back to legacy behaviour).
    pub hover_map: Option<Res<'w, bevy::picking::hover::HoverMap>>,
    /// Parent lookup for walking up from a picked entity to its node header/body.
    pub parent_query: Query<'w, 's, &'static ChildOf>,
    /// Query for wires.
    pub wire_query: Query<'w, 's, (Entity, &'static crate::ui::widgets::cables_3d::Cable3d)>,
    /// Query for the graph camera.
    pub camera_query: InteractionCameraQuery<'w, 's>,
    /// Query for the overlay camera.
    pub overlay_camera_query: InteractionOverlayCameraQuery<'w, 's>,
    /// Query for the cable camera.
    pub cable_camera_query: InteractionCableCameraQuery<'w, 's>,
    /// Query for the graph editor world transform.
    pub world_entity: Option<Res<'w, crate::ui::editor::GraphWorldEntity>>,
    pub world_query: InteractionWorldQuery<'w, 's>,
    /// Query for the trash zone.
    pub trash_query: InteractionTrashQuery<'w, 's>,
    /// Query for the window.
    pub window_query: Query<'w, 's, &'static Window>,
    /// Mouse button input.
    pub mouse_button: ResMut<'w, ButtonInput<MouseButton>>,
    /// Children query.
    pub children_query: Query<'w, 's, &'static Children>,
    /// Keyboard input.
    pub keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// Mouse motion events.
    pub mouse_motion: MessageReader<'w, 's, MouseMotion>,
    /// Mouse wheel events.
    pub mouse_wheel: MessageReader<'w, 's, MouseWheel>,
    /// Pinch gesture events (Touchpad/Touch).
    pub pinch_gesture: MessageReader<'w, 's, bevy::input::gestures::PinchGesture>,
    /// Touch input.
    pub touches: Res<'w, Touches>,
    /// Query for selected entities.
    pub selected_query: Query<'w, 's, Entity, With<Selected>>,
    /// Query for node visual border.
    pub node_visual_query: NodeVisualBorderQuery<'w, 's>,
    /// Time resource for physics calculations.
    pub time: Res<'w, Time>,
    /// Context Menu State
    pub context_menu_state: Option<ResMut<'w, crate::ui::context_menu::ContextMenuState>>,
    /// Module Registry
    pub registry: Option<Res<'w, crate::core::module::ModuleRegistry>>,
    /// Module Type Query
    pub module_type_query: Query<'w, 's, &'static crate::core::module::ModuleTypeComponent>,
    /// Undo Stack
    pub undo_stack: Option<ResMut<'w, crate::ui::undo::UndoStack>>,
    /// Open modal overlays that block background graph zoom/pan.
    pub modal_query: Query<'w, 's, (), ModalOverlayFilter>,
    /// Scrollable UI containers that intercept mouse wheel events when hovered.
    pub scroll_hover_query: Query<
        'w,
        's,
        (
            &'static bevy::ui::RelativeCursorPosition,
            &'static ComputedNode,
        ),
        With<crate::ui::widgets::scroll_container::ScrollContainer>,
    >,
    /// File browser sidebar visibility query so left-edge canvas clicks are only blocked when open.
    pub file_browser_query: FileBrowserVisibilityQuery<'w, 's>,
    /// Interactive UI buttons (HUD toggles, node collapse/action buttons, virtual keys) that block canvas/port clicks.
    pub ui_button_query: UiButtonBlockQuery<'w, 's>,
    /// Collapsed node IDs whose hidden `NodeBody` ports must not accept cable pickup or hover snapping.
    pub collapsed_node_query: CollapsedNodeIdQuery<'w, 's>,
    /// Visible Virtual Keyboard HUD root (blocks background canvas pan/long-press underneath the piano/pad HUD).
    pub virtual_keyboard_query: VirtualKeyboardHoverQuery<'w, 's>,
    /// Active canvas tool (`Navigate` or `BoxSelect`), workspace theme, keyboard resize, and active widget drag.
    pub tool_and_theme: InteractionModeResources<'w, 's>,
    /// Open dropdown menus (`FileMenu`/`EditMenu`), `Minimap`, and `SelectionActionBar` HUD guards.
    pub hud_overlays: HudOverlayGuards<'w, 's>,
}

/// Query selecting node viewport borders alongside selection, bypass, and glow shadow markers.
pub type NodeVisualBorderQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut BorderColor,
        Has<Selected>,
        Has<crate::ui::widgets::blocks_lens::NodeBypassed>,
        Option<&'static mut BoxShadow>,
    ),
    With<NodeViewport>,
>;

/// Query selecting the `FileBrowserPanel` node disjoint from graph and viewport entities.
pub type FileBrowserVisibilityQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Node,
        &'static crate::ui::file_browser::FileBrowserState,
    ),
    (
        With<crate::ui::file_browser::FileBrowserPanel>,
        Without<GraphEditorWorld>,
        Without<NodeViewport>,
    ),
>;

impl std::fmt::Debug for GraphInteractions<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphInteractions").finish()
    }
}
