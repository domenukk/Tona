import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

import '../bridge/tona_studio_controller_live_session_part.dart';
import '../models/studio_models.dart';
import '../protocol/studio_protocol.g.dart';
import '../store/studio_store.dart';
import 'view_model_types.dart';

export '../bridge/tona_studio_controller_live_session_part.dart';

class _OpenLiveSpan {
  const _OpenLiveSpan({
    required this.trackId,
    required this.sectionName,
    required this.startBeat,
  });

  final String trackId;
  final String sectionName;
  final double startBeat;
}

/// Focused ViewModel for Live Performance, Independent Session Clip Launching,
/// Quantized Launch Queueing, Session Recording, Section Morphing, and Multi-Pad Punch-In FX (`M39.7`).
class LiveViewModel extends ChangeNotifier {
  LiveViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
  });

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;

  bool _sessionMatrixMode = false;
  String _quantizeDivision = '1 Bar';
  final Map<int, String> _sceneFollowActions = <int, String>{};
  final Map<String, String> _cellFollowActions = <String, String>{};
  final Set<PunchInFxKind> _activePunchInPads = <PunchInFxKind>{};
  double _punchInIntensity = 0.85;

  final Map<String, LiveTrackSessionState> _trackSessionStates =
      <String, LiveTrackSessionState>{};
  bool _sessionRecordArmed = false;
  final Map<String, _OpenLiveSpan> _openSessionSpans =
      <String, _OpenLiveSpan>{};
  final List<LiveSessionRecordedSpan> _recordedSessionSpans =
      <LiveSessionRecordedSpan>[];

  Offset _xyMorphPadPosition = const Offset(0.5, 0.5);
  Offset _lastHeldXyMorphPosition = const Offset(0.5, 0.5);
  bool _xyMorphPadHeld = false;
  bool _xyMorphRecordArmed = false;

  bool get sessionMatrixMode => _sessionMatrixMode;
  String get quantizeDivision => _quantizeDivision;
  Map<int, String> get sceneFollowActions =>
      Map<int, String>.unmodifiable(_sceneFollowActions);
  Map<String, String> get cellFollowActions =>
      Map<String, String>.unmodifiable(_cellFollowActions);

  void hydrateCellFollowActions(Map<Object?, Object?> rawMap) {
    _cellFollowActions.clear();
    for (final e in rawMap.entries) {
      final k = e.key?.toString().trim().toLowerCase() ?? '';
      final v = e.value?.toString().trim() ?? '';
      if (k.isNotEmpty && v.isNotEmpty) {
        _cellFollowActions[k] = v;
      }
    }
  }

  void setCellFollowAction(
    int sceneIndex,
    String trackId,
    String actionLabel, {
    String? sectionName,
    int repeats = 1,
  }) {
    final cleanTrack = trackId.trim();
    if (cleanTrack.isEmpty) return;
    final cleanAction = actionLabel.trim();
    _cellFollowActions['$sceneIndex:${cleanTrack.toLowerCase()}'] = cleanAction;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_cell_follow_action',
      'scene_index': sceneIndex,
      if (sectionName != null && sectionName.trim().isNotEmpty)
        'section_name': sectionName.trim().replaceFirst('#', ''),
      'track_id': cleanTrack,
      'action': cleanAction,
      'repeats': repeats < 1 ? 1 : repeats,
    });
    notifyListeners();
  }

  Map<String, LiveTrackSessionState> get trackSessionStates =>
      Map<String, LiveTrackSessionState>.unmodifiable(_trackSessionStates);
  bool get hasSessionOverrides => _trackSessionStates.values.any(
    (LiveTrackSessionState s) => s.isOverridden,
  );
  bool get sessionRecordArmed => _sessionRecordArmed;
  List<LiveSessionRecordedSpan> get recordedSessionSpans =>
      List<LiveSessionRecordedSpan>.unmodifiable(_recordedSessionSpans);

  LiveTrackSessionState trackSessionState(String trackId) {
    final key = trackId.trim().toLowerCase();
    return _trackSessionStates[key] ?? LiveTrackSessionState.arrangement;
  }

  double get beatsPerBar => _beatsPerBar;

  double get _beatsPerBar {
    final ts = store.transportSlice;
    if (ts != null &&
        ts.timeSignatureNumerator > 0 &&
        ts.timeSignatureDenominator > 0) {
      return ts.timeSignatureNumerator * (4.0 / ts.timeSignatureDenominator);
    }
    return 4.0;
  }

  /// Active launch quantization duration in beats (`0.0` for immediate).
  double get quantizeBeats =>
      _parseQuantizeBeats(_quantizeDivision, _beatsPerBar);

  static double _parseQuantizeBeats(String division, double bpb) {
    final lower = division.trim().toLowerCase();
    return switch (lower) {
      '0' || 'none' || 'immediate' || '0beats' || '0.beats' => 0.0,
      '1/16' => 0.25,
      '1/8' => 0.5,
      '1/4' || '1beat' || '1.beat' || '1 beat' => 1.0,
      '1/2' || '2beats' || '2.beats' || '2 beats' => 2.0,
      '1 bar' || '1.bar' || '1bar' => 1.0 * bpb,
      '2 bars' || '2.bars' || '2bars' => 2.0 * bpb,
      '4 bars' || '4.bars' || '4bars' => 4.0 * bpb,
      _ => bpb,
    };
  }

  double _nextQuantizedBeat(double currentBeat) {
    final q = quantizeBeats;
    final beat = currentBeat < 0.0 ? 0.0 : currentBeat;
    if (q <= 1.0e-6) return beat;
    final rem = beat % q;
    if (rem <= 1.0e-6 || (q - rem) <= 1.0e-6) return beat;
    return beat + (q - rem);
  }

  void setQuantizeDivision(String division) {
    final trimmed = division.trim();
    if (trimmed.isEmpty) return;
    _quantizeDivision = trimmed;
    final lower = trimmed.toLowerCase();
    final token = switch (lower) {
      '0' || 'none' || 'immediate' || '0beats' || '0.beats' => '0beats',
      '1/16' => '1/16',
      '1/8' => '1/8',
      '1/4' || '1beat' || '1.beat' || '1 beat' => '1/4',
      '1/2' || '2beats' || '2.beats' || '2 beats' => '1/2',
      '1 bar' || '1.bar' || '1bar' => '1bar',
      '2 bars' || '2.bars' || '2bars' => '2bars',
      '4 bars' || '4.bars' || '4bars' => '4bars',
      _ => trimmed,
    };
    final beats = _parseQuantizeBeats(trimmed, _beatsPerBar);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_quantized_launch',
      'quantization': token,
      'quantize_beats': beats,
      'enabled': beats > 0.0,
    });
    notifyListeners();
  }

  void syncSceneFollowActionLocally(int sceneIndex, String actionLabel) {
    _sceneFollowActions[sceneIndex] = actionLabel;
    notifyListeners();
  }

  Set<PunchInFxKind> get activePunchInPads =>
      Set<PunchInFxKind>.unmodifiable(_activePunchInPads);
  double get punchInIntensity => _punchInIntensity;

  Offset get xyMorphPadPosition => _xyMorphPadPosition;
  Offset get lastHeldXyMorphPosition => _lastHeldXyMorphPosition;
  bool get xyMorphPadHeld => _xyMorphPadHeld;
  bool get xyMorphRecordArmed => _xyMorphRecordArmed;

  void toggleArrangementSessionMode() {
    _sessionMatrixMode = !_sessionMatrixMode;
    notifyListeners();
  }

  void reorderSections({required int fromIdx, required int toIdx}) {
    dispatchCommand(<String, dynamic>{
      'cmd': 'reorder_sections',
      'from_idx': fromIdx,
      'to_idx': toIdx,
    });
    notifyListeners();
  }

  void resizeSection({
    required int sectionIdx,
    double? newLengthBars,
    double? newDurationBeats,
  }) {
    final bpb = _beatsPerBar;
    final beats = newDurationBeats ?? ((newLengthBars ?? 4.0) * bpb);
    final bars = newLengthBars ?? (beats / bpb);
    dispatchCommand(<String, dynamic>{
      'cmd': 'resize_section',
      'section_idx': sectionIdx,
      'new_duration_beats': beats,
      'new_length_bars': bars,
    });
    notifyListeners();
  }

  void duplicateSection({required int sectionIdx, required String newName}) {
    dispatchCommand(<String, dynamic>{
      'cmd': 'duplicate_section',
      'section_idx': sectionIdx,
      'new_name': newName,
    });
    notifyListeners();
  }

  void jumpToSection(String sectionName, {double quantizedBeats = 0.0}) {
    dispatchCommand(<String, dynamic>{
      'cmd': 'jump_to_section',
      'section_name': sectionName,
      'quantized_beats': quantizedBeats,
    });
    notifyListeners();
  }

  void morphToSection(
    String sectionName, {
    double morphBars = 4.0,
    double quantizedBeats = 4.0,
  }) {
    final clean = sectionName.trim().replaceFirst('#', '');
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'morph_to_section',
      'section_name': clean,
      'morph_bars': morphBars,
      'quantized_beats': quantizedBeats,
    });
    notifyListeners();
  }

  void setSceneFollowAction(
    int sceneIndex,
    String actionLabel, {
    String? sectionName,
    int repeats = 1,
  }) {
    final cleanAction = actionLabel.trim();
    _sceneFollowActions[sceneIndex] = cleanAction;
    dispatchIntent(
      StudioIntentSetSceneFollowAction(
        sceneIndex: sceneIndex,
        action: cleanAction,
        durationBeats: Beat(4.0 * _beatsPerBar),
      ),
    );
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_follow_action',
      'scene_index': sceneIndex,
      if (sectionName != null && sectionName.trim().isNotEmpty)
        'section_name': sectionName.trim().replaceFirst('#', ''),
      'action': cleanAction,
      'repeats': repeats < 1 ? 1 : repeats,
      'duration_beats': 4.0 * _beatsPerBar,
    });
    notifyListeners();
  }

  void launchScene(
    int sceneIndex, {
    String? sectionName,
    Iterable<String> trackIds = const <String>[],
    double currentBeat = 0.0,
    bool now = false,
  }) {
    final cleanSec = (sectionName ?? 'scene_$sceneIndex').trim().replaceFirst(
      '#',
      '',
    );
    final targetBeat = now ? currentBeat : _nextQuantizedBeat(currentBeat);
    final isQueued = !now && targetBeat > currentBeat + 1.0e-6;
    for (final rawId in trackIds) {
      final tid = rawId.trim();
      if (tid.isEmpty) continue;
      final key = tid.toLowerCase();
      if (isQueued) {
        final prev =
            _trackSessionStates[key] ?? LiveTrackSessionState.arrangement;
        _trackSessionStates[key] =
            prev.mode == LiveTrackSlotMode.playingClip
                ? prev.copyWith(
                  queuedSceneIndex: sceneIndex,
                  queuedSectionName: cleanSec,
                  queuedLaunchBeat: targetBeat,
                )
                : LiveTrackSessionState(
                  mode: LiveTrackSlotMode.queuedClip,
                  queuedSceneIndex: sceneIndex,
                  queuedSectionName: cleanSec,
                  queuedLaunchBeat: targetBeat,
                );
      } else {
        _trackSessionStates[key] = LiveTrackSessionState(
          mode: LiveTrackSlotMode.playingClip,
          activeSceneIndex: sceneIndex,
          activeSectionName: cleanSec,
        );
      }
      if (_sessionRecordArmed) {
        _recordTrackLaunchSpan(tid, cleanSec, targetBeat);
      }
    }
    dispatchIntent(StudioIntentLaunchScene(sceneIndex: sceneIndex));
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'launch_scene',
      'scene_index': sceneIndex,
      'section_name': cleanSec,
      'now': now,
    });
    notifyListeners();
  }

  TrackId _resolveTrackId(String trackId) {
    final trimmed = trackId.trim();
    if (trimmed.isEmpty) return const TrackId(0);
    final direct = int.tryParse(trimmed);
    if (direct != null) return TrackId(direct);
    final tracks = store.tracksMixerSlice?.tracks;
    if (tracks != null) {
      final matched = tracks.where((t) => t.name == trimmed).firstOrNull;
      if (matched != null) return matched.id;
      final idx = tracks.indexWhere(
        (t) => t.name.toLowerCase() == trimmed.toLowerCase(),
      );
      if (idx >= 0) return TrackId(idx + 1);
    }
    return const TrackId(1);
  }

  void launchClipSlot(
    String trackId,
    int slotIndex, {
    String? sectionName,
    double currentBeat = 0.0,
    bool now = false,
  }) {
    final cleanTrack = trackId.trim();
    final key = cleanTrack.toLowerCase();
    final cleanSec = (sectionName ?? 'scene_$slotIndex').trim().replaceFirst(
      '#',
      '',
    );
    final targetBeat = now ? currentBeat : _nextQuantizedBeat(currentBeat);
    final isQueued = !now && targetBeat > currentBeat + 1.0e-6;
    if (cleanTrack.isNotEmpty) {
      if (isQueued) {
        final prev =
            _trackSessionStates[key] ?? LiveTrackSessionState.arrangement;
        _trackSessionStates[key] =
            prev.mode == LiveTrackSlotMode.playingClip
                ? prev.copyWith(
                  queuedSceneIndex: slotIndex,
                  queuedSectionName: cleanSec,
                  queuedLaunchBeat: targetBeat,
                )
                : LiveTrackSessionState(
                  mode: LiveTrackSlotMode.queuedClip,
                  queuedSceneIndex: slotIndex,
                  queuedSectionName: cleanSec,
                  queuedLaunchBeat: targetBeat,
                );
      } else {
        _trackSessionStates[key] = LiveTrackSessionState(
          mode: LiveTrackSlotMode.playingClip,
          activeSceneIndex: slotIndex,
          activeSectionName: cleanSec,
        );
      }
      if (_sessionRecordArmed) {
        _recordTrackLaunchSpan(cleanTrack, cleanSec, targetBeat);
      }
    }
    dispatchIntent(
      StudioIntentLaunchClipSlot(
        trackId: _resolveTrackId(cleanTrack),
        slotIndex: slotIndex,
      ),
    );
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'launch_clip_slot',
      'track_id': cleanTrack,
      'slot_index': slotIndex,
      'section_name': cleanSec,
      'now': now,
    });
    notifyListeners();
  }

  /// Advances any queued per-track clip launches whose `queuedLaunchBeat <= currentBeat`.
  void advanceQueuedLaunches(double currentBeat) {
    bool changed = false;
    final keys = _trackSessionStates.keys.toList(growable: false);
    for (final key in keys) {
      final st = _trackSessionStates[key]!;
      final qIdx = st.queuedSceneIndex;
      final qBeat = st.queuedLaunchBeat;
      if (qIdx != null && qBeat != null && currentBeat >= qBeat - 1.0e-4) {
        _trackSessionStates[key] = LiveTrackSessionState(
          mode: LiveTrackSlotMode.playingClip,
          activeSceneIndex: qIdx,
          activeSectionName: st.queuedSectionName,
        );
        changed = true;
      }
    }
    if (changed) notifyListeners();
  }

  void stopClipTrack(
    String trackId, {
    double currentBeat = 0.0,
    bool now = false,
  }) {
    final cleanTrack = trackId.trim();
    final key = cleanTrack.toLowerCase();
    if (cleanTrack.isNotEmpty) {
      _trackSessionStates[key] = const LiveTrackSessionState(
        mode: LiveTrackSlotMode.stopped,
      );
      if (_sessionRecordArmed) {
        _closeOpenSpanForTrack(key, currentBeat);
      }
    }
    dispatchIntent(
      StudioIntentStopClipTrack(trackId: _resolveTrackId(cleanTrack)),
    );
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'stop_clip_track',
      'track_id': cleanTrack,
      'now': now,
    });
    notifyListeners();
  }

  /// Returns all session-overridden tracks cleanly to following the `song { }` arrangement.
  void backToArrangement({double currentBeat = 0.0, bool now = true}) {
    _trackSessionStates.clear();
    if (_sessionRecordArmed) {
      _closeAllOpenSpans(currentBeat);
    }
    dispatchIntent(const StudioIntentReturnToArrangement(trackId: null));
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'back_to_arrangement',
      'now': now,
    });
    notifyListeners();
  }

  /// Arms or disarms Session-to-Arrangement recording (`SPEC.md` §16.3).
  void setSessionRecordArmed(bool armed, {double currentBeat = 0.0}) {
    if (armed == _sessionRecordArmed) return;
    if (armed) {
      _sessionRecordArmed = true;
      _openSessionSpans.clear();
      _recordedSessionSpans.clear();
      for (final entry in _trackSessionStates.entries) {
        final st = entry.value;
        if (st.mode == LiveTrackSlotMode.playingClip &&
            st.activeSectionName != null &&
            st.activeSectionName!.isNotEmpty) {
          _openSessionSpans[entry.key] = _OpenLiveSpan(
            trackId: entry.key,
            sectionName: st.activeSectionName!,
            startBeat: currentBeat < 0.0 ? 0.0 : currentBeat,
          );
        }
      }
    } else {
      _closeAllOpenSpans(currentBeat);
      _sessionRecordArmed = false;
    }
    notifyListeners();
  }

  /// Stops Session-to-Arrangement recording at [endBeat] and returns all captured spans.
  List<LiveSessionRecordedSpan> stopSessionRecordingAndCollectSpans({
    required double endBeat,
    double? loopLengthBeats,
  }) {
    _closeAllOpenSpans(endBeat, loopLengthBeats: loopLengthBeats);
    _sessionRecordArmed = false;
    final snapshot = List<LiveSessionRecordedSpan>.unmodifiable(
      _recordedSessionSpans,
    );
    notifyListeners();
    return snapshot;
  }

  void _recordTrackLaunchSpan(
    String trackId,
    String sectionName,
    double startBeat,
  ) {
    final key = trackId.trim().toLowerCase();
    _closeOpenSpanForTrack(key, startBeat);
    _openSessionSpans[key] = _OpenLiveSpan(
      trackId: trackId.trim(),
      sectionName: sectionName.trim().replaceFirst('#', ''),
      startBeat: startBeat < 0.0 ? 0.0 : startBeat,
    );
  }

  void _closeOpenSpanForTrack(
    String lowerTrackKey,
    double endBeat, {
    double? loopLengthBeats,
  }) {
    final open = _openSessionSpans.remove(lowerTrackKey);
    if (open == null) return;
    double rawDur = endBeat - open.startBeat;
    final effectiveLoop = loopLengthBeats ?? 0.0;
    if (rawDur <= 1.0e-6 && effectiveLoop > open.startBeat + 1.0e-6) {
      rawDur = (effectiveLoop - open.startBeat) + endBeat;
    }
    final dur = rawDur < 0.25 ? 0.25 : rawDur;
    _recordedSessionSpans.add(
      LiveSessionRecordedSpan(
        trackId: open.trackId,
        sectionName: open.sectionName,
        startBeat: open.startBeat,
        durationBeats: dur,
      ),
    );
  }

  void _closeAllOpenSpans(double endBeat, {double? loopLengthBeats}) {
    final keys = _openSessionSpans.keys.toList(growable: false);
    for (final key in keys) {
      _closeOpenSpanForTrack(key, endBeat, loopLengthBeats: loopLengthBeats);
    }
    _recordedSessionSpans.sort((a, b) {
      final c = a.startBeat.compareTo(b.startBeat);
      return c != 0 ? c : a.trackId.compareTo(b.trackId);
    });
  }

  void triggerPunchInFx(
    PunchInFxKind fx, {
    bool momentary = false,
    bool? active,
    double intensity = 0.85,
  }) {
    _punchInIntensity = intensity.clamp(0.05, 1.0);
    final isNowActive =
        active ?? (momentary ? true : !_activePunchInPads.contains(fx));
    if (isNowActive) {
      _activePunchInPads.add(fx);
    } else {
      _activePunchInPads.remove(fx);
    }
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_punch_in_pad',
      'fx_slug': fx.wireValue,
      'active': isNowActive,
      'intensity': _punchInIntensity,
    });
    dispatchCommand(<String, dynamic>{
      'cmd': 'trigger_punch_in_fx',
      'fx': fx.wireValue,
      'active': isNowActive,
      'intensity': _punchInIntensity,
    });
    notifyListeners();
  }

  void bakePunchInFx(
    PunchInFxKind fx, {
    String? targetId,
    int? sectionIdx,
    double? liveBeat,
    double durationBeats = 2.0,
  }) {
    final resolvedBeat = (liveBeat ?? 0.0) < 0.0 ? 0.0 : (liveBeat ?? 0.0);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'bake_punch_in_fx_at_beat',
      'target_id': targetId ?? 'master',
      'fx_slug': fx.wireValue,
      'live_beat': resolvedBeat,
      'duration_beats': durationBeats,
      'intensity': _punchInIntensity,
      if (sectionIdx != null) 'section_idx': sectionIdx,
    });
    notifyListeners();
  }

  void setPunchInIntensity(double value) {
    _punchInIntensity = value.clamp(0.05, 1.0);
    notifyListeners();
  }

  void setXyMorphRecordArmed(bool armed) {
    _xyMorphRecordArmed = armed;
    notifyListeners();
  }

  void clearActivePunchInFx() {
    final activeSnapshot = _activePunchInPads.toList();
    _activePunchInPads.clear();
    for (final fx in activeSnapshot) {
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_punch_in_pad',
        'fx_slug': fx.wireValue,
        'active': false,
        'intensity': _punchInIntensity,
      });
      dispatchCommand(<String, dynamic>{
        'cmd': 'trigger_punch_in_fx',
        'fx': fx.wireValue,
        'active': false,
        'intensity': _punchInIntensity,
      });
    }
    notifyListeners();
  }

  void togglePunchInPad(PunchInFxKind fx) {
    triggerPunchInFx(
      fx,
      active: !_activePunchInPads.contains(fx),
      intensity: _punchInIntensity,
    );
  }

  void armXyMorphRecording() {
    _xyMorphRecordArmed = true;
    notifyListeners();
  }

  void disarmXyMorphRecording() {
    _xyMorphRecordArmed = false;
    notifyListeners();
  }

  void updateXyMorphPosition(Offset pos) {
    updateXyMorphPadPosition(pos, isHeld: true);
  }

  void updateXyMorphPadPosition(Offset pos, {bool isHeld = true}) {
    _xyMorphPadPosition = Offset(
      pos.dx.clamp(0.0, 1.0),
      pos.dy.clamp(0.0, 1.0),
    );
    _xyMorphPadHeld = isHeld;
    if (isHeld) {
      _lastHeldXyMorphPosition = _xyMorphPadPosition;
    }
    notifyListeners();
  }

  void releaseXyMorphPad() {
    _xyMorphPadHeld = false;
    _xyMorphPadPosition = const Offset(0.5, 0.5);
    notifyListeners();
  }
}
