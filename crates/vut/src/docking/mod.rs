//! Docking panel layout system: split panes, floating windows, resize handles, and Z-order management.

/// `controls` module.
pub mod controls;
/// `manager` module.
pub mod manager;
pub mod spatial;
/// `split_pane` module.
pub mod split_pane;
/// `window` module.
pub mod window;

pub use controls::{
    DockDropZoneHighlight, SubWindowAction, SubWindowClosed, SubWindowControlButton,
    SubWindowResizeEdge, SubWindowResizeHandle, VutDockingPlugin, WindowZOrderManager,
};
pub use spatial::{WindowSpatial3d, update_window_spatial_3d};
