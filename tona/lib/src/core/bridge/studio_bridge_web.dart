import 'dart:async';
import 'dart:convert';

import 'package:crypto/crypto.dart';
import 'package:flutter/foundation.dart';

import '../constants/app_constants.dart';
import '../protocol/studio_protocol.g.dart';
import 'studio_bridge_web_stub.dart'
    if (dart.library.js_interop) 'studio_bridge_web_browser.dart';

export 'studio_bridge_web_stub.dart'
    if (dart.library.js_interop) 'studio_bridge_web_browser.dart';

/// Storage key for persisting active script source code in browser localStorage.
const String kStudioStorageCodeKey = 'tona_studio_persisted_code';

/// Storage key for persisting active script revision in browser localStorage.
const String kStudioStorageRevKey = 'tona_studio_persisted_rev';

/// Storage key tracking the user's most recently active project/session ID across reloads.
const String kStudioStorageActiveProjectKey = 'tona_studio_active_project_v1';

const Duration _kInteractiveBridgeTimeout = Duration(seconds: 12);
const Duration _kNonBrowserBridgeTimeout = Duration(milliseconds: 3500);
const Duration _kLongExportBridgeTimeout = Duration(seconds: 180);
const int _kMaxAdaptiveExportTimeoutSeconds = 600;
const double _kExportTimeoutPerAudioSecond = 2.5;
const double _kStemsExportTimeoutMultiplier = 1.5;

Duration _resolveAdaptiveExportTimeout(
  String cmd,
  Map<String, Object?> request,
) {
  final rawEvent = request['event'];
  final evMap = rawEvent is Map<Object?, Object?> ? rawEvent : null;
  final rawDur =
      request['duration_seconds'] ??
      request['video_duration_seconds'] ??
      evMap?['duration_seconds'];
  final durSecs =
      rawDur is num && rawDur.isFinite && rawDur > 0 ? rawDur.toDouble() : 0.0;
  if (durSecs <= 0.0) return _kLongExportBridgeTimeout;
  final mult =
      cmd == 'export_stems_zip' || cmd == 'export_video'
          ? _kStemsExportTimeoutMultiplier
          : 1.0;
  final scaledSecs = (_kLongExportBridgeTimeout.inSeconds +
          (durSecs * _kExportTimeoutPerAudioSecond * mult).ceil())
      .clamp(
        _kLongExportBridgeTimeout.inSeconds,
        _kMaxAdaptiveExportTimeoutSeconds,
      );
  return Duration(seconds: scaledSecs);
}

const Set<String> _kLongExportBridgeCommands = <String>{
  'export_file',
  'export_video',
  'export_stems_zip',
  'export_audio_flac',
  'export_flac_audio',
  'export_seekable_tona_bundle_v3',
  'export_tona_bundle',
  'export_tona_bundle_v3',
  'export_project_tree_zip',
  'export_project_tree',
  'export_ableton_als',
  'export_midi_smf',
  'import_project_bundle',
  'import_seekable_tona_bundle_v3',
  'import_tona_bundle',
  'import_tona_bundle_v3',
  'import_project_tree_zip',
  'import_project_tree',
  'import_midi_bytes',
  'import_midi',
  'import_midi_smf',
  'import_als_xml',
  'import_als_bytes',
  'import_ableton_als',
  'load_custom_sample_wav',
  'load_custom_sample_flac',
  'get_mipmap_waveform_pyramid',
  'register_sample_cas_asset',
  'render_offline_audio',
  'render_mastered_offline_audio',
  'bounce_in_place',
  'freeze_track',
  'consolidate_selection',
  'consolidate_clips',
  'render_comp_takes',
};

/// Resolves the Web Worker bridge command timeout for [request], extending
/// offline render, bounce, freeze, consolidate, comp, and export commands to
/// [_kLongExportBridgeTimeout] (`180s`) while keeping interactive commands at
/// [_kInteractiveBridgeTimeout] (`12s`) (`M40.8g`).
Duration resolveStudioBridgeCommandTimeout(
  Map<String, Object?> request, {
  required bool isRealBrowserWorker,
}) {
  if (!isRealBrowserWorker) return _kNonBrowserBridgeTimeout;
  final cmd = (request['cmd'] as String? ?? '').trim();
  if (_kLongExportBridgeCommands.contains(cmd)) {
    return _resolveAdaptiveExportTimeout(cmd, request);
  }
  if (cmd == 'dispatch_studio_event') {
    final rawEvent = request['event'];
    if (rawEvent is Map<Object?, Object?>) {
      final eventKind = (rawEvent['event_kind'] as String? ?? '').trim();
      if (_kLongExportBridgeCommands.contains(eventKind)) {
        return _resolveAdaptiveExportTimeout(eventKind, request);
      }
    }
  }
  return _kInteractiveBridgeTimeout;
}

/// Normalizes a project or `#s=<hash>` session identifier for web persistence scoping (`M22.2`).
String normalizeWebSessionProjectId(String? raw) {
  if (raw == null) return 'default_project';
  var clean = raw.trim();
  final hashIdx = clean.indexOf('#');
  if (hashIdx >= 0) {
    clean = clean.substring(hashIdx + 1);
  }
  if (clean.startsWith('s=')) {
    clean = clean.substring(2);
  }
  final ampIdx = clean.indexOf('&');
  if (ampIdx >= 0) {
    clean = clean.substring(0, ampIdx);
  }
  final buf = StringBuffer();
  for (int i = 0; i < clean.length; i++) {
    final c = clean.codeUnitAt(i);
    if ((c >= 0x30 && c <= 0x39) ||
        (c >= 0x41 && c <= 0x5A) ||
        (c >= 0x61 && c <= 0x7A) ||
        c == 0x5F ||
        c == 0x2D) {
      buf.writeCharCode(c);
    }
  }
  final filtered = buf.toString();
  return filtered.isEmpty ? 'default_project' : filtered;
}

/// Extracts the active `#s=<hash>` session identifier from [uri], or `'default_project'` if none.
String resolveWebProjectIdFromUri(Uri uri) {
  final frag = uri.fragment.trim();
  if (frag.startsWith('s=') || frag.contains('&s=')) {
    for (final part in frag.split('&')) {
      if (part.startsWith('s=')) {
        return normalizeWebSessionProjectId(part.substring(2));
      }
    }
  }
  final querySession =
      uri.queryParameters['s'] ?? uri.queryParameters['session'];
  if (querySession != null && querySession.trim().isNotEmpty) {
    return normalizeWebSessionProjectId(querySession);
  }
  return 'default_project';
}

/// Returns the session-scoped `localStorage` code key for [projectId].
String studioStorageCodeKeyForProject(String projectId) {
  final norm = normalizeWebSessionProjectId(projectId);
  return norm == 'default_project'
      ? kStudioStorageCodeKey
      : '$kStudioStorageCodeKey:$norm';
}

/// Returns the session-scoped `localStorage` revision key for [projectId].
String studioStorageRevKeyForProject(String projectId) {
  final norm = normalizeWebSessionProjectId(projectId);
  return norm == 'default_project'
      ? kStudioStorageRevKey
      : '$kStudioStorageRevKey:$norm';
}

/// Worker event tag carrying authoritative `sample_cas_refs` extracted from Web `DocumentUpdated` (`M40.8c`).
const String kWorkerSampleCasRefsSyncType = 'worker_sample_cas_refs_sync';

/// Worker event tag carrying a newly committed Web recording take CAS pair (`M40.8c`).
const String kWorkerTakeCasRecordedType = 'worker_take_cas_recorded';

/// JSON field key carrying authoritative `logicalPath -> sha256Hex` sample CAS mappings (`M40.8c`).
const String kSampleCasRefsField = 'sample_cas_refs';
const String _kMetadataField = 'metadata';
const String _kStudioStateField = 'studio_state';
const String _kDocUpdatedCamelField = 'documentUpdated';
const String _kDocUpdatedSnakeField = 'document_updated';

/// Returns `true` when [sha256Hex] is the synthetic `SHA-256(utf8(rawPath))` placeholder
/// inserted by native metadata extraction for non-CAS string literals (`M40.8c`).
bool isSyntheticSamplePathSha256(String rawPath, String sha256Hex) {
  final cleanSha = sha256Hex.trim().toLowerCase();
  if (cleanSha.length != 64 || rawPath.isEmpty) return false;
  if (cleanSha == sha256.convert(utf8.encode(rawPath)).toString()) return true;
  final trimmed = rawPath.trim();
  return trimmed != rawPath &&
      trimmed.isNotEmpty &&
      cleanSha == sha256.convert(utf8.encode(trimmed)).toString();
}

Map<String, String>? _coerceSampleCasRefsMap(Object? raw) {
  if (raw is! Map<Object?, Object?>) return null;
  final out = <String, String>{};
  for (final entry in raw.entries) {
    final key = (entry.key?.toString() ?? '').trim();
    final val = (entry.value?.toString() ?? '').trim();
    if (key.isNotEmpty &&
        val.isNotEmpty &&
        !isSyntheticSamplePathSha256(key, val)) {
      out[key] = val;
    }
  }
  return out;
}

/// Extracts top-level or nested `sample_cas_refs` from a Web worker `DocumentUpdated` message (`M40.8c`).
Map<String, String>? extractWebDocumentSampleCasRefs(Object? rawDoc) {
  if (rawDoc is! Map<Object?, Object?>) return null;
  final direct = _coerceSampleCasRefsMap(rawDoc[kSampleCasRefsField]);
  if (direct != null) return direct;
  final meta = rawDoc[_kMetadataField];
  if (meta is Map<Object?, Object?>) {
    final fromMeta = _coerceSampleCasRefsMap(meta[kSampleCasRefsField]);
    if (fromMeta != null) return fromMeta;
  }
  final st = rawDoc[_kStudioStateField];
  if (st is Map<Object?, Object?>) {
    final stDirect = _coerceSampleCasRefsMap(st[kSampleCasRefsField]);
    if (stDirect != null) return stDirect;
    final stMeta = st[_kMetadataField];
    if (stMeta is Map<Object?, Object?>) {
      final fromStMeta = _coerceSampleCasRefsMap(stMeta[kSampleCasRefsField]);
      if (fromStMeta != null) return fromStMeta;
    }
  }
  return extractWebDocumentSampleCasRefs(rawDoc[_kDocUpdatedCamelField]) ??
      extractWebDocumentSampleCasRefs(rawDoc[_kDocUpdatedSnakeField]);
}

/// Abstract transport interface decoupling `StudioBridgeWeb` from the physical browser `Worker`.
abstract interface class WebWorkerTransport {
  /// Sends a message payload to the worker.
  void postMessage(Object message);

  /// Stream of raw message payloads emitted by the worker.
  Stream<Object?> get onMessage;

  /// Shuts down the transport worker.
  void terminate();
}

/// Web Worker bridge dispatching commands asynchronously to `tona_studio_worker.js`.
///
/// Communicates over non-blocking `postMessage` channels, streaming
/// [`ServerEnvelope`] delta events and 60 Hz real-time telemetry frames.
class StudioBridgeWeb {
  StudioBridgeWeb({
    WebWorkerTransport? transport,
    this.workerScript = 'tona_studio_worker.js',
    String projectId = 'default_project',
  }) : _projectId = normalizeWebSessionProjectId(projectId),
       _transport =
           transport ?? BrowserWebWorkerTransport(workerScript: workerScript) {
    _reloadPersistedStorage();
    _initBridge();
  }

  final WebWorkerTransport _transport;
  final String workerScript;
  String _projectId;

  /// Active session-scoped project identifier (`'default_project'` or normalized `#s=<hash>`).
  String get projectId => _projectId;

  /// Switches the active session project ID (`#s=<hash>`), isolating storage keys and worker snapshots.
  void setProjectId(
    String nextProjectId, {
    bool preserveCurrentSource = false,
  }) {
    final normalized = normalizeWebSessionProjectId(nextProjectId);
    if (normalized == _projectId) return;
    _flushPendingStorageSave();
    final previousCode = _persistedCode;
    final previousRev = _persistedRev;
    _projectId = normalized;
    _latestSampleCasRefs = null;
    _recordedTakeCasRefs.clear();
    if (preserveCurrentSource && previousCode.isNotEmpty) {
      browserStorageSetItem(
        studioStorageCodeKeyForProject(_projectId),
        previousCode,
      );
      browserStorageSetItem(
        studioStorageRevKeyForProject(_projectId),
        '$previousRev',
      );
    }
    _reloadPersistedStorage();
    if (!_disposed) {
      _transport.postMessage(<String, Object?>{
        'type': 'switch_project',
        'projectId': _projectId,
        if (preserveCurrentSource) 'preserveCurrentSource': true,
      });
    }
  }

  void _reloadPersistedStorage() {
    final storedCode = browserStorageGetItem(
      studioStorageCodeKeyForProject(_projectId),
    );
    _persistedCode =
        (storedCode != null && storedCode.isNotEmpty) ? storedCode : '';
    final storedRevStr = browserStorageGetItem(
      studioStorageRevKeyForProject(_projectId),
    );
    _persistedRev = int.tryParse(storedRevStr ?? '') ?? 1;
    _lastSavedProjectId = _persistedCode.isNotEmpty ? _projectId : null;
    _lastSavedCode = _persistedCode;
    _lastSavedRev = _persistedRev;
  }

  void _syncPersistedStorageFromEnvelope(ServerEnvelope envelope) {
    if (envelope is ServerEnvelopeSnapshot && envelope.source.isNotEmpty) {
      _persistedCode = envelope.source;
      if (envelope.rev.value > 0) {
        _persistedRev = envelope.rev.value;
      }
      _scheduleSavePersistedStorage();
      return;
    }
    if (envelope is ServerEnvelopeStateDelta) {
      for (final slice in envelope.delta.changedSlices) {
        if (slice is WorkspaceSlice && slice.codeText.isNotEmpty) {
          _persistedCode = slice.codeText;
          if (envelope.delta.rev.value > 0) {
            _persistedRev = envelope.delta.rev.value;
          }
          _scheduleSavePersistedStorage();
          return;
        }
      }
    }
  }

  /// Coalesces localStorage snapshot writes onto a trailing timer so rapid
  /// clicks/drags never block the browser UI thread with synchronous storage I/O.
  void persistCodeSnapshot(String code, int revision) {
    if (code.isEmpty) return;
    _persistedCode = code;
    if (revision > 0) {
      _persistedRev = revision;
    }
    _scheduleSavePersistedStorage();
  }

  void _scheduleSavePersistedStorage() {
    if (_disposed || _persistedCode.isEmpty) return;
    if (_lastSavedProjectId == _projectId &&
        _lastSavedCode == _persistedCode &&
        _lastSavedRev == _persistedRev) {
      _storageSaveTimer?.cancel();
      _storageSaveTimer = null;
      return;
    }
    _storageSaveTimer?.cancel();
    _storageSaveTimer = Timer(
      const Duration(milliseconds: 350),
      _flushPendingStorageSave,
    );
  }

  void _flushPendingStorageSave() {
    _storageSaveTimer?.cancel();
    _storageSaveTimer = null;
    _savePersistedStorage();
  }

  void _savePersistedStorage() {
    _storageSaveTimer?.cancel();
    _storageSaveTimer = null;
    if (_persistedCode.isNotEmpty) {
      if (_persistedCode.trim() != AppConstants.defaultStarterScript.trim()) {
        browserStorageSetItem(kStudioStorageActiveProjectKey, _projectId);
      }
      browserStorageSetItem(
        studioStorageCodeKeyForProject(_projectId),
        _persistedCode,
      );
      browserStorageSetItem(
        studioStorageRevKeyForProject(_projectId),
        _persistedRev.toString(),
      );
      _lastSavedProjectId = _projectId;
      _lastSavedCode = _persistedCode;
      _lastSavedRev = _persistedRev;
    }
  }

  Timer? _storageSaveTimer;
  String? _lastSavedProjectId;
  String _lastSavedCode = '';
  int _lastSavedRev = -1;

  final StreamController<ServerEnvelope> _eventsController =
      StreamController<ServerEnvelope>.broadcast();
  final StreamController<Map<String, Object?>>
  _collabSampleCasEventsController =
      StreamController<Map<String, Object?>>.broadcast();
  final Map<String, Completer<Map<String, dynamic>>> _pendingRequests =
      <String, Completer<Map<String, dynamic>>>{};
  int _requestSeq = 0;
  StreamSubscription<Object?>? _workerSub;
  bool _disposed = false;
  bool _isWasmReady = false;
  String? _wasmErrorMessage;
  final Completer<void> _wasmReadyCompleter = Completer<void>();

  /// True when the web worker bridge is active and initialized.
  bool get isAvailable => !_disposed;

  /// True when the underlying WASM module in the worker is ready.
  bool get isWasmReady => _isWasmReady;

  /// Concrete initialization error message when the worker emits `'wasm_error'`, or `null` when healthy.
  String? get wasmErrorMessage => _wasmErrorMessage;

  /// True when WASM initialization failed in the worker.
  bool get hasWasmError => _wasmErrorMessage != null;

  /// Underlying transport.
  WebWorkerTransport get transport => _transport;

  /// Stream of strongly-typed [`ServerEnvelope`] events received from the Web Worker.
  Stream<ServerEnvelope> get serverEvents => _eventsController.stream;

  /// Stream of `#s=<hash>` binary CAS sample sync events emitted by the Web Worker (`M39.4`).
  Stream<Map<String, Object?>> get collabSampleCasEvents =>
      _collabSampleCasEventsController.stream;

  Map<String, String>? _latestSampleCasRefs;
  final Map<String, String> _recordedTakeCasRefs = <String, String>{};

  /// Latest authoritative `sample_cas_refs` snapshot received from the Web Worker (`M40.8c`).
  Map<String, String>? get latestSampleCasRefs =>
      _latestSampleCasRefs == null
          ? null
          : Map<String, String>.unmodifiable(_latestSampleCasRefs!);

  /// Recorded Web microphone take CAS references observed on this project (`M40.8c`).
  Map<String, String> get recordedTakeCasRefs =>
      Map<String, String>.unmodifiable(_recordedTakeCasRefs);

  String _persistedCode = '';
  int _persistedRev = 1;

  /// Active script source code retained across operations.
  String get persistedCode => _persistedCode;

  /// Active script revision retained across operations.
  int get persistedRev => _persistedRev;

  void _initBridge() {
    _workerSub = _transport.onMessage.listen(
      _handleWorkerMessage,
      onError: (Object error) {
        debugPrint('[StudioBridgeWeb] Worker error: $error');
      },
    );

    // Bootstrap worker and transfer AudioWorklet MessagePort when available (`M25.4`).
    final initialToken = AppConstants.resolveInitialServerAuthToken();
    final initPayload = <String, Object?>{
      'type': 'init',
      'projectId': _projectId,
      'workerScript': workerScript,
      if (initialToken.isNotEmpty) 'authToken': initialToken,
    };
    final audioPort = takeStudioWorkerAudioPort();
    if (_transport is BrowserWebWorkerTransport && audioPort != null) {
      _transport.postInitWithAudioPort(initPayload, audioPort);
    } else {
      _transport.postMessage(initPayload);
    }
  }

  void _failPendingRequestsWithWasmError(String diagnosticMessage) {
    if (_pendingRequests.isEmpty) return;
    final pending = List<Completer<Map<String, dynamic>>>.from(
      _pendingRequests.values,
    );
    _pendingRequests.clear();
    for (final completer in pending) {
      if (!completer.isCompleted) {
        completer.complete(<String, dynamic>{
          'status': 'error',
          'message': diagnosticMessage,
        });
      }
    }
  }

  void _handleWorkerMessage(Object? rawMsg) {
    if (_disposed || rawMsg == null) return;

    try {
      final Map<String, Object?> map;
      if (rawMsg is String) {
        map =
            (jsonDecode(rawMsg) as Map<String, Object?>?) ??
            <String, Object?>{};
      } else if (rawMsg is Map<String, Object?>) {
        map = rawMsg;
      } else if (rawMsg is Map) {
        map = rawMsg.cast<String, Object?>();
      } else {
        return;
      }

      final type = (map['type'] ?? map['event']) as String?;
      if (type == 'collab_sample_cas_published' ||
          type == 'collab_sample_cas_uploaded' ||
          type == 'collab_sample_cas_hydrated' ||
          type == 'collab_sample_cas_error') {
        if (!_collabSampleCasEventsController.isClosed) {
          _collabSampleCasEventsController.add(
            Map<String, Object?>.unmodifiable(<String, Object?>{
              ...map,
              'type': type,
            }),
          );
        }
        return;
      }
      if (type == 'wasm_error') {
        _isWasmReady = false;
        final rawError =
            (map['error'] ?? map['message'])?.toString().trim() ?? '';
        _wasmErrorMessage =
            rawError.isNotEmpty ? rawError : 'WASM worker failed to initialize';
        final diagnostic = 'WASM initialization error: $_wasmErrorMessage';
        debugPrint('[StudioBridgeWeb] $diagnostic');
        if (!_wasmReadyCompleter.isCompleted) {
          _wasmReadyCompleter.complete();
        }
        _failPendingRequestsWithWasmError(diagnostic);
        if (!_eventsController.isClosed) {
          _eventsController.add(
            ServerEnvelopeSaveStatusChanged(
              status: SaveStatusError(message: diagnostic),
            ),
          );
        }
        return;
      }

      if (type == 'wasm_ready') {
        final explicitHasWasm = map['hasWasm'];
        if (explicitHasWasm == false ||
            (explicitHasWasm == null && _wasmErrorMessage != null)) {
          _isWasmReady = false;
          _wasmErrorMessage ??= 'WASM module unavailable in worker';
          final diagnostic = 'WASM initialization error: $_wasmErrorMessage';
          debugPrint('[StudioBridgeWeb] $diagnostic');
          _failPendingRequestsWithWasmError(diagnostic);
          if (!_eventsController.isClosed) {
            _eventsController.add(
              ServerEnvelopeSaveStatusChanged(
                status: SaveStatusError(message: diagnostic),
              ),
            );
          }
        } else {
          _isWasmReady = true;
          _wasmErrorMessage = null;
        }
        if (!_wasmReadyCompleter.isCompleted) {
          _wasmReadyCompleter.complete();
        }
        return;
      }

      if (type == 'bridge_response') {
        _isWasmReady = true;
        _wasmErrorMessage = null;
        if (!_wasmReadyCompleter.isCompleted) {
          _wasmReadyCompleter.complete();
        }
        final respData = map['response'];
        final respMap =
            respData is Map<String, dynamic>
                ? respData
                : (respData is Map
                    ? Map<String, dynamic>.from(respData)
                    : <String, dynamic>{'status': 'ok'});
        _emitExtractedSampleCasRefs(respMap);
        final respStatus = respMap['status'] as String? ?? '';
        final respCode = respMap['code'];
        if ((respStatus == _kDocUpdatedSnakeField ||
                respStatus == 'midi_project_imported' ||
                respMap['code_changed'] == true) &&
            respCode is String &&
            respCode.isNotEmpty) {
          _persistedCode = respCode;
          final rawRev = respMap['revision'];
          if (rawRev is num && rawRev.toInt() > 0) {
            _persistedRev = rawRev.toInt();
          }
          _savePersistedStorage();
        }
        final reqId = map['requestId'] as String?;
        if (reqId != null && _pendingRequests.containsKey(reqId)) {
          _pendingRequests.remove(reqId)?.complete(respMap);
        }
        return;
      }

      if (type == 'server_envelope' ||
          type == 'telemetry' ||
          type == 'remote_state_delta' ||
          type == 'document_updated') {
        _emitExtractedSampleCasRefs(map);
        _emitRecordedTakeCasRefIfPresent(map);
        final envData = map['envelope'];
        if (envData is Map<String, Object?> || envData is Map) {
          final envMap =
              envData is Map<String, Object?>
                  ? envData
                  : (envData as Map).cast<String, Object?>();
          final serverEnvelope = ServerEnvelope.fromJson(envMap);
          _syncPersistedStorageFromEnvelope(serverEnvelope);
          _eventsController.add(serverEnvelope);
        } else if (map['code'] is String &&
            (map['code'] as String).isNotEmpty) {
          _persistedCode = map['code'] as String;
          final rawRev = map['revision'];
          if (rawRev is num && rawRev.toInt() > 0) {
            _persistedRev = rawRev.toInt();
          }
          _savePersistedStorage();
        }
      } else if (map.containsKey('snapshot') ||
          map.containsKey('delta') ||
          map.containsKey('reject') ||
          map.containsKey('realtime_telemetry') ||
          map.containsKey('compile_diagnostics') ||
          map.containsKey('state_delta') ||
          map.containsKey('save_status_changed')) {
        _emitExtractedSampleCasRefs(map);
        final serverEnvelope = ServerEnvelope.fromJson(map);
        _syncPersistedStorageFromEnvelope(serverEnvelope);
        _eventsController.add(serverEnvelope);
      } else if (map['status'] == _kDocUpdatedSnakeField) {
        _emitExtractedSampleCasRefs(map);
        _emitRecordedTakeCasRefIfPresent(map);
      }
    } on Object catch (err, st) {
      debugPrint('[StudioBridgeWeb] Failed to parse message: $err\n$st');
    }
  }

  void _emitExtractedSampleCasRefs(Map<Object?, Object?> payload) {
    final refs = extractWebDocumentSampleCasRefs(payload);
    if (refs == null) return;
    _latestSampleCasRefs = Map<String, String>.from(refs);
    if (_collabSampleCasEventsController.isClosed) return;
    _collabSampleCasEventsController.add(
      Map<String, Object?>.unmodifiable(<String, Object?>{
        'type': kWorkerSampleCasRefsSyncType,
        kSampleCasRefsField: Map<String, String>.unmodifiable(refs),
      }),
    );
  }

  void _emitRecordedTakeCasRefIfPresent(Map<Object?, Object?> payload) {
    final takePath =
        ((payload['takePath'] ?? payload['take_path']) as String? ?? '').trim();
    final sha =
        ((payload['sha256'] ?? payload['sha256_hex']) as String? ?? '').trim();
    if (takePath.isEmpty || sha.isEmpty) return;
    _recordedTakeCasRefs[takePath] = sha;
    if (_collabSampleCasEventsController.isClosed) return;
    _collabSampleCasEventsController.add(
      Map<String, Object?>.unmodifiable(<String, Object?>{
        'type': kWorkerTakeCasRecordedType,
        'logical_path': takePath,
        'sha256_hex': sha,
      }),
    );
  }

  /// Executes a bridge command map asynchronously via Web Worker with request correlation.
  Future<Map<String, dynamic>> executeCommand(
    Map<String, dynamic> request,
  ) async {
    if (_disposed) {
      return <String, dynamic>{
        'status': 'error',
        'message': 'StudioBridgeWeb is disposed',
      };
    }

    final cmd = request['cmd'] as String? ?? '';
    if (cmd == 'load_script' ||
        cmd == 'format_script' ||
        cmd == 'save_project') {
      if (request['code'] is String) {
        _persistedCode = request['code'] as String;
      }
      if (request['revision'] is int) {
        _persistedRev = request['revision'] as int;
      } else if (cmd != 'save_project') {
        _persistedRev = _persistedRev + 1;
      }
      _savePersistedStorage();
    }

    if (_wasmErrorMessage != null && !_isWasmReady) {
      return <String, dynamic>{
        'status': 'error',
        'message': 'WASM initialization error: $_wasmErrorMessage',
      };
    }

    final requestId = 'req_${++_requestSeq}';
    final completer = Completer<Map<String, dynamic>>();
    _pendingRequests[requestId] = completer;

    _transport.postMessage(<String, Object?>{
      'type': 'bridge_command',
      'request': request,
      'requestId': requestId,
    });

    final isRealBrowserWorker =
        kIsWeb && _transport is BrowserWebWorkerTransport;
    if (isRealBrowserWorker &&
        !_isWasmReady &&
        !_wasmReadyCompleter.isCompleted) {
      await _wasmReadyCompleter.future.timeout(
        const Duration(seconds: 20),
        onTimeout: () {},
      );
    }

    final commandTimeout = resolveStudioBridgeCommandTimeout(
      request,
      isRealBrowserWorker: isRealBrowserWorker,
    );

    final resp = await completer.future.timeout(
      commandTimeout,
      onTimeout: () {
        _pendingRequests.remove(requestId);
        return <String, dynamic>{
          'status': 'error',
          'message': 'Web worker bridge command timed out',
        };
      },
    );

    if (cmd == 'get_studio_state') {
      _reloadPersistedStorage();
      final code =
          (resp['code'] as String?) ?? (resp['source'] as String?) ?? '';
      if (code.isEmpty && _persistedCode.isNotEmpty) {
        return <String, dynamic>{
          ...resp,
          'status': 'document_updated',
          'code': _persistedCode,
          'source': _persistedCode,
          'revision': _persistedRev,
          'studio_state': <String, dynamic>{
            if (resp['studio_state'] is Map)
              ...Map<String, dynamic>.from(resp['studio_state'] as Map),
            'source': _persistedCode,
            'revision': _persistedRev,
          },
        };
      }
    }

    return resp;
  }

  /// Dispatches a strongly-typed [`ClientEnvelope`] asynchronously to the Web Worker.
  bool postClientEnvelope(ClientEnvelope envelope) {
    if (_disposed) return false;
    _transport.postMessage(<String, Object?>{
      'type': 'client_envelope',
      'payload': envelope.toJson(),
    });
    return true;
  }

  /// Dispatches a domain mutation intent asynchronously.
  bool postIntent(
    StudioIntent intent, {
    ClientSeq clientSeq = const ClientSeq(0),
    Rev baseRev = const Rev(0),
  }) {
    return postClientEnvelope(
      ClientEnvelope(
        clientSeq: clientSeq,
        baseRev: baseRev,
        command: StudioCommandApplyIntent(intent),
      ),
    );
  }

  /// Dispatches a high-level studio command asynchronously.
  bool postCommand(
    StudioCommand command, {
    ClientSeq clientSeq = const ClientSeq(0),
    Rev baseRev = const Rev(0),
  }) {
    return postClientEnvelope(
      ClientEnvelope(clientSeq: clientSeq, baseRev: baseRev, command: command),
    );
  }

  /// Triggers a durable project save operation.
  bool saveProject({String? path, bool force = true}) {
    _flushPendingStorageSave();
    return postCommand(StudioCommandSaveProject(path: path, force: force));
  }

  /// Shuts down the worker and releases streams.
  void dispose() {
    if (_disposed) return;
    _flushPendingStorageSave();
    _disposed = true;
    _workerSub?.cancel();
    _workerSub = null;
    for (final completer in _pendingRequests.values) {
      if (!completer.isCompleted) {
        completer.complete(<String, dynamic>{
          'status': 'error',
          'message': 'Bridge disposed',
        });
      }
    }
    _pendingRequests.clear();
    _transport.terminate();
    _collabSampleCasEventsController.close();
    _eventsController.close();
  }
}
