part of 'tona_studio_controller.dart';

final Expando<Map<String, List<double>>> _inMemoryPeaksExpando =
    Expando<Map<String, List<double>>>('TonaInMemorySamplePeaks');
final Expando<Set<String>> _selectedPianoRollNoteKeysExpando =
    Expando<Set<String>>('TonaSelectedPianoRollNoteKeys');
final Expando<StudioSampleWaveformDecoder> _sampleWaveformDecoderExpando =
    Expando<StudioSampleWaveformDecoder>('TonaSampleWaveformDecoder');

double _resolvePianoRollGridBeats(String rawGrid, {required bool triplet}) {
  final norm = rawGrid.trim().toLowerCase();
  final isExplicitTriplet = norm.endsWith('t') || norm.contains('triplet');
  final double base = switch (norm) {
    '1/1' || '1bar' || '1_bar' => 4.0,
    '1/2' => 2.0,
    '1/4' || '1beat' || '1_beat' => 1.0,
    '1/8t' || '8triplet' => 1.0 / 3.0,
    '1/8' => 0.5,
    '1/16t' || '16triplet' => 1.0 / 6.0,
    '1/32t' || '32triplet' => 1.0 / 12.0,
    '1/32' => 0.125,
    _ => 0.25,
  };
  return (triplet && !isExplicitTriplet) ? (base * 2.0 / 3.0) : base;
}

List<double> _samplePeaksFromPyramid(
  ClipWaveformPyramidData pyramid,
  int bucketCount,
) {
  final target = bucketCount.clamp(1, 2048);
  final lod =
      pyramid.mid256.isNotEmpty
          ? pyramid.mid256
          : pyramid.overview4096.isNotEmpty
          ? pyramid.overview4096
          : pyramid.detail16;
  if (lod.isEmpty) return const <double>[];
  final out = List<double>.filled(target, 0.0);
  final step = lod.length / target;
  for (int i = 0; i < target; i++) {
    final start = (i * step).floor().clamp(0, lod.length - 1);
    final end = math
        .max(start + 1, ((i + 1) * step).ceil())
        .clamp(start + 1, lod.length);
    double peak = 0.0;
    for (int j = start; j < end; j++) {
      final b = lod[j];
      final l = math.max(b.minL.abs(), b.maxL.abs());
      final r = math.max(b.minR.abs(), b.maxR.abs());
      final m = math.max(l, r);
      if (m > peak) peak = m;
    }
    out[i] = peak.clamp(0.0, 1.0);
  }
  return List<double>.unmodifiable(out);
}

extension TonaStudioControllerDetailSampleDelegates on TonaStudioController {
  void setPianoRollExpressionStep({
    int seqIndex = 0,
    required int stepIndex,
    required double value,
  }) {
    detailEditor.setPianoRollExpressionStep(
      seqIndex: seqIndex,
      stepIndex: stepIndex,
      value: value,
    );
    _syncPianoRollStepExpressionToAst(
      seqIndex: seqIndex,
      stepIndex: stepIndex,
      prop: detailEditor.activePianoRollExpressionLane,
      val: value,
    );
  }

  void updatePianoRollStepProperty({
    required int stepIndex,
    String? property,
    String? propertyName,
    double? value,
    double? normalizedValue,
    int seqIndex = 0,
    PianoRollStep? step,
  }) {
    final prop =
        property ?? propertyName ?? detailEditor.activePianoRollExpressionLane;
    final rawVal = (value ?? normalizedValue ?? 0.8).clamp(0.05, 1.0);
    detailEditor.updatePianoRollStepProperty(
      stepIndex: stepIndex,
      property: property,
      propertyName: propertyName,
      value: value,
      normalizedValue: normalizedValue,
      seqIndex: seqIndex,
      step: step,
    );
    _syncPianoRollStepExpressionToAst(
      seqIndex: seqIndex,
      stepIndex: stepIndex,
      prop: prop,
      val: rawVal,
    );
    final val = (rawVal * 100).round();
    setHoverInfo('$prop: $val%');
  }

  void setDrumStep({
    required int patternIndex,
    int trackIndex = 0,
    required int stepIndex,
    required DrumStepState state,
    double? velocity,
  }) {
    _sequencer.auditionDrumStep(
      _lens,
      _webAudio,
      patternIndex: patternIndex,
      state: state,
      velocity: velocity ?? 0.85,
    );
    detailEditor.setDrumStep(
      patternIndex: patternIndex,
      trackIndex: trackIndex,
      stepIndex: stepIndex,
      state: state,
      velocity: velocity,
    );
  }

  void setDrumStepModifiers({
    required int patternIndex,
    required int stepIndex,
    double? velocity,
    double? chance,
    int? ratchet,
  }) {
    detailEditor.setDrumStepModifiers(
      patternIndex: patternIndex,
      stepIndex: stepIndex,
      velocity: velocity,
      chance: chance,
      ratchet: ratchet,
    );
  }

  void setDrumEuclidean({
    required int patternIndex,
    int trackIndex = 0,
    required int hits,
    required int steps,
    int rotate = 0,
  }) {
    detailEditor.setDrumEuclidean(
      patternIndex: patternIndex,
      trackIndex: trackIndex,
      hits: hits,
      steps: steps,
      rotate: rotate,
    );
  }

  void convertDrumEuclideanToSteps({required int patternIndex}) {
    detailEditor.convertDrumEuclideanToSteps(patternIndex: patternIndex);
  }

  void addDrumVoice({int sectionIndex = 0, required String voiceName}) {
    final cleanVoice = voiceName.trim();
    if (cleanVoice.isEmpty) return;
    // Rust `add_drum_voice` atomically declares `<voice> = Drum(#<tag>)`, inserts `<voice> 0db`
    // into `mix { }` if present, and adds the step row to the section in one single undo step.
    detailEditor.addDrumVoice(
      sectionIndex: sectionIndex,
      voiceName: cleanVoice,
    );
  }

  void spawnSampleChopInstrument({
    required String varName,
    required String samplePath,
    int sliceCount = 16,
    double cutoffHz = 5200.0,
    double resonance = 0.35,
  }) {
    _selectedInstrumentId = varName;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'spawn_sample_chop',
      'instrument_id': varName,
      'file_name': samplePath,
      'slice_count': sliceCount,
      'cutoff_hz': cutoffHz,
      'resonance_q': resonance,
      'filter_mode': 'lpf',
    });
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(_sourceCode));
    if (detailEditor.sampleChops.isNotEmpty) {
      selectSampleChop(detailEditor.sampleChops.length - 1);
    }
  }

  void registerUploadedSample(
    String name, {
    String category = 'Uploaded',
    double originalBpm = 128.0,
    double durationSec = 2.0,
    List<double>? peaks,
  }) {
    if (peaks != null && peaks.isNotEmpty) {
      (_inMemoryPeaksExpando[this] ??= <String, List<double>>{})[name
          .trim()] = List<double>.unmodifiable(peaks);
    }
    detailEditor.registerUploadedSample(
      name,
      category: category,
      originalBpm: originalBpm,
      durationSec: durationSec,
      peaks: peaks,
    );
  }

  SampleChopLens? get activeSampleChop => detailEditor.activeSampleChop;
  void updateSampleChopStep({
    required int chopIndex,
    required int stepIndex,
    required SampleChopStep newStep,
  }) {
    if (sampleChops.isEmpty) {
      return;
    }
    final targetIdx = chopIndex.clamp(0, sampleChops.length - 1);
    final chop = sampleChops[targetIdx];
    if (!newStep.isRest) {
      auditionSampleChopSlice(
        chop,
        newStep.sliceIndex,
        repeatCount: newStep.repeatCount,
        reverse: newStep.isReversed,
        stepPitchSemitones: newStep.pitchSemitones,
        velocity: newStep.velocity,
      );
    }
    final newSteps = List<SampleChopStep>.from(chop.steps);
    if (stepIndex >= 0 && stepIndex < newSteps.length) {
      newSteps[stepIndex] = newStep;
    }
    final stepTokens = newSteps
        .map((SampleChopStep s) => s.toTokenString())
        .toList(growable: false);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'replace_sample_chop_steps',
      'instrument_id': chop.instrumentId,
      'step_tokens': stepTokens,
    });
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(_sourceCode));
  }

  void applySampleChopPresetPattern(SampleChopPresetPattern p) {
    final chop = activeSampleChop;
    if (chop == null) {
      return;
    }
    final stepTokens = p
        .buildSteps(chop.sliceCount)
        .map((SampleChopStep s) => s.toTokenString())
        .toList(growable: false);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'replace_sample_chop_steps',
      'instrument_id': chop.instrumentId,
      'step_tokens': stepTokens,
    });
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(_sourceCode));
    detailEditor.applySampleChopPresetPattern(p);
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
    final chop = activeSampleChop;
    if (chop == null) {
      return;
    }
    final newPath = samplePath ?? chop.samplePath;
    final newSlices = (sliceCount ?? chop.sliceCount).clamp(1, 64);
    final newStart = (startRatio ?? chop.startRatio).clamp(0.0, 0.95);
    final newEnd = (endRatio ?? chop.endRatio).clamp(newStart + 0.05, 1.0);
    final newPitch = (pitchSemitones ?? chop.pitchSemitones).clamp(-12.0, 12.0);
    final newCutoff = (filterCutoffHz ?? chop.cutoffHz).clamp(80.0, 18000.0);
    final newRes = (filterResonance ?? chop.resonanceQ).clamp(0.05, 0.95);
    final newFilterMode = filterMode ?? chop.filterMode;
    final newFadeIn = (fadeInRatio ?? chop.fadeInRatio).clamp(0.0, 0.5);
    final newFadeOut = (fadeOutRatio ?? chop.fadeOutRatio).clamp(0.0, 0.5);
    final wrappedStepTokens =
        (sliceCount != null &&
                chop.steps.any(
                  (SampleChopStep s) => !s.isRest && s.sliceIndex >= newSlices,
                ))
            ? chop.steps
                .map(
                  (SampleChopStep s) =>
                      (!s.isRest && s.sliceIndex >= newSlices)
                          ? s
                              .copyWith(sliceIndex: s.sliceIndex % newSlices)
                              .toTokenString()
                          : s.toTokenString(),
                )
                .toList(growable: false)
            : const <String>[];
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'update_sample_chop_params',
      'instrument_id': chop.instrumentId,
      'sample_path': newPath,
      'slice_count': newSlices,
      'start_ratio': newStart,
      'end_ratio': newEnd,
      'pitch_semitones': newPitch,
      'cutoff_hz': newCutoff,
      'resonance_q': newRes,
      'filter_mode': newFilterMode.methodChainName,
      'fade_in_ratio': newFadeIn,
      'fade_out_ratio': newFadeOut,
      'has_fade_bounds':
          fadeInRatio != null ||
          fadeOutRatio != null ||
          newFadeIn > 0.001 ||
          newFadeOut > 0.001,
      'step_tokens': wrappedStepTokens,
    });
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(_sourceCode));
    detailEditor.updateActiveSampleParameters(
      samplePath: samplePath,
      sliceCount: sliceCount,
      startRatio: startRatio,
      endRatio: endRatio,
      pitchSemitones: pitchSemitones,
      filterCutoffHz: filterCutoffHz,
      filterResonance: filterResonance,
      filterMode: filterMode,
      fadeInRatio: fadeInRatio,
      fadeOutRatio: fadeOutRatio,
    );
    if (filterCutoffHz != null) {
      setLiveNodeParameter(
        chop.instrumentId,
        StudioParamKeys.cutoff,
        newCutoff,
      );
    }
    if (filterResonance != null) {
      setLiveNodeParameter(
        chop.instrumentId,
        StudioParamKeys.resonance,
        newRes,
      );
    }
    if (pitchSemitones != null) {
      setLiveNodeParameter(
        chop.instrumentId,
        StudioParamKeys.pitch,
        pitchSemitones,
      );
    }
    if (startRatio != null) {
      setLiveNodeParameter(
        chop.instrumentId,
        StudioParamKeys.sampleStart,
        startRatio,
      );
    }
    if (endRatio != null) {
      setLiveNodeParameter(
        chop.instrumentId,
        StudioParamKeys.sampleEnd,
        endRatio,
      );
    }
    if (fadeInRatio != null) {
      setLiveNodeParameter(chop.instrumentId, 'fade_in', fadeInRatio);
    }
    if (fadeOutRatio != null) {
      setLiveNodeParameter(chop.instrumentId, 'fade_out', fadeOutRatio);
    }
    if (filterMode != null) {
      setLiveNodeParameter(
        chop.instrumentId,
        StudioParamKeys.filterType,
        filterMode.index.toDouble(),
      );
    }
  }

  String? _resolveSelectedEmptyAudioTrackId() {
    for (final candidate in <String?>[
      selectedArrangementTrackId,
      selectedInstrumentId,
    ]) {
      final trimmed = candidate?.trim();
      if (trimmed == null || trimmed.isEmpty) continue;
      if (isCanonicalAudioTrack(trimmed) && clipsForTrack(trimmed).isEmpty) {
        return trimmed;
      }
    }
    return null;
  }

  Future<String?> uploadAndLoadSampleFile({
    bool spawnIfNone = true,
    String? targetTrackId,
  }) async {
    final picked = await StudioExportFileSaver.pickFileWithMetadata(
      accept: 'audio/*,.wav,.flac,.mp3,.ogg,.aiff,.m4a',
    );
    if (picked == null || picked.bytes.isEmpty) {
      return null;
    }
    final explicitTarget =
        (targetTrackId != null && targetTrackId.trim().isNotEmpty)
            ? targetTrackId.trim()
            : _resolveSelectedEmptyAudioTrackId();
    final hasActiveSampler = activeSampleChop != null;
    final placeOnSelectedAudioTrack =
        explicitTarget != null && isCanonicalAudioTrack(explicitTarget);
    hydrateSamplePeaksFromCas(picked.name, wavBytes: picked.bytes);
    final imported = await importSampleBytes(
      picked.name,
      picked.bytes,
      spawnIfNone:
          placeOnSelectedAudioTrack || (!hasActiveSampler && spawnIfNone),
      targetTrackId: explicitTarget,
    );
    if (imported == null) return null;
    hydrateSamplePeaksFromCas(imported, wavBytes: picked.bytes);
    if (hasActiveSampler && !placeOnSelectedAudioTrack) {
      updateActiveSampleParameters(samplePath: imported);
    } else if (placeOnSelectedAudioTrack) {
      selectInstrument(explicitTarget);
      final trackClips = clipsForTrack(explicitTarget);
      if (trackClips.isNotEmpty) {
        selectArrangementClip(trackClips.last.clipId, trackId: explicitTarget);
        arranger.scrollToBeat(
          math.max(0.0, trackClips.last.startBeat - 2.0),
          userInitiated: false,
        );
      }
      detailEditor.setSampleChops(
        SampleChopLens.extractFromScript(_sourceCode),
      );
      notifyStudioChanged();
    }
    return imported;
  }

  void reverseActiveSampleSlice() {
    detailEditor.reverseActiveSampleSlice();
    final chop = detailEditor.activeSampleChop;
    final target =
        (chop != null && chop.instrumentId.isNotEmpty)
            ? chop.instrumentId
            : selectedInstrumentId;
    final isNowReversed =
        chop != null && chop.steps.isNotEmpty
            ? chop.steps.any((SampleChopStep s) => s.isReversed)
            : true;
    if (target != null && target.isNotEmpty) {
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_track_sample_reverse',
        'track_id': target,
        'reversed': isNowReversed,
      });
      if (chop != null) {
        final currentChops = List<SampleChopLens>.from(
          detailEditor.sampleChops,
        );
        final idx = detailEditor.selectedSampleChopIndex;
        if (idx >= 0 && idx < currentChops.length) {
          currentChops[idx] = chop;
          detailEditor.setSampleChops(currentChops);
        }
      }
    }
  }

  Set<String> get selectedNoteKeys =>
      _selectedPianoRollNoteKeysExpando[this] ??= <String>{};

  void setSelectedNoteKeys(Iterable<String> keys) {
    final slot = selectedNoteKeys;
    slot
      ..clear()
      ..addAll(keys);
    notifyStudioChanged();
  }

  void quantizeActiveTrackNotes({
    Iterable<String>? selectedNoteKeys,
    double? gridBeats,
  }) {
    final activeSeq = activeMelodicSequence;
    if (activeSeq != null) {
      final effectiveKeys =
          (selectedNoteKeys != null
              ? selectedNoteKeys.toSet()
              : this.selectedNoteKeys);
      final stepBeats =
          activeSeq.stepDurationBeats > 0.0
              ? activeSeq.stepDurationBeats
              : 0.25;
      final resolvedGrid =
          (gridBeats != null && gridBeats > 0.0)
              ? gridBeats
              : _resolvePianoRollGridBeats(
                detailEditor.pianoRollGridDivision,
                triplet: tripletGridEnabled,
              );
      final seqIdx = activeSeq.sequenceIndex;
      final maxStep = math.max(0, activeSeq.steps.length - 1);
      final moves =
          <
            ({
              int fromStep,
              int fromMidi,
              int toStep,
              int deltaSemitones,
              double? nudgeBeats,
            })
          >[];
      for (final step in activeSeq.steps) {
        if (step.isRest || step.isTie || step.pitches.isEmpty) continue;
        final stepIdx = step.stepIndex;
        for (final pitch in step.pitches) {
          final name = pitch.noteName;
          final midi = pitch.midi;
          final isSelected =
              effectiveKeys.isEmpty ||
              effectiveKeys.contains('${seqIdx}_${stepIdx}_$name') ||
              effectiveKeys.contains('${seqIdx}_${stepIdx}_$midi') ||
              effectiveKeys.contains('${stepIdx}_$name') ||
              effectiveKeys.contains('${stepIdx}_$midi') ||
              effectiveKeys.contains('$stepIdx:$midi') ||
              effectiveKeys.contains('$stepIdx:$name');
          if (!isSelected) continue;
          final curNudge = pitch.effectiveNudge(step.nudgeBeats);
          final rawBeat = math.max(0.0, stepIdx * stepBeats + curNudge);
          final snappedBeat =
              (rawBeat / resolvedGrid).roundToDouble() * resolvedGrid;
          final toStep = (snappedBeat / stepBeats).round().clamp(0, maxStep);
          final residual = snappedBeat - (toStep * stepBeats);
          final nextNudge =
              residual.abs() < 1e-4 ? 0.0 : residual.clamp(-0.45, 0.45);
          if (toStep != stepIdx || (nextNudge - curNudge).abs() >= 1e-4) {
            moves.add((
              fromStep: stepIdx,
              fromMidi: midi,
              toStep: toStep,
              deltaSemitones: 0,
              nudgeBeats: nextNudge,
            ));
          }
        }
      }
      if (moves.isNotEmpty) {
        movePolyphonicPianoRollNotes(seqIndex: seqIdx, moves: moves);
        if (!bridge.isNativeFfiBound && webBridge == null) {
          _applyOptimisticInMemoryNoteMoves(activeSeq, moves);
        }
      }
      return;
    }
    final targetInst =
        selectedInstrumentId ??
        selectedArrangementTrackId ??
        _lens.instruments.firstOrNull?.instrumentId ??
        '';
    final targetTrackId =
        targetInst.isNotEmpty
            ? resolveTrackIdForDevice(targetInst)
            : const TrackId(1);
    detailEditor.quantizeActiveTrackNotes(
      trackId: targetTrackId,
      clipId: const ClipId(1),
      noteIds: const <NoteId>[],
    );
  }

  void _applyOptimisticInMemoryNoteMoves(
    MelodicSequenceLens seq,
    List<
      ({
        int fromStep,
        int fromMidi,
        int toStep,
        int deltaSemitones,
        double? nudgeBeats,
      })
    >
    moves,
  ) {
    final stepPitches = <int, List<PianoRollPitch>>{
      for (final s in seq.steps)
        s.stepIndex: List<PianoRollPitch>.from(s.pitches),
    };
    final stepNudges = <int, double>{
      for (final s in seq.steps) s.stepIndex: s.nudgeBeats,
    };
    final extracted = <(int, PianoRollPitch)>[];
    for (final m in moves) {
      final list = stepPitches[m.fromStep];
      if (list == null) continue;
      final idx = list.indexWhere((p) => p.midi == m.fromMidi);
      if (idx < 0) continue;
      final orig = list.removeAt(idx);
      final cleanNudge =
          (m.nudgeBeats != null && m.nudgeBeats!.abs() >= 1e-4)
              ? m.nudgeBeats
              : null;
      extracted.add((
        m.toStep,
        PianoRollPitch(
          noteName: orig.noteName,
          midi: orig.midi + m.deltaSemitones,
          freqHz: orig.freqHz,
          velocity: orig.velocity,
          durationSteps: orig.durationSteps,
          ratchet: orig.ratchet,
          nudgeBeats: cleanNudge,
          paramLocks: orig.paramLocks,
        ),
      ));
      if (list.isEmpty) stepNudges[m.fromStep] = 0.0;
    }
    for (final (toStep, movedPitch) in extracted) {
      final dest = stepPitches.putIfAbsent(toStep, () => <PianoRollPitch>[]);
      dest.removeWhere((p) => p.midi == movedPitch.midi);
      dest.add(movedPitch);
      stepNudges[toStep] = movedPitch.nudgeBeats ?? 0.0;
    }
    final nextSteps = <PianoRollStep>[
      for (final s in seq.steps)
        PianoRollStep(
          stepIndex: s.stepIndex,
          isRest:
              (stepPitches[s.stepIndex] ?? const <PianoRollPitch>[]).isEmpty,
          isTie: false,
          pitches: List<PianoRollPitch>.unmodifiable(
            stepPitches[s.stepIndex] ?? const <PianoRollPitch>[],
          ),
          chordSymbol: s.chordSymbol,
          velocity: s.velocity,
          durationSteps: s.durationSteps,
          probability: s.probability,
          ratchet: s.ratchet,
          nudgeBeats: stepNudges[s.stepIndex] ?? 0.0,
          paramLocks: s.paramLocks,
        ),
    ];
    final nextSeqs = List<MelodicSequenceLens>.from(_lens.melodicSequences);
    if (seq.sequenceIndex >= 0 && seq.sequenceIndex < nextSeqs.length) {
      nextSeqs[seq.sequenceIndex] = MelodicSequenceLens(
        sequenceIndex: seq.sequenceIndex,
        instrumentId: seq.instrumentId,
        methodName: seq.methodName,
        sectionName: seq.sectionName,
        stepDurationBeats: seq.stepDurationBeats,
        gridSuffix: seq.gridSuffix,
        arraySpan: seq.arraySpan,
        expressionSpan: seq.expressionSpan,
        steps: List<PianoRollStep>.unmodifiable(nextSteps),
        expressionCurves: seq.expressionCurves,
      );
      _lens = _lens.copyWith(melodicSequences: nextSeqs);
      notifyStudioChanged();
    }
  }

  void writeSlideNoteAtStep({
    required int seqIndex,
    required int stepIndex,
    int? targetPitch,
    String? fromNote,
    String? toNote,
    int slideDurationTicks = 4,
  }) {
    if (fromNote != null &&
        toNote != null &&
        seqIndex >= 0 &&
        seqIndex < lens.melodicSequences.length) {
      final token = PianoRollTouchStudio.formatSlideNoteToken(fromNote, toNote);
      updatePianoRollStep(
        seqIndex: seqIndex,
        stepIndex: stepIndex,
        noteNames: <String>[token],
        durationSteps: slideDurationTicks / 4.0,
      );
      return;
    }
    detailEditor.writeSlideNoteAtStep(
      seqIndex: seqIndex,
      stepIndex: stepIndex,
      targetPitch: targetPitch,
      fromNote: fromNote,
      toNote: toNote,
      slideDurationTicks: slideDurationTicks,
    );
  }

  void stampChordAtStep({
    required int seqIndex,
    required int stepIndex,
    int? rootPitch,
    String? rootNote,
    required String chordQuality,
  }) {
    if (rootNote != null &&
        seqIndex >= 0 &&
        seqIndex < lens.melodicSequences.length) {
      final token = PianoRollTouchStudio.stampChordToken(
        rootNote,
        chordQuality,
      );
      final notes =
          token
              .replaceAll('<', '')
              .replaceAll('>', '')
              .replaceAll('\t', ' ')
              .replaceAll('\n', ' ')
              .replaceAll('\r', ' ')
              .split(' ')
              .where((s) => s.isNotEmpty)
              .toList();
      updatePianoRollStep(
        seqIndex: seqIndex,
        stepIndex: stepIndex,
        noteNames: notes.isNotEmpty ? notes : <String>[token],
      );
      return;
    }
    detailEditor.stampChordAtStep(
      seqIndex: seqIndex,
      stepIndex: stepIndex,
      rootPitch: rootPitch,
      rootNote: rootNote,
      chordQuality: chordQuality,
    );
  }

  void _storeCachedSamplePeaks(String key, List<double> peaks) {
    final clean = key.trim();
    if (clean.isEmpty || peaks.isEmpty) return;
    (_inMemoryPeaksExpando[this] ??=
        <String, List<double>>{})[clean] = List<double>.unmodifiable(peaks);
    detailEditor.cacheSampleWaveformPeaks(clean, peaks);
  }

  List<double> _lookupInMemorySamplePeaks(
    String raw,
    String normalized,
    int bucketCount,
  ) {
    final map = _inMemoryPeaksExpando[this];
    final baseName = audioSampleBasename(raw);
    if (map != null) {
      final hit =
          map[raw] ??
          (normalized.isNotEmpty ? map[normalized] : null) ??
          (baseName.isNotEmpty ? map[baseName] : null);
      if (hit != null && hit.isNotEmpty) {
        return resampleWaveformPeakBuckets(hit, bucketCount);
      }
    }
    for (final chop in detailEditor.sampleChops) {
      if ((chop.samplePath == raw ||
              audioSampleBasename(chop.samplePath) == baseName) &&
          chop.waveformPeaks.isNotEmpty) {
        return resampleWaveformPeakBuckets(chop.waveformPeaks, bucketCount);
      }
    }
    return kIsWeb
        ? SampleWaveformDecoder.decodePeaksSync(raw, bucketCount: bucketCount)
        : const <double>[];
  }

  /// Controller-bound RIFF WAV peak & signed-PCM sample decoder (`M41.9`).
  StudioSampleWaveformDecoder get sampleWaveformDecoder =>
      _sampleWaveformDecoderExpando[this] ??= StudioSampleWaveformDecoder(
        webWavLookup: (String path) {
          final raw = _webAudio.getSampleWavBytes(path);
          if (raw == null || raw.isEmpty) return null;
          return raw is Uint8List ? raw : Uint8List.fromList(raw);
        },
      );

  /// Hydrates real decoded waveform peaks & mipmap pyramids for a CAS/recorded/built-in sample
  /// under both its raw and normalized path keys without triggering spurious HTTP 404 fetches (`M40.3`).
  List<double> hydrateSamplePeaksFromCas(
    String samplePath, {
    Uint8List? wavBytes,
    ClipWaveformPyramidData? pyramid,
    int bucketCount = 64,
  }) {
    final clean = samplePath.trim();
    if (clean.isEmpty) return const <double>[];
    final normalized = normalizeBuiltinSamplePath(clean);
    final baseName = audioSampleBasename(clean);
    ClipWaveformPyramidData? resolvedPyramid = pyramid;
    List<double> peaks = const <double>[];
    if (resolvedPyramid == null && wavBytes != null && wavBytes.isNotEmpty) {
      resolvedPyramid = ClipWaveformPyramidData.tryFromWavBytes(wavBytes);
      peaks = sampleWaveformDecoder.registerSampleBytes(
        clean,
        wavBytes,
        bucketCount: math.max(bucketCount, 256),
      );
      if (normalized.isNotEmpty && normalized != clean) {
        sampleWaveformDecoder.registerSampleBytes(
          normalized,
          wavBytes,
          bucketCount: math.max(bucketCount, 256),
        );
      }
    }
    if (resolvedPyramid != null && !resolvedPyramid.isEmpty) {
      ClipWaveformPyramidCache.put(clean, resolvedPyramid);
      if (normalized.isNotEmpty && normalized != clean) {
        ClipWaveformPyramidCache.put(normalized, resolvedPyramid);
      }
      if (peaks.isEmpty) {
        peaks = _samplePeaksFromPyramid(
          resolvedPyramid,
          math.max(bucketCount, 256),
        );
      }
    }
    if (peaks.isNotEmpty) {
      _storeCachedSamplePeaks(clean, peaks);
      if (normalized.isNotEmpty && normalized != clean) {
        _storeCachedSamplePeaks(normalized, peaks);
      }
      if (baseName.isNotEmpty && baseName != clean && baseName != normalized) {
        _storeCachedSamplePeaks(baseName, peaks);
      }
      return resampleWaveformPeakBuckets(peaks, bucketCount);
    }
    return const <double>[];
  }

  List<double> getWaveformPeaksForSample(String p, {int bucketCount = 64}) {
    final raw = p.trim();
    if (raw.isEmpty) return const <double>[];
    final normalized = normalizeBuiltinSamplePath(raw);
    final pyramid =
        ClipWaveformPyramidCache.lookup(raw) ??
        (normalized.isNotEmpty
            ? ClipWaveformPyramidCache.lookup(normalized)
            : null);
    if (pyramid != null && !pyramid.isEmpty) {
      final fromPyramid = _samplePeaksFromPyramid(pyramid, bucketCount);
      if (fromPyramid.isNotEmpty) return fromPyramid;
    }
    final webCachedWav =
        _webAudio.getSampleWavBytes(raw) ??
        (normalized.isNotEmpty
            ? _webAudio.getSampleWavBytes(normalized)
            : null);
    if (webCachedWav != null && webCachedWav.isNotEmpty) {
      final bytes = Uint8List.fromList(webCachedWav);
      final parsedPyramid = ClipWaveformPyramidData.tryFromWavBytes(bytes);
      if (parsedPyramid != null && !parsedPyramid.isEmpty) {
        sampleWaveformDecoder.registerSampleBytes(
          raw,
          bytes,
          bucketCount: bucketCount,
        );
        ClipWaveformPyramidCache.put(raw, parsedPyramid);
        if (normalized.isNotEmpty && normalized != raw) {
          ClipWaveformPyramidCache.put(normalized, parsedPyramid);
        }
        return _samplePeaksFromPyramid(parsedPyramid, bucketCount);
      }
      return sampleWaveformDecoder.registerSampleBytes(
        raw,
        bytes,
        bucketCount: bucketCount,
      );
    }
    final isLocalOrCas = isLocalOrSessionCasSample(raw);
    // Never issue a spurious HTTP GET /samples/<path> on Web for local recorded, session CAS, or non-audio tokens.
    if ((isLocalOrCas || resolveSamplePyramidWebFetchUrl(raw) == null) &&
        (kIsWeb || webBridge != null)) {
      return _lookupInMemorySamplePeaks(raw, normalized, bucketCount);
    }
    final lookupKey = normalized.isNotEmpty && !isLocalOrCas ? normalized : raw;
    return detailEditor.getWaveformPeaksForSample(
      lookupKey,
      bucketCount: bucketCount,
    );
  }

  /// Plays a non-mutating full-sample preview up to [maxDurationSec] (`<= 4.0 s`) without
  /// clobbering any live `Sampler` track `cutoff`, `start`, or `end` parameters (`M41.4`).
  void previewBrowserSample(String sampleName, {double maxDurationSec = 4.0}) {
    final raw = sampleName.trim();
    if (raw.isEmpty) return;
    final clean =
        raw.startsWith('assets/samples/')
            ? raw.substring('assets/samples/'.length)
            : raw.startsWith('/samples/')
            ? raw.substring('/samples/'.length)
            : raw.startsWith('samples/')
            ? raw.substring('samples/'.length)
            : raw;
    final clampedDur = maxDurationSec.clamp(0.05, 4.0).toDouble();
    if (webBridge != null) {
      unawaited(
        webBridge!.executeCommand(<String, Object?>{
          'cmd': 'preview_sample',
          'sample_name': clean,
          'duration_seconds': clampedDur,
        }),
      );
      return;
    }
    if (bridge.isNativeFfiBound) {
      bridge.executeNativeCommandSync(<String, Object?>{
        'cmd': 'preview_sample',
        'sample_name': clean,
        'duration_seconds': clampedDur,
      });
      return;
    }
    _webAudio.previewSample(clean, maxDurationSec: clampedDur);
  }

  void auditionSampleChopSlice(
    Object chopOrPath,
    int sliceIndex, {
    int repeatCount = 1,
    bool reverse = false,
    double stepPitchSemitones = 0.0,
    double velocity = 0.90,
  }) {
    final isWebSinglePath =
        kIsWeb || (webBridge != null && _webAudio.usesLookaheadScheduler);
    if (chopOrPath is SampleChopLens) {
      _sequencer.auditionSampleSlice(
        chopOrPath,
        _webAudio,
        sliceIndex: sliceIndex,
        repeatCount: repeatCount,
        isReversed: reverse,
        stepPitchSemitones: stepPitchSemitones,
        velocity: velocity,
      );
      if (isWebSinglePath) return;
    } else if (isWebSinglePath) {
      previewBrowserSample(chopOrPath.toString());
      return;
    }
    detailEditor.auditionSampleChopSlice(
      chopOrPath,
      sliceIndex,
      repeatCount: repeatCount,
      reverse: reverse,
      stepPitchSemitones: stepPitchSemitones,
      velocity: velocity,
    );
  }

  void sliceSampleToDrumPattern({
    required String sampleVar,
    required int sliceCount,
  }) {
    final targetVar =
        sampleVar.trim().isNotEmpty
            ? sampleVar.trim()
            : (activeSampleChop?.instrumentId ?? '');
    if (targetVar.isEmpty) {
      return;
    }
    final count = sliceCount.clamp(1, 64);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'slice_sample_to_drum_pattern',
      'sample_var': targetVar,
      'slice_count': count,
    });
    detailEditor.setSampleChops(SampleChopLens.extractFromScript(_sourceCode));
    setHoverInfo('Sliced $targetVar ($count slices) to drum pattern');
  }
}
