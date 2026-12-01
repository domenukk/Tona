//! [`AutomationBuffer`] — single-channel dense automation data.

use super::audio_buffer::AudioBuffer;
use crate::buffer_pool::{AudioBufferPool, PooledBuffer};

/// A buffer containing automation data.
/// Always 1 channel, always dense (1 sample per buffer frame).
#[derive(Debug, Clone)]
pub struct AutomationBuffer {
    pub audio: AudioBuffer,
}

impl AutomationBuffer {
    #[must_use]
    pub fn new(buffer: PooledBuffer<f32>) -> Self {
        Self {
            audio: AudioBuffer::from_pooled(buffer, 1),
        }
    }

    #[must_use]
    pub fn as_raw(&self) -> &[f32] {
        self.audio.as_raw()
    }

    pub fn as_raw_mut(&mut self) -> &mut [f32] {
        self.audio.as_raw_mut()
    }

    #[must_use]
    pub fn clone_with_pool(&self, pool: &mut AudioBufferPool) -> Self {
        Self {
            audio: self.audio.clone_with_pool(pool),
        }
    }

    pub fn recycle(self, pool: &mut AudioBufferPool) {
        pool.return_audio_buffer(self.audio);
    }

    #[must_use]
    pub const fn as_audio_buffer(&self) -> &AudioBuffer {
        &self.audio
    }
}
