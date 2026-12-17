part of 'piano_roll_and_drums_panel.dart';

extension _PianoRollHeaderPart on _PianoRollTouchStudioState {
  Widget _buildSequenceHeaderBar(
    List<MelodicSequenceLens> sequences,
    MelodicSequenceLens? activeSeq,
    int siblingGhostCount, {
    required bool showVelocityDrawer,
    required VoidCallback onToggleVelocityDrawer,
    bool compactVerticalTray = false,
  }) {
    final rawScale = controller.lens.scale.replaceFirst('#', '');
    final scaleLockLabel = PianoRollTouchStudio.formatCleanScaleLabel(
      controller.lens.root,
      rawScale,
      scaleLocked: controller.scaleLockEnabled,
    );

    final stepCount = activeSeq?.steps.length ?? 0;
    final activeGridLabel =
        activeSeq != null
            ? activeSeq.gridDivisionLabel
            : controller.detailEditor.pianoRollGridDivision;
    final isTripletGrid = activeGridLabel.endsWith('T');
    final isPolymetric =
        !isTripletGrid &&
        stepCount > 0 &&
        stepCount != 4 &&
        stepCount != 8 &&
        stepCount != 16 &&
        stepCount != 32 &&
        stepCount != 64 &&
        stepCount != 128;
    final gridLabel =
        isTripletGrid
            ? activeGridLabel
            : (isPolymetric
                ? '$stepCount:4 Poly'
                : '1/${stepCount <= 4
                    ? 4
                    : stepCount <= 8
                    ? 8
                    : 16}');

    final theme = _effectivePianoRollTheme(context);
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final activeAmber =
        isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
    final activeLavender =
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints headerBox) {
        final panelW =
            headerBox.maxWidth.isFinite
                ? headerBox.maxWidth
                : MediaQuery.sizeOf(context).width;
        final isCompact = panelW < 560.0;
        final isSub1100 = panelW < 1100.0;
        final isMedium = panelW < 1520.0;
        final instCount =
            sequences
                .map((MelodicSequenceLens s) => s.instrumentId)
                .toSet()
                .length;
        final distinctInsts = instCount == sequences.length;
        final singleInst = instCount == 1;
        final gap = SizedBox(
          width:
              isCompact
                  ? 1.0
                  : (panelW < 900.0 ? 1.5 : (isSub1100 ? 2.0 : 3.0)),
        );
        final seqPills = <Widget>[
          for (int idx = 0; idx < sequences.length; idx++)
            Padding(
              padding: EdgeInsets.only(
                right:
                    isCompact
                        ? 3.0
                        : (panelW < 900.0 ? 2.5 : (isSub1100 ? 4.0 : 6.0)),
              ),
              child: KeyedSubtree(
                key: Key('piano_roll_seq_selector_$idx'),
                child: TonaZeroLatencyTap.ink(
                  gestureKey: Key('piano_roll_seq_pill_$idx'),
                  onTap: () => controller.selectMelodicSequence(idx),
                  onDoubleTap: () {
                    controller.selectMelodicSequence(idx);
                    controller.toggleLoopSection(sequences[idx].sectionName);
                  },
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    height: 24.0,
                    key: Key('piano_roll_seq_pill_badge_$idx'),
                    padding: EdgeInsets.symmetric(
                      horizontal:
                          (isCompact || panelW < 900.0)
                              ? 4.0
                              : (isSub1100 ? 5.0 : (isMedium ? 7.0 : 10.0)),
                    ),
                    decoration: BoxDecoration(
                      color:
                          idx == controller.selectedMelodicSequenceIndex
                              ? (isLightMode
                                  ? activeAmber.withValues(alpha: 0.14)
                                  : theme.interactiveSurface)
                              : Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Text(
                            isSub1100
                                ? ((distinctInsts || sequences.length == 1)
                                    ? sequences[idx].instrumentId
                                    : (singleInst &&
                                            sequences.length >= 3 &&
                                            idx > 0 &&
                                            !isCompact
                                        ? '#${_shortSectionLabel(sequences[idx].sectionName, maxLen: 6)}'
                                        : '${sequences[idx].instrumentId}·${_shortSectionLabel(sequences[idx].sectionName, maxLen: 6)}'))
                                : (isMedium
                                    ? (sequences.length >= 4
                                        ? '${sequences[idx].instrumentId}·${_shortSectionLabel(sequences[idx].sectionName, maxLen: 6)}'
                                        : '${sequences[idx].instrumentId}·${sequences[idx].sectionName}')
                                    : sequences[idx].selectorLabel),
                            style: _prMonoStyle(
                              idx == controller.selectedMelodicSequenceIndex
                                  ? activeAmber
                                  : theme.secondaryText,
                              fontSize:
                                  isSub1100 ? 10.0 : (isCompact ? 10.5 : 11.5),
                              fontWeight:
                                  idx == controller.selectedMelodicSequenceIndex
                                      ? FontWeight.w600
                                      : FontWeight.w400,
                            ),
                          ),
                          if (!isMedium ||
                              (!isSub1100 &&
                                  !isCompact &&
                                  idx ==
                                      controller
                                          .selectedMelodicSequenceIndex)) ...<
                            Widget
                          >[
                            const SizedBox(width: 4.0),
                            Container(
                              key: Key('piano_roll_seq_steps_badge_$idx'),
                              height: 16.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 4.0,
                              ),
                              decoration: _prClearDeco(),
                              child: Center(
                                widthFactor: 1.0,
                                child: Text(
                                  '${sequences[idx].steps.length}st',
                                  style: _prMonoStyle(theme.secondaryText),
                                ),
                              ),
                            ),
                          ],
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
        ];

        Widget pill(
          Key key,
          String label,
          VoidCallback onTap, {
          TonaIcon? icon,
          Color? accent,
          String? tip,
          double? width,
          String? semantic,
        }) => SequencerActionPillButton(
          key: key,
          label: label,
          icon: icon,
          accentColor: accent,
          tooltip: tip,
          fixedWidth: width,
          semanticLabel: semantic,
          onTap: onTap,
        );

        final actionPills = <Widget>[
          if (_selectedNoteKeys.isNotEmpty) ...<Widget>[
            pill(
              const Key('piano_roll_transpose_selection_down_btn'),
              '1 ST Sel',
              () => _transposeSelectedNotes(-1, activeSeq),
              icon: TonaIcon.arrowDown,
              accent: AppConstants.accentLavender,
            ),
            const SizedBox(width: 4.0),
            pill(
              const Key('piano_roll_transpose_selection_up_btn'),
              '1 ST Sel',
              () => _transposeSelectedNotes(1, activeSeq),
              icon: TonaIcon.arrowUp,
              accent: AppConstants.accentLavender,
            ),
            const SizedBox(width: 4.0),
            pill(
              const Key('piano_roll_clear_selection_btn'),
              'Clear (${_selectedNoteKeys.length})',
              () => _refreshPianoRollState(_selectedNoteKeys.clear),
              icon: TonaIcon.close,
              accent: AppConstants.mutedText,
            ),
            const SizedBox(width: 4.0),
          ],
          GestureDetector(
            behavior: HitTestBehavior.translucent,
            onSecondaryTap: () => _showProjectScalePickerDialog(context),
            child: pill(
              AppConstants.scaleLockToggleKey,
              PianoRollTouchStudio.formatCleanScaleLabel(
                controller.lens.root,
                rawScale,
                scaleLocked: controller.scaleLockEnabled,
                compact: panelW < 920.0,
              ),
              controller.toggleScaleLock,
              icon:
                  (isCompact || panelW < 920.0) ? null : TonaIcon.musicLibrary,
              accent:
                  controller.scaleLockEnabled ? AppConstants.accentTeal : null,
              tip:
                  controller.scaleLockEnabled
                      ? 'Scale Lock ($scaleLockLabel) — right-click to change key'
                      : 'Scale Lock Off (Chromatic) — right-click to change key',
            ),
          ),
          if (panelW >= 860.0)
            SequencerActionPillButton(
              key: const Key('piano_roll_scale_picker_btn'),
              label: '',
              icon: TonaIcon.chevronDown,
              horizontalPadding: 2.0,
              iconSize: 10.5,
              accentColor: AppConstants.secondaryText,
              tooltip: 'Change Project Key & Scale',
              semanticLabel: 'Change Project Key & Scale',
              onTap: () => _showProjectScalePickerDialog(context),
            ),
          gap,
          pill(
            const Key('piano_roll_fold_scale_btn'),
            (isCompact || panelW < 920.0) ? '' : 'Fold',
            () => _refreshPianoRollState(() => _foldToScale = !_foldToScale),
            icon: TonaIcon.layers,
            accent:
                _foldToScale
                    ? AppConstants.accentTeal
                    : AppConstants.secondaryText,
            tip: 'Fold Rows to Scale',
          ),
          if (activeSeq != null &&
              activeSeq.sectionName.trim().isNotEmpty) ...<Widget>[
            gap,
            Builder(
              builder: (BuildContext _) {
                final secClean =
                    activeSeq.sectionName.replaceFirst('#', '').trim();
                final isLoopingSec = controller.isSectionLooped(secClean);
                return pill(
                  const Key('piano_roll_loop_section_btn'),
                  (isCompact || panelW < 920.0) ? '' : 'Loop',
                  () => controller.toggleLoopSection(secClean),
                  icon: TonaIcon.repeatLoop,
                  accent:
                      isLoopingSec
                          ? AppConstants.accentAmber
                          : AppConstants.secondaryText,
                  tip:
                      isLoopingSec
                          ? 'Looping #$secClean (click to stop looping section)'
                          : 'Loop #$secClean while editing',
                );
              },
            ),
          ],
          gap,
          pill(
            const Key('piano_roll_velocity_drawer_toggle_btn'),
            isCompact ? '' : (panelW < 920.0 ? 'Vel' : 'Velocity'),
            onToggleVelocityDrawer,
            icon: TonaIcon.sliders,
            accent:
                showVelocityDrawer
                    ? AppConstants.accentAmber
                    : AppConstants.secondaryText,
            tip:
                showVelocityDrawer
                    ? 'Hide Velocity Lane'
                    : 'Show Velocity Lane',
          ),
          gap,
          pill(
            const Key('piano_roll_tools_drawer_toggle_btn'),
            (isCompact || panelW < 920.0) ? '' : 'Tools',
            () => _refreshPianoRollState(
              () => _showExpressiveTools = !_showExpressiveTools,
            ),
            icon: TonaIcon.drawPencil,
            accent:
                _showExpressiveTools
                    ? AppConstants.accentCyan
                    : AppConstants.secondaryText,
            tip:
                _showExpressiveTools
                    ? 'Hide Note Tools'
                    : 'Show Note & MIDI Tools',
          ),
          if (activeSeq != null && panelW >= 1080.0) ...<Widget>[
            gap,
            for (final bars
                in _PianoRollExpressivePart._kPianoRollBarLengthChoices)
              Padding(
                padding: const EdgeInsets.only(right: 1.5),
                child: SequencerActionPillButton(
                  key: Key('piano_roll_bars_$bars'),
                  label: '${bars}B',
                  horizontalPadding: 5.0,
                  accentColor:
                      _resolveActiveSequenceBars(activeSeq) == bars
                          ? activeAmber
                          : AppConstants.secondaryText,
                  tooltip: 'Resize clip to $bars bar${bars == 1 ? '' : 's'}',
                  onTap:
                      () => controller.setPianoRollBarCount(
                        seqIndex: activeSeq.sequenceIndex,
                        barCount: bars,
                      ),
                ),
              ),
          ],
          if (activeSeq != null)
            for (final qual
                in panelW < 420.0
                    ? const <String>[]
                    : panelW < 1260.0
                    ? const <String>['m9']
                    : const <String>['m9', 'maj7', 'sus4']) ...<Widget>[
              gap,
              KeyedSubtree(
                key: Key('piano_roll_stamp_${qual}_btn'),
                child: pill(
                  Key('piano_roll_chord_stamp_$qual'),
                  qual,
                  () => _stampChordOnSelectedStep(activeSeq, qual),
                  tip: 'Stamp $qual chord',
                ),
              ),
            ],
          if (_showExpressiveTools && activeSeq != null) ...<Widget>[
            gap,
            pill(
              const Key('piano_roll_transpose_down_btn'),
              '',
              () => controller.transposeSequence(
                seqIndex: activeSeq.sequenceIndex,
                semitones: -1,
              ),
              icon: TonaIcon.arrowDown,
              tip: 'Transpose Down 1 Semitone',
            ),
            gap,
            pill(
              const Key('piano_roll_transpose_up_btn'),
              '',
              () => controller.transposeSequence(
                seqIndex: activeSeq.sequenceIndex,
                semitones: 1,
              ),
              icon: TonaIcon.arrowUp,
              tip: 'Transpose Up 1 Semitone',
            ),
            gap,
            pill(
              const Key('piano_roll_append_step_btn'),
              '',
              () => controller.appendPianoRollStep(
                seqIndex: activeSeq.sequenceIndex,
                noteName: controller.lens.root,
              ),
              icon: TonaIcon.add,
              tip: 'Append Step',
            ),
            gap,
            pill(
              const Key('piano_roll_slide_note_btn'),
              isSub1100 ? '' : 'Glide',
              () => _applySlideToSelectedStep(activeSeq),
              icon: TonaIcon.curveSmooth,
              tip: 'Pitch Slide / Glide',
            ),
            if (siblingGhostCount > 0) ...<Widget>[
              gap,
              KeyedSubtree(
                key: const Key('piano_roll_ghost_notes_toggle'),
                child: pill(
                  const Key('piano_roll_ghost_toggle_btn'),
                  '',
                  () => _refreshPianoRollState(
                    () => _showGhostNotes = !_showGhostNotes,
                  ),
                  icon: TonaIcon.ghostNotes,
                  accent:
                      _showGhostNotes
                          ? AppConstants.accentCyan
                          : AppConstants.mutedText,
                  tip: _showGhostNotes ? 'Ghost Notes: On' : 'Ghost Notes: Off',
                ),
              ),
            ],
            gap,
            KeyedSubtree(
              key: const Key('piano_roll_live_keys_toggle'),
              child: pill(
                const Key('piano_roll_live_keys_mode_btn'),
                '',
                () => _refreshPianoRollState(
                  () => _liveKeysDeckOpen = !_liveKeysDeckOpen,
                ),
                icon: TonaIcon.piano,
                accent:
                    _liveKeysDeckOpen
                        ? AppConstants.accentCyan
                        : AppConstants.secondaryText,
                tip: 'Live Keys',
                semantic: 'Live Keys',
              ),
            ),
            gap,
            pill(
              const Key('piano_roll_live_record_btn'),
              '',
              () => _refreshPianoRollState(() {
                _liveRecordArmed = !_liveRecordArmed;
                if (_liveRecordArmed) _liveKeysDeckOpen = true;
              }),
              icon: TonaIcon.circle,
              accent:
                  _liveRecordArmed
                      ? AppConstants.statusError
                      : AppConstants.secondaryText,
              tip: 'Record Step Input',
            ),
            gap,
            pill(
              const Key('piano_roll_fold_active_btn'),
              '',
              () => _refreshPianoRollState(
                () => _foldToActiveNotes = !_foldToActiveNotes,
              ),
              icon: TonaIcon.locate,
              accent:
                  _foldToActiveNotes
                      ? AppConstants.accentCyan
                      : AppConstants.mutedText,
              tip: 'Fold to Active Notes',
            ),
          ],
          gap,
          pill(
            const Key('piano_roll_zoom_out_btn'),
            '',
            () => _setPianoRollZoom(
              _horizontalZoom / kPianoRollZoomButtonHFactor,
              _verticalZoom / kPianoRollZoomButtonVFactor,
            ),
            icon: TonaIcon.zoomOut,
            tip: 'Zoom Out (Ctrl+Scroll / Alt+Scroll)',
          ),
          gap,
          pill(
            const Key('piano_roll_zoom_in_btn'),
            '',
            () => _setPianoRollZoom(
              _horizontalZoom * kPianoRollZoomButtonHFactor,
              _verticalZoom * kPianoRollZoomButtonVFactor,
            ),
            icon: TonaIcon.zoomIn,
            tip: 'Zoom In (Ctrl+Scroll / Alt+Scroll)',
          ),
          gap,
          pill(
            const Key('piano_roll_zoom_fit_btn'),
            '',
            () => _setPianoRollZoom(1.0, 1.0, fitToView: true),
            icon: TonaIcon.fitScreen,
            tip: 'Reset Zoom (Ctrl+0)',
          ),
          if (_showExpressiveTools && activeSeq != null) ...<Widget>[
            gap,
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => _setPianoRollZoom(1.0, 1.0, fitToView: true),
              child: Container(
                key: const Key('piano_roll_grid_badge'),
                height: 24.0,
                padding: EdgeInsets.symmetric(
                  horizontal: isCompact ? 4.0 : (isSub1100 ? 5.0 : 6.5),
                ),
                decoration: _prClearDeco(),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    isSub1100
                        ? (isTripletGrid
                            ? activeGridLabel
                            : (isPolymetric
                                ? '$stepCount:4'
                                : '${stepCount}st'))
                        : gridLabel,
                    style: _prMonoStyle(
                      isPolymetric
                          ? activeLavender
                          : (isTripletGrid ? activeCyan : theme.secondaryText),
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
              ),
            ),
          ],
        ];

        final Widget primaryBar =
            isCompact
                ? _buildCompactSequenceHeaderBar(
                  sequences: sequences,
                  seqPills: seqPills,
                  actionPills: actionPills,
                  distinctInsts: distinctInsts,
                )
                : Container(
                  height:
                      compactVerticalTray
                          ? 26.0
                          : (_liveKeysDeckOpen ? 28.0 : 34.0),
                  padding: EdgeInsets.only(
                    left: isSub1100 ? 6.0 : AppConstants.horizontalPadding,
                  ),
                  color: theme.surface,
                  child: Row(
                    children: <Widget>[
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: () {
                          controller.selectMelodicSequence(0);
                          _setPianoRollZoom(1.0, 1.0);
                        },
                        child: Container(
                          key: const Key('piano_roll_header_icon_badge'),
                          width: 24.0,
                          height: 24.0,
                          alignment: Alignment.center,
                          decoration: _prClearDeco(),
                          child: TonaSvgIcon(
                            TonaIcon.grid,
                            size: isSub1100 ? 12.0 : 13.5,
                            color: theme.secondaryText,
                          ),
                        ),
                      ),
                      SizedBox(width: isSub1100 ? 4.0 : 8.0),
                      ConstrainedBox(
                        constraints: BoxConstraints(
                          maxWidth: math.min(
                            panelW *
                                (panelW < 760.0
                                    ? 0.24
                                    : (isSub1100
                                        ? (sequences.length >= 4 ? 0.36 : 0.33)
                                        : 0.36)),
                            panelW < 760.0
                                ? 140.0
                                : (isSub1100
                                    ? (sequences.length >= 4 ? 290.0 : 265.0)
                                    : 420.0),
                          ),
                        ),
                        child: ClipRect(
                          child: SingleChildScrollView(
                            scrollDirection: Axis.horizontal,
                            clipBehavior: Clip.hardEdge,
                            padding: const EdgeInsets.only(right: 6.0),
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: seqPills,
                            ),
                          ),
                        ),
                      ),
                      Container(
                        width: 0.8,
                        height: 18.0,
                        margin: EdgeInsets.symmetric(
                          horizontal: isSub1100 ? 3.0 : 6.0,
                        ),
                        color: theme.divider,
                      ),
                      Expanded(
                        child: ClipRect(
                          child: SingleChildScrollView(
                            scrollDirection: Axis.horizontal,
                            clipBehavior: Clip.hardEdge,
                            padding: EdgeInsets.only(
                              right:
                                  isSub1100
                                      ? 10.0
                                      : AppConstants.horizontalPadding,
                            ),
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: actionPills,
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                );

        if (_showDrumMatrixInCompactMode ||
            _showSamplerInCompactMode ||
            activeSeq == null ||
            !_showExpressiveTools) {
          return primaryBar;
        }

        return Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            primaryBar,
            _buildExpressiveToolAndMidiStrip(
              activeSeq: activeSeq,
              activeGridLabel: activeGridLabel,
              theme: theme,
              activeCyan: activeCyan,
              activeAmber: activeAmber,
              activeTeal: activeTeal,
              activeLavender: activeLavender,
            ),
          ],
        );
      },
    );
  }

  /// Compact, borderless M39.8 expressive editing strip:
  /// Tools (Select / Pencil / Brush), Grid (1/8..1/16T), Ratchets (*1..*4),
  /// Micro-timing Nudge (±ms), Selection Clipboard (Copy/Paste/Del/Dur+),
  /// and MIDI Recording (Overdub/Replace, Quant On/Off, Capture MIDI).
  Widget _buildExpressiveToolAndMidiStrip({
    required MelodicSequenceLens activeSeq,
    required String activeGridLabel,
    required StudioThemeData theme,
    required Color activeCyan,
    required Color activeAmber,
    required Color activeTeal,
    required Color activeLavender,
  }) {
    final tool = controller.detailEditor.pianoRollToolMode;
    final recMode = controller.detailEditor.midiRecordMode;
    final recQuant = controller.detailEditor.midiRecordQuantizeEnabled;
    final retroCount = controller.detailEditor.timedRetroactiveMidiNotes.length;
    final inspected = _resolveInspectedNote(activeSeq);
    final currentRatchet = inspected.spec?.ratchet ?? 1;
    final currentNudgeBeats = inspected.spec?.nudgeBeats ?? 0.0;
    final rawBpm =
        controller.lens.bpm > 0.0
            ? controller.lens.bpm
            : controller.transport.bpm;
    final bpm = rawBpm.clamp(20.0, 300.0);
    final nudgeMs = (currentNudgeBeats * (60000.0 / bpm)).round();

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints stripBox) {
        final stripW =
            stripBox.maxWidth.isFinite
                ? stripBox.maxWidth
                : MediaQuery.sizeOf(context).width;
        final isTight = stripW < 1260.0;
        final isVeryTight = stripW < 1080.0;
        final isTabletStrip = stripW < 920.0;
        final isCompactStrip = stripW < 860.0;
        final double pillPad =
            isCompactStrip
                ? 1.6
                : (isTabletStrip
                    ? 2.8
                    : (isVeryTight ? 3.5 : (isTight ? 4.2 : 6.0)));
        final double iconSz = isTabletStrip ? 9.5 : (isTight ? 10.5 : 12.0);
        final double gapW =
            isCompactStrip
                ? 0.5
                : (isTabletStrip
                    ? 1.0
                    : (isVeryTight ? 1.5 : (isTight ? 2.0 : 3.0)));
        final double sepMargin =
            isCompactStrip
                ? 0.8
                : (isTabletStrip
                    ? 1.5
                    : (isVeryTight ? 2.2 : (isTight ? 3.2 : 5.0)));
        final bool omitToolIcons = isCompactStrip || isTabletStrip;
        final bool hasClipboard =
            _selectedNoteKeys.isNotEmpty || _copiedNotes.isNotEmpty;

        Widget sep() => Container(
          width: 0.8,
          height: 15.0,
          margin: EdgeInsets.symmetric(horizontal: sepMargin),
          color: theme.divider,
        );

        return Container(
          key: const Key('piano_roll_m39_8_tools_strip'),
          height: 26.0,
          color: theme.background,
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: EdgeInsets.only(
              left:
                  isCompactStrip
                      ? 4.0
                      : (isTight ? 6.0 : AppConstants.horizontalPadding),
              right:
                  isCompactStrip
                      ? 4.0
                      : (isTight ? 10.0 : AppConstants.horizontalPadding),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                SequencerActionPillButton(
                  key: const Key('piano_roll_select_tool_btn'),
                  label: '',
                  icon: TonaIcon.pointerCursor,
                  horizontalPadding: pillPad,
                  iconSize: iconSz,
                  accentColor:
                      tool == PianoRollToolMode.select
                          ? activeCyan
                          : AppConstants.secondaryText,
                  tooltip: 'Marquee Select Tool',
                  onTap:
                      () => controller.detailEditor.setPianoRollToolMode(
                        PianoRollToolMode.select,
                      ),
                ),
                SizedBox(width: gapW),
                SequencerActionPillButton(
                  key: const Key('piano_roll_pencil_tool_btn'),
                  label: '',
                  icon: TonaIcon.drawPencil,
                  horizontalPadding: pillPad,
                  iconSize: iconSz,
                  accentColor:
                      tool == PianoRollToolMode.pencil
                          ? activeAmber
                          : AppConstants.secondaryText,
                  tooltip: 'Draw Note Tool',
                  onTap:
                      () => controller.detailEditor.setPianoRollToolMode(
                        PianoRollToolMode.pencil,
                      ),
                ),
                SizedBox(width: gapW),
                SequencerActionPillButton(
                  key: const Key('piano_roll_brush_tool_btn'),
                  label: '',
                  icon: TonaIcon.paintBrush,
                  horizontalPadding: pillPad,
                  iconSize: iconSz,
                  accentColor:
                      tool == PianoRollToolMode.brush
                          ? activeTeal
                          : AppConstants.secondaryText,
                  tooltip: 'Paint Notes Tool',
                  onTap:
                      () => controller.detailEditor.setPianoRollToolMode(
                        PianoRollToolMode.brush,
                      ),
                ),
                sep(),
                if (stripW < 1080.0) ...<Widget>[
                  for (final bars
                      in _PianoRollExpressivePart
                          ._kPianoRollBarLengthChoices) ...<Widget>[
                    SequencerActionPillButton(
                      key: Key('piano_roll_bars_$bars'),
                      label: '${bars}B',
                      horizontalPadding: pillPad,
                      accentColor:
                          _resolveActiveSequenceBars(activeSeq) == bars
                              ? activeAmber
                              : AppConstants.secondaryText,
                      tooltip:
                          'Resize clip to $bars bar${bars == 1 ? '' : 's'}',
                      onTap:
                          () => controller.setPianoRollBarCount(
                            seqIndex: activeSeq.sequenceIndex,
                            barCount: bars,
                          ),
                    ),
                    SizedBox(width: gapW),
                  ],
                  sep(),
                ],
                for (
                  int gi = 0;
                  gi < PolyphonicPianoRollCodec.gridDivisions.length;
                  gi++
                ) ...<Widget>[
                  if (gi > 0) SizedBox(width: gapW),
                  Builder(
                    builder: (_) {
                      final grid = PolyphonicPianoRollCodec.gridDivisions[gi];
                      return SequencerActionPillButton(
                        key: Key(
                          'piano_roll_grid_${grid.replaceAll('/', '_').toLowerCase()}_btn',
                        ),
                        label: grid,
                        horizontalPadding: pillPad,
                        accentColor:
                            activeGridLabel.toUpperCase() == grid
                                ? activeCyan
                                : AppConstants.secondaryText,
                        tooltip: 'Grid Division $grid',
                        onTap:
                            () => controller.setPianoRollGridDivision(
                              seqIndex: activeSeq.sequenceIndex,
                              grid: grid,
                            ),
                      );
                    },
                  ),
                ],
                sep(),
                for (int rat = 1; rat <= 4; rat++) ...<Widget>[
                  if (rat > 1) SizedBox(width: gapW),
                  SequencerActionPillButton(
                    key: Key('piano_roll_ratchet_${rat}_btn'),
                    label: '*$rat',
                    horizontalPadding:
                        isCompactStrip ? 1.6 : (isTight ? 3.5 : pillPad),
                    accentColor:
                        currentRatchet == rat && rat > 1
                            ? activeLavender
                            : AppConstants.secondaryText,
                    tooltip:
                        rat == 1
                            ? 'Normal (No Ratchet)'
                            : 'Melodic Ratchet *$rat',
                    onTap: () {
                      final live = _resolveInspectedNote(activeSeq);
                      controller.setPianoRollStepRatchet(
                        seqIndex: activeSeq.sequenceIndex,
                        stepIndex: live.stepIndex,
                        pitchMidi: live.pitchMidi,
                        ratchet: rat,
                      );
                    },
                  ),
                ],
                sep(),
                SequencerActionPillButton(
                  key: const Key('piano_roll_nudge_left_btn'),
                  label: '',
                  icon: TonaIcon.chevronLeft,
                  horizontalPadding:
                      isCompactStrip ? 2.0 : (isTight ? 4.0 : 5.0),
                  iconSize: iconSz,
                  tooltip: 'Nudge Note Earlier (-0.02 beats)',
                  onTap: () {
                    final live = _resolveInspectedNote(activeSeq);
                    final curNudge = live.spec?.nudgeBeats ?? 0.0;
                    controller.setPianoRollStepNudge(
                      seqIndex: activeSeq.sequenceIndex,
                      stepIndex: live.stepIndex,
                      pitchMidi: live.pitchMidi,
                      nudgeBeats: (curNudge - 0.02).clamp(-0.45, 0.45),
                    );
                  },
                ),
                SizedBox(width: gapW),
                Container(
                  key: const Key('piano_roll_nudge_readout'),
                  height: 22.0,
                  padding: EdgeInsets.symmetric(
                    horizontal: isCompactStrip ? 1.5 : (isTight ? 3.5 : 5.0),
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    nudgeMs == 0
                        ? '0ms'
                        : '${nudgeMs > 0 ? '+' : ''}${nudgeMs}ms',
                    style: _prMonoStyle(
                      nudgeMs != 0 ? activeTeal : theme.secondaryText,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                ),
                SizedBox(width: gapW),
                SequencerActionPillButton(
                  key: const Key('piano_roll_nudge_right_btn'),
                  label: '',
                  icon: TonaIcon.chevronRight,
                  horizontalPadding:
                      isCompactStrip ? 2.0 : (isTight ? 4.0 : 5.0),
                  iconSize: iconSz,
                  tooltip: 'Nudge Note Later (+0.02 beats)',
                  onTap: () {
                    final live = _resolveInspectedNote(activeSeq);
                    final curNudge = live.spec?.nudgeBeats ?? 0.0;
                    controller.setPianoRollStepNudge(
                      seqIndex: activeSeq.sequenceIndex,
                      stepIndex: live.stepIndex,
                      pitchMidi: live.pitchMidi,
                      nudgeBeats: (curNudge + 0.02).clamp(-0.45, 0.45),
                    );
                  },
                ),
                if (hasClipboard) ...<Widget>[
                  sep(),
                  if (_selectedNoteKeys.isNotEmpty) ...<Widget>[
                    SequencerActionPillButton(
                      key: const Key('piano_roll_copy_selection_btn'),
                      label: 'Copy',
                      icon: isTight ? null : TonaIcon.copy,
                      horizontalPadding: pillPad,
                      onTap: () => _copySelectedNotes(activeSeq),
                    ),
                    SizedBox(width: gapW),
                    SequencerActionPillButton(
                      key: const Key('piano_roll_resize_selection_plus_btn'),
                      label: 'Dur+',
                      horizontalPadding: pillPad,
                      onTap: () => _resizeSelectedNotesGroup(activeSeq, 1.0),
                    ),
                    SizedBox(width: gapW),
                    SequencerActionPillButton(
                      key: const Key('piano_roll_delete_selection_btn'),
                      label: 'Del',
                      icon: isTight ? null : TonaIcon.trash,
                      horizontalPadding: pillPad,
                      accentColor: AppConstants.statusError,
                      onTap: () => _deleteSelectedNotes(activeSeq),
                    ),
                    if (_copiedNotes.isNotEmpty) SizedBox(width: gapW),
                  ],
                  if (_copiedNotes.isNotEmpty)
                    SequencerActionPillButton(
                      key: const Key('piano_roll_paste_selection_btn'),
                      label: 'Paste',
                      horizontalPadding: pillPad,
                      accentColor: activeTeal,
                      onTap: () => _pasteCopiedNotes(activeSeq),
                    ),
                ],
                sep(),
                SequencerActionPillButton(
                  key: const Key('piano_roll_record_mode_btn'),
                  label: recMode.label,
                  icon: omitToolIcons ? null : TonaIcon.recordDot,
                  horizontalPadding: pillPad,
                  iconSize: iconSz,
                  accentColor:
                      recMode == MidiRecordMode.replace
                          ? activeAmber
                          : AppConstants.secondaryText,
                  tooltip: 'Toggle MIDI Record Mode (Overdub / Replace)',
                  onTap: controller.detailEditor.toggleMidiRecordMode,
                ),
                SizedBox(width: gapW),
                SequencerActionPillButton(
                  key: const Key('piano_roll_record_quantize_btn'),
                  label: '',
                  icon: TonaIcon.magnet,
                  horizontalPadding: pillPad,
                  iconSize: iconSz,
                  accentColor: recQuant ? activeTeal : null,
                  tooltip:
                      recQuant ? 'Record Quantize: On' : 'Record Quantize: Off',
                  onTap: controller.detailEditor.toggleMidiRecordQuantize,
                ),
                SizedBox(width: gapW),
                SequencerActionPillButton(
                  key: const Key('piano_roll_retroactive_capture_btn'),
                  label: retroCount > 0 ? 'Capture ($retroCount)' : 'Capture',
                  icon: omitToolIcons ? null : TonaIcon.cameraSnap,
                  horizontalPadding: pillPad,
                  iconSize: iconSz,
                  accentColor:
                      retroCount > 0 ? activeCyan : AppConstants.secondaryText,
                  tooltip: 'Commit Retroactive MIDI Capture',
                  onTap:
                      () => controller.commitTimedRetroactiveMidiCapture(
                        seqIndex: activeSeq.sequenceIndex,
                      ),
                ),
                sep(),
                SequencerActionPillButton(
                  key: const Key('piano_roll_offgrid_snap_btn'),
                  label: _freeOffGridDrag ? 'Free: On' : 'Free',
                  icon: omitToolIcons ? null : TonaIcon.sliders,
                  horizontalPadding: pillPad,
                  iconSize: iconSz,
                  accentColor:
                      _freeOffGridDrag
                          ? activeTeal
                          : AppConstants.secondaryText,
                  tooltip:
                      'Toggle Free Off-Grid Note Drag (writes micro-timing nudge: without Alt)',
                  onTap:
                      () => _refreshPianoRollState(
                        () => _freeOffGridDrag = !_freeOffGridDrag,
                      ),
                ),
                SizedBox(width: gapW),
                SequencerActionPillButton(
                  key: const Key('piano_roll_humanize_btn'),
                  label: 'Humanize',
                  horizontalPadding: pillPad,
                  tooltip:
                      'Humanize timing (nudge:) and velocity in one atomic edit',
                  onTap: () => _applyHumanizeToSequence(activeSeq),
                ),
                SizedBox(width: gapW),
                SequencerActionPillButton(
                  key: const Key('piano_roll_strum_btn'),
                  label: isTight ? 'Strum' : 'Strum ${_strumDirection.label}',
                  horizontalPadding: pillPad,
                  tooltip:
                      'Stagger chord note timing offsets (${_strumDirection.label} — cycles Up/Down/Alt)',
                  onTap: () => _applyStrumToSequence(activeSeq),
                ),
                SizedBox(width: gapW),
                SequencerActionPillButton(
                  key: const Key('piano_roll_legato_btn'),
                  label: 'Legato',
                  horizontalPadding: pillPad,
                  tooltip:
                      'Extend note durations to connect smoothly to next onset',
                  onTap: () => _applyLegatoToSequence(activeSeq),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}
