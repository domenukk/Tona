part of 'sampler_chop_widgets.dart';

/// Top toolbar for [SamplerChopStudioPanel] displaying declared sampler instruments,
/// `NEW SAMPLER`, `DISK SAMPLES`, and `UPLOAD AUDIO` actions.
class SamplerStudioTopToolbar extends StatelessWidget {
  const SamplerStudioTopToolbar({
    required this.controller,
    required this.chops,
    required this.activeChop,
    required this.showDiskCatalog,
    required this.onToggleDiskCatalog,
    this.showTitleText = true,
    super.key,
  });

  final TonaStudioController controller;
  final List<SampleChopLens> chops;
  final SampleChopLens? activeChop;
  final bool showDiskCatalog;
  final VoidCallback onToggleDiskCatalog;
  final bool showTitleText;

  @override
  Widget build(BuildContext context) {
    final scopedThemeMgr = StudioThemeScope.maybeOf(context)?.themeManager;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.themeManager,
        scopedThemeMgr,
      ]),
      builder: (BuildContext context, _) {
        final isCompact = MediaQuery.sizeOf(context).width < 480.0;
        final studioTheme = _resolveSamplerWidgetTheme(context, controller);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final activeLavender =
            isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scopedThemeMgr ?? controller.themeManager,
          child: Container(
            height: 28.0,
            color: studioTheme.surface,
            padding: EdgeInsets.symmetric(horizontal: isCompact ? 8.0 : 12.0),
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: <Widget>[
                  if (!isCompact) ...<Widget>[
                    GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: () => controller.selectSampleChop(0),
                      child: Container(
                        key: const Key('sampler_toolbar_title_badge'),
                        height: 24.0,
                        padding: const EdgeInsets.symmetric(horizontal: 8.0),
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: <Widget>[
                              TonaSvgIcon(
                                TonaIcon.waveform,
                                size: 14.0,
                                color: studioTheme.secondaryText,
                              ),
                              if (showTitleText) ...<Widget>[
                                const SizedBox(width: 6.0),
                                Text(
                                  'Sampler',
                                  style: TextStyle(
                                    fontSize: 11.0,
                                    height: 1.0,
                                    fontWeight: FontWeight.w700,
                                    color: studioTheme.secondaryText,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                  ),
                                ),
                              ],
                            ],
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 8.0),
                  ],
                  for (int i = 0; i < chops.length; i++)
                    Padding(
                      padding: EdgeInsets.only(right: isCompact ? 3.5 : 6.0),
                      child: TonaZeroLatencyTap.ink(
                        gestureKey: Key('sampler_instrument_pill_$i'),
                        onTap: () => controller.selectSampleChop(i),
                        onDoubleTap: () => controller.selectSampleChop(0),
                        borderRadius: BorderRadius.circular(5.0),
                        child: Container(
                          key: Key('sampler_instrument_badge_$i'),
                          height: 24.0,
                          padding: EdgeInsets.symmetric(
                            horizontal: isCompact ? 5.5 : 8.0,
                          ),
                          decoration: BoxDecoration(
                            color:
                                i == controller.selectedSampleChopIndex
                                    ? studioTheme.card
                                    : studioTheme.interactiveSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border:
                                i == controller.selectedSampleChopIndex
                                    ? Border.all(color: activeCyan, width: 0.8)
                                    : null,
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              chops
                                          .where(
                                            (SampleChopLens c) =>
                                                c.instrumentId ==
                                                chops[i].instrumentId,
                                          )
                                          .length >
                                      1
                                  ? '${chops[i].instrumentId} · #${chops[i].sectionName.replaceFirst("#", "")}'
                                  : chops[i].instrumentId,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: isCompact ? 10.0 : 10.5,
                                height: 1.0,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                fontWeight: FontWeight.w600,
                                color:
                                    i == controller.selectedSampleChopIndex
                                        ? activeCyan
                                        : studioTheme.primaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  InkWell(
                    key: const Key('sampler_spawn_default_btn'),
                    onTap: () {
                      final existingIds = <String>{
                        for (final c in chops) c.instrumentId.toLowerCase(),
                        for (final s in controller.arrangementTrackStrips)
                          s.trackId.toLowerCase(),
                        for (final inst in controller.lens.instruments)
                          inst.instrumentId.toLowerCase(),
                      };
                      int n = chops.length + 1;
                      String candidate = 'chop_$n';
                      while (existingIds.contains(candidate.toLowerCase())) {
                        n++;
                        candidate = 'chop_$n';
                      }
                      controller.spawnSampleChopInstrument(
                        varName: candidate,
                        samplePath: 'drum_break_120bpm.wav',
                      );
                    },
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      key: const Key('sampler_new_btn'),
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isCompact ? 5.0 : 8.0,
                      ),
                      decoration: BoxDecoration(
                        color: studioTheme.card,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.add,
                              size: 12.5,
                              color: studioTheme.secondaryText,
                            ),
                            const SizedBox(width: 3.0),
                            Text(
                              'New',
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
                          ],
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isCompact ? 3.5 : 6.0),
                  TonaZeroLatencyTap.ink(
                    gestureKey: const Key('sampler_toggle_disk_browser_btn'),
                    onTap: onToggleDiskCatalog,
                    onDoubleTap: showDiskCatalog ? onToggleDiskCatalog : null,
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      key: const Key('sampler_toggle_disk_browser_badge'),
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isCompact ? 5.5 : 8.0,
                      ),
                      decoration: BoxDecoration(
                        color:
                            showDiskCatalog
                                ? activeLavender.withValues(
                                  alpha: isLightMode ? 0.14 : 0.20,
                                )
                                : (activeChop == null
                                    ? studioTheme.card
                                    : studioTheme.interactiveSurface),
                        borderRadius: BorderRadius.circular(5.0),
                        border:
                            showDiskCatalog
                                ? Border.all(color: activeLavender, width: 0.8)
                                : null,
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.search,
                              size: 12.5,
                              color:
                                  showDiskCatalog
                                      ? activeLavender
                                      : studioTheme.secondaryText,
                            ),
                            const SizedBox(width: 3.5),
                            Text(
                              'Samples (${controller.allAvailableSamples.length})',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight:
                                    showDiskCatalog
                                        ? FontWeight.w700
                                        : FontWeight.w600,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color:
                                    showDiskCatalog
                                        ? activeLavender
                                        : studioTheme.secondaryText,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isCompact ? 3.5 : 6.0),
                  InkWell(
                    key: const Key('sampler_upload_file_btn'),
                    onTap: controller.uploadAndLoadSampleFile,
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      key: const Key('sampler_load_wav_btn'),
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isCompact ? 5.0 : 8.0,
                      ),
                      decoration: BoxDecoration(
                        color: studioTheme.card,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.musicLibrary,
                              size: 12.5,
                              color: studioTheme.secondaryText,
                            ),
                            const SizedBox(width: 3.0),
                            Text(
                              'Upload',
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
                          ],
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isCompact ? 3.5 : 6.0),
                  InkWell(
                    key: const Key('sampler_normalize_btn'),
                    onTap: () {
                      final chop = activeChop ?? controller.activeSampleChop;
                      if (chop != null) {
                        final rawPeaks = controller.getWaveformPeaksForSample(
                          chop.samplePath,
                        );
                        final peaks =
                            rawPeaks.isNotEmpty ? rawPeaks : chop.waveformPeaks;
                        final maxPeak =
                            peaks.isEmpty
                                ? 1.0
                                : peaks
                                    .map((double p) => p.abs())
                                    .reduce(math.max)
                                    .clamp(0.05, 1.0);
                        final gainDb = (-20.0 * math.log(maxPeak) / math.ln10)
                            .clamp(0.0, 12.0);
                        if (peaks.isNotEmpty && maxPeak < 0.999) {
                          final scale = 1.0 / maxPeak;
                          final normalizedPeaks = peaks
                              .map((double p) => (p * scale).clamp(-1.0, 1.0))
                              .toList(growable: false);
                          controller.detailEditor.cacheSampleWaveformPeaks(
                            chop.samplePath,
                            normalizedPeaks,
                          );
                        }
                        controller.updateActiveSampleParameters(
                          samplePath: chop.samplePath,
                        );
                        controller.updateTrackVolumeDb(
                          chop.instrumentId,
                          gainDb,
                        );
                        controller.setHoverInfo(
                          'Normalized ${chop.samplePath} to 0.0 dBFS (+${gainDb.toStringAsFixed(1)} dB)',
                        );
                      } else {
                        controller.setHoverInfo(
                          'Normalized sample to 0.0 dBFS',
                        );
                      }
                    },
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isCompact ? 5.0 : 8.0,
                      ),
                      decoration: BoxDecoration(
                        color: studioTheme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          isCompact ? 'Norm' : 'Normalize',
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
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}
