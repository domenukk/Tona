import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

import '../bridge/arrangement_models.dart';
import '../../features/studio/arrangement_minimap.dart'
    show TimelineSubdivision;
import '../protocol/studio_protocol.g.dart';
import '../store/studio_store.dart';
import 'view_model_types.dart';

part 'arranger_view_model_clips_part.dart';
part 'arranger_view_model_meter_part.dart';
part 'arranger_view_model_sync_part.dart';

int? _parseFirstDigitRun(String raw) {
  int start = -1;
  for (int i = 0; i < raw.length; i++) {
    final cu = raw.codeUnitAt(i);
    if (cu >= 0x30 && cu <= 0x39) {
      if (start < 0) start = i;
    } else if (start >= 0) {
      return int.tryParse(raw.substring(start, i));
    }
  }
  return start >= 0 ? int.tryParse(raw.substring(start)) : null;
}

TrackId _toTrackId(String tid) {
  final parsed = int.tryParse(tid) ?? _parseFirstDigitRun(tid);
  if (parsed != null) return TrackId(parsed);
  return TrackId(tid.hashCode.abs() % 100000);
}

ClipId _toClipId(String cid, {String trackId = ''}) {
  final direct = int.tryParse(cid);
  if (direct != null) return ClipId(direct);
  if (cid.startsWith('clip_') && cid.length > 5) {
    final afterPrefix = int.tryParse(cid.substring(5));
    if (afterPrefix != null) return ClipId(afterPrefix);
  }
  return ClipId(deterministicStudioClipId(trackId, cid));
}

typedef MoveClipDelegate =
    void Function({
      required String trackId,
      required String clipId,
      required double newStartBar,
      String? targetTrackId,
    });

typedef TrimClipDelegate =
    void Function({
      required String trackId,
      required String clipId,
      required double newStartBar,
      required double newLengthBars,
    });

typedef SlipClipDelegate =
    void Function({
      required String trackId,
      required String clipId,
      required double newSlipOffsetBeats,
    });

typedef PasteClipDelegate =
    void Function({
      required String trackId,
      required String clipId,
      required double targetBeat,
      required double newStartBar,
      required String targetTrackId,
    });

final class ClipDragGestureKind {
  const ClipDragGestureKind(this.name);

  final String name;

  static const ClipDragGestureKind none = ClipDragGestureKind('none');
  static const ClipDragGestureKind move = ClipDragGestureKind('move');
  static const ClipDragGestureKind trimStart = ClipDragGestureKind('trimStart');
  static const ClipDragGestureKind trimEnd = ClipDragGestureKind('trimEnd');
  static const ClipDragGestureKind stretchEnd = ClipDragGestureKind(
    'stretchEnd',
  );
  static const ClipDragGestureKind slip = ClipDragGestureKind('slip');
  static const ClipDragGestureKind loop = ClipDragGestureKind('loop');

  static const List<ClipDragGestureKind> values = <ClipDragGestureKind>[
    none,
    move,
    trimStart,
    trimEnd,
    stretchEnd,
    slip,
    loop,
  ];

  @override
  String toString() => 'ClipDragGestureKind.$name';
}

/// Focused ViewModel for Arrangement Timeline & Clips (`Track MC.6`).
class ArrangerViewModel extends ChangeNotifier {
  ArrangerViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
    this.onMoveClip,
    this.onTrimClip,
    this.onSlipClip,
    this.onPasteClip,
    this.onTracksReconciled,
  });

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;
  final MoveClipDelegate? onMoveClip;
  final TrimClipDelegate? onTrimClip;
  final SlipClipDelegate? onSlipClip;
  final PasteClipDelegate? onPasteClip;
  final void Function(Set<String> activeTrackIds)? onTracksReconciled;
  final List<String> trackOrderOverride = <String>[];

  bool get isDraggingClip => _activeDragClipId != null;

  /// Set while a mounted multi-clip timeline drag (`N >= 2` clips) is active so [endArrangementClipDrag]
  /// updates local geometry without firing a separate single-clip commit before `batch_clip_mutations` (`M40.8`).
  bool suppressSingleLeadCommitForMultiDrag = false;

  final Map<String, List<ArrangementClipBlock>> _trackClips =
      <String, List<ArrangementClipBlock>>{};
  final Set<String> _authoritativeRustSyncedTracks = <String>{};
  final List<Map<String, List<ArrangementClipBlock>>> _clipsUndo =
      <Map<String, List<ArrangementClipBlock>>>[];
  final List<Map<String, List<ArrangementClipBlock>>> _clipsRedo =
      <Map<String, List<ArrangementClipBlock>>>[];
  bool _hasPendingClipUndo = false;
  bool _hasPendingClipRedo = false;
  bool _inClipMutationDispatch = false;
  bool _isEmittingCommittedClipIntent = false;
  bool _hasInsertedDirectiveClipsSinceLoad = false;
  final Map<String, List<ArrangementClipBlock>> _preservedMutationClips =
      <String, List<ArrangementClipBlock>>{};
  bool get hasPendingClipUndo => _hasPendingClipUndo && _clipsUndo.isNotEmpty;
  bool get hasPendingClipRedo => _hasPendingClipRedo && _clipsRedo.isNotEmpty;
  bool get isEmittingCommittedClipIntent => _isEmittingCommittedClipIntent;

  void _emitCommittedClipIntent(StudioIntent intent) {
    final prev = _isEmittingCommittedClipIntent;
    _isEmittingCommittedClipIntent = true;
    try {
      dispatchIntent(intent);
    } finally {
      _isEmittingCommittedClipIntent = prev;
    }
  }

  void clearPendingClipUndo() {
    _hasPendingClipUndo = false;
    _hasPendingClipRedo = false;
    _inClipMutationDispatch = false;
    _isEmittingCommittedClipIntent = false;
    _hasInsertedDirectiveClipsSinceLoad = false;
    _preservedMutationClips.clear();
    _clipsUndo.clear();
    _clipsRedo.clear();
  }

  void _restorePreservedMutationClipsIfNeeded() {
    if (_preservedMutationClips.isEmpty) return;
    for (final entry in _preservedMutationClips.entries) {
      if (entry.value.isNotEmpty) {
        _trackClips[entry.key] = List<ArrangementClipBlock>.from(entry.value);
      }
    }
    _preservedMutationClips.clear();
  }

  Map<String, List<ArrangementClipBlock>> snapshotClips() => _snapshotClips();
  void restoreClipsSnapshot(Map<String, List<ArrangementClipBlock>> snap) {
    _trackClips
      ..clear()
      ..addAll(<String, List<ArrangementClipBlock>>{
        for (final e in snap.entries)
          e.key: List<ArrangementClipBlock>.from(e.value),
      });
    notifyListeners();
  }

  Map<String, List<ArrangementClipBlock>> _snapshotClips() =>
      <String, List<ArrangementClipBlock>>{
        for (final e in _trackClips.entries)
          e.key: List<ArrangementClipBlock>.from(e.value),
      };
  void _pushUndo() {
    _clipsUndo.add(_snapshotClips());
    _clipsRedo.clear();
    _hasPendingClipUndo = true;
    _hasPendingClipRedo = false;
    _inClipMutationDispatch = true;
  }

  void undoLastAction() {
    if (_clipsUndo.isNotEmpty) {
      _clipsRedo.add(_snapshotClips());
      _trackClips
        ..clear()
        ..addAll(_clipsUndo.removeLast());
      _hasPendingClipUndo = _clipsUndo.isNotEmpty;
      _hasPendingClipRedo = true;
      notifyListeners();
    } else {
      _hasPendingClipUndo = false;
    }
  }

  void redoLastAction() {
    if (_clipsRedo.isNotEmpty) {
      _clipsUndo.add(_snapshotClips());
      _trackClips
        ..clear()
        ..addAll(_clipsRedo.removeLast());
      _hasPendingClipRedo = _clipsRedo.isNotEmpty;
      _hasPendingClipUndo = true;
      notifyListeners();
    } else {
      _hasPendingClipRedo = false;
    }
  }

  bool hasTrackClipsFor(String trackId) {
    _restorePreservedMutationClipsIfNeeded();
    return _trackClips.containsKey(trackId) ||
        _authoritativeRustSyncedTracks.contains(trackId);
  }

  TrackId _resolveTrackId(String tid) {
    final tracks = store.tracksMixerSlice?.tracks;
    if (tracks != null) {
      for (final t in tracks) {
        if (t.name.toLowerCase() == tid.toLowerCase() ||
            t.id.value.toString() == tid) {
          return t.id;
        }
      }
    }
    final keys = _trackClips.keys.toList(growable: false);
    final idx = keys.indexWhere((k) => k.toLowerCase() == tid.toLowerCase());
    if (idx >= 0) return TrackId(idx + 1);
    return _toTrackId(tid);
  }

  ClipId _resolveClipId(String cid, {String? trackId}) {
    final detId =
        trackId != null ? deterministicStudioClipId(trackId, cid) : null;
    final clips = store.arrangementSlice?.clips;
    if (clips != null) {
      for (final c in clips) {
        if (c.name == cid ||
            'clip_${c.id.value}' == cid ||
            c.id.value.toString() == cid ||
            (detId != null && c.id.value == detId)) {
          return c.id;
        }
      }
    }
    return _toClipId(cid, trackId: trackId ?? '');
  }

  void deleteActiveClip() {
    final cid = _activeClipId;
    if (cid == null) return;
    final target = _findClipBlock(cid);
    _pushUndo();
    for (final list in _trackClips.values) {
      list.removeWhere((c) => c.clipId == cid);
    }
    _activeClipId = null;
    if (target != null) {
      dispatchIntent(
        StudioIntentDeleteClips(
          trackId: _resolveTrackId(target.trackId),
          clipIds: <ClipId>[_resolveClipId(cid, trackId: target.trackId)],
        ),
      );
    }
    notifyListeners();
  }

  ArrangementClipBlock? _clipboardClip;
  ArrangementClipBlock? get clipboardClip => _clipboardClip;
  void copyActiveClip() {
    ArrangementClipBlock? target =
        _activeClipId != null ? _findClipBlock(_activeClipId!) : null;
    if (target == null) {
      for (final list in _trackClips.values) {
        if (list.isNotEmpty) {
          target = list.first;
          break;
        }
      }
    }
    if (target != null) {
      _clipboardClip = target;
      _activeClipId = target.clipId;
      notifyListeners();
    }
  }

  void cutActiveClip() {
    copyActiveClip();
    deleteActiveClip();
  }

  void selectAllClipsOnTrack(String? trackId) {
    final tid =
        trackId ??
        (_trackClips.keys.isNotEmpty ? _trackClips.keys.first : null);
    if (tid == null) return;
    final list = clipsForTrack(tid);
    if (list.isNotEmpty) {
      _activeClipId = list.first.clipId;
      notifyListeners();
    }
  }

  final Map<String, AutomationCurveShape> _trackCurveShapes =
      <String, AutomationCurveShape>{};
  final Set<String> _expandedTrackAutomationIds = <String>{};
  final List<TempoAutomationNode> _masterTempoMap = <TempoAutomationNode>[
    const TempoAutomationNode(beat: 0.0, bpm: 128.0, timeSignature: '4/4'),
  ];

  static const double minClipDurationBeats = 0.0625;

  /// Beat tolerance under which two clip edges count as touching, not overlapping.
  static const double overlapEpsilonBeats = 1.0e-4;

  /// First suffix (`_2`) given to a clip id that would clash on its track (Rust parity).
  static const int firstDuplicateClipSuffix = 2;

  /// Smallest row height used when mapping a vertical drag to a track shift.
  static const double minTrackRowHeightPx = 20.0;

  String? _activeClipId;
  String? _activeDragClipId;
  ClipDragGestureKind _activeDragGestureKind = ClipDragGestureKind.none;
  double? _dragStartBeat;
  double? _dragStartDur;
  double? _dragStartOffset;
  double? _dragStartX;
  double? _dragStartY;
  double? _pointerDownX;
  double? _pointerDownY;
  int _pointerDownButtons = 1;
  double? _lastDoubleTapLocalX;
  String? _lastClipTapId;
  int _lastClipTapMs = 0;
  double _lastClipTapLocalX = -1000.0;
  String? _dragStartTrackId;
  String? _dragTargetTrackId;
  String? _lastLoadedScript;
  String? get lastLoadedScript => _lastLoadedScript;
  bool _pendingScriptClipSync = false;
  double _trackVerticalZoom = 1.0;
  bool _automationLanesExpanded = false;
  double _pxPerBeat = 28.0;
  double _scrollStartBeat = 0.0;
  double _verticalTrackScrollOffset = 0.0;
  bool _followPlayhead = true;
  bool _tripletGridEnabled = false;
  TimelineSubdivision? _gridSubdivisionOverride;
  String? _explicitTimeSignature;
  List<({int bar, int numerator, int denominator})> _songMeterChanges =
      const <({int bar, int numerator, int denominator})>[];
  List<NoteEntry>? _dragStretchBaseNotes;
  double? _dragStretchBaseLoopBeats;
  double? _dragStretchBaseSourceBpm;
  int? _dragStretchSeqIndex;
  double? _dragStretchStepBeats;
  int? _dragStretchOrigStepCount;
  bool _isDisposed = false;
  final ValueNotifier<int> viewportScrollNotifier = ValueNotifier<int>(0);

  @override
  void dispose() {
    _isDisposed = true;
    viewportScrollNotifier.dispose();
    super.dispose();
  }

  void recordDoubleTapLocalX(double localDx) => _lastDoubleTapLocalX = localDx;
  double? takeDoubleTapLocalX() {
    final val = _lastDoubleTapLocalX;
    _lastDoubleTapLocalX = null;
    return val;
  }

  bool checkAndRecordClipTapForDoubleTap(String clipId, double localDx) {
    final nowMs = DateTime.now().millisecondsSinceEpoch;
    final isDouble =
        _lastClipTapId == clipId &&
        (nowMs - _lastClipTapMs).abs() <= 350 &&
        (localDx - _lastClipTapLocalX).abs() <= 24.0;
    if (isDouble) {
      _lastClipTapId = null;
      _lastClipTapMs = 0;
      _lastDoubleTapLocalX = localDx;
      return true;
    }
    _lastClipTapId = clipId;
    _lastClipTapMs = nowMs;
    _lastClipTapLocalX = localDx;
    return false;
  }

  double get _beatsPerBar {
    if (_explicitTimeSignature != null &&
        _explicitTimeSignature!.trim().isNotEmpty) {
      final parsed = _ArrangerViewModelMeterPrivExt._tryParseFraction(
        _explicitTimeSignature!,
      );
      if (parsed != null) return parsed.$3;
    }
    final ts = store.transportSlice;
    if (ts != null &&
        ts.timeSignatureNumerator > 0 &&
        ts.timeSignatureDenominator > 0) {
      return ts.timeSignatureNumerator * (4.0 / ts.timeSignatureDenominator);
    }
    if (_masterTempoMap.isNotEmpty) {
      final parts = _masterTempoMap.first.timeSignature.split('/');
      if (parts.length == 2) {
        final sigNum = int.tryParse(parts[0].trim());
        final sigDen = int.tryParse(parts[1].trim());
        if (sigNum != null && sigNum > 0 && sigDen != null && sigDen > 0) {
          return sigNum * (4.0 / sigDen);
        }
      }
    }
    return 4.0;
  }

  double effectiveSnapGridBeats({
    required bool magneticSnapEnabled,
    bool forCuttingOrTrimming = false,
    bool? tripletGridEnabled,
    double? atBeat,
  }) {
    if (!magneticSnapEnabled) return 0.0;
    final sp = resolveActiveBarSpanAtBeat(atBeat ?? _scrollStartBeat);
    final pulseBeats = 4.0 / math.max(1, sp.denominator);
    final subOverride = _gridSubdivisionOverride;
    if (subOverride != null) {
      return switch (subOverride) {
        TimelineSubdivision.fourBars => sp.beatsPerBar * 4.0,
        TimelineSubdivision.twoBars => sp.beatsPerBar * 2.0,
        TimelineSubdivision.oneBar => sp.beatsPerBar,
        TimelineSubdivision.oneBeat => pulseBeats,
        TimelineSubdivision.oneEighth => 0.5,
        TimelineSubdivision.oneEighthTriplet => 1.0 / 3.0,
        TimelineSubdivision.oneQuarter => 0.25,
        TimelineSubdivision.oneSixteenthTriplet => 1.0 / 6.0,
        TimelineSubdivision.oneThirtySecond => 0.125,
        TimelineSubdivision.oneSixteenth ||
        TimelineSubdivision.oneSixtyFourth => 0.0625,
      };
    }
    final useTriplet = tripletGridEnabled ?? _tripletGridEnabled;
    if (_pxPerBeat < 16.0) return sp.beatsPerBar;
    if (useTriplet) {
      if (_pxPerBeat < 40.0) {
        return forCuttingOrTrimming ? (1.0 / 6.0) : (1.0 / 3.0);
      }
      if (_pxPerBeat < 90.0) return 1.0 / 6.0;
      return 1.0 / 12.0;
    }
    if (forCuttingOrTrimming) {
      if (_pxPerBeat < 40.0) return 0.25;
      return 0.0625;
    }
    if (_pxPerBeat < 40.0) return pulseBeats;
    if (_pxPerBeat < 90.0) return 0.25;
    return 0.0625;
  }

  double snapBeatToGrid(
    double rawBeat, {
    required bool magneticSnapEnabled,
    bool forCuttingOrTrimming = false,
    bool bypassSnap = false,
    bool? tripletGridEnabled,
    double? explicitGridBeats,
  }) {
    if (bypassSnap || !magneticSnapEnabled) return rawBeat;
    final safeRaw = math.max(0.0, rawBeat);
    final subOverride = _gridSubdivisionOverride;
    if (explicitGridBeats == null &&
        (subOverride == TimelineSubdivision.twoBars ||
            subOverride == TimelineSubdivision.fourBars)) {
      return _snapBeatToMultiBarBoundary(
        safeRaw,
        barsPerStep: subOverride == TimelineSubdivision.twoBars ? 2 : 4,
      );
    }
    final sp = resolveActiveBarSpanAtBeat(safeRaw);
    final pulseBeats = 4.0 / math.max(1, sp.denominator);
    final useTriplet = tripletGridEnabled ?? _tripletGridEnabled;
    double localGrid =
        explicitGridBeats ??
        effectiveSnapGridBeats(
          magneticSnapEnabled: magneticSnapEnabled,
          forCuttingOrTrimming: forCuttingOrTrimming,
          tripletGridEnabled: useTriplet,
          atBeat: safeRaw,
        );
    if (localGrid <= 0.0) return rawBeat;
    if (localGrid >= sp.beatsPerBar - 1e-6) {
      localGrid = sp.beatsPerBar;
    } else if (!useTriplet &&
        (localGrid - 1.0).abs() < 1e-6 &&
        pulseBeats < 1.0) {
      localGrid = pulseBeats;
    }
    final nextBarStart = sp.startBeat + sp.beatsPerBar;
    final snappedRel =
        ((safeRaw - sp.startBeat) / localGrid).round() * localGrid;
    final clampedCand = math.min(nextBarStart, sp.startBeat + snappedRel);
    if ((nextBarStart - safeRaw).abs() < (safeRaw - clampedCand).abs()) {
      return nextBarStart;
    }
    return clampedCand;
  }

  String? get activeClipId => _activeClipId;
  String? get activeDragClipId => _activeDragClipId;
  ClipDragGestureKind get activeDragGestureKind => _activeDragGestureKind;
  double? get dragStartBeat => _dragStartBeat;
  double? get dragStartDur => _dragStartDur;
  double? get dragStartOffset => _dragStartOffset;
  double? get dragStartX => _dragStartX;
  double? get dragStartY => _dragStartY;
  double? get pointerDownX => _pointerDownX;
  double? get pointerDownY => _pointerDownY;
  int get pointerDownButtons => _pointerDownButtons;
  String? get dragStartTrackId => _dragStartTrackId;
  String? get dragTargetTrackId => _dragTargetTrackId;
  double get trackVerticalZoom => _trackVerticalZoom;
  bool get automationLanesExpanded => _automationLanesExpanded;
  double get pxPerBeat => _pxPerBeat;
  double get scrollStartBeat => _scrollStartBeat;
  double get verticalTrackScrollOffset => _verticalTrackScrollOffset;
  bool get followPlayhead => _followPlayhead;
  int? _lastSyncedTransportSigNum;
  int? _lastSyncedTransportSigDen;

  List<TempoAutomationNode> get masterTempoMap {
    final ts = store.transportSlice;
    if (ts != null &&
        ts.timeSignatureNumerator > 0 &&
        ts.timeSignatureDenominator > 0 &&
        (_lastSyncedTransportSigNum != ts.timeSignatureNumerator ||
            _lastSyncedTransportSigDen != ts.timeSignatureDenominator)) {
      _lastSyncedTransportSigNum = ts.timeSignatureNumerator;
      _lastSyncedTransportSigDen = ts.timeSignatureDenominator;
      final storeSig =
          '${ts.timeSignatureNumerator}/${ts.timeSignatureDenominator}';
      if (_masterTempoMap.isNotEmpty &&
          _masterTempoMap.first.timeSignature != storeSig) {
        final first = _masterTempoMap.first;
        _masterTempoMap[0] = TempoAutomationNode(
          beat: first.beat,
          bpm: first.bpm,
          timeSignature: storeSig,
          isRamp: first.isRamp,
        );
      }
    }
    return List<TempoAutomationNode>.unmodifiable(_masterTempoMap);
  }

  void setPxPerBeat(double value) {
    final clamped = value.clamp(8.0, 256.0);
    if (_pxPerBeat != clamped) {
      _pxPerBeat = clamped;
      notifyListeners();
    }
  }

  void zoomAtBeat(double cursorBeat, double zoomFactor) {
    final oldPx = _pxPerBeat;
    final newPx = (oldPx * zoomFactor).clamp(8.0, 256.0);
    if (newPx == oldPx) return;
    _pxPerBeat = newPx;
    // Cursor-anchored zoom: (cursorBeat - _scrollStartBeat) * oldPx == (cursorBeat - newStart) * newPx
    final newStart =
        cursorBeat - (cursorBeat - _scrollStartBeat) * (oldPx / newPx);
    _scrollStartBeat = math.max(0.0, newStart);
    notifyListeners();
  }

  void scrollToBeat(double beat, {bool userInitiated = true}) {
    final target = math.max(0.0, beat);
    if (_scrollStartBeat != target) {
      _scrollStartBeat = target;
      if (userInitiated) {
        _followPlayhead = false;
      }
      viewportScrollNotifier.value++;
    } else if (userInitiated && _followPlayhead) {
      _followPlayhead = false;
      viewportScrollNotifier.value++;
    }
  }

  void scrollByBeats(double deltaBeats, {bool userInitiated = true}) {
    scrollToBeat(_scrollStartBeat + deltaBeats, userInitiated: userInitiated);
  }

  /// Ensures [targetBeat] is visible inside [viewportBeats], scrolling horizontally
  /// when keyboard navigation (`ArrowLeft`/`ArrowRight`/`Home`) moves off-screen.
  void ensureBeatVisible(double targetBeat, {double viewportBeats = 32.0}) {
    final safeViewport = math.max(4.0, viewportBeats);
    final safeBeat = math.max(0.0, targetBeat);
    if (safeBeat < _scrollStartBeat) {
      scrollToBeat(
        math.max(0.0, safeBeat - safeViewport * 0.1),
        userInitiated: false,
      );
    } else if (safeBeat > _scrollStartBeat + safeViewport * 0.92) {
      scrollToBeat(
        math.max(0.0, safeBeat - safeViewport * 0.8),
        userInitiated: false,
      );
    }
  }

  void setVerticalTrackScrollOffset(double offset) {
    final clamped = math.max(0.0, offset);
    if (_verticalTrackScrollOffset != clamped) {
      _verticalTrackScrollOffset = clamped;
      viewportScrollNotifier.value++;
    }
  }

  void toggleFollowPlayhead([bool? force]) {
    _followPlayhead = force ?? !_followPlayhead;
    notifyListeners();
  }

  void setFollowPlayhead(bool enabled) {
    if (_followPlayhead != enabled) {
      _followPlayhead = enabled;
      notifyListeners();
    }
  }

  void updatePlayhead(double currentBeat, {double viewportBeats = 32.0}) {
    if (!_followPlayhead) return;
    final endBeat = _scrollStartBeat + viewportBeats;
    if (currentBeat < _scrollStartBeat) {
      _scrollStartBeat = math.max(0.0, currentBeat - (viewportBeats * 0.1));
      notifyListeners();
    } else if (currentBeat >= endBeat) {
      _scrollStartBeat = math.max(0.0, currentBeat - (viewportBeats * 0.7));
      notifyListeners();
    }
  }

  void onPlayheadMoved(double currentBeat, {double viewportBeats = 32.0}) =>
      updatePlayhead(currentBeat, viewportBeats: viewportBeats);

  /// Syncs the song's base tempo (beat 0) from the script header while keeping
  /// later tempo-map nodes intact.
  void syncBpm(double bpm) {
    final baseIdx = _masterTempoMap.indexWhere((n) => n.beat <= 0.0);
    if (baseIdx < 0) {
      _masterTempoMap.insert(0, TempoAutomationNode(beat: 0.0, bpm: bpm));
    } else {
      final base = _masterTempoMap[baseIdx];
      _masterTempoMap[baseIdx] = TempoAutomationNode(
        beat: 0.0,
        bpm: bpm,
        timeSignature: base.timeSignature,
        isRamp: base.isRamp,
      );
    }
    notifyListeners();
  }

  void onScriptLoaded(String code, {bool clearExistingClips = true}) {
    _lastLoadedScript = code;
    _syncMeterScheduleFromScript(code);
    if (_hasInsertedDirectiveClipsSinceLoad &&
        !_pendingScriptClipSync &&
        _trackClips.isNotEmpty &&
        !_inClipMutationDispatch &&
        !clearExistingClips) {
      _hasInsertedDirectiveClipsSinceLoad = false;
      notifyListeners();
      return;
    }
    _pendingScriptClipSync = true;
    if (_inClipMutationDispatch && _trackClips.isNotEmpty) {
      _preservedMutationClips
        ..clear()
        ..addAll(_snapshotClips());
    }
    if (clearExistingClips) {
      _authoritativeRustSyncedTracks.clear();
      if (_activeDragClipId != null) {
        final activeTrackId = _findClipBlock(_activeDragClipId!)?.trackId;
        _trackClips.removeWhere((k, v) => k != activeTrackId);
      } else {
        _trackClips.clear();
      }
    }
    notifyListeners();
  }

  List<ArrangementClipBlock> clipsForTrack(String trackId) {
    _restorePreservedMutationClipsIfNeeded();
    if (_trackClips.containsKey(trackId) && _trackClips[trackId]!.isNotEmpty) {
      final raw = _trackClips[trackId]!;
      final activeId = _activeDragClipId;
      if (activeId != null &&
          (_activeDragGestureKind == ClipDragGestureKind.move ||
              _activeDragGestureKind == ClipDragGestureKind.trimStart ||
              _activeDragGestureKind == ClipDragGestureKind.trimEnd ||
              _activeDragGestureKind == ClipDragGestureKind.stretchEnd) &&
          (_dragTargetTrackId == null || _dragTargetTrackId == trackId)) {
        return computeLastWinsOverlaps(raw, activeId);
      }
      return raw;
    }
    if (_authoritativeRustSyncedTracks.contains(trackId)) {
      return <ArrangementClipBlock>[];
    }
    final slice = store.arrangementSlice;
    if (slice != null && slice.clips.isNotEmpty) {
      final matchingTrackIds = <TrackId>{
        if (store.mixerSlice != null)
          for (final t in store.mixerSlice!.tracks)
            if (t.name.toLowerCase() == trackId.toLowerCase() ||
                t.id.value.toString() == trackId)
              t.id,
      };
      final list = <ArrangementClipBlock>[];
      for (final s in slice.clips) {
        final bool matchesTrack =
            matchingTrackIds.isNotEmpty
                ? matchingTrackIds.contains(s.trackId)
                : (s.trackId.value.toString() == trackId ||
                    trackId.toLowerCase() == 'track_${s.trackId.value}');
        if (matchesTrack) {
          final isAudio =
              trackId.contains('audio') ||
              trackId.contains('vocal') ||
              trackId.contains('vox') ||
              s.name.contains('.wav');
          final clipNotes =
              (store.patternEditorSlice != null &&
                      (store.patternEditorSlice!.activeClipId == s.id ||
                          store.patternEditorSlice!.activeTrackId ==
                              s.trackId) &&
                      store.patternEditorSlice!.notes.isNotEmpty)
                  ? store.patternEditorSlice!.notes
                  : const <NoteEntry>[];
          final peaks = synthesizeAudioPeaksFromNotes(
            clipNotes,
            lengthBeats: s.duration.value,
          );
          list.add(
            ArrangementClipBlock(
              clipId: 'clip_${s.id.value}',
              trackId: trackId,
              startBeat: s.start.value,
              lengthBeats: s.duration.value,
              label: s.name,
              isAudioClip: isAudio,
              isMuted: s.muted,
              fadeInBeats: s.fadeIn.value,
              fadeOutBeats: s.fadeOut.value,
              gainDb: s.gain.value,
              slipOffsetBeats: s.slipOffset.value,
              notes: clipNotes,
              audioPeaks: peaks,
              previewSteps: peaks,
              colorHex: s.colorHex.isNotEmpty ? s.colorHex : null,
              automationPoints: const <Offset>[
                Offset(0.0, 0.5),
                Offset(1.0, 0.5),
              ],
            ),
          );
        }
      }
      if (list.isNotEmpty) {
        _trackClips[trackId] = list;
        return list;
      }
    }
    return <ArrangementClipBlock>[];
  }

  void selectClip(String clipId, {String? trackId}) {
    if (_isDisposed) return;
    _activeClipId = clipId;
    notifyListeners();
  }

  void beginArrangementClipDrag(
    String clipId, [
    ClipDragGestureKind kind = ClipDragGestureKind.move,
  ]) {
    _pushUndo();
    _inClipMutationDispatch = false;
    _activeDragClipId = clipId;
    _activeClipId = clipId;
    _activeDragGestureKind = kind;
    final b = _findClipBlock(clipId);
    if (b != null) {
      _dragStartBeat = b.startBeat;
      _dragStartDur = b.durationBeats;
      _dragStartOffset = b.slipOffsetBeats;
      _dragStartTrackId = b.trackId;
      _dragTargetTrackId = b.trackId;
    }
    notifyListeners();
  }

  void recordPointerDown(double x, double y, {int buttons = 1}) {
    _pointerDownX = x;
    _pointerDownY = y;
    _pointerDownButtons = buttons;
  }

  void beginDragGeometry({
    required String clipId,
    required ClipDragGestureKind kind,
    required double startBeat,
    required double startDur,
    required double startOffset,
    required double startX,
    double startY = 0.0,
    String? trackId,
    List<NoteEntry>? seedStretchNotes,
    int? stretchMelodicSeqIndex,
    double? stretchMelodicStepBeats,
    int? stretchMelodicOrigStepCount,
  }) {
    _pushUndo();
    _inClipMutationDispatch = false;
    _activeDragClipId = clipId;
    _activeClipId = clipId;
    _activeDragGestureKind = kind;
    _dragStartBeat = startBeat;
    _dragStartDur = startDur;
    _dragStartOffset = startOffset;
    _dragStartX = _pointerDownX ?? startX;
    _dragStartY = _pointerDownY ?? startY;
    _pointerDownX = null;
    _pointerDownY = null;
    ArrangementClipBlock? existing = _findClipBlock(clipId);
    if (kind == ClipDragGestureKind.stretchEnd &&
        existing != null &&
        !existing.isAudioClip &&
        (existing.notes == null || existing.notes!.isEmpty) &&
        seedStretchNotes != null &&
        seedStretchNotes.isNotEmpty) {
      existing = existing.copyWith(
        notes: List<NoteEntry>.from(seedStretchNotes),
      );
      _replaceClipBlock(existing);
      _inClipMutationDispatch = false;
    }
    final effectiveBaseNotes =
        existing?.notes != null && existing!.notes!.isNotEmpty
            ? existing.notes!
            : seedStretchNotes;
    _dragStretchBaseNotes =
        kind == ClipDragGestureKind.stretchEnd && effectiveBaseNotes != null
            ? List<NoteEntry>.from(effectiveBaseNotes)
            : null;
    _dragStretchSeqIndex =
        kind == ClipDragGestureKind.stretchEnd ? stretchMelodicSeqIndex : null;
    _dragStretchStepBeats =
        kind == ClipDragGestureKind.stretchEnd ? stretchMelodicStepBeats : null;
    _dragStretchOrigStepCount =
        kind == ClipDragGestureKind.stretchEnd
            ? stretchMelodicOrigStepCount
            : null;
    _dragStretchBaseLoopBeats =
        kind == ClipDragGestureKind.stretchEnd
            ? existing?.loopLengthBeats
            : null;
    _dragStretchBaseSourceBpm =
        kind == ClipDragGestureKind.stretchEnd
            ? ((existing?.clipBpm != null && existing!.clipBpm! >= 20.0)
                ? existing.clipBpm!
                : 120.0)
            : null;
    _dragStartTrackId = trackId ?? existing?.trackId;
    _dragTargetTrackId = _dragStartTrackId;
    notifyListeners();
  }

  void updateDragGeometry({
    required double currentX,
    double currentY = 0.0,
    required double timelineTotalWidth,
    required double totalTimelineBeats,
    bool bypassSnap = false,
    double gridBeats = 1.0,
    List<ArrangementTrackStrip>? trackStrips,
    double trackRowHeight = minTrackRowHeightPx,
    bool? tripletGridEnabled,
  }) {
    final cid = _activeDragClipId;
    if (cid == null || _dragStartBeat == null || _dragStartX == null) return;
    final b = _findClipBlock(cid);
    if (b == null) return;

    final safeW = math.max(timelineTotalWidth, 1.0);
    final beatsPerPx = totalTimelineBeats / safeW;
    final deltaPx = currentX - _dragStartX!;
    final deltaBeats = deltaPx * beatsPerPx;
    final freeSnap = bypassSnap || gridBeats <= 0.0;

    switch (_activeDragGestureKind) {
      case ClipDragGestureKind.move:
        final rawStart = _dragStartBeat! + deltaBeats;
        final snappedStart =
            freeSnap
                ? rawStart
                : snapBeatToGrid(
                  rawStart,
                  magneticSnapEnabled: true,
                  tripletGridEnabled: tripletGridEnabled,
                  explicitGridBeats: gridBeats,
                );
        final safeStart = math.max(0.0, snappedStart);
        String? targetTrack = _dragStartTrackId;
        if (trackStrips != null &&
            trackStrips.isNotEmpty &&
            _dragStartY != null) {
          final deltaY = currentY - _dragStartY!;
          final trackShift =
              (deltaY / math.max(minTrackRowHeightPx, trackRowHeight)).round();
          final srcIdx = trackStrips.indexWhere(
            (s) => s.trackId == _dragStartTrackId,
          );
          if (srcIdx >= 0) {
            final destIdx = (srcIdx + trackShift).clamp(
              0,
              trackStrips.length - 1,
            );
            targetTrack = trackStrips[destIdx].trackId;
          }
        }
        _dragTargetTrackId = targetTrack;
        moveArrangementClipToBeat(cid, safeStart, commit: false);
        break;

      case ClipDragGestureKind.trimStart:
        final rawStart = _dragStartBeat! + deltaBeats;
        final snappedStart =
            freeSnap
                ? rawStart
                : snapBeatToGrid(
                  rawStart,
                  magneticSnapEnabled: true,
                  forCuttingOrTrimming: true,
                  tripletGridEnabled: tripletGridEnabled,
                  explicitGridBeats: gridBeats,
                );
        final maxStart =
            _dragStartBeat! +
            (_dragStartDur ?? b.durationBeats) -
            minClipDurationBeats;
        final safeStart = math.max(0.0, math.min(snappedStart, maxStart));
        final delta = safeStart - _dragStartBeat!;
        final newDur = math.max(
          minClipDurationBeats,
          (_dragStartDur ?? b.durationBeats) - delta,
        );
        final newOffset = (_dragStartOffset ?? b.slipOffsetBeats) + delta;
        trimArrangementClipStart(
          cid,
          delta,
          newStart: safeStart,
          newDur: newDur,
          newOffset: newOffset,
          commit: false,
        );
        break;

      case ClipDragGestureKind.trimEnd:
        final rawEnd =
            _dragStartBeat! + (_dragStartDur ?? b.durationBeats) + deltaBeats;
        final snappedEnd =
            freeSnap
                ? rawEnd
                : snapBeatToGrid(
                  rawEnd,
                  magneticSnapEnabled: true,
                  forCuttingOrTrimming: true,
                  tripletGridEnabled: tripletGridEnabled,
                  explicitGridBeats: gridBeats,
                );
        final safeEnd = math.max(
          _dragStartBeat! + minClipDurationBeats,
          snappedEnd,
        );
        trimArrangementClipEnd(cid, deltaBeats, newEnd: safeEnd, commit: false);
        break;

      case ClipDragGestureKind.stretchEnd:
        final rawEnd =
            _dragStartBeat! + (_dragStartDur ?? b.durationBeats) + deltaBeats;
        final snappedEnd =
            freeSnap
                ? rawEnd
                : snapBeatToGrid(
                  rawEnd,
                  magneticSnapEnabled: true,
                  forCuttingOrTrimming: true,
                  tripletGridEnabled: tripletGridEnabled,
                  explicitGridBeats: gridBeats,
                );
        final safeEnd = math.max(
          _dragStartBeat! + minClipDurationBeats,
          snappedEnd,
        );
        stretchArrangementClipEnd(cid, newEnd: safeEnd, commit: false);
        break;

      case ClipDragGestureKind.slip:
        final rawOffset = (_dragStartOffset ?? b.slipOffsetBeats) + deltaBeats;
        final newOffset = b.isAudioClip ? math.max(0.0, rawOffset) : rawOffset;
        slipArrangementClipContent(
          cid,
          deltaBeats,
          offset: newOffset,
          commit: false,
        );
        break;

      case ClipDragGestureKind.loop:
        final newLoopLen = math.max(
          minClipDurationBeats,
          (_dragStartDur ?? b.loopLengthBeats) + deltaBeats,
        );
        updateArrangementClipLoopLength(
          cid,
          deltaBeats,
          newLoopLength: newLoopLen,
          commit: false,
        );
        break;

      case ClipDragGestureKind.none:
        break;
    }
  }

  bool get tripletGridEnabled => _tripletGridEnabled;
  TimelineSubdivision? get gridSubdivisionOverride => _gridSubdivisionOverride;
  TimelineSubdivision get effectiveGridSubdivision =>
      _gridSubdivisionOverride ??
      TimelineSubdivision.forPxPerBeat(
        _pxPerBeat,
        triplet: _tripletGridEnabled,
      );
  String get activeTimeSignature => _resolveActiveTimeSignatureImpl();
  List<({int bar, int numerator, int denominator})> get songMeterChanges =>
      _songMeterChanges;

  void setTripletGridEnabled(bool enabled) =>
      _setTripletGridEnabledImpl(enabled);
  void setGridSubdivisionOverride(TimelineSubdivision? override) =>
      _setGridSubdivisionOverrideImpl(override);
  TimelineSubdivision stepGridSubdivision({required bool narrower}) =>
      _stepGridSubdivisionImpl(narrower: narrower);
  void notifyGridContextChanged() => _notifyListenersInternal();

  void syncGridMeterContext({
    required String timeSignature,
    required List<({int bar, int numerator, int denominator})> meterChanges,
    required bool tripletGridEnabled,
    TimelineSubdivision? gridSubdivisionOverride,
    bool syncSubdivisionOverride = false,
    bool notify = false,
  }) => _syncGridMeterContextImpl(
    timeSignature: timeSignature,
    meterChanges: meterChanges,
    tripletGridEnabled: tripletGridEnabled,
    gridSubdivisionOverride: gridSubdivisionOverride,
    syncSubdivisionOverride: syncSubdivisionOverride,
    notify: notify,
  );

  ArrangerMeterSpan resolveActiveBarSpanAtBeat(double beat) =>
      _resolveActiveBarSpanAtBeatImpl(beat);
  double beatToMutationBar(double beat) => _beatToMutationBarImpl(beat);
  double beatToContinuousMeterBar(double beat) =>
      _beatToContinuousMeterBarImpl(beat);
  double durationBeatsToBarsAt(double startBeat, double durationBeats) =>
      _durationBeatsToBarsAtImpl(startBeat, durationBeats);

  void stretchArrangementClipEnd(
    String id, {
    required double newEnd,
    bool commit = false,
  }) => _stretchArrangementClipEndImpl(id, newEnd: newEnd, commit: commit);

  ArrangementClipBlock? findClipBlock(String clipId) => _findClipBlock(clipId);
  ArrangementClipBlock? crossTrackDragPreviewFor(String trackId) =>
      _crossTrackDragPreviewForImpl(trackId);
  void insertClipBlock(ArrangementClipBlock clip) => _insertClipBlockImpl(clip);

  void _notifyListenersInternal() {
    if (_isDisposed) return;
    notifyListeners();
  }
}
