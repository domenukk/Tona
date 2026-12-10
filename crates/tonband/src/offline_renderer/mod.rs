use alloc::{sync::Arc, vec, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering};

use crossbeam_queue::{ArrayQueue, SegQueue};

#[cfg(feature = "std")]
use crate::events::TimedMidiEvent;
use crate::{
    commands::AudioCommand,
    engine::{AudioThreadState, CommandReceiver},
    graph::NodeId,
};

/// Single-pass multi-stem offline bounce and pre-fader freeze support.
pub mod stems;
pub use stems::{
    DEFAULT_STREAMING_BLOCK_FRAMES, InMemoryStemBounce, MAX_STREAMING_BLOCK_FRAMES,
    MIN_STREAMING_BLOCK_FRAMES, StemBounceResult, StemTapSpec,
};

/// Seconds per minute used for converting start offsets into quarter-note beats.
#[cfg(feature = "std")]
const SECONDS_PER_MINUTE_F64: f64 = 60.0;

/// Default block size in frames used by [`OfflineRenderContext::render`].
const DEFAULT_OFFLINE_BLOCK_FRAMES: usize = 128;

/// Fallback channel count when hardware channels are configured as zero.
#[cfg(feature = "std")]
const MIN_RENDER_CHANNELS: usize = 1;

/// Minimum positive sample rate (Hz) used when converting engine rates for export headers.
#[cfg(feature = "std")]
const MIN_EXPORT_SAMPLE_RATE_HZ: f64 = 1.0;

/// Pre-allocated lock-free ring capacity so steady-state per-block MIDI and parameter dispatch in
/// `AudioRuntime` and `AudioWorklet` executes with zero heap allocations.
const OFFLINE_COMMAND_RING_CAPACITY: usize = 1024;
/// Compact ring capacity for embedded single-threaded voices (spills to `SegQueue` during bootstrap).
const OFFLINE_COMMAND_RING_CAPACITY_EMBEDDED: usize = 128;

/// Hybrid pre-allocated lock-free command queue: zero-allocation [`ArrayQueue`] fast path for all
/// real-time blocks, spilling to [`SegQueue`] only during massive non-RT graph bootstrap bursts
/// while preserving strict FIFO ordering.
#[derive(Debug)]
struct OfflineCommandQueue {
    ring: ArrayQueue<AudioCommand>,
    overflow: SegQueue<AudioCommand>,
    overflow_len: AtomicUsize,
}

impl OfflineCommandQueue {
    fn new() -> Self {
        Self::with_capacity(OFFLINE_COMMAND_RING_CAPACITY)
    }

    fn with_capacity(capacity: usize) -> Self {
        Self {
            ring: ArrayQueue::new(capacity.max(1)),
            overflow: SegQueue::new(),
            overflow_len: AtomicUsize::new(0),
        }
    }

    #[inline]
    fn push(&self, command: AudioCommand) {
        if self.overflow_len.load(Ordering::Acquire) == 0 {
            match self.ring.push(command) {
                Ok(()) => return,
                Err(rejected) => {
                    self.overflow_len.fetch_add(1, Ordering::AcqRel);
                    self.overflow.push(rejected);
                    return;
                }
            }
        }
        self.overflow_len.fetch_add(1, Ordering::AcqRel);
        self.overflow.push(command);
    }

    #[inline]
    fn pop(&self) -> Option<AudioCommand> {
        if let Some(cmd) = self.ring.pop() {
            return Some(cmd);
        }
        if self.overflow_len.load(Ordering::Acquire) == 0 {
            return None;
        }
        let cmd = self.overflow.pop()?;
        self.overflow_len.fetch_sub(1, Ordering::AcqRel);
        Some(cmd)
    }
}

/// A command receiver for the offline renderer.
#[derive(Debug, Clone)]
pub struct OfflineCommandReceiver {
    queue: Arc<OfflineCommandQueue>,
}

impl CommandReceiver for OfflineCommandReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        self.queue.pop()
    }
}

struct BorrowedCommandReceiver<'a> {
    queue: &'a OfflineCommandQueue,
}

impl CommandReceiver for BorrowedCommandReceiver<'_> {
    #[inline]
    fn try_receive(&self) -> Option<AudioCommand> {
        self.queue.pop()
    }
}

/// A command sender for the offline renderer.
#[derive(Debug, Clone)]
pub struct OfflineCommandSender {
    queue: Arc<OfflineCommandQueue>,
}

/// Error returned when an offline render command cannot be queued.
#[derive(Debug)]
pub struct OfflineSendError;

/// Error returned when a requested track ID does not exist in the offline context.
#[derive(Debug)]
pub struct TrackNotFoundError;

/// Summary metrics returned by [`OfflineRenderContext::render_streaming_to_wav`].
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamingRenderResult {
    /// Total source-rate frames stepped through the audio graph.
    pub rendered_source_frames: u64,
    /// Total output-rate frames written to the WAV stream.
    pub written_output_frames: u64,
    /// Output sample rate in Hz.
    pub output_sample_rate: u32,
    /// Output channel count.
    pub channels: u16,
    /// Whether rendering stopped early due to the cancellation flag.
    pub canceled: bool,
}

impl OfflineCommandSender {
    /// Sends a command to the audio engine.
    ///
    /// # Errors
    /// Returns `OfflineSendError` if the queue is unexpectedly full (should rarely happen in offline mode).
    pub fn send(&self, command: AudioCommand) -> Result<(), OfflineSendError> {
        self.queue.push(command);
        Ok(())
    }

    /// Gets a paired receiver for processing commands.
    #[must_use]
    pub fn receiver(&self) -> OfflineCommandReceiver {
        OfflineCommandReceiver {
            queue: self.queue.clone(),
        }
    }
}

/// A context for rendering audio offline (outside of the real-time audio callback).
/// This allows "bouncing" or exporting audio to a file as fast as the CPU allows.
#[derive(Debug)]
pub struct OfflineRenderContext {
    /// The internal state of the audio engine.
    pub state: AudioThreadState,
    /// Shared pre-allocated command queue.
    queue: Arc<OfflineCommandQueue>,
    /// Channel for monitoring MIDI events.
    #[cfg(feature = "std")]
    pub midi_monitor: Option<crossbeam_channel::Receiver<TimedMidiEvent>>,
    /// Channel for sending MIDI events to the engine.
    #[cfg(feature = "std")]
    pub midi_input: Option<crossbeam_channel::Sender<TimedMidiEvent>>,
    /// Internal receiver for MIDI input.
    #[cfg(feature = "std")]
    midi_input_rx: Option<crossbeam_channel::Receiver<TimedMidiEvent>>,
    /// The node to which MIDI events from `midi_input` should be sent.
    pub midi_input_node: Option<NodeId>,
    /// Rendering mode.
    pub render_mode: OfflineRenderMode,
}

impl OfflineRenderContext {
    /// Creates a new offline render context.
    #[must_use]
    pub fn new(sample_rate: f64, channels: usize) -> Self {
        #[cfg(feature = "std")]
        let (midi_tx, midi_rx) = crossbeam_channel::unbounded::<crate::events::TimedMidiEvent>();
        #[cfg(feature = "std")]
        let (input_tx, input_rx) = crossbeam_channel::unbounded::<crate::events::TimedMidiEvent>();

        #[cfg(feature = "std")]
        let mut state = AudioThreadState::new(channels, sample_rate);
        #[cfg(not(feature = "std"))]
        let state = AudioThreadState::new(channels, sample_rate);
        #[cfg(feature = "std")]
        state.set_midi_monitor(Some(midi_tx));

        let mut context = Self {
            state,
            queue: Arc::new(OfflineCommandQueue::new()),
            #[cfg(feature = "std")]
            midi_monitor: Some(midi_rx),
            #[cfg(feature = "std")]
            midi_input: Some(input_tx),
            #[cfg(feature = "std")]
            midi_input_rx: Some(input_rx),
            midi_input_node: None,
            render_mode: OfflineRenderMode::Normal,
        };
        context.state.realtime_safety_checks = false;
        context.state.subsystem_mask = crate::graph::RenderSubsystemMask::HEADLESS_AUDIO_ONLY;
        context
    }

    /// Creates a compact, single-threaded offline render context tailored for embedded game
    /// voices, multi-voice synths, and WASM hosts: spawns zero internal worker threads and
    /// uses [`crate::buffer_pool::BufferPoolProfile::EmbeddedVoice`] (`~250 KiB` vs `~150 MiB`
    /// desktop / `~18 MiB` `wasm32`).
    #[must_use]
    pub fn new_embedded(sample_rate: f64, channels: usize) -> Self {
        let mut context = Self {
            state: AudioThreadState::new_embedded_single_threaded(channels, sample_rate),
            queue: Arc::new(OfflineCommandQueue::with_capacity(
                OFFLINE_COMMAND_RING_CAPACITY_EMBEDDED,
            )),
            #[cfg(feature = "std")]
            midi_monitor: None,
            #[cfg(feature = "std")]
            midi_input: None,
            #[cfg(feature = "std")]
            midi_input_rx: None,
            midi_input_node: None,
            render_mode: OfflineRenderMode::Normal,
        };
        context.state.realtime_safety_checks = false;
        context.state.subsystem_mask = crate::graph::RenderSubsystemMask::HEADLESS_AUDIO_ONLY;
        context
    }

    /// Clones context and switches to bounce mode.
    #[must_use]
    pub const fn with_bounce_mode(mut self, target: NodeId) -> Self {
        self.render_mode = OfflineRenderMode::BounceInPlace(target);
        self
    }

    /// Configures the active subsystem bitmask for this offline render context.
    #[must_use]
    pub const fn with_subsystem_mask(mut self, mask: crate::graph::RenderSubsystemMask) -> Self {
        self.state.subsystem_mask = mask;
        self
    }

    /// Updates the active subsystem bitmask and recomputes active node reachability.
    pub fn set_subsystem_mask(&mut self, mask: crate::graph::RenderSubsystemMask) {
        self.state.subsystem_mask = mask;
        self.state.compute_active_nodes_for_subsystems();
    }

    /// Gets a sender to queue commands for the next render block.
    #[must_use]
    pub fn command_sender(&self) -> OfflineCommandSender {
        OfflineCommandSender {
            queue: self.queue.clone(),
        }
    }

    /// Returns `true` when one or more queued [`AudioCommand`]s have not yet been drained into
    /// [`Self::state`].
    #[inline]
    #[must_use]
    pub fn has_pending_commands(&self) -> bool {
        !self.queue.ring.is_empty() || self.queue.overflow_len.load(Ordering::Acquire) != 0
    }

    /// Runs a single full DSP render cycle into `output` by borrowing the internal command queue
    /// with zero atomic `Arc` refcount bounces.
    #[inline]
    pub fn process_block_direct(&mut self, output: &mut [f32]) {
        let rx = BorrowedCommandReceiver { queue: &self.queue };
        self.state.process(output, None, &rx);
    }

    /// Injects a MIDI event into the audio engine.
    #[cfg(feature = "std")]
    pub fn inject_midi_event(&self, event: TimedMidiEvent) {
        if let Some(sender) = &self.midi_input
            && let Err(e) = sender.send(event)
        {
            crate::logging::warn!("inject_midi_event: channel disconnected: {e:?}");
        }
    }

    /// Renders a specific duration of audio.
    /// Returns the interleaved samples.
    pub fn render<F: FnMut(f32)>(&mut self, duration_seconds: f64, mut on_progress: F) -> Vec<f32> {
        let sample_rate = self.state.sample_rate;
        let channels = self.state.hardware_channels;
        let total_frames = libm::ceil(duration_seconds * sample_rate) as usize;
        let block_size = DEFAULT_OFFLINE_BLOCK_FRAMES;

        let mut executed_frames = 0;
        let mut current_output_block = vec![0.0; block_size * channels];
        let mut final_output = Vec::with_capacity(total_frames * channels);

        let receiver = OfflineCommandReceiver {
            queue: self.queue.clone(),
        };

        self.state.process_incoming_commands(&receiver);
        let active_target = self.setup_render_target();

        while executed_frames < total_frames {
            let current_frames = block_size.min(total_frames - executed_frames);
            let current_len = current_frames * channels;
            if current_output_block.len() != current_len {
                current_output_block.resize(current_len, 0.0);
            }

            #[cfg(feature = "std")]
            self.drain_midi_input();

            current_output_block.fill(0.0);
            self.render_single_block(&mut current_output_block, active_target, &receiver);

            final_output.extend_from_slice(&current_output_block);
            executed_frames += current_frames;
            on_progress(executed_frames as f32 / total_frames as f32);
        }

        final_output
    }

    /// Streams rendered audio directly to a WAV writer in O(1) RAM blocks.
    ///
    /// Renders block-by-block (`block_size` clamped to `128..=1024`), optionally resamples via
    /// [`crate::resample::StreamingLinearResampler`] (flushing the filter tail at EOF for exact
    /// phase-aligned output), writes directly into [`crate::io::WavWriter`] (zero per-block seeks,
    /// proper Float32 `fact` chunk), checks `cancel` before every block, and reports progress as
    /// `(rendered_source_frames, total_source_frames)`.
    ///
    /// # Errors
    /// Returns [`crate::io::AudioIoError`] if WAV initialization, sample writing, or header
    /// finalization fails.
    #[cfg(feature = "std")]
    pub fn render_streaming_to_wav<W: crate::io::AudioWrite + crate::io::AudioSeek>(
        &mut self,
        writer: W,
        duration_seconds: f64,
        options: crate::io::ExportOptions,
        block_size: usize,
        cancel: Option<&core::sync::atomic::AtomicBool>,
        mut on_progress: Option<&mut dyn FnMut(u64, u64)>,
    ) -> Result<StreamingRenderResult, crate::io::AudioIoError> {
        let clamped_block =
            block_size.clamp(MIN_STREAMING_BLOCK_FRAMES, MAX_STREAMING_BLOCK_FRAMES);
        let total_duration = (duration_seconds + options.tail_length_seconds).max(0.0);
        let engine_sample_rate = self.state.sample_rate;
        let channels = self.state.hardware_channels.max(MIN_RENDER_CHANNELS);
        let channels_u16 = u16::try_from(channels).map_err(|err| {
            crate::logging::error!("render_streaming_to_wav channel count overflow: {err}");
            crate::io::AudioIoError::Custom("Channel count exceeds u16::MAX")
        })?;

        self.state.transport.position_samples = (options.start_seconds * engine_sample_rate) as i64;
        self.state.transport.position =
            options.start_seconds * (f64::from(self.state.transport.bpm) / SECONDS_PER_MINUTE_F64);

        let total_source_frames = libm::ceil(total_duration * engine_sample_rate).max(0.0) as u64;
        let engine_sr_u32 = libm::round(engine_sample_rate).max(MIN_EXPORT_SAMPLE_RATE_HZ) as u32;
        let target_sr_u32 = options
            .sample_rate
            .filter(|&sr| sr > 0)
            .unwrap_or(engine_sr_u32);

        let mut wav_writer = crate::io::WavWriter::new(
            writer,
            target_sr_u32,
            channels_u16,
            options.dither_type,
            options.bit_depth,
        )?;

        let mut resample_pipe = stems::StreamingResamplePipe::new(
            engine_sample_rate,
            f64::from(target_sr_u32),
            channels,
        );
        let receiver = OfflineCommandReceiver {
            queue: self.queue.clone(),
        };
        self.state.process_incoming_commands(&receiver);
        let active_target = self.setup_render_target();

        let mut current_output_block = vec![0.0_f32; clamped_block * channels];
        let mut rendered_source_frames = 0_u64;
        let mut canceled = false;

        while rendered_source_frames < total_source_frames {
            if cancel.is_some_and(|flag| flag.load(core::sync::atomic::Ordering::Relaxed)) {
                canceled = true;
                break;
            }

            let remaining = total_source_frames - rendered_source_frames;
            let current_frames = (clamped_block as u64).min(remaining) as usize;
            let current_len = current_frames * channels;
            if current_output_block.len() != current_len {
                current_output_block.resize(current_len, 0.0);
            }

            self.drain_midi_input();
            current_output_block.fill(0.0);
            self.render_single_block(&mut current_output_block, active_target, &receiver);

            resample_pipe.push_block(&current_output_block, |chunk| {
                wav_writer.write_samples(chunk)
            })?;

            rendered_source_frames = rendered_source_frames.saturating_add(current_frames as u64);
            if let Some(callback) = on_progress.as_deref_mut() {
                callback(rendered_source_frames, total_source_frames);
            }
        }

        if !canceled {
            resample_pipe.finish(|chunk| wav_writer.write_samples(chunk))?;
        }
        wav_writer.finalize()?;

        Ok(StreamingRenderResult {
            rendered_source_frames,
            written_output_frames: resample_pipe.written_output_frames(),
            output_sample_rate: target_sr_u32,
            channels: channels_u16,
            canceled,
        })
    }

    /// Sets up active nodes for bounce-in-place or subsystem-pruned mode, returns the target node if any.
    fn setup_render_target(&mut self) -> Option<NodeId> {
        match self.render_mode {
            OfflineRenderMode::BounceInPlace(node_id) => {
                self.state.bounce_target_node = Some(node_id);
                self.state.compute_active_nodes_for_subsystems();
                Some(node_id)
            }
            OfflineRenderMode::Normal => {
                self.state.bounce_target_node = None;
                self.state.compute_active_nodes_for_subsystems();
                None
            }
        }
    }

    /// Drains pending MIDI events from the input channel and injects them.
    #[cfg(feature = "std")]
    pub(super) fn drain_midi_input(&mut self) {
        if let Some(node_id) = self.midi_input_node {
            let mut pending_midi = Vec::new();
            if let Some(rx) = &mut self.midi_input_rx {
                while let Ok(event) = rx.try_recv() {
                    pending_midi.push(event);
                }
            }
            if !pending_midi.is_empty() {
                self.state
                    .handle_command(crate::commands::AudioCommand::InjectMidi(
                        node_id,
                        pending_midi,
                    ));
            }
        }
    }

    /// Returns a cloned receiver attached to this context's internal command queue.
    pub(super) fn command_receiver(&self) -> OfflineCommandReceiver {
        OfflineCommandReceiver {
            queue: self.queue.clone(),
        }
    }

    /// Processes a single block, using bounce or normal mode.
    fn render_single_block(
        &mut self,
        output: &mut [f32],
        active_target: Option<NodeId>,
        receiver: &OfflineCommandReceiver,
    ) {
        if let Some(target_id) = active_target {
            self.state.process_without_finish(output, None, receiver);

            if let Some(node_output) = self
                .state
                .get_node_output(target_id, "out")
                .or_else(|| self.state.get_node_output(target_id, "out_audio"))
                .or_else(|| self.state.get_node_output(target_id, "audio_out"))
                .or_else(|| self.state.get_node_output(target_id, "output"))
            {
                let len = output.len().min(node_output.len());
                output[..len].copy_from_slice(&node_output[..len]);
                if len < output.len() {
                    output[len..].fill(0.0);
                }
            } else {
                output.fill(0.0);
            }

            self.state.process_finish_only(output);
        } else {
            self.state.process(output, None, receiver);
        }
    }

    /// Renders audio to a generic writer (WAV format).
    ///
    /// # Errors
    /// Returns error if writing fails.
    #[cfg(feature = "std")]
    pub fn render_to_writer_with_progress<
        W: crate::io::AudioWrite + crate::io::AudioSeek,
        F: FnMut(f32),
    >(
        &mut self,
        writer: W,
        duration_seconds: f64,
        options: crate::io::ExportOptions,
        on_progress: F,
    ) -> Result<(), crate::io::AudioIoError> {
        let total_duration = duration_seconds + options.tail_length_seconds;

        let sample_rate = self.state.sample_rate;
        self.state.transport.position_samples = (options.start_seconds * sample_rate) as i64;
        self.state.transport.position =
            options.start_seconds * (f64::from(self.state.transport.bpm) / SECONDS_PER_MINUTE_F64);

        let raw_samples = self.render(total_duration, on_progress);
        let channels = self.state.hardware_channels as u16;
        let engine_sample_rate = self.state.sample_rate as u32;
        let target_sample_rate = options.sample_rate.unwrap_or(engine_sample_rate);

        let samples = resample_if_needed(
            &raw_samples,
            engine_sample_rate,
            target_sample_rate,
            channels,
        );

        write_encoded_audio(writer, &samples, target_sample_rate, channels, &options)
    }

    /// Renders audio to a WAV file.
    ///
    /// # Errors
    /// Returns IO error if file creation or writing fails.
    #[cfg(feature = "std")]
    pub fn render_to_file(
        &mut self,
        path: &str,
        duration_seconds: f64,
        options: crate::io::ExportOptions,
    ) -> std::io::Result<()> {
        let file = std::fs::File::create(path)?;
        self.render_to_writer_with_progress(file, duration_seconds, options, |_progress| {})
            .map_err(|e| match e {
                crate::io::AudioIoError::Io(io_err) => io_err,
                crate::io::AudioIoError::Custom(msg) => std::io::Error::other(msg),
            })
    }

    /// Renders audio to a WAV file with progress callback.
    ///
    /// # Errors
    /// Returns an error if file creation or writing fails.
    #[cfg(feature = "std")]
    pub fn render_with_progress<F: FnMut(f32)>(
        &mut self,
        path: &str,
        duration_seconds: f64,
        options: crate::io::ExportOptions,
        on_progress: F,
    ) -> std::io::Result<()> {
        let file = std::fs::File::create(path)?;
        self.render_to_writer_with_progress(file, duration_seconds, options, on_progress)
            .map_err(|e| match e {
                crate::io::AudioIoError::Io(io_err) => io_err,
                crate::io::AudioIoError::Custom(msg) => std::io::Error::other(msg),
            })
    }

    /// Renders a specific track (stem) to a vector of samples.
    ///
    /// # Errors
    /// Returns an error if the track ID is not found.
    pub fn render_stem<F: FnMut(f32)>(
        &mut self,
        track_id: usize,
        duration_seconds: f64,
        on_progress: F,
    ) -> Result<Vec<f32>, TrackNotFoundError> {
        let node_id = self
            .state
            .track_output_nodes
            .get(&track_id)
            .ok_or(TrackNotFoundError)?;
        let old_mode = self.render_mode;
        self.render_mode = OfflineRenderMode::BounceInPlace(*node_id);

        let samples = self.render(duration_seconds, on_progress);

        self.render_mode = old_mode; // Restore
        Ok(samples)
    }
}

/// Offline rendering target selection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OfflineRenderMode {
    /// Normal full-graph rendering to the master output.
    #[default]
    Normal,
    /// Isolated bounce-in-place rendering of a specific node and its upstream closure.
    BounceInPlace(crate::graph::NodeId),
}

/// Resamples audio if the target sample rate differs from the source, flushing the resampler
/// filter tail and discarding leading group delay for phase-aligned exact output length.
#[cfg(feature = "std")]
fn resample_if_needed(
    samples: &[f32],
    source_rate: u32,
    target_rate: u32,
    channels: u16,
) -> Vec<f32> {
    if target_rate == source_rate || samples.is_empty() || channels == 0 {
        return samples.to_vec();
    }
    crate::resample::offline_resample_interleaved(
        samples,
        f64::from(source_rate),
        f64::from(target_rate),
        usize::from(channels),
    )
}

/// Writes encoded audio in the requested export format.
#[cfg(feature = "std")]
fn write_encoded_audio<W: crate::io::AudioWrite + crate::io::AudioSeek>(
    writer: W,
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
    options: &crate::io::ExportOptions,
) -> Result<(), crate::io::AudioIoError> {
    match options.format {
        crate::io::ExportFormat::Wav => {
            let mut wav_writer = crate::io::WavWriter::new(
                writer,
                sample_rate,
                channels,
                options.dither_type,
                options.bit_depth,
            )?;
            wav_writer.write_samples(samples)?;
            wav_writer.finalize()?;
        }
        #[cfg(feature = "flacenc")]
        crate::io::ExportFormat::Flac => {
            let mut flac_writer = crate::io::FlacWriter::new_with_bit_depth(
                writer,
                sample_rate,
                channels,
                options.dither_type,
                options.bit_depth,
            )?;
            flac_writer.write_samples(samples)?;
            flac_writer.finalize()?;
        }
        #[cfg(not(feature = "flacenc"))]
        crate::io::ExportFormat::Flac => {
            return Err(crate::io::AudioIoError::Custom("FLAC support not enabled"));
        }
        crate::io::ExportFormat::Ogg => {
            let mut ogg_writer =
                crate::io::OggWriter::new(writer, sample_rate, channels, options.dither_type)
                    .map_err(|e| {
                        crate::logging::error!("Ogg init failed: {e:?}");
                        crate::io::AudioIoError::Custom("Ogg init failed")
                    })?;
            ogg_writer.write_samples(samples).map_err(|e| {
                crate::logging::error!("Ogg write failed: {e:?}");
                crate::io::AudioIoError::Custom("Ogg write failed")
            })?;
            ogg_writer.finalize().map_err(|e| {
                crate::logging::error!("Ogg finalize failed: {e:?}");
                crate::io::AudioIoError::Custom("Ogg finalize failed")
            })?;
        }
        #[cfg(all(feature = "mp3", not(target_os = "none")))]
        crate::io::ExportFormat::Mp3 => {
            let mut mp3_writer = crate::io::Mp3Writer::new(writer, sample_rate, channels)?;
            mp3_writer.write_samples(samples)?;
            mp3_writer.finalize()?;
        }
        #[cfg(not(all(feature = "mp3", not(target_os = "none"))))]
        crate::io::ExportFormat::Mp3 => {
            return Err(crate::io::AudioIoError::Custom("MP3 support not enabled"));
        }
        crate::io::ExportFormat::Aiff => {
            let mut aiff_writer = crate::io::AiffWriter::new(
                writer,
                sample_rate,
                channels,
                options.dither_type,
                options.bit_depth,
            )?;
            aiff_writer.write_samples(samples)?;
            aiff_writer.finalize()?;
        }
        crate::io::ExportFormat::Aac => {
            return Err(crate::io::AudioIoError::Custom(
                "AAC export not yet implemented",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{commands::AudioCommand, graph::NodeId};

    #[test]
    fn test_offline_render_basic() {
        let sample_rate = 44100.0;
        let channels = 2;
        let duration = 1.0;
        let mut ctx = OfflineRenderContext::new(sample_rate, channels);
        let output = ctx.render(duration, |_progress| {});
        let expected_frames = (duration * sample_rate).ceil() as usize;
        assert_eq!(
            output.len(),
            expected_frames * channels,
            "1 second at 44100 Hz stereo should produce {} samples, got {}",
            expected_frames * channels,
            output.len()
        );
    }

    #[cfg(feature = "all_modules")]
    #[test]
    fn test_offline_render_with_graph_node() {
        let sample_rate = 48000.0;
        let channels = 2;
        let mut ctx = OfflineRenderContext::new(sample_rate, channels);

        let node_id = NodeId::new();
        let node = crate::modules::oscillator::OscillatorNode::default();
        ctx.state.handle_command(AudioCommand::SpawnNode(
            node_id,
            alloc::boxed::Box::new(node),
        ));
        ctx.state
            .handle_command(AudioCommand::SetMasterOutput(Some(node_id)));
        ctx.state.handle_command(AudioCommand::ForceRebuild);

        let output = ctx.render(0.1, |_progress| {});
        let expected_frames = (0.1 * sample_rate).ceil() as usize;
        assert_eq!(output.len(), expected_frames * channels);

        for (i, &s) in output.iter().enumerate() {
            assert!(
                !s.is_nan(),
                "Sample at index {i} is NaN after graph processing"
            );
        }
    }

    #[test]
    fn test_offline_render_no_nan() {
        let sample_rate = 44100.0;
        let channels = 2;
        let mut ctx = OfflineRenderContext::new(sample_rate, channels);
        let output = ctx.render(0.5, |_progress| {});
        for (i, &sample) in output.iter().enumerate() {
            assert!(!sample.is_nan(), "Sample at index {i} is NaN");
        }
    }

    #[test]
    fn test_offline_render_short_duration() {
        let sample_rate = 44100.0;
        let channels = 2;
        let duration = 0.01;
        let mut ctx = OfflineRenderContext::new(sample_rate, channels);
        let output = ctx.render(duration, |_progress| {});
        let expected_frames = (duration * sample_rate).ceil() as usize;
        assert_eq!(
            output.len(),
            expected_frames * channels,
            "0.01s at 44100 Hz stereo: expected {} samples, got {}",
            expected_frames * channels,
            output.len()
        );
    }

    #[test]
    fn test_offline_render_mono() {
        let sample_rate = 44100.0;
        let channels = 1;
        let duration = 1.0;
        let mut ctx = OfflineRenderContext::new(sample_rate, channels);
        let output = ctx.render(duration, |_progress| {});
        let expected_frames = (duration * sample_rate).ceil() as usize;
        assert_eq!(
            output.len(),
            expected_frames * channels,
            "1s at 44100 Hz mono: expected {} samples, got {}",
            expected_frames * channels,
            output.len()
        );
    }

    #[test]
    fn test_offline_render_progress_callback() {
        let sample_rate = 44100.0;
        let channels = 2;
        let mut ctx = OfflineRenderContext::new(sample_rate, channels);

        let progress_values = alloc::sync::Arc::new(crossbeam_queue::SegQueue::<f32>::new());
        let progress_clone = progress_values.clone();

        ctx.render(0.5, move |p| {
            progress_clone.push(p);
        });

        let mut values = alloc::vec::Vec::new();
        while let Some(v) = progress_values.pop() {
            values.push(v);
        }

        assert!(
            !values.is_empty(),
            "Progress callback should fire at least once"
        );
        for window in values.windows(2) {
            assert!(
                window[1] >= window[0],
                "Progress should be monotonically increasing: {} >= {}",
                window[1],
                window[0]
            );
        }
        let last = values.last().copied().unwrap_or(0.0);
        assert!(
            (last - 1.0).abs() < f32::EPSILON,
            "Final progress should be 1.0, got {last}"
        );
    }

    #[test]
    fn test_offline_render_bounce_mode() {
        let node_id = NodeId::new();
        let ctx = OfflineRenderContext::new(44100.0, 2).with_bounce_mode(node_id);
        assert_eq!(
            ctx.render_mode,
            OfflineRenderMode::BounceInPlace(node_id),
            "with_bounce_mode should set BounceInPlace mode"
        );
    }

    #[test]
    fn test_offline_command_sender() {
        let ctx = OfflineRenderContext::new(44100.0, 2);
        let sender = ctx.command_sender();

        let node_id = NodeId::new();
        let result = sender.send(AudioCommand::SetRealtimeSafetyChecks(false));
        assert!(result.is_ok(), "Sending a command should succeed");

        let result2 = sender.send(AudioCommand::SetMasterOutput(Some(node_id)));
        assert!(result2.is_ok(), "Sending a second command should succeed");
    }

    #[test]
    fn test_offline_context_disables_realtime_safety() {
        let ctx = OfflineRenderContext::new(44100.0, 2);
        assert!(
            !ctx.state.realtime_safety_checks,
            "Offline context should have realtime_safety_checks disabled"
        );
    }

    #[test]
    fn test_offline_context_default_render_mode() {
        let ctx = OfflineRenderContext::new(44100.0, 2);
        assert_eq!(
            ctx.render_mode,
            OfflineRenderMode::Normal,
            "Default render mode should be Normal"
        );
    }

    #[test]
    fn test_offline_render_stem_invalid_track() {
        let mut ctx = OfflineRenderContext::new(44100.0, 2);
        let result = ctx.render_stem(9999, 1.0, |_progress| {});
        assert!(
            result.is_err(),
            "render_stem with non-existent track ID should return Err"
        );
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_offline_render_to_file_creates_wav() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test_offline_renderer");
        std::fs::create_dir_all(&dir).expect("create target/test_offline_renderer");
        let path_buf = dir.join("test_offline_render_basic.wav");
        let path = path_buf.to_str().expect("valid UTF-8 path");
        let mut ctx = OfflineRenderContext::new(44100.0, 2);
        let options = crate::io::ExportOptions::default();
        let result = ctx.render_to_file(path, 0.5, options);
        assert!(result.is_ok(), "render_to_file should succeed: {result:?}");

        let metadata = std::fs::metadata(path);
        assert!(metadata.is_ok(), "WAV file should exist at {path}");
        let file_size = metadata.expect("metadata verified").len();
        assert!(
            file_size > 44,
            "WAV file should be larger than the 44-byte header, got {file_size} bytes"
        );

        std::fs::remove_file(path).expect("remove test_offline_render_basic.wav");
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_offline_render_with_progress_to_file() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test_offline_renderer");
        std::fs::create_dir_all(&dir).expect("create target/test_offline_renderer");
        let path_buf = dir.join("test_offline_render_progress.wav");
        let path = path_buf.to_str().expect("valid UTF-8 path");
        let mut ctx = OfflineRenderContext::new(44100.0, 2);
        let options = crate::io::ExportOptions::default();

        let progress_reached_end = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = progress_reached_end.clone();

        let result = ctx.render_with_progress(path, 0.25, options, move |p| {
            if (p - 1.0).abs() < f32::EPSILON {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        assert!(
            result.is_ok(),
            "render_with_progress should succeed: {result:?}"
        );

        assert!(
            progress_reached_end.load(std::sync::atomic::Ordering::Relaxed),
            "Progress callback should reach 1.0 during WAV export"
        );

        assert!(
            std::fs::metadata(path).is_ok(),
            "WAV file should exist after render_with_progress"
        );

        std::fs::remove_file(path).expect("remove test_offline_render_progress.wav");
    }

    #[test]
    fn test_offline_render_mode_default() {
        let mode = OfflineRenderMode::default();
        assert_eq!(mode, OfflineRenderMode::Normal);
    }

    #[test]
    fn test_offline_render_multiple_sequential() {
        let sample_rate = 44100.0;
        let channels = 2;
        let mut ctx = OfflineRenderContext::new(sample_rate, channels);

        let out1 = ctx.render(0.1, |_progress| {});
        let out2 = ctx.render(0.2, |_progress| {});

        let expected1 = (0.1 * sample_rate).ceil() as usize * channels;
        let expected2 = (0.2 * sample_rate).ceil() as usize * channels;

        assert_eq!(out1.len(), expected1, "First render length mismatch");
        assert_eq!(out2.len(), expected2, "Second render length mismatch");
    }
}
