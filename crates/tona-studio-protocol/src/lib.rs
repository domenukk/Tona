#![no_std]

extern crate alloc;

pub mod command;
pub mod ids;
pub mod intent;
pub mod params;
pub mod server;
pub mod sync;
pub mod tonarack_patch;

pub use command::*;
pub use ids::*;
pub use intent::*;
pub use params::*;
pub use server::*;
pub use sync::*;
pub use tonarack_patch::*;

/// Serializes a value into a postcard binary payload.
///
/// # Errors
/// Returns [`postcard::Error`] if serialization fails.
#[inline]
pub fn serialize_postcard<T: serde::Serialize>(
    value: &T,
) -> Result<alloc::vec::Vec<u8>, postcard::Error> {
    postcard::to_allocvec(value)
}

/// Deserializes a postcard binary payload into a value.
///
/// # Errors
/// Returns [`postcard::Error`] if deserialization fails.
#[inline]
pub fn deserialize_postcard<'a, T: serde::Deserialize<'a>>(
    bytes: &'a [u8],
) -> Result<T, postcard::Error> {
    postcard::from_bytes(bytes)
}

/// Serializes a value into a JSON string.
///
/// # Errors
/// Returns [`serde_json::Error`] if serialization fails.
#[cfg(any(feature = "json", test))]
#[inline]
pub fn serialize_json<T: serde::Serialize>(
    value: &T,
) -> Result<alloc::string::String, serde_json::Error> {
    serde_json::to_string(value)
}

/// Deserializes a JSON string into a value.
///
/// # Errors
/// Returns [`serde_json::Error`] if deserialization fails.
#[cfg(any(feature = "json", test))]
#[inline]
pub fn deserialize_json<'a, T: serde::Deserialize<'a>>(
    json_str: &'a str,
) -> Result<T, serde_json::Error> {
    serde_json::from_str(json_str)
}
