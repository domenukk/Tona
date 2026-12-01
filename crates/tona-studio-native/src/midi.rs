//! Native hardware MIDI subsystem and C-ABI re-exports for `tona_studio_native` (`M40.6`).
//!
//! Re-exports the shared zero-RT-allocation [`tonalang::ffi_midi`] `midir` host and
//! multi-channel [`tonalang::audio_engine_bridge::AudioInputRoute`] contracts so both
//! standalone `libtona_studio_native` and unified `libtonalang` expose identical APIs.

pub use tonalang::audio_engine_bridge::{
    AudioInputRoute, AudioInputRouteError, InputRouteExtractReport, InputRouteExtractStatus,
    MAX_AUDIO_INPUT_CHANNELS,
};
#[cfg(not(target_os = "android"))]
pub use tonalang::ffi_midi::{
    DEFAULT_MIDI_RING_CAPACITY, HW_INPUT_ID_PREFIX, HW_OUTPUT_ID_PREFIX, InlineMidiPacket,
    LOOPBACK_INPUT_ID_PREFIX, LOOPBACK_OUTPUT_ID_PREFIX, LoopbackPortPair, MIDI_CLIENT_NAME,
    MIDI_FFI_ERR_INTERNAL, MIDI_FFI_ERR_INVALID_PACKET, MIDI_FFI_ERR_IO, MIDI_FFI_ERR_NULL_PTR,
    MIDI_FFI_ERR_PORT_NOT_FOUND, MidiBackendStatus, MidiPacketKind, MidiPortDirection,
    NativeMidiError, NativeMidiManager, NativeMidiPollSnapshot, NativeMidiPortInfo,
    NativeMidiPortSnapshot, NativeMidiSubscribeReport, ReceivedMidiEvent, TonaNativeMidiHandle,
    tona_midi_attach_loopback_json, tona_midi_create, tona_midi_destroy,
    tona_midi_drain_loopback_output_json, tona_midi_free_string, tona_midi_last_error,
    tona_midi_list_ports_json, tona_midi_poll_events_json, tona_midi_push_loopback_input,
    tona_midi_send_bytes, tona_midi_subscribe_inputs_json, tonband_enumerate_input_routes_json,
    validate_midi_packet,
};
