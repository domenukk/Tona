//! Centralized domain constants for `tonband_wasm`.

pub use audio_engine::embedded_graph::MAX_WORKLET_PLANAR_FRAMES;

/// Number of scalar header floats at the start of the zero-allocation binary telemetry buffer.
pub const BINARY_TELEMETRY_HEADER_LEN: usize = 12;
/// Number of waveform samples per scope channel (`mono`, `left`, `right`) in binary telemetry.
pub const BINARY_TELEMETRY_SCOPE_LEN: usize = 128;
/// Number of normalized `[0.0, 1.0]` FFT spectrum bins in binary telemetry.
pub const BINARY_TELEMETRY_SPECTRUM_LEN: usize = 64;

/// Fixed `f32` length (`460` floats = `1,840` bytes) of [`crate::WasmAudioRuntime::capture_telemetry_in_place`]:
/// `[0..12]` header + `[12..140]` mono scope + `[140..268]` left scope + `[268..396]` right scope
/// + `[396..460]` normalized `[0.0, 1.0]` 64-bin spectrum.
pub const BINARY_TELEMETRY_F32_LEN: usize =
    BINARY_TELEMETRY_HEADER_LEN + BINARY_TELEMETRY_SCOPE_LEN * 3 + BINARY_TELEMETRY_SPECTRUM_LEN;

/// Binary telemetry index `[0]`: playhead beat wrapped to the active loop region.
pub const TELEM_IDX_CURRENT_BEAT: usize = 0;
/// Binary telemetry index `[1]`: active transport tempo in BPM.
pub const TELEM_IDX_BPM: usize = 1;
/// Binary telemetry index `[2]`: peak linear amplitude of the left channel.
pub const TELEM_IDX_PEAK_L: usize = 2;
/// Binary telemetry index `[3]`: peak linear amplitude of the right channel.
pub const TELEM_IDX_PEAK_R: usize = 3;
/// Binary telemetry index `[4]`: stereo block RMS linear amplitude.
pub const TELEM_IDX_RMS: usize = 4;
/// Binary telemetry index `[5]`: pending bar-quantized swap beat (`-1.0` if none).
pub const TELEM_IDX_PENDING_BAR_SWAP_BEAT: usize = 5;
/// Binary telemetry index `[6]`: active loop region start beat.
pub const TELEM_IDX_LOOP_START_BEAT: usize = 6;
/// Binary telemetry index `[7]`: active loop region length in beats.
pub const TELEM_IDX_LOOP_LENGTH_BEATS: usize = 7;

/// Start index (`12`) of the 128-sample mono oscilloscope slice.
pub const TELEM_OFFSET_MONO_SCOPE: usize = BINARY_TELEMETRY_HEADER_LEN;
/// Start index (`140`) of the 128-sample left oscilloscope slice.
pub const TELEM_OFFSET_LEFT_SCOPE: usize = TELEM_OFFSET_MONO_SCOPE + BINARY_TELEMETRY_SCOPE_LEN;
/// Start index (`268`) of the 128-sample right oscilloscope slice.
pub const TELEM_OFFSET_RIGHT_SCOPE: usize = TELEM_OFFSET_LEFT_SCOPE + BINARY_TELEMETRY_SCOPE_LEN;
/// Start index (`396`) of the 64-bin normalized `[0.0, 1.0]` FFT spectrum slice.
pub const TELEM_OFFSET_SPECTRUM: usize = TELEM_OFFSET_RIGHT_SCOPE + BINARY_TELEMETRY_SCOPE_LEN;

/// Half-FFT scratch bin count (`512 / 2 = 256`) pre-allocated on [`crate::WasmAudioRuntime`].
pub const SPECTRUM_FFT_SCRATCH_LEN: usize = 256;
/// Master stereo-midpoint FFT ring length (`512` samples, power of two).
pub const MASTER_FFT_RING_LEN: usize = 512;
/// Cold-start compensation factor (`1.0 / 0.25`) for `compute_real_spectrum`'s `0.75/0.25` EMA.
pub const SPECTRUM_COLD_START_GAIN: f32 = 4.0;
/// Default transport stop/pause cosine de-click ramp length (`96` samples = `2.0 ms` @ `48 kHz`).
pub const STOP_DECLICK_SAMPLES: usize = 96;
/// Transport stop/pause cosine de-click target duration in seconds (`2.0 ms`).
pub const STOP_DECLICK_DURATION_SECS: f32 = 0.002;
/// Minimum stop de-click sample count (`2.0 ms` @ `8 kHz`).
pub const MIN_STOP_DECLICK_SAMPLES: usize = 16;
/// Maximum stop de-click sample count (`2.0 ms` @ `192 kHz`).
pub const MAX_STOP_DECLICK_SAMPLES: usize = 384;
/// Linear amplitude threshold above which active output arms the stop de-click ramp.
pub const STOP_DECLICK_ACTIVE_EPS: f32 = 1.0e-6;
/// Exponential meter release time in seconds to decay by `20 dB` (`0.1x` linear).
pub const BALLISTIC_RELEASE_20DB_SECS: f32 = 0.300;
/// Linear amplitude floor below which ballistic peak/RMS meters settle cleanly to `0.0`.
pub const METER_BALLISTIC_FLOOR: f32 = 1.0e-5;
/// Transport beat threshold (`<= 1e-3`) triggering automatic loudness meter reset on start/rewind.
pub const REWIND_BEAT_RESET_EPS: f64 = 1.0e-3;
/// Maximum duration in seconds for non-mutating browser `preview_sample` playback (`4.0 s`).
pub const MAX_PREVIEW_SAMPLE_SECS: f32 = 4.0;
/// Default linear gain for non-mutating browser `preview_sample` playback.
pub const DEFAULT_PREVIEW_SAMPLE_GAIN: f32 = 0.85;
/// Silence magnitude floor below which normalized spectrum bins evaluate to `0.0`.
pub const SPECTRUM_MAGNITUDE_FLOOR: f32 = 1.0e-5;
/// Perceptual dBFS offset used when mapping `20 * log10(mag)` into `[0.0, 1.0]`.
pub const SPECTRUM_DB_OFFSET: f32 = 66.0;
/// Perceptual dBFS span used when mapping `20 * log10(mag)` into `[0.0, 1.0]`.
pub const SPECTRUM_DB_SPAN: f32 = 54.0;
/// Decibel scale factor `20.0` for linear amplitude to dBFS conversion.
pub const LINEAR_TO_DB_SCALE: f32 = 20.0;

/// Supported FLAC bit depths (`8`, `16`, or `24` bits per sample).
pub const VALID_FLAC_BIT_DEPTHS: [u32; 3] = [8, 16, 24];
/// Minimum valid FLAC sample rate in Hz (`flacenc` `STREAMINFO` verification lower bound).
pub const MIN_FLAC_SAMPLE_RATE_HZ: u32 = 1;
/// Maximum valid FLAC sample rate in Hz (`flacenc` `STREAMINFO` verification upper bound).
pub const MAX_FLAC_SAMPLE_RATE_HZ: u32 = 96_000;

/// Minimum supported runtime sample rate in Hz.
pub const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
/// Maximum supported runtime sample rate in Hz.
pub const MAX_SAMPLE_RATE_HZ: f32 = 192_000.0;
/// Minimum WAV export sample rate in Hz.
pub const MIN_WAV_SAMPLE_RATE_HZ: u32 = 8_000;

/// Minimum transport tempo in BPM.
pub const MIN_BPM: f64 = 20.0;
/// Maximum transport tempo in BPM.
pub const MAX_BPM: f64 = 300.0;
/// Default transport tempo in BPM.
pub const DEFAULT_BPM: f64 = 120.0;
/// Minimum beat threshold past `0.0` where `load_script` auto-quantizes to the next bar.
pub const AUTO_QUANTIZE_MIN_BEAT: f64 = 1.0e-4;
/// Minimum loop region length epsilon in beats.
pub const LOOP_REGION_EPSILON_BEATS: f64 = 1.0e-6;
/// Default minimum loop length in beats.
pub const DEFAULT_MIN_LOOP_BEATS: f64 = 4.0;
/// Fallback loop length in beats when non-finite input is supplied.
pub const FALLBACK_LOOP_LENGTH_BEATS: f64 = 16.0;
/// Minimum explicit `set_loop` length in beats.
pub const MIN_SET_LOOP_BEATS: f64 = 1.0;
/// Maximum explicit `set_loop` length in beats.
pub const MAX_SET_LOOP_BEATS: f64 = 2_048.0;
/// Loop-length threshold below which `loop_enabled` stays `true`.
pub const LOOP_ENABLED_MAX_BEATS: f64 = 1_024.0;
/// Playhead delta below which `seek_to_beat_warm` treats a seek as a no-op.
pub const SEEK_NOOP_EPSILON_BEATS: f64 = 1.0e-3;
/// Maximum paused warm pre-roll in beats.
pub const MAX_WARM_PREROLL_BEATS: f64 = 0.25;
/// Maximum offline render duration in seconds (`10` minutes).
pub const MAX_OFFLINE_RENDER_SECS: f32 = 600.0;
/// Stereo channel count (`2`: left and right).
pub const STEREO_CHANNEL_COUNT: usize = 2;
/// Default lossless FLAC bit depth (`16` bits per sample) for one-call offline rendering.
pub const DEFAULT_OFFLINE_FLAC_BITS: u32 = 16;
/// Default normalized macro position (`0.5`) when a macro initial literal is non-numeric.
pub const DEFAULT_MACRO_VALUE: f32 = 0.5;
/// Default time-signature numerator in quarter-note beats per bar (`4.0` for 4/4).
pub const DEFAULT_BEATS_PER_BAR: f64 = 4.0;
/// Neutral section tempo scale factor (`1.0` plays at song BPM).
pub const DEFAULT_SECTION_TIME_SCALE: f64 = 1.0;
/// Sentinel value indicating no bar-quantized swap is pending.
pub const NO_PENDING_BAR_SWAP_BEAT: f64 = -1.0;

/// Initial capacity of `pending_note_offs` on [`crate::WasmAudioRuntime`].
pub const PENDING_NOTE_OFFS_CAPACITY: usize = 64;
/// Initial capacity of `active_slice_voices` on [`crate::WasmAudioRuntime`].
pub const MAX_ACTIVE_SLICE_VOICES: usize = 16;
/// Initial byte capacity of `telemetry_json_buf` on [`crate::WasmAudioRuntime`].
pub const TELEMETRY_JSON_INITIAL_CAPACITY: usize = 4_096;
/// Minimum capacity reserved in `AudioThreadState::single_midi_scratch` at script load time.
pub const MIN_SINGLE_MIDI_SCRATCH_CAP: usize = 2_048;
/// Minimum pooled buffers pre-warmed in `AudioBufferPool` at script load time.
pub const MIN_POOL_WARM_BUFFERS: usize = 32;
/// Per-node multiplier when reserving `single_midi_scratch` capacity for 16-channel CC 123 seeks.
pub const MIDI_SCRATCH_EVENTS_PER_NODE: usize = 64;

/// Default calibration tone frequency in Hz (`A4`).
pub const DEFAULT_CALIBRATION_FREQ_HZ: f32 = 440.0;
/// Default calibration tone linear gain.
pub const DEFAULT_CALIBRATION_GAIN: f32 = 0.25;
/// Minimum calibration tone frequency in Hz.
pub const MIN_CALIBRATION_FREQ_HZ: f32 = 20.0;
/// Maximum calibration tone frequency in Hz.
pub const MAX_CALIBRATION_FREQ_HZ: f32 = 20_000.0;
/// Silence floor in dB for fader/calibration/metronome controls (`<= -60 dB` mutes to `0.0`).
pub const MUTE_FLOOR_DB: f32 = -60.0;
/// Maximum metronome volume boost in dB.
pub const MAX_METRONOME_VOLUME_DB: f32 = 12.0;
/// Maximum calibration tone level in dB.
pub const MAX_CALIBRATION_LEVEL_DB: f32 = 6.0;
/// Maximum linear fader gain (`+12 dB`).
pub const MAX_LINEAR_FADER_GAIN: f32 = 4.0;
/// Boolean parameter threshold (`>= 0.5` = enabled).
pub const BOOL_PARAM_THRESHOLD: f32 = 0.5;

/// Minimum note audition velocity.
pub const MIN_AUDITION_VELOCITY: f32 = 0.05;
/// Minimum note audition duration in seconds.
pub const MIN_NOTE_DURATION_SECS: f32 = 0.001;
/// Maximum note audition duration in seconds.
pub const MAX_NOTE_DURATION_SECS: f32 = 8.0;
/// Minimum note audition duration in frames.
pub const MIN_NOTE_DURATION_FRAMES: usize = 64;
/// Tail allowance in seconds kept alive after drum audition triggers while paused.
pub const DRUM_AUDITION_TAIL_SECS: f32 = 1.5;

/// Default slice count for `play_sample_slice`.
pub const DEFAULT_SLICE_COUNT: f32 = 16.0;
/// Default slice duration in seconds.
pub const DEFAULT_SLICE_DURATION_SECS: f32 = 0.25;
/// Default slice filter cutoff in Hz.
pub const DEFAULT_SLICE_CUTOFF_HZ: f32 = 6_500.0;
/// Minimum slice filter cutoff in Hz.
pub const MIN_SLICE_CUTOFF_HZ: f32 = 40.0;
/// Maximum slice filter cutoff in Hz.
pub const MAX_SLICE_CUTOFF_HZ: f32 = 18_000.0;
/// Default slice filter resonance Q.
pub const DEFAULT_SLICE_RESONANCE_Q: f32 = 1.5;
/// Scale divisor mapping slice Q (`0..10`) to normalized resonance (`0..0.98`).
pub const SLICE_RESONANCE_Q_DIVISOR: f32 = 10.0;
/// Maximum normalized slice resonance.
pub const MAX_SLICE_RESONANCE_NORM: f32 = 0.98;
/// Default slice audition velocity.
pub const DEFAULT_SLICE_VELOCITY: f32 = 0.9;
/// Maximum pitch shift range in semitones (`±24`).
pub const MAX_SLICE_PITCH_SEMITONES: f32 = 24.0;
/// Semitones per octave (`12.0`).
pub const SEMITONES_PER_OCTAVE: f64 = 12.0;
/// Base MIDI note (`C2 = 36`) for sliced sample triggers.
pub const SLICE_BASE_MIDI_NOTE: u8 = 36;
/// Maximum bounded slice offset added to [`SLICE_BASE_MIDI_NOTE`].
pub const MAX_BOUNDED_SLICE_OFFSET: u32 = 60;
/// Maximum slice repeat count.
pub const MAX_SLICE_REPEATS: u32 = 8;

/// Milliseconds per second (`1000.0`).
pub const MS_PER_SECOND: f32 = 1_000.0;

/// Default bucket count for [`crate::compute_peaks_csv_wasm`].
pub const DEFAULT_PEAK_CSV_BUCKETS: usize = 64;
/// Standard 44-byte PCM RIFF/WAVE header size.
pub const WAV_HEADER_BYTES: usize = 44;
/// RIFF chunk size overhead (`36 + data_bytes`).
pub const WAV_RIFF_CHUNK_OVERHEAD: u32 = 36;
/// `fmt ` subchunk size for PCM (`16`).
pub const WAV_FMT_CHUNK_SIZE: u32 = 16;
/// Linear PCM format tag (`1`).
pub const WAV_PCM_FORMAT_TAG: u16 = 1;
/// Bits per sample for 16-bit WAV export.
pub const WAV16_BITS_PER_SAMPLE: u16 = 16;
/// Bytes per single-channel 16-bit sample (`2`).
pub const WAV16_BYTES_PER_SAMPLE: usize = 2;
/// Maximum positive value of signed 16-bit PCM (`32767.0`).
pub const PCM16_MAX_POSITIVE: f64 = 32_767.0;
/// Magnitude of minimum negative signed 16-bit PCM (`32768.0`).
pub const PCM16_MIN_MAGNITUDE: f64 = 32_768.0;
/// Maximum safe `data` chunk byte count avoiding `36 + data_bytes` `u32` overflow.
pub const MAX_WAV_DATA_BYTES: u32 = u32::MAX - WAV_RIFF_CHUNK_OVERHEAD;

/// General MIDI drum note: Kick (`36`).
pub const GM_NOTE_KICK: u8 = 36;
/// General MIDI drum note: Acoustic Snare (`38`).
pub const GM_NOTE_SNARE: u8 = 38;
/// General MIDI drum note: Hand Clap (`39`).
pub const GM_NOTE_CLAP: u8 = 39;
/// General MIDI drum note: Closed Hi-Hat (`42`).
pub const GM_NOTE_CLOSED_HAT: u8 = 42;
/// General MIDI drum note: Low Tom / Perc (`45`).
pub const GM_NOTE_LOW_TOM: u8 = 45;
/// General MIDI drum note: Open Hi-Hat (`46`).
pub const GM_NOTE_OPEN_HAT: u8 = 46;
/// General MIDI drum note: Ride Cymbal (`51`).
pub const GM_NOTE_RIDE: u8 = 51;
/// Default fallback MIDI note (`C4 = 60`).
pub const DEFAULT_MIDI_NOTE_C4: u8 = 60;
/// Default octave (`4`) when note strings omit an octave suffix.
pub const DEFAULT_NOTE_OCTAVE: i32 = 4;
/// Maximum 7-bit MIDI note (`127`).
pub const MAX_MIDI_NOTE_I32: i32 = 127;

pub use tona_studio_protocol::params::{
    FX_SLOT_INFIX as FX_INFIX, NODE_GLOBAL, NODE_MACRO, NODE_MASTER_BUS as NODE_MASTER_BUS_ALIAS,
    NODE_MASTER_FILTER as NODE_MASTER_FILTER_ALIAS, NODE_METRONOME, NODE_OUT as NODE_OUT_ALIAS,
    PARAM_ATTACK, PARAM_BYPASS, PARAM_CEILING, PARAM_CEILING_DB, PARAM_CUTOFF, PARAM_DECAY,
    PARAM_DRIVE, PARAM_FEEDBACK, PARAM_FILTER_TYPE, PARAM_FREEZE, PARAM_GAIN, PARAM_GAIN_DB,
    PARAM_HPF_CUTOFF, PARAM_INVERT_PHASE, PARAM_LIMITER_CEILING, PARAM_METRONOME_ENABLED,
    PARAM_METRONOME_VOLUME_DB, PARAM_MIX, PARAM_MUTED, PARAM_PAN, PARAM_PITCH, PARAM_RELEASE,
    PARAM_RESONANCE, PARAM_REVERSE, PARAM_SAMPLE_END, PARAM_SAMPLE_START, PARAM_SEND_A_DB,
    PARAM_SEND_A_PRE_FADER, PARAM_SEND_B_DB, PARAM_SEND_B_PRE_FADER, PARAM_SOLO, PARAM_SOLOED,
    PARAM_STEREO_WIDTH, PARAM_SUSTAIN, PARAM_TIME, PARAM_TIME_STRETCH, PARAM_VOLUME_DB,
    PARAM_WIDTH, SEND_NODE_PREFIX, TRACK_NODE_PREFIX as TRACK_PREFIX,
};

pub(crate) const STRIP_SUFFIX: &str = "_strip";
pub(crate) const FADER_SUFFIX: &str = "_fader";
pub(crate) const PHASE_SUFFIX: &str = "_phase";
pub(crate) const SEND_INFIX: &str = "_send_";
pub(crate) const PREFADER_SEND_INFIX: &str = "_prefader_send_";
pub(crate) const NODE_LOUDNESS_METER: &str = "__vibe_loudness__";
pub(crate) const MODULE_REVERB_NAME: &str = "Reverb";
pub(crate) const MODULE_DRUM_SYNTH_NAME: &str = "DrumSynth";
pub(crate) const PARAM_START: &str = "start";
pub(crate) const PARAM_END: &str = "end";
pub(crate) const PARAM_RESET_LOUDNESS_METER: &str = "reset_loudness_meter";
pub(crate) const SAMPLE_PARAM_KEYS: [&str; 3] = ["sample", "file", "path"];
pub(crate) const DRUM_TARGET_GM_NOTES: [u8; 7] = [
    GM_NOTE_KICK,
    GM_NOTE_SNARE,
    GM_NOTE_CLAP,
    GM_NOTE_CLOSED_HAT,
    GM_NOTE_LOW_TOM,
    GM_NOTE_OPEN_HAT,
    GM_NOTE_RIDE,
];

pub(crate) const MIDI_CC_ALL_NOTES_OFF: u8 = 123;
pub(crate) const MIDI_CHANNEL_COUNT: u8 = 16;
pub(crate) const PUNCH_SUB_DROP_MIDI_NOTE: u8 = 24;
pub(crate) const PUNCH_DEFAULT_CUTOFF_HZ: f32 = 4_000.0;
pub(crate) const PUNCH_DEFAULT_RESONANCE: f32 = 0.2;
pub(crate) const PUNCH_DEFAULT_HPF_HZ: f32 = 30.0;
pub(crate) const PUNCH_DEFAULT_TIME_SECS: f32 = 0.25;
pub(crate) const PUNCH_DEFAULT_FEEDBACK: f32 = 0.35;
pub(crate) const PUNCH_DEFAULT_MIX: f32 = 0.25;
pub(crate) const PUNCH_DEFAULT_FREEZE: f32 = 0.0;
pub(crate) const PUNCH_DEFAULT_DRIVE: f32 = 0.15;
pub(crate) const PUNCH_DEFAULT_RELEASE_SECS: f32 = 0.18;
pub(crate) const FILTER_SUFFIX: &str = "_filter";
pub(crate) const SRC_SUFFIX: &str = "_src";
pub(crate) const MOD_PREFIX: &str = "mod_";
pub(crate) const BUS_MEMBERS_PARAM: &str = "bus_members";
