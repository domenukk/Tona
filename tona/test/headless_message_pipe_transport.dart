import 'dart:async';
import 'dart:convert';

import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';

/// Headless message-pipe transport for non-web / native unit tests.
///
/// Strictly tests envelope serialization and round-trip fidelity without
/// simulating DAW business logic (zero duplicated BPM, playhead increment,
/// or synth math in Dart).
class HeadlessMessagePipeTransport implements WebWorkerTransport {
  HeadlessMessagePipeTransport({
    this.onPostMessage,
    this.customEnvelopeHandler,
    this.emitWasmReadyOnInit = true,
    String initialProjectId = 'default_project',
  }) : _projectId = normalizeWebSessionProjectId(initialProjectId) {
    _reloadFromBrowserStorage();
  }

  final void Function(Object message)? onPostMessage;
  final ServerEnvelope Function(ClientEnvelope envelope)? customEnvelopeHandler;
  final bool emitWasmReadyOnInit;
  final StreamController<Object?> _controller =
      StreamController<Object?>.broadcast();
  bool _terminated = false;
  String _projectId;

  void _reloadFromBrowserStorage() {
    final storedCode = browserStorageGetItem(
      studioStorageCodeKeyForProject(_projectId),
    );
    _persistedCode =
        (storedCode != null && storedCode.isNotEmpty) ? storedCode : '';
    final storedRevStr = browserStorageGetItem(
      studioStorageRevKeyForProject(_projectId),
    );
    _persistedRev = int.tryParse(storedRevStr ?? '') ?? 1;
  }

  void _saveToBrowserStorage() {
    if (_persistedCode.isNotEmpty) {
      browserStorageSetItem(
        studioStorageCodeKeyForProject(_projectId),
        _persistedCode,
      );
      browserStorageSetItem(
        studioStorageRevKeyForProject(_projectId),
        _persistedRev.toString(),
      );
    }
  }

  @override
  Stream<Object?> get onMessage => _controller.stream;

  /// Feeds an arbitrary raw payload from the worker into the bridge stream.
  void emitFromWorker(Object message) {
    if (_terminated) return;
    _controller.add(message);
  }

  /// Feeds a strongly-typed [ServerEnvelope] into the bridge stream.
  void emitServerEnvelope(ServerEnvelope envelope, {String? requestId}) {
    emitFromWorker(<String, Object?>{
      'type': 'server_envelope',
      'envelope': envelope.toJson(),
      if (requestId != null) 'requestId': requestId,
    });
  }

  @override
  void postMessage(Object message) {
    if (_terminated) return;
    onPostMessage?.call(message);

    final Map<String, Object?> msgMap;
    if (message is String) {
      msgMap =
          (jsonDecode(message) as Map<String, Object?>?) ?? <String, Object?>{};
    } else if (message is Map<String, Object?>) {
      msgMap = message;
    } else if (message is Map) {
      msgMap = message.cast<String, Object?>();
    } else {
      return;
    }

    final type = msgMap['type'] as String?;
    switch (type) {
      case 'init':
        _projectId = normalizeWebSessionProjectId(
          msgMap['projectId'] as String?,
        );
        _reloadFromBrowserStorage();
        if (emitWasmReadyOnInit) {
          _controller.add(<String, Object?>{
            'type': 'wasm_ready',
            'projectId': _projectId,
            'hasWasm': true,
          });
        }
        break;

      case 'switch_project':
        _projectId = normalizeWebSessionProjectId(
          msgMap['projectId'] as String?,
        );
        _reloadFromBrowserStorage();
        break;

      case 'client_envelope':
      case 'envelope':
        final payload = msgMap['payload'] ?? msgMap['envelope'];
        if (payload is Map<String, Object?> || payload is Map) {
          final pMap =
              payload is Map<String, Object?>
                  ? payload
                  : (payload as Map).cast<String, Object?>();
          final serverEnv = _processClientEnvelope(pMap);
          _controller.add(<String, Object?>{
            'type': 'server_envelope',
            'envelope': serverEnv.toJson(),
            'requestId': msgMap['requestId'],
          });
        }
        break;

      case 'bridge_command':
        final req = msgMap['request'];
        final reqMap =
            req is Map<String, Object?>
                ? req
                : (req is Map
                    ? req.cast<String, Object?>()
                    : <String, Object?>{});
        final resp = _processBridgeCommand(reqMap);
        _controller.add(<String, Object?>{
          'type': 'bridge_response',
          'response': resp,
          'requestId': msgMap['requestId'],
        });
        break;

      case 'save_project':
        _saveToBrowserStorage();
        _controller.add(<String, Object?>{
          'type': 'save_complete',
          'success': true,
          'requestId': msgMap['requestId'],
        });
        break;

      default:
        if (msgMap.containsKey('command') || msgMap.containsKey('client_seq')) {
          final serverEnv = _processClientEnvelope(msgMap);
          _controller.add(<String, Object?>{
            'type': 'server_envelope',
            'envelope': serverEnv.toJson(),
          });
        }
        break;
    }
  }

  ServerEnvelope _processClientEnvelope(Map<String, Object?> json) {
    try {
      final envelope = ClientEnvelope.fromJson(json);
      final jsonRoundtrip =
          jsonDecode(jsonEncode(envelope.toJson())) as Map<String, Object?>;
      final validatedEnvelope = ClientEnvelope.fromJson(jsonRoundtrip);

      if (customEnvelopeHandler != null) {
        return customEnvelopeHandler!(validatedEnvelope);
      }

      return switch (validatedEnvelope.command) {
        StudioCommandSaveProject() => () {
          _saveToBrowserStorage();
          return const ServerEnvelopeSaveStatusChanged(
            status: SaveStatusSavedLocal(localOpsCount: 1),
          );
        }(),
        _ => ServerEnvelopeStateDelta(
          delta: StateDelta(
            rev: const Rev(1),
            lastAppliedClientSeq: validatedEnvelope.clientSeq,
            changedSlices: const <StudioSlice>[],
          ),
        ),
      };
    } on Object catch (err) {
      return ServerEnvelopeReject(
        clientSeq: const ClientSeq(0),
        code: 400,
        reason: 'Serialization validation error: $err',
      );
    }
  }

  String _persistedCode = '';
  int _persistedRev = 1;

  Map<String, dynamic> _processBridgeCommand(Map<String, Object?> req) {
    final cmd = req['cmd'] as String? ?? '';
    if (cmd == 'load_script' ||
        cmd == 'format_script' ||
        cmd == 'save_project') {
      if (req['code'] is String) {
        _persistedCode = req['code'] as String;
      }
      if (req['revision'] is int) {
        _persistedRev = req['revision'] as int;
      } else if (cmd != 'save_project') {
        _persistedRev = _persistedRev + 1;
      }
      _saveToBrowserStorage();
    }
    return switch (cmd) {
      'get_studio_state' => () {
        _reloadFromBrowserStorage();
        return <String, dynamic>{
          'status': 'document_updated',
          'studio_state': <String, dynamic>{
            'revision': _persistedRev,
            'source': _persistedCode,
          },
          'revision': _persistedRev,
          'code': _persistedCode,
          'source': _persistedCode,
        };
      }(),
      'load_script' => <String, dynamic>{
        'status': 'document_updated',
        'code': _persistedCode,
        'revision': _persistedRev,
      },
      'get_module_catalog' => const <String, dynamic>{
        'status': 'module_catalog_loaded',
        'modules': <dynamic>[],
      },
      'get_touch_completions' => const <String, dynamic>{
        'status': 'touch_completions_loaded',
        'completions': <dynamic>[],
      },
      'get_workspace_lens' => const <String, dynamic>{
        'status': 'lens_updated',
        'lens': <String, dynamic>{},
      },
      'collab_create_or_join' => <String, dynamic>{
        'status': 'collab_joined',
        'session_hash': req['session_hash'] ?? _projectId,
      },
      'format_script' => <String, dynamic>{
        'status': 'document_updated',
        'code': _persistedCode,
        'revision': _persistedRev,
      },
      'save_project' => <String, dynamic>{
        'status': 'project_saved',
        'success': true,
        'code': _persistedCode,
        'revision': _persistedRev,
      },
      _ => <String, dynamic>{'status': 'ok', 'cmd': cmd},
    };
  }

  @override
  void terminate() {
    _terminated = true;
    _controller.close();
  }
}
