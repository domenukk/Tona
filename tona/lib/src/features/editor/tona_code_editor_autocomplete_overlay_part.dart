part of 'tona_code_editor_panel.dart';

extension _TonaCodeEditorAutocompleteOverlayExt on _TonaCodeEditorPanelState {
  Widget _buildFloatingAutocompleteOverlay(
    BoxConstraints constraints,
    TextStyle editorStyle,
    EditorGutterLineLayout gutterLayout,
  ) {
    final completions = _filteredPopupCompletions();
    if (!_autocompletePopupVisible || completions.isEmpty) {
      return const SizedBox.shrink();
    }
    final visibleItems = completions;
    final selectedIdx = _selectedCompletionIndex.clamp(
      0,
      visibleItems.length - 1,
    );
    final editorText = _textController.text;
    final caretOffset =
        _textController.selection.isValid
            ? _textController.selection.baseOffset.clamp(0, editorText.length)
            : widget.controller.cursorByteOffset.clamp(0, editorText.length);
    int caretLineZero = 0;
    int caretCol = 0;
    for (int i = 0; i < caretOffset; i++) {
      if (editorText.codeUnitAt(i) == 0x0A) {
        caretLineZero++;
        caretCol = 0;
      } else {
        caretCol++;
      }
    }
    final activeLine = caretLineZero.clamp(
      0,
      math.max<int>(0, gutterLayout.lineHeights.length - 1),
    );
    final scrollOffset =
        _editorVerticalScroll.hasClients ? _editorVerticalScroll.offset : 0.0;
    final fallbackRowH =
        (editorStyle.fontSize ?? 13.5) * (editorStyle.height ?? 1.5);
    final lineTopY = gutterLayout.topOffsetForLine(activeLine);
    final lineBottomY = gutterLayout.topOffsetForLine(activeLine + 1);
    final caretTopPx =
        6.0 +
        (lineTopY > 0.0 ? lineTopY : activeLine * fallbackRowH) -
        scrollOffset;
    final caretBottomPx =
        8.0 +
        (lineBottomY > 0.0 ? lineBottomY : (activeLine + 1) * fallbackRowH) -
        scrollOffset;
    final visibleRows = math.min(
      visibleItems.length,
      _maxVisibleCompletionRows,
    );
    final estimatedPopupH =
        28.0 +
        visibleRows * _completionRowExtent +
        2 * _completionListVerticalPadding;
    final fitsBelow =
        caretBottomPx + estimatedPopupH <= constraints.maxHeight - 6.0;
    final aboveTop = caretTopPx - estimatedPopupH - 8.0;
    final maxTop = math.max(8.0, constraints.maxHeight - estimatedPopupH - 6.0);
    final popupTop =
        fitsBelow
            ? caretBottomPx.clamp(8.0, maxTop)
            : math.max(8.0, math.min(aboveTop, maxTop));
    final maxAllowedWidth = math.max(180.0, constraints.maxWidth - 16.0);
    final popupWidth = math.min(
      440.0,
      math.min(maxAllowedWidth, math.max(200.0, constraints.maxWidth - 52.0)),
    );
    final minLeft = math.min(
      42.0,
      math.max(6.0, constraints.maxWidth - popupWidth - 8.0),
    );
    final charW = (editorStyle.fontSize ?? 13.5) * 0.62;
    final horizOffset =
        (!_wordWrapEnabled && _editorHorizontalScroll.hasClients)
            ? _editorHorizontalScroll.offset
            : 0.0;
    final rawLeft = 42.0 + caretCol * charW - horizOffset;
    final maxLeft = math.max(minLeft, constraints.maxWidth - popupWidth - 8.0);
    final popupLeft = rawLeft.clamp(minLeft, maxLeft);

    final studioTheme = _effectiveEditorTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    return Positioned(
      left: popupLeft,
      top: popupTop,
      width: popupWidth,
      child: TextFieldTapRegion(
        child: Material(
          key: const Key('code_editor_autocomplete_popup'),
          color: studioTheme.surface,
          elevation: isLightMode ? 6.0 : 14.0,
          shadowColor:
              isLightMode ? const Color(0x280F172A) : const Color(0xD9000000),
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            constraints: const BoxConstraints(maxHeight: 188.0),
            decoration: BoxDecoration(
              color: studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
              boxShadow: <BoxShadow>[
                BoxShadow(
                  color:
                      isLightMode
                          ? const Color(0x1E0F172A)
                          : const Color(0x66000000),
                  blurRadius: 14.0,
                  offset: const Offset(0.0, 4.0),
                ),
              ],
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Container(
                  key: const Key('code_editor_autocomplete_header'),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 8.0,
                    vertical: 3.5,
                  ),
                  decoration: BoxDecoration(
                    color: studioTheme.card,
                    borderRadius: const BorderRadius.vertical(
                      top: Radius.circular(5.0),
                    ),
                    border: Border(
                      bottom: BorderSide(
                        color: studioTheme.divider,
                        width: 0.8,
                      ),
                    ),
                  ),
                  child: Row(
                    children: <Widget>[
                      Expanded(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap:
                                () => _rebuildEditor(
                                  () => _autocompletePopupVisible = false,
                                ),
                            child: Container(
                              key: const Key(
                                'code_editor_autocomplete_title_badge',
                              ),
                              height: 18.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 5.0,
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: <Widget>[
                                    TonaSvgIcon(
                                      TonaIcon.sparkles,
                                      size: 10.0,
                                      color: studioTheme.secondaryText,
                                    ),
                                    const SizedBox(width: 5.0),
                                    Flexible(
                                      child: Text(
                                        'Tona Completions (${completions.length})',
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight: FontWeight.w700,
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
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 4.0),
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap:
                            () => _rebuildEditor(
                              () => _autocompletePopupVisible = false,
                            ),
                        child: Container(
                          key: const Key(
                            'code_editor_autocomplete_hints_badge',
                          ),
                          height: 18.0,
                          padding: const EdgeInsets.symmetric(horizontal: 5.0),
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
                              popupWidth < 340.0
                                  ? 'Tab/Enter · Esc'
                                  : 'Up/Down · Tab/Enter · Esc',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w600,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
                SizedBox(
                  height:
                      math.min(visibleItems.length, _maxVisibleCompletionRows) *
                          _completionRowExtent +
                      2 * _completionListVerticalPadding,
                  child: ListView.builder(
                    key: const Key('code_editor_autocomplete_list'),
                    controller: _autocompleteListScroll,
                    padding: const EdgeInsets.symmetric(
                      vertical: _completionListVerticalPadding,
                    ),
                    itemExtent: _completionRowExtent,
                    itemCount: visibleItems.length,
                    itemBuilder: (BuildContext context, int idx) {
                      final item = visibleItems[idx];
                      final isSelected = idx == selectedIdx;
                      final badgeColor = _badgeColorForKind(item.kind);
                      final effectiveBadgeColor =
                          (isLightMode && badgeColor.computeLuminance() > 0.25)
                              ? Color.lerp(
                                badgeColor,
                                const Color(0xFF0F172A),
                                0.45,
                              )!
                              : badgeColor;
                      return MouseRegion(
                        onEnter: (_) {
                          if (_selectedCompletionIndex != idx) {
                            _rebuildEditor(
                              () => _selectedCompletionIndex = idx,
                            );
                          }
                        },
                        child: TonaZeroLatencyTap.ink(
                          gestureKey: Key(
                            'autocomplete_popup_item_${item.label}',
                          ),
                          onTap: () => _acceptCompletion(item),
                          onDoubleTap: () => _acceptCompletion(item),
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8.0,
                            ),
                            alignment: Alignment.centerLeft,
                            color:
                                isSelected
                                    ? activeCyan.withValues(alpha: 0.18)
                                    : Colors.transparent,
                            child: Row(
                              children: <Widget>[
                                Container(
                                  key: Key(
                                    'autocomplete_popup_badge_${item.label}',
                                  ),
                                  height: 18.0,
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 5.0,
                                  ),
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
                                      _shortKindBadge(item.kind),
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        height: 1.0,
                                        fontWeight: FontWeight.w800,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        color: effectiveBadgeColor,
                                      ),
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 6.0),
                                Flexible(
                                  child: Container(
                                    key: Key(
                                      'autocomplete_popup_label_badge_${item.label}',
                                    ),
                                    height: 18.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 5.0,
                                    ),
                                    decoration: BoxDecoration(
                                      color: Colors.transparent,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border: Border.all(
                                        color: Colors.transparent,
                                        width: 0.8,
                                      ),
                                    ),
                                    child: Align(
                                      alignment: Alignment.centerLeft,
                                      widthFactor: 1.0,
                                      child: Text(
                                        item.label,
                                        maxLines: 1,
                                        softWrap: false,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.5,
                                          height: 1.0,
                                          fontWeight:
                                              isSelected
                                                  ? FontWeight.w700
                                                  : FontWeight.w500,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color: studioTheme.primaryText,
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 6.0),
                                Expanded(
                                  child: Align(
                                    alignment: Alignment.centerRight,
                                    child: Container(
                                      key: Key(
                                        'autocomplete_popup_detail_badge_${item.label}',
                                      ),
                                      height: 16.0,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 5.0,
                                      ),
                                      decoration: BoxDecoration(
                                        color: Colors.transparent,
                                        borderRadius: BorderRadius.circular(
                                          5.0,
                                        ),
                                        border: Border.all(
                                          color: Colors.transparent,
                                          width: 0.8,
                                        ),
                                      ),
                                      child: Center(
                                        widthFactor: 1.0,
                                        child: Row(
                                          mainAxisSize: MainAxisSize.min,
                                          children: <Widget>[
                                            Flexible(
                                              child: Text(
                                                item.detail,
                                                maxLines: 1,
                                                overflow: TextOverflow.ellipsis,
                                                style: TextStyle(
                                                  fontFamily:
                                                      AppConstants
                                                          .monoFontFamily,
                                                  fontSize: 10.0,
                                                  height: 1.0,
                                                  fontFeatures: const <
                                                    FontFeature
                                                  >[
                                                    FontFeature.tabularFigures(),
                                                  ],
                                                  color:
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
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
