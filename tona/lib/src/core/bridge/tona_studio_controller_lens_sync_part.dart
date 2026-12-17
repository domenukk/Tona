part of 'tona_studio_controller.dart';

({int len, int bar, int beat, bool isZeroBased, double rawZeroBeats})?
_readSongPosTokenAtStart(String raw) {
  final s = raw.trimLeft();
  if (s.isEmpty) return null;
  final leadingTrimmed = raw.length - s.length;
  int i = 0;
  while (i < s.length && s.codeUnitAt(i) >= 0x30 && s.codeUnitAt(i) <= 0x39) {
    i++;
  }
  if (i == 0) return null;
  final barVal = int.tryParse(s.substring(0, i));
  if (barVal == null) return null;
  int endIdx = i;
  int beatVal = 1;
  bool hasDot = false;
  if (i < s.length &&
      s.codeUnitAt(i) == 0x2E &&
      (i + 1 >= s.length || s.codeUnitAt(i + 1) != 0x2E)) {
    int j = i + 1;
    while (j < s.length && s.codeUnitAt(j) >= 0x30 && s.codeUnitAt(j) <= 0x39) {
      j++;
    }
    if (j > i + 1) {
      hasDot = true;
      beatVal = int.tryParse(s.substring(i + 1, j)) ?? 1;
      endIdx = j;
    }
  }
  if (barVal == 0) {
    final rawNum =
        double.tryParse(hasDot ? '$barVal.$beatVal' : '$barVal') ?? 0.0;
    return (
      len: leadingTrimmed + endIdx,
      bar: 0,
      beat: 1,
      isZeroBased: true,
      rawZeroBeats: rawNum,
    );
  }
  return (
    len: leadingTrimmed + endIdx,
    bar: barVal,
    beat: math.max(1, beatVal),
    isZeroBased: false,
    rawZeroBeats: 0.0,
  );
}

extension TonaStudioControllerLensSyncExt on TonaStudioController {
  List<({int startBar, double startBeat, double beatsPerBar})>
  _buildMeterSegments() {
    final baseBpb =
        _activeMeterBeatsPerBar > 0.0 ? _activeMeterBeatsPerBar : 4.0;
    final changes = songMeterChanges;
    if (changes.isEmpty) {
      return <({int startBar, double startBeat, double beatsPerBar})>[
        (startBar: 1, startBeat: 0.0, beatsPerBar: baseBpb),
      ];
    }
    final segments = <({int startBar, double startBeat, double beatsPerBar})>[];
    if (changes.first.bar > 1) {
      segments.add((startBar: 1, startBeat: 0.0, beatsPerBar: baseBpb));
    }
    for (final ch in changes) {
      final bpb =
          (ch.numerator > 0 && ch.denominator > 0)
              ? ch.numerator * (4.0 / ch.denominator)
              : baseBpb;
      final startBeat =
          segments.isEmpty
              ? 0.0
              : segments.last.startBeat +
                  (math.max(1, ch.bar) - segments.last.startBar) *
                      segments.last.beatsPerBar;
      segments.add((
        startBar: math.max(1, ch.bar),
        startBeat: startBeat,
        beatsPerBar: bpb,
      ));
    }
    return segments;
  }

  /// Converts a 1-based continuous bar position into cumulative quarter-note beats.
  double continuousBarToBeat(double bar) {
    final segments = _buildMeterSegments();
    final effBar = math.max(1.0, bar);
    final barFloor = effBar.floor();
    final frac = effBar - barFloor;
    var active = segments.first;
    for (final seg in segments) {
      if (seg.startBar <= barFloor) {
        active = seg;
      } else {
        break;
      }
    }
    return math.max(
      0.0,
      active.startBeat +
          (barFloor - active.startBar) * active.beatsPerBar +
          frac * active.beatsPerBar,
    );
  }

  /// Converts a 1-based `bar.beat` `SongTimePos` into cumulative quarter-note beats.
  double songTimePosToBeat({required int bar, int beat = 1}) {
    final segments = _buildMeterSegments();
    final effBar = math.max(1, bar);
    final effBeat = math.max(1, beat);
    var active = segments.first;
    for (final seg in segments) {
      if (seg.startBar <= effBar) {
        active = seg;
      } else {
        break;
      }
    }
    return math.max(
      0.0,
      active.startBeat +
          (effBar - active.startBar) * active.beatsPerBar +
          (effBeat - 1).toDouble(),
    );
  }

  /// Converts cumulative quarter-note beats into a 1-based continuous bar position.
  double beatToContinuousBar(double beat) {
    final segments = _buildMeterSegments();
    final safeBeat = math.max(0.0, beat);
    var active = segments.first;
    for (final seg in segments) {
      if (safeBeat >= seg.startBeat - 1e-6) {
        active = seg;
      } else {
        break;
      }
    }
    final bpb = active.beatsPerBar > 0.0 ? active.beatsPerBar : 4.0;
    return active.startBar + (safeBeat - active.startBeat) / bpb;
  }

  ({double startBeat, double endBeat, bool isOff})?
  _parseCanonicalSongLoopDirective(String source) {
    final fallbackDirective = _extractLoopDirective(source);
    final inSong = _hasSongBlock(source);
    for (final rawLine in source.split('\n')) {
      final commentIdx = rawLine.indexOf('//');
      final cleanLine =
          (commentIdx >= 0 ? rawLine.substring(0, commentIdx) : rawLine)
              .trimLeft();
      if (!cleanLine.startsWith('loop') || cleanLine.length <= 4) continue;
      final c4 = cleanLine.codeUnitAt(4);
      if (c4 != 0x20 && c4 != 0x09) continue;
      final afterLoop = cleanLine.substring(4).trimLeft();
      final dotsIdx = afterLoop.indexOf('..');
      if (dotsIdx <= 0) continue;
      final leftPart = afterLoop.substring(0, dotsIdx).trim();
      final rightPart = afterLoop.substring(dotsIdx + 2);
      final leftPos = _readSongPosTokenAtStart(leftPart);
      final rightPos = _readSongPosTokenAtStart(rightPart);
      if (leftPos == null || rightPos == null) continue;
      final tail = rightPart.substring(rightPos.len).trim();
      final isOff =
          (fallbackDirective?.isOff ?? false) ||
          tail == 'off' ||
          (tail.startsWith('off') &&
              (tail.length == 3 || !_isAsciiIdentChar(tail.codeUnitAt(3))));
      final startBeat =
          leftPos.isZeroBased
              ? leftPos.rawZeroBeats
              : (inSong || leftPos.bar >= 1
                  ? songTimePosToBeat(bar: leftPos.bar, beat: leftPos.beat)
                  : leftPos.bar.toDouble());
      final endBeat =
          rightPos.isZeroBased
              ? rightPos.rawZeroBeats
              : (inSong || rightPos.bar >= 1
                  ? songTimePosToBeat(bar: rightPos.bar, beat: rightPos.beat)
                  : rightPos.bar.toDouble());
      if (endBeat > startBeat) {
        return (startBeat: startBeat, endBeat: endBeat, isOff: isOff);
      }
    }
    return null;
  }

  /// Synchronizes Transport, Arranger, Mixer, DeviceChain, and WebAudio from `_lens` and `_sourceCode`.
  void _syncAllViewModelsFromLensAndSource({Map<String, Object?>? metadata}) {
    double effectiveBpm = _lens.bpm;
    final bpmVal = _extractHeaderValueAfterColon(_sourceCode, const <String>[
      'bpm',
      'tempo',
    ]);
    if (bpmVal != null) {
      final parsedBpm = double.tryParse(_readLeadingNumToken(bpmVal));
      if (parsedBpm != null && parsedBpm >= 20.0 && parsedBpm <= 300.0) {
        effectiveBpm = parsedBpm;
      }
    }
    String effectiveRoot = _lens.root;
    final rootVal = _extractHeaderValueAfterColon(_sourceCode, const <String>[
      'root',
    ]);
    if (rootVal != null && rootVal.isNotEmpty) {
      final c0 = rootVal.codeUnitAt(0);
      if ((c0 >= 0x41 && c0 <= 0x47) || (c0 >= 0x61 && c0 <= 0x67)) {
        int end = 1;
        if (end < rootVal.length &&
            (rootVal.codeUnitAt(end) == 0x23 ||
                rootVal.codeUnitAt(end) == 0x62)) {
          end++;
        }
        final hasOct =
            end < rootVal.length &&
            rootVal.codeUnitAt(end) >= 0x30 &&
            rootVal.codeUnitAt(end) <= 0x39;
        if (hasOct) end++;
        final rawRoot = rootVal.substring(0, end);
        effectiveRoot = hasOct ? rawRoot : '${rawRoot}3';
      }
    }
    String effectiveScale = _lens.scale;
    final scaleVal = _extractHeaderValueAfterColon(_sourceCode, const <String>[
      'scale',
    ]);
    if (scaleVal != null && scaleVal.isNotEmpty) {
      final start = scaleVal.codeUnitAt(0) == 0x23 ? 1 : 0;
      int end = start;
      while (end < scaleVal.length &&
          _isAsciiIdentChar(scaleVal.codeUnitAt(end))) {
        end++;
      }
      if (end > start) {
        effectiveScale = scaleVal.substring(start, end);
      }
    }
    if ((effectiveBpm - _lens.bpm).abs() > 1e-4 ||
        effectiveRoot != _lens.root ||
        effectiveScale != _lens.scale) {
      _lens = _lens.copyWith(
        bpm: effectiveBpm,
        root: effectiveRoot,
        scale: effectiveScale,
      );
    }

    if (effectiveBpm >= 20.0 && effectiveBpm <= 300.0) {
      transport.syncBpmFromScript(effectiveBpm);
      final activeBpm = transport.bpm;
      arranger.syncBpm(activeBpm);
      _webAudio.setBpm(activeBpm);
    }

    final meterVal = _extractHeaderValueAfterColon(_sourceCode, const <String>[
      'meter',
    ]);
    if (meterVal != null) {
      final slashIdx = meterVal.indexOf('/');
      if (slashIdx > 0) {
        final numStr = _readLeadingDigits(
          meterVal.substring(0, slashIdx).trim(),
        );
        final denStr = _readLeadingDigits(
          meterVal.substring(slashIdx + 1).trimLeft(),
        );
        if (numStr.isNotEmpty && denStr.isNotEmpty) {
          transport.syncTimeSignatureFromScript('$numStr/$denStr');
        }
      }
    } else if (_sourceCode.isNotEmpty) {
      transport.syncTimeSignatureFromScript('4/4');
    }

    final parsedLoop = _parseCanonicalSongLoopDirective(_sourceCode);
    final lensLoop = _lens.loopRegionBeats;
    if (parsedLoop != null && parsedLoop.endBeat > parsedLoop.startBeat) {
      transport.syncLoopFromScript(
        startBeat: parsedLoop.startBeat,
        endBeat: parsedLoop.endBeat,
        enabled: !parsedLoop.isOff,
      );
      _webAudio.setLoop(
        parsedLoop.startBeat,
        !parsedLoop.isOff
            ? (parsedLoop.endBeat - parsedLoop.startBeat)
            : 2048.0,
      );
    } else if (lensLoop != null && lensLoop.$2 > lensLoop.$1) {
      transport.syncLoopFromScript(
        startBeat: lensLoop.$1,
        endBeat: lensLoop.$2,
        enabled: _lens.loopEnabled,
      );
      _webAudio.setLoop(
        lensLoop.$1,
        _lens.loopEnabled ? (lensLoop.$2 - lensLoop.$1) : 2048.0,
      );
    } else if (_lens.sections.isNotEmpty) {
      double fullSongBeats = 0.0;
      for (final sec in _lens.sections) {
        final end = sec.startBeat + sec.durationBeats;
        if (end > fullSongBeats) {
          fullSongBeats = end;
        }
      }
      if (fullSongBeats > 0.0) {
        transport.syncLoopFromScript(
          startBeat: 0.0,
          endBeat: fullSongBeats,
          enabled: true,
        );
        _webAudio.setLoop(0.0, fullSongBeats);
      }
    }

    mixer.syncFromScriptAndMetadata(
      lens: _lens,
      sourceCode: _sourceCode,
      metadata: metadata,
    );
    _webAudio.setMasterVolumeDb(mixer.masterVolumeDb);
    for (final entry in mixer.trackMixOverrides.entries) {
      _webAudio.setNodeParameter(entry.key, 'gain_db', entry.value.volumeDb);
      _webAudio.setNodeParameter(entry.key, 'pan', entry.value.pan);
    }
    _syncLiveSoloAndMuteNodes();

    _reconcilePinnedSequenceSelectionWithLens();
    reconcileFolderAndSelectionStateWithLens();
    if (_lens.instruments.isEmpty) {
      _selectedInstrumentId = null;
    } else if (_selectedInstrumentId != null &&
        !_lens.instruments.any(
          (i) => i.instrumentId == _selectedInstrumentId,
        )) {
      _selectedInstrumentId = _lens.instruments.first.instrumentId;
    }
    deviceChain.syncFromLensAndSource(
      _lens,
      _sourceCode,
      selectedTrackId: _selectedInstrumentId,
    );
    final vArgs = _lens.videoStage;
    if (vArgs != null) {
      _videoStageState = _videoStageState.copyWith(
        scene:
            vArgs.scene != null
                ? TonaVideoScenePreset.fromTag(vArgs.scene!)
                : null,
        spectrumMode:
            vArgs.spectrumMode != null
                ? TonaVideoSpectrumMode.fromTag(vArgs.spectrumMode!)
                : null,
        scopeMode:
            vArgs.scopeMode != null
                ? TonaVideoScopeMode.fromTag(vArgs.scopeMode!)
                : null,
        colorTheme:
            vArgs.colorTheme != null
                ? TonaVideoColorTheme.fromTag(vArgs.colorTheme!)
                : null,
        mirrorMode:
            vArgs.mirrorMode != null
                ? TonaVideoMirrorMode.fromTag(vArgs.mirrorMode!)
                : null,
        bloom: vArgs.bloom,
        strobe: vArgs.strobe,
      );
      if (videoStageNotifier.value != _videoStageState) {
        videoStageNotifier.value = _videoStageState;
      }
    }
  }
}
