import 'dart:async';
import 'dart:convert' show jsonDecode;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/widgets/tona_zero_latency_tap.dart';
import '../preferences/theme_manager.dart';
import 'ai_diff_card.dart';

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

/// `md-tmpl` + `#[llm_tool]` + `agy-bridge` AI Co-Producer Drawer (`VS.6.5`).
class AiCoProducerDrawer extends StatefulWidget {
  const AiCoProducerDrawer({
    required this.controller,
    this.showHeaderRow = true,
    super.key,
  });
  final TonaStudioController controller;
  final bool showHeaderRow;

  @override
  State<AiCoProducerDrawer> createState() => _AiCoProducerDrawerState();
}

class _AiCoProducerDrawerState extends State<AiCoProducerDrawer> {
  final TextEditingController _promptController = TextEditingController();
  final ScrollController _chatScrollController = ScrollController();
  final GlobalKey _latestDiffCardAnchorKey = GlobalKey();
  int _lastScrolledHistoryCount = 0;
  String? _lastScrolledStreamingCode;

  void _scrollLatestDiffCardIntoView() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_chatScrollController.hasClients) return;
      if (_latestDiffCardAnchorKey.currentContext == null &&
          _chatScrollController.offset > 0.0) {
        _chatScrollController.jumpTo(0.0);
      }
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted || !_chatScrollController.hasClients) return;
        final diffCtx = _latestDiffCardAnchorKey.currentContext;
        if (diffCtx != null) {
          unawaited(
            Scrollable.ensureVisible(
              diffCtx,
              alignment: 1.0,
              duration: Duration.zero,
            ),
          );
        }
      });
    });
  }

  void _scheduleAutoScrollToBottomIfNeeded(
    List<AgentChatTurn> history,
    String? streamingProposedCode,
  ) {
    final trimmedStreamCode =
        (streamingProposedCode != null &&
                streamingProposedCode.trim().isNotEmpty)
            ? streamingProposedCode.trim()
            : null;
    final hasNewTurn = history.length > _lastScrolledHistoryCount;
    final hasNewStreamDiff =
        trimmedStreamCode != null &&
        trimmedStreamCode != _lastScrolledStreamingCode;
    _lastScrolledHistoryCount = history.length;
    _lastScrolledStreamingCode = trimmedStreamCode;
    if (!hasNewTurn && !hasNewStreamDiff) return;
    _scrollLatestDiffCardIntoView();
  }

  @override
  void dispose() {
    _chatScrollController.dispose();
    _promptController.dispose();
    super.dispose();
  }

  Widget _buildStickyPatchActionButton({
    required Key buttonKey,
    required String label,
    required Color color,
    required FontWeight weight,
    required VoidCallback onPressed,
  }) => TextButton(
    key: buttonKey,
    style: TextButton.styleFrom(
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      visualDensity: VisualDensity.compact,
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(5.0)),
    ),
    onPressed: onPressed,
    child: Text(
      label,
      style: TextStyle(
        fontSize: 10.5,
        height: 1.0,
        fontWeight: weight,
        color: color,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      ),
    ),
  );

  ProposedAgentPatch? _resolveLatestPendingPatch(List<AgentChatTurn> history) {
    for (int i = 0; i < history.length; i++) {
      final turn = history[i];
      final code = turn.proposedCode;
      if (code == null || code.trim().isEmpty) continue;
      final isDup = history
          .take(i)
          .any((AgentChatTurn t) => t.prompt == turn.prompt);
      final keyId =
          isDup ? '${turn.prompt.hashCode}_$i' : '${turn.prompt.hashCode}';
      final patch = widget.controller.resolveTurnAgentPatch(
        patchId: 'patch_$keyId',
        formattedSource: code,
        explanation: turn.reply,
      );
      if (patch.status == AgentPatchStatus.proposed) {
        return patch;
      }
      break;
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.aiChat,
        widget.controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final history = widget.controller.agentHistory;
        _scheduleAutoScrollToBottomIfNeeded(
          history,
          widget.controller.aiChat.streamingProposedCode,
        );
        final pendingStickyPatch = _resolveLatestPendingPatch(history);
        final scope = StudioThemeScope.maybeOf(context);
        final studioTheme = _resolveCoProducerTheme(
          context,
          controllerTheme: widget.controller.themeManager.theme,
        );
        final isLightMode = _isLightCoProducerTheme(studioTheme);
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final activeAmber =
            isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
        final activeRose =
            isLightMode ? const Color(0xFFBE123C) : AppConstants.accentRose;
        final selId = widget.controller.selectedInstrumentId;
        final strips = widget.controller.arrangementTrackStrips;
        final hasSelectedTrack =
            selId != null &&
            selId.isNotEmpty &&
            (strips.any((s) => s.trackId == selId) ||
                widget.controller.lens.instruments.any(
                  (inst) => inst.instrumentId == selId,
                ));
        final firstTrackId =
            strips.isNotEmpty
                ? strips.first.trackId
                : (widget.controller.lens.instruments.isNotEmpty
                    ? widget.controller.lens.instruments.first.instrumentId
                    : '');
        final activeContextTarget =
            hasSelectedTrack
                ? selId
                : (firstTrackId.isNotEmpty
                    ? firstTrackId
                    : (widget.controller.activeTrackFile.isNotEmpty
                        ? widget.controller.activeTrackFile
                        : 'main.tona'));

        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scope?.themeManager ?? widget.controller.themeManager,
          child: Container(
            key: AppConstants.coProducerDrawerKey,
            width: AppConstants.coProducerDrawerWidth,
            color: studioTheme.surface,
            padding: const EdgeInsets.all(AppConstants.horizontalPadding),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                if (widget.showHeaderRow) ...<Widget>[
                  Row(
                    key: const Key('ai_coproducer_header_badge'),
                    children: <Widget>[
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: () {
                          setState(() => _promptController.clear());
                          widget.controller.stopAgentAudition();
                        },
                        child: Container(
                          key: const Key('co_producer_drawer_title_badge'),
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                          child: Container(
                            key: const Key('ai_coproducer_header_title_badge'),
                            height: 28.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8.0,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: Center(
                              widthFactor: 1.0,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  Tooltip(
                                    message: 'Co-Producer',
                                    child: TonaSvgIcon(
                                      TonaIcon.sparkles,
                                      size: 14.0,
                                      color: studioTheme.secondaryText,
                                    ),
                                  ),
                                  const SizedBox(width: 6.0),
                                  Text(
                                    'AI Co-Producer',
                                    key: const Key('co_producer_drawer_title'),
                                    style: _coProducerMonoStyle(
                                      studioTheme.primaryText,
                                      fontSize: 11.5,
                                      fontWeight: FontWeight.w700,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                      const Spacer(),
                      InkWell(
                        key: const Key('co_producer_drawer_close_button'),
                        borderRadius: BorderRadius.circular(5.0),
                        onTap: widget.controller.toggleCoProducerDrawer,
                        child: Container(
                          width: 28.0,
                          height: 28.0,
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                          child: TonaSvgIcon(
                            TonaIcon.close,
                            size: 13.0,
                            color: studioTheme.secondaryText,
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 6.0),
                ],
                _buildTaskModeSelector(
                  studioTheme: studioTheme,
                  activeCyan: activeCyan,
                ),
                const SizedBox(height: 8.0),
                Expanded(
                  child: ListView(
                    key: const Key('co_producer_chat_list_view'),
                    controller: _chatScrollController,
                    children: <Widget>[
                      if (widget.controller.aiChat.isStreamingTurn ||
                          (widget.controller.agentBusy &&
                              (widget
                                      .controller
                                      .aiChat
                                      .streamingReplyText
                                      .isNotEmpty ||
                                  widget
                                      .controller
                                      .aiChat
                                      .streamingToolTrace
                                      .isNotEmpty))) ...<Widget>[
                        _buildStreamingDraftCard(
                          studioTheme: studioTheme,
                          isLightMode: isLightMode,
                          activeCyan: activeCyan,
                          activeAmber: activeAmber,
                        ),
                        if ((widget.controller.aiChat.streamingProposedCode ??
                                '')
                            .trim()
                            .isNotEmpty) ...<Widget>[
                          const SizedBox(height: 6.0),
                          KeyedSubtree(
                            key: _latestDiffCardAnchorKey,
                            child: ProposedAgentDiffCard(
                              patch: widget.controller.resolveTurnAgentPatch(
                                patchId:
                                    'streaming_patch_${widget.controller.aiChat.activeRequestId ?? "draft"}',
                                formattedSource:
                                    widget
                                        .controller
                                        .aiChat
                                        .streamingProposedCode!,
                                explanation:
                                    widget.controller.aiChat.streamingReplyText,
                              ),
                              controller: widget.controller,
                              compact: true,
                            ),
                          ),
                        ],
                        if (history.isNotEmpty)
                          Divider(
                            height: 14.0,
                            thickness: 0.8,
                            color: studioTheme.divider,
                          ),
                      ],
                      if (history.isEmpty &&
                          !widget.controller.aiChat.isStreamingTurn)
                        Container(
                          key: const Key('co_producer_ready_card'),
                          padding: const EdgeInsets.all(14.0),
                          decoration: _kCoProducerClearBadgeDeco,
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              GestureDetector(
                                behavior: HitTestBehavior.opaque,
                                onDoubleTap:
                                    () => setState(
                                      () => _promptController.clear(),
                                    ),
                                child: Container(
                                  key: const Key(
                                    'co_producer_ready_desc_badge',
                                  ),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 7.0,
                                    vertical: 5.0,
                                  ),
                                  decoration: _kCoProducerClearBadgeDeco,
                                  child: Center(
                                    widthFactor: 1.0,
                                    child: Text(
                                      'Ask for patterns, sound design, or mix changes.',
                                      style: _coProducerMonoStyle(
                                        studioTheme.secondaryText,
                                        fontSize: 10.5,
                                        height: 1.35,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                              const SizedBox(height: 6.0),
                              GestureDetector(
                                behavior: HitTestBehavior.opaque,
                                onDoubleTap: () {
                                  if (strips.isNotEmpty) {
                                    widget.controller.selectInstrument(
                                      strips.first.trackId,
                                    );
                                  } else {
                                    widget.controller.selectTrackFile(
                                      'main.tona',
                                    );
                                  }
                                },
                                child: Container(
                                  key: const Key(
                                    'co_producer_active_context_badge',
                                  ),
                                  decoration: _kCoProducerClearBadgeDeco,
                                  child: Container(
                                    key: const Key(
                                      'ai_coproducer_context_badge',
                                    ),
                                    height: 20.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 6.0,
                                    ),
                                    decoration: _kCoProducerClearBadgeDeco,
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Row(
                                        mainAxisSize: MainAxisSize.min,
                                        children: <Widget>[
                                          Flexible(
                                            child: Text(
                                              'Scope: $activeContextTarget',
                                              key: const Key(
                                                'co_producer_active_context_label',
                                              ),
                                              maxLines: 1,
                                              overflow: TextOverflow.ellipsis,
                                              style: _coProducerMonoStyle(
                                                studioTheme.secondaryText,
                                                fontWeight: FontWeight.w600,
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
                          ),
                        ),
                      for (
                        int idx = 0;
                        idx < history.length;
                        idx++
                      ) ...<Widget>[
                        _AgentTurnCard(
                          turn: history[idx],
                          turnIndex: idx,
                          latestDiffAnchorKey:
                              (idx == 0 &&
                                      !widget
                                          .controller
                                          .aiChat
                                          .isStreamingTurn &&
                                      (history[idx].proposedCode ?? '')
                                          .trim()
                                          .isNotEmpty)
                                  ? _latestDiffCardAnchorKey
                                  : null,
                          isDuplicatePrompt: history
                              .take(idx)
                              .any(
                                (AgentChatTurn t) =>
                                    t.prompt == history[idx].prompt,
                              ),
                          controller: widget.controller,
                          onReusePrompt:
                              (String p) =>
                                  setState(() => _promptController.text = p),
                        ),
                        if (idx < history.length - 1)
                          Divider(
                            height: 14.0,
                            thickness: 0.8,
                            color: studioTheme.divider,
                          ),
                      ],
                    ],
                  ),
                ),
                if (pendingStickyPatch != null) ...<Widget>[
                  const SizedBox(height: 6.0),
                  Container(
                    key: const Key('co_producer_sticky_patch_bar'),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8.0,
                      vertical: 5.0,
                    ),
                    decoration: BoxDecoration(
                      color: activeCyan.withValues(
                        alpha: isLightMode ? 0.10 : 0.14,
                      ),
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Row(
                      children: <Widget>[
                        Expanded(
                          child: Text(
                            'Proposed edit ready',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.5,
                              height: 1.0,
                              fontWeight: FontWeight.w600,
                              color: studioTheme.primaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                        _buildStickyPatchActionButton(
                          buttonKey: const Key(
                            'co_producer_sticky_audition_btn',
                          ),
                          label: 'Audition',
                          color: activeAmber,
                          weight: FontWeight.w700,
                          onPressed:
                              () => widget.controller.auditionAgentPatch(
                                pendingStickyPatch,
                              ),
                        ),
                        _buildStickyPatchActionButton(
                          buttonKey: const Key('co_producer_sticky_apply_btn'),
                          label: 'Apply',
                          color: activeCyan,
                          weight: FontWeight.w700,
                          onPressed:
                              () => widget.controller.applyAgentPatch(
                                pendingStickyPatch,
                              ),
                        ),
                        _buildStickyPatchActionButton(
                          buttonKey: const Key('co_producer_sticky_reject_btn'),
                          label: 'Reject',
                          color: studioTheme.secondaryText,
                          weight: FontWeight.w600,
                          onPressed:
                              () => widget.controller.rejectAgentPatch(
                                pendingStickyPatch,
                              ),
                        ),
                      ],
                    ),
                  ),
                ],
                const SizedBox(height: 8.0),
                Row(
                  children: <Widget>[
                    Expanded(
                      child: SizedBox(
                        height: 36.0,
                        child: StudioTextInputRegion(
                          child: TextField(
                            key: AppConstants.coProducerPromptFieldKey,
                            controller: _promptController,
                            selectionControls: EmptyTextSelectionControls(),
                            style: TextStyle(
                              fontSize: 12.5,
                              color: studioTheme.primaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                            decoration: InputDecoration(
                              hintText: 'Prompt...',
                              hintStyle: TextStyle(
                                fontSize: 12.0,
                                color: studioTheme.mutedText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                              isDense: true,
                              filled: true,
                              fillColor: studioTheme.card,
                              contentPadding: const EdgeInsets.symmetric(
                                horizontal: 10.0,
                                vertical: 9.0,
                              ),
                              border: OutlineInputBorder(
                                borderRadius: BorderRadius.circular(5.0),
                                borderSide: BorderSide.none,
                              ),
                              enabledBorder: OutlineInputBorder(
                                borderRadius: BorderRadius.circular(5.0),
                                borderSide: BorderSide.none,
                              ),
                              focusedBorder: OutlineInputBorder(
                                borderRadius: BorderRadius.circular(5.0),
                                borderSide: BorderSide(
                                  color: activeCyan.withValues(alpha: 0.55),
                                  width: 0.8,
                                ),
                              ),
                            ),
                            onSubmitted: (String val) {
                              final prompt = val.trim();
                              if (prompt.isNotEmpty &&
                                  !widget.controller.agentBusy) {
                                _promptController.clear();
                                widget.controller.runCoProducerAgent(prompt);
                                setState(() {});
                              }
                            },
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 8.0),
                    if (widget.controller.agentBusy) ...<Widget>[
                      TextButton(
                        key: const Key('agent_stop_turn_button'),
                        style: TextButton.styleFrom(
                          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          visualDensity: VisualDensity.compact,
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                        ),
                        onPressed: () {
                          unawaited(
                            widget.controller.cancelActiveAgentTurnWithServer(),
                          );
                          setState(() {});
                        },
                        child: Text(
                          'Stop',
                          style: TextStyle(
                            fontSize: 11.5,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            color: activeRose,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                      const SizedBox(width: 4.0),
                    ],
                    Tooltip(
                      message: 'Send Prompt',
                      child: MouseRegion(
                        cursor: SystemMouseCursors.click,
                        child: Material(
                          color: Colors.transparent,
                          child: InkWell(
                            key: AppConstants.coProducerSendButtonKey,
                            onTap:
                                widget.controller.agentBusy
                                    ? null
                                    : () {
                                      final prompt =
                                          _promptController.text.trim();
                                      if (prompt.isEmpty) return;
                                      _promptController.clear();
                                      widget.controller.runCoProducerAgent(
                                        prompt,
                                      );
                                    },
                            borderRadius: BorderRadius.circular(5.0),
                            child: Container(
                              height: 36.0,
                              width: 38.0,
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color: activeCyan,
                                borderRadius: BorderRadius.circular(5.0),
                                border: Border.all(
                                  color: activeCyan,
                                  width: 0.8,
                                ),
                              ),
                              child: TonaSvgIcon(
                                TonaIcon.send,
                                size: 15.0,
                                color:
                                    isLightMode
                                        ? Colors.white
                                        : AppConstants.workbenchBackground,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  static String _taskModePillLabel(AgentTaskMode mode) => switch (mode) {
    AgentTaskMode.compose => 'Compose',
    AgentTaskMode.mixMaster => 'Mix',
    AgentTaskMode.fixErrors => 'Fix',
    AgentTaskMode.soundDesign => 'Sound',
    AgentTaskMode.arrange => 'Arrange',
  };

  Widget _buildTaskModeSelector({
    required StudioThemeData studioTheme,
    required Color activeCyan,
  }) {
    final current = widget.controller.agentTaskMode;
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
                onTap: () {
                  widget.controller.setAgentTaskMode(orderedModes[i]);
                  setState(() {});
                },
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  height: 22.0,
                  padding: const EdgeInsets.symmetric(horizontal: 7.0),
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color:
                        current == orderedModes[i]
                            ? activeCyan.withValues(alpha: 0.16)
                            : studioTheme.card,
                    borderRadius: BorderRadius.circular(5.0),
                    border:
                        current == orderedModes[i]
                            ? Border.all(
                              color: activeCyan.withValues(alpha: 0.72),
                              width: 0.8,
                            )
                            : null,
                  ),
                  child: Text(
                    _taskModePillLabel(orderedModes[i]),
                    style: _coProducerMonoStyle(
                      current == orderedModes[i]
                          ? activeCyan
                          : studioTheme.secondaryText,
                      fontWeight:
                          current == orderedModes[i]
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

  Widget _buildStreamingDraftCard({
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
    required Color activeAmber,
  }) {
    final ai = widget.controller.aiChat;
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
                _taskModePillLabel(ai.streamingMode),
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
            ai.streamingReplyText.isEmpty
                ? 'Thinking...'
                : ai.streamingReplyText,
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
