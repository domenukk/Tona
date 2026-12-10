import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../bridge/sample_waveform_decoder.dart';
import '../models/studio_models.dart';
import '../protocol/studio_protocol.g.dart';
import '../store/studio_store.dart';
import 'view_model_types.dart';

/// Active pointer editing tool inside the Piano Roll matrix (`M39.8`).
enum PianoRollToolMode {
  select('Select'),
  pencil('Pencil'),
  brush('Brush');

  const PianoRollToolMode(this.label);
  final String label;
}

/// Live and retroactive MIDI recording merge mode (`M39.8`).
enum MidiRecordMode {
  overdub('Overdub'),
  replace('Replace');

  const MidiRecordMode(this.label);
  final String label;
}

/// Timestamped MIDI note captured in the rolling 4-bar retroactive buffer (`M39.8`).
@immutable
class TimedRetroactiveMidiNote {
  const TimedRetroactiveMidiNote({
    required this.midi,
    required this.noteName,
    required this.startBeat,
    required this.durationBeats,
    required this.velocity,
    required this.startTimeMs,
    this.instrumentId,
  });

  final int midi;
  final String noteName;
  final double startBeat;
  final double durationBeats;
  final double velocity;
  final int startTimeMs;
  final String? instrumentId;

  TimedRetroactiveMidiNote copyWith({
    double? durationBeats,
    double? startBeat,
  }) => TimedRetroactiveMidiNote(
    midi: midi,
    noteName: noteName,
    startBeat: startBeat ?? this.startBeat,
    durationBeats: durationBeats ?? this.durationBeats,
    velocity: velocity,
    startTimeMs: startTimeMs,
    instrumentId: instrumentId,
  );
}

final class _PendingRetroactiveNote {
  const _PendingRetroactiveNote({
    required this.bufferIndex,
    required this.startBeat,
    required this.startTimeMs,
  });

  final int bufferIndex;
  final double startBeat;
  final int startTimeMs;
}

/// Focused ViewModel for Piano Roll, Drum Matrix, and Sampler Slicing (`Track MC.6`, `M39.8`).
class DetailEditorViewModel extends ChangeNotifier {
  DetailEditorViewModel({
    required this.store,
    required this.dispatchIntent,
    required this.dispatchStudioEvent,
    required this.dispatchCommand,
    List<SampleChopLens>? initialSampleChops,
  }) : _sampleChops = List<SampleChopLens>.from(
         initialSampleChops ?? const <SampleChopLens>[],
       );

  final StudioStore store;
  final IntentDispatcher dispatchIntent;
  final StudioEventDispatcher dispatchStudioEvent;
  final CommandDispatcher dispatchCommand;

  String _activePianoRollExpressionLane = 'Velocity';
  final Map<String, Map<int, double>> _pianoRollStepExpressionLocks =
      <String, Map<int, double>>{};

  PianoRollToolMode _pianoRollToolMode = PianoRollToolMode.pencil;
  String _pianoRollGridDivision = '1/16';
  int _selectedPianoRollStepIndex = 0;
  MidiRecordMode _midiRecordMode = MidiRecordMode.overdub;
  bool _midiRecordQuantizeEnabled = true;
  final List<TimedRetroactiveMidiNote> _timedRetroactiveNotes =
      <TimedRetroactiveMidiNote>[];
  final Map<int, _PendingRetroactiveNote> _pendingRetroactiveNotes =
      <int, _PendingRetroactiveNote>{};

  int _drumPatternBarPage = 0;
  int _drumPatternBarCount = 1;
  bool _drumRackPadsViewOpen = false;
  int _selectedDrumRackPadIndex = 0;
  double _drumPatternSwing = 0.0;
  String _drumGrooveTemplate = '#straight';

  List<SampleChopLens> _sampleChops;
  int _selectedSampleChopIndex = 0;
  final List<StudioSampleCatalogEntry> _uploadedSamples =
      <StudioSampleCatalogEntry>[];
  final Map<String, List<double>> _cachedSampleWaveformPeaks =
      <String, List<double>>{};
  final Map<String, List<double>> _cachedBucketedPeaks =
      <String, List<double>>{};
  final Set<String> _loadingSamplePeaks = <String>{};
  final Set<String> _failedSamplePeaks = <String>{};

  String get activePianoRollExpressionLane => _activePianoRollExpressionLane;
  PianoRollToolMode get pianoRollToolMode => _pianoRollToolMode;
  String get pianoRollGridDivision => _pianoRollGridDivision;
  int get selectedPianoRollStepIndex => _selectedPianoRollStepIndex;
  MidiRecordMode get midiRecordMode => _midiRecordMode;
  bool get midiRecordQuantizeEnabled => _midiRecordQuantizeEnabled;
  List<TimedRetroactiveMidiNote> get timedRetroactiveMidiNotes =>
      List<TimedRetroactiveMidiNote>.unmodifiable(_timedRetroactiveNotes);

  int get drumPatternBarPage => _drumPatternBarPage;
  int get drumPatternBarCount => _drumPatternBarCount;
  bool get drumRackPadsViewOpen => _drumRackPadsViewOpen;
  int get selectedDrumRackPadIndex => _selectedDrumRackPadIndex;
  double get drumPatternSwing => _drumPatternSwing;
  String get drumGrooveTemplate => _drumGrooveTemplate;

  void setPianoRollToolMode(PianoRollToolMode mode) {
    if (_pianoRollToolMode != mode) {
      _pianoRollToolMode = mode;
      notifyListeners();
    }
  }

  void setPianoRollGridDivision(String division) {
    final norm = division.trim().toUpperCase();
    if (norm.isNotEmpty && _pianoRollGridDivision != norm) {
      _pianoRollGridDivision = norm;
      notifyListeners();
    }
  }

  void selectPianoRollStep(int stepIndex) {
    final clamped = math.max(0, stepIndex);
    if (_selectedPianoRollStepIndex != clamped) {
      _selectedPianoRollStepIndex = clamped;
      notifyListeners();
    }
  }

  void setMidiRecordMode(MidiRecordMode mode) {
    if (_midiRecordMode != mode) {
      _midiRecordMode = mode;
      notifyListeners();
    }
  }

  void toggleMidiRecordMode() {
    _midiRecordMode =
        _midiRecordMode == MidiRecordMode.overdub
            ? MidiRecordMode.replace
            : MidiRecordMode.overdub;
    notifyListeners();
  }

  void setMidiRecordQuantizeEnabled(bool enabled) {
    if (_midiRecordQuantizeEnabled != enabled) {
      _midiRecordQuantizeEnabled = enabled;
      notifyListeners();
    }
  }

  void toggleMidiRecordQuantize() {
    _midiRecordQuantizeEnabled = !_midiRecordQuantizeEnabled;
    notifyListeners();
  }

  void recordTimedRetroactiveNoteOn({
    required int midi,
    required String noteName,
    required double startBeat,
    required double velocity,
    int? startTimeMs,
    String? instrumentId,
  }) {
    final nowMs = startTimeMs ?? DateTime.now().millisecondsSinceEpoch;
    final cleanBeat = math.max(0.0, startBeat);
    final entry = TimedRetroactiveMidiNote(
      midi: midi.clamp(0, 127),
      noteName: noteName,
      startBeat: cleanBeat,
      durationBeats: 0.25,
      velocity: velocity.clamp(0.01, 1.0),
      startTimeMs: nowMs,
      instrumentId: instrumentId,
    );
    _timedRetroactiveNotes.add(entry);
    final idx = _timedRetroactiveNotes.length - 1;
    _pendingRetroactiveNotes[midi] = _PendingRetroactiveNote(
      bufferIndex: idx,
      startBeat: cleanBeat,
      startTimeMs: nowMs,
    );
    // Keep a rolling 4-bar (16-beat) / max 128-note capture window
    const double maxWindowBeats = 16.0;
    while (_timedRetroactiveNotes.length > 128 ||
        (_timedRetroactiveNotes.length > 1 &&
            (cleanBeat - _timedRetroactiveNotes.first.startBeat) >
                maxWindowBeats)) {
      _timedRetroactiveNotes.removeAt(0);
      final shifted = <int, _PendingRetroactiveNote>{};
      for (final MapEntry<int, _PendingRetroactiveNote> e
          in _pendingRetroactiveNotes.entries) {
        if (e.value.bufferIndex > 0) {
          shifted[e.key] = _PendingRetroactiveNote(
            bufferIndex: e.value.bufferIndex - 1,
            startBeat: e.value.startBeat,
            startTimeMs: e.value.startTimeMs,
          );
        }
      }
      _pendingRetroactiveNotes
        ..clear()
        ..addAll(shifted);
    }
    notifyListeners();
  }

  void completeTimedRetroactiveNoteOff({
    required int midi,
    required double endBeat,
    int? endTimeMs,
    double bpm = 120.0,
  }) {
    final pending = _pendingRetroactiveNotes.remove(midi);
    if (pending == null ||
        pending.bufferIndex < 0 ||
        pending.bufferIndex >= _timedRetroactiveNotes.length) {
      return;
    }
    final nowMs = endTimeMs ?? DateTime.now().millisecondsSinceEpoch;
    final beatDelta = endBeat - pending.startBeat;
    final double durBeats;
    if (beatDelta > 0.01) {
      durBeats = beatDelta.clamp(0.125, 16.0);
    } else {
      final elapsedSec = math.max(0.0, (nowMs - pending.startTimeMs) / 1000.0);
      final clampedBpm = bpm.clamp(20.0, 300.0);
      durBeats = (elapsedSec * (clampedBpm / 60.0)).clamp(0.125, 16.0);
    }
    _timedRetroactiveNotes[pending.bufferIndex] = _timedRetroactiveNotes[pending
            .bufferIndex]
        .copyWith(durationBeats: durBeats);
    notifyListeners();
  }

  List<TimedRetroactiveMidiNote> drainTimedRetroactiveMidiNotes() {
    final copy = List<TimedRetroactiveMidiNote>.from(_timedRetroactiveNotes);
    _timedRetroactiveNotes.clear();
    _pendingRetroactiveNotes.clear();
    notifyListeners();
    return copy;
  }

  void clearTimedRetroactiveMidiNotes() {
    if (_timedRetroactiveNotes.isNotEmpty ||
        _pendingRetroactiveNotes.isNotEmpty) {
      _timedRetroactiveNotes.clear();
      _pendingRetroactiveNotes.clear();
      notifyListeners();
    }
  }

  void setDrumPatternBarPage(int page, {int? maxBars}) {
    final effectiveBars =
        maxBars != null && maxBars > _drumPatternBarCount
            ? maxBars.clamp(1, 8)
            : _drumPatternBarCount;
    final int maxPage = math.max(0, effectiveBars - 1);
    final int clamped = page < 0 ? 0 : (page > maxPage ? maxPage : page);
    if (_drumPatternBarPage != clamped) {
      _drumPatternBarPage = clamped;
      notifyListeners();
    }
  }

  void setDrumPatternBarCount(int bars) {
    final clamped = bars.clamp(1, 8);
    if (_drumPatternBarCount != clamped) {
      _drumPatternBarCount = clamped;
      if (_drumPatternBarPage >= clamped) {
        _drumPatternBarPage = clamped - 1;
      }
      notifyListeners();
    }
  }

  void setDrumRackPadsViewOpen(bool open) {
    if (_drumRackPadsViewOpen != open) {
      _drumRackPadsViewOpen = open;
      notifyListeners();
    }
  }

  void selectDrumRackPad(int padIndex) {
    final clamped = padIndex.clamp(0, 15);
    if (_selectedDrumRackPadIndex != clamped) {
      _selectedDrumRackPadIndex = clamped;
      notifyListeners();
    }
  }

  void setDrumPatternSwingState(double swing) {
    final clamped = swing.clamp(0.0, 1.0);
    if ((_drumPatternSwing - clamped).abs() > 1e-4) {
      _drumPatternSwing = clamped;
      notifyListeners();
    }
  }

  void setDrumGrooveTemplateState(String tag) {
    final norm = tag.trim().startsWith('#') ? tag.trim() : '#${tag.trim()}';
    if (_drumGrooveTemplate != norm) {
      _drumGrooveTemplate = norm;
      notifyListeners();
    }
  }

  List<SampleChopLens> get sampleChops => _sampleChops;
  int get selectedSampleChopIndex => _selectedSampleChopIndex;
  List<StudioSampleCatalogEntry> get uploadedSamples =>
      List<StudioSampleCatalogEntry>.unmodifiable(_uploadedSamples);
  List<StudioSampleCatalogEntry> get allAvailableSamples =>
      <StudioSampleCatalogEntry>[
        ..._uploadedSamples,
        ...StudioSampleCatalogEntry.defaultCatalog,
      ];

  static String _expressionLockKey(int seqIndex, String lane) =>
      '$seqIndex:$lane';

  double? getPianoRollExpressionStep({
    int seqIndex = 0,
    String? lane,
    required int stepIndex,
  }) {
    final laneName = lane ?? _activePianoRollExpressionLane;
    return _pianoRollStepExpressionLocks[_expressionLockKey(
      seqIndex,
      laneName,
    )]?[stepIndex];
  }

  Map<int, double> getExpressionLocksForLane({int seqIndex = 0, String? lane}) {
    final laneName = lane ?? _activePianoRollExpressionLane;
    final locks =
        _pianoRollStepExpressionLocks[_expressionLockKey(seqIndex, laneName)];
    return locks != null
        ? Map<int, double>.unmodifiable(locks)
        : const <int, double>{};
  }

  void setSampleChops(List<SampleChopLens> chops) {
    _sampleChops = List<SampleChopLens>.from(chops);
    _selectedSampleChopIndex =
        _sampleChops.isEmpty
            ? 0
            : _selectedSampleChopIndex.clamp(0, _sampleChops.length - 1);
    notifyListeners();
  }

  void setActivePianoRollExpressionLane(String lane) {
    _activePianoRollExpressionLane = lane;
    notifyListeners();
  }

  void selectSampleChop(int index) {
    if (index >= 0 && index < _sampleChops.length) {
      _selectedSampleChopIndex = index;
      notifyListeners();
    }
  }

  void updatePianoRollStep({
    required int seqIndex,
    required int stepIndex,
    int? pitch,
    List<String>? noteNames,
    double velocity = 0.8,
    double? durationBeats,
    double? durationSteps,
    double? probability,
  }) {
    dispatchCommand({
      'cmd': 'update_piano_roll_step',
      'seq_index': seqIndex,
      'step_index': stepIndex,
      if (pitch != null) 'pitch': pitch,
      if (noteNames != null) 'note_names': noteNames,
      'velocity': velocity,
      if (durationBeats != null) 'duration_beats': durationBeats,
      if (durationSteps != null) 'duration_steps': durationSteps,
      if (probability != null) 'probability': probability,
    });
    notifyListeners();
  }

  void appendPianoRollStep({
    required int seqIndex,
    int? pitch,
    String? noteName,
    double velocity = 0.8,
    double durationBeats = 1.0,
  }) {
    dispatchCommand({
      'cmd': 'append_piano_roll_step',
      'seq_index': seqIndex,
      if (pitch != null) 'pitch': pitch,
      if (noteName != null) 'note_name': noteName,
      'velocity': velocity,
      'duration_beats': durationBeats,
    });
    notifyListeners();
  }

  void transposeSequence({required int seqIndex, required int semitones}) {
    dispatchCommand({
      'cmd': 'transpose_sequence',
      'seq_index': seqIndex,
      'semitones': semitones,
    });
    notifyListeners();
  }

  /// Expands or shrinks melodic sequence [seqIndex] to [barCount] (`1..=8` bars) via Rust SSoT.
  void setMelodicBarCount({required int seqIndex, required int barCount}) {
    dispatchCommand(<String, dynamic>{
      'cmd': 'set_melodic_bar_count',
      'seq_index': seqIndex,
      'length_bars': barCount.clamp(1, 8),
    });
    notifyListeners();
  }

  void auditionNote({
    int? pitch,
    String? noteName,
    String? instrumentId,
    double velocity = 0.85,
    int durationMs = 350,
  }) {
    dispatchCommand({
      'cmd': 'audition_note',
      if (pitch != null) 'pitch': pitch,
      if (noteName != null) 'note_name': noteName,
      if (instrumentId != null) 'instrument_id': instrumentId,
      'velocity': velocity,
      'duration_ms': durationMs,
    });
  }

  void setPianoRollExpressionStep({
    int seqIndex = 0,
    String? lane,
    required int stepIndex,
    required double value,
  }) {
    final laneName = lane ?? _activePianoRollExpressionLane;
    final clampedVal = value.clamp(0.0, 1.0);
    _pianoRollStepExpressionLocks.putIfAbsent(
          _expressionLockKey(seqIndex, laneName),
          () => <int, double>{},
        )[stepIndex] =
        clampedVal;
    notifyListeners();
  }

  void updatePianoRollStepProperty({
    required int stepIndex,
    String? property,
    String? propertyName,
    double? value,
    double? normalizedValue,
    int seqIndex = 0,
    Object? step,
  }) {
    final laneName = property ?? propertyName ?? _activePianoRollExpressionLane;
    final clampedVal = (value ?? normalizedValue ?? 0.8).clamp(0.0, 1.0);
    _pianoRollStepExpressionLocks.putIfAbsent(
          _expressionLockKey(seqIndex, laneName),
          () => <int, double>{},
        )[stepIndex] =
        clampedVal;
    notifyListeners();
  }

  void setDrumStep({
    required int patternIndex,
    int trackIndex = 0,
    required int stepIndex,
    required DrumStepState state,
    double? velocity,
  }) {
    dispatchCommand({
      'cmd': 'set_drum_step',
      'pattern_index': patternIndex,
      'track_index': trackIndex,
      'step_index': stepIndex,
      'state': state.wireValue,
      'velocity': velocity ?? state.defaultVelocity,
    });
    notifyListeners();
  }

  void setDrumStepModifiers({
    required int patternIndex,
    int trackIndex = 0,
    required int stepIndex,
    double? velocity,
    double? chance,
    int? ratchet,
  }) {
    dispatchCommand({
      'cmd': 'set_drum_step_modifiers',
      'pattern_index': patternIndex,
      'track_index': trackIndex,
      'step_index': stepIndex,
      if (velocity != null) 'velocity': velocity,
      if (chance != null) 'chance': chance,
      if (ratchet != null) 'ratchet': ratchet,
    });
    notifyListeners();
  }

  void setDrumEuclidean({
    required int patternIndex,
    int trackIndex = 0,
    required int hits,
    required int steps,
    int rotate = 0,
  }) {
    dispatchCommand({
      'cmd': 'set_drum_euclidean',
      'pattern_index': patternIndex,
      'track_index': trackIndex,
      'hits': hits,
      'steps': steps,
      'rotation': rotate,
    });
    notifyListeners();
  }

  void convertDrumEuclideanToSteps({required int patternIndex}) {
    dispatchCommand({
      'cmd': 'convert_drum_euclidean_to_steps',
      'pattern_index': patternIndex,
    });
    notifyListeners();
  }

  void addDrumVoice({int sectionIndex = 0, required String voiceName}) {
    dispatchCommand({
      'cmd': 'add_drum_voice',
      'section_index': sectionIndex,
      'voice_name': voiceName,
    });
    notifyListeners();
  }

  void spawnSampleChopInstrument({
    required String varName,
    required String samplePath,
    int sliceCount = 16,
    double cutoffHz = 5200.0,
    double resonance = 0.35,
  }) {
    dispatchCommand({
      'cmd': 'spawn_sample_chop',
      'var_name': varName,
      'sample_path': samplePath,
      'slice_count': sliceCount,
      'cutoff_hz': cutoffHz,
      'resonance': resonance,
    });
    notifyListeners();
  }

  void registerUploadedSample(
    String fileName, {
    String category = 'Uploaded',
    double originalBpm = 128.0,
    double durationSec = 2.0,
    List<double>? peaks,
  }) {
    final entry = StudioSampleCatalogEntry(
      fileName: fileName,
      title: fileName,
      category: category,
      nativeBpm: originalBpm,
      defaultSlices: 16,
      description: 'Uploaded sample $fileName',
    );
    final existingIdx = _uploadedSamples.indexWhere(
      (StudioSampleCatalogEntry e) => e.fileName == fileName,
    );
    if (existingIdx >= 0) {
      _uploadedSamples[existingIdx] = entry;
    } else {
      _uploadedSamples.add(entry);
    }
    if (peaks != null && peaks.isNotEmpty) {
      _failedSamplePeaks.remove(fileName);
      final unmod = List<double>.unmodifiable(peaks);
      _cachedSampleWaveformPeaks[fileName] = unmod;
      _cachedBucketedPeaks.removeWhere(
        (String k, _) => k.startsWith('$fileName#'),
      );
      _cachedBucketedPeaks['$fileName#${unmod.length}'] = unmod;
    }
    notifyListeners();
  }

  void auditionSampleChopSlice(
    Object chopOrPath,
    int sliceIndex, {
    int repeatCount = 1,
    bool reverse = false,
    double stepPitchSemitones = 0.0,
    double velocity = 0.90,
  }) {
    final String samplePath =
        chopOrPath is SampleChopLens
            ? chopOrPath.samplePath
            : chopOrPath.toString();
    dispatchCommand({
      'cmd': 'audition_sample_slice',
      'sample_path': samplePath,
      'slice_index': sliceIndex,
      'repeat_count': repeatCount,
      'reverse': reverse,
      'pitch_semitones': stepPitchSemitones,
      'velocity': velocity,
    });
  }

  SampleChopLens? get activeSampleChop =>
      (_sampleChops.isNotEmpty &&
              _selectedSampleChopIndex >= 0 &&
              _selectedSampleChopIndex < _sampleChops.length)
          ? _sampleChops[_selectedSampleChopIndex]
          : null;

  void updateSampleChopStep({
    required int chopIndex,
    required int stepIndex,
    required SampleChopStep newStep,
  }) {
    if (chopIndex >= 0 && chopIndex < _sampleChops.length) {
      final chop = _sampleChops[chopIndex];
      if (stepIndex >= 0 && stepIndex < chop.steps.length) {
        final updatedSteps = List<SampleChopStep>.from(chop.steps);
        updatedSteps[stepIndex] = newStep;
        _sampleChops[chopIndex] = chop.copyWith(steps: updatedSteps);
        notifyListeners();
      }
    }
  }

  void applySampleChopPresetPattern(SampleChopPresetPattern preset) {
    if (_selectedSampleChopIndex >= 0 &&
        _selectedSampleChopIndex < _sampleChops.length) {
      final chop = _sampleChops[_selectedSampleChopIndex];
      _sampleChops[_selectedSampleChopIndex] = chop.copyWith(
        steps: preset.buildSteps(chop.sliceCount),
      );
      notifyListeners();
    }
  }

  void updateActiveSampleParameters({
    String? samplePath,
    int? sliceCount,
    double? startRatio,
    double? endRatio,
    double? pitchSemitones,
    double? filterCutoffHz,
    double? filterResonance,
    SampleFilterMode? filterMode,
    double? fadeInRatio,
    double? fadeOutRatio,
  }) {
    if (_selectedSampleChopIndex >= 0 &&
        _selectedSampleChopIndex < _sampleChops.length) {
      final chop = _sampleChops[_selectedSampleChopIndex];
      final clearMarkers =
          sliceCount != null &&
          chop.customSliceMarkers != null &&
          chop.customSliceMarkers!.length != sliceCount;
      _sampleChops[_selectedSampleChopIndex] = chop.copyWith(
        samplePath: samplePath,
        sliceCount: sliceCount,
        startRatio: startRatio,
        endRatio: endRatio,
        pitchSemitones: pitchSemitones,
        cutoffHz: filterCutoffHz,
        resonanceQ: filterResonance,
        filterMode: filterMode,
        fadeInRatio: fadeInRatio,
        fadeOutRatio: fadeOutRatio,
        clearCustomSliceMarkers: clearMarkers,
      );
      notifyListeners();
    }
  }

  void reverseActiveSampleSlice() {
    if (_selectedSampleChopIndex >= 0 &&
        _selectedSampleChopIndex < _sampleChops.length) {
      final chop = _sampleChops[_selectedSampleChopIndex];
      final updatedSteps = chop.steps
          .map((SampleChopStep s) => s.copyWith(isReversed: !s.isReversed))
          .toList(growable: false);
      _sampleChops[_selectedSampleChopIndex] = chop.copyWith(
        steps: updatedSteps,
      );
      notifyListeners();
    }
  }

  void quantizeActiveTrackNotes({
    TrackId? trackId,
    ClipId? clipId,
    List<NoteId>? noteIds,
    Beat grid = const Beat(0.25),
  }) {
    final resolvedTrackId =
        trackId ??
        store.patternEditorSlice?.activeTrackId ??
        store.tracksMixerSlice?.tracks.firstOrNull?.id ??
        const TrackId(1);
    final resolvedClipId =
        clipId ?? store.patternEditorSlice?.activeClipId ?? const ClipId(1);
    final resolvedNoteIds =
        noteIds ??
        store.patternEditorSlice?.notes
            .map((NoteEntry n) => n.id)
            .toList(growable: false) ??
        const <NoteId>[];
    dispatchIntent(
      StudioIntentQuantizeNotes(
        trackId: resolvedTrackId,
        clipId: resolvedClipId,
        noteIds: resolvedNoteIds,
        grid: grid,
      ),
    );
    notifyListeners();
  }

  void writeSlideNoteAtStep({
    required int seqIndex,
    required int stepIndex,
    int? targetPitch,
    String? fromNote,
    String? toNote,
    int slideDurationTicks = 4,
  }) {
    dispatchCommand({
      'cmd': 'update_piano_roll_step',
      'seq_index': seqIndex,
      'step_index': stepIndex,
      if (targetPitch != null) 'pitch': targetPitch,
      if (fromNote != null) 'from_note': fromNote,
      if (toNote != null) 'to_note': toNote,
      'slide_ticks': slideDurationTicks,
    });
    notifyListeners();
  }

  void stampChordAtStep({
    required int seqIndex,
    required int stepIndex,
    int? rootPitch,
    String? rootNote,
    required String chordQuality,
  }) {
    dispatchCommand({
      'cmd': 'append_piano_roll_step',
      'seq_index': seqIndex,
      'step_index': stepIndex,
      if (rootPitch != null) 'pitch': rootPitch,
      if (rootNote != null) 'root_note': rootNote,
      'chord_quality': chordQuality,
    });
    notifyListeners();
  }

  void cacheSampleWaveformPeaks(String samplePath, List<double> peaks) {
    if (peaks.isEmpty) return;
    final previous = _cachedSampleWaveformPeaks[samplePath];
    if (previous != null && listEquals(previous, peaks)) {
      return;
    }
    final unmodifiable = List<double>.unmodifiable(peaks);
    _cachedSampleWaveformPeaks[samplePath] = unmodifiable;
    _cachedBucketedPeaks.removeWhere(
      (String key, _) => key.startsWith('$samplePath#'),
    );
    _cachedBucketedPeaks['$samplePath#${unmodifiable.length}'] = unmodifiable;
    _failedSamplePeaks.remove(samplePath);
    notifyListeners();
  }

  List<double> getWaveformPeaksForSample(
    String samplePath, {
    int bucketCount = 64,
  }) {
    final targetBuckets = bucketCount.clamp(1, 2048);
    final bucketKey = '$samplePath#$targetBuckets';
    final cachedBucketed = _cachedBucketedPeaks[bucketKey];
    if (cachedBucketed != null) {
      return cachedBucketed;
    }
    final canonical = _cachedSampleWaveformPeaks[samplePath];
    if (canonical != null && canonical.isNotEmpty) {
      final resampled = List<double>.unmodifiable(
        _resamplePeaks(canonical, targetBuckets),
      );
      _cachedBucketedPeaks[bucketKey] = resampled;
      return resampled;
    }
    if (!kIsWeb) {
      final decodeBuckets = targetBuckets > 256 ? targetBuckets : 256;
      var decoded = SampleWaveformDecoder.decodePeaksSync(
        samplePath,
        bucketCount: decodeBuckets,
      );
      if (decoded.isEmpty) {
        final baseName = samplePath.split('/').last;
        final lower = baseName.toLowerCase();
        final aliases = <String>[
          '.tona/samples/$samplePath',
          if (baseName.isNotEmpty && baseName != samplePath) baseName,
          if (lower.contains('amen')) 'amen_break.wav',
          if (lower.contains('amen')) 'breaks/amen.wav',
          if (lower.contains('acid')) 'analog_bass_C2.wav',
        ];
        for (final alias in aliases) {
          decoded = SampleWaveformDecoder.decodePeaksSync(
            alias,
            bucketCount: decodeBuckets,
          );
          if (decoded.isNotEmpty) break;
        }
      }
      if (decoded.isEmpty) {
        final baseName = samplePath.split('/').last;
        for (final chop in _sampleChops) {
          if ((chop.samplePath == samplePath ||
                  chop.samplePath.split('/').last == baseName) &&
              chop.waveformPeaks.isNotEmpty) {
            decoded = chop.waveformPeaks;
            break;
          }
        }
      }
      if (decoded.isNotEmpty) {
        final unmodifiable = List<double>.unmodifiable(decoded);
        _cachedSampleWaveformPeaks[samplePath] = unmodifiable;
        _cachedBucketedPeaks['$samplePath#${unmodifiable.length}'] =
            unmodifiable;
        final resampled =
            unmodifiable.length == targetBuckets
                ? unmodifiable
                : List<double>.unmodifiable(
                  _resamplePeaks(unmodifiable, targetBuckets),
                );
        _cachedBucketedPeaks[bucketKey] = resampled;
        return resampled;
      }
      return const <double>[];
    }
    if (!_loadingSamplePeaks.contains(samplePath) &&
        !_failedSamplePeaks.contains(samplePath)) {
      _loadingSamplePeaks.add(samplePath);
      final decodeBuckets = targetBuckets > 256 ? targetBuckets : 256;
      unawaited(
        SampleWaveformDecoder.decodePeaks(
          samplePath,
          bucketCount: decodeBuckets,
        ).then((List<double> decoded) {
          _loadingSamplePeaks.remove(samplePath);
          if (decoded.isNotEmpty) {
            cacheSampleWaveformPeaks(samplePath, decoded);
          } else {
            _failedSamplePeaks.add(samplePath);
          }
        }),
      );
    }
    return const <double>[];
  }

  static List<double> _resamplePeaks(List<double> source, int targetCount) {
    if (source.isEmpty || targetCount <= 0) return const <double>[];
    if (source.length == targetCount) return source;
    final srcLen = source.length;
    return List<double>.generate(targetCount, (int bucket) {
      final start = (bucket * srcLen) ~/ targetCount;
      final end = ((bucket + 1) * srcLen) ~/ targetCount;
      if (end <= start) {
        final idx = ((bucket * srcLen) / targetCount).floor().clamp(
          0,
          srcLen - 1,
        );
        return source[idx];
      }
      double maxVal = 0.0;
      for (int i = start; i < end; i++) {
        if (source[i] > maxVal) {
          maxVal = source[i];
        }
      }
      return maxVal;
    }, growable: false);
  }
}
