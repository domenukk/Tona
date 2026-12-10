//! Format-negotiating cross-platform CPAL [`HwDriver`] backend.
//!
//! Negotiates `F32`/`I32`/`I16`/`U16` via SIMD converters, promotes the audio thread once,
//! and tears down cleanly via `stop_signaller`.

use alloc::{
    format,
    string::{String, ToString},
    sync::Arc,
    vec,
    vec::Vec,
};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::{
    latency::{HwLatencyEstimate, compute_hw_latency_estimate},
    options::{
        DEFAULT_HW_CHANNELS, HwBackendKind, HwDeviceDescriptor, HwDriverError, HwDuplexMode,
        HwOptions, HwSampleFormat,
    },
    traits::{HwCallbackMeta, HwDriver, HwRenderCallback},
};
use crate::{
    dsp::simd::convert::{
        convert_f32_to_i16, convert_f32_to_i32, convert_i16_to_f32, convert_i32_to_f32,
    },
    engine::rt_os::{
        RtThreadConfig, ScopedAudioHotLoopGuard, lock_audio_process_memory,
        promote_current_audio_thread_with_outcome,
    },
    logging::{debug, error, warn},
};

/// Standard sample rates checked during CPAL device capability enumeration.
const CPAL_ENUMERATION_RATES_HZ: [u32; 5] = [44_100, 48_000, 88_200, 96_000, 192_000];
/// Capacity in `f32` samples of the lock-free SPSC full-duplex capture ring.
const CPAL_DUPLEX_RING_SAMPLES: usize = 65_536;
/// Stack chunk size for zero-allocation SIMD `u16` <-> `f32` conversion.
const U16_SIMD_CHUNK_SAMPLES: usize = 256;
/// Midpoint XOR mask converting between unsigned 16-bit PCM (`32_768` zero) and signed `i16`.
const U16_SIGN_FLIP_MASK: u16 = 0x8000;
/// Silence sample value for unsigned 16-bit PCM (`32_768`).
const U16_SILENCE_SAMPLE: u16 = 0x8000;
/// Default label for OS default output device errors.
const DEFAULT_OUTPUT_LABEL: &str = "default";
/// Direction label for output errors.
const DIR_OUTPUT: &str = "output";
/// Direction label for input errors.
const DIR_INPUT: &str = "input";

/// Preference-ordered CPAL sample formats supported by SIMD converters.
const FORMAT_PREFERENCE_ORDER: [cpal::SampleFormat; 4] = [
    cpal::SampleFormat::F32,
    cpal::SampleFormat::I32,
    cpal::SampleFormat::I16,
    cpal::SampleFormat::U16,
];

/// Maps a supported [`cpal::SampleFormat`] into [`HwSampleFormat`].
#[inline]
#[must_use]
pub const fn cpal_format_to_hw(format: cpal::SampleFormat) -> Option<HwSampleFormat> {
    match format {
        cpal::SampleFormat::F32 => Some(HwSampleFormat::F32),
        cpal::SampleFormat::I32 => Some(HwSampleFormat::I32),
        cpal::SampleFormat::I16 => Some(HwSampleFormat::I16),
        cpal::SampleFormat::U16 => Some(HwSampleFormat::U16),
        _ => None,
    }
}

/// Selects the highest-fidelity supported [`HwSampleFormat`] from `available` using the
/// preference order `F32 -> I32 -> I16 -> U16`.
#[must_use]
pub fn negotiate_cpal_sample_format(available: &[cpal::SampleFormat]) -> Option<HwSampleFormat> {
    for preferred in FORMAT_PREFERENCE_ORDER {
        if available.contains(&preferred) {
            return cpal_format_to_hw(preferred);
        }
    }
    None
}

/// Encodes normalized `f32` samples into signed 16-bit PCM via Wave 1B SIMD kernels.
#[inline]
pub fn encode_f32_to_cpal_i16(src: &[f32], dst: &mut [i16]) {
    convert_f32_to_i16(src, dst);
}

/// Decodes signed 16-bit PCM samples into normalized `f32` via Wave 1B SIMD kernels.
#[inline]
pub fn decode_cpal_i16_to_f32(src: &[i16], dst: &mut [f32]) {
    convert_i16_to_f32(src, dst);
}

/// Encodes normalized `f32` samples into signed 32-bit PCM via Wave 1B SIMD kernels.
#[inline]
pub fn encode_f32_to_cpal_i32(src: &[f32], dst: &mut [i32]) {
    convert_f32_to_i32(src, dst);
}

/// Decodes signed 32-bit PCM samples into normalized `f32` via Wave 1B SIMD kernels.
#[inline]
pub fn decode_cpal_i32_to_f32(src: &[i32], dst: &mut [f32]) {
    convert_i32_to_f32(src, dst);
}

/// Encodes normalized `f32` samples into unsigned 16-bit PCM (`32_768` zero origin) using
/// stack-chunked Wave 1B SIMD conversion with zero heap allocations.
#[inline]
pub fn encode_f32_to_cpal_u16(src: &[f32], dst: &mut [u16]) {
    let n = src.len().min(dst.len());
    let mut scratch = [0_i16; U16_SIMD_CHUNK_SAMPLES];
    let mut offset = 0usize;
    while offset < n {
        let chunk = (n - offset).min(U16_SIMD_CHUNK_SAMPLES);
        convert_f32_to_i16(&src[offset..offset + chunk], &mut scratch[..chunk]);
        for i in 0..chunk {
            dst[offset + i] = (scratch[i] as u16) ^ U16_SIGN_FLIP_MASK;
        }
        offset += chunk;
    }
}

/// Decodes unsigned 16-bit PCM samples (`32_768` zero origin) into normalized `f32` using
/// stack-chunked Wave 1B SIMD conversion with zero heap allocations.
#[inline]
pub fn decode_cpal_u16_to_f32(src: &[u16], dst: &mut [f32]) {
    let n = src.len().min(dst.len());
    let mut scratch = [0_i16; U16_SIMD_CHUNK_SAMPLES];
    let mut offset = 0usize;
    while offset < n {
        let chunk = (n - offset).min(U16_SIMD_CHUNK_SAMPLES);
        for i in 0..chunk {
            scratch[i] = (src[offset + i] ^ U16_SIGN_FLIP_MASK) as i16;
        }
        convert_i16_to_f32(&scratch[..chunk], &mut dst[offset..offset + chunk]);
        offset += chunk;
    }
}

/// Enumerates audio devices discovered by the default CPAL host.
///
/// On platforms such as Android `AAudio` where `default_output_device()` / `default_input_device()`
/// return a synthetic system-routed device (`"default"`) distinct from physical `AudioDeviceInfo`
/// entries returned by `host.devices()`, synthesizes explicit default descriptors so callers always
/// observe `is_default_output` / `is_default_input` accurately.
#[must_use]
pub fn enumerate_cpal_devices() -> Vec<HwDeviceDescriptor> {
    let host = cpal::default_host();
    let default_in_dev = host.default_input_device();
    let default_out_dev = host.default_output_device();
    let default_in = default_in_dev.as_ref().and_then(query_device_ref_name);
    let default_out = default_out_dev.as_ref().and_then(query_device_ref_name);
    let mut out = Vec::new();
    match host.devices() {
        Ok(iter) => {
            for device in iter {
                if let Some(desc) = build_cpal_device_descriptor(
                    &device,
                    default_in.as_deref(),
                    default_out.as_deref(),
                ) {
                    out.push(desc);
                }
            }
        }
        Err(err) => {
            debug!("CPAL device enumeration unavailable: {err}");
        }
    }

    if let (Some(def_out_dev), Some(def_out_name)) = (&default_out_dev, default_out.as_deref())
        && !out.iter().any(|d| d.is_default_output)
        && let Some(mut desc) =
            build_cpal_device_descriptor(def_out_dev, default_in.as_deref(), Some(def_out_name))
    {
        desc.is_default_output = true;
        out.insert(0, desc);
    }
    if let (Some(def_in_dev), Some(def_in_name)) = (&default_in_dev, default_in.as_deref())
        && !out.iter().any(|d| d.is_default_input)
        && let Some(mut desc) =
            build_cpal_device_descriptor(def_in_dev, Some(def_in_name), default_out.as_deref())
    {
        desc.is_default_input = true;
        out.push(desc);
    }
    out
}

fn build_cpal_device_descriptor(
    device: &cpal::Device,
    default_in: Option<&str>,
    default_out: Option<&str>,
) -> Option<HwDeviceDescriptor> {
    let name = query_device_ref_name(device)?;
    let (max_out_ch, mut rates, mut formats) = inspect_supported_output(device, &name);
    let max_in_ch = inspect_supported_input_channels(device, &name);
    if rates.is_empty() {
        rates.push(super::options::DEFAULT_HW_SAMPLE_RATE_HZ);
    }
    let preferred_format = negotiate_cpal_sample_format(&formats).unwrap_or(HwSampleFormat::F32);
    formats.clear();
    Some(HwDeviceDescriptor {
        id: name.clone(),
        is_default_input: default_in == Some(name.as_str()),
        is_default_output: default_out == Some(name.as_str()),
        name,
        backend: HwBackendKind::Cpal,
        max_input_channels: max_in_ch,
        max_output_channels: max_out_ch,
        supported_sample_rates_hz: rates,
        preferred_format,
    })
}

fn query_device_ref_name(device: &cpal::Device) -> Option<String> {
    match device.description() {
        Ok(desc) => Some(desc.name().to_string()),
        Err(err) => {
            debug!("Failed to query CPAL device description: {err}");
            None
        }
    }
}

fn inspect_supported_output(
    device: &cpal::Device,
    name: &str,
) -> (u16, Vec<u32>, Vec<cpal::SampleFormat>) {
    let mut max_ch = 0_u16;
    let mut rates = Vec::new();
    let mut formats = Vec::new();
    match device.supported_output_configs() {
        Ok(configs) => {
            for cfg in configs {
                max_ch = max_ch.max(cfg.channels());
                let (min_r, max_r) = (cfg.min_sample_rate(), cfg.max_sample_rate());
                for rate in CPAL_ENUMERATION_RATES_HZ {
                    if rate >= min_r && rate <= max_r && !rates.contains(&rate) {
                        rates.push(rate);
                    }
                }
                let fmt = cfg.sample_format();
                if !formats.contains(&fmt) {
                    formats.push(fmt);
                }
            }
        }
        Err(err) => debug!("No CPAL output configs for '{name}': {err}"),
    }
    (max_ch, rates, formats)
}

fn inspect_supported_input_channels(device: &cpal::Device, name: &str) -> u16 {
    let mut max_ch = 0_u16;
    match device.supported_input_configs() {
        Ok(configs) => {
            for cfg in configs {
                max_ch = max_ch.max(cfg.channels());
            }
        }
        Err(err) => debug!("No CPAL input configs for '{name}': {err}"),
    }
    max_ch
}

#[derive(Debug, Clone)]
struct NegotiatedCpalConfig {
    stream_config: cpal::StreamConfig,
    sample_format: HwSampleFormat,
}

fn find_cpal_output_device(
    host: &cpal::Host,
    requested: Option<&str>,
) -> Result<cpal::Device, HwDriverError> {
    match requested {
        Some(name) => {
            if let Some(def_dev) = host.default_output_device()
                && (name == DEFAULT_OUTPUT_LABEL
                    || query_device_ref_name(&def_dev).as_deref() == Some(name))
            {
                return Ok(def_dev);
            }
            let devices = host
                .output_devices()
                .map_err(|err| HwDriverError::StreamOpenFailed {
                    backend: HwBackendKind::Cpal,
                    detail: format!("output_devices failed: {err}"),
                })?;
            for dev in devices {
                match dev.description() {
                    Ok(desc) if desc.name() == name => return Ok(dev),
                    Ok(_) => {}
                    Err(err) => debug!("Failed to query CPAL output device description: {err}"),
                }
            }
            Err(HwDriverError::DeviceNotFound {
                direction: DIR_OUTPUT,
                name: name.to_string(),
            })
        }
        None => host
            .default_output_device()
            .ok_or_else(|| HwDriverError::DeviceNotFound {
                direction: DIR_OUTPUT,
                name: String::from(DEFAULT_OUTPUT_LABEL),
            }),
    }
}

fn find_cpal_input_device(
    host: &cpal::Host,
    requested: Option<&str>,
) -> Result<Option<cpal::Device>, HwDriverError> {
    match requested {
        Some(name) => {
            if let Some(def_dev) = host.default_input_device()
                && (name == DEFAULT_OUTPUT_LABEL
                    || query_device_ref_name(&def_dev).as_deref() == Some(name))
            {
                return Ok(Some(def_dev));
            }
            let devices = host
                .input_devices()
                .map_err(|err| HwDriverError::StreamOpenFailed {
                    backend: HwBackendKind::Cpal,
                    detail: format!("input_devices failed: {err}"),
                })?;
            for dev in devices {
                match dev.description() {
                    Ok(desc) if desc.name() == name => return Ok(Some(dev)),
                    Ok(_) => {}
                    Err(err) => debug!("Failed to query CPAL input device description: {err}"),
                }
            }
            Err(HwDriverError::DeviceNotFound {
                direction: DIR_INPUT,
                name: name.to_string(),
            })
        }
        None => Ok(host.default_input_device()),
    }
}

fn choose_buffer_size(
    supported: &cpal::SupportedBufferSize,
    requested_period: u32,
) -> cpal::BufferSize {
    match *supported {
        cpal::SupportedBufferSize::Range { min, max } => {
            cpal::BufferSize::Fixed(requested_period.clamp(min, max))
        }
        cpal::SupportedBufferSize::Unknown => cpal::BufferSize::Default,
    }
}

const fn format_rank(fmt: HwSampleFormat) -> u8 {
    match fmt {
        HwSampleFormat::F32 => 0,
        HwSampleFormat::I32 => 1,
        HwSampleFormat::I24Packed => 2,
        HwSampleFormat::I16 => 3,
        HwSampleFormat::U16 => 4,
    }
}

fn negotiate_from_ranges<I>(
    ranges: I,
    requested_rate: u32,
    requested_channels: u16,
    requested_period: u32,
) -> Option<NegotiatedCpalConfig>
where
    I: Iterator<Item = cpal::SupportedStreamConfigRange>,
{
    let mut best: Option<(u8, u16, u32, NegotiatedCpalConfig)> = None;
    for range in ranges {
        let Some(hw_fmt) = cpal_format_to_hw(range.sample_format()) else {
            continue;
        };
        let clamped_rate = requested_rate.clamp(range.min_sample_rate(), range.max_sample_rate());
        let rate_diff = clamped_rate.abs_diff(requested_rate);
        let ch_diff = range.channels().abs_diff(requested_channels);
        let fmt_rank = format_rank(hw_fmt);
        let candidate = NegotiatedCpalConfig {
            stream_config: cpal::StreamConfig {
                channels: range.channels(),
                sample_rate: clamped_rate,
                buffer_size: choose_buffer_size(range.buffer_size(), requested_period),
            },
            sample_format: hw_fmt,
        };
        let is_better = match &best {
            None => true,
            Some((best_rank, best_ch, best_rate, _)) => {
                (fmt_rank, ch_diff, rate_diff) < (*best_rank, *best_ch, *best_rate)
            }
        };
        if is_better {
            best = Some((fmt_rank, ch_diff, rate_diff, candidate));
        }
    }
    best.map(|(_, _, _, cfg)| cfg)
}

fn negotiate_output_config(
    device: &cpal::Device,
    options: &HwOptions,
) -> Result<NegotiatedCpalConfig, HwDriverError> {
    let dev_name =
        query_device_ref_name(device).unwrap_or_else(|| String::from(DEFAULT_OUTPUT_LABEL));
    match device.supported_output_configs() {
        Ok(ranges) => {
            if let Some(cfg) = negotiate_from_ranges(
                ranges,
                options.sample_rate_hz,
                options.output_channels,
                options.period_frames,
            ) {
                return Ok(cfg);
            }
        }
        Err(err) => debug!("supported_output_configs failed for '{dev_name}': {err}"),
    }
    let default_cfg =
        device
            .default_output_config()
            .map_err(|err| HwDriverError::StreamOpenFailed {
                backend: HwBackendKind::Cpal,
                detail: format!("default_output_config failed for '{dev_name}': {err}"),
            })?;
    let hw_fmt = cpal_format_to_hw(default_cfg.sample_format()).ok_or_else(|| {
        HwDriverError::UnsupportedSampleFormat {
            device: dev_name,
            detail: format!("unsupported CPAL format {:?}", default_cfg.sample_format()),
        }
    })?;
    Ok(NegotiatedCpalConfig {
        stream_config: cpal::StreamConfig {
            channels: default_cfg.channels(),
            sample_rate: default_cfg.sample_rate(),
            buffer_size: choose_buffer_size(default_cfg.buffer_size(), options.period_frames),
        },
        sample_format: hw_fmt,
    })
}

fn negotiate_input_config(
    device: &cpal::Device,
    target_rate: u32,
    requested_channels: u16,
    requested_period: u32,
) -> Option<NegotiatedCpalConfig> {
    match device.supported_input_configs() {
        Ok(ranges) => {
            if let Some(cfg) =
                negotiate_from_ranges(ranges, target_rate, requested_channels, requested_period)
            {
                return Some(cfg);
            }
        }
        Err(err) => debug!("supported_input_configs failed: {err}"),
    }
    match device.default_input_config() {
        Ok(default_cfg) => {
            cpal_format_to_hw(default_cfg.sample_format()).map(|hw_fmt| NegotiatedCpalConfig {
                stream_config: cpal::StreamConfig {
                    channels: default_cfg.channels(),
                    sample_rate: default_cfg.sample_rate(),
                    buffer_size: choose_buffer_size(default_cfg.buffer_size(), requested_period),
                },
                sample_format: hw_fmt,
            })
        }
        Err(err) => {
            debug!("default_input_config unavailable: {err}");
            None
        }
    }
}

fn push_ring_lock_free(producer: &mut rtrb::Producer<f32>, samples: &[f32], xruns: &AtomicU64) {
    if samples.is_empty() {
        return;
    }
    let to_write = samples.len().min(producer.slots());
    if to_write < samples.len() {
        xruns.fetch_add(1, Ordering::Relaxed);
    }
    if to_write == 0 {
        return;
    }
    match producer.write_chunk(to_write) {
        Ok(mut chunk) => {
            let (first, second) = chunk.as_mut_slices();
            let first_len = first.len();
            if first_len >= to_write {
                first[..to_write].copy_from_slice(&samples[..to_write]);
            } else {
                first.copy_from_slice(&samples[..first_len]);
                second[..to_write - first_len].copy_from_slice(&samples[first_len..to_write]);
            }
            chunk.commit_all();
        }
        Err(err) => {
            debug!("CPAL duplex ring write_chunk skipped: {err}");
            xruns.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn pop_ring_into_scratch(consumer: &mut rtrb::Consumer<f32>, dst: &mut [f32]) -> bool {
    let avail = consumer.slots();
    if avail == 0 || dst.is_empty() {
        return false;
    }
    let to_read = avail.min(dst.len());
    match consumer.read_chunk(to_read) {
        Ok(chunk) => {
            let (first, second) = chunk.as_slices();
            let first_len = first.len();
            if first_len >= to_read {
                dst[..to_read].copy_from_slice(&first[..to_read]);
            } else {
                dst[..first_len].copy_from_slice(first);
                dst[first_len..to_read].copy_from_slice(&second[..to_read - first_len]);
            }
            chunk.commit_all();
            if to_read < dst.len() {
                dst[to_read..].fill(0.0);
            }
            true
        }
        Err(err) => {
            debug!("CPAL duplex ring read_chunk skipped: {err}");
            false
        }
    }
}

struct OutputCallbackState<F: HwRenderCallback> {
    callback: F,
    input_rx: Option<rtrb::Consumer<f32>>,
    input_scratch: Vec<f32>,
    output_scratch: Vec<f32>,
    sample_rate_hz: u32,
    period_frames: u32,
    input_channels: usize,
    output_channels: usize,
    cycle_index: u64,
    xrun_count: Arc<AtomicU64>,
    stop_requested: Arc<AtomicBool>,
    rt_promoted: AtomicBool,
}

impl<F: HwRenderCallback> OutputCallbackState<F> {
    fn promote_once(&self) {
        if !self.rt_promoted.swap(true, Ordering::AcqRel) {
            let rt_cfg = RtThreadConfig::for_audio_buffer(self.sample_rate_hz, self.period_frames);
            let outcome = promote_current_audio_thread_with_outcome(&rt_cfg);
            if let Some(diag) = outcome.diagnostic {
                debug!("CPAL output callback RT promotion note: {diag}");
            }
        }
    }

    fn render_f32_slice(&mut self, out: &mut [f32]) {
        self.promote_once();
        let _denormal = ScopedAudioHotLoopGuard::new();
        if self.stop_requested.load(Ordering::Acquire) {
            out.fill(0.0);
            return;
        }
        let out_ch = self.output_channels.max(1);
        let frames = out.len() / out_ch;
        let in_ch = self.input_channels;
        let input_slice = if in_ch > 0 {
            let needed = (frames * in_ch).min(self.input_scratch.len());
            if let Some(rx) = self.input_rx.as_mut() {
                if pop_ring_into_scratch(rx, &mut self.input_scratch[..needed]) {
                    Some(&self.input_scratch[..needed])
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let meta = HwCallbackMeta {
            frames,
            sample_rate_hz: self.sample_rate_hz,
            input_channels: in_ch,
            output_channels: out_ch,
            cycle_index: self.cycle_index,
            xrun_count: self.xrun_count.load(Ordering::Relaxed),
        };
        (self.callback)(out, input_slice, meta);
        self.cycle_index = self.cycle_index.saturating_add(1);
    }

    fn render_encoded<T: Copy>(
        &mut self,
        hw_out: &mut [T],
        silence: T,
        encode: fn(&[f32], &mut [T]),
    ) {
        self.promote_once();
        let _denormal = ScopedAudioHotLoopGuard::new();
        if self.stop_requested.load(Ordering::Acquire) {
            hw_out.fill(silence);
            return;
        }
        let out_ch = self.output_channels.max(1);
        let in_ch = self.input_channels;
        let max_chunk_samples = (self.output_scratch.len() / out_ch).max(1) * out_ch;
        let mut offset = 0usize;
        while offset < hw_out.len() {
            let chunk = (hw_out.len() - offset).min(max_chunk_samples);
            let scratch_len = chunk.min(self.output_scratch.len());
            let frames = scratch_len / out_ch;
            let input_slice = if in_ch > 0 {
                let needed = (frames * in_ch).min(self.input_scratch.len());
                if let Some(rx) = self.input_rx.as_mut() {
                    if pop_ring_into_scratch(rx, &mut self.input_scratch[..needed]) {
                        Some(&self.input_scratch[..needed])
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            self.output_scratch[..scratch_len].fill(0.0);
            let meta = HwCallbackMeta {
                frames,
                sample_rate_hz: self.sample_rate_hz,
                input_channels: in_ch,
                output_channels: out_ch,
                cycle_index: self.cycle_index,
                xrun_count: self.xrun_count.load(Ordering::Relaxed),
            };
            (self.callback)(&mut self.output_scratch[..scratch_len], input_slice, meta);
            self.cycle_index = self.cycle_index.saturating_add(1);
            encode(
                &self.output_scratch[..scratch_len],
                &mut hw_out[offset..offset + scratch_len],
            );
            offset += scratch_len;
        }
    }
}

fn build_cpal_input_stream(
    device: &cpal::Device,
    cfg: &NegotiatedCpalConfig,
    mut tx: rtrb::Producer<f32>,
    xruns: Arc<AtomicU64>,
    stop_requested: Arc<AtomicBool>,
    period_frames: u32,
) -> Result<cpal::Stream, HwDriverError> {
    let err_xruns = Arc::clone(&xruns);
    let err_cb = move |err: cpal::Error| {
        err_xruns.fetch_add(1, Ordering::Relaxed);
        warn!("CPAL input stream error: {err}");
    };
    let scratch_len = (period_frames as usize * usize::from(cfg.stream_config.channels)).max(512);
    let rt_promoted = AtomicBool::new(false);
    let sr = cfg.stream_config.sample_rate;

    let stream = match cfg.sample_format {
        HwSampleFormat::F32 => device.build_input_stream(
            cfg.stream_config,
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                promote_input_once(&rt_promoted, sr, period_frames);
                if !stop_requested.load(Ordering::Acquire) {
                    push_ring_lock_free(&mut tx, data, &xruns);
                }
            },
            err_cb,
            None,
        ),
        HwSampleFormat::I16 => {
            let mut f32_buf = vec![0.0_f32; scratch_len];
            device.build_input_stream(
                cfg.stream_config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    promote_input_once(&rt_promoted, sr, period_frames);
                    if !stop_requested.load(Ordering::Acquire) {
                        decode_and_push_chunks(
                            data,
                            &mut f32_buf,
                            decode_cpal_i16_to_f32,
                            &mut tx,
                            &xruns,
                        );
                    }
                },
                err_cb,
                None,
            )
        }
        HwSampleFormat::I32 => {
            let mut f32_buf = vec![0.0_f32; scratch_len];
            device.build_input_stream(
                cfg.stream_config,
                move |data: &[i32], _: &cpal::InputCallbackInfo| {
                    promote_input_once(&rt_promoted, sr, period_frames);
                    if !stop_requested.load(Ordering::Acquire) {
                        decode_and_push_chunks(
                            data,
                            &mut f32_buf,
                            decode_cpal_i32_to_f32,
                            &mut tx,
                            &xruns,
                        );
                    }
                },
                err_cb,
                None,
            )
        }
        HwSampleFormat::U16 => {
            let mut f32_buf = vec![0.0_f32; scratch_len];
            device.build_input_stream(
                cfg.stream_config,
                move |data: &[u16], _: &cpal::InputCallbackInfo| {
                    promote_input_once(&rt_promoted, sr, period_frames);
                    if !stop_requested.load(Ordering::Acquire) {
                        decode_and_push_chunks(
                            data,
                            &mut f32_buf,
                            decode_cpal_u16_to_f32,
                            &mut tx,
                            &xruns,
                        );
                    }
                },
                err_cb,
                None,
            )
        }
        HwSampleFormat::I24Packed => {
            return Err(HwDriverError::UnsupportedSampleFormat {
                device: String::from(DIR_INPUT),
                detail: String::from("CPAL does not expose raw packed I24 buffers"),
            });
        }
    };

    stream.map_err(|err| HwDriverError::StreamOpenFailed {
        backend: HwBackendKind::Cpal,
        detail: format!("build_input_stream failed: {err}"),
    })
}

fn promote_input_once(flag: &AtomicBool, sample_rate_hz: u32, period_frames: u32) {
    if !flag.swap(true, Ordering::AcqRel) {
        let rt_cfg = RtThreadConfig::for_audio_buffer(sample_rate_hz, period_frames);
        let outcome = promote_current_audio_thread_with_outcome(&rt_cfg);
        if let Some(diag) = outcome.diagnostic {
            debug!("CPAL input callback RT promotion note: {diag}");
        }
    }
}

fn decode_and_push_chunks<T>(
    data: &[T],
    f32_buf: &mut [f32],
    decode: fn(&[T], &mut [f32]),
    tx: &mut rtrb::Producer<f32>,
    xruns: &AtomicU64,
) {
    let mut offset = 0usize;
    while offset < data.len() {
        let chunk = (data.len() - offset).min(f32_buf.len());
        decode(&data[offset..offset + chunk], &mut f32_buf[..chunk]);
        push_ring_lock_free(tx, &f32_buf[..chunk], xruns);
        offset += chunk;
    }
}

fn build_cpal_output_stream<F: HwRenderCallback>(
    device: &cpal::Device,
    cfg: &NegotiatedCpalConfig,
    mut state: OutputCallbackState<F>,
    xruns: Arc<AtomicU64>,
) -> Result<cpal::Stream, HwDriverError> {
    let err_cb = move |err: cpal::Error| {
        xruns.fetch_add(1, Ordering::Relaxed);
        error!("CPAL output stream error: {err}");
    };

    let stream = match cfg.sample_format {
        HwSampleFormat::F32 => device.build_output_stream(
            cfg.stream_config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                state.render_f32_slice(data);
            },
            err_cb,
            None,
        ),
        HwSampleFormat::I16 => device.build_output_stream(
            cfg.stream_config,
            move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                state.render_encoded(data, 0_i16, encode_f32_to_cpal_i16);
            },
            err_cb,
            None,
        ),
        HwSampleFormat::I32 => device.build_output_stream(
            cfg.stream_config,
            move |data: &mut [i32], _: &cpal::OutputCallbackInfo| {
                state.render_encoded(data, 0_i32, encode_f32_to_cpal_i32);
            },
            err_cb,
            None,
        ),
        HwSampleFormat::U16 => device.build_output_stream(
            cfg.stream_config,
            move |data: &mut [u16], _: &cpal::OutputCallbackInfo| {
                state.render_encoded(data, U16_SILENCE_SAMPLE, encode_f32_to_cpal_u16);
            },
            err_cb,
            None,
        ),
        HwSampleFormat::I24Packed => {
            return Err(HwDriverError::UnsupportedSampleFormat {
                device: String::from(DIR_OUTPUT),
                detail: String::from("CPAL does not expose raw packed I24 buffers"),
            });
        }
    };

    stream.map_err(|err| HwDriverError::StreamOpenFailed {
        backend: HwBackendKind::Cpal,
        detail: format!("build_output_stream failed: {err}"),
    })
}

/// Format-negotiating cross-platform CPAL hardware audio driver.
pub struct CpalHwDriver {
    output_stream: Option<cpal::Stream>,
    input_stream: Option<cpal::Stream>,
    sample_rate_hz: u32,
    period_frames: u32,
    nperiods: u32,
    input_channels: u16,
    output_channels: u16,
    duplex_mode: HwDuplexMode,
    negotiated_output_format: HwSampleFormat,
    calibrated_input_latency_frames: u32,
    calibrated_output_latency_frames: u32,
    xrun_count: Arc<AtomicU64>,
    stop_requested: Arc<AtomicBool>,
}

impl core::fmt::Debug for CpalHwDriver {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CpalHwDriver")
            .field("sample_rate_hz", &self.sample_rate_hz)
            .field("period_frames", &self.period_frames)
            .field("input_channels", &self.input_channels)
            .field("output_channels", &self.output_channels)
            .field("negotiated_output_format", &self.negotiated_output_format)
            .field("xrun_count", &self.xrun_count.load(Ordering::Relaxed))
            .field("stopped", &self.stop_requested.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl CpalHwDriver {
    /// Opens and starts a format-negotiating CPAL hardware stream.
    ///
    /// # Errors
    /// Returns [`HwDriverError`] if the requested device is unavailable, no compatible PCM
    /// format can be negotiated, or the OS audio stream fails to build or start.
    pub fn open<F: HwRenderCallback>(
        options: &HwOptions,
        callback: F,
    ) -> Result<Self, HwDriverError> {
        let valid = options.validated();
        if let Err(err) = lock_audio_process_memory() {
            debug!("CPAL pre-stream memory lock unavailable: {err}");
        }
        let host = cpal::default_host();
        let output_device = find_cpal_output_device(&host, valid.output_device.as_deref())?;
        let out_cfg = negotiate_output_config(&output_device, &valid)?;

        let actual_sr = out_cfg.stream_config.sample_rate;
        let actual_out_ch = out_cfg.stream_config.channels.max(1);
        let actual_period = match out_cfg.stream_config.buffer_size {
            cpal::BufferSize::Fixed(frames) => frames.max(1),
            cpal::BufferSize::Default => valid.period_frames,
        };

        let xrun_count = Arc::new(AtomicU64::new(0));
        let stop_requested = Arc::new(AtomicBool::new(false));

        let input_plan = if valid.duplex_mode.has_input() {
            match find_cpal_input_device(&host, valid.input_device.as_deref())? {
                Some(in_dev) => negotiate_input_config(
                    &in_dev,
                    actual_sr,
                    valid.input_channels.max(DEFAULT_HW_CHANNELS),
                    actual_period,
                )
                .map(|in_cfg| (in_dev, in_cfg)),
                None => None,
            }
        } else {
            None
        };

        let (input_tx, input_rx, planned_in_ch) = if let Some((_, ref in_cfg)) = input_plan {
            let (tx, rx) = rtrb::RingBuffer::new(CPAL_DUPLEX_RING_SAMPLES);
            (Some(tx), Some(rx), in_cfg.stream_config.channels)
        } else {
            (None, None, 0)
        };

        let scratch_frames =
            (actual_period as usize).max(super::options::MAX_HW_PERIOD_FRAMES as usize);
        let state = OutputCallbackState {
            callback,
            input_rx,
            input_scratch: vec![0.0_f32; scratch_frames * usize::from(planned_in_ch)],
            output_scratch: vec![0.0_f32; scratch_frames * usize::from(actual_out_ch)],
            sample_rate_hz: actual_sr,
            period_frames: actual_period,
            input_channels: usize::from(planned_in_ch),
            output_channels: usize::from(actual_out_ch),
            cycle_index: 0,
            xrun_count: Arc::clone(&xrun_count),
            stop_requested: Arc::clone(&stop_requested),
            rt_promoted: AtomicBool::new(false),
        };

        let output_stream =
            build_cpal_output_stream(&output_device, &out_cfg, state, Arc::clone(&xrun_count))?;
        output_stream
            .play()
            .map_err(|err| HwDriverError::StreamStartFailed {
                backend: HwBackendKind::Cpal,
                detail: format!("output_stream.play failed: {err}"),
            })?;

        let active_input = match (input_plan, input_tx) {
            (Some((in_dev, in_cfg)), Some(tx)) => match build_cpal_input_stream(
                &in_dev,
                &in_cfg,
                tx,
                Arc::clone(&xrun_count),
                Arc::clone(&stop_requested),
                actual_period,
            ) {
                Ok(in_stream) => match in_stream.play() {
                    Ok(()) => Some(in_stream),
                    Err(err) => {
                        warn!("CPAL input_stream.play failed ({err}); continuing output-only");
                        None
                    }
                },
                Err(err) => {
                    warn!("CPAL input stream open failed ({err}); continuing output-only");
                    None
                }
            },
            _ => None,
        };
        let effective_in_ch = if active_input.is_some() {
            planned_in_ch
        } else {
            0
        };
        let effective_duplex = if active_input.is_some() {
            HwDuplexMode::FullDuplex
        } else {
            HwDuplexMode::OutputOnly
        };

        Ok(Self {
            output_stream: Some(output_stream),
            input_stream: active_input,
            sample_rate_hz: actual_sr,
            period_frames: actual_period,
            nperiods: valid.nperiods,
            input_channels: effective_in_ch,
            output_channels: actual_out_ch,
            duplex_mode: effective_duplex,
            negotiated_output_format: out_cfg.sample_format,
            calibrated_input_latency_frames: valid.calibrated_input_latency_frames,
            calibrated_output_latency_frames: valid.calibrated_output_latency_frames,
            xrun_count,
            stop_requested,
        })
    }

    /// Returns the hardware sample format negotiated for the active CPAL output stream.
    #[must_use]
    pub const fn negotiated_output_format(&self) -> HwSampleFormat {
        self.negotiated_output_format
    }
}

impl HwDriver for CpalHwDriver {
    fn backend_kind(&self) -> HwBackendKind {
        HwBackendKind::Cpal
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
        if let Some(in_stream) = self.input_stream.take() {
            if let Err(err) = in_stream.pause() {
                warn!("Failed to pause CPAL input stream on stop: {err}");
            }
            drop(in_stream);
        }
        if let Some(out_stream) = self.output_stream.take() {
            if let Err(err) = out_stream.pause() {
                warn!("Failed to pause CPAL output stream on stop: {err}");
            }
            drop(out_stream);
        }
    }
}

impl Drop for CpalHwDriver {
    fn drop(&mut self) {
        self.stop();
    }
}
