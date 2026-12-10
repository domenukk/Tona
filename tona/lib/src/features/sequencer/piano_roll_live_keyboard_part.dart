part of 'piano_roll_and_drums_panel.dart';

(String, int)? _parsePianoRollPitchAndOctave(String raw) {
  if (raw.isEmpty) return null;
  final c0 = raw.codeUnitAt(0);
  final isNote = (c0 >= 0x41 && c0 <= 0x47) || (c0 >= 0x61 && c0 <= 0x67);
  if (!isNote) return null;
  int idx = 1;
  if (idx < raw.length &&
      (raw.codeUnitAt(idx) == 0x23 || raw.codeUnitAt(idx) == 0x62)) {
    idx++;
  }
  if (idx >= raw.length) return null;
  final oct = int.tryParse(raw.substring(idx));
  return oct == null ? null : (raw.substring(0, idx), oct);
}

/// Tracks the user-selected step index in the Piano Roll on [TonaStudioController].
extension TonaStudioControllerPianoRollSelectionExt on TonaStudioController {
  int get selectedPianoRollStepIndex => detailEditor.selectedPianoRollStepIndex;

  set selectedPianoRollStepIndex(int value) {
    detailEditor.selectPianoRollStep(value);
  }

  void selectPianoRollStep(int stepIndex, {bool focusScript = false}) {
    detailEditor.selectPianoRollStep(stepIndex);
    if (focusScript) {
      focusCodeForMelodicStep(selectedMelodicSequenceIndex, stepIndex);
    }
  }
}

extension _PianoRollTheoryAndGhostHelpers on _PianoRollTouchStudioState {
  Widget _buildCompactSequenceHeaderBar({
    required List<MelodicSequenceLens> sequences,
    required List<Widget> seqPills,
    required List<Widget> actionPills,
    required bool distinctInsts,
  }) {
    final studioTheme = _effectivePianoRollTheme(context);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 4.0, vertical: 3.0),
      color: studioTheme.surface,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          SizedBox(
            height: 28.0,
            child: Row(
              children: <Widget>[
                SequencerActionPillButton(
                  key: const Key('piano_roll_pattern_mode_melodic_btn'),
                  label: 'Notes',
                  icon: TonaIcon.piano,
                  accentColor:
                      !_showDrumMatrixInCompactMode &&
                              !_showSamplerInCompactMode
                          ? AppConstants.accentAmber
                          : AppConstants.mutedText,
                  onTap: () {
                    controller.selectWorkbenchTab(StudioWorkbenchTab.pianoRoll);
                    _refreshPianoRollState(() {
                      _showDrumMatrixInCompactMode = false;
                      _showSamplerInCompactMode = false;
                    });
                  },
                ),
                const SizedBox(width: 4.0),
                SequencerActionPillButton(
                  key: const Key('piano_roll_pattern_mode_drums_btn'),
                  label: 'Drums',
                  icon: TonaIcon.grid,
                  accentColor:
                      _showDrumMatrixInCompactMode
                          ? AppConstants.accentCyan
                          : AppConstants.mutedText,
                  onTap: () {
                    controller.selectWorkbenchTab(
                      StudioWorkbenchTab.drumMatrix,
                    );
                    _refreshPianoRollState(() {
                      _showDrumMatrixInCompactMode = true;
                      _showSamplerInCompactMode = false;
                    });
                  },
                ),
                const SizedBox(width: 4.0),
                SequencerActionPillButton(
                  key: const Key('piano_roll_pattern_mode_sampler_btn'),
                  label: 'Sampler',
                  icon: TonaIcon.waveform,
                  accentColor:
                      _showSamplerInCompactMode
                          ? AppConstants.accentTeal
                          : AppConstants.mutedText,
                  onTap: () {
                    controller.selectWorkbenchTab(
                      StudioWorkbenchTab.samplerChops,
                    );
                    _refreshPianoRollState(() {
                      _showSamplerInCompactMode = true;
                      _showDrumMatrixInCompactMode = false;
                    });
                  },
                ),
                const SizedBox(width: 6.0),
                Expanded(
                  child:
                      (_showSamplerInCompactMode ||
                              _showDrumMatrixInCompactMode)
                          ? Align(
                            alignment: Alignment.centerLeft,
                            child: GestureDetector(
                              behavior: HitTestBehavior.opaque,
                              onDoubleTap: () {
                                controller.selectWorkbenchTab(
                                  StudioWorkbenchTab.pianoRoll,
                                );
                                _refreshPianoRollState(() {
                                  _showDrumMatrixInCompactMode = false;
                                  _showSamplerInCompactMode = false;
                                });
                              },
                              child: Container(
                                key: const Key(
                                  'piano_roll_compact_mode_summary_badge',
                                ),
                                height: 22.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 6.0,
                                ),
                                decoration: BoxDecoration(
                                  color: Colors.transparent,
                                  borderRadius: BorderRadius.circular(5.0),
                                  border: Border.all(
                                    color: Colors.transparent,
                                    width: 0.8,
                                  ),
                                ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    _showSamplerInCompactMode
                                        ? '${controller.allAvailableSamples.length} Samples · ${controller.activeSampleChop?.sliceCount ?? 16} Slices'
                                        : '${controller.lens.drumPatterns.map((DrumPatternLens p) => p.instrumentId.toLowerCase()).toSet().length} Drum Lanes · 16-Step',
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontWeight: FontWeight.w600,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: studioTheme.secondaryText,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          )
                          : LayoutBuilder(
                            builder: (
                              BuildContext context,
                              BoxConstraints seqBox,
                            ) {
                              double fitWidth = seqBox.maxWidth;
                              if (seqBox.maxWidth.isFinite &&
                                  sequences.length > 1) {
                                double used = 0.0;
                                int fitCount = 0;
                                for (int i = 0; i < sequences.length; i++) {
                                  final lbl =
                                      distinctInsts
                                          ? sequences[i].instrumentId
                                          : '${sequences[i].instrumentId}·${_shortSectionLabel(sequences[i].sectionName, maxLen: 5)}';
                                  final pillW = lbl.length * 6.05 + 10.0 + 3.0;
                                  if (fitCount == 0 ||
                                      used + pillW <= seqBox.maxWidth - 2.0) {
                                    used += pillW;
                                    fitCount++;
                                  } else {
                                    break;
                                  }
                                }
                                if (fitCount < sequences.length) {
                                  final minWidth = math.min(
                                    48.0,
                                    seqBox.maxWidth,
                                  );
                                  fitWidth = used.clamp(
                                    minWidth,
                                    seqBox.maxWidth,
                                  );
                                }
                              }
                              return Align(
                                alignment: Alignment.centerLeft,
                                child: SizedBox(
                                  width: fitWidth,
                                  child: ClipRect(
                                    child: SingleChildScrollView(
                                      key: const Key(
                                        'piano_roll_compact_seq_pills_scroll',
                                      ),
                                      scrollDirection: Axis.horizontal,
                                      padding: const EdgeInsets.only(
                                        right: 4.0,
                                      ),
                                      child: Row(
                                        mainAxisSize: MainAxisSize.min,
                                        children: seqPills,
                                      ),
                                    ),
                                  ),
                                ),
                              );
                            },
                          ),
                ),
              ],
            ),
          ),
          if (!_showDrumMatrixInCompactMode &&
              !_showSamplerInCompactMode) ...<Widget>[
            const SizedBox(height: 3.0),
            SizedBox(
              height: 28.0,
              child: ClipRect(
                child: SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  padding: const EdgeInsets.only(right: 6.0),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: actionPills,
                  ),
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }

  void _transposeSelectedNotes(int semitones, MelodicSequenceLens? activeSeq) {
    if (activeSeq == null || _selectedNoteKeys.isEmpty) return;
    _moveSelectedNotesGroup(activeSeq, deltaSemitones: semitones);
  }

  List<Widget> _buildRowStepCells({
    required MelodicSequenceLens seq,
    required PianoRollPitch pitch,
    required List<PianoRollStep> steps,
    required int activePlayheadStep,
    required List<MelodicSequenceLens> ghostSequences,
    double rowHeight = 22.0,
    double stepWidthPx = 0.0,
  }) {
    final cells = <Widget>[];
    final explicitGrid = isSequentialExplicitDurationGrid(steps);
    int s = 0;
    while (s < steps.length) {
      final step = steps[s];
      final polyPitches = _resolveStepPolyPitches(seq, step);
      final rawPitchSpec =
          polyPitches
              .where((PolyphonicPitchSpec p) => p.midi == pitch.midi)
              .firstOrNull;
      final optOverride =
          _optimisticNoteOverrides['${seq.sequenceIndex}_${s}_${pitch.midi}'];
      final PolyphonicPitchSpec? pitchSpec =
          optOverride == null
              ? rawPitchSpec
              : (optOverride.isActive
                  ? (rawPitchSpec ??
                      PolyphonicPitchSpec(
                        noteName: optOverride.pitchName,
                        midi: optOverride.midi,
                        velocity: optOverride.velocity,
                        durationSteps: optOverride.durationSteps,
                        ratchet: 1,
                        nudgeBeats: 0.0,
                      ))
                  : null);
      final isNoteActive =
          optOverride != null
              ? optOverride.isActive
              : (!step.isRest && !step.isTie && pitchSpec != null);
      int spanSteps = 1;
      if (isNoteActive && pitchSpec != null && !explicitGrid) {
        final noteDur = pitchSpec.durationSteps;
        spanSteps = noteDur.round().clamp(1, steps.length - s);
        if (spanSteps == 1) {
          while (s + spanSteps < steps.length && steps[s + spanSteps].isTie) {
            spanSteps++;
          }
        }
        for (int k = 1; k < spanSteps; k++) {
          final nextStep = steps[s + k];
          if (!nextStep.isRest &&
              !nextStep.isTie &&
              nextStep.pitches.any(
                (PianoRollPitch p) => p.midi == pitch.midi,
              )) {
            spanSteps = k;
            break;
          }
        }
      }
      final isPlayheadInSpan =
          activePlayheadStep >= s && activePlayheadStep < s + spanSteps;
      cells.add(
        Expanded(
          key: ValueKey<String>(
            'pitch_cell_${seq.sequenceIndex}_${s}_${pitch.midi}',
          ),
          flex: spanSteps,
          child: _buildStepPitchCell(
            seq: seq,
            steps: steps,
            stepIndex: s,
            pitch: pitch,
            pitchSpec: pitchSpec,
            isPlayheadCol: isPlayheadInSpan,
            ghostSequences: ghostSequences,
            spanSteps: spanSteps,
            activePlayheadStep: activePlayheadStep,
            rowHeight: rowHeight,
            stepWidthPx: stepWidthPx,
            explicitMusicalDuration: explicitGrid,
          ),
        ),
      );
      s += spanSteps;
    }
    return cells;
  }

  Widget _buildStepPitchCell({
    required MelodicSequenceLens seq,
    required List<PianoRollStep> steps,
    required int stepIndex,
    required PianoRollPitch pitch,
    required PolyphonicPitchSpec? pitchSpec,
    required bool isPlayheadCol,
    required List<MelodicSequenceLens> ghostSequences,
    int spanSteps = 1,
    int activePlayheadStep = -1,
    double rowHeight = 22.0,
    double stepWidthPx = 0.0,
    bool explicitMusicalDuration = false,
  }) {
    final step = steps[stepIndex];
    final pitchName = pitch.noteName;
    final activeNames = step.noteNames;
    final optOverride =
        _optimisticNoteOverrides['${seq.sequenceIndex}_${step.stepIndex}_${pitch.midi}'];
    final isNoteActive =
        optOverride != null
            ? optOverride.isActive
            : (!step.isRest && !step.isTie && pitchSpec != null);
    final isChordNote = isNoteActive && step.pitches.length > 1;
    final isSustainedFromPrevious =
        !isNoteActive &&
        !explicitMusicalDuration &&
        _isPitchSustainedAtStep(steps, stepIndex, pitch.midi);
    final ghostInstrument =
        (!isNoteActive && !isSustainedFromPrevious && _showGhostNotes)
            ? _findGhostInstrumentAt(
              ghostSequences,
              stepIndex,
              pitch.midi,
              activeStepDurationBeats: seq.stepDurationBeats,
            )
            : null;
    final vel = (pitchSpec?.velocity ?? step.velocity).clamp(0.05, 1.0);
    final noteDur = pitchSpec?.durationSteps ?? step.durationSteps;
    final noteRatchet = pitchSpec?.ratchet ?? 1;
    final noteNudge = pitchSpec?.nudgeBeats ?? 0.0;
    final isBeatBoundary = stepIndex % 2 == 0;
    final isEvenBeatGroup = (stepIndex ~/ 2).isEven;
    final noteKey = '${seq.sequenceIndex}_${step.stepIndex}_$pitchName';
    final isSelected = _selectedNoteKeys.contains(noteKey);

    final isPillPlayheadActive =
        (controller.isPlaying || _effectiveBeat() > 0.0) &&
        (isPlayheadCol ||
            (activePlayheadStep >= stepIndex &&
                activePlayheadStep < stepIndex + spanSteps));

    final pendingPreview = _noteDragPreviewNotifier.value;
    final bool isDimmedSource =
        pendingPreview != null &&
        pendingPreview.isPendingCommit &&
        pendingPreview.matchesSourceNote(
          seq.sequenceIndex,
          step.stepIndex,
          pitch.midi,
        );
    Widget buildNotePill() => DawActiveNotePill(
      key: ValueKey<String>('active_note_pill_$noteKey'),
      pitchName: pitchName,
      velocity: vel,
      durationSteps: math.max(noteDur, spanSteps.toDouble()),
      probability: step.probability,
      isChordNote: isChordNote,
      ratchet: noteRatchet,
      nudgeBeats: noteNudge,
      freeOffGridDrag: _freeOffGridDrag,
      stepIndex: step.stepIndex,
      spanSteps: spanSteps,
      totalSteps: steps.length,
      rowHeight: rowHeight,
      seqIndex: seq.sequenceIndex,
      pitchMidi: pitch.midi,
      isSelected: isSelected,
      isPlayheadActive: isPillPlayheadActive,
      isDimmedSource: isDimmedSource,
      explicitMusicalDuration: explicitMusicalDuration,
      onDragPreviewChanged:
          (PianoRollNoteDragPreview? preview) =>
              _updateNoteDragPreview(seq, preview, isSelected: isSelected),
      onAuditionSemitoneDelta: (int deltaSemis) {
        final previewPitch = transposePitchName(pitchName, deltaSemis);
        controller.auditionNote(
          instrumentId: seq.instrumentId,
          noteName: previewPitch,
          velocity: vel,
        );
      },
      onMoveNote: (int stepDelta, int deltaSemis) {
        if (stepDelta == 0 && deltaSemis == 0) return;
        if (isSelected && _selectedNoteKeys.length > 1) {
          _moveSelectedNotesGroup(
            seq,
            deltaSteps: stepDelta,
            deltaSemitones: deltaSemis,
          );
          return;
        }
        final targetIdx = (step.stepIndex + stepDelta).clamp(
          0,
          steps.length - 1,
        );
        if (targetIdx == step.stepIndex && deltaSemis == 0) return;
        final newPitch =
            deltaSemis == 0
                ? pitchName
                : transposePitchName(pitchName, deltaSemis);
        if (_selectedNoteKeys.remove(noteKey)) {
          _selectedNoteKeys.add('${seq.sequenceIndex}_${targetIdx}_$newPitch');
        }
        if (deltaSemis != 0) {
          controller.auditionNote(
            instrumentId: seq.instrumentId,
            noteName: newPitch,
            velocity: vel,
          );
        }
        _atomicMoveSingleNote(
          seq: seq,
          fromStep: step.stepIndex,
          fromMidi: pitch.midi,
          toStep: targetIdx,
          deltaSemitones: deltaSemis,
        );
      },
      onResizeDuration: (double nextDur) {
        if (isSelected && _selectedNoteKeys.length > 1) {
          _resizeSelectedNotesGroup(seq, nextDur - noteDur);
          return;
        }
        final targetSpan = nextDur.round().clamp(
          1,
          steps.length - step.stepIndex,
        );
        final coveredDeletes = <({int stepIndex, int pitchMidi})>[];
        for (
          int k = 1;
          k < targetSpan && step.stepIndex + k < steps.length;
          k++
        ) {
          final covered = steps[step.stepIndex + k];
          if (!covered.isRest &&
              covered.pitches.any((PianoRollPitch p) => p.midi == pitch.midi)) {
            coveredDeletes.add((
              stepIndex: covered.stepIndex,
              pitchMidi: pitch.midi,
            ));
          }
        }
        if (coveredDeletes.isNotEmpty) {
          controller.deletePolyphonicPianoRollNotes(
            seqIndex: seq.sequenceIndex,
            targets: coveredDeletes,
          );
        }
        controller.resizePolyphonicPianoRollNotes(
          seqIndex: seq.sequenceIndex,
          resizes: <({int stepIndex, int pitchMidi, double durationSteps})>[
            (
              stepIndex: step.stepIndex,
              pitchMidi: pitch.midi,
              durationSteps: nextDur,
            ),
          ],
        );
      },
      onSelectNote:
          () => _refreshPianoRollState(() {
            controller.selectPianoRollStep(step.stepIndex, focusScript: true);
            if (_selectedNoteKeys.contains(noteKey)) {
              _selectedNoteKeys.remove(noteKey);
            } else {
              _selectedNoteKeys.add(noteKey);
            }
          }),
      onMoveSemitones: (int deltaSemis) {
        if (deltaSemis == 0) return;
        if (isSelected && _selectedNoteKeys.length > 1) {
          _moveSelectedNotesGroup(seq, deltaSemitones: deltaSemis);
          return;
        }
        final newPitch = transposePitchName(pitchName, deltaSemis);
        if (_selectedNoteKeys.remove(noteKey)) {
          _selectedNoteKeys.add(
            '${seq.sequenceIndex}_${step.stepIndex}_$newPitch',
          );
        }
        controller.auditionNote(
          instrumentId: seq.instrumentId,
          noteName: newPitch,
          velocity: vel,
        );
        _atomicMoveSingleNote(
          seq: seq,
          fromStep: step.stepIndex,
          fromMidi: pitch.midi,
          toStep: step.stepIndex,
          deltaSemitones: deltaSemis,
        );
      },
      onMoveStepDelta: (int stepDelta) {
        if (stepDelta == 0) return;
        if (isSelected && _selectedNoteKeys.length > 1) {
          _moveSelectedNotesGroup(seq, deltaSteps: stepDelta);
          return;
        }
        final targetIdx = (step.stepIndex + stepDelta).clamp(
          0,
          steps.length - 1,
        );
        if (targetIdx == step.stepIndex) return;
        if (_selectedNoteKeys.remove(noteKey)) {
          _selectedNoteKeys.add('${seq.sequenceIndex}_${targetIdx}_$pitchName');
        }
        _atomicMoveSingleNote(
          seq: seq,
          fromStep: step.stepIndex,
          fromMidi: pitch.midi,
          toStep: targetIdx,
          deltaSemitones: 0,
        );
      },
      onNudgeBeats:
          (double nextNudge) => controller.setPianoRollStepNudge(
            seqIndex: seq.sequenceIndex,
            stepIndex: step.stepIndex,
            pitchMidi: pitch.midi,
            nudgeBeats: nextNudge,
          ),
    );

    final studioTheme = _effectivePianoRollTheme(context);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final oddBeatTint =
        isLightMode
            ? studioTheme.primaryText.withValues(alpha: 0.035)
            : Colors.white.withValues(alpha: 0.015);
    return MouseRegion(
      cursor: SystemMouseCursors.click,
      child: _buildStepCellGesture(
        cellKey: Key(
          'piano_roll_cell_${seq.sequenceIndex}_${step.stepIndex}_$pitchName',
        ),
        seq: seq,
        stepIndex: step.stepIndex,
        pitch: pitch,
        isNoteActive: isNoteActive,
        explicitMusicalDuration: explicitMusicalDuration,
        stepWidthPx: stepWidthPx,
        onTap:
            () => _handleCellTap(
              seq: seq,
              step: step,
              pitch: pitch,
              isNoteActive: isNoteActive,
              activeNames: activeNames,
            ),
        onLongPress:
            isNoteActive
                ? () => _refreshPianoRollState(() {
                  controller.selectPianoRollStep(step.stepIndex);
                  if (_selectedNoteKeys.contains(noteKey)) {
                    _selectedNoteKeys.remove(noteKey);
                  } else {
                    _selectedNoteKeys.add(noteKey);
                  }
                })
                : null,
        child:
            isNoteActive
                ? Stack(
                  fit: StackFit.expand,
                  children: <Widget>[
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        for (int k = 0; k < spanSteps; k++)
                          Expanded(
                            child: Container(
                              key:
                                  k == 0
                                      ? null
                                      : Key(
                                        'piano_roll_cell_${seq.sequenceIndex}_${stepIndex + k}_$pitchName',
                                      ),
                              decoration: BoxDecoration(
                                color:
                                    (stepIndex + k) == activePlayheadStep
                                        ? activeCyan.withValues(
                                          alpha: isLightMode ? 0.15 : 0.11,
                                        )
                                        : (((stepIndex + k) ~/ 2).isEven
                                            ? Colors.transparent
                                            : oddBeatTint),
                                border: Border(
                                  left: BorderSide(
                                    color:
                                        (stepIndex + k) % 2 == 0
                                            ? studioTheme.secondaryText
                                                .withValues(alpha: 0.28)
                                            : studioTheme.divider.withValues(
                                              alpha: 0.55,
                                            ),
                                    width: (stepIndex + k) % 2 == 0 ? 0.8 : 0.5,
                                  ),
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                    Padding(
                      padding: EdgeInsets.symmetric(
                        horizontal: 1.5,
                        vertical:
                            rowHeight < 16.0
                                ? 0.5
                                : (rowHeight < 20.0 ? 1.0 : 1.5),
                      ),
                      child: buildNotePill(),
                    ),
                  ],
                )
                : Container(
                  decoration: BoxDecoration(
                    color:
                        isPlayheadCol
                            ? activeCyan.withValues(
                              alpha: isLightMode ? 0.15 : 0.11,
                            )
                            : (isEvenBeatGroup
                                ? Colors.transparent
                                : oddBeatTint),
                    border: Border(
                      left: BorderSide(
                        color:
                            isBeatBoundary
                                ? studioTheme.secondaryText.withValues(
                                  alpha: 0.28,
                                )
                                : studioTheme.divider.withValues(alpha: 0.55),
                        width: isBeatBoundary ? 0.8 : 0.5,
                      ),
                    ),
                  ),
                  padding: EdgeInsets.symmetric(
                    horizontal: isSustainedFromPrevious ? 0.0 : 1.5,
                    vertical:
                        rowHeight < 16.0 ? 0.5 : (rowHeight < 20.0 ? 1.0 : 1.5),
                  ),
                  child:
                      isSustainedFromPrevious
                          ? DawSustainedTailBar(pitchName: pitchName)
                          : (ghostInstrument != null
                              ? DawGhostNotePill(
                                instrumentId: ghostInstrument,
                                pitchName: pitchName,
                              )
                              : null),
                ),
      ),
    );
  }

  void _handleCellTap({
    required MelodicSequenceLens seq,
    required PianoRollStep step,
    required PianoRollPitch pitch,
    required bool isNoteActive,
    required List<String> activeNames,
  }) {
    if (!_pianoRollFocusNode.hasFocus) {
      _pianoRollFocusNode.requestFocus();
    }
    controller.selectPianoRollStep(step.stepIndex);
    final pitchName = pitch.noteName;
    final noteKey = '${seq.sequenceIndex}_${step.stepIndex}_$pitchName';
    if (isNoteActive && HardwareKeyboard.instance.isShiftPressed) {
      _refreshPianoRollState(() {
        if (_selectedNoteKeys.contains(noteKey)) {
          _selectedNoteKeys.remove(noteKey);
        } else {
          _selectedNoteKeys.add(noteKey);
        }
      });
      return;
    }
    final optKey = '${seq.sequenceIndex}_${step.stepIndex}_${pitch.midi}';
    final seqSig = _sequenceLensSig(seq);
    if (!isNoteActive) {
      _refreshPianoRollState(() {
        _optimisticNoteOverrides[optKey] = OptimisticPianoRollNoteOverride(
          seqIndex: seq.sequenceIndex,
          stepIndex: step.stepIndex,
          midi: pitch.midi,
          pitchName: pitchName,
          isActive: true,
          velocity: 0.80,
          durationSteps: 1.0,
          sourceLensSignature: seqSig,
        );
      });
      controller.upsertPolyphonicPianoRollNote(
        seqIndex: seq.sequenceIndex,
        stepIndex: step.stepIndex,
        noteName: pitchName,
        velocity: 0.80,
        durationSteps: 1.0,
      );
    } else {
      _refreshPianoRollState(() {
        _selectedNoteKeys.remove(noteKey);
        _optimisticNoteOverrides[optKey] = OptimisticPianoRollNoteOverride(
          seqIndex: seq.sequenceIndex,
          stepIndex: step.stepIndex,
          midi: pitch.midi,
          pitchName: pitchName,
          isActive: false,
          velocity: 0.80,
          durationSteps: 1.0,
          sourceLensSignature: seqSig,
        );
      });
      controller.removePolyphonicPianoRollNote(
        seqIndex: seq.sequenceIndex,
        stepIndex: step.stepIndex,
        pitchMidi: pitch.midi,
      );
    }
  }

  bool _isPitchSustainedAtStep(
    List<PianoRollStep> steps,
    int targetStepIdx,
    int midi,
  ) {
    if (targetStepIdx <= 0) return false;
    if (steps[targetStepIdx].isTie) {
      for (int prev = targetStepIdx - 1; prev >= 0; prev--) {
        if (steps[prev].isTie) continue;
        return !steps[prev].isRest &&
            steps[prev].pitches.any((PianoRollPitch p) => p.midi == midi);
      }
    }
    for (int prev = 0; prev < targetStepIdx; prev++) {
      final prevStep = steps[prev];
      if (!prevStep.isRest &&
          !prevStep.isTie &&
          prevStep.durationSteps > 1.05 &&
          (prev + prevStep.durationSteps.round()) > targetStepIdx &&
          prevStep.pitches.any((PianoRollPitch p) => p.midi == midi)) {
        return true;
      }
    }
    return false;
  }

  String? _findGhostInstrumentAt(
    List<MelodicSequenceLens> ghostSequences,
    int stepIdx,
    int midi, {
    double activeStepDurationBeats = 0.25,
  }) {
    final activeStepBeats =
        activeStepDurationBeats > 0.0 ? activeStepDurationBeats : 0.25;
    final beatStart = stepIdx * activeStepBeats;
    for (final ghost in ghostSequences) {
      if (ghost.steps.isEmpty) continue;
      final gStepBeats =
          ghost.stepDurationBeats > 0.0 ? ghost.stepDurationBeats : 0.25;
      final gLoopBeats = ghost.steps.length * gStepBeats;
      if (gLoopBeats <= 0.0) continue;
      final wrapped = beatStart % gLoopBeats;
      final windowEnd = wrapped + activeStepBeats - 1e-4;
      for (int gi = 0; gi < ghost.steps.length; gi++) {
        final gBeat = gi * gStepBeats;
        if (gBeat + 1e-4 < wrapped || gBeat >= windowEnd) continue;
        final gStep = ghost.steps[gi];
        if (!gStep.isRest &&
            !gStep.isTie &&
            gStep.pitches.any((PianoRollPitch p) => p.midi == midi)) {
          return ghost.instrumentId;
        }
      }
    }
    if (stepIdx == 0 &&
        widget.ghostTrackNotes.any((PianoRollPitch p) => p.midi == midi)) {
      return 'ghost';
    }
    return null;
  }
}

/// Interactive Live Play / Record Keyboard Deck & Synth Engine Configurator
/// integrated directly into `PianoRollTouchStudio` (`VS.6.3`).
class PianoRollLiveKeyboardAndSynthDeck extends StatefulWidget {
  const PianoRollLiveKeyboardAndSynthDeck({
    required this.controller,
    required this.sequence,
    required this.recordArmed,
    required this.onToggleRecordArm,
    super.key,
  });

  final TonaStudioController controller;
  final MelodicSequenceLens sequence;
  final bool recordArmed;
  final VoidCallback onToggleRecordArm;

  @override
  State<PianoRollLiveKeyboardAndSynthDeck> createState() =>
      _PianoRollLiveKeyboardAndSynthDeckState();
}

class _PianoRollLiveKeyboardAndSynthDeckState
    extends State<PianoRollLiveKeyboardAndSynthDeck> {
  final FocusNode _keyboardFocusNode = FocusNode(
    debugLabel: 'piano_roll_live_qwerty',
  );
  int _baseOctave = 3;
  int _recordStepCursor = 0;
  bool _twoOctaveMobileMode = false;
  String? _lastPlayedNote;
  final Map<int, String> _activeGlissandoNotesByPointer = <int, String>{};
  double _lastPlayedVelocity = 0.85;
  int _seenMidiEventCount = 0;
  final Map<LogicalKeyboardKey, String> _heldQwertyNotesByKey =
      <LogicalKeyboardKey, String>{};

  void _refreshDeckState(VoidCallback fn) {
    if (mounted) setState(fn);
  }

  static const List<({String id, String label, TonaIcon icon})> _waveforms =
      <({String id, String label, TonaIcon icon})>[
        (id: 'saw', label: '#saw', icon: TonaIcon.waveSaw),
        (id: 'sine', label: '#sine', icon: TonaIcon.waveSine),
        (id: 'square', label: '#square', icon: TonaIcon.waveSquare),
        (id: 'triangle', label: '#triangle', icon: TonaIcon.waveTriangle),
      ];

  static const List<int> _whiteKeyOffsets = <int>[
    0, 2, 4, 5, 7, 9, 11, // Octave 1
    12, 14, 16, 17, 19, 21, 23, // Octave 2
  ];

  static const List<({int whiteSlotAfter, int semitoneOffset})> _blackKeySpecs =
      <({int whiteSlotAfter, int semitoneOffset})>[
        (whiteSlotAfter: 0, semitoneOffset: 1),
        (whiteSlotAfter: 1, semitoneOffset: 3),
        (whiteSlotAfter: 3, semitoneOffset: 6),
        (whiteSlotAfter: 4, semitoneOffset: 8),
        (whiteSlotAfter: 5, semitoneOffset: 10),
        (whiteSlotAfter: 7, semitoneOffset: 13),
        (whiteSlotAfter: 8, semitoneOffset: 15),
        (whiteSlotAfter: 10, semitoneOffset: 18),
        (whiteSlotAfter: 11, semitoneOffset: 20),
        (whiteSlotAfter: 12, semitoneOffset: 22),
      ];

  static final Map<LogicalKeyboardKey, int> _qwertySemitoneMap =
      <LogicalKeyboardKey, int>{
        LogicalKeyboardKey.keyA: 0,
        LogicalKeyboardKey.keyW: 1,
        LogicalKeyboardKey.keyS: 2,
        LogicalKeyboardKey.keyE: 3,
        LogicalKeyboardKey.keyD: 4,
        LogicalKeyboardKey.keyF: 5,
        LogicalKeyboardKey.keyT: 6,
        LogicalKeyboardKey.keyG: 7,
        LogicalKeyboardKey.keyY: 8,
        LogicalKeyboardKey.keyH: 9,
        LogicalKeyboardKey.keyU: 10,
        LogicalKeyboardKey.keyJ: 11,
        LogicalKeyboardKey.keyK: 12,
        LogicalKeyboardKey.keyO: 13,
        LogicalKeyboardKey.keyL: 14,
        LogicalKeyboardKey.keyP: 15,
      };

  void _onThemeChanged() {
    if (mounted) setState(() {});
  }

  @override
  void initState() {
    super.initState();
    _seenMidiEventCount = widget.controller.transport.capturedMidiEvents.length;
    widget.controller.transport.addListener(_onTransportMidiCheck);
    widget.controller.themeManager.addListener(_onThemeChanged);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !_keyboardFocusNode.hasFocus) {
        _keyboardFocusNode.requestFocus();
      }
    });
  }

  @override
  void didUpdateWidget(covariant PianoRollLiveKeyboardAndSynthDeck oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.transport.removeListener(_onTransportMidiCheck);
      oldWidget.controller.themeManager.removeListener(_onThemeChanged);
      _seenMidiEventCount =
          widget.controller.transport.capturedMidiEvents.length;
      widget.controller.transport.addListener(_onTransportMidiCheck);
      widget.controller.themeManager.addListener(_onThemeChanged);
    }
  }

  @override
  void dispose() {
    final heldNotes = <String>{
      ..._heldQwertyNotesByKey.values,
      ..._activeGlissandoNotesByPointer.values,
    };
    for (final noteName in heldNotes) {
      widget.controller.webAudio.noteOff(noteName);
    }
    _heldQwertyNotesByKey.clear();
    _activeGlissandoNotesByPointer.clear();
    widget.controller.transport.removeListener(_onTransportMidiCheck);
    widget.controller.themeManager.removeListener(_onThemeChanged);
    _keyboardFocusNode.dispose();
    super.dispose();
  }

  void _onTransportMidiCheck() {
    final events = widget.controller.transport.capturedMidiEvents;
    if (events.length > _seenMidiEventCount) {
      final latest = events.last;
      _seenMidiEventCount = events.length;
      if (mounted && latest.noteName != _lastPlayedNote) {
        setState(() {
          _lastPlayedNote = latest.noteName;
          _lastPlayedVelocity = latest.velocity;
        });
      }
    } else {
      _seenMidiEventCount = events.length;
    }
  }

  static String _midiToCanonicalName(int midi) {
    final clamped = midi.clamp(12, 108);
    final pc = clamped % 12;
    final oct = (clamped ~/ 12) - 1;
    return '${PianoRollTouchStudio._canonicalPitchNames[pc]}$oct';
  }

  String _resolveActiveWaveform() {
    final instId = widget.sequence.instrumentId;
    final tagLens =
        widget.controller.lens.inCodeValues
            .where(
              (InCodeValueLens v) =>
                  v.ownerId == instId &&
                  v.paramName == 'waveform' &&
                  v.kind == InCodeTokenKind.symbolTag,
            )
            .firstOrNull;
    if (tagLens != null && tagLens.tagValue.isNotEmpty) {
      return tagLens.tagValue.replaceFirst('#', '').toLowerCase();
    }
    return widget.controller.activeSynthWaveform
        .replaceFirst('#', '')
        .toLowerCase();
  }

  void _triggerNotePlay(String noteName, double velocity) {
    final clampedVel = velocity.clamp(0.20, 1.0);
    final seq = widget.sequence;
    final effectiveBeat = math.max(
      widget.controller.telemetryNotifier.value.currentBeat,
      widget.controller.telemetry.currentBeat,
    );
    setState(() {
      _lastPlayedNote = noteName;
      _lastPlayedVelocity = clampedVel;
    });
    _seenMidiEventCount =
        widget.controller.transport.capturedMidiEvents.length + 1;
    widget.controller.auditionNote(
      instrumentId: seq.instrumentId,
      noteName: noteName,
      velocity: clampedVel,
    );

    if (widget.recordArmed && seq.steps.isNotEmpty) {
      final int targetStep;
      double nudgeBeats = 0.0;
      if ((widget.controller.isPlaying || effectiveBeat > 0.0) &&
          seq.stepDurationBeats > 0) {
        final rawStepF = effectiveBeat / seq.stepDurationBeats;
        final nearest = rawStepF.round();
        targetStep = nearest % seq.steps.length;
        if (!widget.controller.detailEditor.midiRecordQuantizeEnabled) {
          nudgeBeats = ((rawStepF - nearest) * seq.stepDurationBeats).clamp(
            -0.45,
            0.45,
          );
        }
      } else {
        targetStep = _recordStepCursor.clamp(0, seq.steps.length - 1);
      }
      if (widget.controller.detailEditor.midiRecordMode ==
          MidiRecordMode.replace) {
        widget.controller.updatePianoRollStep(
          seqIndex: seq.sequenceIndex,
          stepIndex: targetStep,
          noteNames: <String>[noteName],
          velocity: clampedVel,
          durationSteps: 1.0,
          probability: 1.0,
          audition: false,
        );
        if (nudgeBeats.abs() >= 0.001) {
          widget.controller.setPianoRollStepNudge(
            seqIndex: seq.sequenceIndex,
            stepIndex: targetStep,
            nudgeBeats: nudgeBeats,
          );
        }
      } else {
        widget.controller.upsertPolyphonicPianoRollNote(
          seqIndex: seq.sequenceIndex,
          stepIndex: targetStep,
          noteName: noteName,
          velocity: clampedVel,
          durationSteps: 1.0,
          nudgeBeats: nudgeBeats.abs() >= 0.001 ? nudgeBeats : null,
          audition: false,
        );
      }
      setState(() {
        _recordStepCursor = (targetStep + 1) % seq.steps.length;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final isCompact = MediaQuery.sizeOf(context).width < 560.0;
    final isShortDesktopTray =
        !isCompact && widget.controller.dockingEngine.bottomHeight < 300.0;
    final deckHeight = isShortDesktopTray ? 86.0 : 128.0;
    final synthStripHeight = isShortDesktopTray ? 34.0 : 56.0;
    final instId = widget.sequence.instrumentId;
    final activeWave = _resolveActiveWaveform();
    final cutoffLens =
        widget.controller.cutoffLensForTrack(instId) ??
        widget.controller.activeCutoffLens;
    final resLens =
        widget.controller.lens.inCodeValues
            .where(
              (InCodeValueLens v) =>
                  v.ownerId == instId &&
                  (v.paramName.contains('resonance') ||
                      v.paramName == 'res' ||
                      v.paramName == 'q'),
            )
            .lastOrNull ??
        widget.controller.activeResonanceLens;
    final cutoffHz = (cutoffLens?.frequencyHzValue ??
            cutoffLens?.numericValue ??
            widget.controller.activeTrackFilterCutoffHz)
        .clamp(40.0, 12000.0);
    final resVal = (resLens?.numericValue ??
            widget.controller.activeDeviceResonance)
        .clamp(0.0, 1.0);
    final driveVal = widget.controller.activeDeviceDrive.clamp(0.0, 1.0);
    final attackNorm = widget.controller.activeAdsrAttackNorm.clamp(0.0, 1.0);

    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        scopedThemeMgr,
      ]),
      builder: (BuildContext context, _) {
        final studioTheme = _effectivePianoRollTheme(context);
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scopedThemeMgr ?? widget.controller.themeManager,
          child: Focus(
            key: const Key('piano_roll_live_keyboard_deck'),
            autofocus: true,
            focusNode: _keyboardFocusNode,
            onKeyEvent: _handleQwertyKey,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTapDown: (_) {
                if (!_keyboardFocusNode.hasFocus) {
                  _keyboardFocusNode.requestFocus();
                }
              },
              child: Container(
                height: deckHeight,
                decoration: BoxDecoration(
                  color: studioTheme.surface,
                  border: Border(
                    top: BorderSide(color: studioTheme.divider, width: 0.8),
                  ),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    _buildLiveSynthConfigStrip(
                      isShortDesktopTray: isShortDesktopTray,
                      isCompact: isCompact,
                      synthStripHeight: synthStripHeight,
                      instId: instId,
                      activeWave: activeWave,
                      cutoffHz: cutoffHz,
                      resVal: resVal,
                      driveVal: driveVal,
                      attackNorm: attackNorm,
                    ),
                    Expanded(
                      child: _buildLivePianoKeysStrip(isCompact: isCompact),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
