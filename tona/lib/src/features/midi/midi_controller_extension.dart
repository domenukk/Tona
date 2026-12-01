import 'dart:math' as math;

import 'package:collection/collection.dart';
import 'package:flutter/foundation.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/models/studio_models.dart';
import '../../core/view_models/detail_editor_view_model.dart';
import '../../core/widgets/tactile_log_fader.dart';
import '../../core/widgets/tactile_rotary_knob.dart';
import 'midi_hardware_service.dart';
import 'midi_learn_manager.dart';
import 'midi_models.dart';

final class _ActiveMidiNoteRecord {
  const _ActiveMidiNoteRecord({
    required this.beat,
    required this.timeMs,
    required this.instrumentId,
    required this.velocity,
    this.recordedSeqIndex,
    this.recordedStepIndex,
    this.recordedNotes,
    this.stepDurationBeats = 0.25,
    this.nudgeBeats = 0.0,
  });

  final double beat;
  final int timeMs;
  final String instrumentId;
  final double velocity;
  final int? recordedSeqIndex;
  final int? recordedStepIndex;
  final List<String>? recordedNotes;
  final double stepDurationBeats;
  final double nudgeBeats;
}

final Map<int, _ActiveMidiNoteRecord> _activeMidiNoteStarts =
    <int, _ActiveMidiNoteRecord>{};
final Expando<bool> _sustainPedalDownByController = Expando<bool>(
  'midiSustainPedalDown',
);
final Expando<Set<int>> _sustainedHeldPitchesByController = Expando<Set<int>>(
  'midiSustainedHeldPitches',
);
final Expando<Set<String>> _replaceClearedBarsByController =
    Expando<Set<String>>('midiReplaceClearedBars');

/// Extension methods on [TonaStudioController] providing first-class MIDI integration:
/// note previews, pad triggering, live quantized pattern recording, and hardware MIDI Learn bindings.
extension TonaStudioMidiExtension on TonaStudioController {
  static String _normSectionName(String raw) =>
      raw.trim().replaceFirst('#', '').toLowerCase();

  double get _effectiveMidiBeat {
    final tpBeat = transport.playheadBeat;
    final notifyBeat = telemetryNotifier.value.currentBeat;
    final telBeat = telemetry.currentBeat;
    if (tpBeat <= 0.0) {
      return math.max(notifyBeat, telBeat);
    }
    if ((notifyBeat - telBeat).abs() > 1e-6) {
      return math.max(tpBeat, notifyBeat);
    }
    return tpBeat;
  }

  /// Whether hardware MIDI Learn overlay mode is active.
  bool get midiLearnActive =>
      preferencesViewModel.midiLearnManager.isLearnModeActive ||
      MidiLearnManager.instance.isLearnModeActive;

  /// Sets hardware MIDI Learn overlay mode.
  set midiLearnActive(bool active) {
    final prefMgr = preferencesViewModel.midiLearnManager;
    prefMgr.setLearnMode(active);
    if (!identical(prefMgr, MidiLearnManager.instance)) {
      MidiLearnManager.instance.setLearnMode(active);
    }
  }

  /// Toggles hardware MIDI Learn overlay mode.
  void toggleMidiLearn() {
    final prefMgr = preferencesViewModel.midiLearnManager;
    final next = !prefMgr.isLearnModeActive;
    prefMgr.toggleLearnMode(next);
    if (!identical(prefMgr, MidiLearnManager.instance)) {
      MidiLearnManager.instance.toggleLearnMode(next);
    }
  }

  /// Whether live recording into active patterns is currently armed during playback.
  bool get isLiveRecordingActive =>
      (transport.isPlaying || _effectiveMidiBeat > 0.0) &&
      (xyMorphRecordArmed || arrangementTrackStrips.any((s) => s.isArmed));

  /// Plays a preview note on the currently selected or armed instrument track.
  void playPreviewNote({
    required int pitch,
    double velocity = 0.85,
    String? noteName,
    double? freqHz,
  }) {
    final name = noteName ?? MidiNote.midiToNoteName(pitch);
    final armedTrack =
        arrangementTrackStrips
            .where((s) => s.isArmed)
            .map((s) => s.trackId)
            .firstOrNull;
    final targetInst =
        selectedInstrumentId ??
        armedTrack ??
        (lens.instruments.isNotEmpty
            ? lens.instruments.first.instrumentId
            : null);

    if (targetInst == null) {
      return;
    }

    // If selected instrument is a drum machine or sampler, trigger corresponding pad
    final instMod =
        lens.instruments
            .where((i) => i.instrumentId == targetInst)
            .firstOrNull
            ?.moduleType
            .toLowerCase() ??
        '';
    final lowerId = targetInst.toLowerCase();
    final isClapPlugin =
        instMod == 'clap' ||
        instMod == 'clapplugin' ||
        lowerId.contains('tonarack_clap') ||
        lowerId.contains('clap_plugin') ||
        lowerId.contains('clapplugin');
    final isDrumTrack =
        !isClapPlugin &&
        (instMod.contains('drum') ||
            instMod.contains('sampler') ||
            lowerId.contains('drum') ||
            lowerId.contains('kick') ||
            lowerId.contains('snare') ||
            lowerId.contains('hat') ||
            lowerId.contains('sampler'));

    if (isDrumTrack) {
      final padIdx = (pitch - 36).clamp(0, 15);
      triggerLivePad(padIdx, velocity: velocity);
      return;
    }

    final preAuditionBeat = _effectiveMidiBeat;
    final preAuditionSection =
        (telemetryNotifier.value.activeSection != null &&
                telemetryNotifier.value.activeSection!.isNotEmpty)
            ? telemetryNotifier.value.activeSection
            : telemetry.activeSection;

    // Single audio trigger via auditionNote (eliminates duplicate webAudio.playSynthNote trigger).
    auditionNote(
      instrumentId: targetInst,
      pitch: pitch,
      noteName: name,
      velocity: velocity,
      durationMs: 350,
    );
    if ((transport.playheadBeat - preAuditionBeat).abs() > 1e-4) {
      transport.updateTelemetryBeat(preAuditionBeat);
    }
    if (preAuditionSection != null && preAuditionSection.isNotEmpty) {
      telemetryNotifier.value = telemetryNotifier.value.copyWith(
        activeSection: preAuditionSection,
        currentBeat: preAuditionBeat,
      );
    }

    // Always record into rolling 4-bar timed retroactive capture buffer (transport playing OR free-running)
    final nowMs = DateTime.now().millisecondsSinceEpoch;
    detailEditor.recordTimedRetroactiveNoteOn(
      midi: pitch,
      noteName: name,
      startBeat: preAuditionBeat,
      velocity: velocity,
      startTimeMs: nowMs,
      instrumentId: targetInst,
    );

    // Live quantized or unquantized (Overdub / Replace) recording into active section pattern
    ({
      int seqIndex,
      int stepIndex,
      List<String> notes,
      double stepDur,
      double nudgeBeats,
    })?
    recordedStep;
    if (isLiveRecordingActive) {
      recordedStep = _recordQuantizedNoteStep(
        targetInst: targetInst,
        pitch: pitch,
        noteName: name,
        velocity: velocity,
        beatOverride: preAuditionBeat,
        sectionOverride: preAuditionSection,
      );
    }

    // Track active note start & recorded step metadata for sustained note_off duration update
    _sustainedHeldPitchesByController[this]?.remove(pitch);
    _activeMidiNoteStarts[pitch] = _ActiveMidiNoteRecord(
      beat: preAuditionBeat,
      timeMs: nowMs,
      instrumentId: targetInst,
      velocity: velocity,
      recordedSeqIndex: recordedStep?.seqIndex,
      recordedStepIndex: recordedStep?.stepIndex,
      recordedNotes: recordedStep?.notes,
      stepDurationBeats: recordedStep?.stepDur ?? 0.25,
      nudgeBeats: recordedStep?.nudgeBeats ?? 0.0,
    );
  }

  /// Handles hardware CC64 sustain pedal press/release by holding note-offs until pedal up.
  void handleHardwareSustainPedal({required bool pressed, int channel = 1}) {
    _sustainPedalDownByController[this] = pressed;
    if (!pressed) {
      final held = _sustainedHeldPitchesByController[this];
      if (held != null && held.isNotEmpty) {
        final toRelease = List<int>.from(held);
        held.clear();
        for (final int p in toRelease) {
          stopPreviewNote(pitch: p);
        }
      }
    }
  }

  /// Handles hardware CC1 mod wheel modulation (`0.0..1.0`) routed to real synth DSP ports.
  void handleHardwareModWheel({required double normalized, int channel = 1}) {
    final norm = normalized.clamp(0.0, 1.0);
    final targetInst = resolveActiveTargetNodeName();
    if (targetInst.isEmpty) return;
    setLiveNodeParameter(targetInst, 'vibrato_depth', norm * 0.6);
    setLiveNodeParameter(targetInst, 'vibrato_rate', norm > 0.01 ? 5.5 : 0.0);
    setLiveNodeParameter(targetInst, 'timbre', norm);
    recordLiveAutomationSample('$targetInst.timbre', norm);
  }

  /// Handles hardware PitchBend (`-1.0..1.0`) routed to real synth `pitch` scale factor (`2^(±2st/12)`).
  void handleHardwarePitchBend({
    required double pitchBendNormalized,
    int channel = 1,
  }) {
    final bend = pitchBendNormalized.clamp(-1.0, 1.0);
    final targetInst = resolveActiveTargetNodeName();
    if (targetInst.isEmpty) return;
    final pitchScale =
        math
            .pow(
              2.0,
              (bend * StudioParamBounds.defaultPitchBendSemitones) / 12.0,
            )
            .toDouble();
    setLiveNodeParameter(targetInst, StudioParamKeys.pitch, pitchScale);
    recordLiveAutomationSample(
      '$targetInst.${StudioParamKeys.pitch}',
      pitchScale,
    );
  }

  /// Binds hardware PitchBend, CC64 sustain pedal, and CC1 mod wheel callbacks cleanly.
  void bindExtendedHardwareMidiControls([MidiLearnManager? manager]) {
    final managers = <MidiLearnManager>{
      if (manager != null) manager,
      preferencesViewModel.midiLearnManager,
      MidiLearnManager.instance,
    };
    for (final MidiLearnManager m in managers) {
      m.onPitchBend = (double bendNorm, int channel) {
        handleHardwarePitchBend(
          pitchBendNormalized: bendNorm,
          channel: channel,
        );
      };
      m.onSustainPedal = (bool pressed, int channel) {
        handleHardwareSustainPedal(pressed: pressed, channel: channel);
      };
      m.onModWheel = (double norm, int channel) {
        handleHardwareModWheel(normalized: norm, channel: channel);
      };
    }
  }

  /// Stops a preview note on the currently selected track and dispatches real note-off release.
  void stopPreviewNote({required int pitch, String? noteName}) {
    if (_sustainPedalDownByController[this] ?? false) {
      (_sustainedHeldPitchesByController[this] ??= <int>{}).add(pitch);
      return;
    }
    final name = noteName ?? MidiNote.midiToNoteName(pitch);
    final startInfo = _activeMidiNoteStarts.remove(pitch);
    final armedTrack =
        arrangementTrackStrips
            .where((s) => s.isArmed)
            .map((s) => s.trackId)
            .firstOrNull;
    final targetInst =
        startInfo?.instrumentId ??
        selectedInstrumentId ??
        armedTrack ??
        (lens.instruments.isNotEmpty
            ? lens.instruments.first.instrumentId
            : null);

    if (targetInst == null) {
      return;
    }

    // Complete timed retroactive capture duration from real note_off timing
    final endBeat = _effectiveMidiBeat;
    detailEditor.completeTimedRetroactiveNoteOff(
      midi: pitch,
      endBeat: endBeat,
      bpm: transport.bpm,
    );

    // Compute sustained duration from beat progression or wall-clock elapsed ms
    double durationBeats = 0.25;
    if (startInfo != null) {
      final beatDelta = endBeat - startInfo.beat;
      if (beatDelta > 0.01) {
        durationBeats = beatDelta.clamp(0.125, 32.0);
      } else {
        final elapsedSec =
            (DateTime.now().millisecondsSinceEpoch - startInfo.timeMs) / 1000.0;
        final bpm = transport.bpm.clamp(20.0, 300.0);
        durationBeats = (elapsedSec * (bpm / 60.0)).clamp(0.125, 32.0);
      }
    }

    // If this note was recorded into a step, update ONLY its independent durationSteps in .tona
    // without clobbering sibling polyphonic notes!
    if (startInfo != null &&
        startInfo.recordedSeqIndex != null &&
        startInfo.recordedStepIndex != null) {
      final stepDur =
          startInfo.stepDurationBeats > 0.0
              ? startInfo.stepDurationBeats
              : 0.25;
      final rawSteps = (durationBeats / stepDur).clamp(0.25, 32.0);
      final targetSteps =
          detailEditor.midiRecordQuantizeEnabled
              ? ((rawSteps * 4.0).round() / 4.0).clamp(0.25, 32.0)
              : ((rawSteps * 100.0).round() / 100.0).clamp(0.25, 32.0);
      if (targetSteps > 1.05 || !detailEditor.midiRecordQuantizeEnabled) {
        updatePolyphonicPianoRollNoteFields(
          seqIndex: startInfo.recordedSeqIndex!,
          stepIndex: startInfo.recordedStepIndex!,
          pitchMidi: pitch,
          durationSteps: targetSteps,
          nudgeBeats:
              startInfo.nudgeBeats.abs() >= 0.001 ? startInfo.nudgeBeats : null,
        );
      }
    }

    webAudio.noteOff(name);

    MidiHardwareService.instance.sendRawBytes(<int>[
      0x80,
      pitch.clamp(0, 127),
      0,
    ], targetDeviceId: 'AuditionOut');

    if (!kIsWeb) {
      dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'note_off',
        'instrument_id': targetInst,
        'pitch': pitch,
        'note_name': name,
        'duration_beats': durationBeats,
        'timestamp_ms': DateTime.now().millisecondsSinceEpoch,
      });
    }
  }

  /// Triggers a live performance pad (0..15) with the given velocity.
  void triggerLivePad(int padIndex, {double velocity = 0.85}) {
    final clampedIdx = padIndex.clamp(0, 15);
    final drumTypes = <String>[
      'kick',
      'snare',
      'clap',
      'rim',
      'hat_closed',
      'hat_open',
      'pedal_hat',
      'crash',
      'tom_lo',
      'tom_mid',
      'tom_hi',
      'ride',
      'sub_stab',
      'chord_1',
      'chord_2',
      'vocal_chop',
    ];
    final drumType = drumTypes[clampedIdx];

    try {
      webAudio.playDrum(drumType, velocity: velocity);
    } catch (e, stackTrace) {
      debugPrint(
        '[TonaStudioMidiExtension] WebAudio playDrum failed: $e\n$stackTrace',
      );
    }

    final drumCandidates =
        lens.instruments
            .where(
              (i) =>
                  i.moduleType == 'Drum' ||
                  i.moduleType == 'DrumMachine' ||
                  i.moduleType == 'DrumRack' ||
                  i.moduleType == 'Sample' ||
                  i.moduleType == 'Sampler' ||
                  i.instrumentId.toLowerCase().contains('drum') ||
                  i.instrumentId.toLowerCase().contains('kick'),
            )
            .map((i) => i.instrumentId)
            .toList();
    final targetInst =
        (selectedInstrumentId != null &&
                drumCandidates.contains(selectedInstrumentId))
            ? selectedInstrumentId
            : (drumCandidates.firstOrNull ??
                selectedInstrumentId ??
                arrangementTrackStrips
                    .where((s) => s.isArmed)
                    .map((s) => s.trackId)
                    .firstOrNull);

    if (targetInst == null) {
      return;
    }

    final preAuditionBeat = _effectiveMidiBeat;
    final preAuditionSection =
        (telemetryNotifier.value.activeSection != null &&
                telemetryNotifier.value.activeSection!.isNotEmpty)
            ? telemetryNotifier.value.activeSection
            : telemetry.activeSection;

    final isPercussionPad = clampedIdx < 12;
    if (!isPercussionPad || drumCandidates.contains(targetInst)) {
      auditionNote(
        instrumentId: targetInst,
        pitch: 36 + clampedIdx,
        velocity: velocity,
        durationMs: 250,
      );
    }
    if ((transport.playheadBeat - preAuditionBeat).abs() > 1e-4) {
      transport.updateTelemetryBeat(preAuditionBeat);
    }
    if (preAuditionSection != null && preAuditionSection.isNotEmpty) {
      telemetryNotifier.value = telemetryNotifier.value.copyWith(
        activeSection: preAuditionSection,
        currentBeat: preAuditionBeat,
      );
    }

    if (isLiveRecordingActive) {
      _recordQuantizedDrumStep(
        targetInst: targetInst,
        padIndex: clampedIdx,
        drumType: drumType,
        velocity: velocity,
        beatOverride: preAuditionBeat,
        sectionOverride: preAuditionSection,
      );
    }
  }

  /// Resets the Replace-mode cleared-bar cache (e.g. when starting a fresh take).
  void resetMidiReplaceTakeCache() {
    _replaceClearedBarsByController[this]?.clear();
  }

  ({
    int seqIndex,
    int stepIndex,
    List<String> notes,
    double stepDur,
    double nudgeBeats,
  })?
  _recordQuantizedNoteStep({
    required String targetInst,
    required int pitch,
    required String noteName,
    required double velocity,
    double? beatOverride,
    String? sectionOverride,
  }) {
    final notifySec = telemetryNotifier.value.activeSection;
    final sectionFromTelemetry =
        (sectionOverride != null && sectionOverride.isNotEmpty)
            ? sectionOverride
            : ((notifySec != null && notifySec.isNotEmpty)
                ? notifySec
                : telemetry.activeSection);
    final activeSection =
        (sectionFromTelemetry != null && sectionFromTelemetry.isNotEmpty)
            ? sectionFromTelemetry
            : (lens.sections.isNotEmpty ? lens.sections.first.name : 'global');
    final normActiveSec = _normSectionName(activeSection);

    final seq =
        lens.melodicSequences.firstWhereOrNull(
          (s) =>
              s.instrumentId == targetInst &&
              _normSectionName(s.sectionName) == normActiveSec,
        ) ??
        lens.melodicSequences.firstWhereOrNull(
          (s) => s.instrumentId == targetInst,
        );

    final currentBeat = beatOverride ?? _effectiveMidiBeat;
    final stepDur =
        (seq != null && seq.stepDurationBeats > 0)
            ? seq.stepDurationBeats
            : 0.25;
    final totalSteps =
        (seq != null && seq.steps.isNotEmpty) ? seq.steps.length : 16;
    final rawStepF = currentBeat / stepDur;
    final nearestStep = rawStepF.round();
    final stepIndex = nearestStep % totalSteps;
    final quantize = detailEditor.midiRecordQuantizeEnabled;
    final double nudgeBeats =
        quantize
            ? 0.0
            : ((rawStepF - nearestStep) * stepDur).clamp(-0.45, 0.45);
    final recordMode = detailEditor.midiRecordMode;

    ({
      int seqIndex,
      int stepIndex,
      List<String> notes,
      double stepDur,
      double nudgeBeats,
    })?
    recorded;
    if (seq != null) {
      if (recordMode == MidiRecordMode.replace) {
        final barSteps = (4.0 / stepDur).round().clamp(1, totalSteps);
        final barIdx = stepIndex ~/ barSteps;
        final barKey = '${seq.sequenceIndex}:$barIdx';
        final cleared = (_replaceClearedBarsByController[this] ??= <String>{});
        if (!cleared.contains(barKey)) {
          cleared.add(barKey);
          final rangeStart = barIdx * barSteps;
          final rangeEnd = math.min(totalSteps, rangeStart + barSteps);
          for (int s = rangeStart; s < rangeEnd; s++) {
            clearPolyphonicPianoRollStep(
              seqIndex: seq.sequenceIndex,
              stepIndex: s,
            );
          }
        }
      }

      upsertPolyphonicPianoRollNote(
        seqIndex: seq.sequenceIndex,
        stepIndex: stepIndex,
        noteName: noteName,
        velocity: velocity,
        durationSteps: 1.0,
        nudgeBeats: nudgeBeats.abs() >= 0.001 ? nudgeBeats : null,
        audition: false,
      );
      final updatedSeq =
          seq.sequenceIndex < lens.melodicSequences.length
              ? lens.melodicSequences[seq.sequenceIndex]
              : seq;
      final existingStep =
          (stepIndex >= 0 && stepIndex < updatedSeq.steps.length)
              ? updatedSeq.steps[stepIndex]
              : null;
      final existingNotes =
          existingStep != null
              ? existingStep.pitches.map((p) => p.noteName).toList()
              : <String>[noteName];
      final updatedNotes = <String>{...existingNotes, noteName}.toList();
      recorded = (
        seqIndex: seq.sequenceIndex,
        stepIndex: stepIndex,
        notes: updatedNotes,
        stepDur: stepDur,
        nudgeBeats: nudgeBeats,
      );
    } else {
      transport.recordAuditionNote(noteName, velocity);
    }

    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'live_midi_recorded_step',
      'instrument_id': targetInst,
      'pitch': pitch,
      'note_name': noteName,
      'velocity': velocity,
      'beat': currentBeat,
      'step_index': stepIndex,
      'nudge_beats': nudgeBeats,
      'record_mode': recordMode.name,
      'quantize': quantize,
      'timestamp_ms': DateTime.now().millisecondsSinceEpoch,
    });
    return recorded;
  }

  void _recordQuantizedDrumStep({
    required String targetInst,
    required int padIndex,
    required String drumType,
    required double velocity,
    double? beatOverride,
    String? sectionOverride,
  }) {
    final notifySec = telemetryNotifier.value.activeSection;
    final sectionFromTelemetry =
        (sectionOverride != null && sectionOverride.isNotEmpty)
            ? sectionOverride
            : ((notifySec != null && notifySec.isNotEmpty)
                ? notifySec
                : telemetry.activeSection);
    final activeSection =
        (sectionFromTelemetry != null && sectionFromTelemetry.isNotEmpty)
            ? sectionFromTelemetry
            : (lens.sections.isNotEmpty ? lens.sections.first.name : 'global');
    final normActiveSec = _normSectionName(activeSection);

    final drumPattern =
        lens.drumPatterns.firstWhereOrNull(
          (p) =>
              (p.instrumentId == targetInst ||
                  p.instrumentId.toLowerCase().contains(drumType)) &&
              _normSectionName(p.sectionName) == normActiveSec,
        ) ??
        lens.drumPatterns.firstWhereOrNull(
          (p) =>
              p.instrumentId == targetInst ||
              p.instrumentId.toLowerCase().contains(drumType),
        );

    final currentBeat = beatOverride ?? _effectiveMidiBeat;
    final totalSteps =
        (drumPattern != null && drumPattern.steps.isNotEmpty)
            ? drumPattern.steps.length
            : 16;
    final stepIndex = ((currentBeat / 0.25).round()) % totalSteps;

    if (drumPattern != null) {
      setDrumStep(
        patternIndex: drumPattern.patternIndex,
        trackIndex: padIndex,
        stepIndex: stepIndex,
        state: DrumStepState.accent,
        velocity: velocity,
      );
    } else {
      transport.recordAuditionNote(drumType, velocity);
    }

    dispatchStudioEvent(<String, dynamic>{
      'event_kind': 'live_drum_recorded_step',
      'instrument_id': targetInst,
      'pad_index': padIndex,
      'drum_type': drumType,
      'velocity': velocity,
      'beat': currentBeat,
      'step_index': stepIndex,
      'timestamp_ms': DateTime.now().millisecondsSinceEpoch,
    });
  }

  /// Registers standard DAW mixer and transport targets in [MidiLearnManager].
  void registerStandardMidiLearnTargets() {
    bindExtendedHardwareMidiControls();
    final prefLearn = preferencesViewModel.midiLearnManager;
    final singletonLearn = MidiLearnManager.instance;
    void registerOnManagers(MidiLearnTarget target) {
      prefLearn.registerTarget(target);
      if (!identical(prefLearn, singletonLearn)) {
        singletonLearn.registerTarget(target);
      }
    }

    // Master Volume
    registerOnManagers(
      MidiLearnTarget(
        id: 'master:volume',
        label: 'Master Volume',
        category: 'Master',
        minValue: -60.0,
        maxValue: 6.0,
        defaultValue: 0.0,
        currentValueGetter: () => masterVolumeDb,
        normalizedToValueMapper:
            (double n) => TactileLogFader.normalizedTravelToDb(
              n,
              minDb: -60.0,
              maxDb: 6.0,
            ),
        valueToNormalizedMapper:
            (double db) => TactileLogFader.dbToNormalizedTravel(
              db,
              minDb: -60.0,
              maxDb: 6.0,
            ),
        onValueChanged: (double val) => setMasterVolumeDb(val),
      ),
    );

    // Global BPM
    registerOnManagers(
      MidiLearnTarget(
        id: 'transport:bpm',
        label: 'Global BPM',
        category: 'Transport',
        minValue: 40.0,
        maxValue: 260.0,
        defaultValue: 120.0,
        currentValueGetter: () => transport.bpm,
        onValueChanged: (double val) => setBpm(val),
      ),
    );

    // Filter Cutoff
    registerOnManagers(
      MidiLearnTarget(
        id: 'master:filter_cutoff',
        label: 'Filter Cutoff',
        category: 'Filter',
        minValue: 20.0,
        maxValue: 20000.0,
        defaultValue: 2000.0,
        currentValueGetter: () => activeTrackFilterCutoffHz,
        normalizedToValueMapper:
            (double n) => TactileRotaryKnob.normalizedToValue(
              n,
              20.0,
              20000.0,
              isLogarithmic: true,
            ),
        valueToNormalizedMapper:
            (double hz) => TactileRotaryKnob.valueToNormalized(
              hz,
              20.0,
              20000.0,
              isLogarithmic: true,
            ),
        onValueChanged: (double val) {
          updateActiveTrackFilterCutoffHz(val);
          try {
            webAudio.setFilterCutoff(val);
          } catch (e, stackTrace) {
            debugPrint(
              '[TonaStudioMidiExtension] WebAudio setFilterCutoff failed: $e\n$stackTrace',
            );
          }
        },
      ),
    );

    // Register active track strip volume and pan targets
    for (final strip in arrangementTrackStrips) {
      final trackId = strip.trackId;
      final fallbackVol = strip.volumeDb;
      final fallbackPan = strip.pan;
      registerOnManagers(
        MidiLearnTarget(
          id: 'track:$trackId:volume',
          label: '${strip.name} Volume',
          category: 'Tracks',
          minValue: -60.0,
          maxValue: 6.0,
          defaultValue: fallbackVol,
          currentValueGetter:
              () =>
                  arrangementTrackStrips
                      .where((s) => s.trackId == trackId)
                      .firstOrNull
                      ?.volumeDb ??
                  fallbackVol,
          normalizedToValueMapper:
              (double n) => TactileLogFader.normalizedTravelToDb(
                n,
                minDb: -60.0,
                maxDb: 6.0,
              ),
          valueToNormalizedMapper:
              (double db) => TactileLogFader.dbToNormalizedTravel(
                db,
                minDb: -60.0,
                maxDb: 6.0,
              ),
          onValueChanged: (double val) => updateTrackVolume(trackId, val),
        ),
      );
      registerOnManagers(
        MidiLearnTarget(
          id: 'track:$trackId:pan',
          label: '${strip.name} Pan',
          category: 'Tracks',
          minValue: -1.0,
          maxValue: 1.0,
          defaultValue: fallbackPan,
          currentValueGetter:
              () =>
                  arrangementTrackStrips
                      .where((s) => s.trackId == trackId)
                      .firstOrNull
                      ?.pan ??
                  fallbackPan,
          onValueChanged: (double val) => updateTrackPan(trackId, val),
        ),
      );
    }
  }
}
