#[cfg(target_arch = "wasm32")]
use std::{cell::Cell, collections::HashMap, rc::Rc};

#[cfg(target_arch = "wasm32")]
use bevy::prelude::*;
#[cfg(target_arch = "wasm32")]
use crossbeam_channel::{Receiver, Sender};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;
#[cfg(target_arch = "wasm32")]
use web_sys::{FileReader, HtmlInputElement};

#[cfg(target_arch = "wasm32")]
const BLOB_URL_REVOKE_DELAY_MS: i32 = 30_000;
#[cfg(target_arch = "wasm32")]
const HTTP_STATUS_OK_START: u16 = 200;
#[cfg(target_arch = "wasm32")]
const HTTP_STATUS_OK_END: u16 = 300;
#[cfg(target_arch = "wasm32")]
const TAG_ANCHOR: &str = "a";
#[cfg(target_arch = "wasm32")]
const TAG_INPUT: &str = "input";
#[cfg(target_arch = "wasm32")]
const ATTR_HREF: &str = "href";
#[cfg(target_arch = "wasm32")]
const ATTR_DOWNLOAD: &str = "download";
#[cfg(target_arch = "wasm32")]
const CSS_PROP_DISPLAY: &str = "display";
#[cfg(target_arch = "wasm32")]
const CSS_VAL_NONE: &str = "none";
#[cfg(target_arch = "wasm32")]
const INPUT_TYPE_FILE: &str = "file";
#[cfg(target_arch = "wasm32")]
const EVENT_CANCEL: &str = "cancel";

/// Outcome emitted by the browser `<input type="file">` dialog.
#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
pub enum WebFileDialogOutcome {
    /// User selected a file and its raw bytes finished loading.
    Selected { name: String, data: Vec<u8> },
    /// User cancelled the picker, selected zero files, or browser file reading failed.
    Cancelled,
}

#[cfg(target_arch = "wasm32")]
#[derive(Resource, Debug)]
pub struct WebFileReceiver(pub Receiver<WebFileDialogOutcome>);

#[cfg(target_arch = "wasm32")]
#[derive(Resource, Debug)]
pub struct WebFileSender(pub Sender<WebFileDialogOutcome>);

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
    if !(HTTP_STATUS_OK_START..HTTP_STATUS_OK_END).contains(&status) {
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

#[cfg(target_arch = "wasm32")]
fn schedule_object_url_revoke(window: &web_sys::Window, url: String) {
    let url_for_cb = url.clone();
    let cb = Closure::once(move || {
        if let Err(err) = web_sys::Url::revoke_object_url(&url_for_cb) {
            bevy::log::debug!("Deferred object URL revoke note: {err:?}");
        }
    });
    match window.set_timeout_with_callback_and_timeout_and_arguments_0(
        cb.as_ref().unchecked_ref(),
        BLOB_URL_REVOKE_DELAY_MS,
    ) {
        Ok(timer_id) => {
            bevy::log::debug!("Scheduled deferred object URL revoke (timer_id={timer_id})");
            cb.forget();
        }
        Err(err) => {
            bevy::log::warn!("Failed scheduling deferred object URL revoke: {err:?}");
            if let Err(rev_err) = web_sys::Url::revoke_object_url(&url) {
                bevy::log::debug!("Immediate fallback object URL revoke note: {rev_err:?}");
            }
        }
    }
}

/// Triggers a browser binary file download (such as an offline-rendered audio file, ZIP, or JSON).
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
    parts.push(&u8_arr);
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
    match document.create_element(TAG_ANCHOR) {
        Ok(el) => {
            if let Err(e) = el.set_attribute(ATTR_HREF, &url) {
                bevy::log::warn!("Failed setting download href: {e:?}");
            }
            if let Err(e) = el.set_attribute(ATTR_DOWNLOAD, filename) {
                bevy::log::warn!("Failed setting download filename: {e:?}");
            }
            match el.dyn_into::<web_sys::HtmlElement>() {
                Ok(anchor) => {
                    if let Err(e) = anchor.style().set_property(CSS_PROP_DISPLAY, CSS_VAL_NONE) {
                        bevy::log::debug!("Failed hiding download anchor: {e:?}");
                    }
                    let body = document.body();
                    let attached = match body.as_ref() {
                        Some(b) => match b.append_child(&anchor) {
                            Ok(_) => true,
                            Err(e) => {
                                bevy::log::warn!("Failed appending download anchor to body: {e:?}");
                                false
                            }
                        },
                        None => false,
                    };
                    anchor.click();
                    if attached
                        && let Some(ref b) = body
                        && let Err(e) = b.remove_child(&anchor)
                    {
                        bevy::log::debug!("Failed removing download anchor from body: {e:?}");
                    }
                    bevy::log::info!(
                        "Triggered browser download '{filename}' ({} bytes, mime={mime_type})",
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
    schedule_object_url_revoke(&window, url);
}

#[cfg(target_arch = "wasm32")]
fn detach_input_element(input: &HtmlInputElement) {
    if let Some(parent) = input.parent_node()
        && let Err(err) = parent.remove_child(input)
    {
        bevy::log::debug!("Failed removing temporary file input from DOM: {err:?}");
    }
}

#[cfg(target_arch = "wasm32")]
fn send_dialog_outcome(tx: &Sender<WebFileDialogOutcome>, outcome: WebFileDialogOutcome) {
    if let Err(err) = tx.send(outcome) {
        bevy::log::warn!("Failed delivering web file dialog outcome: {err}");
    }
}

#[cfg(target_arch = "wasm32")]
fn read_selected_file(file: &web_sys::File, tx: Sender<WebFileDialogOutcome>) {
    let name = file.name();
    let reader = match FileReader::new() {
        Ok(r) => r,
        Err(e) => {
            bevy::log::warn!("Failed to create FileReader for web file dialog: {e:?}");
            send_dialog_outcome(&tx, WebFileDialogOutcome::Cancelled);
            return;
        }
    };
    let reader_for_load = reader.clone();
    let tx_for_load = tx.clone();
    let onload_closure = Closure::once(move |_: web_sys::Event| match reader_for_load.result() {
        Ok(result) => {
            let array_buffer = js_sys::ArrayBuffer::from(result);
            let uint8_array = js_sys::Uint8Array::new(&array_buffer);
            let mut data = vec![0u8; uint8_array.length() as usize];
            uint8_array.copy_to(&mut data);
            send_dialog_outcome(&tx_for_load, WebFileDialogOutcome::Selected { name, data });
        }
        Err(err) => {
            bevy::log::warn!("Failed reading FileReader result for '{name}': {err:?}");
            send_dialog_outcome(&tx_for_load, WebFileDialogOutcome::Cancelled);
        }
    });

    let tx_for_err = tx.clone();
    let onerror_closure = Closure::once(move |_: web_sys::Event| {
        bevy::log::warn!("Browser FileReader reported an error reading uploaded file");
        send_dialog_outcome(&tx_for_err, WebFileDialogOutcome::Cancelled);
    });

    reader.set_onload(Some(onload_closure.as_ref().unchecked_ref()));
    reader.set_onerror(Some(onerror_closure.as_ref().unchecked_ref()));
    onload_closure.forget();
    onerror_closure.forget();

    if let Err(err) = reader.read_as_array_buffer(file) {
        bevy::log::warn!("Failed starting FileReader::read_as_array_buffer: {err:?}");
        send_dialog_outcome(&tx, WebFileDialogOutcome::Cancelled);
    }
}

#[cfg(target_arch = "wasm32")]
pub fn spawn_file_dialog(accept: &str, tx: Sender<WebFileDialogOutcome>) {
    if let Err(err) = spawn_file_dialog_inner(accept, tx.clone()) {
        bevy::log::warn!("Failed to spawn web file dialog: {err}");
        send_dialog_outcome(&tx, WebFileDialogOutcome::Cancelled);
    }
}

#[cfg(target_arch = "wasm32")]
fn spawn_file_dialog_inner(accept: &str, tx: Sender<WebFileDialogOutcome>) -> Result<(), String> {
    let window = web_sys::window().ok_or_else(|| "Browser window unavailable".to_string())?;
    let document = window
        .document()
        .ok_or_else(|| "Browser document unavailable".to_string())?;

    let input_el = document
        .create_element(TAG_INPUT)
        .map_err(|e| format!("create_element('{TAG_INPUT}') failed: {e:?}"))?;
    let input: HtmlInputElement = input_el
        .dyn_into::<HtmlInputElement>()
        .map_err(|e| format!("Failed casting input to HtmlInputElement: {e:?}"))?;
    input.set_type(INPUT_TYPE_FILE);
    input.set_accept(accept);
    if let Err(e) = input.style().set_property(CSS_PROP_DISPLAY, CSS_VAL_NONE) {
        bevy::log::debug!("Failed hiding temporary file input: {e:?}");
    }
    if let Some(body) = document.body()
        && let Err(e) = body.append_child(&input)
    {
        bevy::log::warn!("Failed appending temporary file input to document body: {e:?}");
    }

    let settled = Rc::new(Cell::new(false));

    let settled_change = Rc::clone(&settled);
    let tx_change = tx.clone();
    let input_for_change = input.clone();
    let change_closure = Closure::once(move |event: web_sys::Event| {
        if settled_change.replace(true) {
            return;
        }
        detach_input_element(&input_for_change);
        let target_input = match event.target() {
            Some(target) => match target.dyn_into::<HtmlInputElement>() {
                Ok(inp) => inp,
                Err(err) => {
                    bevy::log::warn!("Change event target was not HtmlInputElement: {err:?}");
                    send_dialog_outcome(&tx_change, WebFileDialogOutcome::Cancelled);
                    return;
                }
            },
            None => input_for_change,
        };
        if let Some(files) = target_input.files()
            && let Some(file) = files.get(0)
        {
            read_selected_file(&file, tx_change);
        } else {
            send_dialog_outcome(&tx_change, WebFileDialogOutcome::Cancelled);
        }
    });

    let settled_cancel = Rc::clone(&settled);
    let input_for_cancel = input.clone();
    let cancel_closure = Closure::once(move |_: web_sys::Event| {
        if settled_cancel.replace(true) {
            return;
        }
        detach_input_element(&input_for_cancel);
        send_dialog_outcome(&tx, WebFileDialogOutcome::Cancelled);
    });

    input.set_onchange(Some(change_closure.as_ref().unchecked_ref()));
    if let Err(e) = input
        .add_event_listener_with_callback(EVENT_CANCEL, cancel_closure.as_ref().unchecked_ref())
    {
        bevy::log::debug!("Browser does not support input 'cancel' listener: {e:?}");
    }
    change_closure.forget();
    cancel_closure.forget();

    input.click();
    Ok(())
}
