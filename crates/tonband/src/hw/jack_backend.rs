//! Native Unix JACK `AsyncClient` planar audio [`HwDriver`].
//!
//! Registers planar `in_1..in_N` and `out_1..out_M` ports, tracks xruns and sample rate,
//! packs/unpacks stereo with SIMD kernels, and deactivates cleanly on stop.

use alloc::{format, string::String, sync::Arc, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use jack::{
    AsyncClient, AudioIn, AudioOut, Client, ClientOptions, Control, NotificationHandler, Port,
    ProcessHandler, ProcessScope,
};

use super::{
    latency::{HwLatencyEstimate, compute_hw_latency_estimate},
    options::{HwBackendKind, HwDriverError, HwDuplexMode, HwOptions},
    traits::{HwCallbackMeta, HwDriver, HwRenderCallback},
};
use crate::{
    dsp::simd::convert::{deinterleave_stereo, interleave_stereo},
    engine::rt_os::ScopedAudioHotLoopGuard,
    logging::warn,
};

const DEFAULT_JACK_CLIENT_NAME: &str = "tona";
const STEREO_CHANNEL_COUNT: usize = 2;

/// Packs `planar` input port slices (`channels` x `frames`) into `interleaved_out`
/// (`frames * channels`) using Wave 1B SIMD interleaving for stereo streams.
pub fn pack_planar_inputs(planar: &[&[f32]], frames: usize, interleaved_out: &mut [f32]) {
    let channels = planar.len();
    if channels == 0 || frames == 0 {
        return;
    }
    let total = (frames * channels).min(interleaved_out.len());
    let safe_frames = total / channels;
    if channels == STEREO_CHANNEL_COUNT
        && planar[0].len() >= safe_frames
        && planar[1].len() >= safe_frames
    {
        interleave_stereo(
            &planar[0][..safe_frames],
            &planar[1][..safe_frames],
            &mut interleaved_out[..safe_frames * STEREO_CHANNEL_COUNT],
        );
        return;
    }
    for f in 0..safe_frames {
        let base = f * channels;
        for (c, chan) in planar.iter().enumerate() {
            interleaved_out[base + c] = chan.get(f).copied().unwrap_or(0.0);
        }
    }
}

/// Unpacks `interleaved_in` (`frames * channels`) into `planar_out` slices (`channels` x `frames`)
/// using Wave 1B SIMD deinterleaving for stereo streams.
pub fn unpack_interleaved_outputs(
    interleaved_in: &[f32],
    frames: usize,
    planar_out: &mut [&mut [f32]],
) {
    let channels = planar_out.len();
    if channels == 0 || frames == 0 {
        return;
    }
    let safe_frames = frames.min(interleaved_in.len() / channels);
    if channels == STEREO_CHANNEL_COUNT {
        let (left_part, right_part) = planar_out.split_at_mut(1);
        let l = &mut left_part[0];
        let r = &mut right_part[0];
        let simd_frames = safe_frames.min(l.len()).min(r.len());
        deinterleave_stereo(
            &interleaved_in[..simd_frames * STEREO_CHANNEL_COUNT],
            &mut l[..simd_frames],
            &mut r[..simd_frames],
        );
        if simd_frames < l.len() {
            l[simd_frames..].fill(0.0);
        }
        if simd_frames < r.len() {
            r[simd_frames..].fill(0.0);
        }
        return;
    }
    for (c, chan) in planar_out.iter_mut().enumerate() {
        let copy_frames = safe_frames.min(chan.len());
        for f in 0..copy_frames {
            chan[f] = interleaved_in[f * channels + c];
        }
        if copy_frames < chan.len() {
            chan[copy_frames..].fill(0.0);
        }
    }
}

struct JackNotifications {
    xrun_count: Arc<AtomicU64>,
    sample_rate_hz: Arc<AtomicU32>,
}

impl NotificationHandler for JackNotifications {
    fn sample_rate(&mut self, _: &Client, srate: jack::Frames) -> Control {
        self.sample_rate_hz.store(srate, Ordering::Relaxed);
        Control::Continue
    }

    fn xrun(&mut self, _: &Client) -> Control {
        self.xrun_count.fetch_add(1, Ordering::Relaxed);
        Control::Continue
    }
}

struct JackProcess<F: HwRenderCallback> {
    audio_in_ports: Vec<Port<AudioIn>>,
    audio_out_ports: Vec<Port<AudioOut>>,
    input_interleaved: Vec<f32>,
    output_interleaved: Vec<f32>,
    sample_rate_hz: Arc<AtomicU32>,
    period_frames: Arc<AtomicU32>,
    xrun_count: Arc<AtomicU64>,
    stop_requested: Arc<AtomicBool>,
    cycle_index: u64,
    callback: F,
}

impl<F: HwRenderCallback> ProcessHandler for JackProcess<F> {
    fn buffer_size(&mut self, _: &Client, size: jack::Frames) -> Control {
        let frames = size as usize;
        self.period_frames.store(size, Ordering::Relaxed);
        let needed_in = frames * self.audio_in_ports.len();
        if self.input_interleaved.len() < needed_in {
            self.input_interleaved.resize(needed_in, 0.0_f32);
        }
        let needed_out = frames * self.audio_out_ports.len();
        if self.output_interleaved.len() < needed_out {
            self.output_interleaved.resize(needed_out, 0.0_f32);
        }
        Control::Continue
    }

    fn process(&mut self, _: &Client, ps: &ProcessScope) -> Control {
        let _denormal = ScopedAudioHotLoopGuard::new();
        if self.stop_requested.load(Ordering::Acquire) {
            for port in &mut self.audio_out_ports {
                port.as_mut_slice(ps).fill(0.0);
            }
            return Control::Quit;
        }

        let frames = ps.n_frames() as usize;
        let in_ch = self.audio_in_ports.len();
        let out_ch = self.audio_out_ports.len();
        if frames == 0 || out_ch == 0 {
            return Control::Continue;
        }

        let out_total = frames * out_ch;
        let in_total = frames * in_ch;
        if out_total > self.output_interleaved.len() || in_total > self.input_interleaved.len() {
            for port in &mut self.audio_out_ports {
                port.as_mut_slice(ps).fill(0.0);
            }
            self.xrun_count.fetch_add(1, Ordering::Relaxed);
            return Control::Continue;
        }

        if in_ch == STEREO_CHANNEL_COUNT {
            let l = self.audio_in_ports[0].as_slice(ps);
            let r = self.audio_in_ports[1].as_slice(ps);
            pack_planar_inputs(&[l, r], frames, &mut self.input_interleaved[..in_total]);
        } else if in_ch > 0 {
            for f in 0..frames {
                let base = f * in_ch;
                for (c, port) in self.audio_in_ports.iter().enumerate() {
                    let slice = port.as_slice(ps);
                    self.input_interleaved[base + c] = slice.get(f).copied().unwrap_or(0.0);
                }
            }
        }

        self.output_interleaved[..out_total].fill(0.0);
        let meta = HwCallbackMeta {
            frames,
            sample_rate_hz: self.sample_rate_hz.load(Ordering::Relaxed),
            input_channels: in_ch,
            output_channels: out_ch,
            cycle_index: self.cycle_index,
            xrun_count: self.xrun_count.load(Ordering::Relaxed),
        };
        let input_opt = if in_ch > 0 {
            Some(&self.input_interleaved[..in_total])
        } else {
            None
        };
        (self.callback)(&mut self.output_interleaved[..out_total], input_opt, meta);
        self.cycle_index = self.cycle_index.saturating_add(1);

        if out_ch == STEREO_CHANNEL_COUNT {
            let (left_ports, right_ports) = self.audio_out_ports.split_at_mut(1);
            let l = left_ports[0].as_mut_slice(ps);
            let r = right_ports[0].as_mut_slice(ps);
            unpack_interleaved_outputs(&self.output_interleaved[..out_total], frames, &mut [l, r]);
        } else {
            for (c, port) in self.audio_out_ports.iter_mut().enumerate() {
                let dst = port.as_mut_slice(ps);
                let copy_frames = frames.min(dst.len());
                for (f, sample) in dst.iter_mut().enumerate().take(copy_frames) {
                    *sample = self.output_interleaved[f * out_ch + c];
                }
                if copy_frames < dst.len() {
                    dst[copy_frames..].fill(0.0);
                }
            }
        }
        Control::Continue
    }
}

/// Native Unix JACK `AsyncClient` planar hardware audio driver.
pub struct JackHwDriver<F: HwRenderCallback> {
    client: Option<AsyncClient<JackNotifications, JackProcess<F>>>,
    client_name: String,
    sample_rate_hz: Arc<AtomicU32>,
    period_frames: Arc<AtomicU32>,
    nperiods: u32,
    input_channels: u16,
    output_channels: u16,
    duplex_mode: HwDuplexMode,
    calibrated_input_latency_frames: u32,
    calibrated_output_latency_frames: u32,
    xrun_count: Arc<AtomicU64>,
    stop_requested: Arc<AtomicBool>,
}

impl<F: HwRenderCallback> core::fmt::Debug for JackHwDriver<F> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("JackHwDriver")
            .field("client_name", &self.client_name)
            .field(
                "sample_rate_hz",
                &self.sample_rate_hz.load(Ordering::Relaxed),
            )
            .field("period_frames", &self.period_frames.load(Ordering::Relaxed))
            .field("input_channels", &self.input_channels)
            .field("output_channels", &self.output_channels)
            .field("xrun_count", &self.xrun_count.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl<F: HwRenderCallback> JackHwDriver<F> {
    /// Connects to a running JACK server (`NO_START_SERVER`), registers planar audio ports,
    /// and activates an [`AsyncClient`].
    ///
    /// # Errors
    /// Returns [`HwDriverError`] if the JACK server is unreachable, port registration fails,
    /// or async client activation fails.
    pub fn open(options: &HwOptions, callback: F) -> Result<Self, HwDriverError> {
        let valid = options.validated();
        let requested_name = valid
            .output_device
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(DEFAULT_JACK_CLIENT_NAME);

        let (client, _status) = Client::new(requested_name, ClientOptions::NO_START_SERVER)
            .map_err(|err| HwDriverError::StreamOpenFailed {
                backend: HwBackendKind::Jack,
                detail: format!("JACK Client::new('{requested_name}') failed: {err}"),
            })?;

        let actual_name = String::from(client.name());
        let sr = client.sample_rate();
        let buf_size = client.buffer_size();
        let in_ch = if valid.duplex_mode.has_input() {
            valid.input_channels
        } else {
            0
        };
        let out_ch = valid.output_channels.max(1);

        let mut audio_in_ports = Vec::with_capacity(usize::from(in_ch));
        for idx in 0..in_ch {
            let port_name = format!("in_{}", idx + 1);
            let port = client
                .register_port(&port_name, AudioIn::default())
                .map_err(|err| HwDriverError::StreamOpenFailed {
                    backend: HwBackendKind::Jack,
                    detail: format!("JACK register_port('{port_name}') failed: {err}"),
                })?;
            audio_in_ports.push(port);
        }

        let mut audio_out_ports = Vec::with_capacity(usize::from(out_ch));
        for idx in 0..out_ch {
            let port_name = format!("out_{}", idx + 1);
            let port = client
                .register_port(&port_name, AudioOut::default())
                .map_err(|err| HwDriverError::StreamOpenFailed {
                    backend: HwBackendKind::Jack,
                    detail: format!("JACK register_port('{port_name}') failed: {err}"),
                })?;
            audio_out_ports.push(port);
        }

        let sample_rate_hz = Arc::new(AtomicU32::new(sr));
        let period_frames = Arc::new(AtomicU32::new(buf_size));
        let xrun_count = Arc::new(AtomicU64::new(0));
        let stop_requested = Arc::new(AtomicBool::new(false));

        let notifications = JackNotifications {
            xrun_count: Arc::clone(&xrun_count),
            sample_rate_hz: Arc::clone(&sample_rate_hz),
        };
        let process = JackProcess {
            audio_in_ports,
            audio_out_ports,
            input_interleaved: vec![0.0_f32; buf_size as usize * usize::from(in_ch)],
            output_interleaved: vec![0.0_f32; buf_size as usize * usize::from(out_ch)],
            sample_rate_hz: Arc::clone(&sample_rate_hz),
            period_frames: Arc::clone(&period_frames),
            xrun_count: Arc::clone(&xrun_count),
            stop_requested: Arc::clone(&stop_requested),
            cycle_index: 0,
            callback,
        };

        let active_client = client
            .activate_async(notifications, process)
            .map_err(|err| HwDriverError::StreamStartFailed {
                backend: HwBackendKind::Jack,
                detail: format!("JACK activate_async failed: {err}"),
            })?;

        Ok(Self {
            client: Some(active_client),
            client_name: actual_name,
            sample_rate_hz,
            period_frames,
            nperiods: valid.nperiods,
            input_channels: in_ch,
            output_channels: out_ch,
            duplex_mode: if in_ch > 0 {
                HwDuplexMode::FullDuplex
            } else {
                HwDuplexMode::OutputOnly
            },
            calibrated_input_latency_frames: valid.calibrated_input_latency_frames,
            calibrated_output_latency_frames: valid.calibrated_output_latency_frames,
            xrun_count,
            stop_requested,
        })
    }

    /// Returns the active JACK client name registered with the server.
    #[must_use]
    pub fn client_name(&self) -> &str {
        &self.client_name
    }
}

impl<F: HwRenderCallback> HwDriver for JackHwDriver<F> {
    fn backend_kind(&self) -> HwBackendKind {
        HwBackendKind::Jack
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate_hz.load(Ordering::Relaxed)
    }

    fn period_frames(&self) -> u32 {
        self.period_frames.load(Ordering::Relaxed)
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
            self.period_frames(),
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
        if let Some(active) = self.client.take()
            && let Err(err) = active.deactivate()
        {
            warn!("Failed to deactivate JACK AsyncClient cleanly: {err}");
        }
    }
}

impl<F: HwRenderCallback> Drop for JackHwDriver<F> {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jack_planar_stereo_and_multichannel_pack_unpack_roundtrip() {
        let left_in = [0.25_f32, -0.5, 0.75, -1.0, 0.125];
        let right_in = [-0.25_f32, 0.5, -0.75, 1.0, -0.125];
        let mut interleaved = [0.0_f32; 10];
        pack_planar_inputs(&[&left_in, &right_in], 5, &mut interleaved);
        assert_eq!(
            interleaved,
            [
                0.25, -0.25, -0.5, 0.5, 0.75, -0.75, -1.0, 1.0, 0.125, -0.125
            ]
        );

        let mut left_out = [0.0_f32; 5];
        let mut right_out = [0.0_f32; 5];
        unpack_interleaved_outputs(&interleaved, 5, &mut [&mut left_out, &mut right_out]);
        assert_eq!(left_out, left_in);
        assert_eq!(right_out, right_in);

        // 4-channel planar roundtrip
        let c0 = [1.0_f32, 2.0];
        let c1 = [3.0_f32, 4.0];
        let c2 = [5.0_f32, 6.0];
        let c3 = [7.0_f32, 8.0];
        let mut quad = [0.0_f32; 8];
        pack_planar_inputs(&[&c0, &c1, &c2, &c3], 2, &mut quad);
        assert_eq!(quad, [1.0, 3.0, 5.0, 7.0, 2.0, 4.0, 6.0, 8.0]);

        let mut o0 = [0.0_f32; 2];
        let mut o1 = [0.0_f32; 2];
        let mut o2 = [0.0_f32; 2];
        let mut o3 = [0.0_f32; 2];
        unpack_interleaved_outputs(&quad, 2, &mut [&mut o0, &mut o1, &mut o2, &mut o3]);
        assert_eq!((o0, o1, o2, o3), (c0, c1, c2, c3));
    }
}
