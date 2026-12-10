//! Thread-local binary export slots for zero-JSON WASM-to-Worker transfers (`#8`).
//!
//! When disabled (default, used by native Rust unit tests), export DTOs keep their
//! binary fields inline. When enabled by `tona_studio_worker.ts` via
//! [`crate::tona_studio_wasm_set_binary_export_slots_enabled`], raw `Vec<u8>` and
//! `Vec<f32>` export buffers are stashed here before `serde_json` serialization so
//! only compact slot IDs cross the JSON boundary.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::cell::RefCell;

use serde::Serialize;

/// Metadata key written onto outbound DTOs when binary export slots are active.
pub const BINARY_EXPORT_SLOTS_JSON_KEY: &str = "__binary_export_slots";

/// Strongly-typed map of DTO field names to stashed binary slot identifiers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BinaryExportSlotsDto {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub bytes: BTreeMap<&'static str, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub floats: BTreeMap<&'static str, String>,
}

impl BinaryExportSlotsDto {
    /// Returns `true` when neither byte nor float slots were recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty() && self.floats.is_empty()
    }

    /// Converts this collector into `Option::None` when empty so DTOs omit the key.
    #[must_use]
    pub fn into_option(self) -> Option<Self> {
        if self.is_empty() { None } else { Some(self) }
    }
}

#[derive(Default)]
struct ExportSlotStore {
    enabled: bool,
    next_id: u64,
    bytes: BTreeMap<String, Vec<u8>>,
    floats: BTreeMap<String, Vec<f32>>,
}

thread_local! {
    static PENDING_EXPORT_SLOTS: RefCell<ExportSlotStore> = RefCell::new(ExportSlotStore::default());
}

/// Enables or disables thread-local binary export slot stashing.
pub fn set_enabled(enabled: bool) {
    PENDING_EXPORT_SLOTS.with(|cell| {
        let mut store = cell.borrow_mut();
        store.enabled = enabled;
        if !enabled {
            store.bytes.clear();
            store.floats.clear();
        }
    });
}

/// Returns whether binary export slots are currently enabled on this thread.
#[must_use]
pub fn is_enabled() -> bool {
    PENDING_EXPORT_SLOTS.with(|cell| cell.borrow().enabled)
}

/// Drops any unconsumed export slots left behind by an earlier aborted dispatch.
pub fn clear_stale() {
    PENDING_EXPORT_SLOTS.with(|cell| {
        let mut store = cell.borrow_mut();
        store.bytes.clear();
        store.floats.clear();
    });
}

/// Stashes `data` into a byte slot when enabled and non-empty, returning an empty inline `Vec`.
#[must_use]
pub fn stash_bytes_or_inline(
    slots: &mut BinaryExportSlotsDto,
    field: &'static str,
    data: Vec<u8>,
) -> Vec<u8> {
    if data.is_empty() {
        return data;
    }
    PENDING_EXPORT_SLOTS.with(|cell| {
        let mut store = cell.borrow_mut();
        if !store.enabled {
            return data;
        }
        store.next_id = store.next_id.wrapping_add(1);
        let slot_id = format!("b_{}_{}", field, store.next_id);
        store.bytes.insert(slot_id.clone(), data);
        slots.bytes.insert(field, slot_id);
        Vec::new()
    })
}

/// Stashes `data` into a float32 slot when enabled and non-empty, returning an empty inline `Vec`.
#[must_use]
pub fn stash_f32_or_inline(
    slots: &mut BinaryExportSlotsDto,
    field: &'static str,
    data: Vec<f32>,
) -> Vec<f32> {
    if data.is_empty() {
        return data;
    }
    PENDING_EXPORT_SLOTS.with(|cell| {
        let mut store = cell.borrow_mut();
        if !store.enabled {
            return data;
        }
        store.next_id = store.next_id.wrapping_add(1);
        let slot_id = format!("f_{}_{}", field, store.next_id);
        store.floats.insert(slot_id.clone(), data);
        slots.floats.insert(field, slot_id);
        Vec::new()
    })
}

/// Removes and returns a stashed byte buffer by `slot_id`, or an empty `Vec` if absent.
#[must_use]
pub fn take_bytes(slot_id: &str) -> Vec<u8> {
    PENDING_EXPORT_SLOTS.with(|cell| {
        if let Some(buf) = cell.borrow_mut().bytes.remove(slot_id) {
            buf
        } else {
            tracing::debug!("export_slots::take_bytes: slot '{slot_id}' absent");
            Vec::new()
        }
    })
}

/// Removes and returns a stashed float32 buffer by `slot_id`, or an empty `Vec` if absent.
#[must_use]
pub fn take_f32(slot_id: &str) -> Vec<f32> {
    PENDING_EXPORT_SLOTS.with(|cell| {
        if let Some(buf) = cell.borrow_mut().floats.remove(slot_id) {
            buf
        } else {
            tracing::debug!("export_slots::take_f32: slot '{slot_id}' absent");
            Vec::new()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_mode_keeps_payloads_inline() {
        set_enabled(false);
        let mut slots = BinaryExportSlotsDto::default();
        let bytes = stash_bytes_or_inline(&mut slots, "wav_bytes", vec![1, 2, 3, 4]);
        let floats = stash_f32_or_inline(&mut slots, "left", vec![0.25, -0.5]);
        assert_eq!(bytes, vec![1, 2, 3, 4]);
        assert_eq!(floats, vec![0.25, -0.5]);
        assert!(slots.into_option().is_none());
    }

    #[test]
    fn enabled_mode_stashes_large_buffers_with_tiny_json_metadata() {
        set_enabled(true);
        clear_stale();
        let raw_bytes = vec![0xAB_u8; 2 * 1024 * 1024];
        let raw_floats = vec![0.5_f32; 65_536];
        let mut slots = BinaryExportSlotsDto::default();
        let inline_bytes = stash_bytes_or_inline(&mut slots, "wav_bytes", raw_bytes.clone());
        let inline_floats = stash_f32_or_inline(&mut slots, "left", raw_floats.clone());
        let empty_bytes = stash_bytes_or_inline(&mut slots, "flac_bytes", Vec::new());
        assert_eq!(inline_bytes.len(), 0);
        assert_eq!(inline_floats.len(), 0);
        assert_eq!(empty_bytes.len(), 0);

        let dto = slots.into_option().expect("non-empty slots");
        assert!(!dto.bytes.contains_key("flac_bytes"));
        let json = serde_json::to_string(&dto).expect("serialize slot metadata");
        assert!(
            json.len() < 512,
            "expected compact slot metadata JSON (<512 B), got {} B",
            json.len()
        );

        let b_id = dto.bytes.get("wav_bytes").expect("wav_bytes slot");
        let f_id = dto.floats.get("left").expect("left slot");
        assert_eq!(take_bytes(b_id), raw_bytes);
        assert!(take_bytes(b_id).is_empty(), "second take must be empty");
        assert_eq!(take_f32(f_id), raw_floats);
        assert!(take_f32(f_id).is_empty(), "second take must be empty");

        let mut stale_slots = BinaryExportSlotsDto::default();
        let _inline = stash_bytes_or_inline(&mut stale_slots, "zip_bytes", vec![9, 8, 7]);
        let stale_id = stale_slots.bytes.get("zip_bytes").expect("stale slot");
        clear_stale();
        assert_eq!(take_bytes(stale_id).len(), 0);
        set_enabled(false);
    }
}
