import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../../core/widgets/editor_zoom_surface.dart';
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
part 'bottom_detail_tray_header_part.dart';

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
  static const Key automationZoomInBtn = Key('automation_zoom_in_btn'),
      automationZoomOutBtn = Key('automation_zoom_out_btn'),
      automationZoomResetBtn = Key('automation_zoom_reset_btn');
}

/// The 5 exclusive tabs of the single Bottom Detail Tray (`Track M2.4`).
enum BottomDetailTab {
  devices('Devices', TonaIcon.sliders),
  pattern('Pattern', TonaIcon.grid),
  audio('Audio', TonaIcon.waveform),
  video('Video', TonaIcon.monitor),
  automation('Automation', TonaIcon.timeline);

  const BottomDetailTab(this.label, this.icon);
  final String label;
  final TonaIcon icon;
}

/// Sub-modes for the context-aware Pattern tab sequencer.
enum PatternSubMode {
  pianoRoll('Piano Roll'),
  drumMatrix('Drum Matrix');

  const PatternSubMode(this.label);
  final String label;
}

/// Inferred clip category for auto-following clip selection.
enum ClipDetailType { drum, melodic, audio, video }

/// Curve interpolation type for automation points.
enum AutomationCurveType {
  linear('linear', 'Linear'),
  exponential('exponential', 'Exp'),
  sCurve('s_curve', 'S-Curve');

  const AutomationCurveType(this.id, this.label);
  final String id, label;
}

/// Immutable breakpoint data model for multi-lane automation editing.
@immutable
class AutomationCurvePoint {
  const AutomationCurvePoint({
    required this.beat,
    required this.value,
    this.curveType = '#smooth',
    this.tension = 0.0,
  });
  final double beat, value, tension;
  final String curveType;

  AutomationCurvePoint copyWith({
    double? beat,
    double? value,
    String? curveType,
    double? tension,
  }) => AutomationCurvePoint(
    beat: beat ?? this.beat,
    value: value ?? this.value,
    curveType: curveType ?? this.curveType,
    tension: tension ?? this.tension,
  );
}

/// State controller for managing Bottom Detail Tray mode, height, and selection auto-follow.
class BottomDetailTrayController extends ChangeNotifier {
  BottomDetailTrayController({
    BottomDetailTab initialTab = BottomDetailTab.devices,
    PatternSubMode initialPatternMode = PatternSubMode.pianoRoll,
    bool initialExpanded = true,
    double initialHeight = 240.0,
  }) : _activeTab = initialTab,
       _patternSubMode = initialPatternMode,
       _isExpanded = initialExpanded,
       _height = initialHeight.clamp(minHeight, maxHeight);

  static const double minHeight = 180.0;
  static const double maxHeight = 420.0;
  static const double defaultHeight = 240.0;

  BottomDetailTab _activeTab;
  PatternSubMode _patternSubMode;
  bool _isExpanded;
  double _height;

  BottomDetailTab get activeTab => _activeTab;
  PatternSubMode get patternSubMode => _patternSubMode;
  bool get isExpanded => _isExpanded;
  double get height => _height;

  void setTab(BottomDetailTab tab) {
    if (_activeTab == tab && _isExpanded) return;
    _activeTab = tab;
    _isExpanded = true;
    notifyListeners();
  }

  void setPatternSubMode(PatternSubMode mode) {
    _patternSubMode = mode;
    _activeTab = BottomDetailTab.pattern;
    _isExpanded = true;
    notifyListeners();
  }

  void toggleExpanded() {
    _isExpanded = !_isExpanded;
    notifyListeners();
  }

  void setExpanded(bool expanded) {
    if (_isExpanded == expanded) return;
    _isExpanded = expanded;
    notifyListeners();
  }

  void setHeight(double newHeight) {
    final clamped = newHeight.clamp(minHeight, maxHeight);
    if ((_height - clamped).abs() < 0.001) return;
    _height = clamped;
    notifyListeners();
  }

  void selectTrack(String trackId) => setTab(BottomDetailTab.devices);
  void selectDevice(String deviceId) => setTab(BottomDetailTab.devices);
  void selectVideoClip(String clipId) => setTab(BottomDetailTab.video);

  void openClip(String clipId, {String? trackId, ClipDetailType? type}) {
    final effectiveType = type ?? inferClipType(clipId, trackId);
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
  }

  static ClipDetailType inferClipType(String clipId, String? trackId) {
    final combined = '${clipId.toLowerCase()} ${trackId?.toLowerCase() ?? ''}';
    if (combined.contains('video') ||
        combined.contains('visual') ||
        combined.contains('shader')) {
      return ClipDetailType.video;
    }
    if (combined.contains('audio') ||
        combined.contains('sample') ||
        combined.contains('chop') ||
        combined.contains('.wav')) {
      return ClipDetailType.audio;
    }
    final isClapOrVstPlugin =
        combined.contains('clap_instrument') ||
        combined.contains('tonarack_clap') ||
        combined.contains('clap_plugin') ||
        combined.contains('clapplugin') ||
        combined.contains('.clap') ||
        combined.contains('vst3') ||
        combined.contains('.vst');
    if (isClapOrVstPlugin) {
      return ClipDetailType.melodic;
    }
    if (combined.contains('drum') ||
        combined.contains('beat') ||
        combined.contains('perc') ||
        combined.contains('amen') ||
        combined.contains('break') ||
        combined.contains('kick') ||
        combined.contains('snare') ||
        combined.contains('hat') ||
        combined.contains('clap')) {
      return ClipDetailType.drum;
    }
    return ClipDetailType.melodic;
  }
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
  final ScrollController _audioClipScrollController = ScrollController();

  double _automationZoomFactor = 1.0;
  double _automationScrollStartBeat = 0.0;
  double _lastAutomationViewportWidth = 320.0;

  int _activeLaneIndex = 0;
  int? _selectedPointIndex;
  late List<AutomationCurvePoint> _automationPoints;
  final Map<String, List<AutomationCurvePoint>> _laneAutomationCache =
      <String, List<AutomationCurvePoint>>{};
  int _lastDevicesSliceVer = -1;
  int _lastMelodicSeqCount = -1;
  int _lastDrumPatCount = -1;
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
    if (!widget.isShellEmbedded) {
      HardwareKeyboard.instance.addHandler(_handleGlobalKey);
    }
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
      if (!oldWidget.isShellEmbedded) {
        HardwareKeyboard.instance.removeHandler(_handleGlobalKey);
      }
      if (!widget.isShellEmbedded) {
        HardwareKeyboard.instance.addHandler(_handleGlobalKey);
      }
    }
    if (widget.defaultHeight != oldWidget.defaultHeight) {
      _height = widget.defaultHeight.clamp(widget.minHeight, widget.maxHeight);
    }
  }

  @override
  void dispose() {
    if (!widget.isShellEmbedded) {
      HardwareKeyboard.instance.removeHandler(_handleGlobalKey);
    }
    widget.controller.removeListener(_onStudioControllerUpdated);
    widget.trayController?.removeListener(_onTrayControllerUpdated);
    _audioClipScrollController.dispose();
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
    final curMelodicCount = widget.controller.lens.melodicSequences.length;
    final curDrumCount = widget.controller.lens.drumPatterns.length;
    final lensCountsChanged =
        curMelodicCount != _lastMelodicSeqCount ||
        curDrumCount != _lastDrumPatCount;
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
      if (curTrack != null && (curTrack != _lastTrackId || lensCountsChanged)) {
        _syncMelodicOrDrumSelectionForTrack(curTrack);
      }
      if (changed || lensCountsChanged) {
        setState(() {
          _lastClipId = curClip;
          _lastTrackId = curTrack;
          _lastMelodicSeqCount = curMelodicCount;
          _lastDrumPatCount = curDrumCount;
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
      if (tab == BottomDetailTab.automation) {
        _syncAutomationPointsFromController();
      }
    });
    _syncWorkbenchTabFromTrayTab(tab);
    widget.trayController?.setTab(tab);
    widget.onTabChanged?.call(tab);
  }

  void _syncMelodicOrDrumSelectionForTrack(String trackId) {
    if (widget.controller.selectedClipIds.length > 1) return;
    final activeSec =
        (widget.controller.telemetryNotifier.value.activeSection ?? '')
            .replaceFirst('#', '')
            .trim()
            .toLowerCase();
    if (widget.controller.activeMelodicSequence?.instrumentId != trackId) {
      final seqs = widget.controller.lens.melodicSequences;
      int matchSeqIdx =
          activeSec.isEmpty
              ? -1
              : seqs.indexWhere(
                (s) =>
                    s.instrumentId == trackId &&
                    s.sectionName.replaceFirst('#', '').trim().toLowerCase() ==
                        activeSec,
              );
      if (matchSeqIdx < 0) {
        matchSeqIdx = seqs.indexWhere((s) => s.instrumentId == trackId);
      }
      if (matchSeqIdx >= 0 &&
          matchSeqIdx != widget.controller.selectedMelodicSequenceIndex) {
        widget.controller.selectMelodicSequence(
          matchSeqIdx,
          focusScript: false,
          syncClipSelection: false,
        );
      }
    }
    if (widget.controller.activeDrumPattern?.instrumentId != trackId) {
      final drums = widget.controller.lens.drumPatterns;
      int matchDrumIdx =
          activeSec.isEmpty
              ? -1
              : drums.indexWhere(
                (d) =>
                    d.instrumentId == trackId &&
                    d.sectionName.replaceFirst('#', '').trim().toLowerCase() ==
                        activeSec,
              );
      if (matchDrumIdx < 0) {
        matchDrumIdx = drums.indexWhere((d) => d.instrumentId == trackId);
      }
      if (matchDrumIdx >= 0 &&
          matchDrumIdx != widget.controller.selectedDrumPatternIndex) {
        widget.controller.selectDrumPattern(matchDrumIdx);
      }
    }
  }

  void setPatternSubMode(PatternSubMode mode) {
    widget.controller.setHoverInfo('');
    final sel = widget.controller.selectedInstrumentId;
    if (mode == PatternSubMode.pianoRoll &&
        widget.controller.activeMelodicSequence != null &&
        (sel == null ||
            !widget.controller.lens.melodicSequences.any(
              (s) => s.instrumentId == sel,
            ))) {
      widget.controller.selectMelodicSequence(
        widget.controller.selectedMelodicSequenceIndex,
      );
    } else if (mode == PatternSubMode.drumMatrix &&
        widget.controller.activeDrumPattern != null &&
        (sel == null ||
            !widget.controller.lens.drumPatterns.any(
              (d) => d.instrumentId == sel,
            ))) {
      widget.controller.selectDrumPattern(
        widget.controller.selectedDrumPatternIndex,
      );
    } else if (sel != null && sel.isNotEmpty) {
      _syncMelodicOrDrumSelectionForTrack(sel);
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
    _lastClipId = clipId;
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
    widget.trayController?.openClip(
      clipId,
      trackId: trackId,
      type: effectiveType,
    );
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
    _lastClipId = clipId;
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
  static const double _kPianoRollSplitRackMinW = 460.0;
  static const double _kPianoRollSplitRackMaxW = 508.0;

  Widget _buildShellEmbeddedBody(BuildContext context, StudioThemeData theme) {
    if (_activeTab == BottomDetailTab.devices &&
        _auxiliaryWorkbenchTab == null) {
      return _buildDevicesTab(context, theme);
    }
    if (_activeTab == BottomDetailTab.video && _auxiliaryWorkbenchTab == null) {
      return _buildActiveTabContent(context, theme);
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
                  ? (constraints.maxWidth * 0.336).clamp(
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
}
