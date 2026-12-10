part of 'bottom_detail_tray.dart';

extension _BottomDetailTrayHeaderPart on BottomDetailTrayState {
  Widget _buildResizeHandle(StudioThemeData theme) => Listener(
    onPointerDown: (PointerDownEvent event) {
      _dragStartY = event.position.dy;
      _dragStartHeight = _height;
    },
    child: GestureDetector(
      key: BottomDetailTrayKeys.resizeHandle,
      behavior: HitTestBehavior.opaque,
      onVerticalDragStart: (DragStartDetails details) {
        if (_dragStartY == 0.0) {
          _dragStartY = details.globalPosition.dy;
          _dragStartHeight = _height;
        }
      },
      onVerticalDragUpdate:
          (DragUpdateDetails details) => _updateHeight(
            _dragStartHeight + (_dragStartY - details.globalPosition.dy),
          ),
      onVerticalDragEnd: (DragEndDetails _) => _dragStartY = 0.0,
      onVerticalDragCancel: () => _dragStartY = 0.0,
      onDoubleTap: () => _updateHeight(widget.defaultHeight),
      child: MouseRegion(
        cursor: SystemMouseCursors.resizeUpDown,
        child: Container(
          height: 5.0,
          width: double.infinity,
          color: Colors.transparent,
          alignment: Alignment.center,
          child: Container(
            key: const Key('bottom_detail_resize_grip_pill'),
            width: 32.0,
            height: 3.5,
            decoration: BoxDecoration(
              color: theme.interactiveSurface,
              borderRadius: BorderRadius.circular(1.75),
            ),
          ),
        ),
      ),
    ),
  );

  Widget _buildHeaderBar(StudioThemeData theme) => LayoutBuilder(
    builder: (BuildContext context, BoxConstraints constraints) {
      final isCompactHeader = constraints.maxWidth < 960.0;
      final showInlineDetailTabs = constraints.maxWidth >= 680.0;
      return Container(
        height: widget.isShellEmbedded ? 28.0 : 22.0,
        padding: EdgeInsets.symmetric(horizontal: isCompactHeader ? 6.0 : 8.0),
        decoration: BoxDecoration(
          color: theme.card,
          border: Border(bottom: BorderSide(color: theme.divider, width: 0.8)),
        ),
        child: Row(
          children: <Widget>[
            Expanded(
              child: SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                padding: const EdgeInsets.only(right: 8.0),
                child: _buildTabPills(
                  compact: isCompactHeader,
                  showInlineDetailTabs: showInlineDetailTabs,
                ),
              ),
            ),
            SizedBox(width: isCompactHeader ? 4.0 : 8.0),
            _buildActiveContextPill(compact: isCompactHeader),
            const SizedBox(width: 6.0),
            if (widget.isShellEmbedded)
              Tooltip(
                message: 'Hide Editor',
                child: TonaZeroLatencyTap.ink(
                  gestureKey: BottomDetailTrayKeys.collapseBtn,
                  onTap: () {
                    widget.controller.dockingEngine.toggleBottomCollapsed();
                    widget.controller.notifyStudioChanged();
                  },
                  borderRadius: BorderRadius.circular(5.0),
                  child: SizedBox(
                    width: 24.0,
                    height: 22.0,
                    child: Center(
                      child: TonaSvgIcon(
                        TonaIcon.chevronDown,
                        size: 11.0,
                        color: theme.secondaryText,
                      ),
                    ),
                  ),
                ),
              )
            else
              _buildCollapseButton(),
          ],
        ),
      );
    },
  );

  Widget _buildTabPills({
    bool compact = false,
    bool showInlineDetailTabs = true,
  }) {
    Widget patternSubPills() => Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        _buildInlinePatternSubPill(
          key: BottomDetailTrayKeys.patternSubModePianoRoll,
          workbenchKey: const Key('workbench_tab_piano_roll'),
          studioKey: const Key('studio_tab_pianoRoll'),
          label: 'Notes',
          mode: PatternSubMode.pianoRoll,
          compact: compact,
        ),
        _buildInlinePatternSubPill(
          key: BottomDetailTrayKeys.patternSubModeDrumMatrix,
          workbenchKey: const Key('workbench_tab_drum_matrix'),
          studioKey: const Key('studio_tab_drumMatrix'),
          label: 'Drums',
          mode: PatternSubMode.drumMatrix,
          compact: compact,
        ),
      ],
    );
    if (widget.isShellEmbedded) {
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          _buildCanonicalTabButton(BottomDetailTab.devices, compact: compact),
          patternSubPills(),
          if (showInlineDetailTabs) ...<Widget>[
            _buildCanonicalTabButton(BottomDetailTab.audio, compact: compact),
            if (_auxiliaryWorkbenchTab == null &&
                _activeTab == BottomDetailTab.video)
              _buildCanonicalTabButton(BottomDetailTab.video, compact: compact),
            if (_auxiliaryWorkbenchTab == null &&
                _activeTab == BottomDetailTab.automation)
              _buildCanonicalTabButton(
                BottomDetailTab.automation,
                compact: compact,
              ),
            _buildShellAuxiliaryMoreMenuButton(compact: compact),
          ] else
            _buildShellMoreMenuButton(compact: compact),
        ],
      );
    }
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        for (final BottomDetailTab tab in BottomDetailTab.values) ...<Widget>[
          _buildCanonicalTabButton(tab, compact: compact),
          if (tab == BottomDetailTab.pattern) patternSubPills(),
        ],
      ],
    );
  }

  Widget _buildShellAuxiliaryMoreMenuButton({bool compact = false}) {
    final studioTheme = _effectiveTrayTheme(context);
    final isLightMode = _isTrayLightTheme(studioTheme);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final String? activeAuxLabel = switch (_auxiliaryWorkbenchTab) {
      StudioWorkbenchTab.fxAndPunchIn => 'Punch-In',
      StudioWorkbenchTab.arranger => 'Sections',
      StudioWorkbenchTab.moduleLibrary => 'Library',
      _ => null,
    };
    final isAuxActive = activeAuxLabel != null;
    PopupMenuItem<String> auxItem(
      Key key,
      String val,
      StudioWorkbenchTab tab,
      String label,
    ) => PopupMenuItem<String>(
      key: key,
      value: val,
      height: 32.0,
      child: _buildMoreMenuRow(
        studioTheme,
        tab.icon,
        label,
        _auxiliaryWorkbenchTab == tab,
      ),
    );
    return PopupMenuButton<String>(
      key: const Key('bottom_detail_more_menu'),
      tooltip: 'More Tools',
      padding: EdgeInsets.zero,
      color: studioTheme.card,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: studioTheme.divider, width: 0.8),
      ),
      onSelected: (String value) {
        if (value == 'video') {
          setTab(BottomDetailTab.video);
          return;
        }
        if (value == 'automation') {
          setTab(BottomDetailTab.automation);
          return;
        }
        final StudioWorkbenchTab? nextTab = switch (value) {
          'punch_in' => StudioWorkbenchTab.fxAndPunchIn,
          'sections' => StudioWorkbenchTab.arranger,
          'library' => StudioWorkbenchTab.moduleLibrary,
          _ => null,
        };
        if (nextTab != null) {
          _updateTrayState(() => _auxiliaryWorkbenchTab = nextTab);
          _lastWorkbenchTab = nextTab;
          widget.controller.selectWorkbenchTab(nextTab);
        }
      },
      itemBuilder:
          (BuildContext _) => <PopupMenuEntry<String>>[
            PopupMenuItem<String>(
              key: BottomDetailTrayKeys.tabVideo,
              value: 'video',
              height: 32.0,
              child: _buildMoreMenuRow(
                studioTheme,
                BottomDetailTab.video.icon,
                'Video Visualizer',
                _auxiliaryWorkbenchTab == null &&
                    _activeTab == BottomDetailTab.video,
              ),
            ),
            PopupMenuItem<String>(
              key: BottomDetailTrayKeys.tabAutomation,
              value: 'automation',
              height: 32.0,
              child: _buildMoreMenuRow(
                studioTheme,
                BottomDetailTab.automation.icon,
                'Automation',
                _auxiliaryWorkbenchTab == null &&
                    _activeTab == BottomDetailTab.automation,
              ),
            ),
            const PopupMenuDivider(height: 8.0),
            auxItem(
              const Key('workbench_tab_fx_and_punch_in'),
              'punch_in',
              StudioWorkbenchTab.fxAndPunchIn,
              'Punch-In FX',
            ),
            auxItem(
              const Key('workbench_tab_arranger'),
              'sections',
              StudioWorkbenchTab.arranger,
              'Song Sections',
            ),
            auxItem(
              const Key('workbench_tab_module_library'),
              'library',
              StudioWorkbenchTab.moduleLibrary,
              'Module Library',
            ),
          ],
      child: Container(
        height: widget.isShellEmbedded ? 22.0 : 18.0,
        margin: EdgeInsets.only(right: compact ? 1.5 : 4.0),
        padding: EdgeInsets.symmetric(horizontal: compact ? 5.0 : 7.0),
        decoration: BoxDecoration(
          color:
              isAuxActive
                  ? activeCyan.withValues(alpha: isLightMode ? 0.16 : 0.22)
                  : Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color: isAuxActive ? activeCyan : Colors.transparent,
            width: 0.8,
          ),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text(
                isAuxActive ? 'More · $activeAuxLabel' : 'More',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: isAuxActive ? FontWeight.w700 : FontWeight.w500,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: isAuxActive ? activeCyan : studioTheme.secondaryText,
                ),
              ),
              const SizedBox(width: 2.0),
              TonaSvgIcon(
                TonaIcon.chevronDown,
                size: 10.0,
                color: isAuxActive ? activeCyan : studioTheme.secondaryText,
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildCanonicalTabButton(BottomDetailTab tab, {bool compact = false}) {
    final isSelected =
        _auxiliaryWorkbenchTab == null &&
        _activeTab == tab &&
        (_isExpanded || widget.isShellEmbedded);
    final pillHeight = widget.isShellEmbedded ? 22.0 : 18.0;
    final Key tabKey = switch (tab) {
      BottomDetailTab.devices => BottomDetailTrayKeys.tabDevices,
      BottomDetailTab.pattern => BottomDetailTrayKeys.tabPattern,
      BottomDetailTab.audio => BottomDetailTrayKeys.tabAudio,
      BottomDetailTab.video => BottomDetailTrayKeys.tabVideo,
      BottomDetailTab.automation => BottomDetailTrayKeys.tabAutomation,
    };
    final studioTheme = _effectiveTrayTheme(context);
    final isLightMode = _isTrayLightTheme(studioTheme);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final fg = isSelected ? activeCyan : studioTheme.secondaryText;
    Widget pill = Container(
      key: Key('bottom_detail_tab_badge_${tab.name}'),
      height: pillHeight,
      margin: EdgeInsets.only(right: compact ? 1.5 : 4.0),
      padding: EdgeInsets.symmetric(horizontal: compact ? 4.5 : 8.0),
      decoration: BoxDecoration(
        color:
            isSelected
                ? activeCyan.withValues(alpha: isLightMode ? 0.16 : 0.24)
                : Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(
          color: isSelected ? activeCyan : Colors.transparent,
          width: 0.8,
        ),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            TonaSvgIcon(tab.icon, size: 11.0, color: fg),
            SizedBox(width: compact ? 3.0 : 4.0),
            Text(
              tab.label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: isSelected ? FontWeight.w700 : FontWeight.w500,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: fg,
              ),
            ),
          ],
        ),
      ),
    );
    if (tab == BottomDetailTab.audio) {
      pill = KeyedSubtree(
        key: const Key('workbench_tab_sampler_chops'),
        child: KeyedSubtree(
          key: const Key('studio_tab_samplerChops'),
          child: pill,
        ),
      );
    }
    return Semantics(
      button: true,
      selected: isSelected,
      label: tab.label,
      child: InkWell(
        key: tabKey,
        onTap: () => setTab(tab),
        borderRadius: BorderRadius.circular(5.0),
        child: ExcludeSemantics(child: pill),
      ),
    );
  }

  Widget _buildInlinePatternSubPill({
    required Key key,
    required Key workbenchKey,
    required Key studioKey,
    required String label,
    required PatternSubMode mode,
    bool compact = false,
  }) {
    final studioTheme = _effectiveTrayTheme(context);
    final isLightMode = _isTrayLightTheme(studioTheme);
    final isActive =
        _auxiliaryWorkbenchTab == null &&
        _activeTab == BottomDetailTab.pattern &&
        _patternSubMode == mode;
    final accent =
        mode == PatternSubMode.pianoRoll
            ? (isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan)
            : (isLightMode
                ? const Color(0xFFB45309)
                : AppConstants.accentAmber);
    return Semantics(
      button: true,
      selected: isActive,
      label: label,
      child: InkWell(
        key: key,
        onTap: () => setPatternSubMode(mode),
        borderRadius: BorderRadius.circular(5.0),
        child: ExcludeSemantics(
          child: KeyedSubtree(
            key: workbenchKey,
            child: KeyedSubtree(
              key: studioKey,
              child: Container(
                height: widget.isShellEmbedded ? 22.0 : 18.0,
                margin: EdgeInsets.only(right: compact ? 2.0 : 4.0),
                padding: EdgeInsets.symmetric(horizontal: compact ? 4.5 : 6.0),
                decoration: BoxDecoration(
                  color:
                      isActive
                          ? accent.withValues(alpha: isLightMode ? 0.16 : 0.22)
                          : Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color: isActive ? accent : Colors.transparent,
                    width: 0.8,
                  ),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    label,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: isActive ? FontWeight.w700 : FontWeight.w500,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: isActive ? accent : studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildActiveContextPill({bool compact = false}) {
    final studioTheme = _effectiveTrayTheme(context);
    final strips = widget.controller.arrangementTrackStrips;
    final sel = widget.controller.selectedInstrumentId;
    final fallback =
        _auxiliaryWorkbenchTab == null
            ? (_activeTab == BottomDetailTab.pattern &&
                    _patternSubMode == PatternSubMode.pianoRoll
                ? widget.controller.activeMelodicSequence?.instrumentId
                : (_activeTab == BottomDetailTab.audio
                    ? widget.controller.activeSampleChop?.instrumentId
                    : null))
            : null;
    final activeTrack =
        (sel != null && sel.isNotEmpty)
            ? sel
            : ((fallback != null && fallback.isNotEmpty)
                ? fallback
                : (widget.controller.selectedArrangementTrackId ??
                    (strips.isNotEmpty ? strips.first.trackId : '')));
    final matchedStrip =
        strips
            .where((s) => s.trackId == activeTrack || s.name == activeTrack)
            .firstOrNull;
    final rawDotColor = matchedStrip?.color ?? studioTheme.mutedText;
    final dotColor =
        (_isTrayLightTheme(studioTheme) &&
                rawDotColor.computeLuminance() > 0.35)
            ? Color.lerp(rawDotColor, const Color(0xFF0F172A), 0.42)!
            : rawDotColor;
    final hideTrack =
        strips.isEmpty ||
        (_auxiliaryWorkbenchTab == null &&
            (_activeTab == BottomDetailTab.devices ||
                (_activeTab == BottomDetailTab.pattern &&
                    _patternSubMode == PatternSubMode.drumMatrix))) ||
        activeTrack.isEmpty;
    const clearDeco = BoxDecoration(
      color: Colors.transparent,
      borderRadius: BorderRadius.all(Radius.circular(5.0)),
      border: Border.fromBorderSide(
        BorderSide(color: Colors.transparent, width: 0.8),
      ),
    );
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: () => widget.controller.selectTrackByIndex(0),
      child: Container(
        key: const Key('bottom_detail_context_pill'),
        decoration: clearDeco,
        child: Container(
          key: const Key('bottom_detail_active_context_pill'),
          height: widget.isShellEmbedded ? 22.0 : 18.0,
          padding: EdgeInsets.symmetric(
            horizontal: hideTrack ? 0.0 : (compact ? 5.0 : 6.0),
          ),
          decoration: clearDeco,
          child:
              hideTrack
                  ? const SizedBox.shrink()
                  : Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        Container(
                          width: 5.5,
                          height: 5.5,
                          decoration: BoxDecoration(
                            color: dotColor,
                            shape: BoxShape.circle,
                          ),
                        ),
                        const SizedBox(width: 4.0),
                        Text(
                          activeTrack,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: studioTheme.mutedText,
                          ),
                        ),
                      ],
                    ),
                  ),
        ),
      ),
    );
  }

  Widget _buildCollapseButton() {
    final studioTheme = _effectiveTrayTheme(context);
    final isLightMode = _isTrayLightTheme(studioTheme);
    return TonaZeroLatencyTap.ink(
      gestureKey: BottomDetailTrayKeys.collapseBtn,
      onTap: toggleCollapse,
      onDoubleTap: () {
        _updateHeight(widget.defaultHeight);
        if (!_isExpanded) toggleCollapse();
      },
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        width: 18.0,
        height: 18.0,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: Colors.transparent, width: 0.8),
        ),
        child: TonaSvgIcon(
          _isExpanded ? TonaIcon.chevronDown : TonaIcon.chevronUp,
          size: 11.0,
          color:
              isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan,
        ),
      ),
    );
  }
}
