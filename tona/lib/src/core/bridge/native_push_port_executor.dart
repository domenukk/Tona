import 'dart:async';
import 'dart:convert';
import 'dart:ffi' as ffi;
import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:flutter/foundation.dart';

import '../protocol/studio_protocol.g.dart';

typedef _TonaStudioNativeCreateNative = ffi.Pointer<ffi.Void> Function();
typedef _TonaStudioNativeCreateDart = ffi.Pointer<ffi.Void> Function();

typedef _TonaStudioNativeDestroyNative =
    ffi.Void Function(ffi.Pointer<ffi.Void> instance);
typedef TonaStudioNativeDestroyDart =
    void Function(ffi.Pointer<ffi.Void> instance);

typedef _TonaStudioNativePostCommandNative =
    ffi.Bool Function(
      ffi.Pointer<ffi.Void> instance,
      ffi.Pointer<ffi.Char> jsonPtr,
    );
typedef TonaStudioNativePostCommandDart =
    bool Function(
      ffi.Pointer<ffi.Void> instance,
      ffi.Pointer<ffi.Char> jsonPtr,
    );

typedef _TonaStudioNativePostCommandBytesNative =
    ffi.Bool Function(
      ffi.Pointer<ffi.Void> instance,
      ffi.Pointer<ffi.Uint8> jsonPtr,
      ffi.Size jsonLen,
    );
typedef TonaStudioNativePostCommandBytesDart =
    bool Function(
      ffi.Pointer<ffi.Void> instance,
      ffi.Pointer<ffi.Uint8> jsonPtr,
      int jsonLen,
    );

/// Callback signature: `extern "C" fn(data_ptr: *const u8, data_len: usize)`
typedef NativePushCallbackNative =
    ffi.Void Function(ffi.Pointer<ffi.Uint8> dataPtr, ffi.IntPtr dataLen);
typedef NativePushCallbackDart =
    void Function(ffi.Pointer<ffi.Uint8> dataPtr, int dataLen);

typedef _TonaStudioNativeRegisterCallbackNative =
    ffi.Void Function(
      ffi.Pointer<ffi.Void> instance,
      ffi.Pointer<ffi.NativeFunction<NativePushCallbackNative>> callback,
    );
typedef TonaStudioNativeRegisterCallbackDart =
    void Function(
      ffi.Pointer<ffi.Void> instance,
      ffi.Pointer<ffi.NativeFunction<NativePushCallbackNative>> callback,
    );

typedef _TonaStudioNativeFreeStringNative =
    ffi.Void Function(ffi.Pointer<ffi.Char> ptr);
typedef TonaStudioNativeFreeStringDart =
    void Function(ffi.Pointer<ffi.Char> ptr);

typedef _TonaStudioNativeBufferCountNative = ffi.Size Function();
typedef TonaStudioNativeBufferCountDart = int Function();

/// Candidate dev-mode library paths for loading `libtona_studio_native` via `dart:ffi`.
/// Release builds never probe relative CWD paths or world-writable `/tmp` directories (`P0-3`).
const List<String> studioNativeSearchPaths = <String>[
  '../target/release/libtona_studio_native.so',
  '../target/debug/libtona_studio_native.so',
  'target/release/libtona_studio_native.so',
  'target/debug/libtona_studio_native.so',
  'libtona_studio_native.so',
  '../target/release/libtona_studio_native.dylib',
  '../target/debug/libtona_studio_native.dylib',
  'target/release/libtona_studio_native.dylib',
  'target/debug/libtona_studio_native.dylib',
  'libtona_studio_native.dylib',
  '../target/release/tona_studio_native.dll',
  '../target/debug/tona_studio_native.dll',
  'target/release/tona_studio_native.dll',
  'target/debug/tona_studio_native.dll',
  'tona_studio_native.dll',
];

/// Non-blocking push port executor backed by `crates/tona-studio-native`.
///
/// Dispatches commands and intents non-blockingly over a bounded lock-free channel,
/// receiving [`ServerEnvelope`] deltas and 60 Hz telemetry over a registered
/// asynchronous Dart [`ffi.NativeCallable.listener`].
class NativePushPortExecutor {
  NativePushPortExecutor({
    required ffi.Pointer<ffi.Void> instance,
    required TonaStudioNativeDestroyDart destroyFn,
    required TonaStudioNativePostCommandDart postCommandFn,
    required TonaStudioNativeRegisterCallbackDart registerCallbackFn,
    TonaStudioNativePostCommandBytesDart? postCommandBytesFn,
    TonaStudioNativeFreeStringDart? freeStringFn,
    TonaStudioNativeBufferCountDart? inFlightBuffersFn,
    TonaStudioNativeBufferCountDart? totalAllocatedBuffersFn,
    TonaStudioNativeBufferCountDart? totalFreedBuffersFn,
  }) : _instance = instance,
       _destroyFn = destroyFn,
       _postCommandFn = postCommandFn,
       _postCommandBytesFn = postCommandBytesFn,
       _registerCallbackFn = registerCallbackFn,
       _freeStringFn = freeStringFn,
       _inFlightBuffersFn = inFlightBuffersFn,
       _totalAllocatedBuffersFn = totalAllocatedBuffersFn,
       _totalFreedBuffersFn = totalFreedBuffersFn {
    _streamController = StreamController<ServerEnvelope>.broadcast(
      onListen: _enableNativePushCallback,
      onCancel: _disableNativePushCallback,
    );
  }

  static final Converter<List<int>, Object?> _utf8JsonDecoder = utf8.decoder
      .fuse(json.decoder);
  static final JsonUtf8Encoder _jsonUtf8Encoder = JsonUtf8Encoder();

  ffi.Pointer<ffi.Void>? _instance;
  final TonaStudioNativeDestroyDart _destroyFn;
  final TonaStudioNativePostCommandDart _postCommandFn;
  final TonaStudioNativePostCommandBytesDart? _postCommandBytesFn;
  final TonaStudioNativeRegisterCallbackDart _registerCallbackFn;
  final TonaStudioNativeFreeStringDart? _freeStringFn;
  final TonaStudioNativeBufferCountDart? _inFlightBuffersFn;
  final TonaStudioNativeBufferCountDart? _totalAllocatedBuffersFn;
  final TonaStudioNativeBufferCountDart? _totalFreedBuffersFn;

  late final StreamController<ServerEnvelope> _streamController;
  ffi.NativeCallable<NativePushCallbackNative>? _nativeCallable;
  ffi.Pointer<ffi.Uint8> _scratchCmdBuf = ffi.nullptr;
  int _scratchCmdCap = 0;
  bool _disposed = false;

  /// True when the native instance handle is active and valid.
  bool get isAvailable =>
      !_disposed && _instance != null && _instance != ffi.nullptr;

  /// Stream of server envelopes received asynchronously over the native push port.
  Stream<ServerEnvelope> get serverEvents => _streamController.stream;

  /// Number of push buffers currently in flight across the C-ABI boundary.
  int get inFlightBuffers => _inFlightBuffersFn?.call() ?? 0;

  /// Cumulative number of push buffers allocated by the native worker.
  int get totalAllocatedBuffers => _totalAllocatedBuffersFn?.call() ?? 0;

  /// Cumulative number of push buffers freed by the Dart receiver.
  int get totalFreedBuffers => _totalFreedBuffersFn?.call() ?? 0;

  void _enableNativePushCallback() {
    final inst = _instance;
    if (_disposed || inst == null || inst == ffi.nullptr) return;

    final callable =
        _nativeCallable ??=
            (ffi.NativeCallable<NativePushCallbackNative>.listener(
              _handleNativePushCallback,
            )..keepIsolateAlive = false);
    _registerCallbackFn(inst, callable.nativeFunction);
  }

  void _disableNativePushCallback() {
    final inst = _instance;
    if (inst != null && inst != ffi.nullptr) {
      _registerCallbackFn(inst, ffi.nullptr);
    }
  }

  void _handleNativePushCallback(ffi.Pointer<ffi.Uint8> dataPtr, int dataLen) {
    if (dataPtr == ffi.nullptr) {
      return;
    }
    try {
      if (_disposed || !_streamController.hasListener || dataLen <= 0) {
        return;
      }
      // Zero-copy view over the owned C-ABI buffer + single-pass fused UTF-8 JSON decode.
      final Uint8List view = dataPtr.asTypedList(dataLen);
      final Object? decoded = _utf8JsonDecoder.convert(view);
      if (decoded is Map<String, Object?>) {
        final serverEnvelope = ServerEnvelope.fromJson(decoded);
        _streamController.add(serverEnvelope);
      } else {
        debugPrint(
          '[NativePushPort] Unexpected non-map ServerEnvelope payload: ${decoded.runtimeType}',
        );
      }
    } on Object catch (e, st) {
      debugPrint('[NativePushPort] Error decoding ServerEnvelope: $e\n$st');
      if (!_streamController.isClosed) {
        _streamController.addError(e, st);
      }
    } finally {
      _freeStringFn?.call(dataPtr.cast<ffi.Char>());
    }
  }

  /// Dispatches a command or intent non-blockingly over the push port.
  bool postCommand(Object? command) {
    final inst = _instance;
    if (!isAvailable || inst == null) return false;

    final postBytes = _postCommandBytesFn;
    if (postBytes != null) {
      final List<int> utf8Bytes;
      if (command is String) {
        utf8Bytes = utf8.encode(command);
      } else if (command is ClientEnvelope) {
        utf8Bytes = _jsonUtf8Encoder.convert(command.toJson());
      } else if (command is StudioCommand) {
        final envelope = ClientEnvelope(
          clientSeq: const ClientSeq(0),
          baseRev: const Rev(0),
          command: command,
        );
        utf8Bytes = _jsonUtf8Encoder.convert(envelope.toJson());
      } else if (command is StudioIntent) {
        final envelope = ClientEnvelope(
          clientSeq: const ClientSeq(0),
          baseRev: const Rev(0),
          command: StudioCommandApplyIntent(command),
        );
        utf8Bytes = _jsonUtf8Encoder.convert(envelope.toJson());
      } else if (command is Map<String, Object?>) {
        utf8Bytes = _jsonUtf8Encoder.convert(command);
      } else {
        return false;
      }

      if (utf8Bytes.isEmpty) return false;
      final int needed = utf8Bytes.length;
      if (_scratchCmdBuf == ffi.nullptr || _scratchCmdCap < needed) {
        if (_scratchCmdBuf != ffi.nullptr) {
          malloc.free(_scratchCmdBuf);
        }
        final int nextCap = needed < 4096 ? 4096 : needed * 2;
        _scratchCmdBuf = malloc.allocate<ffi.Uint8>(nextCap);
        _scratchCmdCap = nextCap;
      }
      _scratchCmdBuf.asTypedList(needed).setAll(0, utf8Bytes);
      return postBytes(inst, _scratchCmdBuf, needed);
    }

    final String jsonStr;
    if (command is String) {
      jsonStr = command;
    } else if (command is ClientEnvelope) {
      jsonStr = jsonEncode(command.toJson());
    } else if (command is StudioCommand) {
      final envelope = ClientEnvelope(
        clientSeq: const ClientSeq(0),
        baseRev: const Rev(0),
        command: command,
      );
      jsonStr = jsonEncode(envelope.toJson());
    } else if (command is StudioIntent) {
      final envelope = ClientEnvelope(
        clientSeq: const ClientSeq(0),
        baseRev: const Rev(0),
        command: StudioCommandApplyIntent(command),
      );
      jsonStr = jsonEncode(envelope.toJson());
    } else if (command is Map<String, Object?>) {
      jsonStr = jsonEncode(command);
    } else {
      return false;
    }

    final nativeStr = jsonStr.toNativeUtf8();
    try {
      return _postCommandFn(inst, nativeStr.cast<ffi.Char>());
    } finally {
      malloc.free(nativeStr);
    }
  }

  /// Dispatches a strongly-typed `ClientEnvelope` non-blockingly.
  bool postClientEnvelope(ClientEnvelope envelope) => postCommand(envelope);

  /// Dispatches a strongly-typed `StudioIntent` non-blockingly.
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
  }) => postClientEnvelope(
    ClientEnvelope(
      clientSeq: clientSeq,
      baseRev: const Rev(0),
      command: StudioCommandApplyIntent(intent),
    ),
  );

  /// Shuts down the background worker and releases resources.
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    final inst = _instance;
    _instance = null;

    if (inst != null && inst != ffi.nullptr) {
      _registerCallbackFn(inst, ffi.nullptr);
      _destroyFn(inst);
    }
    if (_scratchCmdBuf != ffi.nullptr) {
      malloc.free(_scratchCmdBuf);
      _scratchCmdBuf = ffi.nullptr;
      _scratchCmdCap = 0;
    }
    _streamController.close();

    final callable = _nativeCallable;
    _nativeCallable = null;
    if (callable != null) {
      callable.keepIsolateAlive = false;
      // Defer closing the underlying ReceivePort on the root event queue so any
      // callbacks that the native worker posted immediately prior to `_destroyFn`
      // are delivered to `_handleNativePushCallback` and freed in its `finally` block,
      // without registering a FakeTimer inside Flutter widget tests' FakeAsync zone.
      Zone.root.createTimer(const Duration(milliseconds: 5), callable.close);
    }
  }
}

List<String> _platformStudioNativeSearchPaths() {
  final String expectedExt;
  final String bundledName;
  if (Platform.isWindows) {
    expectedExt = '.dll';
    bundledName = 'tona_studio_native.dll';
  } else if (Platform.isMacOS) {
    expectedExt = '.dylib';
    bundledName = 'libtona_studio_native.dylib';
  } else {
    expectedExt = '.so';
    bundledName = 'libtona_studio_native.so';
  }
  final paths = <String>[];
  try {
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    final sep = Platform.pathSeparator;
    paths.add('$exeDir${sep}lib$sep$bundledName');
    paths.add('$exeDir$sep$bundledName');
    if (Platform.isMacOS) {
      paths.add('$exeDir/../Frameworks/$bundledName');
    }
  } on Object catch (err) {
    debugPrint('[NativePushPort] Unable to probe executable directory: $err');
  }
  if (kDebugMode) {
    for (final String path in studioNativeSearchPaths) {
      if (path.endsWith(expectedExt)) {
        paths.add(path);
      }
    }
  }
  return paths;
}

/// Discovers and opens `tona_studio_native` for non-blocking push port interaction.
NativePushPortExecutor? createNativePushPortExecutor({
  String? explicitLibraryPath,
}) {
  final candidatePaths =
      (explicitLibraryPath != null && explicitLibraryPath.isNotEmpty)
          ? <String>[explicitLibraryPath]
          : <String>[
            if (Platform.environment['TONA_STUDIO_NATIVE_LIB_PATH'] != null)
              Platform.environment['TONA_STUDIO_NATIVE_LIB_PATH']!,
            if (Platform.isAndroid) 'libtona_studio_native.so',
            for (final String path in _platformStudioNativeSearchPaths())
              if (File(path).existsSync()) path,
          ];

  for (final candidate in candidatePaths) {
    final isBareSoname = Platform.isAndroid && !candidate.contains('/');
    final String openTarget;
    if (isBareSoname) {
      openTarget = candidate;
    } else {
      final file = File(candidate);
      if (!file.existsSync()) continue;
      openTarget = file.absolute.path;
    }

    try {
      final dylib = ffi.DynamicLibrary.open(openTarget);
      final createFn = dylib.lookupFunction<
        _TonaStudioNativeCreateNative,
        _TonaStudioNativeCreateDart
      >('tona_studio_native_create');
      final destroyFn = dylib.lookupFunction<
        _TonaStudioNativeDestroyNative,
        TonaStudioNativeDestroyDart
      >('tona_studio_native_destroy');
      final postCommandFn = dylib.lookupFunction<
        _TonaStudioNativePostCommandNative,
        TonaStudioNativePostCommandDart
      >('tona_studio_native_post_command');
      final postCommandBytesFn = dylib.lookupFunction<
        _TonaStudioNativePostCommandBytesNative,
        TonaStudioNativePostCommandBytesDart
      >('tona_studio_native_post_command_bytes');
      final registerCallbackFn = dylib.lookupFunction<
        _TonaStudioNativeRegisterCallbackNative,
        TonaStudioNativeRegisterCallbackDart
      >('tona_studio_native_register_callback');
      final freeStringFn = dylib.lookupFunction<
        _TonaStudioNativeFreeStringNative,
        TonaStudioNativeFreeStringDart
      >('tona_studio_native_free_string');
      final inFlightBuffersFn = dylib.lookupFunction<
        _TonaStudioNativeBufferCountNative,
        TonaStudioNativeBufferCountDart
      >('tona_studio_native_in_flight_buffers');
      final totalAllocatedBuffersFn = dylib.lookupFunction<
        _TonaStudioNativeBufferCountNative,
        TonaStudioNativeBufferCountDart
      >('tona_studio_native_total_allocated_buffers');
      final totalFreedBuffersFn = dylib.lookupFunction<
        _TonaStudioNativeBufferCountNative,
        TonaStudioNativeBufferCountDart
      >('tona_studio_native_total_freed_buffers');

      final instance = createFn();
      if (instance != ffi.nullptr) {
        return NativePushPortExecutor(
          instance: instance,
          destroyFn: destroyFn,
          postCommandFn: postCommandFn,
          postCommandBytesFn: postCommandBytesFn,
          registerCallbackFn: registerCallbackFn,
          freeStringFn: freeStringFn,
          inFlightBuffersFn: inFlightBuffersFn,
          totalAllocatedBuffersFn: totalAllocatedBuffersFn,
          totalFreedBuffersFn: totalFreedBuffersFn,
        );
      }
    } on Object catch (err) {
      debugPrint('[NativePushPort] Failed to open $candidate: $err');
    }
  }

  return null;
}
