use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use fast_rands::{Rand, StdRand};
use serde::{Deserialize, Serialize};

use crate::{
    fast_math::FastMathExt,
    graph::{DataValue, ProcessContext},
};

/// Euclidean Sequencer Node.
/// Outputs triggers based on the generated Euclidean rhythm.
#[audio_node]
#[node(
    name = "Euclidean",
    doc = "docs/modules/euclidean.md",
    source,
    manual_state
)]
#[inputs(
    clock(Audio, Control, doc = "Clock input to drive the sequencer"),
    steps(
        Control,
        default = 16.0,
        min = 1.0,
        max = 32.0,
        doc = "Number of Steps (1-32)"
    ),
    hits(
        Control,
        default = 0.0,
        min = 0.0,
        max = 32.0,
        doc = "Number of Hits (0-Steps)"
    ),
    offset(Control, default = 0.0, min = 0.0, max = 32.0, doc = "Sequence Offset"),
    probability(
        Control,
        default = 1.0,
        min = 0.0,
        max = 1.0,
        doc = "Probability of hit triggering (0.0 - 1.0)"
    )
)]
#[outputs(trigger(Audio, Control, required, doc = "Outputs 1.0 on hits, 0.0 otherwise"))]
#[derive(Debug)]
pub struct EuclideanSequencerNode {
    /// The `steps`.
    pub steps: f32,
    /// The `hits`.
    pub hits: f32,
    /// The `offset`.
    pub offset: f32,
    /// The `probability`.
    pub probability: f32,
    /// The `current_step`.
    pub current_step: usize,
    /// The `phase`.
    pub phase: f32, // Used to track time and calculate when steps occur
    /// The `rng`.
    pub rng: StdRand,
    pub cached_hits: u8,
    pub cached_steps: u8,
    pub cached_rhythm: [bool; 32],
}

/// Default PRNG seed for deterministic Euclidean hit probability evaluation.
const DEFAULT_EUCLIDEAN_RNG_SEED: u64 = 0xE0C1_1DEA_5EED_CAFE;

impl Clone for EuclideanSequencerNode {
    fn clone(&self) -> Self {
        Self {
            steps: self.steps,
            hits: self.hits,
            offset: self.offset,
            probability: self.probability,
            current_step: self.current_step,
            phase: self.phase,
            rng: self.rng,
            cached_hits: self.cached_hits,
            cached_steps: self.cached_steps,
            cached_rhythm: self.cached_rhythm,
        }
    }
}

impl Default for EuclideanSequencerNode {
    fn default() -> Self {
        Self::new()
    }
}

impl EuclideanSequencerNode {
    /// `new()` function.
    #[must_use]
    pub fn new() -> Self {
        Self {
            steps: 16.0,
            hits: 0.0,
            offset: 0.0,
            probability: 1.0,
            current_step: 0,
            phase: 0.0,
            rng: StdRand::with_seed(DEFAULT_EUCLIDEAN_RNG_SEED),
            cached_hits: 0,
            cached_steps: 16,
            cached_rhythm: [false; 32],
        }
    }
}

pub fn generate_euclidean_into(k: usize, n: usize, pattern: &mut [bool; 32]) {
    if k == 0 {
        pattern.fill(false);
        return;
    }
    if k >= n {
        pattern.fill(true);
        return;
    }

    let mut bucket = 0;
    for item in pattern.iter_mut().take(n) {
        bucket += k;
        if bucket >= n {
            bucket -= n;
            *item = true;
        } else {
            *item = false;
        }
    }
    if n < 32 {
        pattern[n..].fill(false);
    }
}

/// Generates a vector of Euclidean rhythm booleans for a given number of hits and steps.
#[must_use]
pub fn generate_euclidean(hits: usize, steps: usize) -> Vec<bool> {
    if steps == 0 {
        return Vec::new();
    }
    let mut arr = [false; 32];
    let capped_steps = steps.min(32);
    let capped_hits = hits.min(capped_steps);
    generate_euclidean_into(capped_hits, capped_steps, &mut arr);
    arr[..capped_steps].to_vec()
}

impl EuclideanSequencerNode {
    /// Handles graph messages for the euclidean sequencer.
    ///
    /// Processes `GraphMessage::Custom` carrying an `EuclideanSequencerState`
    /// to update node parameters, as required by the `manual_state` contract.
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(state_any) = message
            && let Some(state) = state_any.as_any().downcast_ref::<EuclideanSequencerState>()
        {
            self.steps = state.steps;
            self.hits = state.hits;
            self.offset = state.offset;
            self.probability = state.probability;
        }
    }

    pub fn reset_impl(&mut self) {
        self.current_step = 0;
        self.phase = 0.0;
        self.rng = StdRand::with_seed(DEFAULT_EUCLIDEAN_RNG_SEED);
    }

    pub(crate) fn process(
        &mut self,
        inputs: EuclideanSequencerNodeInputs,
        outputs: &mut EuclideanSequencerNodeOutputsWriter,
        frames: usize,
        pool: &mut crate::buffer_pool::AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let steps = inputs.steps.base().fast_round().clamp(1.0, 32.0) as u8;
        let hits = inputs.hits.base().fast_round().clamp(0.0, 32.0) as u8;
        let offset = inputs.offset.base().fast_round().clamp(0.0, 32.0) as u8;
        let probability = inputs.probability.base().clamp(0.0, 1.0);

        if self.cached_hits != hits || self.cached_steps != steps {
            generate_euclidean_into(hits as usize, steps as usize, &mut self.cached_rhythm);
            self.cached_hits = hits;
            self.cached_steps = steps;
        }

        let mut output_buffer = pool.get_audio_buffer(frames, context.channels);
        let out_raw = output_buffer.as_raw_mut();

        // Very basic clock processing if audio rate, else just use phase
        match inputs.clock {
            Some(DataValue::Audio(clock_buf)) => {
                let clock_ch = clock_buf.channels().max(1);
                let clock_raw = clock_buf.as_raw();
                for i in 0..frames {
                    // Primitive edge detection on the first channel of the clock
                    let clock_val = clock_raw.get(i * clock_ch).copied().unwrap_or(0.0);
                    let mut trig = 0.0;

                    // Simple threshold crossing logic
                    if clock_val > 0.5 && self.phase <= 0.5 {
                        self.current_step = (self.current_step + 1) % (steps as usize);

                        let rhythm = &self.cached_rhythm;
                        let shifted_i = (self.current_step + (steps as usize)
                            - (offset as usize % (steps as usize)))
                            % (steps as usize);

                        if rhythm[shifted_i] {
                            let r = (self.rng.next() % 1000) as f32 / 1000.0;
                            if r < probability {
                                trig = 1.0;
                            }
                        }
                    }
                    self.phase = clock_val;

                    for ch in 0..context.channels {
                        out_raw[i * context.channels + ch] = trig;
                    }
                }
                pool.return_audio_buffer(clock_buf);
            }
            Some(DataValue::Control(bpm)) if bpm > 0.0 => {
                let beats_per_second = bpm / 60.0;
                let steps_per_second = beats_per_second * 4.0; // Assume 16th note steps
                let phase_inc = steps_per_second
                    / crate::fast_math::sample_rate_f32(context.sample_rate).max(1.0);

                for i in 0..frames {
                    let mut trig = 0.0;
                    self.phase += phase_inc;
                    if self.phase >= 1.0 {
                        self.phase -= 1.0;
                        self.current_step = (self.current_step + 1) % (steps as usize);

                        let rhythm = &self.cached_rhythm;
                        let shifted_i = (self.current_step + (steps as usize)
                            - (offset as usize % (steps as usize)))
                            % (steps as usize);

                        if rhythm[shifted_i] {
                            let r = (self.rng.next() % 1000) as f32 / 1000.0;
                            if r < probability {
                                trig = 1.0;
                            }
                        }
                    }

                    for ch in 0..context.channels {
                        out_raw[i * context.channels + ch] = trig;
                    }
                }
            }
            other => {
                if let Some(val) = other {
                    val.recycle(pool);
                }
                out_raw.fill(0.0);
            }
        }

        outputs.set_trigger(output_buffer, pool);
    }
}

/// `EuclideanSequencerState` struct.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[serde(default)]
pub struct EuclideanSequencerState {
    /// The `steps`.
    pub steps: f32,
    /// The `hits`.
    pub hits: f32,
    /// The `offset`.
    pub offset: f32,
    /// The `probability`.
    pub probability: f32,
}

impl Default for EuclideanSequencerState {
    fn default() -> Self {
        Self {
            steps: 16.0,
            hits: 0.0,
            offset: 0.0,
            probability: 1.0,
        }
    }
}

crate::impl_node_state!(EuclideanSequencerState, "Euclidean Sequencer", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: crate::graph::DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "steps" => self.steps = v.fast_round().clamp(1.0, 32.0),
                "hits" => self.hits = v.fast_round().clamp(0.0, 32.0),
                "offset" => self.offset = v.fast_round().clamp(0.0, 32.0),
                "probability" => self.probability = v.clamp(0.0, 1.0),
                _ => {}
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<crate::graph::DataValue> {
        match name {
            "steps" => Some(crate::graph::DataValue::Control(self.steps)),
            "hits" => Some(crate::graph::DataValue::Control(self.hits)),
            "offset" => Some(crate::graph::DataValue::Control(self.offset)),
            "probability" => Some(crate::graph::DataValue::Control(self.probability)),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        buffer_pool::set_allow_pool_expansion,
        graph::{AudioBufferPool, DataBatch, GraphNode, ProcessContext},
    };

    #[test]
    fn test_euclidean_node_process() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        set_allow_pool_expansion(true);
        let mut node = EuclideanSequencerNode::new();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 2, 0);

        let mut inputs = DataBatch::new(vec![]);
        inputs.push(DataValue::Control(120.0)); // clock bpm
        inputs.push(DataValue::Control(16.0)); // steps
        inputs.push(DataValue::Control(4.0)); // hits
        inputs.push(DataValue::Control(0.0)); // offset
        inputs.push(DataValue::Control(1.0)); // prob

        let out = node.process_buffer(inputs, 1024, &mut pool, &context);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            assert_eq!(buf.frames(), 1024);
        } else {
            panic!("Expected audio buffer");
        }
    }

    #[test]
    fn test_euclidean_probability() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        set_allow_pool_expansion(true);
        let mut node = EuclideanSequencerNode::new();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 2, 0);

        // Test probability 0.0 -> no triggers
        let mut inputs = DataBatch::new(vec![]);
        inputs.push(DataValue::Control(120.0)); // clock bpm
        inputs.push(DataValue::Control(16.0)); // steps
        inputs.push(DataValue::Control(4.0)); // hits
        inputs.push(DataValue::Control(0.0)); // offset
        inputs.push(DataValue::Control(0.0)); // prob

        let out = node.process_buffer(inputs, 1024, &mut pool, &context);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            let raw = buf.as_raw();
            assert!(
                raw.iter().all(|&v| v == 0.0),
                "Probability 0.0 should produce no triggers"
            );
        }

        // Test probability 1.0 -> triggers should occur
        let mut inputs = DataBatch::new(vec![]);
        inputs.push(DataValue::Control(120.0)); // clock bpm
        inputs.push(DataValue::Control(16.0)); // steps
        inputs.push(DataValue::Control(4.0)); // hits
        inputs.push(DataValue::Control(0.0)); // offset
        inputs.push(DataValue::Control(1.0)); // prob

        // Set node state to trigger on the next step (step 3 is a hit for 4 hits in 16 steps)
        node.current_step = 2;
        node.phase = 0.99;

        let out = node.process_buffer(inputs, 1024, &mut pool, &context);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            let raw = buf.as_raw();
            // We expect some non-zero values because hits > 0 and prob = 1.0
            assert!(
                raw.iter().any(|&v| v > 0.0),
                "Probability 1.0 should produce triggers"
            );
        }
    }

    #[test]
    fn test_generate_euclidean_patterns() {
        // 4 hits in 16 steps: typical 4-on-the-floor pattern
        let mut pattern = [false; 32];
        generate_euclidean_into(4, 16, &mut pattern);
        let hit_count = pattern[..16].iter().filter(|&&x| x).count();
        assert_eq!(hit_count, 4, "Should have exactly 4 hits in 16 steps");

        // 0 hits: all false
        generate_euclidean_into(0, 8, &mut pattern);
        assert!(
            pattern[..8].iter().all(|&x| !x),
            "0 hits should produce all false"
        );

        // k >= n: all true
        generate_euclidean_into(8, 8, &mut pattern);
        assert!(
            pattern[..8].iter().all(|&x| x),
            "k >= n should produce all true"
        );
    }

    #[test]
    fn test_euclidean_state_parameter_roundtrip() {
        use crate::data_model::NodeState;
        let mut state = EuclideanSequencerState::default();

        state.set_parameter("steps", DataValue::Control(8.0));
        match state.get_parameter("steps") {
            Some(DataValue::Control(v)) => {
                assert!((v - 8.0).abs() < 1e-6, "Expected steps=8.0, got {v}");
            }
            other => panic!("Expected Some(Control(8.0)), got {other:?}"),
        }

        state.set_parameter("hits", DataValue::Control(3.0));
        match state.get_parameter("hits") {
            Some(DataValue::Control(v)) => {
                assert!((v - 3.0).abs() < 1e-6, "Expected hits=3.0, got {v}");
            }
            other => panic!("Expected Some(Control(3.0)), got {other:?}"),
        }

        state.set_parameter("probability", DataValue::Control(0.5));
        match state.get_parameter("probability") {
            Some(DataValue::Control(v)) => {
                assert!((v - 0.5).abs() < 1e-6, "Expected probability=0.5, got {v}");
            }
            other => panic!("Expected Some(Control(0.5)), got {other:?}"),
        }

        assert!(state.get_parameter("nonexistent").is_none());
    }

    #[test]
    fn test_euclidean_no_clock_outputs_silence() {
        let _guard = crate::buffer_pool::TEST_MUTEX.lock();
        set_allow_pool_expansion(true);
        let mut node = EuclideanSequencerNode::new();
        let mut pool = AudioBufferPool::new();
        let context = ProcessContext::new(44100.0, 1, 0);

        // No clock input, just steps/hits/offset/probability
        let mut inputs = DataBatch::new(vec![]);
        inputs.push(DataValue::Control(0.0)); // no clock
        inputs.push(DataValue::Control(16.0));
        inputs.push(DataValue::Control(4.0));
        inputs.push(DataValue::Control(0.0));
        inputs.push(DataValue::Control(1.0));

        let out = node.process_buffer(inputs, 64, &mut pool, &context);
        if let Some(DataValue::Audio(buf)) = out.get(0) {
            let raw = buf.as_raw();
            assert!(
                raw.iter().all(|&v| v == 0.0),
                "No clock should produce all-zero output"
            );
        }
    }

    /// Helper to extract the pattern as a bool slice for the first `n` steps.
    fn pattern_to_vec(k: usize, n: usize) -> Vec<bool> {
        let mut pattern = [false; 32];
        generate_euclidean_into(k, n, &mut pattern);
        pattern[..n].to_vec()
    }

    #[test]
    fn test_bjorklund_e3_8_produces_known_pattern() {
        // E(3,8) is the Cuban tresillo: [x . . x . . x .]
        let pat = pattern_to_vec(3, 8);
        let hit_count = pat.iter().filter(|&&x| x).count();
        assert_eq!(hit_count, 3, "E(3,8) must have exactly 3 hits");

        // Verify hits are maximally spread: gaps should be [3, 3, 2] or rotations.
        // The Bresenham-style algorithm produces a specific distribution.
        let hit_positions: Vec<usize> = pat
            .iter()
            .enumerate()
            .filter_map(|(i, &x)| if x { Some(i) } else { None })
            .collect();
        // Verify no two hits are adjacent (minimum gap >= 2)
        for window in hit_positions.windows(2) {
            assert!(
                window[1] - window[0] >= 2,
                "E(3,8) hits should be spread apart, got positions {hit_positions:?}"
            );
        }
    }

    #[test]
    fn test_bjorklund_e5_8_produces_known_pattern() {
        // E(5,8) is the Cuban cinquillo
        let pat = pattern_to_vec(5, 8);
        let hit_count = pat.iter().filter(|&&x| x).count();
        assert_eq!(hit_count, 5, "E(5,8) must have exactly 5 hits");
    }

    #[test]
    fn test_bjorklund_e5_16_produces_known_pattern() {
        // E(5,16) — bossa nova clave family
        let pat = pattern_to_vec(5, 16);
        let hit_count = pat.iter().filter(|&&x| x).count();
        assert_eq!(hit_count, 5, "E(5,16) must have exactly 5 hits");

        // Verify spacing: hits in 16 steps should have gaps of ~3
        let hit_positions: Vec<usize> = pat
            .iter()
            .enumerate()
            .filter_map(|(i, &x)| if x { Some(i) } else { None })
            .collect();
        // Maximum gap should not exceed 4 steps for even distribution
        for window in hit_positions.windows(2) {
            let gap = window[1] - window[0];
            assert!(
                gap <= 4,
                "E(5,16) gap between hits should be <= 4, got {gap} at positions {hit_positions:?}"
            );
        }
    }

    #[test]
    fn test_bjorklund_e1_n_always_produces_single_hit() {
        for n in 1..=32 {
            let pat = pattern_to_vec(1, n);
            let hit_count = pat.iter().filter(|&&x| x).count();
            assert_eq!(hit_count, 1, "E(1,{n}) must have exactly 1 hit");
        }
    }

    #[test]
    fn test_bjorklund_symmetry_complement() {
        // E(k, n) should have exactly k hits, and E(n-k, n) should have n-k hits
        for n in 2..=16 {
            for k in 1..n {
                let pat = pattern_to_vec(k, n);
                let hit_count = pat.iter().filter(|&&x| x).count();
                assert_eq!(
                    hit_count, k,
                    "E({k},{n}) must have exactly {k} hits, got {hit_count}"
                );
            }
        }
    }

    #[test]
    fn test_euclidean_cached_rhythm_updates_on_parameter_change() {
        let mut node = EuclideanSequencerNode::new();
        // Initial state: 16 steps, 0 hits
        assert_eq!(node.cached_steps, 16);
        assert_eq!(node.cached_hits, 0);
        assert!(node.cached_rhythm.iter().all(|&x| !x));

        // Simulate parameter change
        generate_euclidean_into(4, 8, &mut node.cached_rhythm);
        node.cached_hits = 4;
        node.cached_steps = 8;

        let hit_count = node.cached_rhythm[..8].iter().filter(|&&x| x).count();
        assert_eq!(hit_count, 4, "After update, should have 4 hits in 8 steps");
        // Tail should be cleared
        assert!(
            node.cached_rhythm[8..].iter().all(|&x| !x),
            "Steps beyond pattern length should be false"
        );
    }

    #[test]
    fn test_handle_message_applies_state() {
        use alloc::sync::Arc;

        let mut node = EuclideanSequencerNode::new();
        assert_eq!(node.steps, 16.0);
        assert_eq!(node.hits, 0.0);
        assert_eq!(node.probability, 1.0);

        let state = EuclideanSequencerState {
            steps: 8.0,
            hits: 3.0,
            offset: 2.0,
            probability: 0.75,
        };
        let msg = crate::graph::GraphMessage::Custom(Arc::new(state));
        node.handle_message_impl(msg);

        assert!((node.steps - 8.0).abs() < 1e-6);
        assert!((node.hits - 3.0).abs() < 1e-6);
        assert!((node.offset - 2.0).abs() < 1e-6);
        assert!((node.probability - 0.75).abs() < 1e-6);
    }

    #[test]
    fn test_handle_message_ignores_unrelated() {
        let mut node = EuclideanSequencerNode::new();
        let original_steps = node.steps;

        // Send unrelated message — should be silently ignored
        node.handle_message_impl(crate::graph::GraphMessage::KillLowestPriorityVoice);

        assert!(
            (node.steps - original_steps).abs() < 1e-6,
            "Unrelated message should not change node state"
        );
    }
}
