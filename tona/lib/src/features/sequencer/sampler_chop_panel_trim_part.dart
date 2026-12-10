part of 'sampler_chop_panel.dart';

extension _SamplerChopStudioPanelTrimExt on _SamplerChopStudioPanelState {
  Widget _buildTrimAndFilterControls(
    SampleChopLens chop, {
    bool shortTray = false,
  }) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        scope?.themeManager,
      ]),
      builder: (BuildContext ctx, Widget? _) {
        final studioTheme = _resolvePadsTheme(ctx);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final activeTeal =
            isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
        final width = MediaQuery.sizeOf(ctx).width;
        final isMobile = width < 480.0;
        const clearDeco = BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.all(Radius.circular(5.0)),
        );
        final double pillH = shortTray ? 22.0 : 24.0;
        final List<Widget> modeItems = <Widget>[
          if (!isMobile && !shortTray)
            Container(
              key: const Key('sampler_chop_mode_label_badge'),
              height: pillH,
              padding: const EdgeInsets.symmetric(horizontal: 5.0),
              decoration: clearDeco,
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Chop Mode:',
                  style: TextStyle(
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    letterSpacing: 0.3,
                    color: studioTheme.secondaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap:
                () => widget.controller.updateActiveSampleParameters(
                  filterMode: SampleFilterMode.lowPass,
                  filterCutoffHz: 5200.0,
                  filterResonance: 0.35,
                  pitchSemitones: 0.0,
                ),
            child: Container(
              key: const Key('sampler_chop_mode_badge'),
              height: pillH,
              padding: EdgeInsets.symmetric(
                horizontal: (isMobile || shortTray) ? 4.5 : 7.0,
              ),
              decoration: clearDeco,
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  shortTray ? 'Auto' : 'Auto-Transient',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    color: studioTheme.secondaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ),
          ),
          Container(
            key: const Key('sampler_warp_label_badge'),
            height: pillH,
            padding: EdgeInsets.symmetric(horizontal: isMobile ? 3.5 : 4.5),
            decoration: clearDeco,
            child: Center(
              widthFactor: 1.0,
              child: Text(
                'Warp:',
                style: TextStyle(
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  letterSpacing: 0.3,
                  color: studioTheme.secondaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ),
          TonaZeroLatencyTap.ink(
            gestureKey: const Key('sampler_warp_mode_btn'),
            onTap:
                () => widget.controller.cycleSampleWarpModeForTrack(
                  chop.instrumentId,
                ),
            onDoubleTap:
                () => widget.controller.resetSampleWarpModeForTrack(
                  chop.instrumentId,
                ),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: const Key('sampler_warp_mode_badge'),
              height: pillH,
              padding: EdgeInsets.symmetric(horizontal: isMobile ? 6.0 : 7.0),
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Builder(
                  builder: (BuildContext _) {
                    final warpLabel = widget.controller.sampleWarpModeForTrack(
                      chop.instrumentId,
                    );
                    return Text(
                      warpLabel,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color:
                            warpLabel == 'Beats'
                                ? studioTheme.secondaryText
                                : activeTeal,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    );
                  },
                ),
              ),
            ),
          ),
          if (!isMobile && !shortTray)
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap:
                  () => widget.controller.updateActiveSampleParameters(
                    filterMode: SampleFilterMode.lowPass,
                    filterCutoffHz: 5200.0,
                    filterResonance: 0.35,
                    pitchSemitones: 0.0,
                  ),
              child: Container(
                key: const Key('sampler_filter_mode_label_badge'),
                height: pillH,
                padding: const EdgeInsets.symmetric(horizontal: 4.5),
                decoration: clearDeco,
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Filter Mode:',
                    style: TextStyle(
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      letterSpacing: 0.3,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
          for (final mode in SampleFilterMode.values)
            TonaZeroLatencyTap.ink(
              gestureKey: Key('sampler_filter_mode_${mode.name}'),
              onTap:
                  () => widget.controller.updateActiveSampleParameters(
                    filterMode: mode,
                  ),
              onDoubleTap:
                  () => widget.controller.updateActiveSampleParameters(
                    filterMode: SampleFilterMode.lowPass,
                  ),
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                key: Key(
                  'sampler_filter_mode_${mode.shortLabel.toLowerCase()}',
                ),
                height: pillH,
                padding: EdgeInsets.symmetric(
                  horizontal: (isMobile || shortTray) ? 5.0 : 7.0,
                ),
                decoration: BoxDecoration(
                  color:
                      chop.filterMode == mode
                          ? studioTheme.card
                          : studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border:
                      chop.filterMode == mode
                          ? Border.all(color: activeCyan, width: 0.8)
                          : null,
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    mode.shortLabel,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w700,
                      color:
                          chop.filterMode == mode
                              ? activeCyan
                              : studioTheme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
        ];
        return Container(
          key: const Key('sampler_trim_filter_card'),
          padding: EdgeInsets.symmetric(
            horizontal: isMobile ? 8.0 : 10.0,
            vertical: shortTray ? 1.5 : 4.0,
          ),
          decoration: clearDeco,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              if (shortTray)
                SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    children: <Widget>[
                      for (int i = 0; i < modeItems.length; i++) ...<Widget>[
                        if (i > 0) const SizedBox(width: 4.0),
                        modeItems[i],
                      ],
                    ],
                  ),
                )
              else
                Wrap(
                  spacing: isMobile ? 4.0 : 5.0,
                  runSpacing: 3.0,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: modeItems,
                ),
              SizedBox(height: shortTray ? 2.0 : (isMobile ? 3.0 : 4.0)),
              LayoutBuilder(
                builder: (
                  BuildContext context,
                  BoxConstraints sliderConstraints,
                ) {
                  final maxW = sliderConstraints.maxWidth;
                  final fitSingleRow =
                      maxW.isFinite && maxW >= (shortTray ? 360.0 : 440.0);
                  final spacing =
                      fitSingleRow ? (maxW < 540.0 ? 5.0 : 8.0) : 12.0;
                  const itemsPerRow = 4.0;
                  final sliderW =
                      fitSingleRow
                          ? ((maxW - (itemsPerRow - 1.0) * spacing) /
                                  itemsPerRow)
                              .floorToDouble()
                              .clamp(shortTray ? 82.0 : 100.0, 158.0)
                          : 150.0;
                  final effectiveCutoffHz =
                      (chop.cutoffHz > 0.0 && chop.cutoffHz < 40.0)
                          ? chop.cutoffHz * 1000.0
                          : chop.cutoffHz;
                  final fadeInPct = (chop.fadeInRatio * 100).round();
                  final fadeOutPct = (chop.fadeOutRatio * 100).round();
                  return Wrap(
                    spacing: spacing,
                    runSpacing:
                        shortTray
                            ? 2.0
                            : ((isMobile || maxW < 580.0) ? 3.0 : 8.0),
                    children: <Widget>[
                      SamplerCompactParameterSlider(
                        sliderKey: const Key('sampler_start_trim_slider'),
                        compact: shortTray,
                        width: sliderW,
                        label: 'Start Trim',
                        valueLabel:
                            '${(chop.startRatio * 100).toStringAsFixed(0)}%',
                        value: chop.startRatio.clamp(0.0, 0.90),
                        min: 0.0,
                        max: 0.90,
                        defaultValue: 0.0,
                        accentColor:
                            chop.startRatio <= 0.005
                                ? studioTheme.secondaryText
                                : AppConstants.accentTeal,
                        onChanged: (double v) {
                          widget.controller.clearCustomSliceMarkersForTrack(
                            chop.instrumentId,
                          );
                          widget.controller.updateActiveSampleParameters(
                            startRatio: v.clamp(0.0, chop.endRatio - 0.05),
                          );
                        },
                      ),
                      SamplerCompactParameterSlider(
                        sliderKey: const Key('sampler_end_trim_slider'),
                        compact: shortTray,
                        width: sliderW,
                        label: 'End Trim',
                        valueLabel:
                            '${(chop.endRatio * 100).toStringAsFixed(0)}%',
                        value: chop.endRatio.clamp(0.10, 1.0),
                        min: 0.10,
                        max: 1.0,
                        defaultValue: 1.0,
                        accentColor:
                            chop.endRatio >= 0.995
                                ? studioTheme.secondaryText
                                : AppConstants.accentTeal,
                        onChanged: (double v) {
                          widget.controller.clearCustomSliceMarkersForTrack(
                            chop.instrumentId,
                          );
                          widget.controller.updateActiveSampleParameters(
                            endRatio: v.clamp(chop.startRatio + 0.05, 1.0),
                          );
                        },
                      ),
                      SamplerCompactParameterSlider(
                        sliderKey: const Key('sampler_fade_in_slider'),
                        compact: shortTray,
                        width: sliderW,
                        label: 'Fade In',
                        valueLabel: '$fadeInPct%',
                        value: chop.fadeInRatio.clamp(0.0, 0.5),
                        min: 0.0,
                        max: 0.5,
                        defaultValue: 0.0,
                        accentColor:
                            fadeInPct == 0
                                ? studioTheme.secondaryText
                                : AppConstants.accentCyan,
                        onChanged:
                            (double v) => widget.controller
                                .updateActiveSampleParameters(fadeInRatio: v),
                      ),
                      SamplerCompactParameterSlider(
                        sliderKey: const Key('sampler_fade_out_slider'),
                        compact: shortTray,
                        width: sliderW,
                        label: 'Fade Out',
                        valueLabel: '$fadeOutPct%',
                        value: chop.fadeOutRatio.clamp(0.0, 0.5),
                        min: 0.0,
                        max: 0.5,
                        defaultValue: 0.0,
                        accentColor:
                            fadeOutPct == 0
                                ? studioTheme.secondaryText
                                : AppConstants.accentRose,
                        onChanged:
                            (double v) => widget.controller
                                .updateActiveSampleParameters(fadeOutRatio: v),
                      ),
                      SamplerCompactParameterSlider(
                        sliderKey: const Key('sampler_pitch_slider'),
                        compact: shortTray,
                        width: sliderW,
                        label: shortTray ? 'Pitch' : 'Pitch Shift',
                        valueLabel:
                            '${chop.pitchSemitones >= 0 ? "+" : ""}${chop.pitchSemitones.toStringAsFixed(1)} st',
                        value: chop.pitchSemitones.clamp(-12.0, 12.0),
                        min: -12.0,
                        max: 12.0,
                        defaultValue: 0.0,
                        accentColor:
                            chop.pitchSemitones.abs() < 0.05
                                ? studioTheme.secondaryText
                                : AppConstants.accentLavender,
                        onChanged:
                            (double v) =>
                                widget.controller.updateActiveSampleParameters(
                                  pitchSemitones: v,
                                ),
                      ),
                      SamplerCompactParameterSlider(
                        sliderKey: const Key('sampler_cutoff_slider'),
                        compact: shortTray,
                        width: sliderW,
                        label:
                            shortTray
                                ? chop.filterMode.shortLabel
                                : '${chop.filterMode.shortLabel} Cutoff',
                        valueLabel:
                            effectiveCutoffHz >= 1000.0
                                ? '${(effectiveCutoffHz / 1000.0).toStringAsFixed(1)} kHz'
                                : '${effectiveCutoffHz.toStringAsFixed(0)} Hz',
                        value: effectiveCutoffHz.clamp(120.0, 16000.0),
                        min: 120.0,
                        max: 16000.0,
                        defaultValue: 5200.0,
                        accentColor: AppConstants.accentCyan,
                        isLogarithmic: true,
                        onChanged: (double v) {
                          widget.controller.updateActiveSampleParameters(
                            filterCutoffHz: v,
                          );
                        },
                      ),
                      SamplerCompactParameterSlider(
                        sliderKey: const Key('sampler_resonance_slider'),
                        compact: shortTray,
                        width: sliderW,
                        label: 'Resonance',
                        valueLabel: chop.resonanceQ.toStringAsFixed(2),
                        value: chop.resonanceQ.clamp(0.05, 0.95),
                        min: 0.05,
                        max: 0.95,
                        defaultValue: 0.35,
                        accentColor: AppConstants.accentAmber,
                        onChanged: (double v) {
                          widget.controller.updateActiveSampleParameters(
                            filterResonance: v,
                          );
                        },
                      ),
                    ],
                  );
                },
              ),
            ],
          ),
        );
      },
    );
  }

  static const double _kWaveformZoomActiveThreshold = 1.01;
  static const double _kWaveformZoomDeltaEpsilon = 1e-4;
  static const double _kWaveformScrollbarHeightPx = 6.0;
  static const double _kWaveformScrollbarGapPx = 2.0;
  static const double _kWaveformScrollbarMinThumbFactor = 0.08;
  static const double _kWaveformScrollbarThumbAlpha = 0.65;

  double get _effectiveWaveformZoom =>
      (widget.onZoomChanged != null ? widget.zoomFactor : _localZoomFactor)
          .clamp(kSamplerMinWaveformZoom, kSamplerMaxWaveformZoom);

  void _anchorWaveformScrollForZoomChange({
    required double oldZoom,
    required double newZoom,
    required double cursorPixelX,
    required double viewportWidth,
  }) {
    final clampedOld = oldZoom.clamp(
      kSamplerMinWaveformZoom,
      kSamplerMaxWaveformZoom,
    );
    final clampedNew = newZoom.clamp(
      kSamplerMinWaveformZoom,
      kSamplerMaxWaveformZoom,
    );
    if (clampedNew <= _kWaveformZoomActiveThreshold) return;
    final currentOffset =
        _waveformScrollController.hasClients
            ? _waveformScrollController.offset
            : 0.0;
    final nextOffset = computeAnchoredScrollOffset(
      currentOffset: currentOffset,
      cursorPixel: cursorPixelX,
      oldZoom: clampedOld,
      newZoom: clampedNew,
      viewportExtent: viewportWidth,
    );
    jumpScrollAfterLayout(
      _waveformScrollController,
      nextOffset,
      isMounted: () => mounted,
    );
  }

  void _zoomWaveformAtCursor({
    required double cursorPixelX,
    required double scaleFactor,
    required double viewportWidth,
  }) {
    final oldZoom = _effectiveWaveformZoom;
    final newZoom = (oldZoom * scaleFactor).clamp(
      kSamplerMinWaveformZoom,
      kSamplerMaxWaveformZoom,
    );
    if ((newZoom - oldZoom).abs() < _kWaveformZoomDeltaEpsilon) return;
    _anchorWaveformScrollForZoomChange(
      oldZoom: oldZoom,
      newZoom: newZoom,
      cursorPixelX: cursorPixelX,
      viewportWidth: viewportWidth,
    );
    final onChanged = widget.onZoomChanged;
    if (onChanged != null) {
      _pendingCursorAnchoredZoom = true;
      onChanged(newZoom);
    } else {
      _updatePanelState(() => _localZoomFactor = newZoom);
    }
  }

  void _scrubWaveformScrollbar(
    double localDx,
    double trackWidth,
    double thumbFactor,
  ) {
    if (!_waveformScrollController.hasClients ||
        !_waveformScrollController.position.hasContentDimensions ||
        trackWidth <= 1.0) {
      return;
    }
    final maxScroll = _waveformScrollController.position.maxScrollExtent;
    if (maxScroll <= 0.0) return;
    final thumbW = trackWidth * thumbFactor;
    final travel = math.max(1.0, trackWidth - thumbW);
    final fraction = ((localDx - thumbW * 0.5) / travel).clamp(0.0, 1.0);
    _waveformScrollController.jumpTo(fraction * maxScroll);
  }

  Widget _buildZoomableWaveformViewport({
    required Widget canvasStack,
    required double zoom,
    required double viewportWidth,
    required double canvasWidth,
    required double waveformHeight,
    required Color trackColor,
    required Color thumbColor,
  }) {
    final thumbFactor = (1.0 / zoom).clamp(
      _kWaveformScrollbarMinThumbFactor,
      1.0,
    );
    final Widget content =
        zoom > _kWaveformZoomActiveThreshold
            ? Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Expanded(
                  child: SingleChildScrollView(
                    key: const Key('sampler_waveform_horizontal_scroll'),
                    controller: _waveformScrollController,
                    scrollDirection: Axis.horizontal,
                    child: SizedBox(
                      width: canvasWidth,
                      height: math.max(
                        16.0,
                        waveformHeight -
                            (_kWaveformScrollbarHeightPx +
                                _kWaveformScrollbarGapPx),
                      ),
                      child: canvasStack,
                    ),
                  ),
                ),
                const SizedBox(height: _kWaveformScrollbarGapPx),
                LayoutBuilder(
                  builder: (BuildContext context, BoxConstraints barBox) {
                    final trackW = math.max(1.0, barBox.maxWidth);
                    return GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTapDown:
                          (TapDownDetails d) => _scrubWaveformScrollbar(
                            d.localPosition.dx,
                            trackW,
                            thumbFactor,
                          ),
                      onHorizontalDragUpdate:
                          (DragUpdateDetails d) => _scrubWaveformScrollbar(
                            d.localPosition.dx,
                            trackW,
                            thumbFactor,
                          ),
                      child: ListenableBuilder(
                        listenable: _waveformScrollController,
                        builder: (BuildContext context, _) {
                          double progress = 0.0;
                          if (_waveformScrollController.hasClients &&
                              _waveformScrollController
                                  .position
                                  .hasContentDimensions) {
                            final maxScroll =
                                _waveformScrollController
                                    .position
                                    .maxScrollExtent;
                            if (maxScroll > 0.0) {
                              progress = (_waveformScrollController.offset /
                                      maxScroll)
                                  .clamp(0.0, 1.0);
                            }
                          }
                          return Container(
                            key: const Key('sampler_waveform_zoom_scrollbar'),
                            height: _kWaveformScrollbarHeightPx,
                            decoration: BoxDecoration(
                              color: trackColor,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            alignment: Alignment(-1.0 + 2.0 * progress, 0.0),
                            child: FractionallySizedBox(
                              widthFactor: thumbFactor,
                              child: Container(
                                decoration: BoxDecoration(
                                  color: thumbColor.withValues(
                                    alpha: _kWaveformScrollbarThumbAlpha,
                                  ),
                                  borderRadius: BorderRadius.circular(5.0),
                                ),
                              ),
                            ),
                          );
                        },
                      ),
                    );
                  },
                ),
              ],
            )
            : canvasStack;

    return EditorZoomSurface(
      key: const Key('sampler_waveform_zoom_surface'),
      onHorizontalZoom:
          (double cursorX, double scaleFactor) => _zoomWaveformAtCursor(
            cursorPixelX: cursorX,
            scaleFactor: scaleFactor,
            viewportWidth: viewportWidth,
          ),
      onHorizontalPan:
          (double deltaPx) =>
              panScrollControllerBy(_waveformScrollController, deltaPx),
      child: content,
    );
  }

  String? _resolveSelectedUnloadedSamplerTrackId(List<SampleChopLens> chops) {
    final sel = (widget.controller.selectedInstrumentId ?? '').trim();
    if (sel.isEmpty) return null;
    if (chops.any(
      (SampleChopLens c) =>
          c.instrumentId.toLowerCase() == sel.toLowerCase() &&
          c.samplePath.trim().isNotEmpty,
    )) {
      return null;
    }
    final pattern = RegExp(
      '^\\s*(?:let\\s+)?${RegExp.escape(sel)}\\s*=\\s*Sample\\s*\\(\\s*\\)',
      multiLine: true,
    );
    return pattern.hasMatch(widget.controller.sourceCode) ? sel : null;
  }

  Widget _buildUnloadedSamplerEmptyState({
    required String trackId,
    required StudioThemeData studioTheme,
  }) {
    final samples = widget.controller.allAvailableSamples.take(6).toList();
    return Center(
      key: Key('sampler_unloaded_empty_state_$trackId'),
      child: SingleChildScrollView(
        padding: const EdgeInsets.symmetric(horizontal: 16.0, vertical: 12.0),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Text(
              'No sample loaded on $trackId — pick one below or upload a WAV',
              textAlign: TextAlign.center,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 11.0,
                color: studioTheme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(height: 10.0),
            Wrap(
              spacing: 6.0,
              runSpacing: 6.0,
              alignment: WrapAlignment.center,
              children: <Widget>[
                for (final entry in samples)
                  InkWell(
                    key: Key('sampler_empty_pick_${entry.fileName}'),
                    borderRadius: BorderRadius.circular(6.0),
                    onTap:
                        () => widget.controller.swapTrackInstrument(
                          trackId,
                          'Sample("${entry.fileName}")',
                        ),
                    child: Container(
                      height: 36.0,
                      padding: const EdgeInsets.symmetric(horizontal: 10.0),
                      decoration: BoxDecoration(
                        color: studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(6.0),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          entry.title,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.5,
                            fontWeight: FontWeight.w600,
                            color: studioTheme.primaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
