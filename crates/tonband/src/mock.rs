/// Trait for anything that can produce audio samples
pub trait AudioSource {
    /// Fill buffer with stereo samples (interleaved i16: L, R, L, R, ...)
    /// Returns the number of samples written (should fill entire buffer normally)
    fn fill_buffer(&mut self, buffer: &mut [i16], sample_rate: u32) -> usize;

    /// Check if the source is currently active/playing
    fn is_active(&self) -> bool;
}

/// Main audio engine that manages audio sources and mixing
#[derive(Debug)]
pub struct AudioGraph {
    /// Master volume (0-255)
    volume: u8,
    /// Whether audio is muted
    muted: bool,
    /// Simple sine wave oscillator for testing
    sine_phase: u32,
    /// Sine wave frequency in Hz
    sine_freq: u32,
    /// Whether the test tone is playing
    test_tone_active: bool,
}

impl AudioGraph {
    /// Create a new audio engine
    #[must_use]
    pub const fn new() -> Self {
        Self {
            volume: 200,
            muted: false,
            sine_phase: 0,
            sine_freq: 440,
            test_tone_active: false,
        }
    }

    /// Set master volume (0-255)
    pub const fn set_volume(&mut self, volume: u8) {
        self.volume = volume;
    }

    /// Get master volume
    #[must_use]
    pub const fn volume(&self) -> u8 {
        self.volume
    }

    /// Set mute state
    pub const fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Check if muted
    #[must_use]
    pub const fn is_muted(&self) -> bool {
        self.muted
    }

    /// Start test tone
    pub const fn start_test_tone(&mut self, freq: u32) {
        self.sine_freq = freq;
        self.sine_phase = 0;
        self.test_tone_active = true;
    }

    /// Stop test tone
    pub const fn stop_test_tone(&mut self) {
        self.test_tone_active = false;
    }

    /// Check if test tone is active
    #[must_use]
    pub const fn is_test_tone_active(&self) -> bool {
        self.test_tone_active
    }
}

impl Default for AudioGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioSource for AudioGraph {
    fn fill_buffer(&mut self, buffer: &mut [i16], sample_rate: u32) -> usize {
        if self.muted || !self.test_tone_active {
            // Fill with silence
            buffer.fill(0);
            return buffer.len();
        }

        // Generate sine wave test tone
        // Phase accumulator uses fixed-point: 32-bit, where full range = one cycle
        let phase_increment =
            ((u64::from(self.sine_freq) * (1u64 << 32)) / u64::from(sample_rate)) as u32;

        // Process stereo pairs
        let mut i = 0;
        while i + 1 < buffer.len() {
            // Use the fast parabolic fixed-point sine approximation from the audio engine
            let sample = crate::fast_math::fast_sin_fixed(self.sine_phase);

            // Apply volume
            let wet = sample * (f32::from(self.volume) / 255.0);

            // Write stereo (same on both channels), scaling float back to i16
            let output = (wet * 32767.0) as i16;
            buffer[i] = output;
            buffer[i + 1] = output;

            self.sine_phase = self.sine_phase.wrapping_add(phase_increment);
            i += 2;
        }

        buffer.len()
    }

    fn is_active(&self) -> bool {
        self.test_tone_active
    }
}

/// A minimal no-op [`crate::graph::GraphNode`] used as a placeholder when the real
/// node is moved out of an [`crate::commands::UndoAction`] during undo.
///
/// This type exists so that `CommandHistory::undo()` can swap a real node
/// out of a `NodeDespawned` entry without leaving the entry in an
/// invalid state.
#[derive(Debug, Default)]
pub struct PlaceholderNode;

impl crate::graph::GraphNode for PlaceholderNode {
    crate::impl_graph_node_as_any!();

    fn definition(&self) -> crate::graph::NodeDefinition {
        crate::graph::NodeDefinition {
            name: alloc::string::String::from("Placeholder"),
            inputs: alloc::vec![],
            outputs: alloc::vec![],
        }
    }

    fn process_buffer(
        &mut self,
        _inputs: crate::graph::DataBatch,
        _frames: usize,
        _pool: &mut crate::buffer_pool::AudioBufferPool,
        _ctx: &crate::graph::ProcessContext<'_>,
    ) -> crate::graph::DataBatch {
        crate::graph::DataBatch::default()
    }
}
