part of 'tona_studio_controller.dart';

final Expando<Map<String, List<double>>> _inMemoryPeaksExpando =
    Expando<Map<String, List<double>>>('TonaInMemorySamplePeaks');
final Expando<Set<String>> _selectedPianoRollNoteKeysExpando =
    Expando<Set<String>>('TonaSelectedPianoRollNoteKeys');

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

  /// Resolves or materializes a section-scoped drum pattern via `add_drum_voice`
  /// and invokes [onResolved] once the materialized pattern index is present in
  /// `_lens` (synchronously on native FFI, after the worker reply on Web).
  void withMaterializedDrumPatternIndex({
    required int patternIndex,
    String? instrumentId,
    String? sectionName,
    required void Function(int resolvedIndex) onResolved,
  }) {
    if (patternIndex >= 0 && patternIndex < _lens.drumPatterns.length) {
      onResolved(patternIndex);
      return;
    }
    final inst = (instrumentId ?? '').trim();
    if (inst.isEmpty) return;
    final cleanSec = (sectionName ?? '').replaceAll('#', '').trim();
    bool matches(DrumPatternLens p) =>
        p.instrumentId.toLowerCase() == inst.toLowerCase() &&
        (cleanSec.isEmpty ||
            p.sectionName.replaceAll('#', '').trim().toLowerCase() ==
                cleanSec.toLowerCase());
    final existing = _lens.drumPatterns.where(matches).firstOrNull;
    if (existing != null) {
      onResolved(existing.patternIndex);
      return;
    }
    final secIdx = _lens.sections.indexWhere(
      (s) =>
          s.name.replaceAll('#', '').trim().toLowerCase() ==
          cleanSec.toLowerCase(),
    );
    _dispatchCommand(
      <String, dynamic>{
        'cmd': 'add_drum_voice',
        'section_index': secIdx >= 0 ? secIdx : 0,
        'voice_name': inst,
      },
      onApplied: () {
        if (_isDisposed) return;
        final materialized = _lens.drumPatterns.where(matches).firstOrNull;
        if (materialized != null && materialized.patternIndex >= 0) {
          onResolved(materialized.patternIndex);
        }
      },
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
    if (picked == null) {
      final pickerError = StudioExportFileSaver.lastPickerError;
      if (pickerError != null && pickerError.isNotEmpty) {
        _lastStatusBanner = 'Could not open sample file: $pickerError';
        notifyStudioChanged();
      }
      return null;
    }
    if (picked.bytes.isEmpty) {
      _lastStatusBanner = 'Selected sample file "${picked.name}" is empty';
      notifyStudioChanged();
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

  /// Opens a `.nam` file picker, validates UTF-8 JSON structure, stores the capture under
  /// `models/<slug>.nam` in workspace companion files, and updates [trackName]'s `.nam(...)` ref.
  Future<String?> pickAndAttachNeuralAmpModel(String trackName) async {
    final picked = await StudioExportFileSaver.pickFileWithMetadata(
      accept: NeuralAmpConstants.filePickerAcceptFilter,
    );
    if (picked == null) {
      final pickerError = StudioExportFileSaver.lastPickerError;
      if (pickerError != null && pickerError.isNotEmpty) {
        _lastStatusBanner = 'Could not open .nam file: $pickerError';
        notifyStudioChanged();
      }
      return null;
    }
    if (picked.bytes.isEmpty) {
      _lastStatusBanner = 'Selected .nam file "${picked.name}" is empty';
      notifyStudioChanged();
      return null;
    }
    final String jsonText;
    try {
      jsonText = utf8.decode(picked.bytes);
    } on FormatException catch (err) {
      _lastStatusBanner = 'Invalid .nam UTF-8 encoding: ${err.message}';
      notifyStudioChanged();
      return null;
    }
    final Object? decoded;
    try {
      decoded = jsonDecode(jsonText);
    } on FormatException catch (err) {
      _lastStatusBanner = 'Invalid .nam JSON: ${err.message}';
      notifyStudioChanged();
      return null;
    }
    if (decoded is! Map<String, Object?> ||
        decoded['architecture'] is! String ||
        decoded['config'] is! Map ||
        decoded['weights'] is! List) {
      _lastStatusBanner =
          'Selected file is not a valid Neural Amp Modeler (.nam) capture';
      notifyStudioChanged();
      return null;
    }

    final rawBase = picked.name
        .split(RegExp(r'[/\\]'))
        .last
        .replaceAll(RegExp(r'\.nam$', caseSensitive: false), '')
        .toLowerCase()
        .replaceAll(RegExp(r'[^a-z0-9_-]+'), '_')
        .replaceAll(RegExp(r'^_+|_+$'), '');
    final slug = rawBase.isEmpty ? 'capture' : rawBase;
    final relPath = 'models/$slug.nam';
    final trimmedTrack = trackName.trim();
    final updatedSource = _upsertTrackNamModelRefInSource(
      _sourceCode,
      trimmedTrack,
      relPath,
    );
    final companionFiles = <String, String>{
      ..._workspaceFileSources,
      relPath: jsonText,
    };
    companionFiles.remove('main.tona');
    loadScript(
      updatedSource,
      preserveCommentPins: true,
      workspaceFiles: companionFiles,
    );
    final didUpdateTrackRef =
        updatedSource != _sourceCode || _sourceCode.contains('"$relPath"');
    _lastStatusBanner =
        didUpdateTrackRef
            ? 'Loaded $relPath'
            : 'Saved $relPath (no .nam(...) call found for "$trimmedTrack")';
    notifyStudioChanged();
    return relPath;
  }

  static int _findMatchingCloseParen(String text, int openIndex) {
    if (openIndex < 0 || openIndex >= text.length || text[openIndex] != '(') {
      return -1;
    }
    var depth = 0;
    var inSingle = false;
    var inDouble = false;
    var inLineComment = false;
    var inBlockComment = false;
    for (var i = openIndex; i < text.length; i++) {
      final ch = text[i];
      final next = i + 1 < text.length ? text[i + 1] : '';
      if (inLineComment) {
        if (ch == '\n') inLineComment = false;
        continue;
      }
      if (inBlockComment) {
        if (ch == '*' && next == '/') {
          inBlockComment = false;
          i++;
        }
        continue;
      }
      if (inSingle) {
        if (ch == '\\') {
          i++;
        } else if (ch == "'") {
          inSingle = false;
        }
        continue;
      }
      if (inDouble) {
        if (ch == '\\') {
          i++;
        } else if (ch == '"') {
          inDouble = false;
        }
        continue;
      }
      if (ch == '/' && next == '/') {
        inLineComment = true;
        i++;
      } else if (ch == '/' && next == '*') {
        inBlockComment = true;
        i++;
      } else if (ch == "'") {
        inSingle = true;
      } else if (ch == '"') {
        inDouble = true;
      } else if (ch == '(') {
        depth++;
      } else if (ch == ')') {
        depth--;
        if (depth == 0) return i;
      }
    }
    return -1;
  }

  static bool _isIdentCodeUnit(int codeUnit) {
    return (codeUnit >= 0x30 && codeUnit <= 0x39) ||
        (codeUnit >= 0x41 && codeUnit <= 0x5A) ||
        (codeUnit >= 0x61 && codeUnit <= 0x7A) ||
        codeUnit == 0x5F;
  }

  static String? _replaceNamedNamModelArg(String rawArgs, String relPath) {
    const keys = NeuralAmpConstants.modelParamKeys;
    var inSingle = false;
    var inDouble = false;
    var inLineComment = false;
    var inBlockComment = false;
    for (var i = 0; i < rawArgs.length; i++) {
      final ch = rawArgs[i];
      final next = i + 1 < rawArgs.length ? rawArgs[i + 1] : '';
      if (inLineComment) {
        if (ch == '\n') inLineComment = false;
        continue;
      }
      if (inBlockComment) {
        if (ch == '*' && next == '/') {
          inBlockComment = false;
          i++;
        }
        continue;
      }
      if (inSingle) {
        if (ch == '\\') {
          i++;
        } else if (ch == "'") {
          inSingle = false;
        }
        continue;
      }
      if (inDouble) {
        if (ch == '\\') {
          i++;
        } else if (ch == '"') {
          inDouble = false;
        }
        continue;
      }
      if (ch == '/' && next == '/') {
        inLineComment = true;
        i++;
        continue;
      }
      if (ch == '/' && next == '*') {
        inBlockComment = true;
        i++;
        continue;
      }
      if (ch == "'") {
        inSingle = true;
        continue;
      }
      if (ch == '"') {
        inDouble = true;
        continue;
      }
      if (i > 0 && _isIdentCodeUnit(rawArgs.codeUnitAt(i - 1))) {
        continue;
      }
      for (final key in keys) {
        if (!rawArgs.startsWith(key, i)) continue;
        var pos = i + key.length;
        if (pos < rawArgs.length && _isIdentCodeUnit(rawArgs.codeUnitAt(pos))) {
          continue;
        }
        while (pos < rawArgs.length &&
            (rawArgs[pos] == ' ' ||
                rawArgs[pos] == '\t' ||
                rawArgs[pos] == '\n' ||
                rawArgs[pos] == '\r')) {
          pos++;
        }
        if (pos >= rawArgs.length || rawArgs[pos] != ':') continue;
        pos++;
        while (pos < rawArgs.length &&
            (rawArgs[pos] == ' ' ||
                rawArgs[pos] == '\t' ||
                rawArgs[pos] == '\n' ||
                rawArgs[pos] == '\r')) {
          pos++;
        }
        if (pos >= rawArgs.length || rawArgs[pos] != '"') continue;
        final quoteStart = pos;
        pos++;
        while (pos < rawArgs.length) {
          if (rawArgs[pos] == '\\') {
            pos += 2;
            continue;
          }
          if (rawArgs[pos] == '"') {
            return rawArgs.replaceRange(i, pos + 1, '$key: "$relPath"');
          }
          pos++;
        }
        // Unterminated string literal after key:.
        if (quoteStart < rawArgs.length) break;
      }
    }
    return null;
  }

  static String _upsertTrackNamModelRefInSource(
    String source,
    String trackName,
    String relPath,
  ) {
    if (trackName.isEmpty) return source;
    final escapedTrack = RegExp.escape(trackName);
    final lines = source.split('\n');
    final declPattern = RegExp('^(\\s*)$escapedTrack\\s*=\\s*');
    final methodAlternation = NeuralAmpConstants.methodAliases
        .map(RegExp.escape)
        .join('|');
    final calleePattern = RegExp(
      '(\\.(?:$methodAlternation)|\\b${RegExp.escape(NeuralAmpConstants.canonicalModuleName)})\\s*\\(',
    );
    for (var i = 0; i < lines.length; i++) {
      final declMatch = declPattern.firstMatch(lines[i]);
      if (declMatch == null) continue;
      final baseIndent = declMatch.group(1)!.length;
      var endLine = i;
      while (endLine + 1 < lines.length) {
        final nextLine = lines[endLine + 1];
        final trimmedNext = nextLine.trim();
        if (trimmedNext.isEmpty) break;
        final nextIndent = nextLine.length - nextLine.trimLeft().length;
        final isContinuation =
            nextIndent > baseIndent ||
            trimmedNext.startsWith('.') ||
            trimmedNext.startsWith(')');
        if (!isContinuation) break;
        endLine++;
      }
      final statement = lines.sublist(i, endLine + 1).join('\n');
      final match = calleePattern.firstMatch(statement);
      if (match == null) {
        i = endLine;
        continue;
      }
      final argsStart = match.end;
      final argsEnd = _findMatchingCloseParen(statement, argsStart - 1);
      if (argsEnd < 0) {
        i = endLine;
        continue;
      }
      final callee = match.group(1)!;
      final rawArgs = statement.substring(argsStart, argsEnd);
      final String newArgs;
      final replacedNamed = _replaceNamedNamModelArg(rawArgs, relPath);
      final leadingQuoted = RegExp(r'''^(\s*)"[^"]*"''');
      if (replacedNamed != null) {
        newArgs = replacedNamed;
      } else if (leadingQuoted.hasMatch(rawArgs)) {
        newArgs = rawArgs.replaceFirstMapped(
          leadingQuoted,
          (m) => '${m.group(1)}"$relPath"',
        );
      } else if (rawArgs.trim().isEmpty) {
        newArgs = '"$relPath"';
      } else {
        newArgs = '"$relPath", ${rawArgs.trimLeft()}';
      }
      final updatedStatement = statement.replaceRange(
        match.start,
        argsEnd + 1,
        '$callee($newArgs)',
      );
      lines.replaceRange(i, endLine + 1, updatedStatement.split('\n'));
      return lines.join('\n');
    }
    return source;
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
}
