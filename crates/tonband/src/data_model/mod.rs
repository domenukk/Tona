//! Data models and state types shared across audio engine modules.
//!
//! Defines persistent state structures, MIDI event types, and the
//! serialization contracts used for save/load and preset management.

use alloc::boxed::Box;

pub use crate::events::{MidiEvent, TimedMidiEvent};

pub mod arranger;
pub mod automation;
pub mod engine;
pub mod expression_map;
pub mod sequencer;
pub mod storage;
pub mod synth;

pub use arranger::*;
pub use automation::*;
pub use engine::*;
pub use expression_map::*;
pub use sequencer::*;
pub use storage::*;
pub use synth::*;

/// Trait that all Node States must implement to be part of the graph.
/// Uses `typetag` for polymorphic serialization when the `serde-typetag` feature is enabled.
#[cfg_attr(feature = "serde-typetag", typetag::serde(tag = "type"))]
pub trait NodeState: Send + Sync + core::fmt::Debug + 'static {
    /// strict typing support.
    fn as_any(&self) -> &dyn core::any::Any;
    /// strict typing support (mutable).
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any;
    /// Support for cloning trait objects.
    fn clone_box(&self) -> Box<dyn NodeState>;
    /// Returns the module name associated with this state.
    fn module_name(&self) -> &'static str;
    /// Maps a parameter name to its integer index. Must be implemented by all nodes!
    fn parameter_index(&self, name: &str) -> Option<u32>;
    /// Optional hook to set a parameter. Default impl uses `parameter_index` and `set_parameter_fast`.
    fn set_parameter(&mut self, name: &str, value: crate::graph::DataValue) {
        if let (Some(idx), Some(v)) = (self.parameter_index(name), value.as_control()) {
            self.set_parameter_fast(idx, v);
        }
    }
    /// Optional hook to get a parameter. Default impl uses `parameter_index` and `get_parameter_fast`.
    fn get_parameter(&self, name: &str) -> Option<crate::graph::DataValue> {
        let idx = self.parameter_index(name)?;
        let val = self.get_parameter_fast(idx)?;
        Some(crate::graph::DataValue::Control(val))
    }
    /// Optional hook to set a string parameter.
    fn set_string_parameter(&mut self, _: &str, _: &str) {}
    /// Optional hook to get a string parameter.
    fn get_string_parameter(&self, _: &str) -> Option<alloc::string::String> {
        None
    }
    /// Optional hook to get all external asset paths referenced by this state.
    fn get_external_assets(&self) -> alloc::vec::Vec<alloc::string::String> {
        alloc::vec::Vec::new()
    }
    /// Optional hook to update an external asset path.
    fn set_external_asset(&mut self, _old_path: &str, _new_path: &str) {}
    /// Optional hook to set a parameter by index.
    fn set_parameter_fast(&mut self, _idx: u32, _value: f32) {}
    /// Optional hook to get a parameter by index.
    fn get_parameter_fast(&self, _idx: u32) -> Option<f32> {
        None
    }
    /// Returns a raw pointer to the underlying state (const).
    fn as_raw(&self) -> *const core::ffi::c_void;
    /// Returns a raw pointer to the underlying state (mut).
    /// Used for crossing dynamic linking boundaries where `TypeId` might fail.
    fn as_raw_mut(&mut self) -> *mut core::ffi::c_void;
}

impl Clone for Box<dyn NodeState> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

/// Serializes a polymorphic [`NodeState`] trait object to JSON via `typetag`.
///
/// # Errors
///
/// Returns a serialization error message if `state` cannot be encoded as JSON.
#[cfg(feature = "serde-typetag")]
pub fn serialize_node_state_json(
    state: &dyn NodeState,
) -> Result<alloc::string::String, alloc::string::String> {
    serde_json::to_string(state)
        .map_err(|err| alloc::format!("NodeState JSON serialize failed: {err}"))
}

/// Deserializes a polymorphic [`Box<dyn NodeState>`] from JSON via `typetag`.
///
/// # Errors
///
/// Returns a deserialization error message if `json` is malformed or names an unregistered module.
#[cfg(feature = "serde-typetag")]
pub fn deserialize_node_state_json(
    json: &str,
) -> Result<Box<dyn NodeState>, alloc::string::String> {
    serde_json::from_str::<Box<dyn NodeState>>(json)
        .map_err(|err| alloc::format!("NodeState JSON deserialize failed: {err}"))
}

// Internal compile-time-evaluated typetag registration helper so downstream crates invoking
// `impl_node_state!` or `#[audio_node]` never evaluate `cfg_attr(feature = "serde-typetag", ...)`
// against their own Cargo feature set and never need `typetag` in their own `[dependencies]`.
#[cfg(feature = "serde-typetag")]
#[doc(hidden)]
#[macro_export]
macro_rules! __tonband_impl_node_state_tagged {
    ($t:ty, $name:expr, { $($body:tt)* }) => {
        const _: () = {
            use $crate::typetag;

            #[typetag::serde(name = $name)]
            impl $crate::data_model::NodeState for $t {
                $($body)*
            }
        };
    };
}

#[cfg(not(feature = "serde-typetag"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __tonband_impl_node_state_tagged {
    ($t:ty, $name:expr, { $($body:tt)* }) => {
        impl $crate::data_model::NodeState for $t {
            $($body)*
        }
    };
}

// Basic implementation helper macro
#[macro_export]
/// Helper macro to implement `NodeState` boilerplate.
///
/// # Variants
///
/// ## 1. No parameters (state-only, no parameter access)
/// ```rust
/// # use tonband::impl_node_state;
/// # #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
/// # struct MyState;
/// impl_node_state!(MyState, "MyModule");
/// ```
///
/// ## 2. Custom body (for complex state with enums, nested fields, etc.)
/// ```rust
/// # use tonband::impl_node_state;
/// # #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
/// # struct MyState;
/// impl_node_state!(MyState, "MyModule", {
///     fn parameter_index(&self, _name: &str) -> Option<u32> {
///         None
///     }
///     fn set_parameter_fast(&mut self, _idx: u32, _value: f32) {}
///     fn get_parameter_fast(&self, _idx: u32) -> Option<f32> {
///         None
///     }
/// });
/// ```
///
/// ## 3. Params list (auto-generates index mapping + fast get/set from flat f32 fields)
/// ```rust
/// # use tonband::impl_node_state;
/// # #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
/// # struct MyState { mix: f32, decay: f32, damping: f32 }
/// impl_node_state!(
///     MyState,
///     "MyModule",
///     params {
///         mix,
///         decay,
///         damping
///     }
/// );
/// ```
/// This generates `parameter_index`, `set_parameter_fast`, `get_parameter_fast`
/// automatically. The trait defaults for `set_parameter`/`get_parameter` delegate
/// to the fast variants through `parameter_index`.
macro_rules! impl_node_state {
    // Variant 1: No parameters
    ($t:ty, $name:expr) => {
        $crate::__tonband_impl_node_state_tagged!($t, $name, {
            fn as_any(&self) -> &dyn ::core::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn ::core::any::Any {
                self
            }
            fn clone_box(&self) -> $crate::alloc::boxed::Box<dyn $crate::data_model::NodeState> {
                $crate::alloc::boxed::Box::new(self.clone())
            }
            fn module_name(&self) -> &'static str {
                $name
            }
            fn parameter_index(&self, _name: &str) -> ::core::option::Option<u32> {
                ::core::option::Option::None
            }
            fn as_raw(&self) -> *const ::core::ffi::c_void {
                ::core::ptr::from_ref::<Self>(self).cast::<::core::ffi::c_void>()
            }
            fn as_raw_mut(&mut self) -> *mut ::core::ffi::c_void {
                ::core::ptr::from_mut::<Self>(self).cast::<::core::ffi::c_void>()
            }
        });
    };

    // Variant 2: Custom body (for complex state with enums, nested fields, etc.)
    ($t:ty, $name:expr, { $($body:tt)* }) => {
        $crate::__tonband_impl_node_state_tagged!($t, $name, {
            fn as_any(&self) -> &dyn ::core::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn ::core::any::Any {
                self
            }
            fn as_raw(&self) -> *const ::core::ffi::c_void {
                ::core::ptr::from_ref::<Self>(self).cast::<::core::ffi::c_void>()
            }
            fn as_raw_mut(&mut self) -> *mut ::core::ffi::c_void {
                ::core::ptr::from_mut::<Self>(self).cast::<::core::ffi::c_void>()
            }
            fn clone_box(&self) -> $crate::alloc::boxed::Box<dyn $crate::data_model::NodeState> {
                $crate::alloc::boxed::Box::new(self.clone())
            }
            fn module_name(&self) -> &'static str {
                $name
            }
            $($body)*
        });
    };

    // Variant 3: Params list — auto-generates parameter_index + fast get/set
    // Usage: impl_node_state!(MyState, "Name", params { field1, field2, field3 });
    ($t:ty, $name:expr, params { $($field:ident),* $(,)? }) => {
        $crate::impl_node_state!($t, $name, {
            $crate::impl_node_state!(@gen_parameter_index $($field),*);
            $crate::impl_node_state!(@gen_set_parameter_fast $($field),*);
            $crate::impl_node_state!(@gen_get_parameter_fast $($field),*);
        });
    };

    // Internal: generate parameter_index
    (@gen_parameter_index $($field:ident),*) => {
        fn parameter_index(&self, name: &str) -> ::core::option::Option<u32> {
            $crate::impl_node_state!(@match_name_to_index name, 0u32, $($field),*)
        }
    };

    // Internal: recursive match for parameter_index
    (@match_name_to_index $name:ident, $idx:expr, $field:ident) => {
        if $name == stringify!($field) { ::core::option::Option::Some($idx) } else { ::core::option::Option::None }
    };
    (@match_name_to_index $name:ident, $idx:expr, $field:ident, $($rest:ident),+) => {
        if $name == stringify!($field) { ::core::option::Option::Some($idx) }
        else { $crate::impl_node_state!(@match_name_to_index $name, $idx + 1, $($rest),+) }
    };

    // Internal: generate set_parameter_fast
    (@gen_set_parameter_fast $($field:ident),*) => {
        fn set_parameter_fast(&mut self, idx: u32, value: f32) {
            if !value.is_finite() {
                return;
            }
            $crate::impl_node_state!(@match_idx_set idx, value, self, 0u32, $($field),*);
        }
    };

    // Internal: recursive match for set_parameter_fast
    (@match_idx_set $idx:ident, $value:ident, $self:ident, $cur:expr, $field:ident) => {
        if $idx == $cur { $self.$field = $value; }
    };
    (@match_idx_set $idx:ident, $value:ident, $self:ident, $cur:expr, $field:ident, $($rest:ident),+) => {
        if $idx == $cur { $self.$field = $value; }
        else { $crate::impl_node_state!(@match_idx_set $idx, $value, $self, $cur + 1, $($rest),+); }
    };

    // Internal: generate get_parameter_fast
    (@gen_get_parameter_fast $($field:ident),*) => {
        fn get_parameter_fast(&self, idx: u32) -> ::core::option::Option<f32> {
            $crate::impl_node_state!(@match_idx_get idx, self, 0u32, $($field),*)
        }
    };

    // Internal: recursive match for get_parameter_fast
    (@match_idx_get $idx:ident, $self:ident, $cur:expr, $field:ident) => {
        if $idx == $cur { ::core::option::Option::Some($self.$field) } else { ::core::option::Option::None }
    };
    (@match_idx_get $idx:ident, $self:ident, $cur:expr, $field:ident, $($rest:ident),+) => {
        if $idx == $cur { ::core::option::Option::Some($self.$field) }
        else { $crate::impl_node_state!(@match_idx_get $idx, $self, $cur + 1, $($rest),+) }
    };
}
