//! Native Linux ALSA mmap / read-write linked full-duplex [`HwDriver`].
//!
//! Negotiates `MMapInterleaved`/`RWInterleaved` and `S32`/`S24`/`S24_3`/`S16` with SIMD PCM
//! conversion on a dedicated RT-promoted OS thread.

use alloc::{
    format,
    string::{String, ToString},
    sync::Arc,
    vec,
    vec::Vec,
};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::ffi::CString;

use alsa::{
    Direction, ValueOr,
    pcm::{Access, Format, HwParams, IO, PCM, State},
};

use super::{
    latency::{HwLatencyEstimate, compute_hw_latency_estimate},
    options::{HwBackendKind, HwDriverError, HwDuplexMode, HwOptions, HwSampleFormat},
    traits::{HwCallbackMeta, HwDriver, HwRenderCallback},
};
use crate::{
    dsp::simd::convert::{
        convert_f32_to_i16, convert_f32_to_i24_in_i32, convert_f32_to_i24_packed,
        convert_f32_to_i32, convert_i16_to_f32, convert_i24_in_i32_to_f32,
        convert_i24_packed_to_f32, convert_i32_to_f32,
    },
    engine::rt_os::{
        RtThreadConfig, ScopedAudioHotLoopGuard, promote_current_audio_thread_with_outcome,
    },
    logging::{debug, error, warn},
};

const DEFAULT_ALSA_DEVICE: &str = "default";
const ALSA_RT_THREAD_NAME: &str = "tona-alsa-rt";
const ALSA_MMAP_POLL_TIMEOUT_MS: u32 = 50;
const I24_PACKED_BYTES_PER_SAMPLE: usize = 3;

/// Negotiated ALSA kernel buffer access mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlsaAccessMode {
    /// Zero-copy memory-mapped interleaved hardware ring (`SND_PCM_ACCESS_MMAP_INTERLEAVED`).
    MmapInterleaved,
    /// Fallback syscall read/write interleaved transfer (`SND_PCM_ACCESS_RW_INTERLEAVED`).
    RwInterleaved,
}

impl AlsaAccessMode {
    #[inline]
    #[must_use]
    const fn to_alsa(self) -> Access {
        match self {
            Self::MmapInterleaved => Access::MMapInterleaved,
            Self::RwInterleaved => Access::RWInterleaved,
        }
    }
}

/// Negotiated native-endian integer PCM sample format for ALSA hardware streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlsaNegotiatedFormat {
    /// Signed 32-bit PCM (`S32_LE` / `S32_BE`).
    S32,
    /// Signed 24-bit PCM aligned in 32-bit words (`S24_LE` / `S24_BE`).
    S24InI32,
    /// Packed 24-bit 3-byte PCM (`S24_3LE` / `S24_3BE`).
    S24Packed,
    /// Signed 16-bit PCM (`S16_LE` / `S16_BE`).
    S16,
}

impl AlsaNegotiatedFormat {
    /// Maps this ALSA PCM format to the engine's unified [`HwSampleFormat`].
    #[inline]
    #[must_use]
    pub const fn to_hw_sample_format(self) -> HwSampleFormat {
        match self {
            Self::S32 | Self::S24InI32 => HwSampleFormat::I32,
            Self::S24Packed => HwSampleFormat::I24Packed,
            Self::S16 => HwSampleFormat::I16,
        }
    }

    /// Returns the native-endian `alsa::pcm::Format` constant for this variant.
    #[inline]
    #[must_use]
    pub const fn alsa_format(self) -> Format {
        match self {
            Self::S32 => Format::s32(),
            Self::S24InI32 => Format::s24(),
            Self::S24Packed => Format::s24_3(),
            Self::S16 => Format::s16(),
        }
    }
}

/// Returns the ALSA format negotiation preference ladder (`S32 -> S24 -> S24_3 -> S16`).
#[inline]
#[must_use]
pub const fn alsa_format_ladder(preferred: HwSampleFormat) -> [AlsaNegotiatedFormat; 4] {
    match preferred {
        HwSampleFormat::F32 | HwSampleFormat::I32 => [
            AlsaNegotiatedFormat::S32,
            AlsaNegotiatedFormat::S24InI32,
            AlsaNegotiatedFormat::S24Packed,
            AlsaNegotiatedFormat::S16,
        ],
        HwSampleFormat::I24Packed => [
            AlsaNegotiatedFormat::S24Packed,
            AlsaNegotiatedFormat::S24InI32,
            AlsaNegotiatedFormat::S32,
            AlsaNegotiatedFormat::S16,
        ],
        HwSampleFormat::I16 | HwSampleFormat::U16 => [
            AlsaNegotiatedFormat::S16,
            AlsaNegotiatedFormat::S24InI32,
            AlsaNegotiatedFormat::S24Packed,
            AlsaNegotiatedFormat::S32,
        ],
    }
}

/// ALSA software-parameter thresholds computed for a negotiated buffer and period geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlsaSwThresholds {
    /// Minimum available frames required before wake-up (`avail_min`).
    pub avail_min: i64,
    /// Queued frames threshold to auto-start stream (`0` for explicit mmap start).
    pub start_threshold: i64,
    /// `XRun` stop threshold (`buffer_frames`).
    pub stop_threshold: i64,
}

/// Computes deterministic ALSA `sw_params` thresholds for `access`, `buffer_frames`, and
/// `period_frames`.
#[inline]
#[must_use]
pub const fn compute_alsa_sw_thresholds(
    access: AlsaAccessMode,
    buffer_frames: i64,
    period_frames: i64,
) -> AlsaSwThresholds {
    let safe_period = if period_frames > 0 { period_frames } else { 1 };
    let safe_buffer = if buffer_frames >= safe_period {
        buffer_frames
    } else {
        safe_period
    };
    let start_threshold = match access {
        AlsaAccessMode::MmapInterleaved => 0,
        AlsaAccessMode::RwInterleaved => {
            let diff = safe_buffer.saturating_sub(safe_period);
            if diff > 0 { diff } else { safe_period }
        }
    };
    AlsaSwThresholds {
        avail_min: safe_period,
        start_threshold,
        stop_threshold: safe_buffer,
    }
}

/// Waits for a full period of `frames` before committing across ALSA mmap ring wrap boundaries,
/// unwinding immediately with `EINTR` when `stop` is raised without committing partial periods.
///
/// # Errors
/// Returns an [`alsa::Error`] if interrupted by `stop` (`libc::EINTR`) or on ALSA poll/commit
/// failure.
pub fn transfer_mmap_period<Avail, Wait, Transfer>(
    frames: usize,
    stop: &AtomicBool,
    mut available: Avail,
    mut wait: Wait,
    mut transfer: Transfer,
) -> alsa::Result<usize>
where
    Avail: FnMut() -> alsa::Result<i64>,
    Wait: FnMut() -> alsa::Result<bool>,
    Transfer: FnMut(usize, usize) -> alsa::Result<usize>,
{
    let mut done = 0usize;
    while done < frames {
        if stop.load(Ordering::Acquire) {
            return Err(alsa::Error::new("mmap transfer stopped", libc::EINTR));
        }
        let remaining = frames - done;
        if available()? < remaining as i64 {
            let _ready = wait()?;
            continue;
        }
        let committed = transfer(done, remaining)?;
        done += committed;
        if committed == 0 {
            let _ready = wait()?;
        }
    }
    Ok(done)
}

#[derive(Debug)]
struct NegotiatedPcm {
    pcm: PCM,
    access: AlsaAccessMode,
    format: AlsaNegotiatedFormat,
    sample_rate_hz: u32,
    channels: u16,
    period_frames: u32,
    buffer_frames: u32,
}

fn open_pcm_cstr(device_name: &str, dir: Direction) -> Result<PCM, HwDriverError> {
    let c_name = CString::new(device_name).map_err(|err| {
        HwDriverError::InvalidConfiguration(format!(
            "ALSA device name '{device_name}' contains interior NUL: {err}"
        ))
    })?;
    PCM::open(&c_name, dir, false).map_err(|err| HwDriverError::StreamOpenFailed {
        backend: HwBackendKind::Alsa,
        detail: format!("PCM::open('{device_name}', {dir:?}) failed: {err}"),
    })
}

fn configure_pcm_access(
    pcm: &PCM,
    options: &HwOptions,
    requested_channels: u16,
    access: AlsaAccessMode,
) -> Result<(AlsaNegotiatedFormat, u32, u16, u32, u32), String> {
    let hwp = HwParams::any(pcm).map_err(|err| err.to_string())?;
    hwp.set_access(access.to_alsa())
        .map_err(|err| err.to_string())?;

    let mut chosen_fmt = None;
    let mut last_fmt_err = String::new();
    for candidate in alsa_format_ladder(HwSampleFormat::I32) {
        match hwp.set_format(candidate.alsa_format()) {
            Ok(()) => {
                chosen_fmt = Some(candidate);
                break;
            }
            Err(err) => last_fmt_err = err.to_string(),
        }
    }
    let format = chosen_fmt.ok_or_else(|| {
        format!("no supported ALSA integer PCM format (S32/S24/S24_3/S16): {last_fmt_err}")
    })?;

    let target_ch = u32::from(requested_channels.max(1));
    match hwp.set_channels_near(target_ch) {
        Ok(actual) if actual > 0 => {}
        Ok(_) => {
            hwp.set_channels(2).map_err(|err| err.to_string())?;
        }
        Err(err) => {
            debug!("ALSA set_channels_near({target_ch}) failed ({err}); falling back to stereo");
            hwp.set_channels(2).map_err(|err2| err2.to_string())?;
        }
    }

    let actual_rate = hwp
        .set_rate_near(options.sample_rate_hz, ValueOr::Nearest)
        .map_err(|err| err.to_string())?;
    let target_period = i64::from(options.period_frames.max(1));
    let target_buffer = target_period.saturating_mul(i64::from(options.nperiods.max(1)));
    let _period_hint = hwp
        .set_period_size_near(target_period, ValueOr::Nearest)
        .map_err(|err| err.to_string())?;
    let _buf_hint = hwp
        .set_buffer_size_near(target_buffer)
        .map_err(|err| err.to_string())?;
    pcm.hw_params(&hwp).map_err(|err| err.to_string())?;

    let cur_hw = pcm.hw_params_current().map_err(|err| err.to_string())?;
    let actual_buffer = cur_hw.get_buffer_size().map_err(|err| err.to_string())?;
    let actual_period = cur_hw.get_period_size().map_err(|err| err.to_string())?;
    let actual_channels = cur_hw.get_channels().map_err(|err| err.to_string())?;

    let thresholds = compute_alsa_sw_thresholds(access, actual_buffer, actual_period);
    let swp = pcm.sw_params_current().map_err(|err| err.to_string())?;
    swp.set_stop_threshold(thresholds.stop_threshold)
        .map_err(|err| err.to_string())?;
    swp.set_start_threshold(thresholds.start_threshold)
        .map_err(|err| err.to_string())?;
    swp.set_avail_min(thresholds.avail_min)
        .map_err(|err| err.to_string())?;
    pcm.sw_params(&swp).map_err(|err| err.to_string())?;
    pcm.prepare().map_err(|err| err.to_string())?;

    Ok((
        format,
        actual_rate,
        actual_channels.clamp(1, u32::from(u16::MAX)) as u16,
        actual_period.max(1) as u32,
        actual_buffer.max(1) as u32,
    ))
}

fn open_and_negotiate_pcm(
    device_name: &str,
    dir: Direction,
    options: &HwOptions,
    requested_channels: u16,
) -> Result<NegotiatedPcm, HwDriverError> {
    let mmap_pcm = open_pcm_cstr(device_name, dir)?;
    match configure_pcm_access(
        &mmap_pcm,
        options,
        requested_channels,
        AlsaAccessMode::MmapInterleaved,
    ) {
        Ok((format, sample_rate_hz, channels, period_frames, buffer_frames)) => Ok(NegotiatedPcm {
            pcm: mmap_pcm,
            access: AlsaAccessMode::MmapInterleaved,
            format,
            sample_rate_hz,
            channels,
            period_frames,
            buffer_frames,
        }),
        Err(mmap_err) => {
            debug!("ALSA mmap unavailable on '{device_name}' ({mmap_err}); falling back to RW");
            drop(mmap_pcm);
            let rw_pcm = open_pcm_cstr(device_name, dir)?;
            let (format, sample_rate_hz, channels, period_frames, buffer_frames) =
                configure_pcm_access(
                    &rw_pcm,
                    options,
                    requested_channels,
                    AlsaAccessMode::RwInterleaved,
                )
                .map_err(|rw_err| HwDriverError::StreamOpenFailed {
                    backend: HwBackendKind::Alsa,
                    detail: format!(
                        "ALSA configuration failed on '{device_name}' (mmap: {mmap_err}; rw: {rw_err})"
                    ),
                })?;
            Ok(NegotiatedPcm {
                pcm: rw_pcm,
                access: AlsaAccessMode::RwInterleaved,
                format,
                sample_rate_hz,
                channels,
                period_frames,
                buffer_frames,
            })
        }
    }
}

fn read_interleaved<T: Copy>(
    pcm: &PCM,
    io: &IO<'_, T>,
    buffer: &mut [T],
    channels: usize,
    access: AlsaAccessMode,
    stop: &AtomicBool,
) -> alsa::Result<usize> {
    if access == AlsaAccessMode::RwInterleaved {
        return io.readi(buffer);
    }
    if pcm.state() == State::Prepared {
        pcm.start()?;
    }
    transfer_mmap_period(
        buffer.len() / channels.max(1),
        stop,
        || pcm.avail_update(),
        || pcm.wait(Some(ALSA_MMAP_POLL_TIMEOUT_MS)),
        |done, remaining| {
            let mut copied = 0usize;
            let committed = io.mmap(remaining, |area| {
                copied = area.len() / channels.max(1);
                let src_len = copied * channels;
                let dst_start = done * channels;
                buffer[dst_start..dst_start + src_len].copy_from_slice(&area[..src_len]);
                copied
            })?;
            if committed != copied {
                return Err(alsa::Error::new("short mmap capture commit", libc::EPIPE));
            }
            Ok(committed)
        },
    )
}

fn write_interleaved<T: Copy>(
    pcm: &PCM,
    io: &IO<'_, T>,
    buffer: &[T],
    channels: usize,
    access: AlsaAccessMode,
    stop: &AtomicBool,
) -> alsa::Result<usize> {
    if access == AlsaAccessMode::RwInterleaved {
        return io.writei(buffer);
    }
    transfer_mmap_period(
        buffer.len() / channels.max(1),
        stop,
        || pcm.avail_update(),
        || pcm.wait(Some(ALSA_MMAP_POLL_TIMEOUT_MS)),
        |done, remaining| {
            let mut copied = 0usize;
            let committed = io.mmap(remaining, |area| {
                copied = area.len() / channels.max(1);
                let copy_len = copied * channels;
                let src_start = done * channels;
                area[..copy_len].copy_from_slice(&buffer[src_start..src_start + copy_len]);
                copied
            })?;
            if committed != copied {
                return Err(alsa::Error::new("short mmap playback commit", libc::EPIPE));
            }
            if pcm.state() == State::Prepared {
                let buf_frames = pcm.hw_params_current()?.get_buffer_size()?;
                let queued = buf_frames - pcm.avail_update()?;
                if queued >= pcm.sw_params_current()?.get_start_threshold()? {
                    pcm.start()?;
                }
            }
            Ok(committed)
        },
    )
}

struct AlsaRtBuffers {
    capture_i32: Vec<i32>,
    capture_i16: Vec<i16>,
    capture_bytes: Vec<u8>,
    capture_f32: Vec<f32>,
    playback_f32: Vec<f32>,
    playback_i32: Vec<i32>,
    playback_i16: Vec<i16>,
    playback_bytes: Vec<u8>,
}

impl AlsaRtBuffers {
    fn new(period_frames: usize, in_ch: usize, out_ch: usize) -> Self {
        let in_samples = period_frames * in_ch;
        let out_samples = period_frames * out_ch;
        Self {
            capture_i32: vec![0_i32; in_samples],
            capture_i16: vec![0_i16; in_samples],
            capture_bytes: vec![0_u8; in_samples * I24_PACKED_BYTES_PER_SAMPLE],
            capture_f32: vec![0.0_f32; in_samples],
            playback_f32: vec![0.0_f32; out_samples],
            playback_i32: vec![0_i32; out_samples],
            playback_i16: vec![0_i16; out_samples],
            playback_bytes: vec![0_u8; out_samples * I24_PACKED_BYTES_PER_SAMPLE],
        }
    }
}

struct AlsaRtLoop<F: HwRenderCallback> {
    playback: NegotiatedPcm,
    capture: Option<NegotiatedPcm>,
    duplex_linked: bool,
    period_frames: usize,
    buffers: AlsaRtBuffers,
    callback: F,
    xrun_count: Arc<AtomicU64>,
    stop_requested: Arc<AtomicBool>,
    cycle_index: u64,
}

impl<F: HwRenderCallback> AlsaRtLoop<F> {
    fn prime_and_start(&self) -> Result<(), String> {
        let frame_bytes = self.playback.pcm.frames_to_bytes(1).max(1) as usize;
        let buffer_frames = self.playback.buffer_frames as usize;
        let io = self.playback.pcm.io_bytes();
        if self.playback.access == AlsaAccessMode::MmapInterleaved {
            let mut done = 0usize;
            while done < buffer_frames {
                let _avail = self
                    .playback
                    .pcm
                    .avail_update()
                    .map_err(|err| err.to_string())?;
                let mut filled = 0usize;
                let committed = io
                    .mmap(buffer_frames - done, |area| {
                        area.fill(0);
                        filled = area.len() / frame_bytes;
                        filled
                    })
                    .map_err(|err| err.to_string())?;
                if committed == 0 || committed != filled {
                    return Err(String::from("ALSA could not prefill mmap playback ring"));
                }
                done += committed;
            }
        } else {
            let silence = vec![0_u8; buffer_frames * frame_bytes];
            let mut done = 0usize;
            while done < buffer_frames {
                let byte_off = done * frame_bytes;
                let written = io
                    .writei(&silence[byte_off..])
                    .map_err(|err| err.to_string())?;
                if written == 0 {
                    return Err(String::from("ALSA RW prefill made no progress"));
                }
                done += written;
            }
        }
        if self.playback.pcm.state() == State::Prepared {
            self.playback.pcm.start().map_err(|err| err.to_string())?;
        }
        if !self.duplex_linked
            && let Some(cap) = self.capture.as_ref()
            && cap.pcm.state() == State::Prepared
        {
            cap.pcm.start().map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    fn recover_xrun(&self) -> Result<(), String> {
        if let Err(err) = self.playback.pcm.drop() {
            debug!("ALSA playback drop during xrun recovery returned: {err}");
        }
        if !self.duplex_linked
            && let Some(cap) = self.capture.as_ref()
            && let Err(err) = cap.pcm.drop()
        {
            debug!("ALSA capture drop during xrun recovery returned: {err}");
        }
        self.playback.pcm.prepare().map_err(|err| err.to_string())?;
        if let Some(cap) = self.capture.as_ref()
            && cap.pcm.state() != State::Prepared
        {
            cap.pcm.prepare().map_err(|err| err.to_string())?;
        }
        self.prime_and_start()
    }

    fn capture_period(&mut self) -> alsa::Result<bool> {
        let Some(cap) = self.capture.as_ref() else {
            return Ok(false);
        };
        let in_ch = usize::from(cap.channels);
        let total = self.period_frames * in_ch;
        match cap.format {
            AlsaNegotiatedFormat::S32 => {
                let io = cap.pcm.io_i32()?;
                let _n = read_interleaved(
                    &cap.pcm,
                    &io,
                    &mut self.buffers.capture_i32[..total],
                    in_ch,
                    cap.access,
                    &self.stop_requested,
                )?;
                convert_i32_to_f32(
                    &self.buffers.capture_i32[..total],
                    &mut self.buffers.capture_f32[..total],
                );
            }
            AlsaNegotiatedFormat::S24InI32 => {
                let io = cap.pcm.io_i32_s24()?;
                let _n = read_interleaved(
                    &cap.pcm,
                    &io,
                    &mut self.buffers.capture_i32[..total],
                    in_ch,
                    cap.access,
                    &self.stop_requested,
                )?;
                convert_i24_in_i32_to_f32(
                    &self.buffers.capture_i32[..total],
                    &mut self.buffers.capture_f32[..total],
                );
            }
            AlsaNegotiatedFormat::S24Packed => {
                let io = cap.pcm.io_bytes();
                let byte_ch = in_ch * I24_PACKED_BYTES_PER_SAMPLE;
                let byte_len = self.period_frames * byte_ch;
                let _n = read_interleaved(
                    &cap.pcm,
                    &io,
                    &mut self.buffers.capture_bytes[..byte_len],
                    byte_ch,
                    cap.access,
                    &self.stop_requested,
                )?;
                convert_i24_packed_to_f32(
                    &self.buffers.capture_bytes[..byte_len],
                    &mut self.buffers.capture_f32[..total],
                );
            }
            AlsaNegotiatedFormat::S16 => {
                let io = cap.pcm.io_i16()?;
                let _n = read_interleaved(
                    &cap.pcm,
                    &io,
                    &mut self.buffers.capture_i16[..total],
                    in_ch,
                    cap.access,
                    &self.stop_requested,
                )?;
                convert_i16_to_f32(
                    &self.buffers.capture_i16[..total],
                    &mut self.buffers.capture_f32[..total],
                );
            }
        }
        Ok(true)
    }

    fn write_playback_period(&mut self) -> alsa::Result<()> {
        let out_ch = usize::from(self.playback.channels);
        let total = self.period_frames * out_ch;
        match self.playback.format {
            AlsaNegotiatedFormat::S32 => {
                convert_f32_to_i32(
                    &self.buffers.playback_f32[..total],
                    &mut self.buffers.playback_i32[..total],
                );
                let io = self.playback.pcm.io_i32()?;
                let _n = write_interleaved(
                    &self.playback.pcm,
                    &io,
                    &self.buffers.playback_i32[..total],
                    out_ch,
                    self.playback.access,
                    &self.stop_requested,
                )?;
            }
            AlsaNegotiatedFormat::S24InI32 => {
                convert_f32_to_i24_in_i32(
                    &self.buffers.playback_f32[..total],
                    &mut self.buffers.playback_i32[..total],
                );
                let io = self.playback.pcm.io_i32_s24()?;
                let _n = write_interleaved(
                    &self.playback.pcm,
                    &io,
                    &self.buffers.playback_i32[..total],
                    out_ch,
                    self.playback.access,
                    &self.stop_requested,
                )?;
            }
            AlsaNegotiatedFormat::S24Packed => {
                let byte_ch = out_ch * I24_PACKED_BYTES_PER_SAMPLE;
                let byte_len = self.period_frames * byte_ch;
                convert_f32_to_i24_packed(
                    &self.buffers.playback_f32[..total],
                    &mut self.buffers.playback_bytes[..byte_len],
                );
                let io = self.playback.pcm.io_bytes();
                let _n = write_interleaved(
                    &self.playback.pcm,
                    &io,
                    &self.buffers.playback_bytes[..byte_len],
                    byte_ch,
                    self.playback.access,
                    &self.stop_requested,
                )?;
            }
            AlsaNegotiatedFormat::S16 => {
                convert_f32_to_i16(
                    &self.buffers.playback_f32[..total],
                    &mut self.buffers.playback_i16[..total],
                );
                let io = self.playback.pcm.io_i16()?;
                let _n = write_interleaved(
                    &self.playback.pcm,
                    &io,
                    &self.buffers.playback_i16[..total],
                    out_ch,
                    self.playback.access,
                    &self.stop_requested,
                )?;
            }
        }
        Ok(())
    }

    fn run_cycle(&mut self) -> alsa::Result<()> {
        let has_input = self.capture_period()?;
        let in_ch = self
            .capture
            .as_ref()
            .map_or(0, |cap| usize::from(cap.channels));
        let out_ch = usize::from(self.playback.channels);
        let out_total = self.period_frames * out_ch;
        let in_total = self.period_frames * in_ch;

        self.buffers.playback_f32[..out_total].fill(0.0);
        let meta = HwCallbackMeta {
            frames: self.period_frames,
            sample_rate_hz: self.playback.sample_rate_hz,
            input_channels: in_ch,
            output_channels: out_ch,
            cycle_index: self.cycle_index,
            xrun_count: self.xrun_count.load(Ordering::Relaxed),
        };
        let input_opt = if has_input {
            Some(&self.buffers.capture_f32[..in_total])
        } else {
            None
        };
        (self.callback)(&mut self.buffers.playback_f32[..out_total], input_opt, meta);
        self.cycle_index = self.cycle_index.saturating_add(1);
        self.write_playback_period()
    }

    fn run(mut self) {
        let rt_cfg = RtThreadConfig::for_audio_buffer(
            self.playback.sample_rate_hz,
            self.period_frames as u32,
        );
        let outcome = promote_current_audio_thread_with_outcome(&rt_cfg);
        if let Some(diag) = outcome.diagnostic {
            debug!("ALSA RT thread promotion note: {diag}");
        }
        let _denormal = ScopedAudioHotLoopGuard::new();

        if let Err(err) = self.prime_and_start() {
            error!("ALSA initial stream start failed: {err}");
            return;
        }

        while !self.stop_requested.load(Ordering::Acquire) {
            if let Err(err) = self.run_cycle() {
                if self.stop_requested.load(Ordering::Acquire) {
                    break;
                }
                let is_xrun = err.errno() == libc::EPIPE
                    || err.errno() == libc::ESTRPIPE
                    || matches!(self.playback.pcm.state(), State::XRun | State::Suspended)
                    || self
                        .capture
                        .as_ref()
                        .is_some_and(|c| matches!(c.pcm.state(), State::XRun | State::Suspended));
                if is_xrun {
                    let count = self.xrun_count.fetch_add(1, Ordering::Relaxed) + 1;
                    warn!("ALSA xrun #{count} ({err}); recovering stream");
                    if let Err(rec_err) = self.recover_xrun() {
                        error!("ALSA xrun recovery failed: {rec_err}");
                        break;
                    }
                } else {
                    error!("ALSA RT loop error: {err}");
                    break;
                }
            }
        }

        if let Err(err) = self.playback.pcm.drop() {
            debug!("ALSA playback drop on thread exit: {err}");
        }
        if let Some(cap) = self.capture.as_ref()
            && let Err(err) = cap.pcm.drop()
        {
            debug!("ALSA capture drop on thread exit: {err}");
        }
    }
}

/// Native Linux ALSA mmap/RW linked full-duplex hardware audio driver.
pub struct AlsaHwDriver {
    sample_rate_hz: u32,
    period_frames: u32,
    nperiods: u32,
    input_channels: u16,
    output_channels: u16,
    duplex_mode: HwDuplexMode,
    playback_access: AlsaAccessMode,
    playback_format: AlsaNegotiatedFormat,
    duplex_linked: bool,
    calibrated_input_latency_frames: u32,
    calibrated_output_latency_frames: u32,
    xrun_count: Arc<AtomicU64>,
    stop_requested: Arc<AtomicBool>,
    rt_thread: Option<std::thread::JoinHandle<()>>,
}

impl core::fmt::Debug for AlsaHwDriver {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AlsaHwDriver")
            .field("sample_rate_hz", &self.sample_rate_hz)
            .field("period_frames", &self.period_frames)
            .field("input_channels", &self.input_channels)
            .field("output_channels", &self.output_channels)
            .field("playback_access", &self.playback_access)
            .field("playback_format", &self.playback_format)
            .field("duplex_linked", &self.duplex_linked)
            .field("xrun_count", &self.xrun_count.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl AlsaHwDriver {
    /// Opens an ALSA playback (and optional linked capture) stream and spawns a dedicated
    /// RT-promoted OS audio thread.
    ///
    /// # Errors
    /// Returns [`HwDriverError`] if opening/negotiating ALSA PCM parameters or spawning the RT
    /// thread fails.
    pub fn open<F: HwRenderCallback>(
        options: &HwOptions,
        callback: F,
    ) -> Result<Self, HwDriverError> {
        let valid = options.validated();
        let out_dev = valid
            .output_device
            .as_deref()
            .unwrap_or(DEFAULT_ALSA_DEVICE);
        let playback =
            open_and_negotiate_pcm(out_dev, Direction::Playback, &valid, valid.output_channels)?;

        let capture = if valid.duplex_mode.has_input() {
            let in_dev = valid.input_device.as_deref().unwrap_or(out_dev);
            Some(open_and_negotiate_pcm(
                in_dev,
                Direction::Capture,
                &valid,
                valid.input_channels,
            )?)
        } else {
            None
        };

        let duplex_linked = if let Some(cap) = capture.as_ref() {
            match playback.pcm.link(&cap.pcm) {
                Ok(()) => true,
                Err(err) => {
                    debug!("ALSA playback.link(capture) unavailable ({err}); running unlinked");
                    false
                }
            }
        } else {
            false
        };

        let sample_rate_hz = playback.sample_rate_hz;
        let period_frames = capture
            .as_ref()
            .map_or(playback.period_frames, |cap| {
                playback.period_frames.min(cap.period_frames)
            })
            .max(1);
        let input_channels = capture.as_ref().map_or(0, |cap| cap.channels);
        let output_channels = playback.channels;
        let playback_access = playback.access;
        let playback_format = playback.format;
        let effective_duplex = if capture.is_some() {
            HwDuplexMode::FullDuplex
        } else {
            HwDuplexMode::OutputOnly
        };

        let xrun_count = Arc::new(AtomicU64::new(0));
        let stop_requested = Arc::new(AtomicBool::new(false));
        let buffers = AlsaRtBuffers::new(
            period_frames as usize,
            usize::from(input_channels),
            usize::from(output_channels),
        );

        let rt_loop = AlsaRtLoop {
            playback,
            capture,
            duplex_linked,
            period_frames: period_frames as usize,
            buffers,
            callback,
            xrun_count: Arc::clone(&xrun_count),
            stop_requested: Arc::clone(&stop_requested),
            cycle_index: 0,
        };

        let rt_thread = std::thread::Builder::new()
            .name(String::from(ALSA_RT_THREAD_NAME))
            .spawn(move || rt_loop.run())
            .map_err(|err| HwDriverError::ThreadSpawnFailed(err.to_string()))?;

        Ok(Self {
            sample_rate_hz,
            period_frames,
            nperiods: valid.nperiods,
            input_channels,
            output_channels,
            duplex_mode: effective_duplex,
            playback_access,
            playback_format,
            duplex_linked,
            calibrated_input_latency_frames: valid.calibrated_input_latency_frames,
            calibrated_output_latency_frames: valid.calibrated_output_latency_frames,
            xrun_count,
            stop_requested,
            rt_thread: Some(rt_thread),
        })
    }

    /// Returns the negotiated ALSA playback access mode (`MmapInterleaved` vs `RwInterleaved`).
    #[must_use]
    pub const fn playback_access(&self) -> AlsaAccessMode {
        self.playback_access
    }

    /// Returns the negotiated ALSA playback integer PCM format.
    #[must_use]
    pub const fn playback_format(&self) -> AlsaNegotiatedFormat {
        self.playback_format
    }

    /// Returns whether capture and playback handles were hardware-linked via `snd_pcm_link`.
    #[must_use]
    pub const fn is_duplex_linked(&self) -> bool {
        self.duplex_linked
    }
}

impl HwDriver for AlsaHwDriver {
    fn backend_kind(&self) -> HwBackendKind {
        HwBackendKind::Alsa
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate_hz
    }

    fn period_frames(&self) -> u32 {
        self.period_frames
    }

    fn input_channels(&self) -> u16 {
        self.input_channels
    }

    fn output_channels(&self) -> u16 {
        self.output_channels
    }

    fn xrun_count(&self) -> u64 {
        self.xrun_count.load(Ordering::Relaxed)
    }

    fn latency_estimate(&self) -> HwLatencyEstimate {
        compute_hw_latency_estimate(
            self.period_frames,
            self.nperiods,
            self.duplex_mode,
            self.calibrated_input_latency_frames,
            self.calibrated_output_latency_frames,
        )
    }

    fn stop_signaller(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop_requested)
    }

    fn stop(&mut self) {
        self.stop_requested.store(true, Ordering::Release);
        if let Some(handle) = self.rt_thread.take()
            && let Err(err) = handle.join()
        {
            warn!("ALSA RT thread panicked during shutdown: {err:?}");
        }
    }
}

impl Drop for AlsaHwDriver {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;

    #[test]
    fn alsa_format_ladder_and_sw_thresholds_are_deterministic() {
        assert_eq!(
            alsa_format_ladder(HwSampleFormat::I32),
            [
                AlsaNegotiatedFormat::S32,
                AlsaNegotiatedFormat::S24InI32,
                AlsaNegotiatedFormat::S24Packed,
                AlsaNegotiatedFormat::S16,
            ]
        );
        assert_eq!(
            alsa_format_ladder(HwSampleFormat::I16)[0],
            AlsaNegotiatedFormat::S16
        );
        let mmap_sw = compute_alsa_sw_thresholds(AlsaAccessMode::MmapInterleaved, 512, 256);
        assert_eq!(mmap_sw.avail_min, 256);
        assert_eq!(mmap_sw.start_threshold, 0);
        assert_eq!(mmap_sw.stop_threshold, 512);

        let rw_sw = compute_alsa_sw_thresholds(AlsaAccessMode::RwInterleaved, 512, 128);
        assert_eq!(rw_sw.avail_min, 128);
        assert_eq!(rw_sw.start_threshold, 384);
        assert_eq!(rw_sw.stop_threshold, 512);
    }

    #[test]
    fn mmap_period_waits_for_full_period_and_unwinds_cleanly_on_stop() {
        let available = Cell::new(120_usize);
        let waits = Cell::new(0_usize);
        let mut commits = Vec::new();
        let stop = AtomicBool::new(false);
        let done = transfer_mmap_period(
            256,
            &stop,
            || Ok(available.get() as i64),
            || {
                waits.set(waits.get() + 1);
                available.set(256);
                Ok(true)
            },
            |offset, rem| {
                let take = rem.min(128).min(available.get());
                available.set(available.get() - take);
                commits.push((offset, take));
                Ok(take)
            },
        )
        .expect("mmap period transfer must succeed across ring wrap");
        assert_eq!(done, 256);
        assert_eq!(waits.get(), 1);
        assert_eq!(commits, [(0, 128), (128, 128)]);

        let stop_flag = AtomicBool::new(false);
        let interrupted = transfer_mmap_period(
            256,
            &stop_flag,
            || Ok(64),
            || {
                stop_flag.store(true, Ordering::Release);
                Ok(false)
            },
            |_, _| panic!("partial period must never be committed when stopped"),
        )
        .expect_err("stop_signaller must interrupt wait with EINTR");
        assert_eq!(interrupted.errno(), libc::EINTR);
    }
}
