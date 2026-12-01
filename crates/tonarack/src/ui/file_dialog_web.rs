#[cfg(target_arch = "wasm32")]
use std::collections::HashMap;

#[cfg(target_arch = "wasm32")]
use bevy::prelude::*;
#[cfg(target_arch = "wasm32")]
use crossbeam_channel::{Receiver, Sender};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;
#[cfg(target_arch = "wasm32")]
use web_sys::{FileReader, HtmlInputElement};

#[cfg(target_arch = "wasm32")]
#[derive(Resource, Debug)]
pub struct WebFileReceiver(pub Receiver<(String, Vec<u8>)>);

#[cfg(target_arch = "wasm32")]
#[derive(Resource, Debug)]
pub struct WebFileSender(pub Sender<(String, Vec<u8>)>);

#[cfg(target_arch = "wasm32")]
#[derive(Resource, Debug)]
pub struct PendingFileRequest {
    pub requester: Entity,
    pub param_name: Option<String>,
}

#[cfg(target_arch = "wasm32")]
#[derive(Resource, Default, Debug)]
pub struct WebFileStore {
    /// Raw file bytes keyed by UUID (`mem://<uuid>`).
    pub files: HashMap<String, Vec<u8>>,
    /// Cached raw audio bytes for fetched HTTP bundled assets (`assets/audio/*.wav`).
    pub asset_cache: HashMap<String, Vec<u8>>,
    /// Original user filename keyed by UUID (used for audio extension hints and UI display).
    pub names: HashMap<String, String>,
    /// Insertion-ordered UUIDs of uploaded session audio files shown in the Web `Files` panel.
    pub audio_order: Vec<String>,
    /// Monotonic counter incremented on each audio upload so the `Files` sidebar refreshes.
    pub audio_revision: u64,
}

#[cfg(target_arch = "wasm32")]
impl WebFileStore {
    /// Stores an uploaded file alongside its original filename.
    pub fn insert_named(&mut self, uuid: String, name: String, data: Vec<u8>, is_audio: bool) {
        self.files.insert(uuid.clone(), data);
        self.names.insert(uuid.clone(), name);
        if is_audio {
            self.audio_order.push(uuid);
            self.audio_revision = self.audio_revision.wrapping_add(1);
        }
    }

    /// Returns the lowercase-ready file extension hint (such as `"wav"` or `"mp3"`) for `uuid`.
    #[must_use]
    pub fn extension_hint(&self, uuid: &str) -> Option<&str> {
        let name = self.names.get(uuid)?;
        std::path::Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
    }
}

/// Fetches a bundled web asset (such as `assets/audio/grand_piano_C3.wav`) via browser `fetch`.
///
/// # Errors
/// Returns a descriptive error string if the HTTP request fails, is non-2xx, or cannot be read.
#[cfg(target_arch = "wasm32")]
pub async fn fetch_web_asset_bytes(asset_path: &str) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or_else(|| "Browser window unavailable".to_string())?;
    let trimmed = asset_path.trim().trim_start_matches("./");
    let resp_val = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(trimmed))
        .await
        .map_err(|e| format!("Fetch failed for '{trimmed}': {e:?}"))?;
    let resp: web_sys::Response = resp_val
        .dyn_into()
        .map_err(|err| format!("Invalid fetch Response for '{trimmed}': {err:?}"))?;
    let status = resp.status();
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status} fetching '{trimmed}'"));
    }
    let buf_promise = resp
        .array_buffer()
        .map_err(|e| format!("Failed reading arrayBuffer for '{trimmed}': {e:?}"))?;
    let buf_val = wasm_bindgen_futures::JsFuture::from(buf_promise)
        .await
        .map_err(|e| format!("arrayBuffer promise rejected for '{trimmed}': {e:?}"))?;
    let u8_arr = js_sys::Uint8Array::new(&buf_val);
    let mut out = vec![0u8; u8_arr.length() as usize];
    u8_arr.copy_to(&mut out);
    Ok(out)
}

/// Triggers a browser binary file download (such as an offline-rendered `.wav` bounce).
#[cfg(target_arch = "wasm32")]
pub fn trigger_web_binary_download(filename: &str, mime_type: &str, bytes: &[u8]) {
    let Some(window) = web_sys::window() else {
        bevy::log::warn!("Browser window unavailable for download '{filename}'");
        return;
    };
    let Some(document) = window.document() else {
        bevy::log::warn!("Browser document unavailable for download '{filename}'");
        return;
    };
    let u8_arr = js_sys::Uint8Array::from(bytes);
    let parts = js_sys::Array::new();
    parts.push(&u8_arr.buffer());
    let bag = web_sys::BlobPropertyBag::new();
    bag.set_type(mime_type);
    let blob = match web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &bag) {
        Ok(b) => b,
        Err(err) => {
            bevy::log::warn!("Failed creating Blob for '{filename}': {err:?}");
            return;
        }
    };
    let url = match web_sys::Url::create_object_url_with_blob(&blob) {
        Ok(u) => u,
        Err(err) => {
            bevy::log::warn!("Failed creating object URL for '{filename}': {err:?}");
            return;
        }
    };
    match document.create_element("a") {
        Ok(el) => {
            if let Err(e) = el.set_attribute("href", &url) {
                bevy::log::warn!("Failed setting download href: {e:?}");
            }
            if let Err(e) = el.set_attribute("download", filename) {
                bevy::log::warn!("Failed setting download filename: {e:?}");
            }
            match el.dyn_into::<web_sys::HtmlElement>() {
                Ok(anchor) => {
                    anchor.click();
                    bevy::log::info!(
                        "Triggered browser download '{filename}' ({} bytes)",
                        bytes.len()
                    );
                }
                Err(cast_err) => {
                    bevy::log::warn!("Failed casting download anchor to HtmlElement: {cast_err:?}");
                }
            }
        }
        Err(err) => {
            bevy::log::warn!("Failed creating download anchor for '{filename}': {err:?}");
        }
    }
    if let Err(err) = web_sys::Url::revoke_object_url(&url) {
        bevy::log::debug!("Object URL revoke note: {err:?}");
    }
}

#[cfg(target_arch = "wasm32")]
pub fn spawn_file_dialog(accept: &str, tx: Sender<(String, Vec<u8>)>) {
    if spawn_file_dialog_inner(accept, tx).is_none() {
        bevy::log::warn!("Failed to spawn web file dialog");
    }
}

#[cfg(target_arch = "wasm32")]
fn spawn_file_dialog_inner(accept: &str, tx: Sender<(String, Vec<u8>)>) -> Option<()> {
    let window = web_sys::window()?;
    let document = window.document()?;

    // NOLINT: create_element only fails outside a browser context; None is surfaced and logged by the caller
    let input = document.create_element("input").ok()?;
    // NOLINT: the freshly created <input> always casts to HtmlInputElement; None is surfaced and logged by the caller
    let input: HtmlInputElement = input.dyn_into::<HtmlInputElement>().ok()?;
    input.set_type("file");
    input.set_accept(accept);

    let closure = Closure::<dyn FnMut(_)>::new(move |event: web_sys::Event| {
        // NOLINT: the change event target is always the file input; a failed cast simply returns from the closure
        let input: HtmlInputElement = match event.target().and_then(|t| t.dyn_into().ok()) {
            Some(i) => i,
            None => return,
        };
        if let Some(files) = input.files() {
            if let Some(file) = files.get(0) {
                let name = file.name();
                let reader = match FileReader::new() {
                    Ok(r) => r,
                    Err(e) => {
                        bevy::log::warn!("Failed to create FileReader for web file dialog: {e:?}");
                        return;
                    }
                };
                let reader_clone = reader.clone();
                let tx_clone = tx.clone();

                let onload_closure = Closure::<dyn FnMut(_)>::new(move |_: web_sys::Event| {
                    let send_result = (|| -> Option<()> {
                        // NOLINT: result() only fails before load completes; None is surfaced and logged via send_result.is_none() below
                        let result = reader_clone.result().ok()?;
                        let array_buffer = js_sys::ArrayBuffer::from(result);
                        let uint8_array = js_sys::Uint8Array::new(&array_buffer);
                        let mut data = vec![0; uint8_array.length() as usize];
                        uint8_array.copy_to(&mut data);
                        // NOLINT: a dropped receiver means the app is shutting down; None is surfaced and logged via send_result.is_none() below
                        tx_clone.send((name.clone(), data)).ok()?;
                        Some(())
                    })();
                    if send_result.is_none() {
                        bevy::log::warn!("Failed to read or send file data in web file dialog");
                    }
                });

                reader.set_onload(Some(onload_closure.as_ref().unchecked_ref()));
                onload_closure.forget();

                if reader.read_as_array_buffer(&file).is_err() {
                    bevy::log::warn!("Failed to read file as array buffer");
                }
            }
        }
    });

    input.set_onchange(Some(closure.as_ref().unchecked_ref()));
    closure.forget();

    input.click();
    Some(())
}
