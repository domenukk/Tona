import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../../core/constants/app_constants.dart';
import '../../core/models/studio_preferences_models.dart'
    show StudioThemePreset;

/// Supported studio theme presets for Tondaw UI (backed by Rust `StudioThemePaletteSpec`).
enum StudioThemeMode {
  nordicObsidian(
    'Nordic Indigo',
    'Deep indigo-obsidian dark workstation with color-coded synth controls',
  ),
  arcadePop(
    'Arcade Neon',
    'Playful high-contrast coral, aqua, gold, mint, and violet controls',
  ),
  abletonDark(
    'Obsidian Studio',
    'Matte charcoal dark workstation with warm amber controls',
  ),
  abletonLight(
    'Daylight Studio',
    'High-visibility daylight grey workstation aesthetic',
  ),
  cyberpunkSynthwave(
    'Cyberpunk Synthwave',
    'Midnight neon workstation with glowing cyan and magenta accents',
  ),
  studioVintage(
    'Studio Vintage Slate',
    'Vintage tape console slate with warm amber meters',
  );

  const StudioThemeMode(this.displayName, this.description);

  final String displayName;
  final String description;

  /// Resolves an enum key, snake_case id, display title, or legacy theme name.
  static StudioThemeMode fromName(String raw) {
    final preset = StudioThemePreset.fromName(raw);
    return switch (preset) {
      StudioThemePreset.nordicObsidian => StudioThemeMode.nordicObsidian,
      StudioThemePreset.arcadePop => StudioThemeMode.arcadePop,
      StudioThemePreset.abletonDark => StudioThemeMode.abletonDark,
      StudioThemePreset.abletonLight => StudioThemeMode.abletonLight,
      StudioThemePreset.cyberpunkSynthwave =>
        StudioThemeMode.cyberpunkSynthwave,
      StudioThemePreset.studioVintage => StudioThemeMode.studioVintage,
    };
  }

  /// Resolves the corresponding strongly-typed [StudioThemeData].
  StudioThemeData get themeData {
    switch (this) {
      case StudioThemeMode.nordicObsidian:
        return StudioThemeData.nordicObsidian;
      case StudioThemeMode.arcadePop:
        return StudioThemeData.arcadePop;
      case StudioThemeMode.abletonDark:
        return StudioThemeData.abletonDark;
      case StudioThemeMode.abletonLight:
        return StudioThemeData.abletonLight;
      case StudioThemeMode.cyberpunkSynthwave:
        return StudioThemeData.cyberpunkSynthwave;
      case StudioThemeMode.studioVintage:
        return StudioThemeData.studioVintage;
    }
  }
}

/// Comprehensive, strongly-typed color and styling tokens for the entire DAW surface.
@immutable
class StudioThemeData {
  const StudioThemeData({
    required this.mode,
    required this.background,
    required this.surface,
    required this.interactiveSurface,
    required this.card,
    required this.border,
    required this.divider,
    required this.primaryText,
    required this.secondaryText,
    required this.mutedText,
    required this.accentCyan,
    required this.accentAmber,
    required this.accentTeal,
    required this.accentLavender,
    required this.accentRose,
    required this.accentEmerald,
    required this.knobBody,
    required this.knobIndicator,
    required this.faderTrack,
    required this.faderCap,
    required this.meterGreen,
    required this.meterYellow,
    required this.meterRed,
    required this.peerCursorColors,
    this.isHighContrastOled = false,
    this.customAccentColor,
  });

  /// Hydrates a [StudioThemeData] directly from Rust's `StudioThemePaletteSpec` JSON map.
  factory StudioThemeData.fromRustSpec(Map<String, Object?> spec) {
    final themeId = (spec['theme_id'] as String?) ?? 'arcadePop';
    final resolvedMode = StudioThemeMode.fromName(themeId);
    final fallback = resolvedMode.themeData;
    Color parseHex(String key, Color defaultColor) {
      final raw = spec[key] as String?;
      if (raw == null || raw.isEmpty) return defaultColor;
      final cleaned = raw.replaceFirst('#', '');
      final val = int.tryParse(
        cleaned.length == 6 ? 'FF$cleaned' : cleaned,
        radix: 16,
      );
      return val != null ? Color(val) : defaultColor;
    }

    double contrastRatio(Color a, Color b) {
      final l1 = a.computeLuminance();
      final l2 = b.computeLuminance();
      return (math.max(l1, l2) + 0.05) / (math.min(l1, l2) + 0.05);
    }

    Color ensureWcagMuted(
      Color candidate,
      Color bg,
      Color surf,
      Color cardColor,
      Color wcagFallback,
    ) {
      if (contrastRatio(candidate, bg) >= 4.5 &&
          contrastRatio(candidate, surf) >= 4.5 &&
          contrastRatio(candidate, cardColor) >= 4.5) {
        return candidate;
      }
      return wcagFallback;
    }

    final rawPeers = spec['peer_cursor_hexes'];
    final peerColors =
        rawPeers is List
            ? rawPeers
                .map((e) {
                  final cleaned = e.toString().replaceFirst('#', '');
                  final val = int.tryParse(
                    cleaned.length == 6 ? 'FF$cleaned' : cleaned,
                    radix: 16,
                  );
                  return val != null ? Color(val) : null;
                })
                .whereType<Color>()
                .toList()
            : fallback.peerCursorColors;

    Color clampLightAccent(Color c, Color darkFallback) {
      if (resolvedMode != StudioThemeMode.abletonLight) return c;
      return c.computeLuminance() > 0.12 ? darkFallback : c;
    }

    Color clampLightMeter(
      Color candidate,
      Color bg,
      Color surf,
      Color cardColor,
      Color lightFallback,
    ) {
      if (resolvedMode != StudioThemeMode.abletonLight &&
          bg.computeLuminance() <= 0.45) {
        return candidate;
      }
      if (contrastRatio(candidate, bg) >= 3.0 &&
          contrastRatio(candidate, surf) >= 3.0 &&
          contrastRatio(candidate, cardColor) >= 3.0) {
        return candidate;
      }
      return lightFallback;
    }

    if (resolvedMode == StudioThemeMode.studioVintage) {
      return fallback;
    }

    final parsedBg = parseHex('background_hex', fallback.background);
    if (resolvedMode == StudioThemeMode.arcadePop &&
        parsedBg == nordicObsidian.background) {
      return fallback;
    }
    final parsedSecondary = parseHex(
      'secondary_text_hex',
      fallback.secondaryText,
    );
    if (resolvedMode == StudioThemeMode.nordicObsidian &&
        parsedSecondary == const Color(0xFFA9B2D6)) {
      return fallback;
    }
    final parsedSurface = parseHex('surface_hex', fallback.surface);
    final parsedCard = parseHex('card_hex', fallback.card);
    final rawMuted = parseHex('muted_text_hex', fallback.mutedText);

    return StudioThemeData(
      mode: resolvedMode,
      background: parsedBg,
      surface: parsedSurface,
      interactiveSurface: parseHex(
        'interactive_surface_hex',
        fallback.interactiveSurface,
      ),
      card: parsedCard,
      border: parseHex('border_hex', fallback.border),
      divider: parseHex('divider_hex', fallback.divider),
      primaryText: parseHex('primary_text_hex', fallback.primaryText),
      secondaryText: parsedSecondary,
      mutedText: ensureWcagMuted(
        rawMuted,
        parsedBg,
        parsedSurface,
        parsedCard,
        fallback.mutedText,
      ),
      accentCyan: clampLightAccent(
        parseHex('accent_cyan_hex', fallback.accentCyan),
        fallback.accentCyan,
      ),
      accentAmber: clampLightAccent(
        parseHex('accent_amber_hex', fallback.accentAmber),
        fallback.accentAmber,
      ),
      accentTeal: clampLightAccent(
        parseHex('accent_teal_hex', fallback.accentTeal),
        fallback.accentTeal,
      ),
      accentLavender: clampLightAccent(
        parseHex('accent_lavender_hex', fallback.accentLavender),
        fallback.accentLavender,
      ),
      accentRose: clampLightAccent(
        parseHex('accent_rose_hex', fallback.accentRose),
        fallback.accentRose,
      ),
      accentEmerald: clampLightAccent(
        parseHex('accent_emerald_hex', fallback.accentEmerald),
        fallback.accentEmerald,
      ),
      knobBody: parseHex('knob_body_hex', fallback.knobBody),
      knobIndicator: parseHex('knob_indicator_hex', fallback.knobIndicator),
      faderTrack: parseHex('fader_track_hex', fallback.faderTrack),
      faderCap: parseHex('fader_cap_hex', fallback.faderCap),
      meterGreen: clampLightMeter(
        parseHex('meter_green_hex', fallback.meterGreen),
        parsedBg,
        parsedSurface,
        parsedCard,
        fallback.meterGreen,
      ),
      meterYellow: clampLightMeter(
        parseHex('meter_yellow_hex', fallback.meterYellow),
        parsedBg,
        parsedSurface,
        parsedCard,
        fallback.meterYellow,
      ),
      meterRed: clampLightMeter(
        parseHex('meter_red_hex', fallback.meterRed),
        parsedBg,
        parsedSurface,
        parsedCard,
        fallback.meterRed,
      ),
      peerCursorColors:
          peerColors.isEmpty ? fallback.peerCursorColors : peerColors,
    );
  }

  final StudioThemeMode mode;
  final Color background;
  final Color surface;
  final Color interactiveSurface;
  final Color card;
  final Color border;
  final Color divider;
  final Color primaryText;
  final Color secondaryText;
  final Color mutedText;
  final Color accentCyan;
  final Color accentAmber;
  final Color accentTeal;
  final Color accentLavender;
  final Color accentRose;
  final Color accentEmerald;
  final Color knobBody;
  final Color knobIndicator;
  final Color faderTrack;
  final Color faderCap;
  final Color meterGreen;
  final Color meterYellow;
  final Color meterRed;
  final List<Color> peerCursorColors;
  final bool isHighContrastOled;
  final Color? customAccentColor;

  Color get effectiveAccentColor => customAccentColor ?? accentCyan;

  /// Ordered 5-color rotary encoder palette (`Cyan`, `Emerald`, `Amber`, `Rose`, `Lavender`).
  List<Color> get encoderColors => <Color>[
    accentCyan,
    accentEmerald,
    accentAmber,
    accentRose,
    accentLavender,
  ];

  /// Whether this resolved theme uses a light daylight background.
  bool get isLight =>
      !isHighContrastOled && background.computeLuminance() > 0.45;

  /// Studio-matched [TooltipThemeData] preventing stark-white tooltips on dark surfaces.
  TooltipThemeData get tooltipTheme => TooltipThemeData(
    waitDuration: const Duration(milliseconds: 750),
    showDuration: const Duration(milliseconds: 1800),
    padding: const EdgeInsets.symmetric(horizontal: 7.0, vertical: 4.0),
    decoration: BoxDecoration(
      color: isLight ? card : interactiveSurface,
      borderRadius: BorderRadius.circular(5.0),
      border: Border.all(color: border, width: 0.8),
    ),
    textStyle: TextStyle(
      fontFamily: AppConstants.monoFontFamily,
      fontSize: 11.0,
      fontWeight: FontWeight.w500,
      color: primaryText,
      fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
    ),
  );

  /// Builds a Material 3 [ThemeData] aligned to this studio theme (including dark/light [TooltipThemeData]).
  ThemeData toMaterialTheme() {
    final btnShape = RoundedRectangleBorder(
      borderRadius: BorderRadius.circular(5.0),
    );
    return ThemeData(
      brightness: isLight ? Brightness.light : Brightness.dark,
      fontFamily: 'Roboto',
      scaffoldBackgroundColor: background,
      colorScheme: (isLight ? ColorScheme.light : ColorScheme.dark)(
        primary: effectiveAccentColor,
        secondary: accentTeal,
        surface: surface,
        error: AppConstants.statusError,
      ),
      dividerColor: divider,
      tooltipTheme: tooltipTheme,
      dialogTheme: DialogThemeData(
        backgroundColor: surface,
        surfaceTintColor: Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(10.0),
          side: BorderSide(color: divider, width: 0.8),
        ),
      ),
      elevatedButtonTheme: ElevatedButtonThemeData(
        style: ElevatedButton.styleFrom(shape: btnShape),
      ),
      outlinedButtonTheme: OutlinedButtonThemeData(
        style: OutlinedButton.styleFrom(shape: btnShape),
      ),
      textButtonTheme: TextButtonThemeData(
        style: TextButton.styleFrom(shape: btnShape),
      ),
      useMaterial3: true,
    );
  }

  StudioThemeData copyWith({
    StudioThemeMode? mode,
    Color? background,
    Color? surface,
    Color? interactiveSurface,
    Color? card,
    Color? border,
    Color? divider,
    Color? primaryText,
    Color? secondaryText,
    Color? mutedText,
    Color? accentCyan,
    Color? accentAmber,
    Color? accentTeal,
    Color? accentLavender,
    Color? accentRose,
    Color? accentEmerald,
    Color? knobBody,
    Color? knobIndicator,
    Color? faderTrack,
    Color? faderCap,
    Color? meterGreen,
    Color? meterYellow,
    Color? meterRed,
    List<Color>? peerCursorColors,
    bool? isHighContrastOled,
    Color? customAccentColor,
  }) {
    final nextMode = mode ?? this.mode;
    final nextBackground = background ?? this.background;
    final nextCard = card ?? this.card;
    final nextInteractive = interactiveSurface ?? this.interactiveSurface;
    final nextPrimaryText = primaryText ?? this.primaryText;
    final nextOled = isHighContrastOled ?? this.isHighContrastOled;
    final switchedToLight =
        !nextOled &&
        nextBackground.computeLuminance() > 0.45 &&
        this.background.computeLuminance() <= 0.45;
    return StudioThemeData(
      mode: nextMode,
      background: nextBackground,
      surface: surface ?? this.surface,
      interactiveSurface: nextInteractive,
      card: nextCard,
      border: border ?? this.border,
      divider: divider ?? this.divider,
      primaryText: nextPrimaryText,
      secondaryText: secondaryText ?? this.secondaryText,
      mutedText: mutedText ?? this.mutedText,
      accentCyan: accentCyan ?? this.accentCyan,
      accentAmber: accentAmber ?? this.accentAmber,
      accentTeal: accentTeal ?? this.accentTeal,
      accentLavender: accentLavender ?? this.accentLavender,
      accentRose: accentRose ?? this.accentRose,
      accentEmerald: accentEmerald ?? this.accentEmerald,
      knobBody:
          knobBody ??
          (switchedToLight && this.knobBody.computeLuminance() <= 0.45
              ? nextCard
              : this.knobBody),
      knobIndicator:
          knobIndicator ??
          (switchedToLight ? nextPrimaryText : this.knobIndicator),
      faderTrack:
          faderTrack ??
          (switchedToLight && this.faderTrack.computeLuminance() <= 0.45
              ? nextInteractive
              : this.faderTrack),
      faderCap: faderCap ?? (switchedToLight ? nextPrimaryText : this.faderCap),
      meterGreen: meterGreen ?? this.meterGreen,
      meterYellow: meterYellow ?? this.meterYellow,
      meterRed: meterRed ?? this.meterRed,
      peerCursorColors: peerCursorColors ?? this.peerCursorColors,
      isHighContrastOled: isHighContrastOled ?? this.isHighContrastOled,
      customAccentColor: customAccentColor ?? this.customAccentColor,
    );
  }

  /// Playful, high-contrast Arcade Neon workstation theme (distinct from [nordicObsidian]).
  static const StudioThemeData arcadePop = StudioThemeData(
    mode: StudioThemeMode.arcadePop,
    background: Color(0xFF141129),
    surface: Color(0xFF1C1738),
    interactiveSurface: Color(0xFF2B2452),
    card: Color(0xFF231D45),
    border: Color(0xFF3F3573),
    divider: Color(0xFF302859),
    primaryText: Color(0xFFF8F6FF),
    secondaryText: Color(0xFFC4BDE8),
    mutedText: Color(0xFF9C94CC),
    accentCyan: Color(0xFF00F5D4),
    accentAmber: Color(0xFFFFD166),
    accentTeal: Color(0xFF06D6A0),
    accentLavender: Color(0xFFC77DFF),
    accentRose: Color(0xFFFF5C8A),
    accentEmerald: Color(0xFF2EF2A0),
    knobBody: Color(0xFF2E2759),
    knobIndicator: Color(0xFFFF5C8A),
    faderTrack: Color(0xFF100D22),
    faderCap: Color(0xFF00F5D4),
    meterGreen: Color(0xFF2EF2A0),
    meterYellow: Color(0xFFFFD166),
    meterRed: Color(0xFFFF5C8A),
    peerCursorColors: <Color>[
      Color(0xFF00F5D4),
      Color(0xFFFF5C8A),
      Color(0xFFFFD166),
      Color(0xFF2EF2A0),
      Color(0xFFC77DFF),
    ],
  );

  /// Default warm matte studio graphite workstation theme.
  static const StudioThemeData nordicObsidian = StudioThemeData(
    mode: StudioThemeMode.nordicObsidian,
    background: Color(0xFF161618),
    surface: Color(0xFF1E1E22),
    interactiveSurface: Color(0xFF2D2D34),
    card: Color(0xFF242429),
    border: Color(0xFF383841),
    divider: Color(0xFF2A2A31),
    primaryText: Color(0xFFF3F0EA),
    secondaryText: Color(0xFFC7C2B8),
    mutedText: Color(0xFFA19B90),
    accentCyan: Color(0xFF5BC0EB),
    accentAmber: Color(0xFFF4B942),
    accentTeal: Color(0xFF38D399),
    accentLavender: Color(0xFFB692F6),
    accentRose: Color(0xFFF06A54),
    accentEmerald: Color(0xFF38D399),
    knobBody: Color(0xFF18181B),
    knobIndicator: Color(0xFFF4B942),
    faderTrack: Color(0xFF111113),
    faderCap: Color(0xFFD6D1C7),
    meterGreen: Color(0xFF38D399),
    meterYellow: Color(0xFFF4B942),
    meterRed: Color(0xFFF06A54),
    peerCursorColors: <Color>[
      Color(0xFFF4B942),
      Color(0xFF5BC0EB),
      Color(0xFFF06A54),
      Color(0xFF38D399),
      Color(0xFFB692F6),
    ],
  );

  /// Obsidian Studio warm matte charcoal-obsidian workstation theme with phosphor amber accents.
  static const StudioThemeData abletonDark = StudioThemeData(
    mode: StudioThemeMode.abletonDark,
    background: Color(0xFF121110),
    surface: Color(0xFF1B1917),
    interactiveSurface: Color(0xFF24211D),
    card: Color(0xFF1F1C19),
    border: Color(0xFF322E28),
    divider: Color(0xFF26231F),
    primaryText: Color(0xFFF5F1E8),
    secondaryText: Color(0xFFC8C0B4),
    mutedText: Color(0xFF9D9589),
    accentCyan: Color(0xFF5AC8FA),
    accentAmber: Color(0xFFF5CF58),
    accentTeal: Color(0xFF34D399),
    accentLavender: Color(0xFFB794F4),
    accentRose: Color(0xFFE86A38),
    accentEmerald: Color(0xFF34D399),
    knobBody: Color(0xFF181614),
    knobIndicator: Color(0xFFF5CF58),
    faderTrack: Color(0xFF070707),
    faderCap: Color(0xFFF5CF58),
    meterGreen: Color(0xFF34D399),
    meterYellow: Color(0xFFF5CF58),
    meterRed: Color(0xFFE86A38),
    peerCursorColors: <Color>[
      Color(0xFFF5CF58),
      Color(0xFFE86A38),
      Color(0xFF5AC8FA),
      Color(0xFF34D399),
      Color(0xFFB794F4),
    ],
  );

  /// Daylight Studio high-contrast light workstation theme.
  static const StudioThemeData abletonLight = StudioThemeData(
    mode: StudioThemeMode.abletonLight,
    background: Color(0xFFD6D6D6),
    surface: Color(0xFFE2E2E2),
    interactiveSurface: Color(0xFFC8C8C8),
    card: Color(0xFFEDEDED),
    border: Color(0xFFAAAAAA),
    divider: Color(0xFFB8B8B8),
    primaryText: Color(0xFF1A1A1A),
    secondaryText: Color(0xFF3D3D3D),
    mutedText: Color(0xFF4F4F4F),
    accentCyan: Color(0xFF075985),
    accentAmber: Color(0xFF78350F),
    accentTeal: Color(0xFF064E3B),
    accentLavender: Color(0xFF4C1D95),
    accentRose: Color(0xFF881337),
    accentEmerald: Color(0xFF064E3B),
    knobBody: Color(0xFFB0B0B0),
    knobIndicator: Color(0xFF075985),
    faderTrack: Color(0xFFBEBEBE),
    faderCap: Color(0xFF6E6E6E),
    meterGreen: Color(0xFF047857),
    meterYellow: Color(0xFFB45309),
    meterRed: Color(0xFFB91C1C),
    peerCursorColors: <Color>[
      Color(0xFF0284C7),
      Color(0xFFD97706),
      Color(0xFF7C3AED),
      Color(0xFF059669),
      Color(0xFFE11D48),
    ],
  );

  /// Cyberpunk Synthwave midnight neon workstation theme.
  static const StudioThemeData cyberpunkSynthwave = StudioThemeData(
    mode: StudioThemeMode.cyberpunkSynthwave,
    background: Color(0xFF090014),
    surface: Color(0xFF130129),
    interactiveSurface: Color(0xFF220348),
    card: Color(0xFF1B023A),
    border: Color(0xFF430985),
    divider: Color(0xFF2C0458),
    primaryText: Color(0xFFF5E6FF),
    secondaryText: Color(0xFFD8B4FE),
    mutedText: Color(0xFFB784F7),
    accentCyan: Color(0xFF00F0FF),
    accentAmber: Color(0xFFFFE600),
    accentTeal: Color(0xFF05FFA1),
    accentLavender: Color(0xFFB026FF),
    accentRose: Color(0xFFFF007F),
    accentEmerald: Color(0xFF00FF66),
    knobBody: Color(0xFF2A085C),
    knobIndicator: Color(0xFF00F0FF),
    faderTrack: Color(0xFF0A0017),
    faderCap: Color(0xFF8B5CF6),
    meterGreen: Color(0xFF05FFA1),
    meterYellow: Color(0xFFFFE600),
    meterRed: Color(0xFFFF007F),
    peerCursorColors: <Color>[
      Color(0xFF00F0FF),
      Color(0xFFFF007F),
      Color(0xFFFFE600),
      Color(0xFF05FFA1),
      Color(0xFFB026FF),
    ],
  );

  /// Studio Vintage Slate console theme with warm amber meters.
  static const StudioThemeData studioVintage = StudioThemeData(
    mode: StudioThemeMode.studioVintage,
    background: Color(0xFF211A15),
    surface: Color(0xFF2C231D),
    interactiveSurface: Color(0xFF3D3128),
    card: Color(0xFF362B23),
    border: Color(0xFF5C493C),
    divider: Color(0xFF47382E),
    primaryText: Color(0xFFF3ECE2),
    secondaryText: Color(0xFFCEC1B0),
    mutedText: Color(0xFFA89987),
    accentCyan: Color(0xFFE09F3E),
    accentAmber: Color(0xFFF4A261),
    accentTeal: Color(0xFF84A98C),
    accentLavender: Color(0xFFB5838D),
    accentRose: Color(0xFFE56B6F),
    accentEmerald: Color(0xFF84A98C),
    knobBody: Color(0xFF42352B),
    knobIndicator: Color(0xFFF4A261),
    faderTrack: Color(0xFF1A1410),
    faderCap: Color(0xFF8C7E6D),
    meterGreen: Color(0xFF84A98C),
    meterYellow: Color(0xFFF4A261),
    meterRed: Color(0xFFE56B6F),
    peerCursorColors: <Color>[
      Color(0xFFF4A261),
      Color(0xFFE09F3E),
      Color(0xFFB5838D),
      Color(0xFF84A98C),
      Color(0xFFE56B6F),
    ],
  );
}

/// Central ChangeNotifier providing theme state and switching across the DAW.
class StudioThemeManager extends ChangeNotifier {
  StudioThemeManager({
    StudioThemeMode initialMode = StudioThemeMode.nordicObsidian,
    bool initialHighContrastOled = false,
    Color? initialAccentColor,
  }) : _currentMode = initialMode,
       _isHighContrastOled = initialHighContrastOled,
       _customAccentColor = initialAccentColor;

  StudioThemeMode _currentMode;
  bool _isHighContrastOled;
  Color? _customAccentColor;
  StudioThemeData? _rustHydratedSpec;

  StudioThemeMode get mode => _currentMode;
  bool get isHighContrastOled => _isHighContrastOled;
  Color get effectiveAccentColor =>
      _customAccentColor ??
      (_rustHydratedSpec ?? _currentMode.themeData).effectiveAccentColor;

  StudioThemeData get theme {
    var result = _rustHydratedSpec ?? _currentMode.themeData;
    if (_customAccentColor != null) {
      result = result.copyWith(
        customAccentColor: _customAccentColor,
        accentCyan: _customAccentColor,
        knobIndicator: _customAccentColor,
      );
    }
    if (_isHighContrastOled) {
      final wasLightBase = result.background.computeLuminance() > 0.45;
      const oledDefaults = StudioThemeData.nordicObsidian;
      final resolvedCyan =
          _customAccentColor ??
          (wasLightBase ? oledDefaults.accentCyan : result.accentCyan);
      result = result.copyWith(
        isHighContrastOled: true,
        background: const Color(0xFF000000),
        surface: const Color(0xFF050505),
        interactiveSurface: const Color(0xFF141414),
        card: const Color(0xFF0A0A0A),
        border: const Color(0xFF525252),
        divider: const Color(0xFF383838),
        primaryText: const Color(0xFFFFFFFF),
        secondaryText: const Color(0xFFE2E5EC),
        mutedText: const Color(0xFFB8BDC9),
        accentCyan: resolvedCyan,
        accentAmber:
            wasLightBase ? oledDefaults.accentAmber : result.accentAmber,
        accentTeal: wasLightBase ? oledDefaults.accentTeal : result.accentTeal,
        accentLavender:
            wasLightBase ? oledDefaults.accentLavender : result.accentLavender,
        accentRose: wasLightBase ? oledDefaults.accentRose : result.accentRose,
        accentEmerald:
            wasLightBase ? oledDefaults.accentEmerald : result.accentEmerald,
        knobBody: const Color(0xFF1E1E1E),
        knobIndicator: resolvedCyan,
        faderTrack: const Color(0xFF0D0D0D),
        faderCap: const Color(0xFFE2E5EC),
      );
    }
    return result;
  }

  /// Applies the authoritative `StudioThemePaletteSpec` received from the Rust data layer.
  void applyRustThemeSpec(Map<String, Object?> spec) {
    final hydrated = StudioThemeData.fromRustSpec(spec);
    if (_rustHydratedSpec == hydrated && _currentMode == hydrated.mode) return;
    _rustHydratedSpec = hydrated;
    _currentMode = hydrated.mode;
    notifyListeners();
  }

  void setMode(StudioThemeMode newMode) {
    if (_currentMode == newMode && _rustHydratedSpec == null) return;
    _rustHydratedSpec = null;
    _currentMode = newMode;
    notifyListeners();
  }

  void setTheme(StudioThemeMode newMode) => setMode(newMode);

  void setHighContrastOled(bool enabled) {
    if (_isHighContrastOled == enabled) return;
    _isHighContrastOled = enabled;
    notifyListeners();
  }

  void setAccentColor(Color? color) {
    if (_customAccentColor == color) return;
    _customAccentColor = color;
    notifyListeners();
  }

  /// Applies a [StudioThemeData] or [StudioThemeMode] preset and notifies all theme listeners.
  void applyPreset(Object preset) {
    if (preset is StudioThemeData) {
      if (preset == preset.mode.themeData &&
          preset.customAccentColor == null &&
          !preset.isHighContrastOled) {
        _rustHydratedSpec = null;
        _customAccentColor = null;
        _isHighContrastOled = false;
        _currentMode = preset.mode;
        notifyListeners();
        return;
      }
      _rustHydratedSpec = preset;
      _currentMode = preset.mode;
      _customAccentColor = preset.customAccentColor;
      _isHighContrastOled = preset.isHighContrastOled;
      notifyListeners();
      return;
    }
    if (preset is StudioThemeMode) {
      setMode(preset);
      return;
    }
    final String? name = switch (preset) {
      final Enum enumPreset => enumPreset.name,
      final String presetName => presetName,
      _ => null,
    };
    if (name != null && name.trim().isNotEmpty) {
      setMode(StudioThemeMode.fromName(name));
    }
  }
}

/// Top-level [InheritedWidget] propagating [StudioThemeData] across the entire DAW
/// in `< 1 frame` (`16 ms`) when the user switches themes in Preferences (`Track AA.1`).
class StudioThemeScope extends InheritedWidget {
  const StudioThemeScope({
    super.key,
    required this.theme,
    this.themeManager,
    required super.child,
  });

  final StudioThemeData theme;
  final StudioThemeManager? themeManager;

  /// Resolves the active [StudioThemeData] from the nearest ancestor [StudioThemeScope],
  /// falling back to [StudioThemeData.nordicObsidian] when outside a scope.
  static StudioThemeData of(BuildContext context) {
    if (!context.mounted || context.owner == null) {
      return StudioThemeData.nordicObsidian;
    }
    final scope =
        context.dependOnInheritedWidgetOfExactType<StudioThemeScope>();
    return scope?.theme ?? StudioThemeData.nordicObsidian;
  }

  /// Returns the nearest [StudioThemeScope], if any.
  static StudioThemeScope? maybeOf(BuildContext context) {
    if (!context.mounted || context.owner == null) return null;
    return context.dependOnInheritedWidgetOfExactType<StudioThemeScope>();
  }

  static StudioThemeData _presetToThemeData(StudioThemePreset preset) {
    for (final mode in StudioThemeMode.values) {
      if (mode.name == preset.name) {
        return mode.themeData;
      }
    }
    return StudioThemeData.nordicObsidian;
  }

  static bool _isLightTheme(StudioThemeData t) => t.isLight;

  /// Resolves the effective [StudioThemeData] from [context], reconciling any
  /// ancestor [StudioThemeScope], its [StudioThemeManager], an optional [explicit]
  /// theme, and an optional [fallbackPreset].
  static StudioThemeData resolveEffective(
    BuildContext context, {
    StudioThemePreset? fallbackPreset,
    StudioThemeData? explicit,
  }) {
    final fallback =
        fallbackPreset != null
            ? _presetToThemeData(fallbackPreset)
            : StudioThemeData.nordicObsidian;
    final scope = maybeOf(context);
    final scopedMgr = scope?.themeManager?.theme;
    final scoped = scope?.theme;

    if (explicit != null) {
      final mgrTheme =
          (scopedMgr != null &&
                  (_isLightTheme(scopedMgr) ||
                      scopedMgr != StudioThemeData.nordicObsidian))
              ? scopedMgr
              : explicit;
      if (!_isLightTheme(mgrTheme) &&
          scoped != null &&
          (_isLightTheme(scoped) || scoped.mode != mgrTheme.mode)) {
        return scoped;
      }
      return mgrTheme;
    }

    if (scopedMgr != null) {
      if (!_isLightTheme(scopedMgr) &&
          scoped != null &&
          (_isLightTheme(scoped) || scoped.mode != scopedMgr.mode)) {
        return scoped;
      }
      return scopedMgr;
    }

    return scoped ?? fallback;
  }

  @override
  bool updateShouldNotify(covariant StudioThemeScope oldWidget) {
    return oldWidget.theme != theme || oldWidget.themeManager != themeManager;
  }
}
