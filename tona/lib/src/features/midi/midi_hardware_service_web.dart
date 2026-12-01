import 'dart:async';
import 'dart:js_interop';

import 'package:flutter/foundation.dart';

import 'midi_hardware_service.dart';
import 'midi_models.dart';

extension type _PermissionStatusJS._(JSObject _) implements JSObject {
  external JSString? get state;
}

@JS('navigator.permissions.query')
external JSPromise<_PermissionStatusJS>? _permissionsQuery(JSObject descriptor);

@JS('navigator.requestMIDIAccess')
external JSFunction? get _requestMIDIAccessFn;

@JS('navigator.requestMIDIAccess')
external JSPromise<WebMidiAccessJS>? _requestMIDIAccess();

extension type WebMidiAccessJS._(JSObject _) implements JSObject {
  external WebMidiInputMapJS? get inputs;
  external WebMidiOutputMapJS? get outputs;
  external set onstatechange(JSFunction? callback);
}

extension type WebMidiInputMapJS._(JSObject _) implements JSObject {
  external void forEach(JSFunction callback);
}

extension type WebMidiOutputMapJS._(JSObject _) implements JSObject {
  external void forEach(JSFunction callback);
}

extension type WebMidiPortJS._(JSObject _) implements JSObject {
  external JSString? get id;
  external JSString? get name;
  external JSString? get manufacturer;
  external JSString? get state;
  external JSString? get type;
  external set onmidimessage(JSFunction? callback);
  external void send(JSUint8Array data);
}

extension type WebMidiMessageEventJS._(JSObject _) implements JSObject {
  external JSUint8Array? get data;
  external JSNumber? get timeStamp;
}

extension type WebMidiConnectionEventJS._(JSObject _) implements JSObject {
  external WebMidiPortJS? get port;
}

final Expando<List<WebMidiPortJS>> _attachedPorts =
    Expando<List<WebMidiPortJS>>('WebMidiAttachedPorts');
final Expando<List<WebMidiPortJS>> _attachedOutputPorts =
    Expando<List<WebMidiPortJS>>('WebMidiAttachedOutputPorts');
final Expando<WebMidiAccessJS> _attachedAccess = Expando<WebMidiAccessJS>(
  'WebMidiAccess',
);
final Expando<List<StreamSubscription<List<int>>>> _activeStreamSubscriptions =
    Expando<List<StreamSubscription<List<int>>>>('WebMidiStreamSubscriptions');

void _attachOutputPort(PlatformMidiBackend backend, WebMidiPortJS port) {
  final portId = port.id?.toDart ?? 'webmidi_out';
  final portName = port.name?.toDart ?? 'WebMIDI Output';
  final portManufacturer = port.manufacturer?.toDart ?? 'WebMIDI';
  final portState = port.state?.toDart ?? 'connected';

  if (portState == 'disconnected') {
    backend.removeDevice(portId);
    _attachedOutputPorts[backend]?.removeWhere(
      (p) => (p.id?.toDart ?? '') == portId,
    );
    return;
  }

  backend.addDevice(
    MidiDevice(
      id: portId,
      name: portName,
      manufacturer: portManufacturer,
      isInput: false,
      isOutput: true,
      isConnected: true,
      type: MidiDeviceType.webMidi,
    ),
  );

  final outPorts = _attachedOutputPorts[backend] ??= <WebMidiPortJS>[];
  outPorts.removeWhere((p) => (p.id?.toDart ?? '') == portId);
  outPorts.add(port);
}

void _attachInputPort(PlatformMidiBackend backend, WebMidiPortJS port) {
  final portId = port.id?.toDart ?? 'webmidi_in';
  final portName = port.name?.toDart ?? 'WebMIDI Input';
  final portManufacturer = port.manufacturer?.toDart ?? 'WebMIDI';
  final portState = port.state?.toDart ?? 'connected';

  if (portState == 'disconnected') {
    backend.removeDevice(portId);
    port.onmidimessage = null;
    _attachedPorts[backend]?.removeWhere(
      (WebMidiPortJS p) => (p.id?.toDart ?? '') == portId,
    );
    return;
  }

  backend.addDevice(
    MidiDevice(
      id: portId,
      name: portName,
      manufacturer: portManufacturer,
      isInput: true,
      isOutput: false,
      isConnected: true,
      type: MidiDeviceType.webMidi,
    ),
  );

  final ports = _attachedPorts[backend] ??= <WebMidiPortJS>[];
  ports.removeWhere((WebMidiPortJS p) => (p.id?.toDart ?? '') == portId);
  ports.add(port);

  port.onmidimessage =
      ((WebMidiMessageEventJS event) {
        final rawData = event.data?.toDart;
        if (rawData == null || rawData.isEmpty) return;
        final ts =
            event.timeStamp?.toDartDouble.round() ??
            DateTime.now().millisecondsSinceEpoch;
        backend.injectRawBytes(
          rawData.toList(growable: false),
          timestampMs: ts,
          sourceDevice: portName,
        );
      }).toJS;
}

const Duration kWebMidiInitTimeout = Duration(milliseconds: 500);

Future<bool> _isWebMidiPreGranted() async {
  try {
    final desc = <String, Object>{'name': 'midi'}.jsify();
    if (desc == null || !desc.isA<JSObject>()) return false;
    final status = await _permissionsQuery(
      desc as JSObject,
    )?.toDart.timeout(kWebMidiInitTimeout);
    return status?.state?.toDart == 'granted';
  } on Object catch (err) {
    debugPrint('[WebMidiBackend] MIDI permissions probe deferred: $err');
    return false;
  }
}

/// Initializes WebMIDI via `navigator.requestMIDIAccess()` when MIDI access has
/// already been granted, avoiding an unsolicited browser permission prompt on
/// initial studio boot while keeping hot-plug MIDI working immediately once allowed.
Future<void> initializePlatformMidi(
  PlatformMidiBackend backend, {
  String? seqClientsPath,
  String? devSndDirPath,
  bool? enableBackgroundPolling,
}) async {
  try {
    if (_requestMIDIAccessFn == null) return;
    if (!await _isWebMidiPreGranted()) return;
    await requestPlatformMidiUserAccess(backend, timeout: kWebMidiInitTimeout);
  } on Object catch (err) {
    debugPrint(
      '[WebMidiBackend] navigator.requestMIDIAccess unavailable: $err',
    );
  }
}

/// Explicitly requests WebMIDI hardware access from a user click gesture (`P0-5`),
/// enumerating all input/output ports and subscribing to hot-plug `onstatechange`.
Future<bool> requestPlatformMidiUserAccess(
  PlatformMidiBackend backend, {
  Duration timeout = const Duration(seconds: 5),
}) async {
  try {
    if (_requestMIDIAccessFn == null) return false;
    final promise = _requestMIDIAccess();
    if (promise == null) return false;
    final access = await promise.toDart.timeout(timeout);
    _attachedAccess[backend] = access;
    access.inputs?.forEach(
      ((WebMidiPortJS port) {
        _attachInputPort(backend, port);
      }).toJS,
    );
    access.outputs?.forEach(
      ((WebMidiPortJS port) {
        _attachOutputPort(backend, port);
      }).toJS,
    );
    access.onstatechange =
        ((WebMidiConnectionEventJS event) {
          final port = event.port;
          if (port == null) return;
          final portType = port.type?.toDart ?? 'input';
          if (portType == 'input') {
            _attachInputPort(backend, port);
          } else if (portType == 'output') {
            _attachOutputPort(backend, port);
          }
        }).toJS;
    return true;
  } on Object catch (err) {
    debugPrint(
      '[WebMidiBackend] Explicit navigator.requestMIDIAccess failed: $err',
    );
    return false;
  }
}

const Set<String> _kWebBroadcastMidiTargetLabels = <String>{
  'MidiClock',
  'StudioMidiOut',
  'AuditionOut',
};

/// Sends raw MIDI 1.0 bytes over connected WebMIDI output ports.
int sendPlatformMidiBytes(
  PlatformMidiBackend backend,
  List<int> bytes, {
  String? targetDeviceId,
}) {
  final outPorts = _attachedOutputPorts[backend];
  if (outPorts == null || outPorts.isEmpty || bytes.isEmpty) return 0;
  final jsBytes = Uint8List.fromList(bytes).toJS;
  int sent = 0;
  for (final port in outPorts) {
    if (targetDeviceId != null &&
        !_kWebBroadcastMidiTargetLabels.contains(targetDeviceId) &&
        (port.id?.toDart ?? '') != targetDeviceId) {
      continue;
    }
    try {
      port.send(jsBytes);
      sent++;
    } on Object catch (err) {
      debugPrint('[WebMidiBackend] Failed to send MIDI bytes: $err');
    }
  }
  return sent;
}

/// Web uses event-driven WebMIDI callbacks rather than native `midir` FFI polling.
bool isPlatformMidiFfiBound(PlatformMidiBackend backend) => false;

/// Web uses event-driven WebMIDI callbacks (`onmidimessage`).
int pollPlatformMidiEvents(
  PlatformMidiBackend backend, {
  int maxEvents = 128,
}) => 0;

/// Native `midir` loopback endpoints are desktop-only.
({String inputPortId, String outputPortId, String name})?
attachPlatformMidiLoopback(PlatformMidiBackend backend, String name) => null;

/// Native `midir` loopback input push is desktop-only.
bool pushPlatformMidiLoopbackInput(
  PlatformMidiBackend backend,
  String inputPortId,
  List<int> bytes, {
  int timestampUs = 0,
}) => false;

/// Native `midir` loopback output drain is desktop-only.
List<List<int>> drainPlatformMidiLoopbackOutput(
  PlatformMidiBackend backend,
  String outputPortId,
) => const <List<int>>[];

/// No-op on Web (only used on native Linux for testing `/proc/asound/seq/clients`).
void parseAlsaSeqClients(String seqClientsText, PlatformMidiBackend backend) {}

/// Connects a raw MIDI byte stream to [backend].
StreamSubscription<List<int>> connectPlatformMidiByteStream(
  PlatformMidiBackend backend,
  Stream<List<int>> byteStream, {
  String? sourceDevice,
}) {
  final subs =
      _activeStreamSubscriptions[backend] ??= <StreamSubscription<List<int>>>[];
  final sub = byteStream.listen((List<int> chunk) {
    if (chunk.isNotEmpty) {
      backend.injectRawBytes(
        chunk,
        timestampMs: DateTime.now().millisecondsSinceEpoch,
        sourceDevice: sourceDevice ?? 'WebMIDI',
      );
    }
  });
  subs.add(sub);
  return sub;
}

/// Detaches WebMIDI listeners and subscriptions for [backend].
void disposePlatformMidi(PlatformMidiBackend backend) {
  final ports = _attachedPorts[backend];
  if (ports != null) {
    for (final port in ports) {
      port.onmidimessage = null;
    }
    ports.clear();
    _attachedPorts[backend] = null;
  }
  final outPorts = _attachedOutputPorts[backend];
  if (outPorts != null) {
    outPorts.clear();
    _attachedOutputPorts[backend] = null;
  }
  final access = _attachedAccess[backend];
  if (access != null) {
    access.onstatechange = null;
    _attachedAccess[backend] = null;
  }
  final subs = _activeStreamSubscriptions[backend];
  if (subs != null) {
    for (final sub in subs) {
      sub.cancel();
    }
    subs.clear();
    _activeStreamSubscriptions[backend] = null;
  }
}
