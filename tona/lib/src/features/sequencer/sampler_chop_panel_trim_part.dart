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
                        label: 'Pitch Shift',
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
                        label: '${chop.filterMode.shortLabel} Cutoff',
                        valueLabel:
                            '${effectiveCutoffHz.toStringAsFixed(0)} Hz',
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
}
