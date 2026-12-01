//! Pre-allocated, zero-RT-allocation CLAP plugin FFI backend for `tonband-clap-host`.

use std::{
    ffi::{CStr, CString, c_char, c_void},
    io::Cursor,
    sync::atomic::Ordering,
};

use audio_engine::modules::plugin_host_common::{
    DEFAULT_AUDIO_RATE_MOD_STRIDE, MAX_MOD_SLOTS, MAX_PLANAR_CHANNELS, MAX_PLANAR_FRAMES,
    MIDI_IN_RING_CAPACITY, PARAM_IN_RING_CAPACITY, PluginControlStatus, PluginParamDescriptor,
    PluginShmDaemonView, SHM_MIDI_STATUS_NOTE_EXPRESSION, ShmMidiEvent, ShmParamEvent,
    ShmTransport,
};
use clap_sys::{
    audio_buffer::clap_audio_buffer,
    events::{
        CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_MIDI, CLAP_EVENT_NOTE_EXPRESSION, CLAP_EVENT_NOTE_OFF,
        CLAP_EVENT_NOTE_ON, CLAP_EVENT_PARAM_VALUE, CLAP_TRANSPORT_HAS_BEATS_TIMELINE,
        CLAP_TRANSPORT_HAS_TEMPO, CLAP_TRANSPORT_HAS_TIME_SIGNATURE, CLAP_TRANSPORT_IS_LOOP_ACTIVE,
        CLAP_TRANSPORT_IS_PLAYING, CLAP_TRANSPORT_IS_RECORDING, clap_event_header, clap_event_midi,
        clap_event_note, clap_event_note_expression, clap_event_param_value, clap_event_transport,
        clap_input_events, clap_output_events,
    },
    ext::{
        audio_ports::{CLAP_EXT_AUDIO_PORTS, clap_audio_port_info, clap_plugin_audio_ports},
        gui::clap_plugin_gui,
        latency::clap_plugin_latency,
        note_ports::{CLAP_EXT_NOTE_PORTS, clap_plugin_note_ports},
        params::{CLAP_EXT_PARAMS, clap_param_info, clap_plugin_params},
        state::clap_plugin_state,
        tail::clap_plugin_tail,
    },
    fixedpoint::CLAP_BEATTIME_FACTOR,
    plugin::clap_plugin,
    stream::{clap_istream, clap_ostream},
};
use libloading::{Library, Symbol};

use crate::clap_events::{
    ClapInEvents, ClapOutEvents, clap_in_events_get, clap_in_events_size, clap_out_events_try_push,
    state_read_fn, state_write_fn,
};

const DEFAULT_SAMPLE_RATE_HZ: f64 = 48_000.0;
const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;
const MAX_CLAP_BUSES: usize = 8;

/// Converts a C string buffer (`[c_char; N]`) into an owned Rust `String`.
#[must_use]
pub fn c_char_buf_to_string(buf: &[c_char]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let bytes: Vec<u8> = buf[..len].iter().map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Converts a nullable `*const c_char` pointer into an owned Rust `String`.
///
/// # Safety
///
/// If non-null, `ptr` must point to a valid NUL-terminated C string.
#[must_use]
pub unsafe fn c_str_ptr_to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: Caller guarantees `ptr` is NUL-terminated when non-null.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

/// Queries a CLAP extension pointer by name.
///
/// # Safety
///
/// `plugin` must be a valid initialized `clap_plugin` handle.
#[must_use]
pub unsafe fn get_extension_ptr(
    plugin: *mut clap_plugin,
    ext_name: &CStr,
) -> Option<*const c_void> {
    // SAFETY: Caller guarantees `plugin` is valid.
    let get_ext = unsafe { (*plugin).get_extension }?;
    // SAFETY: Calling CLAP `get_extension` with valid plugin and CStr.
    let ptr = unsafe { get_ext(plugin, ext_name.as_ptr()) };
    if ptr.is_null() { None } else { Some(ptr) }
}

/// Loads and initializes a CLAP plugin library, returning `(plugin, entry, library)`.
///
/// # Errors
///
/// Returns an error string if the library or CLAP symbols fail to initialize.
pub fn init_clap_plugin(
    path: &str,
) -> Result<
    (
        *mut clap_plugin,
        *const clap_sys::entry::clap_plugin_entry,
        Library,
    ),
    String,
> {
    const extern "C" fn get_extension(
        _host: *const clap_sys::host::clap_host,
        _ext_id: *const c_char,
    ) -> *const c_void {
        std::ptr::null()
    }
    const extern "C" fn noop_host_cb(_host: *const clap_sys::host::clap_host) {}

    static HOST: clap_sys::host::clap_host = clap_sys::host::clap_host {
        clap_version: clap_sys::version::CLAP_VERSION,
        host_data: std::ptr::null_mut(),
        name: c"Tona".as_ptr().cast::<c_char>(),
        vendor: c"Tona".as_ptr().cast::<c_char>(),
        url: c"https://tona.studio".as_ptr().cast::<c_char>(),
        version: c"0.1.0".as_ptr().cast::<c_char>(),
        get_extension: Some(get_extension),
        request_restart: Some(noop_host_cb),
        request_process: Some(noop_host_cb),
        request_callback: Some(noop_host_cb),
    };

    // SAFETY: Caller supplies a path to a CLAP shared library to load dynamically.
    let lib = unsafe { Library::new(path) }.map_err(|err| format!("Library::new failed: {err}"))?;
    // SAFETY: Looking up standard `clap_entry` symbol in loaded CLAP plugin library.
    let entry_sym: Symbol<'_, *const clap_sys::entry::clap_plugin_entry> =
        unsafe { lib.get(b"clap_entry\0") }.map_err(|err| format!("missing clap_entry: {err}"))?;
    let entry = *entry_sym;
    if entry.is_null() {
        return Err("clap_entry is null".to_string());
    }

    let path_cstr = CString::new(path).map_err(|err| format!("invalid path NUL: {err}"))?;
    // SAFETY: `entry` is verified non-null above.
    if let Some(init_fn) = unsafe { (*entry).init }
        // SAFETY: Calling `clap_entry.init` with a valid NUL-terminated path.
        && !unsafe { init_fn(path_cstr.as_ptr()) }
    {
        return Err("clap_entry.init returned false".to_string());
    }

    // SAFETY: `entry` is non-null.
    let get_factory = unsafe { (*entry).get_factory }.ok_or("missing get_factory")?;
    // SAFETY: Calling `get_factory` with standard `CLAP_PLUGIN_FACTORY_ID`.
    let factory_ptr = unsafe {
        get_factory(
            clap_sys::factory::plugin_factory::CLAP_PLUGIN_FACTORY_ID
                .as_ptr()
                .cast(),
        )
    };
    if factory_ptr.is_null() {
        return Err("clap_plugin_factory unavailable".to_string());
    }
    let factory = factory_ptr.cast::<clap_sys::factory::plugin_factory::clap_plugin_factory>();
    // SAFETY: `factory` is verified non-null.
    let count_fn = unsafe { (*factory).get_plugin_count }.ok_or("missing get_plugin_count")?;
    // SAFETY: Calling factory `get_plugin_count`.
    if unsafe { count_fn(factory) } == 0 {
        return Err("CLAP factory contains 0 plugins".to_string());
    }
    // SAFETY: `factory` is non-null and count > 0.
    let desc_fn =
        unsafe { (*factory).get_plugin_descriptor }.ok_or("missing get_plugin_descriptor")?;
    // SAFETY: Calling `get_plugin_descriptor(factory, 0)`.
    let desc = unsafe { desc_fn(factory, 0) };
    if desc.is_null() {
        return Err("CLAP descriptor 0 is null".to_string());
    }
    // SAFETY: `factory` and `desc` are non-null.
    let create_fn = unsafe { (*factory).create_plugin }.ok_or("missing create_plugin")?;
    // SAFETY: Calling `create_plugin` with valid static `HOST` and descriptor ID.
    let plugin = unsafe { create_fn(factory, &raw const HOST, (*desc).id) };
    if plugin.is_null() {
        return Err("create_plugin returned null".to_string());
    }
    // SAFETY: `plugin` is verified non-null.
    if let Some(init_fn) = unsafe { (*plugin).init }
        // SAFETY: Calling `plugin.init(plugin)`.
        && !unsafe { init_fn(plugin) }
    {
        return Err("clap_plugin.init returned false".to_string());
    }
    Ok((plugin.cast_mut(), entry, lib))
}

#[must_use]
fn build_clap_transport(t: ShmTransport) -> clap_event_transport {
    let mut flags = CLAP_TRANSPORT_HAS_TEMPO
        | CLAP_TRANSPORT_HAS_BEATS_TIMELINE
        | CLAP_TRANSPORT_HAS_TIME_SIGNATURE;
    if t.is_playing() {
        flags |= CLAP_TRANSPORT_IS_PLAYING;
    }
    if t.is_recording() {
        flags |= CLAP_TRANSPORT_IS_RECORDING;
    }
    if t.is_loop_enabled() {
        flags |= CLAP_TRANSPORT_IS_LOOP_ACTIVE;
    }
    let scale = CLAP_BEATTIME_FACTOR as f64;
    let bpm = t.bpm().max(1.0);
    let beats = t.bar_beat();
    clap_event_transport {
        header: clap_event_header {
            size: std::mem::size_of::<clap_event_transport>() as u32,
            time: 0,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: clap_sys::events::CLAP_EVENT_TRANSPORT,
            flags: 0,
        },
        flags,
        song_pos_beats: (beats * scale).round() as i64,
        song_pos_seconds: 0,
        tempo: bpm,
        tempo_inc: 0.0,
        loop_start_beats: (t.loop_start_beats() * scale).round() as i64,
        loop_end_beats: (t.loop_end_beats() * scale).round() as i64,
        loop_start_seconds: 0,
        loop_end_seconds: 0,
        bar_start: (beats.floor() * scale).round() as i64,
        bar_number: (beats / f64::from(t.time_sig_num.max(1))).floor() as i32,
        tsig_num: t.time_sig_num.max(1) as u16,
        tsig_denom: t.time_sig_den.max(1) as u16,
    }
}

/// Owned, pre-allocated real CLAP plugin backend with zero per-block heap allocations.
pub struct ClapBackend {
    plugin: *mut clap_plugin,
    entry: *const clap_sys::entry::clap_plugin_entry,
    _lib: Library,
    active: bool,
    processing: bool,
    sample_rate: f64,
    max_frames: usize,
    in_planar: Vec<Vec<f32>>,
    out_planar: Vec<Vec<f32>>,
    in_ptrs: Vec<*mut f32>,
    out_ptrs: Vec<*mut f32>,
    in_buses: Vec<clap_audio_buffer>,
    out_buses: Vec<clap_audio_buffer>,
    in_events: ClapInEvents,
    out_events: ClapOutEvents,
    param_scratch: Vec<ShmParamEvent>,
    midi_scratch: Vec<ShmMidiEvent>,
}

// SAFETY: `ClapBackend` is guarded behind a `Mutex` in `binary_ipc.rs` so only one thread accesses
// the CLAP C plugin pointer at any instant; `_lib` stays alive until `Drop` completes.
unsafe impl Send for ClapBackend {}

impl std::fmt::Debug for ClapBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClapBackend")
            .field("active", &self.active)
            .field("processing", &self.processing)
            .field("sample_rate", &self.sample_rate)
            .field("max_frames", &self.max_frames)
            .finish_non_exhaustive()
    }
}

impl Drop for ClapBackend {
    fn drop(&mut self) {
        if self.processing
            // SAFETY: `self.plugin` is valid until `destroy` below.
            && let Some(stop_fn) = unsafe { (*self.plugin).stop_processing }
        {
            // SAFETY: Stopping CLAP audio processing prior to deactivation.
            unsafe { stop_fn(self.plugin) };
            self.processing = false;
        }
        if self.active
            // SAFETY: `self.plugin` is valid until `destroy` below.
            && let Some(deactivate_fn) = unsafe { (*self.plugin).deactivate }
        {
            // SAFETY: Deactivating CLAP plugin prior to destruction.
            unsafe { deactivate_fn(self.plugin) };
            self.active = false;
        }
        // SAFETY: `self.plugin` is valid; destroying before `entry.deinit` and `_lib` drop.
        if let Some(destroy_fn) = unsafe { (*self.plugin).destroy } {
            // SAFETY: Destroying CLAP plugin instance.
            unsafe { destroy_fn(self.plugin) };
        }
        if !self.entry.is_null()
            // SAFETY: `self.entry` is valid while `_lib` is loaded.
            && let Some(deinit_fn) = unsafe { (*self.entry).deinit }
        {
            // SAFETY: Deinitializing CLAP entry point before library unload.
            unsafe { deinit_fn() };
        }
    }
}

impl ClapBackend {
    /// Loads, initializes, activates, and pre-allocates buffers for a real CLAP plugin.
    ///
    /// # Errors
    ///
    /// Returns an error string if plugin loading or activation fails.
    pub fn open(path: &str, sample_rate: f64, max_frames: usize) -> Result<Self, String> {
        let (plugin, entry, lib) = init_clap_plugin(path)?;
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            DEFAULT_SAMPLE_RATE_HZ
        };
        let mf = max_frames.clamp(1, MAX_PLANAR_FRAMES);
        let mut backend = Self {
            plugin,
            entry,
            _lib: lib,
            active: false,
            processing: false,
            sample_rate: sr,
            max_frames: mf,
            in_planar: vec![vec![0.0_f32; MAX_PLANAR_FRAMES]; MAX_PLANAR_CHANNELS],
            out_planar: vec![vec![0.0_f32; MAX_PLANAR_FRAMES]; MAX_PLANAR_CHANNELS],
            in_ptrs: Vec::with_capacity(MAX_PLANAR_CHANNELS),
            out_ptrs: Vec::with_capacity(MAX_PLANAR_CHANNELS),
            in_buses: Vec::with_capacity(MAX_CLAP_BUSES),
            out_buses: Vec::with_capacity(MAX_CLAP_BUSES),
            in_events: ClapInEvents::with_preallocated_capacity(),
            out_events: ClapOutEvents::with_preallocated_capacity(),
            param_scratch: Vec::with_capacity(PARAM_IN_RING_CAPACITY),
            midi_scratch: Vec::with_capacity(MIDI_IN_RING_CAPACITY),
        };
        backend.configure_activation(sr, mf);
        Ok(backend)
    }

    fn configure_activation(&mut self, sample_rate: f64, max_frames: usize) {
        if self.processing
            // SAFETY: `self.plugin` is valid.
            && let Some(stop_fn) = unsafe { (*self.plugin).stop_processing }
        {
            // SAFETY: Stopping processing before re-activating.
            unsafe { stop_fn(self.plugin) };
            self.processing = false;
        }
        if self.active
            // SAFETY: `self.plugin` is valid.
            && let Some(deactivate_fn) = unsafe { (*self.plugin).deactivate }
        {
            // SAFETY: Deactivating before re-activating.
            unsafe { deactivate_fn(self.plugin) };
            self.active = false;
        }
        // SAFETY: `self.plugin` is valid.
        if let Some(activate_fn) = unsafe { (*self.plugin).activate } {
            // SAFETY: Activating CLAP plugin with bounded sample rate and frame limits.
            if unsafe { activate_fn(self.plugin, sample_rate, 1, max_frames as u32) } {
                self.active = true;
                // SAFETY: Calling optional `start_processing` on freshly activated CLAP plugin.
                if let Some(start_fn) = unsafe { (*self.plugin).start_processing } {
                    // SAFETY: `self.plugin` is active.
                    self.processing = unsafe { start_fn(self.plugin) };
                }
            }
        }
        self.sample_rate = sample_rate;
        self.max_frames = max_frames;
    }

    /// Returns the raw CLAP plugin pointer for read-only metadata extension probing.
    #[must_use]
    pub const fn raw_plugin(&self) -> *mut clap_plugin {
        self.plugin
    }

    /// Queries the plugin's latency in samples via `clap.latency`.
    #[must_use]
    pub fn latency_samples(&self) -> u32 {
        // SAFETY: `self.plugin` is valid.
        let Some(ptr) = (unsafe { get_extension_ptr(self.plugin, c"clap.latency") }) else {
            return 0;
        };
        // SAFETY: `ptr` is a valid `clap_plugin_latency` extension table.
        let ext = unsafe { &*ptr.cast::<clap_plugin_latency>() };
        match ext.get {
            // SAFETY: Calling `clap_plugin_latency.get`.
            Some(get_fn) => unsafe { get_fn(self.plugin) },
            None => 0,
        }
    }

    /// Queries the plugin's tail length in samples via `clap.tail`.
    #[must_use]
    pub fn tail_samples(&self) -> u32 {
        // SAFETY: `self.plugin` is valid.
        let Some(ptr) = (unsafe { get_extension_ptr(self.plugin, c"clap.tail") }) else {
            return 0;
        };
        // SAFETY: `ptr` is a valid `clap_plugin_tail` extension table.
        let ext = unsafe { &*ptr.cast::<clap_plugin_tail>() };
        match ext.get {
            // SAFETY: Calling `clap_plugin_tail.get`.
            Some(get_fn) => unsafe { get_fn(self.plugin) },
            None => 0,
        }
    }

    /// Queries all exposed CLAP parameter descriptors via `clap.params`.
    #[must_use]
    pub fn query_params(&self) -> Vec<PluginParamDescriptor> {
        // SAFETY: `self.plugin` is valid.
        let Some(ptr) = (unsafe { get_extension_ptr(self.plugin, CLAP_EXT_PARAMS) }) else {
            return Vec::new();
        };
        // SAFETY: `ptr` is a valid `clap_plugin_params` extension table.
        let ext = unsafe { &*ptr.cast::<clap_plugin_params>() };
        let (Some(count_fn), Some(get_info_fn)) = (ext.count, ext.get_info) else {
            return Vec::new();
        };
        // SAFETY: Calling `clap_plugin_params.count`.
        let count = unsafe { count_fn(self.plugin) };
        let mut out = Vec::with_capacity(count as usize);
        for idx in 0..count {
            // SAFETY: `clap_param_info` is a POD C struct safely zero-initialized.
            let mut info: clap_param_info = unsafe { std::mem::zeroed() };
            // SAFETY: Calling `clap_plugin_params.get_info` with writable `info`.
            if unsafe { get_info_fn(self.plugin, idx, &raw mut info) } {
                let raw_name = c_char_buf_to_string(&info.name);
                let name = if raw_name.trim().is_empty() {
                    format!("param_{}", info.id)
                } else {
                    raw_name
                };
                out.push(PluginParamDescriptor::new(
                    info.id,
                    name,
                    info.min_value,
                    info.max_value,
                    info.default_value,
                ));
            }
        }
        out
    }

    /// Saves CLAP plugin state via `clap.state.save`.
    pub fn save_state(&self) -> Result<Vec<u8>, PluginControlStatus> {
        // SAFETY: `self.plugin` is valid.
        let Some(ptr) = (unsafe { get_extension_ptr(self.plugin, c"clap.state") }) else {
            return Err(PluginControlStatus::Unsupported);
        };
        // SAFETY: `ptr` is a valid `clap_plugin_state` extension table.
        let ext = unsafe { &*ptr.cast::<clap_plugin_state>() };
        let Some(save_fn) = ext.save else {
            return Err(PluginControlStatus::Unsupported);
        };
        let mut bytes: Vec<u8> = Vec::new();
        let ostream = clap_ostream {
            ctx: (&raw mut bytes).cast::<c_void>(),
            write: Some(state_write_fn),
        };
        // SAFETY: Calling `clap_plugin_state.save` with valid `ostream`.
        if unsafe { save_fn(self.plugin, &raw const ostream) } {
            Ok(bytes)
        } else {
            Err(PluginControlStatus::Err)
        }
    }

    /// Loads CLAP plugin state via `clap.state.load`.
    #[must_use]
    pub fn load_state(&self, data: &[u8]) -> PluginControlStatus {
        // SAFETY: `self.plugin` is valid.
        let Some(ptr) = (unsafe { get_extension_ptr(self.plugin, c"clap.state") }) else {
            return PluginControlStatus::Unsupported;
        };
        // SAFETY: `ptr` is a valid `clap_plugin_state` extension table.
        let ext = unsafe { &*ptr.cast::<clap_plugin_state>() };
        let Some(load_fn) = ext.load else {
            return PluginControlStatus::Unsupported;
        };
        let mut cursor = Cursor::new(data);
        let istream = clap_istream {
            ctx: (&raw mut cursor).cast::<c_void>(),
            read: Some(state_read_fn),
        };
        // SAFETY: Calling `clap_plugin_state.load` with valid `istream`.
        if unsafe { load_fn(self.plugin, &raw const istream) } {
            PluginControlStatus::Ok
        } else {
            PluginControlStatus::Err
        }
    }

    /// Queries audio port counts `(audio_in_ch, audio_out_ch, aux_out_buses, sidechain_in_ch)`.
    #[must_use]
    pub fn query_audio_port_summary(&self) -> (usize, usize, usize, usize) {
        // SAFETY: `self.plugin` is valid.
        let Some(ptr) = (unsafe { get_extension_ptr(self.plugin, CLAP_EXT_AUDIO_PORTS) }) else {
            return (2, 2, 0, 0);
        };
        // SAFETY: `ptr` is a valid `clap_plugin_audio_ports` extension table.
        let ext = unsafe { &*ptr.cast::<clap_plugin_audio_ports>() };
        let (Some(count_fn), Some(get_fn)) = (ext.count, ext.get) else {
            return (2, 2, 0, 0);
        };
        // SAFETY: Querying audio input bus count on valid plugin.
        let in_count = unsafe { count_fn(self.plugin, true) };
        // SAFETY: Querying audio output bus count on valid plugin.
        let out_count = unsafe { count_fn(self.plugin, false) };
        let mut total_in = 0usize;
        let mut sidechain_in = 0usize;
        for idx in 0..in_count {
            // SAFETY: POD C struct zeroed safely.
            let mut info: clap_audio_port_info = unsafe { std::mem::zeroed() };
            // SAFETY: Calling `audio_ports.get` for input bus `idx`.
            if unsafe { get_fn(self.plugin, idx, true, &raw mut info) } {
                total_in += info.channel_count as usize;
                if idx > 0 {
                    sidechain_in += info.channel_count as usize;
                }
            }
        }
        let mut total_out = 0usize;
        for idx in 0..out_count {
            // SAFETY: POD C struct zeroed safely.
            let mut info: clap_audio_port_info = unsafe { std::mem::zeroed() };
            // SAFETY: Calling `audio_ports.get` for output bus `idx`.
            if unsafe { get_fn(self.plugin, idx, false, &raw mut info) } {
                total_out += info.channel_count as usize;
            }
        }
        let aux_out = (out_count as usize).saturating_sub(1);
        (total_in, total_out, aux_out, sidechain_in)
    }

    /// Queries `(has_midi_in, has_midi_out)` via `clap.note-ports`.
    #[must_use]
    pub fn query_note_port_summary(&self) -> (bool, bool) {
        // SAFETY: `self.plugin` is valid.
        let Some(ptr) = (unsafe { get_extension_ptr(self.plugin, CLAP_EXT_NOTE_PORTS) }) else {
            return (false, false);
        };
        // SAFETY: `ptr` is a valid `clap_plugin_note_ports` extension table.
        let ext = unsafe { &*ptr.cast::<clap_plugin_note_ports>() };
        let Some(count_fn) = ext.count else {
            return (false, false);
        };
        // SAFETY: Querying input note port count on valid plugin.
        let has_in = unsafe { count_fn(self.plugin, true) } > 0;
        // SAFETY: Querying output note port count on valid plugin.
        let has_out = unsafe { count_fn(self.plugin, false) } > 0;
        (has_in, has_out)
    }

    /// Returns `true` if the plugin exposes `clap.gui`.
    #[must_use]
    pub fn has_gui(&self) -> bool {
        // SAFETY: `self.plugin` is valid.
        unsafe { get_extension_ptr(self.plugin, c"clap.gui") }.is_some()
    }

    /// Checks whether `clap.gui` is available for `ShowGui`.
    #[must_use]
    pub fn handle_show_gui(&self, view: &PluginShmDaemonView<'_>) -> PluginControlStatus {
        // SAFETY: `self.plugin` is valid.
        let Some(ptr) = (unsafe { get_extension_ptr(self.plugin, c"clap.gui") }) else {
            return PluginControlStatus::Unsupported;
        };
        // SAFETY: `ptr` is a valid `clap_plugin_gui` extension table.
        let gui_ext = unsafe { &*ptr.cast::<clap_plugin_gui>() };
        if let Some(get_size_fn) = gui_ext.get_size {
            let mut w = 0u32;
            let mut h = 0u32;
            // SAFETY: Calling `gui.get_size` with writable pointers.
            if unsafe { get_size_fn(self.plugin, &raw mut w, &raw mut h) } && w > 0 && h > 0 {
                view.header().gui_width.store(w, Ordering::Release);
                view.header().gui_height.store(h, Ordering::Release);
            }
        }
        PluginControlStatus::Ok
    }

    /// Executes one zero-allocation planar audio block against the loaded CLAP plugin.
    pub fn process_shm_block(&mut self, view: &mut PluginShmDaemonView<'_>) {
        let header = view.header();
        let sample_rate = f64::from(header.sample_rate());
        let frames = (header.block_size.load(Ordering::Acquire) as usize)
            .min(view.layout().max_frames)
            .min(MAX_PLANAR_FRAMES);
        let num_in =
            (header.num_in_channels.load(Ordering::Acquire) as usize).min(MAX_PLANAR_CHANNELS);
        let num_out =
            (header.num_out_channels.load(Ordering::Acquire) as usize).min(MAX_PLANAR_CHANNELS);
        let aux_buses = (header.aux_out_buses.load(Ordering::Acquire) as usize)
            .min(MAX_CLAP_BUSES.saturating_sub(1));
        let sidechain_ch =
            (header.sidechain_in_channels.load(Ordering::Acquire) as usize).min(num_in);
        let mod_slot_count =
            (header.mod_slot_count.load(Ordering::Acquire) as usize).min(MAX_MOD_SLOTS);
        let mod_stride = (header.mod_stride.load(Ordering::Acquire) as usize)
            .max(1)
            .min(DEFAULT_AUDIO_RATE_MOD_STRIDE as usize * 64);
        let transport = build_clap_transport(header.read_transport());

        if sample_rate.is_finite()
            && sample_rate > 0.0
            && ((sample_rate - self.sample_rate).abs() > f64::EPSILON || frames > self.max_frames)
        {
            let next_max = self.max_frames.max(frames);
            self.configure_activation(sample_rate, next_max);
        }

        if frames == 0 {
            return;
        }

        for (ch, in_buf) in self.in_planar.iter_mut().enumerate().take(num_in) {
            if let Some(src) = view.audio_in_channel(ch, frames) {
                in_buf[..frames].copy_from_slice(src);
            } else {
                in_buf[..frames].fill(0.0);
            }
        }
        for out_buf in self.out_planar.iter_mut().take(num_out) {
            out_buf[..frames].fill(0.0);
        }

        self.in_ptrs.clear();
        for in_buf in self.in_planar.iter_mut().take(num_in) {
            self.in_ptrs.push(in_buf.as_mut_ptr());
        }
        self.out_ptrs.clear();
        for out_buf in self.out_planar.iter_mut().take(num_out) {
            self.out_ptrs.push(out_buf.as_mut_ptr());
        }

        self.in_buses.clear();
        let main_in_ch = num_in.saturating_sub(sidechain_ch);
        if main_in_ch > 0 {
            self.in_buses.push(clap_audio_buffer {
                data32: self.in_ptrs.as_mut_ptr(),
                data64: std::ptr::null_mut(),
                channel_count: main_in_ch as u32,
                latency: 0,
                constant_mask: 0,
            });
        }
        if sidechain_ch > 0 && main_in_ch < self.in_ptrs.len() {
            // SAFETY: `main_in_ch < self.in_ptrs.len()` verified above.
            let sc_ptr = unsafe { self.in_ptrs.as_mut_ptr().add(main_in_ch) };
            self.in_buses.push(clap_audio_buffer {
                data32: sc_ptr,
                data64: std::ptr::null_mut(),
                channel_count: sidechain_ch as u32,
                latency: 0,
                constant_mask: 0,
            });
        }

        self.out_buses.clear();
        let main_out_ch = if aux_buses > 0 {
            num_out / (1 + aux_buses)
        } else {
            num_out
        }
        .max(1)
        .min(num_out);
        if main_out_ch > 0 && !self.out_ptrs.is_empty() {
            self.out_buses.push(clap_audio_buffer {
                data32: self.out_ptrs.as_mut_ptr(),
                data64: std::ptr::null_mut(),
                channel_count: main_out_ch as u32,
                latency: 0,
                constant_mask: 0,
            });
            for bus_idx in 0..aux_buses {
                let start = main_out_ch + bus_idx * main_out_ch;
                if start + main_out_ch > self.out_ptrs.len() {
                    break;
                }
                // SAFETY: `start + main_out_ch <= self.out_ptrs.len()` verified above.
                let bus_ptr = unsafe { self.out_ptrs.as_mut_ptr().add(start) };
                self.out_buses.push(clap_audio_buffer {
                    data32: bus_ptr,
                    data64: std::ptr::null_mut(),
                    channel_count: main_out_ch as u32,
                    latency: 0,
                    constant_mask: 0,
                });
            }
        }

        self.in_events.clear();
        self.out_events.clear();
        self.populate_input_events(view, frames, mod_slot_count, mod_stride);
        self.in_events.rebuild_sorted_headers();

        let in_events_vtable = clap_input_events {
            ctx: (&raw const self.in_events).cast_mut().cast(),
            size: Some(clap_in_events_size),
            get: Some(clap_in_events_get),
        };
        let out_events_vtable = clap_output_events {
            ctx: (&raw mut self.out_events).cast(),
            try_push: Some(clap_out_events_try_push),
        };

        let process_data = clap_sys::process::clap_process {
            steady_time: -1,
            frames_count: frames as u32,
            transport: &raw const transport,
            audio_inputs: if self.in_buses.is_empty() {
                std::ptr::null()
            } else {
                self.in_buses.as_ptr()
            },
            audio_outputs: if self.out_buses.is_empty() {
                std::ptr::null_mut()
            } else {
                self.out_buses.as_mut_ptr()
            },
            audio_inputs_count: self.in_buses.len() as u32,
            audio_outputs_count: self.out_buses.len() as u32,
            in_events: &raw const in_events_vtable,
            out_events: &raw const out_events_vtable,
        };

        // SAFETY: `self.plugin` is valid and active; all pointers in `process_data` remain live.
        if let Some(process_fn) = unsafe { (*self.plugin).process } {
            // SAFETY: Invoking CLAP `process` callback with initialized buffers and event queues.
            let _status = unsafe { process_fn(self.plugin, &raw const process_data) };
        }

        for (ch, out_buf) in self.out_planar.iter().enumerate().take(num_out) {
            if let Some(dst) = view.audio_out_channel_mut(ch, frames) {
                dst.copy_from_slice(&out_buf[..frames]);
            }
        }

        let mut echo_tx = view.param_echo_producer();
        for &echo in &self.out_events.param_echoes {
            if echo_tx.try_push(echo).is_err() {
                break;
            }
        }
        let mut midi_tx = view.midi_out_producer();
        for &ev in &self.out_events.midi_out {
            if midi_tx.try_push(ev).is_err() {
                break;
            }
        }

        let lat = self.latency_samples();
        let tail = self.tail_samples();
        let hdr = view.header();
        hdr.latency_samples.store(lat, Ordering::Release);
        hdr.tail_samples.store(tail, Ordering::Release);
    }

    fn populate_input_events(
        &mut self,
        view: &PluginShmDaemonView<'_>,
        frames: usize,
        mod_slot_count: usize,
        mod_stride: usize,
    ) {
        self.param_scratch.clear();
        let mut param_rx = view.param_in_consumer();
        while let Some(ev) = param_rx.try_pop() {
            if self.param_scratch.len() < self.param_scratch.capacity() {
                self.param_scratch.push(ev);
            }
        }
        for &ev in &self.param_scratch {
            if self.in_events.param_value_events.len()
                >= self.in_events.param_value_events.capacity()
            {
                break;
            }
            self.in_events
                .param_value_events
                .push(clap_event_param_value {
                    header: clap_event_header {
                        size: std::mem::size_of::<clap_event_param_value>() as u32,
                        time: ev.sample_offset.min(frames.saturating_sub(1) as u32),
                        space_id: CLAP_CORE_EVENT_SPACE_ID,
                        type_: CLAP_EVENT_PARAM_VALUE,
                        flags: 0,
                    },
                    param_id: ev.param_id,
                    cookie: std::ptr::null_mut(),
                    note_id: -1,
                    port_index: 0,
                    channel: -1,
                    key: -1,
                    value: ev.value,
                });
        }

        let point_count = frames.div_ceil(mod_stride).max(1);
        for slot in 0..mod_slot_count {
            let param_id = view.header().mod_slot_param_ids[slot].load(Ordering::Acquire);
            let Some(mod_samples) = view.mod_slot(slot, frames) else {
                continue;
            };
            for step in 0..point_count {
                if self.in_events.param_value_events.len()
                    >= self.in_events.param_value_events.capacity()
                {
                    break;
                }
                let sample_offset = (step * mod_stride).min(frames.saturating_sub(1));
                let val = f64::from(mod_samples[sample_offset]);
                self.in_events
                    .param_value_events
                    .push(clap_event_param_value {
                        header: clap_event_header {
                            size: std::mem::size_of::<clap_event_param_value>() as u32,
                            time: sample_offset as u32,
                            space_id: CLAP_CORE_EVENT_SPACE_ID,
                            type_: CLAP_EVENT_PARAM_VALUE,
                            flags: 0,
                        },
                        param_id,
                        cookie: std::ptr::null_mut(),
                        note_id: -1,
                        port_index: 0,
                        channel: -1,
                        key: -1,
                        value: val,
                    });
            }
        }

        self.midi_scratch.clear();
        let mut midi_rx = view.midi_in_consumer();
        while let Some(ev) = midi_rx.try_pop() {
            if self.midi_scratch.len() < self.midi_scratch.capacity() {
                self.midi_scratch.push(ev);
            }
        }
        for &ev in &self.midi_scratch {
            let time = ev.sample_offset.min(frames.saturating_sub(1) as u32);
            if ev.status == SHM_MIDI_STATUS_NOTE_EXPRESSION {
                if self.in_events.note_expr_events.len()
                    < self.in_events.note_expr_events.capacity()
                {
                    self.in_events
                        .note_expr_events
                        .push(clap_event_note_expression {
                            header: clap_event_header {
                                size: std::mem::size_of::<clap_event_note_expression>() as u32,
                                time,
                                space_id: CLAP_CORE_EVENT_SPACE_ID,
                                type_: CLAP_EVENT_NOTE_EXPRESSION,
                                flags: 0,
                            },
                            expression_id: ev.note_id,
                            note_id: -1,
                            port_index: i16::from(ev.port),
                            channel: i16::from(ev.data1 & 0x0F),
                            key: i16::from(ev.data2 & 0x7F),
                            value: f64::from(ev.expression_value),
                        });
                }
                continue;
            }
            let cmd = ev.status & 0xF0;
            let ch = i16::from(ev.status & 0x0F);
            if cmd == MIDI_STATUS_NOTE_ON || cmd == MIDI_STATUS_NOTE_OFF {
                let is_on = cmd == MIDI_STATUS_NOTE_ON && ev.data2 > 0;
                if self.in_events.note_events.len() < self.in_events.note_events.capacity() {
                    self.in_events.note_events.push(clap_event_note {
                        header: clap_event_header {
                            size: std::mem::size_of::<clap_event_note>() as u32,
                            time,
                            space_id: CLAP_CORE_EVENT_SPACE_ID,
                            type_: if is_on {
                                CLAP_EVENT_NOTE_ON
                            } else {
                                CLAP_EVENT_NOTE_OFF
                            },
                            flags: 0,
                        },
                        note_id: ev.note_id,
                        port_index: i16::from(ev.port),
                        channel: ch,
                        key: i16::from(ev.data1 & 0x7F),
                        velocity: f64::from(ev.data2) / 127.0,
                    });
                }
            } else if self.in_events.midi_events.len() < self.in_events.midi_events.capacity() {
                self.in_events.midi_events.push(clap_event_midi {
                    header: clap_event_header {
                        size: std::mem::size_of::<clap_event_midi>() as u32,
                        time,
                        space_id: CLAP_CORE_EVENT_SPACE_ID,
                        type_: CLAP_EVENT_MIDI,
                        flags: 0,
                    },
                    port_index: u16::from(ev.port),
                    data: [ev.status, ev.data1, ev.data2],
                });
            }
        }
    }
}
