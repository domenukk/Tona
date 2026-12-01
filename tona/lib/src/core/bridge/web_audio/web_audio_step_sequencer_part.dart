part of 'web_audio_driver.dart';

/// Optional interface for audio drivers supporting non-mutating full-sample preview (`M41.4`).
abstract class WebAudioDriverSamplePreviewSink {
  void previewSample(String sampleName, {double maxDurationSec = 4.0});
}

/// Non-mutating sample preview extension on [WebAudioDriver] (`M41.4`).
extension WebAudioDriverSamplePreviewExtension on WebAudioDriver {
  void previewSample(String sampleName, {double maxDurationSec = 4.0}) {
    final clean = sampleName.trim();
    if (clean.isEmpty) return;
    final clampedDur = maxDurationSec.clamp(0.05, 4.0).toDouble();
    if (this case final WebAudioDriverSamplePreviewSink sink) {
      sink.previewSample(clean, maxDurationSec: clampedDur);
      return;
    }
    playSampleSlice(
      clean,
      sliceIndex: 0,
      sliceCount: 1,
      startRatio: 0.0,
      endRatio: 1.0,
      durationSec: clampedDur,
      pitchSemitones: 0.0,
      cutoffHz: 18000.0,
      resonanceQ: 0.707,
      velocity: 0.85,
    );
  }
}

extension WebAudioStepSequencerScheduleExt on WebAudioStepSequencer {
  /// Builds the JSON schedule consumed by `TonbandBridge.setSchedule` in `tonband.js`.
  String buildLookaheadScheduleJson(
    TonaDocumentLens lens, {
    String? activeSection,
    List<SampleChopLens> sampleChops = const <SampleChopLens>[],
  }) {
    final resolvedBpm = lens.bpm > 20.0 ? lens.bpm : 128.0;
    final beatSec = 60.0 / resolvedBpm;
    final totalBeats =
        lens.sections.isNotEmpty
            ? (lens.sections.last.startBeat + lens.sections.last.durationBeats)
                .clamp(16.0, 512.0)
            : 16.0;

    var activeDrums = lens.drumPatterns
        .where(
          (DrumPatternLens p) =>
              _matchesActiveSection(lens, p.sectionName, activeSection),
        )
        .toList(growable: false);
    if (activeDrums.isEmpty && lens.drumPatterns.isNotEmpty) {
      activeDrums = lens.drumPatterns;
    }

    var activeSeqs = lens.melodicSequences
        .where(
          (MelodicSequenceLens s) =>
              _matchesActiveSection(lens, s.sectionName, activeSection),
        )
        .toList(growable: false);
    if (activeSeqs.isEmpty && lens.melodicSequences.isNotEmpty) {
      activeSeqs = lens.melodicSequences;
    }

    var activeSamplers = sampleChops
        .where(
          (SampleChopLens c) =>
              _matchesActiveSection(lens, c.sectionName, activeSection),
        )
        .toList(growable: false);
    if (activeSamplers.isEmpty && sampleChops.isNotEmpty) {
      activeSamplers = sampleChops;
    }

    final map = <String, dynamic>{
      'bpm': resolvedBpm,
      'totalBeats': totalBeats,
      'drums': activeDrums
          .map((DrumPatternLens p) {
            final (gain, pan, isMuted) = resolveInstrumentMix(p.instrumentId);
            return <String, dynamic>{
              'instrumentId': p.instrumentId,
              'voice': resolveDrumVoice(lens, p.instrumentId),
              'gain': gain,
              'pan': pan,
              'muted': isMuted,
              'steps': p.steps
                  .map(
                    (DrumStepCell c) => <String, dynamic>{
                      'active': c.state != DrumStepState.off,
                      'velocity': (c.velocity > 0.0
                              ? c.velocity
                              : c.state.defaultVelocity)
                          .clamp(0.05, 1.0),
                      'subdivision': c.subdivision.clamp(1, 8),
                    },
                  )
                  .toList(growable: false),
            };
          })
          .toList(growable: false),
      'synths': activeSeqs
          .map((MelodicSequenceLens s) {
            final stepsPerElem = (s.stepDurationBeats / 0.25).round().clamp(
              1,
              16,
            );
            final wf = resolveInstrumentWaveform(lens, s.instrumentId);
            final (gain, pan, isMuted) = resolveInstrumentMix(s.instrumentId);
            return <String, dynamic>{
              'instrumentId': s.instrumentId,
              'waveform': wf,
              'stepsPerElem': stepsPerElem,
              'gain': gain,
              'pan': pan,
              'muted': isMuted,
              'steps': s.steps
                  .map(
                    (PianoRollStep st) => <String, dynamic>{
                      'isRest': st.isRest,
                      'isTie': st.isTie,
                      'durationSec': (st.durationSteps *
                              s.stepDurationBeats *
                              beatSec)
                          .clamp(0.08, 4.0),
                      'velocity': st.velocity.clamp(0.05, 1.0),
                      'notes': st.pitches
                          .map((PianoRollPitch pt) => pt.noteName)
                          .toList(growable: false),
                    },
                  )
                  .toList(growable: false),
            };
          })
          .toList(growable: false),
      'samplers': activeSamplers
          .map((SampleChopLens c) {
            final (gain, pan, isMuted) = resolveInstrumentMix(c.instrumentId);
            return <String, dynamic>{
              'instrumentId': c.instrumentId,
              'sampleName': c.samplePath,
              'sliceCount': c.sliceCount,
              'startRatio': c.startRatio,
              'endRatio': c.endRatio,
              'pitchSemitones': c.pitchSemitones,
              'cutoffHz': c.cutoffHz,
              'resonanceQ': c.resonanceQ * 5.0,
              'filterType': c.filterMode.webAudioType,
              'gain': gain,
              'pan': pan,
              'muted': isMuted,
              'steps': c.steps
                  .map(
                    (SampleChopStep st) => <String, dynamic>{
                      'isRest': st.isRest,
                      'sliceIndex': st.sliceIndex,
                      'repeat': st.repeatCount,
                      'isReversed': st.isReversed,
                      'pitchSemitones': st.pitchSemitones,
                      'velocity': st.velocity,
                      'durationSteps': 1.0,
                    },
                  )
                  .toList(growable: false),
            };
          })
          .toList(growable: false),
    };
    return jsonEncode(map);
  }

  /// Triggers a dedicated non-mutating Browser Instrument/Drum preview voice (`M41.10b`).
  void previewInstrument(
    WebAudioDriver driver, {
    required String slug,
    String noteName = 'C4',
    double velocity = 0.85,
    double durationSec = 0.5,
  }) {
    final cleanSlug = slug.trim();
    if (cleanSlug.isEmpty) return;
    final cleanNote = noteName.trim().isEmpty ? 'C4' : noteName.trim();
    driver.previewInstrument(
      cleanSlug,
      note: cleanNote,
      velocity: velocity.clamp(0.05, 1.0).toDouble(),
      durationSec: durationSec.clamp(0.05, 4.0).toDouble(),
    );
  }

  /// Auditions edited or appended notes on a Piano Roll sequence using its instrument waveform.
  void auditionSequenceNotes(
    TonaDocumentLens lens,
    WebAudioDriver driver, {
    required int seqIndex,
    required List<String> noteNames,
    required double velocity,
  }) {
    if (noteNames.isEmpty) return;
    final instId = resolveMelodicTrackId(lens, seqIndex);
    if (instId == null || instId.isEmpty) return;
    final wf = resolveInstrumentWaveform(lens, instId);
    final vel = velocity.clamp(0.05, 1.0);
    for (final note in noteNames) {
      driver.playSynthNote(note, velocity: vel, waveform: wf);
    }
  }

  /// Auditions a single note or drum voice on [instrumentId] using its track ID or drum voice.
  void auditionNote(
    TonaDocumentLens lens,
    WebAudioDriver driver, {
    required String instrumentId,
    required String noteName,
    required double velocity,
    double durationSec = 0.35,
  }) {
    if (instrumentId.isEmpty) return;
    final vel = velocity.clamp(0.05, 1.0);
    final lower = instrumentId.toLowerCase();
    final inst =
        lens.instruments
            .where((InstrumentRoutingLens i) => i.instrumentId == instrumentId)
            .firstOrNull;
    final rawMod = inst?.moduleType ?? '';
    final isClapPlugin =
        rawMod == 'Clap' ||
        rawMod == 'ClapPlugin' ||
        lower.contains('tonarack_clap') ||
        lower.contains('clap_plugin') ||
        lower.contains('clapplugin') ||
        lower.contains('.clap');
    final isDrumRack =
        rawMod == 'DrumRack' ||
        lens.drumRacks.any(
          (DrumRackLens r) => r.instrumentId.toLowerCase() == lower,
        );
    final isDrum =
        !isDrumRack &&
        (lens.drumPatterns.any(
              (DrumPatternLens p) => p.instrumentId == instrumentId,
            ) ||
            (inst != null &&
                (rawMod.toLowerCase().contains('drum') ||
                    rawMod == 'ClapSynth')) ||
            lower.contains('kick') ||
            lower.contains('snare') ||
            lower.contains('hat') ||
            lower.contains('tom') ||
            lower.contains('rim') ||
            lower.contains('cowbell') ||
            lower.contains('cymbal') ||
            lower == 'studio_drum_kit' ||
            lower == 'drum_sub_core' ||
            (lower.contains('clap') && !isClapPlugin));
    if (isDrum) {
      final drumSlug =
          inst != null
              ? resolveDrumVoice(lens, instrumentId)
              : instrumentId.trim();
      driver.playDrum(drumSlug, velocity: vel);
      return;
    }
    final targetHint =
        instrumentId.trim().isNotEmpty
            ? instrumentId.trim()
            : resolveInstrumentWaveform(lens, instrumentId);
    driver.playSynthNote(
      noteName,
      durationSec: durationSec.clamp(0.05, 16.0).toDouble(),
      velocity: vel,
      waveform: targetHint,
    );
  }

  /// Auditions a toggled drum step using its resolved drum voice.
  void auditionDrumStep(
    TonaDocumentLens lens,
    WebAudioDriver driver, {
    required int patternIndex,
    required DrumStepState state,
    required double velocity,
  }) {
    if (state == DrumStepState.off) return;
    final instId = resolveDrumTrackId(lens, patternIndex);
    if (instId == null || instId.isEmpty) return;
    final voice = resolveDrumVoice(lens, instId);
    final vel = (velocity > 0.0 ? velocity : state.defaultVelocity).clamp(
      0.05,
      1.0,
    );
    driver.playDrum(voice, velocity: vel);
  }

  /// Auditions a sample slice through its resonant filter.
  void auditionSampleSlice(
    SampleChopLens chop,
    WebAudioDriver driver, {
    required int sliceIndex,
    int repeatCount = 1,
    bool isReversed = false,
    double stepPitchSemitones = 0.0,
    double velocity = 0.92,
  }) {
    if (sliceIndex < 0) return;
    driver.playSampleSlice(
      chop.samplePath,
      sliceIndex: sliceIndex,
      sliceCount: chop.sliceCount,
      startRatio: chop.startRatio,
      endRatio: chop.endRatio,
      pitchSemitones: chop.pitchSemitones + stepPitchSemitones,
      cutoffHz: chop.cutoffHz,
      resonanceQ: chop.resonanceQ * 5.0,
      velocity: velocity.clamp(0.05, 1.0),
      repeatCount: repeatCount.clamp(1, 8),
      isReversed: isReversed,
      filterType: chop.filterMode.webAudioType,
    );
  }

  /// Evaluates the current telemetry beat and triggers any 16th-note step boundaries
  /// across [lens.drumPatterns], [lens.melodicSequences], and [sampleChops].
  void onTelemetryTick(
    TonaDocumentLens lens,
    RuntimeTelemetryFrame telemetry,
    WebAudioDriver driver, {
    required bool isPlaying,
    List<SampleChopLens> sampleChops = const <SampleChopLens>[],
  }) {
    if (!isPlaying) {
      _lastTriggeredStep16 = -1;
      return;
    }
    if (driver.usesLookaheadScheduler) {
      if (_lastScheduledSection != telemetry.activeSection) {
        syncLensParameters(
          lens,
          driver,
          activeSection: telemetry.activeSection,
          sampleChops: sampleChops,
        );
      }
      return;
    }

    final step16 = (telemetry.currentBeat * 4.0).floor();
    if (step16 == _lastTriggeredStep16) {
      return;
    }

    final loopSteps16 = (telemetry.loopLengthBeats * 4.0).round().clamp(
      16,
      2048,
    );
    if (_lastTriggeredStep16 < 0) {
      _lastTriggeredStep16 = step16;
      _triggerStep(lens, telemetry.activeSection, step16, driver, sampleChops);
      return;
    }

    // Catch up across all 16th-note steps that elapsed since the last tick
    // (guarantees zero skipped drum/synth steps even under heavy UI frame stalls).
    int diff = (step16 - _lastTriggeredStep16) % loopSteps16;
    if (diff < 0) diff += loopSteps16;
    final stepsToFire = diff.clamp(1, 16);
    for (int i = 1; i <= stepsToFire; i++) {
      final s = (_lastTriggeredStep16 + i) % loopSteps16;
      _triggerStep(lens, telemetry.activeSection, s, driver, sampleChops);
    }
    _lastTriggeredStep16 = step16;
  }

  void _triggerStep(
    TonaDocumentLens lens,
    String? activeSection,
    int step16,
    WebAudioDriver driver,
    List<SampleChopLens> sampleChops,
  ) {
    final stepBeat = step16 * 0.25;
    // 1. Trigger active drum patterns
    var activeDrums = lens.drumPatterns
        .where(
          (DrumPatternLens p) =>
              _matchesActiveSection(lens, p.sectionName, activeSection),
        )
        .toList(growable: false);
    if (activeDrums.isEmpty && lens.drumPatterns.isNotEmpty) {
      activeDrums = lens.drumPatterns;
    }
    for (final pattern in activeDrums) {
      if (pattern.steps.isEmpty) continue;
      final (gain, _, isMuted) = resolveInstrumentMix(
        pattern.instrumentId,
        atBeat: stepBeat,
      );
      if (isMuted || gain <= 0.0005) continue;
      final cell = pattern.steps[step16 % pattern.steps.length];
      if (cell.state != DrumStepState.off) {
        final rawVel = (cell.velocity > 0.0
                ? cell.velocity
                : cell.state.defaultVelocity)
            .clamp(0.05, 1.0);
        final vel = (rawVel * gain).clamp(0.05, 1.0);
        final voice = resolveDrumVoice(lens, pattern.instrumentId);
        final subdiv = cell.subdivision.clamp(1, 8);
        for (int sub = 0; sub < subdiv; sub++) {
          driver.playDrum(
            voice,
            velocity: sub == 0 ? vel : (vel * 0.78).clamp(0.05, 1.0),
          );
        }
      }
    }

    // 2. Trigger active melodic sequences
    var activeSeqs = lens.melodicSequences
        .where(
          (MelodicSequenceLens s) =>
              _matchesActiveSection(lens, s.sectionName, activeSection),
        )
        .toList(growable: false);
    if (activeSeqs.isEmpty && lens.melodicSequences.isNotEmpty) {
      activeSeqs = lens.melodicSequences;
    }
    final resolvedBpm = lens.bpm > 20.0 ? lens.bpm : 128.0;
    final beatSec = 60.0 / resolvedBpm;

    for (final seq in activeSeqs) {
      if (seq.steps.isEmpty) continue;
      final (gain, _, isMuted) = resolveInstrumentMix(
        seq.instrumentId,
        atBeat: stepBeat,
      );
      if (isMuted || gain <= 0.0005) continue;
      final stepsPerElem = (seq.stepDurationBeats / 0.25).round().clamp(1, 16);
      if (step16 % stepsPerElem != 0) continue;
      final seqStepIdx = (step16 ~/ stepsPerElem) % seq.steps.length;
      final step = seq.steps[seqStepIdx];
      if (step.isRest || step.isTie || step.pitches.isEmpty) continue;

      final waveform = resolveInstrumentWaveform(lens, seq.instrumentId);
      final durSec = (step.durationSteps * seq.stepDurationBeats * beatSec)
          .clamp(0.08, 4.0);
      final vel = (step.velocity * gain).clamp(0.05, 1.0);
      for (final pitch in step.pitches) {
        driver.playSynthNote(
          pitch.noteName,
          durationSec: durSec,
          waveform: waveform,
          velocity: vel,
        );
      }
    }

    // 3. Trigger active sample chop sequences
    var activeSamplers = sampleChops
        .where(
          (SampleChopLens c) =>
              _matchesActiveSection(lens, c.sectionName, activeSection),
        )
        .toList(growable: false);
    if (activeSamplers.isEmpty && sampleChops.isNotEmpty) {
      activeSamplers = sampleChops;
    }
    for (final chop in activeSamplers) {
      if (chop.steps.isEmpty) continue;
      final (gain, _, isMuted) = resolveInstrumentMix(
        chop.instrumentId,
        atBeat: stepBeat,
      );
      if (isMuted || gain <= 0.0005) continue;
      final step = chop.steps[step16 % chop.steps.length];
      if (step.isRest) continue;
      auditionSampleSlice(
        chop,
        driver,
        sliceIndex: step.sliceIndex,
        repeatCount: step.repeatCount,
        isReversed: step.isReversed,
        stepPitchSemitones: step.pitchSemitones,
        velocity: (step.velocity * gain).clamp(0.05, 1.0),
      );
    }
  }
}
