use tonband::{
    buffer_pool::AudioBufferPool,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext, Transport},
};

pub struct TestHarness {
    pub pool: AudioBufferPool,
    pub transport: Transport,
    pub sample_rate: f64,
    pub channels: usize,
    pub delta_time: f32,
    pub parameter_registry: Vec<tonband::data_model::ParameterId>,
    pub hardware_input: Option<tonband::graph::AudioBuffer>,
}

impl TestHarness {
    pub fn new() -> Self {
        // Default context with 44.1kHz, stereo, unlimited budget
        let transport = Transport {
            bpm: 120.0,
            ..Transport::default()
        };
        tonband::buffer_pool::set_allow_pool_expansion(true);
        Self {
            pool: AudioBufferPool::new(),
            transport,
            sample_rate: 44_100.0,
            channels: 2,
            delta_time: 1.0 / 44_100.0,
            parameter_registry: vec![],
            hardware_input: None,
        }
    }

    pub fn with_sample_rate(mut self, sample_rate: f32) -> Self {
        self.sample_rate = f64::from(sample_rate);
        self.delta_time = 1.0 / sample_rate;
        self
    }

    pub const fn with_channels(mut self, channels: usize) -> Self {
        self.channels = channels;
        self
    }

    pub const fn set_playing(&mut self, playing: bool) {
        self.transport.playing = playing;
    }

    pub fn process(
        &mut self,
        node: &mut dyn GraphNode,
        inputs: Vec<DataValue>,
        frames: usize,
    ) -> Vec<DataValue> {
        let batch = DataBatch::new(inputs);
        let context = ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: self.sample_rate,
            transport: &self.transport,
            delta_time: self.delta_time,
            channels: self.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: self.hardware_input.as_ref(),
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &self.parameter_registry,
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };

        let output_batch = node.process_buffer(batch, frames, &mut self.pool, &context);

        if self.transport.playing {
            self.transport.position_samples += frames as i64;
            let delta_seconds = frames as f64 / self.sample_rate;
            let bpm = if self.transport.bpm <= 0.0 {
                120.0
            } else {
                self.transport.bpm
            };
            let delta_beats = delta_seconds * (f64::from(bpm) / 60.0);
            self.transport.position += delta_beats;
        }

        output_batch.into_inner()
    }

    #[expect(
        clippy::unused_self,
        reason = "method-call syntax for 2000+ test call sites; the harness builder is stateless"
    )]
    pub fn create_audio(&self, data: &[f32], channels: usize) -> DataValue {
        DataValue::Audio(tonband::graph::AudioBuffer::from_pooled(
            tonband::buffer_pool::PooledBuffer::new(data.to_vec()),
            channels,
        ))
    }

    #[expect(
        clippy::unused_self,
        reason = "method-call syntax for 2000+ test call sites; the harness builder is stateless"
    )]
    pub const fn create_control(&self, value: f32) -> DataValue {
        DataValue::Control(value)
    }

    pub fn create_midi(&mut self) -> tonband::events::MidiBuffer {
        self.pool.get_midi_buffer()
    }

    // Helper to get raw audio data from a DataValue, applying its internal gain
    pub fn get_audio_data(value: &DataValue) -> Vec<f32> {
        match value {
            DataValue::Audio(buf) => {
                let raw = buf.as_raw();
                let gain = buf.gain;
                if (gain - 1.0).abs() < f32::EPSILON {
                    raw.to_vec()
                } else {
                    raw.iter().map(|&x| x * gain).collect()
                }
            }
            _ => vec![],
        }
    }

    // Helper to check if audio is silent
    pub fn is_silent(value: &DataValue) -> bool {
        match value {
            DataValue::Audio(buf) => buf.as_raw().iter().all(|&s| s.abs() < 1e-6),
            _ => true, // Control/Midi are "silent" in audio terms? Or irrelevant.
        }
    }

    pub fn max_amplitude(value: &DataValue) -> f32 {
        match value {
            DataValue::Audio(buf) => buf.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs())),
            _ => 0.0,
        }
    }
}

#[test]
fn test_harness_functionality() {
    let mut harness = TestHarness::new()
        .with_sample_rate(44_100.0)
        .with_channels(2);
    harness.set_playing(true);

    // Exercise parameter_registry and hardware_input fields.
    assert_eq!(harness.parameter_registry.len(), 0);
    assert!(harness.hardware_input.is_none());

    // Verify the process method exists (used by vst3_real_plugin_test).
    let process_fn: fn(
        &mut TestHarness,
        &mut dyn GraphNode,
        Vec<DataValue>,
        usize,
    ) -> Vec<DataValue> = TestHarness::process;
    assert!(core::mem::size_of_val(&process_fn) > 0);

    let data = vec![0.0];
    let audio = harness.create_audio(&data, 1);
    harness.create_control(1.0);
    harness.create_midi();
    assert!(TestHarness::is_silent(&audio));
    assert_eq!(TestHarness::max_amplitude(&audio), 0.0);
    assert_eq!(TestHarness::get_audio_data(&audio), vec![0.0]);
}
