//! Process-wide model cache directory override for mobile and embedded hosts.
//!
//! Android, iOS, and sandboxed desktop embedders often store downloaded weights inside an
//! application-specific cache directory rather than `$XDG_CACHE_HOME` or `$HOME/.cache`.
//! Calling [`set_model_cache_dir`] registers that root directory without mutating process
//! environment variables.

use std::{
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

static MODEL_CACHE_DIR_OVERRIDE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<PathBuf>> {
    MODEL_CACHE_DIR_OVERRIDE.get_or_init(|| Mutex::new(None))
}

/// Sets or clears the process-wide neural vocal model cache root directory.
///
/// Precedence is `FLM_VOICE_MODEL` -> `FLM_MODEL_DIR` -> this override -> OS cache directories.
/// Passing `Some(empty)` clears the override.
pub fn set_model_cache_dir(dir: Option<PathBuf>) {
    let normalized = dir.filter(|p| !p.as_os_str().is_empty());
    match slot().lock() {
        Ok(mut guard) => *guard = normalized,
        Err(err) => {
            crate::logging::warn!("MODEL_CACHE_DIR_OVERRIDE mutex poisoned on write: {err}");
        }
    }
}

/// Returns the configured process-wide neural vocal model cache root directory, if any.
#[must_use]
pub fn configured_model_cache_dir() -> Option<PathBuf> {
    match slot().lock() {
        Ok(guard) => guard.clone(),
        Err(err) => {
            crate::logging::warn!("MODEL_CACHE_DIR_OVERRIDE mutex poisoned on read: {err}");
            None
        }
    }
}
