import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../preferences/theme_manager.dart';
import 'instrument_library_picker_dialog.dart';

/// Grouped categories presented in the 1-click Track Instrument / Type picker (`M39.6`).
enum TrackInstrumentGroup {
  synths('Synths'),
  drums('Drums'),
  audio('Audio'),
  stdPresets('Std Presets');

  const TrackInstrumentGroup(this.label);
  final String label;
}

/// Canonical Tona generator options available in the 1-click instrument swapper (`M39.6`).
enum TrackInstrumentChoice {
  polySynth(
    label: 'PolySynth',
    shortBadge: 'Poly',
    tonaExpr: 'PolySynth(waveform: #saw)',
    group: TrackInstrumentGroup.synths,
  ),
  saw(
    label: 'Saw',
    shortBadge: 'Saw',
    tonaExpr: 'Saw()',
    group: TrackInstrumentGroup.synths,
  ),
  square(
    label: 'Square',
    shortBadge: 'Pulse',
    tonaExpr: 'Pulse()',
    group: TrackInstrumentGroup.synths,
  ),
  sine(
    label: 'Sine',
    shortBadge: 'Sine',
    tonaExpr: 'Sine()',
    group: TrackInstrumentGroup.synths,
  ),
  fm(
    label: 'Fm',
    shortBadge: 'FM',
    tonaExpr: 'Fm(algo: 3, index: 2.4)',
    group: TrackInstrumentGroup.synths,
  ),
  wavetable(
    label: 'Wavetable',
    shortBadge: 'WT',
    tonaExpr: 'Wavetable()',
    group: TrackInstrumentGroup.synths,
  ),
  modalSynth(
    label: 'ModalSynth',
    shortBadge: 'Modal',
    tonaExpr: 'ModalSynth()',
    group: TrackInstrumentGroup.synths,
  ),
  drumKick(
    label: 'Drum(#kick)',
    shortBadge: 'Drum',
    tonaExpr: 'Drum(#kick)',
    group: TrackInstrumentGroup.drums,
  ),
  drumRack(
    label: 'DrumRack',
    shortBadge: 'Rack',
    tonaExpr: 'DrumRack(sample: "analog_kick")',
    group: TrackInstrumentGroup.drums,
  ),
  audio(
    label: 'Audio()',
    shortBadge: 'Audio',
    tonaExpr: 'Audio()',
    group: TrackInstrumentGroup.audio,
  ),
  sampler(
    label: 'Sampler (Empty)',
    shortBadge: 'Smpl',
    tonaExpr: 'Sample()',
    group: TrackInstrumentGroup.audio,
  ),
  stdSubBass(
    label: 'SubBass (std)',
    shortBadge: 'Sub',
    tonaExpr: 'SubBass()',
    group: TrackInstrumentGroup.stdPresets,
  ),
  stdAcidBass(
    label: 'AcidBass (std)',
    shortBadge: 'Acid',
    tonaExpr: 'AcidBass()',
    group: TrackInstrumentGroup.stdPresets,
  ),
  stdWarmPad(
    label: 'WarmPad (std)',
    shortBadge: 'Pad',
    tonaExpr: 'WarmPad()',
    group: TrackInstrumentGroup.stdPresets,
  ),
  stdGrandPiano(
    label: 'GrandPiano (std)',
    shortBadge: 'Piano',
    tonaExpr: 'GrandPiano()',
    group: TrackInstrumentGroup.stdPresets,
  ),
  stdSynthPluck(
    label: 'SynthPluck (std)',
    shortBadge: 'Pluck',
    tonaExpr: 'SynthPluck()',
    group: TrackInstrumentGroup.stdPresets,
  ),
  stdStrings(
    label: 'Strings (std)',
    shortBadge: 'Str',
    tonaExpr: 'Strings()',
    group: TrackInstrumentGroup.stdPresets,
  );

  const TrackInstrumentChoice({
    required this.label,
    required this.shortBadge,
    required this.tonaExpr,
    required this.group,
  });

  final String label;
  final String shortBadge;
  final String tonaExpr;
  final TrackInstrumentGroup group;

  static List<TrackInstrumentChoice> byGroup(TrackInstrumentGroup group) =>
      TrackInstrumentChoice.values
          .where((TrackInstrumentChoice c) => c.group == group)
          .toList(growable: false);
}

/// Derives a concise instrument/type badge label for [trackId] from the live script or lens.
String resolveTrackInstrumentBadgeLabel(
  TonaStudioController? controller,
  String trackId, {
  String? fallbackModuleType,
}) {
  final cleanId = trackId.trim().toLowerCase();
  if (controller != null && cleanId.isNotEmpty) {
    final sourceBadge = _extractDeclBadgeFromSource(
      controller.sourceCode,
      cleanId,
    );
    if (sourceBadge != null) return sourceBadge;
    final inst =
        controller.lens.instruments
            .where((i) => i.instrumentId.toLowerCase() == cleanId)
            .firstOrNull;
    if (inst != null && inst.moduleType.trim().isNotEmpty) {
      return _shortBadgeForModuleName(inst.moduleType);
    }
  }
  if (fallbackModuleType != null && fallbackModuleType.trim().isNotEmpty) {
    return _shortBadgeForModuleName(fallbackModuleType);
  }
  return 'Inst';
}

String? _extractDeclBadgeFromSource(String source, String cleanIdLower) {
  for (final rawLine in source.split('\n')) {
    final trimmed = rawLine.trimLeft();
    if (trimmed.isEmpty || trimmed.startsWith('//')) continue;
    final body =
        trimmed.startsWith('let ') ? trimmed.substring(4).trimLeft() : trimmed;
    final eqIdx = body.indexOf('=');
    if (eqIdx <= 0) continue;
    if (eqIdx + 1 < body.length &&
        (body.codeUnitAt(eqIdx + 1) == 0x3D ||
            body.codeUnitAt(eqIdx + 1) == 0x3E)) {
      continue;
    }
    final lhs = body.substring(0, eqIdx).trim().toLowerCase();
    if (lhs != cleanIdLower) continue;
    final rhs = body.substring(eqIdx + 1).trimLeft();
    if (rhs.isEmpty) continue;
    int end = 0;
    while (end < rhs.length) {
      final cu = rhs.codeUnitAt(end);
      final isIdent =
          (cu >= 0x41 && cu <= 0x5A) ||
          (cu >= 0x61 && cu <= 0x7A) ||
          (cu >= 0x30 && cu <= 0x39) ||
          cu == 0x5F ||
          cu == 0x2E;
      if (!isIdent) break;
      end++;
    }
    if (end > 0) {
      final ctor = rhs.substring(0, end);
      return _shortBadgeForModuleName(ctor);
    }
  }
  return null;
}

String _shortBadgeForModuleName(String raw) {
  final stripped =
      raw.startsWith('std.') ? raw.substring(4).trim() : raw.trim();
  final lower = stripped.toLowerCase();
  return switch (lower) {
    'polysynth' || 'synth' => 'Poly',
    'saw' => 'Saw',
    'pulse' || 'square' => 'Pulse',
    'sine' => 'Sine',
    'triangle' => 'Tri',
    'fm' || 'fmsynth' => 'FM',
    'wavetable' => 'WT',
    'modal' || 'modalsynth' => 'Modal',
    'drum' || 'drummachine' => 'Drum',
    'drumrack' => 'Rack',
    'audio' || 'audioin' => 'Audio',
    'sample' || 'sampler' => 'Smpl',
    'bus' => 'Bus',
    'subbass' => 'Sub',
    'acidbass' => 'Acid',
    'reese' => 'Reese',
    'warmpad' => 'Pad',
    'grandpiano' || 'tinepiano' => 'Piano',
    'synthpluck' => 'Pluck',
    'strings' => 'Str',
    _ => stripped.length <= 5 ? stripped : stripped.substring(0, 5),
  };
}

/// Reusable 1-click grouped instrument/type swapper popup menu (`AnimationStyle.noAnimation`).
///
/// Mounted on every track header in [TrackHeaderColumn] and exported for slot-0 device cards.
class TrackInstrumentPickerMenu extends StatelessWidget {
  const TrackInstrumentPickerMenu({
    required this.trackId,
    required this.onInstrumentSelected,
    required this.child,
    this.controller,
    this.studioTheme,
    this.tooltip = 'Swap Track Instrument / Type',
    this.menuButtonKey,
    super.key,
  });

  static const String _kBrowseLibrarySentinel = '__tona_browse_library__';

  final String trackId;
  final ValueChanged<String> onInstrumentSelected;
  final Widget child;
  final TonaStudioController? controller;
  final StudioThemeData? studioTheme;
  final String tooltip;
  final Key? menuButtonKey;

  static TextStyle _mono(double size, Color color, [FontWeight? weight]) =>
      TextStyle(
        fontFamily: AppConstants.monoFontFamily,
        fontSize: size,
        height: 1.0,
        fontWeight: weight,
        color: color,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      );

  @override
  Widget build(BuildContext context) {
    final st =
        studioTheme ??
        StudioThemeScope.maybeOf(context)?.theme ??
        StudioThemeData.nordicObsidian;
    return PopupMenuButton<String>(
      key: menuButtonKey ?? Key('track_instrument_picker_$trackId'),
      tooltip: tooltip,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      color: st.surface,
      elevation: 4.0,
      padding: EdgeInsets.zero,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: st.divider, width: 0.8),
      ),
      constraints: const BoxConstraints(minWidth: 196.0, maxHeight: 380.0),
      onSelected: (String value) async {
        if (value == _kBrowseLibrarySentinel) {
          final ctrl = controller;
          if (ctrl == null) return;
          final picked = await InstrumentLibraryPickerDialog.show(
            context,
            controller: ctrl,
            mode: InstrumentLibraryMode.swapTrack,
            studioTheme: st,
          );
          if (picked == null) return;
          applyInstrumentLibrarySelection(
            ctrl,
            picked,
            mode: InstrumentLibraryMode.swapTrack,
            swapTrackId: trackId,
          );
          return;
        }
        onInstrumentSelected(value);
        if (value == 'Sample()') {
          final ctrl = controller;
          if (ctrl != null) {
            ctrl.selectInstrument(trackId);
            ctrl.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
          }
        }
      },
      itemBuilder: (_) {
        final isTouchWidth = MediaQuery.sizeOf(context).width < 1100.0;
        final rowH = isTouchWidth ? 36.0 : 28.0;
        final entries = <PopupMenuEntry<String>>[];
        final ctrl = controller;
        if (ctrl != null) {
          final stdCount =
              ctrl.stdlibCatalog
                  .where((e) => e.kind == StdlibEntryKind.instrument)
                  .length;
          final browseLabel =
              stdCount > 0 ? 'Browse Library ($stdCount+)…' : 'Browse Library…';
          entries.add(
            PopupMenuItem<String>(
              key: Key('track_instrument_browse_library_$trackId'),
              value: _kBrowseLibrarySentinel,
              height: isTouchWidth ? 40.0 : 32.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.search,
                    size: 12.0,
                    color: st.accentCyan,
                  ),
                  const SizedBox(width: 6.0),
                  Flexible(
                    child: Text(
                      browseLabel,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: _mono(10.5, st.accentCyan, FontWeight.w700),
                    ),
                  ),
                ],
              ),
            ),
          );
          entries.add(const PopupMenuDivider(height: 6.0));
        }
        for (int g = 0; g < TrackInstrumentGroup.values.length; g++) {
          final group = TrackInstrumentGroup.values[g];
          if (g > 0) {
            entries.add(const PopupMenuDivider(height: 6.0));
          }
          entries.add(
            PopupMenuItem<String>(
              enabled: false,
              height: 20.0,
              child: Text(
                group.label.toUpperCase(),
                style: _mono(10.0, st.mutedText, FontWeight.w700),
              ),
            ),
          );
          for (final choice in TrackInstrumentChoice.byGroup(group)) {
            entries.add(
              PopupMenuItem<String>(
                key: Key('track_instrument_opt_${trackId}_${choice.name}'),
                value: choice.tonaExpr,
                height: rowH,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    TonaSvgIcon(
                      switch (group) {
                        TrackInstrumentGroup.synths => TonaIcon.piano,
                        TrackInstrumentGroup.drums => TonaIcon.grid,
                        TrackInstrumentGroup.audio => TonaIcon.waveform,
                        TrackInstrumentGroup.stdPresets => TonaIcon.sliders,
                      },
                      size: 11.0,
                      color: st.secondaryText,
                    ),
                    const SizedBox(width: 6.0),
                    Flexible(
                      child: Text(
                        choice.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: _mono(10.5, st.primaryText, FontWeight.w600),
                      ),
                    ),
                  ],
                ),
              ),
            );
          }
        }
        return entries;
      },
      child: child,
    );
  }
}

/// Compact monochrome-at-rest track header pill opening [TrackInstrumentPickerMenu].
class TrackInstrumentBadgeButton extends StatelessWidget {
  const TrackInstrumentBadgeButton({
    required this.trackId,
    required this.badgeLabel,
    required this.onInstrumentSelected,
    this.controller,
    this.studioTheme,
    this.isFrozen = false,
    super.key,
  });

  final String trackId;
  final String badgeLabel;
  final ValueChanged<String> onInstrumentSelected;
  final TonaStudioController? controller;
  final StudioThemeData? studioTheme;
  final bool isFrozen;

  @override
  Widget build(BuildContext context) {
    final st =
        studioTheme ??
        StudioThemeScope.maybeOf(context)?.theme ??
        StudioThemeData.nordicObsidian;
    final fg = isFrozen ? st.accentCyan : st.secondaryText;
    return TrackInstrumentPickerMenu(
      trackId: trackId,
      controller: controller,
      studioTheme: st,
      tooltip:
          isFrozen
              ? 'Frozen Audio Stem ($badgeLabel) — Swap Instrument'
              : 'Swap Instrument ($badgeLabel)',
      onInstrumentSelected: onInstrumentSelected,
      child: Container(
        key: Key('track_instrument_badge_$trackId'),
        height: 16.0,
        padding: const EdgeInsets.symmetric(horizontal: 4.0),
        decoration: BoxDecoration(
          color: st.interactiveSurface.withValues(alpha: 0.72),
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color:
                isFrozen
                    ? st.accentCyan.withValues(alpha: 0.65)
                    : st.divider.withValues(alpha: 0.75),
            width: 0.8,
          ),
        ),
        alignment: Alignment.center,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            Text(
              isFrozen ? 'FRZ' : badgeLabel,
              maxLines: 1,
              softWrap: false,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: FontWeight.w700,
                color: fg,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(width: 2.0),
            TonaSvgIcon(TonaIcon.chevronDown, size: 10.5, color: st.mutedText),
          ],
        ),
      ),
    );
  }
}
