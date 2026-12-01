use audio_engine_macros::audio_node;

pub use super::wasm_dsp_state::WasmDspState;
use crate::graph::{AudioBufferPool, ProcessContext};

#[derive(Debug)]
#[audio_node]
#[node(name = "WasmDsp", doc = "docs/modules/wasm_dsp.md", manual_state)]
#[inputs(
    r#in(Audio, required, doc = "Input Signal"),
    param_0(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Parameter 0 Modulation"
    ),
    param_1(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Parameter 1 Modulation"
    ),
    param_2(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Parameter 2 Modulation"
    ),
    param_3(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Parameter 3 Modulation"
    )
)]
#[outputs(out(Audio, required, doc = "Output Signal"))]
pub struct WasmDspNode {
    pub active_wasm: Option<spin::Mutex<WasmContext>>,
    pub param_0: f32,
    pub param_1: f32,
    pub param_2: f32,
    pub param_3: f32,
}

impl Default for WasmDspNode {
    fn default() -> Self {
        Self {
            active_wasm: None,
            param_0: 0.0,
            param_1: 0.0,
            param_2: 0.0,
            param_3: 0.0,
        }
    }
}

/// `WasmContext` struct.
pub struct WasmContext {
    pub store: wasmtime::Store<()>,
    pub instance: wasmtime::Instance,
    pub memory: wasmtime::Memory,
    pub process_func: wasmtime::TypedFunc<(i32, i32, f32), ()>,
    pub in_offset: usize,
    pub out_offset: usize,
    pub params_offset: usize,
}

impl core::fmt::Debug for WasmContext {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WasmContext").finish()
    }
}

#[derive(Debug)]
pub struct WasmCompiledMessage {
    pub engine: wasmtime::Engine,
    pub module: wasmtime::Module,
}

impl WasmDspNode {
    /// Applies a pre-compiled [`WasmCompiledMessage`] delivered via [`crate::graph::GraphMessage::Custom`].
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        if let crate::graph::GraphMessage::Custom(payload) = message
            && let Some(compiled) = payload.as_any().downcast_ref::<WasmCompiledMessage>()
        {
            self.set_wasm_module(compiled.engine.clone(), compiled.module.clone());
        }
    }

    pub fn set_wasm_module(&mut self, engine: wasmtime::Engine, module: wasmtime::Module) {
        let compiled = WasmCompiledMessage { engine, module };
        crate::logging::debug!("downcast_ref succeeded!");
        let mut store = wasmtime::Store::new(&compiled.engine, ());
        let instance = match wasmtime::Instance::new(&mut store, &compiled.module, &[]) {
            Ok(inst) => inst,
            Err(e) => {
                crate::logging::error!("Failed to instantiate WASM module: {e:?}");
                return;
            }
        };
        let Some(memory) = instance.get_memory(&mut store, "memory") else {
            crate::logging::error!("WASM module missing 'memory' export");
            return;
        };
        let process_func = match instance
            .get_typed_func::<(i32, i32, f32), ()>(&mut store, "process")
        {
            Ok(func) => func,
            Err(e) => {
                crate::logging::error!("WASM module missing or invalid 'process' function: {e:?}");
                return;
            }
        };

        let in_offset = match instance.get_typed_func::<(), i32>(&mut store, "get_input_ptr") {
            Ok(f) => match f.call(&mut store, ()) {
                Ok(ptr) => ptr.max(0).unsigned_abs() as usize,
                Err(e) => {
                    crate::logging::error!("WASM call 'get_input_ptr' failed: {e:?}");
                    0
                }
            },
            Err(e) => {
                crate::logging::error!("WASM missing 'get_input_ptr': {e:?}");
                0
            }
        };

        let out_offset = match instance.get_typed_func::<(), i32>(&mut store, "get_output_ptr") {
            Ok(f) => match f.call(&mut store, ()) {
                Ok(ptr) => {
                    if ptr >= 0 {
                        ptr as usize
                    } else {
                        0x1000
                    }
                }
                Err(e) => {
                    crate::logging::error!("WASM call 'get_output_ptr' failed: {e:?}");
                    0x1000
                }
            },
            Err(e) => {
                crate::logging::error!("WASM missing 'get_output_ptr': {e:?}");
                0x1000
            }
        };

        let params_offset = match instance.get_typed_func::<(), i32>(&mut store, "get_params_ptr") {
            Ok(f) => match f.call(&mut store, ()) {
                Ok(ptr) => {
                    if ptr >= 0 {
                        ptr as usize
                    } else {
                        0x2000
                    }
                }
                Err(e) => {
                    crate::logging::error!("WASM call 'get_params_ptr' failed: {e:?}");
                    0x2000
                }
            },
            Err(e) => {
                crate::logging::error!("WASM missing 'get_params_ptr': {e:?}");
                0x2000
            }
        };

        self.active_wasm = Some(spin::Mutex::new(WasmContext {
            store,
            instance,
            memory,
            process_func,
            in_offset,
            out_offset,
            params_offset,
        }));
    }

    pub(crate) fn process(
        &self,
        mut inputs: WasmDspNodeInputs,
        outputs: &mut WasmDspNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let mut out_buffer = pool.get_audio_buffer_zeroed(frames, context.channels);
        if let Some(ib) = inputs.r#in.as_mut() {
            ib.bake_gain();
        }

        let params = [
            inputs.param_0.base(),
            inputs.param_1.base(),
            inputs.param_2.base(),
            inputs.param_3.base(),
        ];

        if let Some(mut wasm_ctx) = self.active_wasm.as_ref().and_then(spin::Mutex::try_lock) {
            let WasmContext {
                store,
                memory,
                process_func,
                in_offset,
                out_offset,
                params_offset,
                ..
            } = &mut *wasm_ctx;

            if let Some(ib) = inputs.r#in.as_ref() {
                let in_data = ib.as_raw();
                let in_bytes = bytemuck::cast_slice(in_data);
                if memory.write(&mut *store, *in_offset, in_bytes).is_err() {
                    if let Some(in_buf) = inputs.r#in {
                        pool.return_audio_buffer(in_buf);
                    }
                    outputs.set_out(out_buffer, pool);
                    return;
                }
            }

            let params_bytes = bytemuck::cast_slice(&params);
            let params_write_failed =
                if let Err(err) = memory.write(&mut *store, *params_offset, params_bytes) {
                    crate::logging::debug!("WASM DSP params memory write failed: {err:?}");
                    true
                } else {
                    false
                };
            if params_write_failed || context.budget_exceeded() {
                if let Some(in_buf) = inputs.r#in {
                    pool.return_audio_buffer(in_buf);
                }
                outputs.set_out(out_buffer, pool);
                return;
            }

            let frames_i32 = frames.min(i32::MAX as usize) as i32;
            let channels_i32 = context.channels.min(i32::MAX as usize) as i32;
            match process_func.call(&mut *store, (frames_i32, channels_i32, context.delta_time)) {
                Ok(()) => {
                    let out_data = out_buffer.as_raw_mut();
                    let out_bytes = bytemuck::cast_slice_mut(out_data);
                    if let Err(err) = memory.read(&*store, *out_offset, out_bytes) {
                        crate::logging::debug!("WASM DSP output memory read failed: {err:?}");
                        out_buffer.as_raw_mut().fill(0.0);
                    }
                }
                Err(err) => {
                    crate::logging::debug!("WASM DSP process() call trapped: {err:?}");
                }
            }
        } else if let Some(ib) = inputs.r#in.as_ref() {
            let src = ib.as_raw();
            let dst = out_buffer.as_raw_mut();
            let copy_len = src.len().min(dst.len());
            dst[..copy_len].copy_from_slice(&src[..copy_len]);
        }

        if let Some(ib) = inputs.r#in {
            pool.return_audio_buffer(ib);
        }
        outputs.set_out(out_buffer, pool);
    }
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, vec, vec::Vec};

    use super::*;
    use crate::{
        commands::AudioCommand,
        engine::AudioThreadState,
        graph::{DataValue, ExecutionUnit, GraphNode, NodeId},
    };

    #[test]
    fn test_wasmtime_memory_leak_stress() {
        let engine = wasmtime::Engine::default();
        let wasm_bytes = include_bytes!("../../tests/assets/test_dsp.wasm");
        let module = wasmtime::Module::new(&engine, wasm_bytes).unwrap();

        let mut state = AudioThreadState::new(2, 44100.0);
        let id1 = NodeId::new();

        // Push the node into the engine
        let wasm_node: Box<dyn GraphNode> = Box::new(WasmDspNode::default());
        state.handle_command(AudioCommand::SpawnNode(id1, wasm_node));
        let dense_id1 = *state.node_id_to_dense.get(&id1).unwrap();

        while state.buffers.len() < state.nodes.len() {
            state.buffers.push(None);
        }
        while state.node_allocations.len() < state.nodes.len() {
            state.node_allocations.push(None);
        }

        // Loop 500 times instantiating full wasmtime sandboxes
        for _ in 0..500 {
            // Downcast to inject the new memory sandbox natively simulating UI drops
            if let Some(concrete_node) = state.nodes[dense_id1]
                .as_mut()
                .and_then(|n| n.as_any_mut().downcast_mut::<WasmDspNode>())
            {
                concrete_node.set_wasm_module(engine.clone(), module.clone());
            }

            state.handle_command(AudioCommand::UpdateTopology {
                wires: Vec::new(),
                execution_order: vec![vec![ExecutionUnit::Chain(vec![id1])]],
                definitions: Vec::new(),
                modulations: Vec::new(),
            });

            state.ensure_allocations(128, true);
            state.execute_node_processing(128, 0);
        }

        // Since we explicitly routed execution loops via ensures, if it doesn't crash Wasmtime's drop logic correctly tore down instances/Linear Memory natively.
    }

    #[test]
    fn test_wasm_dsp_state_default() {
        let state = WasmDspState::default();
        assert!(state.wasm_path.is_none());
        assert!((state.params[0] - 0.0).abs() < f32::EPSILON);
        assert!((state.params[1] - 0.0).abs() < f32::EPSILON);
        assert!((state.params[2] - 0.0).abs() < f32::EPSILON);
        assert!((state.params[3] - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_wasm_dsp_state_set_get_parameter() {
        use crate::data_model::NodeState;
        let mut state = WasmDspState::default();

        state.set_parameter("param_0", DataValue::Control(0.75));
        assert!((state.params[0] - 0.75).abs() < f32::EPSILON);

        let retrieved = state.get_parameter("param_0");
        assert!(retrieved.is_some());
        assert!((retrieved.unwrap().as_control().unwrap() - 0.75).abs() < f32::EPSILON);

        // Unknown parameter
        assert!(state.get_parameter("nonexistent").is_none());
    }

    #[test]
    fn test_wasm_dsp_state_string_parameter() {
        use crate::data_model::NodeState;
        let mut state = WasmDspState::default();

        state.set_string_parameter("wasm_path", "/path/to/module.wasm");
        assert_eq!(
            state.get_string_parameter("wasm_path"),
            Some("/path/to/module.wasm".into())
        );

        // Non-wasm_path key returns None
        assert_eq!(state.get_string_parameter("other"), None);
    }

    #[test]
    fn test_wasm_dsp_state_external_assets() {
        use crate::data_model::NodeState;
        let mut state = WasmDspState::default();

        // No assets initially
        assert_eq!(state.get_external_assets().len(), 0);

        // Set a path
        state.set_string_parameter("wasm_path", "/path/to/module.wasm");
        let assets = state.get_external_assets();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0], "/path/to/module.wasm");

        // Update the path
        state.set_external_asset("/path/to/module.wasm", "/new/path/module.wasm");
        assert_eq!(
            state.get_string_parameter("wasm_path"),
            Some("/new/path/module.wasm".into())
        );
    }

    #[test]
    fn test_wasm_dsp_handle_message_loads_compiled_module() {
        let engine = wasmtime::Engine::default();
        let wasm_bytes = include_bytes!("../../tests/assets/test_dsp.wasm");
        let module = wasmtime::Module::new(&engine, wasm_bytes).unwrap();
        let mut node = WasmDspNode::default();
        assert!(node.active_wasm.is_none());
        let msg = crate::graph::GraphMessage::Custom(alloc::sync::Arc::new(WasmCompiledMessage {
            engine,
            module,
        }));
        node.handle_message(msg);
        assert!(
            node.active_wasm.is_some(),
            "handle_message must instantiate WasmCompiledMessage into active_wasm"
        );
    }
}
