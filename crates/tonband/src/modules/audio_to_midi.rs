use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;
use num_complex::Complex;

use crate::{
    dsp::microfft_wrapper::{Fft4096, FftImpl},
    events::{MidiEvent, TimedMidiEvent},
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

/// Number of recent samples used for each FFT pitch analysis at the reference rate.
const BASE_ANALYSIS_FFT_SIZE: usize = 4096;
/// Initial pre-allocated sample rate ceiling so standard 48 kHz never reallocates.
const DEFAULT_PREALLOC_SAMPLE_RATE: f32 = 48_000.0;
/// Harmonic ratio tolerance when suppressing integer overtones.
const HARMONIC_RATIO_TOLERANCE: f32 = 0.05;
/// Parabolic interpolation denominator floor for spectral bin peaks.
const PEAK_PARABOLIC_DENOM_MIN: f32 = 1.0e-6;
/// Reference sample rate used to derive analysis sizes.
const REFERENCE_SAMPLE_RATE: f32 = 44100.0;
/// Maximum number of simultaneous polyphonic notes to detect.
const MAX_POLYPHONY: usize = 6;
/// Relative peak detection threshold in dB for multipitch.
const PEAK_THRESHOLD_DB: f32 = -20.0;

/// Fast envelope attack time in milliseconds.
const FAST_ATTACK_MS: f32 = 1.0;
/// Fast envelope release time in milliseconds.
const FAST_RELEASE_MS: f32 = 20.0;
/// Slow envelope attack time in milliseconds.
const SLOW_ATTACK_MS: f32 = 15.0;
/// Slow envelope release time in milliseconds.
const SLOW_RELEASE_MS: f32 = 100.0;

/// dB difference threshold between fast and slow envelopes for transient onset.
const TRANSIENT_ONSET_DB: f32 = 12.0;
/// dB margin below threshold for automatic note-off.
const NOTE_OFF_MARGIN_DB: f32 = 12.0;
/// Cooldown after note-off in seconds.
const NOTE_OFF_COOLDOWN_S: f32 = 0.05;
/// Cooldown after transient onset in seconds (added to analysis delay).
const ONSET_COOLDOWN_EXTRA_S: f32 = 0.1;
/// Noise floor for amplitude-to-dB conversion.
const AMP_NOISE_FLOOR: f32 = 1e-6;
/// dB value at the noise floor.
const NOISE_FLOOR_DB: f32 = -120.0;

/// `AudioToMidiNode` struct.
/// Converts real-time audio input into MIDI notes using spectral peak detection and transient analysis.
#[audio_node]
#[node(name = "AudioToMidi", doc = "docs/modules/audio_to_midi.md")]
#[inputs(in_signal(Audio, required, doc = "Input Audio"))]
#[outputs(out_midi(Midi, required, doc = "Output MIDI"))]
#[derive(Debug)]
pub struct AudioToMidiNode {
    /// Circular buffer for spectral analysis.
    pub samples_buffer: Vec<f32>,
    #[parameter(
        default = -30.0,
        min = -60.0,
        max = 0.0,
        unit = "dB",
        label = "Threshold"
    )]
    pub threshold: f32,
    #[parameter(
        default = 50.0,
        min = 20.0,
        max = 500.0,
        unit = "Hz",
        label = "Min Freq"
    )]
    pub min_freq: f32,
    #[parameter(
        default = 2000.0,
        min = 500.0,
        max = 8000.0,
        unit = "Hz",
        label = "Max Freq"
    )]
    pub max_freq: f32,
    /// Current write index in the circular buffer.
    pub buffer_idx: usize,
    /// Scratch buffer for pitch analysis to avoid RT allocations.
    pub analysis_scratch: Vec<f32>,
    /// Fast envelope for transient detection.
    pub fast_env: f32,
    /// Slow envelope for transient detection.
    pub slow_env: f32,
    /// Cooldown timer to avoid rapid re-triggering.
    pub cooldown_frames: usize,
    /// Currently active MIDI note numbers.
    pub active_notes: Vec<u8>,
    pub sample_rate: f32,
    /// Deferred analysis: frames remaining until we run spectral analysis.
    /// When a transient onset is detected, we delay pitch analysis by this many
    /// samples so the circular buffer fills with steady-state signal instead of
    /// the broadband transient impulse. Zero means no analysis is pending.
    pub pending_analysis_frames: usize,
    /// The sample index (within the current process block) at which the transient
    /// was originally detected. Used to timestamp the resulting MIDI events.
    pub pending_onset_sample_idx: u32,
    /// Velocity captured at onset time, before the deferred analysis runs.
    pub pending_onset_velocity: f32,
    /// Pre-allocated complex FFT buffer for zero-allocation spectral multipitch analysis.
    fft_scratch: Vec<Complex<f32>>,
    /// Pre-allocated half-spectrum magnitude buffer (`BASE_ANALYSIS_FFT_SIZE / 2`).
    mag_scratch: Vec<f32>,
    /// Pre-allocated `(freq_hz, mag_db)` peak list sorted in-place via `sort_unstable_by`.
    peaks_scratch: Vec<(f32, f32)>,
    /// Pre-allocated fundamental frequency output scratch (`MAX_POLYPHONY`).
    detected_freqs_scratch: Vec<f32>,
}

/// Duration of the onset analysis delay in seconds (~23ms). This delay lets
/// the FFT window fill with steady-state signal instead of broadband
/// transient energy. Covers at least one full cycle of the lowest typical
/// pitch (~50Hz).
const ONSET_ANALYSIS_DELAY_SECONDS: f32 = 0.023;

/// Compute the onset analysis delay in samples for a given sample rate.
#[inline]
fn onset_analysis_delay_samples(sample_rate: f32) -> usize {
    (ONSET_ANALYSIS_DELAY_SECONDS * sample_rate) as usize
}

/// Compute the analysis FFT size scaled to the given sample rate.
/// Returns at least `BASE_ANALYSIS_FFT_SIZE`, scaling proportionally
/// for higher sample rates so the FFT covers the same time window.
#[inline]
fn scaled_analysis_fft_size(sample_rate: f32) -> usize {
    let scale = sample_rate / REFERENCE_SAMPLE_RATE;
    let raw = (BASE_ANALYSIS_FFT_SIZE as f32 * scale) as usize;
    // Round up to next power of two for FFT efficiency
    raw.next_power_of_two()
}

/// Compute the analysis buffer size scaled to the given sample rate.
#[inline]
fn scaled_analysis_buffer_size(sample_rate: f32) -> usize {
    let fft = scaled_analysis_fft_size(sample_rate);
    // Buffer should be at least 2x FFT size for circular buffering
    fft * 2
}

impl Default for AudioToMidiNode {
    fn default() -> Self {
        let sample_rate = crate::constants::DEFAULT_SAMPLE_RATE;
        let buf_size = scaled_analysis_buffer_size(DEFAULT_PREALLOC_SAMPLE_RATE);
        Self {
            samples_buffer: vec![0.0; buf_size],
            buffer_idx: 0,
            analysis_scratch: vec![0.0; buf_size],
            fast_env: 0.0,
            slow_env: 0.0,
            cooldown_frames: 0,
            active_notes: Vec::with_capacity(MAX_POLYPHONY * 2),
            threshold: -30.0,
            min_freq: 50.0,
            max_freq: 2000.0,
            sample_rate,
            pending_analysis_frames: 0,
            pending_onset_sample_idx: 0,
            pending_onset_velocity: 0.0,
            fft_scratch: vec![Complex::new(0.0, 0.0); BASE_ANALYSIS_FFT_SIZE],
            mag_scratch: vec![0.0; BASE_ANALYSIS_FFT_SIZE / 2],
            peaks_scratch: Vec::with_capacity(BASE_ANALYSIS_FFT_SIZE / 2),
            detected_freqs_scratch: Vec::with_capacity(MAX_POLYPHONY),
        }
    }
}

impl AudioToMidiNode {
    /// Pre-allocates analysis ring buffers and zero-alloc FFT scratch for `sample_rate`.
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = (sample_rate as f32).max(1.0);
        self.sample_rate = sr;
        let needed_buf = scaled_analysis_buffer_size(sr);
        if self.samples_buffer.len() != needed_buf {
            self.samples_buffer.resize(needed_buf, 0.0);
            self.analysis_scratch.resize(needed_buf, 0.0);
            self.buffer_idx = self.buffer_idx.min(needed_buf.saturating_sub(1));
        }
        if self.fft_scratch.len() < BASE_ANALYSIS_FFT_SIZE {
            self.fft_scratch
                .resize(BASE_ANALYSIS_FFT_SIZE, Complex::new(0.0, 0.0));
        }
        if self.mag_scratch.len() < BASE_ANALYSIS_FFT_SIZE / 2 {
            self.mag_scratch.resize(BASE_ANALYSIS_FFT_SIZE / 2, 0.0);
        }
        let min_peaks_cap = BASE_ANALYSIS_FFT_SIZE / 2;
        if self.peaks_scratch.capacity() < min_peaks_cap {
            self.peaks_scratch
                .reserve(min_peaks_cap - self.peaks_scratch.len());
        }
        if self.detected_freqs_scratch.capacity() < MAX_POLYPHONY {
            self.detected_freqs_scratch
                .reserve(MAX_POLYPHONY - self.detected_freqs_scratch.len());
        }
        let min_notes_cap = MAX_POLYPHONY * 2;
        if self.active_notes.capacity() < min_notes_cap {
            self.active_notes
                .reserve(min_notes_cap - self.active_notes.len());
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: AudioToMidiNodeInputs,
        outputs: &mut AudioToMidiNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();

        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);
        let threshold_db = self.threshold;
        let min_f = self.min_freq;
        let max_f = self.max_freq;

        // Resize analysis buffers only off the real-time thread if sample rate changed without activate_impl.
        let needed_buf = scaled_analysis_buffer_size(sample_rate);
        if self.samples_buffer.len() != needed_buf {
            #[cfg(feature = "std")]
            let in_rt = crate::safety::is_in_real_time_context();
            #[cfg(not(feature = "std"))]
            let in_rt = false;
            if needed_buf <= self.samples_buffer.capacity()
                && needed_buf <= self.analysis_scratch.capacity()
                || !in_rt
            {
                self.samples_buffer.resize(needed_buf, 0.0);
                self.analysis_scratch.resize(needed_buf, 0.0);
                self.buffer_idx = self.buffer_idx.min(needed_buf.saturating_sub(1));
            }
        }

        let onset_delay = onset_analysis_delay_samples(sample_rate);

        let mut midi_out = pool.get_midi_buffer();
        midi_out.clear();
        let midi_vec = midi_out.as_vec_mut();

        if let Some(audio_in) = inputs.in_signal {
            let channels = audio_in.channels();

            // Envelope response times (attack/release time constants)
            let fast_att =
                crate::fast_math::fast_exp(-1.0 / (FAST_ATTACK_MS * 0.001 * sample_rate));
            let fast_rel =
                crate::fast_math::fast_exp(-1.0 / (FAST_RELEASE_MS * 0.001 * sample_rate));
            let slow_att =
                crate::fast_math::fast_exp(-1.0 / (SLOW_ATTACK_MS * 0.001 * sample_rate));
            let slow_rel =
                crate::fast_math::fast_exp(-1.0 / (SLOW_RELEASE_MS * 0.001 * sample_rate));

            for i in 0..frames {
                // Mix all channels to mono
                let mut s: f32 = 0.0;
                for ch in 0..channels {
                    let val = audio_in.get(i, ch).unwrap_or(0.0);
                    s += val;
                }
                s /= channels as f32;

                // Write to circular buffer (always, regardless of analysis state)
                self.samples_buffer[self.buffer_idx] = s;
                self.buffer_idx = (self.buffer_idx + 1) % self.samples_buffer.len();

                // Update envelope followers
                let abs_s = s.abs();
                self.update_envelopes(abs_s, fast_att, fast_rel, slow_att, slow_rel);

                let fast_db = amplitude_to_db(self.fast_env);
                let slow_db = amplitude_to_db(self.slow_env);
                let diff_db = fast_db - slow_db;

                if self.cooldown_frames > 0 {
                    self.cooldown_frames -= 1;
                }

                // === Deferred Analysis: check if pending analysis delay has expired ===
                if self.pending_analysis_frames > 0 {
                    self.pending_analysis_frames -= 1;
                    if self.pending_analysis_frames == 0 {
                        self.run_deferred_analysis(sample_rate, min_f, max_f, i as u32, midi_vec);
                    }
                }
                // === Transient onset detection: schedule deferred analysis ===
                else if diff_db > TRANSIENT_ONSET_DB
                    && fast_db > threshold_db
                    && self.cooldown_frames == 0
                {
                    // Defer analysis so the circular buffer fills with steady-state signal
                    // instead of the broadband transient.
                    self.pending_analysis_frames = onset_delay;
                    self.pending_onset_sample_idx = i as u32;
                    self.pending_onset_velocity = self.fast_env.clamp(0.0, 1.0);
                    // Engage cooldown immediately to prevent re-triggering
                    // during the analysis delay window.
                    self.cooldown_frames =
                        onset_delay + (sample_rate * ONSET_COOLDOWN_EXTRA_S) as usize;
                }

                // Auto Note Off if signal falls significantly below threshold
                if !self.active_notes.is_empty() && slow_db < threshold_db - NOTE_OFF_MARGIN_DB {
                    for note in self.active_notes.drain(..) {
                        midi_vec.push(TimedMidiEvent {
                            timing: i as u32,
                            event: MidiEvent::NoteOff {
                                channel: 0,
                                note,
                                velocity: 0.0,
                            },
                        });
                    }
                    self.cooldown_frames = (sample_rate * NOTE_OFF_COOLDOWN_S) as usize;
                }
            }
        }

        outputs.set_out_midi(midi_out, pool);
    }
}

/// Convert linear amplitude to decibels, with a noise floor at -120 dB.
#[inline]
fn amplitude_to_db(amp: f32) -> f32 {
    if amp > AMP_NOISE_FLOOR {
        20.0 * amp.fast_log10()
    } else {
        NOISE_FLOOR_DB
    }
}

impl AudioToMidiNode {
    /// Clears the analysis ring buffer, envelope followers, cooldown, pending
    /// onset analysis and the active-note list (capacity is retained).
    pub fn reset_impl(&mut self) {
        self.samples_buffer.fill(0.0);
        self.buffer_idx = 0;
        self.analysis_scratch.fill(0.0);
        self.fast_env = 0.0;
        self.slow_env = 0.0;
        self.cooldown_frames = 0;
        self.active_notes.clear();
        self.pending_analysis_frames = 0;
        self.pending_onset_sample_idx = 0;
        self.pending_onset_velocity = 0.0;
    }

    /// Update fast and slow envelope followers with the given absolute sample value.
    #[inline]
    fn update_envelopes(
        &mut self,
        abs_sample: f32,
        fast_att: f32,
        fast_rel: f32,
        slow_att: f32,
        slow_rel: f32,
    ) {
        if abs_sample > self.fast_env {
            self.fast_env = fast_att * self.fast_env + (1.0 - fast_att) * abs_sample;
        } else {
            self.fast_env = fast_rel * self.fast_env + (1.0 - fast_rel) * abs_sample;
        }
        if abs_sample > self.slow_env {
            self.slow_env = slow_att * self.slow_env + (1.0 - slow_att) * abs_sample;
        } else {
            self.slow_env = slow_rel * self.slow_env + (1.0 - slow_rel) * abs_sample;
        }
    }

    /// Run spectral analysis after the deferred onset delay has expired.
    /// At this point, the circular buffer contains enough steady-state signal
    /// for the FFT to produce accurate pitch estimates.
    fn run_deferred_analysis(
        &mut self,
        sample_rate: f32,
        min_freq: f32,
        max_freq: f32,
        current_frame: u32,
        midi_vec: &mut Vec<TimedMidiEvent>,
    ) {
        let fft_size = scaled_analysis_fft_size(sample_rate);
        let needed = fft_size
            .min(self.samples_buffer.len())
            .min(self.analysis_scratch.len());

        // Copy the most recent `needed` samples from the circular buffer
        for j in 0..needed {
            let idx = (self.buffer_idx + self.samples_buffer.len() - needed + j)
                % self.samples_buffer.len();
            self.analysis_scratch[j] = self.samples_buffer[idx];
        }

        self.detect_multipitch_in_place(needed, sample_rate, min_freq, max_freq);

        if !self.detected_freqs_scratch.is_empty() {
            // Stop all previously active notes
            for note in self.active_notes.drain(..) {
                midi_vec.push(TimedMidiEvent {
                    timing: current_frame,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                });
            }

            let velocity = self.pending_onset_velocity;

            for idx in 0..self.detected_freqs_scratch.len() {
                let freq = self.detected_freqs_scratch[idx];
                // MIDI note conversion: 69 + 12 * log2(f / 440)
                let midi_note_f = f64::from(crate::constants::A4_MIDI_NOTE)
                    + f64::from(crate::constants::SEMITONES_PER_OCTAVE)
                        * libm::log2(f64::from(
                            freq / crate::constants::DEFAULT_REFERENCE_FREQUENCY,
                        ));
                let note = libm::round(midi_note_f).clamp(0.0, 127.0) as u8;

                // Prevent duplicate notes
                if !self.active_notes.contains(&note) {
                    midi_vec.push(TimedMidiEvent {
                        timing: current_frame,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note,
                            velocity,
                        },
                    });
                    self.active_notes.push(note);
                }
            }
        }
    }

    fn detect_multipitch_in_place(
        &mut self,
        sample_count: usize,
        sample_rate: f32,
        min_freq: f32,
        max_freq: f32,
    ) {
        self.detected_freqs_scratch.clear();
        if sample_count < BASE_ANALYSIS_FFT_SIZE
            || self.fft_scratch.len() < BASE_ANALYSIS_FFT_SIZE
            || self.mag_scratch.len() < BASE_ANALYSIS_FFT_SIZE / 2
        {
            return;
        }
        let fft_size = BASE_ANALYSIS_FFT_SIZE;
        let denom = (fft_size - 1) as f32;
        for i in 0..fft_size {
            let s = self.analysis_scratch[i];
            let clean = if s.is_finite() { s } else { 0.0 };
            let window =
                0.5 - 0.5 * crate::fast_math::fast_cos(core::f32::consts::TAU * (i as f32) / denom);
            self.fft_scratch[i] = Complex::new(clean * window, 0.0);
        }

        Fft4096::forward(&mut self.fft_scratch[..fft_size]);

        let half = fft_size / 2;
        let freq_per_bin = sample_rate / (fft_size as f32);
        let min_bin = (min_freq / freq_per_bin) as usize;
        let max_bin = ((max_freq / freq_per_bin) as usize).min(half - 2);

        let mut max_mag = 0.0_f32;
        for i in 0..half {
            let c = self.fft_scratch[i];
            let mag = (c.re * c.re + c.im * c.im).fast_sqrt();
            self.mag_scratch[i] = mag;
            if mag > max_mag {
                max_mag = mag;
            }
        }
        if max_mag < AMP_NOISE_FLOOR {
            return;
        }

        self.peaks_scratch.clear();
        let cap = self.peaks_scratch.capacity();
        for i in min_bin.max(1)..=max_bin {
            let beta = self.mag_scratch[i];
            let alpha = self.mag_scratch[i - 1];
            let gamma = self.mag_scratch[i + 1];
            if beta > alpha && beta > gamma {
                let mag_db = 20.0 * (beta / max_mag).fast_log10();
                if mag_db > PEAK_THRESHOLD_DB && self.peaks_scratch.len() < cap {
                    let denom_p = alpha - 2.0 * beta + gamma;
                    let p = if denom_p.abs() > PEAK_PARABOLIC_DENOM_MIN {
                        0.5 * (alpha - gamma) / denom_p
                    } else {
                        0.0
                    };
                    let freq = ((i as f32) + p) * freq_per_bin;
                    self.peaks_scratch.push((freq, mag_db));
                }
            }
        }

        // `sort_unstable_by` uses in-place pdqsort with zero heap allocations.
        self.peaks_scratch
            .sort_unstable_by(|a, b| b.1.total_cmp(&a.1));

        for &(freq, _) in &self.peaks_scratch {
            let is_harmonic = self.detected_freqs_scratch.iter().any(|&fundamental| {
                let ratio = freq / fundamental;
                let nearest_int = libm::roundf(ratio);
                (ratio - nearest_int).abs() < HARMONIC_RATIO_TOLERANCE && nearest_int > 1.0
            });
            if !is_harmonic {
                self.detected_freqs_scratch.push(freq);
                if self.detected_freqs_scratch.len() >= MAX_POLYPHONY {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use core::f32::consts::PI;

    use super::*;
    use crate::graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext, node::GraphNode};

    /// Generates a mono sine wave at the given frequency and amplitude.
    fn generate_sine(freq: f32, amplitude: f32, sample_rate: f32, num_samples: usize) -> Vec<f32> {
        (0..num_samples)
            .map(|i| amplitude * (2.0 * PI * freq * (i as f32) / sample_rate).sin())
            .collect()
    }

    #[test]
    fn test_audio_to_midi_detection() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let sample_rate = 44100.0;
        let mut node = AudioToMidiNode {
            threshold: -40.0,
            sample_rate,
            ..Default::default()
        };
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::default();

        // Step 1: Prime with silence so the slow envelope settles at the noise
        // floor, giving the transient detector a clean baseline.
        let warmup_frames = 8192;
        let mut silence_buf = pool.get_audio_buffer(warmup_frames, 1);
        silence_buf.as_raw_mut().fill(0.0);
        let mut warmup_batch = DataBatch::default();
        warmup_batch.push(DataValue::Audio(silence_buf));
        let warmup_output = node.process_buffer(warmup_batch, warmup_frames, &mut pool, &context);
        pool.return_data_batch(warmup_output);

        // Step 2: Feed a full-amplitude 440Hz sine — the sharp onset will
        // trigger the transient detector, and after the deferred delay the
        // FFT will see a clean steady-state signal.
        let signal_frames = 8192;
        let sine_data = generate_sine(440.0, 1.0, sample_rate, signal_frames);
        let mut input_buf = pool.get_audio_buffer(signal_frames, 1);
        input_buf.as_raw_mut()[..signal_frames].copy_from_slice(&sine_data);

        // Artificially set envelopes to simulate an instantaneous transient onset jump
        node.fast_env = 1.0;
        node.slow_env = 0.0001;
        node.cooldown_frames = 0;

        // Process 1 block of 440Hz sine wave continuing perfectly from sample 8192
        let mut input_buf = pool.get_audio_buffer(signal_frames, 1);
        for i in 0..signal_frames {
            let t = (8192 + i) as f32 / 44100.0;
            input_buf.as_raw_mut()[i] = (2.0 * PI * 440.0 * t).sin();
        }
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));

        let output = node.process_buffer(inputs, signal_frames, &mut pool, &context);
        assert_eq!(output.len(), 1);

        if let DataValue::Midi(midi) = &output[0] {
            let events = midi.as_vec();

            #[cfg(feature = "std")]
            for e in events {
                println!("Detected Event: {:?}", e.event);
            }

            // Verify at least one NoteOn was produced for A4 (MIDI note 69).
            // Allow ±1 semitone tolerance for FFT bin quantization.
            let a4_note_on = events.iter().any(|e| {
                matches!(
                    e.event,
                    MidiEvent::NoteOn { note, .. } if (68..=70).contains(&note)
                )
            });
            if !a4_note_on {
                let event_descriptions: alloc::vec::Vec<_> = events
                    .iter()
                    .map(|e| alloc::format!("{:?}", e.event))
                    .collect();
                panic!("Note A4 (69 ±1) not detected. Got events: {event_descriptions:?}");
            }

            assert!(!events.is_empty(), "No MIDI events detected in test buffer");
            let has_note_on = events
                .iter()
                .any(|e| matches!(e.event, MidiEvent::NoteOn { note: 69, .. }));
            assert!(has_note_on, "Note A4 (69) not detected");
        } else {
            panic!("Expected MIDI output");
        }
        pool.return_data_batch(output);
        crate::buffer_pool::set_allow_pool_expansion(false);
    }

    #[test]
    fn test_audio_to_midi_default_state() {
        let node = AudioToMidiNode::default();
        assert_eq!(node.threshold, -30.0);
        assert_eq!(node.min_freq, 50.0);
        assert_eq!(node.max_freq, 2000.0);
        assert_eq!(node.buffer_idx, 0);
        assert_eq!(node.active_notes.len(), 0);
        assert_eq!(node.fast_env, 0.0);
        assert_eq!(node.slow_env, 0.0);
    }

    #[test]
    fn test_amplitude_to_db_values() {
        // Amplitude 1.0 => 0 dB
        let db = amplitude_to_db(1.0);
        assert!(db.abs() < 1.0, "Amplitude 1.0 should be ~0 dB, got {db}");

        // Very small amplitude should hit noise floor
        let db = amplitude_to_db(0.0);
        assert_eq!(db, NOISE_FLOOR_DB);

        let db = amplitude_to_db(1e-7);
        assert_eq!(db, NOISE_FLOOR_DB);
    }

    #[test]
    fn test_audio_to_midi_envelope_tracks_amplitude() {
        let mut node = AudioToMidiNode::default();
        // Fast attack coefficient
        let fast_att = 0.9;
        let fast_rel = 0.99;
        let slow_att = 0.95;
        let slow_rel = 0.999;

        // Feed high amplitude
        node.update_envelopes(1.0, fast_att, fast_rel, slow_att, slow_rel);
        assert!(node.fast_env > 0.0, "Fast envelope should rise with signal");
        assert!(node.slow_env > 0.0, "Slow envelope should rise with signal");
        assert!(
            node.fast_env > node.slow_env,
            "Fast envelope should be higher than slow during onset"
        );
    }

    #[test]
    fn test_audio_to_midi_parameter_set_get() {
        let mut node = AudioToMidiNode::default();
        node.set_parameter("threshold", crate::graph::DataValue::Control(-50.0));
        assert_eq!(
            node.get_parameter("threshold"),
            Some(crate::graph::DataValue::Control(-50.0))
        );

        node.set_parameter("min_freq", crate::graph::DataValue::Control(100.0));
        assert_eq!(
            node.get_parameter("min_freq"),
            Some(crate::graph::DataValue::Control(100.0))
        );

        assert!(node.get_parameter("nonexistent").is_none());
    }

    const RESET_TEST_FRAMES: usize = 8192;
    const RESET_TEST_WARMUP_BLOCKS: usize = 3;
    const RESET_TEST_TONE_HZ: f32 = 440.0;
    const RESET_TEST_AMPLITUDE: f32 = 1.0;
    const RESET_TEST_THRESHOLD_DB: f32 = -40.0;

    /// Feeds one block of a sine starting at phase zero and returns the MIDI events.
    fn midi_block(node: &mut AudioToMidiNode, pool: &mut AudioBufferPool) -> Vec<TimedMidiEvent> {
        let context = ProcessContext::default();
        let sine = generate_sine(
            RESET_TEST_TONE_HZ,
            RESET_TEST_AMPLITUDE,
            context.sample_rate as f32,
            RESET_TEST_FRAMES,
        );
        let mut input_buf = pool.get_audio_buffer(RESET_TEST_FRAMES, 1);
        input_buf.as_raw_mut().copy_from_slice(&sine);
        let mut inputs = DataBatch::default();
        inputs.push(DataValue::Audio(input_buf));
        let output = node.process_buffer(inputs, RESET_TEST_FRAMES, pool, &context);
        let DataValue::Midi(midi) = &output[0] else {
            panic!("Expected MIDI output");
        };
        let events = midi.as_vec().to_vec();
        pool.return_data_batch(output);
        events
    }

    #[test]
    fn test_audio_to_midi_reset_matches_fresh_instance() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        crate::buffer_pool::set_allow_pool_expansion(true);

        let mut pool = AudioBufferPool::new();
        let mut fresh = AudioToMidiNode {
            threshold: RESET_TEST_THRESHOLD_DB,
            ..Default::default()
        };
        let expected = midi_block(&mut fresh, &mut pool);
        assert!(
            expected
                .iter()
                .any(|e| matches!(e.event, MidiEvent::NoteOn { .. })),
            "fresh onset must emit a NoteOn, got {expected:?}"
        );

        let mut node = AudioToMidiNode {
            threshold: RESET_TEST_THRESHOLD_DB,
            ..Default::default()
        };
        for _ in 0..RESET_TEST_WARMUP_BLOCKS {
            midi_block(&mut node, &mut pool);
        }
        assert!(!node.active_notes.is_empty(), "warm-up must hold notes");
        node.reset();
        let actual = midi_block(&mut node, &mut pool);

        crate::buffer_pool::set_allow_pool_expansion(false);
        assert_eq!(actual, expected);
    }
}
