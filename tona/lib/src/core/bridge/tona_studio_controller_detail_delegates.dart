part of 'tona_studio_controller.dart';

final Expando<double> _lastLiveDrumSwingExpando = Expando<double>('drumSwing');

extension TonaStudioControllerDetailDelegates on TonaStudioController {
  void reorderDeviceInChain({
    String? trackId,
    String? instrumentId,
    required int fromIndex,
    required int toIndex,
  }) {
    final target =
        instrumentId ??
        trackId ??
        selectedArrangementTrackId ??
        selectedInstrumentId;
    if (target == null || target.isEmpty) {
      debugPrint(
        '[TonaStudioController] reorderDeviceInChain: No target track selected; skipping reorder.',
      );
      return;
    }
    if (fromIndex < 1 || toIndex < 1 || fromIndex == toIndex) {
      return;
    }
    final targetTrackId = resolveTrackIdForDevice(target);
    final targetDeviceId = resolveDeviceIdForModule(
      target,
      targetTrackId,
      deviceIndex: fromIndex,
    );

    postIntent(
      StudioIntentReorderDevice(
        trackId: targetTrackId,
        deviceId: targetDeviceId,
        newSlotIndex: toIndex,
      ),
    );
  }

  InCodeValueLens? _resolveScopedResonanceLens(String? trackId) {
    final scopedTrack =
        (trackId != null && trackId.isNotEmpty)
            ? trackId
            : ((selectedInstrumentId != null &&
                    selectedInstrumentId!.isNotEmpty)
                ? selectedInstrumentId
                : null);
    if (scopedTrack == null) return activeResonanceLens;
    final direct =
        _lens.inCodeValues
            .where(
              (InCodeValueLens v) =>
                  _lensValueBelongsToTrack(_lens, v, scopedTrack) &&
                  (v.paramName.toLowerCase() == 'resonance' ||
                      v.paramName.toLowerCase() == 'res' ||
                      v.paramName.toLowerCase() == 'q'),
            )
            .firstOrNull;
    final candidate =
        direct ??
        _findTrackParamLens('resonance', trackIdOverride: scopedTrack) ??
        _findTrackParamLens('res', trackIdOverride: scopedTrack) ??
        _findTrackParamLens('q', trackIdOverride: scopedTrack);
    return (candidate != null &&
            _lensValueBelongsToTrack(_lens, candidate, scopedTrack))
        ? candidate
        : null;
  }

  void updateActiveDeviceResonanceLive(double val, {String? trackId}) {
    if (activeSessionRole == SessionRole.commentOnly ||
        activeSessionRole == SessionRole.readOnlyViewer) {
      return;
    }
    final clamped = val.clamp(0.0, 1.0);
    deviceChain.updateActiveDeviceResonanceLive(clamped);
    final lensItem = _resolveScopedResonanceLens(trackId);
    final nodeName =
        trackId ?? lensItem?.ownerId ?? resolveActiveTargetNodeName();
    setLiveNodeParameter(nodeName, 'resonance', clamped);
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      scrubTrackDeviceKnobLive(
        trackId: nodeName,
        deviceIdx: 0,
        paramId: 'resonance',
        normalizedValue: clamped,
        formattedValue: clamped.toStringAsFixed(2),
      );
    }
  }

  void updateActiveDeviceResonance(double val, {String? trackId}) {
    if (activeSessionRole == SessionRole.commentOnly ||
        activeSessionRole == SessionRole.readOnlyViewer) {
      return;
    }
    final clamped = val.clamp(0.0, 1.0);
    deviceChain.updateActiveDeviceResonance(clamped);
    final lensItem = _resolveScopedResonanceLens(trackId);
    final nodeName =
        trackId ?? lensItem?.ownerId ?? resolveActiveTargetNodeName();
    setLiveNodeParameter(nodeName, 'resonance', clamped);
    _webAudio.setResonance(clamped * 10.0);
    if (lensItem != null) {
      scrubInCodeValue(lensItem, clamped);
      deviceChain.updateActiveDeviceResonance(clamped);
      return;
    }
    final hasAnyTracks =
        lens.instruments.isNotEmpty ||
        (store.mixerSlice?.tracks.isNotEmpty ?? false) ||
        (store.devicesSlice?.trackDevices.isNotEmpty ?? false);
    final target =
        trackId ??
        (hasAnyTracks ? selectedInstrumentId : null) ??
        selectedArrangementTrackId ??
        '';
    if (!hasAnyTracks || target.isEmpty) {
      debugPrint(
        '[TonaStudioController] updateActiveDeviceResonance: No target track selected; aborting resonance update.',
      );
      return;
    }

    final targetTrackId = resolveTrackIdForDevice(target);
    final slice = store.devicesSlice;
    final trackEntry =
        slice?.trackDevices
            .where((t) => t.trackId == targetTrackId)
            .firstOrNull;
    final filterDevice =
        trackEntry?.devices
            .where(
              (d) =>
                  d.deviceType.toUpperCase().contains('LPF') ||
                  d.deviceType.toUpperCase().contains('FILTER') ||
                  d.deviceType.toUpperCase().contains('LADDER'),
            )
            .firstOrNull;

    if (filterDevice != null) {
      final param =
          filterDevice.params
              .where((p) => p.id == const ParamId(2))
              .firstOrNull ??
          (filterDevice.params.length > 1
              ? filterDevice.params[1]
              : filterDevice.params.firstOrNull);
      final paramId = param?.id ?? const ParamId(2);
      postIntent(
        StudioIntentSetDeviceParam(
          trackId: targetTrackId,
          deviceId: filterDevice.id,
          paramId: paramId,
          value: clamped,
        ),
      );
    } else {
      final hasMatchingDeviceType =
          trackEntry?.devices.any(
            (d) => d.deviceType.toLowerCase() == target.toLowerCase(),
          ) ??
          false;
      postIntent(
        StudioIntentSetDeviceParam(
          trackId: targetTrackId,
          deviceId: resolveDeviceIdForModule(
            target,
            targetTrackId,
            deviceIndex:
                (!hasMatchingDeviceType &&
                        (trackEntry?.devices.isNotEmpty ?? false))
                    ? 0
                    : null,
          ),
          paramId: const ParamId(2),
          value: clamped,
        ),
      );
    }
    deviceChain.updateActiveDeviceResonance(clamped);
  }

  void updateSelectedTrackResonance(double val) =>
      updateActiveDeviceResonance(val);

  InCodeValueLens? _resolveScopedReverbMixLens(String? trackId) {
    final scopedTrack =
        (trackId != null && trackId.isNotEmpty)
            ? trackId
            : ((selectedInstrumentId != null &&
                    selectedInstrumentId!.isNotEmpty)
                ? selectedInstrumentId
                : null);
    if (scopedTrack == null) {
      return _findTrackParamLens('reverb_mix') ?? _findTrackParamLens('mix');
    }
    final direct =
        _lens.inCodeValues
            .where(
              (InCodeValueLens v) =>
                  _lensValueBelongsToTrack(_lens, v, scopedTrack) &&
                  (v.paramName.toLowerCase() == 'mix' ||
                      v.paramName.toLowerCase() == 'reverb_mix'),
            )
            .firstOrNull;
    final candidate =
        direct ??
        _findTrackParamLens('reverb_mix', trackIdOverride: scopedTrack) ??
        _findTrackParamLens('mix', trackIdOverride: scopedTrack);
    return (candidate != null &&
            _lensValueBelongsToTrack(_lens, candidate, scopedTrack))
        ? candidate
        : null;
  }

  void updateActiveDeviceReverbMixLive(double val, {String? trackId}) {
    if (activeSessionRole == SessionRole.commentOnly ||
        activeSessionRole == SessionRole.readOnlyViewer) {
      return;
    }
    final clamped = val.clamp(0.0, 1.0);
    deviceChain.updateActiveDeviceReverbMixLive(clamped);
    final mixLens = _resolveScopedReverbMixLens(trackId);
    final nodeName =
        trackId ?? mixLens?.ownerId ?? resolveActiveTargetNodeName();
    setLiveNodeParameter(nodeName, 'mix', clamped);
    if (isWsSessionConnected && !isApplyingRemoteWsUpdate) {
      scrubTrackDeviceKnobLive(
        trackId: nodeName,
        deviceIdx: 0,
        paramId: 'mix',
        normalizedValue: clamped,
        formattedValue: '${(clamped * 100).round()}%',
      );
    }
  }

  void updateActiveDeviceReverbMix(double val, {String? trackId}) {
    if (activeSessionRole == SessionRole.commentOnly ||
        activeSessionRole == SessionRole.readOnlyViewer) {
      return;
    }
    final clamped = val.clamp(0.0, 1.0);
    deviceChain.updateActiveDeviceReverbMix(clamped);
    final mixLens = _resolveScopedReverbMixLens(trackId);
    final nodeName =
        trackId ?? mixLens?.ownerId ?? resolveActiveTargetNodeName();
    setLiveNodeParameter(nodeName, 'mix', clamped);
    _webAudio.setSynthParams(
      attackMs: deviceChain.activeAdsrAttackMs.toDouble(),
      decayMs: deviceChain.activeAdsrDecayMs.toDouble(),
      sustain: deviceChain.activeAdsrSustainNorm,
      releaseMs: deviceChain.activeAdsrReleaseMs.toDouble(),
      drive: deviceChain.activeDeviceDrive,
      reverbMix: clamped,
    );
    if (mixLens != null) {
      scrubInCodeValue(mixLens, clamped);
      return;
    }
    final target =
        trackId ?? selectedInstrumentId ?? selectedArrangementTrackId;
    if (target == null || target.isEmpty) return;
    final targetTrackId = resolveTrackIdForDevice(target);
    final slice = store.devicesSlice;
    final trackEntry =
        slice?.trackDevices
            .where((t) => t.trackId == targetTrackId)
            .firstOrNull;
    final reverbDevice =
        trackEntry?.devices
            .where(
              (d) =>
                  d.deviceType.toUpperCase().contains('REVERB') ||
                  d.deviceType.toUpperCase().contains('HALL'),
            )
            .firstOrNull;
    final hasMatchingDeviceType =
        trackEntry?.devices.any(
          (d) => d.deviceType.toLowerCase() == target.toLowerCase(),
        ) ??
        false;
    final deviceId =
        reverbDevice?.id ??
        resolveDeviceIdForModule(
          target,
          targetTrackId,
          deviceIndex:
              (!hasMatchingDeviceType &&
                      (trackEntry?.devices.isNotEmpty ?? false))
                  ? 0
                  : null,
        );
    final paramId = reverbDevice?.params.firstOrNull?.id ?? const ParamId(1);
    postIntent(
      StudioIntentSetDeviceParam(
        trackId: targetTrackId,
        deviceId: deviceId,
        paramId: paramId,
        value: clamped,
      ),
    );
  }

  void updateSelectedTrackReverbMix(double val) =>
      updateActiveDeviceReverbMix(val);
  void updateActiveAdsrHandle(int idx, Offset d) {
    deviceChain.updateActiveAdsrHandle(idx, d);
    final target = selectedInstrumentId ?? resolveActiveTargetNodeName();
    if (target.isEmpty) return;
    final a = deviceChain.activeAdsrAttackMs;
    final dMs = deviceChain.activeAdsrDecayMs;
    final sNorm = deviceChain.activeAdsrSustainNorm;
    final rMs = deviceChain.activeAdsrReleaseMs;
    setLiveNodeParameter(target, 'attack', a / 1000.0);
    setLiveNodeParameter(target, 'decay', dMs / 1000.0);
    setLiveNodeParameter(target, 'sustain', sNorm);
    setLiveNodeParameter(target, 'release', rMs / 1000.0);
    _webAudio.setSynthParams(
      attackMs: a.toDouble(),
      decayMs: dMs.toDouble(),
      sustain: sNorm,
      releaseMs: rMs.toDouble(),
      drive: deviceChain.activeDeviceDrive,
      reverbMix: deviceChain.activeDeviceReverbMix,
    );
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_adsr',
      'track_id': target,
      'attack_ms': a,
      'decay_ms': dMs,
      'sustain': sNorm,
      'release_ms': rMs,
    });
  }

  void _applyTrackEqLowShelfToAudioAndScript({
    required double freqHz,
    required double gainDb,
  }) {
    final target = selectedInstrumentId ?? resolveActiveTargetNodeName();
    if (target.isEmpty) return;
    final clampedFreq = freqHz.clamp(20.0, 2000.0);
    final clampedGain = gainDb.clamp(-24.0, 24.0);
    setLiveNodeParameter(target, 'low_freq', clampedFreq);
    setLiveNodeParameter(target, 'low_gain', clampedGain);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_track_eq_low_shelf',
      'track_id': target,
      'freq_hz': clampedFreq,
      'gain_db': clampedGain,
    });
  }

  void updateActiveEqLowShelfNode(Offset d) {
    deviceChain.updateActiveEqLowShelfNode(d);
    final freqHz = (deviceChain.activeEqLowShelfFreqNorm * 1000.0).clamp(
      20.0,
      1000.0,
    );
    final gainDb = (deviceChain.activeEqLowShelfGainNorm * 48.0 - 24.0).clamp(
      -24.0,
      24.0,
    );
    _applyTrackEqLowShelfToAudioAndScript(freqHz: freqHz, gainDb: gainDb);
  }

  void updateSelectedTrackEqLowShelf({
    required double freqHz,
    required double gainDb,
  }) {
    deviceChain.updateSelectedTrackEqLowShelf(freqHz: freqHz, gainDb: gainDb);
    _applyTrackEqLowShelfToAudioAndScript(freqHz: freqHz, gainDb: gainDb);
  }

  void updateActiveEqCutoffResonanceNode(Offset d) {
    deviceChain.updateActiveEqCutoffResonanceNode(d);
    final target = selectedInstrumentId ?? resolveActiveTargetNodeName();
    final cutoffHz = deviceChain.activeTrackFilterCutoffHz;
    final res = deviceChain.activeDeviceResonance;
    setLiveNodeParameter(target, 'cutoff', cutoffHz);
    setLiveNodeParameter(target, 'resonance', res);
    _webAudio.setFilterCutoff(cutoffHz);
    _webAudio.setResonance(res * 10.0);
    final prevSource = _sourceCode;
    updateActiveTrackFilterCutoffHz(cutoffHz);
    updateActiveDeviceResonance(res);
    if (_sourceCode == prevSource) {
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_track_filter_cutoff_resonance',
        'track_id': target,
        'cutoff_hz': cutoffHz,
        'resonance': res,
      });
    }
  }

  static const List<String> _kSynthWaves = <String>[
    '#saw',
    '#square',
    '#triangle',
    '#sine',
    '#wavetable',
  ];
  static const Set<String> _kWaveParams = <String>{
    'waveform',
    'wave',
    'osc',
    'osc1',
    'osc_wave',
  };

  void setSynthWaveform(String waveformId, {String? instrumentId}) {
    final cleanWave = waveformId.trim().replaceFirst('#', '').toLowerCase();
    final wave = '#$cleanWave';
    final target =
        (instrumentId != null && instrumentId.trim().isNotEmpty)
            ? instrumentId.trim()
            : (selectedInstrumentId ?? resolveActiveTargetNodeName());
    if (_kSynthWaves.contains(wave)) {
      for (
        int i = 0;
        i < _kSynthWaves.length && deviceChain.activeSynthWaveform != wave;
        i++
      ) {
        deviceChain.cycleActiveSynthWaveform();
      }
    }
    final waveIdx = math.max(0, _kSynthWaves.indexOf(wave)).toDouble();
    setLiveNodeParameter(target, 'waveform', waveIdx);
    final tagLens =
        _lens.inCodeValues
            .where(
              (v) =>
                  _lensValueBelongsToTrack(_lens, v, target) &&
                  (_kWaveParams.contains(v.paramName.toLowerCase()) ||
                      v.allowedTags.any(
                        (t) =>
                            _kSynthWaves.contains(t) ||
                            _kSynthWaves.contains('#$t'),
                      )),
            )
            .firstOrNull;
    if (tagLens != null) {
      selectInCodeTag(tagLens, wave);
    } else {
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_track_waveform',
        'track_id': target,
        'waveform': wave,
      });
    }
  }

  void cycleActiveSynthWaveform() {
    deviceChain.cycleActiveSynthWaveform();
    setSynthWaveform(deviceChain.activeSynthWaveform);
  }

  void scrubActiveWavetable2D(Offset d) {
    deviceChain.scrubActiveWavetable2D(d);
    final target = selectedInstrumentId ?? resolveActiveTargetNodeName();
    final pos = deviceChain.activeSynthWavetablePos;
    final drv = deviceChain.activeDeviceDrive;
    setLiveNodeParameter(target, 'wavetable_pos', pos);
    setLiveNodeParameter(target, 'morph', pos);
    setLiveNodeParameter(target, 'drive', drv);
    final hasDriveLens = _resolveScopedDriveLens(target) != null;
    if (hasDriveLens) {
      updateActiveDeviceDrive(drv, trackId: target);
    } else {
      deviceChain.updateActiveDeviceDrive(drv);
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_track_wavetable_2d',
        'track_id': target,
        'morph': pos,
        'drive': drv,
      });
    }
  }

  void scrubActiveReverbSpectrum2D(Offset d) {
    deviceChain.scrubActiveReverbSpectrum2D(d);
    final target = selectedInstrumentId ?? resolveActiveTargetNodeName();
    final decaySec = deviceChain.activeReverbDecaySec;
    final mix = deviceChain.activeDeviceReverbMix;
    setLiveNodeParameter(target, 'decay', decaySec);
    setLiveNodeParameter(target, 'mix', mix);
    final hasMixLens = _resolveScopedReverbMixLens(target) != null;
    if (hasMixLens) {
      updateActiveDeviceReverbMix(mix, trackId: target);
    } else {
      deviceChain.updateActiveDeviceReverbMix(mix);
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_track_reverb_2d',
        'track_id': target,
        'mix': mix,
        'decay_sec': decaySec,
      });
    }
  }

  double modulationDepthForParam(String id, {double fallback = 0.0}) =>
      deviceChain.modulationDepthForParam(id, fallback: fallback);
  double modulationExcursionForParam(String id) =>
      deviceChain.modulationExcursionForParam(id);

  // Detail Editor View Model Delegates
  String get activePianoRollExpressionLane =>
      detailEditor.activePianoRollExpressionLane;
  List<SampleChopLens> get sampleChops => detailEditor.sampleChops;
  int get selectedSampleChopIndex => detailEditor.selectedSampleChopIndex;
  List<StudioSampleCatalogEntry> get uploadedSamples =>
      detailEditor.uploadedSamples;
  List<StudioSampleCatalogEntry> get allAvailableSamples =>
      detailEditor.allAvailableSamples;
  void setActivePianoRollExpressionLane(String lane) {
    detailEditor.setActivePianoRollExpressionLane(lane);
  }

  void selectSampleChop(int idx) {
    detailEditor.selectSampleChop(idx);
    final chop = detailEditor.activeSampleChop;
    if (chop != null && chop.instrumentId.isNotEmpty) {
      _selectedInstrumentId = chop.instrumentId;
      _webAudio.setSelectedTrack(chop.instrumentId);
      deviceChain.syncFromLensAndSource(
        _lens,
        _sourceCode,
        selectedTrackId: chop.instrumentId,
      );
      _syncClipSelectionForTrackAndSection(chop.instrumentId, chop.sectionName);
      final instLine =
          _lens.instruments
              .where((i) => i.instrumentId == chop.instrumentId)
              .firstOrNull
              ?.declarationSpan
              .line;
      final line =
          instLine ??
          resolveScriptLineForUiElement(
            elementKind: 'track_header',
            trackId: chop.instrumentId,
          ) ??
          1;
      focusScriptAtLineAndBroadcast(line, trackId: chop.instrumentId);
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
    bool audition = true,
  }) {
    if (audition && noteNames != null && noteNames.isNotEmpty) {
      _sequencer.auditionSequenceNotes(
        _lens,
        _webAudio,
        seqIndex: seqIndex,
        noteNames: noteNames,
        velocity: velocity,
      );
    }
    detailEditor.updatePianoRollStep(
      seqIndex: seqIndex,
      stepIndex: stepIndex,
      pitch: pitch,
      noteNames: noteNames,
      velocity: velocity,
      durationBeats: durationBeats,
      durationSteps: durationSteps,
      probability: probability,
    );
  }

  void appendPianoRollStep({
    required int seqIndex,
    int? pitch,
    String? noteName,
    double durationBeats = 1.0,
    double velocity = 0.8,
  }) {
    if (noteName != null) {
      _sequencer.auditionSequenceNotes(
        _lens,
        _webAudio,
        seqIndex: seqIndex,
        noteNames: <String>[noteName],
        velocity: velocity,
      );
    }
    detailEditor.appendPianoRollStep(
      seqIndex: seqIndex,
      pitch: pitch,
      noteName: noteName,
      durationBeats: durationBeats,
      velocity: velocity,
    );
  }

  void transposeSequence({required int seqIndex, required int semitones}) {
    detailEditor.transposeSequence(seqIndex: seqIndex, semitones: semitones);
  }

  void setPianoRollBarCount({required int seqIndex, required int barCount}) =>
      detailEditor.setMelodicBarCount(seqIndex: seqIndex, barCount: barCount);

  static const List<String> _kPitchNames = <String>[
    'C',
    'C#',
    'D',
    'D#',
    'E',
    'F',
    'F#',
    'G',
    'G#',
    'A',
    'A#',
    'B',
  ];

  static String _midiPitchToNoteName(int pitch) {
    final clamped = pitch.clamp(0, 127);
    return '${_kPitchNames[clamped % 12]}${(clamped ~/ 12) - 1}';
  }

  void auditionNote({
    int? pitch,
    String? noteName,
    String? instrumentId,
    double velocity = 0.85,
    int durationMs = 350,
  }) {
    final resolvedNote =
        noteName ?? (pitch != null ? _midiPitchToNoteName(pitch) : null);
    final resolvedInst =
        instrumentId ??
        selectedInstrumentId ??
        _sequencer.resolveMelodicTrackId(_lens, 0);
    if (resolvedNote != null) {
      transport.recordAuditionNote(resolvedNote, velocity);
    }
    if (pitch != null) {
      MidiHardwareService.instance.sendRawBytes(<int>[
        0x90,
        pitch.clamp(0, 127),
        (velocity.clamp(0.0, 1.0) * 127.0).round().clamp(1, 127),
      ], targetDeviceId: 'AuditionOut');
    }
    final isWebSinglePath =
        kIsWeb || (webBridge != null && _webAudio.usesLookaheadScheduler);
    final durSec = (durationMs / 1000.0).clamp(0.05, 16.0).toDouble();
    var triggeredOnWebDriver = false;
    if (resolvedNote != null &&
        instrumentId == 'sub' &&
        noteName == null &&
        durationMs == 250) {
      _webAudio.playSynthNote(
        resolvedNote,
        durationSec: 0.25,
        waveform: 'sub',
        velocity: velocity,
      );
      triggeredOnWebDriver = true;
    } else if (resolvedNote != null &&
        resolvedInst != null &&
        !(noteName == null && durationMs == 250)) {
      _sequencer.auditionNote(
        _lens,
        _webAudio,
        instrumentId: resolvedInst,
        noteName: resolvedNote,
        velocity: velocity,
        durationSec: durSec,
      );
      triggeredOnWebDriver = true;
    }
    if (!(isWebSinglePath && triggeredOnWebDriver)) {
      detailEditor.auditionNote(
        pitch: pitch,
        noteName: resolvedNote ?? noteName,
        instrumentId: resolvedInst ?? instrumentId,
        velocity: velocity,
        durationMs: durationMs,
      );
    }
  }

  void updateTrackVolumeDb(String id, double db) => updateTrackVolume(id, db);

  static double normalizedToExpressionCutoffHz(double normalized) =>
      (20.0 * math.pow(1000.0, normalized.clamp(0.0, 1.0))).toDouble().clamp(
        20.0,
        20000.0,
      );

  NoteId _resolveRestSafeNoteId(MelodicSequenceLens? seq, int stepIndex) {
    final stepDur =
        (seq != null && seq.stepDurationBeats > 0.0)
            ? seq.stepDurationBeats
            : 0.25;
    final targetBeat = stepIndex * stepDur;
    final sliceNotes = store.patternEditorSlice?.notes;
    if (sliceNotes != null && sliceNotes.isNotEmpty) {
      for (final NoteEntry n in sliceNotes) {
        if ((n.start.value - targetBeat).abs() < stepDur * 0.45) {
          return n.id;
        }
      }
    }
    if (seq != null && seq.steps.isNotEmpty) {
      int nonRestOrdinal = 0;
      for (final PianoRollStep s in seq.steps) {
        if (!s.isRest && !s.isTie) {
          nonRestOrdinal++;
        }
        if (s.stepIndex == stepIndex && nonRestOrdinal > 0) {
          return NoteId(nonRestOrdinal);
        }
      }
    }
    return NoteId(stepIndex + 1);
  }

  void _syncPianoRollStepExpressionToAst({
    required int seqIndex,
    required int stepIndex,
    required String prop,
    required double val,
  }) {
    final clamped = val.clamp(0.0, 1.0);
    MelodicSequenceLens? seq;
    if (seqIndex >= 0 && seqIndex < _lens.melodicSequences.length) {
      seq = _lens.melodicSequences[seqIndex];
    } else if (_selectedMelodicSequenceIndex >= 0 &&
        _selectedMelodicSequenceIndex < _lens.melodicSequences.length) {
      seq = _lens.melodicSequences[_selectedMelodicSequenceIndex];
    } else if (_lens.melodicSequences.isNotEmpty) {
      seq = _lens.melodicSequences.first;
    }

    final instId = seq?.instrumentId ?? selectedInstrumentId ?? '1';
    final targetTrackId = resolveTrackIdForDevice(instId);
    final targetClipId = ClipId((seq?.sequenceIndex ?? seqIndex) + 1);
    final resolvedNoteId = _resolveRestSafeNoteId(seq, stepIndex);
    final normProp = prop.trim().toLowerCase();

    void emitStepLock(
      String liveParam,
      double liveVal,
      String lockParam,
      double lockVal,
    ) {
      setLiveNodeParameter(instId, liveParam, liveVal);
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_piano_roll_step_lock',
        'seq_index': seq?.sequenceIndex ?? seqIndex,
        'step_index': stepIndex,
        'param_name': lockParam,
        'value': lockVal,
      });
    }

    if (normProp == 'velocity' ||
        normProp == 'chance' ||
        normProp == 'probability') {
      final bounded = clamped.clamp(0.05, 1.0);
      final isVel = normProp == 'velocity';
      if (seq != null && stepIndex >= 0 && stepIndex < seq.steps.length) {
        final s = seq.steps[stepIndex];
        detailEditor.updatePianoRollStep(
          seqIndex: seq.sequenceIndex,
          stepIndex: stepIndex,
          noteNames: s.noteNames.isEmpty ? <String>[_lens.root] : s.noteNames,
          velocity: isVel ? bounded : s.velocity,
          durationSteps: s.durationSteps,
          probability: isVel ? s.probability : bounded,
        );
      } else if (isVel) {
        postIntent(
          StudioIntentSetNoteVelocity(
            trackId: targetTrackId,
            clipId: targetClipId,
            noteIds: <NoteId>[resolvedNoteId],
            velocity: (bounded * 127.0).round().clamp(1, 127),
          ),
        );
      } else {
        postIntent(
          StudioIntentSetNoteExpression(
            trackId: targetTrackId,
            clipId: targetClipId,
            noteId: resolvedNoteId,
            expressionKind: normProp,
            value: bounded,
          ),
        );
      }
    } else if (normProp == StudioParamKeys.cutoff || normProp == 'filter') {
      final hz = normalizedToExpressionCutoffHz(clamped);
      emitStepLock(StudioParamKeys.cutoff, hz, StudioParamKeys.cutoff, hz);
    } else if (normProp == StudioParamKeys.pan) {
      final panVal = (clamped * 2.0 - 1.0).clamp(
        StudioParamBounds.minPan,
        StudioParamBounds.maxPan,
      );
      emitStepLock(StudioParamKeys.pan, panVal, StudioParamKeys.pan, panVal);
    } else if (normProp.contains('mpe') ||
        normProp.contains(StudioParamKeys.pitch) ||
        normProp.contains('bend')) {
      final semitones = (clamped - 0.5) * StudioParamBounds.maxPitchSemitones;
      emitStepLock(StudioParamKeys.pitch, semitones, 'bend', semitones);
    } else {
      postIntent(
        StudioIntentSetNoteExpression(
          trackId: targetTrackId,
          clipId: targetClipId,
          noteId: resolvedNoteId,
          expressionKind: normProp,
          value: clamped,
        ),
      );
    }
  }

  void _dispatchValidatedSeqEvent(int seqIndex, Map<String, dynamic> event) {
    if (seqIndex < 0 || seqIndex >= _lens.melodicSequences.length) return;
    dispatchStudioEvent(event);
  }

  void upsertPolyphonicPianoRollNote({
    required int seqIndex,
    required int stepIndex,
    required String noteName,
    double? velocity,
    double? durationSteps,
    int? ratchet,
    double? nudgeBeats,
    String? paramLocks,
    bool audition = true,
  }) {
    if (seqIndex < 0 || seqIndex >= _lens.melodicSequences.length) return;
    if (audition) {
      auditionNote(
        instrumentId: _lens.melodicSequences[seqIndex].instrumentId,
        noteName: noteName,
        velocity: velocity ?? 0.85,
      );
    }
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'upsert_polyphonic_note',
      'seq_index': seqIndex,
      'step_index': stepIndex,
      'note_name': noteName,
      if (velocity != null) 'velocity': velocity,
      if (durationSteps != null) 'duration_steps': durationSteps,
      if (ratchet != null) 'ratchet': ratchet,
      if (nudgeBeats != null) 'nudge_beats': nudgeBeats,
      if (paramLocks != null) 'param_locks': paramLocks,
    });
  }

  void updatePolyphonicPianoRollNoteFields({
    required int seqIndex,
    required int stepIndex,
    required int pitchMidi,
    double? velocity,
    double? durationSteps,
    int? ratchet,
    double? nudgeBeats,
  }) => _dispatchValidatedSeqEvent(seqIndex, <String, dynamic>{
    'event_kind': 'update_polyphonic_note_fields',
    'seq_index': seqIndex,
    'step_index': stepIndex,
    'pitch_midi': pitchMidi,
    if (velocity != null) 'velocity': velocity,
    if (durationSteps != null) 'duration_steps': durationSteps,
    if (ratchet != null) 'ratchet': ratchet,
    if (nudgeBeats != null) 'nudge_beats': nudgeBeats,
  });

  void removePolyphonicPianoRollNote({
    required int seqIndex,
    required int stepIndex,
    required int pitchMidi,
  }) => _dispatchValidatedSeqEvent(seqIndex, <String, dynamic>{
    'event_kind': 'remove_polyphonic_note',
    'seq_index': seqIndex,
    'step_index': stepIndex,
    'pitch_midi': pitchMidi,
  });

  void clearPolyphonicPianoRollStep({
    required int seqIndex,
    required int stepIndex,
  }) => _dispatchValidatedSeqEvent(seqIndex, <String, dynamic>{
    'event_kind': 'sync_polyphonic_step',
    'seq_index': seqIndex,
    'step_index': stepIndex,
    'notes': const <Map<String, Object?>>[],
    'probability': 1.0,
  });

  void setPianoRollGridDivision({required int seqIndex, required String grid}) {
    detailEditor.setPianoRollGridDivision(grid);
    _dispatchValidatedSeqEvent(seqIndex, <String, dynamic>{
      'event_kind': 'set_melodic_grid_division',
      'seq_index': seqIndex,
      'grid': grid,
    });
  }

  void setPianoRollStepNudge({
    required int seqIndex,
    required int stepIndex,
    int? pitchMidi,
    required double nudgeBeats,
  }) => _dispatchValidatedSeqEvent(seqIndex, <String, dynamic>{
    'event_kind': 'set_step_micro_timing_nudge',
    'seq_index': seqIndex,
    'step_index': stepIndex,
    if (pitchMidi != null) 'pitch_midi': pitchMidi,
    'nudge_beats': nudgeBeats,
  });

  void setPianoRollStepRatchet({
    required int seqIndex,
    required int stepIndex,
    int? pitchMidi,
    required int ratchet,
  }) => _dispatchValidatedSeqEvent(seqIndex, <String, dynamic>{
    'event_kind': 'set_step_melodic_ratchet',
    'seq_index': seqIndex,
    'step_index': stepIndex,
    if (pitchMidi != null) 'pitch_midi': pitchMidi,
    'ratchet': ratchet.clamp(1, 8),
  });

  /// Commits the rolling 4-bar timed retroactive MIDI buffer via Rust SSOT (`record_polyphonic_midi_notes`),
  /// preserving exact held durations and (when unquantized) sub-step micro-timing (`M39.8`).
  void commitTimedRetroactiveMidiCapture({int? seqIndex}) {
    final notes = detailEditor.drainTimedRetroactiveMidiNotes();
    if (notes.isEmpty || _lens.melodicSequences.isEmpty) return;
    final resolvedIdx = (seqIndex ?? _selectedMelodicSequenceIndex).clamp(
      0,
      _lens.melodicSequences.length - 1,
    );
    final seq = _lens.melodicSequences[resolvedIdx];
    final payloadNotes = <Map<String, Object>>[
      for (final n in notes)
        <String, Object>{
          'midi': n.midi,
          'start_beat': n.startBeat,
          'duration_beats': n.durationBeats,
          'velocity': n.velocity,
        },
    ];
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'commit_timed_retroactive_midi',
      'seq_index': resolvedIdx,
      'track_id': seq.instrumentId,
      'notes': payloadNotes,
      'note_count': notes.length,
      'record_mode': detailEditor.midiRecordMode.name,
      'quantize': detailEditor.midiRecordQuantizeEnabled,
    });
  }

  /// Resolves or materializes a section-scoped drum pattern via Rust `add_drum_voice` when [patternIndex] is `-1` (`M41.10c`).
  int ensureMaterializedDrumPatternIndex({
    required int patternIndex,
    String? instrumentId,
    String? sectionName,
  }) {
    if (patternIndex >= 0 && patternIndex < _lens.drumPatterns.length) {
      return patternIndex;
    }
    final inst = (instrumentId ?? '').trim();
    if (inst.isEmpty) return -1;
    final cleanSec = (sectionName ?? '').replaceAll('#', '').trim();
    bool matches(DrumPatternLens p) =>
        p.instrumentId.toLowerCase() == inst.toLowerCase() &&
        (cleanSec.isEmpty ||
            p.sectionName.replaceAll('#', '').trim().toLowerCase() ==
                cleanSec.toLowerCase());
    final existing = _lens.drumPatterns.where(matches).firstOrNull;
    if (existing != null) return existing.patternIndex;
    final secIdx = _lens.sections.indexWhere(
      (s) =>
          s.name.replaceAll('#', '').trim().toLowerCase() ==
          cleanSec.toLowerCase(),
    );
    addDrumVoice(sectionIndex: secIdx >= 0 ? secIdx : 0, voiceName: inst);
    return _lens.drumPatterns.where(matches).firstOrNull?.patternIndex ?? -1;
  }

  /// Scrubs Drum Matrix `Swing` live at 60 FPS across active drum/sequencer nodes without mutating `.vs` (`M41.10c`).
  void scrubDrumPatternSwingLive({
    required double swing,
    List<String>? activeVoiceIds,
  }) {
    final swingVal = swing.clamp(0.0, 1.0);
    final prev = _lastLiveDrumSwingExpando[this];
    if (prev != null && (prev - swingVal).abs() < 1e-4) return;
    _lastLiveDrumSwingExpando[this] = swingVal;
    detailEditor.setDrumPatternSwingState(swingVal);
    final sourceIds =
        (activeVoiceIds != null && activeVoiceIds.isNotEmpty)
            ? activeVoiceIds
            : <String>[for (final p in _lens.drumPatterns) p.instrumentId];
    final targets = <String>{};
    for (final raw in sourceIds) {
      final clean = raw.trim();
      if (clean.isEmpty) continue;
      targets.add(clean);
      final dot = clean.indexOf('.');
      if (dot > 0) targets.add(clean.substring(0, dot));
    }
    for (final voiceId in targets) {
      setLiveNodeParameter(voiceId, 'swing', swingVal);
    }
  }

  void clearDrumSwingLiveScrubCache() => _lastLiveDrumSwingExpando[this] = null;

  /// Pushes an ephemeral live [TonaDocumentLens] schedule directly to the running Web Audio / sequencer engine (`M41.10c`).
  void syncLiveLookaheadLensSchedule(
    TonaDocumentLens liveLens, {
    String? activeSection,
  }) {
    _webAudio.syncSchedule(
      _sequencer.buildLookaheadScheduleJson(
        liveLens,
        activeSection: activeSection ?? telemetryNotifier.value.activeSection,
        sampleChops: sampleChops,
      ),
    );
  }

  void setDrumPatternBars({
    required int patternIndex,
    required int bars,
    String? instrumentId,
    String? sectionName,
  }) {
    final clampedBars = bars.clamp(1, 8);
    detailEditor.setDrumPatternBarCount(clampedBars);
    final idx = ensureMaterializedDrumPatternIndex(
      patternIndex: patternIndex,
      instrumentId: instrumentId,
      sectionName: sectionName,
    );
    if (idx < 0 || idx >= _lens.drumPatterns.length) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_drum_pattern_bars',
      'pattern_index': idx,
      'bars': clampedBars,
    });
  }

  void setExtendedDrumStep({
    required int patternIndex,
    required int stepIndex,
    DrumStepState? state,
    double? velocity,
    double? probability,
    int? subdivision,
    bool? isFlam,
    String? instrumentId,
    String? sectionName,
  }) {
    final idx = ensureMaterializedDrumPatternIndex(
      patternIndex: patternIndex,
      instrumentId: instrumentId,
      sectionName: sectionName,
    );
    if (idx < 0 || idx >= _lens.drumPatterns.length) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_extended_drum_step',
      'pattern_index': idx,
      'step_index': stepIndex,
      if (state != null) 'state': state.wireValue,
      if (velocity != null) 'velocity': velocity,
      if (probability != null) 'probability': probability,
      if (subdivision != null) 'subdivision': subdivision,
      if (isFlam != null) 'is_flam': isFlam,
    });
  }

  void setDrumStepFlam({
    required int patternIndex,
    required int stepIndex,
    required bool isFlam,
    String? instrumentId,
    String? sectionName,
  }) {
    final idx = ensureMaterializedDrumPatternIndex(
      patternIndex: patternIndex,
      instrumentId: instrumentId,
      sectionName: sectionName,
    );
    if (idx < 0 || idx >= _lens.drumPatterns.length) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_drum_step_flam',
      'pattern_index': idx,
      'step_index': stepIndex,
      'is_flam': isFlam,
    });
  }

  void setDrumPatternSwing({
    required int patternIndex,
    required double swing,
    String? instrumentId,
    String? sectionName,
  }) {
    _lastLiveDrumSwingExpando[this] = null;
    detailEditor.setDrumPatternSwingState(swing);
    final idx = ensureMaterializedDrumPatternIndex(
      patternIndex: patternIndex,
      instrumentId: instrumentId,
      sectionName: sectionName,
    );
    if (idx < 0 || idx >= _lens.drumPatterns.length) return;
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_drum_pattern_swing',
      'pattern_index': idx,
      'swing': swing,
    });
  }

  /// Sets the canonical song `groove: #tag` template (`#straight`, `#vintage_swing`, `#dilla`, etc.) via Rust SSOT (`M39.8`).
  void setDrumGrooveTemplate(String grooveTag) {
    detailEditor.setDrumGrooveTemplateState(grooveTag);
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_drum_groove_template',
      'groove_tag': grooveTag,
    });
  }

  /// Binds an audio sample directly to pad [padIndex] (`0..15`) on a `DrumRack` via Rust SSOT (`M39.8`).
  void bindDrumRackPadSample({
    required String rackId,
    required int padIndex,
    required String samplePath,
    int? chokeGroup,
  }) {
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'bind_drum_rack_pad_sample',
      'rack_id': rackId,
      'pad_index': padIndex,
      'sample_path': samplePath,
      if (chokeGroup != null) 'choke_group': chokeGroup,
    });
  }

  /// Updates per-pad gain, pan, tune, and/or choke group (`0..4`) on a `DrumRack` via Rust SSOT (`M39.8`).
  void setDrumRackPadParams({
    required String rackId,
    required int padIndex,
    double? gain,
    double? pan,
    double? tune,
    int? chokeGroup,
  }) {
    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'set_drum_rack_pad_param',
      'rack_id': rackId,
      'pad_index': padIndex,
      if (gain != null) 'gain': gain,
      if (pan != null) 'pan': pan,
      if (tune != null) 'tune': tune,
      if (chokeGroup != null) 'choke_group': chokeGroup,
    });
  }
}
