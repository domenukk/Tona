use alloc::vec::Vec;

pub mod dag_pool;
pub use dag_pool::{
    DEADLINE_CHECK_STRIDE, DEFAULT_PARALLEL_DEADLINE_RATIO, DagBuildError, DagSchedule,
    DagTaskNode, MAX_SPIN_ITERATIONS, MIN_PARALLEL_DEADLINE_MICROS, ParallelExecStatus,
};
pub mod types;
pub use types::*;
pub mod state;
pub use state::*;

pub use crate::deferred_drop::{
    AudioDeferredDropCollector, DEFAULT_DEFERRED_DROP_CAPACITY, DeferredDropConsumer,
    DeferredDropItem, DeferredDropProducer, deferred_drop_ring,
};
pub mod dj_quantize;
pub use dj_quantize::*;
pub mod rt_os;
pub use rt_os::*;
pub mod input_capture;
pub use input_capture::*;
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub mod parallel;
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub mod parallel_chains;

use hashbrown::HashMap;

/// Lock-free, deadline-bounded audio worker thread pool and DAG execution facade.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub mod thread_pool {
    pub use super::dag_pool::{
        AudioThreadPool, DEADLINE_CHECK_STRIDE, DEFAULT_PARALLEL_DEADLINE_RATIO, DagBuildError,
        DagSchedule, DagTaskNode, MAX_SPIN_ITERATIONS, MIN_PARALLEL_DEADLINE_MICROS,
        ParallelExecStatus, PoolJob,
    };
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub use dag_pool::{AudioThreadPool, PoolJob};

#[cfg(feature = "std")]
pub use crate::ProcessContext;
use crate::{
    DataBatch, DataType, DataValue, GraphNode, NodeDefinition, NodeId,
    commands::{AudioCommand, UndoAction},
    graph::{DenseNodeId, ExecutionUnit, GraphMessage, RenderExecutionUnit},
    routing::ResolvedSendRouting,
};

pub const MIN_WEIGHT_FOR_PARALLEL_LAYER: u32 = 16;
/// Minimum audio block length (in frames) required to amortize waking OS worker threads.
/// Sub-64-frame control/MIDI micro-slices execute inline in hot L1 cache on the audio thread.
pub const MIN_PARALLEL_BLOCK_FRAMES: usize = 64;

pub mod allocations;
pub mod commands;
pub mod dj_automix;
pub mod dj_decoder;
pub mod dj_phrasing;
pub mod execution;
#[cfg(test)]
pub mod execution_tests;
#[cfg(test)]
pub mod execution_tests_jit;
#[cfg(test)]
pub mod execution_tests_lifecycle;
pub mod metadata;
pub mod modulation_runtime;

pub mod jack_pipewire;
pub mod latency;
pub mod routing;
pub mod subsystem_pruning;
