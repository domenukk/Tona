import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import '../models/studio_models.dart';
import '../protocol/studio_protocol.g.dart';
import '../store/studio_store.dart';
import 'view_model_types.dart';

/// Focused ViewModel for AI Co-Producer Agent Chat, live token streaming, and Tool Traces (`Track MC.6`, `M39.10`).
class AiChatViewModel extends ChangeNotifier {
  AiChatViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
  });

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;

  bool _coProducerDrawerOpen = false;
  bool _agentBusy = false;
  int _activeTurnGeneration = 0;
  Completer<void>? _activeTurnCancelCompleter;
  AgentTaskMode _agentTaskMode = AgentTaskMode.compose;
  final List<AgentChatTurn> _agentHistory = <AgentChatTurn>[];

  // M39.10 live streaming state (`/api/agent/chat` + `ServerEnvelopeAgentStream`)
  String? _activeRequestId;
  bool _isStreamingTurn = false;
  String _streamingPrompt = '';
  String _streamingReplyText = '';
  String? _streamingProposedCode;
  AgentTaskMode _streamingMode = AgentTaskMode.compose;
  final List<AgentToolTraceEntry> _streamingToolTrace = <AgentToolTraceEntry>[];

  /// Optional hook invoked when [cancelActiveAgentTurn] (`Stop`) fires so transport cancels upstream generation.
  void Function(String? requestId)? onCancelTurnCallback;

  bool get coProducerDrawerOpen => _coProducerDrawerOpen;
  bool get agentBusy => _agentBusy || (store.agentChatSlice?.isBusy ?? false);
  bool get isAgentGenerating => agentBusy;
  int get activeTurnGeneration => _activeTurnGeneration;
  AgentTaskMode get agentTaskMode => _agentTaskMode;
  List<AgentChatTurn> get agentHistory =>
      List<AgentChatTurn>.unmodifiable(_agentHistory);
  List<AgentChatTurn> get chatHistory => agentHistory;
  bool get isAgentBusy => agentBusy;
  AgentChatTurn? get currentAgentTurn =>
      _agentHistory.isNotEmpty ? _agentHistory.first : null;

  String? get activeRequestId => _activeRequestId;
  bool get isStreamingTurn => _isStreamingTurn;
  String get streamingPrompt => _streamingPrompt;
  String get streamingReplyText => _streamingReplyText;
  String? get streamingProposedCode => _streamingProposedCode;
  AgentTaskMode get streamingMode => _streamingMode;
  List<AgentToolTraceEntry> get streamingToolTrace =>
      List<AgentToolTraceEntry>.unmodifiable(_streamingToolTrace);

  void _syncStoreBusyFlag(bool busy) {
    final existing = store.agentChatSlice;
    if (existing != null && existing.isBusy != busy) {
      store.agentChatSliceNotifier.value = AgentChatSlice(
        sliceVersion: SliceVersion(existing.sliceVersion.value + 1),
        isBusy: busy,
        messages: existing.messages,
        pendingDiff: existing.pendingDiff,
      );
    }
  }

  void toggleCoProducerDrawer() {
    _coProducerDrawerOpen = !_coProducerDrawerOpen;
    notifyListeners();
  }

  void setAgentTaskMode(AgentTaskMode mode) {
    if (_agentTaskMode == mode) return;
    _agentTaskMode = mode;
    notifyListeners();
  }

  void cycleAgentTaskMode() {
    final idx =
        (AgentTaskMode.values.indexOf(_agentTaskMode) + 1) %
        AgentTaskMode.values.length;
    _agentTaskMode = AgentTaskMode.values[idx];
    notifyListeners();
  }

  void submitAgentPrompt(String prompt) => runCoProducerAgent(prompt);
  void setAgentBusy(bool busy) {
    _agentBusy = busy;
    _syncStoreBusyFlag(busy);
    notifyListeners();
  }

  int beginAgentTurn() {
    _agentBusy = true;
    _syncStoreBusyFlag(true);
    final gen = ++_activeTurnGeneration;
    _activeTurnCancelCompleter = Completer<void>();
    notifyListeners();
    return gen;
  }

  /// Starts a live streaming agent turn, allocating a unique `requestId` for `/api/agent/chat` & `/api/agent/cancel` (`M39.10`).
  ({int generation, String requestId}) beginStreamingAgentTurn(
    String prompt, {
    AgentTaskMode? mode,
    String? requestId,
  }) {
    _agentBusy = true;
    _syncStoreBusyFlag(true);
    final gen = ++_activeTurnGeneration;
    _activeTurnCancelCompleter = Completer<void>();
    final resolvedReqId =
        (requestId != null && requestId.trim().isNotEmpty)
            ? requestId.trim()
            : 'turn_${DateTime.now().millisecondsSinceEpoch}_$gen';
    _activeRequestId = resolvedReqId;
    _isStreamingTurn = true;
    _streamingPrompt = prompt;
    _streamingReplyText = '';
    _streamingProposedCode = null;
    _streamingMode = mode ?? _agentTaskMode;
    _streamingToolTrace.clear();
    notifyListeners();
    return (generation: gen, requestId: resolvedReqId);
  }

  void _clearStreamingBuffers() {
    _activeRequestId = null;
    _isStreamingTurn = false;
    _streamingPrompt = '';
    _streamingReplyText = '';
    _streamingProposedCode = null;
    _streamingToolTrace.clear();
  }

  /// Ingests a live [ServerEnvelopeAgentStream] token/tool/diff chunk into the active streaming draft (`M39.10`).
  void ingestAgentStreamEnvelope(ServerEnvelopeAgentStream envelope) {
    if (!_isStreamingTurn) return;
    if (_activeRequestId != null &&
        envelope.requestId.isNotEmpty &&
        envelope.requestId != _activeRequestId) {
      return;
    }
    final chunk = envelope.chunk;
    if (chunk.isNotEmpty) {
      final trimmed = chunk.trim();
      bool handledStructured = false;
      if (trimmed.startsWith('{') && trimmed.endsWith('}')) {
        try {
          final decoded = jsonDecode(trimmed);
          if (decoded is Map<String, dynamic>) {
            final kind =
                ((decoded['kind'] as String?) ??
                        (decoded['event'] as String?) ??
                        '')
                    .trim()
                    .toLowerCase();
            if (kind == 'tool_call' ||
                kind == 'tool' ||
                kind == 'tool_start' ||
                kind == 'tool_result') {
              final toolName =
                  ((decoded['tool_name'] as String?) ??
                          (decoded['tool'] as String?) ??
                          (decoded['name'] as String?) ??
                          '')
                      .trim();
              if (toolName.isNotEmpty) {
                final entry = AgentToolTraceEntry(
                  toolName: toolName,
                  argumentsJson:
                      (decoded['arguments_json'] as String?) ??
                      (decoded['detail'] as String?) ??
                      '',
                  outputSummary:
                      (decoded['output_summary'] as String?) ??
                      (decoded['status'] as String?) ??
                      (kind == 'tool_start' ? 'running' : 'ok'),
                );
                final existingIdx = _streamingToolTrace.indexWhere(
                  (AgentToolTraceEntry e) => e.toolName == toolName,
                );
                if (existingIdx >= 0) {
                  _streamingToolTrace[existingIdx] = entry;
                } else {
                  _streamingToolTrace.add(entry);
                }
                handledStructured = true;
              }
            } else if (kind == 'text_delta' ||
                kind == 'delta' ||
                kind == 'token') {
              final delta =
                  (decoded['delta'] as String?) ??
                  (decoded['text'] as String?) ??
                  (decoded['content'] as String?) ??
                  '';
              _streamingReplyText += delta;
              handledStructured = true;
            } else if (kind == 'proposed_patch' || kind == 'proposed_code') {
              final code =
                  (decoded['formatted_source'] as String?) ??
                  (decoded['proposed_code'] as String?) ??
                  (decoded['code'] as String?);
              if (code != null && code.trim().isNotEmpty) {
                _streamingProposedCode = code;
                handledStructured = true;
              }
            }
          }
        } on Object catch (err) {
          debugPrint('[AiChatViewModel] Plain chunk fallback (non-JSON): $err');
        }
      }
      if (!handledStructured) {
        if (trimmed.startsWith('[tool:') && trimmed.endsWith(']')) {
          final toolName = trimmed.substring(6, trimmed.length - 1).trim();
          if (toolName.isNotEmpty) {
            _streamingToolTrace.add(
              AgentToolTraceEntry(
                toolName: toolName,
                argumentsJson: '',
                outputSummary: 'running',
              ),
            );
          }
        } else {
          _streamingReplyText += chunk;
        }
      }
    }
    if (envelope.error != null && envelope.error!.trim().isNotEmpty) {
      if (_streamingReplyText.isEmpty) {
        _streamingReplyText = envelope.error!.trim();
      }
    }
    if (envelope.isDone) {
      _isStreamingTurn = false;
    }
    notifyListeners();
  }

  /// Parses either a wrapped `{'agent_stream': ...}` or flat `{'type': 'agent_stream', ...}` JSON frame (`M39.10`).
  void ingestAgentStreamJson(Map<String, dynamic> raw) {
    final nested = raw['agent_stream'];
    final map = nested is Map<String, dynamic> ? nested : raw;
    final reqId = (map['request_id'] as String?) ?? (_activeRequestId ?? '');
    final chunk = (map['chunk'] as String?) ?? '';
    final isDone = (map['is_done'] as bool?) ?? false;
    final error = map['error'] as String?;
    ingestAgentStreamEnvelope(
      ServerEnvelopeAgentStream(
        requestId: reqId,
        chunk: chunk,
        isDone: isDone,
        error: error,
      ),
    );
  }

  /// Returns a future that completes immediately when [cancelActiveAgentTurn] (`Stop`) is invoked for [turnGeneration].
  Future<void> cancellationFutureForTurn(int turnGeneration) {
    if (turnGeneration != _activeTurnGeneration) {
      return Future<void>.value();
    }
    final completer = _activeTurnCancelCompleter ??= Completer<void>();
    return completer.future;
  }

  void cancelActiveAgentTurn() {
    final cancelledReqId = _activeRequestId;
    _activeTurnGeneration++;
    _agentBusy = false;
    _clearStreamingBuffers();
    _syncStoreBusyFlag(false);
    final pendingCancel = _activeTurnCancelCompleter;
    _activeTurnCancelCompleter = null;
    if (pendingCancel != null && !pendingCancel.isCompleted) {
      pendingCancel.complete();
    }
    onCancelTurnCallback?.call(cancelledReqId);
    notifyListeners();
  }

  void cancelAgentTask() => cancelActiveAgentTurn();

  void recordAgentTurn(AgentChatTurn turn) {
    _agentBusy = false;
    _clearStreamingBuffers();
    _syncStoreBusyFlag(false);
    _agentHistory.insert(0, turn);
    notifyListeners();
  }

  void runCoProducerAgent(String prompt) {
    beginStreamingAgentTurn(prompt);
    dispatchCommand(<String, dynamic>{
      'cmd': 'run_co_producer_agent',
      'prompt': prompt,
      'mode': _agentTaskMode.wireValue,
      if (_activeRequestId != null) 'request_id': _activeRequestId,
    });
  }
}
