import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

import '../bridge/arrangement_models.dart' show deterministicStudioClipId;
import '../protocol/studio_protocol.g.dart';
import '../store/studio_store.dart';
import 'view_model_types.dart';

part 'arranger_selection_actions_part.dart';

/// Strongly typed reference to an arrangement clip addressed by track and position.
class ClipRef {
  const ClipRef({
    required this.trackId,
    required this.clipId,
    required this.startBeat,
    this.duration = const Beat(0.0),
  });

  final TrackId trackId;
  final ClipId clipId;
  final Beat startBeat;
  final Beat duration;

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is ClipRef &&
          other.trackId == trackId &&
          other.clipId == clipId &&
          other.startBeat == startBeat &&
          other.duration == duration;

  @override
  int get hashCode => Object.hash(trackId, clipId, startBeat, duration);

  @override
  String toString() =>
      'ClipRef(trackId: $trackId, clipId: $clipId, start: $startBeat, duration: $duration)';
}

/// Represents an active marquee drag box in timeline beat and track dimensions.
class MarqueeBox {
  const MarqueeBox({
    required this.startBeat,
    required this.endBeat,
    required this.startTrackIndex,
    required this.endTrackIndex,
    this.screenRect,
  });

  final double startBeat;
  final double endBeat;
  final int startTrackIndex;
  final int endTrackIndex;
  final Rect? screenRect;

  double get minBeat => math.min(startBeat, endBeat);
  double get maxBeat => math.max(startBeat, endBeat);
  int get minTrackIndex => math.min(startTrackIndex, endTrackIndex);
  int get maxTrackIndex => math.max(startTrackIndex, endTrackIndex);

  bool intersectsClip({
    required ClipSummary clip,
    required List<TrackId> trackOrder,
  }) {
    final trackIdx = trackOrder.indexOf(clip.trackId);
    if (trackIdx < 0) return false;
    if (trackIdx < minTrackIndex || trackIdx > maxTrackIndex) return false;
    final clipStart = clip.start.value;
    final clipEnd = clipStart + clip.duration.value;
    return clipStart < maxBeat && clipEnd > minBeat;
  }
}

/// Actions available in clip right-click context menu.
enum ClipContextMenuAction {
  split,
  duplicate,
  copy,
  cut,
  paste,
  deleteClip,
  toggleMute,
  consolidate,
  rename,
  changeColor,
  selectAll,
}

/// Internal or serialized clipboard for copied clips.
class ClipClipboardPayload {
  const ClipClipboardPayload({
    required this.clipsJson,
    required this.copiedAtMs,
  });

  final List<Map<String, Object?>> clipsJson;
  final int copiedAtMs;

  String toJsonString() => jsonEncode(clipsJson);

  static ClipClipboardPayload fromJsonString(String jsonStr) {
    final decoded = jsonDecode(jsonStr);
    final list = decoded is List<Object?> ? decoded : const <Object?>[];
    return ClipClipboardPayload(
      clipsJson:
          list
              .whereType<Map<Object?, Object?>>()
              .map((m) => m.map((k, v) => MapEntry(k.toString(), v)))
              .toList(),
      copiedAtMs: DateTime.now().millisecondsSinceEpoch,
    );
  }
}

/// ViewModel managing clip selection, marquee box-select, and editing verbs (M3.5).
class ArrangerSelectionViewModel extends ChangeNotifier {
  ArrangerSelectionViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
    this.resolveClipKey,
  });

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;
  final String? Function(ClipSummary clip)? resolveClipKey;

  final Set<ClipId> _selectedClips = <ClipId>{};
  final Map<ClipId, ClipRef> _clipRefs = <ClipId, ClipRef>{};
  final Map<ClipId, String> _clipKeyById = <ClipId, String>{};
  final Set<String> _selectedClipKeys = <String>{};
  ClipId? _lastSelectedClipId;
  MarqueeBox? _activeMarquee;
  Offset? _marqueeAnchorOffset;

  static ClipClipboardPayload? _globalClipboard;

  Set<ClipId> get selectedClips => Set<ClipId>.unmodifiable(_selectedClips);
  Set<String> get selectedClipKeys =>
      Set<String>.unmodifiable(_selectedClipKeys);

  List<ClipRef> get selectedClipRefs {
    final refs = <ClipRef>[];
    for (final id in _selectedClips) {
      final liveRef = _resolveClipRef(id);
      if (liveRef != null) {
        _clipRefs[id] = liveRef;
        refs.add(liveRef);
      } else if (_clipRefs[id] != null) {
        refs.add(_clipRefs[id]!);
      }
    }
    return List<ClipRef>.unmodifiable(refs);
  }

  bool get hasSelection => _selectedClips.isNotEmpty;
  int get selectionCount => _selectedClips.length;
  bool isClipSelected(ClipId id) => _selectedClips.contains(id);
  bool isSelected(ClipId id) => isClipSelected(id);

  bool get isMarqueeActive => _activeMarquee != null;
  MarqueeBox? get activeMarquee => _activeMarquee;
  bool get hasClipboardData =>
      _globalClipboard != null && _globalClipboard!.clipsJson.isNotEmpty;

  ClipRef? _resolveClipRef(ClipId id) {
    final clips = store.arrangementSlice?.clips;
    if (clips == null) return null;
    for (final clip in clips) {
      if (clip.id == id) {
        return ClipRef(
          trackId: clip.trackId,
          clipId: clip.id,
          startBeat: clip.start,
          duration: clip.duration,
        );
      }
    }
    return null;
  }

  void selectClip(
    ClipId clipId, {
    TrackId? trackId,
    Beat? startBeat,
    Beat? duration,
    bool clearOthers = true,
  }) {
    if (clearOthers) {
      _selectedClips.clear();
      _clipRefs.clear();
    }
    _selectedClips.add(clipId);
    final resolved = _resolveClipRef(clipId);
    if (trackId != null && startBeat != null) {
      _clipRefs[clipId] = ClipRef(
        trackId: trackId,
        clipId: clipId,
        startBeat: startBeat,
        duration: duration ?? resolved?.duration ?? const Beat(0.0),
      );
    } else if (resolved != null) {
      _clipRefs[clipId] = resolved;
    }
    _lastSelectedClipId = clipId;
    notifyListeners();
  }

  void deselectClip(ClipId clipId) {
    _selectedClips.remove(clipId);
    _clipRefs.remove(clipId);
    if (_lastSelectedClipId == clipId) {
      _lastSelectedClipId =
          _selectedClips.isNotEmpty ? _selectedClips.last : null;
    }
    notifyListeners();
  }

  void toggleClipSelection(ClipId clipId, {TrackId? trackId, Beat? startBeat}) {
    if (_selectedClips.contains(clipId)) {
      deselectClip(clipId);
    } else {
      selectClip(
        clipId,
        trackId: trackId,
        startBeat: startBeat,
        clearOthers: false,
      );
    }
  }

  void clearSelection() {
    if (_selectedClips.isEmpty &&
        _clipRefs.isEmpty &&
        _selectedClipKeys.isEmpty) {
      return;
    }
    _selectedClips.clear();
    _clipRefs.clear();
    _clipKeyById.clear();
    _selectedClipKeys.clear();
    _lastSelectedClipId = null;
    notifyListeners();
  }

  /// Synchronizes string arrangement clip keys into this selection model alongside [ClipId]s.
  void setSelectedClipKeys(
    Iterable<String> clipKeys, {
    Map<String, ClipRef>? refsByKey,
  }) {
    _selectedClipKeys
      ..clear()
      ..addAll(clipKeys);
    _selectedClips.clear();
    _clipRefs.clear();
    _clipKeyById.clear();
    for (final key in _selectedClipKeys) {
      final ref = refsByKey?[key];
      if (ref != null) {
        _selectedClips.add(ref.clipId);
        _clipRefs[ref.clipId] = ref;
        _clipKeyById[ref.clipId] = key;
      } else {
        final fallbackId = ClipId(deterministicStudioClipId('', key));
        _selectedClips.add(fallbackId);
        _clipKeyById[fallbackId] = key;
      }
    }
    _lastSelectedClipId =
        _selectedClips.isNotEmpty ? _selectedClips.last : null;
    notifyListeners();
  }

  void selectAll({List<ClipSummary>? clips}) {
    final list = clips ?? store.arrangementSlice?.clips ?? <ClipSummary>[];
    _selectedClips.clear();
    _clipRefs.clear();
    for (final clip in list) {
      _selectedClips.add(clip.id);
      _clipRefs[clip.id] = ClipRef(
        trackId: clip.trackId,
        clipId: clip.id,
        startBeat: clip.start,
        duration: clip.duration,
      );
    }
    if (list.isNotEmpty) {
      _lastSelectedClipId = list.last.id;
    }
    notifyListeners();
  }

  void rangeSelectTo(
    ClipId targetClipId, {
    List<ClipSummary>? availableClips,
    List<TrackId>? trackOrder,
  }) {
    final list =
        availableClips ?? store.arrangementSlice?.clips ?? <ClipSummary>[];
    if (list.isEmpty) return;
    if (_lastSelectedClipId == null) {
      selectClip(targetClipId);
      return;
    }

    ClipSummary? anchorClip;
    ClipSummary? targetClip;
    for (final clip in list) {
      if (clip.id == _lastSelectedClipId) anchorClip = clip;
      if (clip.id == targetClipId) targetClip = clip;
    }

    if (anchorClip == null || targetClip == null) {
      selectClip(targetClipId, clearOthers: false);
      return;
    }

    final sameTrack = anchorClip.trackId == targetClip.trackId;
    final minBeat = math.min(anchorClip.start.value, targetClip.start.value);
    final maxBeat = math.max(
      anchorClip.start.value + anchorClip.duration.value,
      targetClip.start.value + targetClip.duration.value,
    );

    final mixerTracks =
        store.tracksMixerSlice?.tracks.map((t) => t.id).toList();
    final resolvedTrackOrder =
        (trackOrder != null && trackOrder.isNotEmpty)
            ? trackOrder
            : (mixerTracks != null && mixerTracks.isNotEmpty)
            ? mixerTracks
            : list.map((c) => c.trackId).toSet().toList();
    final anchorTrackIdx = resolvedTrackOrder.indexOf(anchorClip.trackId);
    final targetTrackIdx = resolvedTrackOrder.indexOf(targetClip.trackId);
    final hasTrackSpan = anchorTrackIdx >= 0 && targetTrackIdx >= 0;
    final minTrackIdx =
        hasTrackSpan ? math.min(anchorTrackIdx, targetTrackIdx) : -1;
    final maxTrackIdx =
        hasTrackSpan ? math.max(anchorTrackIdx, targetTrackIdx) : -1;

    for (final clip in list) {
      if (sameTrack) {
        if (clip.trackId != anchorClip.trackId) continue;
      } else if (hasTrackSpan) {
        final clipTrackIdx = resolvedTrackOrder.indexOf(clip.trackId);
        if (clipTrackIdx < minTrackIdx || clipTrackIdx > maxTrackIdx) continue;
      }
      final clipStart = clip.start.value;
      final clipEnd = clipStart + clip.duration.value;
      if ((clipStart < maxBeat && clipEnd > minBeat) ||
          clip.id == anchorClip.id ||
          clip.id == targetClip.id) {
        _selectedClips.add(clip.id);
        _clipRefs[clip.id] = ClipRef(
          trackId: clip.trackId,
          clipId: clip.id,
          startBeat: clip.start,
          duration: clip.duration,
        );
      }
    }
    _lastSelectedClipId = targetClipId;
    notifyListeners();
  }

  void startMarquee({
    required double startBeat,
    required int trackIndex,
    Offset? screenOffset,
  }) {
    _marqueeAnchorOffset = screenOffset;
    _activeMarquee = MarqueeBox(
      startBeat: startBeat,
      endBeat: startBeat,
      startTrackIndex: trackIndex,
      endTrackIndex: trackIndex,
      screenRect:
          screenOffset != null
              ? Rect.fromLTWH(screenOffset.dx, screenOffset.dy, 0.0, 0.0)
              : null,
    );
    notifyListeners();
  }

  void updateMarquee({
    required double currentBeat,
    required int currentTrackIndex,
    Offset? screenOffset,
    List<ClipSummary>? availableClips,
    List<TrackId>? trackOrder,
    bool addToExisting = false,
  }) {
    final current = _activeMarquee;
    final startBeat = current?.startBeat ?? currentBeat;
    final startTrack = current?.startTrackIndex ?? currentTrackIndex;
    final anchor = _marqueeAnchorOffset ?? current?.screenRect?.topLeft;

    _activeMarquee = MarqueeBox(
      startBeat: startBeat,
      endBeat: currentBeat,
      startTrackIndex: startTrack,
      endTrackIndex: currentTrackIndex,
      screenRect:
          screenOffset != null && anchor != null
              ? Rect.fromPoints(anchor, screenOffset)
              : null,
    );

    if (trackOrder != null && trackOrder.isNotEmpty) {
      final clips =
          availableClips ?? store.arrangementSlice?.clips ?? <ClipSummary>[];
      if (!addToExisting) {
        _selectedClips.clear();
        _clipRefs.clear();
        _selectedClipKeys.clear();
      }
      for (final clip in clips) {
        if (_activeMarquee!.intersectsClip(
          clip: clip,
          trackOrder: trackOrder,
        )) {
          _selectedClips.add(clip.id);
          _clipRefs[clip.id] = ClipRef(
            trackId: clip.trackId,
            clipId: clip.id,
            startBeat: clip.start,
            duration: clip.duration,
          );
          if (clip.name.isNotEmpty) {
            _selectedClipKeys.add(clip.name);
          }
        }
      }
    }
    notifyListeners();
  }

  void endMarquee() {
    _activeMarquee = null;
    _marqueeAnchorOffset = null;
    notifyListeners();
  }

  void selectClipsInMarquee({
    required double startBeat,
    required double endBeat,
    required List<TrackId> tracks,
    List<ClipSummary>? availableClips,
    bool addToSelection = false,
  }) {
    final list =
        availableClips ?? store.arrangementSlice?.clips ?? <ClipSummary>[];
    if (!addToSelection) {
      _selectedClips.clear();
      _clipRefs.clear();
    }
    final minBeat = math.min(startBeat, endBeat);
    final maxBeat = math.max(startBeat, endBeat);

    for (final clip in list) {
      if (tracks.contains(clip.trackId)) {
        final clipStart = clip.start.value;
        final clipEnd = clipStart + clip.duration.value;
        if (clipStart < maxBeat && clipEnd > minBeat) {
          _selectedClips.add(clip.id);
          _clipRefs[clip.id] = ClipRef(
            trackId: clip.trackId,
            clipId: clip.id,
            startBeat: clip.start,
            duration: clip.duration,
          );
        }
      }
    }
    notifyListeners();
  }

  void _notify() => notifyListeners();
}
