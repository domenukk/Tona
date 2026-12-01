part of 'tona_code_editor_panel.dart';

extension _TonaCodeEditorFindHoverWidgetsExt on _TonaCodeEditorPanelState {
  Widget _buildFindReplaceBar(StudioThemeData studioTheme) {
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final matchLabel =
        _findMatches.isEmpty
            ? '0/0'
            : '${_activeFindMatchIndex + 1}/${_findMatches.length}';
    return Container(
      key: const Key('editor_find_replace_bar'),
      color: studioTheme.surface,
      padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 5.0),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Row(
            children: <Widget>[
              TonaZeroLatencyTap.ink(
                gestureKey: const Key('editor_replace_toggle_btn'),
                onTap:
                    () => _rebuildEditor(
                      () => _replaceRowVisible = !_replaceRowVisible,
                    ),
                borderRadius: BorderRadius.circular(5.0),
                child: SizedBox(
                  width: 22.0,
                  height: 22.0,
                  child: Center(
                    child: TonaSvgIcon(
                      _replaceRowVisible
                          ? TonaIcon.chevronDown
                          : TonaIcon.chevronRight,
                      size: 11.0,
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 4.0),
              Expanded(
                child: SizedBox(
                  height: 24.0,
                  child: StudioTextInputRegion(
                    child: Focus(
                      onKeyEvent: (FocusNode _, KeyEvent ev) {
                        if (ev is KeyDownEvent &&
                            ev.logicalKey == LogicalKeyboardKey.escape) {
                          _closeFindBar();
                          return KeyEventResult.handled;
                        }
                        if (ev is KeyDownEvent &&
                            (ev.logicalKey == LogicalKeyboardKey.enter ||
                                ev.logicalKey ==
                                    LogicalKeyboardKey.numpadEnter)) {
                          _stepFindMatch(
                            HardwareKeyboard.instance.isShiftPressed ? -1 : 1,
                          );
                          return KeyEventResult.handled;
                        }
                        return KeyEventResult.ignored;
                      },
                      child: TextField(
                        key: const Key('editor_find_input'),
                        controller: _findQueryController,
                        focusNode: _findFocusNode,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 11.0,
                          color: studioTheme.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                        decoration: InputDecoration(
                          hintText: 'Find in script...',
                          hintStyle: TextStyle(
                            fontSize: 10.5,
                            color: studioTheme.mutedText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                          isDense: true,
                          filled: true,
                          fillColor: studioTheme.card,
                          contentPadding: const EdgeInsets.symmetric(
                            horizontal: 7.0,
                            vertical: 5.0,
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
                              color: activeCyan,
                              width: 0.8,
                            ),
                          ),
                        ),
                        onChanged:
                            (_) => _recomputeFindMatches(jumpToNearest: true),
                      ),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 6.0),
              Text(
                matchLabel,
                key: const Key('editor_find_match_counter'),
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  fontWeight: FontWeight.w600,
                  color: studioTheme.secondaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
              const SizedBox(width: 6.0),
              TonaZeroLatencyTap.ink(
                gestureKey: const Key('editor_find_case_toggle'),
                onTap: () {
                  _findCaseSensitive = !_findCaseSensitive;
                  _recomputeFindMatches(jumpToNearest: true);
                },
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  height: 22.0,
                  padding: const EdgeInsets.symmetric(horizontal: 5.0),
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color:
                        _findCaseSensitive
                            ? activeCyan.withValues(alpha: 0.18)
                            : Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Text(
                    'Aa',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      fontWeight: FontWeight.w700,
                      color:
                          _findCaseSensitive
                              ? activeCyan
                              : studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 2.0),
              TonaZeroLatencyTap.ink(
                gestureKey: const Key('editor_find_prev_btn'),
                onTap: () => _stepFindMatch(-1),
                borderRadius: BorderRadius.circular(5.0),
                child: SizedBox(
                  width: 22.0,
                  height: 22.0,
                  child: Center(
                    child: TonaSvgIcon(
                      TonaIcon.chevronUp,
                      size: 12.0,
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
              TonaZeroLatencyTap.ink(
                gestureKey: const Key('editor_find_next_btn'),
                onTap: () => _stepFindMatch(1),
                borderRadius: BorderRadius.circular(5.0),
                child: SizedBox(
                  width: 22.0,
                  height: 22.0,
                  child: Center(
                    child: TonaSvgIcon(
                      TonaIcon.chevronDown,
                      size: 12.0,
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
              TonaZeroLatencyTap.ink(
                gestureKey: const Key('editor_find_close_btn'),
                onTap: _closeFindBar,
                borderRadius: BorderRadius.circular(5.0),
                child: SizedBox(
                  width: 22.0,
                  height: 22.0,
                  child: Center(
                    child: TonaSvgIcon(
                      TonaIcon.close,
                      size: 11.5,
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ],
          ),
          if (_replaceRowVisible) ...<Widget>[
            const SizedBox(height: 4.0),
            Row(
              children: <Widget>[
                const SizedBox(width: 26.0),
                Expanded(
                  child: SizedBox(
                    height: 24.0,
                    child: StudioTextInputRegion(
                      child: TextField(
                        key: const Key('editor_replace_input'),
                        controller: _replaceController,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 11.0,
                          color: studioTheme.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                        decoration: InputDecoration(
                          hintText: 'Replace with...',
                          hintStyle: TextStyle(
                            fontSize: 10.5,
                            color: studioTheme.mutedText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                          isDense: true,
                          filled: true,
                          fillColor: studioTheme.card,
                          contentPadding: const EdgeInsets.symmetric(
                            horizontal: 7.0,
                            vertical: 5.0,
                          ),
                          border: OutlineInputBorder(
                            borderRadius: BorderRadius.circular(5.0),
                            borderSide: BorderSide(
                              color: studioTheme.divider,
                              width: 0.8,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 6.0),
                TonaZeroLatencyTap.ink(
                  gestureKey: const Key('editor_replace_one_btn'),
                  onTap: _replaceCurrentMatch,
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    height: 22.0,
                    padding: const EdgeInsets.symmetric(horizontal: 7.0),
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Text(
                      'Replace',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        fontWeight: FontWeight.w600,
                        color: studioTheme.primaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 4.0),
                TonaZeroLatencyTap.ink(
                  gestureKey: const Key('editor_replace_all_btn'),
                  onTap: _replaceAllMatches,
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    height: 22.0,
                    padding: const EdgeInsets.symmetric(horizontal: 7.0),
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Text(
                      'All',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        fontWeight: FontWeight.w600,
                        color: activeCyan,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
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

  Widget _buildFloatingHoverTooltip(
    BoxConstraints constraints,
    StudioThemeData studioTheme,
  ) {
    final info = _activeHoverInfo;
    if (info == null || _autocompletePopupVisible) {
      return const SizedBox.shrink();
    }
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final maxW = math.min(340.0, math.max(180.0, constraints.maxWidth - 56.0));
    final left =
        (_hoverAnchorOffset.dx + 44.0)
            .clamp(40.0, math.max(40.0, constraints.maxWidth - maxW - 8.0))
            .toDouble();
    final top =
        (_hoverAnchorOffset.dy + 22.0)
            .clamp(8.0, math.max(8.0, constraints.maxHeight - 96.0))
            .toDouble();
    return Positioned(
      left: left,
      top: top,
      width: maxW,
      child: Material(
        key: const Key('editor_hover_tooltip_card'),
        color: studioTheme.surface,
        elevation: isLightMode ? 2.0 : 10.0,
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 6.0),
          decoration: BoxDecoration(
            color: studioTheme.surface,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(
              color: activeCyan.withValues(alpha: 0.55),
              width: 0.8,
            ),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      info.title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.5,
                        fontWeight: FontWeight.w700,
                        color: activeCyan,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                  if (info.detail != null &&
                      info.detail!.isNotEmpty) ...<Widget>[
                    const SizedBox(width: 6.0),
                    Flexible(
                      child: Text(
                        info.detail!,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          color: studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ],
                ],
              ),
              if (info.contents.isNotEmpty) ...<Widget>[
                Builder(
                  builder: (BuildContext _) {
                    final cleaned = _cleanHoverDocText(
                      info.contents,
                      info.title,
                      detail: info.detail,
                    );
                    if (cleaned.isEmpty) return const SizedBox.shrink();
                    return Padding(
                      padding: const EdgeInsets.only(top: 3.0),
                      child: Text(
                        cleaned,
                        maxLines: 4,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.3,
                          color: studioTheme.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    );
                  },
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
