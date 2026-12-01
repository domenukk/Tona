part of 'live_studio_right_inspector.dart';

extension _LiveStudioRightInspectorNotePart on LiveStudioRightInspectorState {
  Widget _buildNoteContextContent(StudioThemeData studioTheme) {
    final notes = _getNotesForContext();
    final seqSteps = widget.controller.activeMelodicSequence?.steps;
    final activeSeqSteps =
        seqSteps?.where((s) => !s.isRest && s.noteNames.isNotEmpty).toList() ??
        const <PianoRollStep>[];
    final noteCount = notes.isNotEmpty ? notes.length : activeSeqSteps.length;
    final stepTotal = math.max(
      1,
      (seqSteps != null && seqSteps.isNotEmpty) ? seqSteps.length : noteCount,
    );
    final safeStepIdx = _selectedNoteStepIndex.clamp(0, stepTotal - 1);
    final bpb = _resolveInspectorBeatsPerBar(widget.controller);
    final rangeStr =
        notes.isNotEmpty
            ? '${((notes.map((n) => n.start.value).reduce(math.min) / bpb).floor() + 1)}.${((notes.map((n) => n.start.value).reduce(math.min) % bpb) + 1).toInt()} - ${((notes.map((n) => n.start.value + n.duration.value).reduce(math.max) / bpb).floor() + 1)}.${((notes.map((n) => n.start.value + n.duration.value).reduce(math.max) % bpb) + 1).toInt()}'
            : (seqSteps != null && seqSteps.isNotEmpty
                ? '1.1 - ${(seqSteps.length / bpb).ceil()}.${((seqSteps.length - 1) % bpb.round()) + 1}'
                : '1.1 - 1.1');
    final avgLength =
        (seqSteps != null && seqSteps.isNotEmpty)
            ? seqSteps[safeStepIdx].durationSteps *
                (seqSteps.length <= 8 ? 1.0 : 0.25)
            : (notes.isNotEmpty
                ? notes.map((n) => n.duration.value).reduce((a, b) => a + b) /
                    notes.length
                : _noteDuration);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: <Widget>[
            Flexible(
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () => selectNoteStepIndex(0),
                child: Container(
                  key: const Key('inspector_note_title_badge'),
                  height: 20.0,
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      'Note Inspector',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.5,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: studioTheme.primaryText,
                      ),
                    ),
                  ),
                ),
              ),
            ),
            Row(
              key: const Key('inspector_note_step_selector'),
              children: <Widget>[
                InkWell(
                  key: const Key('inspector_note_step_prev'),
                  borderRadius: BorderRadius.circular(5.0),
                  onTap: () => selectNoteStepIndex(safeStepIdx - 1),
                  child: Container(
                    width: 18.0,
                    height: 18.0,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: TonaSvgIcon(
                      TonaIcon.chevronLeft,
                      size: 10.5,
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => selectNoteStepIndex(0),
                  child: Container(
                    key: const Key('inspector_note_step_badge'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 5.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        'Step ${safeStepIdx + 1}/$stepTotal',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: studioTheme.secondaryText,
                        ),
                      ),
                    ),
                  ),
                ),
                InkWell(
                  key: const Key('inspector_note_step_next'),
                  borderRadius: BorderRadius.circular(5.0),
                  onTap: () => selectNoteStepIndex(safeStepIdx + 1),
                  child: Container(
                    width: 18.0,
                    height: 18.0,
                    alignment: Alignment.center,
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: TonaSvgIcon(
                      TonaIcon.chevronRight,
                      size: 10.5,
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ],
            ),
            Container(
              key: const Key('inspector_note_count'),
              height: 20.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  '$noteCount Notes',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 8.0),
        Row(
          children: <Widget>[
            Expanded(
              child: _buildInfoCell(
                key: const Key('inspector_note_start_range'),
                label: 'Range',
                value: rangeStr,
                color: studioTheme.secondaryText,
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: _buildInfoCell(
                key: const Key('inspector_note_length'),
                label: 'Length',
                value: '${avgLength.toStringAsFixed(2)} beats',
                color: studioTheme.secondaryText,
              ),
            ),
          ],
        ),
        const SizedBox(height: 10.0),
        _buildSliderField(
          key: const Key('inspector_note_velocity_slider'),
          label: 'Velocity (Mean)',
          displayValue:
              '${((_noteVelocity / 127.0).clamp(0.0, 1.0) * 100.0).round()}%',
          value: _noteVelocity.clamp(1.0, 127.0),
          min: 1.0,
          max: 127.0,
          defaultValue: 114.3,
          color: studioTheme.accentCyan,
          onLiveChanged: (v) => _refreshInspectorState(() => _noteVelocity = v),
          onChanged: (v) {
            _refreshInspectorState(() => _noteVelocity = v);
            widget.controller.updatePianoRollStepProperty(
              seqIndex: widget.controller.selectedMelodicSequenceIndex,
              stepIndex: safeStepIdx,
              property: 'velocity',
              value: (v / 127.0).clamp(0.05, 1.0),
            );
          },
        ),
        _buildSliderField(
          key: const Key('inspector_note_velocity_spread_slider'),
          label: 'Velocity Spread',
          displayValue:
              '±${((_noteVelocitySpread.clamp(0.0, 64.0) / 127.0) * 100.0).round()}%',
          value: _noteVelocitySpread.clamp(0.0, 64.0),
          min: 0.0,
          max: 64.0,
          defaultValue: 0.0,
          color: studioTheme.accentLavender,
          onLiveChanged:
              (v) => _refreshInspectorState(() => _noteVelocitySpread = v),
          onChanged: (v) {
            _refreshInspectorState(() => _noteVelocitySpread = v);
            final seq = widget.controller.activeMelodicSequence;
            if (seq != null && seq.steps.isNotEmpty) {
              widget.controller.humanizeMelodicSequence(
                seqIndex: seq.sequenceIndex,
                timingBeats: 0.0,
                velocityAmount: (v / 127.0).clamp(0.0, 0.5),
              );
            } else {
              widget.controller.dispatchStudioEvent(<String, dynamic>{
                'event_kind': 'set_note_velocity_spread',
                'spread': v,
              });
            }
          },
        ),
        _buildSliderField(
          key: const Key('inspector_note_chance_slider'),
          label: 'Chance (%)',
          displayValue: '${_noteChance.round()}%',
          value: _noteChance.clamp(0.0, 100.0),
          min: 0.0,
          max: 100.0,
          defaultValue: 100.0,
          color: studioTheme.accentAmber,
          onLiveChanged: (v) => _refreshInspectorState(() => _noteChance = v),
          onChanged: (v) {
            _refreshInspectorState(() => _noteChance = v);
            widget.controller.updatePianoRollStepProperty(
              seqIndex: widget.controller.selectedMelodicSequenceIndex,
              stepIndex: safeStepIdx,
              property: 'chance',
              value: (v / 100.0).clamp(0.05, 1.0),
            );
          },
        ),
        _buildSliderField(
          key: const Key('inspector_note_duration_slider'),
          label: 'Duration',
          displayValue: '${_noteDuration.toStringAsFixed(2)} beats',
          value: _noteDuration.clamp(0.125, 16.0),
          min: 0.125,
          max: 16.0,
          defaultValue: 1.0,
          color: studioTheme.accentTeal,
          onLiveChanged: (v) => _refreshInspectorState(() => _noteDuration = v),
          onChanged: (v) {
            _refreshInspectorState(() => _noteDuration = v);
            final seq = widget.controller.activeMelodicSequence;
            if (seq != null && seq.steps.isNotEmpty) {
              final step =
                  seq.steps[safeStepIdx.clamp(0, seq.steps.length - 1)];
              widget.controller.updatePianoRollStep(
                seqIndex: seq.sequenceIndex,
                stepIndex: step.stepIndex,
                noteNames:
                    step.noteNames.isNotEmpty
                        ? step.noteNames
                        : <String>[widget.controller.lens.root],
                velocity: step.velocity,
                durationBeats: v,
                durationSteps: (seq.steps.length <= 8 ? v : v * 4.0).clamp(
                  0.125,
                  16.0,
                ),
                probability: step.probability,
              );
            }
          },
        ),
        const SizedBox(height: 6.0),
        Container(
          key: const Key('inspector_note_transpose_header_badge'),
          height: 18.0,
          padding: const EdgeInsets.symmetric(horizontal: 6.0),
          decoration: BoxDecoration(
            color: Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: Colors.transparent, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              'Pitch Transpose',
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: studioTheme.secondaryText,
              ),
            ),
          ),
        ),
        const SizedBox(height: 4.0),
        Row(
          children: <Widget>[
            Expanded(
              child: _buildTransposeBtn(
                const Key('inspector_note_transpose_minus_12'),
                '-12',
                -12,
                notes,
                studioTheme,
              ),
            ),
            const SizedBox(width: 4.0),
            Expanded(
              child: _buildTransposeBtn(
                const Key('inspector_note_transpose_minus_1'),
                '-1',
                -1,
                notes,
                studioTheme,
              ),
            ),
            const SizedBox(width: 4.0),
            Expanded(
              child: _buildTransposeBtn(
                const Key('inspector_note_transpose_plus_1'),
                '+1',
                1,
                notes,
                studioTheme,
              ),
            ),
            const SizedBox(width: 4.0),
            Expanded(
              child: _buildTransposeBtn(
                const Key('inspector_note_transpose_plus_12'),
                '+12',
                12,
                notes,
                studioTheme,
              ),
            ),
          ],
        ),
        const SizedBox(height: 10.0),
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap:
              () => _refreshInspectorState(() {
                _filterLockedSteps.clear();
                _panLockedSteps.clear();
                _bendLockedSteps.clear();
              }),
          child: Container(
            key: const Key('inspector_note_locks_header_badge'),
            height: 18.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                'Per-Note Expression Locks',
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: studioTheme.secondaryText,
                ),
              ),
            ),
          ),
        ),
        const SizedBox(height: 4.0),
        Row(
          children: <Widget>[
            Expanded(
              child: _buildLockChip(
                const Key('inspector_note_lock_filter'),
                'Filter Lock',
                _filterLockedSteps.contains(safeStepIdx),
                () {
                  final nextLocked = !_filterLockedSteps.contains(safeStepIdx);
                  _refreshInspectorState(
                    () =>
                        nextLocked
                            ? _filterLockedSteps.add(safeStepIdx)
                            : _filterLockedSteps.remove(safeStepIdx),
                  );
                  widget.controller.setActivePianoRollExpressionLane('cutoff');
                  widget.controller.updatePianoRollStepProperty(
                    seqIndex: widget.controller.selectedMelodicSequenceIndex,
                    stepIndex: safeStepIdx,
                    property: 'cutoff',
                    value: nextLocked ? 0.75 : 0.5,
                  );
                },
                studioTheme,
              ),
            ),
            const SizedBox(width: 4.0),
            Expanded(
              child: _buildLockChip(
                const Key('inspector_note_lock_pan'),
                'Pan Lock',
                _panLockedSteps.contains(safeStepIdx),
                () {
                  final nextLocked = !_panLockedSteps.contains(safeStepIdx);
                  _refreshInspectorState(
                    () =>
                        nextLocked
                            ? _panLockedSteps.add(safeStepIdx)
                            : _panLockedSteps.remove(safeStepIdx),
                  );
                  widget.controller.setActivePianoRollExpressionLane('pan');
                  widget.controller.updatePianoRollStepProperty(
                    seqIndex: widget.controller.selectedMelodicSequenceIndex,
                    stepIndex: safeStepIdx,
                    property: 'pan',
                    value: nextLocked ? 0.75 : 0.5,
                  );
                },
                studioTheme,
              ),
            ),
            const SizedBox(width: 4.0),
            Expanded(
              child: _buildLockChip(
                const Key('inspector_note_lock_bend'),
                'Bend Lock',
                _bendLockedSteps.contains(safeStepIdx),
                () {
                  final nextLocked = !_bendLockedSteps.contains(safeStepIdx);
                  _refreshInspectorState(
                    () =>
                        nextLocked
                            ? _bendLockedSteps.add(safeStepIdx)
                            : _bendLockedSteps.remove(safeStepIdx),
                  );
                  widget.controller.setActivePianoRollExpressionLane(
                    'mpe_pitch',
                  );
                  widget.controller.updatePianoRollStepProperty(
                    seqIndex: widget.controller.selectedMelodicSequenceIndex,
                    stepIndex: safeStepIdx,
                    property: 'mpe_pitch',
                    value: nextLocked ? 0.75 : 0.5,
                  );
                },
                studioTheme,
              ),
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildTransposeBtn(
    Key key,
    String label,
    int semi,
    List<NoteEntry> notes,
    StudioThemeData theme,
  ) => InkWell(
    key: key,
    onTap: () {
      final activeClip = _getActiveClip();
      final effectiveTrackId =
          activeClip?.trackId ??
          widget.controller.selectedArrangementTrackId ??
          (widget.controller.arrangementTrackStrips.isNotEmpty
              ? widget.controller.arrangementTrackStrips.first.trackId
              : null);
      final effectiveClipId =
          widget.controller.activeClipId ?? activeClip?.clipId;
      if (effectiveTrackId != null &&
          effectiveClipId != null &&
          notes.isNotEmpty) {
        widget.controller.postIntent(
          StudioIntentMoveNotes(
            trackId: _resolveTid(effectiveTrackId),
            clipId: _toClipId(effectiveClipId),
            noteIds: notes.map((n) => n.id).toList(),
            deltaPitch: semi,
            deltaStart: const Beat(0.0),
          ),
        );
      } else {
        widget.controller.transposeSequence(
          seqIndex: widget.controller.selectedMelodicSequenceIndex,
          semitones: semi,
        );
      }
      _refreshInspectorState(() {});
    },
    child: Container(
      height: 26.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      decoration: BoxDecoration(
        color: theme.card,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          label,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            fontWeight: FontWeight.w700,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: theme.primaryText,
          ),
        ),
      ),
    ),
  );

  Widget _buildLockChip(
    Key key,
    String label,
    bool isLocked,
    VoidCallback onToggle,
    StudioThemeData studioTheme,
  ) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    return InkWell(
      key: key,
      onTap: onToggle,
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        height: 26.0,
        padding: const EdgeInsets.symmetric(horizontal: 6.0),
        decoration: BoxDecoration(
          color:
              isLocked
                  ? studioTheme.accentCyan.withValues(alpha: 0.18)
                  : studioTheme.card,
          borderRadius: BorderRadius.circular(5.0),
          border: isLocked ? Border.all(color: activeCyan, width: 0.8) : null,
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            label,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: isLocked ? activeCyan : studioTheme.secondaryText,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildProjectContextContent(StudioThemeData studioTheme) {
    final rawRoot =
        widget.controller.lens.root.isNotEmpty
            ? widget.controller.lens.root
            : 'C';
    final root =
        rawRoot == 'C3' &&
                widget.controller.preferencesViewModel.projectRootNote == 'C'
            ? 'C'
            : rawRoot;
    final rawScale =
        widget.controller.lens.scale.isNotEmpty
            ? widget.controller.lens.scale
            : 'minor';
    final scale = rawScale.startsWith('#') ? rawScale.substring(1) : rawScale;
    final liveMeter =
        widget.controller.transport.timeSignature.isNotEmpty
            ? widget.controller.transport.timeSignature
            : _projectMeter;
    const meters = <String>['4/4', '3/4', '6/8', '5/4', '7/8'];
    void cycleRootNote() {
      const roots = <String>['C3', 'D3', 'Eb3', 'F3', 'G3', 'A3', 'Bb3'];
      final clean = root.startsWith('#') ? root.substring(1) : root;
      int end = clean.length;
      while (end > 0 &&
          clean.codeUnitAt(end - 1) >= 0x30 &&
          clean.codeUnitAt(end - 1) <= 0x39) {
        end--;
      }
      final pc = clean.substring(0, end);
      final curIdx = roots.indexWhere(
        (String r) =>
            r == root ||
            (r.startsWith(root) && r.length == root.length + 1) ||
            r == '${pc}3',
      );
      final next = roots[(curIdx + 1) % roots.length];
      widget.controller.setProjectRootNote(next);
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () {
            _refreshInspectorState(() {
              _projectMeter = '4/4';
              _projectSwing = 0.0;
              _projectLimiterCeiling = -0.3;
            });
            widget.controller.setBpm(120.0);
            widget.controller.setTimeSignature('4/4');
            widget.controller.setProjectScale('C', 'minor');
          },
          child: Container(
            key: const Key('inspector_project_title_badge'),
            height: 20.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                'Project: ${widget.controller.sessionTitle}',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color: studioTheme.primaryText,
                ),
              ),
            ),
          ),
        ),
        const SizedBox(height: 8.0),
        _buildSliderField(
          key: const Key('inspector_project_bpm'),
          label: 'Tempo (BPM)',
          displayValue:
              '${widget.controller.transport.bpm.toStringAsFixed(1)} BPM',
          value: widget.controller.transport.bpm.clamp(20.0, 300.0),
          min: 20.0,
          max: 300.0,
          defaultValue: 120.0,
          color: studioTheme.accentTeal,
          onLiveChanged: widget.controller.setBpmLive,
          onChanged: (v) {
            widget.controller.setBpm(v);
            _refreshInspectorState(() {});
          },
        ),
        _buildSliderField(
          key: const Key('inspector_project_swing_slider'),
          label: 'Swing (%)',
          displayValue: '${_projectSwing.round()}%',
          value: _projectSwing.clamp(0.0, 100.0),
          min: 0.0,
          max: 100.0,
          defaultValue: 0.0,
          color: studioTheme.accentAmber,
          onLiveChanged: (v) => _refreshInspectorState(() => _projectSwing = v),
          onChanged: (v) {
            _refreshInspectorState(() => _projectSwing = v);
            widget.controller.dispatchStudioEvent(<String, dynamic>{
              'event_kind': 'set_project_swing',
              'swing_pct': v,
            });
          },
        ),
        _buildSliderField(
          key: const Key('inspector_project_master_volume'),
          label: 'Master Volume',
          displayValue:
              '${widget.controller.masterVolumeDb.toStringAsFixed(1)} dB',
          value: widget.controller.masterVolumeDb.clamp(-36.0, 6.0),
          min: -36.0,
          max: 6.0,
          defaultValue: 0.0,
          color: studioTheme.accentCyan,
          onLiveChanged: widget.controller.setMasterVolumeDbLive,
          onChanged: widget.controller.setMasterVolumeDb,
        ),
        _buildSliderField(
          key: const Key('inspector_project_master_limiter'),
          label: 'Master Limiter Ceiling',
          displayValue: '${_projectLimiterCeiling.toStringAsFixed(1)} dB',
          value: _projectLimiterCeiling.clamp(-12.0, 0.0),
          min: -12.0,
          max: 0.0,
          defaultValue: -0.3,
          color: studioTheme.accentLavender,
          onLiveChanged: (v) {
            final clamped = v.clamp(-24.0, 0.0);
            _refreshInspectorState(() => _projectLimiterCeiling = clamped);
            widget.controller.setLiveNodeParameter(
              'master',
              'ceiling_db',
              clamped,
            );
          },
          onChanged: (v) {
            _refreshInspectorState(() => _projectLimiterCeiling = v);
            widget.controller.setMasterLimiterCeiling(v);
          },
        ),
        const SizedBox(height: 8.0),
        Row(
          children: <Widget>[
            Expanded(
              child: TonaZeroLatencyTap.ink(
                borderRadius: BorderRadius.circular(5.0),
                onTap: () {
                  final next =
                      meters[(meters.indexOf(liveMeter) + 1) % meters.length];
                  _refreshInspectorState(() => _projectMeter = next);
                  widget.controller.setTimeSignature(next);
                },
                onDoubleTap: () {
                  _refreshInspectorState(() => _projectMeter = '4/4');
                  widget.controller.setTimeSignature('4/4');
                },
                child: _buildInfoCell(
                  key: const Key('inspector_project_meter_selector'),
                  label: 'Meter',
                  value: liveMeter,
                  color: studioTheme.secondaryText,
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: TonaZeroLatencyTap.ink(
                borderRadius: BorderRadius.circular(5.0),
                onTap: widget.controller.cycleProjectScale,
                onDoubleTap:
                    () => widget.controller.setProjectScale('C', 'minor'),
                onLongPress: cycleRootNote,
                onSecondaryTap: cycleRootNote,
                child: _buildInfoCell(
                  key: const Key('inspector_project_root_key'),
                  label: 'Root & Key',
                  value: '$root $scale',
                  color: studioTheme.secondaryText,
                ),
              ),
            ),
          ],
        ),
      ],
    );
  }

  Widget _buildInfoCell({
    required Key key,
    required String label,
    required String value,
    required Color color,
  }) => _buildBorderlessInfoCell(
    key: key,
    label: label,
    value: value,
    color: color,
  );

  Widget _buildSliderField({
    required Key key,
    required String label,
    required String displayValue,
    required double value,
    required double min,
    required double max,
    required Color color,
    required ValueChanged<double> onChanged,
    double? defaultValue,
    ValueChanged<double>? onLiveChanged,
    ValueChanged<double>? onChangeEnd,
  }) => _buildBorderlessSliderField(
    key: key,
    label: label,
    displayValue: displayValue,
    value: value,
    min: min,
    max: max,
    defaultValue: defaultValue,
    color: color,
    onChanged: onChanged,
    onLiveChanged: onLiveChanged,
    onChangeEnd: onChangeEnd,
  );

  Widget _buildCodePanel(StudioThemeData studioTheme) {
    final c = widget.controller;
    final rawTabs = c.workspaceTrackFiles;
    final instPaths =
        c.lens.instruments.map((i) => 'tracks/${i.instrumentId}.tona').toSet();
    final trackTabs = <String>[
      if (rawTabs.contains('main.tona')) 'main.tona',
      for (final p in rawTabs)
        if (p != 'main.tona' && instPaths.contains(p)) p,
      for (final p in rawTabs)
        if (p != 'main.tona' && !instPaths.contains(p)) p,
    ];
    return Container(
      key: RightDockKeys.panelCode,
      color: studioTheme.surface,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Container(
            height: 32.0,
            color: studioTheme.card,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            child: Row(
              children: <Widget>[
                Expanded(
                  child: SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: Row(
                      children: <Widget>[
                        for (final filePath in trackTabs)
                          _buildTrackFileTab(filePath, studioTheme),
                        _buildAddTrackButton(trackTabs.length, studioTheme),
                      ],
                    ),
                  ),
                ),
                InkWell(
                  key: RightDockKeys.formatCodeButton,
                  onTap: c.formatScript,
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 4.0),
                    child: Tooltip(
                      message: 'Format Script (Shift+Alt+F)',
                      child: TonaSvgIcon(
                        TonaIcon.formatCode,
                        size: 14.0,
                        color: studioTheme.secondaryText,
                      ),
                    ),
                  ),
                ),
                InkWell(
                  key: RightDockKeys.evalCodeButton,
                  onTap:
                      () =>
                          c.activeTrackFile == 'main.tona'
                              ? c.loadScript(c.sourceCode, quantized: true)
                              : c.updateActiveFileSourceCode(
                                c.activeFileSourceCode,
                                quantized: true,
                              ),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 4.0),
                    child: Tooltip(
                      message: 'Run / Evaluate Script',
                      child: TonaSvgIcon(
                        TonaIcon.play,
                        size: 15.0,
                        color: studioTheme.secondaryText,
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
          Divider(height: 1, thickness: 0.8, color: studioTheme.divider),
          Expanded(
            child: TonaCodeEditorPanel(
              controller: widget.controller,
              showTrackFileTabs: false,
            ),
          ),
        ],
      ),
    );
  }
}
