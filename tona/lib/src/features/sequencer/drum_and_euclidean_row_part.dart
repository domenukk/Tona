part of 'drum_and_euclidean_matrix_panel.dart';

extension TonaStudioControllerHoverInfoCompat on TonaStudioController {
  String get hoverInfo => activeHoverInfo;
}

class _DrumPatternRow extends StatefulWidget {
  const _DrumPatternRow({
    required this.pattern,
    required this.isSelected,
    required this.controller,
    required this.sixteenthStepNotifier,
    this.activeBarPage = 0,
    this.compactVertical = false,
    this.stepRowHeight,
    this.onSelectTap,
  });

  final DrumPatternLens pattern;
  final bool isSelected;
  final TonaStudioController controller;
  final ValueListenable<int> sixteenthStepNotifier;
  final int activeBarPage;
  final bool compactVertical;
  final double? stepRowHeight;
  final VoidCallback? onSelectTap;

  @override
  State<_DrumPatternRow> createState() => _DrumPatternRowState();
}

class _DrumPatternRowState extends State<_DrumPatternRow> {
  int? _dragStepIndex;
  bool _dragIsProbability = false;
  double? _dragPreviewVelocity;
  double? _dragPreviewProbability;
  DrumStepState? _dragPreviewState;
  int? _previewEuclidHits;
  int? _previewEuclidSteps;
  int? _previewEuclidRotation;

  String get _rowKeySlug =>
      widget.pattern.patternIndex >= 0
          ? '${widget.pattern.patternIndex}'
          : 'inactive_${widget.pattern.sectionName}_${widget.pattern.instrumentId}';

  void _updateRowState(VoidCallback fn) {
    if (mounted) setState(fn);
  }

  void _scrubEuclideanLive({
    required int hits,
    required int steps,
    required int rotate,
  }) {
    final clampedSteps = steps.clamp(1, 32);
    final clampedHits = hits.clamp(0, clampedSteps);
    final clampedRot = rotate.clamp(0, clampedSteps - 1);
    if (_previewEuclidHits == clampedHits &&
        _previewEuclidSteps == clampedSteps &&
        _previewEuclidRotation == clampedRot) {
      return;
    }
    _updateRowState(() {
      _previewEuclidHits = clampedHits;
      _previewEuclidSteps = clampedSteps;
      _previewEuclidRotation = clampedRot;
    });
    widget.controller.scrubDrumEuclideanLive(
      patternIndex: widget.pattern.patternIndex,
      instrumentId: widget.pattern.instrumentId,
      sectionName: widget.pattern.sectionName,
      hits: clampedHits,
      steps: clampedSteps,
      rotate: clampedRot,
    );
  }

  void _clearEuclideanLivePreview() {
    if (_previewEuclidHits != null ||
        _previewEuclidSteps != null ||
        _previewEuclidRotation != null) {
      _updateRowState(() {
        _previewEuclidHits = null;
        _previewEuclidSteps = null;
        _previewEuclidRotation = null;
      });
    }
    widget.controller.clearDrumEuclideanLiveScrubCache(
      patternIndex: widget.pattern.patternIndex,
      instrumentId: widget.pattern.instrumentId,
      sectionName: widget.pattern.sectionName,
    );
  }

  void _updateEuclidean({
    required int hits,
    required int steps,
    required int rotate,
  }) {
    final clampedSteps = steps.clamp(1, 32);
    final clampedHits = hits.clamp(0, clampedSteps);
    final clampedRot = rotate.clamp(0, clampedSteps - 1);
    final controller = widget.controller;
    controller.withMaterializedDrumPatternIndex(
      patternIndex: widget.pattern.patternIndex,
      instrumentId: widget.pattern.instrumentId,
      sectionName: widget.pattern.sectionName,
      onResolved: (int resolvedIdx) {
        controller.setDrumEuclidean(
          patternIndex: resolvedIdx,
          hits: clampedHits,
          steps: clampedSteps,
          rotate: clampedRot,
        );
      },
    );
  }

  void _convertToSteps() {
    if (widget.pattern.patternIndex < 0) return;
    widget.controller.convertDrumEuclideanToSteps(
      patternIndex: widget.pattern.patternIndex,
    );
  }

  String _resolveRowTrackId() {
    final raw = widget.pattern.instrumentId.trim();
    final dot = raw.indexOf('.');
    return dot > 0 ? raw.substring(0, dot) : raw;
  }

  ({String rackId, int padIndex, DrumRackPadModel pad})?
  _resolveDottedRackPad() {
    final raw = widget.pattern.instrumentId.trim();
    final dot = raw.indexOf('.');
    if (dot <= 0 || dot + 1 >= raw.length) return null;
    final rackPart = raw.substring(0, dot).trim();
    final voicePart = raw.substring(dot + 1).trim();
    final padIndex = DrumSequencerCodec.voiceNameToPadIndex(voicePart);
    if (padIndex == null) return null;
    final rackLens =
        widget.controller.lens.drumRacks
            .where(
              (DrumRackLens r) =>
                  r.instrumentId.toLowerCase() == rackPart.toLowerCase(),
            )
            .firstOrNull;
    if (rackLens == null) return null;
    final pads = DrumSequencerCodec.drumRackPadsFromLens(
      widget.controller.lens,
      rackLens.instrumentId,
    );
    if (padIndex < 0 || padIndex >= pads.length) return null;
    return (
      rackId: rackLens.instrumentId,
      padIndex: padIndex,
      pad: pads[padIndex],
    );
  }

  bool _isRowMuted(String trackId) {
    final low = trackId.toLowerCase();
    for (final s in widget.controller.arrangementTrackStrips) {
      if (s.trackId.toLowerCase() == low) return s.isMuted;
    }
    for (final r in widget.controller.lens.mixRows) {
      if (r.target.toLowerCase() == low) return r.isMuted;
    }
    return false;
  }

  bool _isRowSoloed(String trackId) {
    final low = trackId.toLowerCase();
    for (final s in widget.controller.arrangementTrackStrips) {
      if (s.trackId.toLowerCase() == low) return s.isSoloed;
    }
    for (final r in widget.controller.lens.mixRows) {
      if (r.target.toLowerCase() == low) return r.isSoloed;
    }
    return false;
  }

  @override
  Widget build(BuildContext context) {
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    final pattern = widget.pattern;
    final controller = widget.controller;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.mixer,
        controller.themeManager,
        scopedThemeMgr,
      ]),
      builder: (BuildContext context, _) {
        final rawExtSteps = DrumSequencerCodec.extendedStepsFromLens(pattern);
        final baseSteps =
            pattern.euclideanSteps ?? rawExtSteps.length.clamp(1, 128);
        final baseHits =
            pattern.euclideanHits ??
            rawExtSteps
                .where((ExtendedDrumStep s) => s.state != DrumStepState.off)
                .length;
        final baseRot = (pattern.euclideanRotation ?? 0).clamp(
          0,
          math.max(0, baseSteps - 1),
        );
        final hasEuclidPreview =
            _previewEuclidHits != null ||
            _previewEuclidSteps != null ||
            _previewEuclidRotation != null;
        final int totalSteps = _previewEuclidSteps ?? baseSteps;
        final int hits =
            (_previewEuclidHits ?? baseHits).clamp(0, totalSteps).toInt();
        final int rotation =
            (_previewEuclidRotation ?? baseRot)
                .clamp(0, math.max(0, totalSteps - 1))
                .toInt();
        final extSteps =
            hasEuclidPreview
                ? DrumSequencerCodec.computeBjorklundSteps(
                  hits: hits,
                  steps: totalSteps,
                  rotation: rotation,
                ).map(ExtendedDrumStep.fromCell).toList(growable: false)
                : rawExtSteps;
        final int pageStart =
            extSteps.length > 16
                ? (widget.activeBarPage * 16).clamp(
                  0,
                  math.max(0, extSteps.length - 16),
                )
                : 0;
        final int pageEnd =
            extSteps.length > 16
                ? math.min(extSteps.length, pageStart + 16)
                : extSteps.length;
        final visibleSteps =
            extSteps.isEmpty
                ? const <ExtendedDrumStep>[]
                : extSteps.sublist(pageStart, pageEnd);
        final firstActiveVisible =
            visibleSteps
                .where((ExtendedDrumStep c) => c.state != DrumStepState.off)
                .firstOrNull ??
            visibleSteps.firstOrNull;
        final bool isEuclidean =
            hasEuclidPreview ||
            pattern.euclideanHits != null ||
            pattern.euclideanRotation != null ||
            pattern.methodName.toLowerCase() == 'euclid';
        final maxRot = (totalSteps > 1) ? (totalSteps - 1).toDouble() : 1.0;
        final rotDivisions = (totalSteps > 1) ? (totalSteps - 1) : 1;
        final canRotate = totalSteps > 1;

        final studioTheme = DrumMatrixTouchStudio._resolveDrumMatrixTheme(
          context,
          controller,
        );
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final activeAmber =
            isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
        final activeTeal =
            isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
        final rowTrackId = _resolveRowTrackId();
        final dottedPad = _resolveDottedRackPad();
        final isMuted =
            dottedPad != null ? dottedPad.pad.muted : _isRowMuted(rowTrackId);
        final isSoloed =
            dottedPad != null ? dottedPad.pad.soloed : _isRowSoloed(rowTrackId);
        const pillHeight = 24.0;

        final headerControls = SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              InkWell(
                key: Key('drum_pattern_select_$_rowKeySlug'),
                onTap:
                    widget.onSelectTap ??
                    () {
                      if (pattern.patternIndex >= 0) {
                        controller.selectDrumPattern(pattern.patternIndex);
                      } else {
                        controller.selectInstrument(pattern.instrumentId);
                      }
                    },
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  key: Key('drum_voice_name_badge_${pattern.instrumentId}'),
                  height: widget.compactVertical ? 20.0 : 24.0,
                  constraints: const BoxConstraints(
                    minWidth: 48.0,
                    maxWidth: 110.0,
                  ),
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: BoxDecoration(
                    color:
                        widget.isSelected
                            ? activeCyan.withValues(
                              alpha: isLightMode ? 0.15 : 0.18,
                            )
                            : studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                    border:
                        widget.isSelected
                            ? Border.all(color: activeCyan, width: 0.8)
                            : null,
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      pattern.instrumentId,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 11.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color:
                            widget.isSelected
                                ? activeCyan
                                : studioTheme.primaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 3.0),
              _buildRowMuteSoloToggle(
                key: Key('drum_row_mute_btn_${pattern.instrumentId}'),
                label: 'M',
                height: pillHeight,
                isActive: isMuted,
                activeColor: activeAmber,
                studioTheme: studioTheme,
                tooltip:
                    dottedPad != null
                        ? 'Mute ${pattern.instrumentId}'
                        : 'Mute $rowTrackId',
                onTap:
                    dottedPad != null
                        ? () => controller.toggleDrumRackPadMute(
                          rackId: dottedPad.rackId,
                          padIndex: dottedPad.padIndex,
                        )
                        : () => controller.toggleTrackMute(rowTrackId),
              ),
              const SizedBox(width: 2.5),
              _buildRowMuteSoloToggle(
                key: Key('drum_row_solo_btn_${pattern.instrumentId}'),
                label: 'S',
                height: pillHeight,
                isActive: isSoloed,
                activeColor: activeCyan,
                studioTheme: studioTheme,
                tooltip:
                    dottedPad != null
                        ? 'Solo ${pattern.instrumentId}'
                        : 'Solo $rowTrackId',
                onTap:
                    dottedPad != null
                        ? () => controller.toggleDrumRackPadSolo(
                          rackId: dottedPad.rackId,
                          padIndex: dottedPad.padIndex,
                        )
                        : () => controller.toggleTrackSolo(rowTrackId),
              ),
              const SizedBox(width: 4.0),
              InlineElementCommentBadge(
                controller: controller,
                elementKind: 'pattern_header',
                elementId: 'drum_${pattern.instrumentId}',
                trackId: pattern.instrumentId,
                explicitLine: pattern.callSpan.line,
              ),
              if (pattern.methodName != 'bare' &&
                  pattern.methodName != 'step' &&
                  pattern.methodName != 'play' &&
                  pattern.methodName != 'euclid') ...<Widget>[
                const SizedBox(width: 6.0),
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap:
                      () => controller.selectDrumPattern(pattern.patternIndex),
                  child: Container(
                    key: Key('drum_voice_method_badge_${pattern.instrumentId}'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 5.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        '(${pattern.methodName})',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          color: studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ],
              const SizedBox(width: 6.0),
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  if (isEuclidean) _convertToSteps();
                },
                child: Container(
                  key: Key('drum_voice_mode_badge_${pattern.instrumentId}'),
                  height: 18.0,
                  padding: const EdgeInsets.symmetric(horizontal: 6.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      isEuclidean
                          ? 'Euclid ($hits / $totalSteps)'
                          : 'Steps ($hits / $totalSteps)',
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w600,
                        color:
                            isEuclidean
                                ? activeTeal
                                : studioTheme.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
              if (isEuclidean) ...<Widget>[
                const SizedBox(width: 6.0),
                SequencerActionPillButton(
                  key: Key('drum_euclid_minus_$_rowKeySlug'),
                  label: 'Hit',
                  icon: TonaIcon.remove,
                  onTap:
                      () => _updateEuclidean(
                        hits: (hits - 1).clamp(0, totalSteps),
                        steps: totalSteps,
                        rotate: rotation,
                      ),
                ),
                const SizedBox(width: 4.0),
                SequencerActionPillButton(
                  key: Key('drum_euclid_plus_$_rowKeySlug'),
                  label: 'Hit',
                  icon: TonaIcon.add,
                  onTap:
                      () => _updateEuclidean(
                        hits: (hits + 1).clamp(0, totalSteps),
                        steps: totalSteps,
                        rotate: rotation,
                      ),
                ),
              ],
              const SizedBox(width: 4.0),
              SequencerActionPillButton(
                key: Key('drum_convert_mode_$_rowKeySlug'),
                label: isEuclidean ? 'Steps' : 'Euclid',
                icon: TonaIcon.refresh,
                onTap: () {
                  if (isEuclidean) {
                    _convertToSteps();
                  } else {
                    _updateEuclidean(
                      hits: hits,
                      steps: totalSteps,
                      rotate: rotation,
                    );
                  }
                },
              ),
              if (!isEuclidean && firstActiveVisible != null) ...<Widget>[
                const SizedBox(width: 4.0),
                SequencerActionPillButton(
                  key: Key('drum_row_flam_btn_$_rowKeySlug'),
                  label: 'Flam',
                  accentColor:
                      firstActiveVisible.isFlam
                          ? AppConstants.accentAmber
                          : AppConstants.secondaryText,
                  tooltip: 'Toggle Grace-Note Flam',
                  onTap:
                      () => controller.setDrumStepFlam(
                        patternIndex: pattern.patternIndex,
                        stepIndex: firstActiveVisible.stepIndex,
                        isFlam: !firstActiveVisible.isFlam,
                        instrumentId: pattern.instrumentId,
                        sectionName: pattern.sectionName,
                      ),
                ),
              ],
            ],
          ),
        );

        return LayoutBuilder(
          builder: (BuildContext context, BoxConstraints rowConstraints) {
            final isWide = rowConstraints.maxWidth >= 680.0;
            final approxCellWidth =
                rowConstraints.maxWidth /
                (visibleSteps.isEmpty ? 16 : visibleSteps.length);
            final Widget? euclidSliders =
                !isEuclidean
                    ? null
                    : _buildEuclidSlidersBar(
                      context: context,
                      isWide: isWide,
                      hits: hits,
                      totalSteps: totalSteps,
                      rotation: rotation,
                      maxRot: maxRot,
                      rotDivisions: rotDivisions,
                      canRotate: canRotate,
                      studioTheme: studioTheme,
                      isLightMode: isLightMode,
                      activeCyan: activeCyan,
                      activeTeal: activeTeal,
                    );
            return Container(
              key: Key('drum_pattern_row_card_$_rowKeySlug'),
              padding: EdgeInsets.symmetric(
                horizontal: 6.0,
                vertical: widget.compactVertical ? 1.0 : 3.0,
              ),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  if (euclidSliders != null) ...<Widget>[
                    if (isWide)
                      Row(
                        children: <Widget>[
                          Flexible(flex: 6, child: headerControls),
                          const SizedBox(width: 8.0),
                          Expanded(flex: 5, child: euclidSliders),
                        ],
                      )
                    else ...<Widget>[
                      headerControls,
                      const SizedBox(height: 1.0),
                      euclidSliders,
                    ],
                  ] else
                    Align(
                      alignment: Alignment.centerLeft,
                      child: headerControls,
                    ),
                  SizedBox(height: widget.compactVertical ? 1.0 : 2.0),
                  _buildDrumStepCellsRow(
                    extSteps: extSteps,
                    visibleSteps: visibleSteps,
                    pageStart: pageStart,
                    approxCellWidth: approxCellWidth,
                    studioTheme: studioTheme,
                    isLightMode: isLightMode,
                    activeCyan: activeCyan,
                  ),
                ],
              ),
            );
          },
        );
      },
    );
  }

  Widget _buildRowMuteSoloToggle({
    required Key key,
    required String label,
    required double height,
    required bool isActive,
    required Color activeColor,
    required StudioThemeData studioTheme,
    required String tooltip,
    required VoidCallback onTap,
  }) {
    return Tooltip(
      message: tooltip,
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          key: key,
          onTap: onTap,
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            width: 28.0,
            height: math.max(28.0, height),
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color:
                  isActive
                      ? activeColor.withValues(alpha: 0.18)
                      : studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: FontWeight.w700,
                color: isActive ? activeColor : studioTheme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
