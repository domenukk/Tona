# WASM DSP Node

The WASM DSP node enables running custom digital signal processing code compiled to WebAssembly within the Tona audio engine. It supports dynamic loading of WASM modules without dropping audio threads.

## Description

The WASM DSP node allows users to implement their own DSP algorithms in languages that compile to WebAssembly (like Rust, C++, AssemblyScript). The node handles the low-level memory mapping and execution of the WASM module within the real-time audio thread.

## Features

- **Custom DSP**: Run user-defined code for filters, oscillators, or effects.
- **Dynamic Loading**: Hot-swap WASM modules via `WasmCompiledMessage`.
- **High Performance**: Uses `wasmtime` for near-native execution speed.

## Inputs

- **`in`**: Input Signal
- **`param_0`**: Parameter 0 Modulation
- **`param_1`**: Parameter 1 Modulation
- **`param_2`**: Parameter 2 Modulation
- **`param_3`**: Parameter 3 Modulation

## Outputs

- **`out`**: Output Signal

## Parameters

- **`wasm_path`**: (String) Path to the `.wasm` file.
- **`param_0`**..**`param_3`**: Floating-point parameters passed to the WASM module.

## Details

### WASM Interface

The node expects the WASM module to export:

1. A memory named `"memory"`.
2. A function named `"process"` with signature `(i32, i32, f32) -> ()`.
   - **arg 0**: Number of frames to process (i32).
   - **arg 1**: Number of channels (i32).
   - **arg 2**: Delta time / Sample period (f32).

### Buffer Passing

- **Input Audio**: The node reads the input buffer pointer by calling `get_input_ptr()` (if exported) or defaults to offset `0`.
- **Output Audio**: The node reads the output buffer pointer by calling `get_output_ptr()` (if exported) or defaults to offset `0x1000`.
- **Parameters**: The node writes its 4 parameters to the offset returned by `get_params_ptr()` or defaults to offset `0x2000`.
- Data is passed as raw floats (`f32`).

### Dynamic Loading

The node listens for `WasmCompiledMessage` containing compiled WASM modules, allowing for seamless live-coding or dynamic loading of DSP effects without stopping the audio graph.
