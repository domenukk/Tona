import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show debugPrint;

import '../../core/bridge/tona_studio_controller.dart';
import '../arranger/sample_timeline_painters.dart' hide AutomationCurveShape;
import '../browser/browser_models.dart' show sanitizeCompTrackIdent;

final class _ClipWarpRuntimeState {
  final Set<String> expandedTakeLaneTracks = <String>{};
  final Map<String, List<TimelineWarpMarker>> warpMarkersByClip =
      <String, List<TimelineWarpMarker>>{};
  int? lastHydratedRevision;
  bool webHydrateInFlight = false;
}

final Expando<_ClipWarpRuntimeState> _clipWarpRuntimeExpando =
    Expando<_ClipWarpRuntimeState>('TonaClipWarpRuntimeState');

({String takeId, int? orderNum})? _extractTrackTakeIdFromPath(
  String rawPath,
  String cleanTrack,
) {
  final norm = rawPath.trim().replaceAll('\\', '/');
  if (norm.isEmpty) return null;
  final base = norm.split('/').last;
  final lowerBase = base.toLowerCase();
  if (lowerBase.contains('_comp')) return null;
  final prefix = '${cleanTrack}_take';
  String? rest;
  if (lowerBase.startsWith(prefix)) {
    rest = lowerBase.substring(prefix.length);
  } else {
    final nestedIdx = lowerBase.indexOf('_$prefix');
    if (nestedIdx >= 0) {
      rest = lowerBase.substring(nestedIdx + 1 + prefix.length);
    }
  }
  if (rest == null) return null;
  final dotIdx = rest.lastIndexOf('.');
  if (dotIdx >= 0) {
    rest = rest.substring(0, dotIdx);
  }
  final parsedNum = int.tryParse(rest);
  final suffix = rest.isEmpty ? '1' : rest;
  return (takeId: 'take$suffix', orderNum: parsedNum);
}

/// Interactive timeline take-comping lanes, per-clip transient warp markers, and
/// adjacent clip-boundary crossfade actions backed by Rust-SSOT studio events (`M40.3`).
extension TonaStudioTimelineCompWarpExt on TonaStudioController {
  static const double _kDefaultWarpSampleRate = 48000.0;
  static const double _kMinMarkerGapBeats = 0.05;

  _ClipWarpRuntimeState get _warpState {
    final existing = _clipWarpRuntimeExpando[this];
    if (existing != null) return existing;
    final created = _ClipWarpRuntimeState();
    _clipWarpRuntimeExpando[this] = created;
    clipWarpControllerHooksExpando[this] = (
      clearAll: () {
        created.warpMarkersByClip.clear();
        created.expandedTakeLaneTracks.clear();
        created.lastHydratedRevision = null;
        created.webHydrateInFlight = false;
      },
      invalidateHydration: () {
        created.lastHydratedRevision = null;
      },
    );
    return created;
  }

  /// Clears all cached warp markers and take-lane expansion flags for project switches (`M40.8f`).
  void clearWarpStateForProjectSwitch() {
    final existing = _clipWarpRuntimeExpando[this];
    if (existing == null) return;
    existing.warpMarkersByClip.clear();
    existing.expandedTakeLaneTracks.clear();
    existing.lastHydratedRevision = null;
    existing.webHydrateInFlight = false;
  }

  static String _clipPosKey(String trackId, double startBeat) =>
      '${trackId.trim().toLowerCase()}::${(math.max(0.0, startBeat) * 1000.0).round()}';

  /// Whether expandable take-comping lanes are expanded directly under [trackId].
  bool isTrackTakeLanesExpanded(String trackId) => _warpState
      .expandedTakeLaneTracks
      .contains(sanitizeCompTrackIdent(trackId));

  /// Toggles or explicitly sets take-comping lane visibility for [trackId].
  void toggleTrackTakeLanesExpanded(String trackId, {bool? expanded}) {
    final clean = sanitizeCompTrackIdent(trackId);
    final set = _warpState.expandedTakeLaneTracks;
    final next = expanded ?? !set.contains(clean);
    if (next) {
      set.add(clean);
    } else {
      set.remove(clean);
    }
    notifyStudioChanged();
  }

  double _resolveTakeDurationBeats(
    String samplePath,
    double bpm,
    double? trackClipBeats,
  ) {
    if (trackClipBeats != null && trackClipBeats >= 0.25) {
      return trackClipBeats;
    }
    final pyramid = ClipWaveformPyramidCache.lookup(samplePath);
    if (pyramid != null && pyramid.durationSeconds > 0.0) {
      return math.max(0.25, pyramid.durationSeconds * (bpm / 60.0));
    }
    return 4.0;
  }

  /// Resolves available take lanes for [trackId] from Rust CAS refs (`collabSampleCasRefs`),
  /// imported/recorded session samples (`uploadedSamples`), and arrangement take clips (`M40.3`).
  List<CompTakeLane> takeLanesForTrack(String trackId) {
    final clean = sanitizeCompTrackIdent(trackId);
    final bpm = transport.bpm > 20.0 ? transport.bpm : 120.0;
    final clips = clipsForTrack(trackId);
    final primaryTakeClip =
        clips.where((ArrangementClipBlock c) {
          final sp = (c.samplePath ?? '').toLowerCase();
          return sp.contains('audio/rec/') ||
              sp.contains('_take') ||
              c.label.toLowerCase().contains('take');
        }).firstOrNull ??
        clips.where((ArrangementClipBlock c) => c.isAudioClip).firstOrNull;
    final defaultStartBeat = primaryTakeClip?.startBeat ?? 0.0;
    final defaultClipBeats = primaryTakeClip?.lengthBeats;

    final candidates =
        <
          ({
            String takeId,
            String label,
            double startBeat,
            double lengthBeats,
            double offsetBeats,
            int sortOrder,
          })
        >[];
    final seenTakeIds = <String>{};

    void addPathCandidate(
      String path, {
      double? startBeat,
      double? lenBeats,
      double offset = 0.0,
      String? labelOverride,
    }) {
      final parsed = _extractTrackTakeIdFromPath(path, clean);
      if (parsed == null) return;
      if (!seenTakeIds.add(parsed.takeId)) return;
      final num = parsed.orderNum ?? (candidates.length + 1);
      candidates.add((
        takeId: parsed.takeId,
        label: labelOverride ?? 'Take $num',
        startBeat: startBeat ?? defaultStartBeat,
        lengthBeats: _resolveTakeDurationBeats(
          path,
          bpm,
          lenBeats ?? defaultClipBeats,
        ),
        offsetBeats: offset,
        sortOrder: num,
      ));
    }

    for (final path in collabSampleCasRefs.keys) {
      addPathCandidate(path);
    }
    for (final uploaded in uploadedSamples) {
      addPathCandidate(uploaded.fileName);
    }
    for (int i = 0; i < clips.length; i++) {
      final clip = clips[i];
      final samplePath = clip.samplePath?.trim() ?? '';
      final lowerPath = samplePath.toLowerCase();
      final isTakeClip =
          lowerPath.contains('audio/rec/') ||
          lowerPath.contains('_take') ||
          clip.label.toLowerCase().contains('take');
      if (!isTakeClip || lowerPath.contains('_comp')) continue;
      final parsed = _extractTrackTakeIdFromPath(samplePath, clean);
      final tid =
          parsed?.takeId ??
          (samplePath.isNotEmpty ? samplePath : 'take${i + 1}');
      if (!seenTakeIds.add(tid)) continue;
      final order = parsed?.orderNum ?? (candidates.length + 1);
      candidates.add((
        takeId: tid,
        label:
            clip.sampleDisplayName?.isNotEmpty == true
                ? clip.sampleDisplayName!
                : 'Take $order',
        startBeat: clip.startBeat,
        lengthBeats: math.max(0.25, clip.lengthBeats),
        offsetBeats: clip.slipOffsetBeats,
        sortOrder: order,
      ));
    }

    candidates.sort((a, b) => a.sortOrder.compareTo(b.sortOrder));
    return List<CompTakeLane>.unmodifiable(<CompTakeLane>[
      for (final c in candidates)
        CompTakeLane(
          takeId: c.takeId,
          label: c.label,
          startBeat: c.startBeat,
          lengthBeats: c.lengthBeats,
          sampleOffsetBeats: c.offsetBeats,
        ),
    ]);
  }

  void _applyHydratedWarpMarkersMap(Object? rawMap) {
    if (rawMap is! Map<Object?, Object?>) return;
    _warpState.warpMarkersByClip.clear();
    final bpm = transport.bpm > 20.0 ? transport.bpm : 120.0;
    final framesPerBeat = (_kDefaultWarpSampleRate * 60.0) / bpm;
    for (final entry in rawMap.entries) {
      final key = entry.key?.toString() ?? '';
      final rawList = entry.value;
      if (key.isEmpty || rawList is! List<Object?>) continue;
      final parsed = <TimelineWarpMarker>[];
      for (int i = 0; i < rawList.length; i++) {
        final item = rawList[i];
        if (item is! Map<Object?, Object?>) continue;
        final srcBeat = (item['source_beat'] as num?)?.toDouble();
        final tgtBeat = (item['target_beat'] as num?)?.toDouble();
        if (srcBeat == null || tgtBeat == null) continue;
        parsed.add(
          TimelineWarpMarker(
            id: 'wm_${i + 1}',
            sampleFrame: (math.max(0.0, srcBeat) * framesPerBeat).round(),
            timelineBeat: math.max(0.0, tgtBeat),
            isFixedPin: true,
          ),
        );
      }
      if (parsed.isEmpty) continue;
      _warpState.warpMarkersByClip[key] = parsed;
      final sepIdx = key.indexOf('::');
      if (sepIdx > 0) {
        final trackKey = key.substring(0, sepIdx);
        final beatMilli = int.tryParse(key.substring(sepIdx + 2));
        if (beatMilli != null) {
          final targetStart = beatMilli / 1000.0;
          for (final strip in arrangementTrackStrips) {
            if (strip.trackId.toLowerCase() != trackKey) continue;
            for (final clip in clipsForTrack(strip.trackId)) {
              if ((clip.startBeat - targetStart).abs() <= 0.125) {
                _warpState.warpMarkersByClip[clip.clipId] = parsed;
              }
            }
          }
        }
      }
    }
  }

  void _hydrateClipWarpMarkersFromRustIfNeeded() {
    if (_warpState.lastHydratedRevision == revision) return;
    _warpState.lastHydratedRevision = revision;
    const req = <String, dynamic>{
      'cmd': 'dispatch_studio_event',
      'event': <String, dynamic>{'event_kind': 'get_clip_warp_markers'},
    };
    if (bridge.isNativeFfiBound) {
      final resp = bridge.executeNativeCommandSync(req);
      final st = resp['studio_state'];
      final rawWarp =
          (st is Map<Object?, Object?> && st['clip_warp_markers'] != null)
              ? st['clip_warp_markers']
              : resp['clip_warp_markers'];
      _applyHydratedWarpMarkersMap(rawWarp ?? const <String, Object?>{});
      return;
    }
    final wb = webBridge;
    if (wb != null && !_warpState.webHydrateInFlight) {
      _warpState.webHydrateInFlight = true;
      unawaited(
        wb
            .executeCommand(req)
            .then((Map<String, dynamic> resp) {
              _warpState.webHydrateInFlight = false;
              final st = resp['studio_state'];
              final rawWarp =
                  (st is Map<Object?, Object?> &&
                          st['clip_warp_markers'] != null)
                      ? st['clip_warp_markers']
                      : resp['clip_warp_markers'];
              _applyHydratedWarpMarkersMap(
                rawWarp ?? const <String, Object?>{},
              );
              notifyStudioChanged();
            })
            .catchError((Object err) {
              _warpState.webHydrateInFlight = false;
              debugPrint('[WarpMarkers] Web hydration failed: $err');
            }),
      );
    }
  }

  /// Returns draggable transient warp markers for [clipId], hydrating persisted
  /// `warp_markers:` from Rust AST SSOT or seeding default anchors on audio clips (`M40.3`).
  List<TimelineWarpMarker> warpMarkersForClip(
    String clipId, {
    ArrangementClipBlock? clip,
  }) {
    _hydrateClipWarpMarkersFromRustIfNeeded();
    final targetClip = clip ?? arranger.findClipBlock(clipId);
    final existingById = _warpState.warpMarkersByClip[clipId];
    if (existingById != null && existingById.isNotEmpty) {
      return List<TimelineWarpMarker>.unmodifiable(existingById);
    }
    if (targetClip != null) {
      final byPos =
          _warpState.warpMarkersByClip[_clipPosKey(
            targetClip.trackId,
            targetClip.startBeat,
          )];
      if (byPos != null && byPos.isNotEmpty) {
        _warpState.warpMarkersByClip[clipId] = byPos;
        return List<TimelineWarpMarker>.unmodifiable(byPos);
      }
    }
    if (targetClip == null || !targetClip.isAudioClip) {
      return const <TimelineWarpMarker>[];
    }
    final seeded = _seedDefaultWarpMarkersForClip(targetClip);
    _warpState.warpMarkersByClip[clipId] = seeded;
    _warpState.warpMarkersByClip[_clipPosKey(
          targetClip.trackId,
          targetClip.startBeat,
        )] =
        seeded;
    return List<TimelineWarpMarker>.unmodifiable(seeded);
  }

  List<TimelineWarpMarker> _seedDefaultWarpMarkersForClip(
    ArrangementClipBlock clip,
  ) {
    final lenBeats = math.max(0.25, clip.lengthBeats);
    final bpm = transport.bpm > 20.0 ? transport.bpm : 120.0;
    final framesPerBeat = (_kDefaultWarpSampleRate * 60.0) / bpm;
    final step =
        lenBeats <= 4.0 ? math.max(0.5, lenBeats / 2.0) : (lenBeats / 4.0);
    final markers = <TimelineWarpMarker>[];
    double beat = 0.0;
    int idx = 0;
    while (beat <= lenBeats + 1e-4 && markers.length < 8) {
      final clampedBeat = beat.clamp(0.0, lenBeats).toDouble();
      markers.add(
        TimelineWarpMarker(
          id: 'wm_${idx + 1}',
          sampleFrame: (clampedBeat * framesPerBeat).round(),
          timelineBeat: clampedBeat,
          isFixedPin: true,
        ),
      );
      idx++;
      if ((lenBeats - clampedBeat).abs() < 1e-3) break;
      beat += step;
    }
    if (markers.isNotEmpty &&
        (markers.last.timelineBeat - lenBeats).abs() > 0.05) {
      markers.add(
        TimelineWarpMarker(
          id: 'wm_${markers.length + 1}',
          sampleFrame: (lenBeats * framesPerBeat).round(),
          timelineBeat: lenBeats,
          isFixedPin: true,
        ),
      );
    }
    return markers;
  }

  void _storeClipWarpMarkers(
    ArrangementClipBlock clip,
    List<TimelineWarpMarker> markers,
  ) {
    _warpState.warpMarkersByClip[clip.clipId] = markers;
    _warpState.warpMarkersByClip[_clipPosKey(clip.trackId, clip.startBeat)] =
        markers;
  }

  /// Inserts a transient warp anchor on [clip] at [beatOffset] (`0..clip.lengthBeats`)
  /// and dispatches a canonical Rust-SSOT `add_warp_marker` studio event.
  TimelineWarpMarker addClipWarpMarker({
    required ArrangementClipBlock clip,
    required double beatOffset,
  }) {
    final len = math.max(0.25, clip.lengthBeats);
    final clamped = beatOffset.clamp(0.0, len).toDouble();
    final bpm = transport.bpm > 20.0 ? transport.bpm : 120.0;
    final framesPerBeat = (_kDefaultWarpSampleRate * 60.0) / bpm;
    final current = List<TimelineWarpMarker>.from(
      warpMarkersForClip(clip.clipId, clip: clip),
    );
    final marker = TimelineWarpMarker(
      id: 'wm_${current.length + 1}_${clamped.toStringAsFixed(2)}',
      sampleFrame: (clamped * framesPerBeat).round(),
      timelineBeat: clamped,
      isFixedPin: true,
    );
    current
      ..add(marker)
      ..sort(
        (TimelineWarpMarker a, TimelineWarpMarker b) =>
            a.timelineBeat.compareTo(b.timelineBeat),
      );
    _storeClipWarpMarkers(clip, current);
    _dispatchWarpMarkerEvent(
      clip: clip,
      eventKind: 'add_warp_marker',
      markerId: marker.id,
      beat: clamped,
      markers: current,
    );
    setHoverInfo(
      'Added warp marker at beat ${clamped.toStringAsFixed(2)} on ${clip.trackId}',
    );
    notifyStudioChanged();
    return marker;
  }

  /// Moves warp marker [markerId] on [clip] to [beatOffset] (monotonically clamped
  /// between neighbors) and dispatches a canonical Rust-SSOT `move_warp_marker` event.
  void moveClipWarpMarker({
    required ArrangementClipBlock clip,
    required String markerId,
    required double beatOffset,
    bool commit = true,
  }) {
    final current = List<TimelineWarpMarker>.from(
      warpMarkersForClip(clip.clipId, clip: clip),
    );
    final idx = current.indexWhere((TimelineWarpMarker m) => m.id == markerId);
    if (idx < 0) return;
    final minBeat =
        idx > 0 ? current[idx - 1].timelineBeat + _kMinMarkerGapBeats : 0.0;
    final maxBeat =
        idx + 1 < current.length
            ? current[idx + 1].timelineBeat - _kMinMarkerGapBeats
            : math.max(0.25, clip.lengthBeats);
    final clamped =
        beatOffset.clamp(minBeat, math.max(minBeat, maxBeat)).toDouble();
    final prev = current[idx];
    current[idx] = TimelineWarpMarker(
      id: prev.id,
      sampleFrame: prev.sampleFrame,
      timelineBeat: clamped,
      isFixedPin: prev.isFixedPin,
    );
    _storeClipWarpMarkers(clip, current);
    if (commit) {
      _dispatchWarpMarkerEvent(
        clip: clip,
        eventKind: 'move_warp_marker',
        markerId: markerId,
        beat: clamped,
        markers: current,
      );
      setHoverInfo(
        'Warp marker $markerId -> beat ${clamped.toStringAsFixed(2)} (${clip.warpMode.compactBadge})',
      );
    }
    notifyStudioChanged();
  }

  /// Removes a transient warp marker on [clip] via canonical Rust-SSOT event dispatch.
  void removeClipWarpMarker({
    required ArrangementClipBlock clip,
    required String markerId,
  }) {
    final current = List<TimelineWarpMarker>.from(
      warpMarkersForClip(clip.clipId, clip: clip),
    );
    final beforeLen = current.length;
    current.removeWhere((TimelineWarpMarker m) => m.id == markerId);
    if (current.length == beforeLen) return;
    _storeClipWarpMarkers(clip, current);
    _dispatchWarpMarkerEvent(
      clip: clip,
      eventKind: 'remove_warp_marker',
      markerId: markerId,
      beat: 0.0,
      markers: current,
    );
    notifyStudioChanged();
  }

  void _dispatchWarpMarkerEvent({
    required ArrangementClipBlock clip,
    required String eventKind,
    required String markerId,
    required double beat,
    required List<TimelineWarpMarker> markers,
  }) {
    final bpm = transport.bpm > 20.0 ? transport.bpm : 120.0;
    final framesPerBeat = (_kDefaultWarpSampleRate * 60.0) / bpm;
    final encodedMarkers = <Map<String, Object?>>[
      for (final TimelineWarpMarker m in markers)
        <String, Object?>{
          'id': m.id,
          'sample_frame': m.sampleFrame,
          'source_beat': m.sampleFrame / framesPerBeat,
          'beat': m.timelineBeat,
        },
    ];
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': eventKind,
      'track_id': clip.trackId,
      'clip_id': clip.clipId,
      'clip_start_beat': clip.startBeat,
      'clip_duration_beats': clip.lengthBeats,
      'marker_id': markerId,
      'beat': beat,
      'warp_mode': clip.warpMode.tonaTag,
      'warp_markers': encodedMarkers,
    });
    _warpState.lastHydratedRevision = revision;
    _storeClipWarpMarkers(clip, markers);
  }

  /// Applies symmetric crossfade across adjacent clips on the same track via a single
  /// atomic Rust-SSOT `set_clip_crossfade` studio event (`M40.3`).
  void applyAdjacentClipCrossfade({
    required ArrangementClipBlock outgoingClip,
    required ArrangementClipBlock incomingClip,
    required double crossfadeBeats,
    AutomationCurveShape? curveShape,
    bool commit = true,
  }) {
    final maxOut = math.max(
      0.0,
      outgoingClip.durationBeats - outgoingClip.fadeInBeats,
    );
    final maxIn = math.max(
      0.0,
      incomingClip.durationBeats - incomingClip.fadeOutBeats,
    );
    final safeFade =
        crossfadeBeats.clamp(0.0, math.min(maxOut, maxIn)).toDouble();
    final shape =
        curveShape ?? outgoingClip.fadeOutCurve ?? outgoingClip.curveShape;
    arranger.insertClipBlock(
      outgoingClip.copyWith(fadeOutBeats: safeFade, fadeOutCurve: shape),
    );
    arranger.insertClipBlock(
      incomingClip.copyWith(fadeInBeats: safeFade, fadeInCurve: shape),
    );
    if (!commit) {
      notifyStudioChanged();
      return;
    }
    final wireCurve = switch (shape) {
      AutomationCurveShape.linear => '#lin',
      AutomationCurveShape.exponential => '#exp',
      AutomationCurveShape.logarithmic => '#log',
      _ => '#equal_power',
    };
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_clip_crossfade',
      'track_id': outgoingClip.trackId,
      'outgoing_clip_id': outgoingClip.clipId,
      'outgoing_start_beat': outgoingClip.startBeat,
      'outgoing_fade_in_beats': outgoingClip.fadeInBeats,
      'incoming_clip_id': incomingClip.clipId,
      'incoming_start_beat': incomingClip.startBeat,
      'incoming_fade_out_beats': incomingClip.fadeOutBeats,
      'crossfade_beats': safeFade,
      'curve': wireCurve,
    });
    setHoverInfo(
      safeFade <= 1e-4
          ? 'Cleared crossfade (${outgoingClip.clipId} / ${incomingClip.clipId})'
          : 'Crossfade ${safeFade.toStringAsFixed(2)} beats (${shape.label})',
    );
    syncStoreSlicesFromCurrentState();
  }
}
