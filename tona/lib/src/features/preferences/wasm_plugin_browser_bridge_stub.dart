import 'dart:typed_data';

/// Stub no-op browser WASM plug-in dispatch on native VM/Desktop targets.
String? forwardWasmPluginLoadToWorklet({
  required String id,
  required String name,
  required Uint8List wasmBytes,
  required int sampleRate,
}) => null;

/// Stub no-op browser WASM plug-in bypass dispatch on native targets.
void forwardWasmPluginBypassToWorklet(String id, {required bool bypassed}) {}

/// Stub no-op browser WASM plug-in parameter dispatch on native targets.
void forwardWasmPluginParamToWorklet(
  String id, {
  required int index,
  required double value,
}) {}

/// Stub no-op browser WASM plug-in unload dispatch on native targets.
void forwardWasmPluginUnloadToWorklet(String id) {}
