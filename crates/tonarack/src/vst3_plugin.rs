use std::{sync::Arc, thread, time::Duration};

use audio_engine::{engine::AudioThreadState, queues::CommandQueue};
use crossbeam_channel::Receiver;
use nih_plug::prelude::*;

const MAX_PLUGIN_VOICES: usize = 8;
const DEFAULT_RT_MAX_FRAMES: usize = 8192;
const DEFAULT_RT_MAX_CHANNELS: usize = 8;
const DEFAULT_RT_BUFFER_SAMPLES: usize = DEFAULT_RT_MAX_FRAMES * DEFAULT_RT_MAX_CHANNELS;

#[inline]
fn bandlimited_saw_vst3(phase: f32, dt: f32) -> f32 {
    (2.0 * phase - 1.0) - audio_engine::dsp::blep::two_point_bipolar_blep(phase, dt)
}

#[derive(Debug, Clone, Copy)]
struct PluginSynthPatch {
    cutoff_hz: f32,
    resonance: f32,
    detune: f32,
    drive: f32,
    attack_sec: f32,
    release_sec: f32,
    mix: f32,
    gain: f32,
}

impl Default for PluginSynthPatch {
    fn default() -> Self {
        Self {
            cutoff_hz: 1800.0,
            resonance: 0.40,
            detune: 0.22,
            drive: 0.20,
            attack_sec: 0.008,
            release_sec: 0.35,
            mix: 1.0,
            gain: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct PluginSynthVoice {
    active: bool,
    releasing: bool,
    note: u8,
    freq: f32,
    velocity: f32,
    env: f32,
    phase1: f32,
    phase2: f32,
    phase3: f32,
    sub_phase: f32,
    svf_ic1eq_l: f32,
    svf_ic2eq_l: f32,
    svf_ic1eq_r: f32,
    svf_ic2eq_r: f32,
    svf_ic1eq_b_l: f32,
    svf_ic2eq_b_l: f32,
    svf_ic1eq_b_r: f32,
    svf_ic2eq_b_r: f32,
}

impl PluginSynthVoice {
    fn note_on(&mut self, note: u8, velocity: f32) {
        let norm_vel = if velocity > 1.0 {
            (velocity / 127.0).clamp(0.0, 1.0)
        } else {
            velocity.clamp(0.0, 1.0)
        };
        if norm_vel <= 0.0 {
            self.note_off();
            return;
        }
        self.active = true;
        self.releasing = false;
        self.note = note;
        self.freq = 440.0 * 2.0_f32.powf((f32::from(note) - 69.0) / 12.0);
        self.velocity = norm_vel;
    }

    const fn note_off(&mut self) {
        if self.active {
            self.releasing = true;
        }
    }

    fn next_stereo_sample(&mut self, sample_rate: f32, patch: &PluginSynthPatch) -> (f32, f32) {
        if !self.active {
            return (0.0, 0.0);
        }
        let sr = sample_rate.max(8_000.0);
        if self.releasing {
            let rel_step = 1.0 / (patch.release_sec.clamp(0.01, 4.0) * sr);
            self.env = (self.env - rel_step).max(0.0);
            if self.env <= 1e-5 {
                self.active = false;
                self.releasing = false;
                return (0.0, 0.0);
            }
        } else {
            let att_step = 1.0 / (patch.attack_sec.clamp(0.001, 2.0) * sr);
            self.env = (self.env + att_step).min(0.85);
        }

        let spread = 0.001 + patch.detune.clamp(0.0, 1.0) * 0.018;
        let inc1 = (self.freq / sr).clamp(0.0, 0.45);
        let inc2 = ((self.freq * (1.0 + spread)) / sr).clamp(0.0, 0.45);
        let inc3 = ((self.freq * (1.0 - spread * 0.85)) / sr).clamp(0.0, 0.45);
        let inc_sub = ((self.freq * 0.5) / sr).clamp(0.0, 0.45);

        self.phase1 = (self.phase1 + inc1).fract();
        self.phase2 = (self.phase2 + inc2).fract();
        self.phase3 = (self.phase3 + inc3).fract();
        self.sub_phase = (self.sub_phase + inc_sub).fract();

        let saw1 = bandlimited_saw_vst3(self.phase1, inc1);
        let saw2 = bandlimited_saw_vst3(self.phase2, inc2);
        let saw3 = bandlimited_saw_vst3(self.phase3, inc3);
        let sub = (self.sub_phase * core::f32::consts::TAU).sin();

        let raw_l = 0.48 * saw1 + 0.36 * saw2 + 0.16 * saw3 + 0.18 * sub;
        let raw_r = 0.16 * saw1 + 0.36 * saw2 + 0.48 * saw3 + 0.18 * sub;

        let drv = 1.0 + patch.drive.clamp(0.0, 1.0) * 5.0;
        let drive_amt = patch.drive.clamp(0.0, 1.0);
        let driven_l = (raw_l * drv + 0.24 * drive_amt * (raw_l * drv * 3.5).sin()).tanh();
        let driven_r = (raw_r * drv + 0.24 * drive_amt * (raw_r * drv * 3.5).sin()).tanh();

        let fc = patch.cutoff_hz.clamp(40.0, 0.45 * sr);
        let g = (core::f32::consts::PI * fc / sr).tan();
        let k = 2.0 - 1.85 * patch.resonance.clamp(0.0, 0.95);
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let bright_boost = ((fc - 2000.0) / 5000.0).clamp(0.0, 1.0);

        let v3_l = driven_l - self.svf_ic2eq_l;
        let v1_l = a1 * self.svf_ic1eq_l + a2 * v3_l;
        let v2_l = self.svf_ic2eq_l + a2 * self.svf_ic1eq_l + a3 * v3_l;
        let hp_l = driven_l - k * v1_l - v2_l;
        self.svf_ic1eq_l = 2.0 * v1_l - self.svf_ic1eq_l;
        self.svf_ic2eq_l = 2.0 * v2_l - self.svf_ic2eq_l;

        let v3_b_l = v2_l - self.svf_ic2eq_b_l;
        let v1_b_l = a1 * self.svf_ic1eq_b_l + a2 * v3_b_l;
        let v2_b_l = self.svf_ic2eq_b_l + a2 * self.svf_ic1eq_b_l + a3 * v3_b_l;
        self.svf_ic1eq_b_l = 2.0 * v1_b_l - self.svf_ic1eq_b_l;
        self.svf_ic2eq_b_l = 2.0 * v2_b_l - self.svf_ic2eq_b_l;

        let v3_r = driven_r - self.svf_ic2eq_r;
        let v1_r = a1 * self.svf_ic1eq_r + a2 * v3_r;
        let v2_r = self.svf_ic2eq_r + a2 * self.svf_ic1eq_r + a3 * v3_r;
        let hp_r = driven_r - k * v1_r - v2_r;
        self.svf_ic1eq_r = 2.0 * v1_r - self.svf_ic1eq_r;
        self.svf_ic2eq_r = 2.0 * v2_r - self.svf_ic2eq_r;

        let v3_b_r = v2_r - self.svf_ic2eq_b_r;
        let v1_b_r = a1 * self.svf_ic1eq_b_r + a2 * v3_b_r;
        let v2_b_r = self.svf_ic2eq_b_r + a2 * self.svf_ic1eq_b_r + a3 * v3_b_r;
        self.svf_ic1eq_b_r = 2.0 * v1_b_r - self.svf_ic1eq_b_r;
        self.svf_ic2eq_b_r = 2.0 * v2_b_r - self.svf_ic2eq_b_r;

        let shaped_l = v2_b_l + bright_boost * 0.70 * hp_l;
        let shaped_r = v2_b_r + bright_boost * 0.70 * hp_r;
        let mix = patch.mix.clamp(0.0, 1.0);
        let amp = self.env * self.velocity * 0.26 * patch.gain.clamp(0.0, 4.0);
        (
            (raw_l * (1.0 - mix) + shaped_l * mix) * amp,
            (raw_r * (1.0 - mix) + shaped_r * mix) * amp,
        )
    }
}

#[derive(Debug)]
pub struct TonaRackVst3Plugin {
    params: Arc<TonaRackParams>,
    audio_state: Option<AudioThreadState>,
    command_rx: Option<CommandQueue>,
    init_receiver: Receiver<(AudioThreadState, CommandQueue)>,
    shutdown_flag: Arc<std::sync::atomic::AtomicBool>,
    interleaved_buffer: Vec<f32>,
    input_interleaved_buffer: Vec<f32>,
    voices: [PluginSynthVoice; MAX_PLUGIN_VOICES],
    patch: PluginSynthPatch,
    sample_rate: f32,
}

impl Drop for TonaRackVst3Plugin {
    fn drop(&mut self) {
        self.shutdown_flag
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[derive(Params)]
struct TonaRackParams {
    #[id = "cutoff"]
    pub cutoff: FloatParam,
    #[id = "res"]
    pub resonance: FloatParam,
    #[id = "detune"]
    pub detune: FloatParam,
    #[id = "drive"]
    pub drive: FloatParam,
    #[id = "attack"]
    pub attack: FloatParam,
    #[id = "release"]
    pub release: FloatParam,
    #[id = "mix"]
    pub mix: FloatParam,
    #[id = "gain"]
    pub gain: FloatParam,
}

impl Default for TonaRackParams {
    fn default() -> Self {
        Self {
            cutoff: FloatParam::new(
                "cutoff",
                1800.0,
                FloatRange::Linear {
                    min: 20.0,
                    max: 20_000.0,
                },
            ),
            resonance: FloatParam::new(
                "resonance",
                0.40,
                FloatRange::Linear { min: 0.0, max: 1.0 },
            ),
            detune: FloatParam::new("detune", 0.22, FloatRange::Linear { min: 0.0, max: 1.0 }),
            drive: FloatParam::new("drive", 0.20, FloatRange::Linear { min: 0.0, max: 1.0 }),
            attack: FloatParam::new("attack", 0.008, FloatRange::Linear { min: 0.0, max: 1.0 }),
            release: FloatParam::new("release", 0.35, FloatRange::Linear { min: 0.0, max: 1.0 }),
            mix: FloatParam::new("mix", 1.0, FloatRange::Linear { min: 0.0, max: 1.0 }),
            gain: FloatParam::new("gain", 1.0, FloatRange::Linear { min: 0.0, max: 1.0 }),
        }
    }
}

impl std::fmt::Debug for TonaRackParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TonaRackParams")
    }
}

fn create_headless_audio_state() -> (AudioThreadState, CommandQueue) {
    let command_queue = CommandQueue::with_capacity(4096);
    let mut state = AudioThreadState::new(2, 44_100.0);
    state.status_queue = Some(std::sync::Arc::new(audio_engine::queues::StatusQueue::new()));
    state.undo_queue = Some(std::sync::Arc::new(audio_engine::queues::UndoQueue::new()));
    state.arranger_gc_queue = Some(std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    state.custom_msg_gc_queue = Some(std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    state.node_gc_queue = Some(std::sync::Arc::new(crossbeam_queue::ArrayQueue::new(256)));
    (state, command_queue)
}

impl Default for TonaRackVst3Plugin {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let shutdown_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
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
                                "TonaRack VST3: Failed to send audio state to plugin: {:?}",
                                e
                            );
                        }
                    },
                );

                while !flag_for_thread.load(std::sync::atomic::Ordering::Relaxed) {
                    app.update();
                    thread::sleep(Duration::from_millis(5));
                }
            });
            (None, None)
        };

        Self {
            params: Arc::new(TonaRackParams::default()),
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
}

impl TonaRackVst3Plugin {
    fn handle_note_on(&mut self, note: u8, velocity: f32) {
        if let Some(slot) = self.voices.iter_mut().find(|v| v.active && v.note == note) {
            slot.note_on(note, velocity);
            return;
        }
        if let Some(slot) = self.voices.iter_mut().find(|v| !v.active) {
            slot.note_on(note, velocity);
            return;
        }
        let steal_idx = self
            .voices
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                b.releasing
                    .cmp(&a.releasing)
                    .then_with(|| a.env.total_cmp(&b.env))
            })
            .map_or(0, |(idx, _)| idx);
        self.voices[steal_idx].note_on(note, velocity);
    }

    fn handle_note_off(&mut self, note: u8) {
        for v in &mut self.voices {
            if v.active && v.note == note {
                v.note_off();
            }
        }
    }
}

impl Plugin for TonaRackVst3Plugin {
    const NAME: &'static str = "TonaRack";
    const VENDOR: &'static str = "Tona";
    const URL: &'static str = "https://tona.studio";
    const EMAIL: &'static str = "info@tona.studio";

    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: std::num::NonZeroU32::new(2),
        main_output_channels: std::num::NonZeroU32::new(2),
        aux_input_ports: &[],
        aux_output_ports: &[],
        names: PortNames::const_default(),
    }];

    const MIDI_INPUT: MidiConfig = MidiConfig::Basic;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;

    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        let is_floating = std::env::var("TONARACK_GUI_MODE").is_ok_and(|v| v == "floating");
        Some(Box::new(crate::plugin_ui::editor::TonaRackPluginEditor {
            is_floating,
        }))
    }

    fn initialize(
        &mut self,
        _: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _: &mut impl InitContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate.max(8_000.0);
        let max_samples = (buffer_config.max_buffer_size as usize)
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
                state.hardware_channels.max(2),
            );
        } else {
            match self.init_receiver.recv_timeout(Duration::from_secs(2)) {
                Ok((mut state, rx)) => {
                    state.hot_swap_sample_rate_and_channels(
                        self.sample_rate,
                        state.hardware_channels.max(2),
                    );
                    self.audio_state = Some(state);
                    self.command_rx = Some(rx);
                }
                Err(e) => {
                    bevy::log::error!("TonaRack VST3: Timeout waiting for Bevy init: {:?}", e);
                }
            }
        }
        true
    }

    fn reset(&mut self) {
        self.voices = [PluginSynthVoice::default(); MAX_PLUGIN_VOICES];
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        self.patch.cutoff_hz = self.params.cutoff.value().clamp(20.0, 20_000.0);
        self.patch.resonance = self.params.resonance.value().clamp(0.0, 0.95);
        self.patch.detune = self.params.detune.value().clamp(0.0, 1.0);
        self.patch.drive = self.params.drive.value().clamp(0.0, 1.0);
        self.patch.attack_sec = self.params.attack.value().clamp(0.001, 4.0);
        self.patch.release_sec = self.params.release.value().clamp(0.005, 8.0);
        self.patch.mix = self.params.mix.value().clamp(0.0, 1.0);
        self.patch.gain = self.params.gain.value().clamp(0.0, 4.0);

        while let Some(event) = context.next_event() {
            match event {
                NoteEvent::NoteOn { note, velocity, .. } => {
                    self.handle_note_on(note, velocity);
                }
                NoteEvent::NoteOff { note, .. } => {
                    self.handle_note_off(note);
                }
                _ => {}
            }
        }

        let frames = buffer.samples();
        let channels = buffer.channels();
        if frames == 0 || channels == 0 {
            return ProcessStatus::Normal;
        }

        let buf_cap = self
            .interleaved_buffer
            .len()
            .min(self.input_interleaved_buffer.len());
        let max_chunk_frames = buf_cap / channels;
        if max_chunk_frames == 0 {
            return ProcessStatus::Normal;
        }

        let channel_slices = buffer.as_slice();
        let mut frame_offset = 0usize;
        while frame_offset < frames {
            let chunk_frames = (frames - frame_offset).min(max_chunk_frames);
            let chunk_samples = chunk_frames * channels;

            for (c, channel) in channel_slices.iter().enumerate().take(channels) {
                for i in 0..chunk_frames {
                    self.input_interleaved_buffer[i * channels + c] = channel[frame_offset + i];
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

            let is_silent = self.interleaved_buffer[..chunk_samples]
                .iter()
                .all(|s| s.abs() < 1e-6);
            if is_silent && self.voices.iter().any(|v| v.active) {
                let sr = self.sample_rate.max(8_000.0);
                for i in 0..chunk_frames {
                    let mut sum_l = 0.0_f32;
                    let mut sum_r = 0.0_f32;
                    for v in &mut self.voices {
                        if v.active {
                            let (l, r) = v.next_stereo_sample(sr, &self.patch);
                            sum_l += l;
                            sum_r += r;
                        }
                    }
                    if channels >= 2 {
                        self.interleaved_buffer[i * channels] = sum_l;
                        self.interleaved_buffer[i * channels + 1] = sum_r;
                    } else if channels == 1 {
                        self.interleaved_buffer[i] = f32::midpoint(sum_l, sum_r);
                    }
                }
            }

            for (c, channel) in channel_slices.iter_mut().enumerate().take(channels) {
                for i in 0..chunk_frames {
                    channel[frame_offset + i] = self.interleaved_buffer[i * channels + c];
                }
            }
            frame_offset += chunk_frames;
        }

        ProcessStatus::Normal
    }
}

impl Vst3Plugin for TonaRackVst3Plugin {
    const VST3_CLASS_ID: [u8; 16] = *b"TonaRackVST30000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

nih_export_vst3!(TonaRackVst3Plugin);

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
        // Advance all envelopes so every held voice has high amplitude.
        let patch = plugin.patch;
        for _ in 0..256 {
            for voice in &mut plugin.voices {
                let (l, r) = voice.next_stereo_sample(TEST_SR, &patch);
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
            let blep = bandlimited_saw_vst3(phase, dt);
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
