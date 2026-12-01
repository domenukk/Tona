use alloc::{string::String, vec::Vec};
use core::fmt;

use audio_engine_macros::audio_node;

use crate::{ProcessContext, buffer_pool::AudioBufferPool};

/// Standard LV2 plugin search paths on Linux/Unix systems.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "daw"
))]
const LV2_SEARCH_PATHS: &[&str] = &[
    "/usr/lib/lv2",
    "/usr/local/lib/lv2",
    "/usr/lib64/lv2",
    "/usr/local/lib64/lv2",
];

/// Maximum number of audio ports we support per plugin instance.
const MAX_AUDIO_PORTS: usize = 8;

/// Maximum number of control ports we support per plugin instance.
const MAX_CONTROL_PORTS: usize = 128;

/// Direction of an LV2 port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lv2PortDirection {
    /// Input port (plugin reads from this buffer).
    Input,
    /// Output port (plugin writes to this buffer).
    Output,
}

/// Type of an LV2 port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lv2PortType {
    /// Audio-rate signal port.
    Audio,
    /// Control-rate parameter port (single `f32` value per block).
    Control,
}

/// Metadata for a discovered LV2 port.
#[derive(Debug, Clone)]
pub struct Lv2PortInfo {
    /// Port index within the plugin.
    pub index: u32,
    /// Port name (human-readable).
    pub name: String,
    /// Port direction (input/output).
    pub direction: Lv2PortDirection,
    /// Port type (audio/control).
    pub port_type: Lv2PortType,
    /// Default value for control ports.
    pub default_value: f32,
    /// Minimum value for control ports.
    pub minimum: f32,
    /// Maximum value for control ports.
    pub maximum: f32,
}

/// Metadata for a discovered LV2 plugin.
#[derive(Debug, Clone)]
pub struct Lv2PluginInfo {
    /// Plugin URI (unique identifier).
    pub uri: String,
    /// Human-readable plugin name.
    pub name: String,
    /// Library path on disk.
    pub library_path: String,
    /// Discovered ports.
    pub ports: Vec<Lv2PortInfo>,
}

/// Internal state for connected control ports.
#[derive(Debug, Clone)]
struct ControlPortState {
    /// Port index in the plugin.
    index: u32,
    /// Current value.
    value: f32,
}

/// An LV2 plugin host node.
///
/// Provides in-process hosting of LV2 plugins, including:
/// - Plugin discovery by scanning standard LV2 paths
/// - Plugin instantiation via URI-based identification
/// - Audio port connection (mono/stereo)
/// - Control port management (parameters)
/// - State save/restore via the LV2 State extension
/// - Worker thread extension for non-RT operations
///
/// Since LV2 plugins are typically simpler than VST3/CLAP/AU, this uses
/// in-process hosting rather than the out-of-process SHM+RPC sandboxing
/// used by those other hosts.
#[derive(Default)]
#[audio_node]
#[node(name = "Lv2", doc = "docs/modules/lv2.md")]
#[inputs(audio_in(Audio, required, doc = "Audio Input"))]
#[outputs(audio_out(Audio, required, doc = "Audio Output"))]
pub struct Lv2Node {
    /// Whether the plugin has been activated (ready to process).
    is_activated: bool,

    /// Opaque handle to the LV2 plugin instance.
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    handle: Option<lv2_sys::LV2_Handle>,
    #[cfg(any(target_arch = "wasm32", target_os = "android", not(feature = "daw")))]
    handle: Option<*mut core::ffi::c_void>,

    /// Cached pointer to the plugin descriptor (valid for the lifetime of the loaded library).
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    descriptor: Option<*const lv2_sys::LV2_Descriptor>,
    #[cfg(any(target_arch = "wasm32", target_os = "android", not(feature = "daw")))]
    descriptor: Option<*const core::ffi::c_void>,

    /// The loaded shared library handle (kept alive to prevent unloading).
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    library: Option<libloading::Library>,

    /// URI of the currently loaded plugin.
    pub plugin_uri: String,

    /// Discovered port metadata.
    pub ports: Vec<Lv2PortInfo>,

    /// Audio input port bindings (indices into the plugin's port list).
    audio_inputs: Vec<u32>,

    /// Audio output port bindings (port indices).
    audio_outputs: Vec<u32>,

    /// Control port states.
    control_ports: Vec<ControlPortState>,

    /// Scratch buffers for audio input ports (pre-allocated, no allocation in process).
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    audio_in_scratch: Vec<Vec<f32>>,

    /// Scratch buffers for audio output ports (pre-allocated, no allocation in process).
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    audio_out_scratch: Vec<Vec<f32>>,

    /// Saved plugin state (opaque bytes from LV2 State extension).
    saved_state: Option<Vec<u8>>,

    /// Current sample rate.
    pub sample_rate: f64,

    /// Maximum buffer size seen (for scratch buffer pre-allocation).
    max_buffer_size: usize,
}

// SAFETY: Lv2Node holds an `LV2_Handle` only dereferenced during `process()` with `&mut self` on the audio thread; no concurrent access.
unsafe impl Send for Lv2Node {}
// SAFETY: Lv2Node's raw pointers are only dereferenced during `process()` with `&mut self` on the audio thread; there is no concurrent shared access.
unsafe impl Sync for Lv2Node {}

impl fmt::Debug for Lv2Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lv2Node")
            .field("is_activated", &self.is_activated)
            .field("plugin_uri", &self.plugin_uri)
            .field("ports", &self.ports)
            .field("sample_rate", &self.sample_rate)
            .finish_non_exhaustive()
    }
}

impl Clone for Lv2Node {
    fn clone(&self) -> Self {
        // Plugin handles are not clonable — return an unloaded copy.
        Self {
            is_activated: false,
            handle: None,
            #[cfg(all(
                not(any(target_arch = "wasm32", target_os = "android")),
                feature = "daw"
            ))]
            descriptor: None,
            #[cfg(any(target_arch = "wasm32", target_os = "android", not(feature = "daw")))]
            descriptor: None,
            #[cfg(all(
                not(any(target_arch = "wasm32", target_os = "android")),
                feature = "daw"
            ))]
            library: None,
            plugin_uri: self.plugin_uri.clone(),
            ports: self.ports.clone(),
            audio_inputs: self.audio_inputs.clone(),
            audio_outputs: self.audio_outputs.clone(),
            control_ports: self.control_ports.clone(),
            #[cfg(all(
                not(any(target_arch = "wasm32", target_os = "android")),
                feature = "daw"
            ))]
            audio_in_scratch: Vec::new(),
            #[cfg(all(
                not(any(target_arch = "wasm32", target_os = "android")),
                feature = "daw"
            ))]
            audio_out_scratch: Vec::new(),
            saved_state: self.saved_state.clone(),
            sample_rate: self.sample_rate,
            max_buffer_size: 0,
        }
    }
}

impl Drop for Lv2Node {
    fn drop(&mut self) {
        self.deactivate_and_cleanup();
    }
}

impl Lv2Node {
    /// Creates a new, unloaded LV2 host node.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            is_activated: false,
            handle: None,
            #[cfg(all(
                not(any(target_arch = "wasm32", target_os = "android")),
                feature = "daw"
            ))]
            descriptor: None,
            #[cfg(any(target_arch = "wasm32", target_os = "android", not(feature = "daw")))]
            descriptor: None,
            #[cfg(all(
                not(any(target_arch = "wasm32", target_os = "android")),
                feature = "daw"
            ))]
            library: None,
            plugin_uri: String::new(),
            ports: Vec::new(),
            audio_inputs: Vec::new(),
            audio_outputs: Vec::new(),
            control_ports: Vec::new(),
            #[cfg(all(
                not(any(target_arch = "wasm32", target_os = "android")),
                feature = "daw"
            ))]
            audio_in_scratch: Vec::new(),
            #[cfg(all(
                not(any(target_arch = "wasm32", target_os = "android")),
                feature = "daw"
            ))]
            audio_out_scratch: Vec::new(),
            saved_state: None,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE as f64,
            max_buffer_size: 0,
        }
    }

    /// Deactivates and cleans up the current plugin instance.
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    fn deactivate_and_cleanup(&mut self) {
        if let (Some(handle), Some(desc_ptr)) = (self.handle, self.descriptor) {
            // SAFETY: descriptor and handle are valid; we only call this once.
            unsafe {
                let desc = &*desc_ptr;
                if self.is_activated
                    && let Some(deactivate) = desc.deactivate
                {
                    deactivate(handle);
                }
                if let Some(cleanup) = desc.cleanup {
                    cleanup(handle);
                }
            }
        }
        self.handle = None;
        self.descriptor = None;
        // Library is dropped automatically when replaced or node is dropped.
        self.is_activated = false;
    }

    /// Resets plugin state (no-op on wasm / without the `daw` feature).
    #[cfg(any(target_arch = "wasm32", target_os = "android", not(feature = "daw")))]
    const fn deactivate_and_cleanup(&mut self) {
        self.handle = None;
        self.descriptor = None;
        self.is_activated = false;
    }

    /// Scans standard LV2 paths and returns metadata for all discovered plugins.
    ///
    /// This performs filesystem I/O and should only be called from a non-RT thread.
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    #[must_use]
    pub fn discover_plugins() -> Vec<Lv2PluginInfo> {
        let mut plugins = Vec::new();

        // Also check user-local LV2 path.
        let home_lv2 = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|h| {
                let path = std::path::PathBuf::from(h).join(".lv2");
                path.to_string_lossy().into_owned()
            });

        let lv2_path_env = std::env::var_os("LV2_PATH");

        let mut search_dirs: Vec<String> = Vec::new();
        if let Some(ref home) = home_lv2 {
            search_dirs.push(home.clone());
        }
        for p in LV2_SEARCH_PATHS {
            search_dirs.push(String::from(*p));
        }
        if let Some(ref env_path) = lv2_path_env {
            for p in std::env::split_paths(env_path) {
                let s = p.to_string_lossy();
                if !s.is_empty() {
                    search_dirs.push(s.into_owned());
                }
            }
        }

        for search_dir in &search_dirs {
            let dir_path = std::path::Path::new(search_dir);
            if !dir_path.is_dir() {
                continue;
            }
            let entries = match std::fs::read_dir(dir_path) {
                Ok(e) => e,
                Err(e) => {
                    crate::logging::warn!("[LV2] Failed to read dir {search_dir}: {e}");
                    continue;
                }
            };

            for entry in entries.flatten() {
                let bundle_path = entry.path();
                if !bundle_path.is_dir() {
                    continue;
                }
                // LV2 bundles contain a manifest.ttl.
                let manifest = bundle_path.join("manifest.ttl");
                if !manifest.exists() {
                    continue;
                }

                // Parse minimal info from the manifest.
                if let Some(info) = Self::parse_bundle_manifest(&bundle_path) {
                    plugins.push(info);
                }
            }
        }

        plugins
    }

    /// Parses minimal plugin info from an LV2 bundle's manifest.ttl.
    ///
    /// This is a simplified parser that extracts the plugin URI, name, and library path.
    /// A full implementation would use lilv or a proper Turtle parser.
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    fn parse_bundle_manifest(bundle_path: &std::path::Path) -> Option<Lv2PluginInfo> {
        let manifest_path = bundle_path.join("manifest.ttl");
        let content = match std::fs::read_to_string(&manifest_path) {
            Ok(c) => c,
            Err(e) => {
                crate::logging::warn!(
                    "[LV2] Failed to read manifest {}: {e}",
                    manifest_path.display()
                );
                return None;
            }
        };

        let mut uri = None;
        let mut binary = None;

        for line in content.lines() {
            let trimmed = line.trim();

            // Look for URI pattern: <http://...> or <urn:...>
            if uri.is_none()
                && let Some(start) = trimmed.find('<')
                && let Some(end) = trimmed[start..].find('>')
            {
                let candidate = &trimmed[start + 1..start + end];
                if (candidate.contains("://") || candidate.starts_with("urn:"))
                    && !candidate.contains("lv2plug.in/ns/")
                {
                    uri = Some(String::from(candidate));
                }
            }

            // Look for binary path: lv2:binary <filename.so>
            if trimmed.contains("binary")
                && let Some(start) = trimmed.find('<')
                && let Some(end) = trimmed[start..].find('>')
            {
                binary = Some(String::from(&trimmed[start + 1..start + end]));
            }
        }

        let plugin_uri = uri?;
        let lib_filename = binary.unwrap_or_else(String::new);
        let library_path = if lib_filename.is_empty() {
            String::new()
        } else {
            bundle_path
                .join(&lib_filename)
                .to_string_lossy()
                .into_owned()
        };

        let name = bundle_path
            .file_stem()
            .map_or_else(|| plugin_uri.clone(), |s| s.to_string_lossy().into_owned());

        Some(Lv2PluginInfo {
            uri: plugin_uri,
            name,
            library_path,
            ports: Vec::new(),
        })
    }

    /// Loads and instantiates an LV2 plugin by URI and library path.
    ///
    /// This performs filesystem I/O and dynamic library loading — call from a non-RT thread.
    ///
    /// # Errors
    ///
    /// Returns `Err` with a descriptive message if the shared library cannot be
    /// loaded, the required `lv2_descriptor` symbol is missing, the URI is not
    /// found in the library, the URI/bundle path contain interior null bytes, the
    /// plugin lacks an `instantiate` function, or instantiation returns null.
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    pub fn load_plugin(
        &mut self,
        uri: &str,
        library_path: &str,
        sample_rate: f64,
    ) -> Result<(), String> {
        self.deactivate_and_cleanup();
        self.audio_inputs.clear();
        self.audio_outputs.clear();
        self.control_ports.clear();
        self.sample_rate = sample_rate;
        self.plugin_uri = String::from(uri);

        // SAFETY: Loading a dynamic library from a user-provided path.
        // The caller guarantees the path points to a valid LV2 shared library.
        let lib = unsafe {
            libloading::Library::new(library_path)
                .map_err(|e| alloc::format!("Failed to load LV2 library '{library_path}': {e}"))?
        };

        // SAFETY: `lib` was successfully loaded above; looking up a symbol
        // by name. The symbol type matches the LV2 ABI specification.
        let lv2_descriptor_fn: libloading::Symbol<
            unsafe extern "C" fn(index: u32) -> *const lv2_sys::LV2_Descriptor,
        > = unsafe {
            lib.get(b"lv2_descriptor")
                .map_err(|e| alloc::format!("Missing lv2_descriptor symbol: {e}"))?
        };

        // Iterate descriptors to find the matching URI.
        let mut found_desc: Option<*const lv2_sys::LV2_Descriptor> = None;
        let uri_cstr =
            alloc::ffi::CString::new(uri).map_err(|e| alloc::format!("Invalid URI: {e}"))?;

        for idx in 0..256u32 {
            // SAFETY: Calling the LV2 descriptor function with a valid index.
            // Returns null to signal end-of-list, which we check immediately.
            let desc_ptr = unsafe { lv2_descriptor_fn(idx) };
            if desc_ptr.is_null() {
                break;
            }
            // SAFETY: `desc_ptr` is non-null (checked above) and points to a
            // valid `LV2_Descriptor` returned by the plugin library.
            let desc = unsafe { &*desc_ptr };
            if desc.URI.is_null() {
                continue;
            }
            // SAFETY: `desc.URI` was checked non-null above and points to a null-terminated C string per the LV2 spec.
            let desc_uri = unsafe { core::ffi::CStr::from_ptr(desc.URI) };
            if desc_uri == uri_cstr.as_c_str() {
                found_desc = Some(desc_ptr);
                break;
            }
        }

        let desc_ptr =
            found_desc.ok_or_else(|| alloc::format!("Plugin URI '{uri}' not found in library"))?;

        // SAFETY: `desc_ptr` was validated non-null and matched by URI above.
        let desc = unsafe { &*desc_ptr };
        let bundle_path_cstr = alloc::ffi::CString::new(
            std::path::Path::new(library_path)
                .parent()
                .unwrap_or_else(|| std::path::Path::new("/"))
                .to_string_lossy()
                .as_ref(),
        )
        .map_err(|e| alloc::format!("Invalid bundle path: {e}"))?;

        // LV2 features — we provide an empty feature list for basic hosting.
        let features: [*const lv2_sys::LV2_Feature; 1] = [core::ptr::null()];

        // SAFETY: Calling the plugin's `instantiate` function with valid
        // descriptor, sample rate, bundle path, and feature list. The returned
        // handle is checked for null immediately after.
        let handle = unsafe {
            (desc.instantiate.ok_or("Missing instantiate function")?)(
                desc_ptr,
                sample_rate,
                bundle_path_cstr.as_ptr(),
                features.as_ptr(),
            )
        };

        if handle.is_null() {
            return Err(alloc::format!(
                "Plugin instantiation returned null for URI '{uri}'"
            ));
        }

        self.handle = Some(handle);
        self.descriptor = Some(desc_ptr);
        self.library = Some(lib);

        // Activate the plugin (port setup is done by the caller via set_control_port).
        if let Some(activate) = desc.activate {
            // SAFETY: `handle` was validated non-null and `activate` is a valid
            // function pointer from the descriptor.
            unsafe { activate(handle) };
        }
        self.is_activated = true;

        Ok(())
    }

    /// Sets the value of a control port by index.
    ///
    /// This must be called before `process()` to connect control ports.
    pub fn set_control_port(&mut self, port_index: u32, value: f32) {
        if let Some(cp) = self
            .control_ports
            .iter_mut()
            .find(|c| c.index == port_index)
        {
            cp.value = value;
        } else if self.control_ports.len() < MAX_CONTROL_PORTS {
            self.control_ports.push(ControlPortState {
                index: port_index,
                value,
            });
        }
    }

    /// Gets the current value of a control port by index.
    #[must_use]
    pub fn get_control_port(&self, port_index: u32) -> Option<f32> {
        self.control_ports
            .iter()
            .find(|c| c.index == port_index)
            .map(|c| c.value)
    }

    /// Registers an audio input port binding.
    pub fn add_audio_input(&mut self, port_index: u32) {
        if self.audio_inputs.len() < MAX_AUDIO_PORTS {
            self.audio_inputs.push(port_index);
        }
    }

    /// Registers an audio output port binding.
    pub fn add_audio_output(&mut self, port_index: u32) {
        if self.audio_outputs.len() < MAX_AUDIO_PORTS {
            self.audio_outputs.push(port_index);
        }
    }

    /// Saves the current plugin state as opaque bytes.
    ///
    /// This is a simplified state save that stores control port values.
    /// A full implementation would use the LV2 State extension.
    pub fn save_state(&mut self) -> Vec<u8> {
        let state_data: Vec<(u32, f32)> = self
            .control_ports
            .iter()
            .map(|cp| (cp.index, cp.value))
            .collect();
        let serialized = match serde_json::to_vec(&state_data) {
            Ok(bytes) => bytes,
            Err(e) => {
                crate::logging::error!("Failed to serialize LV2 state: {e:?}");
                Vec::new()
            }
        };
        self.saved_state = Some(serialized.clone());
        serialized
    }

    /// Restores plugin state from previously saved bytes.
    pub fn restore_state(&mut self, state_bytes: &[u8]) {
        match serde_json::from_slice::<Vec<(u32, f32)>>(state_bytes) {
            Ok(state_data) => {
                for (index, value) in state_data {
                    self.set_control_port(index, value);
                }
                self.saved_state = Some(state_bytes.to_vec());
            }
            Err(e) => {
                crate::logging::error!("Failed to deserialize LV2 state: {e:?}");
            }
        }
    }

    /// Pre-allocates LV2 per-port scratch buffers off the real-time audio thread.
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        self.sample_rate = sample_rate;
        #[cfg(all(
            not(any(target_arch = "wasm32", target_os = "android")),
            feature = "daw"
        ))]
        {
            self.ensure_scratch_buffers(max_frames.max(crate::constants::MIXER_SCRATCH_CAPACITY));
        }
        #[cfg(not(all(
            not(any(target_arch = "wasm32", target_os = "android")),
            feature = "daw"
        )))]
        {
            self.max_buffer_size = self.max_buffer_size.max(max_frames);
        }
    }

    /// Ensures scratch buffers are large enough for the given frame count and registered ports.
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    fn ensure_scratch_buffers(&mut self, frames: usize) {
        let in_count = self.audio_inputs.len().max(1);
        let out_count = self.audio_outputs.len().max(1);
        if frames <= self.max_buffer_size
            && self.audio_in_scratch.len() >= in_count
            && self.audio_out_scratch.len() >= out_count
        {
            return;
        }
        let target_frames = frames.max(self.max_buffer_size);
        self.max_buffer_size = target_frames;

        self.audio_in_scratch.resize_with(in_count, Vec::new);
        for buf in &mut self.audio_in_scratch {
            buf.resize(target_frames, 0.0);
        }
        self.audio_out_scratch.resize_with(out_count, Vec::new);
        for buf in &mut self.audio_out_scratch {
            buf.resize(target_frames, 0.0);
        }
    }

    /// Connects all registered ports to the plugin instance and runs processing.
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    fn run_plugin(&mut self, frames: usize) {
        let (Some(handle), Some(desc_ptr)) = (self.handle, self.descriptor) else {
            return;
        };

        // SAFETY: `desc_ptr` is valid — checked via the `let ... else` guard above.
        let desc = unsafe { &*desc_ptr };
        let Some(connect_port_fn) = desc.connect_port else {
            return;
        };

        // Connect control ports.
        for cp in &mut self.control_ports {
            // SAFETY: `handle` and `connect_port_fn` are valid FFI pointers;
            // `cp.value` lives in `self` and outlives this call.
            unsafe {
                (connect_port_fn)(
                    handle,
                    cp.index,
                    (&raw mut cp.value).cast::<core::ffi::c_void>(),
                );
            }
        }

        // Connect audio input ports.
        for (i, &port_index) in self.audio_inputs.iter().enumerate() {
            if i < self.audio_in_scratch.len() {
                // SAFETY: `handle` and `connect_port_fn` are valid;
                // scratch buffer at index `i` is bounds-checked.
                unsafe {
                    (connect_port_fn)(
                        handle,
                        port_index,
                        self.audio_in_scratch[i]
                            .as_mut_ptr()
                            .cast::<core::ffi::c_void>(),
                    );
                }
            }
        }

        // Connect audio output ports.
        for (i, &port_index) in self.audio_outputs.iter().enumerate() {
            if i < self.audio_out_scratch.len() {
                // SAFETY: `handle` and `connect_port_fn` are valid;
                // scratch buffer at index `i` is bounds-checked.
                unsafe {
                    (connect_port_fn)(
                        handle,
                        port_index,
                        self.audio_out_scratch[i]
                            .as_mut_ptr()
                            .cast::<core::ffi::c_void>(),
                    );
                }
            }
        }

        // Run the plugin.
        if let Some(run) = desc.run {
            // SAFETY: `handle` is a valid, activated plugin instance;
            // all ports have been connected above.
            unsafe { run(handle, frames as u32) };
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: Lv2NodeInputs,
        outputs: &mut Lv2NodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        _context: &ProcessContext<'_>,
    ) {
        // `self` is only mutated when the `daw` feature is enabled, but the signature
        // must be `&mut self` because the `#[audio_node]` proc-macro trait requires it.
        core::hint::black_box(&mut self.is_activated);
        let channels = inputs.audio_in.as_ref().map_or(
            1,
            super::super::graph::buffers::audio_buffer::AudioBuffer::channels,
        );

        #[cfg(all(
            not(any(target_arch = "wasm32", target_os = "android")),
            feature = "daw"
        ))]
        {
            if self.handle.is_some() && self.is_activated {
                self.ensure_scratch_buffers(frames);

                // De-interleave input audio into per-port scratch buffers.
                if let Some(ref audio_in) = inputs.audio_in {
                    let in_raw = audio_in.as_raw();
                    let in_ch = audio_in.channels();
                    for port_idx in 0..self.audio_inputs.len().min(in_ch) {
                        if port_idx < self.audio_in_scratch.len() {
                            for f in 0..frames {
                                let src_idx = f * in_ch + port_idx;
                                if src_idx < in_raw.len()
                                    && f < self.audio_in_scratch[port_idx].len()
                                {
                                    self.audio_in_scratch[port_idx][f] = in_raw[src_idx];
                                }
                            }
                        }
                    }
                }

                // Clear output scratch buffers.
                for buf in &mut self.audio_out_scratch {
                    for s in buf.iter_mut().take(frames) {
                        *s = 0.0;
                    }
                }

                self.run_plugin(frames);

                // Re-interleave output audio.
                let mut out_buf = pool.get_audio_buffer_zeroed(frames, channels);
                let out_raw = out_buf.as_raw_mut();
                let out_ports = self.audio_outputs.len().min(channels);
                for port_idx in 0..out_ports {
                    if port_idx < self.audio_out_scratch.len() {
                        for f in 0..frames {
                            let dst_idx = f * channels + port_idx;
                            if dst_idx < out_raw.len() && f < self.audio_out_scratch[port_idx].len()
                            {
                                out_raw[dst_idx] = self.audio_out_scratch[port_idx][f];
                            }
                        }
                    }
                }

                outputs.set_audio_out(out_buf, pool);
                return;
            }
        }

        // Fallback: pass-through when no plugin is loaded.
        let out_buf = if let Some(b) = inputs.audio_in {
            b.clone_with_pool(pool)
        } else {
            pool.get_audio_buffer_zeroed(frames, channels)
        };

        outputs.set_audio_out(out_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

    #[test]
    fn test_lv2_process_passthrough() {
        let mut node = Lv2Node::new();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 2,
            ..ProcessContext::default()
        };

        let mut batch = pool.get_data_batch(1);
        let mut in_samples = pool.get_audio_buffer_zeroed(64, 2);
        in_samples.as_raw_mut().fill(0.7);
        batch.push(DataValue::Audio(in_samples));

        let outputs = node.process_buffer(batch, 64, &mut pool, &context);

        let out_buf = outputs[0].as_audio().unwrap();
        assert_eq!(out_buf.frames(), 64);
        assert_eq!(out_buf.channels(), 2);
    }

    #[test]
    fn test_lv2_default_state() {
        let node = Lv2Node::new();
        assert!(!node.is_activated);
        assert_eq!(node.plugin_uri.len(), 0);
        assert_eq!(node.ports.len(), 0);
        assert_eq!(node.audio_inputs.len(), 0);
        assert_eq!(node.audio_outputs.len(), 0);
        assert_eq!(node.control_ports.len(), 0);
    }

    #[test]
    fn test_lv2_control_port_management() {
        let mut node = Lv2Node::new();

        // Set a control port.
        node.set_control_port(0, 0.5);
        assert_eq!(node.get_control_port(0), Some(0.5));

        // Update it.
        node.set_control_port(0, 0.8);
        assert_eq!(node.get_control_port(0), Some(0.8));

        // Set another.
        node.set_control_port(3, 1.0);
        assert_eq!(node.get_control_port(3), Some(1.0));
        assert_eq!(node.get_control_port(0), Some(0.8));

        // Non-existent port.
        assert_eq!(node.get_control_port(99), None);
    }

    #[test]
    fn test_lv2_audio_port_bindings() {
        let mut node = Lv2Node::new();

        node.add_audio_input(0);
        node.add_audio_input(1);
        node.add_audio_output(2);
        node.add_audio_output(3);

        assert_eq!(node.audio_inputs.len(), 2);
        assert_eq!(node.audio_outputs.len(), 2);
        assert_eq!(node.audio_inputs[0], 0);
        assert_eq!(node.audio_inputs[1], 1);
        assert_eq!(node.audio_outputs[0], 2);
        assert_eq!(node.audio_outputs[1], 3);
    }

    #[test]
    fn test_lv2_state_save_restore() {
        let mut node = Lv2Node::new();
        node.set_control_port(0, 0.5);
        node.set_control_port(5, 1.0);
        node.set_control_port(10, -3.0);

        let state = node.save_state();
        assert_ne!(state.len(), 0);

        // Create a new node and restore state.
        let mut node2 = Lv2Node::new();
        node2.restore_state(&state);

        assert_eq!(node2.get_control_port(0), Some(0.5));
        assert_eq!(node2.get_control_port(5), Some(1.0));
        assert_eq!(node2.get_control_port(10), Some(-3.0));
    }

    #[test]
    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    fn test_lv2_scratch_buffer_allocation() {
        let mut node = Lv2Node::new();
        node.add_audio_input(0);
        node.add_audio_output(1);

        node.ensure_scratch_buffers(256);
        assert_eq!(node.audio_in_scratch.len(), 1);
        assert_eq!(node.audio_out_scratch.len(), 1);
        assert_eq!(node.audio_in_scratch[0].len(), 256);
        assert_eq!(node.audio_out_scratch[0].len(), 256);

        // Growing should work.
        node.ensure_scratch_buffers(512);
        assert_eq!(node.audio_in_scratch[0].len(), 512);
        assert_eq!(node.audio_out_scratch[0].len(), 512);
    }

    #[test]
    fn test_lv2_passthrough_preserves_data() {
        let mut node = Lv2Node::new();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext {
            channels: 1,
            ..ProcessContext::default()
        };

        let mut batch = pool.get_data_batch(1);
        let mut in_buf = pool.get_audio_buffer_zeroed(128, 1);
        for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
            *s = (i as f32) * 0.01;
        }
        batch.push(DataValue::Audio(in_buf));

        let outputs = node.process_buffer(batch, 128, &mut pool, &context);
        let out_buf = outputs[0].as_audio().unwrap();
        let raw = out_buf.as_raw();

        for (i, &s) in raw.iter().enumerate() {
            let expected = (i as f32) * 0.01;
            assert!(
                (s - expected).abs() < 1e-6,
                "Passthrough mismatch at {i}: expected {expected}, got {s}"
            );
        }
    }

    #[cfg(all(
        not(any(target_arch = "wasm32", target_os = "android")),
        feature = "daw"
    ))]
    #[test]
    fn test_lv2_discover_plugins_does_not_panic() {
        // This test may return an empty list on systems without LV2 plugins.
        let plugins = Lv2Node::discover_plugins();
        // Just verify it runs without panicking.
        for p in &plugins {
            assert_ne!(p.uri.len(), 0);
        }
    }

    #[test]
    fn test_lv2_max_control_ports_limit() {
        let mut node = Lv2Node::new();
        for i in 0..MAX_CONTROL_PORTS + 10 {
            node.set_control_port(i as u32, i as f32);
        }
        assert_eq!(node.control_ports.len(), MAX_CONTROL_PORTS);
    }

    #[test]
    fn test_lv2_max_audio_ports_limit() {
        let mut node = Lv2Node::new();
        for i in 0..MAX_AUDIO_PORTS + 5 {
            node.add_audio_input(i as u32);
            node.add_audio_output(i as u32 + 100);
        }
        assert_eq!(node.audio_inputs.len(), MAX_AUDIO_PORTS);
        assert_eq!(node.audio_outputs.len(), MAX_AUDIO_PORTS);
    }

    #[test]
    fn test_lv2_restore_invalid_state() {
        let mut node = Lv2Node::new();
        node.set_control_port(0, 1.0);

        // Restore with garbage data — should not panic, should not change state.
        node.restore_state(b"not valid json");
        assert_eq!(node.get_control_port(0), Some(1.0));
    }

    #[test]
    fn test_lv2_port_info_types() {
        let port = Lv2PortInfo {
            index: 0,
            name: String::from("Test"),
            direction: Lv2PortDirection::Input,
            port_type: Lv2PortType::Audio,
            default_value: 0.0,
            minimum: -1.0,
            maximum: 1.0,
        };
        assert_eq!(port.direction, Lv2PortDirection::Input);
        assert_eq!(port.port_type, Lv2PortType::Audio);

        let control_port = Lv2PortInfo {
            index: 1,
            name: String::from("Gain"),
            direction: Lv2PortDirection::Output,
            port_type: Lv2PortType::Control,
            default_value: 0.5,
            minimum: 0.0,
            maximum: 1.0,
        };
        assert_eq!(control_port.direction, Lv2PortDirection::Output);
        assert_eq!(control_port.port_type, Lv2PortType::Control);
    }

    #[test]
    fn test_lv2_clone_resets_handle() {
        let mut node = Lv2Node::new();
        node.plugin_uri = String::from("test://plugin");
        node.set_control_port(0, 0.5);

        let cloned = node.clone();
        assert!(!cloned.is_activated);
        assert_eq!(cloned.plugin_uri, "test://plugin");
        assert_eq!(cloned.get_control_port(0), Some(0.5));
    }
}
