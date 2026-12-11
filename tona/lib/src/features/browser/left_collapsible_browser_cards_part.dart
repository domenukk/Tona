part of 'left_collapsible_browser.dart';

extension _LeftCollapsibleBrowserCardsPart on LeftCollapsibleBrowserState {
  Widget _buildTabsBar(BuildContext context) {
    final theme = _resolveTheme(context);
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final effectiveTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    return Container(
      height: 30.0,
      color: theme.surface,
      padding: const EdgeInsets.symmetric(horizontal: 4.0, vertical: 3.0),
      child: Row(
        children:
            BrowserTab.values.map((tab) {
              final isSelected = tab == _activeTab;
              final key = switch (tab) {
                BrowserTab.instruments =>
                  LeftCollapsibleBrowserKeys.tabInstruments,
                BrowserTab.effects => LeftCollapsibleBrowserKeys.tabEffects,
                BrowserTab.samples => LeftCollapsibleBrowserKeys.tabSamples,
                BrowserTab.presets => LeftCollapsibleBrowserKeys.tabPresets,
              };
              final icon = switch (tab) {
                BrowserTab.instruments => TonaIcon.piano,
                BrowserTab.effects => TonaIcon.sliders,
                BrowserTab.samples => TonaIcon.waveform,
                BrowserTab.presets => TonaIcon.folderPresets,
              };

              return Expanded(
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 1.5),
                  child: Tooltip(
                    message: tab.label,
                    child: TonaZeroLatencyTap.ink(
                      gestureKey: key,
                      onTap: () => _switchTab(tab),
                      onDoubleTap: () => _switchTab(BrowserTab.instruments),
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        alignment: Alignment.center,
                        decoration: BoxDecoration(
                          color:
                              isSelected
                                  ? theme.interactiveSurface
                                  : Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        child: TonaSvgIcon(
                          icon,
                          size: 14.0,
                          color:
                              isSelected ? effectiveTeal : theme.secondaryText,
                        ),
                      ),
                    ),
                  ),
                ),
              );
            }).toList(),
      ),
    );
  }

  Widget _buildSearchBar(BuildContext context) {
    final theme = _resolveTheme(context);
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final effectiveTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    return Padding(
      padding: const EdgeInsets.fromLTRB(8.0, 6.0, 8.0, 4.0),
      child: StudioTextInputRegion(
        child: SizedBox(
          height: 26.0,
          child: TextField(
            key: LeftCollapsibleBrowserKeys.searchField,
            controller: _searchController,
            selectionControls: EmptyTextSelectionControls(),
            style: TextStyle(
              fontSize: 11.5,
              height: 1.0,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: theme.primaryText,
            ),
            decoration: InputDecoration(
              hintText: _activeTab.label,
              hintStyle: TextStyle(
                fontSize: 11.0,
                height: 1.0,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: theme.secondaryText,
              ),
              prefixIcon: Padding(
                padding: const EdgeInsets.all(6.0),
                child: TonaSvgIcon(
                  TonaIcon.search,
                  size: 13.0,
                  color: theme.secondaryText,
                ),
              ),
              prefixIconConstraints: const BoxConstraints(
                minWidth: 26.0,
                minHeight: 26.0,
              ),
              suffixIconConstraints:
                  _searchQuery.isNotEmpty
                      ? const BoxConstraints.tightFor(width: 26.0, height: 26.0)
                      : null,
              suffixIcon:
                  _searchQuery.isNotEmpty
                      ? Center(
                        child: TonaZeroLatencyTap.ink(
                          gestureKey: const Key('browser_clear_search_btn'),
                          onTap: () {
                            _searchController.clear();
                            _refreshBrowserState(() => _searchQuery = '');
                          },
                          onDoubleTap: () {
                            _searchController.clear();
                            _refreshBrowserState(() {
                              _searchQuery = '';
                              _selectedCategory = 'All';
                              _activeTab = BrowserTab.instruments;
                            });
                          },
                          borderRadius: BorderRadius.circular(5.0),
                          child: Container(
                            width: 18.0,
                            height: 18.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: theme.surface,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.close,
                              size: 10.0,
                              color: theme.secondaryText,
                            ),
                          ),
                        ),
                      )
                      : null,
              filled: true,
              fillColor: theme.interactiveSurface,
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 8.0,
                vertical: 0.0,
              ),
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(5.0),
                borderSide: BorderSide.none,
              ),
              enabledBorder: OutlineInputBorder(
                borderRadius: BorderRadius.circular(5.0),
                borderSide: BorderSide.none,
              ),
              focusedBorder: OutlineInputBorder(
                borderRadius: BorderRadius.circular(5.0),
                borderSide: BorderSide(
                  color: effectiveTeal.withValues(alpha: 0.55),
                  width: 0.8,
                ),
              ),
            ),
            onChanged: (val) => _refreshBrowserState(() => _searchQuery = val),
          ),
        ),
      ),
    );
  }

  static TonaIcon _iconForCategory(String category) {
    return switch (category) {
      'All' => TonaIcon.widgets,
      'Uploaded' || 'Saved' => TonaIcon.folderPresets,
      'Synths' => TonaIcon.waveform,
      'Drums' || 'Breaks' || 'Drum Kits' => TonaIcon.grid,
      'Keys' || 'Synth Presets' => TonaIcon.piano,
      'Bass' => TonaIcon.fxSubDrop,
      'EQ' => TonaIcon.sliders,
      'Dynamics' => TonaIcon.waveform,
      'Space' => TonaIcon.layers,
      'Color' => TonaIcon.fxBitCrush,
      'FX' || 'FX Presets' => TonaIcon.sparkles,
      'Vocals' => TonaIcon.volumeUp,
      'Templates' || 'Examples' => TonaIcon.musicLibrary,
      'Visuals' => TonaIcon.sparkles,
      BrowserCategories.patternsAndFills => TonaIcon.grid,
      _ => TonaIcon.widgets,
    };
  }

  static Color _colorForCategory(String category) {
    return switch (category) {
      'Uploaded' || 'Saved' => AppConstants.accentTeal,
      'Synths' || 'Synth Presets' => AppConstants.accentCyan,
      'Drums' ||
      'Breaks' ||
      'Drum Kits' ||
      BrowserCategories.patternsAndFills => AppConstants.accentCoral,
      'Keys' => AppConstants.accentAmber,
      'Bass' => AppConstants.accentTeal,
      'EQ' || 'Dynamics' => const Color(0xFF40C4FF),
      'Space' || 'Color' || 'FX' || 'FX Presets' => AppConstants.accentLavender,
      'Vocals' => AppConstants.accentRose,
      'Templates' || 'Examples' => AppConstants.accentAmber,
      'Visuals' => AppConstants.accentLavender,
      _ => AppConstants.accentTeal,
    };
  }

  Widget _buildCategoryPills(BuildContext context, List<String> categories) {
    final theme = _resolveTheme(context);
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 6.0, vertical: 3.0),
      child: Wrap(
        spacing: 2.5,
        runSpacing: 3.0,
        children: <Widget>[
          for (var index = 0; index < categories.length; index++)
            Builder(
              builder: (BuildContext ctx) {
                final cat = categories[index];
                final isSelected = cat == _selectedCategory;
                final catColor = _colorForCategory(cat);
                final darkenedCatColor =
                    (isLightMode && catColor.computeLuminance() > 0.22)
                        ? Color.lerp(catColor, const Color(0xFF0F172A), 0.62)!
                        : catColor;
                final effectiveCatFg =
                    isSelected ? darkenedCatColor : theme.secondaryText;
                return TonaZeroLatencyTap.ink(
                  gestureKey: Key('browser_category_pill_$cat'),
                  onTap:
                      () => _refreshBrowserState(() => _selectedCategory = cat),
                  onDoubleTap:
                      () =>
                          _refreshBrowserState(() => _selectedCategory = 'All'),
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    key: Key('browser_category_pill_box_$cat'),
                    height: 22.0,
                    padding: const EdgeInsets.symmetric(horizontal: 3.5),
                    decoration: BoxDecoration(
                      color:
                          isSelected
                              ? darkenedCatColor.withValues(
                                alpha: isLightMode ? 0.14 : 0.18,
                              )
                              : Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          TonaSvgIcon(
                            _iconForCategory(cat),
                            size: 9.0,
                            color: effectiveCatFg,
                          ),
                          const SizedBox(width: 1.0),
                          Text(
                            cat,
                            style: TextStyle(
                              fontSize: 10.0,
                              height: 1.0,
                              letterSpacing: -0.25,
                              fontWeight:
                                  isSelected
                                      ? FontWeight.w700
                                      : FontWeight.w500,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: effectiveCatFg,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                );
              },
            ),
        ],
      ),
    );
  }

  Widget _buildItemList(BuildContext context, List<BrowserItem> items) {
    final theme = _resolveTheme(context);
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final effectiveTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    if (items.isEmpty) {
      return Center(
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () {
            _searchController.clear();
            _refreshBrowserState(() {
              _searchQuery = '';
              _selectedCategory = 'All';
            });
          },
          child: Container(
            key: const Key('browser_empty_state_badge'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.search,
                    size: 12.0,
                    color: theme.secondaryText,
                  ),
                  const SizedBox(width: 5.0),
                  Text(
                    'No matching items',
                    key: const Key('browser_empty_state_label'),
                    style: TextStyle(
                      fontSize: 10.5,
                      height: 1.0,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: theme.secondaryText,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    }

    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints listBox) {
        final availH =
            listBox.maxHeight.isFinite && listBox.maxHeight > 40.0
                ? listBox.maxHeight
                : 665.0;
        final visibleRows = (availH / 35.0).floor().clamp(1, 30);
        final rowExtent = availH / visibleRows;
        return ListView.builder(
          padding: EdgeInsets.zero,
          itemCount: items.length,
          itemExtent: rowExtent,
          itemBuilder: (BuildContext ctx, int index) {
            final item = items[index];
            final isAuditioning = _currentlyAuditioningId == item.id;
            return Draggable<BrowserItem>(
              data: item,
              feedback: Material(
                color: Colors.transparent,
                child: Container(
                  key: Key('browser_drag_feedback_${item.id}'),
                  height: 26.0,
                  padding: const EdgeInsets.symmetric(horizontal: 10.0),
                  decoration: BoxDecoration(
                    color: theme.surface,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: effectiveTeal, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.dragHandle,
                          size: 13.0,
                          color: effectiveTeal,
                        ),
                        const SizedBox(width: 6.0),
                        Text(
                          item.name,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 11.0,
                            height: 1.0,
                            fontWeight: FontWeight.w600,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: theme.primaryText,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              child: _buildItemRow(context, item, isAuditioning),
            );
          },
        );
      },
    );
  }

  Widget _buildItemRow(
    BuildContext context,
    BrowserItem item,
    bool isAuditioning,
  ) {
    final theme = _resolveTheme(context);
    final isLightMode =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final effectiveAmber =
        isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;
    final effectiveTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    final isHighlighted = isAuditioning || _hoveredItemId == item.id;
    final rawCatColor = _colorForCategory(item.category);
    final activeCatColor =
        isLightMode && rawCatColor.computeLuminance() > 0.22
            ? Color.lerp(rawCatColor, const Color(0xFF0F172A), 0.62)!
            : rawCatColor;
    return MouseRegion(
      onEnter: (_) {
        if (_hoveredItemId != item.id) {
          _refreshBrowserState(() => _hoveredItemId = item.id);
        }
      },
      onExit: (_) {
        if (_hoveredItemId == item.id) {
          _refreshBrowserState(() => _hoveredItemId = null);
        }
      },
      child: Container(
        key: Key('browser_item_row_${item.id}'),
        margin: const EdgeInsets.symmetric(horizontal: 4.0, vertical: 1.5),
        padding: const EdgeInsets.symmetric(horizontal: 4.0),
        alignment: Alignment.centerLeft,
        decoration: BoxDecoration(
          color:
              isAuditioning
                  ? theme.interactiveSurface.withValues(alpha: 0.55)
                  : Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Row(
          children: <Widget>[
            Expanded(
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: () => _handleAudition(item),
                      child: Container(
                        key: Key('browser_item_name_badge_${item.id}'),
                        height: 18.0,
                        padding: const EdgeInsets.symmetric(horizontal: 3.0),
                        alignment: Alignment.centerLeft,
                        child: Text(
                          item.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.5,
                            height: 1.0,
                            fontWeight: FontWeight.w600,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color:
                                isAuditioning
                                    ? effectiveAmber
                                    : theme.primaryText,
                          ),
                        ),
                      ),
                    ),
                  ),
                  if (item.tab == BrowserTab.samples &&
                      item.samplePath != null &&
                      item.samplePath!.isNotEmpty) ...<Widget>[
                    const SizedBox(width: 3.0),
                    _buildSampleMiniWaveformPreview(
                      item: item,
                      accentColor:
                          isAuditioning ? effectiveAmber : effectiveTeal,
                      idleColor: theme.secondaryText,
                    ),
                  ],
                  if (item.tab != BrowserTab.presets &&
                      item.tab != BrowserTab.samples) ...<Widget>[
                    const SizedBox(width: 4.0),
                    Tooltip(
                      message: item.category,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap:
                            () => _refreshBrowserState(
                              () =>
                                  _selectedCategory =
                                      _selectedCategory == item.category
                                          ? 'All'
                                          : item.category,
                            ),
                        child: Container(
                          key: Key('browser_item_category_badge_${item.id}'),
                          width: 20.0,
                          height: 18.0,
                          alignment: Alignment.center,
                          child: TonaSvgIcon(
                            _iconForCategory(item.category),
                            size: 11.0,
                            color:
                                isHighlighted
                                    ? activeCatColor
                                    : theme.secondaryText,
                          ),
                        ),
                      ),
                    ),
                  ],
                ],
              ),
            ),
            if (item.tab != BrowserTab.effects) ...<Widget>[
              const SizedBox(width: 2.0),
              Tooltip(
                message: 'Preview ${item.name}',
                excludeFromSemantics: true,
                child: Semantics(
                  button: true,
                  label: 'Preview ${item.name}',
                  child: InkWell(
                    key: Key('browser_audition_button_${item.id}'),
                    onTap: () => _handleAudition(item),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      width: 24.0,
                      height: 28.0,
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color:
                            isAuditioning
                                ? effectiveAmber.withValues(alpha: 0.18)
                                : Colors.transparent,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: TonaSvgIcon(
                        TonaIcon.volumeUp,
                        size: 13.5,
                        color:
                            isAuditioning
                                ? effectiveAmber
                                : theme.secondaryText,
                      ),
                    ),
                  ),
                ),
              ),
            ],
            const SizedBox(width: 1.0),
            Tooltip(
              message: 'Add ${item.name}',
              excludeFromSemantics: true,
              child: Semantics(
                button: true,
                label: 'Add ${item.name}',
                child: InkWell(
                  key: Key('browser_add_button_${item.id}'),
                  onTap: () => _handleAdd(item),
                  borderRadius: BorderRadius.circular(5.0),
                  child: Container(
                    width: 24.0,
                    height: 28.0,
                    alignment: Alignment.center,
                    child: TonaSvgIcon(
                      TonaIcon.add,
                      size: 13.0,
                      color:
                          isHighlighted ? effectiveTeal : theme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildSampleMiniWaveformPreview({
    required BrowserItem item,
    required Color accentColor,
    required Color idleColor,
  }) {
    final normalizedPath = item.normalizedSamplePath ?? '';
    final webUrl = item.webSampleUrl ?? '';
    final peaks =
        (normalizedPath.isEmpty || webUrl.isEmpty)
            ? const <double>[]
            : widget.controller.getWaveformPeaksForSample(
              normalizedPath,
              bucketCount: 18,
            );
    return SizedBox(
      key: Key('browser_sample_waveform_${item.id}'),
      width: 24.0,
      height: 14.0,
      child: CustomPaint(
        painter: _BrowserSampleWaveformPainter(
          peaks: peaks,
          color:
              peaks.isNotEmpty
                  ? accentColor.withValues(alpha: 0.78)
                  : idleColor.withValues(alpha: 0.28),
        ),
      ),
    );
  }
}

final class _BrowserSampleWaveformPainter extends CustomPainter {
  const _BrowserSampleWaveformPainter({
    required this.peaks,
    required this.color,
  });

  final List<double> peaks;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final midY = size.height * 0.5;
    if (peaks.isEmpty) {
      final linePaint =
          Paint()
            ..color = color
            ..strokeWidth = 0.8;
      canvas.drawLine(Offset(0.0, midY), Offset(size.width, midY), linePaint);
      return;
    }
    final barPaint =
        Paint()
          ..color = color
          ..strokeWidth = 1.0
          ..strokeCap = StrokeCap.round;
    final count = peaks.length;
    final step = count > 1 ? size.width / count : size.width;
    for (int i = 0; i < count; i++) {
      final amp = peaks[i].abs().clamp(0.0, 1.0);
      final halfH = (amp * (size.height * 0.44)).clamp(0.6, size.height * 0.46);
      final x = (i + 0.5) * step;
      canvas.drawLine(
        Offset(x, midY - halfH),
        Offset(x, midY + halfH),
        barPaint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant _BrowserSampleWaveformPainter oldDelegate) =>
      oldDelegate.color != color ||
      oldDelegate.peaks.length != peaks.length ||
      !_listEquals(oldDelegate.peaks, peaks);

  static bool _listEquals(List<double> a, List<double> b) {
    if (identical(a, b)) return true;
    if (a.length != b.length) return false;
    for (int i = 0; i < a.length; i++) {
      if ((a[i] - b[i]).abs() > 1e-4) return false;
    }
    return true;
  }
}

const Set<String> _kNonBrowserModules = <String>{
  'ambisonicsencode',
  'ambisonics_encode',
  'arranger',
  'arrangerclock',
  'arranger_clock',
  'atmos',
  'audioclip',
  'audio_clip',
  'audioin',
  'audio_in',
  'audiomodmatrix',
  'audio_mod_matrix',
  'audioout',
  'audio_out',
  'audiotomidi',
  'audio_to_midi',
  'bus',
  'trackbus',
  'track_bus',
  'layer',
  'cliplauncher',
  'comping',
  'correlationmeter',
  'correlation_meter',
  'cuemix',
  'cue_mix',
  'cvgate',
  'cvout',
  'djdeck',
  'djeramatch',
  'djmixer',
  'dj_mixer',
  'djremixdeck',
  'dj_remix_deck',
  'djstemmixer',
  'dj_stem_mixer',
  'djstems',
  'djstemsauto',
  'djtimecode',
  'dmxout',
  'expressionmap',
  'externalhardwarefx',
  'external_hardware_fx',
  'filterselection',
  'filter_selection',
  'frozentrack',
  'frozen_track',
  'groove',
  'hardwareping',
  'hardware_ping',
  'livelooper',
  'logicgate',
  'looper',
  'lufsmeter',
  'macrorack',
  'macro_rack',
  'markovsequencer',
  'master',
  'masterbus',
  'master_bus',
  'midicc',
  'midiin',
  'midiout',
  'midioutput',
  'mixer',
  'modmap',
  'mod_map',
  'mult',
  'netdsp',
  'notetofrequency',
  'note_to_frequency',
  'oscin',
  'oscout',
  'osc_out',
  'output',
  'samplingrecorder',
  'sequencer',
  'shmout',
  'spectrumanalyzer',
  'spectrum_analyzer',
  'timeline',
  'truepeakmeter',
  'tuning',
  'turingmachine',
  'videoout',
  'video_out',
  'visualizer',
  'voicecombiner',
  'voice_combiner',
  'vumeter',
  'vu_meter',
};
