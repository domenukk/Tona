part of 'sampler_chop_widgets.dart';

BoxDecoration _samplerTransparentBadgeDecoration() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
);

/// Disk sample catalog search & category browser card for [SamplerChopStudioPanel].
class SamplerDiskBrowserCard extends StatelessWidget {
  const SamplerDiskBrowserCard({
    required this.controller,
    required this.activeChop,
    required this.categories,
    required this.selectedCategory,
    required this.filteredSamples,
    required this.onSearchChanged,
    required this.onCategorySelected,
    super.key,
  });

  final TonaStudioController controller;
  final SampleChopLens? activeChop;
  final List<String> categories;
  final String selectedCategory;
  final List<StudioSampleCatalogEntry> filteredSamples;
  final ValueChanged<String> onSearchChanged;
  final ValueChanged<String> onCategorySelected;

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller.themeManager,
        scope?.themeManager,
      ]),
      builder: (BuildContext ctx, Widget? _) => _buildBrowserContent(ctx),
    );
  }

  Widget _buildBrowserContent(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
    final StudioThemeData? scoped = scope?.theme;
    final StudioThemeData baseTheme = _resolveSamplerWidgetTheme(
      context,
      controller,
    );
    final StudioThemeData studioTheme =
        (scopeMgrTheme != null &&
                (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
                    scopeMgrTheme.background.computeLuminance() > 0.45))
            ? scopeMgrTheme
            : ((scoped != null &&
                    (scoped.mode == StudioThemeMode.abletonLight ||
                        scoped.background.computeLuminance() > 0.45) &&
                    (scopeMgrTheme == null ||
                        identical(
                          scope?.themeManager,
                          controller.themeManager,
                        )))
                ? scoped
                : (scopeMgrTheme ?? baseTheme));
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    return Container(
      key: const Key('sampler_disk_catalog_card'),
      padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 4.0),
      decoration: _samplerTransparentBadgeDecoration(),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  onCategorySelected('All');
                  onSearchChanged('');
                },
                child: Container(
                  key: const Key('sampler_disk_library_title_badge'),
                  height: 22.0,
                  padding: const EdgeInsets.symmetric(horizontal: 7.0),
                  decoration: _samplerTransparentBadgeDecoration(),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.musicLibrary,
                          size: 13.0,
                          color: studioTheme.secondaryText,
                        ),
                        const SizedBox(width: 5.0),
                        Text(
                          'Sample Library',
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
                      ],
                    ),
                  ),
                ),
              ),
              const Spacer(),
              if (activeChop == null)
                Flexible(
                  flex: 3,
                  child: Container(
                    key: const Key('sampler_disk_insert_hint_badge'),
                    height: 20.0,
                    padding: const EdgeInsets.symmetric(horizontal: 6.0),
                    decoration: _samplerTransparentBadgeDecoration(),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        'Select a sample to insert Sample("...").slice(16)',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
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
            ],
          ),
          const SizedBox(height: 3.0),
          Container(
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            decoration: BoxDecoration(
              color: studioTheme.surface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Row(
              children: <Widget>[
                TonaSvgIcon(
                  TonaIcon.search,
                  size: 13.0,
                  color: studioTheme.secondaryText,
                ),
                const SizedBox(width: 6.0),
                Expanded(
                  child: StudioTextInputRegion(
                    child: TextField(
                      key: const Key('sampler_disk_search_field'),
                      onChanged: onSearchChanged,
                      selectionControls: EmptyTextSelectionControls(),
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 11.0,
                        height: 1.0,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: studioTheme.primaryText,
                      ),
                      decoration: InputDecoration.collapsed(
                        hintText:
                            'Search disk samples (e.g. amen, break, vocal, acid)...',
                        hintStyle: TextStyle(
                          fontSize: 11.0,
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
              ],
            ),
          ),
          const SizedBox(height: 3.0),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: <Widget>[
                for (final cat in categories)
                  Padding(
                    padding: const EdgeInsets.only(right: 6.0),
                    child: TonaZeroLatencyTap.ink(
                      gestureKey: Key('sampler_cat_chip_$cat'),
                      onTap: () => onCategorySelected(cat),
                      onDoubleTap: () => onCategorySelected('All'),
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        height: 24.0,
                        padding: const EdgeInsets.symmetric(horizontal: 8.0),
                        decoration: BoxDecoration(
                          color:
                              selectedCategory == cat
                                  ? studioTheme.card
                                  : studioTheme.interactiveSurface,
                          borderRadius: BorderRadius.circular(5.0),
                          border:
                              selectedCategory == cat
                                  ? Border.all(color: activeCyan, width: 0.8)
                                  : null,
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            cat,
                            style: TextStyle(
                              fontSize: 11.0,
                              height: 1.0,
                              fontWeight:
                                  selectedCategory == cat
                                      ? FontWeight.w700
                                      : FontWeight.w400,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  selectedCategory == cat
                                      ? activeCyan
                                      : studioTheme.secondaryText,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
          const SizedBox(height: 3.0),
          Wrap(
            spacing: 6.0,
            runSpacing: 4.0,
            children: <Widget>[
              for (final entry in filteredSamples)
                TonaZeroLatencyTap.ink(
                  gestureKey: Key('disk_sample_card_${entry.fileName}'),
                  onTap: () {
                    if (activeChop != null) {
                      controller.updateActiveSampleParameters(
                        samplePath: entry.fileName,
                      );
                    } else {
                      final candidate =
                          'chop_${controller.sampleChops.length + 1}';
                      controller.spawnInstrument(
                        varName: candidate,
                        moduleType: 'Sample("${entry.fileName}")',
                      );
                      controller.selectInstrument(candidate);
                    }
                    final updatedChop = controller.activeSampleChop;
                    if (updatedChop != null) {
                      controller.auditionSampleChopSlice(updatedChop, 0);
                    }
                  },
                  onDoubleTap:
                      activeChop?.samplePath != entry.fileName
                          ? null
                          : () {
                            controller.clearCustomSliceMarkersForTrack(
                              activeChop!.instrumentId,
                            );
                            controller.updateActiveSampleParameters(
                              samplePath: 'amen_break_168bpm.wav',
                              startRatio: 0.0,
                              endRatio: 1.0,
                            );
                          },
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    width: 242.0,
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8.0,
                      vertical: 3.0,
                    ),
                    decoration: BoxDecoration(
                      color:
                          activeChop?.samplePath == entry.fileName
                              ? studioTheme.card
                              : studioTheme.surface,
                      borderRadius: BorderRadius.circular(5.0),
                      border:
                          activeChop?.samplePath == entry.fileName
                              ? Border.all(color: activeCyan, width: 0.8)
                              : null,
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Row(
                          children: <Widget>[
                            Expanded(
                              child: Align(
                                alignment: Alignment.centerLeft,
                                child: Container(
                                  key: Key(
                                    'disk_sample_title_badge_${entry.fileName}',
                                  ),
                                  height: 16.0,
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 5.0,
                                  ),
                                  decoration:
                                      _samplerTransparentBadgeDecoration(),
                                  child: Center(
                                    widthFactor: 1.0,
                                    child: Text(
                                      entry.title,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 10.0,
                                        height: 1.0,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        letterSpacing:
                                            entry.title.length >= 22
                                                ? -0.35
                                                : 0.0,
                                        fontWeight: FontWeight.w700,
                                        color: studioTheme.primaryText,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ),
                            const SizedBox(width: 4.0),
                            Container(
                              key: Key(
                                'disk_sample_bpm_badge_${entry.fileName}',
                              ),
                              height: 16.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 5.0,
                              ),
                              decoration: _samplerTransparentBadgeDecoration(),
                              child: Center(
                                widthFactor: 1.0,
                                child: Text(
                                  '${entry.nativeBpm.toStringAsFixed(0)} BPM',
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                    color:
                                        activeChop?.samplePath == entry.fileName
                                            ? activeTeal
                                            : studioTheme.secondaryText,
                                  ),
                                ),
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 1.0),
                        Align(
                          alignment: Alignment.centerLeft,
                          child: Container(
                            key: Key(
                              'disk_sample_file_badge_${entry.fileName}',
                            ),
                            height: 16.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 5.0,
                            ),
                            decoration: _samplerTransparentBadgeDecoration(),
                            child: Center(
                              widthFactor: 1.0,
                              child: Text(
                                entry.fileName,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color:
                                      activeChop?.samplePath == entry.fileName
                                          ? activeCyan
                                          : studioTheme.secondaryText,
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(height: 1.0),
                        Align(
                          alignment: Alignment.centerLeft,
                          child: Container(
                            key: Key(
                              'disk_sample_desc_badge_${entry.fileName}',
                            ),
                            height: 16.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 5.0,
                            ),
                            decoration: _samplerTransparentBadgeDecoration(),
                            child: Center(
                              widthFactor: 1.0,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  Flexible(
                                    child: Text(
                                      entry.description,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontSize: 10.0,
                                        height: 1.0,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                        color: studioTheme.secondaryText,
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
            ],
          ),
        ],
      ),
    );
  }
}
