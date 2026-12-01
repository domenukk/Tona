#![cfg(feature = "std")]
#![cfg(not(target_arch = "wasm32"))]
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use tonband::{
    buffer_pool::AudioBufferPool,
    graph::{DataBatch, GraphNode, ProcessContext},
};

#[derive(Debug)]
struct BudgetAwareNode {
    exceeded: Arc<AtomicBool>,
}

impl GraphNode for BudgetAwareNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> tonband::graph::NodeDefinition {
        tonband::graph::NodeDefinition::default()
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        _pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        if ctx.budget_exceeded() {
            self.exceeded.store(true, Ordering::SeqCst);
        }
        inputs
    }
}

#[test]
fn test_timing_budget_exceeded() {
    let context = ProcessContext {
        active_take: None,
        budget_micros: 50_000,
        budget_start_time: Some(Instant::now()),
        ..ProcessContext::default()
    };

    // Initially not exceeded
    assert!(!context.budget_exceeded());

    // Wait for budget to expire
    thread::sleep(Duration::from_millis(60));

    // Should be exceeded now
    assert!(context.budget_exceeded());
}

#[test]
fn test_node_respects_budget() {
    let exceeded = Arc::new(AtomicBool::new(false));
    let mut node = BudgetAwareNode {
        exceeded: exceeded.clone(),
    };

    let mut pool = AudioBufferPool::new();
    let inputs = pool.get_data_batch(0);

    let context = ProcessContext {
        active_take: None,
        budget_micros: 100_000,
        budget_start_time: Some(Instant::now()),
        ..ProcessContext::default()
    };

    // Process immediately, should not exceed
    node.process_buffer(inputs, 128, &mut pool, &context);
    assert!(!exceeded.load(Ordering::SeqCst));

    // Wait for budget to expire
    thread::sleep(Duration::from_millis(120));

    let inputs = pool.get_data_batch(0);
    // Process again, should exceed
    node.process_buffer(inputs, 128, &mut pool, &context);
    assert!(exceeded.load(Ordering::SeqCst));
}
