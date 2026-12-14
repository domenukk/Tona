part of 'ai_co_producer_drawer.dart';

bool _isLightCoProducerTheme(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

const BoxDecoration _kCoProducerClearBadgeDeco = BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.all(Radius.circular(5.0)),
  border: Border.fromBorderSide(
    BorderSide(color: Colors.transparent, width: 0.8),
  ),
);

TextStyle _coProducerMonoStyle(
  Color color, {
  double fontSize = 10.0,
  double? height = 1.0,
  FontWeight? fontWeight,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: fontSize,
  height: height,
  fontWeight: fontWeight,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  color: color,
);

/// Formats raw snake_case agent tool names and JSON arguments into concise
/// human-readable activity labels without leaking internal tool slugs or JSON.
String formatAgentToolTraceLabel(
  String rawToolName, [
  String argumentsJson = '',
]) {
  String? targetHint;
  final trimmedArgs = argumentsJson.trim();
  if (trimmedArgs.startsWith('{') && trimmedArgs.endsWith('}')) {
    try {
      final Object? decoded = jsonDecode(trimmedArgs);
      if (decoded is Map<String, dynamic>) {
        for (final String key in const <String>[
          'track_id',
          'track',
          'section',
          'file_path',
          'path',
          'param',
          'parameter',
        ]) {
          final Object? val = decoded[key];
          if (val is String && val.trim().isNotEmpty && val.length <= 24) {
            targetHint = val.trim().split('/').last;
            break;
          }
        }
      }
    } on FormatException {
      targetHint = null;
    }
  }
  final cleanTool = rawToolName.trim().toLowerCase();
  if (cleanTool == 'apply_span_patch' ||
      cleanTool == 'patch_pattern' ||
      cleanTool == 'update_pattern' ||
      cleanTool == 'edit_pattern') {
    return targetHint != null ? 'Edited $targetHint' : 'Edited pattern';
  }
  if (cleanTool == 'get_arrangement_and_mix_summary' ||
      cleanTool == 'check_mix_headroom' ||
      cleanTool == 'analyze_mix' ||
      cleanTool == 'inspect_mix' ||
      cleanTool == 'measure_lufs') {
    return 'Checked mix headroom';
  }
  if (cleanTool == 'listen_workspace_audio' ||
      cleanTool == 'listen_audio' ||
      cleanTool == 'audition_mix') {
    return 'Listened to mix';
  }
  if (cleanTool == 'edit_workspace_file' ||
      cleanTool == 'write_workspace_file') {
    return targetHint != null ? 'Edited $targetHint' : 'Edited project code';
  }
  if (cleanTool == 'read_workspace_file' || cleanTool == 'read_file') {
    return targetHint != null ? 'Read $targetHint' : 'Read project code';
  }
  if (cleanTool == 'set_parameter' || cleanTool == 'set_device_param') {
    return targetHint != null ? 'Adjusted $targetHint' : 'Adjusted parameter';
  }
  final parts =
      cleanTool
          .replaceAll('-', '_')
          .split('_')
          .where((String p) => p.isNotEmpty)
          .toList();
  if (parts.isEmpty) return 'Completed step';
  final leadVerb = switch (parts.first) {
    'get' || 'inspect' || 'check' || 'analyze' || 'measure' => 'Checked',
    'apply' || 'edit' || 'update' || 'patch' || 'modify' => 'Edited',
    'add' || 'insert' || 'create' || 'spawn' => 'Added',
    'delete' || 'remove' || 'clear' => 'Removed',
    'listen' || 'audition' => 'Listened to',
    'render' || 'export' => 'Rendered',
    'set' || 'adjust' => 'Adjusted',
    _ => '${parts.first[0].toUpperCase()}${parts.first.substring(1)}',
  };
  final rest = parts
      .skip(1)
      .where((String w) => w != 'span' && w != 'workspace' && w != 'json')
      .join(' ');
  if (rest.isEmpty) {
    return targetHint != null ? '$leadVerb $targetHint' : leadVerb;
  }
  return '$leadVerb $rest';
}

StudioThemeData _resolveCoProducerTheme(
  BuildContext context, {
  StudioThemeData? controllerTheme,
}) {
  final scope = StudioThemeScope.maybeOf(context);
  final scopeMgrTheme = scope?.themeManager?.theme;
  final rawScopeTheme = scope?.theme;
  final scopedTheme =
      (scopeMgrTheme != null &&
              (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
                  scopeMgrTheme.background.computeLuminance() > 0.45 ||
                  (rawScopeTheme != null &&
                      rawScopeTheme.background.computeLuminance() <= 0.45)))
          ? scopeMgrTheme
          : (rawScopeTheme ?? scopeMgrTheme);
  if (controllerTheme == null) {
    return scopedTheme ?? StudioThemeData.nordicObsidian;
  }
  if (!_isLightCoProducerTheme(controllerTheme) &&
      scopedTheme != null &&
      (_isLightCoProducerTheme(scopedTheme) ||
          scopedTheme.mode != controllerTheme.mode)) {
    return scopedTheme;
  }
  if (scopeMgrTheme != null && _isLightCoProducerTheme(scopeMgrTheme)) {
    return scopeMgrTheme;
  }
  return controllerTheme;
}

String _coProducerTaskModePillLabel(AgentTaskMode mode) => switch (mode) {
  AgentTaskMode.compose => 'Compose',
  AgentTaskMode.mixMaster => 'Mix',
  AgentTaskMode.fixErrors => 'Fix',
  AgentTaskMode.soundDesign => 'Sound',
  AgentTaskMode.arrange => 'Arrange',
};

Widget _buildCoProducerTaskModeSelector({
  required AgentTaskMode currentMode,
  required StudioThemeData studioTheme,
  required Color activeCyan,
  required ValueChanged<AgentTaskMode> onSelectMode,
}) {
  const orderedModes = <AgentTaskMode>[
    AgentTaskMode.compose,
    AgentTaskMode.mixMaster,
    AgentTaskMode.fixErrors,
    AgentTaskMode.soundDesign,
    AgentTaskMode.arrange,
  ];
  return SingleChildScrollView(
    key: const Key('agent_task_mode_selector'),
    scrollDirection: Axis.horizontal,
    child: Row(
      children: <Widget>[
        for (int i = 0; i < orderedModes.length; i++) ...<Widget>[
          if (i > 0) const SizedBox(width: 4.0),
          Tooltip(
            message: orderedModes[i].description,
            child: TonaZeroLatencyTap.ink(
              gestureKey: Key(
                'agent_task_mode_pill_${orderedModes[i].wireValue}',
              ),
              onTap: () => onSelectMode(orderedModes[i]),
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                height: 22.0,
                padding: const EdgeInsets.symmetric(horizontal: 7.0),
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  color:
                      currentMode == orderedModes[i]
                          ? activeCyan.withValues(alpha: 0.16)
                          : studioTheme.card,
                  borderRadius: BorderRadius.circular(5.0),
                  border:
                      currentMode == orderedModes[i]
                          ? Border.all(
                            color: activeCyan.withValues(alpha: 0.72),
                            width: 0.8,
                          )
                          : null,
                ),
                child: Text(
                  _coProducerTaskModePillLabel(orderedModes[i]),
                  style: _coProducerMonoStyle(
                    currentMode == orderedModes[i]
                        ? activeCyan
                        : studioTheme.secondaryText,
                    fontWeight:
                        currentMode == orderedModes[i]
                            ? FontWeight.w700
                            : FontWeight.w500,
                  ),
                ),
              ),
            ),
          ),
        ],
      ],
    ),
  );
}

Widget _buildCoProducerStreamingDraftCard({
  required TonaStudioController controller,
  required StudioThemeData studioTheme,
  required Color activeCyan,
  required Color activeAmber,
}) {
  final ai = controller.aiChat;
  return Container(
    key: const Key('agent_streaming_turn_card'),
    padding: const EdgeInsets.all(10.0),
    decoration: BoxDecoration(
      color: studioTheme.card.withValues(alpha: 0.55),
      borderRadius: BorderRadius.circular(5.0),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          children: <Widget>[
            TonaSvgIcon(TonaIcon.circle, size: 6.5, color: activeCyan),
            const SizedBox(width: 6.0),
            Expanded(
              child: Text(
                ai.streamingPrompt.isEmpty
                    ? 'Streaming...'
                    : ai.streamingPrompt,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: _coProducerMonoStyle(
                  activeAmber,
                  height: null,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            Text(
              _coProducerTaskModePillLabel(ai.streamingMode),
              style: _coProducerMonoStyle(
                activeCyan,
                height: null,
                fontWeight: FontWeight.w600,
              ),
            ),
          ],
        ),
        const SizedBox(height: 6.0),
        Text(
          ai.streamingReplyText.isEmpty ? 'Thinking...' : ai.streamingReplyText,
          key: const Key('agent_streaming_reply_text'),
          style: _coProducerMonoStyle(
            studioTheme.primaryText,
            fontSize: 11.5,
            height: 1.35,
          ),
        ),
        if (ai.streamingToolTrace.isNotEmpty) ...<Widget>[
          const SizedBox(height: 6.0),
          Wrap(
            spacing: 4.0,
            runSpacing: 4.0,
            children: <Widget>[
              for (final tool in ai.streamingToolTrace)
                Container(
                  key: Key('agent_streaming_tool_pill_${tool.toolName}'),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 6.0,
                    vertical: 3.0,
                  ),
                  decoration: BoxDecoration(
                    color: studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Text(
                    formatAgentToolTraceLabel(
                      tool.toolName,
                      tool.argumentsJson,
                    ),
                    style: _coProducerMonoStyle(
                      studioTheme.secondaryText,
                      height: null,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
            ],
          ),
        ],
      ],
    ),
  );
}

class _AgentTurnCard extends StatelessWidget {
  const _AgentTurnCard({
    required this.turn,
    required this.turnIndex,
    required this.isDuplicatePrompt,
    this.latestDiffAnchorKey,
    this.controller,
    this.onReusePrompt,
  });
  final AgentChatTurn turn;
  final int turnIndex;
  final bool isDuplicatePrompt;
  final Key? latestDiffAnchorKey;
  final TonaStudioController? controller;
  final ValueChanged<String>? onReusePrompt;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        StudioThemeScope.maybeOf(context)?.themeManager,
        controller?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _resolveCoProducerTheme(
          context,
          controllerTheme: controller?.themeManager.theme,
        );
        final isLightMode = _isLightCoProducerTheme(studioTheme);
        final keyId =
            isDuplicatePrompt
                ? '${turn.prompt.hashCode}_$turnIndex'
                : '${turn.prompt.hashCode}';
        final reuseCb =
            onReusePrompt != null
                ? () => onReusePrompt?.call(turn.prompt)
                : null;
        final proposedCode = turn.proposedCode;
        final ctrl = controller;
        return Container(
          key: Key('agent_turn_card_$keyId'),
          padding: const EdgeInsets.all(10.0),
          decoration: _kCoProducerClearBadgeDeco,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Row(
                children: <Widget>[
                  Expanded(
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: reuseCb,
                        child: Container(
                          key: Key('agent_turn_prompt_badge_$keyId'),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 6.0,
                            vertical: 4.0,
                          ),
                          decoration: _kCoProducerClearBadgeDeco,
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              turn.prompt,
                              style: _coProducerMonoStyle(
                                isLightMode
                                    ? const Color(0xFF92400E)
                                    : AppConstants.accentAmber,
                                height: 1.25,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 6.0),
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: reuseCb,
                    child: Container(
                      key: Key('agent_turn_model_badge_$keyId'),
                      height: 18.0,
                      padding: const EdgeInsets.symmetric(horizontal: 6.0),
                      decoration: _kCoProducerClearBadgeDeco,
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          turn.model,
                          style: _coProducerMonoStyle(studioTheme.mutedText),
                        ),
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 6.0),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: reuseCb,
                child: Container(
                  key: Key('agent_turn_reply_badge_$keyId'),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 7.0,
                    vertical: 5.0,
                  ),
                  decoration: _kCoProducerClearBadgeDeco,
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      turn.reply.isEmpty ? 'Done.' : turn.reply,
                      style: _coProducerMonoStyle(
                        studioTheme.primaryText,
                        fontSize: 11.5,
                        height: 1.35,
                      ),
                    ),
                  ),
                ),
              ),
              if (proposedCode != null &&
                  proposedCode.trim().isNotEmpty &&
                  ctrl != null) ...<Widget>[
                const SizedBox(height: 6.0),
                KeyedSubtree(
                  key: latestDiffAnchorKey,
                  child: ProposedAgentDiffCard(
                    patch: ctrl.resolveTurnAgentPatch(
                      patchId: 'patch_$keyId',
                      formattedSource: proposedCode,
                      explanation: turn.reply,
                    ),
                    controller: ctrl,
                    compact: true,
                  ),
                ),
              ],
              if (turn.toolTrace.isNotEmpty) ...<Widget>[
                const SizedBox(height: 8.0),
                for (int tIdx = 0; tIdx < turn.toolTrace.length; tIdx++)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 3.0),
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: reuseCb,
                      child: Container(
                        key: Key(
                          turn.toolTrace
                                  .take(tIdx)
                                  .any(
                                    (t) =>
                                        t.toolName ==
                                        turn.toolTrace[tIdx].toolName,
                                  )
                              ? 'agent_turn_trace_badge_${keyId}_${turn.toolTrace[tIdx].toolName}_$tIdx'
                              : 'agent_turn_trace_badge_${keyId}_${turn.toolTrace[tIdx].toolName}',
                        ),
                        height: 18.0,
                        padding: const EdgeInsets.symmetric(horizontal: 6.0),
                        decoration: _kCoProducerClearBadgeDeco,
                        child: Center(
                          widthFactor: 1.0,
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              Flexible(
                                child: Text(
                                  '• ${formatAgentToolTraceLabel(turn.toolTrace[tIdx].toolName, turn.toolTrace[tIdx].argumentsJson)}',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: _coProducerMonoStyle(
                                    studioTheme.secondaryText,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
              ],
            ],
          ),
        );
      },
    );
  }
}
