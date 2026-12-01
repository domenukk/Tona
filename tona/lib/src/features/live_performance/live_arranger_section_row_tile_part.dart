part of 'live_arranger_fx_and_library_panel.dart';

class _SectionRowTile extends StatelessWidget {
  const _SectionRowTile({
    required this.section,
    required this.totalSections,
    required this.isPlayingSection,
    required this.controller,
  });

  final SectionLens section;
  final int totalSections;
  final bool isPlayingSection;
  final TonaStudioController controller;

  @override
  Widget build(BuildContext context) {
    final idx = section.sectionIndex;
    final studioTheme = _resolveLiveArrangerTheme(context, controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeLavender =
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;
    final bpb = _resolveTransportBeatsPerBar(controller);
    final stepLabel =
        (bpb - bpb.roundToDouble()).abs() < 1e-4
            ? '${bpb.round()}b'
            : '${bpb.toStringAsFixed(1)}b';
    return Container(
      key: Key('section_row_$idx'),
      padding: const EdgeInsets.symmetric(vertical: 6.0, horizontal: 6.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: Row(
        children: <Widget>[
          MouseRegion(
            cursor: SystemMouseCursors.click,
            child: Material(
              color: Colors.transparent,
              child: InkWell(
                key: Key('section_jump_btn_$idx'),
                mouseCursor: SystemMouseCursors.click,
                onTap:
                    () => _dispatchLiveArrangerZeroLatencyTap(
                      controller,
                      'section_jump_$idx',
                      onSingleTap: () => controller.jumpToSection(section.name),
                      onDoubleTap:
                          () => controller.setLoopRegion(
                            section.startBeat,
                            section.durationBeats,
                          ),
                    ),
                borderRadius: BorderRadius.circular(5.0),
                hoverColor:
                    isPlayingSection
                        ? activeLavender.withValues(alpha: 0.15)
                        : studioTheme.secondaryText.withValues(alpha: 0.10),
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: 1.0),
                  child: Container(
                    height: 24.0,
                    padding: const EdgeInsets.symmetric(horizontal: 8.0),
                    decoration: BoxDecoration(
                      color:
                          isPlayingSection ? activeLavender : studioTheme.card,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(
                        color:
                            isPlayingSection
                                ? activeLavender
                                : studioTheme.divider,
                        width: 0.8,
                      ),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          TonaSvgIcon(
                            TonaIcon.play,
                            size: 13.0,
                            color:
                                isPlayingSection
                                    ? (isLightMode
                                        ? Colors.white
                                        : AppConstants.workbenchBackground)
                                    : studioTheme.secondaryText,
                          ),
                          const SizedBox(width: 3.0),
                          Text(
                            'Jump',
                            style: TextStyle(
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  isPlayingSection
                                      ? (isLightMode
                                          ? Colors.white
                                          : AppConstants.workbenchBackground)
                                      : studioTheme.secondaryText,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 5.0),
          Expanded(
            child: InkWell(
              onTap:
                  () => _dispatchLiveArrangerZeroLatencyTap(
                    controller,
                    'section_row_body_$idx',
                    onSingleTap: () => controller.jumpToSection(section.name),
                    onDoubleTap:
                        () => controller.setLoopRegion(
                          section.startBeat,
                          section.durationBeats,
                        ),
                  ),
              borderRadius: BorderRadius.circular(5.0),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      KeyedSubtree(
                        key: Key(
                          'section_row_title_badge_${section.name.replaceFirst('#', '')}',
                        ),
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onTap:
                              () => _dispatchLiveArrangerZeroLatencyTap(
                                controller,
                                'section_row_name_$idx',
                                onSingleTap:
                                    () =>
                                        controller.jumpToSection(section.name),
                                onDoubleTap:
                                    () => controller.setLoopRegion(
                                      section.startBeat,
                                      section.durationBeats,
                                    ),
                              ),
                          child: Container(
                            key: Key(
                              'section_row_name_badge_${section.name.replaceFirst('#', '')}',
                            ),
                            height: 18.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 2.0,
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
                                '#${section.name.replaceFirst('#', '')}',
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
                      const SizedBox(width: 3.0),
                      Flexible(
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onTap:
                              () => _dispatchLiveArrangerZeroLatencyTap(
                                controller,
                                'section_row_bars_$idx',
                                onSingleTap:
                                    () =>
                                        controller.jumpToSection(section.name),
                                onDoubleTap:
                                    () => controller.resizeSection(
                                      sectionIdx: idx,
                                      newDurationBeats: 4.0 * bpb,
                                    ),
                              ),
                          child: Container(
                            key: Key(
                              'section_row_bars_badge_${section.name.replaceFirst('#', '')}',
                            ),
                            height: 16.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 2.0,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.transparent,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: Colors.transparent,
                                width: 0.8,
                              ),
                            ),
                            child: Builder(
                              builder: (BuildContext context) {
                                final parts = controller.transport.timeSignature
                                    .split('/');
                                final denVal =
                                    parts.length > 1
                                        ? (double.tryParse(parts[1].trim()) ??
                                            4.0)
                                        : 4.0;
                                final safeDen = denVal > 0.0 ? denVal : 4.0;
                                final quarterBpb = bpb > 0.0 ? bpb : 4.0;
                                final bars = (section.durationBeats /
                                        quarterBpb)
                                    .round()
                                    .clamp(1, 9999);
                                final effectiveBeats =
                                    (section.durationBeats * (safeDen / 4.0))
                                        .round();
                                final startBar =
                                    (section.startBeat / quarterBpb).round() +
                                    1;
                                return Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    'Bar $startBar · $bars bars ($effectiveBeats beats)',
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      letterSpacing: -0.55,
                                      fontWeight: FontWeight.w600,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: studioTheme.secondaryText,
                                    ),
                                  ),
                                );
                              },
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 2.0),
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onTap:
                        () => _dispatchLiveArrangerZeroLatencyTap(
                          controller,
                          'section_row_tracks_$idx',
                          onSingleTap:
                              () => controller.jumpToSection(section.name),
                          onDoubleTap:
                              () => controller.jumpToSection(section.name),
                        ),
                    child: Container(
                      key: Key(
                        'section_row_tracks_badge_${section.name.replaceFirst('#', '')}',
                      ),
                      height: 15.0,
                      padding: const EdgeInsets.symmetric(horizontal: 5.0),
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
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            Flexible(
                              child: Text(
                                section.activeInstruments.join(', '),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color: studioTheme.mutedText,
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
          const SizedBox(width: 4.0),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              _MonochromeActionPill(
                key: Key('section_dur_minus_$idx'),
                controller: controller,
                tapSlot: 'section_dur_minus_$idx',
                label: stepLabel,
                tonaIcon: TonaIcon.remove,
                onTap:
                    () => controller.resizeSection(
                      sectionIdx: idx,
                      newDurationBeats: (section.durationBeats - bpb).clamp(
                        bpb,
                        256.0,
                      ),
                    ),
                onDoubleTap:
                    () => controller.resizeSection(
                      sectionIdx: idx,
                      newDurationBeats: 4.0 * bpb,
                    ),
              ),
              const SizedBox(width: 2.0),
              _MonochromeActionPill(
                key: Key('section_dur_plus_$idx'),
                controller: controller,
                tapSlot: 'section_dur_plus_$idx',
                label: stepLabel,
                tonaIcon: TonaIcon.add,
                onTap:
                    () => controller.resizeSection(
                      sectionIdx: idx,
                      newDurationBeats: (section.durationBeats + bpb).clamp(
                        bpb,
                        256.0,
                      ),
                    ),
                onDoubleTap:
                    () => controller.resizeSection(
                      sectionIdx: idx,
                      newDurationBeats: 4.0 * bpb,
                    ),
              ),
              const SizedBox(width: 2.0),
              if (idx > 0) ...<Widget>[
                _MonochromeActionPill(
                  key: Key('section_move_up_$idx'),
                  controller: controller,
                  tapSlot: 'section_move_up_$idx',
                  label: 'Up',
                  tonaIcon: TonaIcon.arrowUp,
                  onTap:
                      () => controller.reorderSections(
                        fromIdx: idx,
                        toIdx: idx - 1,
                      ),
                ),
                const SizedBox(width: 2.0),
              ],
              if (idx + 1 < totalSections) ...<Widget>[
                _MonochromeActionPill(
                  key: Key('section_move_down_$idx'),
                  controller: controller,
                  tapSlot: 'section_move_down_$idx',
                  label: 'Down',
                  tonaIcon: TonaIcon.arrowDown,
                  onTap:
                      () => controller.reorderSections(
                        fromIdx: idx,
                        toIdx: idx + 1,
                      ),
                ),
                const SizedBox(width: 2.0),
              ],
              _MonochromeActionPill(
                key: Key('section_duplicate_$idx'),
                controller: controller,
                tapSlot: 'section_duplicate_$idx',
                label: 'Dup',
                tonaIcon: TonaIcon.copy,
                onTap: () {
                  final existingNames =
                      controller.lens.sections
                          .map(
                            (SectionLens s) =>
                                s.name.replaceFirst('#', '').toLowerCase(),
                          )
                          .toSet();
                  final baseStem =
                      section.name.replaceFirst('#', '').toLowerCase();
                  final rootStem =
                      baseStem.endsWith('_var') ? baseStem : '${baseStem}_var';
                  String nextName = rootStem;
                  int suffix = 2;
                  while (existingNames.contains(nextName)) {
                    nextName = '${rootStem}_$suffix';
                    suffix++;
                  }
                  controller.duplicateSection(
                    sectionIdx: idx,
                    newName: nextName,
                  );
                },
              ),
              const SizedBox(width: 2.0),
              _MonochromeActionPill(
                key: Key('section_export_wav_$idx'),
                controller: controller,
                tapSlot: 'section_export_wav_$idx',
                label: 'WAV',
                tonaIcon: TonaIcon.download,
                onTap: () async {
                  final clean = section.name.trim().replaceFirst('#', '');
                  final bytes = await controller.exportSectionWav(clean);
                  StudioExportFileSaver.saveExportedBytes(
                    'tona_section_$clean.wav',
                    bytes,
                    mimeType: 'audio/wav',
                  );
                },
              ),
            ],
          ),
        ],
      ),
    );
  }
}
