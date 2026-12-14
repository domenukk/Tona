import 'dart:async' show unawaited;
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart'
    show AudioInputRoute, StudioTextInputRegion;
import '../../core/protocol/studio_protocol.g.dart';
import '../arranger/in_place_arrangement_mixer.dart';
import '../editor/tona_code_editor_panel.dart';
import '../preferences/theme_manager.dart';
import '../visualizers_and_collab/visualizers_collab_and_agent_panel.dart';
import 'device_rack_controls.dart' show lookupDeviceParamSpecs;
import 'docking_layout_engine.dart';
import 'track_header_column.dart' show kTrackColorPalette, parseTrackColorHex;
import 'web_embed_player_card.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'live_studio_right_inspector_clip_part.dart';
part 'live_studio_right_inspector_track_part.dart';
part 'live_studio_right_inspector_note_part.dart';
part 'live_studio_right_inspector_history_part.dart';
part 'live_studio_right_inspector_slider_part.dart';

int? _firstIntIn(String s) {
  int start = -1;
  for (int i = 0; i < s.length; i++) {
    final cu = s.codeUnitAt(i);
    if (cu >= 0x30 && cu <= 0x39) {
      if (start < 0) start = i;
    } else if (start >= 0) {
      return int.tryParse(s.substring(start, i));
    }
  }
  return start >= 0 ? int.tryParse(s.substring(start)) : null;
}

double? _numAfter(String text, List<String> keys) {
  for (final k in keys) {
    final idx = text.indexOf(k);
    if (idx < 0) continue;
    for (
      int i = idx + k.length;
      i < text.length && text.codeUnitAt(i) != 0x0A;
      i++
    ) {
      final cu = text.codeUnitAt(i);
      if ((cu >= 0x30 && cu <= 0x39) || cu == 0x2D) {
        int end = i + 1;
        while (end < text.length &&
            ((text.codeUnitAt(end) >= 0x30 && text.codeUnitAt(end) <= 0x39) ||
                text.codeUnitAt(end) == 0x2E)) {
          end++;
        }
        final v = double.tryParse(text.substring(i, end));
        if (v != null) return v;
      }
    }
  }
  return null;
}

ClipId _toClipId(String cid) => ClipId(
  int.tryParse(cid) ?? _firstIntIn(cid) ?? (cid.hashCode.abs() % 100000),
);
double _resolveInspectorBeatsPerBar(TonaStudioController ctrl) {
  final ts = ctrl.transport.timeSignature, s = ts.indexOf('/');
  final n = s > 0 ? (int.tryParse(ts.substring(0, s).trim()) ?? 4) : 4;
  final d = s > 0 ? (int.tryParse(ts.substring(s + 1).trim()) ?? 4) : 4;
  return ((n > 0 && d > 0) ? n * (4.0 / d) : 4.0).clamp(1.0, 16.0);
}

abstract final class RightDockKeys {
  static const Key root = Key('right_context_side_dock'),
      tabCode = Key('right_dock_tab_code'),
      tabInspector = Key('right_dock_tab_inspector'),
      tabAi = Key('right_dock_tab_ai'),
      tabHistory = Key('right_dock_tab_history'),
      closeButton = Key('right_dock_close_button'),
      resizeHandle = Key('right_dock_resize_handle'),
      panelCode = Key('right_dock_panel_code'),
      panelInspector = Key('right_dock_panel_inspector'),
      panelAi = Key('right_dock_panel_ai'),
      panelHistory = Key('right_dock_panel_history'),
      contextTabClip = Key('inspector_context_clip'),
      contextTabTrack = Key('inspector_context_track'),
      contextTabNote = Key('inspector_context_note'),
      contextTabProject = Key('inspector_context_project'),
      historySaveSnapshotButton = Key('history_save_snapshot_button'),
      historySnapshotLabelField = Key('history_snapshot_label_field'),
      historySnapshotList = Key('history_snapshot_list'),
      historyPeersList = Key('history_peers_list'),
      historyUnifiedDiffPreview = Key('history_unified_diff_preview'),
      historyBranchNameField = Key('history_branch_name_field'),
      historyCreateBranchForkButton = Key('history_create_branch_fork_button'),
      historyBookmarkList = Key('history_bookmark_list'),
      inspectorDeleteTrackButton = Key('inspector_delete_track_button'),
      formatCodeButton = Key('right_dock_format_code_btn'),
      evalCodeButton = Key('right_dock_eval_code_btn');
}

class LiveStudioRightInspector extends StatefulWidget {
  const LiveStudioRightInspector({
    super.key,
    required this.controller,
    this.initialTab,
    this.initialInspectorContext,
    this.width,
    this.onClose,
    this.onResize,
  });

  final TonaStudioController controller;
  final RightDockTab? initialTab;
  final String? initialInspectorContext;
  final double? width;
  final VoidCallback? onClose;
  final ValueChanged<double>? onResize;

  @override
  State<LiveStudioRightInspector> createState() =>
      LiveStudioRightInspectorState();
}

const List<String> _kTrackTypes = <String>[
  'Synth / MIDI',
  'Drum Machine',
  'Audio / Sampler',
  'FM Synth',
  'Wavetable',
  'Bus / Group',
];

class LiveStudioRightInspectorState extends State<LiveStudioRightInspector> {
  void _refreshInspectorState(VoidCallback fn) => setState(fn);
  late RightDockTab _selectedTab;
  String _inspectorContext = 'track';
  String? _lastActiveClipId,
      _lastExplicitClipId,
      _lastActiveClipSemanticKey,
      _lastSelectedTrackId,
      _lastSourceCode;
  int _lastSeqIndex = -1;
  final TextEditingController _snapshotLabelController =
          TextEditingController(),
      _branchNameController = TextEditingController(),
      _clipNameController = TextEditingController(),
      _trackNameController = TextEditingController();

  double _clipGain = 0.0, _clipFadeIn = 0.0, _clipFadeOut = 0.0;
  AutomationCurveShape _clipCurveShape = AutomationCurveShape.exponential;
  double _clipTranspose = 0.0, _clipSourceBpm = 120.0;
  int _appliedClipTransposeSemitones = 0, _selectedNoteStepIndex = 0;
  bool _clipWarpEnabled = true, _clipLoopEnabled = true, _clipReverse = false;
  String _trackRoleLock = 'anyone';
  final Map<String, String> _trackTypeOverrides = <String, String>{};
  final Set<String> _qModeResonanceTracks = <String>{};
  double _trackSendA = -60.0, _trackSendB = -60.0;
  double? _lastSyncedStripSendA, _lastSyncedStripSendB;
  double? _lastSyncedClipGain, _lastSyncedClipFadeIn, _lastSyncedClipFadeOut;
  double _noteVelocity = 100.0,
      _noteVelocitySpread = 0.0,
      _noteDuration = 1.0,
      _noteChance = 100.0;
  final Set<int> _filterLockedSteps = <int>{},
      _panLockedSteps = <int>{},
      _bendLockedSteps = <int>{};
  String _projectMeter = '4/4';
  double _projectSwing = 0.0, _projectLimiterCeiling = -0.3;

  RightDockTab get selectedTab => _selectedTab;
  String get inspectorContext => _inspectorContext;
  int get selectedNoteStepIndex => _selectedNoteStepIndex;
  double get clipGain => _clipGain;
  double get clipFadeIn => _clipFadeIn;
  double get clipFadeOut => _clipFadeOut;
  double get clipTranspose => _clipTranspose;
  bool get clipWarpEnabled => _clipWarpEnabled;
  bool get clipLoopEnabled => _clipLoopEnabled;
  bool get clipReverse => _clipReverse;
  double get noteVelocity => _noteVelocity;
  double get noteVelocitySpread => _noteVelocitySpread;
  double get noteChance => _noteChance;
  double get noteDuration => _noteDuration;

  void _syncNoteFieldsForStep({
    bool resetSpread = false,
    bool pickFirstActiveAtZero = false,
  }) {
    if (resetSpread) _noteVelocitySpread = 0.0;
    final allSteps = widget.controller.activeMelodicSequence?.steps;
    if (allSteps != null && allSteps.isNotEmpty) {
      _selectedNoteStepIndex = _selectedNoteStepIndex.clamp(
        0,
        allSteps.length - 1,
      );
      final step =
          (pickFirstActiveAtZero &&
                  _selectedNoteStepIndex == 0 &&
                  allSteps.first.isRest)
              ? (allSteps.where((s) => !s.isRest && !s.isTie).firstOrNull ??
                  allSteps.first)
              : allSteps[_selectedNoteStepIndex];
      _noteVelocity = (step.velocity * 127.0).clamp(1.0, 127.0);
      _noteChance = (step.probability * 100.0).clamp(0.0, 100.0);
      _noteDuration = (step.durationSteps * (allSteps.length <= 8 ? 1.0 : 0.25))
          .clamp(0.125, 16.0);
      return;
    }
    final notes = _getNotesForContext();
    if (notes.isNotEmpty) {
      _selectedNoteStepIndex = _selectedNoteStepIndex.clamp(
        0,
        notes.length - 1,
      );
      final note = notes[_selectedNoteStepIndex];
      _noteVelocity = note.velocity.toDouble().clamp(1.0, 127.0);
      _noteChance = 100.0;
      _noteDuration = note.duration.value.clamp(0.125, 16.0);
    }
  }

  void selectNoteStepIndex(int idx) {
    final steps = widget.controller.activeMelodicSequence?.steps;
    final total =
        (steps != null && steps.isNotEmpty)
            ? steps.length
            : _getNotesForContext().length;
    final clamped = total <= 0 ? math.max(0, idx) : idx.clamp(0, total - 1);
    setState(() {
      _selectedNoteStepIndex = clamped;
      _syncNoteFieldsForStep(resetSpread: true);
    });
  }

  TrackId _resolveTid(String tid) =>
      widget.controller.resolveTrackIdForDevice(tid);

  StudioThemeData _effectiveInspectorTheme(BuildContext context) {
    final scope = StudioThemeScope.maybeOf(context),
        scopeMgrTheme = scope?.themeManager?.theme,
        scoped = scope?.theme,
        mgrTheme = widget.controller.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scoped != null &&
                scoped.background.computeLuminance() <= 0.45 &&
                mgrTheme.background.computeLuminance() <= 0.45))) {
      return scopeMgrTheme;
    }
    return (scoped != null &&
            (scoped.mode == StudioThemeMode.abletonLight ||
                scoped.background.computeLuminance() > 0.45 ||
                scoped.mode != mgrTheme.mode) &&
            mgrTheme.background.computeLuminance() <= 0.45)
        ? scoped
        : mgrTheme;
  }

  void _syncInspectorStateFromController({bool forceAll = false}) {
    final c = widget.controller,
        src = c.sourceCode,
        currentClipId = c.activeClipId;
    final currentTrackId =
        c.selectedInstrumentId ?? c.selectedArrangementTrackId;
    final currentSeqIdx = c.selectedMelodicSequenceIndex;
    final clip = _getActiveClip(), resolvedClipId = clip?.clipId;
    final clipSemanticKey =
        clip == null
            ? null
            : '${clip.trackId}:${clip.startBeat.toStringAsFixed(3)}';
    final sourceChanged = src != _lastSourceCode;
    final explicitClipChanged = currentClipId != _lastExplicitClipId;
    final trackSwitched = currentTrackId != _lastSelectedTrackId;
    final sameClipInPlace =
        !forceAll &&
        !explicitClipChanged &&
        !trackSwitched &&
        clipSemanticKey != null &&
        clipSemanticKey == _lastActiveClipSemanticKey;
    final clipChanged =
        forceAll ||
        explicitClipChanged ||
        (!sameClipInPlace && resolvedClipId != _lastActiveClipId);
    _lastExplicitClipId = currentClipId;
    if (clipChanged || sourceChanged) {
      _lastActiveClipId = resolvedClipId;
      _lastActiveClipSemanticKey = clipSemanticKey;
      if (explicitClipChanged &&
          currentClipId != null &&
          !forceAll &&
          _inspectorContext != 'project') {
        _inspectorContext = 'clip';
      }
      if (clip != null) {
        _clipGain = clip.gainDb;
        _clipFadeIn = clip.fadeInBeats;
        _clipFadeOut = clip.fadeOutBeats;
        _clipCurveShape = clip.curveShape;
        _lastSyncedClipGain = clip.gainDb;
        _lastSyncedClipFadeIn = clip.fadeInBeats;
        _lastSyncedClipFadeOut = clip.fadeOutBeats;
        _clipNameController.text =
            clip.label.isNotEmpty ? clip.label : clip.clipId;
        final chop =
            c.sampleChops
                .where((sc) => sc.instrumentId == clip.trackId)
                .firstOrNull;
        final sampleEntry =
            c.allAvailableSamples
                .where(
                  (s) =>
                      clip.label.contains(s.fileName) ||
                      clip.label.contains(s.title),
                )
                .firstOrNull;
        final clipLine =
            src
                .split('\n')
                .where(
                  (l) =>
                      l.contains(clip.trackId) &&
                      (l.contains(clip.label) || l.contains('from:')),
                )
                .firstOrNull ??
            '';
        _clipSourceBpm =
            _numAfter(clipLine, const <String>['source_bpm:', 'bpm:']) ??
            sampleEntry?.nativeBpm ??
            c.transport.bpm;
        final explicitTranspose =
            _numAfter(clipLine, const <String>['transpose:', 'pitch:']) ??
            chop?.pitchSemitones;
        _clipTranspose =
            explicitTranspose ?? (clipChanged ? 0.0 : _clipTranspose);
        if (explicitTranspose != null || clipChanged) {
          _appliedClipTransposeSemitones = _clipTranspose.round();
        }
        _clipLoopEnabled =
            !(clipLine.contains('loop: false') ||
                clipLine.contains('loop: off')) &&
            c.transport.loopEnabled;
        _clipWarpEnabled =
            !(clipLine.contains('warp: false') ||
                clipLine.contains('warp: off'));
        _clipReverse =
            (chop?.steps.any((st) => st.isReversed) ?? false) ||
            src.contains('${clip.trackId}.reverse') ||
            clipLine.contains('#reverse');
      }
    } else if (clip != null) {
      if (clip.gainDb != _lastSyncedClipGain) {
        _clipGain = _lastSyncedClipGain = clip.gainDb;
      }
      if (clip.fadeInBeats != _lastSyncedClipFadeIn) {
        _clipFadeIn = _lastSyncedClipFadeIn = clip.fadeInBeats;
      }
      if (clip.fadeOutBeats != _lastSyncedClipFadeOut) {
        _clipFadeOut = _lastSyncedClipFadeOut = clip.fadeOutBeats;
      }
    }
    if (forceAll ||
        (currentTrackId != null && currentTrackId != _lastSelectedTrackId) ||
        sourceChanged) {
      final trackSwitchedHere = currentTrackId != _lastSelectedTrackId;
      _lastSelectedTrackId = currentTrackId;
      if (currentTrackId != null) {
        final strip =
            c.arrangementTrackStrips
                .where((s) => s.trackId == currentTrackId)
                .firstOrNull;
        final mixRow =
            c.lens.mixRows.where((r) => r.target == currentTrackId).firstOrNull;
        final sliceTrack =
            c.store.tracksMixerSlice?.tracks
                .where((t) => t.name == currentTrackId)
                .firstOrNull;
        final sliceSendA =
            (sliceTrack != null && sliceTrack.sends.isNotEmpty)
                ? sliceTrack.sends[0].value
                : null;
        final sliceSendB =
            (sliceTrack != null && sliceTrack.sends.length > 1)
                ? sliceTrack.sends[1].value
                : null;
        final resolvedA =
            mixRow?.sendADb ??
            ((sourceChanged && !trackSwitchedHere && !forceAll)
                ? ((strip != null && strip.sendADb != _lastSyncedStripSendA)
                    ? strip.sendADb
                    : -60.0)
                : (strip?.sendADb ?? sliceSendA ?? -60.0));
        final resolvedB =
            mixRow?.sendBDb ??
            ((sourceChanged && !trackSwitchedHere && !forceAll)
                ? ((strip != null && strip.sendBDb != _lastSyncedStripSendB)
                    ? strip.sendBDb
                    : -60.0)
                : (strip?.sendBDb ?? sliceSendB ?? -60.0));
        _trackSendA = resolvedA.clamp(-60.0, 0.0);
        _trackSendB = resolvedB.clamp(-60.0, 0.0);
        _lastSyncedStripSendA = strip?.sendADb;
        _lastSyncedStripSendB = strip?.sendBDb;
        final trackLine =
            src
                .split('\n')
                .where((l) => l.contains(currentTrackId))
                .firstOrNull ??
            '';
        if (trackLine.contains('locked')) {
          _trackRoleLock = 'locked';
        } else if (trackLine.contains('@user')) {
          _trackRoleLock = '@user';
        } else if (forceAll || trackSwitchedHere) {
          _trackRoleLock = 'anyone';
        }
      }
    } else if (currentTrackId != null) {
      final strip =
          c.arrangementTrackStrips
              .where((s) => s.trackId == currentTrackId)
              .firstOrNull;
      if (strip != null) {
        if (strip.sendADb != _lastSyncedStripSendA) {
          _lastSyncedStripSendA = strip.sendADb;
          _trackSendA = strip.sendADb.clamp(-60.0, 0.0);
        }
        if (strip.sendBDb != _lastSyncedStripSendB) {
          _lastSyncedStripSendB = strip.sendBDb;
          _trackSendB = strip.sendBDb.clamp(-60.0, 0.0);
        }
      }
    }
    if (forceAll ||
        explicitClipChanged ||
        trackSwitched ||
        currentSeqIdx != _lastSeqIndex) {
      _selectedNoteStepIndex = 0;
      _noteVelocitySpread = 0.0;
      _filterLockedSteps.clear();
      _panLockedSteps.clear();
      _bendLockedSteps.clear();
      _lastSeqIndex = currentSeqIdx;
    }
    _syncNoteFieldsForStep(pickFirstActiveAtZero: true);
    if (forceAll ||
        sourceChanged ||
        c.transport.timeSignature != _projectMeter) {
      _lastSourceCode = src;
      if (c.transport.timeSignature.isNotEmpty) {
        _projectMeter = c.transport.timeSignature;
      }
      final swingLens =
          c.lens.inCodeValues
              .where((v) => v.paramName.toLowerCase() == 'swing')
              .firstOrNull
              ?.numericValue;
      final rawSwing = swingLens ?? _numAfter(src, const <String>['swing:']);
      if (rawSwing != null) {
        _projectSwing = (rawSwing <= 1.0 && rawSwing > 0.0
                ? rawSwing * 100.0
                : rawSwing)
            .clamp(0.0, 100.0);
      }
      final ceilLens =
          c.lens.inCodeValues
              .where(
                (v) =>
                    v.paramName.toLowerCase().contains('ceiling') ||
                    v.paramName.toLowerCase().contains('limit'),
              )
              .firstOrNull
              ?.numericValue;
      final rawCeil =
          src.contains('limiter_ceiling:')
              ? c.masterLimiterCeilingDb
              : (ceilLens ??
                  _numAfter(src, const <String>['ceiling', 'limiter']));
      if (rawCeil != null) _projectLimiterCeiling = rawCeil.clamp(-12.0, 0.0);
    }
  }

  @override
  void initState() {
    super.initState();
    final c = widget.controller;
    _selectedTab = widget.initialTab ?? c.dockingEngine.activeRightDockTab;
    c.addListener(_onControllerStateChanged);
    c.mixer.addListener(_onControllerStateChanged);
    c.transport.addListener(_onControllerStateChanged);
    c.themeManager.addListener(_onControllerStateChanged);
    c.dockingEngine.addListener(_onDockingEngineChanged);
    c._jjStore.lastTrackCount = c.arrangementTrackStrips.length;
    c._jjStore.lastAgentTurnCount = c.agentHistory.length;
    _syncInspectorStateFromController(forceAll: true);
    final initCtx = widget.initialInspectorContext;
    if (initCtx != null) {
      _inspectorContext = initCtx;
    } else if (c.activeClipId != null) {
      _inspectorContext = 'clip';
    }
  }

  @override
  void didUpdateWidget(covariant LiveStudioRightInspector oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      final oldCtrl = oldWidget.controller, newCtrl = widget.controller;
      oldCtrl.removeListener(_onControllerStateChanged);
      oldCtrl.mixer.removeListener(_onControllerStateChanged);
      oldCtrl.transport.removeListener(_onControllerStateChanged);
      oldCtrl.themeManager.removeListener(_onControllerStateChanged);
      oldCtrl.dockingEngine.removeListener(_onDockingEngineChanged);
      newCtrl.addListener(_onControllerStateChanged);
      newCtrl.mixer.addListener(_onControllerStateChanged);
      newCtrl.transport.addListener(_onControllerStateChanged);
      newCtrl.themeManager.addListener(_onControllerStateChanged);
      newCtrl.dockingEngine.addListener(_onDockingEngineChanged);
      _syncInspectorStateFromController(forceAll: true);
    }
    final initTab = widget.initialTab;
    if (initTab != null && initTab != _selectedTab) {
      _selectedTab = initTab;
    }
    final initCtx = widget.initialInspectorContext;
    if (initCtx != null && initCtx != _inspectorContext) {
      _inspectorContext = initCtx;
    }
  }

  @override
  void dispose() {
    final c = widget.controller;
    c.removeListener(_onControllerStateChanged);
    c.mixer.removeListener(_onControllerStateChanged);
    c.transport.removeListener(_onControllerStateChanged);
    c.themeManager.removeListener(_onControllerStateChanged);
    c.dockingEngine.removeListener(_onDockingEngineChanged);
    _snapshotLabelController.dispose();
    _branchNameController.dispose();
    _clipNameController.dispose();
    _trackNameController.dispose();
    super.dispose();
  }

  void _onDockingEngineChanged() {
    if (!mounted) return;
    setState(
      () => _selectedTab = widget.controller.dockingEngine.activeRightDockTab,
    );
  }

  void _onControllerStateChanged() {
    if (!mounted) return;
    _syncInspectorStateFromController();
    setState(() {});
  }

  void selectTab(RightDockTab tab) {
    if (tab == RightDockTab.ai && !widget.controller.coProducerDrawerOpen) {
      widget.controller.toggleCoProducerDrawer();
    } else if (tab != RightDockTab.ai &&
        widget.controller.coProducerDrawerOpen) {
      widget.controller.toggleCoProducerDrawer();
    }
    setState(() {
      _selectedTab = tab;
      widget.controller.dockingEngine.setActiveRightDockTab(tab);
    });
  }

  void selectInspectorContext(String ctx) {
    setState(() => _inspectorContext = ctx);
  }

  ArrangementClipBlock? _getActiveClip() {
    final activeId = widget.controller.activeClipId,
        selectedTrack = widget.controller.selectedArrangementTrackId;
    if (activeId != null && activeId.isNotEmpty) {
      final clip = widget.controller.arranger.findClipBlock(activeId);
      if (clip != null && (selectedTrack ?? clip.trackId) == clip.trackId) {
        return clip;
      }
    }
    if (selectedTrack != null) {
      final trackClips = widget.controller.clipsForTrack(selectedTrack);
      if (trackClips.isNotEmpty) return trackClips.first;
    }
    final strips = widget.controller.arrangementTrackStrips;
    ArrangementClipBlock? fallbackDrumClip;
    for (final strip in strips) {
      final found = widget.controller.clipsForTrack(strip.trackId).firstOrNull;
      if (found == null) continue;
      final isDrum =
          widget.controller.lens.drumPatterns.any(
            (dp) => dp.instrumentId == strip.trackId,
          ) ||
          widget.controller.lens.instruments.any(
            (inst) =>
                inst.instrumentId == strip.trackId &&
                inst.moduleType.toLowerCase().contains('drum'),
          );
      if (!isDrum) return found;
      fallbackDrumClip ??= found;
    }
    return fallbackDrumClip;
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller, engine = ctrl.dockingEngine;
    if (widget.width == null && engine.isRightCollapsed) {
      return const SizedBox.shrink();
    }
    final scopedMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    final effectiveWidth = (widget.width ?? engine.rightWidth).clamp(
      DockingLayoutEngine.minRightWidth,
      DockingLayoutEngine.maxRightWidth,
    );

    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        ctrl,
        ctrl.preferencesVm,
        ctrl.themeManager,
        scopedMgr,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _effectiveInspectorTheme(context);
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scopedMgr ?? ctrl.themeManager,
          child: Container(
            key: RightDockKeys.root,
            width: effectiveWidth,
            decoration: BoxDecoration(
              color: studioTheme.surface,
              border: Border(
                left: BorderSide(color: studioTheme.divider, width: 0.8),
              ),
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                _buildResizeHandle(studioTheme),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      _buildDockHeader(studioTheme),
                      Divider(
                        height: 1,
                        thickness: 0.8,
                        color: studioTheme.divider,
                      ),
                      for (final c in ctrl.activeMusicalConflicts)
                        MusicalConflictAuditionCard(
                          filePath: c.trackId,
                          sideASummary: c.sideALabel,
                          sideBSummary: c.sideBLabel,
                          onAuditionSideA:
                              () => ctrl.auditionConflictSide(
                                c.conflictId,
                                useSideA: true,
                              ),
                          onAuditionSideB:
                              () => ctrl.auditionConflictSide(
                                c.conflictId,
                                useSideA: false,
                              ),
                          onKeepSideA:
                              () => ctrl.resolveConflictKeepA(
                                conflictId: c.conflictId,
                                trackId: c.trackId,
                                takeACode: c.takeACode,
                              ),
                          onKeepSideB:
                              () => ctrl.resolveConflictKeepB(
                                conflictId: c.conflictId,
                                trackId: c.trackId,
                                takeBCode: c.takeBCode,
                              ),
                        ),
                      Expanded(child: _buildActiveTabPanel(studioTheme)),
                    ],
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildResizeHandle(StudioThemeData studioTheme) => GestureDetector(
    key: RightDockKeys.resizeHandle,
    behavior: HitTestBehavior.opaque,
    onHorizontalDragUpdate: (DragUpdateDetails d) {
      final nextWidth = widget.controller.dockingEngine.rightWidth - d.delta.dx;
      widget.controller.dockingEngine.resizeRightZone(nextWidth);
      widget.onResize?.call(nextWidth);
    },
    onDoubleTap: widget.controller.dockingEngine.resetSplitterDefaults,
    child: MouseRegion(
      cursor: SystemMouseCursors.resizeColumn,
      child: Container(
        width: 6.0,
        color: Colors.transparent,
        child: Center(
          child: Container(
            width: 2.0,
            height: 24.0,
            decoration: BoxDecoration(
              color: studioTheme.divider,
              borderRadius: BorderRadius.circular(1.0),
            ),
          ),
        ),
      ),
    ),
  );

  Widget _buildDockHeader(StudioThemeData studioTheme) => Container(
    height: 38.0,
    padding: const EdgeInsets.symmetric(horizontal: 6.0),
    color: studioTheme.card,
    child: Row(
      children: <Widget>[
        Expanded(
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children:
                  RightDockTab.values
                      .map((tab) => _buildHeaderTabPill(tab, studioTheme))
                      .toList(),
            ),
          ),
        ),
        InkWell(
          key: RightDockKeys.closeButton,
          onTap: () {
            final onClose = widget.onClose;
            if (onClose != null) {
              onClose();
            } else {
              if (widget.controller.coProducerDrawerOpen) {
                widget.controller.toggleCoProducerDrawer();
              }
              widget.controller.dockingEngine.closeRightDock();
              widget.controller.setCodeDrawerVisible(false);
            }
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            width: 28.0,
            height: 28.0,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: TonaSvgIcon(
              TonaIcon.close,
              size: 13.0,
              color: studioTheme.secondaryText,
            ),
          ),
        ),
      ],
    ),
  );
}
