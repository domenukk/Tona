import 'dart:async';

import 'package:flutter/foundation.dart';

import 'midi_hardware_service_io.dart'
    if (dart.library.js_interop) 'midi_hardware_service_web.dart'
    as platform_midi;
import 'midi_models.dart';

/// Abstract contract for platform-specific MIDI backends (WebMIDI, native midir, virtual).
abstract class MidiBackend {
  Future<void> initialize();
  Stream<MidiMessage> get messageStream;
  Stream<MidiMessage> get outboundMessageStream;
  List<MidiMessage> get outboundMessages;
  List<MidiDevice> get devices;
  Stream<List<MidiDevice>> get devicesStream;
  void sendMessage(MidiMessage message);
  void sendRawBytes(List<int> bytes, {String? targetDeviceId});
  void clearOutboundHistory();
  void dispose();
}

/// Platform MIDI backend managing connected hardware endpoints
/// (WebMIDI in browser, native `midir` FFI on desktop/mobile).
class PlatformMidiBackend implements MidiBackend {
  PlatformMidiBackend({
    this.seqClientsPath,
    this.devSndDirPath,
    this.enableBackgroundPolling,
  });

  /// Optional override path for `/proc/asound/seq/clients` (used in native discovery tests).
  final String? seqClientsPath;

  /// Optional override path for `/dev/snd` (used in native RawMIDI discovery tests).
  final String? devSndDirPath;

  /// Controls periodic lock-free input draining for subscribed native `midir` / loopback ports.
  /// When `null`, automatically enables background polling in desktop runs and stays disabled
  /// under `FLUTTER_TEST` fake-async test harnesses unless explicitly set to `true`.
  final bool? enableBackgroundPolling;

  final StreamController<MidiMessage> _messageController =
      StreamController<MidiMessage>.broadcast(sync: true);
  final StreamController<MidiMessage> _outboundController =
      StreamController<MidiMessage>.broadcast(sync: true);
  final StreamController<List<MidiDevice>> _devicesController =
      StreamController<List<MidiDevice>>.broadcast(sync: true);

  final List<MidiDevice> _devices = <MidiDevice>[];
  final List<MidiMessage> _outboundHistory = <MidiMessage>[];

  @override
  Stream<MidiMessage> get messageStream => _messageController.stream;

  @override
  Stream<MidiMessage> get outboundMessageStream => _outboundController.stream;

  @override
  List<MidiMessage> get outboundMessages =>
      List<MidiMessage>.unmodifiable(_outboundHistory);

  @override
  List<MidiDevice> get devices => List<MidiDevice>.unmodifiable(_devices);

  @override
  Stream<List<MidiDevice>> get devicesStream => _devicesController.stream;

  @override
  Future<void> initialize() async {
    await platform_midi.initializePlatformMidi(
      this,
      seqClientsPath: seqClientsPath,
      devSndDirPath: devSndDirPath,
      enableBackgroundPolling: enableBackgroundPolling,
    );
    if (!_devicesController.isClosed) {
      _devicesController.add(devices);
    }
  }

  /// Requests hardware MIDI access from an explicit user gesture (WebMIDI `requestMIDIAccess`
  /// on Web; native port rescan on desktop/mobile) (`P0-5`).
  Future<bool> requestUserGestureAccess() async {
    final ok = await platform_midi.requestPlatformMidiUserAccess(this);
    if (!_devicesController.isClosed) {
      _devicesController.add(devices);
    }
    return ok;
  }

  /// True when bound to a live native Rust `midir` C-ABI FFI handle (`M40.6`).
  bool get isNativeFfiBound => platform_midi.isPlatformMidiFfiBound(this);

  /// Drains queued incoming MIDI frames from the native Rust `midir` ring into [messageStream].
  int pollNativeEvents({int maxEvents = 128}) =>
      platform_midi.pollPlatformMidiEvents(this, maxEvents: maxEvents);

  /// Attaches a bidirectional native Rust FFI loopback endpoint (input + output ports).
  ({String inputPortId, String outputPortId, String name})?
  attachNativeLoopback(String name) =>
      platform_midi.attachPlatformMidiLoopback(this, name);

  /// Pushes a raw MIDI 1.0 packet into [inputPortId]'s native Rust SPSC ring.
  bool pushNativeLoopbackInput(
    String inputPortId,
    List<int> bytes, {
    int timestampUs = 0,
  }) => platform_midi.pushPlatformMidiLoopbackInput(
    this,
    inputPortId,
    bytes,
    timestampUs: timestampUs,
  );

  /// Drains outbound controller LED / motorized-fader packets recorded on [outputPortId].
  List<List<int>> drainNativeLoopbackOutput(String outputPortId) =>
      platform_midi.drainPlatformMidiLoopbackOutput(this, outputPortId);

  /// Connects a raw MIDI 1.0 byte stream to this backend, parsing status and data bytes.
  StreamSubscription<List<int>> connectByteStream(
    Stream<List<int>> byteStream, {
    String? sourceDevice,
  }) {
    return platform_midi.connectPlatformMidiByteStream(
      this,
      byteStream,
      sourceDevice: sourceDevice,
    );
  }

  void injectMessage(MidiMessage message) {
    if (!_messageController.isClosed) {
      _messageController.add(message);
    }
  }

  void injectRawBytes(
    List<int> bytes, {
    int? timestampMs,
    String? sourceDevice,
  }) {
    final msg = MidiMessage.fromBytes(
      bytes,
      timestampMs: timestampMs,
      sourceDevice: sourceDevice ?? 'HardwareMidiIn',
    );
    injectMessage(msg);
  }

  void addDevice(MidiDevice device) {
    _devices.removeWhere((d) => d.id == device.id);
    _devices.add(device);
    if (!_devicesController.isClosed) {
      _devicesController.add(devices);
    }
  }

  void removeDevice(String deviceId) {
    _devices.removeWhere((d) => d.id == deviceId);
    if (!_devicesController.isClosed) {
      _devicesController.add(devices);
    }
  }

  @override
  void sendMessage(MidiMessage message) {
    _outboundHistory.add(message);
    if (_outboundHistory.length > 256) {
      _outboundHistory.removeRange(0, _outboundHistory.length - 256);
    }
    if (!_outboundController.isClosed) {
      _outboundController.add(message);
    }
    platform_midi.sendPlatformMidiBytes(this, message.toBytes());
  }

  @override
  void sendRawBytes(List<int> bytes, {String? targetDeviceId}) {
    if (bytes.isEmpty) return;
    final msg = MidiMessage.fromBytes(
      bytes,
      sourceDevice: targetDeviceId ?? 'StudioMidiOut',
    );
    _outboundHistory.add(msg);
    if (_outboundHistory.length > 256) {
      _outboundHistory.removeRange(0, _outboundHistory.length - 256);
    }
    if (!_outboundController.isClosed) {
      _outboundController.add(msg);
    }
    platform_midi.sendPlatformMidiBytes(
      this,
      bytes,
      targetDeviceId: targetDeviceId,
    );
  }

  @override
  void clearOutboundHistory() {
    _outboundHistory.clear();
  }

  @override
  void dispose() {
    platform_midi.disposePlatformMidi(this);
    _messageController.close();
    _outboundController.close();
    _devicesController.close();
  }
}

/// Simulated in-memory MIDI backend for automated tests and unit verification.
class VirtualMidiBackend extends PlatformMidiBackend {}

/// Central hardware and virtual MIDI subsystem coordinating input from
/// WebMIDI (browser) and native midir drivers.
class MidiHardwareService {
  MidiHardwareService({MidiBackend? backend})
    : _backend = backend ?? PlatformMidiBackend() {
    _initSub = _backend.messageStream.listen(_onBackendMessage);
  }

  static MidiHardwareService? _singletonInstance;

  static MidiHardwareService get instance =>
      _singletonInstance ??= MidiHardwareService();

  @visibleForTesting
  static void resetInstance([MidiHardwareService? testInstance]) {
    _singletonInstance?.dispose();
    _singletonInstance = testInstance;
  }

  final MidiBackend _backend;
  StreamSubscription<MidiMessage>? _initSub;

  final StreamController<MidiMessage> _messageStreamController =
      StreamController<MidiMessage>.broadcast(sync: true);

  final ValueNotifier<int> _activeMessageCountNotifier = ValueNotifier<int>(0);
  ValueListenable<int> get activeMessageCount => _activeMessageCountNotifier;

  Stream<MidiMessage> get onMessage => _messageStreamController.stream;

  Stream<MidiMessage> get onOutboundMessage => _backend.outboundMessageStream;

  List<MidiMessage> get outboundHistory => _backend.outboundMessages;

  List<MidiDevice> get connectedDevices => _backend.devices;
  List<MidiDevice> get devices => _backend.devices;

  Stream<List<MidiDevice>> get onDevicesChanged => _backend.devicesStream;

  /// Explicitly requests hardware MIDI access from a user gesture (`P0-5`).
  Future<bool> requestUserGestureAccess() async {
    final backend = _backend;
    if (backend is PlatformMidiBackend) {
      return backend.requestUserGestureAccess();
    }
    await _backend.initialize();
    return _backend.devices.isNotEmpty;
  }

  void sendMessage(MidiMessage message) => _backend.sendMessage(message);

  void sendRawBytes(List<int> bytes, {String? targetDeviceId}) =>
      _backend.sendRawBytes(bytes, targetDeviceId: targetDeviceId);

  void clearOutboundHistory() => _backend.clearOutboundHistory();

  void _onBackendMessage(MidiMessage msg) {
    _activeMessageCountNotifier.value += 1;
    if (!_messageStreamController.isClosed) {
      _messageStreamController.add(msg);
    }
  }

  Future<void> initialize() async {
    await _backend.initialize();
  }

  /// Dispatches an injected MIDI message (e.g. from tests or virtual hardware knobs).
  void injectMessage(MidiMessage message) {
    final backend = _backend;
    if (backend is PlatformMidiBackend) {
      backend.injectMessage(message);
    } else {
      _onBackendMessage(message);
    }
  }

  /// Parses and dispatches raw MIDI 1.0 byte packets (3 bytes for Note / CC).
  void injectRawBytes(
    List<int> bytes, {
    int? timestampMs,
    String? sourceDevice,
  }) {
    final backend = _backend;
    if (backend is PlatformMidiBackend) {
      backend.injectRawBytes(
        bytes,
        timestampMs: timestampMs,
        sourceDevice: sourceDevice,
      );
    } else {
      final msg = MidiMessage.fromBytes(
        bytes,
        timestampMs: timestampMs,
        sourceDevice: sourceDevice ?? 'HardwareMidiIn',
      );
      _onBackendMessage(msg);
    }
  }

  void registerDevice(MidiDevice device) {
    final backend = _backend;
    if (backend is PlatformMidiBackend) {
      backend.addDevice(device);
    }
  }

  void unregisterDevice(String deviceId) {
    final backend = _backend;
    if (backend is PlatformMidiBackend) {
      backend.removeDevice(deviceId);
    }
  }

  void dispose() {
    _initSub?.cancel();
    _messageStreamController.close();
    _backend.dispose();
  }
}
