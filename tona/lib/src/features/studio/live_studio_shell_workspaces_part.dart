part of 'live_studio_app_shell.dart';

/// Workstation center/bottom zone builders, desktop/tablet workspace layouts,
/// right dock drop zone, and Info View HUD bar on [_TonaLiveStudioAppState].
extension _TonaStudioShellWorkspacesExt on _TonaLiveStudioAppState {
  Widget _buildCenterAndBottomZones({
    required StudioThemeData studioTheme,
    required bool isTablet,
    required bool isCodeInRightZone,
  }) => DragTarget<StudioPanelId>(
    key: const Key('dock_zone_target_bottom'),
    onAcceptWithDetails:
        (DragTargetDetails<StudioPanelId> d) => controller.dockingEngine
            .dockPanel(d.data, DockZoneId.bottomDetailSecondary),
    builder: (BuildContext context, _, _) {
      final showCenterCodeDrawer =
          (controller.codeDrawerVisible || (!isTablet && _autoDesktopCode)) &&
          !(isTablet && _autoDesktopCode) &&
          !isCodeInRightZone &&
          !controller.inPlaceMixerVisible &&
          !controller.sessionMatrixMode;
      if (!isTablet && _autoDesktopCode && !controller.codeDrawerVisible) {
        SchedulerBinding.instance.addPostFrameCallback((_) {
          if (mounted && _autoDesktopCode && !controller.codeDrawerVisible) {
            _setAutoCodeVisible(true);
          }
        });
      }
      return LayoutBuilder(
        builder: (BuildContext context, BoxConstraints zoneConstraints) {
          final totalAvailableHeight = zoneConstraints.maxHeight;
          final hasBoundedHeight =
              totalAvailableHeight.isFinite && totalAvailableHeight > 260.0;
          final maxBottom =
              hasBoundedHeight
                  ? (totalAvailableHeight - 140.0).clamp(
                    DockingLayoutEngine.minBottomHeight,
                    DockingLayoutEngine.maxBottomHeight,
                  )
                  : DockingLayoutEngine.maxBottomHeight;
          final baseBottom = controller.dockingEngine.bottomHeight;
          final desiredBottom =
              (isTablet && totalAvailableHeight >= 900.0)
                  ? math.max(baseBottom, 340.0)
                  : (hasBoundedHeight &&
                          showCenterCodeDrawer &&
                          totalAvailableHeight < 680.0
                      ? math.min(
                        baseBottom,
                        DockingLayoutEngine.minBottomHeight,
                      )
                      : (hasBoundedHeight && totalAvailableHeight < 460.0
                          ? math.min(
                            baseBottom,
                            DockingLayoutEngine.minBottomHeight,
                          )
                          : (hasBoundedHeight && totalAvailableHeight < 700.0
                              ? math.min(
                                baseBottom,
                                (totalAvailableHeight * 0.38).clamp(
                                  165.0,
                                  240.0,
                                ),
                              )
                              : baseBottom)));
          final resolvedBottomHeight = desiredBottom.clamp(
            DockingLayoutEngine.minBottomHeight,
            maxBottom,
          );
          final Widget bottomContent = RepaintBoundary(
            child: BottomDetailTray(
              controller: controller,
              trayController: _bottomTrayController,
              studioTheme: studioTheme,
              isShellEmbedded: true,
            ),
          );

          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Expanded(
                child:
                    showCenterCodeDrawer
                        ? (controller.isCodeFirstMode
                            ? _buildCodeDrawerWithTrackTabs()
                            : (zoneConstraints.maxWidth >=
                                    (_autoDesktopCode ? 860.0 : 720.0)
                                ? () {
                                  const splitterWidth = 6.0;
                                  final splitWidth = math.max(
                                    0.0,
                                    zoneConstraints.maxWidth - splitterWidth,
                                  );
                                  final minPane = math.min(
                                    220.0,
                                    splitWidth * 0.5,
                                  );
                                  final maxTimeline = math.max(
                                    minPane,
                                    splitWidth - minPane,
                                  );
                                  final timelineWidth = (splitWidth *
                                          controller
                                              .dockingEngine
                                              .codeSplitRatio)
                                      .clamp(minPane, maxTimeline);
                                  return Row(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.stretch,
                                    children: <Widget>[
                                      SizedBox(
                                        width: timelineWidth,
                                        child: RepaintBoundary(
                                          child: CenterPrimaryWorkspace(
                                            controller: controller,
                                            isTablet: isTablet,
                                            isShellEmbedded: true,
                                            enableStandaloneShortcuts: false,
                                            scrollController:
                                                _timelineScrollController,
                                          ),
                                        ),
                                      ),
                                      ZoneSplitterBar(
                                        splitterKey: const Key(
                                          'zone_splitter_code_timeline',
                                        ),
                                        axis: Axis.horizontal,
                                        onDragStateChanged:
                                            controller
                                                .dockingEngine
                                                .setDraggingSplitter,
                                        onDelta:
                                            (double dx) => controller
                                                .dockingEngine
                                                .resizeCodeTimelineSplit(
                                                  deltaPx: dx,
                                                  totalWidth: splitWidth,
                                                ),
                                        onDoubleTapReset:
                                            () => controller.dockingEngine
                                                .setCodeSplitRatio(
                                                  DockingLayoutEngine
                                                      .defaultCodeSplitRatio,
                                                ),
                                      ),
                                      Expanded(
                                        child: RepaintBoundary(
                                          child:
                                              _buildCodeDrawerWithTrackTabs(),
                                        ),
                                      ),
                                    ],
                                  );
                                }()
                                : (!isTablet && _autoDesktopCode
                                    ? CenterPrimaryWorkspace(
                                      controller: controller,
                                      isTablet: isTablet,
                                      isShellEmbedded: true,
                                      enableStandaloneShortcuts: false,
                                      scrollController:
                                          _timelineScrollController,
                                    )
                                    : _buildCodeDrawerWithTrackTabs())))
                        : CenterPrimaryWorkspace(
                          controller: controller,
                          isTablet: isTablet,
                          isShellEmbedded: true,
                          enableStandaloneShortcuts: false,
                          scrollController: _timelineScrollController,
                        ),
              ),
              ZoneSplitterBar(
                splitterKey: const Key('zone_splitter_bottom'),
                axis: Axis.vertical,
                onDragStateChanged:
                    controller.dockingEngine.setDraggingSplitter,
                onDelta:
                    (double dy) => controller.dockingEngine.resizeBottomZone(
                      controller.dockingEngine.bottomHeight - dy,
                    ),
                onDoubleTapReset:
                    controller.dockingEngine.resetSplitterDefaults,
              ),
              // Bottom Studio Detail & Hardware Device Dock (sized by DockingLayoutEngine.bottomHeight)
              if (!controller.dockingEngine.isBottomCollapsed &&
                  hasBoundedHeight &&
                  !(totalAvailableHeight.isFinite &&
                      totalAvailableHeight < 480.0 &&
                      (controller.sessionMatrixMode ||
                          controller.videoStageMode ||
                          controller.inPlaceMixerVisible ||
                          controller.horizontalMixerDockMode)))
                SizedBox(
                  height:
                      (_keyboardMidiInputRouter.isArmed &&
                              _keyboardMidiInputRouter.explicitlyArmedByUser &&
                              totalAvailableHeight < 520.0)
                          ? math.max(
                            DockingLayoutEngine.minBottomHeight,
                            resolvedBottomHeight - 86.0,
                          )
                          : resolvedBottomHeight,
                  child: bottomContent,
                ),
              if (_keyboardMidiInputRouter.isArmed &&
                  _keyboardMidiInputRouter.explicitlyArmedByUser &&
                  (!totalAvailableHeight.isFinite ||
                      totalAvailableHeight > 220.0))
                MusicalTypingKeyboardWidget(
                  key: const Key('studio_computer_midi_keyboard_deck'),
                  router: _keyboardMidiInputRouter,
                  compact: true,
                ),
            ],
          );
        },
      );
    },
  );

  Widget _buildInfoViewHudBar(StudioThemeData studioTheme) {
    _arrangerOwnerController[controller.arranger] = controller;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    return ValueListenableBuilder<String>(
      valueListenable: controller.preferencesVm.hoverInfoNotifier,
      builder: (BuildContext context, String hoverText, _) {
        final hasHover = hoverText.trim().isNotEmpty;
        if (!hasHover) {
          return const SizedBox.shrink(key: AppConstants.infoViewHudKey);
        }
        return Container(
          key: AppConstants.infoViewHudKey,
          height: 22.0,
          color: studioTheme.surface,
          padding: const EdgeInsets.symmetric(horizontal: 10.0),
          child: Row(
            children: <Widget>[
              TonaSvgIcon(
                TonaIcon.info,
                size: 11.5,
                color:
                    isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan,
              ),
              const SizedBox(width: 6.0),
              Expanded(
                child: Text(
                  hoverText,
                  key: const Key('info_view_hud_text_label'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: studioTheme.primaryText,
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Future<void> _openWebWasmPluginLoaderModal() async {
    if (!mounted) return;
    final BuildContext ctx = _resolveModalNavigatorContext();
    if (!ctx.mounted || Navigator.maybeOf(ctx) == null) return;
    await PreferencesModal.show(
      ctx,
      currentPreferences: controller.preferences,
      onSavePreferences: controller.updatePreferences,
      controller: controller,
      initialTabName: 'plugins',
    );
    _restoreShellFocusAfterDialog();
  }

  Widget _buildDesktopWorkspace({
    required StudioThemeData studioTheme,
    required bool isCodeInRightZone,
  }) {
    final de = controller.dockingEngine;
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints desktopBox) {
        final desktopW =
            desktopBox.maxWidth.isFinite
                ? desktopBox.maxWidth
                : MediaQuery.sizeOf(context).width;
        final showRightCode = isCodeInRightZone && controller.codeDrawerVisible;
        final isRightInspectorOpen =
            !showRightCode &&
            (!de.isRightCollapsed || controller.coProducerDrawerOpen);
        final isLeftOpen = !de.isLeftCollapsed;
        final leftW = de.resolveLeftWidth(
          desktopWidth: desktopW,
          isRightOpen: isRightInspectorOpen,
        );
        return Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            if (isLeftOpen) ...<Widget>[
              SizedBox(
                width: leftW,
                child: RepaintBoundary(
                  child: LeftCollapsibleBrowser(
                    controller: controller,
                    width: leftW,
                    initialExpanded: true,
                    onToggleCollapse: de.toggleLeftCollapsed,
                    onOpenWebWasmPluginLoader:
                        () => unawaited(_openWebWasmPluginLoaderModal()),
                  ),
                ),
              ),
              ZoneSplitterBar(
                splitterKey: const Key('zone_splitter_browser'),
                axis: Axis.horizontal,
                onDragStateChanged: de.setDraggingSplitter,
                onDelta: (double dx) => de.resizeLeftZone(de.leftWidth + dx),
                onDoubleTapReset: de.resetSplitterDefaults,
              ),
            ] else
              Tooltip(
                message:
                    'Open Browser (${KeymapController.formatDisplayChord('Meta+KeyB')})',
                child: TonaZeroLatencyTap.ink(
                  gestureKey: const Key(
                    'left_browser_collapsed_expand_rail_button',
                  ),
                  onTap: de.toggleLeftCollapsed,
                  onDoubleTap: () {
                    de.setLeftCollapsed(false);
                    de.resetSplitterDefaults();
                  },
                  child: Container(
                    width: 26.0,
                    decoration: BoxDecoration(
                      color: studioTheme.surface,
                      border: Border(
                        right: BorderSide(
                          color: studioTheme.divider,
                          width: 0.8,
                        ),
                      ),
                    ),
                    child: Column(
                      mainAxisAlignment: MainAxisAlignment.start,
                      children: <Widget>[
                        Container(
                          key: const Key('left_browser_collapsed_expand_badge'),
                          width: 20.0,
                          height: 20.0,
                          margin: const EdgeInsets.only(top: 6.0),
                          alignment: Alignment.center,
                          decoration: _kShellTransparentBadgeDeco,
                          child: TonaSvgIcon(
                            TonaIcon.sidebarLeft,
                            size: 13.0,
                            color: studioTheme.secondaryText,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            Expanded(
              flex: 6,
              child: _buildCenterAndBottomZones(
                studioTheme: studioTheme,
                isTablet: false,
                isCodeInRightZone: isCodeInRightZone,
              ),
            ),
            if (showRightCode)
              ZoneSplitterBar(
                splitterKey: const Key('zone_splitter_right'),
                axis: Axis.horizontal,
                onDragStateChanged: de.setDraggingSplitter,
                onDelta: (double dx) => de.resizeRightZone(de.rightWidth - dx),
                onDoubleTapReset: de.resetSplitterDefaults,
              ),
            _buildRightDockDropZone(
              studioTheme: studioTheme,
              isCodeInRightZone: isCodeInRightZone,
              desktopWidth: desktopW,
              isLeftOpen: isLeftOpen,
            ),
          ],
        );
      },
    );
  }

  Widget _buildTabletWorkspace({
    required StudioThemeData studioTheme,
    required bool isCodeInRightZone,
  }) {
    if (_autoDesktopCode && controller.codeDrawerVisible) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _autoDesktopCode) _setAutoCodeVisible(false);
      });
    }
    final de = controller.dockingEngine;
    final leftW = de.leftWidth.clamp(220.0, 280.0);
    final showRightCode =
        isCodeInRightZone && controller.codeDrawerVisible && !_autoDesktopCode;
    return Stack(
      children: <Widget>[
        Positioned.fill(
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              if (de.isTabletLeftOpen) ...<Widget>[
                SizedBox(
                  width: leftW,
                  child: LeftCollapsibleBrowser(
                    controller: controller,
                    width: leftW,
                    initialExpanded: true,
                    onToggleCollapse: de.toggleTabletLeftOpen,
                    onOpenWebWasmPluginLoader:
                        () => unawaited(_openWebWasmPluginLoaderModal()),
                  ),
                ),
                ZoneSplitterBar(
                  splitterKey: const Key('zone_splitter_browser'),
                  axis: Axis.horizontal,
                  onDelta: (double dx) => de.resizeLeftZone(de.leftWidth + dx),
                  onDoubleTapReset: de.resetSplitterDefaults,
                ),
              ],
              Expanded(
                child: _buildCenterAndBottomZones(
                  studioTheme: studioTheme,
                  isTablet: true,
                  isCodeInRightZone: isCodeInRightZone,
                ),
              ),
            ],
          ),
        ),
        if (!de.isRightCollapsed ||
            showRightCode ||
            controller.coProducerDrawerOpen)
          Positioned(
            top: 0,
            bottom: 0,
            right: 0,
            width:
                showRightCode
                    ? 580.0
                    : de.rightWidth.clamp(
                      DockingLayoutEngine.minRightWidth,
                      DockingLayoutEngine.maxRightWidth,
                    ),
            child: Material(
              elevation: 16.0,
              color: studioTheme.surface,
              shadowColor: Colors.black.withValues(alpha: 0.6),
              child: _buildRightDockDropZone(
                studioTheme: studioTheme,
                isCodeInRightZone: isCodeInRightZone,
              ),
            ),
          ),
      ],
    );
  }

  Widget _buildRightDockDropZone({
    required StudioThemeData studioTheme,
    required bool isCodeInRightZone,
    double desktopWidth = double.infinity,
    bool isLeftOpen = false,
  }) {
    final de = controller.dockingEngine;
    final showRightCode = isCodeInRightZone && controller.codeDrawerVisible;
    final rightW = de.resolveRightWidth(
      desktopWidth: desktopWidth,
      isLeftOpen: isLeftOpen,
    );
    final isRightOpen =
        !de.isRightCollapsed ||
        showRightCode ||
        controller.coProducerDrawerOpen;
    final initialTab =
        (controller.coProducerDrawerOpen &&
                (de.isRightCollapsed ||
                    de.activeRightDockTab == RightDockTab.ai))
            ? RightDockTab.ai
            : de.activeRightDockTab;
    return DragTarget<StudioPanelId>(
      key: const Key('dock_zone_target_right'),
      onAcceptWithDetails:
          (DragTargetDetails<StudioPanelId> d) =>
              de.dockPanel(d.data, DockZoneId.rightInspectorCollab),
      builder:
          (BuildContext context, _, _) =>
              !isRightOpen
                  ? const SizedBox(width: 6.0, height: double.infinity)
                  : SizedBox(
                    width: showRightCode ? 580.0 : rightW,
                    child:
                        showRightCode
                            ? _buildCodeDrawerWithTrackTabs()
                            : LiveStudioRightInspector(
                              controller: controller,
                              initialTab: initialTab,
                              width: rightW,
                              onClose: () {
                                if (controller.coProducerDrawerOpen) {
                                  controller.toggleCoProducerDrawer();
                                }
                                de.closeRightDock();
                              },
                              onResize: de.resizeRightZone,
                            ),
                  ),
    );
  }

  Widget _buildCodeDrawerWithTrackTabs() {
    return TonaCodeEditorPanel(controller: controller, showTrackFileTabs: true);
  }
}

final Expando<TonaStudioController> _arrangerOwnerController =
    Expando<TonaStudioController>('arranger_owner_controller');

extension ArrangerViewModelSelectionActionsExt on ArrangerViewModel {
  List<String> _resolveTargetClipIds(Iterable<String>? selectedClipIds) {
    final explicit =
        selectedClipIds
            ?.where((String id) => id.isNotEmpty)
            .toList(growable: false) ??
        const <String>[];
    if (explicit.isNotEmpty) return explicit;
    final ownerIds =
        _arrangerOwnerController[this]?.selectedClipIds
            .where((String id) => id.isNotEmpty)
            .toList(growable: false) ??
        const <String>[];
    if (ownerIds.isNotEmpty) return ownerIds;
    final activeId = activeClipId;
    if (activeId != null && activeId.isNotEmpty) return <String>[activeId];
    return const <String>[];
  }

  bool duplicateSelectedClips({Iterable<String>? selectedClipIds}) {
    final ids = _resolveTargetClipIds(selectedClipIds);
    if (ids.isEmpty) return false;
    final owner = _arrangerOwnerController[this];
    if (owner != null) {
      owner.duplicateMultiSelectedClips(explicitClipIds: ids);
      return true;
    }
    if (ids.length == 1) {
      duplicateArrangementClip(ids.first);
      return true;
    }
    final blocks = <ArrangementClipBlock>[
      for (final id in ids)
        if (findClipBlock(id) case final blk?) blk,
    ];
    if (blocks.isEmpty) return false;
    blocks.sort((a, b) => a.startBeat.compareTo(b.startBeat));
    final minStart = blocks.map((c) => c.startBeat).reduce(math.min);
    final maxEnd = blocks
        .map((c) => c.startBeat + c.lengthBeats)
        .reduce(math.max);
    final totalSpan = math.max(0.25, maxEnd - minStart);
    final tr = store.transportSlice;
    final bpb =
        (tr != null &&
                tr.timeSignatureNumerator > 0 &&
                tr.timeSignatureDenominator > 0)
            ? math.max(
              0.25,
              (tr.timeSignatureNumerator / tr.timeSignatureDenominator) * 4.0,
            )
            : 4.0;
    final mutations = <Map<String, Object?>>[];
    for (final orig in blocks) {
      final destBeat = minStart + totalSpan + (orig.startBeat - minStart);
      insertClipBlock(
        orig.copyWith(clipId: '${orig.clipId}_dup', startBeat: destBeat),
      );
      mutations.add(<String, Object?>{
        'kind': 'paste',
        'track_id': orig.trackId,
        'clip_id': orig.clipId,
        'new_start_bar': 1.0 + (destBeat / bpb),
      });
    }
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'batch_clip_mutations',
      'mutations': mutations,
    });
    return true;
  }

  bool consolidateSelectedClips({Iterable<String>? selectedClipIds}) {
    final ids = _resolveTargetClipIds(selectedClipIds);
    if (ids.isEmpty) return false;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'consolidate_selection',
      'clip_ids': ids,
    });
    return true;
  }
}

class _TopBarBpmScrubberPill extends StatefulWidget {
  const _TopBarBpmScrubberPill({
    required this.controller,
    required this.studioTheme,
  });

  final TonaStudioController controller;
  final StudioThemeData studioTheme;

  @override
  State<_TopBarBpmScrubberPill> createState() => _TopBarBpmScrubberPillState();
}

class _TopBarBpmScrubberPillState extends State<_TopBarBpmScrubberPill> {
  double? _dragBpm;
  bool _isEditing = false;
  bool _suppressBlurCommit = false;
  Duration? _lastPointerDownStamp;
  late final TextEditingController _textController = TextEditingController();
  late final FocusNode _focusNode = FocusNode();

  @override
  void initState() {
    super.initState();
    _focusNode.addListener(_onFocusChange);
  }

  @override
  void dispose() {
    _focusNode.removeListener(_onFocusChange);
    _focusNode.dispose();
    _textController.dispose();
    super.dispose();
  }

  void _onFocusChange() {
    if (!_focusNode.hasFocus && _isEditing) {
      if (_suppressBlurCommit) {
        _suppressBlurCommit = false;
        return;
      }
      _commitTypedBpm(_textController.text);
    }
  }

  void _startInlineEdit() {
    if (_isEditing) return;
    final current = (_dragBpm ?? widget.controller.transport.bpm).clamp(
      20.0,
      300.0,
    );
    final formatted = current.toStringAsFixed(1);
    setState(() {
      _isEditing = true;
      _textController.value = TextEditingValue(
        text: formatted,
        selection: TextSelection(baseOffset: 0, extentOffset: formatted.length),
      );
    });
    _focusNode.requestFocus();
  }

  void _commitTypedBpm(String raw) {
    final cleaned = raw.replaceAll('BPM', '').replaceAll('bpm', '').trim();
    final parsed = double.tryParse(cleaned);
    if (mounted) {
      setState(() {
        _isEditing = false;
        _dragBpm = null;
      });
    }
    if (parsed != null && parsed.isFinite) {
      widget.controller.setBpm(parsed.clamp(20.0, 300.0));
    }
  }

  void _resetToDefaultBpm() {
    _suppressBlurCommit = true;
    _focusNode.unfocus();
    setState(() {
      _isEditing = false;
      _dragBpm = null;
    });
    widget.controller.setBpm(120.0);
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller.transport,
        widget.controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final effectiveTheme = StudioThemeScope.resolveEffective(
          context,
          fallbackPreset: widget.controller.preferences.theme.themePreset,
          explicit: widget.controller.themeManager.theme,
        );
        final isLight =
            effectiveTheme.mode == StudioThemeMode.abletonLight ||
            effectiveTheme.background.computeLuminance() > 0.45;
        final effectiveBpm = (_dragBpm ?? widget.controller.transport.bpm)
            .clamp(20.0, 300.0);
        final activeAmber =
            isLight ? const Color(0xFFB45309) : AppConstants.accentAmber;
        final isActive = _isEditing || _dragBpm != null;
        return RepaintBoundary(
          child: Listener(
            behavior: HitTestBehavior.translucent,
            onPointerDown: (PointerDownEvent event) {
              final prev = _lastPointerDownStamp;
              _lastPointerDownStamp = event.timeStamp;
              if (_isEditing &&
                  prev != null &&
                  event.timeStamp >= prev &&
                  (event.timeStamp - prev) <=
                      TonaZeroLatencyTap.doubleTapTimeout) {
                _lastPointerDownStamp = null;
                _resetToDefaultBpm();
              }
            },
            child: TonaZeroLatencyTap.gesture(
              key: const Key('top_bar_bpm_field'),
              behavior: HitTestBehavior.opaque,
              onTap: _startInlineEdit,
              onDoubleTap: _resetToDefaultBpm,
              onVerticalDragStart: (_) {
                if (_isEditing) {
                  _suppressBlurCommit = true;
                  _focusNode.unfocus();
                  _isEditing = false;
                }
                _dragBpm = widget.controller.transport.bpm;
              },
              onVerticalDragUpdate: (DragUpdateDetails details) {
                final next = ((_dragBpm ?? widget.controller.transport.bpm) -
                        (details.primaryDelta ?? 0.0) * 0.2)
                    .clamp(20.0, 300.0);
                setState(() => _dragBpm = next);
                widget.controller.setBpmLive(next);
              },
              onVerticalDragEnd: (_) {
                final committed = _dragBpm;
                setState(() => _dragBpm = null);
                if (committed != null) {
                  widget.controller.setBpm(committed);
                }
              },
              onVerticalDragCancel: () {
                final committed = _dragBpm;
                setState(() => _dragBpm = null);
                if (committed != null) {
                  widget.controller.setBpm(committed);
                }
              },
              child: Tooltip(
                message: 'Click to type BPM, drag vertically to scrub',
                child: Container(
                  key: const Key('top_bar_bpm_scrubber_box'),
                  height: 28.0,
                  padding: const EdgeInsets.symmetric(horizontal: 4.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color:
                          _isEditing
                              ? activeAmber.withValues(alpha: 0.75)
                              : Colors.transparent,
                      width: 0.8,
                    ),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: SizedBox(
                      width: 58.0,
                      child:
                          _isEditing
                              ? StudioTextInputRegion(
                                child: Focus(
                                  onKeyEvent: (FocusNode _, KeyEvent event) {
                                    if (event is KeyDownEvent &&
                                        event.logicalKey ==
                                            LogicalKeyboardKey.escape) {
                                      _suppressBlurCommit = true;
                                      setState(() => _isEditing = false);
                                      _focusNode.unfocus();
                                      return KeyEventResult.handled;
                                    }
                                    return KeyEventResult.ignored;
                                  },
                                  child: TextField(
                                    key: const Key('top_bar_bpm_input'),
                                    controller: _textController,
                                    focusNode: _focusNode,
                                    keyboardType:
                                        const TextInputType.numberWithOptions(
                                          decimal: true,
                                        ),
                                    textInputAction: TextInputAction.done,
                                    textAlign: TextAlign.center,
                                    maxLines: 1,
                                    onSubmitted: _commitTypedBpm,
                                    decoration: const InputDecoration(
                                      isDense: true,
                                      contentPadding: EdgeInsets.zero,
                                      border: InputBorder.none,
                                    ),
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      fontWeight: FontWeight.w700,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: activeAmber,
                                    ),
                                  ),
                                ),
                              )
                              : Text(
                                '${effectiveBpm.toStringAsFixed(1)} BPM',
                                textAlign: TextAlign.center,
                                maxLines: 1,
                                softWrap: false,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  fontWeight: FontWeight.w700,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color:
                                      isActive
                                          ? activeAmber
                                          : effectiveTheme.primaryText,
                                ),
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
}
