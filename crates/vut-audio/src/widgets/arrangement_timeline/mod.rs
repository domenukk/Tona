/// Number of pixels per beat in the arrangement timeline.
pub const PIXELS_PER_BEAT: f32 = 100.0;

/// Horizontal offset (in pixels) for ruler beat labels relative to the beat line.
pub const RULER_LABEL_OFFSET_PX: f32 = 5.0;

pub mod components;
pub mod events;
pub mod handlers;
pub mod systems;
pub mod types;
pub mod widget;

pub use components::*;
pub use events::*;
pub use handlers::*;
pub use systems::*;
pub use types::*;
pub use widget::*;
