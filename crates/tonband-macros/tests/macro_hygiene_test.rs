//! Gate R hygiene, `#[group_ports]` borrowed `Asset`/`MemoryBuffer`, aliased crate-path,
//! `#![deny(unexpected_cfgs)]`, and polymorphic `typetag` `NodeState` roundtrip tests
//! for `tonband-macros`.

#![deny(unexpected_cfgs)]

extern crate tonband as aliased_engine;

mod unimported_prelude_scope {
    // Deliberately omit `Vec`, `String`, `Box`, `vec!`, `format!`, `serde`, `typetag`, and `spin`
    // to prove `#[audio_node]` and `#[derive(ParamEnum)]` expand hygienically through `tonband`.
    use tonband::prelude::*;

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ParamEnum)]
    pub enum FilterSlope {
        #[default]
        #[param_enum(tag = "12db", aliases = ["two_pole", "gentle"])]
        Gentle12,
        #[param_enum(tag = "24db", aliases = "four_pole, steep")]
        Steep24,
    }

    #[audio_node]
    #[derive(Debug, Default)]
    #[node(
        name = "HygienicGain",
        doc = "docs/modules/hygienic_gain.md",
        bypassable
    )]
    #[inputs(
        audio_in(Audio, required, doc = "Stereo input"),
        trim(
            Control,
            min = 0.0,
            max = 2.0,
            default = 1.0,
            label = "Trim",
            doc = "Gain trim"
        )
    )]
    #[outputs(audio_out(Audio, required, doc = "Scaled stereo output"))]
    pub struct HygienicGainNode {
        #[parameter(label = "Slope", enum_type = FilterSlope, default = 0.0)]
        pub slope: f32,
        #[parameter(label = "Mode", labels = ["Clean", "Warm"], default = 0.0)]
        pub mode: f32,
    }

    impl HygienicGainNode {
        pub fn process(
            &self,
            inputs: HygienicGainNodeInputs<'_>,
            outputs: &mut HygienicGainNodeOutputsWriter<'_>,
            frames: usize,
            pool: &mut AudioBufferPool,
            ctx: &ProcessContext<'_>,
        ) {
            let mut out = pool.get_audio_buffer(frames, ctx.channels);
            let scale = match self.slope_enum() {
                FilterSlope::Gentle12 => 1.0_f32,
                FilterSlope::Steep24 => 0.5_f32,
            };
            if let Some(in_buf) = inputs.audio_in {
                for (i, (dst, &src)) in out
                    .as_raw_mut()
                    .iter_mut()
                    .zip(in_buf.as_raw().iter())
                    .enumerate()
                {
                    let frame_idx = i / ctx.channels.max(1);
                    *dst = src * inputs.trim.at(frame_idx) * scale;
                }
            } else {
                out.as_raw_mut().fill(0.0);
            }
            outputs.set_audio_out(out, pool);
        }
    }
}

mod borrowed_group_ports_scope {
    use tonband::prelude::*;

    #[audio_node]
    #[derive(Debug)]
    #[node(
        name = "BorrowedGroupProbe",
        doc = "docs/modules/borrowed_group_probe.md"
    )]
    #[inputs(
        trigger(Control, doc = "Trigger level"),
        shared_lut(Asset, doc = "Static asset alongside group ports")
    )]
    #[group(name = "layer", count = "2")]
    #[group_ports(
        sample(Asset, prefix = "sample_", doc = "Shared asset buffer"),
        scratch(
            MemoryBuffer,
            prefix = "scratch_",
            doc = "Shared mutable memory buffer"
        ),
        bus_audio(Audio, prefix = "bus_audio_", doc = "Per-layer audio input"),
        bus_auto(Automation, prefix = "bus_auto_", doc = "Per-layer automation buffer"),
        bus_any(Any, prefix = "bus_any_", doc = "Per-layer wildcard payload"),
        gain(
            Control,
            prefix = "gain_",
            min = 0.0,
            max = 2.0,
            default = 1.0,
            field = "layer_gains",
            doc = "Layer gain"
        )
    )]
    #[outputs(out(Audio, required, doc = "Mixed layer output"))]
    pub struct BorrowedGroupProbeNode {
        pub layer_gains: [f32; 2],
    }

    impl Default for BorrowedGroupProbeNode {
        fn default() -> Self {
            Self {
                layer_gains: [1.0, 0.5],
            }
        }
    }

    impl BorrowedGroupProbeNode {
        pub fn process(
            &self,
            inputs: BorrowedGroupProbeNodeInputs<'_>,
            outputs: &mut BorrowedGroupProbeNodeOutputsWriter<'_>,
            frames: usize,
            pool: &mut AudioBufferPool,
            ctx: &ProcessContext<'_>,
        ) {
            // Allocate from `pool` BEFORE iterating `inputs.layer` to exercise Stacked Borrows safety.
            let mut out = pool.get_audio_buffer(frames, ctx.channels);
            out.as_raw_mut().fill(0.0);
            let trig = inputs.trigger.unwrap_or(1.0);
            let lut_bias = inputs
                .shared_lut
                .and_then(|arc| arc.first().copied())
                .unwrap_or(0.0);
            for (layer_idx, layer) in inputs.layer.enumerate() {
                let g = layer.gain.unwrap_or(self.layer_gains[layer_idx]) * trig;
                let asset_head = layer
                    .sample
                    .and_then(|arc| arc.first().copied())
                    .unwrap_or(0.0);
                let mem_head = layer
                    .scratch
                    .and_then(|arc| arc.lock().first().copied())
                    .unwrap_or(0.0);
                let audio_head = match layer.bus_audio {
                    Some(buf) => {
                        let v = buf.as_raw().first().copied().unwrap_or(0.0);
                        pool.return_audio_buffer(buf);
                        v
                    }
                    None => 0.0,
                };
                let auto_tail = match layer.bus_auto {
                    Some(auto_buf) => {
                        let v = auto_buf.as_raw().last().copied().unwrap_or(0.0);
                        pool.return_audio_buffer(auto_buf.audio);
                        v
                    }
                    None => 0.0,
                };
                let any_bonus = match layer.bus_any {
                    Some(DataValue::Midi(midi_buf)) => {
                        let n = midi_buf.len() as f32 * 0.01;
                        pool.return_midi_buffer(midi_buf);
                        n
                    }
                    Some(other) => {
                        other.recycle(pool);
                        0.0
                    }
                    None => 0.0,
                };
                let sum =
                    (asset_head + mem_head + audio_head + auto_tail + any_bonus) * g + lut_bias;
                for s in out.as_raw_mut().iter_mut() {
                    *s += sum;
                }
            }
            outputs.set_out(out, pool);
        }
    }
}

mod aliased_crate_scope {
    use crate::aliased_engine::{ParamEnum, audio_node};

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ParamEnum)]
    #[param_enum(crate = "::aliased_engine")]
    pub enum AliasedWave {
        #[default]
        Sine,
        Triangle,
    }

    #[audio_node]
    #[derive(Debug, Default)]
    #[node(
        name = "AliasedOsc",
        doc = "docs/modules/aliased_osc.md",
        crate = "::aliased_engine",
        source
    )]
    #[outputs(out(Audio, required, doc = "Generated tone"))]
    pub struct AliasedOscNode {
        #[parameter(label = "Wave", enum_type = AliasedWave, default = 0.0)]
        pub wave: f32,
    }

    impl AliasedOscNode {
        pub fn process(
            &self,
            _inputs: AliasedOscNodeInputs<'_>,
            outputs: &mut AliasedOscNodeOutputsWriter<'_>,
            frames: usize,
            pool: &mut crate::aliased_engine::AudioBufferPool,
            ctx: &crate::aliased_engine::ProcessContext<'_>,
        ) {
            let mut out = pool.get_audio_buffer(frames, ctx.channels);
            let wave = match ctx
                .param_slice(Self::PARAM_IDX_WAVE)
                .and_then(|s| s.first().copied())
            {
                Some(v) => AliasedWave::from_param(self.wave + v),
                None => self.wave_enum(),
            };
            let level = match wave {
                AliasedWave::Sine => 0.25_f32,
                AliasedWave::Triangle => 0.75_f32,
            };
            out.as_raw_mut().fill(level);
            outputs.set_out(out, pool);
        }
    }
}

#[test]
fn hygienic_node_and_polymorphic_typetag_state_roundtrip() {
    use tonband::{data_model::NodeState, prelude::*};
    use unimported_prelude_scope::{FilterSlope, HygienicGainNode, HygienicGainState};

    assert_eq!(
        FilterSlope::from_tag("two_pole"),
        Some(FilterSlope::Gentle12)
    );
    assert_eq!(FilterSlope::from_tag("steep"), Some(FilterSlope::Steep24));

    let mut node = HygienicGainNode {
        trim: 1.5,
        slope: 1.0,
        mode: 0.0,
    };
    assert_eq!(node.definition().name, "HygienicGain");
    assert_eq!(node.parameters().len(), 3);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 48_000.0,
        ..Default::default()
    };
    let mut in_buf = pool.get_audio_buffer(4, 2);
    in_buf.as_raw_mut().fill(0.4);
    let mut batch = node.create_input_batch(&mut pool);
    batch.push(DataValue::Audio(in_buf));
    batch.push(DataValue::None);
    let out_batch = node.process_buffer(batch, 4, &mut pool, &ctx);
    let out_audio = out_batch[0].as_audio().expect("audio output");
    for &sample in out_audio.as_raw() {
        assert!(
            (sample - 0.3).abs() < 1.0e-6,
            "expected 0.4 * 1.5 * 0.5 = 0.3, got {sample}"
        );
    }
    out_batch.return_to_pool(&mut pool);

    // Verify polymorphic `Box<dyn NodeState>` JSON serialization via `typetag` without downstream `serde`/`typetag` deps.
    let mut boxed_state: Box<dyn NodeState> = Box::new(HygienicGainState {
        trim: 1.25,
        slope: 1.0,
        mode: 1.0,
    });
    let idx = boxed_state.parameter_index("trim").expect("trim index");
    boxed_state.set_parameter_fast(idx, 1.75);
    let clone_boxed = boxed_state.clone_box();
    assert_eq!(clone_boxed.module_name(), "HygienicGain");
    assert_eq!(clone_boxed.get_parameter_fast(idx), Some(1.75));
    let raw_json = tonband::data_model::serialize_node_state_json(&*boxed_state)
        .expect("serialize polymorphic NodeState via typetag");
    let restored = tonband::data_model::deserialize_node_state_json(&raw_json)
        .expect("deserialize polymorphic NodeState via typetag");
    assert_eq!(restored.module_name(), "HygienicGain");
    assert_eq!(restored.get_parameter_fast(idx), Some(1.75));
}

#[test]
fn borrowed_asset_and_memory_buffer_group_ports_execute_cleanly() {
    use std::sync::Arc;

    use borrowed_group_ports_scope::BorrowedGroupProbeNode;
    use tonband::{prelude::*, spin::Mutex};

    let mut node = BorrowedGroupProbeNode::default();
    let def = node.definition();
    assert_eq!(def.inputs.len(), 2 + 2 * 6);
    assert_eq!(node.parameters().len(), 2);
    // Both `{prefix}{i}` (`"gain_1"`) and `{name}{i}` (`"gain1"`) resolve cleanly.
    node.set_parameter("gain_1", DataValue::Control(2.0));
    assert_eq!(node.get_parameter("gain_1"), Some(DataValue::Control(2.0)));
    assert_eq!(node.get_parameter("gain1"), Some(DataValue::Control(2.0)));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 48_000.0,
        ..Default::default()
    };

    let shared_lut = Arc::new(vec![0.01_f32]);
    let asset0 = Arc::new(vec![0.25_f32, 0.5]);
    let asset1 = Arc::new(vec![0.10_f32, 0.2]);
    let mem0 = Arc::new(Mutex::new(vec![0.05_f32]));
    let mem1 = Arc::new(Mutex::new(vec![0.15_f32]));
    let mut audio0 = pool.get_audio_buffer(4, 1);
    audio0.as_raw_mut().fill(0.02);
    let mut auto_raw1 = pool.get_audio_buffer(4, 1);
    auto_raw1
        .as_raw_mut()
        .copy_from_slice(&[0.0, 0.0, 0.0, 0.05]);
    let mut midi0 = pool.get_midi_buffer();
    midi0.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });

    let mut inputs = node.create_input_batch(&mut pool);
    inputs.push(DataValue::Control(1.0)); // static `trigger`
    inputs.push(DataValue::Asset(shared_lut)); // static `shared_lut`
    // Group port 0 (`sample`): layer 0, layer 1
    inputs.push(DataValue::Asset(asset0));
    inputs.push(DataValue::Asset(asset1));
    // Group port 1 (`scratch`): layer 0, layer 1
    inputs.push(DataValue::MemoryBuffer(mem0));
    inputs.push(DataValue::MemoryBuffer(mem1));
    // Group port 2 (`bus_audio`): layer 0, layer 1
    inputs.push(DataValue::Audio(audio0));
    inputs.push(DataValue::None);
    // Group port 3 (`bus_auto`): layer 0, layer 1 (preserves frame 3 = 0.05!)
    inputs.push(DataValue::None);
    inputs.push(DataValue::Automation(tonband::graph::AutomationBuffer {
        audio: auto_raw1,
    }));
    // Group port 4 (`bus_any`): layer 0 Midi(1 event => +0.01), layer 1 None
    inputs.push(DataValue::Midi(midi0));
    inputs.push(DataValue::None);
    // Group port 5 (`gain`): layer 0 override, layer 1 fallback (`2.0`)
    inputs.push(DataValue::Control(1.0));
    inputs.push(DataValue::None);

    let out_batch = node.process_buffer(inputs, 4, &mut pool, &ctx);
    let out_audio = out_batch[0].as_audio().expect("audio output");
    // Layer 0: (0.25 + 0.05 + 0.02 + 0.00 + 0.01) * 1.0 + 0.01 = 0.34
    // Layer 1: (0.10 + 0.15 + 0.00 + 0.05 + 0.00) * 2.0 + 0.01 = 0.61 => total 0.95
    for &sample in out_audio.as_raw() {
        assert!(
            (sample - 0.95).abs() < 1.0e-5,
            "expected 0.95, got {sample}"
        );
    }
    out_batch.return_to_pool(&mut pool);
}

#[test]
fn aliased_crate_override_executes_cleanly() {
    use aliased_crate_scope::{AliasedOscNode, AliasedWave};
    use tonband::prelude::*;

    assert_eq!(AliasedWave::COUNT, 2);
    let mut node = AliasedOscNode { wave: 1.0 };
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 2,
        sample_rate: 48_000.0,
        ..Default::default()
    };
    let inputs = node.create_input_batch(&mut pool);
    let out = node.process_buffer(inputs, 8, &mut pool, &ctx);
    assert_eq!(out[0].as_audio().expect("audio").as_raw()[0], 0.75);
    out.return_to_pool(&mut pool);
}

mod wrapper_and_state_scope {
    use tonband::prelude::*;

    // Shadow `Option` in scope to prove `impl_node_state!` Variant 3 uses `::core::option::Option`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Option;
    pub const SHADOW_PROOF: Option = Option;

    #[derive(Debug, Clone, Default, tonband::serde::Serialize, tonband::serde::Deserialize)]
    #[serde(crate = "::tonband::serde")]
    pub struct ManualProbeState {
        pub cutoff: f32,
        pub resonance: f32,
    }

    tonband::impl_node_state!(
        ManualProbeState,
        "ManualProbe",
        params { cutoff, resonance }
    );

    #[audio_node]
    #[derive(Debug)]
    #[node(
        name = "MinimalWrapper",
        doc = "docs/modules/minimal_wrapper.md",
        transparent_wrapper = "inner",
        bypassable
    )]
    pub struct MinimalWrapperNode {
        pub inner: Box<dyn GraphNode>,
        #[parameter(label = "Trim", min = 0.0, max = 2.0, default = 1.0)]
        pub trim: f32,
        pub last_inner_param0: ::core::option::Option<f32>,
    }

    impl MinimalWrapperNode {
        pub fn process_buffer_impl(
            &mut self,
            inputs: DataBatch,
            frames: usize,
            pool: &mut AudioBufferPool,
            ctx: &ProcessContext<'_>,
        ) -> DataBatch {
            self.last_inner_param0 = ctx
                .get_parameter_slice_by_idx(0)
                .and_then(|s| s.first().copied());
            let mut out = self.inner.process_buffer(inputs, frames, pool, ctx);
            if let ::core::option::Option::Some(DataValue::Audio(buf)) = out.get_mut(0) {
                for s in buf.as_raw_mut() {
                    *s *= self.trim;
                }
            }
            out
        }
    }
}

#[test]
fn wrapper_delegation_param_slices_restore_and_nan_text_rejection() {
    use tonband::{data_model::NodeState, prelude::*};
    use unimported_prelude_scope::HygienicGainNode;
    use wrapper_and_state_scope::{ManualProbeState, MinimalWrapperNode, SHADOW_PROOF};

    assert_eq!(SHADOW_PROOF, wrapper_and_state_scope::Option);

    // 1. ParameterDefinition::text_to_value rejects "NaN" and "inf"
    let def = ParameterDefinition::new("gain", "Gain", 0.0, 2.0, 1.0);
    assert_eq!(def.text_to_value("NaN"), None);
    assert_eq!(def.text_to_value("inf"), None);
    assert_eq!(def.text_to_value("-inf"), None);
    assert_eq!(def.text_to_value("1.25"), Some(1.25));

    // 2. Variant 3 `impl_node_state!` rejects NaN and works with shadowed `Option`
    let mut manual_state = ManualProbeState {
        cutoff: 1000.0,
        resonance: 0.4,
    };
    let c_idx = manual_state.parameter_index("cutoff").expect("cutoff idx");
    manual_state.set_parameter_fast(c_idx, f32::NAN);
    assert_eq!(manual_state.get_parameter_fast(c_idx), Some(1000.0));
    manual_state.set_parameter_fast(c_idx, 2200.0);
    assert_eq!(manual_state.get_parameter_fast(c_idx), Some(2200.0));

    // 3. `ctx.param_slices` direct modulation restores mutated struct field after `process_buffer`
    let mut gain_node = HygienicGainNode {
        trim: 1.0,
        slope: 0.0,
        mode: 0.0,
    };
    let trim_idx = HygienicGainNode::PARAM_IDX_TRIM;
    gain_node.set_parameter_fast(trim_idx, 0.75);
    let mod_slice = [0.25_f32; 4];
    let mut param_slices_arr: [Option<&[f32]>; 32] = [None; 32];
    param_slices_arr[trim_idx as usize] = Some(&mod_slice);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: 48_000.0,
        param_slices: &param_slices_arr,
        ..Default::default()
    };
    gain_node.trim = 1.9; // simulate mutation prior/inside modulation check
    gain_node.set_parameter_fast(trim_idx, 0.75);
    let mut in_buf = pool.get_audio_buffer(4, 1);
    in_buf.as_raw_mut().fill(1.0);
    let mut batch = gain_node.create_input_batch(&mut pool);
    batch.push(DataValue::Audio(in_buf));
    batch.push(DataValue::None);
    let out = gain_node.process_buffer(batch, 4, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    assert_eq!(gain_node.trim, 0.75);

    // 4. Minimal `transparent_wrapper` compiles without private `*_impl` methods and exposes wrapper `#[parameter]`
    let mut wrapped = MinimalWrapperNode {
        inner: Box::new(aliased_crate_scope::AliasedOscNode { wave: 1.0 }),
        trim: 0.5,
        last_inner_param0: None,
    };
    wrapped.activate(48_000.0, 64);
    wrapped.reset();
    wrapped.flush();
    wrapped.deactivate();
    assert!(wrapped.can_auto_bypass());
    assert_eq!(wrapped.parameters().len(), 2);
    assert_eq!(wrapped.latency_samples(), 0);
    wrapped.set_parameter("trim", DataValue::Control(0.4));
    assert_eq!(wrapped.get_parameter("trim"), Some(DataValue::Control(0.4)));
    wrapped.set_parameter_fast(MinimalWrapperNode::PARAM_IDX_TRIM, 0.5);
    assert_eq!(
        wrapped.get_parameter_fast(MinimalWrapperNode::PARAM_IDX_TRIM),
        Some(0.5)
    );
    wrapped.set_parameter_fast(1, 0.0);
    assert_eq!(wrapped.get_parameter_fast(1), Some(0.0));
    let w_out = wrapped.process_buffer(
        DataBatch::default(),
        4,
        &mut pool,
        &ProcessContext::default(),
    );
    assert!((w_out[0].as_audio().expect("audio").as_raw()[0] - 0.125).abs() < 1.0e-6);
    w_out.return_to_pool(&mut pool);

    // Regime (a): `param_slices` + mirrored `ctx.parameters` (matching `AudioEngine`):
    // `trim` (min=0, max=2, base=0.5) + mod 0.8*2.0 = 2.1 -> clamped 2.0 (vs raw clobber 0.8),
    // inner `idx = 1` (`AliasedOscNode::wave` min=0, max=2, base=0.0) + mod 1.0*2.0 -> clamped 2.0 (Triangle = 0.75) => 2.0 * 0.75 = 1.5
    let wrapper_trim_mod = [0.8_f32; 4];
    let inner_wave_mod = [1.0_f32; 4];
    let mut w_slices: [Option<&[f32]>; 32] = [None; 32];
    w_slices[0] = Some(&wrapper_trim_mod);
    w_slices[1] = Some(&inner_wave_mod);
    let mirrored_params: [(usize, &[f32]); 2] = [(0, &wrapper_trim_mod), (1, &inner_wave_mod)];
    let w_ctx = ProcessContext {
        channels: 1,
        sample_rate: 48_000.0,
        param_slices: &w_slices,
        parameters: &mirrored_params,
        ..Default::default()
    };
    let w_mod_out = wrapped.process_buffer(DataBatch::default(), 4, &mut pool, &w_ctx);
    assert!((w_mod_out[0].as_audio().expect("audio").as_raw()[0] - 1.5).abs() < 1.0e-6);
    w_mod_out.return_to_pool(&mut pool);
    assert_eq!(wrapped.last_inner_param0, Some(1.0));
    assert_eq!(wrapped.get_parameter_fast(0), Some(0.5));
    assert_eq!(wrapped.get_parameter_fast(1), Some(0.0));

    // Regime (b): local-index `parameters`-only caller (`param_slices` all `None`, `parameter_registry` empty)
    let params_only_ctx = ProcessContext {
        channels: 1,
        sample_rate: 48_000.0,
        parameters: &mirrored_params,
        ..Default::default()
    };
    let b_out = wrapped.process_buffer(DataBatch::default(), 4, &mut pool, &params_only_ctx);
    assert!((b_out[0].as_audio().expect("audio").as_raw()[0] - 0.5).abs() < 1.0e-6);
    b_out.return_to_pool(&mut pool);
    assert_eq!(wrapped.last_inner_param0, Some(1.0));
    assert_eq!(wrapped.get_parameter_fast(0), Some(0.5));

    // Regime (c): legacy `parameter_registry` non-empty (`param_slices` all `None`) does not spuriously modulate wrapper `idx = 0`
    let reg = [tonband::data_model::ParameterId::Custom(
        "inner_custom".into(),
    )];
    let legacy_params: [(usize, &[f32]); 1] = [(0, &wrapper_trim_mod)];
    let legacy_ctx = ProcessContext {
        channels: 1,
        sample_rate: 48_000.0,
        parameters: &legacy_params,
        parameter_registry: &reg,
        ..Default::default()
    };
    let c_out = wrapped.process_buffer(DataBatch::default(), 4, &mut pool, &legacy_ctx);
    assert!((c_out[0].as_audio().expect("audio").as_raw()[0] - 0.125).abs() < 1.0e-6);
    assert_eq!(wrapped.last_inner_param0, Some(0.8));
    c_out.return_to_pool(&mut pool);
}
