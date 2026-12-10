use bevy::prelude::*;

use crate::audio::graph::NodeId;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum InteractionMode {
    /// No active interaction.
    #[default]
    Idle,
    /// Panning the canvas.
    Panning,
    /// Rubber-band marquee multi-node selection (`Shift+Drag` or `CanvasToolMode::BoxSelect`).
    BoxSelecting {
        /// Screen-space starting corner where the marquee drag began.
        start_screen: Vec2,
        /// Whether pre-existing selected nodes remain selected (`Shift` held).
        additive: bool,
    },
    /// Dragging a node.
    DraggingNode(Entity),
    /// Dragging a wire from a port.
    DraggingWire {
        /// The source node ID.
        source_node: NodeId,
        /// The source pin name.
        source_pin: String,
        /// The source entity (for visuals).
        source_entity: Entity,
    },
    /// Wiring is pending (Tap-to-Connect mode).
    WiringPending {
        /// The source node ID.
        source_node: NodeId,
        /// The source pin name.
        source_pin: String,
        /// The source entity.
        source_entity: Entity,
    },
    /// Manipulating a widget (knob/slider).
    ManipulatingWidget(Entity),
}

#[derive(Resource, Debug)]
pub struct InteractionState {
    /// Current interaction mode.
    pub mode: InteractionMode,
    /// Mouse position at the start of a drag.
    pub drag_start_mouse: Vec2,
    /// Current mouse position during drag (world space).
    pub drag_current_pos: Vec2,
    /// Last frame's mouse position (world space) for deltas.
    pub drag_last_pos: Vec2,
    /// Current zoom level
    pub zoom_level: f32,
    /// Target zoom level for smooth transition
    pub target_zoom_level: f32,
    /// Current raw cursor position (screen space).
    pub cursor_pos: Vec2,
    /// Current cursor position in world space.
    pub cursor_world_pos: Vec2,
    /// Screen position at the start of a drag
    pub drag_start_screen_pos: Option<Vec2>,
    /// Last pinch distance for zoom gestures.
    pub last_pinch_distance: Option<f32>,
    /// Last two-finger touch midpoint for simultaneous centroid panning.
    pub last_pinch_midpoint: Option<Vec2>,
    /// Screen-space focal pivot (cursor or pinch midpoint) anchoring smooth zoom interpolation.
    pub zoom_focal_pos: Option<Vec2>,
    /// The current node being dragged, if any.
    pub dragging_node: Option<Entity>,

    /// Selected wire entity for popup/editing
    pub selected_wire: Option<Entity>,
    /// The port currently hovered during a drag (for snapping).
    pub hovered_port: Option<(NodeId, String)>,
    /// Nearest incompatible port hovered during a drag, with the exact rejection reason for UI display.
    pub hovered_invalid_port: Option<super::connection_rules::HoveredInvalidPort>,
    /// The port from which an existing wire was just detached during an active wire drag.
    pub detached_port: Option<(NodeId, String)>,
    /// Flag to prevent immediate idle interaction after a connection
    pub just_connected: bool,
    /// Time when the drag/interaction started (for Long Click).
    pub drag_start_time: f64,
    /// Number of consecutive post-press frames with stationary pointer hold (prevents single-slow-frame clicks from firing long-press).
    pub long_press_frames: u32,
    /// Last frame's screen position for drag delta calculation.
    pub drag_last_screen_pos: Vec2,
    /// Node entity currently focused via tap-to-zoom.
    pub focused_node: Option<Entity>,
    /// Smooth target `(left, top)` pan position for `GraphEditorWorld` during focus/overview transitions.
    pub target_world_pan: Option<Vec2>,
    /// Framed overview zoom level for returning from a focused node.
    pub overview_zoom: f32,
    /// Framed overview `(left, top)` pan position for returning from a focused node.
    pub overview_pan: Vec2,
    /// Last observed hardware window cursor position to detect actual pointer movement.
    pub last_window_cursor: Option<Vec2>,
    /// Whether the user has manually panned, zoomed, or focused the canvas since the last preset load.
    pub user_has_navigated: bool,
    /// Last logical `(width, height)` viewport dimensions used by `frame_graph_to_viewport`.
    pub last_framed_viewport: Vec2,
    /// Set on preset/patch load so `reframe_settled_graph_to_viewport` snaps once to real settled `ComputedNode` bounds.
    pub pending_post_layout_reframe: bool,
    /// Number of consecutive frames the pointer has remained actively pressed during a hold gesture.
    pub press_hold_frames: u32,
    /// Snapshot of initially selected entities when an additive marquee box-select began.
    pub marquee_base_selection: Vec<Entity>,
    /// Snapshot of `(NodeId, start_pos)` captured on drag start for atomic multi-node move undo.
    pub drag_initial_positions: Vec<(NodeId, Vec2)>,
    /// Set when `Shift+Click` presses an already-selected node so a tap deselects it.
    pub shift_deselect_on_tap: Option<Entity>,
    /// Last tapped `(node_entity, elapsed_secs)` for intentional double-click focus-zoom.
    pub last_node_tap: Option<(Entity, f64)>,
    /// Elapsed timestamp of the last empty-canvas tap for intentional double-click Fit Patch.
    pub last_bg_tap_secs: Option<f64>,
}

impl Default for InteractionState {
    fn default() -> Self {
        Self {
            mode: InteractionMode::Idle,
            drag_start_mouse: Vec2::ZERO,
            drag_current_pos: Vec2::ZERO,
            drag_last_pos: Vec2::ZERO,
            zoom_level: 1.0,
            target_zoom_level: 1.0,
            cursor_pos: Vec2::ZERO,
            cursor_world_pos: Vec2::ZERO,
            drag_start_screen_pos: None,
            last_pinch_distance: None,
            last_pinch_midpoint: None,
            zoom_focal_pos: None,
            dragging_node: None,
            selected_wire: None,
            hovered_port: None,
            hovered_invalid_port: None,
            detached_port: None,
            just_connected: false,
            drag_start_time: 0.0,
            long_press_frames: 0,
            drag_last_screen_pos: Vec2::ZERO,
            focused_node: None,
            target_world_pan: None,
            overview_zoom: 0.65,
            overview_pan: Vec2::ZERO,
            last_window_cursor: None,
            user_has_navigated: false,
            last_framed_viewport: Vec2::ZERO,
            pending_post_layout_reframe: false,
            press_hold_frames: 0,
            marquee_base_selection: Vec::new(),
            drag_initial_positions: Vec::new(),
            shift_deselect_on_tap: None,
            last_node_tap: None,
            last_bg_tap_secs: None,
        }
    }
}
