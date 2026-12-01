part of 'piano_roll_and_drums_panel.dart';

/// Deterministic strum direction cycling modes for Piano Roll chord steps (`M40.5`).
enum PianoRollStrumDirection {
  up('Up', 'up'),
  down('Down', 'down'),
  alternate('Alt', 'alternate');

  const PianoRollStrumDirection(this.label, this.wireSlug);
  final String label;
  final String wireSlug;

  PianoRollStrumDirection get next =>
      PianoRollStrumDirection.values[(index + 1) %
          PianoRollStrumDirection.values.length];
}

/// Maps a single [PolyphonicPitchSpec] to a Rust `PianoRollNoteEdit` JSON payload.
Map<String, Object?> _encodePolyPitchEdit(PolyphonicPitchSpec p) =>
    <String, Object?>{
      'note_name': p.noteName,
      'velocity': p.velocity.clamp(0.01, 1.0),
      'duration_steps': p.durationSteps.clamp(0.125, 128.0),
      if (p.ratchet > 1) 'ratchet': p.ratchet.clamp(1, 8),
      if (p.nudgeBeats.abs() >= 0.001)
        'nudge_beats': p.nudgeBeats.clamp(-0.45, 0.45),
      if (p.paramLocks != null && p.paramLocks!.trim().isNotEmpty)
        'param_locks': p.paramLocks!.trim(),
    };

/// Canonical Rust-SSOT atomic polyphonic note & expressive Piano Roll mutators (`M40.5`).
///
/// Every method dispatches a single canonical `event_kind` to the Rust `tonalang` /
/// `tona_studio_wasm` engine so multi-note edits, chord strums, `fast_rands` humanization,
/// legato extensions, and continuous expression/CC curves commit in **one** undo step.
extension TonaStudioControllerPianoRollExpressiveExt on TonaStudioController {
  /// Atomically moves and/or transposes one or more polyphonic notes in **1** undo step.
  void movePolyphonicPianoRollNotes({
    required int seqIndex,
    required List<
      ({
        int fromStep,
        int fromMidi,
        int toStep,
        int deltaSemitones,
        double? nudgeBeats,
      })
    >
    moves,
  }) {
    if (moves.isEmpty) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'move_polyphonic_notes',
      'seq_index': seqIndex,
      'moves': <Map<String, Object?>>[
        for (final m in moves)
          <String, Object?>{
            'from_step': m.fromStep,
            'from_midi': m.fromMidi.clamp(0, 127),
            'to_step': m.toStep,
            'delta_semitones': m.deltaSemitones,
            if (m.nudgeBeats != null)
              'nudge_beats': m.nudgeBeats!.clamp(-0.45, 0.45),
          },
      ],
    });
  }

  /// Atomically deletes one or more polyphonic notes in **1** undo step while preserving siblings.
  void deletePolyphonicPianoRollNotes({
    required int seqIndex,
    required List<({int stepIndex, int pitchMidi})> targets,
  }) {
    if (targets.isEmpty) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'delete_polyphonic_notes',
      'seq_index': seqIndex,
      'targets': <Map<String, Object?>>[
        for (final t in targets)
          <String, Object?>{
            'step_index': t.stepIndex,
            'pitch_midi': t.pitchMidi.clamp(0, 127),
          },
      ],
    });
  }

  /// Atomically resizes independent durations for one or more polyphonic notes in **1** undo step.
  void resizePolyphonicPianoRollNotes({
    required int seqIndex,
    required List<({int stepIndex, int pitchMidi, double durationSteps})>
    resizes,
  }) {
    if (resizes.isEmpty) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'resize_polyphonic_notes',
      'seq_index': seqIndex,
      'resizes': <Map<String, Object?>>[
        for (final r in resizes)
          <String, Object?>{
            'step_index': r.stepIndex,
            'pitch_midi': r.pitchMidi.clamp(0, 127),
            'duration_steps': r.durationSteps.clamp(0.125, 128.0),
          },
      ],
    });
  }

  /// Atomically pastes/inserts one or more polyphonic notes across steps in **1** undo step.
  void pastePolyphonicPianoRollNotes({
    required int seqIndex,
    required List<({int stepIndex, PolyphonicPitchSpec note})> inserts,
  }) {
    if (inserts.isEmpty) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'paste_polyphonic_notes',
      'seq_index': seqIndex,
      'inserts': <Map<String, Object?>>[
        for (final ins in inserts)
          <String, Object?>{
            'step_index': ins.stepIndex,
            'note': _encodePolyPitchEdit(ins.note),
          },
      ],
    });
  }

  /// Applies deterministic Rust `fast_rands` velocity & micro-timing (`nudge:`) humanization in **1** undo step.
  void humanizeMelodicSequence({
    required int seqIndex,
    double timingBeats = 0.025,
    double velocityAmount = 0.08,
    int seed = 42,
    List<(int, int)> selectedOnly = const <(int, int)>[],
  }) {
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'humanize_melodic_sequence',
      'seq_index': seqIndex,
      'timing_beats': timingBeats.clamp(0.0, 0.45),
      'velocity_amount': velocityAmount.clamp(0.0, 0.5),
      'seed': seed,
      if (selectedOnly.isNotEmpty)
        'selected_only': <List<int>>[
          for (final sel in selectedOnly) <int>[sel.$1, sel.$2.clamp(0, 127)],
        ],
    });
  }

  /// Applies progressive per-voice micro-timing `nudge:` strum to chord steps in **1** undo step.
  void strumMelodicSequence({
    required int seqIndex,
    double spreadBeats = 0.06,
    PianoRollStrumDirection direction = PianoRollStrumDirection.up,
    double velocityRamp = -0.08,
    List<int> targetSteps = const <int>[],
  }) {
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'strum_melodic_sequence',
      'seq_index': seqIndex,
      'spread_beats': spreadBeats.clamp(0.0, 0.45),
      'direction': direction.wireSlug,
      'velocity_ramp': velocityRamp.clamp(-0.5, 0.5),
      if (targetSteps.isNotEmpty) 'target_steps': targetSteps,
    });
  }

  /// Extends active note durations cleanly to the next pitched onset (`Legato`) in **1** undo step.
  void legatoMelodicSequence({
    required int seqIndex,
    double gapSteps = 0.0,
    double maxDurationSteps = 16.0,
    List<int> targetSteps = const <int>[],
  }) {
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'legato_melodic_sequence',
      'seq_index': seqIndex,
      'gap_steps': gapSteps.clamp(0.0, 0.5),
      'max_duration_steps': maxDurationSteps.clamp(0.5, 128.0),
      if (targetSteps.isNotEmpty) 'target_steps': targetSteps,
    });
  }

  /// Applies a batch of continuous note-expression / MIDI CC points in **1** undo step.
  void applyExpressionCurveToSequence({
    required int seqIndex,
    required String lane,
    required List<({int stepIndex, double normalizedValue})> points,
  }) {
    if (points.isEmpty) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'apply_expression_curve_to_sequence',
      'seq_index': seqIndex,
      'lane': lane,
      'points': <Map<String, Object?>>[
        for (final pt in points)
          <String, Object?>{
            'step_index': pt.stepIndex,
            'normalized_value': pt.normalizedValue.clamp(0.0, 1.0),
          },
      ],
    });
  }

  /// Surgically updates frequency, gain, Q, and/or filter shape (`hpf`, `low_shelf`, `bell`,
  /// `notch`, `high_shelf`, `lpf`) on a track's 4-band `.eq(...)` in `.tona` source (`M40.5`).
  void updateTrackEqBand({
    required String trackId,
    required String band,
    double? freqHz,
    double? gainDb,
    double? q,
    String? shape,
  }) {
    final cleanTrack = trackId.trim();
    if (cleanTrack.isEmpty) return;
    dispatchStudioEvent(<String, Object?>{
      'event_kind': 'update_track_eq_band',
      'track_id': cleanTrack,
      'band': band,
      if (freqHz != null) 'freq_hz': freqHz,
      if (gainDb != null) 'gain_db': gainDb,
      if (q != null) 'q': q,
      if (shape != null && shape.trim().isNotEmpty) 'shape': shape.trim(),
    });
  }

  /// Sets a per-cell `(sceneIndex, trackId)` follow action in Rust SSOT without clobbering
  /// sibling tracks in the same scene (`M40.5`).
  void setCellFollowAction(
    int sceneIndex,
    String trackId,
    String followAction, {
    int repeats = 1,
  }) {
    final secName =
        (sceneIndex >= 0 && sceneIndex < lens.sections.length)
            ? lens.sections[sceneIndex].name
            : null;
    live.setCellFollowAction(
      sceneIndex,
      trackId,
      followAction,
      sectionName: secName,
      repeats: repeats,
    );
    notifyStudioChanged();
  }

  /// Reads the Rust-derived per-cell follow action label (`'next'`, `'repeat'`, `'random'`,
  /// `'first'`, `'stop'`, `'back'`) for `(sceneIndex, trackId)`, or `null` if unset.
  String? cellFollowActionFor(int sceneIndex, String trackId) {
    final key = '$sceneIndex:${trackId.trim().toLowerCase()}';
    return live.cellFollowActions[key] ??
        store.liveSlice?.cellFollowActions[key];
  }
}

extension _PianoRollExpressivePart on _PianoRollTouchStudioState {
  /// Atomically moves/transposes ONE note inside the same step or to another step
  /// (and optional off-grid `nudge:`) in **1** Rust edit / **1** undo step.
  void _atomicMoveSingleNote({
    required MelodicSequenceLens seq,
    required int fromStep,
    required int fromMidi,
    required int toStep,
    required int deltaSemitones,
    double? replacementNudgeBeats,
  }) {
    if (fromStep < 0 || fromStep >= seq.steps.length || toStep < 0) {
      return;
    }
    controller.movePolyphonicPianoRollNotes(
      seqIndex: seq.sequenceIndex,
      moves: <
        ({
          int fromStep,
          int fromMidi,
          int toStep,
          int deltaSemitones,
          double? nudgeBeats,
        })
      >[
        (
          fromStep: fromStep,
          fromMidi: fromMidi,
          toStep: toStep,
          deltaSemitones: deltaSemitones,
          nudgeBeats: replacementNudgeBeats,
        ),
      ],
    );
  }

  /// Applies deterministic Rust `fast_rands` timing (`nudge:`) & velocity humanization to
  /// selected notes (or all active notes in [activeSeq] when nothing is selected).
  void _applyHumanizeToSequence(MelodicSequenceLens activeSeq) {
    if (activeSeq.steps.isEmpty) return;
    final hasAnyNotes = activeSeq.steps.any(
      (PianoRollStep st) => !st.isRest && !st.isTie && st.pitches.isNotEmpty,
    );
    if (!hasAnyNotes) return;
    final stepBeats =
        activeSeq.stepDurationBeats > 0.0 ? activeSeq.stepDurationBeats : 0.25;
    final maxNudge = math.min(0.032, stepBeats * 0.28);
    const double maxVelDelta = 0.08;
    _humanizeSeedCounter++;
    final seed = 104729 + _humanizeSeedCounter * 7919;
    final selectedOnly = <(int, int)>[];
    for (final key in _selectedNoteKeys) {
      final parts = key.split('_');
      if (parts.length < 3) continue;
      final s = int.tryParse(parts[1]);
      final midi = PolyphonicPianoRollCodec.parseNoteNameToMidi(
        parts.sublist(2).join('_'),
      );
      if (s != null && midi != null && s >= 0 && s < activeSeq.steps.length) {
        selectedOnly.add((s, midi));
      }
    }
    controller.humanizeMelodicSequence(
      seqIndex: activeSeq.sequenceIndex,
      timingBeats: maxNudge,
      velocityAmount: maxVelDelta,
      seed: seed,
      selectedOnly: selectedOnly,
    );
    final affectedSteps =
        selectedOnly.isNotEmpty
            ? selectedOnly.map(((int, int) e) => e.$1).toSet().length
            : activeSeq.steps
                .where((PianoRollStep st) => !st.isRest && !st.isTie)
                .length;
    controller.setHoverInfo(
      'Humanized $affectedSteps step(s) (±${(maxVelDelta * 100).round()}% vel · ±${(maxNudge * 1000).round()}m beats)',
    );
  }

  /// Applies progressive per-voice micro-timing `nudge:` strum to chord steps in [activeSeq].
  void _applyStrumToSequence(MelodicSequenceLens activeSeq) {
    if (activeSeq.steps.isEmpty) return;
    final chordSteps = <int>[
      for (int s = 0; s < activeSeq.steps.length; s++)
        if (!activeSeq.steps[s].isRest &&
            !activeSeq.steps[s].isTie &&
            activeSeq.steps[s].pitches.length >= 2)
          s,
    ];
    if (chordSteps.isEmpty) {
      controller.setHoverInfo('Strum requires a chord (2+ stacked notes)');
      return;
    }
    final stepBeats =
        activeSeq.stepDurationBeats > 0.0 ? activeSeq.stepDurationBeats : 0.25;
    final spread = math.min(0.06, stepBeats * 0.36);
    final dir = _strumDirection;
    _refreshPianoRollState(() => _strumDirection = _strumDirection.next);
    controller.strumMelodicSequence(
      seqIndex: activeSeq.sequenceIndex,
      spreadBeats: spread,
      direction: dir,
      velocityRamp: -0.06,
      targetSteps: chordSteps,
    );
    controller.setHoverInfo(
      'Strummed ${chordSteps.length} chord(s) (${dir.label}, ${(spread * 1000).round()}m beats)',
    );
  }

  /// Extends every active note's duration to connect cleanly to the next pitched onset (`Legato`).
  void _applyLegatoToSequence(MelodicSequenceLens activeSeq) {
    final activeIndices = <int>[
      for (int s = 0; s < activeSeq.steps.length; s++)
        if (!activeSeq.steps[s].isRest &&
            !activeSeq.steps[s].isTie &&
            activeSeq.steps[s].pitches.isNotEmpty)
          s,
    ];
    if (activeIndices.isEmpty) return;
    controller.legatoMelodicSequence(
      seqIndex: activeSeq.sequenceIndex,
      gapSteps: 0.0,
      maxDurationSteps: 16.0,
    );
    controller.setHoverInfo(
      'Applied Legato across ${activeIndices.length} step(s)',
    );
  }
}
