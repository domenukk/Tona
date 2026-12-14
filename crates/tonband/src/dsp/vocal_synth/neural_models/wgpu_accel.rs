//! Cross-platform `wgpu` / WebGPU compute initialization for in-process `PocketTTS` models.

use alloc::{string::String, sync::Arc};
use std::sync::{Mutex, OnceLock};

use gpu_compute::device::ComputeDevice;

static CACHED_WGPU_DEVICE: OnceLock<Mutex<Option<Arc<dyn ComputeDevice>>>> = OnceLock::new();

fn store_cached_wgpu_device(device: &Arc<dyn ComputeDevice>) {
    let slot = CACHED_WGPU_DEVICE.get_or_init(|| Mutex::new(None));
    match slot.lock() {
        Ok(mut guard) => *guard = Some(Arc::clone(device)),
        Err(err) => {
            crate::logging::warn!("PocketTTS wgpu device cache mutex poisoned on write: {err}");
        }
    }
}

pub(super) fn load_cached_wgpu_device() -> Option<Arc<dyn ComputeDevice>> {
    let slot = CACHED_WGPU_DEVICE.get()?;
    match slot.lock() {
        Ok(guard) => guard.clone(),
        Err(err) => {
            crate::logging::warn!("PocketTTS wgpu device cache mutex poisoned on read: {err}");
            None
        }
    }
}

fn attach_wgpu_device_to_registered_models(device: &Arc<dyn ComputeDevice>) -> Result<(), String> {
    if let Some(global) = flm_audio::pocket_tts::PocketTtsModel::global_registered() {
        global
            .attach_gpu_device(Arc::clone(device))
            .map_err(|err| {
                alloc::format!("Failed attaching wgpu device to global PocketTTS: {err}")
            })?;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(cache) = super::CACHED_POCKET_TTS.get() {
        match cache.lock() {
            Ok(guard) => {
                if let Some((_, ref cached_model)) = *guard {
                    cached_model
                        .attach_gpu_device(Arc::clone(device))
                        .map_err(|err| {
                            alloc::format!(
                                "Failed attaching wgpu device to cached PocketTTS: {err}"
                            )
                        })?;
                }
            }
            Err(err) => {
                crate::logging::warn!("PocketTTS cache mutex poisoned during GPU attach: {err}");
            }
        }
    }
    Ok(())
}

/// Attaches a cached async `wgpu` compute device (or native default `wgpu` device) to `model`.
pub(super) fn try_attach_active_wgpu(model: &flm_audio::pocket_tts::PocketTtsModel) {
    if let Some(device) = load_cached_wgpu_device() {
        if let Err(err) = model.attach_gpu_device(device) {
            crate::logging::warn!(
                "PocketTTS cached wgpu GPU attach failed; using CPU SIMD fallback: {err}"
            );
        }
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(err) = model.attach_default_wgpu_device() {
        crate::logging::warn!(
            "PocketTTS default wgpu GPU attach failed; using CPU SIMD fallback: {err}"
        );
    }
}

/// Initializes the default native `wgpu` compute device and attaches it to `PocketTTS`.
///
/// Uploads persistent GPU-resident `SEANet` weights to any globally registered or cached
/// `PocketTTS` model across Vulkan, Metal, or DX12.
///
/// # Errors
/// Returns an error string if no compatible `wgpu` adapter is available or weight upload fails.
#[cfg(not(target_arch = "wasm32"))]
pub fn enable_pocket_tts_default_wgpu() -> Result<(), String> {
    let device = flm_audio::create_default_wgpu_device().map_err(|err| {
        alloc::format!("Failed creating default wgpu device for PocketTTS: {err}")
    })?;
    store_cached_wgpu_device(&device);
    attach_wgpu_device_to_registered_models(&device)
}

/// Asynchronously initializes cross-platform `wgpu` / browser WebGPU compute for `PocketTTS`.
///
/// Requests an adapter via [`gpu_compute::wgpu::WgpuDevice::new_async`] and attaches the
/// resulting [`ComputeDevice`] to any globally registered (and on native, cached) `PocketTTS`
/// model, working identically on native targets and `wasm32-unknown-unknown` WebGPU.
///
/// # Errors
/// Returns an error string if no compatible WebGPU/`wgpu` adapter is available or weight upload
/// fails.
pub async fn enable_pocket_tts_wgpu_async() -> Result<(), String> {
    let wgpu_dev =
        gpu_compute::wgpu::WgpuDevice::new_async(gpu_compute::wgpu::WgpuDeviceOptions::default())
            .await
            .map_err(|err| {
                alloc::format!("Failed creating async wgpu device for PocketTTS: {err}")
            })?;
    let device: Arc<dyn ComputeDevice> = Arc::new(wgpu_dev);
    store_cached_wgpu_device(&device);
    attach_wgpu_device_to_registered_models(&device)
}
