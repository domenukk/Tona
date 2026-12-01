import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;

import '../../features/visualizers_and_collab/ai_diff_card.dart';
import '../constants/app_constants.dart';
import '../models/studio_models.dart';
import '../models/studio_preferences_models.dart'
    show AgentRoomPolicy, SessionRole;
import '../protocol/studio_protocol.g.dart';
import '../store/studio_preferences_store.dart'
    show kDefaultLocalAgentEndpointUrl;
import 'tona_studio_controller.dart';

part 'tona_studio_collab_tracks_parser_part.dart';

/// Pluggable live stream transport yielding [ServerEnvelopeAgentStream] frames (`M39.10`).
typedef AgentStreamTransport =
    Stream<ServerEnvelopeAgentStream> Function(Map<String, dynamic> request);

/// Pluggable HTTP cancel transport for `POST /api/agent/cancel` (`M39.10`).
typedef AgentCancelTransport =
    Future<bool> Function(Map<String, dynamic> cancelRequest);

int _soloAgentSessionCounter = 0;

String _generateUniqueSoloAgentSessionId() {
  _soloAgentSessionCounter += 1;
  final rng = math.Random.secure();
  final hi = rng.nextInt(0x10000000).toRadixString(16).padLeft(7, '0');
  final lo = rng.nextInt(0x10000000).toRadixString(16).padLeft(7, '0');
  final seq = _soloAgentSessionCounter.toRadixString(16).padLeft(2, '0');
  return 'solo$hi$lo$seq';
}

class _AgentStreamingRuntimeState {
  final String soloSessionId = _generateUniqueSoloAgentSessionId();
  AgentStreamTransport? streamTransport;
  AgentCancelTransport? cancelTransport;
  http.Client? activeHttpClient;
  final List<Map<String, dynamic>> dispatchedCancelRequests =
      <Map<String, dynamic>>[];
}

final Expando<_AgentStreamingRuntimeState> _agentStreamRuntimeExpando =
    Expando<_AgentStreamingRuntimeState>('TonaAgentStreamRuntimeState');

_AgentStreamingRuntimeState _agentStreamStateFor(
  TonaStudioController controller,
) => _agentStreamRuntimeExpando[controller] ??= _AgentStreamingRuntimeState();

/// Extension on [TonaStudioController] providing non-fabricating streaming & cancellable
/// AI Co-Producer prompt submission (`/api/agent/chat`, `/api/agent/cancel`, `M7.1`, `M14.287`, `M25.4`, `M39.10`).
extension TonaStudioCollabTracksAgentBridge on TonaStudioController {
  /// Configures pluggable live SSE/NDJSON stream and `/api/agent/cancel` transports (`M39.10`).
  void setAgentStreamingTransports({
    AgentStreamTransport? streamTransport,
    AgentCancelTransport? cancelTransport,
  }) {
    final st = _agentStreamStateFor(this);
    st.streamTransport = streamTransport;
    st.cancelTransport = cancelTransport;
  }

  /// Effective session identifier for AI Co-Producer turns: collaborative `#s=<id>` when joined,
  /// or a unique CSPRNG per-controller solo session ID (never shared `'default00001'`, `M41.10b`).
  String get effectiveAgentSessionId {
    final activeSession = collab.sessionHash.trim();
    if (activeSession.isNotEmpty && activeSession != 'local') {
      return activeSession;
    }
    return _agentStreamStateFor(this).soloSessionId;
  }

  /// Recorded `/api/agent/cancel` request payloads dispatched by this controller (`M39.10`).
  List<Map<String, dynamic>> get dispatchedAgentCancelRequests =>
      List<Map<String, dynamic>>.unmodifiable(
        _agentStreamStateFor(this).dispatchedCancelRequests,
      );

  /// Aborts any active HTTP stream and dispatches `POST /api/agent/cancel` to abort server generation (`M39.10`).
  Future<bool> dispatchAgentCancelHttp({
    String? requestId,
    AgentCancelTransport? cancelOverride,
  }) async {
    final st = _agentStreamStateFor(this);
    final activeClient = st.activeHttpClient;
    st.activeHttpClient = null;
    if (activeClient != null) {
      try {
        activeClient.close();
      } on Object catch (err) {
        debugPrint('[CoProducer] Error closing active stream client: $err');
      }
    }
    final activeSession = collab.sessionHash.trim();
    final cancelPayload = <String, dynamic>{
      'session_id': effectiveAgentSessionId,
      if (requestId != null && requestId.trim().isNotEmpty)
        'request_id': requestId.trim(),
    };
    st.dispatchedCancelRequests.add(
      Map<String, dynamic>.unmodifiable(cancelPayload),
    );
    final effectiveCancel = cancelOverride ?? st.cancelTransport;
    if (effectiveCancel != null) {
      try {
        return await effectiveCancel(cancelPayload);
      } on Object catch (err) {
        debugPrint('[CoProducer] Cancel override error: $err');
        return false;
      }
    }
    try {
      final uri = Uri.parse('${bridge.serverBaseUrl}/api/agent/cancel');
      final token = collab.authToken.trim();
      final headers = <String, String>{
        'Content-Type': 'application/json',
        if (activeSession.isNotEmpty && activeSession != 'local')
          'X-Tona-Session-Id': activeSession,
        if (token.isNotEmpty)
          AppConstants.headerAuthorization:
              '${AppConstants.headerBearerPrefix}$token',
      };
      final resp = await http
          .post(uri, headers: headers, body: jsonEncode(cancelPayload))
          .timeout(const Duration(seconds: 5));
      return resp.statusCode >= 200 && resp.statusCode < 300;
    } on Object catch (err) {
      debugPrint('[CoProducer] POST /api/agent/cancel transport warning: $err');
      return false;
    }
  }

  /// Cancels the active streaming AI turn locally AND dispatches `POST /api/agent/cancel` (`M39.10`).
  Future<bool> cancelActiveAgentTurnWithServer({
    AgentCancelTransport? cancelOverride,
  }) async {
    final reqId = aiChat.activeRequestId;
    final prevCb = aiChat.onCancelTurnCallback;
    aiChat.onCancelTurnCallback = null;
    try {
      aiChat.cancelActiveAgentTurn();
    } finally {
      aiChat.onCancelTurnCallback = prevCb;
    }
    return dispatchAgentCancelHttp(
      requestId: reqId,
      cancelOverride: cancelOverride,
    );
  }

  /// Streams `POST /api/agent/chat` over HTTP, parsing SSE (`data: ...`), NDJSON lines,
  /// or a complete JSON reply while supporting immediate cancellation (`M39.10`).
  Future<Map<String, Object?>?> _streamAgentChatOverHttp({
    required Map<String, Object?> requestBody,
    required String requestId,
    required int turnGen,
    http.Client Function()? httpClientFactory,
  }) async {
    final st = _agentStreamStateFor(this);
    final client =
        httpClientFactory != null ? httpClientFactory() : http.Client();
    st.activeHttpClient = client;
    try {
      final uri = Uri.parse('${bridge.serverBaseUrl}/api/agent/chat');
      final activeSession = collab.sessionHash.trim();
      final token = collab.authToken.trim();
      final req =
          http.Request('POST', uri)
            ..headers['Content-Type'] = 'application/json'
            ..headers['Accept'] =
                'text/event-stream, application/x-ndjson, application/json'
            ..body = jsonEncode(requestBody);
      if (activeSession.isNotEmpty && activeSession != 'local') {
        req.headers['X-Tona-Session-Id'] = activeSession;
      }
      final roleWire = switch (collab.activeSessionRole) {
        SessionRole.readOnlyViewer => 'read_only_viewer',
        SessionRole.commentOnly => 'comment_only',
        SessionRole.producer => 'producer',
        SessionRole.owner => 'owner',
      };
      req.headers['X-Tona-Role'] = roleWire;
      final capToken = collab.capabilityToken;
      if (capToken != null && capToken.signatureHex.isNotEmpty) {
        req.headers['X-Tona-Capability'] = jsonEncode(capToken.toJson());
      }
      if (token.isNotEmpty) {
        req.headers[AppConstants.headerAuthorization] =
            '${AppConstants.headerBearerPrefix}$token';
      }
      final streamedResp = await client
          .send(req)
          .timeout(const Duration(seconds: 95));
      if (turnGen != aiChat.activeTurnGeneration) return null;

      final contentType =
          (streamedResp.headers['content-type'] ?? '').toLowerCase();
      final isEventStream =
          contentType.contains('text/event-stream') ||
          contentType.contains('ndjson');
      if (!isEventStream) {
        final rawBody = await streamedResp.stream.bytesToString();
        if (turnGen != aiChat.activeTurnGeneration) return null;
        if (streamedResp.statusCode == 404 || streamedResp.statusCode == 405) {
          final configuredEndpoint = _normalizeConfiguredAgentEndpoint(
            requestBody['endpoint_url'] as String?,
          );
          if (configuredEndpoint != null) {
            return await _callDirectCompatibleEndpoint(
              client: client,
              endpointUrl: configuredEndpoint,
              requestBody: requestBody,
              turnGen: turnGen,
            );
          }
          return <String, Object?>{
            'status': 'config_required',
            'agent_status': 'config_required',
            'config_required': true,
            'mode': requestBody['mode'],
            'model': 'unconfigured',
            'reply': kAgentConfigRequiredGuidance,
            'agent_reply': kAgentConfigRequiredGuidance,
          };
        }
        if (streamedResp.statusCode < 200 || streamedResp.statusCode >= 300) {
          try {
            final parsedErr = jsonDecode(rawBody);
            if (parsedErr is Map<String, Object?>) {
              if (parsedErr['status'] == 'config_required' ||
                  parsedErr['agent_status'] == 'config_required') {
                return parsedErr;
              }
              return <String, Object?>{'status': 'error', ...parsedErr};
            }
          } on Object catch (err) {
            debugPrint('[CoProducer] Non-JSON error body: $err');
          }
          return <String, Object?>{
            'status': 'error',
            'message':
                'HTTP ${streamedResp.statusCode}: ${streamedResp.reasonPhrase ?? "Agent Error"}',
          };
        }
        final decoded = jsonDecode(rawBody);
        if (decoded is Map<String, Object?>) {
          return decoded;
        }
        return <String, Object?>{
          'status': 'error',
          'message': 'Invalid /api/agent/chat response payload',
        };
      }

      // Live SSE / NDJSON delta streaming
      final lineBuffer = StringBuffer();
      Map<String, dynamic>? finalStructuredResp;
      await for (final textChunk in streamedResp.stream.transform(
        utf8.decoder,
      )) {
        if (turnGen != aiChat.activeTurnGeneration) return null;
        lineBuffer.write(textChunk);
        final combined = lineBuffer.toString();
        final lines = combined.split('\n');
        lineBuffer.clear();
        lineBuffer.write(lines.last);
        for (int i = 0; i < lines.length - 1; i++) {
          var line = lines[i].trim();
          if (line.isEmpty || line.startsWith(':')) continue;
          if (line.startsWith('data:')) {
            line = line.substring(5).trim();
          }
          if (line == '[DONE]') continue;
          try {
            final decoded = jsonDecode(line);
            if (decoded is Map<String, Object?>) {
              if (decoded['status'] == 'agent_reply' ||
                  decoded['status'] == 'config_required' ||
                  decoded['agent_reply'] is String ||
                  decoded['proposed_patches'] is List) {
                finalStructuredResp = decoded;
              } else if (decoded.containsKey('agent_stream') ||
                  decoded['type'] == 'agent_stream' ||
                  decoded.containsKey('chunk')) {
                aiChat.ingestAgentStreamJson(decoded);
              } else {
                aiChat.ingestAgentStreamEnvelope(
                  ServerEnvelopeAgentStream(
                    requestId: requestId,
                    chunk: line,
                    isDone: false,
                  ),
                );
              }
            }
          } on Object catch (err) {
            debugPrint('[CoProducer] SSE plain text chunk: $err');
            aiChat.ingestAgentStreamEnvelope(
              ServerEnvelopeAgentStream(
                requestId: requestId,
                chunk: line,
                isDone: false,
              ),
            );
          }
        }
      }
      if (finalStructuredResp != null) return finalStructuredResp;
      return <String, dynamic>{
        'status': 'agent_reply',
        'mode': aiChat.streamingMode.wireValue,
        'agent_status': 'ok',
        'agent_reply': aiChat.streamingReplyText,
        if (aiChat.streamingProposedCode != null)
          'proposed_code': aiChat.streamingProposedCode,
        'tool_trace': aiChat.streamingToolTrace
            .map(
              (AgentToolTraceEntry t) => <String, dynamic>{
                'tool_name': t.toolName,
                'arguments_json': t.argumentsJson,
                'output_summary': t.outputSummary,
              },
            )
            .toList(growable: false),
      };
    } on Object catch (err) {
      if (turnGen != aiChat.activeTurnGeneration) return null;
      return <String, dynamic>{
        'status': 'error',
        'message': 'HTTP bridge transport error: $err',
      };
    } finally {
      if (identical(st.activeHttpClient, client)) {
        st.activeHttpClient = null;
      }
      client.close();
    }
  }

  Future<Map<String, Object?>?> _callDirectCompatibleEndpoint({
    required http.Client client,
    required String endpointUrl,
    required Map<String, Object?> requestBody,
    required int turnGen,
  }) async {
    final targetUri = _resolveDirectChatCompletionsUri(endpointUrl);
    if (targetUri == null) {
      return <String, Object?>{
        'status': 'config_required',
        'agent_status': 'config_required',
        'config_required': true,
        'mode': requestBody['mode'],
        'model': 'unconfigured',
        'reply': kAgentConfigRequiredGuidance,
      };
    }
    final userPrompt = ((requestBody['prompt'] as String?) ?? '').trim();
    final scriptCode = ((requestBody['code'] as String?) ?? '').trim();
    final requestedModel = _normalizeConfiguredAgentModel(
      requestBody['model'] as String?,
    );
    final chatPayload = <String, Object?>{
      if (requestedModel != null) 'model': requestedModel,
      'stream': false,
      'messages': <Map<String, String>>[
        <String, String>{
          'role': 'system',
          'content': 'You are the Tona AI Co-Producer. Reply concisely.',
        },
        <String, String>{
          'role': 'user',
          'content':
              scriptCode.isEmpty
                  ? userPrompt
                  : 'Current Tona script:\n$scriptCode\n\nRequest: $userPrompt',
        },
      ],
    };
    final resp = await client
        .post(
          targetUri,
          headers: const <String, String>{'Content-Type': 'application/json'},
          body: jsonEncode(chatPayload),
        )
        .timeout(const Duration(seconds: 60));
    if (turnGen != aiChat.activeTurnGeneration) return null;
    if (resp.statusCode < 200 || resp.statusCode >= 300) {
      if (resp.statusCode == 400 && requestedModel == null) {
        debugPrint(
          '[CoProducer] Direct endpoint rejected omitted model (HTTP 400); prompting user for explicit model name.',
        );
        return <String, Object?>{
          'status': 'error',
          'message':
              'Endpoint HTTP 400: Enter an explicit model name in Studio Settings -> AI Co-Producer.',
        };
      }
      return <String, Object?>{
        'status': 'error',
        'message':
            'Endpoint HTTP ${resp.statusCode}: ${resp.reasonPhrase ?? "Request failed"}',
      };
    }
    final decoded = jsonDecode(resp.body);
    String replyText = '';
    String? providerReportedModel;
    if (decoded is Map<String, Object?>) {
      final rawReportedModel = decoded['model'];
      if (rawReportedModel is String && rawReportedModel.trim().isNotEmpty) {
        providerReportedModel = rawReportedModel.trim();
      }
      final choices = decoded['choices'];
      if (choices is List<Object?> && choices.isNotEmpty) {
        final first = choices.first;
        if (first is Map<String, Object?>) {
          final msg = first['message'];
          if (msg is Map<String, Object?> && msg['content'] is String) {
            replyText = (msg['content'] as String).trim();
          }
        }
      }
      if (replyText.isEmpty && decoded['reply'] is String) {
        replyText = (decoded['reply'] as String).trim();
      }
    }
    final resolvedModel =
        providerReportedModel ?? requestedModel ?? _kProviderDefaultModelLabel;
    return <String, Object?>{
      'status': 'agent_reply',
      'agent_status': 'ok',
      'mode': requestBody['mode'],
      'model': resolvedModel,
      'reply': replyText,
      'agent_reply': replyText,
      'tool_trace': const <Object>[],
    };
  }

  /// Submits [prompt] to the Rust `agy-bridge` Co-Producer pipeline and returns the
  /// parsed [AgentPromptSubmissionResult] (`M7.1`, `M39.10`).
  ///
  /// Streams live token deltas, tool-call status pills, and diff previews while active,
  /// dispatches `POST /api/agent/cancel` on `Stop`, and never mutates [sourceCode] before `Apply`.
  Future<AgentPromptSubmissionResult> submitAgentPromptVerified(
    String prompt, {
    AgentTaskMode? mode,
    ClipId? contextClipId,
    Future<Map<String, dynamic>> Function(Map<String, dynamic> request)?
    transportOverride,
    AgentStreamTransport? streamOverride,
    AgentCancelTransport? cancelOverride,
    http.Client Function()? httpClientFactory,
  }) async {
    final trimmed = prompt.trim();
    final effectiveMode = mode ?? agentTaskMode;
    final turnHandle = aiChat.beginStreamingAgentTurn(
      trimmed,
      mode: effectiveMode,
    );
    final myTurnGen = turnHandle.generation;
    final requestId = turnHandle.requestId;

    collab.onAgentStreamEvent ??= aiChat.ingestAgentStreamJson;
    aiChat.onCancelTurnCallback = (String? cancelledId) {
      unawaited(
        dispatchAgentCancelHttp(
          requestId: cancelledId ?? requestId,
          cancelOverride: cancelOverride,
        ),
      );
    };

    try {
      if (trimmed.isEmpty) {
        const diag = 'Diagnostic error: Agent prompt cannot be empty.';
        final emptyTurn = AgentChatTurn(
          prompt: '',
          mode: effectiveMode,
          reply: diag,
          proposedCode: null,
          toolTrace: const <AgentToolTraceEntry>[],
          model: 'unconfigured',
          isError: true,
        );
        recordAgentTurn(emptyTurn);
        if (!kIsWeb) {
          updateSaveState(const SaveState.error(message: diag));
        } else {
          setStatusBanner(diag);
        }
        return AgentPromptSubmissionResult(
          turn: emptyTurn,
          proposedPatches: const <ProposedAgentPatch>[],
          diagnosticError: diag,
        );
      }

      final activeSession = collab.sessionHash.trim();
      final bool hasRoomSession =
          activeSession.isNotEmpty && activeSession != 'local';
      if (hasRoomSession) {
        bridge.activeSessionHash = activeSession;
      }
      final endpointUrl = _normalizeConfiguredAgentEndpoint(
        preferences.agent.endpointUrl,
      );
      final modelName = _normalizeConfiguredAgentModel(
        preferences.agent.modelName,
      );

      final resolvedSessionId = effectiveAgentSessionId;
      final roomPolicyWire = switch (preferences.collab.agentRoomPolicy) {
        AgentRoomPolicy.autoDraftOnProducerMention => 'everyone',
        AgentRoomPolicy.manualExplicitOnly => 'owner_only',
        AgentRoomPolicy.disabled => 'disabled',
      };
      if (isWsSessionConnected) {
        final blockedReason =
            preferences.collab.agentRoomPolicy == AgentRoomPolicy.disabled
                ? 'AI Co-Producer is disabled for this shared room.'
                : (collab.activeSessionRole == SessionRole.readOnlyViewer ||
                    collab.activeSessionRole == SessionRole.commentOnly)
                ? 'Read-only and comment-only peers cannot run AI edits in a shared room.'
                : (preferences.collab.agentRoomPolicy ==
                        AgentRoomPolicy.manualExplicitOnly &&
                    !collab.isProjectOwner &&
                    collab.activeSessionRole != SessionRole.owner)
                ? 'This shared room restricts AI Co-Producer execution to the room owner.'
                : null;
        if (blockedReason != null) {
          final denied = AgentChatTurn(
            prompt: trimmed,
            mode: effectiveMode,
            reply: blockedReason,
            proposedCode: null,
            toolTrace: const <AgentToolTraceEntry>[],
            model: modelName ?? 'policy',
            isError: true,
          );
          recordAgentTurn(denied);
          setStatusBanner(blockedReason);
          return AgentPromptSubmissionResult(
            turn: denied,
            proposedPatches: const <ProposedAgentPatch>[],
            diagnosticError: blockedReason,
          );
        }
      }
      final request = <String, Object?>{
        'cmd': 'run_co_producer_agent',
        'request_id': requestId,
        'prompt': trimmed,
        'mode': effectiveMode.wireValue,
        'code': sourceCode,
        'bpm': bpm,
        'root': lens.root,
        'scale': lens.scale,
        'session_id': resolvedSessionId,
        'shared_room': isWsSessionConnected,
        'agent_room_policy': roomPolicyWire,
        if (endpointUrl != null) 'endpoint_url': endpointUrl,
        if (modelName != null) 'model': modelName,
        if (contextClipId != null) 'context_clip_id': contextClipId.value,
      };

      final effectiveStream =
          streamOverride ?? _agentStreamStateFor(this).streamTransport;
      if (effectiveStream != null && transportOverride == null) {
        return await _consumeLiveAgentStream(
          stream: effectiveStream(request),
          prompt: trimmed,
          effectiveMode: effectiveMode,
          modelName: modelName ?? '',
          turnGen: myTurnGen,
        );
      }

      final Future<Map<String, Object?>?> rawFuture;
      if (transportOverride != null) {
        rawFuture = transportOverride(request);
      } else if (bridge.isNativeFfiBound) {
        final nativeRequest = <String, Object?>{
          'cmd': 'run_co_producer_agent',
          'request_id': requestId,
          'prompt': trimmed,
          'mode': effectiveMode.wireValue,
          'source': sourceCode,
          'bpm': bpm,
          'root': lens.root,
          'scale': lens.scale,
          'session_id': resolvedSessionId,
          'shared_room': isWsSessionConnected,
          'agent_room_policy': roomPolicyWire,
          if (endpointUrl != null) 'endpoint_url': endpointUrl,
          if (modelName != null) 'model': modelName,
          if (contextClipId != null) 'context_clip_id': contextClipId.value,
        };
        rawFuture = bridge.executeNativeCommandAsync(nativeRequest);
      } else {
        rawFuture = _streamAgentChatOverHttp(
          requestBody: request,
          requestId: requestId,
          turnGen: myTurnGen,
          httpClientFactory: httpClientFactory,
        );
      }
      unawaited(
        rawFuture.then(
          (_) {},
          onError: (Object err) {
            debugPrint('[CoProducer] Background turn error after cancel: $err');
          },
        ),
      );

      final cancelFuture = aiChat
          .cancellationFutureForTurn(myTurnGen)
          .then<Map<String, dynamic>?>((_) => null);
      final Map<String, dynamic>? rawResp =
          await Future.any<Map<String, dynamic>?>(
            <Future<Map<String, dynamic>?>>[rawFuture, cancelFuture],
          );

      if (rawResp == null || myTurnGen != aiChat.activeTurnGeneration) {
        return AgentPromptSubmissionResult(
          turn: AgentChatTurn(
            prompt: trimmed,
            mode: effectiveMode,
            reply: 'Agent turn cancelled.',
            proposedCode: null,
            toolTrace: const <AgentToolTraceEntry>[],
            model: modelName ?? 'cancelled',
            isError: false,
          ),
          proposedPatches: const <ProposedAgentPatch>[],
          diagnosticError: null,
        );
      }

      return ingestAgentBridgeResponse(
        rawResp,
        prompt: trimmed,
        mode: effectiveMode,
      );
    } finally {
      if (myTurnGen == aiChat.activeTurnGeneration) {
        aiChat.setAgentBusy(false);
      }
    }
  }

  Future<AgentPromptSubmissionResult> _consumeLiveAgentStream({
    required Stream<ServerEnvelopeAgentStream> stream,
    required String prompt,
    required AgentTaskMode effectiveMode,
    required String modelName,
    required int turnGen,
  }) async {
    final doneCompleter = Completer<String?>();
    late final StreamSubscription<ServerEnvelopeAgentStream> sub;
    sub = stream.listen(
      (ServerEnvelopeAgentStream ev) {
        if (turnGen != aiChat.activeTurnGeneration) return;
        aiChat.ingestAgentStreamEnvelope(ev);
        if (ev.error != null && ev.error!.trim().isNotEmpty) {
          if (!doneCompleter.isCompleted) {
            doneCompleter.complete(ev.error!.trim());
          }
        } else if (ev.isDone && !doneCompleter.isCompleted) {
          doneCompleter.complete(null);
        }
      },
      onError: (Object err) {
        if (!doneCompleter.isCompleted) {
          doneCompleter.complete(err.toString());
        }
      },
      onDone: () {
        if (!doneCompleter.isCompleted) {
          doneCompleter.complete(null);
        }
      },
      cancelOnError: true,
    );

    final cancelFuture = aiChat
        .cancellationFutureForTurn(turnGen)
        .then<String?>((_) => '__CANCELLED__');
    final outcome = await Future.any<String?>(<Future<String?>>[
      doneCompleter.future,
      cancelFuture,
    ]);
    await sub.cancel();

    if (outcome == '__CANCELLED__' || turnGen != aiChat.activeTurnGeneration) {
      return AgentPromptSubmissionResult(
        turn: AgentChatTurn(
          prompt: prompt,
          mode: effectiveMode,
          reply: 'Agent turn cancelled.',
          proposedCode: null,
          toolTrace: const <AgentToolTraceEntry>[],
          model: modelName.isEmpty ? 'cancelled' : modelName,
          isError: false,
        ),
        proposedPatches: const <ProposedAgentPatch>[],
        diagnosticError: null,
      );
    }

    if (outcome != null && outcome.isNotEmpty) {
      return ingestAgentBridgeResponse(
        <String, dynamic>{
          'status': 'error',
          'mode': effectiveMode.wireValue,
          'error': outcome,
          'reply': outcome,
        },
        prompt: prompt,
        mode: effectiveMode,
      );
    }

    return ingestAgentBridgeResponse(
      <String, dynamic>{
        'status': 'agent_reply',
        'mode': effectiveMode.wireValue,
        'agent_status': 'ok',
        'agent_reply': aiChat.streamingReplyText,
        if (aiChat.streamingProposedCode != null)
          'proposed_code': aiChat.streamingProposedCode,
        'model': modelName.isEmpty ? 'discovered' : modelName,
        'tool_trace': aiChat.streamingToolTrace
            .map(
              (AgentToolTraceEntry t) => <String, dynamic>{
                'tool_name': t.toolName,
                'arguments_json': t.argumentsJson,
                'output_summary': t.outputSummary,
              },
            )
            .toList(growable: false),
      },
      prompt: prompt,
      mode: effectiveMode,
    );
  }

  /// Parses and records a raw bridge response map (`agent_reply` or `error`),
  /// synthesizing a staged [ProposedAgentPatch] diff card when `proposedCode`
  /// differs from [sourceCode] and `proposedPatches` is empty (`M25.4`).
  AgentPromptSubmissionResult ingestAgentBridgeResponse(
    Map<String, dynamic> rawResp, {
    required String prompt,
    AgentTaskMode? mode,
  }) {
    final effectiveMode = mode ?? agentTaskMode;
    var parsed = AgentBridgeResponseParser.parse(
      rawResp,
      prompt: prompt,
      fallbackMode: effectiveMode,
      currentSourceCode: sourceCode,
    );
    if (!parsed.isError &&
        parsed.proposedPatches.isEmpty &&
        parsed.turn.proposedCode != null &&
        parsed.turn.proposedCode!.trim().isNotEmpty &&
        parsed.turn.proposedCode!.trim() != sourceCode.trim()) {
      final synthesized = _synthesizeProposedAgentPatch(
        originalCode: sourceCode,
        proposedCode: parsed.turn.proposedCode!,
        baseRev: revision,
        explanation: parsed.turn.reply,
      );
      parsed = AgentPromptSubmissionResult(
        turn: parsed.turn,
        proposedPatches: List<ProposedAgentPatch>.unmodifiable(
          <ProposedAgentPatch>[synthesized],
        ),
        diagnosticError: parsed.diagnosticError,
      );
    }
    if (!parsed.isError && parsed.proposedPatches.isNotEmpty) {
      for (final patch in parsed.proposedPatches) {
        stageAgentPatch(patch);
      }
    }
    recordAgentTurn(parsed.turn);
    if (parsed.isError && parsed.diagnosticError != null) {
      if (!kIsWeb) {
        updateSaveState(SaveState.error(message: parsed.diagnosticError!));
      } else {
        setStatusBanner(parsed.diagnosticError);
      }
    }
    return parsed;
  }
}
