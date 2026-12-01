// Platform-agnostic stub for TonaNativeExecutor when running on Web or non-FFI environments.
//
// All Direct-AST parsing, 157-module catalog metadata, completions, and audio rendering
// originate dynamically from the Rust Single Source of Truth (`tonalang` / `audio_engine`)
// via C-ABI FFI or HTTP/WebSocket transport with zero client-side duplication or hardcoded strings.

import 'dart:async';

import '../protocol/studio_protocol.g.dart';

abstract class TonaNativeExecutor {
  /// True when a native C-ABI handle is active and bound.
  bool get isAvailable;

  /// On-disk storage directory path bound to this native executor.
  String get storageDirPath;

  /// Stream of server envelopes received asynchronously over the native push port.
  Stream<ServerEnvelope> get serverEvents;

  /// Executes a synchronous command over native FFI.
  Map<String, dynamic> executeCommandSync(Map<String, dynamic> request);

  /// Executes a potentially long-running command asynchronously off the UI isolate when backed by native FFI.
  Future<Map<String, dynamic>> executeCommandAsync(
    Map<String, dynamic> request,
  ) => Future<Map<String, dynamic>>(() => executeCommandSync(request));

  /// Dispatches a strongly-typed StudioIntent non-blockingly over the native push port.
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
  });

  /// Dispatches a StudioCommand or ClientEnvelope non-blockingly over the native push port.
  bool postCommand(Object? command);

  /// Disposes of any active native handles.
  void dispose();
}

/// Web and non-FFI executor: marks FFI as unavailable so TonaRustBridge routes
/// all commands dynamically to the Rust backend over HTTP and WebSockets.
class StubNativeExecutor implements TonaNativeExecutor {
  const StubNativeExecutor({
    this.storageDirPath = 'tona_studio_default_project',
  });

  @override
  Stream<ServerEnvelope> get serverEvents =>
      const Stream<ServerEnvelope>.empty();

  @override
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
  }) => false;

  @override
  bool postCommand(Object? command) => false;

  @override
  bool get isAvailable => false;

  @override
  final String storageDirPath;

  @override
  Map<String, dynamic> executeCommandSync(Map<String, dynamic> request) {
    return const <String, dynamic>{
      'status': 'error',
      'message':
          'Native C-ABI FFI requires desktop; routing dynamically via Rust HTTP/WS bridge',
    };
  }

  @override
  Future<Map<String, dynamic>> executeCommandAsync(
    Map<String, dynamic> request,
  ) => Future<Map<String, dynamic>>(() => executeCommandSync(request));

  @override
  void dispose() {}
}

/// Resolves the deterministic persistent disk directory for the default studio project.
String resolveDefaultPersistentStorageDir() => 'tona_studio_default_project';

/// Factory function returning the stub executor on non-IO platforms.
TonaNativeExecutor createNativeExecutor({
  required double sampleRate,
  String? storageDirPath,
  String? explicitLibraryPath,
}) => StubNativeExecutor(
  storageDirPath: storageDirPath ?? resolveDefaultPersistentStorageDir(),
);
