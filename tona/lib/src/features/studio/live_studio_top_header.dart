part of 'live_studio_app_shell.dart';

const double _kNarrowTabletTopBarWidth = 760.0;
const double _kTopBarDesktopHeight = 40.0;
const double _kTopBarTouchHeight = 44.0;
const double _kTopBarDesktopClusterHeight = 28.0;
const double _kTopBarTouchClusterHeight = 34.0;

bool _isTouchTabletHeaderWidth(double width) =>
    StudioViewportTier.fromWidth(width) != StudioViewportTier.expanded;

bool _collapseSecondaryHeaderPanels(double width) =>
    width < StudioViewportTier.medium.maxWidth;

bool _isNarrowTabletHeaderWidth(double width) =>
    width < _kNarrowTabletTopBarWidth;

/// Top transport, project header, and HUD controls extension on [_TonaLiveStudioAppState].
extension _TonaStudioTopHeaderExt on _TonaLiveStudioAppState {
  Widget _buildTopTransportAndDockHeader(
    BuildContext context,
    StudioThemeData studioTheme,
  ) {
    final isTouchTablet = _isTouchTabletHeaderWidth(
      MediaQuery.sizeOf(context).width,
    );
    return Container(
      height: isTouchTablet ? _kTopBarTouchHeight : _kTopBarDesktopHeight,
      color: studioTheme.surface,
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints barConstraints) {
          final isTabletCompact = barConstraints.maxWidth < 1200.0;
          final isWideDesktop = barConstraints.maxWidth >= 1480.0;
          final headerRow = ConstrainedBox(
            constraints: BoxConstraints(minWidth: barConstraints.maxWidth),
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                _buildLeftProjectGroup(
                  context,
                  studioTheme,
                  isCompact: isTabletCompact,
                  isWideDesktop: isWideDesktop,
                ),
                if (!isTabletCompact)
                  SizedBox(width: isWideDesktop ? 6.0 : 1.5),
                _buildCenterTransportGroup(
                  context,
                  studioTheme,
                  isCompact: isTabletCompact,
                  isWideDesktop: isWideDesktop,
                ),
                if (!isTabletCompact)
                  SizedBox(width: isWideDesktop ? 6.0 : 1.5),
                _buildRightStatusAndPanelsGroup(
                  context,
                  studioTheme,
                  isCompact: isTabletCompact,
                ),
              ],
            ),
          );
          return SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: headerRow,
          );
        },
      ),
    );
  }

  Widget _buildLeftProjectGroup(
    BuildContext context,
    StudioThemeData studioTheme, {
    bool isCompact = false,
    bool isWideDesktop = true,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final isDirty =
        controller.saveState.isOfflinePending ||
        controller.saveState.isSaving ||
        controller.outboxCount > 0;
    final isMixActive =
        controller.inPlaceMixerVisible || controller.horizontalMixerDockMode;
    final isCodeInRightZone =
        controller.dockingEngine.zoneForPanel(
          StudioPanelId.tonaScriptCodeDrawer,
        ) ==
        DockZoneId.rightInspectorCollab;
    final isRightInspectorCodeVisible =
        !controller.dockingEngine.isRightCollapsed &&
        controller.dockingEngine.activeRightDockTab == RightDockTab.code;
    final isCodeInCenter =
        controller.codeDrawerVisible &&
        !isCodeInRightZone &&
        !isMixActive &&
        !controller.sessionMatrixMode;
    final isCodeVisible =
        isCodeInCenter ||
        (!isMixActive && isCodeInRightZone && controller.codeDrawerVisible) ||
        isRightInspectorCodeVisible;
    final isFullStageCode = isCodeInCenter && controller.isCodeFirstMode;
    final isLiveActive =
        !isFullStageCode && controller.sessionMatrixMode && !isMixActive;
    final isVideoActive =
        !isFullStageCode &&
        controller.videoStageMode &&
        !controller.sessionMatrixMode &&
        !isMixActive;
    final isArrangeActive =
        !isFullStageCode &&
        !isVideoActive &&
        !controller.sessionMatrixMode &&
        !isMixActive;

    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () {
            if (controller.isCodeFirstMode) {
              controller.setCodePadLayoutMode(CodePadLayoutMode.split);
            }
            if (controller.codeDrawerVisible) {
              controller.setCodeDrawerVisible(false);
            }
            if (controller.videoStageMode) {
              controller.setVideoStageMode(false);
            }
            if (controller.sessionMatrixMode) {
              controller.toggleArrangementSessionMode();
            }
            if (controller.horizontalMixerDockMode) {
              controller.setHorizontalMixerDockMode(false);
            }
            if (controller.inPlaceMixerVisible) {
              controller.toggleInPlaceMixer();
            }
          },
          child: Semantics(
            label: 'Tona',
            excludeSemantics: true,
            child: LiveTonaTinReelBadge(
              key: const Key('top_bar_tona_brand_mark'),
              controller: controller,
              size: 24.0,
            ),
          ),
        ),
        if (!isCompact) ...<Widget>[
          const SizedBox(width: 5.0),
          TonaZeroLatencyTap(
            behavior: HitTestBehavior.opaque,
            deferSingleTap: true,
            onTap: () async {
              final dialogCtx = _resolveModalNavigatorContext(context);
              await ProjectManagerDialog.show(dialogCtx, controller);
              _restoreShellFocusAfterDialog();
            },
            onDoubleTap: () async {
              final dialogCtx = _resolveModalNavigatorContext(context);
              await ProjectManagerDialog.showRenameDialog(
                dialogCtx,
                controller,
              );
              _restoreShellFocusAfterDialog();
            },
            child: Tooltip(
              message: 'Songs & New Song (Double-click to rename)',
              child: Container(
                key: const Key('top_bar_project_title_badge'),
                height: 28.0,
                padding: const EdgeInsets.only(left: 6.0, right: 2.0),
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
                      Text(
                        resolveCleanTopBarProjectTitle(
                          controller.sessionTitle,
                          activePresetName: controller.activePresetName,
                        ),
                        key: const Key('top_bar_project_title'),
                        style: TextStyle(
                          fontFamily: AppConstants.uiFontFamily,
                          fontSize: 12.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: studioTheme.primaryText,
                        ),
                      ),
                      if (isWideDesktop &&
                          resolveDistinctTopBarPresetSubtitle(
                                resolveCleanTopBarProjectTitle(
                                  controller.sessionTitle,
                                  activePresetName: controller.activePresetName,
                                ),
                                controller.activePresetName,
                              ) !=
                              null) ...<Widget>[
                        const SizedBox(width: 4.0),
                        Text(
                          '· ${resolveDistinctTopBarPresetSubtitle(resolveCleanTopBarProjectTitle(controller.sessionTitle, activePresetName: controller.activePresetName), controller.activePresetName)}',
                          key: const Key('top_bar_active_song_badge'),
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: studioTheme.secondaryText,
                          ),
                        ),
                      ],
                      Tooltip(
                        message:
                            isDirty
                                ? 'Unsaved / pending sync'
                                : 'Project saved',
                        child: Container(
                          key: const Key('top_bar_dirty_dot'),
                          width: isDirty ? 6.0 : 0.0,
                          height: isDirty ? 6.0 : 0.0,
                          margin: EdgeInsets.only(left: isDirty ? 4.0 : 0.0),
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color:
                                isDirty
                                    ? (isLight
                                        ? const Color(0xFFB45309)
                                        : AppConstants.accentAmber)
                                    : Colors.transparent,
                            border:
                                isDirty
                                    ? Border.all(
                                      color: Colors.black.withValues(
                                        alpha: 0.45,
                                      ),
                                      width: 0.8,
                                    )
                                    : null,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          Tooltip(
            message: 'Switch or Manage Projects',
            child: TonaZeroLatencyTap.ink(
              gestureKey: const Key('top_bar_projects_button'),
              onTap: () async {
                final dialogCtx = _resolveModalNavigatorContext(context);
                await ProjectManagerDialog.show(dialogCtx, controller);
                _restoreShellFocusAfterDialog();
              },
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                width: 24.0,
                height: 24.0,
                alignment: Alignment.center,
                child: TonaSvgIcon(
                  TonaIcon.chevronDown,
                  size: 12.0,
                  color: studioTheme.secondaryText,
                  excludeSemantics: true,
                ),
              ),
            ),
          ),
        ],
        SizedBox(width: isCompact ? 2.0 : 6.0),
        Container(
          key: const Key('top_bar_view_switcher'),
          height:
              _isTouchTabletHeaderWidth(MediaQuery.sizeOf(context).width)
                  ? _kTopBarTouchClusterHeight
                  : _kTopBarDesktopClusterHeight,
          decoration: BoxDecoration(
            color: studioTheme.card,
            borderRadius: BorderRadius.circular(5.0),
          ),
          padding: const EdgeInsets.all(1.5),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              _buildViewSegmentButton(
                key: const Key('view_switcher_arrange'),
                label: 'Arrange',
                icon: TonaIcon.timeline,
                isActive: isArrangeActive,
                isCompact: isCompact,
                studioTheme: studioTheme,
                onTap: () {
                  final wasVideo = controller.videoStageMode;
                  if (controller.isCodeFirstMode) {
                    controller.setCodePadLayoutMode(CodePadLayoutMode.split);
                  }
                  if (wasVideo) {
                    controller.setVideoStageMode(false);
                  } else if (controller.codeDrawerVisible &&
                      !isCodeInRightZone) {
                    controller.setCodeDrawerVisible(false);
                  }
                  if (controller.sessionMatrixMode) {
                    controller.toggleArrangementSessionMode();
                  }
                  if (controller.horizontalMixerDockMode) {
                    controller.setHorizontalMixerDockMode(false);
                  }
                  if (controller.inPlaceMixerVisible) {
                    controller.toggleInPlaceMixer();
                  }
                },
              ),
              _buildViewSegmentButton(
                key: const Key('view_switcher_live'),
                label: 'Live',
                icon: TonaIcon.grid,
                isActive: isLiveActive,
                isCompact: isCompact,
                studioTheme: studioTheme,
                onTap: () {
                  if (controller.isCodeFirstMode) {
                    controller.setCodePadLayoutMode(CodePadLayoutMode.split);
                  }
                  if (controller.videoStageMode) {
                    controller.setVideoStageMode(false);
                  }
                  if (controller.codeDrawerVisible && !isCodeInRightZone) {
                    controller.setCodeDrawerVisible(false);
                  }
                  if (!controller.sessionMatrixMode) {
                    controller.toggleArrangementSessionMode();
                  }
                  if (controller.horizontalMixerDockMode) {
                    controller.setHorizontalMixerDockMode(false);
                  }
                  if (controller.inPlaceMixerVisible) {
                    controller.toggleInPlaceMixer();
                  }
                },
              ),
              _buildViewSegmentButton(
                key: const Key('view_switcher_mix'),
                innerKey: AppConstants.inPlaceMixerToggleKey,
                label: 'Mix',
                icon: TonaIcon.sliders,
                isActive: isMixActive,
                isCompact: isCompact,
                studioTheme: studioTheme,
                onTap: () {
                  if (controller.isCodeFirstMode) {
                    controller.setCodePadLayoutMode(CodePadLayoutMode.split);
                  }
                  if (controller.videoStageMode) {
                    controller.setVideoStageMode(false);
                  }
                  if (!isCodeInCenter && controller.sessionMatrixMode) {
                    controller.toggleArrangementSessionMode();
                  }
                  if (controller.horizontalMixerDockMode) {
                    controller.setHorizontalMixerDockMode(false);
                  }
                  controller.toggleInPlaceMixer();
                },
              ),
              _buildViewSegmentButton(
                key: const Key('view_switcher_video'),
                label: 'Video',
                icon: TonaIcon.monitor,
                isActive: isVideoActive,
                isCompact: isCompact,
                studioTheme: studioTheme,
                tooltip: 'Video Visualizer Stage (4)',
                onTap: () {
                  if (controller.isCodeFirstMode) {
                    controller.setCodePadLayoutMode(CodePadLayoutMode.split);
                  }
                  if (controller.sessionMatrixMode) {
                    controller.toggleArrangementSessionMode();
                  }
                  if (controller.horizontalMixerDockMode) {
                    controller.setHorizontalMixerDockMode(false);
                  }
                  if (controller.inPlaceMixerVisible) {
                    controller.toggleInPlaceMixer();
                  }
                  if (_bottomTrayController.activeTab ==
                      BottomDetailTab.video) {
                    _bottomTrayController.setTab(BottomDetailTab.devices);
                  }
                  controller.setVideoStageMode(true);
                },
              ),
            ],
          ),
        ),
        SizedBox(width: isCompact ? 3.0 : 6.0),
        Container(
          key: const Key('top_bar_code_toggle'),
          height:
              _isTouchTabletHeaderWidth(MediaQuery.sizeOf(context).width)
                  ? _kTopBarTouchClusterHeight
                  : _kTopBarDesktopClusterHeight,
          decoration: BoxDecoration(
            color: studioTheme.card,
            borderRadius: BorderRadius.circular(5.0),
          ),
          padding: const EdgeInsets.all(1.5),
          child: _buildViewSegmentButton(
            key: const Key('view_switcher_code'),
            innerKey: const Key('studio_toggle_code_drawer_button'),
            label: 'Code',
            icon: TonaIcon.code,
            isActive: isCodeVisible,
            isCompact: isCompact,
            studioTheme: studioTheme,
            tooltip:
                isCodeVisible
                    ? 'Hide Code Editor Split Pane'
                    : 'Show Code Editor Split Pane',
            onTap: () {
              final wasMixOrLive = isMixActive || controller.sessionMatrixMode;
              if (controller.sessionMatrixMode) {
                controller.toggleArrangementSessionMode();
              }
              if (controller.horizontalMixerDockMode) {
                controller.setHorizontalMixerDockMode(false);
              }
              if (controller.inPlaceMixerVisible) {
                controller.toggleInPlaceMixer();
              }
              controller.selectTrackFile('main.tona');
              if (isCodeInRightZone) {
                controller.dockingEngine.dockPanel(
                  StudioPanelId.tonaScriptCodeDrawer,
                  DockZoneId.centerStage,
                );
                controller.setCodeDrawerVisible(true);
              } else if (wasMixOrLive || !isCodeInCenter) {
                controller.setCodeDrawerVisible(true);
              } else {
                if (controller.isCodeFirstMode) {
                  controller.setCodePadLayoutMode(CodePadLayoutMode.split);
                }
                controller.toggleCodeDrawer();
              }
            },
          ),
        ),
      ],
    );
  }

  Widget _buildCenterTransportGroup(
    BuildContext context,
    StudioThemeData studioTheme, {
    bool isCompact = false,
    bool isWideDesktop = true,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final isPlaying = controller.transport.isPlaying;
    final isLoop = controller.transport.loopEnabled;
    final isArmed =
        controller.xyMorphRecordArmed ||
        _isTakeRecording ||
        controller.isTakeRecordingActive;
    final bpm = controller.transport.bpm;

    final viewportWidth = MediaQuery.sizeOf(context).width;
    final isTouchTablet = _isTouchTabletHeaderWidth(viewportWidth);
    final isNarrowTablet = _isNarrowTabletHeaderWidth(viewportWidth);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        Container(
          key: const Key('top_bar_transport_cluster'),
          height:
              isTouchTablet
                  ? _kTopBarTouchClusterHeight
                  : _kTopBarDesktopClusterHeight,
          decoration: BoxDecoration(
            color: studioTheme.card,
            borderRadius: BorderRadius.circular(5.0),
          ),
          padding: const EdgeInsets.symmetric(horizontal: 1.5),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              _buildTransportIconButton(
                key: AppConstants.playPauseButtonKey,
                icon: isPlaying ? TonaIcon.pause : TonaIcon.play,
                tooltip: isPlaying ? 'Pause (Space)' : 'Play (Space)',
                isActive: isPlaying,
                activeColor:
                    isLight
                        ? const Color(0xFF15803D)
                        : AppConstants.statusGreen,
                inactiveColor: studioTheme.secondaryText,
                studioTheme: studioTheme,
                onTap: () {
                  final nextPlaying = !controller.transport.isPlaying;
                  controller.triggerSynchronizedTransport(
                    state:
                        nextPlaying
                            ? CollabTransportSyncState.playing
                            : CollabTransportSyncState.paused,
                    anchorBeat: controller.transport.playheadBeat,
                  );
                },
                onDoubleTap:
                    () => controller.triggerSynchronizedTransport(
                      state: CollabTransportSyncState.stopped,
                      anchorBeat: 0.0,
                    ),
              ),
              _buildTransportIconButton(
                key: AppConstants.stopButtonKey,
                icon: TonaIcon.stop,
                tooltip: 'Stop',
                isActive: false,
                activeColor: studioTheme.secondaryText,
                inactiveColor: studioTheme.secondaryText,
                studioTheme: studioTheme,
                onTap: () {
                  controller.triggerSynchronizedTransport(
                    state: CollabTransportSyncState.stopped,
                    anchorBeat: 0.0,
                  );
                },
                onDoubleTap:
                    () => controller.triggerSynchronizedTransport(
                      state: CollabTransportSyncState.stopped,
                      anchorBeat: 0.0,
                    ),
              ),
              _buildTransportIconButton(
                key: const Key('top_bar_record_button'),
                icon: TonaIcon.recordDot,
                tooltip: isArmed ? 'Record Armed (F9)' : 'Arm Record (F9)',
                isActive: isArmed,
                activeColor:
                    isLight
                        ? const Color(0xFFB91C1C)
                        : AppConstants.statusError,
                inactiveColor: studioTheme.secondaryText,
                studioTheme: studioTheme,
                onTap: () {
                  final next = !isArmed;
                  controller.setXyMorphRecordArmed(next);
                  if (next) {
                    if (!_isTakeRecording &&
                        !controller.isTakeRecordingActive) {
                      startTakeRecording();
                    }
                  } else {
                    if (_isTakeRecording || controller.isTakeRecordingActive) {
                      stopTakeRecording();
                    }
                  }
                },
                onDoubleTap: () {
                  controller.setXyMorphRecordArmed(false);
                  if (_isTakeRecording || controller.isTakeRecordingActive) {
                    stopTakeRecording();
                  }
                },
              ),
              _buildTransportIconButton(
                key: const Key('top_bar_loop_button'),
                icon: TonaIcon.repeatLoop,
                tooltip: isLoop ? 'Loop Enabled' : 'Loop Disabled',
                isActive: isLoop,
                activeColor:
                    isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan,
                inactiveColor: studioTheme.secondaryText,
                studioTheme: studioTheme,
                onTap: controller.toggleLoop,
                onDoubleTap:
                    () => controller.setLoopRegion(
                      0.0,
                      4.0 * _resolveShellBeatsPerBar(controller),
                    ),
              ),
            ],
          ),
        ),
        SizedBox(width: isNarrowTablet ? 3.0 : 6.0),
        _TopBarBpmScrubberPill(
          controller: controller,
          studioTheme: studioTheme,
        ),
        SizedBox(width: isNarrowTablet ? 1.0 : 4.0),
        InkWell(
          key: const Key('top_bar_position_readout'),
          onTap: () {
            if (_consumeHeaderDoubleTap('position')) {
              controller.seekToBeat(0.0);
              _updateShellState(() {
                _showTimeInSeconds = false;
              });
              return;
            }
            _updateShellState(() {
              _showTimeInSeconds = !_showTimeInSeconds;
            });
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Tooltip(
            message:
                _showTimeInSeconds
                    ? 'Time (click for Bars)'
                    : 'Bar & Beat (click for Time)',
            child: RepaintBoundary(
              child: ListenableBuilder(
                listenable: Listenable.merge(<Listenable>[
                  controller.transport.playheadBeatNotifier,
                  controller.telemetryNotifier,
                ]),
                builder: (BuildContext context, _) {
                  final playing = controller.transport.isPlaying;
                  final beatVal =
                      controller.transport.playheadBeatNotifier.value;
                  final teleBeat =
                      controller.telemetryNotifier.value.currentBeat;
                  final liveBeat =
                      playing && beatVal > 0.0
                          ? beatVal
                          : (playing && teleBeat > 0.0
                              ? teleBeat
                              : controller.transport.playheadBeat);
                  return _buildPillFrame(
                    studioTheme,
                    child: SizedBox(
                      width:
                          isWideDesktop ? 58.0 : (isNarrowTablet ? 44.0 : 52.0),
                      child: Text(
                        _formatPosition(liveBeat, bpm),
                        textAlign: TextAlign.center,
                        maxLines: 1,
                        softWrap: false,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.5,
                          fontWeight: FontWeight.w700,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color:
                              playing
                                  ? (isLight
                                      ? const Color(0xFF0369A1)
                                      : studioTheme.accentCyan)
                                  : studioTheme.primaryText,
                        ),
                      ),
                    ),
                  );
                },
              ),
            ),
          ),
        ),
        if (!isCompact &&
            (controller.inputMonitoringEnabled ||
                controller.recordCountInBars > 0 ||
                controller.recordAutoPunchEnabled)) ...<Widget>[
          const SizedBox(width: 4.0),
          _buildRecordingOptionsCluster(studioTheme, isLight: isLight),
        ],
      ],
    );
  }

  Widget _buildRecordingOptionsCluster(
    StudioThemeData studioTheme, {
    required bool isLight,
  }) {
    final monOn = controller.inputMonitoringEnabled;
    final countIn = controller.recordCountInBars;
    final punchOn = controller.recordAutoPunchEnabled;
    final latMs = controller.recordLatencyCompOffsetMs;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeAmber =
        isLight ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final activeRed =
        isLight ? const Color(0xFFB91C1C) : AppConstants.statusError;
    final latLabel =
        latMs.abs() < 0.5
            ? '0ms'
            : '${latMs > 0 ? '+' : ''}${latMs.toStringAsFixed(0)}ms';
    return Row(
      key: const Key('top_bar_recording_controls'),
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        _buildTransportIconButton(
          key: const Key('top_bar_record_monitor_button'),
          icon: TonaIcon.headphones,
          tooltip: monOn ? 'Monitor: On' : 'Monitor: Off',
          isActive: monOn,
          activeColor: activeCyan,
          inactiveColor: studioTheme.secondaryText,
          studioTheme: studioTheme,
          onTap: () => _updateShellState(controller.toggleInputMonitoring),
          onDoubleTap:
              () => _updateShellState(
                () => controller.setInputMonitoringEnabled(false),
              ),
        ),
        _buildRecordingMiniPill(
          key: const Key('top_bar_record_count_in_button'),
          icon: TonaIcon.countIn,
          label: countIn == 0 ? null : '${countIn}B',
          tooltip:
              countIn == 0
                  ? 'Count-In: Off (Click for 1B / 2B)'
                  : 'Count-In: $countIn Bar${countIn == 1 ? '' : 's'}',
          isActive: countIn > 0,
          activeColor: activeAmber,
          studioTheme: studioTheme,
          onTap: () => _updateShellState(controller.cycleRecordCountInBars),
          onDoubleTap:
              () => _updateShellState(() => controller.setRecordCountInBars(0)),
        ),
        _buildRecordingMiniPill(
          key: const Key('top_bar_record_auto_punch_button'),
          icon: TonaIcon.autoPunch,
          tooltip:
              punchOn
                  ? 'Loop-Brace Auto-Punch: On'
                  : 'Loop-Brace Auto-Punch: Off',
          isActive: punchOn,
          activeColor: activeRed,
          studioTheme: studioTheme,
          onTap: () => _updateShellState(controller.toggleRecordAutoPunch),
          onDoubleTap:
              () => _updateShellState(
                () => controller.setRecordAutoPunchEnabled(false),
              ),
        ),
        _buildRecordingMiniPill(
          key: const Key('top_bar_record_latency_comp_button'),
          label: latLabel,
          tooltip:
              'Latency Offset ($latLabel — Click to step, Double-tap to reset)',
          isActive: latMs.abs() >= 0.5,
          activeColor: activeCyan,
          studioTheme: studioTheme,
          onTap:
              () => _updateShellState(controller.stepRecordLatencyCompOffsetMs),
          onDoubleTap:
              () => _updateShellState(
                () => controller.setRecordLatencyCompOffsetMs(0.0),
              ),
        ),
      ],
    );
  }

  Widget _buildRecordingMiniPill({
    required Key key,
    TonaIcon? icon,
    String? label,
    required String tooltip,
    required bool isActive,
    required Color activeColor,
    required StudioThemeData studioTheme,
    required VoidCallback onTap,
    required VoidCallback onDoubleTap,
  }) {
    final fg = isActive ? activeColor : studioTheme.secondaryText;
    return Tooltip(
      message: tooltip,
      child: InkWell(
        key: key,
        onTap: () {
          if (_consumeHeaderDoubleTap('rec_$key')) return onDoubleTap();
          onTap();
        },
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          height: 24.0,
          constraints: const BoxConstraints(minWidth: 24.0),
          padding: const EdgeInsets.symmetric(horizontal: 4.5),
          margin: const EdgeInsets.symmetric(horizontal: 0.5),
          decoration: BoxDecoration(
            color:
                isActive
                    ? activeColor.withValues(alpha: 0.16)
                    : Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
          ),
          alignment: Alignment.center,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              if (icon != null) TonaSvgIcon(icon, size: 12.5, color: fg),
              if (icon != null && label != null) const SizedBox(width: 2.5),
              if (label != null)
                Text(
                  label,
                  maxLines: 1,
                  softWrap: false,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: isActive ? FontWeight.w700 : FontWeight.w500,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: fg,
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  String _formatPosition(double beat, double bpm) {
    final safeBeat = math.max(0.0, beat);
    if (_showTimeInSeconds) {
      final double totalSeconds = (safeBeat / math.max(1.0, bpm)) * 60.0;
      final int minutes = totalSeconds ~/ 60;
      final int seconds = (totalSeconds % 60).floor();
      final int millis = (((totalSeconds % 1.0) * 100).floor()).clamp(0, 99);
      return '${minutes.toString().padLeft(2, '0')}:${seconds.toString().padLeft(2, '0')}.${millis.toString().padLeft(2, '0')}';
    }
    final span = resolveMeterBarSpanAtBeat(
      beat: safeBeat,
      baseTimeSignature: controller.transport.timeSignature,
      meterChanges: controller.songMeterChanges,
    );
    final num = span.numerator > 0 ? span.numerator : 4;
    final den = span.denominator > 0 ? span.denominator : 4;
    final beatUnit = 4.0 / den;
    final offsetInBar = math.max(0.0, safeBeat - span.startBeat);
    final int beatInBar = ((offsetInBar / beatUnit).floor() + 1).clamp(1, num);
    final double remInBeat = (offsetInBar % beatUnit) / beatUnit;
    final int subDiv = ((remInBeat * (den == 8 ? 2.0 : 4.0)).floor() + 1).clamp(
      1,
      den == 8 ? 2 : 4,
    );
    return '${span.barNumber}.$beatInBar.$subDiv';
  }
}
