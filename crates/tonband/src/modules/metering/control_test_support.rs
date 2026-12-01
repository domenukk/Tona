//! Shared harness for unit tests of control-signal outputs on metering and loudness modules.

#![cfg(test)]

use alloc::{string::String, vec::Vec};

use super::CONTROL_OUTPUT_CHANNELS;
use crate::{
    GraphNode,
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
};

pub const CONTROL_TEST_SAMPLE_RATE: f32 = 48_000.0;
pub const CONTROL_TEST_TONE_HZ: f32 = 1_000.0;
/// Block size that does not divide the 4800-frame hop, so hops land mid-block.
pub const CONTROL_TEST_BLOCK_FRAMES: usize = 1_000;
pub const STEREO: usize = 2;
pub const MONO: usize = 1;

/// Peak amplitude of a sine at `dbfs`.
pub fn dbfs_amplitude(dbfs: f32) -> f32 {
    libm::powf(10.0, dbfs / 20.0)
}

/// Interleaved `channels`-wide 1 kHz sine block starting at absolute frame `start_frame`,
/// identical in every channel.
pub fn sine_block(start_frame: usize, frames: usize, channels: usize, amplitude: f32) -> Vec<f32> {
    let phase_step = core::f32::consts::TAU * CONTROL_TEST_TONE_HZ / CONTROL_TEST_SAMPLE_RATE;
    (start_frame..start_frame + frames)
        .flat_map(|frame| {
            let sample = amplitude * libm::sinf(phase_step * frame as f32);
            core::iter::repeat_n(sample, channels)
        })
        .collect()
}

/// Runs one interleaved block through `node` and returns every output port.
pub fn run_block(
    node: &mut dyn GraphNode,
    samples: &[f32],
    channels: usize,
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let frames = samples.len() / channels;
    let mut input = pool.get_audio_buffer(frames, channels);
    input.as_raw_mut()[..samples.len()].copy_from_slice(samples);
    let mut batch = pool.get_data_batch(1);
    batch.push(DataValue::Audio(input));
    let ctx = ProcessContext::new(CONTROL_TEST_SAMPLE_RATE, channels, 0);
    node.process_buffer(batch, frames, pool, &ctx)
}

/// Samples of the control output at `port`.
pub fn control_samples(outputs: &DataBatch, port: usize) -> Vec<f32> {
    match outputs.get(port) {
        Some(DataValue::Audio(control)) => {
            assert_eq!(
                control.channels(),
                CONTROL_OUTPUT_CHANNELS,
                "control outputs are mono"
            );
            control.as_raw().to_vec()
        }
        other => panic!("control output {port} must be an audio-rate buffer, got {other:?}"),
    }
}

/// Feeds `seconds` of sine at `amplitude` and returns the last block's outputs.
pub fn render_sine(
    node: &mut dyn GraphNode,
    seconds: f32,
    channels: usize,
    amplitude: f32,
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let total_frames = (seconds * CONTROL_TEST_SAMPLE_RATE) as usize;
    let mut last = None;
    for start in (0..total_frames).step_by(CONTROL_TEST_BLOCK_FRAMES) {
        let frames = CONTROL_TEST_BLOCK_FRAMES.min(total_frames - start);
        let outputs = run_block(
            node,
            &sine_block(start, frames, channels, amplitude),
            channels,
            pool,
        );
        if let Some(previous) = last.replace(outputs) {
            previous.return_to_pool(pool);
        }
    }
    let Some(final_batch) = last else {
        panic!("render_sine requires at least one block");
    };
    final_batch
}

/// Output port names in declaration order.
pub fn output_names(node: &dyn GraphNode) -> Vec<String> {
    node.definition()
        .outputs
        .into_iter()
        .map(|port| port.name)
        .collect()
}
