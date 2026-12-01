import 'dart:convert';
import 'dart:ffi' as ffi;
import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:flutter/foundation.dart';

import '../../core/constants/app_constants.dart';
import 'midi_models.dart';

typedef _MidiCreateNative = ffi.Pointer<ffi.Void> Function();
typedef _MidiCreateDart = ffi.Pointer<ffi.Void> Function();

typedef _MidiDestroyNative = ffi.Void Function(ffi.Pointer<ffi.Void>);
typedef _MidiDestroyDart = void Function(ffi.Pointer<ffi.Void>);

typedef _MidiFreeStringNative = ffi.Void Function(ffi.Pointer<Utf8>);
typedef _MidiFreeStringDart = void Function(ffi.Pointer<Utf8>);

typedef _MidiHandleJsonNative =
    ffi.Pointer<Utf8> Function(ffi.Pointer<ffi.Void>);
typedef _MidiHandleJsonDart = ffi.Pointer<Utf8> Function(ffi.Pointer<ffi.Void>);

typedef _MidiPollNative =
    ffi.Pointer<Utf8> Function(ffi.Pointer<ffi.Void>, ffi.Uint32);
typedef _MidiPollDart = ffi.Pointer<Utf8> Function(ffi.Pointer<ffi.Void>, int);

typedef _MidiSendNative =
    ffi.Int32 Function(
      ffi.Pointer<ffi.Void>,
      ffi.Pointer<Utf8>,
      ffi.Pointer<ffi.Uint8>,
      ffi.Size,
    );
typedef _MidiSendDart =
    int Function(
      ffi.Pointer<ffi.Void>,
      ffi.Pointer<Utf8>,
      ffi.Pointer<ffi.Uint8>,
      int,
    );

typedef _MidiAttachLoopbackNative =
    ffi.Pointer<Utf8> Function(ffi.Pointer<ffi.Void>, ffi.Pointer<Utf8>);
typedef _MidiAttachLoopbackDart =
    ffi.Pointer<Utf8> Function(ffi.Pointer<ffi.Void>, ffi.Pointer<Utf8>);

typedef _MidiPushLoopbackNative =
    ffi.Int32 Function(
      ffi.Pointer<ffi.Void>,
      ffi.Pointer<Utf8>,
      ffi.Pointer<ffi.Uint8>,
      ffi.Size,
      ffi.Uint64,
    );
typedef _MidiPushLoopbackDart =
    int Function(
      ffi.Pointer<ffi.Void>,
      ffi.Pointer<Utf8>,
      ffi.Pointer<ffi.Uint8>,
      int,
      int,
    );

/// Pair of loopback MIDI port IDs attached on a live Rust `NativeMidiManager` (`M40.6`).
@immutable
class NativeMidiLoopbackPorts {
  const NativeMidiLoopbackPorts({
    required this.inputPortId,
    required this.outputPortId,
    required this.name,
  });

  final String inputPortId;
  final String outputPortId;
  final String name;
}

/// Incoming MIDI frame drained from Rust's lock-free `midir` SPSC ring buffer (`M40.6`).
@immutable
class DrainedNativeMidiEvent {
  const DrainedNativeMidiEvent({
    required this.portId,
    required this.portName,
    required this.timestampUs,
    required this.bytes,
  });

  final String portId;
  final String portName;
  final int timestampUs;
  final List<int> bytes;
}

/// Resolves bundle-relative and workspace paths for loading `libtonalang` natively.
List<String> resolveNativeStudioLibraryCandidates() {
  final platformLibName =
      Platform.isMacOS
          ? 'libtonalang.dylib'
          : Platform.isWindows
          ? 'tonalang.dll'
          : 'libtonalang.so';
  final expectedExt =
      Platform.isWindows
          ? '.dll'
          : Platform.isMacOS
          ? '.dylib'
          : '.so';
  final candidates = <String>[];
  try {
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    final sep = Platform.pathSeparator;
    candidates.add('$exeDir${sep}lib$sep$platformLibName');
    candidates.add('$exeDir$sep$platformLibName');
    if (Platform.isMacOS) {
      candidates.add('$exeDir/../Frameworks/$platformLibName');
    }
  } on Object catch (err) {
    debugPrint('[NativeMidiFfi] Executable directory probe skipped: $err');
  }
  if (kDebugMode) {
    final existingWorkspace = <File>[
      for (final String rel in AppConstants.desktopLibrarySearchPaths)
        if (rel.endsWith(expectedExt) && File(rel).existsSync()) File(rel),
    ]..sort(
      (File a, File b) => b.lastModifiedSync().compareTo(a.lastModifiedSync()),
    );
    for (final file in existingWorkspace) {
      candidates.add(file.path);
    }
  }
  return candidates;
}

/// `dart:ffi` client binding Rust's `midir`-backed `tona_midi_*` C-ABI endpoints (`M40.6`).
final class NativeMidiFfiClient {
  NativeMidiFfiClient._({
    required this.libraryPath,
    required ffi.Pointer<ffi.Void> handle,
    required _MidiDestroyDart destroyFn,
    required _MidiFreeStringDart freeStringFn,
    required _MidiHandleJsonDart listPortsFn,
    required _MidiHandleJsonDart subscribeInputsFn,
    required _MidiPollDart pollEventsFn,
    required _MidiSendDart sendBytesFn,
    required _MidiAttachLoopbackDart attachLoopbackFn,
    required _MidiPushLoopbackDart pushLoopbackFn,
    required _MidiAttachLoopbackDart drainLoopbackOutFn,
    required _MidiHandleJsonDart lastErrorFn,
  }) : _handle = handle,
       _destroyFn = destroyFn,
       _freeStringFn = freeStringFn,
       _listPortsFn = listPortsFn,
       _subscribeInputsFn = subscribeInputsFn,
       _pollEventsFn = pollEventsFn,
       _sendBytesFn = sendBytesFn,
       _attachLoopbackFn = attachLoopbackFn,
       _pushLoopbackFn = pushLoopbackFn,
       _drainLoopbackOutFn = drainLoopbackOutFn,
       _lastErrorFn = lastErrorFn;

  final String libraryPath;
  ffi.Pointer<ffi.Void>? _handle;
  final _MidiDestroyDart _destroyFn;
  final _MidiFreeStringDart _freeStringFn;
  final _MidiHandleJsonDart _listPortsFn;
  final _MidiHandleJsonDart _subscribeInputsFn;
  final _MidiPollDart _pollEventsFn;
  final _MidiSendDart _sendBytesFn;
  final _MidiAttachLoopbackDart _attachLoopbackFn;
  final _MidiPushLoopbackDart _pushLoopbackFn;
  final _MidiAttachLoopbackDart _drainLoopbackOutFn;
  final _MidiHandleJsonDart _lastErrorFn;
  bool _disposed = false;

  bool get isOpen => !_disposed && _handle != null && _handle != ffi.nullptr;

  /// Attempts to load `libtonalang` and instantiate a Rust `NativeMidiManager`.
  static NativeMidiFfiClient? tryOpen({String? explicitLibraryPath}) {
    if (Platform.isAndroid && explicitLibraryPath == null) {
      return null;
    }
    final candidates =
        explicitLibraryPath != null
            ? <String>[explicitLibraryPath]
            : resolveNativeStudioLibraryCandidates();
    for (final candidate in candidates) {
      final isBareSoname = Platform.isAndroid && !candidate.contains('/');
      final String absPath;
      if (isBareSoname) {
        absPath = candidate;
      } else {
        final file = File(candidate);
        if (!file.existsSync()) continue;
        absPath = file.absolute.path;
      }
      try {
        final dylib = ffi.DynamicLibrary.open(absPath);
        final createFn = dylib
            .lookupFunction<_MidiCreateNative, _MidiCreateDart>(
              'tona_midi_create',
            );
        final destroyFn = dylib
            .lookupFunction<_MidiDestroyNative, _MidiDestroyDart>(
              'tona_midi_destroy',
            );
        final freeStringFn = dylib
            .lookupFunction<_MidiFreeStringNative, _MidiFreeStringDart>(
              'tona_midi_free_string',
            );
        final listPortsFn = dylib
            .lookupFunction<_MidiHandleJsonNative, _MidiHandleJsonDart>(
              'tona_midi_list_ports_json',
            );
        final subscribeInputsFn = dylib
            .lookupFunction<_MidiHandleJsonNative, _MidiHandleJsonDart>(
              'tona_midi_subscribe_inputs_json',
            );
        final pollEventsFn = dylib
            .lookupFunction<_MidiPollNative, _MidiPollDart>(
              'tona_midi_poll_events_json',
            );
        final sendBytesFn = dylib
            .lookupFunction<_MidiSendNative, _MidiSendDart>(
              'tona_midi_send_bytes',
            );
        final attachLoopbackFn = dylib
            .lookupFunction<_MidiAttachLoopbackNative, _MidiAttachLoopbackDart>(
              'tona_midi_attach_loopback_json',
            );
        final pushLoopbackFn = dylib
            .lookupFunction<_MidiPushLoopbackNative, _MidiPushLoopbackDart>(
              'tona_midi_push_loopback_input',
            );
        final drainLoopbackOutFn = dylib
            .lookupFunction<_MidiAttachLoopbackNative, _MidiAttachLoopbackDart>(
              'tona_midi_drain_loopback_output_json',
            );
        final lastErrorFn = dylib
            .lookupFunction<_MidiHandleJsonNative, _MidiHandleJsonDart>(
              'tona_midi_last_error',
            );

        final handle = createFn();
        if (handle == ffi.nullptr) {
          debugPrint(
            '[NativeMidiFfi] tona_midi_create returned null ($absPath)',
          );
          continue;
        }
        return NativeMidiFfiClient._(
          libraryPath: absPath,
          handle: handle,
          destroyFn: destroyFn,
          freeStringFn: freeStringFn,
          listPortsFn: listPortsFn,
          subscribeInputsFn: subscribeInputsFn,
          pollEventsFn: pollEventsFn,
          sendBytesFn: sendBytesFn,
          attachLoopbackFn: attachLoopbackFn,
          pushLoopbackFn: pushLoopbackFn,
          drainLoopbackOutFn: drainLoopbackOutFn,
          lastErrorFn: lastErrorFn,
        );
      } on Object catch (err) {
        debugPrint('[NativeMidiFfi] Candidate $absPath skipped: $err');
      }
    }
    return null;
  }

  String? _consumeCString(ffi.Pointer<Utf8> ptr) {
    if (ptr == ffi.nullptr) return null;
    try {
      return ptr.toDartString();
    } finally {
      _freeStringFn(ptr);
    }
  }

  String? lastError() {
    final h = _handle;
    if (!isOpen || h == null) return null;
    return _consumeCString(_lastErrorFn(h));
  }

  /// Enumerates all native `midir` (and loopback) input and output ports.
  List<MidiDevice> listDevices() {
    final h = _handle;
    if (!isOpen || h == null) return const <MidiDevice>[];
    final raw = _consumeCString(_listPortsFn(h));
    if (raw == null || raw.isEmpty) return const <MidiDevice>[];
    try {
      final Object? decoded = jsonDecode(raw);
      if (decoded is! Map<String, dynamic>) return const <MidiDevice>[];
      final Object? portsRaw = decoded['ports'];
      if (portsRaw is! List<dynamic>) return const <MidiDevice>[];
      final devices = <MidiDevice>[];
      for (final Object? entry in portsRaw) {
        if (entry is! Map<String, dynamic>) continue;
        final id = entry['id'] as String? ?? '';
        final name = entry['name'] as String? ?? '';
        final direction = entry['direction'] as String? ?? 'input';
        final connected = entry['is_connected'] as bool? ?? true;
        final isLoopback = entry['is_loopback'] as bool? ?? false;
        if (id.isEmpty || name.isEmpty) continue;
        devices.add(
          MidiDevice(
            id: id,
            name: name,
            manufacturer: isLoopback ? 'Tona' : 'Native MIDI',
            isInput: direction == 'input',
            isOutput: direction == 'output',
            isConnected: connected,
            type:
                isLoopback
                    ? MidiDeviceType.virtual
                    : MidiDeviceType.midirNative,
          ),
        );
      }
      return devices;
    } on FormatException catch (err) {
      debugPrint('[NativeMidiFfi] Failed parsing port list JSON: $err');
      return const <MidiDevice>[];
    }
  }

  /// Subscribes to all hardware `midir` input ports, returning active input subscription count.
  int subscribeAllInputs() {
    final h = _handle;
    if (!isOpen || h == null) return 0;
    final raw = _consumeCString(_subscribeInputsFn(h));
    if (raw == null || raw.isEmpty) return 0;
    try {
      final Object? decoded = jsonDecode(raw);
      if (decoded is! Map<String, dynamic>) return 0;
      final errors = decoded['errors'];
      if (errors is List<dynamic> && errors.isNotEmpty) {
        debugPrint('[NativeMidiFfi] Input subscription notices: $errors');
      }
      return (decoded['subscribed_count'] as num?)?.toInt() ?? 0;
    } on FormatException catch (err) {
      debugPrint('[NativeMidiFfi] Failed parsing subscribe JSON: $err');
      return 0;
    }
  }

  /// Drains up to [maxEvents] received MIDI packets from Rust's lock-free input rings.
  List<DrainedNativeMidiEvent> pollEvents({int maxEvents = 128}) {
    final h = _handle;
    if (!isOpen || h == null) return const <DrainedNativeMidiEvent>[];
    final raw = _consumeCString(_pollEventsFn(h, maxEvents.clamp(1, 4096)));
    if (raw == null || raw.isEmpty) return const <DrainedNativeMidiEvent>[];
    try {
      final Object? decoded = jsonDecode(raw);
      if (decoded is! Map<String, dynamic>) {
        return const <DrainedNativeMidiEvent>[];
      }
      final Object? evList = decoded['events'];
      if (evList is! List<dynamic> || evList.isEmpty) {
        return const <DrainedNativeMidiEvent>[];
      }
      final out = <DrainedNativeMidiEvent>[];
      for (final Object? item in evList) {
        if (item is! Map<String, dynamic>) continue;
        final Object? bytesRaw = item['bytes'];
        if (bytesRaw is! List<dynamic> || bytesRaw.isEmpty) continue;
        final packetBytes = <int>[
          for (final Object? b in bytesRaw)
            if (b is num) b.toInt() & 0xFF,
        ];
        if (packetBytes.isEmpty) continue;
        out.add(
          DrainedNativeMidiEvent(
            portId: item['port_id'] as String? ?? '',
            portName: item['port_name'] as String? ?? 'Native MIDI',
            timestampUs: (item['timestamp_us'] as num?)?.toInt() ?? 0,
            bytes: packetBytes,
          ),
        );
      }
      return out;
    } on FormatException catch (err) {
      debugPrint('[NativeMidiFfi] Failed parsing MIDI events JSON: $err');
      return const <DrainedNativeMidiEvent>[];
    }
  }

  /// Sends raw MIDI bytes (controller LED / motorized-fader feedback) through Rust `midir`.
  int sendBytes(List<int> bytes, {String? targetPortId}) {
    final h = _handle;
    if (!isOpen || h == null || bytes.isEmpty) return -1;
    final dataPtr = malloc<ffi.Uint8>(bytes.length);
    final ffi.Pointer<Utf8> targetPtr =
        (targetPortId != null && targetPortId.trim().isNotEmpty)
            ? targetPortId.trim().toNativeUtf8()
            : ffi.nullptr;
    try {
      final dataList = dataPtr.asTypedList(bytes.length);
      for (int i = 0; i < bytes.length; i++) {
        dataList[i] = bytes[i] & 0xFF;
      }
      final status = _sendBytesFn(h, targetPtr, dataPtr, bytes.length);
      if (status < 0) {
        final detail = lastError() ?? 'code $status';
        debugPrint('[NativeMidiFfi] Outbound MIDI send failed: $detail');
      }
      return status;
    } finally {
      if (targetPtr != ffi.nullptr) {
        malloc.free(targetPtr);
      }
      malloc.free(dataPtr);
    }
  }

  /// Attaches a bidirectional loopback MIDI port pair on the Rust `NativeMidiManager`.
  NativeMidiLoopbackPorts? attachLoopback(String name) {
    final h = _handle;
    if (!isOpen || h == null) return null;
    final namePtr = name.toNativeUtf8();
    final String? raw;
    try {
      raw = _consumeCString(_attachLoopbackFn(h, namePtr));
    } finally {
      malloc.free(namePtr);
    }
    if (raw == null || raw.isEmpty) return null;
    try {
      final Object? decoded = jsonDecode(raw);
      if (decoded is! Map<String, dynamic>) return null;
      return NativeMidiLoopbackPorts(
        inputPortId: decoded['input_port_id'] as String? ?? '',
        outputPortId: decoded['output_port_id'] as String? ?? '',
        name: decoded['name'] as String? ?? name,
      );
    } on FormatException catch (err) {
      debugPrint('[NativeMidiFfi] Failed parsing loopback pair JSON: $err');
      return null;
    }
  }

  /// Pushes a raw MIDI 1.0 packet into a loopback input ring on the Rust side.
  bool pushLoopbackInput(
    String inputPortId,
    List<int> bytes, {
    int timestampUs = 0,
  }) {
    final h = _handle;
    if (!isOpen || h == null || bytes.isEmpty) return false;
    final idPtr = inputPortId.toNativeUtf8();
    final dataPtr = malloc<ffi.Uint8>(bytes.length);
    try {
      final buf = dataPtr.asTypedList(bytes.length);
      for (int i = 0; i < bytes.length; i++) {
        buf[i] = bytes[i] & 0xFF;
      }
      final rc = _pushLoopbackFn(h, idPtr, dataPtr, bytes.length, timestampUs);
      if (rc != 0) {
        debugPrint(
          '[NativeMidiFfi] Loopback input push failed: ${lastError() ?? rc}',
        );
      }
      return rc == 0;
    } finally {
      malloc.free(idPtr);
      malloc.free(dataPtr);
    }
  }

  /// Drains recorded outbound MIDI packets sent to a loopback output port.
  List<List<int>> drainLoopbackOutput(String outputPortId) {
    final h = _handle;
    if (!isOpen || h == null) return const <List<int>>[];
    final idPtr = outputPortId.toNativeUtf8();
    final String? raw;
    try {
      raw = _consumeCString(_drainLoopbackOutFn(h, idPtr));
    } finally {
      malloc.free(idPtr);
    }
    if (raw == null || raw.isEmpty) return const <List<int>>[];
    try {
      final Object? decoded = jsonDecode(raw);
      if (decoded is! List<dynamic>) return const <List<int>>[];
      return <List<int>>[
        for (final Object? pkt in decoded)
          if (pkt is List<dynamic>)
            <int>[
              for (final Object? b in pkt)
                if (b is num) b.toInt() & 0xFF,
            ],
      ];
    } on FormatException catch (err) {
      debugPrint('[NativeMidiFfi] Failed parsing loopback output JSON: $err');
      return const <List<int>>[];
    }
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    final h = _handle;
    _handle = null;
    if (h != null && h != ffi.nullptr) {
      _destroyFn(h);
    }
  }
}
