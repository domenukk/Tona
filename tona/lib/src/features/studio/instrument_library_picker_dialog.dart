import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/widgets/horizontal_edge_fade_mask.dart';
import '../preferences/theme_manager.dart';
import 'track_instrument_picker_menu.dart';

/// Whether [InstrumentLibraryPickerDialog] spawns a new track or swaps an existing track's source.
enum InstrumentLibraryMode {
  addTrack('Add from Library'),
  swapTrack('Choose Instrument');

  const InstrumentLibraryMode(this.title);
  final String title;
}

/// Kind of entry selectable inside [InstrumentLibraryPickerDialog].
enum InstrumentLibraryItemKind {
  generator,
  stdlibInstrument,
  stdlibKit,
  sample,
}

/// Canonical instrument library categories shared between the library dialog and Left Browser.
enum InstrumentLibraryCategory {
  all('All', TonaIcon.grid),
  synths('Synths', TonaIcon.piano),
  bass('Bass', TonaIcon.piano),
  keys('Keys', TonaIcon.piano),
  leads('Leads', TonaIcon.piano),
  pads('Pads', TonaIcon.sliders),
  plucks('Plucks', TonaIcon.piano),
  guitars('Guitars', TonaIcon.piano),
  strings('Strings', TonaIcon.piano),
  brassWinds('Brass & Winds', TonaIcon.piano),
  mallets('Mallets', TonaIcon.piano),
  drums('Drums', TonaIcon.grid),
  kits('Kits', TonaIcon.grid),
  samples('Samples', TonaIcon.waveform),
  audio('Audio', TonaIcon.waveform);

  const InstrumentLibraryCategory(this.label, this.icon);
  final String label;
  final TonaIcon icon;

  /// Maps a Rust `tonalang::stdlib` entry topic slug to its canonical UI category.
  static InstrumentLibraryCategory fromStdlibTopic(String rawTopic) {
    final topic = rawTopic.trim().toLowerCase();
    return switch (topic) {
      'bass' || 'basses' => InstrumentLibraryCategory.bass,
      'keys' || 'keyboards' || 'piano' => InstrumentLibraryCategory.keys,
      'leads' || 'lead' => InstrumentLibraryCategory.leads,
      'pads' || 'pad' => InstrumentLibraryCategory.pads,
      'plucks' || 'pluck' => InstrumentLibraryCategory.plucks,
      'guitars' || 'guitar' => InstrumentLibraryCategory.guitars,
      'strings' || 'string' => InstrumentLibraryCategory.strings,
      'brass_winds' ||
      'brass' ||
      'winds' => InstrumentLibraryCategory.brassWinds,
      'mallets' || 'mallet' || 'perc' => InstrumentLibraryCategory.mallets,
      'drums' => InstrumentLibraryCategory.drums,
      'kits' || 'genres' => InstrumentLibraryCategory.kits,
      _ => InstrumentLibraryCategory.synths,
    };
  }
}

/// Selected entry returned by [InstrumentLibraryPickerDialog].
@immutable
class InstrumentLibrarySelection {
  const InstrumentLibrarySelection({
    required this.id,
    required this.kind,
    required this.displayName,
    required this.category,
    required this.summary,
    required this.tonaExpr,
    required this.moduleOrPreset,
    required this.suggestedVarName,
    this.kitSlug,
    this.samplePath,
    this.searchTerms = const <String>[],
  });

  final String id;
  final InstrumentLibraryItemKind kind;
  final String displayName;
  final InstrumentLibraryCategory category;
  final String summary;
  final String tonaExpr;
  final String moduleOrPreset;
  final String suggestedVarName;
  final String? kitSlug;
  final String? samplePath;
  final List<String> searchTerms;

  bool get opensSamplerView =>
      kind == InstrumentLibraryItemKind.sample || tonaExpr == 'Sample()';

  bool matchesQuery(String rawQuery) {
    final q = rawQuery.trim().toLowerCase();
    if (q.isEmpty) return true;
    if (displayName.toLowerCase().contains(q)) return true;
    if (moduleOrPreset.toLowerCase().contains(q)) return true;
    if (category.label.toLowerCase().contains(q)) return true;
    if (summary.toLowerCase().contains(q)) return true;
    return searchTerms.any((String t) => t.contains(q));
  }
}

/// Formats a `CamelCase` or `snake_case` stdlib symbol for readable display.
String formatStdlibDisplayName(String raw) {
  final trimmed = raw.trim();
  if (trimmed.isEmpty) return '';
  if (trimmed.contains('_')) {
    return trimmed
        .split('_')
        .where((String s) => s.isNotEmpty)
        .map(
          (String part) =>
              '${part[0].toUpperCase()}${part.length > 1 ? part.substring(1) : ''}',
        )
        .join(' ');
  }
  final buf = StringBuffer();
  for (int i = 0; i < trimmed.length; i++) {
    final ch = trimmed[i];
    final code = trimmed.codeUnitAt(i);
    final isUpper = code >= 0x41 && code <= 0x5A;
    if (i > 0 && isUpper) {
      final prev = trimmed.codeUnitAt(i - 1);
      final prevLower = prev >= 0x61 && prev <= 0x7A;
      final prevDigit = prev >= 0x30 && prev <= 0x39;
      if (prevLower || prevDigit) buf.write(' ');
    }
    buf.write(ch);
  }
  return buf.toString();
}

String _sanitizeVarSlug(String raw, String fallback) {
  final buf = StringBuffer();
  bool lastUnderscore = false;
  for (int i = 0; i < raw.length; i++) {
    final cu = raw.codeUnitAt(i);
    final isUpper = cu >= 0x41 && cu <= 0x5A;
    final isLower = cu >= 0x61 && cu <= 0x7A;
    final isDigit = cu >= 0x30 && cu <= 0x39;
    if (isUpper) {
      if (buf.isNotEmpty && !lastUnderscore) {
        final prev = raw.codeUnitAt(i - 1);
        if (prev >= 0x61 && prev <= 0x7A) buf.write('_');
      }
      buf.writeCharCode(cu + 32);
      lastUnderscore = false;
    } else if (isLower || isDigit) {
      buf.writeCharCode(cu);
      lastUnderscore = false;
    } else if (buf.isNotEmpty && !lastUnderscore) {
      buf.write('_');
      lastUnderscore = true;
    }
  }
  final clean = buf.toString().replaceAll(RegExp(r'^_+|_+$'), '');
  if (clean.isEmpty) return fallback;
  final first = clean.codeUnitAt(0);
  return (first >= 0x30 && first <= 0x39) ? '${fallback}_$clean' : clean;
}

/// Inserts or replaces the top-level `kit: #<kitSlug>` directive cleanly inside [source].
String applyStdlibKitToSource(String source, String kitSlug) {
  final cleanSlug = kitSlug.trim().replaceFirst('#', '');
  if (cleanSlug.isEmpty) return source;
  final directive = 'kit: #$cleanSlug';
  final lines = source.split('\n');
  final kitLinePattern = RegExp(r'^\s*kit\s*:\s*#[A-Za-z0-9_]+\s*$');
  for (int i = 0; i < lines.length; i++) {
    if (kitLinePattern.hasMatch(lines[i])) {
      lines[i] = directive;
      return lines.join('\n');
    }
  }
  int insertAfter = -1;
  final headerPattern = RegExp(
    r'^\s*(bpm|tempo|root|scale|meter|swing|tuning)\s*:',
  );
  for (int i = 0; i < lines.length; i++) {
    final trimmed = lines[i].trim();
    if (trimmed.isEmpty || trimmed.startsWith('//')) continue;
    if (headerPattern.hasMatch(lines[i])) {
      insertAfter = i;
      continue;
    }
    break;
  }
  if (insertAfter >= 0) {
    lines.insert(insertAfter + 1, directive);
  } else {
    lines.insert(0, directive);
  }
  return lines.join('\n');
}

/// Strips path prefixes like `samples/` or `/samples/` down to the clean sample reference.
String normalizeLibrarySampleRef(String rawPath) {
  var ref = rawPath.trim();
  for (final prefix in const <String>[
    '/samples/assets/samples/',
    'assets/samples/',
    '/samples/',
    'samples/',
  ]) {
    if (ref.startsWith(prefix)) {
      ref = ref.substring(prefix.length);
    }
  }
  return ref;
}

/// Builds the full grouped catalog for [InstrumentLibraryPickerDialog] from live Rust/stdlib data.
List<InstrumentLibrarySelection> buildInstrumentLibraryEntries(
  TonaStudioController controller, {
  required InstrumentLibraryMode mode,
}) {
  final entries = <InstrumentLibrarySelection>[];
  final seenIds = <String>{};

  // 1. Core generators (synths, drums, audio, unloaded sampler).
  for (final choice in TrackInstrumentChoice.values) {
    if (choice.group == TrackInstrumentGroup.stdPresets) continue;
    final cat = switch (choice.group) {
      TrackInstrumentGroup.synths => InstrumentLibraryCategory.synths,
      TrackInstrumentGroup.drums => InstrumentLibraryCategory.drums,
      TrackInstrumentGroup.audio =>
        choice == TrackInstrumentChoice.sampler
            ? InstrumentLibraryCategory.samples
            : InstrumentLibraryCategory.audio,
      TrackInstrumentGroup.stdPresets => InstrumentLibraryCategory.synths,
    };
    final moduleArg = switch (choice) {
      TrackInstrumentChoice.polySynth => 'PolySynth',
      TrackInstrumentChoice.saw => 'Saw',
      TrackInstrumentChoice.square => 'Pulse',
      TrackInstrumentChoice.sine => 'Sine',
      TrackInstrumentChoice.fm => 'Fm',
      TrackInstrumentChoice.wavetable => 'Wavetable',
      TrackInstrumentChoice.modalSynth => 'ModalSynth',
      TrackInstrumentChoice.drumKick => 'Drum(#kick)',
      TrackInstrumentChoice.drumRack => 'DrumRack',
      TrackInstrumentChoice.audio => 'Audio',
      TrackInstrumentChoice.sampler => 'Sample',
      _ => choice.label,
    };
    final summary = switch (choice) {
      TrackInstrumentChoice.polySynth =>
        'Polyphonic subtractive synth with filter and envelope',
      TrackInstrumentChoice.saw => 'Bright analog-style sawtooth oscillator',
      TrackInstrumentChoice.square => 'Hollow pulse-width oscillator for leads',
      TrackInstrumentChoice.sine => 'Pure fundamental sine wave and sub bass',
      TrackInstrumentChoice.fm => '2-operator frequency modulation synth',
      TrackInstrumentChoice.wavetable =>
        'Morphing wavetable synthesizer engine',
      TrackInstrumentChoice.modalSynth =>
        'Resonant physical-modeling modal voice',
      TrackInstrumentChoice.sampler =>
        'Empty sampler — choose or drop a WAV file after adding',
      TrackInstrumentChoice.audio => 'Empty audio lane for clips and recording',
      TrackInstrumentChoice.drumRack => 'Multi-pad percussion rack',
      TrackInstrumentChoice.drumKick => 'Synthesized single drum voice',
      _ => 'Built-in synthesizer instrument',
    };
    final slug = _sanitizeVarSlug(choice.label, 'track');
    seenIds.add('gen_${choice.name}');
    entries.add(
      InstrumentLibrarySelection(
        id: 'gen_${choice.name}',
        kind: InstrumentLibraryItemKind.generator,
        displayName: switch (choice) {
          TrackInstrumentChoice.sampler => 'Sampler (Empty)',
          TrackInstrumentChoice.fm => 'FM Synth',
          TrackInstrumentChoice.drumKick => 'Drum Voice (Kick)',
          _ => choice.label,
        },
        category: cat,
        summary: summary,
        tonaExpr: choice.tonaExpr,
        moduleOrPreset: moduleArg,
        suggestedVarName:
            choice == TrackInstrumentChoice.sampler ? 'sampler' : slug,
        searchTerms: <String>[choice.shortBadge.toLowerCase(), 'core', 'empty'],
      ),
    );
  }

  // 2. All embedded Rust stdlib instrument presets (89+).
  final stdInstruments = controller.stdlibCatalog
      .where((StdlibCatalogEntry e) => e.kind == StdlibEntryKind.instrument)
      .toList(growable: false)
    ..sort((StdlibCatalogEntry a, StdlibCatalogEntry b) {
      final topicCmp = a.topic.compareTo(b.topic);
      return topicCmp != 0 ? topicCmp : a.name.compareTo(b.name);
    });
  for (final item in stdInstruments) {
    final key = 'std_${item.name.toLowerCase()}';
    if (!seenIds.add(key)) continue;
    final cat = InstrumentLibraryCategory.fromStdlibTopic(item.topic);
    entries.add(
      InstrumentLibrarySelection(
        id: key,
        kind: InstrumentLibraryItemKind.stdlibInstrument,
        displayName: formatStdlibDisplayName(item.name),
        category: cat,
        summary:
            item.summary.isNotEmpty
                ? item.summary
                : '${cat.label} library preset',
        tonaExpr: '${item.name}()',
        moduleOrPreset: item.name,
        suggestedVarName: _sanitizeVarSlug(item.name, 'inst'),
        searchTerms: <String>[
          'stdlib',
          'preset',
          item.topic,
          item.group,
          ...item.aliases.map((String a) => a.toLowerCase()),
        ],
      ),
    );
  }

  // Fallback to the 6 curated std presets only if catalog hasn't loaded yet.
  if (stdInstruments.isEmpty) {
    for (final choice in TrackInstrumentChoice.byGroup(
      TrackInstrumentGroup.stdPresets,
    )) {
      final presetName = choice.tonaExpr.replaceAll('()', '');
      entries.add(
        InstrumentLibrarySelection(
          id: 'std_${presetName.toLowerCase()}',
          kind: InstrumentLibraryItemKind.stdlibInstrument,
          displayName: formatStdlibDisplayName(presetName),
          category: InstrumentLibraryCategory.synths,
          summary: 'Standard library preset',
          tonaExpr: choice.tonaExpr,
          moduleOrPreset: presetName,
          suggestedVarName: _sanitizeVarSlug(presetName, 'inst'),
          searchTerms: const <String>['stdlib', 'preset'],
        ),
      );
    }
  }

  // 3. Embedded stdlib drum kits & genre production kits (add-track mode only).
  if (mode == InstrumentLibraryMode.addTrack) {
    final kits = controller.stdlibCatalog
      .where((StdlibCatalogEntry e) => e.kind == StdlibEntryKind.kit)
      .toList(growable: false)..sort(
      (StdlibCatalogEntry a, StdlibCatalogEntry b) => a.name.compareTo(b.name),
    );
    for (final kit in kits) {
      final key = 'kit_${kit.name.toLowerCase()}';
      if (!seenIds.add(key)) continue;
      entries.add(
        InstrumentLibrarySelection(
          id: key,
          kind: InstrumentLibraryItemKind.stdlibKit,
          displayName: formatStdlibDisplayName(kit.name),
          category: InstrumentLibraryCategory.kits,
          summary:
              kit.summary.isNotEmpty
                  ? kit.summary
                  : 'Sets kit: #${kit.name} for this song',
          tonaExpr: 'kit: #${kit.name}',
          moduleOrPreset: kit.name,
          suggestedVarName: kit.name,
          kitSlug: kit.name,
          searchTerms: <String>[
            'kit',
            'drum kit',
            'stdlib',
            kit.topic,
            ...kit.aliases.map((String a) => a.toLowerCase()),
          ],
        ),
      );
    }
  }

  // 4. Bundled & uploaded audio samples (explicit pick, never forced silently).
  for (final sample in controller.allAvailableSamples) {
    final cleanRef = normalizeLibrarySampleRef(sample.fileName);
    if (cleanRef.isEmpty || cleanRef.contains('"') || cleanRef.contains('\n')) {
      continue;
    }
    final key = 'sample_${cleanRef.toLowerCase()}';
    if (!seenIds.add(key)) continue;
    final stem =
        cleanRef.contains('.')
            ? cleanRef.substring(0, cleanRef.lastIndexOf('.'))
            : cleanRef;
    entries.add(
      InstrumentLibrarySelection(
        id: key,
        kind: InstrumentLibraryItemKind.sample,
        displayName: sample.title.isNotEmpty ? sample.title : cleanRef,
        category: InstrumentLibraryCategory.samples,
        summary: sample.description.isNotEmpty ? sample.description : cleanRef,
        tonaExpr: 'Sample("$cleanRef")',
        moduleOrPreset: 'Sample("$cleanRef")',
        suggestedVarName: _sanitizeVarSlug(stem, 'sample'),
        samplePath: cleanRef,
        searchTerms: <String>[
          'sample',
          'sampler',
          'wav',
          sample.category.toLowerCase(),
          cleanRef.toLowerCase(),
        ],
      ),
    );
  }

  return entries;
}

/// Applies [selection] cleanly to [controller] (empty lane on add, swap expression on swap).
void applyInstrumentLibrarySelection(
  TonaStudioController controller,
  InstrumentLibrarySelection selection, {
  required InstrumentLibraryMode mode,
  String? swapTrackId,
}) {
  if (mode == InstrumentLibraryMode.swapTrack) {
    final trackId = (swapTrackId ?? '').trim();
    if (trackId.isEmpty) return;
    controller.swapTrackInstrument(trackId, selection.tonaExpr);
    if (selection.opensSamplerView) {
      controller.selectInstrument(trackId);
      controller.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
    }
    return;
  }

  if (selection.kind == InstrumentLibraryItemKind.stdlibKit &&
      selection.kitSlug != null) {
    final updated = applyStdlibKitToSource(
      controller.sourceCode,
      selection.kitSlug!,
    );
    controller.loadScript(updated);
    return;
  }

  if (selection.moduleOrPreset == 'Audio') {
    controller.addCanonicalAudioTrack();
    return;
  }

  final existingLower = <String>{
    for (final inst in controller.lens.instruments)
      inst.instrumentId.toLowerCase(),
    for (final strip in controller.arrangementTrackStrips)
      strip.trackId.toLowerCase(),
  };
  final base = selection.suggestedVarName;
  var candidate = base;
  var suffix = 2;
  while (existingLower.contains(candidate.toLowerCase())) {
    candidate = '${base}_$suffix';
    suffix++;
  }
  controller.spawnInstrument(
    varName: candidate,
    moduleType: selection.moduleOrPreset,
  );
  if (selection.opensSamplerView) {
    controller.selectInstrument(candidate);
    controller.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
  }
}

/// Calm, searchable, touch-friendly instrument, stdlib preset, kit, and sample picker modal.
class InstrumentLibraryPickerDialog extends StatefulWidget {
  const InstrumentLibraryPickerDialog({
    required this.controller,
    required this.mode,
    this.studioTheme,
    super.key,
  });

  final TonaStudioController controller;
  final InstrumentLibraryMode mode;
  final StudioThemeData? studioTheme;

  static const double _kMaxDialogWidth = 580.0;
  static const double _kMaxDialogHeight = 560.0;
  static const double _kDialogMargin = 16.0;
  static const double _kRowHeight = 46.0;
  static const double _kChipHeight = 32.0;
  static const double _kCloseBtnSize = 40.0;

  static Future<InstrumentLibrarySelection?> show(
    BuildContext context, {
    required TonaStudioController controller,
    required InstrumentLibraryMode mode,
    StudioThemeData? studioTheme,
  }) => showDialog<InstrumentLibrarySelection>(
    context: context,
    builder:
        (BuildContext dialogCtx) => InstrumentLibraryPickerDialog(
          controller: controller,
          mode: mode,
          studioTheme: studioTheme,
        ),
  );

  @override
  State<InstrumentLibraryPickerDialog> createState() =>
      _InstrumentLibraryPickerDialogState();
}

class _InstrumentLibraryPickerDialogState
    extends State<InstrumentLibraryPickerDialog> {
  final TextEditingController _searchController = TextEditingController();
  InstrumentLibraryCategory _selectedCategory = InstrumentLibraryCategory.all;
  String _query = '';

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  TextStyle _mono(double size, Color color, [FontWeight? weight]) => TextStyle(
    fontFamily: AppConstants.monoFontFamily,
    fontSize: size,
    height: 1.15,
    fontWeight: weight,
    color: color,
    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  );

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (BuildContext context, _) {
        final st =
            widget.studioTheme ??
            StudioThemeScope.maybeOf(context)?.theme ??
            widget.controller.themeManager.theme;
        final screen = MediaQuery.sizeOf(context);
        final dialogW = math.min(
          InstrumentLibraryPickerDialog._kMaxDialogWidth,
          math.max(
            280.0,
            screen.width - InstrumentLibraryPickerDialog._kDialogMargin * 2,
          ),
        );
        final dialogH = math.min(
          InstrumentLibraryPickerDialog._kMaxDialogHeight,
          math.max(
            300.0,
            screen.height - InstrumentLibraryPickerDialog._kDialogMargin * 2,
          ),
        );

        final allEntries = buildInstrumentLibraryEntries(
          widget.controller,
          mode: widget.mode,
        );
        final populatedCats = <InstrumentLibraryCategory>{
          for (final e in allEntries) e.category,
        };
        final visibleCats = <InstrumentLibraryCategory>[
          InstrumentLibraryCategory.all,
          for (final c in InstrumentLibraryCategory.values)
            if (c != InstrumentLibraryCategory.all && populatedCats.contains(c))
              c,
        ];
        final filtered = allEntries
            .where(
              (InstrumentLibrarySelection e) =>
                  (_selectedCategory == InstrumentLibraryCategory.all ||
                      e.category == _selectedCategory) &&
                  e.matchesQuery(_query),
            )
            .toList(growable: false);

        return Dialog(
          key: const Key('instrument_library_picker_dialog'),
          backgroundColor: st.surface,
          elevation: 8.0,
          insetPadding: const EdgeInsets.all(
            InstrumentLibraryPickerDialog._kDialogMargin,
          ),
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(10.0),
            side: BorderSide(color: st.divider, width: 0.8),
          ),
          child: SizedBox(
            width: dialogW,
            height: dialogH,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Padding(
                  padding: const EdgeInsets.fromLTRB(16.0, 10.0, 8.0, 6.0),
                  child: Row(
                    children: <Widget>[
                      Expanded(
                        child: Text(
                          widget.mode.title,
                          style: _mono(13.0, st.primaryText, FontWeight.w700),
                        ),
                      ),
                      Text(
                        '${filtered.length} ${filtered.length == 1 ? 'item' : 'items'}',
                        style: _mono(10.5, st.mutedText, FontWeight.w600),
                      ),
                      const SizedBox(width: 4.0),
                      SizedBox(
                        width: InstrumentLibraryPickerDialog._kCloseBtnSize,
                        height: InstrumentLibraryPickerDialog._kCloseBtnSize,
                        child: IconButton(
                          key: const Key('instrument_library_close_btn'),
                          tooltip: 'Close',
                          onPressed: () => Navigator.of(context).pop(),
                          icon: TonaSvgIcon(
                            TonaIcon.close,
                            size: 15.0,
                            color: st.secondaryText,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 14.0),
                  child: Container(
                    height: 38.0,
                    padding: const EdgeInsets.symmetric(horizontal: 10.0),
                    decoration: BoxDecoration(
                      color: st.background,
                      borderRadius: BorderRadius.circular(7.0),
                    ),
                    child: Row(
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.search,
                          size: 14.0,
                          color: st.mutedText,
                        ),
                        const SizedBox(width: 8.0),
                        Expanded(
                          child: TextField(
                            key: const Key('instrument_library_search_field'),
                            controller: _searchController,
                            autofocus: screen.width >= 600.0,
                            onChanged: (String v) => setState(() => _query = v),
                            style: _mono(11.5, st.primaryText, FontWeight.w500),
                            decoration: InputDecoration(
                              isDense: true,
                              border: InputBorder.none,
                              hintText:
                                  'Search synths, bass, keys, pads, samples…',
                              hintStyle: _mono(11.0, st.mutedText),
                            ),
                          ),
                        ),
                        if (_query.isNotEmpty)
                          GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onTap: () {
                              _searchController.clear();
                              setState(() => _query = '');
                            },
                            child: Padding(
                              padding: const EdgeInsets.all(6.0),
                              child: TonaSvgIcon(
                                TonaIcon.close,
                                size: 13.0,
                                color: st.mutedText,
                              ),
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(height: 8.0),
                SizedBox(
                  height: InstrumentLibraryPickerDialog._kChipHeight,
                  child: HorizontalEdgeFadeMask(
                    fadeStartStop: 0.88,
                    child: ListView.separated(
                      padding: const EdgeInsets.symmetric(horizontal: 14.0),
                      scrollDirection: Axis.horizontal,
                      itemCount: visibleCats.length,
                      separatorBuilder: (_, _) => const SizedBox(width: 4.0),
                      itemBuilder: (BuildContext context, int idx) {
                        final cat = visibleCats[idx];
                        final selected = cat == _selectedCategory;
                        return InkWell(
                          key: Key('instrument_library_cat_${cat.name}'),
                          borderRadius: BorderRadius.circular(6.0),
                          onTap: () => setState(() => _selectedCategory = cat),
                          child: Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 10.0,
                            ),
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color:
                                  selected
                                      ? st.accentCyan.withValues(alpha: 0.16)
                                      : Colors.transparent,
                              borderRadius: BorderRadius.circular(6.0),
                            ),
                            child: Text(
                              cat.label,
                              style: _mono(
                                10.5,
                                selected ? st.accentCyan : st.secondaryText,
                                selected ? FontWeight.w700 : FontWeight.w500,
                              ),
                            ),
                          ),
                        );
                      },
                    ),
                  ),
                ),
                const SizedBox(height: 6.0),
                Divider(height: 0.8, thickness: 0.8, color: st.divider),
                Expanded(
                  child:
                      filtered.isEmpty
                          ? Center(
                            child: Text(
                              'No matching instruments or samples',
                              style: _mono(11.0, st.mutedText),
                            ),
                          )
                          : ListView.builder(
                            padding: const EdgeInsets.symmetric(vertical: 4.0),
                            itemExtent:
                                InstrumentLibraryPickerDialog._kRowHeight,
                            itemCount: filtered.length,
                            itemBuilder: (BuildContext context, int index) {
                              final item = filtered[index];
                              return InkWell(
                                key: Key('instrument_library_item_${item.id}'),
                                onTap: () => Navigator.of(context).pop(item),
                                child: Padding(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 16.0,
                                  ),
                                  child: Row(
                                    children: <Widget>[
                                      TonaSvgIcon(
                                        item.category.icon,
                                        size: 14.0,
                                        color: st.secondaryText,
                                      ),
                                      const SizedBox(width: 10.0),
                                      Expanded(
                                        child: Column(
                                          mainAxisAlignment:
                                              MainAxisAlignment.center,
                                          crossAxisAlignment:
                                              CrossAxisAlignment.start,
                                          children: <Widget>[
                                            Text(
                                              item.displayName,
                                              maxLines: 1,
                                              overflow: TextOverflow.ellipsis,
                                              style: _mono(
                                                11.5,
                                                st.primaryText,
                                                FontWeight.w600,
                                              ),
                                            ),
                                            const SizedBox(height: 2.0),
                                            Text(
                                              item.summary,
                                              maxLines: 1,
                                              overflow: TextOverflow.ellipsis,
                                              style: _mono(10.0, st.mutedText),
                                            ),
                                          ],
                                        ),
                                      ),
                                      const SizedBox(width: 10.0),
                                      Text(
                                        item.category.label,
                                        style: _mono(10.0, st.mutedText),
                                      ),
                                    ],
                                  ),
                                ),
                              );
                            },
                          ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}
