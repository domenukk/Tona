//! Per-stage silence and auto-suspend execution helpers for JIT-compiled node chains.

use super::{FatPtr, JitNodeWrapperFn};
use crate::{
    AudioBufferPool, DataBatch, DataValue, ProcessContext,
    engine::{
        execution::chain::mark_silent_audio_buffers, state::AudioThreadState, types::BufferRef,
    },
};

/// Primary output-port data kind used to synthesize silent buffers when a JIT
/// chain stage auto-suspends, keeping JIT execution bit-identical to the
/// sequential and parallel engine paths.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JitStageOutputKind {
    Empty = 0,
    Audio = 1,
    Midi = 2,
    Control = 3,
    None = 4,
}

impl JitStageOutputKind {
    #[must_use]
    pub const fn from_buffer_ref(buf_ref: Option<&BufferRef>) -> Self {
        match buf_ref {
            None => Self::Empty,
            Some(BufferRef::Audio(_)) => Self::Audio,
            Some(BufferRef::Midi(_)) => Self::Midi,
            Some(BufferRef::Control(_)) => Self::Control,
            Some(_) => Self::None,
        }
    }
}

/// Per-stage metadata and silence counter passed to [`super::jit_compiler::JitChain::call_with_states`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct JitStageState {
    pub node: FatPtr,
    pub silent_samples: usize,
    pub drain_samples: usize,
    pub can_auto_suspend: u8,
    pub no_active_voices: u8,
    pub output_kind: JitStageOutputKind,
    pub track_silence: u8,
}

impl JitStageState {
    pub const ZERO: Self = Self {
        node: FatPtr {
            data: core::ptr::null_mut(),
            vtable: core::ptr::null_mut(),
        },
        silent_samples: 0,
        drain_samples: 0,
        can_auto_suspend: 0,
        no_active_voices: 0,
        output_kind: JitStageOutputKind::Empty,
        track_silence: 0,
    };
}

fn build_silent_stage_output(
    kind: JitStageOutputKind,
    frames: usize,
    channels: usize,
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let cap = usize::from(kind != JitStageOutputKind::Empty);
    let mut batch = pool.get_data_batch(cap);
    match kind {
        JitStageOutputKind::Empty => {}
        JitStageOutputKind::Audio => {
            let mut buf = pool.get_audio_buffer(frames, channels);
            buf.make_silent();
            batch.push(DataValue::Audio(buf));
        }
        JitStageOutputKind::Midi => {
            batch.push(DataValue::Midi(pool.get_midi_buffer()));
        }
        JitStageOutputKind::Control => {
            batch.push(DataValue::Control(0.0));
        }
        JitStageOutputKind::None => {
            batch.push(DataValue::None);
        }
    }
    batch
}

/// Executes one stage of a JIT-compiled node chain with the exact same
/// `auto_suspend`, sub-threshold silence marking, and `silent_samples` tracking
/// as sequential and parallel chain execution.
///
/// # Safety
/// All pointer arguments must be valid, properly aligned pointers owned by the
/// active engine block; ownership of `inputs` is transferred into this call and
/// an initialized `DataBatch` is written to `output`.
pub(super) unsafe extern "C" fn execute_jit_chain_stage(
    wrapper: JitNodeWrapperFn,
    stage: *mut JitStageState,
    inputs: *mut DataBatch,
    frames: usize,
    pool: *mut AudioBufferPool,
    ctx: *const ProcessContext,
    output: *mut DataBatch,
) {
    // SAFETY: Caller guarantees `stage` points to a valid, exclusively owned `JitStageState`.
    let stage = unsafe { &mut *stage };
    // SAFETY: `inputs` is a valid, aligned pointer to an initialized `DataBatch`.
    let any_input_activity = AudioThreadState::has_input_activity(unsafe { &*inputs });
    let is_silent = !any_input_activity && stage.no_active_voices != 0;
    if is_silent && stage.can_auto_suspend != 0 && stage.silent_samples >= stage.drain_samples {
        // SAFETY: Ownership of `inputs` transfers here so its buffers can be recycled.
        let owned_inputs = unsafe { core::ptr::read(inputs) };
        // SAFETY: `pool` is a valid pointer to the engine's `AudioBufferPool`.
        let pool_ref = unsafe { &mut *pool };
        // SAFETY: `ctx` is a valid pointer to the engine's `ProcessContext`.
        let ctx_ref = unsafe { &*ctx };
        owned_inputs.return_to_pool(pool_ref);
        if stage.track_silence != 0 {
            stage.silent_samples += frames;
        }
        let silent =
            build_silent_stage_output(stage.output_kind, frames, ctx_ref.channels, pool_ref);
        // SAFETY: `output` is a valid, aligned, writable slot for `DataBatch`.
        unsafe { core::ptr::write(output, silent) };
        return;
    }
    // SAFETY: `wrapper` and `stage.node` satisfy the `JitNodeWrapperFn` contract.
    unsafe {
        wrapper(
            stage.node.data,
            stage.node.vtable,
            inputs,
            frames,
            pool,
            ctx,
            output,
        );
    }
    // SAFETY: `wrapper` initialized `output`.
    let out_ref = unsafe { &mut *output };
    mark_silent_audio_buffers(out_ref);
    if stage.track_silence != 0 {
        let any_output_activity = AudioThreadState::has_input_activity(out_ref);
        if !is_silent || any_output_activity {
            stage.silent_samples = 0;
        } else {
            stage.silent_samples += frames;
        }
    }
}
