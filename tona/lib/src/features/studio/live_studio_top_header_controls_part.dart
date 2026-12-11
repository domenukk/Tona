part of 'live_studio_app_shell.dart';

/// Right status cluster, panel toggles, Computer MIDI Keyboard HUD, and helper pills for [_TonaLiveStudioAppState].
extension _TonaStudioTopHeaderControlsExt on _TonaLiveStudioAppState {
  Widget _buildRightStatusAndPanelsGroup(
    BuildContext context,
    StudioThemeData studioTheme, {
    bool isCompact = false,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final viewportWidth = MediaQuery.sizeOf(context).width;
    final isTouchTablet = _isTouchTabletHeaderWidth(viewportWidth);
    final collapseSecondary = _collapseSecondaryHeaderPanels(viewportWidth);
    final isNarrowTablet = _isNarrowTabletHeaderWidth(viewportWidth);
    final double clusterHeight =
        isTouchTablet
            ? _kTopBarTouchClusterHeight
            : _kTopBarDesktopClusterHeight;
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        RepaintBoundary(
          child: ValueListenableBuilder<RuntimeTelemetryFrame>(
            valueListenable: controller.telemetryNotifier,
            builder: (BuildContext context, RuntimeTelemetryFrame tele, _) {
              final rawPeakL =
                  tele.peakL.isFinite ? tele.peakL.clamp(0.0, 1.0) : 0.0;
              final rawPeakR =
                  tele.peakR.isFinite ? tele.peakR.clamp(0.0, 1.0) : 0.0;
              final playing = controller.isPlaying || tele.isRunning;
              final hasLiveAuditionPeaks = rawPeakL > 0.002 || rawPeakR > 0.002;
              final activeMetering = playing || hasLiveAuditionPeaks;
              if (!activeMetering) {
                return SizedBox(
                  key: AppConstants.topBarMasterMeterKey,
                  width: isNarrowTablet ? 0.0 : 20.0,
                  height: clusterHeight,
                );
              }
              return SizedBox(
                key: AppConstants.topBarMasterMeterKey,
                width: 20.0,
                height: clusterHeight,
                child: Center(
                  child: Tooltip(
                    message: 'Master Output Level',
                    child: _buildPillFrame(
                      studioTheme,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          _buildMiniMeterBar(rawPeakL, studioTheme, 'L'),
                          const SizedBox(width: 2.0),
                          _buildMiniMeterBar(rawPeakR, studioTheme, 'R'),
                        ],
                      ),
                    ),
                  ),
                ),
              );
            },
          ),
        ),
        if (!isNarrowTablet) ...<Widget>[
          SizedBox(width: isCompact ? 2.0 : 4.0),
          Container(
            key: const Key('top_bar_panel_toggles'),
            height: clusterHeight,
            decoration: BoxDecoration(
              color: studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
            ),
            padding: const EdgeInsets.all(1.5),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                _buildPanelTabButton(
                  key: const Key('top_bar_toggle_browser_button'),
                  icon: TonaIcon.sidebarLeft,
                  label:
                      'Toggle Browser (${KeymapController.formatDisplayChord('Meta+KeyB')})',
                  isActive: controller.dockingEngine.isBrowserOpenForWidth(
                    viewportWidth,
                  ),
                  isTouchSized: isTouchTablet,
                  studioTheme: studioTheme,
                  onTap:
                      () => controller.dockingEngine.toggleBrowserForWidth(
                        viewportWidth,
                      ),
                  onDoubleTapReset: () {
                    controller.dockingEngine.setLeftCollapsed(true);
                    controller.dockingEngine.resetSplitterDefaults();
                  },
                ),
                if (!collapseSecondary) ...<Widget>[
                  Tooltip(
                    message: 'Songs, Presets & Examples',
                    child: InkWell(
                      key: AppConstants.presetSelectorPillKey,
                      onTap:
                          () => _openPresetsBrowserDialog(context, studioTheme),
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        key: const Key('top_bar_preset_selector_box'),
                        constraints: BoxConstraints(
                          minWidth: isTouchTablet ? 34.0 : 24.0,
                          minHeight: isTouchTablet ? 30.0 : 24.0,
                        ),
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        padding: EdgeInsets.symmetric(
                          horizontal: isTouchTablet ? 6.0 : 5.0,
                          vertical: 2.0,
                        ),
                        child: TonaSvgIcon(
                          TonaIcon.folderPresets,
                          size: isTouchTablet ? 16.0 : 14.0,
                          color: studioTheme.secondaryText,
                          excludeSemantics: true,
                        ),
                      ),
                    ),
                  ),
                  _buildComputerMidiKeyboardToggle(
                    studioTheme,
                    isLight: isLight,
                    showOctaveWhenIdle: viewportWidth >= 1360.0,
                    isTouchSized: isTouchTablet,
                  ),
                ] else
                  const SizedBox(width: 2.0),
                _buildPanelTabButton(
                  key: const Key('top_bar_toggle_detail_button'),
                  innerKey: const Key('studio_dual_stacked_detail_toggle'),
                  icon: TonaIcon.bottomDock,
                  label:
                      'Toggle Detail Tray (${KeymapController.formatDisplayChord('Alt+Meta+KeyD')})',
                  isActive: !controller.dockingEngine.isBottomCollapsed,
                  isTouchSized: isTouchTablet,
                  studioTheme: studioTheme,
                  onTap: () {
                    controller.dockingEngine.toggleBottomCollapsed();
                    controller.notifyStudioChanged();
                  },
                  onDoubleTapReset: () {
                    controller.dockingEngine.setBottomCollapsed(false);
                    controller.dockingEngine.resetSplitterDefaults();
                    controller.notifyStudioChanged();
                  },
                ),
                if (!collapseSecondary)
                  _buildPanelTabButton(
                    key: const Key('top_bar_toggle_inspector_button'),
                    icon: TonaIcon.sidebarRight,
                    label:
                        'Toggle Inspector (${KeymapController.formatDisplayChord('Meta+KeyI')})',
                    isActive:
                        !controller.dockingEngine.isRightCollapsed &&
                        !controller.coProducerDrawerOpen &&
                        controller.dockingEngine.activeRightDockTab ==
                            RightDockTab.inspector,
                    isTouchSized: isTouchTablet,
                    studioTheme: studioTheme,
                    onTap:
                        () => toggleRightDockTabUnified(RightDockTab.inspector),
                    onDoubleTapReset: () {
                      if (controller.coProducerDrawerOpen) {
                        controller.toggleCoProducerDrawer();
                      }
                      controller.dockingEngine.setRightCollapsed(true);
                      controller.dockingEngine.resetSplitterDefaults();
                    },
                  ),
              ],
            ),
          ),
        ],
        if (!isCompact) ...<Widget>[
          const SizedBox(width: 4.0),
          _buildTopBarProminentAiButton(context, studioTheme, iconOnly: false),
          const SizedBox(width: 1.5),
          _buildTopBarExportButton(context, studioTheme),
        ] else if (viewportWidth >= 600.0) ...<Widget>[
          SizedBox(width: isNarrowTablet ? 2.0 : (isTouchTablet ? 4.0 : 2.0)),
          _buildTopBarProminentAiButton(
            context,
            studioTheme,
            iconOnly: true,
            isTouchSized: isTouchTablet,
            compactWidth: isNarrowTablet ? 30.0 : null,
          ),
        ],
        SizedBox(width: isTouchTablet ? 2.0 : 1.5),
        _buildTopBarMoreMenuButton(
          context,
          studioTheme,
          isCompact: isCompact,
          isTouchTablet: isTouchTablet,
          collapseSecondaryPanels: collapseSecondary,
          isNarrowTablet: isNarrowTablet,
        ),
        SizedBox(width: isTouchTablet ? 2.0 : 1.5),
        _buildPreferencesButton(
          context,
          studioTheme,
          isTouchSized: isTouchTablet,
          compactWidth: isNarrowTablet ? 30.0 : null,
        ),
      ],
    );
  }

  Future<void> _openPresetsBrowserDialog(
    BuildContext context,
    StudioThemeData studioTheme,
  ) async {
    final dialogCtx = _resolveModalNavigatorContext(context);
    if (Navigator.maybeOf(dialogCtx) == null) return;
    final scopedTm =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        controller.themeManager;
    await showDialog<void>(
      context: dialogCtx,
      builder:
          (BuildContext ctx) => StudioThemeScope(
            theme: studioTheme,
            themeManager: scopedTm,
            child: PresetBrowserDialog(controller: controller),
          ),
    );
    _restoreShellFocusAfterDialog();
  }

  bool _hasConfiguredAiCoProducer() {
    final model = controller.preferences.agent.modelName.trim();
    final endpoint = controller.preferences.agent.endpointUrl.trim();
    return (model.isNotEmpty &&
            model.toLowerCase() != 'auto' &&
            model.toLowerCase() != 'default') ||
        endpoint.isNotEmpty;
  }

  Widget _buildTopBarProminentAiButton(
    BuildContext context,
    StudioThemeData studioTheme, {
    bool iconOnly = false,
    bool isTouchSized = false,
    double? compactWidth,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final accent = isLight ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    final isOpen = controller.coProducerDrawerOpen;
    final configured = _hasConfiguredAiCoProducer();
    final isHighlighted = isOpen || configured;
    final rawModel = controller.preferences.agent.modelName.trim();
    final hasModel =
        rawModel.isNotEmpty &&
        rawModel.toLowerCase() != 'auto' &&
        rawModel.toLowerCase() != 'default';
    final shortModel =
        hasModel
            ? (rawModel.length > 14
                ? '${rawModel.substring(0, 13)}…'
                : rawModel)
            : 'AI';
    final fgColor = isHighlighted ? accent : studioTheme.secondaryText;
    final double touchHeight = isTouchSized ? _kTopBarTouchClusterHeight : 26.0;
    final double touchWidth = compactWidth ?? touchHeight;
    return Tooltip(
      message:
          hasModel
              ? 'AI Co-Producer · $rawModel'
              : 'AI Co-Producer (Open Agent Drawer)',
      child: TonaZeroLatencyTap.ink(
        gestureKey: const Key('top_bar_ai_coproducer_pill'),
        onTap: controller.toggleCoProducerDrawer,
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          height: touchHeight,
          width: iconOnly ? touchWidth : null,
          padding:
              iconOnly
                  ? EdgeInsets.zero
                  : const EdgeInsets.symmetric(horizontal: 8.0),
          alignment: iconOnly ? Alignment.center : null,
          decoration: BoxDecoration(
            color:
                isOpen
                    ? accent.withValues(alpha: 0.22)
                    : (configured
                        ? accent.withValues(alpha: 0.13)
                        : Colors.transparent),
            borderRadius: BorderRadius.circular(5.0),
          ),
          child:
              iconOnly
                  ? TonaSvgIcon(
                    TonaIcon.sparkles,
                    size: isTouchSized ? 16.0 : 14.0,
                    color: fgColor,
                  )
                  : Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      TonaSvgIcon(
                        TonaIcon.sparkles,
                        size: 12.0,
                        color: fgColor,
                      ),
                      const SizedBox(width: 4.5),
                      Text(
                        shortModel,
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
  }

  Widget _buildComputerMidiKeyboardToggle(
    StudioThemeData studioTheme, {
    required bool isLight,
    required bool showOctaveWhenIdle,
    bool isTouchSized = false,
  }) {
    final armed = _keyboardMidiInputRouter.isArmed;
    final showOctave = armed || showOctaveWhenIdle;
    final octaveLabel = 'C${_keyboardMidiInputRouter.currentOctave}';
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final fgColor = armed ? activeCyan : studioTheme.secondaryText;
    return Tooltip(
      message:
          armed
              ? 'Computer MIDI Keyboard Armed ($octaveLabel — Press M or CapsLock to mute)'
              : 'Computer MIDI Keyboard ($octaveLabel — Press M or CapsLock)',
      child: InkWell(
        key: const Key('top_bar_computer_midi_toggle'),
        onTap: () {
          if (_consumeHeaderDoubleTap('computer_midi_toggle')) {
            _keyboardMidiInputRouter.releaseAllActiveKeys();
            _keyboardMidiInputRouter.resetOctave();
            if (!TextFocusPolicy.isTextInputFocused()) {
              _shellFocusNode.requestFocus();
            }
            return;
          }
          _toggleComputerMidiKeyboard();
        },
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: const Key('top_bar_computer_midi_badge'),
          constraints: BoxConstraints(
            minWidth: isTouchSized ? 34.0 : 24.0,
            minHeight: isTouchSized ? 30.0 : 24.0,
          ),
          height: isTouchSized ? 30.0 : 24.0,
          padding: EdgeInsets.symmetric(
            horizontal: isTouchSized ? 6.0 : (showOctave ? 4.5 : 4.0),
            vertical: 2.0,
          ),
          decoration: BoxDecoration(
            color:
                armed
                    ? activeCyan.withValues(alpha: isLight ? 0.16 : 0.20)
                    : Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
          ),
          child: Center(
            widthFactor: 1.0,
            child: ExcludeSemantics(
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.piano,
                    size: isTouchSized ? 16.0 : 12.0,
                    color: fgColor,
                  ),
                  if (showOctave) ...<Widget>[
                    const SizedBox(width: 2.5),
                    Text(
                      octaveLabel,
                      key: const Key('top_bar_computer_midi_octave_label'),
                      maxLines: 1,
                      softWrap: false,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: armed ? FontWeight.w700 : FontWeight.w500,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: fgColor,
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildTopBarExportButton(
    BuildContext context,
    StudioThemeData studioTheme,
  ) {
    return Tooltip(
      message: 'Export Studio',
      child: TonaZeroLatencyTap.ink(
        gestureKey: const Key('top_bar_export_button'),
        onTap: () async {
          final dialogCtx = _resolveModalNavigatorContext(context);
          await ExportStudioModal.show(dialogCtx, controller);
          _restoreShellFocusAfterDialog();
        },
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          width: 26.0,
          height: 28.0,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
          ),
          child: ExcludeSemantics(
            child: TonaSvgIcon(
              TonaIcon.download,
              size: 13.0,
              color: studioTheme.secondaryText,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildPreferencesButton(
    BuildContext context,
    StudioThemeData studioTheme, {
    bool isTouchSized = false,
    double? compactWidth,
  }) {
    final double h = isTouchSized ? _kTopBarTouchClusterHeight : 28.0;
    final double w = compactWidth ?? h;
    return InkWell(
      key: AppConstants.preferencesButtonKey,
      onTap: () => _openPreferencesAndRestoreFocus(context),
      borderRadius: BorderRadius.circular(5.0),
      child: Tooltip(
        message:
            'Preferences (${KeymapController.formatDisplayChord('Meta+Comma')})',
        child: Container(
          height: h,
          width: w,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: Colors.transparent, width: 0.8),
          ),
          child: TonaSvgIcon(
            TonaIcon.settings,
            size: isTouchSized ? 16.0 : 14.0,
            color: studioTheme.secondaryText,
            excludeSemantics: true,
          ),
        ),
      ),
    );
  }

  Widget _buildPillFrame(
    StudioThemeData studioTheme, {
    Key? key,
    required Widget child,
  }) {
    return Container(
      key: key,
      height: 28.0,
      padding: const EdgeInsets.symmetric(horizontal: 2.5),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Center(widthFactor: 1.0, child: child),
    );
  }

  Widget _buildMiniMeterBar(
    double level,
    StudioThemeData studioTheme,
    String channel,
  ) {
    final isLight = studioTheme.isLight;
    final clampedLevel =
        (!level.isFinite || level <= 0.0) ? 0.05 : level.clamp(0.05, 1.0);
    final fillColor =
        clampedLevel > 0.92
            ? studioTheme.meterRed
            : (clampedLevel > 0.72
                ? studioTheme.meterYellow
                : studioTheme.meterGreen);
    return Container(
      key: Key('top_bar_master_meter_$channel'),
      width: 5.0,
      height: 20.0,
      decoration: BoxDecoration(
        color: isLight ? studioTheme.card : studioTheme.faderTrack,
        borderRadius: BorderRadius.circular(2.0),
      ),
      alignment: Alignment.bottomCenter,
      child: FractionallySizedBox(
        heightFactor: clampedLevel,
        child: Container(
          key: Key('top_bar_master_meter_fill_$channel'),
          decoration: BoxDecoration(
            color: fillColor,
            borderRadius: BorderRadius.circular(1.0),
          ),
        ),
      ),
    );
  }

  Widget _buildPanelTabButton({
    required Key key,
    Key? innerKey,
    required TonaIcon icon,
    required String label,
    required bool isActive,
    bool isTouchSized = false,
    required StudioThemeData studioTheme,
    required VoidCallback onTap,
    VoidCallback? onDoubleTapReset,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeAmber =
        isLight ? const Color(0xFFB45309) : studioTheme.accentAmber;
    final double minW = isTouchSized ? 34.0 : 24.0;
    final double minH = isTouchSized ? 30.0 : 24.0;
    return Tooltip(
      message: label,
      child: InkWell(
        key: key,
        onTap: () {
          if (onDoubleTapReset != null &&
              _consumeHeaderDoubleTap('panel_$label')) {
            onDoubleTapReset();
            return;
          }
          onTap();
        },
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: innerKey,
          constraints: BoxConstraints(minWidth: minW, minHeight: minH),
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color:
                isActive ? studioTheme.interactiveSurface : Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
          ),
          padding: EdgeInsets.symmetric(
            horizontal: isTouchSized ? 6.0 : 4.0,
            vertical: 2.0,
          ),
          child: TonaSvgIcon(
            icon,
            size: isTouchSized ? 16.0 : 14.0,
            color: isActive ? activeAmber : studioTheme.secondaryText,
            excludeSemantics: true,
          ),
        ),
      ),
    );
  }

  Widget _buildTransportIconButton({
    required Key key,
    required TonaIcon icon,
    required String tooltip,
    required bool isActive,
    required Color activeColor,
    required Color inactiveColor,
    required StudioThemeData studioTheme,
    required VoidCallback onTap,
    VoidCallback? onDoubleTap,
  }) {
    final viewportWidth = MediaQuery.sizeOf(context).width;
    final isTouchTablet = _isTouchTabletHeaderWidth(viewportWidth);
    final isNarrowTablet = _isNarrowTabletHeaderWidth(viewportWidth);
    return Tooltip(
      message: tooltip,
      child: InkWell(
        key: key,
        onTap: () {
          if (onDoubleTap != null &&
              _consumeHeaderDoubleTap('transport_$key')) {
            onDoubleTap();
            return;
          }
          onTap();
        },
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          height:
              isTouchTablet
                  ? _kTopBarTouchClusterHeight
                  : _kTopBarDesktopClusterHeight,
          width: isNarrowTablet ? 28.0 : (isTouchTablet ? 32.0 : 30.0),
          margin: EdgeInsets.symmetric(horizontal: isNarrowTablet ? 0.5 : 1.0),
          decoration: BoxDecoration(
            color:
                isActive
                    ? activeColor.withValues(alpha: 0.2)
                    : Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
          ),
          alignment: Alignment.center,
          child: TonaSvgIcon(
            icon,
            size: isTouchTablet ? 14.0 : 12.0,
            color: isActive ? activeColor : inactiveColor,
            excludeSemantics: true,
          ),
        ),
      ),
    );
  }

  Widget _buildViewSegmentButton({
    required Key key,
    Key? innerKey,
    required String label,
    required TonaIcon icon,
    required bool isActive,
    bool isCompact = false,
    String? tooltip,
    required StudioThemeData studioTheme,
    required VoidCallback onTap,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final activeColor = isActive ? activeCyan : studioTheme.secondaryText;
    final button = InkWell(
      key: key,
      onTap: () {
        if (_consumeHeaderDoubleTap('view_$label')) {
          if (controller.codeDrawerVisible &&
              controller.dockingEngine.zoneForPanel(
                    StudioPanelId.tonaScriptCodeDrawer,
                  ) !=
                  DockZoneId.rightInspectorCollab) {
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
          return;
        }
        onTap();
      },
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        key: innerKey,
        constraints: BoxConstraints(
          minWidth: 24.0,
          minHeight:
              _isTouchTabletHeaderWidth(MediaQuery.sizeOf(context).width)
                  ? 30.0
                  : 24.0,
        ),
        padding: EdgeInsets.symmetric(
          horizontal:
              _isNarrowTabletHeaderWidth(MediaQuery.sizeOf(context).width)
                  ? 3.5
                  : (_isTouchTabletHeaderWidth(MediaQuery.sizeOf(context).width)
                      ? 5.5
                      : (isCompact ? 4.5 : 5.0)),
          vertical: 2.0,
        ),
        decoration: BoxDecoration(
          color: isActive ? studioTheme.interactiveSurface : Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Center(
          widthFactor: 1.0,
          child: ExcludeSemantics(
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                if (!isCompact) ...<Widget>[
                  TonaSvgIcon(icon, size: 12.0, color: activeColor),
                  const SizedBox(width: 2.0),
                ],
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
                    color: activeColor,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
    final semanticLabel = label == 'Code' ? '<> Code' : label;
    final wrappedButton =
        tooltip != null
            ? Tooltip(
              message: tooltip,
              excludeFromSemantics: true,
              child: button,
            )
            : button;
    return Semantics(
      button: true,
      selected: isActive,
      label: semanticLabel,
      child: wrappedButton,
    );
  }
}
