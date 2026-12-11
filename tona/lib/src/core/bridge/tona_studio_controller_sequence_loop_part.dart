part of 'tona_studio_controller.dart';

extension TonaStudioControllerSequenceAndLoopExt on TonaStudioController {
  static const String _harmonyTrackId = 'harmony';

  String _normSeqSection(String? raw) =>
      (raw ?? '').replaceFirst('#', '').trim().toLowerCase();

  int _resolveDefaultPlayableMelodicSequenceIndex(
    List<MelodicSequenceLens> seqs, {
    bool resetToFirst = false,
  }) {
    final baseIndex =
        resetToFirst
            ? 0
            : _selectedMelodicSequenceIndex.clamp(0, seqs.length - 1);
    if (seqs[baseIndex].instrumentId != _harmonyTrackId) {
      return baseIndex;
    }
    final instIds = <String>{
      for (final inst in _lens.instruments) inst.instrumentId,
    };
    final preferredWithSteps = seqs.indexWhere(
      (s) =>
          s.instrumentId != _harmonyTrackId &&
          instIds.contains(s.instrumentId) &&
          s.steps.length >= 2,
    );
    if (preferredWithSteps >= 0) return preferredWithSteps;
    final preferredInst = seqs.indexWhere(
      (s) =>
          s.instrumentId != _harmonyTrackId && instIds.contains(s.instrumentId),
    );
    if (preferredInst >= 0) return preferredInst;
    final firstNonHarmony = seqs.indexWhere(
      (s) => s.instrumentId != _harmonyTrackId,
    );
    return firstNonHarmony >= 0 ? firstNonHarmony : baseIndex;
  }

  void _capturePinnedMelodicAnchor(int idx) {
    if (idx >= 0 && idx < _lens.melodicSequences.length) {
      final seq = _lens.melodicSequences[idx];
      _pinnedMelodicInstrumentId = seq.instrumentId;
      _pinnedMelodicSectionName = _normSeqSection(seq.sectionName);
    }
  }

  void _capturePinnedDrumAnchor(int idx) {
    if (idx >= 0 && idx < _lens.drumPatterns.length) {
      final pat = _lens.drumPatterns[idx];
      _pinnedDrumInstrumentId = pat.instrumentId;
      _pinnedDrumSectionName = _normSeqSection(pat.sectionName);
    }
  }

  /// Re-anchors `_selectedMelodicSequenceIndex` and `_selectedDrumPatternIndex`
  /// to their pinned `(instrumentId, sectionName)` across lens updates so note,
  /// track, or clip edits never swap the Piano Roll or Drum Matrix onto another
  /// pattern while the song plays.
  void _reconcilePinnedSequenceSelectionWithLens() {
    final mInst = _pinnedMelodicInstrumentId;
    final mSec = _pinnedMelodicSectionName;
    final seqs = _lens.melodicSequences;
    if (seqs.isEmpty) {
      _selectedMelodicSequenceIndex = 0;
    } else if (mInst != null && mInst.isNotEmpty) {
      final int exact =
          (mSec != null && mSec.isNotEmpty)
              ? seqs.indexWhere(
                (s) =>
                    s.instrumentId == mInst &&
                    _normSeqSection(s.sectionName) == mSec,
              )
              : -1;
      final int resolved =
          exact >= 0 ? exact : seqs.indexWhere((s) => s.instrumentId == mInst);
      _selectedMelodicSequenceIndex =
          resolved >= 0
              ? resolved
              : _resolveDefaultPlayableMelodicSequenceIndex(
                seqs,
                resetToFirst: true,
              );
      _capturePinnedMelodicAnchor(_selectedMelodicSequenceIndex);
    } else {
      _selectedMelodicSequenceIndex =
          _resolveDefaultPlayableMelodicSequenceIndex(seqs);
      _capturePinnedMelodicAnchor(_selectedMelodicSequenceIndex);
    }

    final dInst = _pinnedDrumInstrumentId;
    final dSec = _pinnedDrumSectionName;
    final drums = _lens.drumPatterns;
    if (drums.isEmpty) {
      _selectedDrumPatternIndex = 0;
    } else if (dInst != null && dInst.isNotEmpty) {
      final int exact =
          (dSec != null && dSec.isNotEmpty)
              ? drums.indexWhere(
                (d) =>
                    d.instrumentId == dInst &&
                    _normSeqSection(d.sectionName) == dSec,
              )
              : -1;
      final int resolved =
          exact >= 0 ? exact : drums.indexWhere((d) => d.instrumentId == dInst);
      _selectedDrumPatternIndex =
          resolved >= 0
              ? resolved
              : _selectedDrumPatternIndex.clamp(0, drums.length - 1);
      _capturePinnedDrumAnchor(_selectedDrumPatternIndex);
    } else {
      _selectedDrumPatternIndex = _selectedDrumPatternIndex.clamp(
        0,
        drums.length - 1,
      );
      _capturePinnedDrumAnchor(_selectedDrumPatternIndex);
    }

    final validTrackIds = <String>{
      for (final inst in _lens.instruments) inst.instrumentId,
      for (final seq in seqs)
        if (seq.instrumentId != _harmonyTrackId) seq.instrumentId,
      for (final drum in drums) drum.instrumentId,
    };
    final curTrack = _selectedInstrumentId;
    if (validTrackIds.isNotEmpty &&
        (curTrack == null ||
            curTrack.isEmpty ||
            !validTrackIds.contains(curTrack))) {
      final seqTrackId =
          seqs.isNotEmpty
              ? seqs[_selectedMelodicSequenceIndex].instrumentId
              : null;
      final resolvedTrack =
          (seqTrackId != null && validTrackIds.contains(seqTrackId))
              ? seqTrackId
              : (_lens.instruments.isNotEmpty
                  ? _lens.instruments.first.instrumentId
                  : validTrackIds.first);
      _selectedInstrumentId = resolvedTrack;
      _webAudio.setSelectedTrack(resolvedTrack);
    }
  }

  /// Section currently open for editing in Piano Roll / Drums, decoupled from
  /// the advancing playback cursor.
  String? get currentEditingSectionName {
    if (_activeTab == StudioWorkbenchTab.drumMatrix) {
      final dSec = activeDrumPattern?.sectionName;
      if (dSec != null && dSec.trim().isNotEmpty) return dSec;
    }
    final mSec = activeMelodicSequence?.sectionName;
    if (mSec != null && mSec.trim().isNotEmpty) return mSec;
    final dSec = activeDrumPattern?.sectionName;
    if (dSec != null && dSec.trim().isNotEmpty) return dSec;
    return _pinnedMelodicSectionName ?? _pinnedDrumSectionName;
  }

  SectionLens? _findSectionByName(String rawSectionName) {
    final target = _normSeqSection(rawSectionName);
    if (target.isEmpty) return null;
    for (final sec in _lens.sections) {
      if (_normSeqSection(sec.name) == target) return sec;
    }
    return null;
  }

  /// Total duration of the arrangement across all sections in beats.
  double get totalArrangementSectionBeats {
    double total = 0.0;
    for (final sec in _lens.sections) {
      final end = sec.startBeat + sec.durationBeats;
      if (end > total) total = end;
    }
    return total;
  }

  /// Returns `true` when transport looping is active and tightly brackets [sectionName].
  bool isSectionLooped(String sectionName) {
    if (!transport.loopEnabled) return false;
    final sec = _findSectionByName(sectionName);
    if (sec == null) return false;
    final secStart = sec.startBeat;
    final secEnd = secStart + math.max(1.0, sec.durationBeats);
    return (transport.loopStartBeat - secStart).abs() < 0.25 &&
        (transport.loopEndBeat - secEnd).abs() < 0.25;
  }

  /// Toggles looping for [sectionName] in a single atomic operation.
  ///
  /// If [sectionName] is not currently looped, sets the loop brace to
  /// `[sec.startBeat, sec.endBeat]`, enables looping, and seeks to
  /// `sec.startBeat` if the playhead lies outside the section. If [sectionName]
  /// is already the active loop, turns looping off (or restores full-song loop
  /// when [restoreFullSongOnDisable] is true).
  void toggleLoopSection(
    String sectionName, {
    bool seekIfOutside = true,
    bool restoreFullSongOnDisable = false,
  }) {
    final sec = _findSectionByName(sectionName);
    if (sec == null) return;
    final secStart = sec.startBeat;
    final secLen = math.max(1.0, sec.durationBeats);
    final secEnd = secStart + secLen;
    if (isSectionLooped(sectionName)) {
      final fullBeats = totalArrangementSectionBeats;
      if (restoreFullSongOnDisable && fullBeats > secLen + 0.5) {
        setLoopRegion(0.0, fullBeats, enableLoop: true);
      } else if (transport.loopEnabled) {
        toggleLoop();
      }
      return;
    }
    setLoopRegion(secStart, secLen, enableLoop: true);
    if (seekIfOutside) {
      final cur = currentBeat;
      if (cur < secStart || cur >= secEnd) {
        seekToBeat(secStart);
      }
    }
  }

  /// Sets the loop brace to span the entire arrangement and enables looping.
  void loopFullSong() {
    final fullBeats = totalArrangementSectionBeats;
    final bpb = _activeMeterBeatsPerBar > 0.0 ? _activeMeterBeatsPerBar : 4.0;
    final len = fullBeats > 0.0 ? fullBeats : 4.0 * bpb;
    setLoopRegion(0.0, len, enableLoop: true);
  }

  /// Loads a built-in browser template/preset script and updates the header title.
  void loadNamedPresetScript({
    required String name,
    required String code,
    Map<String, String>? workspaceFiles,
  }) {
    final cleanName = name.trim();
    if (cleanName.isNotEmpty) {
      _activePresetName = cleanName;
    }
    _pinnedMelodicInstrumentId = null;
    _pinnedMelodicSectionName = null;
    _pinnedDrumInstrumentId = null;
    _pinnedDrumSectionName = null;
    _selectedInstrumentId = null;
    _selectedMelodicSequenceIndex = 0;
    _selectedDrumPatternIndex = 0;
    arranger.onScriptLoaded(code);
    loadScript(
      code,
      quantized: false,
      isProjectSwitch: true,
      workspaceFiles:
          (workspaceFiles == null || workspaceFiles.isEmpty)
              ? null
              : workspaceFiles,
    );
    if (webBridge == null) {
      _reconcilePinnedSequenceSelectionWithLens();
    }
    notifyStudioChanged();
  }

  /// Formats the current loop range as concise 1-based bar numbers (e.g. `'1–5'`).
  String formatLoopBarRangeLabel() {
    final startBar = beatToContinuousBar(transport.loopStartBeat);
    final endBar = beatToContinuousBar(transport.loopEndBeat);
    String fmt(double bar) {
      final rounded = bar.roundToDouble();
      return (bar - rounded).abs() < 0.08
          ? '${rounded.toInt()}'
          : bar.toStringAsFixed(1);
    }

    return '${fmt(startBar)}–${fmt(endBar)}';
  }
}
