import 'dart:async';
import 'dart:math';

import 'package:collection/collection.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:tona/src/core/bridge/tona_studio_controller.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/core/input/keymap_controller.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/models/studio_preferences_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/browser/browser_models.dart';

import '../preferences/preferences_modal.dart';
import '../preferences/theme_manager.dart';
import '../sequencer/drum_and_euclidean_matrix_panel.dart'
    show applyStdlibDrumFillToSource;
import '../studio/instrument_library_picker_dialog.dart'
    show InstrumentLibraryCategory, applyStdlibKitToSource;

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'left_collapsible_browser_cards_part.dart';

/// Collapsible Left Browser (240–320 px, toggled via Cmd/Ctrl+B or browser toggle).
///
/// Features 4 tabs (Instruments, Effects, Samples, Presets / Templates),
/// a [StudioTextInputRegion]-wrapped search field, category filter pills,
/// audition-on-click preview, and click `+` or drag-and-drop onto a track header
/// or timeline to dispatch [StudioIntentAddTrack] or [StudioIntentInsertDevice].
class LeftCollapsibleBrowser extends StatefulWidget {
  const LeftCollapsibleBrowser({
    required this.controller,
    this.width = 260.0,
    this.initialExpanded = true,
    this.isWebPlatform = kIsWeb,
    this.onToggleCollapse,
    this.onIntentDispatched,
    this.onAudition,
    this.onOpenWebWasmPluginLoader,
    super.key,
  });

  final TonaStudioController controller;
  final double width;
  final bool initialExpanded;
  final bool isWebPlatform;
  final VoidCallback? onToggleCollapse;
  final void Function(StudioIntent intent)? onIntentDispatched;
  final void Function(BrowserItem item)? onAudition;
  final VoidCallback? onOpenWebWasmPluginLoader;

  /// Formats raw CamelCase or abbreviated Rust module identifiers into clean
  /// human-readable studio display titles without using regular expressions.
  static String formatModuleDisplayName(String rawName) {
    final trimmed = rawName.trim();
    if (trimmed.isEmpty) return rawName;
    switch (trimmed) {
      case 'Wavetablesynth' || 'WavetableSynth':
        return 'Wavetable Synth';
      case 'HiHatSynth' || 'HihatSynth':
        return 'Hi-Hat Synth';
      case 'Fm' || 'FmSynth':
        return 'FM Synth';
      case 'Eq':
        return 'EQ';
      case 'Lfo':
        return 'LFO';
      case 'ZdfFilter':
        return 'ZDF Filter';
      case 'SvfFilter':
        return 'SVF Filter';
      case 'DcBlocker':
        return 'DC Blocker';
      case 'CvGate':
        return 'CV Gate';
      case 'CvOut':
        return 'CV Out';
      case 'DmxOut':
        return 'DMX Out';
      case 'OscOut':
        return 'OSC Out';
      case 'DjDeck':
        return 'DJ Deck';
      case 'DjEq':
        return 'DJ EQ';
      case 'DjFilter':
        return 'DJ Filter';
      case 'DjFreeze':
        return 'DJ Freeze';
      case 'DjFx':
        return 'DJ FX';
      case 'DjMixer':
        return 'DJ Mixer';
      case 'DeEsser':
        return 'De-Esser';
      case 'CLAP Instrument' || 'TonaRack CLAP':
        return 'CLAP Instrument';
      case 'VST3 Instrument' || 'TonaRack VST3':
        return 'VST3 Instrument';
      case 'SandboxedVst3' || 'Vst3':
        return 'VST3 Plug-In';
      case 'Clap':
        return 'CLAP Plug-In';
      case 'WasmPlugin' || 'WASM Audio Plug-In':
        return 'WASM Audio Plug-In';
    }
    final buf = StringBuffer();
    for (var i = 0; i < trimmed.length; i++) {
      final cu = trimmed.codeUnitAt(i);
      final isUpper = cu >= 0x41 && cu <= 0x5A;
      if (i > 0 && isUpper) {
        final prevCu = trimmed.codeUnitAt(i - 1);
        final prevIsLower = prevCu >= 0x61 && prevCu <= 0x7A;
        if (prevIsLower) {
          buf.writeCharCode(0x20);
        }
      }
      buf.writeCharCode(cu);
    }
    return buf.toString();
  }

  @override
  State<LeftCollapsibleBrowser> createState() => LeftCollapsibleBrowserState();
}

class LeftCollapsibleBrowserState extends State<LeftCollapsibleBrowser> {
  void _refreshBrowserState(VoidCallback fn) => setState(fn);
  late bool _isExpanded;
  BrowserTab _activeTab = BrowserTab.instruments;
  String _selectedCategory = 'All';
  final TextEditingController _searchController = TextEditingController();
  String _searchQuery = '';
  String? _currentlyAuditioningId;
  String? _hoveredItemId;
  Timer? _auditionResetTimer;

  bool get isExpanded => _isExpanded;
  String? get currentlyAuditioningId => _currentlyAuditioningId;
  String? get hoveredItemId => _hoveredItemId;

  StudioThemeData _resolveTheme(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
    final StudioThemeData? scopeTheme = scope?.theme;
    final StudioThemeData ctrlTheme = widget.controller.themeManager.theme;
    if (scopeMgrTheme != null &&
        (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
            scopeMgrTheme.background.computeLuminance() > 0.45 ||
            (scopeTheme != null &&
                scopeTheme.background.computeLuminance() <= 0.45 &&
                ctrlTheme.background.computeLuminance() <= 0.45))) {
      return scopeMgrTheme;
    }
    if (scopeTheme != null &&
        (scopeTheme.mode == StudioThemeMode.abletonLight ||
            scopeTheme.background.computeLuminance() > 0.45) &&
        ctrlTheme.background.computeLuminance() <= 0.45) {
      return scopeTheme;
    }
    return ctrlTheme;
  }

  @override
  void initState() {
    super.initState();
    _isExpanded = widget.initialExpanded;
    HardwareKeyboard.instance.addHandler(_handleGlobalKey);
  }

  @override
  void didUpdateWidget(covariant LeftCollapsibleBrowser oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      _auditionResetTimer?.cancel();
      _auditionResetTimer = null;
      _currentlyAuditioningId = null;
    }
    if (widget.initialExpanded != oldWidget.initialExpanded) {
      _isExpanded = widget.initialExpanded;
    }
  }

  @override
  void dispose() {
    _auditionResetTimer?.cancel();
    HardwareKeyboard.instance.removeHandler(_handleGlobalKey);
    _searchController.dispose();
    super.dispose();
  }

  bool _handleGlobalKey(KeyEvent event) {
    if (widget.onToggleCollapse != null) return false;
    if (event is! KeyDownEvent) return false;
    if (HardwareKeyboard.instance.isShiftPressed ||
        HardwareKeyboard.instance.isAltPressed ||
        TextFocusPolicy.isTextInputFocused()) {
      return false;
    }
    final isCmdOrCtrl =
        HardwareKeyboard.instance.isMetaPressed ||
        HardwareKeyboard.instance.isControlPressed;
    if (isCmdOrCtrl && event.logicalKey == LogicalKeyboardKey.keyB) {
      toggleCollapse();
      return true;
    }
    return false;
  }

  void toggleCollapse() {
    if (widget.onToggleCollapse != null) {
      widget.onToggleCollapse!.call();
      return;
    }
    setState(() {
      _isExpanded = !_isExpanded;
    });
  }

  void _switchTab(BrowserTab tab) {
    setState(() {
      _activeTab = tab;
      _selectedCategory = 'All';
    });
  }

  void _handleAudition(BrowserItem item) {
    _auditionResetTimer?.cancel();
    setState(() => _currentlyAuditioningId = item.id);
    widget.onAudition?.call(item);

    if (item.tab == BrowserTab.samples) {
      final raw = (item.samplePath ?? item.name).trim();
      final cleanSample =
          raw.startsWith('assets/samples/')
              ? raw.substring('assets/samples/'.length)
              : raw.startsWith('/samples/')
              ? raw.substring('/samples/'.length)
              : raw.startsWith('samples/')
              ? raw.substring('samples/'.length)
              : raw;
      widget.controller.previewBrowserSample(cleanSample, maxDurationSec: 4.0);
    } else if (item.tab != BrowserTab.effects) {
      final drumSpec = BrowserDrumVoiceSpec.matchItem(item);
      final note = item.previewNote ?? drumSpec?.defaultNote ?? 'C4';
      final previewSlug = resolveBrowserPreviewInstrumentSlug(item);
      widget.controller.previewBrowserInstrument(previewSlug, noteName: note);
    }

    _auditionResetTimer = Timer(const Duration(milliseconds: 350), () {
      if (mounted && _currentlyAuditioningId == item.id) {
        setState(() => _currentlyAuditioningId = null);
      }
    });
  }

  static String _sanitizeIdent(String s) {
    final units = s.codeUnits;
    final out = <int>[];
    for (var i = 0; i < units.length; i++) {
      final c = units[i];
      final isAlnumOrUnder =
          (c >= 0x30 && c <= 0x39) ||
          (c >= 0x41 && c <= 0x5A) ||
          (c >= 0x61 && c <= 0x7A) ||
          c == 0x5F;
      out.add(isAlnumOrUnder ? c : 0x5F);
    }
    return String.fromCharCodes(out);
  }

  void _handleAdd(BrowserItem item) {
    if (item.id == kWebWasmDspPluginBrowserItem.id ||
        item.moduleType == 'WasmPlugin') {
      final openLoader = widget.onOpenWebWasmPluginLoader;
      if (openLoader != null) {
        openLoader();
      } else {
        unawaited(
          PreferencesModal.show(
            context,
            currentPreferences: widget.controller.preferences,
            onSavePreferences: widget.controller.updatePreferences,
            controller: widget.controller,
            initialTabName: 'audio',
            isWebOverride: widget.isWebPlatform,
          ),
        );
      }
      return;
    }
    if (item.tab == BrowserTab.effects) {
      final targetInst =
          widget.controller.selectedInstrumentId ??
          widget.controller.selectedArrangementTrackId ??
          widget.controller.lens.instruments.firstOrNull?.instrumentId ??
          (widget.controller.arrangementTrackStrips.firstOrNull?.trackId ?? '');
      final tid = widget.controller.resolveTrackIdForDevice(targetInst);
      final existingSlots =
          widget.controller.store.devicesSlice?.trackDevices
              .where((t) => t.trackId == tid)
              .firstOrNull
              ?.devices
              .length ??
          1;
      final rawEffectModule =
          (item.moduleType != null && item.moduleType!.trim().isNotEmpty)
              ? item.moduleType!.trim()
              : item.name.replaceAll(' ', '');
      final insertIntent = StudioIntentInsertDevice(
        trackId: tid,
        deviceType: rawEffectModule,
        slotIndex: existingSlots,
      );
      if (targetInst.isNotEmpty) {
        widget.controller.insertEffect(
          instrumentId: targetInst,
          effectModule: rawEffectModule,
        );
      } else {
        widget.controller.postIntent(insertIntent);
      }
      widget.onIntentDispatched?.call(insertIntent);
    } else if (item.tab == BrowserTab.samples) {
      final addTrackIntent = StudioIntentAddTrack(
        name: item.name,
        trackType: item.trackType,
      );
      widget.onIntentDispatched?.call(addTrackIntent);
      final baseVar = _sanitizeIdent(item.id);
      var candidate = baseVar;
      var suffix = 2;
      while (widget.controller.arrangementTrackStrips.any(
            (s) => s.trackId == candidate || s.name == candidate,
          ) ||
          widget.controller.lens.instruments.any(
            (i) => i.instrumentId == candidate,
          ) ||
          widget.controller.sampleChops.any(
            (c) => c.instrumentId == candidate,
          )) {
        candidate = '${baseVar}_$suffix';
        suffix++;
      }
      final rawPath = (item.samplePath ?? item.name).trim();
      final cleanSample =
          rawPath.startsWith('assets/samples/')
              ? rawPath.substring('assets/samples/'.length)
              : rawPath.startsWith('/samples/')
              ? rawPath.substring('/samples/'.length)
              : rawPath.startsWith('samples/')
              ? rawPath.substring('samples/'.length)
              : rawPath;
      widget.controller.spawnInstrument(
        varName: candidate,
        moduleType: 'Sample("$cleanSample")',
      );
      widget.controller.selectInstrument(candidate);
      widget.controller.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
    } else if (item.tab == BrowserTab.presets) {
      if (item.stdlibKind == StdlibEntryKind.pattern &&
          item.moduleType != null &&
          item.moduleType!.trim().isNotEmpty) {
        final fillName = item.moduleType!.trim();
        final activeDrum = widget.controller.activeDrumPattern;
        final voiceId =
            (activeDrum?.instrumentId.trim().isNotEmpty ?? false)
                ? activeDrum!.instrumentId.trim()
                : 'snare';
        final declared = widget.controller.lens.instruments.any(
          (InstrumentRoutingLens inst) =>
              inst.instrumentId.toLowerCase() == voiceId.toLowerCase(),
        );
        final updated = applyStdlibDrumFillToSource(
          widget.controller.sourceCode,
          voiceId: voiceId,
          fillName: fillName,
          sectionName:
              activeDrum?.sectionName ??
              widget.controller.lens.sections.firstOrNull?.name,
          voiceAlreadyDeclared: declared,
        );
        widget.controller.loadScript(updated);
        widget.controller.selectWorkbenchTab(StudioWorkbenchTab.drumMatrix);
        widget.controller.setHoverInfo('Applied $fillName to $voiceId');
        return;
      }
      if (item.stdlibKind == StdlibEntryKind.fxChain &&
          item.moduleType != null &&
          item.moduleType!.trim().isNotEmpty) {
        final targetInst =
            widget.controller.selectedInstrumentId ??
            widget.controller.selectedArrangementTrackId ??
            widget.controller.lens.instruments.firstOrNull?.instrumentId ??
            (widget.controller.arrangementTrackStrips.firstOrNull?.trackId ??
                '');
        final fxName = item.moduleType!.trim();
        final tid = widget.controller.resolveTrackIdForDevice(targetInst);
        final insertIntent = StudioIntentInsertDevice(
          trackId: tid,
          deviceType: fxName,
          slotIndex: 1,
        );
        if (targetInst.isNotEmpty) {
          widget.controller.insertEffect(
            instrumentId: targetInst,
            effectModule: fxName,
          );
        } else {
          widget.controller.postIntent(insertIntent);
        }
        widget.onIntentDispatched?.call(insertIntent);
        return;
      }
      if (item.stdlibKind == StdlibEntryKind.instrument &&
          item.moduleType != null &&
          item.moduleType!.trim().isNotEmpty) {
        final presetMod = item.moduleType!.trim();
        final baseVar = _sanitizeIdent(presetMod.toLowerCase());
        var candidate = baseVar.isEmpty ? 'synth' : baseVar;
        var suffix = 2;
        while (widget.controller.lens.instruments.any(
              (i) => i.instrumentId.toLowerCase() == candidate.toLowerCase(),
            ) ||
            widget.controller.arrangementTrackStrips.any(
              (s) => s.trackId.toLowerCase() == candidate.toLowerCase(),
            )) {
          candidate = '${baseVar}_$suffix';
          suffix++;
        }
        widget.controller.deviceChain.spawnInstrument(
          varName: candidate,
          moduleType: presetMod,
        );
        widget.onIntentDispatched?.call(
          StudioIntentAddTrack(name: candidate, trackType: presetMod),
        );
        return;
      }
      final addTrackIntent = StudioIntentAddTrack(
        name: item.name,
        trackType: item.moduleType ?? item.trackType,
      );
      widget.onIntentDispatched?.call(addTrackIntent);
      final matchedPreset = widget.controller.allSongsAndPresets
          .firstWhereOrNull(
            (p) =>
                p.id == item.id ||
                p.id == item.moduleType ||
                p.name.toLowerCase() == item.name.toLowerCase(),
          );
      if (matchedPreset != null && matchedPreset.code.trim().isNotEmpty) {
        widget.controller.loadPreset(matchedPreset);
      } else if (item.presetCode != null &&
          item.presetCode!.trim().isNotEmpty) {
        widget.controller.loadNamedPresetScript(
          name: item.name,
          code: item.presetCode!,
          workspaceFiles: item.presetWorkspaceFiles,
        );
      } else {
        widget.controller.postIntent(addTrackIntent);
      }
    } else if (item.stdlibKind == StdlibEntryKind.kit &&
        item.moduleType != null &&
        item.moduleType!.trim().isNotEmpty) {
      final updated = applyStdlibKitToSource(
        widget.controller.sourceCode,
        item.moduleType!.trim(),
      );
      widget.controller.loadScript(updated);
      return;
    } else {
      final drumSpec = BrowserDrumVoiceSpec.matchItem(item);
      var spawnTrackName = item.name;
      if (drumSpec != null) {
        final baseVar = drumSpec.baseTrackIdent;
        var candidate = baseVar;
        var suffix = 2;
        while (widget.controller.lens.instruments.any(
              (i) => i.instrumentId.toLowerCase() == candidate.toLowerCase(),
            ) ||
            widget.controller.arrangementTrackStrips.any(
              (s) =>
                  s.trackId.toLowerCase() == candidate.toLowerCase() ||
                  s.name.toLowerCase() == candidate.toLowerCase(),
            ) ||
            (widget.controller.store.tracksMixerSlice?.tracks.any(
                  (t) => t.name.toLowerCase() == candidate.toLowerCase(),
                ) ??
                false)) {
          candidate = '${baseVar}_$suffix';
          suffix++;
        }
        spawnTrackName = candidate;
      }
      final resolvedTrackType =
          drumSpec?.canonicalModuleName ?? item.moduleType ?? item.trackType;
      final addTrackIntent = StudioIntentAddTrack(
        name: spawnTrackName,
        trackType: resolvedTrackType,
      );
      widget.controller.postIntent(addTrackIntent);
      widget.onIntentDispatched?.call(addTrackIntent);

      // Record new track into TracksMixerSlice after instrument spawn sync
      final currentSlice = widget.controller.store.tracksMixerSlice;
      final currentTracks = currentSlice?.tracks ?? const <TrackMixerEntry>[];
      if (!currentTracks.any((t) => t.name == spawnTrackName)) {
        final nextId =
            currentTracks.isEmpty
                ? 1
                : (currentTracks.map((t) => t.id.value).reduce(max) + 1);
        final newTrack = TrackMixerEntry(
          id: TrackId(nextId),
          name: spawnTrackName,
          trackType: item.trackType,
          volume: const Db(0.0),
          pan: const Pan(0.0),
          muted: false,
          soloed: false,
          armed: false,
          sends: const <Db>[],
          colorHex: '#38BDF8',
        );
        final nextVersion = (currentSlice?.sliceVersion.value ?? 0) + 1;
        widget
            .controller
            .store
            .tracksMixerSliceNotifier
            .value = TracksMixerSlice(
          sliceVersion: SliceVersion(nextVersion),
          tracks: <TrackMixerEntry>[...currentTracks, newTrack],
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final effectiveWidth = _isExpanded ? widget.width.clamp(220.0, 320.0) : 0.0;

    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext ctx, _) {
        final theme = _resolveTheme(ctx);
        return AnimatedContainer(
          key: LeftCollapsibleBrowserKeys.root,
          duration: const Duration(milliseconds: 150),
          curve: Curves.easeInOut,
          width: effectiveWidth,
          clipBehavior: Clip.hardEdge,
          decoration: BoxDecoration(
            color: theme.background,
            border: Border(
              right: BorderSide(
                color: theme.divider,
                width: AppConstants.dividerThickness,
              ),
            ),
          ),
          child:
              effectiveWidth == 0.0
                  ? const SizedBox.shrink()
                  : _buildContent(ctx),
        );
      },
    );
  }

  static String _cleanModuleDescription(String raw, String fallbackCategory) {
    if (raw.trim().isEmpty) return '$fallbackCategory DSP Module';
    for (final line in raw.split('\n')) {
      final trimmed = line.trim();
      if (trimmed.isEmpty ||
          trimmed.startsWith('#') ||
          trimmed.startsWith('```')) {
        continue;
      }
      final cleaned = trimmed.replaceAll('**', '').replaceAll('`', '').trim();
      if (cleaned.isNotEmpty) return cleaned;
    }
    return '$fallbackCategory DSP Module';
  }

  List<BrowserItem> _buildDynamicCatalog() {
    final isWeb = widget.isWebPlatform;
    final platformCatalog = browserCatalogForPlatform(isWebPlatform: isWeb);
    final result = <BrowserItem>[
      for (final item in platformCatalog)
        BrowserItem(
          id: item.id,
          name:
              (item.tab == BrowserTab.instruments ||
                      item.tab == BrowserTab.effects)
                  ? LeftCollapsibleBrowser.formatModuleDisplayName(item.name)
                  : item.name,
          tab: item.tab,
          category: item.category,
          description: item.description,
          moduleType: item.moduleType,
          trackType: item.trackType,
          previewNote: item.previewNote,
          samplePath: item.samplePath,
          presetCode: item.presetCode,
          tags: item.tags,
        ),
    ];
    if (isWeb) {
      for (final plugin
          in widget.controller.preferences.audio.loadedWasmPlugins) {
        result.add(
          BrowserItem(
            id: 'wasm_user_${_sanitizeIdent(plugin.id)}',
            name: plugin.name,
            tab: BrowserTab.effects,
            category: 'Color',
            description: 'Custom WebAssembly AudioWorklet DSP plug-in',
            moduleType: 'WasmPlugin',
            trackType: 'fx',
            tags: const <String>['wasm', 'plugin', 'custom', 'dsp'],
          ),
        );
      }
    }
    final seenNames = <String>{
      for (final item in platformCatalog) item.name.toLowerCase(),
      for (final item in platformCatalog)
        LeftCollapsibleBrowser.formatModuleDisplayName(item.name).toLowerCase(),
      for (final item in platformCatalog)
        if (item.moduleType != null) item.moduleType!.toLowerCase(),
      for (final item in platformCatalog)
        if (item.samplePath != null) item.samplePath!.toLowerCase(),
    };

    for (final mod in widget.controller.moduleCatalog) {
      if (isWeb && isNativeOnlyPluginModuleName(mod.canonicalName)) {
        continue;
      }
      final lowerName = mod.canonicalName.toLowerCase();
      final displayName = LeftCollapsibleBrowser.formatModuleDisplayName(
        mod.canonicalName,
      );
      if (seenNames.contains(lowerName) ||
          seenNames.contains(displayName.toLowerCase())) {
        continue;
      }
      seenNames.add(lowerName);
      seenNames.add(displayName.toLowerCase());
      final lowerCat = mod.category.toLowerCase();
      if (lowerCat == 'utility' || lowerCat == 'modulator') continue;
      final sanitizedName = _sanitizeIdent(lowerName);
      final compactName = sanitizedName.replaceAll('_', '');
      if (_kNonBrowserModules.contains(lowerName) ||
          _kNonBrowserModules.contains(sanitizedName) ||
          _kNonBrowserModules.contains(compactName)) {
        continue;
      }
      final isNoiseGate = lowerName == 'noisegate' || lowerName == 'noise_gate';
      final isDrumMod =
          mod.category == 'Drum' ||
          lowerName.contains('drum') ||
          lowerName.contains('kick') ||
          lowerName.contains('snare') ||
          lowerName.contains('hat') ||
          lowerName.contains('clap') ||
          lowerName.contains('perc');
      final isInst = !isNoiseGate && (mod.category == 'Synth' || isDrumMod);
      final tab = isInst ? BrowserTab.instruments : BrowserTab.effects;
      final String subCat;
      if (isInst) {
        if (isDrumMod) {
          subCat = 'Drums';
        } else if (lowerName.contains('sub') || lowerName.contains('bass')) {
          subCat = 'Bass';
        } else {
          subCat = 'Synths';
        }
      } else {
        if (mod.category == 'Filter') {
          subCat = 'EQ';
        } else if (mod.category == 'Dynamics' ||
            mod.category == 'Mastering' ||
            isNoiseGate) {
          subCat = 'Dynamics';
        } else if (lowerName.contains('reverb') ||
            lowerName.contains('delay') ||
            lowerName.contains('shimmer') ||
            lowerName.contains('spring')) {
          subCat = 'Space';
        } else {
          subCat = 'Color';
        }
      }
      result.add(
        BrowserItem(
          id: 'mod_$lowerName',
          name: displayName,
          tab: tab,
          category: subCat,
          description: _cleanModuleDescription(mod.description, mod.category),
          moduleType: mod.canonicalName,
          trackType:
              mod.category == 'Drum' ? 'drum' : (isInst ? 'synth' : 'fx'),
          tags: <String>[mod.canonicalName.toLowerCase(), ...mod.aliases],
        ),
      );
    }

    for (final sample in widget.controller.allAvailableSamples) {
      final lowerSample = sample.fileName.toLowerCase();
      final lowerTitle = sample.title.toLowerCase();
      if (seenNames.contains(lowerSample) || seenNames.contains(lowerTitle)) {
        continue;
      }
      seenNames.add(lowerSample);
      seenNames.add(lowerTitle);
      final subCat =
          sample.category == 'Uploaded'
              ? 'Uploaded'
              : (lowerSample.contains('break') ||
                  lowerSample.contains('amen') ||
                  sample.category == 'Breaks')
              ? 'Breaks'
              : (lowerSample.contains('kick') ||
                      lowerSample.contains('snare') ||
                      lowerSample.contains('hat') ||
                      lowerSample.contains('drum')
                  ? 'Drums'
                  : (lowerSample.contains('vox') ||
                          lowerSample.contains('vocal') ||
                          sample.category == 'Vocals'
                      ? 'Vocals'
                      : (lowerSample.contains('bass') ||
                              lowerSample.contains('808') ||
                              sample.category == 'Bass'
                          ? 'Bass'
                          : 'FX')));
      final entry = BrowserItem(
        id: 'sample_${_sanitizeIdent(lowerSample)}',
        name: sample.title,
        tab: BrowserTab.samples,
        category: subCat,
        description:
            sample.description.isNotEmpty
                ? sample.description
                : 'Audio sample (${sample.nativeBpm.toStringAsFixed(0)} BPM)',
        moduleType: 'Sampler',
        trackType: 'sampler',
        samplePath: sample.fileName,
        tags: <String>[
          subCat.toLowerCase(),
          sample.fileName.toLowerCase(),
          'sample',
          'chop',
          if (subCat == 'Uploaded') 'uploaded',
        ],
      );
      if (subCat == 'Uploaded') {
        result.insert(0, entry);
      } else {
        result.add(entry);
      }
    }

    for (final preset in widget.controller.allSongsAndPresets) {
      final lowerPreset = preset.name.toLowerCase();
      if (seenNames.contains(lowerPreset)) continue;
      seenNames.add(lowerPreset);
      final browserCat = switch (preset.sourceKind) {
        TonaPresetSourceKind.userSaved => 'Saved',
        TonaPresetSourceKind.starter => 'Templates',
        TonaPresetSourceKind.visual => 'Visuals',
        TonaPresetSourceKind.example ||
        TonaPresetSourceKind.suite => 'Examples',
      };
      result.add(
        BrowserItem(
          id: preset.id.isNotEmpty ? preset.id : 'preset_$lowerPreset',
          name: preset.name,
          tab: BrowserTab.presets,
          category: browserCat,
          description:
              '${preset.genre} • ${preset.bpm.toStringAsFixed(0)} BPM — ${preset.description}',
          moduleType: preset.id,
          trackType: 'synth',
          presetCode: preset.code,
          presetWorkspaceFiles:
              preset.workspaceFiles.isEmpty ? null : preset.workspaceFiles,
          tags: <String>[
            preset.genre.toLowerCase(),
            browserCat.toLowerCase(),
            'preset',
            'template',
            if (preset.relPath.isNotEmpty) preset.relPath.toLowerCase(),
          ],
        ),
      );
    }

    for (final stdlibEntry in widget.controller.stdlibCatalog) {
      if (stdlibEntry.kind != StdlibEntryKind.instrument &&
          stdlibEntry.kind != StdlibEntryKind.fxChain &&
          stdlibEntry.kind != StdlibEntryKind.kit &&
          stdlibEntry.kind != StdlibEntryKind.pattern) {
        continue;
      }
      final displayName = LeftCollapsibleBrowser.formatModuleDisplayName(
        stdlibEntry.name,
      );
      final lowerStd = stdlibEntry.name.toLowerCase();
      if (seenNames.contains(lowerStd) ||
          seenNames.contains(displayName.toLowerCase())) {
        continue;
      }
      seenNames.add(lowerStd);
      seenNames.add(displayName.toLowerCase());
      final isFx = stdlibEntry.kind == StdlibEntryKind.fxChain;
      final isKit = stdlibEntry.kind == StdlibEntryKind.kit;
      final isPattern = stdlibEntry.kind == StdlibEntryKind.pattern;
      final instCat =
          isKit
              ? InstrumentLibraryCategory.kits.label
              : InstrumentLibraryCategory.fromStdlibTopic(
                stdlibEntry.topic,
              ).label;
      result.add(
        BrowserItem(
          id: 'stdlib_${_sanitizeIdent(lowerStd)}',
          name: displayName,
          tab:
              (isFx || isPattern) ? BrowserTab.presets : BrowserTab.instruments,
          category:
              isFx
                  ? 'FX Presets'
                  : (isPattern ? BrowserCategories.patternsAndFills : instCat),
          description:
              stdlibEntry.summary.isNotEmpty
                  ? stdlibEntry.summary
                  : (isKit
                      ? 'Standard library kit (kit: #${stdlibEntry.name})'
                      : (isPattern
                          ? 'Standard library drum fill (${stdlibEntry.name})'
                          : 'Standard library ${stdlibEntry.topic} preset')),
          moduleType: stdlibEntry.name,
          trackType:
              isFx ? 'fx' : (isKit ? 'kit' : (isPattern ? 'pattern' : 'synth')),
          stdlibKind: stdlibEntry.kind,
          tags: <String>[
            'stdlib',
            stdlibEntry.group,
            stdlibEntry.topic,
            lowerStd,
            if (isKit) 'kit',
            if (isPattern) ...<String>['pattern', 'fill', 'drums'],
            ...stdlibEntry.aliases.map((a) => a.toLowerCase()),
          ],
        ),
      );
    }

    return result;
  }

  Widget _buildContent(BuildContext context) {
    final categories = BrowserCategories.forTab(_activeTab);
    final allCatalog = _buildDynamicCatalog();
    final items = allCatalog
        .where((item) {
          final matchesTab = item.tab == _activeTab;
          final matchesCat =
              _selectedCategory == 'All' || item.category == _selectedCategory;
          final matchesQuery = item.matchesQuery(_searchQuery);
          return matchesTab && matchesCat && matchesQuery;
        })
        .toList(growable: false);

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _buildHeader(context),
        _buildTabsBar(context),
        _buildSearchBar(context),
        _buildCategoryPills(context, categories),
        if (_activeTab == BrowserTab.samples) _buildImportSampleBanner(context),
        Divider(
          height: 0.8,
          thickness: 0.8,
          color: _resolveTheme(context).divider,
        ),
        Expanded(child: _buildItemList(context, items)),
      ],
    );
  }

  Widget _buildImportSampleBanner(BuildContext context) {
    final theme = _resolveTheme(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(8.0, 2.0, 8.0, 5.0),
      child: Align(
        alignment: Alignment.centerLeft,
        child: InkWell(
          key: LeftCollapsibleBrowserKeys.importSampleButton,
          onTap: () async {
            final imported = await widget.controller.importMultipleAudioStems();
            if (imported.isNotEmpty && mounted) {
              setState(() => _selectedCategory = 'All');
              widget.controller.selectWorkbenchTab(
                StudioWorkbenchTab.samplerChops,
              );
            }
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            key: const Key('browser_import_sample_badge'),
            height: 26.0,
            padding: const EdgeInsets.symmetric(horizontal: 9.0),
            decoration: BoxDecoration(
              color: theme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.folderPresets,
                    size: 12.5,
                    color: theme.secondaryText,
                  ),
                  const SizedBox(width: 6.0),
                  Flexible(
                    child: Text(
                      '+ Import Audio Sample',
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
                        color: theme.primaryText,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildHeader(BuildContext context) {
    final theme = _resolveTheme(context);
    return Container(
      height: 32.0,
      padding: const EdgeInsets.symmetric(horizontal: 10.0),
      color: theme.surface,
      child: Row(
        children: <Widget>[
          Expanded(
            child: Align(
              alignment: Alignment.centerLeft,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onDoubleTap: () {
                  _searchController.clear();
                  setState(() {
                    _searchQuery = '';
                    _selectedCategory = 'All';
                  });
                },
                child: Container(
                  key: const Key('browser_header_title_badge'),
                  height: 22.0,
                  padding: const EdgeInsets.symmetric(horizontal: 6.5),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.sidebarLeft,
                          key: LeftCollapsibleBrowserKeys.headerTitle,
                          size: 13.0,
                          color: theme.secondaryText,
                        ),
                        const SizedBox(width: 5.0),
                        Flexible(
                          child: Text(
                            'Browser · ${_activeTab.label}',
                            key: const Key('browser_active_tab_title_label'),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 10.5,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: theme.primaryText,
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
          const SizedBox(width: 6.0),
          Tooltip(
            message:
                'Collapse Browser (${KeymapController.formatDisplayChord('Meta+KeyB')})',
            child: TonaZeroLatencyTap.ink(
              gestureKey: LeftCollapsibleBrowserKeys.toggleCollapseButton,
              onTap: toggleCollapse,
              onDoubleTap: () {
                _searchController.clear();
                setState(() {
                  _activeTab = BrowserTab.instruments;
                  _selectedCategory = 'All';
                  _searchQuery = '';
                  _isExpanded = true;
                });
              },
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                width: 22.0,
                height: 22.0,
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: TonaSvgIcon(
                  TonaIcon.chevronLeft,
                  size: 13.0,
                  color: theme.secondaryText,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
