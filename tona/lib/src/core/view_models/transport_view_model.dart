import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../protocol/studio_protocol.g.dart';
import '../store/studio_store.dart';
import 'view_model_types.dart';

/// Focused ViewModel for Studio Transport, Timing, Playback, and Link Sync (`Track MC.6`).
class TransportViewModel extends ChangeNotifier {
  TransportViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
    bool initialIsPlaying = true,
  }) : _isPlaying = initialIsPlaying;

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;

  bool _isPlaying;
  double _bpm = 128.0;
  bool _hasLiveBpmOverride = false;
  SliceVersion? _liveBpmSliceVersion;
  double _playheadBeat = 0.0;
  SliceVersion? _livePlayheadSliceVersion;
  final ValueNotifier<double> playheadBeatNotifier = ValueNotifier<double>(0.0);
  String _timeSignature = '4/4';
  int _timeSigNumerator = 4;
  int _timeSigDenominator = 4;
  bool _loopEnabled = false;
  double _loopStartBeat = 0.0;
  double _loopEndBeat = 16.0;

  // Link & Cue routing state
  bool _isLinkEnabled = true;
  int _linkPeerCount = 0;
  double _linkAvgRttMs = 0.0;
  double? _remoteSyncedBpm;
  double? _lastScriptBpm;
  SyncParticipationMode _syncParticipationMode =
      SyncParticipationMode.globalLockstep;
  double _masterLockstepBeat = 0.0;
  double _cueSoloBeat = 0.0;
  bool _agentAuditionCueActive = false;

  bool get isPlaying => store.transportSlice?.isPlaying ?? _isPlaying;
  double get bpm {
    final synced = _remoteSyncedBpm;
    if (synced != null) return synced;
    final slice = store.transportSlice;
    if (slice == null) return _bpm;
    if (_hasLiveBpmOverride && slice.sliceVersion == _liveBpmSliceVersion) {
      return _bpm;
    }
    return slice.bpm;
  }

  double get playheadBeat {
    final slice = store.transportSlice;
    if (slice == null) return _playheadBeat;
    if (_livePlayheadSliceVersion == slice.sliceVersion) {
      return _playheadBeat;
    }
    return slice.playhead.value;
  }

  String get timeSignature {
    final slice = store.transportSlice;
    if (slice != null &&
        slice.timeSignatureNumerator > 0 &&
        slice.timeSignatureDenominator > 0) {
      return '${slice.timeSignatureNumerator}/${slice.timeSignatureDenominator}';
    }
    return _timeSignature;
  }

  bool get loopEnabled => store.transportSlice?.loopEnabled ?? _loopEnabled;
  double get loopStartBeat =>
      store.transportSlice?.loopStart.value ?? _loopStartBeat;
  double get loopEndBeat => store.transportSlice?.loopEnd.value ?? _loopEndBeat;

  bool get isLinkEnabled => _isLinkEnabled;
  int get linkPeerCount => _linkPeerCount;
  double get linkAvgRttMs => _linkAvgRttMs;
  SyncParticipationMode get syncParticipationMode => _syncParticipationMode;
  double get masterLockstepBeat => _masterLockstepBeat;
  double get cueSoloBeat => _cueSoloBeat;
  bool get agentAuditionCueActive => _agentAuditionCueActive;
  bool get cueBusEnabled =>
      _syncParticipationMode == SyncParticipationMode.freeCueSolo ||
      _agentAuditionCueActive;
  String get cueOutputBusLabel => cueBusEnabled ? 'Outputs 3/4' : 'Outputs 1/2';

  final List<int> _tapTempoTimestampsMs = <int>[];
  static const int _tapTempoResetGapMs = 2200;
  static const int _tapTempoMaxSamples = 5;

  double wrapBeatIfLooping(double beat) {
    final safeBeat = math.max(0.0, beat);
    if (!loopEnabled) return safeBeat;
    final end = loopEndBeat;
    final start = math.max(0.0, loopStartBeat);
    final span = end - start;
    if (span <= 0.0) return safeBeat;
    if (safeBeat >= end) {
      return start + ((safeBeat - start) % span);
    }
    return safeBeat;
  }

  /// Computes and applies tempo from consecutive tap timestamps (rolling median, 20..300 BPM).
  double? tapTempo({int? nowEpochMs}) {
    final now = nowEpochMs ?? DateTime.now().millisecondsSinceEpoch;
    if (_tapTempoTimestampsMs.isNotEmpty &&
        now - _tapTempoTimestampsMs.last > _tapTempoResetGapMs) {
      _tapTempoTimestampsMs.clear();
    }
    _tapTempoTimestampsMs.add(now);
    if (_tapTempoTimestampsMs.length > _tapTempoMaxSamples) {
      _tapTempoTimestampsMs.removeAt(0);
    }
    if (_tapTempoTimestampsMs.length < 2) return null;
    final intervals = <int>[
      for (int i = 1; i < _tapTempoTimestampsMs.length; i++)
        _tapTempoTimestampsMs[i] - _tapTempoTimestampsMs[i - 1],
    ]..sort();
    final mid = intervals.length ~/ 2;
    final medianMs =
        intervals.length.isOdd
            ? intervals[mid].toDouble()
            : (intervals[mid - 1] + intervals[mid]) * 0.5;
    if (medianMs <= 0.0) return null;
    final rawBpm = (60000.0 / medianMs).clamp(20.0, 300.0);
    final roundedBpm = (rawBpm * 2.0).round() / 2.0;
    setBpm(roundedBpm);
    return roundedBpm;
  }

  void _updateParsedTimeSig(String sig) {
    final prevNum = _timeSigNumerator;
    final prevDen = _timeSigDenominator;
    final sliceNum = store.transportSlice?.timeSignatureNumerator;
    final sliceDen = store.transportSlice?.timeSignatureDenominator;
    final curStart = loopStartBeat;
    final curEnd = loopEndBeat;
    _timeSignature = sig;
    final parts = sig.split('/');
    if (parts.isNotEmpty) {
      _timeSigNumerator = int.tryParse(parts[0].trim()) ?? _timeSigNumerator;
    }
    if (parts.length > 1) {
      _timeSigDenominator =
          int.tryParse(parts[1].trim()) ?? _timeSigDenominator;
    }
    final useSlice =
        (prevNum == _timeSigNumerator && prevDen == _timeSigDenominator) &&
        sliceNum != null &&
        sliceDen != null &&
        (sliceNum != _timeSigNumerator || sliceDen != _timeSigDenominator);
    final effOldNum = (useSlice ? sliceNum : prevNum).clamp(1, 32);
    final effOldDen = (useSlice ? sliceDen : prevDen).clamp(1, 32);
    final oldBpb = (effOldNum * (4.0 / effOldDen)).clamp(0.5, 32.0);
    final newBpb = (_timeSigNumerator.clamp(1, 32) *
            (4.0 / _timeSigDenominator.clamp(1, 32)))
        .clamp(0.5, 32.0);
    if ((oldBpb - newBpb).abs() > 1e-6) {
      _loopStartBeat = (curStart / oldBpb) * newBpb;
      _loopEndBeat = (curEnd / oldBpb) * newBpb;
    } else {
      _loopStartBeat = curStart;
      _loopEndBeat = curEnd;
    }
  }

  void _syncTransportSlice() {
    _timeSignature = '$_timeSigNumerator/$_timeSigDenominator';
    playheadBeatNotifier.value = _playheadBeat;
    final current = store.transportSlice;
    if (current != null) {
      final nextVersion = SliceVersion(current.sliceVersion.value + 1);
      store.transportSliceNotifier.value = TransportSlice(
        sliceVersion: nextVersion,
        bpm: _bpm,
        timeSignatureNumerator: _timeSigNumerator,
        timeSignatureDenominator: _timeSigDenominator,
        loopStart: Beat(_loopStartBeat),
        loopEnd: Beat(_loopEndBeat),
        loopEnabled: _loopEnabled,
        playhead: Beat(_playheadBeat),
        isPlaying: _isPlaying,
      );
      if (_hasLiveBpmOverride) {
        _liveBpmSliceVersion = nextVersion;
      }
    }
  }

  void setPlaying(bool playing) {
    final savedBeat = wrapBeatIfLooping(playheadBeat);
    _isPlaying = playing;
    _syncTransportSlice();
    dispatchCommand(_buildTransportSyncCommand(savedBeat, isPlaying: playing));
    _playheadBeat = savedBeat;
    _isPlaying = playing;
    _syncTransportSlice();
    notifyListeners();
  }

  void play() => setPlaying(true);
  void pause() => setPlaying(false);
  void togglePlayback() => setPlaying(!isPlaying);

  /// Builds the `seek_to_beat_warm` command that syncs the Rust `StudioCore` transport.
  ///
  /// The browser main thread already drives the `AudioWorklet` directly through
  /// `WebAudioDriver.seekToBeat` / `setPlaying`, so the studio worker must only update its
  /// core state (`forward_to_audio_worklet: false`). Forwarding a second seek from the worker
  /// raced the main-thread seek and restarted playback from a stale beat.
  static Map<String, dynamic> _buildTransportSyncCommand(
    double beat, {
    required bool isPlaying,
  }) => <String, dynamic>{
    'cmd': _seekToBeatWarmCommand,
    'beat': beat,
    'target_beat': beat,
    'tail_beats': _transportSyncTailBeats,
    'is_playing': isPlaying,
    'forward_to_audio_worklet': false,
  };

  static const String _seekToBeatWarmCommand = 'seek_to_beat_warm';
  static const double _transportSyncTailBeats = 4.0;

  void syncPlayingStateFromTelemetry(bool playing) {
    if (_isPlaying == playing &&
        (store.transportSlice == null ||
            store.transportSlice!.isPlaying == playing)) {
      return;
    }
    _isPlaying = playing;
    _syncTransportSlice();
    notifyListeners();
  }

  void stop() {
    setPlaying(false);
    seekToBeat(0.0);
  }

  void seekToBeat(double targetBeat, {bool wrapToLoop = true}) {
    if (_syncParticipationMode == SyncParticipationMode.freeCueSolo) {
      seekCueSolo(targetBeat < 0.0 ? 0.0 : targetBeat);
      return;
    }
    final nonNeg = targetBeat < 0.0 ? 0.0 : targetBeat;
    final clamped = wrapToLoop ? wrapBeatIfLooping(nonNeg) : nonNeg;
    _playheadBeat = clamped;
    playheadBeatNotifier.value = clamped;
    _masterLockstepBeat = clamped;
    _cueSoloBeat = clamped;
    _syncTransportSlice();
    _livePlayheadSliceVersion = store.transportSlice?.sliceVersion;
    dispatchCommand(_buildTransportSyncCommand(clamped, isPlaying: isPlaying));
    _playheadBeat = clamped;
    playheadBeatNotifier.value = clamped;
    _masterLockstepBeat = clamped;
    _cueSoloBeat = clamped;
    _syncTransportSlice();
    _livePlayheadSliceVersion = store.transportSlice?.sliceVersion;
    notifyListeners();
  }

  void setBpmLive(double newBpm) {
    _remoteSyncedBpm = null;
    _bpm = newBpm.clamp(20.0, 300.0);
    _hasLiveBpmOverride = true;
    _liveBpmSliceVersion = store.transportSlice?.sliceVersion;
    // Do NOT call _syncTransportSlice(), dispatchIntent, or notifyListeners() during live drag!
  }

  void setBpm(double newBpm) {
    final clamped = newBpm.clamp(20.0, 300.0);
    _remoteSyncedBpm = null;
    _hasLiveBpmOverride = false;
    _bpm = clamped;
    _syncTransportSlice();
    dispatchIntent(StudioIntentSetTempoBpm(bpm: clamped));
    notifyListeners();
  }

  void syncBpmFromRemoteKeyframe(double newBpm) {
    if (!newBpm.isFinite || newBpm < 20.0 || newBpm > 300.0) return;
    final clamped = newBpm.clamp(20.0, 300.0);
    _remoteSyncedBpm = clamped;
    _hasLiveBpmOverride = false;
    _bpm = clamped;
    _syncTransportSlice();
    notifyListeners();
  }

  void syncBpmFromScript(double newBpm) {
    if (!newBpm.isFinite || newBpm < 20.0 || newBpm > 300.0) return;
    final clamped = newBpm.clamp(20.0, 300.0);
    final prevScript = _lastScriptBpm;
    _lastScriptBpm = clamped;
    if (_remoteSyncedBpm != null &&
        prevScript != null &&
        (clamped - prevScript).abs() <= 0.001) {
      return;
    }
    _remoteSyncedBpm = null;
    _hasLiveBpmOverride = false;
    _bpm = clamped;
    _syncTransportSlice();
    notifyListeners();
  }

  void setTimeSignature(String sig, {bool emitIntent = true}) {
    _updateParsedTimeSig(sig);
    _syncTransportSlice();
    if (emitIntent) {
      dispatchIntent(
        StudioIntentSetTimeSignature(
          numerator: _timeSigNumerator,
          denominator: _timeSigDenominator,
        ),
      );
    }
    notifyListeners();
  }

  void syncTimeSignatureFromScript(String sig) {
    _updateParsedTimeSig(sig);
    _syncTransportSlice();
    notifyListeners();
  }

  void toggleLoop() {
    _loopEnabled = !_loopEnabled;
    _syncTransportSlice();
    if (_loopEnabled) {
      _playheadBeat = wrapBeatIfLooping(_playheadBeat);
      _syncTransportSlice();
    }
    dispatchIntent(const StudioIntentToggleLoop());
    notifyListeners();
  }

  void setLoopEnabledLive(bool enabled) {
    _loopEnabled = enabled;
    _syncTransportSlice();
    if (_loopEnabled) {
      _playheadBeat = wrapBeatIfLooping(_playheadBeat);
      _syncTransportSlice();
    }
    notifyListeners();
  }

  void setLoopRegionLive(double start, double length, {bool? enabled}) {
    final clampedStart = math.max(0.0, start);
    final clampedLen = math.max(0.25, length);
    _loopStartBeat = clampedStart;
    _loopEndBeat = clampedStart + clampedLen;
    if (enabled != null) {
      _loopEnabled = enabled;
    }
    _syncTransportSlice();
    if (_loopEnabled) {
      _playheadBeat = wrapBeatIfLooping(_playheadBeat);
      _syncTransportSlice();
    }
    notifyListeners();
  }

  void setLoopRegion(double start, double length, {bool? enableLoop}) {
    final clampedStart = math.max(0.0, start);
    final clampedLen = math.max(1.0, length);
    _loopStartBeat = clampedStart;
    _loopEndBeat = clampedStart + clampedLen;
    if (enableLoop != null) {
      _loopEnabled = enableLoop;
    }
    _syncTransportSlice();
    if (_loopEnabled) {
      _playheadBeat = wrapBeatIfLooping(_playheadBeat);
      _syncTransportSlice();
    }
    dispatchIntent(
      StudioIntentSetLoopRegion(
        start: Beat(_loopStartBeat),
        end: Beat(_loopEndBeat),
      ),
    );
    notifyListeners();
  }

  void syncLoopFromScript({
    required double startBeat,
    required double endBeat,
    required bool enabled,
  }) {
    if (endBeat <= startBeat) return;
    _loopStartBeat = math.max(0.0, startBeat);
    _loopEndBeat = endBeat;
    _loopEnabled = enabled;
    _syncTransportSlice();
    if (_loopEnabled) {
      _playheadBeat = wrapBeatIfLooping(_playheadBeat);
      _syncTransportSlice();
    }
    notifyListeners();
  }

  void toggleLinkSync([bool? enabled]) {
    _isLinkEnabled = enabled ?? !_isLinkEnabled;
    if (!_isLinkEnabled) {
      _linkPeerCount = 0;
      _linkAvgRttMs = 0.0;
    }
    notifyListeners();
  }

  /// Hydrates LAN peer sync telemetry from native FFI `LinkStatus` or `GET`/`POST /api/sync/lan`.
  /// Returns `true` when any tracked field changed.
  bool applyLinkStatusJson(Map<String, dynamic> json) {
    final prevEnabled = _isLinkEnabled;
    final prevPeers = _linkPeerCount;
    final prevRtt = _linkAvgRttMs;
    final enabledVal = json['enabled'];
    if (enabledVal is bool) {
      _isLinkEnabled = enabledVal;
    }
    final peersVal = json['peer_count'];
    if (peersVal is num) {
      _linkPeerCount = math.max(0, peersVal.toInt());
    }
    final rttVal = json['avg_rtt_ms'];
    if (rttVal is num && rttVal.isFinite) {
      _linkAvgRttMs = math.max(0.0, rttVal.toDouble());
    }
    final changed =
        _isLinkEnabled != prevEnabled ||
        _linkPeerCount != prevPeers ||
        _linkAvgRttMs != prevRtt;
    if (changed) {
      notifyListeners();
    }
    return changed;
  }

  void setSyncParticipationMode(SyncParticipationMode mode) {
    _syncParticipationMode = mode;
    notifyListeners();
  }

  void seekCueSolo(double beat) {
    _cueSoloBeat = beat < 0.0 ? 0.0 : beat;
    notifyListeners();
  }

  void setAgentAuditionCueActive(bool active) {
    _agentAuditionCueActive = active;
    notifyListeners();
  }

  void updateTelemetryBeat(double beat) {
    final wrapped = wrapBeatIfLooping(beat);
    _playheadBeat = wrapped;
    _livePlayheadSliceVersion = store.transportSlice?.sliceVersion;
    playheadBeatNotifier.value = wrapped;
    if (_syncParticipationMode != SyncParticipationMode.freeCueSolo) {
      _masterLockstepBeat = wrapped;
    }
  }

  @override
  void dispose() {
    playheadBeatNotifier.dispose();
    super.dispose();
  }

  final List<({String noteName, double velocity, int timestampMs})>
  _capturedMidiEvents =
      <({String noteName, double velocity, int timestampMs})>[];
  List<({String noteName, double velocity, int timestampMs})>
  get capturedMidiEvents => _capturedMidiEvents;

  void recordAuditionNote(String noteName, double velocity) {
    _capturedMidiEvents.add((
      noteName: noteName,
      velocity: velocity.clamp(0.05, 1.0),
      timestampMs: DateTime.now().millisecondsSinceEpoch,
    ));
    if (_capturedMidiEvents.length > 512) _capturedMidiEvents.removeAt(0);
  }

  List<({String noteName, double velocity, int timestampMs})>
  drainCapturedMidiEvents() {
    final copy =
        List<({String noteName, double velocity, int timestampMs})>.from(
          _capturedMidiEvents,
        );
    _capturedMidiEvents.clear();
    return copy;
  }
}
