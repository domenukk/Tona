part of 'tona_code_editor_panel.dart';

extension _TonaCodeEditorHeaderAndGutterExt on _TonaCodeEditorPanelState {
  Widget _buildCodeSectionJumpMenu({
    required TonaDocumentLens lens,
    required StudioThemeData studioTheme,
    required Color activeCyan,
    required bool compact,
  }) {
    final activeRaw =
        (widget.controller.telemetryNotifier.value.activeSection ??
                widget.controller.telemetry.activeSection ??
                '')
            .replaceFirst('#', '')
            .trim();
    final matched =
        lens.sections.where((SectionLens s) {
          final clean = s.name.replaceFirst('#', '').trim();
          return activeRaw.isNotEmpty &&
              clean.toLowerCase() == activeRaw.toLowerCase();
        }).firstOrNull ??
        lens.sections.first;
    final currentLabel = '#${matched.name.replaceFirst('#', '').trim()}';
    return PopupMenuButton<SectionLens>(
      key: const Key('editor_section_jump_menu'),
      tooltip: 'Jump to section in code',
      padding: EdgeInsets.zero,
      color: studioTheme.card,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: studioTheme.divider, width: 0.8),
      ),
      onSelected: (SectionLens sec) {
        widget.controller.jumpToSection(sec.name);
      },
      itemBuilder: (BuildContext _) {
        return <PopupMenuEntry<SectionLens>>[
          for (final sec in lens.sections)
            PopupMenuItem<SectionLens>(
              key: Key(
                'editor_section_jump_item_${sec.name.replaceFirst('#', '').trim().toLowerCase()}',
              ),
              value: sec,
              height: 32.0,
              child: Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: <Widget>[
                  Text(
                    '#${sec.name.replaceFirst('#', '').trim()}',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.5,
                      fontWeight:
                          sec.name.toLowerCase() == matched.name.toLowerCase()
                              ? FontWeight.w700
                              : FontWeight.w500,
                      color:
                          sec.name.toLowerCase() == matched.name.toLowerCase()
                              ? activeCyan
                              : studioTheme.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                  if (sec.statementSpan.line >= 1) ...<Widget>[
                    const SizedBox(width: 12.0),
                    Text(
                      'L${sec.statementSpan.line}',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        color: studioTheme.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ],
                ],
              ),
            ),
        ];
      },
      child: Container(
        key: const Key('editor_section_jump_badge'),
        height: 24.0,
        padding: EdgeInsets.symmetric(horizontal: compact ? 4.0 : 6.0),
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            TonaSvgIcon(
              TonaIcon.flag,
              size: 10.5,
              color: studioTheme.secondaryText,
            ),
            const SizedBox(width: 3.0),
            Text(
              currentLabel,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: FontWeight.w600,
                color: studioTheme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(width: 2.0),
            TonaSvgIcon(
              TonaIcon.chevronDown,
              size: 10.5,
              color: studioTheme.secondaryText,
            ),
          ],
        ),
      ),
    );
  }

  static String _nextAvailableStemFilePath(List<String> existingTabs) {
    int idx = existingTabs.length;
    while (existingTabs.contains(
      'tracks/${idx.toString().padLeft(2, '0')}_stem.tona',
    )) {
      idx++;
    }
    return 'tracks/${idx.toString().padLeft(2, '0')}_stem.tona';
  }

  Widget _buildEditorHeaderBar(
    TonaDocumentLens lens, {
    required bool isCompact,
  }) {
    final remotePeers = widget.controller.remotePeers;
    final presenceByPeer = widget.controller.peerPresenceFramesByPeer;
    final extraFrames = widget.controller.remotePresenceFrames.where(
      (f) => !remotePeers.any((p) => p.peerId == f.peerId),
    );
    final remoteEdit = widget.controller.lastRemoteEdit;
    final rawTrackTabs =
        widget.controller.workspaceTrackFiles.isNotEmpty
            ? widget.controller.workspaceTrackFiles
            : const <String>['main.tona'];
    final trackTabs = _orderedTrackTabs(rawTrackTabs);
    final studioTheme = _effectiveEditorTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    Color resolvePeerHeaderColor(Color c) =>
        (isLightMode && c.computeLuminance() > 0.35)
            ? Color.lerp(c, const Color(0xFF0F172A), 0.42)!
            : c;
    final activeTabCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    return Container(
      key: widget.showTrackFileTabs ? AppConstants.trackFileTabStripKey : null,
      height: 28.0,
      padding: const EdgeInsets.symmetric(horizontal: 5.0),
      color: studioTheme.surface,
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints headerConstraints) {
          final effectiveIsCompact =
              isCompact ||
              (headerConstraints.maxWidth.isFinite
                  ? headerConstraints.maxWidth < 600.0
                  : MediaQuery.sizeOf(context).width < 600.0);
          return Row(
            children: <Widget>[
              Expanded(
                child: LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints tabBox) {
                    final isNarrowTabStrip =
                        effectiveIsCompact ||
                        (tabBox.maxWidth.isFinite && tabBox.maxWidth < 340.0);
                    return _HorizontalEditorTabStrip(
                      activeIndex: trackTabs.indexOf(
                        widget.controller.activeTrackFile,
                      ),
                      tabCount: trackTabs.length,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          if (widget.showTrackFileTabs) ...<Widget>[
                            for (final filePath in trackTabs)
                              Padding(
                                key: ValueKey<String>(
                                  'code_file_tab_$filePath',
                                ),
                                padding: EdgeInsets.only(
                                  right: isNarrowTabStrip ? 2.0 : 3.0,
                                ),
                                child: InkWell(
                                  key: Key(
                                    'track_file_tab_${filePath.split('/').last}',
                                  ),
                                  onTap:
                                      () => widget.controller.selectTrackFile(
                                        filePath,
                                      ),
                                  borderRadius: BorderRadius.circular(5.0),
                                  child: Container(
                                    height: 24.0,
                                    constraints: const BoxConstraints(
                                      minWidth: 38.0,
                                    ),
                                    key: Key(
                                      'editor_track_file_tab_badge_${filePath.split('/').last}',
                                    ),
                                    padding: EdgeInsets.symmetric(
                                      horizontal: isNarrowTabStrip ? 3.0 : 5.0,
                                    ),
                                    decoration: BoxDecoration(
                                      color:
                                          widget.controller.activeTrackFile ==
                                                  filePath
                                              ? studioTheme.card
                                              : studioTheme.interactiveSurface,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border:
                                          widget.controller.activeTrackFile ==
                                                  filePath
                                              ? Border.all(
                                                color: activeTabCyan,
                                                width: 0.8,
                                              )
                                              : null,
                                    ),
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Row(
                                        mainAxisSize: MainAxisSize.min,
                                        children: <Widget>[
                                          TonaSvgIcon(
                                            _trackTabIcon(filePath),
                                            size: isNarrowTabStrip ? 9.0 : 11.0,
                                            color:
                                                widget
                                                            .controller
                                                            .activeTrackFile ==
                                                        filePath
                                                    ? activeTabCyan
                                                    : studioTheme.secondaryText,
                                          ),
                                          SizedBox(
                                            width: isNarrowTabStrip ? 1.5 : 3.0,
                                          ),
                                          Text(
                                            _shortTrackTabLabel(filePath),
                                            style: TextStyle(
                                              fontFamily:
                                                  AppConstants.monoFontFamily,
                                              fontSize: 10.0,
                                              height: 1.0,
                                              fontFeatures: const <FontFeature>[
                                                FontFeature.tabularFigures(),
                                              ],
                                              fontWeight:
                                                  widget
                                                              .controller
                                                              .activeTrackFile ==
                                                          filePath
                                                      ? FontWeight.w700
                                                      : FontWeight.w500,
                                              color:
                                                  widget
                                                              .controller
                                                              .activeTrackFile ==
                                                          filePath
                                                      ? activeTabCyan
                                                      : studioTheme
                                                          .secondaryText,
                                            ),
                                          ),
                                        ],
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            Tooltip(
                              message: 'New Track Stem File',
                              child: TonaZeroLatencyTap.ink(
                                gestureKey: const Key(
                                  'add_workspace_track_file_button',
                                ),
                                onTap:
                                    () => widget.controller.spawnTrackFile(
                                      _nextAvailableStemFilePath(trackTabs),
                                    ),
                                onDoubleTap:
                                    () => widget.controller.selectTrackFile(
                                      'main.tona',
                                    ),
                                borderRadius: BorderRadius.circular(5.0),
                                child: Container(
                                  key: const Key('editor_add_track_file_btn'),
                                  width: isNarrowTabStrip ? 22.0 : 24.0,
                                  height: 24.0,
                                  alignment: Alignment.center,
                                  decoration: BoxDecoration(
                                    color: studioTheme.interactiveSurface,
                                    borderRadius: BorderRadius.circular(5.0),
                                  ),
                                  child: TonaSvgIcon(
                                    TonaIcon.add,
                                    size: 11.5,
                                    color: studioTheme.secondaryText,
                                  ),
                                ),
                              ),
                            ),
                          ],
                          if (lens.sections.isNotEmpty) ...<Widget>[
                            const SizedBox(width: 4.0),
                            _buildCodeSectionJumpMenu(
                              lens: lens,
                              studioTheme: studioTheme,
                              activeCyan: activeTabCyan,
                              compact: isNarrowTabStrip,
                            ),
                          ],
                        ],
                      ),
                    );
                  },
                ),
              ),
              if (remotePeers.isNotEmpty ||
                  extraFrames.isNotEmpty ||
                  remoteEdit != null) ...<Widget>[
                const SizedBox(width: 4.0),
                ConstrainedBox(
                  constraints: BoxConstraints(
                    maxWidth: effectiveIsCompact ? 96.0 : 210.0,
                  ),
                  child: SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        for (final peer in remotePeers.take(1))
                          Padding(
                            padding: const EdgeInsets.only(left: 2.0),
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap:
                                  () => widget.controller.updateCursorOffset(
                                    peer.cursorByte > 0
                                        ? peer.cursorByte
                                        : (presenceByPeer[peer.peerId] != null
                                            ? resolveByteOffsetForScriptLine(
                                              widget
                                                  .controller
                                                  .activeFileSourceCode,
                                              presenceByPeer[peer.peerId]!
                                                  .cursorLine,
                                            )
                                            : peer.cursorByte),
                                  ),
                              child: Container(
                                key: Key(
                                  'editor_peer_cursor_badge_${peer.peerId}',
                                ),
                                height: 22.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 3.0,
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
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[
                                      TonaSvgIcon(
                                        TonaIcon.circle,
                                        size: 5.5,
                                        color: resolvePeerHeaderColor(
                                          peer.peerColor,
                                        ),
                                      ),
                                      const SizedBox(width: 3.5),
                                      Text(
                                        '${peer.displayName} · L${(presenceByPeer[peer.peerId] != null && (widget.controller.activeTrackFile == 'main.tona' || presenceByPeer[peer.peerId]?.file == widget.controller.activeTrackFile)) ? presenceByPeer[peer.peerId]!.cursorLine : peer.resolveLineInSource(widget.controller.activeFileSourceCode)}',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          letterSpacing: -0.25,
                                          fontWeight: FontWeight.w600,
                                          color: resolvePeerHeaderColor(
                                            peer.peerColor,
                                          ),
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
                          ),
                        for (final frame in extraFrames.take(
                          remotePeers.isEmpty ? 1 : 0,
                        ))
                          Padding(
                            padding: const EdgeInsets.only(left: 2.0),
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap:
                                  () => widget.controller.updateCursorOffset(
                                    resolveByteOffsetForScriptLine(
                                      widget.controller.activeFileSourceCode,
                                      frame.cursorLine,
                                    ),
                                  ),
                              child: Container(
                                key: Key(
                                  'editor_peer_cursor_badge_${frame.peerId}',
                                ),
                                height: 22.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 3.0,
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
                                  child: Row(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[
                                      TonaSvgIcon(
                                        TonaIcon.circle,
                                        size: 5.5,
                                        color: resolvePeerHeaderColor(
                                          frame.resolvedColor,
                                        ),
                                      ),
                                      const SizedBox(width: 3.5),
                                      Text(
                                        '${frame.displayName} · L${frame.cursorLine}',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          letterSpacing: -0.25,
                                          fontWeight: FontWeight.w600,
                                          color: resolvePeerHeaderColor(
                                            frame.resolvedColor,
                                          ),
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
                          ),
                        if (remoteEdit != null &&
                            remoteEdit.peerId != widget.controller.localPeerId)
                          Padding(
                            padding: const EdgeInsets.only(left: 3.0),
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap:
                                  () => widget.controller.updateCursorOffset(
                                    remoteEdit.startByte,
                                  ),
                              child: Container(
                                key: const Key('editor_remote_edit_badge'),
                                height: 22.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 3.0,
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
                                    'edit · ${remoteEdit.displayName}',
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontWeight: FontWeight.w600,
                                      color: resolvePeerHeaderColor(
                                        remoteEdit.peerColor,
                                      ),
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
              ],
              SizedBox(width: effectiveIsCompact ? 2.5 : 4.0),
              Container(width: 0.8, height: 18.0, color: studioTheme.divider),
              SizedBox(width: effectiveIsCompact ? 2.5 : 4.0),
              ConstrainedBox(
                constraints: BoxConstraints(
                  maxWidth:
                      effectiveIsCompact && headerConstraints.maxWidth.isFinite
                          ? math.max(120.0, headerConstraints.maxWidth * 0.72)
                          : double.infinity,
                ),
                child: SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      _buildCodePadModeControls(
                        studioTheme: studioTheme,
                        isLightMode: isLightMode,
                        isCompact: effectiveIsCompact,
                        showCodeFirstToggle:
                            MediaQuery.sizeOf(context).width >= 600.0,
                      ),
                      SizedBox(width: effectiveIsCompact ? 1.5 : 2.5),
                      Container(
                        width: 0.8,
                        height: 16.0,
                        color: studioTheme.divider,
                      ),
                      SizedBox(width: effectiveIsCompact ? 1.5 : 2.5),
                      Tooltip(
                        message:
                            'Inspect & Export Project File Tree (main.tona + tracks/)',
                        child: InkWell(
                          key: const Key('editor_project_tree_button'),
                          onTap:
                              () => unawaited(
                                showProjectFileTreeDialog(
                                  context,
                                  controller: widget.controller,
                                ),
                              ),
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            key: const Key('editor_project_tree_btn'),
                            width: 24.0,
                            height: 24.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.folderPresets,
                              size: 13.0,
                              color: studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                      SizedBox(width: effectiveIsCompact ? 1.0 : 2.0),
                      Tooltip(
                        message: 'Find & Replace (Cmd/Ctrl+F)',
                        child: InkWell(
                          key: const Key('editor_find_toggle_button'),
                          onTap: () {
                            if (_findBarVisible) {
                              _closeFindBar();
                            } else {
                              _openFindBar(showReplace: false);
                            }
                          },
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            width: 24.0,
                            height: 24.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color:
                                  _findBarVisible
                                      ? activeTabCyan.withValues(alpha: 0.14)
                                      : Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.search,
                              size: 12.5,
                              color:
                                  _findBarVisible
                                      ? activeTabCyan
                                      : studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                      SizedBox(width: effectiveIsCompact ? 1.0 : 2.0),
                      Tooltip(
                        message:
                            _wordWrapEnabled
                                ? 'Word Wrap: ON (Alt+Z · click for aligned horizontal scroll)'
                                : 'Word Wrap: OFF (Alt+Z · click to wrap lines)',
                        child: InkWell(
                          key: const Key('editor_word_wrap_toggle_button'),
                          onTap: () {
                            _rebuildEditor(
                              () => _wordWrapEnabled = !_wordWrapEnabled,
                            );
                          },
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            key: const Key('editor_word_wrap_toggle_btn'),
                            width: 24.0,
                            height: 24.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color:
                                  _wordWrapEnabled
                                      ? activeTabCyan.withValues(alpha: 0.14)
                                      : Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.wordWrap,
                              size: 13.0,
                              color:
                                  _wordWrapEnabled
                                      ? activeTabCyan
                                      : studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                      SizedBox(width: effectiveIsCompact ? 1.0 : 2.0),
                      Tooltip(
                        message: 'Format Script (Shift+Alt+F)',
                        child: InkWell(
                          key: AppConstants.formatCodeButtonKey,
                          onTap: widget.controller.formatScript,
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            key: const Key('editor_format_btn'),
                            width: 24.0,
                            height: 24.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.formatCode,
                              size: 13.0,
                              color: studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                      SizedBox(width: effectiveIsCompact ? 1.0 : 2.0),
                      Builder(
                        builder: (BuildContext context) {
                          final activeLavender =
                              isLightMode
                                  ? const Color(0xFF6D28D9)
                                  : AppConstants.accentLavender;
                          final model =
                              widget.controller.preferences.agent.modelName
                                  .trim();
                          final endpoint =
                              widget.controller.preferences.agent.endpointUrl
                                  .trim();
                          final hasAiModel =
                              (model.isNotEmpty &&
                                  model.toLowerCase() != 'auto' &&
                                  model.toLowerCase() != 'default') ||
                              endpoint.isNotEmpty ||
                              widget.controller.coProducerDrawerOpen;
                          final fgColor =
                              hasAiModel
                                  ? activeLavender
                                  : studioTheme.secondaryText;
                          return Tooltip(
                            message:
                                hasAiModel && model.isNotEmpty
                                    ? 'Ask AI about Code · $model (Cmd/Ctrl+I)'
                                    : 'Ask AI about Code (Cmd/Ctrl+I)',
                            child: InkWell(
                              key: const Key('editor_inline_agent_button'),
                              onTap: _openInlineAgentPrompt,
                              borderRadius: BorderRadius.circular(5.0),
                              child: Container(
                                key: const Key(
                                  'editor_inline_agent_prompt_button',
                                ),
                                height: 24.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 5.0,
                                ),
                                alignment: Alignment.center,
                                decoration: BoxDecoration(
                                  color:
                                      hasAiModel
                                          ? activeLavender.withValues(
                                            alpha: 0.16,
                                          )
                                          : Colors.transparent,
                                  borderRadius: BorderRadius.circular(5.0),
                                ),
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: <Widget>[
                                    TonaSvgIcon(
                                      TonaIcon.sparkles,
                                      size: 12.5,
                                      color: fgColor,
                                    ),
                                    const SizedBox(width: 2.5),
                                    Text(
                                      'AI',
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        height: 1.0,
                                        fontWeight: FontWeight.w700,
                                        color: fgColor,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          );
                        },
                      ),
                    ],
                  ),
                ),
              ),
            ],
          );
        },
      ),
    );
  }

  Widget _buildLineNumberGutter({
    required int effectiveLineCount,
    required double gutterWidth,
    required List<double> lineHeights,
    required List<double> firstRowHeights,
    required double singleRowHeight,
    required List<TonaDiagnostic> diagnostics,
    double bottomPadding = 8.0,
  }) {
    final diagByLine = <int, TonaDiagnostic>{
      for (final d in diagnostics) d.line: d,
    };
    final source = widget.controller.activeFileSourceCode;
    final peerColorByLine = <int, Color>{
      for (final peer in widget.controller.remotePeers)
        peer.resolveLineInSource(source): peer.peerColor,
      for (final frame in widget.controller.remotePresenceFrames)
        if (widget.controller.activeTrackFile == 'main.tona' ||
            frame.file == widget.controller.activeTrackFile)
          frame.cursorLine: frame.resolvedColor,
    };
    final commentByLine = <int, ReviewCommentThread>{
      for (final t in widget.controller.reviewCommentThreads)
        if (!t.isResolved &&
            t.line != null &&
            (t.filePath == null ||
                t.filePath == widget.controller.activeTrackFile ||
                t.filePath == 'main.tona'))
          t.line!: t,
    };

    final studioTheme = _effectiveEditorTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final activeError =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;
    final secRange = _activeSectionLineRange;
    final isPlaying = widget.controller.isPlaying;
    final sectionAccent =
        isPlaying
            ? (isLightMode ? const Color(0xFF15803D) : AppConstants.statusGreen)
            : activeCyan;
    return Listener(
      onPointerSignal: (PointerSignalEvent event) {
        if (event is PointerScrollEvent && _editorVerticalScroll.hasClients) {
          final pos = _editorVerticalScroll.position;
          final next = (pos.pixels + event.scrollDelta.dy).clamp(
            0.0,
            pos.maxScrollExtent,
          );
          if ((next - pos.pixels).abs() > 0.25) {
            _editorVerticalScroll.jumpTo(next);
          }
        }
      },
      child: Container(
        key: const Key('editor_line_number_gutter'),
        width: gutterWidth,
        color: studioTheme.surface,
        padding: const EdgeInsets.only(top: 6.0),
        child: TonaNoScrollbar(
          child: ListView.builder(
            controller: _gutterVerticalScroll,
            padding: EdgeInsets.only(bottom: bottomPadding),
            physics: const NeverScrollableScrollPhysics(),
            itemCount: effectiveLineCount,
            itemBuilder: (BuildContext context, int index) {
              final lineNum = index + 1;
              final isActive = lineNum == widget.controller.activeLineNumber;
              final isInActiveSection =
                  secRange != null &&
                  lineNum >= secRange.$1 &&
                  lineNum <= secRange.$2;
              final diag = diagByLine[lineNum];
              final remotePeerColor = peerColorByLine[lineNum];
              final effectiveRemotePeerColor =
                  (isLightMode &&
                          remotePeerColor != null &&
                          remotePeerColor.computeLuminance() > 0.35)
                      ? Color.lerp(
                        remotePeerColor,
                        const Color(0xFF0F172A),
                        0.42,
                      )!
                      : remotePeerColor;
              final commentThread = commentByLine[lineNum];
              final relativeMode =
                  widget.controller.preferencesVm.editorRelativeLineNumbers;
              final activeLine =
                  widget.controller.activeLineNumber > 0
                      ? widget.controller.activeLineNumber
                      : 1;
              final lineDisplay =
                  relativeMode ? '${(lineNum - activeLine).abs()}' : '$lineNum';
              final rowHeight =
                  index < lineHeights.length
                      ? lineHeights[index]
                      : singleRowHeight;
              final firstVisualH = math.min(
                rowHeight,
                index < firstRowHeights.length
                    ? firstRowHeights[index]
                    : singleRowHeight,
              );
              final badgeTopPad = math.max(0.0, (firstVisualH - 14.0) * 0.5);

              final rowChild = Container(
                key: Key('editor_gutter_row_$lineNum'),
                height: rowHeight,
                alignment: Alignment.topRight,
                padding: EdgeInsets.only(top: badgeTopPad),
                decoration: BoxDecoration(
                  color:
                      commentThread != null
                          ? activeAmber.withValues(alpha: 0.16)
                          : remotePeerColor != null
                          ? effectiveRemotePeerColor!.withValues(alpha: 0.14)
                          : isInActiveSection
                          ? sectionAccent.withValues(
                            alpha: isPlaying ? 0.16 : 0.08,
                          )
                          : isActive
                          ? activeCyan.withValues(
                            alpha: isLightMode ? 0.14 : 0.10,
                          )
                          : Colors.transparent,
                  border:
                      remotePeerColor != null
                          ? Border(
                            left: BorderSide(
                              color: effectiveRemotePeerColor!,
                              width: 0.8,
                            ),
                          )
                          : (isInActiveSection && commentThread == null)
                          ? Border(
                            left: BorderSide(color: sectionAccent, width: 2.5),
                          )
                          : (isActive && commentThread == null)
                          ? Border(
                            left: BorderSide(color: activeCyan, width: 0.8),
                          )
                          : null,
                ),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.end,
                  children: <Widget>[
                    if (commentThread != null)
                      Container(
                        key: Key(
                          'editor_gutter_comment_pin_${commentThread.id}',
                        ),
                        width: 14.0,
                        height: 14.0,
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.transparent,
                            width: 0.8,
                          ),
                        ),
                        child: TonaSvgIcon(
                          TonaIcon.chatBubble,
                          size: 8.5,
                          color: activeAmber,
                        ),
                      )
                    else if (diag != null)
                      TonaSvgIcon(
                        TonaIcon.circle,
                        size: 5.5,
                        color: diag.isError ? activeError : activeAmber,
                      )
                    else if (remotePeerColor != null)
                      Container(
                        key: Key('editor_gutter_peer_pin_$lineNum'),
                        width: 14.0,
                        height: 14.0,
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.transparent,
                            width: 0.8,
                          ),
                        ),
                        child: TonaSvgIcon(
                          TonaIcon.userPin,
                          size: 8.5,
                          color: effectiveRemotePeerColor,
                        ),
                      ),
                    if (commentThread != null ||
                        diag != null ||
                        remotePeerColor != null)
                      const SizedBox(width: 2.0),
                    Flexible(
                      child: Container(
                        key: Key('editor_gutter_line_badge_$lineNum'),
                        height: 14.0,
                        padding: const EdgeInsets.symmetric(horizontal: 3.0),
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
                            lineDisplay,
                            maxLines: 1,
                            overflow: TextOverflow.clip,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  commentThread != null
                                      ? activeAmber
                                      : (effectiveRemotePeerColor ??
                                          (isInActiveSection
                                              ? sectionAccent
                                              : (isActive
                                                  ? activeCyan
                                                  : studioTheme
                                                      .secondaryText))),
                              fontWeight:
                                  (isActive ||
                                          isInActiveSection ||
                                          remotePeerColor != null ||
                                          commentThread != null)
                                      ? FontWeight.w700
                                      : FontWeight.w400,
                            ),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 2.5),
                  ],
                ),
              );
              if (commentThread != null) {
                return TonaZeroLatencyTap.ink(
                  gestureKey: Key('editor_gutter_comment_pin_line_$lineNum'),
                  onTap:
                      () =>
                          widget.controller.activeOpenCommentThreadId =
                              commentThread.id,
                  onDoubleTap:
                      () => widget.controller.resolveReviewComment(
                        commentThread.id,
                      ),
                  child: rowChild,
                );
              }
              return TonaZeroLatencyTap.ink(
                gestureKey: Key('editor_gutter_line_tap_$lineNum'),
                onTap:
                    () => showInlineElementCommentDialog(
                      context,
                      controller: widget.controller,
                      elementKind: 'code_line',
                      elementId:
                          '${widget.controller.activeTrackFile}:$lineNum',
                      explicitLine: lineNum,
                    ),
                onDoubleTap: () => widget.controller.updateCursorOffset(0),
                child: rowChild,
              );
            },
          ),
        ),
      ),
    );
  }
}

class _HorizontalEditorTabStrip extends StatefulWidget {
  const _HorizontalEditorTabStrip({
    required this.activeIndex,
    required this.tabCount,
    required this.child,
  });

  final int activeIndex;
  final int tabCount;
  final Widget child;

  @override
  State<_HorizontalEditorTabStrip> createState() =>
      _HorizontalEditorTabStripState();
}

class _HorizontalEditorTabStripState extends State<_HorizontalEditorTabStrip> {
  final ScrollController _scrollController = ScrollController();

  @override
  void didUpdateWidget(covariant _HorizontalEditorTabStrip oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.activeIndex != oldWidget.activeIndex ||
        widget.tabCount != oldWidget.tabCount) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted || !_scrollController.hasClients) return;
        final pos = _scrollController.position;
        if (pos.maxScrollExtent <= 0.0 || widget.tabCount <= 0) return;
        if (widget.activeIndex <= 0) {
          _scrollController.jumpTo(0.0);
        } else if (widget.activeIndex >= widget.tabCount - 1) {
          _scrollController.jumpTo(pos.maxScrollExtent);
        } else {
          final frac = widget.activeIndex / math.max(1, widget.tabCount - 1);
          final target = (pos.maxScrollExtent * frac).clamp(
            0.0,
            pos.maxScrollExtent,
          );
          if ((target - pos.pixels).abs() > pos.viewportDimension * 0.45) {
            _scrollController.jumpTo(target);
          }
        }
      });
    }
  }

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => GestureDetector(
    behavior: HitTestBehavior.translucent,
    excludeFromSemantics: true,
    onHorizontalDragUpdate: (DragUpdateDetails d) {
      if (!_scrollController.hasClients) return;
      final pos = _scrollController.position;
      _scrollController.jumpTo(
        (pos.pixels - d.delta.dx).clamp(0.0, pos.maxScrollExtent),
      );
    },
    child: ScrollConfiguration(
      behavior: ScrollConfiguration.of(context).copyWith(scrollbars: false),
      child: SingleChildScrollView(
        controller: _scrollController,
        scrollDirection: Axis.horizontal,
        physics: const ClampingScrollPhysics(),
        child: widget.child,
      ),
    ),
  );
}
