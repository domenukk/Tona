part of 'live_arranger_fx_and_library_panel.dart';

BoxDecoration _transparentLibraryBadgeDecoration() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

/// Canonical set of internal `Audio()` / DSP engine routing & scheduling ports that
/// should be hidden from user-facing parameter previews (`M40.5`).
const Set<String> _kInternalEnginePortNames = <String>{
  'in',
  'in_l',
  'in_r',
  'in_a',
  'in_b',
  'in_audio',
  'audio_in',
  'audio_out',
  'out',
  'out_l',
  'out_r',
  'in_signal',
  'signal_in',
  'position_in',
  'record_in',
  'sidechain',
  'sidechain_in',
  'midi',
  'midi_in',
  'midi_out',
  'trigger',
  'gate_in',
  'cv_in',
  'param_mod_id',
  'param mod id',
  'playing',
  'start_beat',
  'length_beats',
  'loop_start_beats',
  'loop_end_beats',
  'source_bpm',
  'target_bpm',
  'bypass',
};

/// Returns `true` when [rawName] identifies an internal engine wire/port that must
/// stay hidden from user-facing module parameter rows (`M40.5`).
bool isInternalEnginePortName(String rawName) {
  final norm = rawName.trim().toLowerCase().replaceAll(' ', '_');
  return norm.isEmpty ||
      _kInternalEnginePortNames.contains(norm) ||
      _kInternalEnginePortNames.contains(rawName.trim().toLowerCase());
}

/// 157-Module DSP Library Browser Panel (`VS.6.4`).
const Set<String> _kNonInsertableLibraryModules = <String>{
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

class ModuleLibraryBrowserPanel extends StatefulWidget {
  const ModuleLibraryBrowserPanel({required this.controller, super.key});

  final TonaStudioController controller;

  @override
  State<ModuleLibraryBrowserPanel> createState() =>
      _ModuleLibraryBrowserPanelState();
}

class _ModuleLibraryBrowserPanelState extends State<ModuleLibraryBrowserPanel> {
  final TextEditingController _searchTextController = TextEditingController();
  String _searchQuery = '';
  String _selectedCategory = 'All';

  static const List<String> _fallbackCategories = <String>[
    'All',
    'Synth',
    'Drum',
    'Filter',
    'Effect',
    'Dynamics',
    'Mastering',
  ];

  @override
  void dispose() {
    _searchTextController.dispose();
    super.dispose();
  }

  void _resetLibraryFilterAndSearch() {
    _searchTextController.clear();
    setState(() {
      _searchQuery = '';
      _selectedCategory = 'All';
    });
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      widget.controller,
      widget.controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) => _buildModuleLibraryContent(context),
  );

  Widget _buildModuleLibraryContent(BuildContext context) {
    final allModules = widget.controller.moduleCatalog
        .where((ModuleCatalogEntry m) {
          final lowerCat = m.category.toLowerCase();
          final lowerName = m.canonicalName.toLowerCase();
          return lowerCat != 'utility' &&
              lowerCat != 'modulator' &&
              !_kNonInsertableLibraryModules.contains(lowerName);
        })
        .toList(growable: false);
    final categories =
        allModules.isEmpty
            ? _fallbackCategories
            : <String>[
              'All',
              ...<String>{for (final m in allModules) m.category},
            ];
    final filtered = allModules
        .where((ModuleCatalogEntry m) {
          final matchesCategory =
              _selectedCategory == 'All' || m.category == _selectedCategory;
          final q = _searchQuery.trim().toLowerCase();
          final matchesQuery =
              q.isEmpty ||
              m.canonicalName.toLowerCase().contains(q) ||
              m.description.toLowerCase().contains(q) ||
              m.aliases.any((String a) => a.toLowerCase().contains(q));
          return matchesCategory && matchesQuery;
        })
        .toList(growable: false);

    final isWide = MediaQuery.sizeOf(context).width >= 680.0;
    final studioTheme = _resolveLiveArrangerTheme(context, widget.controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    Widget buildCategoryPills() => SizedBox(
      height: 24.0,
      child: ListView.separated(
        scrollDirection: Axis.horizontal,
        shrinkWrap: isWide,
        itemCount: categories.length,
        separatorBuilder: (_, _) => const SizedBox(width: 5.0),
        itemBuilder: (BuildContext context, int idx) {
          final cat = categories[idx];
          final selected = cat == _selectedCategory;
          return InkWell(
            key: Key('module_category_pill_$cat'),
            onTap:
                () => _dispatchLiveArrangerZeroLatencyTap(
                  widget.controller,
                  'module_cat_$cat',
                  onSingleTap: () {
                    setState(() => _selectedCategory = cat);
                  },
                  onDoubleTap: _resetLibraryFilterAndSearch,
                ),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 8.5),
              decoration: BoxDecoration(
                color:
                    selected
                        ? (isLightMode
                            ? activeTeal.withValues(alpha: 0.14)
                            : studioTheme.card)
                        : studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color: selected ? activeTeal : studioTheme.divider,
                  width: 0.8,
                ),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  cat,
                  style: TextStyle(
                    fontSize: 11.0,
                    height: 1.0,
                    fontWeight: selected ? FontWeight.w600 : FontWeight.w400,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: selected ? activeTeal : studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );

    final searchField = SizedBox(
      height: 26.0,
      child: StudioTextInputRegion(
        child: TextField(
          key: AppConstants.moduleSearchFieldKey,
          controller: _searchTextController,
          selectionControls: EmptyTextSelectionControls(),
          style: TextStyle(
            fontSize: 11.5,
            height: 1.0,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: studioTheme.primaryText,
          ),
          decoration: InputDecoration(
            hintText: 'Search modules...',
            hintStyle: TextStyle(
              fontSize: 11.5,
              height: 1.0,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: studioTheme.mutedText,
            ),
            filled: true,
            fillColor: studioTheme.card,
            contentPadding: const EdgeInsets.symmetric(
              horizontal: 10.0,
              vertical: 0.0,
            ),
            border: OutlineInputBorder(
              borderRadius: BorderRadius.circular(5.0),
              borderSide: BorderSide(color: studioTheme.divider, width: 0.8),
            ),
            enabledBorder: OutlineInputBorder(
              borderRadius: BorderRadius.circular(5.0),
              borderSide: BorderSide(color: studioTheme.divider, width: 0.8),
            ),
            focusedBorder: OutlineInputBorder(
              borderRadius: BorderRadius.circular(5.0),
              borderSide: BorderSide(color: activeCyan, width: 0.8),
            ),
          ),
          onChanged: (String v) => setState(() => _searchQuery = v),
        ),
      ),
    );

    return StudioThemeScope(
      theme: studioTheme,
      themeManager:
          StudioThemeScope.maybeOf(context)?.themeManager ??
          widget.controller.themeManager,
      child: Container(
        key: AppConstants.moduleLibraryBrowserKey,
        color: studioTheme.background,
        padding: const EdgeInsets.symmetric(
          horizontal: AppConstants.horizontalPadding,
          vertical: 4.0,
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                TonaSvgIcon(TonaIcon.widgets, size: 15.0, color: activeTeal),
                if (isWide) ...<Widget>[
                  const SizedBox(width: 6.0),
                  KeyedSubtree(
                    key: const Key('module_library_count_badge'),
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: _resetLibraryFilterAndSearch,
                      child: Container(
                        key: const Key('module_library_title_badge'),
                        height: 18.0,
                        padding: const EdgeInsets.symmetric(horizontal: 6.0),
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
                            'Modules (${filtered.length})',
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
                  ),
                  const SizedBox(width: 10.0),
                  Flexible(child: buildCategoryPills()),
                  const SizedBox(width: 10.0),
                  SizedBox(width: 240.0, child: searchField),
                ] else ...<Widget>[
                  const SizedBox(width: 8.0),
                  Expanded(child: searchField),
                ],
              ],
            ),
            if (!isWide) ...<Widget>[
              const SizedBox(height: 4.0),
              buildCategoryPills(),
            ],
            const SizedBox(height: 4.0),
            Expanded(
              child: LayoutBuilder(
                builder: (BuildContext context, BoxConstraints listBox) {
                  final availH =
                      listBox.maxHeight.isFinite && listBox.maxHeight > 40.0
                          ? listBox.maxHeight
                          : 180.0;
                  final visibleRows = (availH / 40.0).floor().clamp(1, 20);
                  final rowExtent = availH / visibleRows;
                  return ListView.builder(
                    itemCount: filtered.length,
                    itemExtent: rowExtent,
                    itemBuilder: (BuildContext context, int index) {
                      final entry = filtered[index];
                      return Container(
                        key: Key('module_row_${entry.canonicalName}'),
                        margin: const EdgeInsets.only(bottom: 3.0),
                        padding: const EdgeInsets.symmetric(horizontal: 8.0),
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.transparent,
                            width: 0.8,
                          ),
                        ),
                        alignment: Alignment.centerLeft,
                        child: _ModuleCatalogRow(
                          entry: entry,
                          controller: widget.controller,
                        ),
                      );
                    },
                  );
                },
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ModuleCatalogRow extends StatelessWidget {
  const _ModuleCatalogRow({required this.entry, required this.controller});

  final ModuleCatalogEntry entry;
  final TonaStudioController controller;

  static String _stripInlineMarkdown(String s) {
    final noTicks = s.replaceAll('**', '').replaceAll('`', '');
    final buf = StringBuffer();
    int i = 0;
    while (i < noTicks.length) {
      if (noTicks.codeUnitAt(i) == 0x5B) {
        final closeBracket = noTicks.indexOf('](', i + 1);
        if (closeBracket > i) {
          final closeParen = noTicks.indexOf(')', closeBracket + 2);
          if (closeParen > closeBracket) {
            buf.write(noTicks.substring(i + 1, closeBracket));
            i = closeParen + 1;
            continue;
          }
        }
      }
      buf.writeCharCode(noTicks.codeUnitAt(i));
      i++;
    }
    return buf.toString();
  }

  static String _stripModuleBoilerplate(String s, String canonicalName) {
    final trimmed = s.trim();
    final lower = trimmed.toLowerCase();
    if (!lower.startsWith('the ')) return trimmed;
    int cutEnd = -1;
    final modIdx = lower.indexOf(' module ');
    final nodeIdx = lower.indexOf(' node ');
    if (modIdx > 4 && modIdx <= 48) {
      cutEnd = modIdx + 8;
    } else if (nodeIdx > 4 && nodeIdx <= 48) {
      cutEnd = nodeIdx + 6;
    } else if (canonicalName.isNotEmpty &&
        lower.startsWith('the ${canonicalName.toLowerCase()} ')) {
      cutEnd = 5 + canonicalName.length;
    }
    if (cutEnd <= 0 || cutEnd >= trimmed.length) return trimmed;
    String rest = trimmed.substring(cutEnd).trimLeft();
    final restLower = rest.toLowerCase();
    if (restLower.startsWith('is a ')) {
      rest = rest.substring(5).trimLeft();
    } else if (restLower.startsWith('is an ')) {
      rest = rest.substring(6).trimLeft();
    } else if (restLower.startsWith('is ')) {
      rest = rest.substring(3).trimLeft();
    }
    if (rest.length < 12) {
      final noArticle = trimmed.substring(4).trimLeft();
      return noArticle.isEmpty
          ? trimmed
          : '${noArticle[0].toUpperCase()}${noArticle.substring(1)}';
    }
    return '${rest[0].toUpperCase()}${rest.substring(1)}';
  }

  static String _cleanModuleDescription(String raw, String canonicalName) {
    String cleaned = '';
    for (final line in raw.split('\n')) {
      final trimmed = line.trim();
      if (trimmed.isNotEmpty && !trimmed.startsWith('#')) {
        cleaned = _stripInlineMarkdown(trimmed);
        break;
      }
    }
    if (cleaned.isEmpty) {
      cleaned = _stripInlineMarkdown(raw.trim().replaceFirst('#', '').trim());
    }
    cleaned = _stripModuleBoilerplate(cleaned, canonicalName);
    final dotIdx = cleaned.length > 72 ? cleaned.indexOf('. ') : -1;
    return dotIdx >= 16 ? cleaned.substring(0, dotIdx + 1) : cleaned;
  }

  @override
  Widget build(BuildContext context) {
    final studioTheme = _resolveLiveArrangerTheme(context, controller);
    final activeTeal =
        (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45)
            ? const Color(0xFF0F766E)
            : AppConstants.accentTeal;
    final cleanDesc = _cleanModuleDescription(
      entry.description,
      entry.canonicalName,
    );
    final paramPreview = entry.parameters
        .where((ModuleParameterSpec p) => !isInternalEnginePortName(p.name))
        .take(5)
        .map(
          (ModuleParameterSpec p) =>
              '${p.name}: ${p.defaultValue.toStringAsFixed(1)}${p.unit}',
        )
        .join(', ');

    void spawnOrInsertModule() {
      if (entry.isInstrument || controller.lens.instruments.isEmpty) {
        final existingIds = <String>{
          for (final i in controller.lens.instruments)
            i.instrumentId.toLowerCase(),
          for (final s in controller.arrangementTrackStrips)
            s.trackId.toLowerCase(),
        };
        final stem = entry.canonicalName.toLowerCase();
        int n = controller.lens.instruments.length + 1;
        String varName = '${stem}_$n';
        while (existingIds.contains(varName)) {
          n++;
          varName = '${stem}_$n';
        }
        controller.spawnInstrument(
          varName: varName,
          moduleType: entry.canonicalName,
        );
      } else {
        final targetInst =
            controller.selectedInstrumentId ??
            controller.lens.instruments.first.instrumentId;
        controller.insertEffect(
          instrumentId: targetInst,
          effectModule: entry.canonicalName,
        );
      }
    }

    return Row(
      children: <Widget>[
        Expanded(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            mainAxisAlignment: MainAxisAlignment.center,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Row(
                children: <Widget>[
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: spawnOrInsertModule,
                    child: Container(
                      key: Key('module_row_name_badge_${entry.canonicalName}'),
                      height: 18.0,
                      padding: const EdgeInsets.symmetric(horizontal: 6.0),
                      decoration: _transparentLibraryBadgeDecoration(),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          LeftCollapsibleBrowser.formatModuleDisplayName(
                            entry.canonicalName,
                          ),
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 11.0,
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
                  const SizedBox(width: 6.0),
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: spawnOrInsertModule,
                    child: Container(
                      key: Key(
                        'module_row_category_badge_${entry.canonicalName}',
                      ),
                      height: 18.0,
                      padding: const EdgeInsets.symmetric(horizontal: 5.0),
                      decoration: _transparentLibraryBadgeDecoration(),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          entry.category,
                          style: TextStyle(
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w600,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: activeTeal,
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 8.0),
                  Expanded(
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: spawnOrInsertModule,
                        child: Container(
                          key: Key(
                            'module_row_desc_badge_${entry.canonicalName}',
                          ),
                          height: 18.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
                          decoration: _transparentLibraryBadgeDecoration(),
                          child: Center(
                            widthFactor: 1.0,
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                Flexible(
                                  child: Text(
                                    cleanDesc,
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
                    ),
                  ),
                ],
              ),
              if (paramPreview.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(top: 1.5),
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: spawnOrInsertModule,
                    child: Container(
                      key: Key(
                        'module_row_params_badge_${entry.canonicalName}',
                      ),
                      height: 14.0,
                      padding: const EdgeInsets.symmetric(horizontal: 5.0),
                      decoration: _transparentLibraryBadgeDecoration(),
                      child: Center(
                        widthFactor: 1.0,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            Flexible(
                              child: Text(
                                'Params: $paramPreview',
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
                ),
            ],
          ),
        ),
        const SizedBox(width: 8.0),
        _MonochromeActionPill(
          key: Key('spawn_module_${entry.canonicalName}'),
          controller: controller,
          tapSlot: 'spawn_module_${entry.canonicalName}',
          label:
              entry.category == 'Drum'
                  ? 'Spawn Drum'
                  : (entry.isInstrument ? 'Spawn Synth' : 'Insert FX'),
          tonaIcon: TonaIcon.add,
          onTap: spawnOrInsertModule,
        ),
      ],
    );
  }
}
