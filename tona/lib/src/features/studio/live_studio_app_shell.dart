import 'dart:async' show unawaited;
import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/studio_bridge_web.dart'
    show subscribeBrowserUrlChanges;
import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/input/keymap_controller.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/view_models/arranger_view_model.dart';
import '../../core/view_models/collab_view_model.dart'
    show kPlaceholderSessionTitles;
import '../browser/left_collapsible_browser.dart';
import '../editor/tona_code_editor_panel.dart';
import '../export/export_studio_modal.dart';
import '../midi/midi.dart';
import '../palette/command_palette_modal.dart';
import '../preferences/preferences_modal.dart';
import '../preferences/theme_manager.dart';
import '../live_arranger/presentation/widgets/save_state_indicator.dart';
import '../visualizers_and_collab/visualizers_collab_and_agent_panel.dart';
import 'adaptive_studio_viewport.dart';
import 'bottom_detail_tray.dart';
import 'center_arrangement_timeline.dart';
import 'center_primary_workspace.dart';
import 'docking_layout_engine.dart';
import 'timeline_ruler_and_markers.dart' show resolveMeterBarSpanAtBeat;
import 'live_studio_right_inspector.dart';
import 'missing_capability_banner.dart';
import 'preset_browser_dialog.dart';
import 'project_manager_dialog.dart';
import 'track_header_column.dart' show parseTrackColorHex;
import 'web_embed_player_card.dart';
import 'window_stage_manager.dart';

import 'package:tona/src/core/widgets/tona_scroll_behavior.dart';
import 'package:tona/src/core/widgets/tona_tin_reel.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export '../export/export_studio_modal.dart';
export '../palette/command_palette_modal.dart';
export 'bottom_detail_tray.dart';
export 'center_arrangement_timeline.dart';
export 'center_primary_workspace.dart';
export 'hardware_device_rack_strip.dart';
export 'live_studio_right_inspector.dart';
export 'missing_capability_banner.dart';
export 'preset_browser_dialog.dart';
export 'project_manager_dialog.dart';
export 'sidechain_picker_card.dart';
export 'web_embed_player_card.dart';
export 'window_stage_manager.dart';

part 'live_studio_top_header.dart';
part 'live_studio_top_header_controls_part.dart';
part 'live_studio_top_header_more_menu_part.dart';
part 'live_studio_shell_shortcuts_part.dart';
part 'live_studio_shell_workspaces_part.dart';

/// Semantic alias for [TonaLiveStudioApp] matching M6.2 design and testing specs.
typedef LiveStudioAppShell = TonaLiveStudioApp;

const BoxDecoration _kShellTransparentBadgeDeco = BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.all(Radius.circular(5.0)),
  border: Border.fromBorderSide(
    BorderSide(color: Colors.transparent, width: 0.8),
  ),
);

StudioThemeData _resolveShellStudioTheme(
  BuildContext context,
  TonaStudioController controller,
) => StudioThemeScope.resolveEffective(
  context,
  fallbackPreset: controller.preferences.theme.themePreset,
  explicit: controller.themeManager.theme,
);

/// Root Unified Collaborative DAW Application (`Tracks Z, AA, AC, AD, AG, AI, AJ, AO, AP, AQ`).
///
/// Boots in Invisible Studio Mode by default (`initialShowCodeEditor = false`) so
/// the Tona Code Drawer stays hidden until toggled via `⌥⌘C` or the `Code` button,
/// scales continuously across Phone (`<600 dp`), Tablet (`600–1024 dp`), and Desktop
/// (`>1024 dp`) via [AdaptiveStudioViewport], supports compact `?embed=1` mode via
/// [WebEmbedPlayerCard], and wraps the tree in [StudioThemeScope].
class _StudioErrorBoundary extends StatefulWidget {
  const _StudioErrorBoundary({required this.controller, required this.child});

  final TonaStudioController controller;
  final Widget child;

  @override
  State<_StudioErrorBoundary> createState() => _StudioErrorBoundaryState();
}

class _StudioErrorBoundaryState extends State<_StudioErrorBoundary> {
  @override
  Widget build(BuildContext context) {
    if (widget.controller.store.hydrationError != null) {
      final scope = StudioThemeScope.maybeOf(context);
      final studioTheme = _resolveShellStudioTheme(context, widget.controller);
      final errColor =
          (studioTheme.mode == StudioThemeMode.abletonLight ||
                  studioTheme.background.computeLuminance() > 0.45)
              ? const Color(0xFFB91C1C)
              : AppConstants.statusError;
      return StudioThemeScope(
        theme: studioTheme,
        themeManager: scope?.themeManager ?? widget.controller.themeManager,
        child: Scaffold(
          backgroundColor: studioTheme.background,
          body: Center(
            child: Container(
              key: const Key('studio_error_boundary_card'),
              padding: const EdgeInsets.all(24.0),
              decoration: BoxDecoration(
                color: studioTheme.surface,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: errColor, width: 0.8),
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: () {
                      widget.controller.initialize(restoreFromDisk: false);
                      setState(
                        () => widget.controller.store.hydrationError = null,
                      );
                    },
                    child: Container(
                      key: const Key('studio_error_boundary_title_badge'),
                      height: 28.0,
                      padding: const EdgeInsets.symmetric(horizontal: 12.0),
                      decoration: _kShellTransparentBadgeDeco,
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.bolt,
                              color: errColor,
                              size: 16.0,
                            ),
                            const SizedBox(width: 8.0),
                            Text(
                              'Project Recovery',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                color: studioTheme.primaryText,
                                fontSize: 12.0,
                                height: 1.0,
                                fontWeight: FontWeight.bold,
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
                  const SizedBox(height: 16.0),
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap:
                        () => setState(
                          () => widget.controller.store.hydrationError = null,
                        ),
                    child: Container(
                      key: const Key('studio_error_boundary_message_badge'),
                      padding: const EdgeInsets.all(12.0),
                      decoration: _kShellTransparentBadgeDeco,
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          'Local project storage could not be loaded.',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            color: studioTheme.secondaryText,
                            fontSize: 11.0,
                            height: 1.0,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 24.0),
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      InkWell(
                        key: const Key('studio_error_reset_btn'),
                        onTap: () {
                          widget.controller.initialize(restoreFromDisk: false);
                          setState(
                            () => widget.controller.store.hydrationError = null,
                          );
                        },
                        child: Container(
                          height: 28.0,
                          padding: const EdgeInsets.symmetric(horizontal: 16.0),
                          decoration: BoxDecoration(
                            color: errColor.withValues(alpha: 0.2),
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(color: errColor, width: 0.8),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              'Reset Project',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                color: studioTheme.primaryText,
                                fontSize: 11.0,
                                height: 1.0,
                                fontWeight: FontWeight.bold,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 16.0),
                      TonaZeroLatencyTap.ink(
                        gestureKey: const Key('studio_error_retry_btn'),
                        onTap:
                            () => setState(
                              () =>
                                  widget.controller.store.hydrationError = null,
                            ),
                        onDoubleTap: () {
                          widget.controller.initialize(restoreFromDisk: false);
                          setState(
                            () => widget.controller.store.hydrationError = null,
                          );
                        },
                        child: Container(
                          height: 28.0,
                          padding: const EdgeInsets.symmetric(horizontal: 16.0),
                          decoration: BoxDecoration(
                            color: studioTheme.interactiveSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: studioTheme.divider,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              'Try Again',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                color: studioTheme.primaryText,
                                fontSize: 11.0,
                                height: 1.0,
                                fontWeight: FontWeight.bold,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    }

    return widget.child;
  }
}

class TonaLiveStudioApp extends StatefulWidget {
  const TonaLiveStudioApp({
    required this.controller,
    this.initialShowCodeEditor = false,
    this.initialCodeFirstMode = false,
    this.embedMode = false,
    super.key,
  });

  final TonaStudioController controller;
  final bool initialShowCodeEditor;
  final bool initialCodeFirstMode;
  final bool embedMode;

  @override
  State<TonaLiveStudioApp> createState() => TonaLiveStudioAppState();
}

typedef _TonaLiveStudioAppState = TonaLiveStudioAppState;

class TonaLiveStudioAppState extends State<TonaLiveStudioApp>
    with WidgetsBindingObserver {
  final GlobalKey<NavigatorState> _shellNavigatorKey =
      GlobalKey<NavigatorState>(debugLabel: 'studio_shell_navigator');
  final GlobalKey _tabletStageKey = GlobalKey(debugLabel: 'live_tablet_stage');
  final GlobalKey _desktopStageKey = GlobalKey(
    debugLabel: 'live_desktop_stage',
  );
  VoidCallback? _unsubscribeBrowserUrlChanges;
  bool _incomingSongDialogVisible = false;
  final ScrollController _timelineScrollController = ScrollController();
  final FocusNode _shellFocusNode = FocusNode(
    debugLabel: 'studio_shell_root_focus',
  );
  final BottomDetailTrayController _bottomTrayController =
      BottomDetailTrayController(
        initialTab: BottomDetailTab.devices,
        initialPatternMode: PatternSubMode.pianoRoll,
      );
  late final KeyboardMidiInputRouter _keyboardMidiInputRouter;
  bool _showTimeInSeconds = false,
      _metronomeEnabled = false,
      _isTakeRecording = false;
  bool _didInitViewportCode = false,
      _wasTabletViewport = false,
      _autoDesktopCode = false,
      _suppressCodeSync = false,
      _lastObservedCodeVisible = false;
  String _activeQuantization = '1/16';
  Duration _lastShellPointerDownTimestamp = Duration.zero;
  final Map<String, Duration> _headerTapTimestamps = <String, Duration>{};

  bool get isTakeRecording => _isTakeRecording;
  BottomDetailTrayController get bottomTrayController => _bottomTrayController;

  bool _consumeHeaderDoubleTap(String id) {
    final now =
        _lastShellPointerDownTimestamp > Duration.zero
            ? _lastShellPointerDownTimestamp
            : SchedulerBinding.instance.currentSystemFrameTimeStamp;
    final prev = _headerTapTimestamps[id];
    if (prev != null &&
        now > prev &&
        (now - prev) <= const Duration(milliseconds: 300)) {
      _headerTapTimestamps.remove(id);
      return true;
    }
    _headerTapTimestamps[id] = now;
    return false;
  }

  StudioThemeData _resolveStudioTheme(BuildContext context) =>
      _resolveShellStudioTheme(context, controller);

  void selectBottomDetailTab(BottomDetailTab tab, {PatternSubMode? subMode}) {
    if (controller.dockingEngine.isBottomCollapsed) {
      controller.dockingEngine.toggleBottomCollapsed();
    }
    subMode != null
        ? _bottomTrayController.setPatternSubMode(subMode)
        : _bottomTrayController.setTab(tab);
    controller.notifyStudioChanged();
  }

  void _selectAdjacentTrack(int delta) {
    final strips = controller.arrangementTrackStrips;
    if (strips.isEmpty) return;
    final currentId = controller.selectedInstrumentId;
    int currentIdx = strips.indexWhere((s) => s.trackId == currentId);
    if (currentIdx < 0) currentIdx = 0;
    final nextIdx = (currentIdx + delta).clamp(0, strips.length - 1);
    controller.selectTrackByIndex(nextIdx);
  }

  void startTakeRecording() {
    setState(() => _isTakeRecording = true);
    controller.dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'start_take_recording',
      'timestamp_ms': DateTime.now().millisecondsSinceEpoch,
    });
  }

  void stopTakeRecording() {
    final savedBeat = controller.transport.playheadBeat,
        wasPlaying = controller.transport.isPlaying;
    setState(() => _isTakeRecording = false);
    controller.dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'stop_take_recording',
      'timestamp_ms': DateTime.now().millisecondsSinceEpoch,
    });
    if (!wasPlaying) controller.seekToBeat(savedBeat);
  }

  bool isTrackArmed(String trackId) => controller.arrangementTrackStrips.any(
    (s) => s.trackId == trackId && s.isArmed,
  );

  void handleToggleRecordArm(String trackId) {
    controller.toggleTrackArm(trackId);
    controller.dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_arm',
      'track_id': trackId,
      'armed': isTrackArmed(trackId),
    });
    _updateShellState(() {});
  }

  void handleBounceInPlace(
    String trackId, {
    double startBeat = 0.0,
    double? durationBeats,
  }) {
    final double resolvedDuration =
        durationBeats ?? (4.0 * _resolveShellBeatsPerBar(controller));
    controller.bounceTrackInPlace(
      trackId,
      startBeat: startBeat,
      durationBeats: resolvedDuration,
    );
    _updateShellState(() {});
  }

  TonaStudioController get controller => widget.controller;

  void _updateShellState(VoidCallback fn) => setState(fn);

  void openCommandPalette() => _openCommandPaletteAndRestoreFocus();

  static bool _isTabletCodeViewport(Size s) =>
      s.width <= 1024.0 || (s.width <= 1200.0 && s.height <= 860.0);

  Size _currentViewportSize({bool allowInheritedLookup = true}) {
    if (allowInheritedLookup && mounted) {
      final mq = MediaQuery.maybeSizeOf(context);
      if (mq != null) return mq;
    }
    final v =
        (allowInheritedLookup && mounted ? View.maybeOf(context) : null) ??
        WidgetsBinding.instance.platformDispatcher.views.firstOrNull;
    return v != null && v.devicePixelRatio > 0
        ? v.physicalSize / v.devicePixelRatio
        : const Size(1440, 900);
  }

  void _setAutoCodeVisible(bool visible) {
    _suppressCodeSync = true;
    controller.setCodeDrawerVisible(visible);
    _lastObservedCodeVisible = controller.codeDrawerVisible;
    _suppressCodeSync = false;
  }

  void _onControllerCodeCheck() {
    final cur = controller.codeDrawerVisible;
    if (!_suppressCodeSync && cur != _lastObservedCodeVisible) {
      _autoDesktopCode = false;
    }
    _lastObservedCodeVisible = cur;
  }

  void _syncViewportCodeVisibility({
    required bool initial,
    bool allowInheritedLookup = true,
  }) {
    final isTab = _isTabletCodeViewport(
      _currentViewportSize(allowInheritedLookup: allowInheritedLookup),
    );
    if (initial) {
      _wasTabletViewport = isTab;
      final wantCodeFirst =
          !widget.embedMode &&
          (widget.initialCodeFirstMode ||
              controller.preferencesVm.startInCodeFirstMode);
      if (wantCodeFirst) {
        _autoDesktopCode = false;
        _suppressCodeSync = true;
        controller.setCodePadLayoutMode(CodePadLayoutMode.fullStage);
        _lastObservedCodeVisible = controller.codeDrawerVisible;
        _suppressCodeSync = false;
      } else {
        _autoDesktopCode = widget.initialShowCodeEditor;
        _setAutoCodeVisible(widget.initialShowCodeEditor && !isTab);
      }
    } else if (isTab != _wasTabletViewport) {
      _wasTabletViewport = isTab;
      if (_autoDesktopCode && !controller.isCodeFirstMode) {
        _setAutoCodeVisible(!isTab);
      }
    }
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _keyboardMidiInputRouter =
        KeyboardMidiInputRouter.instance..controller = widget.controller;
    controller.addListener(_onControllerCodeCheck);
    controller.pendingIncomingSongPrompt.addListener(
      _onPendingIncomingSongChanged,
    );
    _unsubscribeBrowserUrlChanges = subscribeBrowserUrlChanges((Uri uri) {
      if (!mounted) return;
      unawaited(
        controller.handleIncomingUrlTarget(
          uri,
          promptIfReplacingExisting: true,
        ),
      );
    });
    controller.preferencesVm
      ..attachKeymapController(controller.keymapController)
      ..attachWebAudioDriver(controller.webAudio);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _onPendingIncomingSongChanged();
      if (!widget.embedMode && !TextFocusPolicy.isTextInputFocused()) {
        _shellFocusNode.requestFocus();
      }
    });
  }

  void _onPendingIncomingSongChanged() {
    if (!mounted || _incomingSongDialogVisible) return;
    final req = controller.pendingIncomingSongPrompt.value;
    if (req == null) return;
    final navContext = _shellNavigatorKey.currentContext;
    if (navContext == null) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _onPendingIncomingSongChanged();
      });
      return;
    }
    _incomingSongDialogVisible = true;
    final studioTheme = _resolveStudioTheme(navContext);
    unawaited(
      showDialog<bool>(
        context: navContext,
        barrierDismissible: true,
        builder: (BuildContext dialogContext) {
          return AlertDialog(
            key: const Key('incoming_song_confirm_dialog'),
            backgroundColor: studioTheme.surface,
            surfaceTintColor: Colors.transparent,
            shape: const RoundedRectangleBorder(
              borderRadius: BorderRadius.all(Radius.circular(10.0)),
              side: BorderSide(width: 0.0, style: BorderStyle.none),
            ),
            title: Text(
              'Load "${req.incomingTitle}"?',
              style: TextStyle(
                color: studioTheme.primaryText,
                fontSize: 16.0,
                fontWeight: FontWeight.w600,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  'You currently have "${req.currentTitle}" open. '
                  'Load "${req.incomingTitle}" instead?',
                  style: TextStyle(
                    color: studioTheme.primaryText,
                    fontSize: 13.5,
                    height: 1.4,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
                const SizedBox(height: 10.0),
                Text(
                  'Source: ${req.sourceKind.label}'
                  '${req.sessionHash != null ? ' · ${req.sessionHash}' : ''}. '
                  'Your current song stays saved locally.',
                  style: TextStyle(
                    color: studioTheme.secondaryText,
                    fontSize: 12.0,
                    height: 1.35,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ],
            ),
            actions: <Widget>[
              TextButton(
                key: const Key('incoming_song_keep_current_btn'),
                style: TextButton.styleFrom(
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  shape: const RoundedRectangleBorder(
                    borderRadius: BorderRadius.all(Radius.circular(5.0)),
                  ),
                ),
                onPressed: () => Navigator.of(dialogContext).pop(false),
                child: Text(
                  'Keep Current',
                  style: TextStyle(
                    color: studioTheme.secondaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
              FilledButton(
                key: const Key('incoming_song_load_new_btn'),
                style: FilledButton.styleFrom(
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  backgroundColor: studioTheme.accentCyan,
                  foregroundColor: studioTheme.background,
                  shape: const RoundedRectangleBorder(
                    borderRadius: BorderRadius.all(Radius.circular(5.0)),
                  ),
                ),
                onPressed: () => Navigator.of(dialogContext).pop(true),
                child: const Text(
                  'Load New Song',
                  style: TextStyle(
                    fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
                  ),
                ),
              ),
            ],
          );
        },
      ).then((bool? loadNew) async {
        _incomingSongDialogVisible = false;
        if (!mounted) return;
        if (loadNew == true) {
          await controller.confirmPendingIncomingSongLoad();
        } else {
          controller.dismissPendingIncomingSongLoad();
        }
      }),
    );
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _syncViewportCodeVisibility(initial: !_didInitViewportCode);
    _didInitViewportCode = true;
  }

  @override
  void didChangeMetrics() {
    if (mounted) {
      _syncViewportCodeVisibility(initial: false, allowInheritedLookup: false);
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final paused =
        state == AppLifecycleState.paused ||
        state == AppLifecycleState.hidden ||
        state == AppLifecycleState.detached;
    controller.setAppBackgroundPaused(paused);
  }

  @override
  void didUpdateWidget(covariant TonaLiveStudioApp oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_onControllerCodeCheck);
      oldWidget.controller.pendingIncomingSongPrompt.removeListener(
        _onPendingIncomingSongChanged,
      );
      widget.controller.addListener(_onControllerCodeCheck);
      widget.controller.pendingIncomingSongPrompt.addListener(
        _onPendingIncomingSongChanged,
      );
      _keyboardMidiInputRouter.controller = widget.controller;
      widget.controller.preferencesVm
        ..attachKeymapController(widget.controller.keymapController)
        ..attachWebAudioDriver(widget.controller.webAudio);
    }
    if (oldWidget.initialShowCodeEditor != widget.initialShowCodeEditor ||
        oldWidget.initialCodeFirstMode != widget.initialCodeFirstMode) {
      _syncViewportCodeVisibility(initial: true);
    }
  }

  @override
  void dispose() {
    _unsubscribeBrowserUrlChanges?.call();
    _unsubscribeBrowserUrlChanges = null;
    WidgetsBinding.instance.removeObserver(this);
    controller.removeListener(_onControllerCodeCheck);
    controller.pendingIncomingSongPrompt.removeListener(
      _onPendingIncomingSongChanged,
    );
    if (_keyboardMidiInputRouter.controller == widget.controller) {
      _keyboardMidiInputRouter.controller = null;
    }
    _timelineScrollController.dispose();
    _shellFocusNode.dispose();
    _bottomTrayController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
        controller.preferencesVm,
        controller.store.workspaceSliceNotifier,
        controller.store.hydrationErrorNotifier,
      ]),
      builder: (BuildContext outerContext, _) {
        final studioTheme = _resolveStudioTheme(outerContext);
        final isLightTheme =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        const btnShape = RoundedRectangleBorder(
          borderRadius: BorderRadius.all(Radius.circular(5.0)),
        );
        return StudioThemeScope(
          theme: studioTheme,
          themeManager:
              StudioThemeScope.maybeOf(outerContext)?.themeManager ??
              controller.themeManager,
          child: MaterialApp(
            navigatorKey: _shellNavigatorKey,
            title: AppConstants.appTitle,
            debugShowCheckedModeBanner: false,
            scrollBehavior: const TonaStudioScrollBehavior(),
            builder:
                (BuildContext context, Widget? child) => MediaQuery(
                  data: MediaQuery.of(context).copyWith(
                    textScaler: controller.preferencesVm.effectiveTextScaler,
                  ),
                  child: _StudioErrorBoundary(
                    controller: controller,
                    child: child ?? const SizedBox.shrink(),
                  ),
                ),
            theme: ThemeData(
              brightness: isLightTheme ? Brightness.light : Brightness.dark,
              fontFamily: 'Roboto',
              scaffoldBackgroundColor: studioTheme.background,
              colorScheme: (isLightTheme
                  ? ColorScheme.light
                  : ColorScheme.dark)(
                primary: studioTheme.accentCyan,
                secondary: studioTheme.accentTeal,
                surface: studioTheme.surface,
                error: AppConstants.statusError,
              ),
              dividerColor: studioTheme.divider,
              scrollbarTheme: buildTonaScrollbarTheme(
                studioTheme.secondaryText,
              ),
              tooltipTheme: studioTheme.tooltipTheme,
              dialogTheme: DialogThemeData(
                backgroundColor: studioTheme.surface,
                surfaceTintColor: Colors.transparent,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(10.0),
                  side: BorderSide.none,
                ),
              ),
              elevatedButtonTheme: ElevatedButtonThemeData(
                style: ElevatedButton.styleFrom(shape: btnShape),
              ),
              outlinedButtonTheme: OutlinedButtonThemeData(
                style: OutlinedButton.styleFrom(shape: btnShape),
              ),
              textButtonTheme: TextButtonThemeData(
                style: TextButton.styleFrom(shape: btnShape),
              ),
              useMaterial3: true,
            ),
            onGenerateInitialRoutes:
                (String initialRoute) => <Route<void>>[
                  _buildShellRoute(RouteSettings(name: initialRoute)),
                ],
            onGenerateRoute: _buildShellRoute,
          ),
        );
      },
    );
  }

  Widget _buildScaledWorkstationShell(
    BuildContext context, {
    required Key key,
    required bool isTablet,
  }) {
    final studioTheme = _resolveStudioTheme(context);
    final codeZone = controller.dockingEngine.zoneForPanel(
      StudioPanelId.tonaScriptCodeDrawer,
    );
    final isCodeInRightZone = codeZone == DockZoneId.rightInspectorCollab;
    return Scaffold(
      key: key,
      backgroundColor: studioTheme.background,
      body: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            _buildTopTransportAndDockHeader(context, studioTheme),
            if (controller.midiLearnActive) const MidiLearnBanner(),
            if (controller.shouldShowMissingCapabilityBanner)
              MissingCapabilityBanner(controller: controller),
            if (controller.lastStatusBanner != null)
              StudioStatusBannerStrip(controller: controller),
            Divider(height: 0.8, thickness: 0.8, color: studioTheme.divider),
            Expanded(
              child:
                  isTablet
                      ? _buildTabletWorkspace(
                        studioTheme: studioTheme,
                        isCodeInRightZone: isCodeInRightZone,
                      )
                      : _buildDesktopWorkspace(
                        studioTheme: studioTheme,
                        isCodeInRightZone: isCodeInRightZone,
                      ),
            ),
            Divider(height: 0.8, thickness: 0.8, color: studioTheme.divider),
            _buildInfoViewHudBar(studioTheme),
          ],
        ),
      ),
    );
  }
}
