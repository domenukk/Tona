import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../arranger/sample_timeline_clip_view.dart';
import '../live_performance/live_arranger_fx_and_library_panel.dart';
import '../preferences/theme_manager.dart';
import '../sequencer/piano_roll_and_drums_panel.dart';
import '../sequencer/sampler_chop_panel.dart';
import 'arrangement_minimap.dart';
import 'automation_lanes_view.dart';
import 'hardware_device_rack_strip.dart';
import 'video_stage_panel.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'bottom_detail_tray_audio_clip_part.dart';
part 'bottom_detail_tray_automation_part.dart';
part 'bottom_detail_tray_controller_part.dart';
part 'bottom_detail_tray_tabs_part.dart';

/// Semantic keys for Bottom Detail Tray controls and mode tabs (`Track M2.4`).
abstract final class BottomDetailTrayKeys {
  static const Key root = Key('bottom_detail_tray'),
      resizeHandle = Key('bottom_detail_resize_handle');
  static const Key collapseBtn = Key('bottom_detail_collapse_btn'),
      tabDevices = Key('bottom_detail_tab_devices');
  static const Key tabPattern = Key('bottom_detail_tab_pattern'),
      tabAudio = Key('bottom_detail_tab_audio');
  static const Key tabVideo = Key('bottom_detail_tab_video'),
      tabAutomation = Key('bottom_detail_tab_automation');
  static const Key patternSubModePianoRoll = Key('pattern_submode_piano_roll');
  static const Key patternSubModeDrumMatrix = Key(
    'pattern_submode_drum_matrix',
  );
  static const Key audioWaveformEditor = Key('audio_waveform_editor');
  static const Key audioZoomInBtn = Key('audio_zoom_in_btn'),
      audioZoomOutBtn = Key('audio_zoom_out_btn');
  static const Key audioZoomResetBtn = Key('audio_zoom_reset_btn'),
      audioTransientToggle = Key('audio_transient_toggle');
  static const Key videoStagePreview = Key('video_stage_preview'),
      videoBloomSlider = Key('video_bloom_slider');
  static const Key videoStrobeSlider = Key('video_strobe_slider'),
      videoThemeSelector = Key('video_theme_selector');
  static const Key videoPopoutBtn = Key('video_popout_btn'),
      videoFullscreenToggle = Key('video_fullscreen_toggle');
  static const Key videoStageExportBtn = Key('video_stage_export_btn');
  static const Key automationLaneSelector = Key('automation_lane_selector'),
      automationCurveCanvas = Key('automation_curve_canvas');
  static const Key automationAddPointBtn = Key('automation_add_point_btn'),
      automationDeletePointBtn = Key('automation_delete_point_btn');
  static const Key automationCurveTypePill = Key('automation_curve_type_pill');
}

/// M2.4 Single Resizable Bottom Detail Tray (`Devices` | `Pattern` | `Audio` | `Video` | `Automation`).
class BottomDetailTray extends StatefulWidget {
  const BottomDetailTray({
    required this.controller,
    this.trayController,
    this.defaultHeight = 240.0,
    this.minHeight = 180.0,
    this.maxHeight = 420.0,
    this.initialTab = BottomDetailTab.devices,
    this.initialExpanded = true,
    this.isShellEmbedded = false,
    this.onTabChanged,
    this.onCollapseChanged,
    this.onHeightChanged,
    this.studioTheme,
    super.key,
  });

  final TonaStudioController controller;
  final BottomDetailTrayController? trayController;
  final double defaultHeight, minHeight, maxHeight;
  final BottomDetailTab initialTab;
  final bool initialExpanded;
  final bool isShellEmbedded;
  final ValueChanged<BottomDetailTab>? onTabChanged;
  final ValueChanged<bool>? onCollapseChanged;
  final ValueChanged<double>? onHeightChanged;
  final StudioThemeData? studioTheme;

  @override
  State<BottomDetailTray> createState() => BottomDetailTrayState();
}

class BottomDetailTrayState extends State<BottomDetailTray> {
  late BottomDetailTab _activeTab;
  late PatternSubMode _patternSubMode;
  late bool _isExpanded;
  late double _height;
  StudioWorkbenchTab? _auxiliaryWorkbenchTab;
  StudioWorkbenchTab? _lastWorkbenchTab;
  String? _lastTrackId;
  String? _lastClipId;
  double _dragStartY = 0.0;
  double _dragStartHeight = 0.0;

  double _audioZoomFactor = 1.0;
  bool _audioShowTransients = true;
  AudioDetailSubMode _audioSubMode = AudioDetailSubMode.sampler;

  int _activeLaneIndex = 0;
  int? _selectedPointIndex;
  late List<AutomationCurvePoint> _automationPoints;
  final Map<String, List<AutomationCurvePoint>> _laneAutomationCache =
      <String, List<AutomationCurvePoint>>{};
  int _lastDevicesSliceVer = -1;
  bool _splitRackCollapsed = false;

  static const List<String> _defaultAutomationLanes = <String>[
    'Cutoff (Hz)',
    'Resonance',
    'Volume (dB)',
    'Pan',
    'Drive',
    'Reverb Mix',
    'Master Tempo (BPM)',
  ];

  BottomDetailTab get activeTab => _activeTab;
  PatternSubMode get patternSubMode => _patternSubMode;
  bool get isExpanded => _isExpanded;
  double get currentHeight => _height;

  void _updateTrayState(VoidCallback fn) => setState(fn);

  void _applyWorkbenchTab(StudioWorkbenchTab tab) {
    switch (tab) {
      case StudioWorkbenchTab.pianoRoll:
        _auxiliaryWorkbenchTab = null;
        _activeTab = BottomDetailTab.pattern;
        _patternSubMode = PatternSubMode.pianoRoll;
      case StudioWorkbenchTab.drumMatrix:
        _auxiliaryWorkbenchTab = null;
        _activeTab = BottomDetailTab.pattern;
        _patternSubMode = PatternSubMode.drumMatrix;
      case StudioWorkbenchTab.samplerChops:
        _auxiliaryWorkbenchTab = null;
        _activeTab = BottomDetailTab.audio;
      case StudioWorkbenchTab.fxAndPunchIn:
        _auxiliaryWorkbenchTab = null;
        _activeTab = BottomDetailTab.devices;
      case StudioWorkbenchTab.arranger || StudioWorkbenchTab.moduleLibrary:
        _auxiliaryWorkbenchTab = tab;
    }
  }

  @override
  void initState() {
    super.initState();
    _activeTab = widget.trayController?.activeTab ?? widget.initialTab;
    _patternSubMode =
        widget.trayController?.patternSubMode ?? PatternSubMode.pianoRoll;
    if (widget.isShellEmbedded) _applyWorkbenchTab(widget.controller.activeTab);
    _isExpanded = widget.trayController?.isExpanded ?? widget.initialExpanded;
    _height = widget.trayController?.height ?? widget.defaultHeight;
    _lastWorkbenchTab = widget.controller.activeTab;
    _lastTrackId = widget.controller.selectedInstrumentId;
    _lastClipId = widget.controller.arranger.activeClipId;
    _lastDevicesSliceVer =
        widget.controller.store.devicesSlice?.sliceVersion.value ?? -1;
    _syncAutomationPointsFromController();
    widget.trayController?.addListener(_onTrayControllerUpdated);
    widget.controller.addListener(_onStudioControllerUpdated);
    if (!widget.isShellEmbedded)
      HardwareKeyboard.instance.addHandler(_handleGlobalKey);
  }

  @override
  void didUpdateWidget(covariant BottomDetailTray oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_onStudioControllerUpdated);
      widget.controller.addListener(_onStudioControllerUpdated);
      _lastWorkbenchTab = widget.controller.activeTab;
      _lastTrackId = widget.controller.selectedInstrumentId;
      _lastClipId = widget.controller.arranger.activeClipId;
      _lastDevicesSliceVer =
          widget.controller.store.devicesSlice?.sliceVersion.value ?? -1;
      _syncAutomationPointsFromController();
    }
    if (oldWidget.trayController != widget.trayController) {
      oldWidget.trayController?.removeListener(_onTrayControllerUpdated);
      widget.trayController?.addListener(_onTrayControllerUpdated);
      if (widget.trayController != null) {
        _activeTab = widget.trayController!.activeTab;
        _patternSubMode = widget.trayController!.patternSubMode;
        _isExpanded = widget.trayController!.isExpanded;
        _height = widget.trayController!.height;
      }
    }
    if (oldWidget.isShellEmbedded != widget.isShellEmbedded) {
      if (!oldWidget.isShellEmbedded)
        HardwareKeyboard.instance.removeHandler(_handleGlobalKey);
      if (!widget.isShellEmbedded)
        HardwareKeyboard.instance.addHandler(_handleGlobalKey);
    }
    if (widget.defaultHeight != oldWidget.defaultHeight) {
      _height = widget.defaultHeight.clamp(widget.minHeight, widget.maxHeight);
    }
  }

  @override
  void dispose() {
    if (!widget.isShellEmbedded)
      HardwareKeyboard.instance.removeHandler(_handleGlobalKey);
    widget.controller.removeListener(_onStudioControllerUpdated);
    widget.trayController?.removeListener(_onTrayControllerUpdated);
    super.dispose();
  }

  void _onTrayControllerUpdated() {
    final tc = widget.trayController;
    if (tc == null) return;
    if (_activeTab != tc.activeTab ||
        _patternSubMode != tc.patternSubMode ||
        _isExpanded != tc.isExpanded ||
        (_height - tc.height).abs() > 0.001) {
      setState(() {
        _auxiliaryWorkbenchTab = null;
        _activeTab = tc.activeTab;
        _patternSubMode = tc.patternSubMode;
        _isExpanded = tc.isExpanded;
        _height = tc.height;
      });
      _syncWorkbenchTabFromTrayTab(_activeTab);
    }
  }

  void _onStudioControllerUpdated() {
    final curTrack = widget.controller.selectedInstrumentId;
    final curClip = widget.controller.arranger.activeClipId;
    final curDevVer =
        widget.controller.store.devicesSlice?.sliceVersion.value ?? -1;
    final changed =
        curTrack != _lastTrackId ||
        curClip != _lastClipId ||
        curDevVer != _lastDevicesSliceVer;
    if (changed) {
      _lastDevicesSliceVer = curDevVer;
      _syncAutomationPointsFromController();
    }
    if (widget.controller.activeTab != _lastWorkbenchTab) {
      setState(() {
        _lastWorkbenchTab = widget.controller.activeTab;
        _applyWorkbenchTab(widget.controller.activeTab);
      });
    }
    if (widget.isShellEmbedded) {
      if (changed) {
        setState(() {
          _lastClipId = curClip;
          _lastTrackId = curTrack;
        });
      }
      return;
    }
    if (curTrack != null && curTrack != _lastTrackId) {
      _lastTrackId = curTrack;
      if (_activeTab != BottomDetailTab.devices) selectTrack(curTrack);
    }
    if (curClip != null && curClip != _lastClipId) {
      _lastClipId = curClip;
      openClip(curClip, trackId: curTrack);
    }
    if (changed && mounted) setState(() {});
  }

  bool _handleGlobalKey(KeyEvent event) {
    if (event is! KeyDownEvent) return false;
    final kb = HardwareKeyboard.instance;
    if (kb.isControlPressed ||
        kb.isMetaPressed ||
        kb.isAltPressed ||
        kb.isShiftPressed ||
        TextFocusPolicy.isTextInputFocused()) {
      return false;
    }
    final isTyping =
        FocusManager.instance.primaryFocus?.context?.widget is EditableText;
    if (!isTyping && event.logicalKey == LogicalKeyboardKey.keyD) {
      toggleCollapse();
      return true;
    }
    return false;
  }

  void toggleCollapse() {
    setState(() => _isExpanded = !_isExpanded);
    widget.trayController?.setExpanded(_isExpanded);
    widget.onCollapseChanged?.call(_isExpanded);
  }

  void _updateHeight(double newHeight) {
    final clamped = newHeight.clamp(widget.minHeight, widget.maxHeight);
    if ((_height - clamped).abs() > 0.001) {
      setState(() {
        _height = clamped;
        if (!_isExpanded) _isExpanded = true;
      });
      widget.trayController?.setHeight(_height);
      widget.onHeightChanged?.call(_height);
    }
  }

  void _syncWorkbenchTabFromTrayTab(BottomDetailTab tab) {
    final StudioWorkbenchTab? target = switch (tab) {
      BottomDetailTab.devices => StudioWorkbenchTab.fxAndPunchIn,
      BottomDetailTab.pattern =>
        _patternSubMode == PatternSubMode.pianoRoll
            ? StudioWorkbenchTab.pianoRoll
            : StudioWorkbenchTab.drumMatrix,
      BottomDetailTab.audio => StudioWorkbenchTab.samplerChops,
      BottomDetailTab.video || BottomDetailTab.automation => null,
    };
    if (target != null) {
      _lastWorkbenchTab = target;
      widget.controller.selectWorkbenchTab(target);
    }
  }

  void setTab(BottomDetailTab tab) {
    widget.controller.setHoverInfo('');
    final sel = widget.controller.selectedInstrumentId;
    if (tab == BottomDetailTab.audio &&
        widget.controller.activeSampleChop != null) {
      if (sel == null ||
          !widget.controller.sampleChops.any((c) => c.instrumentId == sel)) {
        widget.controller.selectSampleChop(
          widget.controller.selectedSampleChopIndex,
        );
      }
    }
    setState(() {
      _auxiliaryWorkbenchTab = null;
      _activeTab = tab;
      _lastTrackId = widget.controller.selectedInstrumentId;
      _lastClipId = widget.controller.arranger.activeClipId;
      if (!_isExpanded) _isExpanded = true;
      if (tab == BottomDetailTab.automation)
        _syncAutomationPointsFromController();
    });
    _syncWorkbenchTabFromTrayTab(tab);
    widget.trayController?.setTab(tab);
    widget.onTabChanged?.call(tab);
  }

  void setPatternSubMode(PatternSubMode mode) {
    widget.controller.setHoverInfo('');
    final sel = widget.controller.selectedInstrumentId;
    if (mode == PatternSubMode.pianoRoll &&
        widget.controller.activeMelodicSequence != null) {
      if (sel == null ||
          !widget.controller.lens.melodicSequences.any(
            (s) => s.instrumentId == sel,
          )) {
        widget.controller.selectMelodicSequence(
          widget.controller.selectedMelodicSequenceIndex,
        );
      }
    } else if (mode == PatternSubMode.drumMatrix &&
        widget.controller.activeDrumPattern != null) {
      if (sel != null &&
          !widget.controller.lens.drumPatterns.any(
            (d) => d.instrumentId == sel,
          )) {
        widget.controller.selectDrumPattern(
          widget.controller.selectedDrumPatternIndex,
        );
      }
    }
    setState(() {
      _auxiliaryWorkbenchTab = null;
      _patternSubMode = mode;
      _activeTab = BottomDetailTab.pattern;
      _lastTrackId = widget.controller.selectedInstrumentId;
      _lastClipId = widget.controller.arranger.activeClipId;
      if (!_isExpanded) _isExpanded = true;
    });
    _syncWorkbenchTabFromTrayTab(BottomDetailTab.pattern);
    widget.trayController?.setPatternSubMode(mode);
  }

  void selectTrack(String trackId) {
    _lastTrackId = trackId;
    widget.controller.selectInstrument(trackId);
    setTab(BottomDetailTab.devices);
    widget.trayController?.selectTrack(trackId);
  }

  void selectDevice(String deviceId) {
    setTab(BottomDetailTab.devices);
    widget.trayController?.selectDevice(deviceId);
  }

  void selectVideoClip(String clipId) {
    setTab(BottomDetailTab.video);
    widget.trayController?.selectVideoClip(clipId);
    widget.controller.arranger.selectClip(clipId);
  }

  void openClip(String clipId, {String? trackId, ClipDetailType? type}) {
    ClipDetailType? resolvedByLens = type;
    if (resolvedByLens == null && trackId != null && trackId.isNotEmpty) {
      final inst =
          widget.controller.lens.instruments
              .where(
                (i) => i.instrumentId.toLowerCase() == trackId.toLowerCase(),
              )
              .firstOrNull;
      if (inst != null) {
        final m = inst.moduleType.toLowerCase().replaceAll('_', '');
        if (m == 'clap' || m == 'sandboxedvst3' || m == 'vst3') {
          resolvedByLens = ClipDetailType.melodic;
        } else if (m == 'drum' || m == 'drummachine' || m == 'drumrack') {
          resolvedByLens = ClipDetailType.drum;
        }
      }
    }
    final effectiveType =
        resolvedByLens ??
        BottomDetailTrayController.inferClipType(clipId, trackId);
    switch (effectiveType) {
      case ClipDetailType.drum:
        _patternSubMode = PatternSubMode.drumMatrix;
        setTab(BottomDetailTab.pattern);
      case ClipDetailType.melodic:
        _patternSubMode = PatternSubMode.pianoRoll;
        setTab(BottomDetailTab.pattern);
      case ClipDetailType.audio:
        setTab(BottomDetailTab.audio);
      case ClipDetailType.video:
        setTab(BottomDetailTab.video);
    }
    widget.trayController?.openClip(
      clipId,
      trackId: trackId,
      type: effectiveType,
    );
    widget.controller.arranger.selectClip(clipId, trackId: trackId);
  }

  StudioThemeData _effectiveTrayTheme(BuildContext context) =>
      StudioThemeScope.resolveEffective(
        context,
        explicit: widget.studioTheme ?? widget.controller.themeManager.theme,
      );

  @override
  Widget build(BuildContext context) {
    final outerThemeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller.themeManager,
        outerThemeManager,
      ]),
      builder: (BuildContext context, _) {
        final theme = _effectiveTrayTheme(context);
        final effectiveThemeManager =
            outerThemeManager ?? widget.controller.themeManager;
        if (widget.isShellEmbedded) {
          return StudioThemeScope(
            theme: theme,
            themeManager: effectiveThemeManager,
            child: Container(
              key: BottomDetailTrayKeys.root,
              color: theme.surface,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  _buildHeaderBar(theme),
                  Expanded(child: _buildShellEmbeddedBody(context, theme)),
                ],
              ),
            ),
          );
        }
        return StudioThemeScope(
          theme: theme,
          themeManager: effectiveThemeManager,
          child: Container(
            key: BottomDetailTrayKeys.root,
            height:
                _isExpanded
                    ? _height.clamp(widget.minHeight, widget.maxHeight)
                    : 28.0,
            decoration: BoxDecoration(
              color: theme.surface,
              border: Border(top: BorderSide(color: theme.divider, width: 0.8)),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                _buildResizeHandle(theme),
                _buildHeaderBar(theme),
                if (_isExpanded)
                  Expanded(child: _buildActiveTabContent(context, theme)),
              ],
            ),
          ),
        );
      },
    );
  }

  static const double _kPianoRollSplitMinWidth = 1380.0;
  static const double _kDefaultSplitMinWidth = 1320.0;
  static const double _kPianoRollSplitRackMinW = 436.0;
  static const double _kPianoRollSplitRackMaxW = 488.0;

  Widget _buildShellEmbeddedBody(BuildContext context, StudioThemeData theme) {
    if (_activeTab == BottomDetailTab.devices &&
        _auxiliaryWorkbenchTab == null) {
      return _buildDevicesTab(context, theme);
    }
    final Widget activeEditor =
        _auxiliaryWorkbenchTab != null
            ? switch (_auxiliaryWorkbenchTab!) {
              StudioWorkbenchTab.fxAndPunchIn => LiveFxChainAndPunchInPanel(
                controller: widget.controller,
              ),
              StudioWorkbenchTab.arranger => LiveSectionArrangerPanel(
                controller: widget.controller,
              ),
              StudioWorkbenchTab.moduleLibrary => ModuleLibraryBrowserPanel(
                controller: widget.controller,
              ),
              _ => _buildActiveTabContent(context, theme),
            }
            : _buildActiveTabContent(context, theme);
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        final isPianoRollMode =
            _activeTab == BottomDetailTab.pattern &&
            _patternSubMode == PatternSubMode.pianoRoll;
        final minSplitWidth =
            isPianoRollMode ? _kPianoRollSplitMinWidth : _kDefaultSplitMinWidth;
        if (_auxiliaryWorkbenchTab == null &&
            constraints.maxWidth >= minSplitWidth &&
            constraints.maxHeight >= 150.0) {
          if (_splitRackCollapsed) {
            return Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                _buildSplitRackCollapseRail(theme, collapsed: true),
                Container(width: 0.8, color: theme.divider),
                Expanded(child: activeEditor),
              ],
            );
          }
          final isDevicesMode = _activeTab == BottomDetailTab.devices;
          final rackWidth =
              isDevicesMode
                  ? (constraints.maxWidth * 0.44).clamp(400.0, 580.0)
                  : isPianoRollMode
                  ? (constraints.maxWidth * 0.312).clamp(
                    _kPianoRollSplitRackMinW,
                    _kPianoRollSplitRackMaxW,
                  )
                  : (constraints.maxWidth * 0.32).clamp(436.0, 496.0);
          return Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              SizedBox(
                width: rackWidth,
                child: ClipRect(
                  child: Padding(
                    padding: const EdgeInsets.only(right: 4.0),
                    child: _buildSplitPaneDeviceRack(theme),
                  ),
                ),
              ),
              _buildSplitRackCollapseRail(theme, collapsed: false),
              Expanded(child: activeEditor),
            ],
          );
        }
        return activeEditor;
      },
    );
  }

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
}
