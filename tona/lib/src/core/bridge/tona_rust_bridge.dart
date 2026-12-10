import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import '../constants/app_constants.dart';
import '../models/studio_collab_models.dart';
import '../protocol/studio_protocol.g.dart';
import 'tona_native_executor.dart';

export '../protocol/studio_protocol.g.dart'
    show
        DrumVoiceKind,
        SendBusSlot,
        StudioIntentAddTrack,
        StudioIntentExecuteLiveCommand,
        StudioIntentInsertDevice,
        StudioNodeKeys,
        StudioParamBounds,
        StudioParamKeys,
        SynthVoiceFamily;
export 'tona_native_executor.dart' show resolveDefaultPersistentStorageDir;
export 'tona_studio_controller.dart';

/// Low-level Native FFI + HTTP/WebSocket transport bridge to `crates/tonalang`.
///
/// Encapsulates platform execution: delegates to `IoNativeExecutor` (C-ABI `dart:ffi`)
/// on desktop/mobile and HTTP/WebSocket transport on Web.
class TonaRustBridge {
  TonaRustBridge._({
    required TonaNativeExecutor nativeExecutor,
    required this.hasExplicitStorageDir,
    required this.hasExplicitServerBaseUrl,
    required this.hasExplicitWsBaseUrl,
    required String serverBaseUrl,
    required String wsBaseUrl,
    required String authToken,
  }) : _nativeExecutor = nativeExecutor,
       _serverBaseUrl = serverBaseUrl,
       _wsBaseUrl = wsBaseUrl,
       _authToken = authToken;

  /// Opens the native `libtonalang.so` shared library if present on the host (Desktop/Mobile),
  /// or falls back to HTTP/WebSocket transport against `serverBaseUrl` (Web/Remote).
  factory TonaRustBridge.open({
    double sampleRate = AppConstants.defaultSampleRate,
    String? storageDirPath,
    String? explicitLibraryPath,
    String? serverBaseUrl,
    String? wsBaseUrl,
    String? authToken,
  }) {
    final executor = createNativeExecutor(
      sampleRate: sampleRate,
      storageDirPath: storageDirPath,
      explicitLibraryPath: explicitLibraryPath,
    );
    return TonaRustBridge._(
      nativeExecutor: executor,
      hasExplicitStorageDir:
          storageDirPath != null && storageDirPath.trim().isNotEmpty,
      hasExplicitServerBaseUrl:
          serverBaseUrl != null && serverBaseUrl.trim().isNotEmpty,
      hasExplicitWsBaseUrl: wsBaseUrl != null && wsBaseUrl.trim().isNotEmpty,
      serverBaseUrl: serverBaseUrl ?? AppConstants.defaultServerBaseUrl,
      wsBaseUrl: wsBaseUrl ?? AppConstants.defaultWsBaseUrl,
      authToken:
          authToken?.trim() ?? AppConstants.resolveInitialServerAuthToken(),
    );
  }

  final TonaNativeExecutor _nativeExecutor;
  TonaNativeExecutor get nativeExecutor => _nativeExecutor;

  /// Active `#s=<hash>` session slug attached as `X-Tona-Session-Id` on HTTP requests (`M25.4`).
  String? activeSessionHash;

  /// Optional callback invoked when a synchronous native FFI command or studio event mutates state.
  void Function(Map<String, dynamic> response)? onMessage;
  bool _isHandlingOnMessage = false;

  void _onMessage(Map<String, dynamic> resp) {
    final cb = onMessage;
    if (cb == null || _isHandlingOnMessage) return;
    _isHandlingOnMessage = true;
    try {
      cb(resp);
    } finally {
      _isHandlingOnMessage = false;
    }
  }

  /// Stream of asynchronous server envelopes pushed from the native push port.
  Stream<ServerEnvelope> get serverEvents => _nativeExecutor.serverEvents;

  /// Dispatches a strongly-typed StudioIntent non-blockingly over native FFI push port.
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
  }) {
    if (isNativeFfiBound) {
      return _nativeExecutor.postIntent(intent, clientSeq: clientSeq);
    }
    return false;
  }

  /// Dispatches a strongly-typed [StudioCommand] non-blockingly over native FFI push port (`M25.4`).
  bool postCommand(
    StudioCommand command, {
    ClientSeq clientSeq = const ClientSeq(0),
    Rev baseRev = const Rev(0),
  }) {
    if (isNativeFfiBound) {
      return _nativeExecutor.postCommand(
        ClientEnvelope(
          clientSeq: clientSeq,
          baseRev: baseRev,
          command: command,
        ),
      );
    }
    return false;
  }

  /// True when an explicit custom `storageDirPath` was passed to `TonaRustBridge.open`.
  final bool hasExplicitStorageDir;

  /// True when an explicit custom `serverBaseUrl` was passed to `TonaRustBridge.open`.
  final bool hasExplicitServerBaseUrl;

  /// True when an explicit custom `wsBaseUrl` was passed to `TonaRustBridge.open`.
  final bool hasExplicitWsBaseUrl;

  /// On-disk storage directory path used by the native Rust studio instance.
  String get storageDirPath => _nativeExecutor.storageDirPath;

  String _serverBaseUrl;
  String _wsBaseUrl;
  String _authToken;

  /// Base URL for HTTP REST calls when operating in Web or Remote Server mode.
  String get serverBaseUrl => _serverBaseUrl;

  /// Base URL for WebSocket `#s=<hash>` collaborative streams.
  String get wsBaseUrl => _wsBaseUrl;

  /// Optional API Bearer authentication token attached to HTTP calls (`--auth-token`).
  String get authToken => _authToken;

  /// Synchronizes custom remote HTTP / WebSocket server URLs and auth token from user preferences (`M25.4`, `ML.82`).
  void applyCustomServerUrls({
    String? customHttpUrl,
    String? customWsUrl,
    String? authToken,
    bool forceOverrideExplicit = false,
  }) {
    final cleanHttp = customHttpUrl?.trim();
    if (cleanHttp != null &&
        cleanHttp.isNotEmpty &&
        (!hasExplicitServerBaseUrl || forceOverrideExplicit)) {
      _serverBaseUrl =
          cleanHttp.endsWith('/')
              ? cleanHttp.substring(0, cleanHttp.length - 1)
              : cleanHttp;
    }
    final cleanWs = customWsUrl?.trim();
    if (cleanWs != null &&
        cleanWs.isNotEmpty &&
        (!hasExplicitWsBaseUrl || forceOverrideExplicit)) {
      _wsBaseUrl =
          cleanWs.endsWith('/')
              ? cleanWs.substring(0, cleanWs.length - 1)
              : cleanWs;
    }
    if (authToken != null) {
      _authToken = authToken.trim();
    }
  }

  bool _disposed = false;

  /// True when bound in-process to `libtonalang.so` via `dart:ffi`.
  bool get isNativeFfiBound => !_disposed && _nativeExecutor.isAvailable;

  /// Executes a `StudioBridgeRequest` synchronously over C-ABI FFI when available.
  Map<String, dynamic> executeNativeCommandSync(Map<String, dynamic> request) {
    if (!isNativeFfiBound) {
      return <String, dynamic>{
        'status': 'error',
        'message': 'Native FFI handle is not bound',
      };
    }
    return _nativeExecutor.executeCommandSync(request);
  }

  /// Sends a command payload and synchronizes document/workspace updates via [_onMessage].
  Map<String, dynamic> sendCommand(Map<String, dynamic> payload) {
    if (isNativeFfiBound) {
      final resp = executeNativeCommandSync(payload);
      if (resp['code_changed'] == true ||
          resp['status'] == 'document_updated' ||
          resp['status'] == 'studio_state' ||
          resp['status'] == 'workspace_updated') {
        _onMessage(resp);
      }
      return resp;
    }
    unawaited(
      executeCommand(payload).then((Map<String, dynamic> resp) {
        if (resp['code_changed'] == true ||
            resp['status'] == 'document_updated' ||
            resp['status'] == 'studio_state' ||
            resp['status'] == 'workspace_updated') {
          _onMessage(resp);
        }
      }),
    );
    return const <String, dynamic>{'status': 'queued'};
  }

  /// Dispatches a studio domain event and synchronizes document/workspace updates via [_onMessage].
  Map<String, dynamic> dispatchStudioEvent(Map<String, dynamic> eventPayload) {
    final payload =
        eventPayload['cmd'] == 'dispatch_studio_event'
            ? eventPayload
            : <String, dynamic>{
              'cmd': 'dispatch_studio_event',
              'event': eventPayload,
            };
    if (isNativeFfiBound) {
      final resp = executeNativeCommandSync(payload);
      if (resp['code_changed'] == true ||
          resp['status'] == 'document_updated' ||
          resp['status'] == 'studio_state' ||
          resp['status'] == 'workspace_updated') {
        _onMessage(resp);
      }
      return resp;
    }
    unawaited(
      executeCommand(payload).then((Map<String, dynamic> resp) {
        if (resp['code_changed'] == true ||
            resp['status'] == 'document_updated' ||
            resp['status'] == 'studio_state' ||
            resp['status'] == 'workspace_updated') {
          _onMessage(resp);
        }
      }),
    );
    return const <String, dynamic>{'status': 'queued'};
  }

  /// Queries the Rust DSP module catalog, accepting both `'catalog'` and `'module_catalog_loaded'`.
  Future<List<ModuleCatalogEntry>> getModuleCatalog() async {
    final decoded = await executeCommand(const <String, dynamic>{
      'cmd': 'get_module_catalog',
    });
    if (decoded['status'] == 'catalog' ||
        decoded['status'] == 'module_catalog_loaded') {
      final rawMods =
          (decoded['modules'] as List<dynamic>?) ?? const <dynamic>[];
      return rawMods
          .whereType<Map<String, dynamic>>()
          .map(ModuleCatalogEntry.fromJson)
          .toList();
    }
    return const <ModuleCatalogEntry>[];
  }

  /// Executes a `StudioBridgeRequest` over FFI if bound, or via HTTP `/api/tona/command`.
  Future<Map<String, dynamic>> executeCommand(
    Map<String, dynamic> request,
  ) async {
    if (isNativeFfiBound) {
      if (request['cmd'] == 'run_co_producer_agent' ||
          request['cmd'] == 'pull_vocal_model') {
        return _nativeExecutor.executeCommandAsync(request);
      }
      return executeNativeCommandSync(request);
    }
    try {
      final uri = Uri.parse('$serverBaseUrl/api/tona/command');
      final isAgentCmd = request['cmd'] == 'run_co_producer_agent';
      final rawSession =
          ((request['session_hash'] as String?) ?? activeSessionHash)?.trim();
      final cleanToken = _authToken.trim();
      final headers = <String, String>{
        'Content-Type': 'application/json',
        if (rawSession != null &&
            rawSession.isNotEmpty &&
            rawSession != 'local')
          'X-Tona-Session-Id': rawSession,
        if (cleanToken.isNotEmpty)
          AppConstants.headerAuthorization:
              '${AppConstants.headerBearerPrefix}$cleanToken',
      };
      final response = await http
          .post(uri, headers: headers, body: jsonEncode(request))
          .timeout(Duration(milliseconds: isAgentCmd ? 95000 : 15000));
      if (response.statusCode != 200) {
        return <String, dynamic>{
          'status': 'error',
          'message':
              'HTTP ${response.statusCode}: ${response.reasonPhrase ?? "Not Found"}',
        };
      }
      final Object? decoded;
      try {
        decoded = jsonDecode(response.body);
      } on Object catch (err) {
        return <String, dynamic>{
          'status': 'error',
          'message': 'Malformed JSON payload: $err',
        };
      }
      if (decoded is Map<String, dynamic>) {
        return decoded;
      }
      return <String, dynamic>{
        'status': 'error',
        'message': 'Invalid HTTP response body',
      };
    } on Object catch (err) {
      return <String, dynamic>{
        'status': 'error',
        'message': 'HTTP bridge transport error: $err',
      };
    }
  }

  /// Releases the underlying C-ABI `TonaNativeStudioInstance`.
  void dispose() {
    if (_disposed) {
      return;
    }
    _disposed = true;
    _nativeExecutor.dispose();
  }
}

/// Extension dispatching heavy native FFI commands off the Flutter UI isolate (`M37.1a`).
extension TonaRustBridgeAsyncNative on TonaRustBridge {
  /// True when native FFI or an HTTP/WebSocket bridge endpoint is available.
  bool get isAvailable => isNativeFfiBound || serverBaseUrl.isNotEmpty;

  /// Executes [request] asynchronously off the Flutter UI isolate when native FFI is bound.
  Future<Map<String, dynamic>> executeNativeCommandAsync(
    Map<String, dynamic> request,
  ) {
    if (!isNativeFfiBound) {
      return Future<Map<String, dynamic>>.value(<String, dynamic>{
        'status': 'error',
        'message': 'Native FFI handle is not bound',
      });
    }
    return nativeExecutor.executeCommandAsync(request);
  }
}
