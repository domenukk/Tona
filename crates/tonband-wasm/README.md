# `tonband-wasm` (`tonband` on npm)

WebAssembly (`wasm-bindgen`) and TypeScript SDK exposing the [`tonband`](../tonband/README.md) modular DSP synthesizer and the [`tonalang`](../tonalang/README.md) live and adaptive music runtime for Node.js (`>= 20`), Electron, Web Workers, and browser `AudioWorkletProcessor` applications.

## Exported SDK Surfaces

### 1. Modular Synthesizer Graph (`WasmModularGraph` / `WasmAudioEngine`)

- Lifecycle & topology: `new WasmModularGraph(sampleRate)`, `WasmModularGraph.with_channels(channels, sampleRate)`, `hardware_channels()`, `spawn_node(nodeId, moduleType)`, `despawn_node(nodeId)`, `connect_nodes(fromId, fromPort, toId, toPort)`, `disconnect_nodes(fromId, fromPort, toId, toPort)`, `connect_modulation(sourceId, sourcePort, targetId, targetParam, amount)`, `disconnect_modulation(...)`, `set_master_output(nodeId)`, `reset()`, `poll_gc()`, `free()`
- Parameters & samples: `resolve_param_index(nodeId, paramName)`, `set_node_parameter_fast(nodeId, paramIndex, value)` (O(1) zero-allocation updates), `set_node_parameter(nodeId, paramName, value)`, `get_node_parameter(nodeId, paramName)`, `load_sample_pcm(nodeId, rootNote, pcmInterleaved, sampleRate, channels)`
- MIDI & transport: `note_on(nodeId, channel, note, velocity, frameOffset)`, `note_off(nodeId, channel, note, frameOffset)`, `control_change(nodeId, channel, controller, value, frameOffset)`, `pitch_bend(nodeId, channel, value, frameOffset)`, `all_notes_off(nodeId)`, `set_playing(playing)`, `set_tempo(bpm)`
- Rendering & meters: `render_planar_in_place(frames)`, `planar_left_ptr()`, `planar_right_ptr()`, `max_planar_frames()`, `render_planar_block(leftOut, rightOut)`, `render_interleaved_block(frames)`, `node_count()`, `active_voice_count()`, `node_active_voices(nodeId)`, `total_latency_samples()`, `peak_left()`, `peak_right()`, `rms_level()`
- Module catalog: `list_available_modules_json()`, `module_descriptor_json(moduleType)`

### 2. `Tona` Live & Adaptive Music Runtime (`WasmAudioRuntime`)

- Loading & hot-reload: `new WasmAudioRuntime(sampleRate)`, `load_compiled_graph(graphJson, source)`, `load_compiled_graph_quantized(graphJson, source, quantizeBars)` (installs a precompiled graph built off-RT without running the compiler on the `AudioWorklet` thread, preserving playing audio on invalid input), `load_script(source)`, `load_script_quantized(source, quantizeBars)` (keeps the previous graph active on compile errors), `pending_bar_swap_beat()`, `register_sample_pcm(name, pcm, sampleRate, channels)`, `free()`
- Song introspection: `list_tracks_json()`, `list_sections_json()`, `list_macros_json()`, `session_state_json()`, `telemetry_manifest_json()`
- Adaptive scenes & macros: `set_macro_value(macroName, value)` and `get_macro_value(macroName)` (zero allocations), `morph_to_section(sectionName, morphBars)`, `is_morphing()`, `morph_progress()`, `launch_scene(sectionRef, now)`, `launch_clip_slot(trackId, sectionRef, now)`, `stop_clip_track(trackId, now)`, `back_to_arrangement(now)`, `set_launch_quantize(beats)`, `set_launch_quantize_token(token)`, `set_follow_action(sectionRef, action, repeats)`
- Live mixer, transport, & punch-in FX: `set_playing(playing)`, `set_bpm(bpm)`, `bpm()`, `set_loop(startBeat, lengthBeats)`, `seek_to_beat_warm(targetBeat, preRollBeats)`, `current_beat()`, `set_node_parameter(nodeName, paramName, value)`, `set_track_solo(trackName, solo)`, `set_metronome(enabled, volumeDb)`, `play_note(...)`, `note_off(noteName)`, `play_drum(drumType, velocity)`, `play_sample_slice(...)`, `trigger_punch_in_fx(fxSlug, active, intensity)`, `set_punch_in_pad(fxSlug, active, intensity)`, `clear_all_punch_in_pads()`
- Rendering & 768-float telemetry: `render_planar_in_place(frames)`, `planar_left_ptr()`, `planar_right_ptr()`, `max_planar_frames()`, `render_planar_block(leftOut, rightOut)`, `render_interleaved_block(frames)`, `capture_telemetry_in_place()`, `telemetry_f32_ptr()`, `telemetry_f32_len()`, `set_selected_telemetry_track(trackName)`, `reset_loudness_meter()`, `capture_telemetry_json()`

### 3. Compiler, Editor, & Offline Export Functions

- `compile_script_graph_json(source)` — compiles `.tona` source off the real-time thread into a versioned `PrecompiledScriptPayload` JSON envelope for `WasmAudioRuntime.load_compiled_graph` / `load_compiled_graph_quantized`
- `validate_tona_script_json(source)` — compiles source and returns structured diagnostics and graph metadata
- `format_tona_script_wasm(source)` and `format_tona_script_fix_wasm(source)` — canonical `.tona` formatting and legacy token migration
- `get_tona_script_completions_json(code, cursorOffset)` — context-aware autocomplete items at a 0-based UTF-8 byte offset
- `scrub_tona_value_in_source_wasm(source, startByte, endByte, newValueText)` — byte-span literal and `#tag` editing
- `render_tona_script_offline_wav16_wasm(source, durationSecs, sampleRate)` (`8_000..=192_000 Hz`) and `render_tona_script_offline_flac_wasm(source, durationSecs, sampleRate)` (`8_000..=96_000 Hz`) — one-call stereo WAV16 and lossless 16-bit FLAC rendering
- `encode_pcm_to_wav16_wasm(left, right, sampleRate)`, `encode_flac(left, right, sampleRate, bitsPerSample)` (`1..=96_000 Hz`), `encode_pcm_to_flac_wasm(left, right, sampleRate, bitsPerSample)`, `compute_peaks_csv_wasm(ch0, ch1, bucketCount)`, `wasm_linear_memory()`

### 4. `tonband/worklet` Helper Submodule ([`src/sdk/worklet.ts`](../../src/sdk/worklet.ts))

- `PlanarRenderView` (`PlanarWasmSource`, `PlanarQuantum`, `WasmMemoryHandle`) — caches `Float32Array` views over WebAssembly linear memory for both `WasmModularGraph` and `WasmAudioRuntime`, automatically handles `WebAssembly.Memory.grow` buffer replacement and `> 4096`-frame chunking, and provides `renderInto`, `renderQuantum`, and `renderInterleavedInto` with zero steady-state JS allocations per 128-frame worklet block.
- `installWorkletPolyfills(audioContext, seed?)` and `buildWorkletPolyfillDataUrl(seed?)` — installs RFC 3629 UTF-8 `TextDecoder`/`TextEncoder` (`encodeInto`) and seeded `xorshift128+` `crypto.getRandomValues` inside `AudioWorkletGlobalScope` when missing.
- `encodeWavPcm16(interleaved, sampleRate, channels?)`, `encodeWavFloat32(interleaved, sampleRate, channels?)`, and `interleaveStereo(left, right)` — validated RIFF/WAVE encoders for Node.js and browser hosts.

## Building & Verifying

```bash
npm run build:wasm:embed
cargo clippy -p tonband-wasm --all-targets -j 4 -- -D warnings
cargo test -p tonband-wasm -j 4 -- --test-threads=2
npx vitest run src/worker/node_wasm_sdk.test.ts
cd examples/web_embedding/pkg && npm pack --dry-run && npm publish --dry-run
```

## Documentation & Runnable Examples

- Embedding guide: [`docs/web_embedding.md`](../../docs/web_embedding.md)
- Browser `AudioWorklet` examples: [`examples/web_embedding/README.md`](../../examples/web_embedding/README.md)
- Node.js & adaptive game music examples: [`examples/node_embedding/README.md`](../../examples/node_embedding/README.md)

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE)).
