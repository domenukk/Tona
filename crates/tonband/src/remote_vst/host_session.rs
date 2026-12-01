//! 3-Tier Remote VST Authority Session & Thin-Client Viewport (`no_std` compatible).
//!
//! Coordinates live `Opus`/`Float32Pcm` audio streaming + 60 FPS `GuiFramePacket` video
//! (`Tier1LiveStream`), automatic `>= 500 ms` idle baking of full multi-bar section loops into
//! 24-bit lossless `.vstem` containers (`Tier2FrozenVstem`) with 2 ms equal-power crossfades,
//! and instant unfreeze on remote MIDI, knob automation, or GUI pointer/keyboard interaction.

use alloc::{string::String, sync::Arc, vec, vec::Vec};
use core::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    freeze::{TrackIdleBakeTracker, VstemContainer, VstemMetadata},
    gui_codec::{
        GuiFramePacket, GuiStreamDecoder, GuiStreamEncoder, QualityProfile,
        RemoteGuiDragArbitrator, map_letterboxed_gui_coords,
    },
    streamer::{
        AudioPayloadType, RemoteAudioPacket, RemoteParamEvent, RemoteStemReceiver,
        RemoteStemStreamer,
    },
};
use crate::fast_math::trig::{fast_cos, fast_sin};

/// Default number of bars baked into a Tier 2 `.vstem` loop container.
pub const DEFAULT_VSTEM_BAR_LENGTH: u32 = 4;

/// Default minimum loop length in frames baked into a `.vstem` container when offline rendering.
pub const DEFAULT_MIN_VSTEM_LOOP_FRAMES: usize = 4096;

/// Trait object signature for offline section rendering `(start_frame, out_l, out_r)`.
pub type OfflineSectionRenderFn = dyn Fn(usize, &mut [f32], &mut [f32]) + Send + Sync;

/// Shared callback invoked by `RemoteHostSession::process_host_block` to offline-render
/// the full `0..section_loop_frames` multi-bar section when idle freeze triggers.
#[derive(Clone)]
pub struct OfflineSectionRenderer(pub Arc<OfflineSectionRenderFn>);

impl fmt::Debug for OfflineSectionRenderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OfflineSectionRenderer(..)")
    }
}

/// Active execution tier for a remote VST track in a collaborative session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ActiveTier {
    /// Tier 1: Real-time live audio (`Opus` / `Float32Pcm`) + 60 FPS GUI video streaming.
    #[default]
    Tier1LiveStream,
    /// Tier 2: Idle track frozen into a 24-bit lossless `.vstem` container (`0` live audio bytes).
    Tier2FrozenVstem,
    /// Tier 3: Local semantic synth/DSP fallback when host authority is offline.
    Tier3SemanticFallback,
}

/// Command sent from a remote thin client to the VST host authority.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum RemoteHostCommand {
    /// Sample-accurate MIDI `NoteOn` / `NoteOff` event.
    MidiNote {
        note: u8,
        velocity: f32,
        is_note_on: bool,
        sample_offset: u32,
    },
    /// Normalized plugin parameter automation event.
    ParamAutomation(RemoteParamEvent),
    /// Mouse/touch pointer event inside the client's letterboxed VST viewport.
    PointerEvent {
        peer_id: u64,
        is_button_down: bool,
        local_x: f32,
        local_y: f32,
        widget_w: f32,
        widget_h: f32,
    },
    /// Keyboard event forwarded to the hosted plugin GUI.
    KeyEvent {
        peer_id: u64,
        key_code: u16,
        is_down: bool,
    },
}

/// Output packet bundle produced by `RemoteHostSession` on a single audio/GUI tick.
#[derive(Debug, Clone)]
pub struct HostTickBundle {
    pub active_tier: ActiveTier,
    pub audio_packet: Option<RemoteAudioPacket>,
    pub newly_baked_vstem: Option<VstemContainer>,
    pub gui_packet: Option<GuiFramePacket>,
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Computes a standard FIPS 180-4 SHA-256 digest formatted as `"sha256:<64-hex>"` via the `sha2` crate.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for byte in digest {
        out.push(HEX_DIGITS[(byte >> 4) as usize] as char);
        out.push(HEX_DIGITS[(byte & 0x0F) as usize] as char);
    }
    out
}

/// Host-side authority session owning a VST3/CLAP plugin instance and streaming to remote peers.
#[derive(Debug, Clone)]
pub struct RemoteHostSession {
    pub track_id: String,
    pub plugin_name: String,
    pub plugin_id: u32,
    pub sample_rate: u32,
    pub bpm: f64,
    pub bar_length: u32,
    pub section_loop_frames: usize,
    pub native_gui_w: u32,
    pub native_gui_h: u32,
    pub active_tier: ActiveTier,
    pub streamer: RemoteStemStreamer,
    pub gui_encoder: GuiStreamEncoder,
    pub idle_tracker: TrackIdleBakeTracker,
    pub drag_arbitrator: RemoteGuiDragArbitrator,
    pub param_values: [f32; 64],
    pub last_native_pointer: (u32, u32),
    pub last_key_event: Option<(u64, u16, bool)>,
    pub active_midi_note: Option<(u8, f32)>,
    pub frozen_vstem: Option<VstemContainer>,
    pub offline_section_renderer: Option<OfflineSectionRenderer>,
    /// Pre-allocated multi-block section loop capture buffer (Left channel).
    section_loop_l: Vec<f32>,
    /// Pre-allocated multi-block section loop capture buffer (Right channel).
    section_loop_r: Vec<f32>,
    /// Current write cursor within `section_loop_l` / `section_loop_r`.
    loop_write_cursor: usize,
    /// Total live frames accumulated since the last parameter/MIDI change.
    accumulated_clean_frames: usize,
}

impl RemoteHostSession {
    /// Creates a new `RemoteHostSession` initialized in `Tier1LiveStream`.
    #[must_use]
    pub fn new(
        track_id: String,
        plugin_name: String,
        plugin_id: u32,
        (sample_rate, bpm): (u32, f64),
        (native_gui_w, native_gui_h): (u32, u32),
        payload_type: AudioPayloadType,
        now_micros: u64,
    ) -> Self {
        let (sr, gw, gh) = (
            sample_rate.max(8_000),
            native_gui_w.max(64),
            native_gui_h.max(64),
        );
        let idle_tracker = TrackIdleBakeTracker::new(track_id.clone(), now_micros);
        let section_loop_frames = DEFAULT_MIN_VSTEM_LOOP_FRAMES;
        Self {
            track_id,
            plugin_name,
            plugin_id,
            sample_rate: sr,
            bpm: bpm.max(20.0),
            bar_length: DEFAULT_VSTEM_BAR_LENGTH,
            section_loop_frames,
            native_gui_w: gw,
            native_gui_h: gh,
            active_tier: ActiveTier::Tier1LiveStream,
            streamer: RemoteStemStreamer::new(plugin_id, sr, payload_type),
            gui_encoder: GuiStreamEncoder::new(gw as usize, gh as usize, QualityProfile::Lossless),
            idle_tracker,
            drag_arbitrator: RemoteGuiDragArbitrator::default(),
            param_values: [0.5; 64],
            last_native_pointer: (0, 0),
            last_key_event: None,
            active_midi_note: None,
            frozen_vstem: None,
            offline_section_renderer: None,
            section_loop_l: vec![0.0; section_loop_frames],
            section_loop_r: vec![0.0; section_loop_frames],
            loop_write_cursor: 0,
            accumulated_clean_frames: 0,
        }
    }

    /// Configures the exact section loop length in frames (`>= 512`) for offline `.vstem` baking.
    #[must_use]
    pub fn with_section_loop_frames(mut self, loop_frames: usize) -> Self {
        let len = loop_frames.max(512);
        self.section_loop_frames = len;
        self.section_loop_l.resize(len, 0.0);
        self.section_loop_r.resize(len, 0.0);
        self.loop_write_cursor %= len;
        self
    }

    /// Attaches an offline section renderer callback `(start_frame, out_l, out_r)` that
    /// `process_host_block` invokes automatically when `should_trigger_freeze` fires.
    #[must_use]
    pub fn with_offline_section_renderer(
        mut self,
        renderer: impl Fn(usize, &mut [f32], &mut [f32]) + Send + Sync + 'static,
    ) -> Self {
        self.offline_section_renderer = Some(OfflineSectionRenderer(Arc::new(renderer)));
        self
    }

    fn compute_plugin_state_hash(&self) -> String {
        let mut buf = Vec::with_capacity(272);
        buf.extend_from_slice(&self.plugin_id.to_le_bytes());
        buf.extend_from_slice(&self.bpm.to_bits().to_le_bytes());
        for &v in &self.param_values {
            buf.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        sha256_hex(&buf)
    }

    const fn reset_clean_loop_capture(&mut self) {
        self.accumulated_clean_frames = 0;
        self.loop_write_cursor = 0;
    }

    /// Appends a live rendered block (`left`, `right`) into the circular section loop buffer.
    fn record_into_section_loop(&mut self, left: &[f32], right: &[f32]) {
        let frames = left.len().min(right.len());
        let loop_len = self.section_loop_frames.max(1);
        if self.section_loop_l.len() != loop_len {
            self.section_loop_l.resize(loop_len, 0.0);
            self.section_loop_r.resize(loop_len, 0.0);
        }
        for i in 0..frames {
            let dst = (self.loop_write_cursor + i) % loop_len;
            self.section_loop_l[dst] = left[i];
            self.section_loop_r[dst] = right[i];
        }
        self.loop_write_cursor = (self.loop_write_cursor + frames) % loop_len;
        self.accumulated_clean_frames = self.accumulated_clean_frames.saturating_add(frames);
    }

    /// Executes an offline background render of the entire `section_loop_frames` loop using
    /// `render_offline_fn(start_frame, out_l, out_r)` and packages a 24-bit lossless `VstemContainer`.
    pub fn bake_offline_section_vstem(
        &mut self,
        mut render_offline_fn: impl FnMut(usize, &mut [f32], &mut [f32]),
    ) -> VstemContainer {
        let loop_len = self.section_loop_frames.max(512);
        if self.section_loop_l.len() != loop_len {
            self.section_loop_l.resize(loop_len, 0.0);
            self.section_loop_r.resize(loop_len, 0.0);
        }
        let block_size = 256usize;
        let mut offset = 0usize;
        while offset < loop_len {
            let chunk = (loop_len - offset).min(block_size);
            render_offline_fn(
                offset,
                &mut self.section_loop_l[offset..offset + chunk],
                &mut self.section_loop_r[offset..offset + chunk],
            );
            offset += chunk;
        }
        self.accumulated_clean_frames = loop_len;
        self.finalize_vstem_from_section_buffer()
    }

    fn finalize_vstem_from_section_buffer(&mut self) -> VstemContainer {
        let loop_len = self.section_loop_frames.max(512);
        let plugin_hash = self.compute_plugin_state_hash();
        let placeholder_meta = VstemMetadata {
            track_id: self.track_id.clone(),
            plugin_name: self.plugin_name.clone(),
            plugin_hash,
            bpm: self.bpm,
            bar_length: self.bar_length,
            sample_rate: self.sample_rate,
            channels: 2,
            total_frames: loop_len as u64,
            audio_payload_hash: String::new(),
        };
        let mut container = VstemContainer::create_from_buffers(
            placeholder_meta,
            &self.section_loop_l[..loop_len],
            &self.section_loop_r[..loop_len],
        );
        container.metadata.audio_payload_hash = sha256_hex(&container.payload_bytes);
        self.idle_tracker.mark_frozen();
        self.active_tier = ActiveTier::Tier2FrozenVstem;
        self.frozen_vstem = Some(container.clone());
        container
    }

    /// Processes a `RemoteHostCommand` from a collaborator at `now_micros`.
    pub fn handle_command(&mut self, cmd: RemoteHostCommand, now_micros: u64) -> bool {
        match cmd {
            RemoteHostCommand::MidiNote {
                note,
                velocity,
                is_note_on,
                ..
            } => {
                self.active_midi_note = (is_note_on && velocity > 0.0).then_some((note, velocity));
                self.idle_tracker.register_activity(now_micros);
                self.reset_clean_loop_capture();
                self.active_tier = ActiveTier::Tier1LiveStream;
            }
            RemoteHostCommand::ParamAutomation(event) => {
                self.param_values[(event.param_index as usize) & 63] =
                    event.normalized_value.clamp(0.0, 1.0);
                self.streamer.push_param_event(event);
                self.idle_tracker.register_activity(now_micros);
                self.reset_clean_loop_capture();
                self.active_tier = ActiveTier::Tier1LiveStream;
            }
            RemoteHostCommand::PointerEvent {
                peer_id,
                is_button_down,
                local_x,
                local_y,
                widget_w,
                widget_h,
            } => {
                if !self
                    .drag_arbitrator
                    .try_acquire_or_move(peer_id, is_button_down)
                {
                    return false;
                }
                self.last_native_pointer = map_letterboxed_gui_coords(
                    local_x,
                    local_y,
                    widget_w,
                    widget_h,
                    self.native_gui_w,
                    self.native_gui_h,
                );
                if is_button_down {
                    self.idle_tracker.register_activity(now_micros);
                    self.reset_clean_loop_capture();
                    self.active_tier = ActiveTier::Tier1LiveStream;
                }
            }
            RemoteHostCommand::KeyEvent {
                peer_id,
                key_code,
                is_down,
            } => {
                self.last_key_event = Some((peer_id, key_code, is_down));
                self.idle_tracker.register_activity(now_micros);
                self.reset_clean_loop_capture();
                self.active_tier = ActiveTier::Tier1LiveStream;
            }
        }
        true
    }

    /// Processes one host audio block (`left`, `right`) and optional `rgba_gui_frame` at `now_micros`.
    pub fn process_host_block(
        &mut self,
        left: &[f32],
        right: &[f32],
        rgba_gui_frame: Option<&[u8]>,
        now_micros: u64,
    ) -> HostTickBundle {
        for event in self.streamer.drain_param_events() {
            self.param_values[(event.param_index as usize) & 63] =
                event.normalized_value.clamp(0.0, 1.0);
        }
        let gui_packet = rgba_gui_frame.map(|frame| self.gui_encoder.encode_frame(frame));
        let frames = left.len().min(right.len());

        if self.active_tier != ActiveTier::Tier2FrozenVstem && frames > 0 {
            self.record_into_section_loop(&left[..frames], &right[..frames]);
        }

        if self.idle_tracker.should_trigger_freeze(now_micros) {
            let loop_len = self.section_loop_frames.max(512);
            if let Some(renderer) = self.offline_section_renderer.clone() {
                let vstem = self.bake_offline_section_vstem(|start_frame, out_l, out_r| {
                    (renderer.0)(start_frame, out_l, out_r);
                });
                return HostTickBundle {
                    active_tier: ActiveTier::Tier2FrozenVstem,
                    audio_packet: None,
                    newly_baked_vstem: Some(vstem),
                    gui_packet,
                };
            }
            if self.accumulated_clean_frames >= loop_len {
                let vstem = self.finalize_vstem_from_section_buffer();
                return HostTickBundle {
                    active_tier: ActiveTier::Tier2FrozenVstem,
                    audio_packet: None,
                    newly_baked_vstem: Some(vstem),
                    gui_packet,
                };
            }
        }

        if self.active_tier == ActiveTier::Tier2FrozenVstem {
            return HostTickBundle {
                active_tier: ActiveTier::Tier2FrozenVstem,
                audio_packet: None,
                newly_baked_vstem: None,
                gui_packet,
            };
        }

        let audio_packet = self.streamer.encode_stereo_block(left, right, now_micros);
        HostTickBundle {
            active_tier: ActiveTier::Tier1LiveStream,
            audio_packet: Some(audio_packet),
            newly_baked_vstem: None,
            gui_packet,
        }
    }
}

/// Client-side remote VST viewport & audio receiver with 2 ms equal-power tier crossfading.
#[derive(Debug, Clone)]
pub struct RemoteClientViewport {
    pub active_tier: ActiveTier,
    pub sample_rate: u32,
    pub receiver: RemoteStemReceiver,
    pub gui_decoder: GuiStreamDecoder,
    frozen_pcm_l: Vec<f32>,
    frozen_pcm_r: Vec<f32>,
    frozen_cursor: usize,
    live_frames_rendered: usize,
    last_live_l: Vec<f32>,
    last_live_r: Vec<f32>,
}

impl RemoteClientViewport {
    /// Creates a new `RemoteClientViewport` for `plugin_id` and GUI size `(width, height)`.
    #[must_use]
    pub fn new(plugin_id: u32, sample_rate: u32, width: usize, height: usize) -> Self {
        Self {
            active_tier: ActiveTier::Tier1LiveStream,
            sample_rate: sample_rate.max(8_000),
            receiver: RemoteStemReceiver::new(plugin_id),
            gui_decoder: GuiStreamDecoder::new(width, height),
            frozen_pcm_l: Vec::new(),
            frozen_pcm_r: Vec::new(),
            frozen_cursor: 0,
            live_frames_rendered: 0,
            last_live_l: vec![0.0; 256],
            last_live_r: vec![0.0; 256],
        }
    }

    /// Consumes a `HostTickBundle` and renders `out_l` and `out_r` with click-free tier transitions.
    pub fn render_tick(
        &mut self,
        bundle: &HostTickBundle,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> usize {
        let frames = out_l.len().min(out_r.len());
        if let Some(ref gui_pkt) = bundle.gui_packet {
            self.gui_decoder.decode_frame(gui_pkt);
        }
        if let Some(ref vstem) = bundle.newly_baked_vstem {
            let total = (vstem.metadata.total_frames as usize).max(1);
            self.frozen_pcm_l.resize(total, 0.0);
            self.frozen_pcm_r.resize(total, 0.0);
            vstem.decode_to_buffers(&mut self.frozen_pcm_l, &mut self.frozen_pcm_r);

            let start_cursor = self.live_frames_rendered % total;
            let xfade_samples = ((0.002 * (self.sample_rate as f32)) as usize).clamp(1, frames);
            for i in 0..frames {
                let v_idx = (start_cursor + i) % total;
                let v_l = self.frozen_pcm_l[v_idx];
                let v_r = self.frozen_pcm_r[v_idx];
                if i < xfade_samples {
                    let angle =
                        ((i as f32) / (xfade_samples as f32)) * core::f32::consts::FRAC_PI_2;
                    let (g_live, g_vstem) = (fast_cos(angle), fast_sin(angle));
                    let l_live = self.last_live_l.get(i).copied().unwrap_or(v_l);
                    let r_live = self.last_live_r.get(i).copied().unwrap_or(v_r);
                    out_l[i] = l_live * g_live + v_l * g_vstem;
                    out_r[i] = r_live * g_live + v_r * g_vstem;
                } else {
                    out_l[i] = v_l;
                    out_r[i] = v_r;
                }
            }
            self.frozen_cursor = (start_cursor + frames) % total;
            self.active_tier = ActiveTier::Tier2FrozenVstem;
            return frames;
        }
        if let Some(ref pkt) = bundle.audio_packet {
            let decoded = self.receiver.decode_packet(pkt, out_l, out_r);
            if self.last_live_l.len() < decoded {
                self.last_live_l.resize(decoded, 0.0);
                self.last_live_r.resize(decoded, 0.0);
            }
            self.last_live_l[..decoded].copy_from_slice(&out_l[..decoded]);
            self.last_live_r[..decoded].copy_from_slice(&out_r[..decoded]);
            self.live_frames_rendered = self.live_frames_rendered.wrapping_add(decoded);
            self.active_tier = ActiveTier::Tier1LiveStream;
            return decoded;
        }
        if !self.frozen_pcm_l.is_empty() {
            let len = self.frozen_pcm_l.len();
            for i in 0..frames {
                let idx = (self.frozen_cursor + i) % len;
                out_l[i] = self.frozen_pcm_l[idx];
                out_r[i] = self.frozen_pcm_r[idx];
            }
            self.frozen_cursor = (self.frozen_cursor + frames) % len;
            self.active_tier = ActiveTier::Tier2FrozenVstem;
            return frames;
        }
        out_l[..frames].fill(0.0);
        out_r[..frames].fill(0.0);
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_remote_vst_authority_streams_audio_and_applies_remote_param_automation() {
        let mut host = RemoteHostSession::new(
            String::from("track_analog_poly"),
            String::from("Analog Poly"),
            77,
            (48_000, 124.0),
            (128, 128),
            AudioPayloadType::Opus,
            100_000,
        );
        let mut client = RemoteClientViewport::new(77, 48_000, 128, 128);

        assert!(host.handle_command(
            RemoteHostCommand::MidiNote {
                note: 60,
                velocity: 0.9,
                is_note_on: true,
                sample_offset: 0,
            },
            105_000,
        ));
        assert_eq!(host.active_midi_note, Some((60, 0.9)));
        assert!(host.handle_command(
            RemoteHostCommand::ParamAutomation(RemoteParamEvent {
                track_index: 0,
                plugin_id: 77,
                param_index: 3,
                normalized_value: 0.82,
                timestamp_micros: 110_000,
            }),
            110_000,
        ));
        assert!((host.param_values[3] - 0.82).abs() < 1e-6);

        let ptr1 = RemoteHostCommand::PointerEvent {
            peer_id: 1,
            is_button_down: true,
            local_x: 128.0,
            local_y: 64.0,
            widget_w: 256.0,
            widget_h: 128.0,
        };
        let ptr2 = RemoteHostCommand::PointerEvent {
            peer_id: 2,
            is_button_down: true,
            local_x: 50.0,
            local_y: 50.0,
            widget_w: 256.0,
            widget_h: 128.0,
        };
        assert!(host.handle_command(ptr1, 115_000));
        assert!(!host.handle_command(ptr2, 116_000));

        let (mut in_l, mut in_r) = ([0.0_f32; 128], [0.0_f32; 128]);
        for i in 0..128 {
            let phase = (i as f32) * core::f32::consts::TAU / 64.0;
            in_l[i] = 0.6 * fast_sin(phase);
            in_r[i] = 0.6 * fast_cos(phase);
        }
        let gui_frame = vec![40u8; 128 * 128 * 4];
        let bundle = host.process_host_block(&in_l, &in_r, Some(&gui_frame), 120_000);
        assert_eq!(bundle.active_tier, ActiveTier::Tier1LiveStream);

        let (mut out_l, mut out_r) = ([0.0_f32; 128], [0.0_f32; 128]);
        assert_eq!(client.render_tick(&bundle, &mut out_l, &mut out_r), 128);
        assert_eq!(client.gui_decoder.framebuffer, gui_frame);
        for i in 0..128 {
            assert!((in_l[i] - out_l[i]).abs() < 1e-3 && (in_r[i] - out_r[i]).abs() < 1e-3);
        }
    }

    #[test]
    fn test_remote_vst_idle_freeze_to_vstem_and_instant_unfreeze_on_knob_touch() {
        let loop_frames = 2048usize;
        // Synthesize a multi-block evolving 4-note melody across the 2048-frame section loop
        // so consecutive 512-frame note segments have distinct frequencies/phases.
        let synth_at_frame = |frame_idx: usize| -> (f32, f32) {
            let note_idx = (frame_idx / 512) % 4;
            let period = match note_idx {
                0 => 128.0,
                1 => 96.0,
                2 => 64.0,
                _ => 80.0,
            };
            let phase = (frame_idx as f32) * core::f32::consts::TAU / period;
            (0.5 * fast_sin(phase), 0.5 * fast_cos(phase))
        };

        let mut host = RemoteHostSession::new(
            String::from("track_wavetable"),
            String::from("Wavetable Synth"),
            99,
            (48_000, 128.0),
            (64, 64),
            AudioPayloadType::Float32Pcm,
            1_000_000,
        )
        .with_section_loop_frames(loop_frames)
        .with_offline_section_renderer(move |start_frame, dst_l, dst_r| {
            for i in 0..dst_l.len() {
                (dst_l[i], dst_r[i]) = synth_at_frame(start_frame + i);
            }
        });
        let mut client = RemoteClientViewport::new(99, 48_000, 64, 64);

        // Stream 4 live blocks (frames 0..512) while active (< 500 ms elapsed)
        let (mut in_l, mut in_r) = ([0.0_f32; 128], [0.0_f32; 128]);
        let (mut out_l, mut out_r) = ([0.0_f32; 128], [0.0_f32; 128]);
        for blk in 0..4 {
            let base = blk * 128;
            for i in 0..128 {
                (in_l[i], in_r[i]) = synth_at_frame(base + i);
            }
            let b_live =
                host.process_host_block(&in_l, &in_r, None, 1_050_000 + (blk as u64) * 10_000);
            assert_eq!(b_live.active_tier, ActiveTier::Tier1LiveStream);
            client.render_tick(&b_live, &mut out_l, &mut out_r);
        }

        // At 1_600_000 us (>= 500 ms idle), `process_host_block` automatically triggers
        // the offline section renderer across the full 2048-frame section and freezes to Tier 2.
        for i in 0..128 {
            (in_l[i], in_r[i]) = synth_at_frame(512 + i);
        }
        let b_freeze = host.process_host_block(&in_l, &in_r, None, 1_600_000);
        assert_eq!(b_freeze.active_tier, ActiveTier::Tier2FrozenVstem);
        assert!(b_freeze.audio_packet.is_none());
        let baked_vstem = b_freeze
            .newly_baked_vstem
            .as_ref()
            .expect("process_host_block must produce newly_baked_vstem on idle freeze");
        assert_eq!(baked_vstem.metadata.total_frames, loop_frames as u64);
        assert!(baked_vstem.metadata.plugin_hash.starts_with("sha256:"));
        assert_eq!(baked_vstem.metadata.plugin_hash.len(), 7 + 64);
        assert!(
            baked_vstem
                .metadata
                .audio_payload_hash
                .starts_with("sha256:")
        );
        assert_eq!(baked_vstem.metadata.audio_payload_hash.len(), 7 + 64);
        client.render_tick(&b_freeze, &mut out_l, &mut out_r);
        assert_eq!(client.active_tier, ActiveTier::Tier2FrozenVstem);

        // Next idle blocks (frames 640..1280, spanning note_idx == 1 and note_idx == 2)
        // must play directly from the baked 2048-frame `.vstem` with 0 B/s network audio.
        for step in 0..5 {
            let frame_start = 640 + step * 128;
            let b_idle =
                host.process_host_block(&in_l, &in_r, None, 1_650_000 + (step as u64) * 10_000);
            assert!(
                b_idle.audio_packet.is_none(),
                "Network audio must be 0 B/s while frozen"
            );
            assert!(b_idle.newly_baked_vstem.is_none());
            client.render_tick(&b_idle, &mut out_l, &mut out_r);
            for i in 0..128 {
                let (expected_l, expected_r) = synth_at_frame(frame_start + i);
                assert!(
                    (out_l[i] - expected_l).abs() < 1e-4 && (out_r[i] - expected_r).abs() < 1e-4
                );
            }
        }

        // Touching a VST knob immediately unfreezes back to Tier 1 live streaming
        host.handle_command(
            RemoteHostCommand::ParamAutomation(RemoteParamEvent {
                track_index: 1,
                plugin_id: 99,
                param_index: 0,
                normalized_value: 0.95,
                timestamp_micros: 1_750_000,
            }),
            1_750_000,
        );
        let b_unfrozen = host.process_host_block(&in_l, &in_r, None, 1_752_000);
        assert_eq!(b_unfrozen.active_tier, ActiveTier::Tier1LiveStream);
        assert!(b_unfrozen.audio_packet.is_some());
        client.render_tick(&b_unfrozen, &mut out_l, &mut out_r);
        assert_eq!(client.active_tier, ActiveTier::Tier1LiveStream);
    }

    #[test]
    fn test_remote_vst_live_capture_waits_for_full_section_loop_without_padding() {
        let loop_frames = 512usize;
        let mut host = RemoteHostSession::new(
            String::from("track_vintage_poly"),
            String::from("Vintage Analog Poly"),
            42,
            (48_000, 120.0),
            (64, 64),
            AudioPayloadType::Float32Pcm,
            1_000_000,
        )
        .with_section_loop_frames(loop_frames);

        let (mut in_l, mut in_r) = ([0.0_f32; 128], [0.0_f32; 128]);
        // Even after > 500 ms idle, the first 3 blocks (384 < 512 frames) must NOT freeze early or pad
        for blk in 0..3 {
            for i in 0..128 {
                in_l[i] = ((blk * 128 + i) as f32) / 512.0;
                in_r[i] = -in_l[i];
            }
            let b = host.process_host_block(&in_l, &in_r, None, 1_600_000 + (blk as u64) * 5_000);
            assert_eq!(b.active_tier, ActiveTier::Tier1LiveStream);
            assert!(b.newly_baked_vstem.is_none());
        }
        // 4th block completes all 512 frames -> now freezes genuinely with all 4 distinct blocks
        for i in 0..128 {
            in_l[i] = ((3 * 128 + i) as f32) / 512.0;
            in_r[i] = -in_l[i];
        }
        let b_freeze = host.process_host_block(&in_l, &in_r, None, 1_620_000);
        assert_eq!(b_freeze.active_tier, ActiveTier::Tier2FrozenVstem);
        let vstem = b_freeze
            .newly_baked_vstem
            .expect("Must freeze at 512 frames");
        let (mut dec_l, mut dec_r) = (vec![0.0_f32; 512], vec![0.0_f32; 512]);
        assert_eq!(vstem.decode_to_buffers(&mut dec_l, &mut dec_r), 512);
        for idx in 0..512 {
            let expected = (idx as f32) / 512.0;
            assert!((dec_l[idx] - expected).abs() < 1e-4);
            assert!((dec_r[idx] + expected).abs() < 1e-4);
        }
    }

    #[test]
    fn test_remote_vst_host_session_computes_real_sha256_and_renders_in_flutter_viewport() {
        // 1. Verify FIPS 180-4 SHA-256 test vectors
        assert_eq!(
            sha256_hex(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        // 2. Verify VstemMetadata.audio_payload_hash and plugin_hash change deterministically with content
        let mut host = RemoteHostSession::new(
            String::from("track_spectral_wt"),
            String::from("Spectral Wavetable"),
            55,
            (48_000, 128.0),
            (64, 64),
            AudioPayloadType::Float32Pcm,
            0,
        )
        .with_section_loop_frames(512);
        let vstem_a = host.bake_offline_section_vstem(|start, l, r| {
            for i in 0..l.len() {
                l[i] = ((start + i) as f32) * 0.001;
                r[i] = -l[i];
            }
        });
        assert!(vstem_a.metadata.audio_payload_hash.starts_with("sha256:"));
        assert_eq!(vstem_a.metadata.audio_payload_hash.len(), 71);
        assert_eq!(
            vstem_a.metadata.audio_payload_hash,
            sha256_hex(&vstem_a.payload_bytes)
        );

        host.handle_command(
            RemoteHostCommand::ParamAutomation(RemoteParamEvent {
                track_index: 0,
                plugin_id: 55,
                param_index: 2,
                normalized_value: 0.77,
                timestamp_micros: 100,
            }),
            100,
        );
        let vstem_b = host.bake_offline_section_vstem(|start, l, r| {
            for i in 0..l.len() {
                l[i] = ((start + i) as f32) * 0.002;
                r[i] = l[i] * 0.5;
            }
        });
        assert_ne!(
            vstem_a.metadata.audio_payload_hash,
            vstem_b.metadata.audio_payload_hash
        );
        assert_ne!(vstem_a.metadata.plugin_hash, vstem_b.metadata.plugin_hash);

        // 3. Verify RemoteClientViewport decodes GuiFramePacket and forwards PointerEvent
        let mut viewport = RemoteClientViewport::new(55, 48_000, 64, 64);
        let gui_rgba = vec![180u8; 64 * 64 * 4];
        let tick = host.process_host_block(&[0.25; 64], &[-0.25; 64], Some(&gui_rgba), 200);
        let (mut out_l, mut out_r) = ([0.0_f32; 64], [0.0_f32; 64]);
        viewport.render_tick(&tick, &mut out_l, &mut out_r);
        assert_eq!(viewport.gui_decoder.framebuffer, gui_rgba);
        assert!(host.handle_command(
            RemoteHostCommand::PointerEvent {
                peer_id: 7,
                is_button_down: true,
                local_x: 32.0,
                local_y: 16.0,
                widget_w: 64.0,
                widget_h: 64.0,
            },
            300,
        ));
        assert_eq!(host.last_native_pointer, (32, 16));
    }
}
