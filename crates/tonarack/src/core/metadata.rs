use serde::{Deserialize, Serialize};

/// Metadata storing the file path associated with a plugin or sample.
#[expect(
    clippy::unsafe_derive_deserialize,
    reason = "newtype wraps plain data (no unsafe fields or invariants); derived Deserialize cannot construct an invalid value"
)]
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FilePath(pub std::path::PathBuf);
serde_anymap::impl_serdeany!(FilePath);

/// Metadata storing the binary state of a plugin (opaque blob).
#[expect(
    clippy::unsafe_derive_deserialize,
    reason = "newtype wraps plain data (no unsafe fields or invariants); derived Deserialize cannot construct an invalid value"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginState(pub Vec<u8>);
serde_anymap::impl_serdeany!(PluginState);

/// Metadata storing generic knob values for a node.
/// Key is parameter name, Value is the float value.
#[expect(
    clippy::unsafe_derive_deserialize,
    reason = "newtype wraps plain data (no unsafe fields or invariants); derived Deserialize cannot construct an invalid value"
)]
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct KnobValues(pub std::collections::HashMap<String, f32>);
serde_anymap::impl_serdeany!(KnobValues);

/// Metadata storing whether the node is collapsed.
#[expect(
    clippy::unsafe_derive_deserialize,
    reason = "newtype wraps plain data (no unsafe fields or invariants); derived Deserialize cannot construct an invalid value"
)]
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct IsCollapsed(pub bool);
serde_anymap::impl_serdeany!(IsCollapsed);

/// Metadata storing whether the node is bypassed (desaturated & physics-frozen).
#[expect(
    clippy::unsafe_derive_deserialize,
    reason = "newtype wraps plain data (no unsafe fields or invariants); derived Deserialize cannot construct an invalid value"
)]
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct IsBypassed(pub bool);
serde_anymap::impl_serdeany!(IsBypassed);
