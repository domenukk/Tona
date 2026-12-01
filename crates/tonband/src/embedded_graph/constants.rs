//! Domain constants for [`super::EmbeddedModularGraph`].

/// Maximum stereo frames rendered in a single [`super::EmbeddedModularGraph::render_planar_in_place`] call.
pub const MAX_WORKLET_PLANAR_FRAMES: usize = 4_096;

/// Minimum supported hardware/worklet sample rate in Hz.
pub const MIN_EMBEDDED_SAMPLE_RATE_HZ: f32 = 8_000.0;
/// Maximum supported hardware/worklet sample rate in Hz.
pub const MAX_EMBEDDED_SAMPLE_RATE_HZ: f32 = 192_000.0;
/// Default fallback sample rate in Hz when a non-finite value is passed.
pub const DEFAULT_EMBEDDED_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Default stereo channel count.
pub const STEREO_CHANNELS: usize = 2;
/// Minimum allowed hardware output channels.
pub const MIN_HARDWARE_CHANNELS: usize = 1;
/// Maximum allowed hardware output channels.
pub const MAX_HARDWARE_CHANNELS: usize = 8;

/// Maximum block size passed to `GraphNode::activate` and per-chunk DSP rendering.
pub const ACTIVATE_MAX_FRAMES: usize = 512;

/// Number of pre-warmed audio and MIDI pool buffers allocated during graph construction.
pub const WARM_POOL_BUFFERS: usize = if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
    16
} else {
    256
};

/// Capacity of the internal lock-free command queue.
pub const EMBEDDED_COMMAND_QUEUE_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        256
    } else {
        4_096
    };

/// Capacity of deferred garbage-collection queues.
pub const EMBEDDED_GC_QUEUE_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        16
    } else {
        256
    };

/// Highest valid 7-bit MIDI note number (`0..=127`).
pub const MAX_MIDI_NOTE: u8 = 127;
/// Highest valid 7-bit MIDI controller number (`0..=127`).
pub const MAX_MIDI_CC: u8 = 127;
/// Number of standard MIDI channels (`0..16`).
pub const MIDI_CHANNEL_COUNT: usize = 16;
/// Bitmask restricting a MIDI channel byte to `0..=15`.
pub const MIDI_CHANNEL_MASK: u8 = 0x0F;
/// Standard MIDI CC 64 (sustain pedal).
pub const MIDI_CC_SUSTAIN_PEDAL: u8 = 64;
/// Standard MIDI CC 120 (all sound off).
pub const MIDI_CC_ALL_SOUND_OFF: u8 = 120;
/// Standard MIDI CC 123 (all notes off).
pub const MIDI_CC_ALL_NOTES_OFF: u8 = 123;

/// Minimum supported transport tempo in BPM.
pub const MIN_TEMPO_BPM: f32 = 20.0;
/// Maximum supported transport tempo in BPM.
pub const MAX_TEMPO_BPM: f32 = 300.0;
/// Default transport tempo in BPM.
pub const DEFAULT_TEMPO_BPM: f32 = 120.0;

/// Deterministic UUID upper-64-bit namespace (`"WASMAENG"`) avoiding external RNG syscalls.
pub const NODE_UUID_NAMESPACE_HI: u64 = 0x5741_534D_4145_4E47;

/// Sentinel index returned by `resolve_param_index` when a node or parameter is not found.
pub const INVALID_PARAM_INDEX: i32 = -1;

pub(crate) const TELEMETRY_PEAK_L_IDX: usize = 0;
pub(crate) const TELEMETRY_PEAK_R_IDX: usize = 1;
pub(crate) const TELEMETRY_RMS_IDX: usize = 2;
pub(crate) const EMBEDDED_TELEMETRY_LEN: usize = 3;

pub(crate) const PORT_OUT: &str = "out";
pub(crate) const PORT_OUTPUT: &str = "output";
pub(crate) const PORT_AUDIO_OUT: &str = "audio_out";
pub(crate) const PORT_OUT_AUDIO: &str = "out_audio";
pub(crate) const PORT_IN: &str = "in";
pub(crate) const PORT_INPUT: &str = "input";
pub(crate) const PORT_AUDIO_IN: &str = "audio_in";
pub(crate) const PORT_IN_SIGNAL: &str = "in_signal";
pub(crate) const PORT_IN_AUDIO: &str = "in_audio";

pub(crate) const PARAM_BYPASS: &str = "bypass";
pub(crate) const PARAM_CUTOFF: &str = "cutoff";
pub(crate) const PARAM_RESONANCE: &str = "resonance";
pub(crate) const PARAM_GAIN: &str = "gain";
pub(crate) const PARAM_DRIVE: &str = "drive";
pub(crate) const PARAM_MIX: &str = "mix";
pub(crate) const PARAM_DECAY: &str = "decay";
pub(crate) const PARAM_DAMPING: &str = "damping";
pub(crate) const PARAM_ATTACK: &str = "attack";
pub(crate) const PARAM_SUSTAIN: &str = "sustain";
pub(crate) const PARAM_RELEASE: &str = "release";
pub(crate) const PARAM_PAN: &str = "pan";
pub(crate) const PARAM_WAVEFORM: &str = "waveform";
pub(crate) const PARAM_DETUNE: &str = "detune";
pub(crate) const PARAM_RATE: &str = "rate";
pub(crate) const PARAM_DEPTH: &str = "depth";
pub(crate) const PARAM_FEEDBACK: &str = "feedback";
pub(crate) const PARAM_ROOM: &str = "room";
pub(crate) const PARAM_PITCH: &str = "pitch";
