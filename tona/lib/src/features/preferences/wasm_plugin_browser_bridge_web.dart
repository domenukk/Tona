import 'dart:js_interop';
import 'dart:typed_data';

@JS('TonaWasmDspPluginHost')
external _WasmDspHostGlobalJS? get _wasmPluginHostNs;

@JS('TonbandBridge')
external _TonbandBridgeJS? get _tonbandBridgeGlobal;

extension type _WasmDspHostGlobalJS._(JSObject _) implements JSObject {
  external JSString? validateWasmBinaryHeader(JSUint8Array bytes);
}

extension type _TonbandBridgeJS._(JSObject _) implements JSObject {
  external JSFunction? get postWorkletCommand;
  @JS('postWorkletCommand')
  external void callPostWorkletCommand(JSObject message, JSBoolean activate);
  external _MessagePortLikeJS? getMessagePort();
}

extension type _MessagePortLikeJS._(JSObject _) implements JSObject {
  external void postMessage(JSObject message);
}

extension type _WorkletPluginMsgJS._(JSObject _) implements JSObject {
  external factory _WorkletPluginMsgJS({
    JSString type,
    JSString id,
    JSString? name,
    JSUint8Array? wasmBytes,
    JSNumber? sampleRate,
    JSNumber? index,
    JSNumber? value,
    JSBoolean? bypassed,
  });
}

void _dispatchToWorklet(_WorkletPluginMsgJS payload, {bool activate = false}) {
  final bridge = _tonbandBridgeGlobal;
  if (bridge == null) return;
  if (bridge.postWorkletCommand != null) {
    bridge.callPostWorkletCommand(payload, activate.toJS);
    return;
  }
  bridge.getMessagePort()?.postMessage(payload);
}

/// Validates and dispatches a custom `.wasm` audio DSP binary to `TonbandBridge`
/// (queuing cleanly via `pendingMessages` if `AudioContext` has not yet unlocked).
String? forwardWasmPluginLoadToWorklet({
  required String id,
  required String name,
  required Uint8List wasmBytes,
  required int sampleRate,
}) {
  final jsBytes = wasmBytes.toJS;
  final ns = _wasmPluginHostNs;
  if (ns != null) {
    final headerErr = ns.validateWasmBinaryHeader(jsBytes)?.toDart;
    if (headerErr != null && headerErr.isNotEmpty) {
      return headerErr;
    }
  }
  _dispatchToWorklet(
    _WorkletPluginMsgJS(
      type: 'load_wasm_plugin'.toJS,
      id: id.toJS,
      name: name.toJS,
      wasmBytes: jsBytes,
      sampleRate: sampleRate.toJS,
    ),
  );
  return null;
}

/// Forwards plug-in bypass state updates to `TonbandBridge` / `AudioWorklet`.
void forwardWasmPluginBypassToWorklet(String id, {required bool bypassed}) {
  _dispatchToWorklet(
    _WorkletPluginMsgJS(
      type: 'set_wasm_plugin_bypass'.toJS,
      id: id.toJS,
      bypassed: bypassed.toJS,
    ),
  );
}

/// Forwards plug-in parameter updates to `TonbandBridge` / `AudioWorklet`.
void forwardWasmPluginParamToWorklet(
  String id, {
  required int index,
  required double value,
}) {
  _dispatchToWorklet(
    _WorkletPluginMsgJS(
      type: 'set_wasm_plugin_param'.toJS,
      id: id.toJS,
      index: index.toJS,
      value: value.toJS,
    ),
  );
}

/// Forwards plug-in unload requests to `TonbandBridge` / `AudioWorklet`.
void forwardWasmPluginUnloadToWorklet(String id) {
  _dispatchToWorklet(
    _WorkletPluginMsgJS(type: 'unload_wasm_plugin'.toJS, id: id.toJS),
  );
}
