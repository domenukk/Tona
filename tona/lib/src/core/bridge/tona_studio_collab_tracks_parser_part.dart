part of 'tona_studio_collab_tracks_part.dart';

/// Lifecycle status for an interactive agent patch proposal (`M7.4`).
enum AgentPatchStatus { proposed, applied, rejected, reverted }

/// Strongly-typed representation of a verified `ProposedAgentPatch` emitted by
/// `crates/tonalang/src/agent_tools.rs` (`propose_workspace_edit`, `M7.1` / `M7.2` / `M7.4`).
@immutable
class ProposedAgentPatch {
  const ProposedAgentPatch({
    required this.path,
    required this.baseRev,
    required this.startLine,
    required this.endLine,
    required this.explanation,
    required this.originalSource,
    required this.formattedSource,
    required this.unifiedDiff,
    this.peakDbfs = -6.0,
    this.lufs = -14.0,
    this.eventCount = 0,
    this.diagnostics = const <TonaDiagnostic>[],
    this.id,
    this.status = AgentPatchStatus.proposed,
  });

  factory ProposedAgentPatch.fromJson(Map<String, dynamic> json) {
    final rawDiagnostics =
        (json['diagnostics'] as List<dynamic>?) ?? const <dynamic>[];
    return ProposedAgentPatch(
      path: (json['path'] as String?) ?? 'main.tona',
      baseRev: (json['base_rev'] as num?)?.toInt() ?? 1,
      startLine: (json['start_line'] as num?)?.toInt() ?? 1,
      endLine: (json['end_line'] as num?)?.toInt() ?? 1,
      explanation: (json['explanation'] as String?) ?? '',
      originalSource: (json['original_source'] as String?) ?? '',
      formattedSource: (json['formatted_source'] as String?) ?? '',
      unifiedDiff: (json['unified_diff'] as String?) ?? '',
      peakDbfs: (json['peak_dbfs'] as num?)?.toDouble() ?? -120.0,
      lufs: (json['lufs'] as num?)?.toDouble() ?? -70.0,
      eventCount: (json['event_count'] as num?)?.toInt() ?? 0,
      diagnostics:
          rawDiagnostics
              .whereType<Map<String, dynamic>>()
              .map(TonaDiagnostic.fromJson)
              .toList(),
      id: json['id'] as String?,
      status: AgentPatchStatus.values.firstWhere(
        (AgentPatchStatus s) => s.name == (json['status'] as String?),
        orElse: () => AgentPatchStatus.proposed,
      ),
    );
  }

  final String path;
  final int baseRev;
  final int startLine;
  final int endLine;
  final String explanation;
  final String originalSource;
  final String formattedSource;
  final String unifiedDiff;
  final double peakDbfs;
  final double lufs;
  final int eventCount;
  final List<TonaDiagnostic> diagnostics;
  final String? id;
  final AgentPatchStatus status;

  String get patchId => id ?? '${path}_${baseRev}_${startLine}_$endLine';

  ProposedAgentPatch copyWith({
    String? path,
    int? baseRev,
    int? startLine,
    int? endLine,
    String? explanation,
    String? originalSource,
    String? formattedSource,
    String? unifiedDiff,
    double? peakDbfs,
    double? lufs,
    int? eventCount,
    List<TonaDiagnostic>? diagnostics,
    String? id,
    AgentPatchStatus? status,
  }) => ProposedAgentPatch(
    path: path ?? this.path,
    baseRev: baseRev ?? this.baseRev,
    startLine: startLine ?? this.startLine,
    endLine: endLine ?? this.endLine,
    explanation: explanation ?? this.explanation,
    originalSource: originalSource ?? this.originalSource,
    formattedSource: formattedSource ?? this.formattedSource,
    unifiedDiff: unifiedDiff ?? this.unifiedDiff,
    peakDbfs: peakDbfs ?? this.peakDbfs,
    lufs: lufs ?? this.lufs,
    eventCount: eventCount ?? this.eventCount,
    diagnostics: diagnostics ?? this.diagnostics,
    id: id ?? this.id,
    status: status ?? this.status,
  );

  Map<String, dynamic> toJson() => <String, dynamic>{
    'path': path,
    'base_rev': baseRev,
    'start_line': startLine,
    'end_line': endLine,
    'explanation': explanation,
    'original_source': originalSource,
    'formatted_source': formattedSource,
    'unified_diff': unifiedDiff,
    'peak_dbfs': peakDbfs,
    'lufs': lufs,
    'event_count': eventCount,
    'status': status.name,
    if (id != null) 'id': id,
    'diagnostics':
        diagnostics
            .map(
              (TonaDiagnostic d) => <String, dynamic>{
                'message': d.message,
                'line': d.line,
                'column': d.column,
                'severity': d.severity,
                if (d.suggestion != null) 'suggestion': d.suggestion,
              },
            )
            .toList(),
  };
}

/// Unconfigured placeholder endpoint stored in default studio preferences (`M40.1`).
const String kLegacyDefaultAgentEndpointUrl = kDefaultLocalAgentEndpointUrl;

/// Automatic model resolution sentinel stored in default studio preferences (`M40.1`).
const String kAutoAgentModelSentinel = 'auto';

/// Default provider-resolved model label when a direct BYOK endpoint omits `model` (`M40.1`).
const String _kProviderDefaultModelLabel = 'provider-default';

/// Friendly inline setup guidance shown when no Co-Producer LLM endpoint is configured (`M40.1`).
const String kAgentConfigRequiredGuidance =
    'AI Co-Producer needs a compatible OpenAI or Gemini API endpoint. '
    'Open Studio Settings -> AI Co-Producer to enter your Endpoint URL and model name, '
    'or configure TONA_LLM_ENDPOINT or OPENAI_BASE_URL on the server.';

String _stripTrailingSlashes(String raw) {
  var clean = raw.trim();
  while (clean.endsWith('/')) {
    clean = clean.substring(0, clean.length - 1);
  }
  return clean;
}

String? _normalizeConfiguredAgentEndpoint(String? rawEndpoint) {
  if (rawEndpoint == null) return null;
  final clean = _stripTrailingSlashes(rawEndpoint);
  if (clean.isEmpty || clean.toLowerCase() == kLegacyDefaultAgentEndpointUrl) {
    return null;
  }
  return clean;
}

String? _normalizeConfiguredAgentModel(String? rawModel) {
  if (rawModel == null) return null;
  final clean = rawModel.trim();
  if (clean.isEmpty || clean.toLowerCase() == kAutoAgentModelSentinel) {
    return null;
  }
  return clean;
}

Uri? _resolveDirectChatCompletionsUri(String rawEndpoint) {
  final clean = _normalizeConfiguredAgentEndpoint(rawEndpoint);
  if (clean == null) return null;
  final full =
      clean.endsWith('/chat/completions')
          ? clean
          : (clean.endsWith('/v1') || clean.endsWith('/openai')
              ? '$clean/chat/completions'
              : '$clean/v1/chat/completions');
  final parsed = Uri.tryParse(full);
  if (parsed == null ||
      (parsed.scheme != 'https' && parsed.scheme != 'http') ||
      parsed.host.isEmpty) {
    return null;
  }
  return parsed;
}

/// Structured outcome of submitting a prompt to the `agy-bridge` Co-Producer (`M7.1`, `M40.1`).
///
/// Guarantees that when the LLM endpoint is unreachable or unconfigured, no fallback
/// `.tona` mutation is ever fabricated and unconfigured endpoints surface inline setup guidance.
@immutable
class AgentPromptSubmissionResult {
  const AgentPromptSubmissionResult({
    required this.turn,
    required this.proposedPatches,
    required this.diagnosticError,
    this.isConfigRequired = false,
  });

  final AgentChatTurn turn;
  final List<ProposedAgentPatch> proposedPatches;
  final String? diagnosticError;
  final bool isConfigRequired;

  bool get isError => turn.isError;
  bool get hasVerifiedPatch {
    final code = turn.proposedCode;
    return !isError &&
        !isConfigRequired &&
        (proposedPatches.isNotEmpty ||
            (code != null && code.trim().isNotEmpty));
  }
}

/// Pure, non-fabricating parser for `StudioBridgeResponse::AgentReply` and error payloads (`M7.1`).
class AgentBridgeResponseParser {
  const AgentBridgeResponseParser._();

  /// Parses a bridge response map into an [AgentPromptSubmissionResult].
  ///
  /// Reads both `agent_reply` and `reply` (`M0.3` #9), extracts any verified
  /// [ProposedAgentPatch] entries, and surfaces transport/model errors loudly without
  /// ever generating fallback `.tona` comments or EQ strings.
  static AgentPromptSubmissionResult parse(
    Map<String, dynamic> resp, {
    required String prompt,
    required AgentTaskMode fallbackMode,
    String? currentSourceCode,
  }) {
    final status = ((resp['status'] as String?) ?? '').trim().toLowerCase();
    final agentStatus =
        ((resp['agent_status'] as String?) ?? '').trim().toLowerCase();
    final rawErrorField = (resp['error'] as String?)?.trim();
    final rawMessageField = (resp['message'] as String?)?.trim();

    final rawAgentReply = (resp['agent_reply'] as String?)?.trim() ?? '';
    final rawReply = (resp['reply'] as String?)?.trim() ?? '';
    final rawText = (resp['text'] as String?)?.trim() ?? '';
    final rawSummary = (resp['summary'] as String?)?.trim() ?? '';
    const placeholderReply = 'Live Co-Producer Update';
    final replyCandidate =
        (rawAgentReply.isNotEmpty && rawAgentReply != placeholderReply)
            ? rawAgentReply
            : (rawReply.isNotEmpty && rawReply != placeholderReply)
            ? rawReply
            : (rawText.isNotEmpty
                ? rawText
                : (rawSummary.isNotEmpty
                    ? rawSummary
                    : (rawAgentReply.isNotEmpty ? rawAgentReply : rawReply)));

    final isConfigRequired =
        status == 'config_required' ||
        agentStatus == 'config_required' ||
        (resp['config_required'] as bool? ?? false);

    if (isConfigRequired) {
      final resolvedMode =
          resp['mode'] is String
              ? AgentTaskMode.fromWire(resp['mode'] as String)
              : fallbackMode;
      final guidance =
          replyCandidate.trim().isNotEmpty
              ? replyCandidate.trim()
              : (rawMessageField != null && rawMessageField.isNotEmpty
                  ? rawMessageField
                  : kAgentConfigRequiredGuidance);
      return AgentPromptSubmissionResult(
        turn: AgentChatTurn(
          prompt: prompt,
          mode: resolvedMode,
          reply: guidance,
          proposedCode: null,
          toolTrace: const <AgentToolTraceEntry>[],
          model: 'unconfigured',
          isError: false,
        ),
        proposedPatches: const <ProposedAgentPatch>[],
        diagnosticError: null,
        isConfigRequired: true,
      );
    }

    final isExplicitError =
        status == 'error' ||
        agentStatus == 'error' ||
        (resp['is_error'] as bool? ?? false) ||
        (rawErrorField != null && rawErrorField.isNotEmpty);

    final isUnrecognizedEmpty =
        !isExplicitError &&
        status != 'agent_reply' &&
        status != 'ok' &&
        status != 'success' &&
        replyCandidate.trim().isEmpty;

    final isError = isExplicitError || isUnrecognizedEmpty;

    String resolvedReply = replyCandidate.trim();
    String? diagnosticError;
    if (isError) {
      diagnosticError =
          (rawErrorField != null && rawErrorField.isNotEmpty)
              ? rawErrorField
              : (rawMessageField != null && rawMessageField.isNotEmpty)
              ? rawMessageField
              : (resolvedReply.isNotEmpty
                  ? resolvedReply
                  : 'LLM endpoint unreachable or unconfigured (status: ${status.isEmpty ? "unknown" : status}).');
      if (resolvedReply.isEmpty) {
        resolvedReply = diagnosticError;
      }
    }

    final rawTraces =
        (resp['tool_trace'] as List<dynamic>?) ??
        (resp['tools_called'] as List<dynamic>?) ??
        const <dynamic>[];
    final toolTrace =
        rawTraces
            .whereType<Map<String, dynamic>>()
            .map(AgentToolTraceEntry.fromJson)
            .toList();

    final patches = <ProposedAgentPatch>[];
    if (!isError) {
      if (resp['proposed_patch'] is Map<String, dynamic>) {
        patches.add(
          ProposedAgentPatch.fromJson(
            resp['proposed_patch'] as Map<String, dynamic>,
          ),
        );
      }
      final rawPatches = resp['proposed_patches'];
      if (rawPatches is List<dynamic>) {
        for (final item in rawPatches.whereType<Map<String, dynamic>>()) {
          patches.add(ProposedAgentPatch.fromJson(item));
        }
      }
    }

    String? verifiedProposedCode;
    if (!isError) {
      String? nonEmptyCandidate(Object? v) =>
          (v is String && v.trim().isNotEmpty) ? v : null;
      final rawCode =
          nonEmptyCandidate(resp['proposed_code']) ??
          (patches.isNotEmpty
              ? nonEmptyCandidate(patches.last.formattedSource)
              : null) ??
          nonEmptyCandidate(resp['code']);
      if (rawCode != null &&
          (currentSourceCode == null ||
              rawCode.trim() != currentSourceCode.trim())) {
        verifiedProposedCode = rawCode;
        if (patches.isEmpty) {
          patches.add(
            _synthesizeProposedAgentPatch(
              originalCode: currentSourceCode ?? '',
              proposedCode: rawCode,
              baseRev: (resp['rev'] as num?)?.toInt() ?? 1,
              explanation:
                  resolvedReply.isNotEmpty
                      ? resolvedReply
                      : 'Updated Tona workspace',
            ),
          );
        }
      }
    }

    final resolvedMode =
        resp['mode'] is String
            ? AgentTaskMode.fromWire(resp['mode'] as String)
            : fallbackMode;
    final resolvedModel =
        (resp['model'] as String?) ??
        (resp['backend'] as String?) ??
        (isError ? 'unconfigured' : 'discovered');

    final turn = AgentChatTurn(
      prompt: prompt,
      mode: resolvedMode,
      reply: resolvedReply,
      proposedCode: verifiedProposedCode,
      toolTrace: toolTrace,
      model: resolvedModel,
      isError: isError,
    );

    return AgentPromptSubmissionResult(
      turn: turn,
      proposedPatches: List<ProposedAgentPatch>.unmodifiable(patches),
      diagnosticError: diagnosticError,
    );
  }
}

ProposedAgentPatch _synthesizeProposedAgentPatch({
  required String originalCode,
  required String proposedCode,
  required int baseRev,
  required String explanation,
}) {
  final origLines = originalCode.split('\n');
  final newLines = proposedCode.split('\n');
  final unified = StringBuffer(
    '--- a/main.tona\n+++ b/main.tona\n@@ -1,${origLines.length} +1,${newLines.length} @@\n',
  );
  for (final l in origLines) {
    unified.writeln('-$l');
  }
  for (final l in newLines) {
    unified.writeln('+$l');
  }
  return ProposedAgentPatch(
    path: 'main.tona',
    baseRev: baseRev,
    startLine: 1,
    endLine: origLines.isEmpty ? 1 : origLines.length,
    explanation: explanation,
    originalSource: originalCode,
    formattedSource: proposedCode,
    unifiedDiff: unified.toString(),
  );
}
