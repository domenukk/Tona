//! ECS systems for the arrangement timeline widget.
//!
//! Manages clip rendering, track headers, input handling,
//! timeline display, and layout updates.

pub mod clips;
pub mod headers;
pub mod input;
pub mod timeline;
pub mod update;
pub mod utils;

pub use clips::*;
pub use headers::*;
pub use input::*;
pub use timeline::*;
pub use update::*;
pub use utils::*;
