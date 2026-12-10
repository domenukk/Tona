import 'dart:async' show Timer, unawaited;
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show LogicalKeyboardKey;

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../preferences/studio_export_file_saver.dart';
import '../preferences/theme_manager.dart';
import 'fm_factory_presets.dart';

part 'preset_browser_dialog_factory_part.dart';

const String _kPresetCategoryFactory = 'Factory';
const String _kPresetCategoryUser = 'User';
final BoxDecoration _kPresetBadgeDeco = BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
);

/// Model representing a single device preset for instruments or effects (`M4.8`).
class DevicePreset {
  const DevicePreset({
    required this.name,
    required this.deviceType,
    required this.args,
    this.category = _kPresetCategoryFactory,
    this.description = '',
    this.isUser = false,
  });

  final String name, deviceType, args, category, description;
  final bool isUser;

  Map<String, Object?> toJson() => <String, Object?>{
    'name': name,
    'deviceType': deviceType,
    'args': args,
    'category': category,
    'description': description,
  };

  /// Encodes a single [DevicePreset] as formatted UTF-8 JSON bytes.
  Uint8List toJsonBytes() => Uint8List.fromList(
    utf8.encode('${const JsonEncoder.withIndent('  ').convert(toJson())}\n'),
  );

  /// Parses either a single device preset JSON object, a `{"presets": [...]}`
  /// envelope, or a JSON array of preset objects, stripping any UTF-8 BOM.
  static List<DevicePreset> parseJsonList(
    String rawJson, {
    required String fallbackDeviceType,
  }) {
    final cleaned =
        rawJson.startsWith('\u{FEFF}') ? rawJson.substring(1) : rawJson;
    final decoded = jsonDecode(cleaned);
    final List<Object?> items;
    if (decoded is List<Object?>) {
      items = decoded;
    } else if (decoded is Map<String, Object?>) {
      final nested = decoded['presets'];
      items = nested is List<Object?> ? nested : <Object?>[decoded];
    } else {
      throw const FormatException('Expected a JSON object or array of presets');
    }
    final result = <DevicePreset>[];
    for (final Object? entry in items) {
      if (entry is! Map<String, Object?>) {
        throw const FormatException('Preset entry must be a JSON object');
      }
      final name = (entry['name'] as String?)?.trim() ?? '';
      if (name.isEmpty) {
        throw const FormatException('Preset entry is missing a non-empty name');
      }
      final rawType =
          (entry['deviceType'] as String?) ??
          (entry['device_type'] as String?) ??
          fallbackDeviceType;
      final args =
          (entry['args'] as String?) ?? (entry['args_code'] as String?) ?? '';
      final category =
          ((entry['category'] as String?)?.trim().isNotEmpty ?? false)
              ? (entry['category']! as String).trim()
              : _kPresetCategoryUser;
      final description =
          (entry['description'] as String?)?.trim() ?? 'Imported preset';
      result.add(
        DevicePreset(
          name: name,
          deviceType:
              rawType.trim().isEmpty ? fallbackDeviceType : rawType.trim(),
          args: args.trim(),
          category: category,
          description: description,
          isUser: true,
        ),
      );
    }
    if (result.isEmpty) {
      throw const FormatException('Preset file contained no presets');
    }
    return result;
  }

  DevicePreset copyWith({
    String? name,
    String? deviceType,
    String? args,
    String? category,
    String? description,
    bool? isUser,
  }) => DevicePreset(
    name: name ?? this.name,
    deviceType: deviceType ?? this.deviceType,
    args: args ?? this.args,
    category: category ?? this.category,
    description: description ?? this.description,
    isUser: isUser ?? this.isUser,
  );
}

DevicePreset _dp(
  String name,
  String deviceType,
  String args,
  String description, [
  String category = _kPresetCategoryFactory,
]) => DevicePreset(
  name: name,
  deviceType: deviceType,
  args: args,
  category: category,
  description: description,
);

const Map<String, List<String>> _kFactoryPresetTable = <String, List<String>>{
  'ElectricPiano': <String>[
    'Warm Velvet|tine_mix: 0.4, tremolo_rate: 4.5hz, drive: 0.15|Soft bell attack, subtle tremolo & analog warmth|Warm',
    'Classic Bell|tine_mix: 0.7, cutoff: 3.2khz, drive: 0.05|Bright tine overtone with crisp electric bite|Bright',
    'Vintage Tine Bark|drive: 0.35, tremolo_rate: 6.0hz, tine_mix: 0.5|Overdriven funk bark with fast vibrato|Vintage',
    'Mellow Dream|cutoff: 1.8khz, tine_mix: 0.2, drive: 0.0|Deep submerged lo-fi chillhop keys|Club',
  ],
  'Reverb': <String>[
    'Deep Space|room: 0.9, damp: 0.3, mix: 0.45|Cavernous lush tail with gentle high damping|Hall',
    'Tiled Room|room: 0.25, damp: 0.8, mix: 0.2|Tight intimate drum ambience|Factory',
    'Cathedral|room: 0.95, damp: 0.15, mix: 0.5|Immense reflective sanctuary|Factory',
    'Subtle Plate|room: 0.4, damp: 0.5, mix: 0.18|Silky shimmer for vocals and leads|Factory',
  ],
  'LadderFilter': <String>[
    'Acid Bite|cutoff: 1.2khz, res: 0.85, drive: 0.3|Screaming resonant acid squelch with aggressive saturation|Factory',
    'Sub Lows|cutoff: 250hz, res: 0.1|Deep rumble low-pass sub filter|Factory',
    'Liquid Sweep|cutoff: 2.4khz, res: 0.7|Expressive resonant band sweep|Factory',
  ],
  'Delay': <String>[
    'Dub Echo|time: 3/16, feedback: 0.65, mix: 0.35|Dotted-eighth tape delay with warm feedback|Factory',
    'Slapback|time: 40ms, feedback: 0.15, mix: 0.25|Vintage rockabilly flutter echo|Factory',
    'Ping Pong Space|time: 1/8, feedback: 0.5, mix: 0.3|Wide rhythmic stereo bounce|Factory',
  ],
  'PolySynth': <String>[
    'Super Saw Lead|detune: 25cents, voices: 8, cutoff: 6khz|Massive euphoric trance lead|Factory',
    'Pluck Attack|cutoff: 4khz, decay: 250ms, sustain: 0.0|Punchy melodic pluck|Factory',
    'Warm Brass|cutoff: 2.2khz, attack: 45ms, decay: 600ms|Lush analog horn section|Factory',
    'Deep Sub Pad|cutoff: 900hz, attack: 180ms, release: 900ms|Velvety harmonic low-mid foundation|Warm',
  ],
  'Fm': kFmFactoryPresetRows,
  'Chorus': <String>[
    'Ensemble Lush|rate: 0.6hz, depth: 0.5, mix: 0.4|Wide ensemble stereo chorus spread|Factory',
    'Subtle Stereo|rate: 0.3hz, depth: 0.25, mix: 0.2|Gentle spatial width enhancer|Factory',
  ],
  'Compressor': <String>[
    'Bus Glue|thresh: -14db, ratio: 2.5, attack: 15ms, release: 120ms|Gentle cohesion for drums and mix buses|Glue',
    'Punchy Kick & Bass|thresh: -18db, ratio: 4.0, attack: 8ms, release: 70ms|Tight rhythmic snap with controlled transient|Punch',
    'Vocal Leveler|thresh: -20db, ratio: 3.5, attack: 5ms, release: 90ms|Smooth forward presence without pumping|Vocal',
    'Club Pump|thresh: -22db, ratio: 6.0, attack: 2ms, release: 160ms|Expressive rhythmic breathing compression|Club',
  ],
  'Distortion': <String>[
    'Warm Overdrive|drive: 0.35, tone: 3.8khz, mix: 0.45|Smooth harmonic saturation for bass and keys|Warm',
    'Acid Fuzz|drive: 0.72, tone: 2.6khz, mix: 0.65|Aggressive resonant grit for leads and acid lines|Club',
    'Subtle Grit|drive: 0.18, tone: 5.5khz, mix: 0.25|Light analog edge to cut through dense mixes|Factory',
  ],
  'Eq': <String>[
    'Clean High-Pass|low_freq: 90hz, low_gain: -6db, high_freq: 8khz, high_gain: 1.5db|Clears sub mud while adding top-end air|Factory',
    'Warm Bass Shelf|low_freq: 110hz, low_gain: 3.5db, high_freq: 6khz, high_gain: -1.5db|Full sub-low weight with smooth highs|Warm',
    'Presence Lift|peak1_freq: 2.8khz, peak1_gain: 3db, peak1_q: 1.4|Brings leads and vocals forward in the mix|Bright',
    'Scooped Mid|peak1_freq: 450hz, peak1_gain: -3.5db, high_freq: 9khz, high_gain: 2db|Clears boxy low-mids for modern polish|Club',
  ],
  'TapeEffect': <String>[
    'Warm Studio Tape|drive: 0.25, wow_depth: 0.12, flutter_depth: 0.08, mix: 0.4|Subtle analog warmth and gentle pitch drift|Warm',
    'Lo-Fi Cassette|drive: 0.45, wow_depth: 0.4, flutter_depth: 0.32, tone: 3.2khz, mix: 0.7|Nostalgic wobbly saturation and rolled highs|Vintage',
    'Driven Console|drive: 0.6, head_bump: 0.5, wow_depth: 0.05, mix: 0.5|Thick punchy low-end harmonic weight|Club',
  ],
  'StereoImager': <String>[
    'Wide Chorus Field|width: 1.45, haas_ms: 8ms|Expansive panoramic spread for pads and plucks|Factory',
    'Mono Sub Focus|width: 0.15|Centers low-end bass tightly in mono|Club',
    'Natural Room Width|width: 1.18, haas_ms: 3ms|Balanced gentle stereo lift|Warm',
  ],
  'Limiter': <String>[
    'Transparent Master|ceiling: -1db, release: 80ms|Clean streaming loudness safety ceiling|Factory',
    'Club Loud|ceiling: -0.3db, release: 45ms, makeup: 3db|Tight high-energy master limiting|Club',
    'Gentle Peak Guard|ceiling: -2db, release: 140ms|Preserves acoustic dynamics and transients|Warm',
  ],
  'Bitcrusher': <String>[
    'Retro 12-Bit|bits: 12, downsample: 2, mix: 0.45|Classic vintage sampler crunch|Vintage',
    'Arcade 8-Bit|bits: 8, downsample: 4, mix: 0.7|Chiptune aliasing grit and staircase texture|Bright',
    'Subtle Digital Sheen|bits: 14, downsample: 1.5, mix: 0.2|Crisp high-frequency lo-fi sparkle|Factory',
  ],
  'Drum': <String>[
    'Tight Punch|punch: 0.8, decay: 260ms, tone: 0.55|Focused modern club transient|Club',
    'Deep Sub Boom|punch: 0.65, decay: 620ms, tone: 0.3|Sustained sub-heavy weight|Warm',
    'Crisp Snap|snap: 0.85, brightness: 7.5khz, decay: 180ms|Fast articulated percussion cut|Bright',
    'Vintage Analog|analog_drift: 0.25, drive: 0.25, decay: 340ms|Warm organic drum machine tone|Vintage',
  ],
  'Granular': <String>[
    'Shimmer Cloud|size: 180ms, density: 18, spray: 0.45, pan_spray: 0.6|Evolving wide ambient grain texture|Warm',
    'Stutter Slice|size: 45ms, density: 28, spray: 0.15, pitch_spray: 0.0|Tight rhythmic micro-grain chop|Club',
    'Dreamy Reverse|size: 240ms, density: 12, spray: 0.5, reverse_prob: 0.65|Ethereal backwards swell haze|Factory',
  ],
};

/// Returns the built-in factory presets for a given device type name.
List<DevicePreset> getBuiltInDevicePresets(String deviceType) {
  final trimmed = deviceType.trim();
  final clean = (trimmed.startsWith('.') ? trimmed.substring(1) : trimmed)
      .toLowerCase()
      .replaceAll(' ', '')
      .replaceAll('_', '')
      .replaceAll('-', '');
  final canonicalType = switch (clean) {
    'electricpiano' ||
    'tinekeys' ||
    'tinepiano' ||
    'reedpiano' => 'ElectricPiano',
    'reverb' || 'spacereverb' || 'springreverb' || 'shimmer' => 'Reverb',
    'ladderfilter' || 'ladder' || 'lpf' || 'zdffilter' => 'LadderFilter',
    'svffilter' || 'djfilter' || 'lowpass' || 'highpass' => 'LadderFilter',
    'delay' || 'pingpongdelay' || 'tapedelay' => 'Delay',
    'polysynth' || 'saw' || 'synth' || 'wavetable' => 'PolySynth',
    'wavetablesynth' => 'PolySynth',
    'fmsynth' || 'fm' => 'Fm',
    'chorus' || 'flanger' || 'phaser' => 'Chorus',
    'compressor' || 'multibandcompressor' || 'comp' => 'Compressor',
    'distortion' || 'saturator' || 'saturation' || 'overdrive' => 'Distortion',
    'eq' || 'eqeight' || 'parametriceq' || 'threebandeq' => 'Eq',
    'tapeeffect' || 'tape' || 'tapesaturation' || 'tonband' => 'TapeEffect',
    'stereoimager' || 'stereowidener' || 'imager' || 'width' => 'StereoImager',
    'limiter' || 'masterlimiter' || 'brickwalllimiter' => 'Limiter',
    'bitcrusher' || 'bitcrush' || 'crush' => 'Bitcrusher',
    'drum' ||
    'drummachine' ||
    'drumrack' ||
    'kicksynth' ||
    'snaresynth' => 'Drum',
    'hihatsynth' || 'clapsynth' || 'tomsynth' || 'drumsynth' => 'Drum',
    'granular' || 'granularsynth' => 'Granular',
    _ => null,
  };
  final rows =
      canonicalType != null ? _kFactoryPresetTable[canonicalType] : null;
  if (rows == null || canonicalType == null) {
    return <DevicePreset>[
      _dp('Default Clean', deviceType, '', 'Neutral baseline settings'),
    ];
  }
  final resolvedDeviceType = switch (clean) {
    'tinepiano' => 'TinePiano',
    'reedpiano' => 'ReedPiano',
    _ => canonicalType,
  };
  return <DevicePreset>[
    for (final String row in rows)
      () {
        final parts = row.split('|');
        return _dp(parts[0], resolvedDeviceType, parts[1], parts[2], parts[3]);
      }(),
  ];
}

bool _isLightPresetTheme(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

StudioThemeData _resolvePresetDialogTheme(
  BuildContext context, [
  TonaStudioController? controller,
]) {
  final scope = StudioThemeScope.maybeOf(context);
  final scopeMgrTheme = scope?.themeManager?.theme;
  final scoped = scope?.theme;
  final mgrTheme = controller?.themeManager.theme;
  if (scopeMgrTheme != null &&
      (_isLightPresetTheme(scopeMgrTheme) ||
          (scoped != null &&
              !_isLightPresetTheme(scoped) &&
              (mgrTheme == null || !_isLightPresetTheme(mgrTheme))))) {
    return scopeMgrTheme;
  }
  if (controller == null) return scoped ?? StudioThemeData.nordicObsidian;
  final resolvedMgr = mgrTheme ?? StudioThemeData.nordicObsidian;
  if (scoped != null &&
      !_isLightPresetTheme(resolvedMgr) &&
      (_isLightPresetTheme(scoped) || scoped.mode != resolvedMgr.mode)) {
    return scoped;
  }
  return resolvedMgr;
}

Color _presetContrastAccent(Color raw, bool isLight) =>
    (isLight && raw.computeLuminance() > 0.22)
        ? (Color.lerp(raw, const Color(0xFF0F172A), 0.48) ?? raw)
        : raw;

Widget _wrapDoubleTap(Widget child, VoidCallback? onDoubleTap) =>
    onDoubleTap == null
        ? child
        : GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: onDoubleTap,
          child: child,
        );

Widget _buildPresetTextBadge({
  required Key key,
  required String text,
  required Color color,
  double fontSize = 11.5,
  FontWeight? fontWeight = FontWeight.w700,
  double? lineHeight,
  double height = 20.0,
  double padH = 6.0,
  bool mono = false,
  TonaIcon? icon,
  Color? iconColor,
  double iconSize = 12.0,
  VoidCallback? onDoubleTap,
}) => _wrapDoubleTap(
  Container(
    key: key,
    height: height,
    padding: EdgeInsets.symmetric(horizontal: padH),
    decoration: _kPresetBadgeDeco,
    child: Center(
      widthFactor: 1.0,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          if (icon != null) ...<Widget>[
            TonaSvgIcon(icon, size: iconSize, color: iconColor ?? color),
            const SizedBox(width: 6.0),
          ],
          Flexible(
            child: Text(
              text,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontFamily: mono ? AppConstants.monoFontFamily : null,
                fontSize: fontSize,
                height: lineHeight,
                fontWeight: fontWeight,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: color,
              ),
            ),
          ),
        ],
      ),
    ),
  ),
  onDoubleTap,
);

Widget _buildPresetAccentPill({
  required Key key,
  required String text,
  required Color accent,
  bool mono = false,
  VoidCallback? onDoubleTap,
}) => _buildPresetTextBadge(
  key: key,
  text: text,
  color: accent,
  fontSize: 10.0,
  mono: mono,
  onDoubleTap: onDoubleTap,
);

Widget _buildPresetItemCard({
  required Key cardKey,
  required Key tileKey,
  required List<Widget> titleChildren,
  required Widget descBadge,
  required Widget trailing,
  VoidCallback? onTap,
}) => Container(
  key: cardKey,
  decoration: _kPresetBadgeDeco,
  child: Material(
    color: Colors.transparent,
    child: ListTile(
      key: tileKey,
      contentPadding: const EdgeInsets.symmetric(
        horizontal: 8.0,
        vertical: 2.0,
      ),
      title: Wrap(
        spacing: 6.0,
        runSpacing: 2.0,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: titleChildren,
      ),
      subtitle: Padding(
        padding: const EdgeInsets.only(top: 4.0),
        child: Align(alignment: Alignment.centerLeft, child: descBadge),
      ),
      trailing: trailing,
      onTap: onTap,
    ),
  ),
);

InputDecoration _presetInputDecoration({
  required StudioThemeData theme,
  required String hintText,
  String? labelText,
  Widget? prefixIcon,
  EdgeInsetsGeometry contentPadding = const EdgeInsets.symmetric(
    horizontal: 12.0,
    vertical: 8.0,
  ),
}) {
  final isLight = _isLightPresetTheme(theme);
  const borderless = OutlineInputBorder(
    borderRadius: BorderRadius.all(Radius.circular(5.0)),
    borderSide: BorderSide.none,
  );
  return InputDecoration(
    labelText: labelText,
    hintText: hintText,
    labelStyle: TextStyle(
      color: theme.secondaryText,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    ),
    hintStyle: TextStyle(
      color: theme.secondaryText,
      fontSize: 12.0,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    ),
    prefixIcon: prefixIcon,
    isDense: true,
    filled: true,
    fillColor: theme.background,
    contentPadding: contentPadding,
    border: borderless,
    enabledBorder: borderless,
    focusedBorder: OutlineInputBorder(
      borderRadius: const BorderRadius.all(Radius.circular(5.0)),
      borderSide: BorderSide(
        color: _presetContrastAccent(theme.accentCyan, isLight),
        width: 0.8,
      ),
    ),
  );
}

Widget _buildPresetLoadButton({
  required StudioThemeData theme,
  required Key key,
  required VoidCallback onPressed,
  String label = 'Load',
  bool isActive = false,
}) {
  final isLight = _isLightPresetTheme(theme);
  final cyan = _presetContrastAccent(theme.accentCyan, isLight);
  final bg = isActive ? cyan : theme.interactiveSurface;
  final fg =
      isActive ? (isLight ? Colors.white : Colors.black) : theme.primaryText;
  return ElevatedButton(
    key: key,
    style: ElevatedButton.styleFrom(
      backgroundColor: bg,
      foregroundColor: fg,
      elevation: 0.0,
      shadowColor: Colors.transparent,
      surfaceTintColor: Colors.transparent,
      minimumSize: const Size(0, 28.0),
      fixedSize: const Size.fromHeight(28.0),
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: isActive ? BorderSide(color: cyan, width: 0.8) : BorderSide.none,
      ),
      visualDensity: VisualDensity.compact,
      padding: const EdgeInsets.symmetric(horizontal: 12.0),
    ),
    onPressed: onPressed,
    child: Text(
      label,
      style: TextStyle(
        fontSize: 11.5,
        height: 1.0,
        fontWeight: isActive ? FontWeight.w700 : FontWeight.w600,
        color: fg,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      ),
    ),
  );
}

/// Helper function to display the per-device preset browser dialog.
Future<DevicePreset?> showDevicePresetDialog({
  required BuildContext context,
  required String deviceType,
  List<DevicePreset>? initialPresets,
  void Function(DevicePreset preset)? onSelectPreset,
  void Function(String name)? onSavePreset,
  void Function(DevicePreset preset)? onImportPreset,
  void Function(DevicePreset preset)? onDeletePreset,
  String? desktopStorageDir,
  String? currentDeviceArgs,
}) {
  final scoped = StudioThemeScope.maybeOf(context);
  return showDialog<DevicePreset>(
    context: context,
    builder: (BuildContext ctx) {
      final dlg = DevicePresetBrowserDialog(
        deviceType: deviceType,
        initialPresets: initialPresets,
        onSelectPreset: onSelectPreset,
        onSavePreset: onSavePreset,
        onImportPreset: onImportPreset,
        onDeletePreset: onDeletePreset,
        desktopStorageDir: desktopStorageDir,
        currentDeviceArgs: currentDeviceArgs,
      );
      return scoped == null
          ? dlg
          : StudioThemeScope(
            theme: scoped.theme,
            themeManager: scoped.themeManager,
            child: dlg,
          );
    },
  );
}

/// Per-device preset browser dialog (`M4.8`, `instruments_fx_audio.md` §B.5).
class DevicePresetBrowserDialog extends StatefulWidget {
  const DevicePresetBrowserDialog({
    required this.deviceType,
    this.initialPresets,
    this.onSelectPreset,
    this.onSavePreset,
    this.onImportPreset,
    this.onDeletePreset,
    this.desktopStorageDir,
    this.currentDeviceArgs,
    super.key,
  });

  final String deviceType;
  final List<DevicePreset>? initialPresets;
  final void Function(DevicePreset preset)? onSelectPreset;
  final void Function(String name)? onSavePreset;
  final void Function(DevicePreset preset)? onImportPreset;
  final void Function(DevicePreset preset)? onDeletePreset;
  final String? desktopStorageDir;
  final String? currentDeviceArgs;

  @override
  State<DevicePresetBrowserDialog> createState() =>
      _DevicePresetBrowserDialogState();
}

class _DevicePresetBrowserDialogState extends State<DevicePresetBrowserDialog> {
  final TextEditingController _searchController = TextEditingController();
  late List<DevicePreset> _presets;
  String _searchQuery = '';
  String? _selectedCategory;

  @override
  void initState() {
    super.initState();
    _initPresets();
    _searchController.addListener(_onSearchChanged);
  }

  @override
  void didUpdateWidget(covariant DevicePresetBrowserDialog oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.deviceType != widget.deviceType ||
        oldWidget.initialPresets != widget.initialPresets) {
      _initPresets();
    }
  }

  void _initPresets() {
    final userPresets = widget.initialPresets ?? const <DevicePreset>[];
    final seen = <String>{};
    final deduped = <DevicePreset>[];
    for (final DevicePreset p in <DevicePreset>[
      ...userPresets,
      ...getBuiltInDevicePresets(widget.deviceType),
    ]) {
      if (seen.add(p.name.toLowerCase())) {
        deduped.add(p);
      }
    }
    _presets = deduped;
    _selectedCategory = null;
  }

  void _onSearchChanged() => setState(
    () => _searchQuery = _searchController.text.trim().toLowerCase(),
  );

  @override
  void dispose() {
    _searchController.removeListener(_onSearchChanged);
    _searchController.dispose();
    super.dispose();
  }

  List<String> get _availableCategories {
    final seen = <String>{};
    final result = <String>[];
    for (final DevicePreset p in _presets) {
      final cat = p.category.trim();
      if (cat.isNotEmpty && seen.add(cat)) {
        result.add(cat);
      }
    }
    return result;
  }

  List<DevicePreset> get _filteredPresets =>
      _presets.where((DevicePreset p) {
        if (_selectedCategory != null && p.category != _selectedCategory) {
          return false;
        }
        if (_searchQuery.isEmpty) return true;
        return p.name.toLowerCase().contains(_searchQuery) ||
            p.category.toLowerCase().contains(_searchQuery) ||
            p.description.toLowerCase().contains(_searchQuery) ||
            p.args.toLowerCase().contains(_searchQuery);
      }).toList();

  Widget? _buildCategoryFilterStrip(StudioThemeData theme, Color accent) {
    final cats = _availableCategories;
    if (cats.length < 2) return null;
    Widget buildChip(String label, String? value) {
      final isSelected = _selectedCategory == value;
      return InkWell(
        key: Key('device_preset_cat_${value ?? "all"}'),
        borderRadius: BorderRadius.circular(5.0),
        onTap: () => setState(() => _selectedCategory = value),
        child: Container(
          height: 24.0,
          padding: const EdgeInsets.symmetric(horizontal: 9.0),
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: isSelected ? accent.withValues(alpha: 0.22) : theme.card,
            borderRadius: BorderRadius.circular(5.0),
          ),
          child: Text(
            label,
            style: TextStyle(
              fontSize: 11.0,
              fontWeight: isSelected ? FontWeight.w700 : FontWeight.w500,
              color: isSelected ? accent : theme.secondaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      );
    }

    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: <Widget>[
          buildChip('All', null),
          for (final String cat in cats) ...<Widget>[
            const SizedBox(width: 5.0),
            buildChip(cat, cat),
          ],
        ],
      ),
    );
  }

  void _showSavePresetPrompt() {
    final nameController = TextEditingController();
    final theme = _resolvePresetDialogTheme(context);
    final tm = StudioThemeScope.maybeOf(context)?.themeManager;
    void commitSavePreset(BuildContext dialogCtx) {
      final trimmed = nameController.text.trim();
      if (trimmed.isNotEmpty) {
        final newPreset = DevicePreset(
          name: trimmed,
          deviceType: widget.deviceType,
          args: widget.currentDeviceArgs ?? '',
          category: _kPresetCategoryUser,
          description: 'User saved preset',
          isUser: true,
        );
        setState(() {
          _presets.removeWhere(
            (DevicePreset p) => p.name.toLowerCase() == trimmed.toLowerCase(),
          );
          _presets.insert(0, newPreset);
        });
        widget.onSavePreset?.call(trimmed);
      }
      Navigator.of(dialogCtx).pop();
    }

    Future<void>? routeCompleted;
    showDialog<void>(
      context: context,
      builder: (BuildContext ctx) {
        routeCompleted ??= ModalRoute.of(ctx)?.completed;
        return StudioThemeScope(
          theme: theme,
          themeManager: tm,
          child: CallbackShortcuts(
            bindings: <ShortcutActivator, VoidCallback>{
              const SingleActivator(LogicalKeyboardKey.escape):
                  () => Navigator.maybeOf(ctx)?.maybePop(),
            },
            child: FocusTraversalGroup(
              policy: WidgetOrderTraversalPolicy(),
              child: AlertDialog(
                backgroundColor: theme.surface,
                surfaceTintColor: Colors.transparent,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(10.0),
                  side: const BorderSide(width: 0.0, style: BorderStyle.none),
                ),
                title: Align(
                  alignment: Alignment.centerLeft,
                  child: _buildPresetTextBadge(
                    key: const Key('save_preset_prompt_title_badge'),
                    text: 'Save Current as Preset',
                    color: theme.primaryText,
                    fontSize: 12.0,
                    lineHeight: 1.0,
                    onDoubleTap: nameController.clear,
                  ),
                ),
                content: StudioTextInputRegion(
                  child: TextField(
                    key: const Key('input_preset_name'),
                    controller: nameController,
                    autofocus: true,
                    selectionControls: EmptyTextSelectionControls(),
                    onSubmitted: (_) => commitSavePreset(ctx),
                    style: TextStyle(
                      fontSize: 13.0,
                      color: theme.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                    decoration: _presetInputDecoration(
                      theme: theme,
                      labelText: 'Preset Name',
                      hintText: 'e.g. My Warm Velvet',
                      contentPadding: const EdgeInsets.symmetric(
                        horizontal: 10.0,
                        vertical: 9.0,
                      ),
                    ),
                  ),
                ),
                actions: <Widget>[
                  TextButton(
                    key: const Key('btn_cancel_save_preset'),
                    onPressed: () => Navigator.of(ctx).pop(),
                    style: TextButton.styleFrom(
                      foregroundColor: theme.secondaryText,
                      backgroundColor: theme.card,
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      visualDensity: VisualDensity.compact,
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(5.0),
                        side: BorderSide.none,
                      ),
                    ),
                    child: Text(
                      'Cancel',
                      style: TextStyle(
                        color: theme.secondaryText,
                        height: 1.0,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                  _buildPresetLoadButton(
                    theme: theme,
                    key: const Key('btn_confirm_save_preset'),
                    label: 'Save',
                    onPressed: () => commitSavePreset(ctx),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    ).whenComplete(() {
      (routeCompleted ?? Future<void>.value()).whenComplete(
        () => WidgetsBinding.instance.addPostFrameCallback(
          (_) => nameController.dispose(),
        ),
      );
    });
  }

  Future<void> _exportPresetJson(DevicePreset preset) async {
    try {
      final typeStem = StudioExportFileSaver.sanitizeExportFileStem(
        preset.deviceType,
        fallback: 'device',
      );
      final nameStem = StudioExportFileSaver.sanitizeExportFileStem(
        preset.name,
        fallback: 'preset',
      );
      final filename = '${typeStem}_$nameStem.json';
      await StudioExportFileSaver.saveOrDownload(
        filename: filename,
        bytes: preset.toJsonBytes(),
        mimeType: 'application/json;charset=utf-8',
        desktopStorageDir: widget.desktopStorageDir,
      );
      if (mounted) {
        ScaffoldMessenger.maybeOf(
          context,
        )?.showSnackBar(SnackBar(content: Text('Exported preset $filename')));
      }
    } on Object catch (err) {
      if (mounted) {
        ScaffoldMessenger.maybeOf(
          context,
        )?.showSnackBar(SnackBar(content: Text('Preset export failed: $err')));
      }
    }
  }

  Future<void> _importPresetJson() async {
    try {
      final picked = await StudioExportFileSaver.pickFileWithMetadata(
        accept: '.json,application/json',
      );
      if (picked == null) return;
      if (picked.bytes.isEmpty) {
        throw const FormatException('Selected preset file is empty');
      }
      final rawJson = utf8.decode(picked.bytes, allowMalformed: false);
      final imported = DevicePreset.parseJsonList(
        rawJson,
        fallbackDeviceType: widget.deviceType,
      );
      if (!mounted) return;
      setState(() {
        for (final DevicePreset preset in imported) {
          _presets.removeWhere(
            (DevicePreset p) =>
                p.name.toLowerCase() == preset.name.toLowerCase(),
          );
          _presets.insert(0, preset);
        }
      });
      for (final DevicePreset preset in imported) {
        widget.onImportPreset?.call(preset);
      }
      ScaffoldMessenger.maybeOf(context)?.showSnackBar(
        SnackBar(
          content: Text(
            imported.length == 1
                ? 'Imported preset "${imported.first.name}"'
                : 'Imported ${imported.length} presets',
          ),
        ),
      );
    } on Object catch (err) {
      if (mounted) {
        ScaffoldMessenger.maybeOf(
          context,
        )?.showSnackBar(SnackBar(content: Text('Preset import failed: $err')));
      }
    }
  }

  Widget _buildHeaderActions(StudioThemeData theme) => Row(
    mainAxisSize: MainAxisSize.min,
    children: <Widget>[
      TextButton.icon(
        key: const Key('btn_import_preset'),
        style: TextButton.styleFrom(
          backgroundColor: theme.card,
          foregroundColor: theme.primaryText,
          minimumSize: const Size(0, 28.0),
          fixedSize: const Size.fromHeight(28.0),
          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
          visualDensity: VisualDensity.compact,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(5.0),
            side: BorderSide.none,
          ),
          padding: const EdgeInsets.symmetric(horizontal: 10.0),
        ),
        onPressed: () => unawaited(_importPresetJson()),
        icon: TonaSvgIcon(
          TonaIcon.folderPresets,
          size: 13.0,
          color: theme.secondaryText,
        ),
        label: Text(
          'Import',
          style: TextStyle(
            fontSize: 12.0,
            height: 1.0,
            fontWeight: FontWeight.w600,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            color: theme.primaryText,
          ),
        ),
      ),
      const SizedBox(width: 6.0),
      _buildSavePresetBtn(theme),
    ],
  );

  Widget _buildSavePresetBtn(StudioThemeData theme) => ElevatedButton.icon(
    key: const Key('btn_save_preset'),
    style: ElevatedButton.styleFrom(
      backgroundColor: theme.card,
      foregroundColor: theme.primaryText,
      elevation: 0.0,
      shadowColor: Colors.transparent,
      surfaceTintColor: Colors.transparent,
      minimumSize: const Size(0, 28.0),
      fixedSize: const Size.fromHeight(28.0),
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      visualDensity: VisualDensity.compact,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide.none,
      ),
      padding: const EdgeInsets.symmetric(horizontal: 10.0),
    ),
    onPressed: _showSavePresetPrompt,
    icon: TonaSvgIcon(TonaIcon.add, size: 14.0, color: theme.secondaryText),
    label: Text(
      'Save as Preset…',
      key: const Key('btn_save_as_preset'),
      style: TextStyle(
        fontSize: 12.0,
        height: 1.0,
        fontWeight: FontWeight.w600,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        color: theme.primaryText,
      ),
    ),
  );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final filtered = _filteredPresets;
      final isCompact = MediaQuery.sizeOf(context).width < 600.0;
      final theme = _resolvePresetDialogTheme(context);
      final isLight = _isLightPresetTheme(theme);
      final lavender = _presetContrastAccent(theme.accentLavender, isLight);
      final cyan = _presetContrastAccent(theme.accentCyan, isLight);
      return _buildPresetBrowserScaffold(
        isFactory: false,
        theme: theme,
        themeManager: StudioThemeScope.maybeOf(context)?.themeManager,
        isCompact: isCompact,
        title: '${widget.deviceType} Presets (${filtered.length})',
        headerExtra: _buildHeaderActions(theme),
        filterStrip: _buildCategoryFilterStrip(theme, lavender),
        onClose: () => Navigator.maybeOf(context)?.maybePop(),
        searchController: _searchController,
        searchHint: 'Search presets by name or parameter...',
        onSearchChanged:
            (String v) => setState(() => _searchQuery = v.trim().toLowerCase()),
        emptyText:
            _searchQuery.isEmpty
                ? 'No presets available.'
                : 'No presets match "$_searchQuery".',
        itemCount: filtered.length,
        itemBuilder: (BuildContext ctx, int index) {
          final p = filtered[index];
          void selectAndClose() {
            widget.onSelectPreset?.call(p);
            Navigator.maybeOf(ctx)?.maybePop(p);
          }

          return _buildPresetItemCard(
            cardKey: Key('device_preset_card_${p.name}'),
            tileKey: Key('preset_item_${p.name}'),
            onTap: selectAndClose,
            titleChildren: <Widget>[
              _buildPresetTextBadge(
                key: Key('device_preset_name_badge_${p.name}'),
                text: p.name,
                color: theme.primaryText,
              ),
              const SizedBox(width: 8.0),
              _buildPresetAccentPill(
                key: Key('device_preset_category_badge_${p.name}'),
                text: p.category,
                accent: p.isUser ? cyan : lavender,
                onDoubleTap: () {
                  _searchController.text =
                      _searchQuery == p.category.toLowerCase()
                          ? ''
                          : p.category;
                },
              ),
            ],
            descBadge: _buildPresetTextBadge(
              key: Key('device_preset_desc_badge_${p.name}'),
              text:
                  p.description.isNotEmpty
                      ? '${p.description} — ${p.args}'
                      : p.args,
              color: theme.secondaryText,
              fontSize: 10.5,
              fontWeight: null,
              lineHeight: 1.0,
            ),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                if (p.isUser && widget.onDeletePreset != null) ...<Widget>[
                  IconButton(
                    key: Key('delete_device_preset_btn_${p.name}'),
                    tooltip: 'Delete saved preset',
                    onPressed: () {
                      setState(() {
                        _presets.removeWhere(
                          (DevicePreset item) =>
                              item.isUser &&
                              item.name.toLowerCase() == p.name.toLowerCase(),
                        );
                      });
                      widget.onDeletePreset?.call(p);
                    },
                    constraints: const BoxConstraints.tightFor(
                      width: 28.0,
                      height: 28.0,
                    ),
                    padding: EdgeInsets.zero,
                    visualDensity: VisualDensity.compact,
                    splashRadius: 14.0,
                    icon: TonaSvgIcon(
                      TonaIcon.trash,
                      size: 13.0,
                      color: theme.secondaryText,
                    ),
                  ),
                  const SizedBox(width: 2.0),
                ],
                IconButton(
                  key: Key('export_device_preset_btn_${p.name}'),
                  tooltip: 'Download preset (.json)',
                  onPressed: () => unawaited(_exportPresetJson(p)),
                  constraints: const BoxConstraints.tightFor(
                    width: 28.0,
                    height: 28.0,
                  ),
                  padding: EdgeInsets.zero,
                  visualDensity: VisualDensity.compact,
                  splashRadius: 14.0,
                  icon: TonaSvgIcon(
                    TonaIcon.download,
                    size: 13.0,
                    color: theme.secondaryText,
                  ),
                ),
                const SizedBox(width: 4.0),
                _buildPresetLoadButton(
                  theme: theme,
                  key: Key('load_device_preset_btn_${p.name}'),
                  onPressed: selectAndClose,
                ),
              ],
            ),
          );
        },
      );
    },
  );
}
