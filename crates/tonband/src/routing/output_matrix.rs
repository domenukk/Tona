//! 20-Channel Hardware Output Routing Matrix (`Master 1/2`, `Cue 3/4`, `Stems 5..20`).

/// Master stereo output channel indices (`Outputs 1/2`).
const MASTER_LEFT_CHANNEL: usize = 0;
const MASTER_RIGHT_CHANNEL: usize = 1;
/// Cue monitor stereo output channel indices (`Outputs 3/4`).
const CUE_LEFT_CHANNEL: usize = 2;
const CUE_RIGHT_CHANNEL: usize = 3;
/// Surround, stem-pair, and direct CV base channel offset (`Outputs 5..20`).
const EXTENDED_BUS_BASE_CHANNEL: usize = 4;
const EXTENDED_BUS_RIGHT_CHANNEL: usize = EXTENDED_BUS_BASE_CHANNEL + 1;
const STEREO_PAIR_STRIDE: usize = 2;
const STEM_PAIR_INDEX_MASK: usize = 7;
const DIRECT_CV_INDEX_MASK: usize = 15;
const SURROUND_5_1_CHANNELS: usize = 6;
const SURROUND_7_1_CHANNELS: usize = 8;

/// Total number of hardware output channels supported by the multi-channel matrix
/// (`Master 1/2`, `Cue 3/4`, and `Stems 5..20`).
pub const HARDWARE_OUTPUT_CHANNELS: usize = 20;

/// Hardware output bus destination for a track or stem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum OutputBusTarget {
    /// Main Master Stereo bus (`Outputs 1/2`, channel indices `0, 1`).
    MasterStereo,
    /// Dedicated Cue / Headphone Monitor Stereo bus (`Outputs 3/4`, channel indices `2, 3`).
    CueMonitorStereo,
    /// Dedicated Hardware Stereo Stem Pair `0..8` (`Outputs 5/6 .. 19/20`, channel indices `4 + pair*2 .. 6 + pair*2`).
    HardwareStemPair(u8),
    /// 5.1 Surround Bed (`Outputs 5..10`, channel indices `4..10`: `L, R, C, LFE, Ls, Rs`).
    SurroundBed5_1,
    /// 7.1 Surround Bed (`Outputs 5..12`, channel indices `4..12`: `L, R, C, LFE, Ls, Rs, Lrs, Rrs`).
    SurroundBed7_1,
    /// Direct DC-coupled modular CV output channel (`0..16` mapped onto channels `4..20`).
    DirectCvOut(u8),
}

impl OutputBusTarget {
    /// Returns the primary `(left_ch, right_ch)` hardware channel indices (`0..20`) for stereo targets.
    #[inline]
    #[must_use]
    pub const fn stereo_channel_pair(self) -> (usize, usize) {
        match self {
            Self::MasterStereo => (MASTER_LEFT_CHANNEL, MASTER_RIGHT_CHANNEL),
            Self::CueMonitorStereo => (CUE_LEFT_CHANNEL, CUE_RIGHT_CHANNEL),
            Self::HardwareStemPair(pair) => {
                let left = EXTENDED_BUS_BASE_CHANNEL
                    + ((pair as usize) & STEM_PAIR_INDEX_MASK) * STEREO_PAIR_STRIDE;
                (left, left + 1)
            }
            Self::SurroundBed5_1 | Self::SurroundBed7_1 => {
                (EXTENDED_BUS_BASE_CHANNEL, EXTENDED_BUS_RIGHT_CHANNEL)
            }
            Self::DirectCvOut(cv) => {
                let ch = EXTENDED_BUS_BASE_CHANNEL + ((cv as usize) & DIRECT_CV_INDEX_MASK);
                (ch, ch)
            }
        }
    }
}

/// Per-track hardware output routing configuration in `MultiChannelOutputMatrix`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TrackHardwareRoute {
    /// Source track identifier.
    pub track_id: usize,
    /// Primary post-fader output bus target.
    pub target: OutputBusTarget,
    /// Linear post-fader gain (`0.0 .. 2.0`).
    pub fader_gain: f32,
    /// Whether the track's post-fader output is muted.
    pub muted: bool,
    /// Whether pre-fader Cue Solo is active (routes pre-fader signal to `Outputs 3/4`).
    pub cue_solo: bool,
    /// Pre-fader Cue monitor linear gain (`0.0 .. 2.0`).
    pub cue_gain: f32,
}

/// 20-Channel Hardware Output Routing Matrix (`Master 1/2`, `Cue 3/4`, `Stems 5..20`).
#[derive(Debug, Clone, Default)]
pub struct MultiChannelOutputMatrix {
    pub routes: alloc::vec::Vec<TrackHardwareRoute>,
}

impl MultiChannelOutputMatrix {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            routes: alloc::vec::Vec::new(),
        }
    }

    /// Adds or updates a track's hardware output route.
    pub fn set_track_route(&mut self, route: TrackHardwareRoute) {
        if let Some(existing) = self
            .routes
            .iter_mut()
            .find(|r| r.track_id == route.track_id)
        {
            *existing = route;
        } else {
            self.routes.push(route);
        }
    }

    /// Routes a single stereo frame `(pre_fader_l, pre_fader_r)` from `track_id` into
    /// a 20-channel hardware output frame `hw_frame`.
    #[inline]
    pub fn route_track_frame(
        &self,
        track_id: usize,
        pre_fader_l: f32,
        pre_fader_r: f32,
        hw_frame: &mut [f32; HARDWARE_OUTPUT_CHANNELS],
    ) {
        for route in &self.routes {
            if route.track_id != track_id {
                continue;
            }

            // 1. Pre-fader Cue Solo tap to Outputs 3/4, independent of channel fader/mute.
            if route.cue_solo {
                hw_frame[CUE_LEFT_CHANNEL] += pre_fader_l * route.cue_gain;
                hw_frame[CUE_RIGHT_CHANNEL] += pre_fader_r * route.cue_gain;
            }

            // 2. Post-fader main output target.
            if !route.muted && route.fader_gain > 0.0 {
                let post_l = pre_fader_l * route.fader_gain;
                let post_r = pre_fader_r * route.fader_gain;
                match route.target {
                    OutputBusTarget::DirectCvOut(cv) => {
                        let ch = EXTENDED_BUS_BASE_CHANNEL + ((cv as usize) & DIRECT_CV_INDEX_MASK);
                        hw_frame[ch] += post_l;
                    }
                    target => {
                        let (ch_l, ch_r) = target.stereo_channel_pair();
                        hw_frame[ch_l] += post_l;
                        hw_frame[ch_r] += post_r;
                    }
                }
            }
        }
    }

    /// Mixes multiple stereo track buffers `(track_id, left_slice, right_slice)` into an
    /// interleaved 20-channel hardware output buffer (`frames * 20` floats).
    ///
    /// Loops `track -> matching route -> contiguous frames` to avoid per-frame route
    /// lookups, inner branch dispatch, and temporary frame copies.
    pub fn mix_tracks_block(
        &self,
        track_blocks: &[(usize, &[f32], &[f32])],
        frames: usize,
        out_interleaved: &mut [f32],
    ) {
        let clear_len = frames
            .saturating_mul(HARDWARE_OUTPUT_CHANNELS)
            .min(out_interleaved.len());
        out_interleaved[..clear_len].fill(0.0);

        let (all_frames, _) = out_interleaved.as_chunks_mut::<HARDWARE_OUTPUT_CHANNELS>();
        let writable_frames = frames.min(all_frames.len());
        let frame_slices = &mut all_frames[..writable_frames];
        if frame_slices.is_empty() {
            return;
        }

        for &(track_id, left, right) in track_blocks {
            let left_n = left.len().min(writable_frames);
            let right_n = right.len().min(writable_frames);
            if left_n == 0 && right_n == 0 {
                continue;
            }
            for route in &self.routes {
                if route.track_id != track_id {
                    continue;
                }
                if route.cue_solo {
                    let gain = route.cue_gain;
                    for (frame_out, &sample) in frame_slices.iter_mut().zip(&left[..left_n]) {
                        frame_out[CUE_LEFT_CHANNEL] += sample * gain;
                    }
                    for (frame_out, &sample) in frame_slices.iter_mut().zip(&right[..right_n]) {
                        frame_out[CUE_RIGHT_CHANNEL] += sample * gain;
                    }
                }
                if !route.muted && route.fader_gain > 0.0 {
                    let gain = route.fader_gain;
                    match route.target {
                        OutputBusTarget::DirectCvOut(cv) => {
                            let ch =
                                EXTENDED_BUS_BASE_CHANNEL + ((cv as usize) & DIRECT_CV_INDEX_MASK);
                            for (frame_out, &sample) in frame_slices.iter_mut().zip(&left[..left_n])
                            {
                                frame_out[ch] += sample * gain;
                            }
                        }
                        target => {
                            let (ch_l, ch_r) = target.stereo_channel_pair();
                            let pair_n = left_n.min(right_n);
                            for (frame_out, (&l, &r)) in frame_slices
                                .iter_mut()
                                .zip(left[..pair_n].iter().zip(&right[..pair_n]))
                            {
                                frame_out[ch_l] += l * gain;
                                frame_out[ch_r] += r * gain;
                            }
                            if left_n > pair_n {
                                for (frame_out, &l) in
                                    frame_slices[pair_n..].iter_mut().zip(&left[pair_n..left_n])
                                {
                                    frame_out[ch_l] += l * gain;
                                }
                            } else if right_n > pair_n {
                                for (frame_out, &r) in frame_slices[pair_n..]
                                    .iter_mut()
                                    .zip(&right[pair_n..right_n])
                                {
                                    frame_out[ch_r] += r * gain;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Mixes a single track's audio buffer through `route` directly into an interleaved
    /// hardware output slice of `hardware_channels` channels per frame with zero allocations.
    pub fn mix_into_hardware_output(
        route: TrackHardwareRoute,
        src_buf: &crate::graph::AudioBuffer,
        frames: usize,
        hardware_channels: usize,
        out_interleaved: &mut [f32],
    ) {
        let channels = hardware_channels.max(1);
        let src_ch = src_buf.channels().max(1);
        let src_raw = src_buf.as_raw();

        for (frame_idx, out_frame) in out_interleaved
            .chunks_exact_mut(channels)
            .take(frames)
            .enumerate()
        {
            let base = frame_idx * src_ch;
            if base >= src_raw.len() {
                break;
            }
            let pre_l = src_raw[base];
            let pre_r = if src_ch > 1 && base + 1 < src_raw.len() {
                src_raw[base + 1]
            } else {
                pre_l
            };

            if route.cue_solo {
                if CUE_LEFT_CHANNEL < channels {
                    out_frame[CUE_LEFT_CHANNEL] += pre_l * route.cue_gain;
                }
                if CUE_RIGHT_CHANNEL < channels {
                    out_frame[CUE_RIGHT_CHANNEL] += pre_r * route.cue_gain;
                }
            }

            if !route.muted && route.fader_gain > 0.0 {
                match route.target {
                    OutputBusTarget::DirectCvOut(cv) => {
                        let ch = EXTENDED_BUS_BASE_CHANNEL + ((cv as usize) & DIRECT_CV_INDEX_MASK);
                        if ch < channels {
                            out_frame[ch] += pre_l * route.fader_gain;
                        }
                    }
                    OutputBusTarget::SurroundBed5_1 | OutputBusTarget::SurroundBed7_1
                        if src_ch > 2 =>
                    {
                        let max_ch = if matches!(route.target, OutputBusTarget::SurroundBed5_1) {
                            SURROUND_5_1_CHANNELS
                        } else {
                            SURROUND_7_1_CHANNELS
                        };
                        for c in 0..src_ch.min(max_ch) {
                            let dst = EXTENDED_BUS_BASE_CHANNEL + c;
                            if dst < channels && base + c < src_raw.len() {
                                out_frame[dst] += src_raw[base + c] * route.fader_gain;
                            }
                        }
                    }
                    target => {
                        let (ch_l, ch_r) = target.stereo_channel_pair();
                        if ch_l < channels {
                            out_frame[ch_l] += pre_l * route.fader_gain;
                        }
                        if ch_r < channels {
                            out_frame[ch_r] += pre_r * route.fader_gain;
                        }
                    }
                }
            }
        }
    }
}
