//! In-memory `TechSinger` + `HifiGAN_NSF` SVS engine registry for desktop, mobile, and `wasm32`.
//!
//! Allows browser (OPFS/fetch) and embedded mobile hosts to register raw `.safetensors` weights
//! and optional `phone_set.json` bytes directly without relying on host filesystem discovery.

use alloc::{format, string::String, sync::Arc};
use std::sync::{Mutex, OnceLock};

use super::{
    FNV1A_OFFSET, TechSingerSvsEngine, acoustic::TechSingerAcousticModel, cache::fnv_mix,
    ops::parse_safetensors_views, phonemizer::PhoneVocabulary, vocoder_nsf::HifiGanNsfVocoder,
};

static REGISTERED_SVS_ENGINE: OnceLock<Mutex<Option<Arc<TechSingerSvsEngine>>>> = OnceLock::new();

fn registry_slot() -> &'static Mutex<Option<Arc<TechSingerSvsEngine>>> {
    REGISTERED_SVS_ENGINE.get_or_init(|| Mutex::new(None))
}

/// Registers an in-memory `TechSinger` + `HifiGAN_NSF` neural singing engine from raw bytes.
///
/// Works identically across desktop, Android/iOS, and WebAssembly (`wasm32`) without requiring
/// filesystem access. When `phone_set_json` is `None`, the compiled-in 126-token vocabulary is
/// used; when `Some`, malformed UTF-8 or JSON fails loudly.
///
/// # Errors
/// Returns an error string if the safetensors weights, optional `phone_set.json`, or required
/// acoustic/vocoder tensors are missing or invalid.
pub fn register_techsinger_svs_bytes(
    weights_safetensors: &[u8],
    phone_set_json: Option<&[u8]>,
) -> Result<(), String> {
    if weights_safetensors.is_empty() {
        return Err(String::from(
            "TechSinger SVS safetensors payload must not be empty",
        ));
    }
    let vocab = match phone_set_json {
        Some(raw) => PhoneVocabulary::from_json_bytes(raw)?,
        None => PhoneVocabulary::builtin(),
    };
    let (tensors, raw_archive_fp) = parse_safetensors_views(weights_safetensors)
        .ok_or_else(|| String::from("Invalid TechSinger SVS safetensors archive"))?;
    let acoustic = TechSingerAcousticModel::load(&tensors)
        .ok_or_else(|| String::from("Missing or invalid TechSinger acoustic model tensors"))?;
    let vocoder = HifiGanNsfVocoder::load(&tensors)
        .ok_or_else(|| String::from("Missing or invalid HifiGAN_NSF vocoder tensors"))?;

    let mut fp = FNV1A_OFFSET;
    fnv_mix(&mut fp, &vocab.fingerprint().to_le_bytes());
    fnv_mix(&mut fp, &raw_archive_fp.to_le_bytes());

    let engine = Arc::new(TechSingerSvsEngine {
        vocab,
        acoustic,
        vocoder,
        weights_fingerprint: fp,
    });
    match registry_slot().lock() {
        Ok(mut guard) => *guard = Some(engine),
        Err(err) => {
            return Err(format!("TechSinger SVS registry mutex poisoned: {err}"));
        }
    }
    Ok(())
}

/// Clears any registered in-memory `TechSinger` SVS engine.
pub fn clear_registered_techsinger_svs() {
    match registry_slot().lock() {
        Ok(mut guard) => *guard = None,
        Err(err) => {
            crate::logging::warn!("TechSinger SVS registry mutex poisoned on clear: {err}");
        }
    }
}

/// Returns `true` when an in-memory `TechSinger` SVS engine is currently registered.
#[must_use]
pub fn has_registered_techsinger_svs() -> bool {
    get_registered_svs_engine().is_some()
}

#[must_use]
pub(super) fn get_registered_svs_engine() -> Option<Arc<TechSingerSvsEngine>> {
    match registry_slot().lock() {
        Ok(guard) => guard.as_ref().map(Arc::clone),
        Err(err) => {
            crate::logging::warn!("TechSinger SVS registry mutex poisoned on read: {err}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_rejects_empty_and_malformed_inputs_and_preserves_state() {
        clear_registered_techsinger_svs();
        assert!(!has_registered_techsinger_svs());

        let empty_err = register_techsinger_svs_bytes(&[], None)
            .expect_err("empty safetensors must fail loudly");
        assert!(empty_err.contains("empty"), "unexpected error: {empty_err}");

        let bad_vocab_err = register_techsinger_svs_bytes(b"not-a-safetensors", Some(b"{bad json"))
            .expect_err("malformed phone_set.json must fail loudly");
        assert!(
            bad_vocab_err.contains("phone_set.json"),
            "unexpected error: {bad_vocab_err}"
        );

        let empty_vocab_err = register_techsinger_svs_bytes(b"not-a-safetensors", Some(b"[]"))
            .expect_err("empty phone_set.json must fail loudly");
        assert!(
            empty_vocab_err.contains("at least one token"),
            "unexpected error: {empty_vocab_err}"
        );

        let bad_archive_err = register_techsinger_svs_bytes(b"not-a-safetensors", None)
            .expect_err("invalid safetensors archive must fail loudly");
        assert!(
            bad_archive_err.contains("safetensors"),
            "unexpected error: {bad_archive_err}"
        );
        assert!(!has_registered_techsinger_svs());
    }
}
