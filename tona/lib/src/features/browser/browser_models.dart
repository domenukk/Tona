import 'package:flutter/foundation.dart';

import '../../core/models/studio_models.dart' show StdlibEntryKind;
import '../../core/protocol/studio_protocol.g.dart';

part 'browser_preset_catalog_part.dart';

/// Active tab within the Left Collapsible Browser.
enum BrowserTab {
  instruments('Instruments'),
  effects('Effects'),
  samples('Samples'),
  presets('Presets / Templates');

  const BrowserTab(this.label);
  final String label;
}

/// Catalog entry in the studio library.
@immutable
class BrowserItem {
  const BrowserItem({
    required this.id,
    required this.name,
    required this.tab,
    required this.category,
    required this.description,
    this.moduleType,
    required this.trackType,
    this.previewNote,
    this.samplePath,
    this.presetCode,
    this.presetWorkspaceFiles,
    this.stdlibKind,
    this.tags = const <String>[],
  });

  final String id;
  final String name;
  final BrowserTab tab;
  final String category;
  final String description;
  final String? moduleType;
  final String trackType;
  final String? previewNote;
  final String? samplePath;
  final String? presetCode;
  final Map<String, String>? presetWorkspaceFiles;
  final StdlibEntryKind? stdlibKind;
  final List<String> tags;

  /// Canonical relative built-in sample path (`amen.wav`, never double-prefixed).
  String? get normalizedSamplePath {
    final raw = samplePath;
    if (raw == null || raw.trim().isEmpty) return null;
    return normalizeBuiltinSamplePath(raw);
  }

  /// Canonical web HTTP fetch URL (`/samples/amen.wav`) with zero `/samples/assets/samples/` prefixing.
  String? get webSampleUrl {
    final raw = samplePath;
    if (raw == null || raw.trim().isEmpty) return null;
    return resolveBuiltinSampleWebUrl(raw);
  }

  bool matchesQuery(String query) {
    final q = query.trim().toLowerCase();
    if (q.isEmpty) return true;
    if (name.toLowerCase().contains(q)) return true;
    if (description.toLowerCase().contains(q)) return true;
    if (category.toLowerCase().contains(q)) return true;
    if (moduleType != null && moduleType!.toLowerCase().contains(q)) {
      return true;
    }
    return tags.any((tag) => tag.toLowerCase().contains(q));
  }

  @override
  bool operator ==(Object other) =>
      identical(this, other) ||
      other is BrowserItem &&
          other.id == id &&
          other.name == name &&
          other.tab == tab &&
          other.category == category;

  @override
  int get hashCode => Object.hash(id, name, tab, category);
}

/// Canonical widget test keys for the Left Collapsible Browser.
abstract final class LeftCollapsibleBrowserKeys {
  static const Key root = Key('left_collapsible_browser_root');
  static const Key headerTitle = Key('browser_header_title');
  static const Key toggleCollapseButton = Key('browser_toggle_collapse_button');
  static const Key collapsedOpenButton = Key('browser_collapsed_open_button');
  static const Key tabInstruments = Key('browser_tab_instruments');
  static const Key tabEffects = Key('browser_tab_effects');
  static const Key tabSamples = Key('browser_tab_samples');
  static const Key tabPresets = Key('browser_tab_presets');
  static const Key searchField = Key('browser_search_field');
  static const Key importSampleButton = Key('browser_import_sample_button');
}

/// Canonical redundant path prefixes stripped when resolving built-in sample assets (`M40.3`).
const List<String> kBuiltinSamplePathPrefixes = <String>[
  '/samples/assets/samples/',
  'samples/assets/samples/',
  '/assets/samples/',
  'assets/samples/',
  '/assets/audio/',
  'assets/audio/',
  '/samples/',
  'samples/',
  './',
];

/// Path prefixes reserved for locally recorded, bounced, comped, frozen, or CAS audio blobs.
const List<String> kLocalCasOrRecordedPrefixes = <String>[
  '.tona/samples/',
  '/.tona/samples/',
  'audio/rec/',
  '/audio/rec/',
  'audio/bounce/',
  '/audio/bounce/',
  'audio/freeze/',
  '/audio/freeze/',
  'audio/consolidate/',
  '/audio/consolidate/',
  'audio/consolidated/',
  '/audio/consolidated/',
  'audio/comp/',
  '/audio/comp/',
  'audio/silence_clip.wav',
  '/audio/silence_clip.wav',
  'cas://',
  'sha256:',
  'uploaded/',
];

/// Canonicalizes a track identifier into a lowercase alphanumeric/underscore comp stem key (`M40.3`).
String sanitizeCompTrackIdent(String raw) {
  final buf = StringBuffer();
  for (int i = 0; i < raw.length; i++) {
    final c = raw.codeUnitAt(i);
    final isAlnum =
        (c >= 0x30 && c <= 0x39) ||
        (c >= 0x41 && c <= 0x5A) ||
        (c >= 0x61 && c <= 0x7A) ||
        c == 0x5F;
    if (isAlnum) {
      buf.writeCharCode(c >= 0x41 && c <= 0x5A ? c + 32 : c);
    } else if (c == 0x2D || c == 0x20) {
      buf.write('_');
    }
  }
  final out = buf.toString();
  return out.isEmpty ? 'rec' : out;
}

/// Returns `true` when [rawPath] refers to a locally generated or CAS-stored audio asset
/// that must hydrate from the local WASM/OPFS/CAS pyramid rather than a static `/samples/` GET.
bool isLocalCasOrRecordedSamplePath(String rawPath) {
  var clean = rawPath.trim().toLowerCase().replaceAll('\\', '/');
  while (clean.startsWith('./')) {
    clean = clean.substring(2);
  }
  if (clean.isEmpty) return false;
  for (final prefix in kLocalCasOrRecordedPrefixes) {
    if (clean.startsWith(prefix)) return true;
  }
  return clean.contains('/api/tona/blobs/') ||
      clean.contains('/api/vibe/blobs/');
}

/// Normalizes a built-in sample path by idempotently stripping repeated `samples/` and
/// `assets/samples/` prefixes (e.g. `assets/samples/amen.wav` -> `amen.wav`).
String normalizeBuiltinSamplePath(String rawPath) {
  var value = rawPath.trim().replaceAll('"', '').replaceAll('\\', '/');
  if (value.isEmpty) return '';
  if (isLocalCasOrRecordedSamplePath(value)) {
    return value.startsWith('/') ? value.substring(1) : value;
  }
  var changed = true;
  while (changed) {
    changed = false;
    final lower = value.toLowerCase();
    for (final prefix in kBuiltinSamplePathPrefixes) {
      if (lower.startsWith(prefix)) {
        value = value.substring(prefix.length);
        changed = true;
        break;
      }
    }
    if (!changed && value.startsWith('/')) {
      value = value.substring(1);
      changed = true;
    }
  }
  return value;
}

/// Supported audio file extensions for static built-in web sample resolution (`M40.8c`).
const List<String> kSupportedBuiltinSampleAudioExtensions = <String>[
  '.wav',
  '.flac',
  '.ogg',
  '.mp3',
  '.aiff',
  '.aif',
  '.m4a',
];

/// Returns `true` when [path] ends with a supported audio file extension (case-insensitive).
bool hasSupportedAudioFileExtension(String path) {
  final clean = path.trim();
  if (clean.isEmpty) return false;
  final qIdx = clean.indexOf('?');
  final withoutQuery = qIdx >= 0 ? clean.substring(0, qIdx) : clean;
  final hIdx = withoutQuery.indexOf('#');
  final core =
      (hIdx >= 0 ? withoutQuery.substring(0, hIdx) : withoutQuery)
          .toLowerCase();
  for (final ext in kSupportedBuiltinSampleAudioExtensions) {
    if (core.length > ext.length && core.endsWith(ext)) {
      return true;
    }
  }
  return false;
}

/// Path prefix of `tona-server` API routes, which always stay origin-absolute.
const String kServerApiPathPrefix = '/api/';

/// Resolves a static asset URL against the hosting document, so root-style paths such as
/// `/samples/amen.wav` also load when the app is served from a sub-path (a static project page).
Uri resolveStaticAssetUri(String url, {Uri? baseUri}) {
  final base = baseUri ?? Uri.base;
  final isRootStylePath =
      url.startsWith('/') &&
      !url.startsWith('//') &&
      !url.startsWith(kServerApiPathPrefix);
  return base.resolve(isRootStylePath ? url.substring(1) : url);
}

/// Resolves the canonical web server URL for a built-in sample asset (e.g. `/samples/amen.wav`),
/// eliminating double `/samples/assets/samples/` and bare-token (`/samples/take1`) 404 requests (`M40.3`, `M40.8c`).
String resolveBuiltinSampleWebUrl(String rawPath) {
  final trimmed = rawPath.trim().replaceAll('"', '').replaceAll('\\', '/');
  if (trimmed.isEmpty) return '';
  final lower = trimmed.toLowerCase();
  if (lower.startsWith('http://') ||
      lower.startsWith('https://') ||
      lower.startsWith('blob:') ||
      lower.startsWith('data:') ||
      lower.startsWith('/api/tona/blobs/') ||
      lower.startsWith('/api/vibe/blobs/')) {
    return trimmed;
  }
  if (isLocalCasOrRecordedSamplePath(trimmed)) {
    return trimmed.startsWith('/') ? trimmed : '/$trimmed';
  }
  final normalized = normalizeBuiltinSamplePath(trimmed);
  if (normalized.isEmpty || !hasSupportedAudioFileExtension(normalized)) {
    return '';
  }
  return '/samples/$normalized';
}

/// Category sets per browser tab.
abstract final class BrowserCategories {
  static const List<String> instruments = <String>[
    'All',
    'Synths',
    'Bass',
    'Keys',
    'Leads',
    'Pads',
    'Plucks',
    'Guitars',
    'Strings',
    'Brass & Winds',
    'Mallets',
    'Drums',
    'Kits',
  ];

  static const List<String> effects = <String>[
    'All',
    'EQ',
    'Dynamics',
    'Space',
    'Color',
  ];

  static const List<String> samples = <String>[
    'All',
    'Uploaded',
    'Breaks',
    'Drums',
    'Bass',
    'Vocals',
    'FX',
  ];

  static const String patternsAndFills = 'Patterns & Fills';

  static const List<String> presets = <String>[
    'All',
    'Saved',
    'Templates',
    'Examples',
    'Visuals',
    'Synth Presets',
    'FX Presets',
    'Drum Kits',
    patternsAndFills,
  ];

  static List<String> forTab(BrowserTab tab) {
    return switch (tab) {
      BrowserTab.instruments => instruments,
      BrowserTab.effects => effects,
      BrowserTab.samples => samples,
      BrowserTab.presets => presets,
    };
  }
}

/// Native desktop plug-in host module names excluded from the Web browser catalog (`M40.6`).
const Set<String> kNativeOnlyPluginModules = <String>{
  'clap',
  'clapplugin',
  'clap_plugin',
  'clapinstrument',
  'clap_instrument',
  'vst',
  'vst3',
  'vst3plugin',
  'vst3_plugin',
  'vst3instrument',
  'vst3_instrument',
  'sandboxedvst3',
  'sandboxed_vst3',
  'lv2',
  'lv2plugin',
  'lv2_plugin',
  'audiounit',
  'audio_unit',
};

/// Returns `true` when [rawModuleOrId] identifies a desktop-only native plug-in format.
bool isNativeOnlyPluginModuleName(String rawModuleOrId) {
  final trimmed = rawModuleOrId.trim().toLowerCase();
  if (trimmed.isEmpty) return false;
  if (kNativeOnlyPluginModules.contains(trimmed)) return true;
  final compact = trimmed
      .replaceAll(' ', '')
      .replaceAll('_', '')
      .replaceAll('-', '');
  return kNativeOnlyPluginModules.contains(compact) ||
      compact == 'tonarackclap' ||
      compact == 'tonarackvst3' ||
      compact == 'vst3plugin' ||
      compact == 'clapplugin';
}

/// Canonical Tonalang `Drum(#...)` voice mapping for Left Browser drum items (`M41.10b`).
enum BrowserDrumVoiceSpec {
  kick('#kick', 'kick', 'C1', 'KickSynth'),
  snare('#snare', 'snare', 'D1', 'SnareSynth'),
  clap('#clap', 'clap', 'Eb1', 'ClapSynth'),
  hatClosed('#hat_closed', 'hat', 'F#1', 'HiHatSynth'),
  hatOpen('#hat_open', 'open_hat', 'Bb1', 'OpenHatSynth'),
  tom('#tom', 'tom', 'A1', 'TomSynth'),
  rim('#rim', 'rim', 'C#1', 'RimSynth'),
  cowbell('#cowbell', 'cowbell', 'G#2', 'CowbellSynth'),
  cymbal('#cymbal', 'cymbal', 'D#2', 'CymbalSynth');

  const BrowserDrumVoiceSpec(
    this.tag,
    this.baseTrackIdent,
    this.defaultNote,
    this.canonicalModuleName,
  );

  final String tag;
  final String baseTrackIdent;
  final String defaultNote;
  final String canonicalModuleName;

  /// Resolves the drum voice specification for [item], or `null` for non-drum or `DrumRack` items.
  static BrowserDrumVoiceSpec? matchItem(BrowserItem item) {
    if (item.tab != BrowserTab.instruments) return null;
    final rawMod = (item.moduleType ?? '').trim();
    final rawModLow = rawMod.toLowerCase();
    final idLow = item.id.trim().toLowerCase();
    if (rawModLow == 'drumrack' ||
        rawModLow == 'drum_rack' ||
        idLow.contains('drumrack') ||
        idLow.contains('drum_sub_core') ||
        idLow.contains('studio_drum_kit')) {
      return null;
    }
    if (isNativeOnlyPluginModuleName(item.id) ||
        isNativeOnlyPluginModuleName(rawMod)) {
      return null;
    }
    final probe = '$rawModLow $idLow ${item.name.toLowerCase()}';
    final isDrumItem =
        item.category.toLowerCase() == 'drums' ||
        item.trackType.toLowerCase() == 'drums' ||
        rawModLow.contains('drum') ||
        rawModLow.endsWith('synth') &&
            (probe.contains('kick') ||
                probe.contains('snare') ||
                probe.contains('clap') ||
                probe.contains('hat') ||
                probe.contains('tom') ||
                probe.contains('rim') ||
                probe.contains('cowbell') ||
                probe.contains('cymbal') ||
                probe.contains('ride') ||
                probe.contains('crash'));
    if (!isDrumItem) return null;
    if (probe.contains('clap')) return BrowserDrumVoiceSpec.clap;
    if (probe.contains('open') &&
        (probe.contains('hat') || probe.contains('hh'))) {
      return BrowserDrumVoiceSpec.hatOpen;
    }
    if (probe.contains('hat') ||
        probe.contains('hi-hat') ||
        probe.contains('hh')) {
      return BrowserDrumVoiceSpec.hatClosed;
    }
    if (probe.contains('snare')) {
      return BrowserDrumVoiceSpec.snare;
    }
    if (probe.contains('cowbell')) return BrowserDrumVoiceSpec.cowbell;
    if (probe.contains('rim')) return BrowserDrumVoiceSpec.rim;
    if (probe.contains('cymbal') ||
        probe.contains('ride') ||
        probe.contains('crash')) {
      return BrowserDrumVoiceSpec.cymbal;
    }
    if (probe.contains('tom') || probe.contains('perc')) {
      return BrowserDrumVoiceSpec.tom;
    }
    return BrowserDrumVoiceSpec.kick;
  }
}

/// Resolves a distinct DSP preview slug for [item] when auditioned from the Left Browser (`M41.10b`).
String resolveBrowserPreviewInstrumentSlug(BrowserItem item) {
  final idLower = item.id.trim().toLowerCase();
  if (idLower == 'acid_bass' ||
      idLower == 'sub_bass' ||
      idLower == 'tine_piano' ||
      idLower == 'studio_drum_kit' ||
      idLower == 'drum_sub_core' ||
      idLower == 'grand_piano' ||
      idLower == 'clavinet') {
    return idLower;
  }
  final drumSpec = BrowserDrumVoiceSpec.matchItem(item);
  if (drumSpec != null) {
    return switch (drumSpec) {
      BrowserDrumVoiceSpec.kick => 'kicksynth',
      BrowserDrumVoiceSpec.snare => 'snaresynth',
      BrowserDrumVoiceSpec.clap => 'clapsynth',
      BrowserDrumVoiceSpec.hatClosed => 'hihatsynth',
      BrowserDrumVoiceSpec.hatOpen => 'openhatsynth',
      BrowserDrumVoiceSpec.tom => 'tomsynth',
      BrowserDrumVoiceSpec.rim => 'rimsynth',
      BrowserDrumVoiceSpec.cowbell => 'cowbellsynth',
      BrowserDrumVoiceSpec.cymbal => 'cymbalsynth',
    };
  }
  final rawMod = (item.moduleType ?? '').trim().toLowerCase();
  return rawMod.isNotEmpty ? rawMod : idLower;
}

/// Zero-allocation browser WebAssembly custom DSP plug-in catalog item surfaced on Web (`M40.6`).
const BrowserItem kWebWasmDspPluginBrowserItem = BrowserItem(
  id: 'wasm_dsp_plugin',
  name: 'WASM Audio Plug-In',
  tab: BrowserTab.effects,
  category: 'Color',
  description:
      'Zero-allocation WebAssembly custom audio DSP processor hosted inside AudioWorklet',
  moduleType: 'WasmPlugin',
  trackType: 'fx',
  tags: <String>['wasm', 'webassembly', 'dsp', 'plugin', 'worklet', 'fx'],
);

/// Returns the built-in studio catalog filtered cleanly for Web vs. native Desktop platforms.
List<BrowserItem> browserCatalogForPlatform({bool isWebPlatform = kIsWeb}) {
  if (!isWebPlatform) {
    return defaultBrowserCatalog;
  }
  return <BrowserItem>[
    for (final item in defaultBrowserCatalog)
      if (item.id == StudioEmbeddedPluginKeys.tonaRackBrowserItemId ||
          (!isNativeOnlyPluginModuleName(item.id) &&
              !isNativeOnlyPluginModuleName(item.moduleType ?? '')))
        item,
    kWebWasmDspPluginBrowserItem,
  ];
}

/// Built-in studio catalog for Instruments, Effects, Samples, and Presets.
const List<BrowserItem> defaultBrowserCatalog = <BrowserItem>[
  // --- Instruments ---
  BrowserItem(
    id: 'tine_piano',
    name: 'Tine Piano',
    tab: BrowserTab.instruments,
    category: 'Keys',
    description:
        'Classic electric piano with warm tine character and dynamic bell attack',
    moduleType: 'TinePiano',
    trackType: 'synth',
    previewNote: 'E3',
    tags: <String>[
      'tine piano',
      'keys',
      'electric piano',
      'keyboard',
      'vintage',
      'tine',
      'bell',
    ],
  ),
  BrowserItem(
    id: 'polysynth',
    name: 'PolySynth',
    tab: BrowserTab.instruments,
    category: 'Synths',
    description:
        'Subtractive polyphonic synthesizer with zero-delay filter and ADSR',
    moduleType: 'PolySynth',
    trackType: 'synth',
    previewNote: 'C4',
    tags: <String>['synth', 'polysynth', 'analog', 'pad', 'lead', 'saw'],
  ),
  BrowserItem(
    id: 'wavetable_synth',
    name: 'WavetableSynth',
    tab: BrowserTab.instruments,
    category: 'Synths',
    description:
        'Dual wavetable oscillator with continuous morphing and unison spread',
    moduleType: 'WavetableSynth',
    trackType: 'synth',
    previewNote: 'C3',
    tags: <String>['synth', 'wavetable', 'modern', 'bass', 'lead'],
  ),
  BrowserItem(
    id: StudioEmbeddedPluginKeys.tonaRackBrowserItemId,
    name: 'TonaRack Modular',
    tab: BrowserTab.instruments,
    category: 'Synths',
    description:
        'Live TonaRack modular synthesizer plugin (Web WASM & Desktop CLAP/VST3)',
    moduleType: 'Clap',
    trackType: 'clap',
    previewNote: 'C4',
    tags: <String>[
      StudioEmbeddedPluginKeys.tonaRackToken,
      'modular',
      'rack',
      'plugin',
      'clap',
      'vst',
      'synth',
      'wasm',
    ],
  ),
  if (!kIsWeb)
    BrowserItem(
      id: 'tonarack_clap',
      name: 'CLAP Instrument',
      tab: BrowserTab.instruments,
      category: 'Synths',
      description: 'External CLAP instrument host',
      moduleType: 'Clap',
      trackType: 'clap',
      previewNote: 'C4',
      tags: <String>['clap', 'plugin', 'vst', 'synth', 'instrument', 'host'],
    ),
  if (!kIsWeb)
    BrowserItem(
      id: 'tonarack_vst3',
      name: 'VST3 Instrument',
      tab: BrowserTab.instruments,
      category: 'Synths',
      description: 'External VST3 instrument host',
      moduleType: 'Vst3',
      trackType: 'vst3',
      previewNote: 'C4',
      tags: <String>['vst3', 'vst', 'plugin', 'synth', 'instrument', 'host'],
    ),
  BrowserItem(
    id: 'drum_sub_core',
    name: 'Sub Drum Core',
    tab: BrowserTab.instruments,
    category: 'Drums',
    description:
        'Analog sub-drum machine voice with tunable kick, snare, and hats',
    moduleType: 'DrumRack',
    trackType: 'drums',
    previewNote: 'C1',
    tags: <String>['drums', 'sub', 'kick', 'snare', 'percussion', 'analog'],
  ),
  BrowserItem(
    id: 'studio_drum_kit',
    name: 'Studio Drum Kit',
    tab: BrowserTab.instruments,
    category: 'Drums',
    description:
        'Multi-velocity acoustic drum kit with overheads and room mics',
    moduleType: 'DrumRack',
    trackType: 'drums',
    previewNote: 'D1',
    tags: <String>['drums', 'acoustic', 'kit', 'snare', 'cymbals'],
  ),
  BrowserItem(
    id: 'grand_piano',
    name: 'Grand Piano',
    tab: BrowserTab.instruments,
    category: 'Keys',
    description:
        'Concert grand piano with multi-dynamic velocity layers and pedal resonances',
    moduleType: 'GrandPiano',
    trackType: 'synth',
    previewNote: 'C4',
    tags: <String>['keys', 'piano', 'acoustic', 'grand', 'keyboard'],
  ),
  BrowserItem(
    id: 'clavinet',
    name: 'Clavinet',
    tab: BrowserTab.instruments,
    category: 'Keys',
    description:
        'Funky percussive keyed instrument with pickup selector and mute bar',
    moduleType: 'Clavinet',
    trackType: 'synth',
    previewNote: 'C3',
    tags: <String>['keys', 'clavinet', 'funk', 'vintage', 'percussive'],
  ),
  BrowserItem(
    id: 'acid_bass',
    name: 'Acid Bass',
    tab: BrowserTab.instruments,
    category: 'Bass',
    description:
        'Resonant acid bass synthesizer with accent and slide generator',
    moduleType: 'PolySynth',
    trackType: 'bass',
    previewNote: 'C2',
    tags: <String>['bass', 'acid', 'squelch', 'resonant', 'slide'],
  ),
  BrowserItem(
    id: 'sub_bass',
    name: 'Sub Bass',
    tab: BrowserTab.instruments,
    category: 'Bass',
    description:
        'Deep sine/triangle fundamental bass generator with harmonic saturation',
    moduleType: 'PolySynth',
    trackType: 'bass',
    previewNote: 'E1',
    tags: <String>['bass', 'sub', 'low', 'sine', 'fundamental'],
  ),

  // --- Effects ---
  BrowserItem(
    id: 'eq_eight',
    name: 'EQ Eight',
    tab: BrowserTab.effects,
    category: 'EQ',
    description:
        '8-band parametric equalizer with ZDF filters and real-time spectrum',
    moduleType: 'EQEight',
    trackType: 'fx',
    tags: <String>['eq', 'equalizer', 'filter', 'parametric', 'spectrum'],
  ),
  BrowserItem(
    id: 'parametric_eq',
    name: 'Parametric EQ',
    tab: BrowserTab.effects,
    category: 'EQ',
    description: 'Precision 4-band surgical EQ with asymmetric Q curves',
    moduleType: 'ParametricEQ',
    trackType: 'fx',
    tags: <String>['eq', 'filter', 'surgical', 'precision'],
  ),
  BrowserItem(
    id: 'compressor',
    name: 'Compressor',
    tab: BrowserTab.effects,
    category: 'Dynamics',
    description:
        'VCA peak/RMS dynamics compressor with lookahead and external sidechain',
    moduleType: 'Compressor',
    trackType: 'fx',
    tags: <String>['dynamics', 'compressor', 'vca', 'sidechain', 'punch'],
  ),
  BrowserItem(
    id: 'master_limiter',
    name: 'Master Limiter',
    tab: BrowserTab.effects,
    category: 'Dynamics',
    description:
        'Lookahead brickwall peak limiter with true peak ISP detection',
    moduleType: 'Limiter',
    trackType: 'fx',
    tags: <String>['dynamics', 'limiter', 'brickwall', 'master', 'isp'],
  ),
  BrowserItem(
    id: 'noise_gate',
    name: 'Noise Gate',
    tab: BrowserTab.effects,
    category: 'Dynamics',
    description:
        'Fast-attack transient gate with hysteresis and sidechain frequency filter',
    moduleType: 'Gate',
    trackType: 'fx',
    tags: <String>['dynamics', 'gate', 'noise', 'expander'],
  ),
  BrowserItem(
    id: 'space_reverb',
    name: 'Space Reverb',
    tab: BrowserTab.effects,
    category: 'Space',
    description:
        'Algorithmic feedback delay network reverb with damping and diffusion',
    moduleType: 'SpaceReverb',
    trackType: 'fx',
    tags: <String>['space', 'reverb', 'fdn', 'hall', 'room', 'ambient'],
  ),
  BrowserItem(
    id: 'stereo_delay',
    name: 'Stereo Delay',
    tab: BrowserTab.effects,
    category: 'Space',
    description:
        'Tempo-synced dual delay with ping-pong, crossfeed, and tape wow/flutter',
    moduleType: 'Delay',
    trackType: 'fx',
    tags: <String>['space', 'delay', 'echo', 'pingpong', 'tempo'],
  ),
  BrowserItem(
    id: 'chorus',
    name: 'Chorus',
    tab: BrowserTab.effects,
    category: 'Color',
    description:
        'Multi-voice bucket brigade chorus / ensemble with stereo widening',
    moduleType: 'Chorus',
    trackType: 'fx',
    tags: <String>['color', 'mod', 'chorus', 'flanger', 'ensemble', 'stereo'],
  ),
  BrowserItem(
    id: 'drive_distortion',
    name: 'Drive & Distortion',
    tab: BrowserTab.effects,
    category: 'Color',
    description:
        'Nonlinear waveshaping saturation, asymmetric diode drive and fuzz',
    moduleType: 'Distortion',
    trackType: 'fx',
    tags: <String>[
      'color',
      'distortion',
      'drive',
      'saturation',
      'fuzz',
      'warmth',
    ],
  ),
  BrowserItem(
    id: 'neural_amp',
    name: 'Neural Amp (.nam)',
    tab: BrowserTab.effects,
    category: 'Color',
    description:
        'Neural Amp Modeler (.nam) amplifier, pedal, and studio gear capture player with tone stack and oversampling',
    moduleType: 'NeuralAmp',
    trackType: 'fx',
    tags: <String>[
      'color',
      'amp',
      'nam',
      'neural',
      'guitar',
      'bass',
      'distortion',
      'overdrive',
      'crunch',
      'cab',
    ],
  ),
  BrowserItem(
    id: 'tape_saturation',
    name: 'Tape Saturation',
    tab: BrowserTab.effects,
    category: 'Color',
    description:
        'Warm analog tape style harmonic saturator with high-frequency compression',
    moduleType: 'Saturation',
    trackType: 'fx',
    tags: <String>[
      'color',
      'tape',
      'saturation',
      'warmth',
      'analog',
      'harmonics',
    ],
  ),

  // --- Samples ---
  BrowserItem(
    id: 'amen_break',
    name: 'Amen Break',
    tab: BrowserTab.samples,
    category: 'Breaks',
    description: 'Classic 174 BPM breakbeat sample from the Winston Brothers',
    samplePath: 'assets/samples/amen.wav',
    trackType: 'audio',
    tags: <String>['amen', 'break', 'dnb', 'drum and bass', 'jungle', '174bpm'],
  ),
  BrowserItem(
    id: 'amen_break_chopped',
    name: 'Amen Break Chopped',
    tab: BrowserTab.samples,
    category: 'Breaks',
    description:
        '16-slice sliced break mapped across keys with transient markers',
    samplePath: 'assets/samples/amen_break.wav',
    trackType: 'audio',
    tags: <String>['break', 'sliced', 'drum and bass', 'amen'],
  ),
  BrowserItem(
    id: 'vinyl_crackle',
    name: 'Vinyl Crackle',
    tab: BrowserTab.samples,
    category: 'FX',
    description:
        'Analog turntable surface noise loop with dust crackle and warmth',
    samplePath: 'assets/samples/vinyl_crackle.wav',
    trackType: 'audio',
    tags: <String>['vinyl', 'crackle', 'noise', 'texture', 'lofi'],
  ),
  BrowserItem(
    id: 'sub_boom_kick',
    name: 'Sub Boom Kick',
    tab: BrowserTab.samples,
    category: 'Drums',
    description: 'Tuned 45Hz sub kick hit with soft top punch',
    samplePath: 'assets/samples/drums.wav',
    trackType: 'audio',
    tags: <String>['drums', 'kick', 'boom', 'sub', 'bass'],
  ),
  BrowserItem(
    id: 'hook_vocal_take5',
    name: 'Hook Vocal Take 5',
    tab: BrowserTab.samples,
    category: 'Vocals',
    description: 'Catchy female lead vocal hook dry at 128 BPM',
    samplePath: 'assets/samples/hook_take5.wav',
    trackType: 'audio',
    tags: <String>['vocal', 'hook', 'female', 'lead', 'dry'],
  ),
  BrowserItem(
    id: 'verse_vocal_take2',
    name: 'Verse Vocal Take 2',
    tab: BrowserTab.samples,
    category: 'Vocals',
    description: 'Melodic vocal line with natural vibrato and phrasing',
    samplePath: 'assets/samples/verse1_take2.wav',
    trackType: 'audio',
    tags: <String>['vocal', 'verse', 'melodic', 'phrase'],
  ),

  // --- Presets / Templates (studio-grade multi-section compositions) ---
  ...kBuiltinStudioPresetCatalog,
];
