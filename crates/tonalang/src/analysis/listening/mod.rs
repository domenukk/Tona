//! Listening report: what a song does over time, section by section and part by part.
//!
//! An agent cannot hear a render, so this module measures what a producer listens for and
//! says where it happens:
//!
//! - **Arc**: loudness, width, tone and density of every section and bar.
//! - **Balance**: how loud each part sits against everything else, from one extra render per
//!   part with that part muted (all buses, sidechains and master processing included).
//! - **Notes**: held clashes, voicing roughness, implied key, velocity spread and literal
//!   repeats, read from the compiled events.
//!
//! The result is advisory. Findings point at places worth listening to; they are not a score.

pub mod arrangement;
pub mod balance;
#[cfg(all(feature = "std", feature = "native-codecs"))]
pub mod charts;
pub mod findings;
pub mod harmony;
pub mod markdown;
pub mod meter;
pub mod notes;
pub mod report;
#[cfg(all(feature = "std", feature = "native-codecs"))]
pub mod session;

pub use findings::{Finding, FindingKind, Severity};
pub use markdown::format_listening_markdown;
pub use meter::{BarEnergyTrack, BarMeter, SongMeterGrid};
pub use notes::{PartNotes, PartRole, extract_parts};
pub use report::{ListeningInputs, ListeningReport, build_listening_report};
