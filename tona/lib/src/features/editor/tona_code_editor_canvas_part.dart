part of 'tona_code_editor_panel.dart';

class _TonaDelimiterAutoPairInputFormatter extends TextInputFormatter {
  const _TonaDelimiterAutoPairInputFormatter();

  @override
  TextEditingValue formatEditUpdate(
    TextEditingValue oldValue,
    TextEditingValue newValue,
  ) {
    if (!oldValue.selection.isValid ||
        !oldValue.selection.isCollapsed ||
        !newValue.selection.isValid ||
        !newValue.selection.isCollapsed) {
      return newValue;
    }
    final oldText = oldValue.text;
    final newText = newValue.text;
    final offset = oldValue.selection.baseOffset;
    if (offset < 0 ||
        offset > oldText.length ||
        newText.length != oldText.length + 1 ||
        newValue.selection.baseOffset != offset + 1) {
      return newValue;
    }
    if (!newText.startsWith(oldText.substring(0, offset)) ||
        !newText.endsWith(oldText.substring(offset))) {
      return newValue;
    }
    final ch = newText[offset];
    if (ch != '{' &&
        ch != '}' &&
        ch != '[' &&
        ch != ']' &&
        ch != '(' &&
        ch != ')' &&
        ch != '"') {
      return newValue;
    }
    return _TonaCodeEditorAutocompleteAndActionsExt.computeDelimiterAutoPairOrSkipEdit(
          oldText,
          offset,
          ch,
        ) ??
        newValue;
  }
}

extension _TonaCodeEditorCanvasExt on _TonaCodeEditorPanelState {
  static double _computeMaxUnwrappedWidth(
    List<String> lines,
    TextStyle style,
    double minWidth,
  ) {
    int maxChars = 0;
    for (final line in lines) {
      if (line.length > maxChars) maxChars = line.length;
    }
    final charWidth = (style.fontSize ?? 13.5) * 0.62;
    return math.max(minWidth, maxChars * charWidth + 48.0);
  }

  EditorGutterLineLayout _resolveGutterLineLayout({
    required BuildContext context,
    required String source,
    required List<String> lines,
    required int totalCount,
    required TextStyle style,
    required StrutStyle strutStyle,
    required double maxTextWidth,
    required bool wordWrap,
  }) {
    final textScaler = MediaQuery.textScalerOf(context);
    final tokensRef = widget.controller.lens.semanticTokens;
    final cached = _cachedGutterLayout;
    if (cached != null &&
        _cachedLayoutSource == source &&
        _cachedLayoutStyle == style &&
        (!wordWrap ||
            widget.controller.dockingEngine.isDraggingSplitter ||
            (_cachedLayoutWidth - maxTextWidth).abs() < 0.05) &&
        _cachedLayoutWrap == wordWrap &&
        _cachedLayoutTotalCount == totalCount &&
        _cachedLayoutScaler == textScaler &&
        identical(_cachedLayoutTokens, tokensRef)) {
      return cached;
    }
    final computed = computeEditorLogicalLineLayout(
      context: context,
      syntaxController: _textController,
      source: source,
      lines: lines,
      totalCount: totalCount,
      style: style,
      strutStyle: strutStyle,
      textScaler: textScaler,
      maxTextWidth: maxTextWidth,
      caretMargin:
          _TonaCodeEditorPanelState._editorCursorWidth +
          _TonaCodeEditorPanelState._renderEditableCaretGap,
      wordWrap: wordWrap,
    );
    _cachedLayoutSource = source;
    _cachedLayoutStyle = style;
    _cachedLayoutWidth = maxTextWidth;
    _cachedLayoutWrap = wordWrap;
    _cachedLayoutTotalCount = totalCount;
    _cachedLayoutScaler = textScaler;
    _cachedLayoutTokens = tokensRef;
    _cachedGutterLayout = computed;
    return computed;
  }

  Widget _buildCodeEditorRoot(BuildContext context) {
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller.themeManager,
        scopedThemeMgr,
      ]),
      builder:
          (BuildContext context, _) => LayoutBuilder(
            builder: (BuildContext context, BoxConstraints panelConstraints) {
              final lens = widget.controller.lens;
              final lineCount = _cachedLineCount;
              final openThread = widget.controller.activeOpenCommentThread;
              final viewportSize = MediaQuery.sizeOf(context);
              final effectivePanelWidth =
                  panelConstraints.maxWidth.isFinite
                      ? panelConstraints.maxWidth
                      : viewportSize.width;
              final isCompact = effectivePanelWidth < 600.0;
              final isDesktop = viewportSize.width >= 1024.0;
              final isShortDesktop = isDesktop && viewportSize.height <= 740.0;
              final studioTheme = _effectiveEditorTheme(context);
              final isLightMode =
                  studioTheme.mode == StudioThemeMode.abletonLight ||
                  studioTheme.background.computeLuminance() > 0.45;
              final stripColorsById = _buildStripColorMap();
              final isFullStage = widget.controller.isCodeFirstMode;
              final playheadEnabled =
                  widget.controller.preferencesVm.editorInlinePlayhead;
              final vizMode =
                  widget.controller.preferencesVm.editorInlineVizMode;
              final panelHeight =
                  panelConstraints.maxHeight.isFinite
                      ? panelConstraints.maxHeight
                      : viewportSize.height;
              final cachedPad = _cachedCodePadGeometry;
              final topSectionRanges =
                  (cachedPad != null &&
                          identical(_cachedPadLens, lens) &&
                          cachedPad.sections.isNotEmpty)
                      ? cachedPad.sections
                      : <CodePadSectionRange>[
                        for (final sec in lens.sections)
                          CodePadSectionRange(
                            cleanName: sec.name.trim().replaceFirst('#', ''),
                            startLine: sec.statementSpan.line,
                            endLine: sec.statementSpan.line,
                            startBeat: sec.startBeat,
                            durationBeats: math.max(1.0, sec.durationBeats),
                            topY: 0.0,
                            bottomY: 0.0,
                          ),
                      ];
              final editorStyle = TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontFamilyFallback: const <String>[
                  'RobotoMono',
                  'monospace',
                  'Courier New',
                ],
                fontSize: widget.controller.preferencesVm.editorFontSize,
                height: isDesktop ? 1.42 : 1.48,
                letterSpacing: 0.0,
                wordSpacing: 0.0,
                color: studioTheme.primaryText,
                fontFeatures:
                    widget.controller.preferencesVm.editorLigaturesEnabled
                        ? const <FontFeature>[
                          FontFeature.tabularFigures(),
                          FontFeature.enable('calt'),
                          FontFeature.enable('liga'),
                        ]
                        : const <FontFeature>[
                          FontFeature.tabularFigures(),
                          FontFeature.disable('calt'),
                          FontFeature.disable('liga'),
                        ],
              );

              return StudioThemeScope(
                theme: studioTheme,
                themeManager: scopedThemeMgr ?? widget.controller.themeManager,
                child: Container(
                  key: const Key('tona_code_editor_panel_root'),
                  color: studioTheme.background,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      _buildEditorHeaderBar(lens, isCompact: isCompact),
                      if (playheadEnabled || isFullStage) ...<Widget>[
                        Divider(
                          height: AppConstants.dividerThickness,
                          thickness: AppConstants.dividerThickness,
                          color: studioTheme.divider,
                        ),
                        CodePadTransportPlayheadStrip(
                          controller: widget.controller,
                          sections: topSectionRanges,
                          studioTheme: studioTheme,
                          isLightMode: isLightMode,
                          isFullStage: isFullStage,
                          showMasterViz: vizMode != CodePadInlineVizMode.off,
                          masterVizKind: _masterVizKind,
                          onToggleMasterVizKind: _toggleMasterVizKind,
                        ),
                      ],
                      Divider(
                        height: AppConstants.dividerThickness,
                        thickness: AppConstants.dividerThickness,
                        color: studioTheme.divider,
                      ),
                      if (_findBarVisible) ...<Widget>[
                        _buildFindReplaceBar(studioTheme),
                        Divider(
                          height: AppConstants.dividerThickness,
                          thickness: AppConstants.dividerThickness,
                          color: studioTheme.divider,
                        ),
                      ],
                      if (openThread != null && openThread.line != null)
                        _buildCodeCommentThreadPopover(openThread),
                      Expanded(
                        child: DragTarget<BrowserItem>(
                          key: const Key('code_editor_browser_drop_target'),
                          onWillAcceptWithDetails:
                              (DragTargetDetails<BrowserItem> _) => true,
                          onAcceptWithDetails:
                              (DragTargetDetails<BrowserItem> details) =>
                                  _handleBrowserItemDropInCodeEditor(
                                    details.data,
                                  ),
                          builder:
                              (
                                BuildContext context,
                                List<BrowserItem?> candidateData,
                                List<Object?> _,
                              ) => DecoratedBox(
                                position: DecorationPosition.foreground,
                                decoration: BoxDecoration(
                                  border:
                                      candidateData.isNotEmpty
                                          ? Border.all(
                                            color:
                                                (studioTheme.mode ==
                                                            StudioThemeMode
                                                                .abletonLight ||
                                                        studioTheme.background
                                                                .computeLuminance() >
                                                            0.45)
                                                    ? const Color(0xFF0369A1)
                                                    : AppConstants.accentCyan,
                                            width: 0.8,
                                          )
                                          : null,
                                ),
                                child: LayoutBuilder(
                                  builder: (
                                    BuildContext context,
                                    BoxConstraints constraints,
                                  ) {
                                    final lines = _linesForSource(
                                      _textController.text,
                                    );
                                    final activeDiagnostics =
                                        _resolveActiveFileDiagnostics();
                                    final hasGutterPins =
                                        widget.controller.reviewCommentThreads
                                            .any(
                                              (ReviewCommentThread t) =>
                                                  !t.isResolved,
                                            ) ||
                                        activeDiagnostics.isNotEmpty ||
                                        widget
                                            .controller
                                            .remotePeers
                                            .isNotEmpty ||
                                        widget
                                            .controller
                                            .remotePresenceFrames
                                            .isNotEmpty;
                                    final gutterWidth =
                                        hasGutterPins ? 46.0 : 34.0;
                                    final availableTextWidth = math.max(
                                      60.0,
                                      constraints.maxWidth -
                                          gutterWidth -
                                          AppConstants.dividerThickness -
                                          16.0,
                                    );
                                    int effectiveLineCount = math.max(
                                      lineCount,
                                      lines.length,
                                    );
                                    for (final t
                                        in widget
                                            .controller
                                            .reviewCommentThreads) {
                                      if (!t.isResolved &&
                                          t.line != null &&
                                          t.line! > effectiveLineCount) {
                                        effectiveLineCount = t.line!;
                                      }
                                    }
                                    final editorStrutStyle =
                                        StrutStyle.fromTextStyle(
                                          editorStyle,
                                          forceStrutHeight: true,
                                        );
                                    final gutterLayout =
                                        _resolveGutterLineLayout(
                                          context: context,
                                          source: _textController.text,
                                          lines: lines,
                                          totalCount: effectiveLineCount,
                                          style: editorStyle,
                                          strutStyle: editorStrutStyle,
                                          maxTextWidth: availableTextWidth,
                                          wordWrap: _wordWrapEnabled,
                                        );
                                    final lineHeights =
                                        gutterLayout.lineHeights;
                                    final padGeometry = _resolveCodePadGeometry(
                                      context: context,
                                      source: _textController.text,
                                      lines: lines,
                                      style: editorStyle,
                                      strutStyle: editorStrutStyle,
                                      maxTextWidth: availableTextWidth,
                                      wordWrap: _wordWrapEnabled,
                                      isLightMode: isLightMode,
                                      stripColorsById: stripColorsById,
                                    );

                                    final Widget textFieldWidget = Focus(
                                      onKeyEvent: _handleEditorIdeShortcuts,
                                      child: Focus(
                                        onKeyEvent: _handleEditorKeyEvent,
                                        child: MouseRegion(
                                          onHover:
                                              (PointerHoverEvent ev) =>
                                                  _handleEditorPointerHover(
                                                    ev,
                                                    editorStyle,
                                                  ),
                                          onExit: (_) => _dismissHoverTooltip(),
                                          child: StudioTextInputRegion(
                                            child: TextField(
                                              key:
                                                  AppConstants
                                                      .codeEditorTextFieldKey,
                                              focusNode: _editorFocusNode,
                                              controller: _textController,
                                              readOnly:
                                                  widget
                                                      .controller
                                                      .isCodePadPerformMode,
                                              inputFormatters: const <
                                                TextInputFormatter
                                              >[
                                                _TonaDelimiterAutoPairInputFormatter(),
                                              ],
                                              scrollController:
                                                  _editorVerticalScroll,
                                              selectionControls:
                                                  EmptyTextSelectionControls(),
                                              cursorWidth:
                                                  _TonaCodeEditorPanelState
                                                      ._editorCursorWidth,
                                              strutStyle: editorStrutStyle,
                                              maxLines: null,
                                              expands: true,
                                              scrollPadding: const EdgeInsets.only(
                                                top: 0.0,
                                                bottom:
                                                    CodePadConstants
                                                        .editorTextFieldBottomPaddingPx,
                                              ),
                                              onTapOutside: (_) {
                                                if (_autocompletePopupVisible) {
                                                  _rebuildEditor(
                                                    () =>
                                                        _autocompletePopupVisible =
                                                            false,
                                                  );
                                                }
                                                _dismissHoverTooltip();
                                                FocusManager
                                                    .instance
                                                    .primaryFocus
                                                    ?.unfocus();
                                              },
                                              style: editorStyle,
                                              decoration: InputDecoration(
                                                border: InputBorder.none,
                                                isCollapsed: true,
                                                contentPadding:
                                                    const EdgeInsets.only(
                                                      bottom:
                                                          CodePadConstants
                                                              .editorTextFieldBottomPaddingPx,
                                                    ),
                                                hintText:
                                                    '// Write Tona live...',
                                                hintStyle: TextStyle(
                                                  color:
                                                      studioTheme.secondaryText,
                                                  fontFeatures: const <
                                                    FontFeature
                                                  >[
                                                    FontFeature.tabularFigures(),
                                                  ],
                                                ),
                                              ),
                                              onChanged: (String updated) {
                                                final prevText =
                                                    _lastSeenFieldText;
                                                _lastSeenFieldText = updated;
                                                _cachedLineCount =
                                                    _TonaCodeEditorPanelState._countLines(
                                                      updated,
                                                    );
                                                final cursor =
                                                    _textController
                                                        .selection
                                                        .baseOffset;
                                                _scheduleOrFlushEditorCompile(
                                                  prevText,
                                                  updated,
                                                );
                                                if (cursor >= 0) {
                                                  widget.controller
                                                      .updateCursorOffset(
                                                        cursor,
                                                        sourceOverride: updated,
                                                      );
                                                  _updateAutocompleteVisibilityOnEdit(
                                                    updated,
                                                    cursor,
                                                  );
                                                }
                                                if (_findBarVisible) {
                                                  _recomputeFindMatches(
                                                    jumpToNearest: false,
                                                  );
                                                }
                                                _ensureCaretLineVisible();
                                                _rebuildEditor();
                                              },
                                              onTap: () {
                                                final cursor =
                                                    _textController
                                                        .selection
                                                        .baseOffset;
                                                if (cursor >= 0) {
                                                  if (HardwareKeyboard
                                                          .instance
                                                          .isControlPressed ||
                                                      HardwareKeyboard
                                                          .instance
                                                          .isMetaPressed) {
                                                    if (triggerGoToDefinitionAtOffset(
                                                      cursor,
                                                    )) {
                                                      return;
                                                    }
                                                  }
                                                  widget.controller
                                                      .updateCursorOffset(
                                                        cursor,
                                                      );
                                                }
                                                if (_autocompletePopupVisible) {
                                                  _rebuildEditor(
                                                    () =>
                                                        _autocompletePopupVisible =
                                                            false,
                                                  );
                                                }
                                                WidgetsBinding.instance
                                                    .addPostFrameCallback((_) {
                                                      if (!mounted ||
                                                          !_editorVerticalScroll
                                                              .hasClients) {
                                                        return;
                                                      }
                                                      if (widget
                                                                  .controller
                                                                  .activeLineNumber <=
                                                              8 &&
                                                          _editorVerticalScroll
                                                                  .offset >
                                                              0.0 &&
                                                          _editorVerticalScroll
                                                                  .offset <=
                                                              48.0) {
                                                        _editorVerticalScroll
                                                            .jumpTo(0.0);
                                                        _syncGutterScroll();
                                                      }
                                                    });
                                              },
                                            ),
                                          ),
                                        ),
                                      ),
                                    );

                                    final double singleRowH =
                                        gutterLayout.singleRowHeight > 0.0
                                            ? gutterLayout.singleRowHeight
                                            : ((editorStyle.fontSize ?? 13.5) *
                                                (editorStyle.height ?? 1.36));
                                    final double baseLineH =
                                        singleRowH.roundToDouble();
                                    const double editorTopPad = 6.0;
                                    final double availAfterTop = math.max(
                                      singleRowH,
                                      constraints.maxHeight - editorTopPad,
                                    );
                                    final int fullLines =
                                        (availAfterTop / singleRowH).floor();
                                    final double snappedBottomPad =
                                        (constraints.maxHeight.isFinite &&
                                                fullLines >= 4)
                                            ? math.max(
                                              0.0,
                                              availAfterTop -
                                                  fullLines * singleRowH,
                                            )
                                            : 0.0;
                                    final double viewportH = math.max(
                                      baseLineH,
                                      availAfterTop - snappedBottomPad,
                                    );
                                    return Stack(
                                      clipBehavior: Clip.none,
                                      children: <Widget>[
                                        Padding(
                                          padding: EdgeInsets.only(
                                            bottom: snappedBottomPad,
                                          ),
                                          child: ClipRect(
                                            child: Row(
                                              crossAxisAlignment:
                                                  CrossAxisAlignment.stretch,
                                              children: <Widget>[
                                                Stack(
                                                  children: <Widget>[
                                                    _buildLineNumberGutter(
                                                      effectiveLineCount:
                                                          effectiveLineCount,
                                                      gutterWidth: gutterWidth,
                                                      lineHeights: lineHeights,
                                                      firstRowHeights:
                                                          gutterLayout
                                                              .firstRowHeights,
                                                      singleRowHeight:
                                                          gutterLayout
                                                              .singleRowHeight,
                                                      diagnostics:
                                                          activeDiagnostics,
                                                      bottomPadding:
                                                          CodePadConstants
                                                              .editorTextFieldBottomPaddingPx,
                                                    ),
                                                    Positioned.fill(
                                                      child: IgnorePointer(
                                                        child: RepaintBoundary(
                                                          child: CustomPaint(
                                                            key:
                                                                CodePadConstants
                                                                    .gutterProgressPaintKey,
                                                            painter: CodePadGutterProgressPainter(
                                                              geometry:
                                                                  padGeometry,
                                                              controller:
                                                                  widget
                                                                      .controller,
                                                              enabled:
                                                                  playheadEnabled,
                                                              isLightMode:
                                                                  isLightMode,
                                                              verticalScroll:
                                                                  _editorVerticalScroll,
                                                              topPadding:
                                                                  editorTopPad,
                                                              repaint: Listenable.merge(<
                                                                Listenable
                                                              >[
                                                                widget
                                                                    .controller
                                                                    .telemetryNotifier,
                                                                widget
                                                                    .controller
                                                                    .playheadBeatNotifier,
                                                                _editorVerticalScroll,
                                                              ]),
                                                            ),
                                                          ),
                                                        ),
                                                      ),
                                                    ),
                                                  ],
                                                ),
                                                Container(
                                                  width:
                                                      AppConstants
                                                          .dividerThickness,
                                                  color: studioTheme.divider,
                                                ),
                                                Expanded(
                                                  child: ClipRect(
                                                    child: Padding(
                                                      padding:
                                                          const EdgeInsets.only(
                                                            left: 8.0,
                                                            right: 8.0,
                                                            top: editorTopPad,
                                                          ),
                                                      child: _buildInteractiveCodePadStack(
                                                        textFieldWidget:
                                                            _wordWrapEnabled
                                                                ? textFieldWidget
                                                                : Listener(
                                                                  onPointerSignal: (
                                                                    PointerSignalEvent
                                                                    ev,
                                                                  ) {
                                                                    if (ev
                                                                            is PointerScrollEvent &&
                                                                        HardwareKeyboard
                                                                            .instance
                                                                            .isShiftPressed &&
                                                                        _editorHorizontalScroll
                                                                            .hasClients) {
                                                                      final pos =
                                                                          _editorHorizontalScroll
                                                                              .position;
                                                                      final delta =
                                                                          ev.scrollDelta.dx !=
                                                                                  0.0
                                                                              ? ev.scrollDelta.dx
                                                                              : ev.scrollDelta.dy;
                                                                      final target = (pos.pixels +
                                                                              delta)
                                                                          .clamp(
                                                                            pos.minScrollExtent,
                                                                            pos.maxScrollExtent,
                                                                          );
                                                                      _editorHorizontalScroll
                                                                          .jumpTo(
                                                                            target,
                                                                          );
                                                                    }
                                                                  },
                                                                  child: SingleChildScrollView(
                                                                    key: const Key(
                                                                      'editor_unwrapped_horizontal_scroll',
                                                                    ),
                                                                    controller:
                                                                        _editorHorizontalScroll,
                                                                    scrollDirection:
                                                                        Axis.horizontal,
                                                                    child: SizedBox(
                                                                      width: _computeMaxUnwrappedWidth(
                                                                        lines,
                                                                        editorStyle,
                                                                        availableTextWidth,
                                                                      ),
                                                                      height:
                                                                          viewportH,
                                                                      child:
                                                                          textFieldWidget,
                                                                    ),
                                                                  ),
                                                                ),
                                                        geometry: padGeometry,
                                                        viewportWidth:
                                                            availableTextWidth,
                                                        viewportHeight:
                                                            viewportH,
                                                        studioTheme:
                                                            studioTheme,
                                                        isLightMode:
                                                            isLightMode,
                                                      ),
                                                    ),
                                                  ),
                                                ),
                                              ],
                                            ),
                                          ),
                                        ),
                                        _buildFloatingAutocompleteOverlay(
                                          constraints,
                                          editorStyle,
                                          gutterLayout,
                                        ),
                                        _buildFloatingHoverTooltip(
                                          constraints,
                                          studioTheme,
                                        ),
                                      ],
                                    );
                                  },
                                ),
                              ),
                        ),
                      ),
                      if (_resolveActiveFileDiagnostics().isNotEmpty)
                        _buildDiagnosticsStrip(_resolveActiveFileDiagnostics()),
                      if (vizMode == CodePadInlineVizMode.expanded ||
                          (vizMode == CodePadInlineVizMode.compact &&
                              _pinnedVizIds.isNotEmpty)) ...<Widget>[
                        Divider(
                          height: AppConstants.dividerThickness,
                          thickness: AppConstants.dividerThickness,
                          color: studioTheme.divider,
                        ),
                        CodePadInlineVizDock(
                          controller: widget.controller,
                          sections: topSectionRanges,
                          stripColorsById: stripColorsById,
                          vizMode: vizMode,
                          pinnedVizIds: _pinnedVizIds,
                          onUnpinVizId: _togglePinnedVizId,
                          isFullStage: isFullStage,
                          studioTheme: studioTheme,
                          isLightMode: isLightMode,
                          masterVizKind: _masterVizKind,
                          onToggleMasterVizKind: _toggleMasterVizKind,
                          maxAvailableHeight: panelHeight,
                        ),
                      ],
                      if ((!isDesktop && !isShortDesktop) ||
                          _desktopQuickTokensVisible) ...<Widget>[
                        Divider(
                          height: AppConstants.dividerThickness,
                          thickness: AppConstants.dividerThickness,
                          color: studioTheme.divider,
                        ),
                        TouchAutocompleteBar(
                          controller: widget.controller,
                          onApplyCompletion: _acceptCompletion,
                        ),
                      ],
                      Divider(
                        height: AppConstants.dividerThickness,
                        thickness: AppConstants.dividerThickness,
                        color: studioTheme.divider,
                      ),
                      InCodeValueTouchRibbon(
                        controller: widget.controller,
                        onToggleCompletions:
                            isDesktop
                                ? () => _rebuildEditor(
                                  () =>
                                      _desktopQuickTokensVisible =
                                          !_desktopQuickTokensVisible,
                                )
                                : null,
                        completionsActive: _desktopQuickTokensVisible,
                      ),
                    ],
                  ),
                ),
              );
            },
          ),
    );
  }
}
