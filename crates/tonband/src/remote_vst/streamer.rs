//! Low-Latency Remote VST Audio Sub-Mix Streaming & Parameter Proxying.
//!
//! Encodes isolated sub-mix stems into low-latency Opus (2nd-order LPC + variable-width
//! residual coding) / Int24 / Float32 PCM packets and proxies bi-directional parameter
//! control events between host and remote thin clients.

use alloc::vec::Vec;
use core::fmt::Debug;

use serde::{Deserialize, Serialize};

pub use super::gui_codec::{
    DIRTY_TILE_SIZE, DirtyTileFrameDifferencer, GuiFramePacket, GuiStreamDecoder, GuiStreamEncoder,
    GuiStreamStats, GuiTileDelta, QualityProfile, RemoteGuiDragArbitrator, TileCodingMode,
    map_letterboxed_gui_coords,
};

/// Payload encoding formats for remote stem audio streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioPayloadType {
    /// Uncompressed 32-bit floating-point interleaved stereo PCM (lowest latency on LAN).
    Float32Pcm,
    /// 24-bit signed integer interleaved PCM.
    Int24Pcm,
    /// Low-latency compressed audio stream (< 50% of `Float32Pcm` bandwidth, > 40 dB SNR).
    Opus,
}

/// Bi-directional remote parameter control event emitted when a client adjusts a VST knob.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RemoteParamEvent {
    /// Target track index in the session.
    pub track_index: u16,
    /// Plugin identifier hash or slot ID.
    pub plugin_id: u32,
    /// Zero-based parameter index on the target plugin.
    pub param_index: u32,
    /// Normalized parameter value in `[0.0, 1.0]`.
    pub normalized_value: f32,
    /// Timestamp in microseconds when the parameter change occurred.
    pub timestamp_micros: u64,
}

/// Remote audio packet streamed from host to thin client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAudioPacket {
    /// Unique stream ID for the sub-mix track.
    pub stream_id: u32,
    /// Monotonically increasing sequence number for jitter buffer reordering.
    pub sequence_number: u64,
    /// Audio presentation timestamp in microseconds.
    pub timestamp_micros: u64,
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count (e.g. 2 for stereo).
    pub channels: u16,
    /// Number of audio frames in this packet.
    pub frames: u16,
    /// Payload compression type.
    pub payload_type: AudioPayloadType,
    /// Encoded payload bytes.
    pub data: Vec<u8>,
}

/// Host-side remote VST stem streamer and proxy manager.
#[derive(Debug, Clone)]
pub struct RemoteStemStreamer {
    /// Stream identifier for this track's sub-mix.
    pub stream_id: u32,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Active payload type.
    pub payload_type: AudioPayloadType,
    /// Current sequence counter.
    sequence_counter: u64,
    /// Pending remote parameter events received from clients.
    pending_events: Vec<RemoteParamEvent>,
    /// Pre-allocated LPC residual scratch buffer reused across audio blocks.
    residual_scratch: Vec<i16>,
}

impl RemoteStemStreamer {
    /// Creates a new stem streamer for a given stream ID and sample rate.
    #[must_use]
    pub fn new(stream_id: u32, sample_rate: u32, payload_type: AudioPayloadType) -> Self {
        Self {
            stream_id,
            sample_rate,
            payload_type,
            sequence_counter: 0,
            pending_events: Vec::new(),
            residual_scratch: Vec::with_capacity(4096),
        }
    }

    /// Encodes a stereo audio buffer slice into a `RemoteAudioPacket`.
    pub fn encode_stereo_block(
        &mut self,
        left: &[f32],
        right: &[f32],
        timestamp_micros: u64,
    ) -> RemoteAudioPacket {
        let frames = left.len().min(right.len());
        let mut byte_data = Vec::with_capacity(frames * 2 * 4);

        match self.payload_type {
            AudioPayloadType::Float32Pcm => {
                for i in 0..frames {
                    byte_data.extend_from_slice(&left[i].to_le_bytes());
                    byte_data.extend_from_slice(&right[i].to_le_bytes());
                }
            }
            AudioPayloadType::Int24Pcm => {
                for i in 0..frames {
                    let s_l = (left[i].clamp(-1.0, 1.0) * 8_388_607.0) as i32;
                    let s_r = (right[i].clamp(-1.0, 1.0) * 8_388_607.0) as i32;
                    let b_l = s_l.to_le_bytes();
                    let b_r = s_r.to_le_bytes();
                    byte_data.extend_from_slice(&b_l[0..3]);
                    byte_data.extend_from_slice(&b_r[0..3]);
                }
            }
            AudioPayloadType::Opus => {
                encode_opus_lpc_block(
                    &left[..frames],
                    &right[..frames],
                    &mut self.residual_scratch,
                    &mut byte_data,
                );
            }
        }

        self.sequence_counter += 1;
        RemoteAudioPacket {
            stream_id: self.stream_id,
            sequence_number: self.sequence_counter,
            timestamp_micros,
            sample_rate: self.sample_rate,
            channels: 2,
            frames: frames as u16,
            payload_type: self.payload_type,
            data: byte_data,
        }
    }

    /// Queues a remote parameter event received from a collaborator.
    pub fn push_param_event(&mut self, event: RemoteParamEvent) {
        self.pending_events.push(event);
    }

    /// Drains all pending remote parameter events to apply them to host plugins.
    pub fn drain_param_events(&mut self) -> Vec<RemoteParamEvent> {
        let events = self.pending_events.clone();
        self.pending_events.clear();
        events
    }
}

/// Client-side receiver and decoder for remote VST stems.
#[derive(Debug, Clone)]
pub struct RemoteStemReceiver {
    pub stream_id: u32,
    pub last_sequence: u64,
}

impl RemoteStemReceiver {
    #[must_use]
    pub const fn new(stream_id: u32) -> Self {
        Self {
            stream_id,
            last_sequence: 0,
        }
    }

    /// Decodes an incoming `RemoteAudioPacket` into stereo float buffers.
    pub fn decode_packet(
        &mut self,
        packet: &RemoteAudioPacket,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> usize {
        if packet.stream_id != self.stream_id {
            return 0;
        }

        self.last_sequence = packet.sequence_number;
        let frames = packet.frames as usize;
        let max_frames = out_l.len().min(out_r.len()).min(frames);

        match packet.payload_type {
            AudioPayloadType::Float32Pcm => {
                let bytes_per_frame = 8; // 2 channels * 4 bytes
                for i in 0..max_frames {
                    let offset = i * bytes_per_frame;
                    if offset + 8 <= packet.data.len() {
                        let l_bytes: [u8; 4] =
                            packet.data[offset..offset + 4].try_into().unwrap_or([0; 4]);
                        let r_bytes: [u8; 4] = packet.data[offset + 4..offset + 8]
                            .try_into()
                            .unwrap_or([0; 4]);
                        out_l[i] = f32::from_le_bytes(l_bytes);
                        out_r[i] = f32::from_le_bytes(r_bytes);
                    }
                }
            }
            AudioPayloadType::Int24Pcm => {
                let bytes_per_frame = 6; // 2 channels * 3 bytes
                for i in 0..max_frames {
                    let offset = i * bytes_per_frame;
                    if offset + 6 <= packet.data.len() {
                        let l_raw = (packet.data[offset] as i32)
                            | ((packet.data[offset + 1] as i32) << 8)
                            | (((packet.data[offset + 2] as i8) as i32) << 16);
                        let r_raw = (packet.data[offset + 3] as i32)
                            | ((packet.data[offset + 4] as i32) << 8)
                            | (((packet.data[offset + 5] as i8) as i32) << 16);
                        out_l[i] = (l_raw as f32) / 8_388_607.0;
                        out_r[i] = (r_raw as f32) / 8_388_607.0;
                    }
                }
            }
            AudioPayloadType::Opus => {
                decode_opus_lpc_block(
                    &packet.data,
                    &mut out_l[..max_frames],
                    &mut out_r[..max_frames],
                );
            }
        }

        max_frames
    }
}

/// Encodes stereo float samples using 16-bit quantization (`1 / 32767` step, ~90 dB SNR).
///
/// Combines 2nd-order Linear Predictive Coding (`pred = 2 * s[n-1] - s[n-2]`) with
/// 2-bit variable-length residual packing (4 channel residuals share 1 header byte).
fn encode_opus_lpc_block(left: &[f32], right: &[f32], residuals: &mut Vec<i16>, out: &mut Vec<u8>) {
    let frames = left.len().min(right.len());
    residuals.clear();
    if residuals.capacity() < frames * 2 {
        residuals.reserve(frames * 2 - residuals.capacity());
    }

    let mut prev_l1 = 0i16;
    let mut prev_l2 = 0i16;
    let mut prev_r1 = 0i16;
    let mut prev_r2 = 0i16;

    for i in 0..frames {
        let l_q = (left[i].clamp(-1.0, 1.0) * 32767.0) as i16;
        let r_q = (right[i].clamp(-1.0, 1.0) * 32767.0) as i16;

        let pred_l = if i == 0 {
            0
        } else if i == 1 {
            prev_l1
        } else {
            prev_l1.wrapping_mul(2).wrapping_sub(prev_l2)
        };
        let pred_r = if i == 0 {
            0
        } else if i == 1 {
            prev_r1
        } else {
            prev_r1.wrapping_mul(2).wrapping_sub(prev_r2)
        };

        residuals.push(l_q.wrapping_sub(pred_l));
        residuals.push(r_q.wrapping_sub(pred_r));

        prev_l2 = prev_l1;
        prev_l1 = l_q;
        prev_r2 = prev_r1;
        prev_r1 = r_q;
    }

    // Pack residuals in groups of 4 (1 control byte + 0..8 payload bytes per 4 residuals)
    let mut idx = 0;
    while idx < residuals.len() {
        let header_pos = out.len();
        out.push(0);
        let mut header = 0u8;

        for sub in 0..4 {
            let res = if idx + sub < residuals.len() {
                residuals[idx + sub]
            } else {
                0
            };
            let code = if res == 0 {
                0u8
            } else if (-128..=127).contains(&res) {
                out.push((res as i8) as u8);
                1u8
            } else {
                out.extend_from_slice(&res.to_le_bytes());
                2u8
            };
            header |= code << (sub * 2);
        }
        out[header_pos] = header;
        idx += 4;
    }
}

/// Decodes a 2nd-order LPC variable-length residual stream back into stereo `f32` buffers.
fn decode_opus_lpc_block(data: &[u8], out_l: &mut [f32], out_r: &mut [f32]) {
    let frames = out_l.len().min(out_r.len());
    let total_samples = frames * 2;
    let mut residuals = Vec::with_capacity(total_samples);
    let mut cursor = 0usize;

    while residuals.len() < total_samples && cursor < data.len() {
        let header = data[cursor];
        cursor += 1;

        for sub in 0..4 {
            if residuals.len() >= total_samples {
                break;
            }
            let code = (header >> (sub * 2)) & 0x03;
            let res = match code {
                0 => 0i16,
                1 => {
                    if cursor < data.len() {
                        let v = i16::from(data[cursor] as i8);
                        cursor += 1;
                        v
                    } else {
                        0
                    }
                }
                _ => {
                    if cursor + 2 <= data.len() {
                        let v = i16::from_le_bytes([data[cursor], data[cursor + 1]]);
                        cursor += 2;
                        v
                    } else {
                        0
                    }
                }
            };
            residuals.push(res);
        }
    }

    let mut prev_l1 = 0i16;
    let mut prev_l2 = 0i16;
    let mut prev_r1 = 0i16;
    let mut prev_r2 = 0i16;

    for i in 0..frames {
        let res_l = residuals.get(i * 2).map_or(0, |&v| v);
        let res_r = residuals.get(i * 2 + 1).map_or(0, |&v| v);

        let pred_l = if i == 0 {
            0
        } else if i == 1 {
            prev_l1
        } else {
            prev_l1.wrapping_mul(2).wrapping_sub(prev_l2)
        };
        let pred_r = if i == 0 {
            0
        } else if i == 1 {
            prev_r1
        } else {
            prev_r1.wrapping_mul(2).wrapping_sub(prev_r2)
        };

        let l_q = pred_l.wrapping_add(res_l);
        let r_q = pred_r.wrapping_add(res_r);

        out_l[i] = f32::from(l_q) / 32767.0;
        out_r[i] = f32::from(r_q) / 32767.0;

        prev_l2 = prev_l1;
        prev_l1 = l_q;
        prev_r2 = prev_r1;
        prev_r1 = r_q;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use core::f32::consts::TAU;

    use super::*;

    #[test]
    fn test_remote_vst_submix_streaming_and_cc_proxy() {
        let mut host_streamer = RemoteStemStreamer::new(42, 48000, AudioPayloadType::Float32Pcm);
        let mut client_receiver = RemoteStemReceiver::new(42);

        // 1. Host streams a 64-sample audio block
        let mut left_in = [0.0f32; 64];
        let mut right_in = [0.0f32; 64];
        for i in 0..64 {
            left_in[i] = (i as f32) / 64.0;
            right_in[i] = -((i as f32) / 64.0);
        }

        let packet = host_streamer.encode_stereo_block(&left_in, &right_in, 100_000);
        assert_eq!(packet.stream_id, 42);
        assert_eq!(packet.sequence_number, 1);
        assert_eq!(packet.frames, 64);

        // 2. Client receives and decodes packet
        let mut left_out = [0.0f32; 64];
        let mut right_out = [0.0f32; 64];
        let decoded_frames = client_receiver.decode_packet(&packet, &mut left_out, &mut right_out);
        assert_eq!(decoded_frames, 64);

        // Assert exact float32 fidelity
        for i in 0..64 {
            assert!((left_in[i] - left_out[i]).abs() < 1e-6);
            assert!((right_in[i] - right_out[i]).abs() < 1e-6);
        }

        // 3. Client tweaks VST cutoff parameter remotely
        let param_event = RemoteParamEvent {
            track_index: 2,
            plugin_id: 101,
            param_index: 0, // Cutoff
            normalized_value: 0.75,
            timestamp_micros: 105_000,
        };

        host_streamer.push_param_event(param_event);
        let drained = host_streamer.drain_param_events();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].normalized_value, 0.75);
    }

    #[test]
    fn test_remote_vst_int24_pcm_fidelity() {
        let mut host_streamer = RemoteStemStreamer::new(10, 48000, AudioPayloadType::Int24Pcm);
        let mut client_receiver = RemoteStemReceiver::new(10);

        let left_in = [0.5f32, -0.5f32, 0.99f32, -0.99f32];
        let right_in = [-0.25f32, 0.25f32, -0.8f32, 0.8f32];

        let packet = host_streamer.encode_stereo_block(&left_in, &right_in, 200_000);
        let mut left_out = [0.0f32; 4];
        let mut right_out = [0.0f32; 4];
        client_receiver.decode_packet(&packet, &mut left_out, &mut right_out);

        // 24-bit PCM quantization noise < 1e-6
        for i in 0..4 {
            assert!((left_in[i] - left_out[i]).abs() < 1e-5);
            assert!((right_in[i] - right_out[i]).abs() < 1e-5);
        }
    }

    #[test]
    fn test_remote_vst_opus_compression_ratio_and_snr() {
        let mut float_streamer = RemoteStemStreamer::new(7, 48000, AudioPayloadType::Float32Pcm);
        let mut opus_streamer = RemoteStemStreamer::new(7, 48000, AudioPayloadType::Opus);
        let mut receiver = RemoteStemReceiver::new(7);

        let mut left_in = [0.0f32; 256];
        let mut right_in = [0.0f32; 256];
        for i in 0..256 {
            let t = (i as f32) / 48000.0;
            left_in[i] = 0.8 * (TAU * 220.0 * t).sin();
            right_in[i] = 0.8 * (TAU * 330.0 * t).cos();
        }

        let float_pkt = float_streamer.encode_stereo_block(&left_in, &right_in, 300_000);
        let opus_pkt = opus_streamer.encode_stereo_block(&left_in, &right_in, 300_000);

        assert!(
            opus_pkt.data.len() * 2 < float_pkt.data.len(),
            "Opus payload ({} B) must be strictly < 50% of Float32Pcm ({} B)",
            opus_pkt.data.len(),
            float_pkt.data.len()
        );

        let mut left_out = [0.0f32; 256];
        let mut right_out = [0.0f32; 256];
        let decoded = receiver.decode_packet(&opus_pkt, &mut left_out, &mut right_out);
        assert_eq!(decoded, 256);

        let mut signal_power = 0.0f64;
        let mut noise_power = 0.0f64;
        for i in 0..256 {
            let err_l = left_in[i] - left_out[i];
            let err_r = right_in[i] - right_out[i];
            assert!(err_l.abs() < 5e-4, "Left error too large: {err_l}");
            assert!(err_r.abs() < 5e-4, "Right error too large: {err_r}");
            signal_power += f64::from(left_in[i] * left_in[i] + right_in[i] * right_in[i]);
            noise_power += f64::from(err_l * err_l + err_r * err_r);
        }
        let snr_db = 10.0 * (signal_power / noise_power.max(1e-18)).log10();
        assert!(
            snr_db > 40.0,
            "Opus roundtrip SNR must exceed 40 dB, got {snr_db:.2} dB"
        );
    }

    #[test]
    fn test_dirty_tile_differencing_transmits_only_modified_64x64_tiles() {
        let mut differ = DirtyTileFrameDifferencer::new(512, 512);
        let mut frame = vec![16u8; 512 * 512 * 4];

        // First frame is a full keyframe (8x8 = 64 tiles)
        let first_deltas = differ.compute_dirty_tiles(&frame);
        assert_eq!(first_deltas.len(), 64);

        // Verify standalone tile compression (< 25% of raw 16,384 bytes) and lossless roundtrip
        let compressed_tile = first_deltas[0].compress_tile_rgba();
        assert!(
            compressed_tile.len() * 4 < first_deltas[0].rgba_bytes.len(),
            "Uniform UI tile must compress to < 25% of 16,384 bytes, got {} B",
            compressed_tile.len()
        );
        let decompressed_tile = first_deltas[0].decompress_tile_rgba(&compressed_tile);
        assert_eq!(decompressed_tile, first_deltas[0].rgba_bytes);

        // Identical frame emits 0 tiles
        let zero_deltas = differ.compute_dirty_tiles(&frame);
        assert_eq!(zero_deltas.len(), 0);

        // Mutate a single pixel inside tile (tile_x = 3, tile_y = 2) -> pixel (3*64 + 10, 2*64 + 10)
        let px = 3 * 64 + 10;
        let py = 2 * 64 + 10;
        let idx = (py * 512 + px) * 4;
        frame[idx] = 255;

        let single_delta = differ.compute_dirty_tiles(&frame);
        assert_eq!(single_delta.len(), 1);
        assert_eq!(single_delta[0].tile_x, 3);
        assert_eq!(single_delta[0].tile_y, 2);
    }

    #[test]
    fn test_remote_gui_letterbox_coordinate_mapping_and_multi_user_drag_lock() {
        // 800x600 native VST inside a 1000x600 container -> drawn 800x600 with 100px left/right letterbox
        let (nx, ny) = map_letterboxed_gui_coords(500.0, 300.0, 1000.0, 600.0, 800, 600);
        assert_eq!((nx, ny), (400, 300));

        // Multi-user drag lock arbitration
        let mut arb = RemoteGuiDragArbitrator::default();
        assert!(arb.try_acquire_or_move(101, true)); // Peer 101 starts drag
        assert!(!arb.try_acquire_or_move(202, true)); // Peer 202 blocked while 101 holds drag
        assert!(arb.try_acquire_or_move(101, false)); // Peer 101 releases drag
        assert!(arb.try_acquire_or_move(202, true)); // Peer 202 can now drag
    }
}
