//! Strongly-typed multi-channel hardware audio input routing (`Stereo 1/2`, `3/4`, ..., `Mono 1..N`).
//!
//! Performs bounds-checked, zero-allocation real-time channel extraction from interleaved
//! multi-channel hardware capture buffers with zero panics and zero silent channel-1 fallbacks.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

use audio_engine::engine::input_capture::AudioInputChannel;
use serde::{Deserialize, Serialize};

/// Maximum physical input channels supported on a single audio interface (e.g. 64-ch MADI/Dante/USB).
pub const MAX_AUDIO_INPUT_CHANNELS: u16 = 64;

/// Validation error returned when parsing or constructing an [`AudioInputRoute`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioInputRouteError {
    /// Empty or whitespace-only route descriptor.
    Empty,
    /// Physical channels are 1-based; channel `0` is invalid.
    ChannelZero,
    /// Channel index exceeds [`MAX_AUDIO_INPUT_CHANNELS`].
    ChannelOutOfBounds {
        /// Requested 1-based channel number.
        channel: u16,
        /// Maximum supported 1-based channel number.
        max: u16,
    },
    /// Stereo route specified the same physical channel for both left and right legs.
    DuplicateStereoChannel {
        /// Duplicated 1-based channel number.
        channel: u16,
    },
    /// Unrecognized or malformed input route syntax.
    MalformedSpec(String),
}

impl fmt::Display for AudioInputRouteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("audio input route must not be empty"),
            Self::ChannelZero => {
                f.write_str("audio input channel must be 1-based (channel 0 is invalid)")
            }
            Self::ChannelOutOfBounds { channel, max } => {
                write!(
                    f,
                    "audio input channel {channel} exceeds maximum supported channel {max}"
                )
            }
            Self::DuplicateStereoChannel { channel } => write!(
                f,
                "stereo input route requires two distinct channels (got {channel}/{channel}; use Mono {channel})"
            ),
            Self::MalformedSpec(raw) => write!(f, "invalid audio input route '{raw}'"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for AudioInputRouteError {}

/// Outcome status reported by real-time input channel extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRouteExtractStatus {
    /// Every requested physical channel existed in the hardware block and was copied cleanly.
    Ok,
    /// Hardware capture stream reported zero channels; output buffers were silenced.
    ZeroHardwareChannels,
    /// At least one requested 1-based channel exceeded the active hardware channel count;
    /// unavailable channel(s) were silenced rather than falling back to channel 1.
    ChannelUnavailable {
        /// First unavailable 1-based physical channel requested by the route.
        requested_channel: u16,
        /// Active physical channel count in the incoming hardware buffer.
        available_channels: usize,
    },
}

/// Summary returned after extracting a single audio block through an [`AudioInputRoute`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputRouteExtractReport {
    /// Number of complete sample frames extracted from the hardware buffer.
    pub frames_extracted: usize,
    /// Number of interleaved float samples written (for capture buffer extraction).
    pub samples_written: usize,
    /// Channel availability status for diagnostics and UI indicators.
    pub status: InputRouteExtractStatus,
}

/// Strongly-typed physical hardware audio input route for a track or studio input bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AudioInputRoute {
    /// Single 1-based physical input channel (`1..=N`), routed center on stereo monitor buses
    /// and recorded as a 1-channel mono take.
    Mono {
        /// 1-based physical hardware channel index.
        channel: u16,
    },
    /// Stereo pair of distinct 1-based physical input channels (`1/2`, `3/4`, `5/6`, ...).
    Stereo {
        /// 1-based physical hardware channel routed to Left.
        first: u16,
        /// 1-based physical hardware channel routed to Right.
        second: u16,
    },
}

impl Default for AudioInputRoute {
    fn default() -> Self {
        Self::Stereo {
            first: 1,
            second: 2,
        }
    }
}

const fn validate_channel(channel: u16) -> Result<u16, AudioInputRouteError> {
    if channel == 0 {
        Err(AudioInputRouteError::ChannelZero)
    } else if channel > MAX_AUDIO_INPUT_CHANNELS {
        Err(AudioInputRouteError::ChannelOutOfBounds {
            channel,
            max: MAX_AUDIO_INPUT_CHANNELS,
        })
    } else {
        Ok(channel)
    }
}

fn parse_channel_u16(token: &str, full_raw: &str) -> Result<u16, AudioInputRouteError> {
    let trimmed = token.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AudioInputRouteError::MalformedSpec(full_raw.to_string()));
    }
    let parsed = match trimmed.parse::<u16>() {
        Ok(value) => value,
        Err(_overflow) => {
            return Err(AudioInputRouteError::ChannelOutOfBounds {
                channel: u16::MAX,
                max: MAX_AUDIO_INPUT_CHANNELS,
            });
        }
    };
    validate_channel(parsed)
}

impl AudioInputRoute {
    /// Constructs a validated single-channel `Mono` input route (`1..=MAX_AUDIO_INPUT_CHANNELS`).
    ///
    /// # Errors
    /// Returns [`AudioInputRouteError`] if `channel` is `0` or exceeds [`MAX_AUDIO_INPUT_CHANNELS`].
    pub const fn mono(channel: u16) -> Result<Self, AudioInputRouteError> {
        if channel == 0 {
            Err(AudioInputRouteError::ChannelZero)
        } else if channel > MAX_AUDIO_INPUT_CHANNELS {
            Err(AudioInputRouteError::ChannelOutOfBounds {
                channel,
                max: MAX_AUDIO_INPUT_CHANNELS,
            })
        } else {
            Ok(Self::Mono { channel })
        }
    }

    /// Constructs a validated two-channel `Stereo` input route (e.g. `1/2`, `3/4`).
    ///
    /// # Errors
    /// Returns [`AudioInputRouteError`] if either channel is `0`, exceeds
    /// [`MAX_AUDIO_INPUT_CHANNELS`], or equals the other channel.
    pub const fn stereo(first: u16, second: u16) -> Result<Self, AudioInputRouteError> {
        if first == 0 || second == 0 {
            return Err(AudioInputRouteError::ChannelZero);
        }
        if first > MAX_AUDIO_INPUT_CHANNELS {
            return Err(AudioInputRouteError::ChannelOutOfBounds {
                channel: first,
                max: MAX_AUDIO_INPUT_CHANNELS,
            });
        }
        if second > MAX_AUDIO_INPUT_CHANNELS {
            return Err(AudioInputRouteError::ChannelOutOfBounds {
                channel: second,
                max: MAX_AUDIO_INPUT_CHANNELS,
            });
        }
        if first == second {
            return Err(AudioInputRouteError::DuplicateStereoChannel { channel: first });
        }
        Ok(Self::Stereo { first, second })
    }

    /// Constructs the 0-based adjacent stereo pair `pair_index` (`0 -> 1/2`, `1 -> 3/4`, ...).
    ///
    /// # Errors
    /// Returns [`AudioInputRouteError::ChannelOutOfBounds`] when the pair exceeds [`MAX_AUDIO_INPUT_CHANNELS`].
    pub const fn stereo_pair(pair_index: u16) -> Result<Self, AudioInputRouteError> {
        let first = pair_index.saturating_mul(2).saturating_add(1);
        let second = first.saturating_add(1);
        Self::stereo(first, second)
    }

    /// Enumerates all canonical routes for an interface with `hardware_input_channels` inputs:
    /// adjacent stereo pairs (`Stereo 1/2`, `Stereo 3/4`, ...) followed by `Mono 1..=N`.
    #[must_use]
    pub fn enumerate_for_interface(hardware_input_channels: u16) -> Vec<Self> {
        let capped = hardware_input_channels.min(MAX_AUDIO_INPUT_CHANNELS);
        let pair_count = capped / 2;
        let mut routes = Vec::with_capacity(usize::from(pair_count) + usize::from(capped));
        let mut pair = 0u16;
        while pair < pair_count {
            let first = pair * 2 + 1;
            routes.push(Self::Stereo {
                first,
                second: first + 1,
            });
            pair += 1;
        }
        let mut ch = 1u16;
        while ch <= capped {
            routes.push(Self::Mono { channel: ch });
            ch += 1;
        }
        routes
    }

    /// Parses canonical UI and `.tona` route strings (`"Stereo 1/2"`, `"Stereo 3/4"`, `"3/4"`,
    /// `"1+2"`, `"[3, 4]"`, `"Mono 2"`, `"In 5"`, `"2"`).
    ///
    /// # Errors
    /// Returns [`AudioInputRouteError`] for empty, 0-indexed, out-of-range, duplicate, or invalid specs.
    pub fn parse(raw: &str) -> Result<Self, AudioInputRouteError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(AudioInputRouteError::Empty);
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower == "stereo" {
            return Ok(Self::Stereo {
                first: 1,
                second: 2,
            });
        }
        if let Some(bracketed) = lower.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let mut parts = bracketed.split(',');
            let a = parts
                .next()
                .ok_or_else(|| AudioInputRouteError::MalformedSpec(trimmed.to_string()))?;
            let b = parts
                .next()
                .ok_or_else(|| AudioInputRouteError::MalformedSpec(trimmed.to_string()))?;
            if parts.next().is_some() {
                return Err(AudioInputRouteError::MalformedSpec(trimmed.to_string()));
            }
            let first = parse_channel_u16(a, trimmed)?;
            let second = parse_channel_u16(b, trimmed)?;
            return Self::stereo(first, second);
        }

        let explicit_stereo = lower.starts_with("stereo ");
        let explicit_mono = lower.starts_with("mono ");
        let body = if let Some(rest) = lower.strip_prefix("stereo ") {
            rest.trim()
        } else if let Some(rest) = lower.strip_prefix("mono ") {
            rest.trim()
        } else if let Some(rest) = lower.strip_prefix("input ") {
            rest.trim()
        } else if let Some(rest) = lower.strip_prefix("in ") {
            rest.trim()
        } else if let Some(rest) = lower.strip_prefix("ch ") {
            rest.trim()
        } else if let Some(rest) = lower
            .strip_prefix("in")
            .filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        {
            rest
        } else if let Some(rest) = lower
            .strip_prefix("ch")
            .filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        {
            rest
        } else {
            lower.as_str()
        };

        let pair_split = body
            .split_once('/')
            .or_else(|| body.split_once('+'))
            .or_else(|| body.split_once('-'));
        if let Some((lhs, rhs)) = pair_split {
            if explicit_mono {
                return Err(AudioInputRouteError::MalformedSpec(trimmed.to_string()));
            }
            let first = parse_channel_u16(lhs, trimmed)?;
            let second = parse_channel_u16(rhs, trimmed)?;
            return Self::stereo(first, second);
        }

        if explicit_stereo {
            return Err(AudioInputRouteError::MalformedSpec(trimmed.to_string()));
        }
        let ch = parse_channel_u16(body, trimmed)?;
        Self::mono(ch)
    }

    /// Number of captured audio channels (`1` for `Mono`, `2` for `Stereo`).
    #[must_use]
    pub const fn channel_count(self) -> u16 {
        match self {
            Self::Mono { .. } => 1,
            Self::Stereo { .. } => 2,
        }
    }

    /// Returns `true` when every channel referenced by this route fits within `hardware_channels`.
    #[must_use]
    pub const fn fits_hardware_channels(self, hardware_channels: usize) -> bool {
        match self {
            Self::Mono { channel } => (channel as usize) <= hardware_channels,
            Self::Stereo { first, second } => {
                (first as usize) <= hardware_channels && (second as usize) <= hardware_channels
            }
        }
    }

    /// Human-readable UI label (`"Stereo 1/2"`, `"Stereo 3/4"`, `"Mono 2"`).
    #[must_use]
    pub fn display_label(self) -> String {
        match self {
            Self::Mono { channel } => format!("Mono {channel}"),
            Self::Stereo { first, second } => format!("Stereo {first}/{second}"),
        }
    }

    /// Compact canonical spec (`"1/2"`, `"3/4"`, `"1"`, `"2"`).
    #[must_use]
    pub fn short_spec(self) -> String {
        match self {
            Self::Mono { channel } => format!("{channel}"),
            Self::Stereo { first, second } => format!("{first}/{second}"),
        }
    }

    /// Converts to the core engine [`AudioInputChannel`] type.
    #[must_use]
    pub const fn to_engine_channel(self) -> AudioInputChannel {
        match self {
            Self::Mono { channel } => AudioInputChannel::Mono(channel),
            Self::Stereo { first, second } => AudioInputChannel::Stereo(first, second),
        }
    }

    /// Converts from the core engine [`AudioInputChannel`] with validation.
    ///
    /// # Errors
    /// Returns [`AudioInputRouteError`] if the channel indices are invalid.
    pub const fn from_engine_channel(ch: AudioInputChannel) -> Result<Self, AudioInputRouteError> {
        match ch {
            AudioInputChannel::Mono(c) => Self::mono(c),
            AudioInputChannel::Stereo(a, b) => Self::stereo(a, b),
        }
    }

    /// Zero-allocation extraction from an interleaved `hw_channels` hardware capture slice into
    /// planar stereo buffers (`out_left`, `out_right`) for real-time monitoring and track DSP.
    ///
    /// - `Mono { channel }`: copies physical channel `channel - 1` equally to both `out_left` and `out_right`.
    /// - `Stereo { first, second }`: copies `first - 1` to `out_left` and `second - 1` to `out_right`.
    /// - Out-of-range channels write exact `0.0` silence and report [`InputRouteExtractStatus::ChannelUnavailable`]
    ///   without panicking or silently substituting channel `1`.
    pub fn extract_stereo_bus(
        self,
        interleaved_hw: &[f32],
        hw_channels: usize,
        out_left: &mut [f32],
        out_right: &mut [f32],
    ) -> InputRouteExtractReport {
        let out_frames = out_left.len().min(out_right.len());
        if hw_channels == 0 {
            out_left.fill(0.0);
            out_right.fill(0.0);
            return InputRouteExtractReport {
                frames_extracted: 0,
                samples_written: 0,
                status: InputRouteExtractStatus::ZeroHardwareChannels,
            };
        }
        let hw_frames = interleaved_hw.len() / hw_channels;
        let active_frames = out_frames.min(hw_frames);

        let status = match self {
            Self::Mono { channel } => {
                let idx = usize::from(channel - 1);
                if idx >= hw_channels {
                    out_left.fill(0.0);
                    out_right.fill(0.0);
                    return InputRouteExtractReport {
                        frames_extracted: 0,
                        samples_written: 0,
                        status: InputRouteExtractStatus::ChannelUnavailable {
                            requested_channel: channel,
                            available_channels: hw_channels,
                        },
                    };
                }
                for frame in 0..active_frames {
                    let sample = interleaved_hw[frame * hw_channels + idx];
                    out_left[frame] = sample;
                    out_right[frame] = sample;
                }
                InputRouteExtractStatus::Ok
            }
            Self::Stereo { first, second } => {
                let left_idx = usize::from(first - 1);
                let right_idx = usize::from(second - 1);
                let left_ok = left_idx < hw_channels;
                let right_ok = right_idx < hw_channels;
                for frame in 0..active_frames {
                    let base = frame * hw_channels;
                    out_left[frame] = if left_ok {
                        interleaved_hw[base + left_idx]
                    } else {
                        0.0
                    };
                    out_right[frame] = if right_ok {
                        interleaved_hw[base + right_idx]
                    } else {
                        0.0
                    };
                }
                if !left_ok {
                    InputRouteExtractStatus::ChannelUnavailable {
                        requested_channel: first,
                        available_channels: hw_channels,
                    }
                } else if !right_ok {
                    InputRouteExtractStatus::ChannelUnavailable {
                        requested_channel: second,
                        available_channels: hw_channels,
                    }
                } else {
                    InputRouteExtractStatus::Ok
                }
            }
        };

        if active_frames < out_left.len() {
            out_left[active_frames..].fill(0.0);
        }
        if active_frames < out_right.len() {
            out_right[active_frames..].fill(0.0);
        }
        InputRouteExtractReport {
            frames_extracted: active_frames,
            samples_written: active_frames * 2,
            status,
        }
    }

    /// Zero-allocation extraction from an interleaved `hw_channels` capture slice into a track take
    /// recording slice (`1` sample/frame for `Mono`, `2` interleaved samples/frame for `Stereo`).
    pub fn extract_capture_samples(
        self,
        interleaved_hw: &[f32],
        hw_channels: usize,
        out_capture: &mut [f32],
    ) -> InputRouteExtractReport {
        if hw_channels == 0 {
            out_capture.fill(0.0);
            return InputRouteExtractReport {
                frames_extracted: 0,
                samples_written: 0,
                status: InputRouteExtractStatus::ZeroHardwareChannels,
            };
        }
        let hw_frames = interleaved_hw.len() / hw_channels;
        match self {
            Self::Mono { channel } => {
                let active_frames = hw_frames.min(out_capture.len());
                let idx = usize::from(channel - 1);
                if idx >= hw_channels {
                    out_capture[..active_frames].fill(0.0);
                    return InputRouteExtractReport {
                        frames_extracted: active_frames,
                        samples_written: active_frames,
                        status: InputRouteExtractStatus::ChannelUnavailable {
                            requested_channel: channel,
                            available_channels: hw_channels,
                        },
                    };
                }
                for (frame, dst) in out_capture.iter_mut().take(active_frames).enumerate() {
                    *dst = interleaved_hw[frame * hw_channels + idx];
                }
                InputRouteExtractReport {
                    frames_extracted: active_frames,
                    samples_written: active_frames,
                    status: InputRouteExtractStatus::Ok,
                }
            }
            Self::Stereo { first, second } => {
                let active_frames = hw_frames.min(out_capture.len() / 2);
                let left_idx = usize::from(first - 1);
                let right_idx = usize::from(second - 1);
                let left_ok = left_idx < hw_channels;
                let right_ok = right_idx < hw_channels;
                for frame in 0..active_frames {
                    let base = frame * hw_channels;
                    let dst_base = frame * 2;
                    out_capture[dst_base] = if left_ok {
                        interleaved_hw[base + left_idx]
                    } else {
                        0.0
                    };
                    out_capture[dst_base + 1] = if right_ok {
                        interleaved_hw[base + right_idx]
                    } else {
                        0.0
                    };
                }
                let status = if !left_ok {
                    InputRouteExtractStatus::ChannelUnavailable {
                        requested_channel: first,
                        available_channels: hw_channels,
                    }
                } else if !right_ok {
                    InputRouteExtractStatus::ChannelUnavailable {
                        requested_channel: second,
                        available_channels: hw_channels,
                    }
                } else {
                    InputRouteExtractStatus::Ok
                };
                InputRouteExtractReport {
                    frames_extracted: active_frames,
                    samples_written: active_frames * 2,
                    status,
                }
            }
        }
    }
}

impl fmt::Display for AudioInputRoute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_label())
    }
}
