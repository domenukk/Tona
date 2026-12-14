//! First-party VST3 plugin core and permissive `vst3 = "0.3"` COM exporter (`MIT OR Apache-2.0`).

pub mod com;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use audio_engine::{engine::AudioThreadState, queues::CommandQueue};
pub use com::{GetPluginFactory, Vst3EnumWidth, vst3_i32, vst3_u16, vst3_u32};
use crossbeam_channel::Receiver;

/// 16-byte VST3 component class identifier (`"TonaRackVST30000"`).
pub const VST3_CLASS_ID: [u8; 16] = *b"TonaRackVST30000";
/// Plugin display name.
pub const VST3_NAME: &str = "TonaRack";
/// Plugin vendor name.
pub const VST3_VENDOR: &str = "Tona";
/// Plugin homepage URL.
pub const VST3_URL: &str = "https://tona.studio";
/// Plugin support email address.
pub const VST3_EMAIL: &str = "info@tona.studio";
/// Plugin version string matching `Cargo.toml`.
pub const VST3_VERSION: &str = env!("CARGO_PKG_VERSION");
/// VST3 class category for audio processors/instruments.
pub const VST3_CATEGORY: &str = "Audio Module Class";
/// Pipe-delimited VST3 subcategories (`Instrument|Synth`).
pub const VST3_SUBCATEGORIES: &str = "Instrument|Synth";
/// Reported VST3 SDK version string.
pub const VST3_SDK_VERSION: &str = "VST 3.7.12";
/// Number of main stereo audio input channels.
pub const MAIN_INPUT_CHANNELS: usize = 2;
/// Number of main stereo audio output channels.
pub const MAIN_OUTPUT_CHANNELS: usize = 2;
/// Number of automatable VST3 parameters exposed by [`TonaRackVst3Plugin`].
pub const PARAM_COUNT: usize = 8;

use crate::audio::plugin_synth::{
    MAX_PLUGIN_VOICES, PluginSynthPatch, PluginSynthVoice, note_off_polyphonic, note_on_polyphonic,
    render_voices_if_silent,
};

const DEFAULT_RT_MAX_FRAMES: usize = 8192;
const DEFAULT_RT_MAX_CHANNELS: usize = 8;
const DEFAULT_RT_BUFFER_SAMPLES: usize = DEFAULT_RT_MAX_FRAMES * DEFAULT_RT_MAX_CHANNELS;

/// Strongly-typed parameter identifiers for [`TonaRackVst3Plugin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum TonaRackParamId {
    Cutoff = 0,
    Resonance = 1,
    Detune = 2,
    Drive = 3,
    Attack = 4,
    Release = 5,
    Mix = 6,
    Gain = 7,
}

impl TonaRackParamId {
    /// Canonical ordered list of all plugin parameters.
    pub const ALL: [Self; PARAM_COUNT] = [
        Self::Cutoff,
        Self::Resonance,
        Self::Detune,
        Self::Drive,
        Self::Attack,
        Self::Release,
        Self::Mix,
        Self::Gain,
    ];

    /// Converts a raw VST3 `ParamID` (`u32`) into a typed [`TonaRackParamId`].
    #[must_use]
    pub const fn from_u32(id: u32) -> Option<Self> {
        match id {
            0 => Some(Self::Cutoff),
            1 => Some(Self::Resonance),
            2 => Some(Self::Detune),
            3 => Some(Self::Drive),
            4 => Some(Self::Attack),
            5 => Some(Self::Release),
            6 => Some(Self::Mix),
            7 => Some(Self::Gain),
            _ => None,
        }
    }

    /// Returns the zero-based array index for this parameter.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Returns the stable machine key (`"cutoff"`, `"res"`, ...).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Cutoff => "cutoff",
            Self::Resonance => "res",
            Self::Detune => "detune",
            Self::Drive => "drive",
            Self::Attack => "attack",
            Self::Release => "release",
            Self::Mix => "mix",
            Self::Gain => "gain",
        }
    }

    /// Returns the human-readable title shown by VST3 hosts.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Cutoff => "cutoff",
            Self::Resonance => "resonance",
            Self::Detune => "detune",
            Self::Drive => "drive",
            Self::Attack => "attack",
            Self::Release => "release",
            Self::Mix => "mix",
            Self::Gain => "gain",
        }
    }

    /// Returns the unit label shown by VST3 hosts.
    #[must_use]
    pub const fn units(self) -> &'static str {
        match self {
            Self::Cutoff => "Hz",
            Self::Attack | Self::Release => "s",
            Self::Resonance | Self::Detune | Self::Drive | Self::Mix | Self::Gain => "",
        }
    }

    /// Returns the linear `(min, max)` plain range.
    #[must_use]
    pub const fn range(self) -> (f64, f64) {
        match self {
            Self::Cutoff => (20.0, 20_000.0),
            Self::Resonance
            | Self::Detune
            | Self::Drive
            | Self::Attack
            | Self::Release
            | Self::Mix
            | Self::Gain => (0.0, 1.0),
        }
    }

    /// Returns the default plain parameter value.
    #[must_use]
    pub const fn default_plain(self) -> f64 {
        match self {
            Self::Cutoff => 1800.0,
            Self::Resonance => 0.40,
            Self::Detune => 0.22,
            Self::Drive => 0.20,
            Self::Attack => 0.008,
            Self::Release => 0.35,
            Self::Mix | Self::Gain => 1.0,
        }
    }

    /// Converts a plain value into a normalized `[0.0, 1.0]` VST3 value.
    #[must_use]
    pub fn plain_to_normalized(self, plain: f64) -> f64 {
        let (min, max) = self.range();
        if !plain.is_finite() || (max - min).abs() <= f64::EPSILON {
            return 0.0;
        }
        ((plain - min) / (max - min)).clamp(0.0, 1.0)
    }

    /// Converts a normalized `[0.0, 1.0]` VST3 value into a plain value.
    #[must_use]
    pub fn normalized_to_plain(self, normalized: f64) -> f64 {
        let (min, max) = self.range();
        let clamped = if normalized.is_finite() {
            normalized.clamp(0.0, 1.0)
        } else {
            0.0
        };
        min + clamped * (max - min)
    }

    /// Returns the default normalized `[0.0, 1.0]` VST3 value.
    #[must_use]
    pub fn default_normalized(self) -> f64 {
        self.plain_to_normalized(self.default_plain())
    }
}

/// Static descriptor for a [`TonaRackVst3Plugin`] parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TonaRackParamDescriptor {
    pub id: TonaRackParamId,
    pub key: &'static str,
    pub title: &'static str,
    pub units: &'static str,
    pub min: f64,
    pub max: f64,
    pub default_plain: f64,
}

const PARAM_DESCRIPTORS: [TonaRackParamDescriptor; PARAM_COUNT] = [
    TonaRackParamDescriptor {
        id: TonaRackParamId::Cutoff,
        key: "cutoff",
        title: "cutoff",
        units: "Hz",
        min: 20.0,
        max: 20_000.0,
        default_plain: 1800.0,
    },
    TonaRackParamDescriptor {
        id: TonaRackParamId::Resonance,
        key: "res",
        title: "resonance",
        units: "",
        min: 0.0,
        max: 1.0,
        default_plain: 0.40,
    },
    TonaRackParamDescriptor {
        id: TonaRackParamId::Detune,
        key: "detune",
        title: "detune",
        units: "",
        min: 0.0,
        max: 1.0,
        default_plain: 0.22,
    },
    TonaRackParamDescriptor {
        id: TonaRackParamId::Drive,
        key: "drive",
        title: "drive",
        units: "",
        min: 0.0,
        max: 1.0,
        default_plain: 0.20,
    },
    TonaRackParamDescriptor {
        id: TonaRackParamId::Attack,
        key: "attack",
        title: "attack",
        units: "s",
        min: 0.0,
        max: 1.0,
        default_plain: 0.008,
    },
    TonaRackParamDescriptor {
        id: TonaRackParamId::Release,
        key: "release",
        title: "release",
        units: "s",
        min: 0.0,
        max: 1.0,
        default_plain: 0.35,
    },
    TonaRackParamDescriptor {
        id: TonaRackParamId::Mix,
        key: "mix",
        title: "mix",
        units: "",
        min: 0.0,
        max: 1.0,
        default_plain: 1.0,
    },
    TonaRackParamDescriptor {
        id: TonaRackParamId::Gain,
        key: "gain",
        title: "gain",
        units: "",
        min: 0.0,
        max: 1.0,
        default_plain: 1.0,
    },
];

/// Lock-free atomic parameter bank shared between the VST3 audio processor and edit controller.
#[derive(Debug)]
pub struct TonaRackVst3Params {
    normalized_bits: [AtomicU64; PARAM_COUNT],
}

impl Default for TonaRackVst3Params {
    fn default() -> Self {
        Self {
            normalized_bits: TonaRackParamId::ALL
                .map(|id| AtomicU64::new(id.default_normalized().to_bits())),
        }
    }
}

impl TonaRackVst3Params {
    /// Reads the normalized `[0.0, 1.0]` value of `id`.
    #[must_use]
    pub fn get_normalized(&self, id: TonaRackParamId) -> f64 {
        f64::from_bits(self.normalized_bits[id.index()].load(Ordering::Relaxed))
    }

    /// Writes a normalized `[0.0, 1.0]` value for `id` (non-finite inputs are ignored).
    pub fn set_normalized(&self, id: TonaRackParamId, value: f64) {
        if value.is_finite() {
            self.normalized_bits[id.index()]
                .store(value.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    /// Reads the plain value of `id` as `f32`.
    #[must_use]
    pub fn get_plain_f32(&self, id: TonaRackParamId) -> f32 {
        id.normalized_to_plain(self.get_normalized(id)) as f32
    }

    /// Writes a plain value for `id`.
    pub fn set_plain(&self, id: TonaRackParamId, plain: f64) {
        self.set_normalized(id, id.plain_to_normalized(plain));
    }

    /// Snapshots all normalized parameter values in canonical order.
    #[must_use]
    pub fn snapshot_normalized(&self) -> [f64; PARAM_COUNT] {
        TonaRackParamId::ALL.map(|id| self.get_normalized(id))
    }

    /// Restores all normalized parameter values from a snapshot.
    pub fn restore_normalized(&self, values: &[f64; PARAM_COUNT]) {
        for id in TonaRackParamId::ALL {
            self.set_normalized(id, values[id.index()]);
        }
    }
}

/// Note event delivered into [`TonaRackVst3Plugin::process_planar`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PluginNoteEvent {
    NoteOn { note: u8, velocity: f32 },
    NoteOff { note: u8 },
}

/// Host processing setup passed to [`TonaRackVst3Plugin::initialize`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PluginBufferConfig {
    pub sample_rate: f32,
    pub max_buffer_size: usize,
}

/// First-party `TonaRack` VST3 instrument/effect DSP core.
#[derive(Debug)]
pub struct TonaRackVst3Plugin {
    params: Arc<TonaRackVst3Params>,
    audio_state: Option<AudioThreadState>,
    command_rx: Option<CommandQueue>,
    init_receiver: Receiver<(AudioThreadState, CommandQueue)>,
    shutdown_flag: Arc<AtomicBool>,
    interleaved_buffer: Vec<f32>,
    input_interleaved_buffer: Vec<f32>,
    voices: [PluginSynthVoice; MAX_PLUGIN_VOICES],
    patch: PluginSynthPatch,
    sample_rate: f32,
}

impl Drop for TonaRackVst3Plugin {
    fn drop(&mut self) {
        self.shutdown_flag.store(true, Ordering::Relaxed);
    }
}

fn create_headless_audio_state() -> (AudioThreadState, CommandQueue) {
    let command_queue = CommandQueue::with_capacity(4096);
    let mut state = AudioThreadState::new(2, 44_100.0);
    state.status_queue = Some(Arc::new(audio_engine::queues::StatusQueue::new()));
    state.undo_queue = Some(Arc::new(audio_engine::queues::UndoQueue::new()));
    state.arranger_gc_queue = Some(Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    state.custom_msg_gc_queue = Some(Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    state.node_gc_queue = Some(Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    (state, command_queue)
}

impl Default for TonaRackVst3Plugin {
    fn default() -> Self {
        Self::with_params(Arc::new(TonaRackVst3Params::default()))
    }
}

impl TonaRackVst3Plugin {
    /// Creates a new plugin instance sharing `params` with its VST3 `IEditController`.
    #[must_use]
    pub fn with_params(params: Arc<TonaRackVst3Params>) -> Self {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let headless = !matches!(
            std::env::var("TONARACK_HEADLESS").as_deref(),
            Ok("0" | "false" | "FALSE")
        );

        let (initial_state, initial_rx) = if headless {
            let (state, cmd_rx) = create_headless_audio_state();
            (Some(state), Some(cmd_rx))
        } else {
            let flag_for_thread = shutdown_flag.clone();
            thread::spawn(move || {
                let mut app = crate::create_app(headless);

                app.add_systems(
                    bevy::prelude::Startup,
                    move |world: &mut bevy::prelude::World| {
                        if let Some((state, rx)) = world
                            .remove_non_send::<crate::audio::backend::PendingAudioEngine>()
                            .and_then(|mut pending| {
                                let state = pending.inner.take()?;
                                Some((state, pending.rx))
                            })
                            && let Err(e) = tx.send((state, rx))
                        {
                            bevy::log::error!(
                                "TonaRack VST3: Failed to send audio state to plugin: {e:?}"
                            );
                        }
                    },
                );

                while !flag_for_thread.load(Ordering::Relaxed) {
                    app.update();
                    thread::sleep(Duration::from_millis(5));
                }
            });
            (None, None)
        };

        Self {
            params,
            audio_state: initial_state,
            command_rx: initial_rx,
            init_receiver: rx,
            shutdown_flag,
            interleaved_buffer: vec![0.0; DEFAULT_RT_BUFFER_SAMPLES],
            input_interleaved_buffer: vec![0.0; DEFAULT_RT_BUFFER_SAMPLES],
            voices: [PluginSynthVoice::default(); MAX_PLUGIN_VOICES],
            patch: PluginSynthPatch::default(),
            sample_rate: 44_100.0,
        }
    }

    /// Returns static metadata descriptors for all exposed VST3 parameters.
    #[must_use]
    pub const fn param_descriptors() -> &'static [TonaRackParamDescriptor; PARAM_COUNT] {
        &PARAM_DESCRIPTORS
    }

    /// Returns the shared lock-free parameter bank.
    #[must_use]
    pub const fn params(&self) -> &Arc<TonaRackVst3Params> {
        &self.params
    }

    /// Creates the native editor facade configured from `TONARACK_GUI_MODE`.
    #[must_use]
    pub fn editor() -> crate::plugin_ui::editor::TonaRackPluginEditor {
        let is_floating = std::env::var("TONARACK_GUI_MODE").is_ok_and(|v| v == "floating");
        crate::plugin_ui::editor::TonaRackPluginEditor { is_floating }
    }

    /// Configures sample rate and pre-allocated real-time buffer capacity.
    pub fn initialize(&mut self, buffer_config: PluginBufferConfig) -> bool {
        self.sample_rate = buffer_config.sample_rate.max(8_000.0);
        let max_samples = buffer_config
            .max_buffer_size
            .max(DEFAULT_RT_MAX_FRAMES)
            .saturating_mul(DEFAULT_RT_MAX_CHANNELS);
        if self.interleaved_buffer.len() < max_samples {
            self.interleaved_buffer.resize(max_samples, 0.0);
        }
        if self.input_interleaved_buffer.len() < max_samples {
            self.input_interleaved_buffer.resize(max_samples, 0.0);
        }
        if let Some(ref mut state) = self.audio_state {
            state.hot_swap_sample_rate_and_channels(
                self.sample_rate,
                state.hardware_channels.max(MAIN_OUTPUT_CHANNELS),
            );
        } else {
            match self.init_receiver.recv_timeout(Duration::from_secs(2)) {
                Ok((mut state, rx)) => {
                    state.hot_swap_sample_rate_and_channels(
                        self.sample_rate,
                        state.hardware_channels.max(MAIN_OUTPUT_CHANNELS),
                    );
                    self.audio_state = Some(state);
                    self.command_rx = Some(rx);
                }
                Err(e) => {
                    bevy::log::error!("TonaRack VST3: Timeout waiting for Bevy init: {e:?}");
                }
            }
        }
        true
    }

    /// Silences and resets all active synth voices.
    pub fn reset(&mut self) {
        self.voices = [PluginSynthVoice::default(); MAX_PLUGIN_VOICES];
    }

    /// Triggers a polyphonic note-on with releasing-first voice stealing.
    pub fn handle_note_on(&mut self, note: u8, velocity: f32) {
        note_on_polyphonic(&mut self.voices, note, velocity);
    }

    /// Triggers a note-off for every active voice matching `note`.
    pub fn handle_note_off(&mut self, note: u8) {
        note_off_polyphonic(&mut self.voices, note);
    }

    /// Processes a planar audio block (`outputs` written in place) with incoming `events`.
    pub fn process_planar(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        events: &[PluginNoteEvent],
    ) {
        self.patch.cutoff_hz = self
            .params
            .get_plain_f32(TonaRackParamId::Cutoff)
            .clamp(20.0, 20_000.0);
        self.patch.resonance = self
            .params
            .get_plain_f32(TonaRackParamId::Resonance)
            .clamp(0.0, 0.95);
        self.patch.detune = self
            .params
            .get_plain_f32(TonaRackParamId::Detune)
            .clamp(0.0, 1.0);
        self.patch.drive = self
            .params
            .get_plain_f32(TonaRackParamId::Drive)
            .clamp(0.0, 1.0);
        self.patch.attack_sec = self
            .params
            .get_plain_f32(TonaRackParamId::Attack)
            .clamp(0.001, 4.0);
        self.patch.release_sec = self
            .params
            .get_plain_f32(TonaRackParamId::Release)
            .clamp(0.005, 8.0);
        self.patch.mix = self
            .params
            .get_plain_f32(TonaRackParamId::Mix)
            .clamp(0.0, 1.0);
        self.patch.gain = self
            .params
            .get_plain_f32(TonaRackParamId::Gain)
            .clamp(0.0, 4.0);

        for &event in events {
            match event {
                PluginNoteEvent::NoteOn { note, velocity } => self.handle_note_on(note, velocity),
                PluginNoteEvent::NoteOff { note } => self.handle_note_off(note),
            }
        }

        let channels = outputs.len();
        let Some(frames) = outputs.iter().map(|ch| ch.len()).min() else {
            return;
        };
        if frames == 0 || channels == 0 {
            return;
        }

        let buf_cap = self
            .interleaved_buffer
            .len()
            .min(self.input_interleaved_buffer.len());
        let max_chunk_frames = buf_cap / channels;
        if max_chunk_frames == 0 {
            return;
        }

        let mut frame_offset = 0usize;
        while frame_offset < frames {
            let chunk_frames = (frames - frame_offset).min(max_chunk_frames);
            let chunk_samples = chunk_frames * channels;

            self.input_interleaved_buffer[..chunk_samples].fill(0.0);
            for (c, in_ch) in inputs.iter().enumerate().take(channels) {
                let avail = in_ch.len().saturating_sub(frame_offset).min(chunk_frames);
                for i in 0..avail {
                    self.input_interleaved_buffer[i * channels + c] = in_ch[frame_offset + i];
                }
            }

            if let (Some(state), Some(rx)) = (&mut self.audio_state, &self.command_rx) {
                state.hardware_channels = channels;
                state.process(
                    &mut self.interleaved_buffer[..chunk_samples],
                    Some(&self.input_interleaved_buffer[..chunk_samples]),
                    rx,
                );
            } else {
                self.interleaved_buffer[..chunk_samples].fill(0.0);
            }

            render_voices_if_silent(
                &mut self.voices,
                &self.patch,
                &mut self.interleaved_buffer[..chunk_samples],
                chunk_frames,
                channels,
                self.sample_rate,
            );

            for (c, out_ch) in outputs.iter_mut().enumerate().take(channels) {
                for i in 0..chunk_frames {
                    out_ch[frame_offset + i] = self.interleaved_buffer[i * channels + c];
                }
            }
            frame_offset += chunk_frames;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SR: f32 = 48_000.0;

    #[test]
    fn vst3_voice_stealing_prefers_releasing_voice_over_held_voices() {
        let mut plugin = TonaRackVst3Plugin::default();
        for idx in 0..MAX_PLUGIN_VOICES {
            plugin.handle_note_on(48 + u8::try_from(idx).expect("voice idx fits u8"), 0.9);
        }
        let block = crate::audio::plugin_synth::PreparedSynthBlock::new(TEST_SR, &plugin.patch);
        for _ in 0..256 {
            for voice in &mut plugin.voices {
                let (l, r) = voice.next_stereo_sample(&block);
                assert!(l.is_finite() && r.is_finite());
            }
        }
        let released_slot = 5;
        let released_note = plugin.voices[released_slot].note;
        plugin.handle_note_off(released_note);
        assert!(plugin.voices[released_slot].releasing);

        let newcomer_note = 96;
        plugin.handle_note_on(newcomer_note, 0.8);
        assert_eq!(
            plugin.voices[released_slot].note, newcomer_note,
            "Voice allocator must steal releasing slot before active held voices"
        );
        assert!(!plugin.voices[released_slot].releasing);
    }

    #[test]
    fn vst3_polyblep_saw_smooths_wrap_and_preallocates_rt_buffers() {
        let plugin = TonaRackVst3Plugin::default();
        assert_eq!(plugin.interleaved_buffer.len(), DEFAULT_RT_BUFFER_SAMPLES);
        assert_eq!(
            plugin.input_interleaved_buffer.len(),
            DEFAULT_RT_BUFFER_SAMPLES
        );

        let dt = 4_186.01_f32 / TEST_SR;
        let mut phase = 0.0_f32;
        let mut prev_blep = 0.0_f32;
        let mut prev_naive = 0.0_f32;
        let mut max_blep = 0.0_f32;
        let mut max_naive = 0.0_f32;
        for i in 0..2_048 {
            let blep = crate::audio::plugin_synth::bandlimited_saw(phase, dt);
            let naive = 2.0 * phase - 1.0;
            if i > 0 {
                max_blep = max_blep.max((blep - prev_blep).abs());
                max_naive = max_naive.max((naive - prev_naive).abs());
            }
            prev_blep = blep;
            prev_naive = naive;
            phase = (phase + dt).fract();
        }
        assert!(max_blep < max_naive * 0.85);
    }
}
