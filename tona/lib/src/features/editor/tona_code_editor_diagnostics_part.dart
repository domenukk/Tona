part of 'tona_code_editor_panel.dart';

extension _TonaCodeEditorDiagnosticsAndCommentsExt
    on _TonaCodeEditorPanelState {
  Widget _buildCodeCommentThreadPopover(ReviewCommentThread thread) {
    final hasMappedUi =
        thread.elementKind != null && thread.elementKind != 'code_line';
    final studioTheme = _resolveCodeEditorTheme(context, widget.controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    return Container(
      key: Key('review_comment_popover_${thread.id}'),
      padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 6.0),
      decoration: BoxDecoration(
        color: studioTheme.surface,
        border: Border(bottom: BorderSide(color: activeAmber, width: 0.8)),
      ),
      child: Row(
        key: Key('editor_comment_popover_line_${thread.line}'),
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                () => widget.controller.resolveReviewComment(thread.id),
            child: Container(
              key: Key('editor_comment_location_badge_${thread.id}'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 4.0),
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
                      TonaIcon.chatBubble,
                      size: 12.0,
                      color: activeAmber,
                    ),
                    const SizedBox(width: 6.0),
                    Text(
                      '${thread.filePath ?? widget.controller.activeTrackFile}:${thread.line}',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.5,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color: activeAmber,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
          if (hasMappedUi) ...<Widget>[
            const SizedBox(width: 6.0),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap:
                  () => widget.controller.resolveReviewComment(thread.id),
              child: Container(
                key: Key('editor_comment_mapped_ui_badge_${thread.id}'),
                height: 18.0,
                padding: const EdgeInsets.symmetric(horizontal: 4.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    '${formatCommentElementKindLabel(thread.elementKind!)} · ${thread.elementId}',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      color: studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ],
          const SizedBox(width: 8.0),
          Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: <Widget>[
                  for (final msg in thread.messages)
                    Padding(
                      padding: const EdgeInsets.only(right: 10.0),
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap:
                            () => widget.controller.resolveReviewComment(
                              thread.id,
                            ),
                        child: Container(
                          key: Key(
                            'editor_comment_message_badge_${thread.id}_${msg.id}',
                          ),
                          height: 18.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: Colors.transparent,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              '${msg.authorName}: ${msg.contentMarkdown}',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                color: studioTheme.primaryText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
          InkWell(
            key: Key('editor_comment_open_dialog_btn_${thread.id}'),
            onTap:
                () => showInlineElementCommentDialog(
                  context,
                  controller: widget.controller,
                  elementKind: thread.elementKind ?? 'code_line',
                  elementId:
                      thread.elementId ??
                      '${thread.filePath ?? widget.controller.activeTrackFile}:${thread.line ?? 1}',
                  trackId: thread.trackId,
                  deviceId: thread.deviceId,
                  barBeat: thread.barBeat,
                  explicitLine: thread.line,
                ),
            child: Container(
              key: Key('reply_comment_button_${thread.id}'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: activeAmber.withValues(alpha: 0.18),
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color: activeAmber.withValues(alpha: 0.65),
                  width: 0.8,
                ),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Reply',
                  style: TextStyle(
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: activeAmber,
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6.0),
          InkWell(
            key: Key('resolve_comment_button_${thread.id}'),
            onTap: () => widget.controller.resolveReviewComment(thread.id),
            child: Container(
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: activeTeal.withValues(alpha: 0.18),
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: activeTeal, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Resolve',
                  style: TextStyle(
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: activeTeal,
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  static String _formatCleanEditorDiagnostic(String raw) {
    var clean = raw.replaceAll('`', '').trim();
    clean = clean.replaceAll('RemovedSpelling: ', '');
    clean = clean.replaceAll('ProgressionLoopsInSection: ', '');
    clean = clean.replaceAll(' per SPEC.md Appendix B', '');
    final specIdx = clean.indexOf(' (SPEC.md');
    if (specIdx >= 0) {
      final closeParen = clean.indexOf(')', specIdx);
      if (closeParen > specIdx) {
        clean =
            '${clean.substring(0, specIdx)}${clean.substring(closeParen + 1)}'
                .trim();
      }
    }
    return clean;
  }

  static String _formatDiagnosticRowMessage(TonaDiagnostic diag) {
    final msg = _formatCleanEditorDiagnostic(diag.message);
    final sug = diag.suggestion?.trim() ?? '';
    if (sug.isEmpty || msg.contains("'$sug'") || msg.contains(sug)) {
      return msg;
    }
    return _formatCleanEditorDiagnostic('$msg · try $sug');
  }

  Widget _buildDiagnosticsStrip(List<TonaDiagnostic> diagnostics) {
    final first = diagnostics.first;
    final studioTheme = _resolveCodeEditorTheme(context, widget.controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final errColor =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;
    final warnColor =
        isLightMode ? const Color(0xFFB45309) : AppConstants.statusWarning;
    final diagColor = first.isError ? errColor : warnColor;
    final errorCount =
        diagnostics.where((TonaDiagnostic d) => d.isError).length;
    final warnCount = diagnostics.length - errorCount;
    final isExpanded = _problemsExpandedOverride ?? (diagnostics.length > 1);
    final countText =
        warnCount > 0 && errorCount > 0
            ? '${errorCount}E · ${warnCount}W'
            : (diagnostics.length == 1
                ? '1 Problem'
                : '${diagnostics.length} Problems');

    return Container(
      key: const Key('editor_diagnostics_strip_card'),
      color:
          isLightMode
              ? diagColor.withValues(alpha: 0.10)
              : const Color(0xFF221419),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: AppConstants.horizontalPadding,
              vertical: 5.0,
            ),
            child: Row(
              children: <Widget>[
                TonaSvgIcon(TonaIcon.warning, size: 14.0, color: diagColor),
                const SizedBox(width: 6.0),
                InkWell(
                  key: const Key('editor_problems_expand_toggle'),
                  onTap:
                      () => _rebuildEditor(
                        () => _problemsExpandedOverride = !isExpanded,
                      ),
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    key: const Key('editor_problems_count_badge'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 5.0),
                    decoration: BoxDecoration(
                      color: diagColor.withValues(alpha: 0.16),
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Text(
                          countText,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            color: diagColor,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                        const SizedBox(width: 3.0),
                        TonaSvgIcon(
                          isExpanded
                              ? TonaIcon.chevronDown
                              : TonaIcon.chevronUp,
                          size: 10.0,
                          color: diagColor,
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(width: 6.0),
                if (!(isExpanded && diagnostics.length > 1)) ...<Widget>[
                  InkWell(
                    onTap: () => _jumpToLineAndColumn(first.line, first.column),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      key: const Key('editor_diagnostic_location_badge'),
                      height: 18.0,
                      padding: const EdgeInsets.symmetric(horizontal: 4.0),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          'Ln ${first.line}:${first.column}',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            color: diagColor,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 6.0),
                  Expanded(
                    child: InkWell(
                      onTap:
                          () => _jumpToLineAndColumn(first.line, first.column),
                      child: Container(
                        key: const Key('editor_diagnostic_message_badge'),
                        height: 18.0,
                        alignment: Alignment.centerLeft,
                        padding: const EdgeInsets.symmetric(horizontal: 4.0),
                        child: Text(
                          _formatCleanEditorDiagnostic(first.message),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            color: studioTheme.primaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                ] else
                  Expanded(
                    child: Text(
                      'Click an issue to jump to its line',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        color: studioTheme.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
              ],
            ),
          ),
          if (isExpanded && diagnostics.length > 1)
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 112.0),
              child: ListView.builder(
                key: const Key('editor_problems_list'),
                shrinkWrap: true,
                padding: const EdgeInsets.only(bottom: 4.0),
                itemCount: diagnostics.length,
                itemBuilder: (BuildContext context, int idx) {
                  final diag = diagnostics[idx];
                  final rowColor = diag.isError ? errColor : warnColor;
                  return TonaZeroLatencyTap.ink(
                    gestureKey: Key('editor_problem_row_$idx'),
                    onTap: () => _jumpToLineAndColumn(diag.line, diag.column),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: AppConstants.horizontalPadding,
                        vertical: 3.0,
                      ),
                      child: Row(
                        children: <Widget>[
                          TonaSvgIcon(
                            TonaIcon.circle,
                            size: 5.5,
                            color: rowColor,
                          ),
                          const SizedBox(width: 6.0),
                          Text(
                            'Ln ${diag.line}:${diag.column}',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              fontWeight: FontWeight.w700,
                              color: rowColor,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                          const SizedBox(width: 8.0),
                          Expanded(
                            child: Text(
                              _formatDiagnosticRowMessage(diag),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                color: studioTheme.primaryText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  );
                },
              ),
            ),
        ],
      ),
    );
  }
}

/// Horizontal 1-tap Touch Autocomplete Bar powered by Rust's `get_touch_completions`.
class TouchAutocompleteBar extends StatelessWidget {
  const TouchAutocompleteBar({
    required this.controller,
    this.onCloseCompact,
    this.onApplyCompletion,
    super.key,
  });

  final TonaStudioController controller;
  final VoidCallback? onCloseCompact;
  final ValueChanged<TouchCompletionItem>? onApplyCompletion;

  static const List<TouchCompletionItem> _canonicalQuickInsertItems =
      <TouchCompletionItem>[
        TouchCompletionItem(label: '=', kind: 'operator', detail: '='),
        TouchCompletionItem(label: 'song', kind: 'keyword', detail: 'song'),
        TouchCompletionItem(label: 'mix', kind: 'keyword', detail: 'mix'),
      ];

  static const Set<String> _bannedAppendixBTokens = <String>{
    ':=',
    '|>',
    'track',
    'stage',
    '~>',
    'let',
    '>',
    'section',
    'synth',
    'effect',
    'mod',
    'const',
    'test',
    'assert',
    'loop',
    'jump',
    'play',
    'arg2',
    'arg3',
    'arg4',
    'arg_count',
    'in_signal',
    'signal_in',
    'param_mod_id',
  };

  static String _normalizeAlphaNumLower(String s) {
    final sb = StringBuffer();
    for (int i = 0; i < s.length; i++) {
      final cu = s.codeUnitAt(i);
      if (cu >= 0x41 && cu <= 0x5A) {
        sb.writeCharCode(cu + 0x20);
      } else if ((cu >= 0x61 && cu <= 0x7A) || (cu >= 0x30 && cu <= 0x39)) {
        sb.writeCharCode(cu);
      }
    }
    return sb.toString();
  }

  static bool _isIdentChar(int cu) =>
      (cu >= 0x41 && cu <= 0x5A) ||
      (cu >= 0x61 && cu <= 0x7A) ||
      (cu >= 0x30 && cu <= 0x39) ||
      cu == 0x5F;

  static bool _isCursorInsideBracketPattern(String source, int cursorOffset) {
    if (source.isEmpty) return false;
    final clamped = cursorOffset.clamp(0, source.length);
    int depth = 0;
    bool inString = false;
    bool inLineComment = false;
    for (int i = 0; i < clamped; i++) {
      final cu = source.codeUnitAt(i);
      if (inLineComment) {
        if (cu == 0x0A) inLineComment = false;
        continue;
      }
      if (inString) {
        if (cu == 0x5C && i + 1 < clamped) {
          i++;
          continue;
        }
        if (cu == 0x22) inString = false;
        continue;
      }
      if (cu == 0x2F && i + 1 < clamped && source.codeUnitAt(i + 1) == 0x2F) {
        inLineComment = true;
        i++;
        continue;
      }
      if (cu == 0x22) {
        inString = true;
      } else if (cu == 0x5B) {
        depth++;
      } else if (cu == 0x5D && depth > 0) {
        depth--;
      }
    }
    return depth > 0;
  }

  static bool _containsIdentifierInSource(String source, String ident) {
    if (ident.isEmpty || source.isEmpty) return false;
    int pos = 0;
    while (pos <= source.length - ident.length) {
      final idx = source.indexOf(ident, pos);
      if (idx < 0) return false;
      final beforeOk = idx == 0 || !_isIdentChar(source.codeUnitAt(idx - 1));
      final afterIdx = idx + ident.length;
      final afterOk =
          afterIdx >= source.length ||
          !_isIdentChar(source.codeUnitAt(afterIdx));
      if (beforeOk && afterOk) return true;
      pos = idx + 1;
    }
    return false;
  }

  @override
  Widget build(BuildContext context) {
    final items = controller.completions
        .where(
          (TouchCompletionItem i) =>
              !_bannedAppendixBTokens.contains(i.label) &&
              !isHiddenEditorCompletionLabel(i.label),
        )
        .map(
          (TouchCompletionItem i) => TouchCompletionItem(
            label: i.label,
            kind: i.kind,
            detail: sanitizeEditorCompletionDetail(i.detail),
          ),
        )
        .toList(growable: false);
    final pascalNorms = <String>{
      for (final item in _canonicalQuickInsertItems)
        if (item.label.isNotEmpty &&
            item.label.codeUnitAt(0) >= 0x41 &&
            item.label.codeUnitAt(0) <= 0x5A)
          _normalizeAlphaNumLower(item.label),
      for (final item in items)
        if (item.label.isNotEmpty &&
            item.label.codeUnitAt(0) >= 0x41 &&
            item.label.codeUnitAt(0) <= 0x5A)
          _normalizeAlphaNumLower(item.label),
    };
    final activeInstIds =
        controller.lens.instruments
            .map((i) => i.instrumentId)
            .where(
              (id) => id.isNotEmpty && !_bannedAppendixBTokens.contains(id),
            )
            .toSet();
    final sourceCode = controller.activeFileSourceCode;
    bool isFilteredDuplicateOrStray(TouchCompletionItem item) {
      final lbl = item.label;
      if (lbl.isEmpty) return true;
      final c0 = lbl.codeUnitAt(0);
      if (c0 >= 0x61 &&
          c0 <= 0x7A &&
          lbl.contains('_') &&
          pascalNorms.contains(_normalizeAlphaNumLower(lbl))) {
        return true;
      }
      if ((item.kind == 'variable' || lbl == 'pops' || lbl == 'pop') &&
          !activeInstIds.contains(lbl) &&
          !_containsIdentifierInSource(sourceCode, lbl)) {
        return true;
      }
      return false;
    }

    final bool insideBracketPattern = _isCursorInsideBracketPattern(
      sourceCode,
      controller.cursorByteOffset,
    );
    final seenLabels = <String>{};
    final effectiveItems = <TouchCompletionItem>[
      if (!insideBracketPattern) ...<TouchCompletionItem>[
        for (final item in _canonicalQuickInsertItems)
          if (!_bannedAppendixBTokens.contains(item.label) &&
              seenLabels.add(item.label))
            item,
        for (final inst in controller.lens.instruments)
          if (inst.instrumentId.isNotEmpty &&
              !_bannedAppendixBTokens.contains(inst.instrumentId) &&
              !isHiddenEditorCompletionLabel(inst.instrumentId) &&
              seenLabels.add(inst.instrumentId))
            TouchCompletionItem(
              label: inst.instrumentId,
              kind: 'variable',
              detail: 'In-scope track ${inst.instrumentId}',
            ),
      ],
      for (final item in items)
        if (!isFilteredDuplicateOrStray(item) && seenLabels.add(item.label))
          item,
    ];
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.themeManager,
        scopedThemeMgr,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _resolveCodeEditorTheme(context, controller);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final isDesktopBar = MediaQuery.sizeOf(context).width >= 1024.0;
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scopedThemeMgr ?? controller.themeManager,
          child: TextFieldTapRegion(
            child: Container(
              key: AppConstants.touchAutocompleteBarKey,
              height: isDesktopBar ? 28.0 : AppConstants.autocompleteBarHeight,
              color: studioTheme.surface,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              child: Row(
                children: <Widget>[
                  if (onCloseCompact != null) ...<Widget>[
                    InkWell(
                      key: const Key('editor_completions_close_button'),
                      onTap: onCloseCompact,
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        width: 26.0,
                        height: 24.0,
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: studioTheme.card,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: TonaSvgIcon(
                          TonaIcon.sliders,
                          size: 13.0,
                          color: activeCyan,
                        ),
                      ),
                    ),
                    const SizedBox(width: 6.0),
                  ] else ...<Widget>[
                    Tooltip(
                      message: 'Touch Completions',
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap:
                            () => controller.refreshCompletions(
                              controller.cursorByteOffset,
                            ),
                        child: Container(
                          key: const Key('touch_autocomplete_bolt_badge'),
                          width: 24.0,
                          height: 24.0,
                          alignment: Alignment.center,
                          decoration: BoxDecoration(
                            color: Colors.transparent,
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                          child: TonaSvgIcon(
                            TonaIcon.bolt,
                            size: 13.0,
                            color: studioTheme.secondaryText,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 6.0),
                  ],
                  Expanded(
                    child: LayoutBuilder(
                      builder: (BuildContext context, BoxConstraints barBox) {
                        final maxW = barBox.maxWidth;
                        int visibleCount = effectiveItems.length;
                        if (maxW.isFinite && maxW >= 240.0) {
                          visibleCount = 0;
                          double usedW = 0.0;
                          for (final item in effectiveItems) {
                            final chipW =
                                item.label.length * 6.1 +
                                15.0 +
                                (visibleCount == 0 ? 0.0 : 4.0);
                            final minChipFloor = maxW < 520.0 ? 1 : 6;
                            if (visibleCount < minChipFloor ||
                                usedW + chipW <= maxW - 4.0) {
                              visibleCount++;
                              usedW += chipW;
                            } else {
                              break;
                            }
                          }
                        }
                        return SingleChildScrollView(
                          scrollDirection: Axis.horizontal,
                          child: Row(
                            children: <Widget>[
                              for (
                                int idx = 0;
                                idx < visibleCount;
                                idx++
                              ) ...<Widget>[
                                if (idx > 0) const SizedBox(width: 4.0),
                                _TouchCompletionChip(
                                  item: effectiveItems[idx],
                                  studioTheme: studioTheme,
                                  activeCyan: activeCyan,
                                  onApply: () {
                                    final chosen = effectiveItems[idx];
                                    if (onApplyCompletion != null) {
                                      onApplyCompletion!(chosen);
                                    } else {
                                      controller.applyCompletionItem(chosen);
                                    }
                                  },
                                ),
                              ],
                            ],
                          ),
                        );
                      },
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

extension _TonaCodeEditorPanelHelpersExt on _TonaCodeEditorPanelState {
  void _openInlineAgentPrompt() {
    final text = _textController.text;
    final selection = _textController.selection;
    int? startLine;
    int? endLine;
    String? selectedSnippet;
    if (selection.isValid && !selection.isCollapsed) {
      final selStart = math
          .min(selection.start, selection.end)
          .clamp(0, text.length);
      final selEnd = math
          .max(selection.start, selection.end)
          .clamp(0, text.length);
      selectedSnippet = text.substring(selStart, selEnd);
      startLine = 1 + '\n'.allMatches(text.substring(0, selStart)).length;
      endLine = 1 + '\n'.allMatches(text.substring(0, selEnd)).length;
    } else {
      final cursor =
          selection.isValid
              ? selection.baseOffset.clamp(0, text.length)
              : widget.controller.cursorByteOffset.clamp(0, text.length);
      if (cursor >= 0 && cursor <= text.length) {
        startLine = 1 + '\n'.allMatches(text.substring(0, cursor)).length;
        endLine = startLine;
      }
    }
    final notifySec = widget.controller.telemetryNotifier.value.activeSection;
    final activeSection =
        (notifySec != null && notifySec.isNotEmpty)
            ? notifySec
            : (widget.controller.telemetry.activeSection ?? 'intro');
    InlineAgentPromptModal.show(
      context: context,
      controller: widget.controller,
      scope: InlineAgentSelectionScope(
        startLine: startLine,
        endLine: endLine,
        selectedText: selectedSnippet,
        trackId: widget.controller.selectedInstrumentId,
        sectionName: activeSection,
      ),
    );
  }

  void _handleBrowserItemDropInCodeEditor(BrowserItem item) {
    final c = widget.controller;
    if (item.tab == BrowserTab.effects ||
        const <String>{
          'EQ',
          'Dynamics',
          'Space',
          'Color',
          'Effects',
        }.contains(item.category)) {
      final targetInst =
          c.selectedInstrumentId ??
          c.selectedArrangementTrackId ??
          (c.lens.instruments.isNotEmpty
              ? c.lens.instruments.first.instrumentId
              : '');
      final rawEffectModule =
          (item.moduleType != null && item.moduleType!.trim().isNotEmpty)
              ? item.moduleType!.trim()
              : item.name.replaceAll(' ', '');
      final resolvedTrackId =
          targetInst.isNotEmpty
              ? c.resolveTrackIdForDevice(targetInst)
              : const TrackId(0);
      final existingSlots =
          c.store.devicesSlice?.trackDevices
              .where((t) => t.trackId == resolvedTrackId)
              .firstOrNull
              ?.devices
              .length ??
          1;
      final beforeSource = c.sourceCode;
      if (targetInst.isNotEmpty) {
        c.insertEffect(instrumentId: targetInst, effectModule: rawEffectModule);
      }
      final afterInsertSource = c.sourceCode;
      c.postIntent(
        StudioIntentInsertDevice(
          trackId: resolvedTrackId,
          deviceType: rawEffectModule,
          slotIndex: existingSlots,
        ),
      );
      if (afterInsertSource != beforeSource &&
          c.sourceCode != afterInsertSource) {
        c.loadScript(afterInsertSource, quantized: false);
      }
    } else if (item.tab == BrowserTab.samples || item.samplePath != null) {
      final cleanSample = (item.samplePath ?? item.name).split('/').last;
      final safeVar = String.fromCharCodes(
        item.id.codeUnits.map(
          (int cu) =>
              (cu >= 48 && cu <= 57) ||
                      (cu >= 65 && cu <= 90) ||
                      (cu >= 97 && cu <= 122) ||
                      cu == 95
                  ? cu
                  : 95,
        ),
      );
      var candidate = safeVar;
      var suffix = 2;
      while (c.arrangementTrackStrips.any(
            (s) => s.trackId == candidate || s.name == candidate,
          ) ||
          c.lens.instruments.any((i) => i.instrumentId == candidate) ||
          c.sampleChops.any((s) => s.instrumentId == candidate)) {
        candidate = '${safeVar}_$suffix';
        suffix++;
      }
      c.spawnSampleChopInstrument(varName: candidate, samplePath: cleanSample);
      c.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
    } else if (item.tab == BrowserTab.presets || item.category == 'Templates') {
      final matched =
          c.presets
              .where(
                (TonaPresetEntry p) =>
                    p.id == item.id ||
                    p.id == item.moduleType ||
                    p.name.toLowerCase() == item.name.toLowerCase(),
              )
              .firstOrNull;
      if (matched != null && matched.code.trim().isNotEmpty) {
        c.loadPreset(matched);
      } else if (item.presetCode != null &&
          item.presetCode!.trim().isNotEmpty) {
        c.loadScript(item.presetCode!);
      } else {
        c.postIntent(
          StudioIntentAddTrack(
            name: item.name,
            trackType: item.moduleType ?? item.trackType,
          ),
        );
      }
    } else {
      c.postIntent(
        StudioIntentAddTrack(
          name: item.name,
          trackType: item.moduleType ?? item.trackType,
        ),
      );
    }
    _onStudioControllerChanged();
  }

  bool _hasLeadingDigitsUnderscore(String s) {
    int i = 0;
    while (i < s.length && s.codeUnitAt(i) >= 0x30 && s.codeUnitAt(i) <= 0x39) {
      i++;
    }
    return i > 0 && i < s.length && s.codeUnitAt(i) == 0x5F;
  }

  String _stripLeadingDigitsUnderscore(String s) {
    int i = 0;
    while (i < s.length && s.codeUnitAt(i) >= 0x30 && s.codeUnitAt(i) <= 0x39) {
      i++;
    }
    return (i > 0 && i < s.length && s.codeUnitAt(i) == 0x5F)
        ? s.substring(i + 1)
        : s;
  }

  String _shortTrackTabLabel(String filePath) => _stripLeadingDigitsUnderscore(
    filePath.split('/').last.replaceAll('.tona', ''),
  );

  TonaIcon _trackTabIcon(String filePath) {
    final lower = filePath.toLowerCase();
    final isClapPlugin =
        lower.contains('tonarack_clap') ||
        lower.contains('clap_plugin') ||
        lower.contains('clapplugin') ||
        lower.contains('.clap');
    if (isClapPlugin || lower.contains('vst')) return TonaIcon.piano;
    if (lower.contains('drum') ||
        lower.contains('kick') ||
        lower.contains('snare') ||
        lower.contains('hat') ||
        (lower.contains('clap') && !isClapPlugin) ||
        lower.contains('ride') ||
        lower.contains('perc')) {
      return TonaIcon.drumKick;
    }
    if (lower.contains('bass') || lower.contains('sub')) {
      return TonaIcon.waveSine;
    }
    if (lower.contains('chord') ||
        lower.contains('lead') ||
        lower.contains('pad') ||
        lower.contains('arp') ||
        lower.contains('keys')) {
      return TonaIcon.piano;
    }
    return TonaIcon.code;
  }

  List<String> _orderedTrackTabs(List<String> rawTabs) {
    final mainTabs = <String>[],
        laneTabs = <String>[],
        groupedTabs = <String>[];
    final trackOrderIndex = <String, int>{};
    int nextOrder = 0;
    for (final strip in widget.controller.arrangementTrackStrips) {
      trackOrderIndex.putIfAbsent(
        strip.trackId.toLowerCase(),
        () => nextOrder++,
      );
      trackOrderIndex.putIfAbsent(strip.name.toLowerCase(), () => nextOrder++);
    }
    for (final inst in widget.controller.lens.instruments) {
      trackOrderIndex.putIfAbsent(
        inst.instrumentId.toLowerCase(),
        () => nextOrder++,
      );
    }
    for (final tab in rawTabs) {
      final base = tab.split('/').last;
      if (tab == 'main.tona' || base == 'main.tona') {
        mainTabs.add(tab);
      } else if (_hasLeadingDigitsUnderscore(base)) {
        groupedTabs.add(tab);
      } else {
        laneTabs.add(tab);
      }
    }
    laneTabs.sort((String a, String b) {
      final idxA = trackOrderIndex[_shortTrackTabLabel(a).toLowerCase()];
      final idxB = trackOrderIndex[_shortTrackTabLabel(b).toLowerCase()];
      if (idxA != null && idxB != null) return idxA.compareTo(idxB);
      if (idxA != null) return -1;
      if (idxB != null) return 1;
      return a.toLowerCase().compareTo(b.toLowerCase());
    });
    groupedTabs.sort();
    return <String>[...mainTabs, ...laneTabs, ...groupedTabs];
  }
}

class _TouchCompletionChip extends StatefulWidget {
  const _TouchCompletionChip({
    required this.item,
    required this.studioTheme,
    required this.activeCyan,
    required this.onApply,
  });

  final TouchCompletionItem item;
  final StudioThemeData studioTheme;
  final Color activeCyan;
  final VoidCallback onApply;

  @override
  State<_TouchCompletionChip> createState() => _TouchCompletionChipState();
}

class _TouchCompletionChipState extends State<_TouchCompletionChip> {
  bool _hovered = false;

  @override
  Widget build(BuildContext context) {
    final studioTheme = widget.studioTheme;
    final activeCyan = widget.activeCyan;
    return Center(
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        onEnter: (_) => setState(() => _hovered = true),
        onExit: (_) => setState(() => _hovered = false),
        child: Material(
          color: Colors.transparent,
          child: TonaZeroLatencyTap.ink(
            gestureKey: Key('touch_completion_chip_${widget.item.label}'),
            mouseCursor: SystemMouseCursors.click,
            borderRadius: BorderRadius.circular(5.0),
            hoverColor: activeCyan.withValues(alpha: 0.15),
            onTap: widget.onApply,
            onDoubleTap: widget.onApply,
            child: Container(
              key: Key('touch_completion_badge_${widget.item.label}'),
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.5),
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
                border:
                    _hovered ? Border.all(color: activeCyan, width: 0.8) : null,
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  widget.item.label,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w600,
                    color: _hovered ? activeCyan : studioTheme.primaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
