import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show LogicalKeyboardKey;

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../../core/widgets/tona_loading_animation.dart';
import '../preferences/theme_manager.dart';
import 'ai_diff_card.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

/// Pre-scoped selection target context for the inline `@agent` copilot (`M7.5`).
@immutable
class InlineAgentSelectionScope {
  const InlineAgentSelectionScope({
    this.startLine,
    this.endLine,
    this.selectedText,
    this.trackId,
    this.sectionName,
    this.clipId,
    this.deviceCardId,
    this.contextDescription,
  });

  final int? startLine;
  final int? endLine;
  final String? selectedText;
  final String? trackId;
  final String? sectionName;
  final String? clipId;
  final String? deviceCardId;
  final String? contextDescription;

  /// Human-readable summary badge string describing the scoped target.
  String get summaryLabel {
    if (contextDescription != null && contextDescription!.isNotEmpty) {
      return contextDescription!;
    }
    final parts = <String>[];
    if (trackId != null && trackId!.isNotEmpty) {
      parts.add('track "$trackId"');
    }
    if (sectionName != null && sectionName!.isNotEmpty) {
      parts.add(sectionName!.startsWith('#') ? sectionName! : '#$sectionName');
    }
    if (startLine != null && endLine != null) {
      if (startLine == endLine) {
        parts.add('ln $startLine');
      } else {
        parts.add('ln $startLine-$endLine');
      }
    }
    if (clipId != null && clipId!.isNotEmpty) {
      parts.add('clip "$clipId"');
    }
    if (deviceCardId != null && deviceCardId!.isNotEmpty) {
      parts.add('device "$deviceCardId"');
    }
    return parts.isNotEmpty ? parts.join(' · ') : 'active selection';
  }

  /// Formats [userPrompt] prefixed with the structured context scope.
  String formatPromptWithScope(String userPrompt) {
    final cleanPrompt = userPrompt.trim();
    if (cleanPrompt.isEmpty) return cleanPrompt;
    final scopeDesc = summaryLabel;
    final snippetContext =
        (selectedText != null &&
                selectedText!.trim().isNotEmpty &&
                selectedText!.length <= 300)
            ? '\nContext code:\n```tona\n${selectedText!.trim()}\n```'
            : '';
    return '@agent [Scope: $scopeDesc] $cleanPrompt$snippetContext';
  }
}

/// Compact inline prompt modal pre-scoped to selection on `Cmd/Ctrl+I` (`M7.5`).
class InlineAgentPromptModal extends StatefulWidget {
  const InlineAgentPromptModal({
    required this.controller,
    this.scope = const InlineAgentSelectionScope(),
    this.initialPrompt = '',
    this.initialStagedPatch,
    this.initialStatusMessage,
    this.initialIsError = false,
    super.key,
  });

  final TonaStudioController controller;
  final InlineAgentSelectionScope scope;
  final String initialPrompt;
  final ProposedAgentPatch? initialStagedPatch;
  final String? initialStatusMessage;
  final bool initialIsError;

  /// Displays the compact inline agent prompt modal as a dialog.
  static Future<ProposedAgentPatch?> show({
    required BuildContext context,
    required TonaStudioController controller,
    InlineAgentSelectionScope scope = const InlineAgentSelectionScope(),
    String initialPrompt = '',
    ProposedAgentPatch? initialStagedPatch,
  }) {
    final scoped = StudioThemeScope.maybeOf(context);
    return showDialog<ProposedAgentPatch>(
      context: context,
      barrierDismissible: true,
      barrierColor: Colors.black54,
      builder: (BuildContext ctx) {
        final modal = InlineAgentPromptModal(
          controller: controller,
          scope: scope,
          initialPrompt: initialPrompt,
          initialStagedPatch: initialStagedPatch,
        );
        return scoped != null
            ? StudioThemeScope(
              theme: scoped.theme,
              themeManager: scoped.themeManager,
              child: modal,
            )
            : modal;
      },
    );
  }

  @override
  State<InlineAgentPromptModal> createState() => _InlineAgentPromptModalState();
}

class _InlineAgentPromptModalState extends State<InlineAgentPromptModal> {
  late final TextEditingController _inputController;
  final FocusNode _inputFocusNode = FocusNode();
  bool _isBusy = false;
  String? _statusMessage;
  bool _isErrorMessage = false;
  ProposedAgentPatch? _stagedPatch;

  @override
  void initState() {
    super.initState();
    _inputController = TextEditingController(text: widget.initialPrompt);
    _stagedPatch =
        widget.initialStagedPatch ??
        (!widget.initialIsError &&
                widget.initialStatusMessage == null &&
                widget.controller.stagedAgentPatches.isNotEmpty
            ? widget.controller.stagedAgentPatches.last
            : null);
    if (widget.initialStatusMessage != null) {
      _statusMessage = widget.initialStatusMessage;
      _isErrorMessage =
          widget.initialIsError ||
          widget.initialStatusMessage!.toLowerCase().contains('error');
    } else if (_stagedPatch != null && _stagedPatch!.explanation.isNotEmpty) {
      _statusMessage = _stagedPatch!.explanation;
      _isErrorMessage = widget.initialIsError;
    } else {
      _isErrorMessage = widget.initialIsError;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        _inputFocusNode.requestFocus();
      }
    });
  }

  @override
  void didUpdateWidget(covariant InlineAgentPromptModal oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialPrompt != widget.initialPrompt) {
      _inputController.text = widget.initialPrompt;
    }
    if (oldWidget.initialStagedPatch != widget.initialStagedPatch) {
      _stagedPatch = widget.initialStagedPatch;
    }
    if (oldWidget.initialStatusMessage != widget.initialStatusMessage ||
        oldWidget.initialIsError != widget.initialIsError) {
      _statusMessage = widget.initialStatusMessage;
      _isErrorMessage =
          widget.initialIsError ||
          (widget.initialStatusMessage != null &&
              widget.initialStatusMessage!.toLowerCase().contains('error'));
    }
  }

  @override
  void dispose() {
    _inputController.dispose();
    _inputFocusNode.dispose();
    super.dispose();
  }

  Future<void> _handleSubmit() async {
    final text = _inputController.text.trim();
    if (text.isEmpty || _isBusy) return;

    setState(() {
      _isBusy = true;
      _statusMessage = 'Co-Producer is reasoning about scoped pattern...';
      _isErrorMessage = false;
      _stagedPatch = null;
    });

    final scopedPrompt = widget.scope.formatPromptWithScope(text);
    final clipIdCandidate = widget.scope.clipId;
    final contextClip =
        (clipIdCandidate != null && int.tryParse(clipIdCandidate) != null)
            ? ClipId(int.parse(clipIdCandidate))
            : null;

    final result = await widget.controller.submitAgentPromptVerified(
      scopedPrompt,
      mode: AgentTaskMode.compose,
      contextClipId: contextClip,
    );

    if (!mounted) return;

    setState(() {
      _isBusy = false;
      if (result.isError) {
        _isErrorMessage = true;
        _statusMessage = result.diagnosticError ?? 'Agent returned an error.';
      } else if (result.proposedPatches.isNotEmpty) {
        _stagedPatch = result.proposedPatches.first;
        widget.controller.stageAgentPatch(_stagedPatch!);
        _statusMessage =
            _stagedPatch!.explanation.isNotEmpty
                ? _stagedPatch!.explanation
                : 'Verified patch generated.';
      } else if (result.turn.proposedCode != null &&
          result.turn.proposedCode!.trim().isNotEmpty) {
        final code = result.turn.proposedCode!;
        final diff =
            code.startsWith('---')
                ? code
                : buildUnifiedDiff(
                  path:
                      widget.controller.activeTrackFile.isNotEmpty
                          ? widget.controller.activeTrackFile
                          : 'main.tona',
                  original: widget.controller.activeFileSourceCode,
                  formatted: code,
                );
        _stagedPatch = ProposedAgentPatch(
          path:
              widget.controller.activeTrackFile.isNotEmpty
                  ? widget.controller.activeTrackFile
                  : 'main.tona',
          baseRev: widget.controller.revision,
          startLine: widget.scope.startLine ?? 1,
          endLine: widget.scope.endLine ?? (1 + '\n'.allMatches(code).length),
          explanation:
              result.turn.reply.isNotEmpty
                  ? result.turn.reply
                  : 'In-place pattern edit',
          originalSource: widget.controller.activeFileSourceCode,
          formattedSource: code,
          unifiedDiff: diff,
        );
        widget.controller.stageAgentPatch(_stagedPatch!);
        _statusMessage = _stagedPatch!.explanation;
      } else {
        _statusMessage =
            result.turn.reply.isNotEmpty
                ? result.turn.reply
                : 'Agent finished with no patch proposed.';
      }
    });
  }

  void _handleApply() {
    if (_stagedPatch == null) return;
    widget.controller.applyAgentPatch(_stagedPatch!);
    setState(() {});
    if (Navigator.of(context).canPop()) {
      Navigator.of(context).pop(_stagedPatch);
    }
  }

  void _handleAudition() {
    if (_stagedPatch == null) return;
    widget.controller.auditionAgentPatch(_stagedPatch!);
    setState(() {});
  }

  void _resetPromptAndState() {
    if (_isBusy) return;
    setState(() {
      _inputController.clear();
      _statusMessage = null;
      _isErrorMessage = false;
      _stagedPatch = null;
    });
  }

  bool _isLightInlineAgentTheme(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  StudioThemeData _resolveInlineAgentTheme(
    BuildContext context,
    TonaStudioController controller,
  ) {
    final controllerTheme = controller.themeManager.theme;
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
    if (!_isLightInlineAgentTheme(controllerTheme) &&
        scopedTheme != null &&
        (_isLightInlineAgentTheme(scopedTheme) ||
            scopedTheme.mode != controllerTheme.mode)) {
      return scopedTheme;
    }
    if (scopeMgrTheme != null && _isLightInlineAgentTheme(scopeMgrTheme)) {
      return scopeMgrTheme;
    }
    return controllerTheme;
  }

  @override
  Widget build(BuildContext context) {
    final isShort = MediaQuery.sizeOf(context).height < 520.0;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _resolveInlineAgentTheme(
          context,
          widget.controller,
        );
        final isLightMode = _isLightInlineAgentTheme(studioTheme);
        final effectiveLavender =
            isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
        void dismissInlineAgentModal() {
          Navigator.maybeOf(context)?.maybePop();
        }

        return StudioThemeScope(
          theme: studioTheme,
          themeManager:
              StudioThemeScope.maybeOf(context)?.themeManager ??
              widget.controller.themeManager,
          child: CallbackShortcuts(
            bindings: <ShortcutActivator, VoidCallback>{
              const SingleActivator(LogicalKeyboardKey.escape):
                  dismissInlineAgentModal,
            },
            child: Actions(
              actions: <Type, Action<Intent>>{
                DismissIntent: CallbackAction<DismissIntent>(
                  onInvoke: (_) {
                    dismissInlineAgentModal();
                    return null;
                  },
                ),
              },
              child: FocusTraversalGroup(
                policy: WidgetOrderTraversalPolicy(),
                child: Dialog(
                  key: const Key('inline_agent_prompt_modal'),
                  backgroundColor: studioTheme.surface,
                  surfaceTintColor: Colors.transparent,
                  clipBehavior: Clip.antiAlias,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(10.0),
                    side: BorderSide(color: effectiveLavender, width: 0.8),
                  ),
                  insetPadding: EdgeInsets.symmetric(
                    horizontal: 14.0,
                    vertical: isShort ? 6.0 : 20.0,
                  ),
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 620.0),
                    child: Container(
                      key: const Key('inline_agent_prompt_modal_card'),
                      decoration: BoxDecoration(
                        color: Colors.transparent,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: Colors.transparent,
                          width: 0.8,
                        ),
                      ),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          _buildHeader(studioTheme),
                          _buildScopeBadge(studioTheme),
                          _buildInputField(studioTheme),
                          if (_isBusy ||
                              _isErrorMessage ||
                              (_statusMessage != null && _stagedPatch == null))
                            _buildStatusBanner(studioTheme),
                          if (_stagedPatch != null)
                            _buildStagedPatchPreview(studioTheme),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildHeader(StudioThemeData studioTheme) {
    final isLightMode = _isLightInlineAgentTheme(studioTheme);
    final effectiveLavender =
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
    return Container(
      key: const Key('inline_agent_header_container'),
      padding: const EdgeInsets.symmetric(horizontal: 14.0, vertical: 10.0),
      decoration: BoxDecoration(
        color: studioTheme.card,
        borderRadius: const BorderRadius.vertical(top: Radius.circular(5.0)),
        border: Border(
          bottom: BorderSide(color: studioTheme.divider, width: 0.8),
        ),
      ),
      child: Row(
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: _resetPromptAndState,
            child: Container(
              key: const Key('inline_agent_header_icon_badge'),
              width: 24.0,
              height: 24.0,
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: TonaSvgIcon(
                TonaIcon.sparkles,
                size: 14.0,
                color: effectiveLavender,
              ),
            ),
          ),
          const SizedBox(width: 8.0),
          Expanded(
            child: Align(
              alignment: Alignment.centerLeft,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: _resetPromptAndState,
                child: Container(
                  key: const Key('inline_agent_header_title_badge'),
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 8.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      'Edit with AI',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 11.5,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: studioTheme.primaryText,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 8.0),
          Tooltip(
            message: 'Close (Esc)',
            child: InkWell(
              key: const Key('inline_agent_close_button'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: () => Navigator.maybeOf(context)?.maybePop(),
              child: Container(
                width: 28.0,
                height: 28.0,
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  color: studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: studioTheme.divider, width: 0.8),
                ),
                child: TonaSvgIcon(
                  TonaIcon.close,
                  size: 14.0,
                  color: studioTheme.secondaryText,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildScopeBadge(StudioThemeData studioTheme) {
    final label = widget.scope.summaryLabel;
    final isLightMode = _isLightInlineAgentTheme(studioTheme);
    final effectiveLavender =
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
    return Padding(
      padding: const EdgeInsets.fromLTRB(14.0, 10.0, 14.0, 4.0),
      child: Align(
        alignment: Alignment.centerLeft,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: _resetPromptAndState,
          child: Container(
            key: const Key('inline_agent_scope_badge'),
            height: 26.0,
            padding: const EdgeInsets.symmetric(horizontal: 10.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.sparkles,
                    size: 13.0,
                    color: effectiveLavender,
                  ),
                  const SizedBox(width: 6.0),
                  Flexible(
                    child: Text(
                      'Scope: $label',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 11.0,
                        height: 1.0,
                        fontWeight: FontWeight.w600,
                        color: effectiveLavender,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildInputField(StudioThemeData studioTheme) {
    final isLightMode = _isLightInlineAgentTheme(studioTheme);
    final effectiveLavender =
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
    final submitFg = isLightMode ? Colors.white : const Color(0xFF0B0E14);
    return Padding(
      padding: const EdgeInsets.fromLTRB(14.0, 8.0, 14.0, 12.0),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: <Widget>[
          Expanded(
            child: SizedBox(
              height: 36.0,
              child: StudioTextInputRegion(
                child: TextField(
                  key: const Key('inline_agent_prompt_input'),
                  controller: _inputController,
                  focusNode: _inputFocusNode,
                  enabled: !_isBusy,
                  selectionControls: EmptyTextSelectionControls(),
                  style: TextStyle(
                    fontSize: 12.5,
                    color: studioTheme.primaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                  decoration: InputDecoration(
                    hintText:
                        'Describe edit (e.g. "add offbeat ghost notes")...',
                    hintStyle: TextStyle(
                      fontSize: 12.0,
                      color: studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                    isDense: true,
                    filled: true,
                    fillColor: studioTheme.background,
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 12.0,
                      vertical: 8.5,
                    ),
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(5.0),
                      borderSide: BorderSide(
                        color: studioTheme.divider,
                        width: 0.8,
                      ),
                    ),
                    enabledBorder: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(5.0),
                      borderSide: BorderSide(
                        color: studioTheme.divider,
                        width: 0.8,
                      ),
                    ),
                    focusedBorder: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(5.0),
                      borderSide: BorderSide(
                        color: effectiveLavender,
                        width: 0.8,
                      ),
                    ),
                  ),
                  onSubmitted: (_) => _handleSubmit(),
                ),
              ),
            ),
          ),
          const SizedBox(width: 8.0),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: _resetPromptAndState,
            child: ElevatedButton.icon(
              key: const Key('inline_agent_submit_button'),
              onPressed: _isBusy ? null : _handleSubmit,
              icon:
                  _isBusy
                      ? const TonaLoadingAnimation(compact: true, size: 14.0)
                      : TonaSvgIcon(
                        TonaIcon.sparkles,
                        size: 13.0,
                        color: submitFg,
                      ),
              label: Text(
                _isBusy ? 'Generating...' : '@agent',
                style: TextStyle(
                  fontSize: 11.5,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: submitFg,
                ),
              ),
              style: ElevatedButton.styleFrom(
                backgroundColor: effectiveLavender,
                foregroundColor: submitFg,
                minimumSize: const Size(0, 36.0),
                fixedSize: const Size.fromHeight(36.0),
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                visualDensity: VisualDensity.compact,
                padding: const EdgeInsets.symmetric(horizontal: 12.0),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(5.0),
                  side: BorderSide(color: effectiveLavender, width: 0.8),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildStatusBanner(StudioThemeData studioTheme) {
    final isErr = _isErrorMessage;
    final isLightMode = _isLightInlineAgentTheme(studioTheme);
    final effectiveError =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;
    void dismissStatus() {
      setState(() {
        _statusMessage = null;
        _isErrorMessage = false;
      });
    }

    return Align(
      alignment: Alignment.centerLeft,
      child: TonaZeroLatencyTap(
        behavior: HitTestBehavior.opaque,
        onTap: _isBusy ? null : dismissStatus,
        onDoubleTap: _isBusy ? null : dismissStatus,
        child: Container(
          key: const Key('inline_agent_status_message'),
          margin: const EdgeInsets.fromLTRB(14.0, 0.0, 14.0, 10.0),
          padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 7.0),
          decoration: BoxDecoration(
            color:
                isErr
                    ? effectiveError.withValues(alpha: 0.15)
                    : Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: isErr ? effectiveError : Colors.transparent,
              width: 0.8,
            ),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              _statusMessage ?? '',
              style: TextStyle(
                fontSize: 11.0,
                height: 1.0,
                fontFamily: AppConstants.monoFontFamily,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: isErr ? effectiveError : studioTheme.secondaryText,
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildStagedPatchPreview(StudioThemeData studioTheme) {
    final patch = _stagedPatch!;
    final isAuditioning = widget.controller.isAuditioningPatch(patch.patchId);
    final isLightMode = _isLightInlineAgentTheme(studioTheme);
    final effectiveCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final effectiveAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final applyFg = isLightMode ? Colors.white : const Color(0xFF0B0E14);

    return Flexible(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14.0, 0.0, 14.0, 12.0),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Flexible(
              child: ProposedAgentDiffCard(
                patch: patch,
                controller: widget.controller,
                compact: true,
                showActions: false,
              ),
            ),
            const SizedBox(height: 8.0),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: <Widget>[
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () {
                    if (widget.controller.isAuditioningPatch(patch.patchId)) {
                      widget.controller.auditionAgentPatch(patch);
                      setState(() {});
                    }
                  },
                  child: OutlinedButton.icon(
                    key: const Key('inline_agent_audition_button'),
                    onPressed: _handleAudition,
                    icon: TonaSvgIcon(
                      isAuditioning ? TonaIcon.pause : TonaIcon.headphones,
                      size: 13.0,
                      color:
                          isAuditioning
                              ? effectiveAmber
                              : studioTheme.secondaryText,
                    ),
                    label: Text(
                      isAuditioning ? 'Auditioning (Return)' : 'Audition',
                      style: TextStyle(
                        fontSize: 11.0,
                        height: 1.0,
                        fontWeight: FontWeight.w600,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color:
                            isAuditioning
                                ? effectiveAmber
                                : studioTheme.primaryText,
                      ),
                    ),
                    style: OutlinedButton.styleFrom(
                      backgroundColor: studioTheme.interactiveSurface,
                      foregroundColor:
                          isAuditioning
                              ? effectiveAmber
                              : studioTheme.primaryText,
                      minimumSize: const Size(0, 32.0),
                      fixedSize: const Size.fromHeight(32.0),
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      visualDensity: VisualDensity.compact,
                      padding: const EdgeInsets.symmetric(horizontal: 10.0),
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      side: BorderSide(
                        color:
                            isAuditioning
                                ? effectiveAmber
                                : studioTheme.divider,
                        width: 0.8,
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 8.0),
                ElevatedButton.icon(
                  key: const Key('inline_agent_apply_button'),
                  onPressed: _handleApply,
                  icon: TonaSvgIcon(
                    TonaIcon.checkCircle,
                    size: 13.0,
                    color: applyFg,
                  ),
                  label: Text(
                    'Apply Edit In-Place',
                    style: TextStyle(
                      fontSize: 11.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: applyFg,
                    ),
                  ),
                  style: ElevatedButton.styleFrom(
                    backgroundColor: effectiveCyan,
                    foregroundColor: applyFg,
                    minimumSize: const Size(0, 32.0),
                    fixedSize: const Size.fromHeight(32.0),
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 12.0),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(5.0),
                      side: BorderSide(color: effectiveCyan, width: 0.8),
                    ),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

/// Extension on [TonaStudioController] providing M7.5 contextual inline selection prompt dispatch.
extension TonaInlineAgentEditExt on TonaStudioController {
  Future<ProposedAgentPatch?> requestInlineAgentEdit({
    required String prompt,
    required int startLine,
    required int endLine,
    required String selectedCode,
    String? trackId,
    String? sectionId,
    String? filePath,
    Future<Map<String, dynamic>> Function(Map<String, dynamic> request)?
    transportOverride,
  }) async {
    final path =
        filePath ??
        (activeTrackFile.isNotEmpty ? activeTrackFile : 'main.tona');
    final rev = revision;
    final track = trackId ?? (selectedInstrumentId ?? 'main');
    final section =
        sectionId ??
        (lens.sections.isNotEmpty ? lens.sections.first.name : '#intro');

    final agentPrefs = preferencesViewModel.preferences.agent;
    final endpointUrl = agentPrefs.endpointUrl.trim();
    final modelName = agentPrefs.modelName.trim();
    final request = <String, dynamic>{
      'cmd': 'run_co_producer_agent',
      'prompt': prompt,
      'mode': 'compose',
      'inline_edit': true,
      'file_path': path,
      'base_rev': rev,
      'start_line': startLine,
      'end_line': endLine,
      'track_id': track,
      'section_id': section,
      'selected_code': selectedCode,
      'user_instruction': prompt,
      if (endpointUrl.isNotEmpty) 'endpoint_url': endpointUrl,
      if (modelName.isNotEmpty) 'model': modelName,
    };

    final Map<String, dynamic> resp;
    if (transportOverride != null) {
      resp = await transportOverride(request);
    } else if (bridge.isNativeFfiBound) {
      resp = await bridge.executeNativeCommandAsync(request);
    } else {
      resp = await bridge.executeCommand(request);
    }

    if (resp['is_error'] == true || resp['status'] == 'error') {
      final msg =
          (resp['error'] as String?) ??
          (resp['message'] as String?) ??
          'Inline edit failed';
      throw Exception(msg);
    }

    ProposedAgentPatch? patch;
    if (resp['proposed_patch'] is Map<String, dynamic>) {
      patch = ProposedAgentPatch.fromJson(
        resp['proposed_patch'] as Map<String, dynamic>,
      );
    } else if (resp['proposed_patches'] is List &&
        (resp['proposed_patches'] as List).isNotEmpty) {
      patch = ProposedAgentPatch.fromJson(
        (resp['proposed_patches'] as List).first as Map<String, dynamic>,
      );
    } else {
      final codeCandidate =
          (resp['proposed_code'] as String?) ?? (resp['code'] as String?);
      if (codeCandidate != null && codeCandidate.isNotEmpty) {
        final orig = activeFileSourceCode;
        patch = ProposedAgentPatch(
          path: path,
          baseRev: rev,
          startLine: startLine,
          endLine: endLine,
          explanation: (resp['agent_reply'] as String?) ?? prompt,
          originalSource: orig,
          formattedSource: codeCandidate,
          unifiedDiff:
              codeCandidate.startsWith('---')
                  ? codeCandidate
                  : buildUnifiedDiff(
                    path: path,
                    original: orig,
                    formatted: codeCandidate,
                    startLineHint: startLine,
                    endLineHint: endLine,
                  ),
        );
      }
    }

    if (patch != null) {
      stageAgentPatch(patch);
    }
    return patch;
  }
}
