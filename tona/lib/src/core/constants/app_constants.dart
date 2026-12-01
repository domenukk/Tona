import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

/// Centralized constants for Tona.
///
/// Enforces zero inline magic numbers, zero stringly-typed keys, and calm,
/// understated studio typography with flat divider hierarchy.
abstract final class AppConstants {
  /// Application title displayed in window headers and top bars.
  static const String appTitle = 'Tona';

  /// Persistent local storage keys for stable collaborative peer identity across reloads.
  static const String storagePeerIdKey = 'tona.collab.peer_id';
  static const String storagePeerNameKey = 'tona.collab.peer_name';
  static const String storagePeerColorKey = 'tona.collab.peer_color';

  /// Canonical registered monospace font family across widgets and golden tests (`Track AQ.1`).
  static const String monoFontFamily = 'RobotoMono';

  /// Idle master loudness readout displayed when signal is below the LUFS gate (`<= -69.0 LUFS`).
  static const String idleLufsReadout = '— LUFS';

  /// Canonical default auto-filter cutoff frequency in Hz matching Rust `DEFAULT_AUTO_FILTER_CUTOFF_HZ`.
  static const double defaultAutoFilterCutoffHz = 1200.0;

  /// Canonical HTTP/WebSocket port for local `tona-server` instances.
  static const int defaultServerPort = 8089;

  /// Standard HTTP `Authorization` header name attached to authenticated server calls.
  static const String headerAuthorization = 'Authorization';

  /// Bearer prefix used for `Authorization: Bearer <token>` HTTP headers.
  static const String headerBearerPrefix = 'Bearer ';

  /// Canonical WebSocket/URL query parameter carrying an optional API auth token.
  static const String queryParamAuthToken = 'auth_token';

  /// Secondary startup/WebSocket query parameter alias accepted by `tona-server`.
  static const String queryParamToken = 'token';

  /// Preferences label for the optional device-local collaborative server auth token.
  static const String collabAuthTokenFieldLabel = 'Server API Auth Token';

  /// Canonical widget key for the obscured collaborative server auth token `TextFormField`.
  static const ValueKey<String> prefCollabAuthTokenFieldKey = ValueKey<String>(
    'pref_textfield_Server API Auth Token',
  );

  /// Canonical parameter suffixes corresponding to the 7 default automation lanes
  /// (`Cutoff`, `Resonance`, `Volume`, `Pan`, `Drive`, `Reverb Mix`, `Master Tempo`).
  static const List<String> defaultAutomationLaneParams = <String>[
    'cutoff',
    'res',
    'gain',
    'pan',
    'drive',
    'mix',
    'bpm',
  ];

  static bool _hasHttpOrigin(Uri uri) =>
      (uri.scheme == 'http' || uri.scheme == 'https') && uri.host.isNotEmpty;

  /// Returns `true` when [rawUrl] is empty or matches the legacy `:8089` loopback default.
  static bool isLegacyDefaultServerUrl(String? rawUrl) {
    if (rawUrl == null) return true;
    var trimmed = rawUrl.trim();
    while (trimmed.endsWith('/')) {
      trimmed = trimmed.substring(0, trimmed.length - 1);
    }
    if (trimmed.isEmpty) return true;
    final lower = trimmed.toLowerCase();
    return lower == 'http://127.0.0.1:$defaultServerPort' ||
        lower == 'http://localhost:$defaultServerPort' ||
        lower == 'ws://127.0.0.1:$defaultServerPort' ||
        lower == 'ws://localhost:$defaultServerPort';
  }

  /// Resolves the canonical HTTP server base URL from [baseUri] (or [Uri.base] when it has
  /// an `http`/`https` origin), falling back to loopback `:8089` in native non-web contexts.
  static String resolveServerBaseUrl({Uri? baseUri}) {
    final base = baseUri ?? Uri.base;
    if (_hasHttpOrigin(base)) {
      final portPart = base.hasPort ? ':${base.port}' : '';
      return '${base.scheme}://${base.host}$portPart';
    }
    return 'http://127.0.0.1:$defaultServerPort';
  }

  /// Resolves the canonical WebSocket base URL from [baseUri] (or [Uri.base] when it has
  /// an `http`/`https` origin), mapping `https` -> `wss` and `http` -> `ws`.
  static String resolveWsBaseUrl({Uri? baseUri}) {
    final base = baseUri ?? Uri.base;
    if (_hasHttpOrigin(base)) {
      final wsScheme = base.scheme == 'https' ? 'wss' : 'ws';
      final portPart = base.hasPort ? ':${base.port}' : '';
      return '$wsScheme://${base.host}$portPart';
    }
    return 'ws://127.0.0.1:$defaultServerPort';
  }

  /// Resolves [configuredUrl] against [baseUri] (or [Uri.base]), dynamically upgrading empty
  /// or legacy `:8089` loopback defaults when served from an active web origin while preserving
  /// genuinely customized URLs.
  static String resolveEffectiveServerHttpUrl(
    String? configuredUrl, {
    Uri? baseUri,
  }) {
    var trimmed = configuredUrl?.trim() ?? '';
    while (trimmed.endsWith('/')) {
      trimmed = trimmed.substring(0, trimmed.length - 1);
    }
    if (trimmed.isEmpty) {
      return resolveServerBaseUrl(baseUri: baseUri);
    }
    final base = baseUri ?? Uri.base;
    if (isLegacyDefaultServerUrl(trimmed) &&
        _hasHttpOrigin(base) &&
        (kIsWeb || base.port != defaultServerPort)) {
      return resolveServerBaseUrl(baseUri: base);
    }
    return trimmed;
  }

  /// Resolves WebSocket [configuredUrl] against [baseUri] (or [Uri.base]), dynamically upgrading
  /// empty or legacy `:8089` loopback defaults when served from an active web origin while
  /// preserving genuinely customized URLs.
  static String resolveEffectiveServerWsUrl(
    String? configuredUrl, {
    Uri? baseUri,
  }) {
    var trimmed = configuredUrl?.trim() ?? '';
    while (trimmed.endsWith('/')) {
      trimmed = trimmed.substring(0, trimmed.length - 1);
    }
    if (trimmed.isEmpty) {
      return resolveWsBaseUrl(baseUri: baseUri);
    }
    final base = baseUri ?? Uri.base;
    if (isLegacyDefaultServerUrl(trimmed) &&
        _hasHttpOrigin(base) &&
        (kIsWeb || base.port != defaultServerPort)) {
      return resolveWsBaseUrl(baseUri: base);
    }
    return trimmed;
  }

  /// Converts an HTTP(S) or WS(S) server base URL into its canonical `ws://` or `wss://` counterpart.
  static String deriveWsBaseUrlFromServerUrl(String rawUrl) {
    var trimmed = rawUrl.trim();
    while (trimmed.endsWith('/')) {
      trimmed = trimmed.substring(0, trimmed.length - 1);
    }
    if (trimmed.isEmpty) {
      return resolveWsBaseUrl();
    }
    final lower = trimmed.toLowerCase();
    if (lower.startsWith('https://')) {
      return 'wss://${trimmed.substring('https://'.length)}';
    }
    if (lower.startsWith('http://')) {
      return 'ws://${trimmed.substring('http://'.length)}';
    }
    if (lower.startsWith('wss://') || lower.startsWith('ws://')) {
      return trimmed;
    }
    return 'ws://$trimmed';
  }

  /// Extracts an optional initial server auth token from [baseUri] (or [Uri.base] on Web)
  /// query segments (`?auth_token=...` or `?token=...`) using RFC 3986 percent-decoding so
  /// Base64 `+` characters are never mangled into spaces, and never mutates share links.
  static String resolveInitialServerAuthToken({Uri? baseUri}) {
    final Uri? source = baseUri ?? (kIsWeb ? Uri.base : null);
    if (source == null || !source.hasQuery) return '';
    for (final String segment in source.query.split('&')) {
      String? rawVal;
      if (segment.startsWith('$queryParamAuthToken=')) {
        rawVal = segment.substring(queryParamAuthToken.length + 1);
      } else if (segment.startsWith('$queryParamToken=')) {
        rawVal = segment.substring(queryParamToken.length + 1);
      }
      if (rawVal != null) {
        try {
          final decoded = Uri.decodeComponent(rawVal).trim();
          if (decoded.isNotEmpty) return decoded;
        } on ArgumentError catch (err) {
          debugPrint('[AppConstants] Malformed auth token query segment: $err');
        }
      }
    }
    return '';
  }

  /// Default collaborative & AI Co-Producer server URL (dynamically resolves on Web).
  static String get defaultServerBaseUrl => resolveServerBaseUrl();

  /// Default WebSocket base URL for `#s=<hash>` collaborative sessions.
  static String get defaultWsBaseUrl => resolveWsBaseUrl();

  /// Default audio sample rate in Hz for the native Rust `AudioRuntime`.
  static const double defaultSampleRate = 44100.0;

  /// Number of stereo frames rendered per 60 FPS telemetry tick (`~735` frames @ 44.1 kHz).
  static const int telemetryFramesPerTick = 735;

  /// Telemetry refresh interval (`16 ms` = ~60 FPS).
  static const Duration telemetryTickInterval = Duration(milliseconds: 16);

  /// Minimum interactive touch target dimension in logical pixels (`48.0 dp`).
  static const double minTouchTargetSize = 48.0;

  /// Compact touch pill height in logical pixels (`38.0 dp`).
  static const double compactPillHeight = 38.0;

  /// Top transport & session header bar height (`56.0 dp`).
  static const double topBarHeight = 56.0;

  /// Canonical 1:1 row-aligned header height shared by `InPlaceArrangementMixer` and `CenterArrangementTimeline` (`28.0 dp`).
  static const double arrangementHeaderHeight = 28.0;

  /// Canonical 1:1 row-aligned track row height shared by `InPlaceArrangementMixer` and `CenterArrangementTimeline` (`56.0 dp`).
  static const double arrangementTrackRowHeight = 56.0;

  /// Live 60 FPS telemetry visualizer bar height (`88.0 dp`).
  static const double visualizerBarHeight = 88.0;

  /// Bottom workbench tab strip height (`46.0 dp`).
  static const double workbenchTabStripHeight = 46.0;

  /// Touch autocomplete bar height (`36.0 dp`).
  static const double autocompleteBarHeight = 36.0;

  /// In-code value touch ribbon height (`76.0 dp`).
  static const double inCodeValueRibbonHeight = 76.0;

  /// AI Co-Producer drawer width on desktop/tablet viewports (`380.0 dp`).
  static const double coProducerDrawerWidth = 380.0;

  /// Responsive breakpoint below which the studio switches to single-column layout.
  static const double splitViewBreakpointWidth = 980.0;

  /// Hairline divider thickness (`1.0 dp`).
  static const double dividerThickness = 1.0;

  /// Standard horizontal padding (`14.0 dp`).
  static const double horizontalPadding = 14.0;

  /// Standard vertical padding (`10.0 dp`).
  static const double verticalPadding = 10.0;

  /// Candidate relative and workspace paths for loading `tonalang` native cdylib via `dart:ffi`.
  static const List<String> desktopLibrarySearchPaths = <String>[
    // Windows (`tonalang.dll`)
    '../target/release/tonalang.dll',
    '../target/debug/tonalang.dll',
    'target/release/tonalang.dll',
    'target/debug/tonalang.dll',
    '../target/release/deps/tonalang.dll',
    '../target/debug/deps/tonalang.dll',
    'target/release/deps/tonalang.dll',
    'target/debug/deps/tonalang.dll',
    'tonalang.dll',
    // macOS (`libtonalang.dylib`)
    '../target/release/libtonalang.dylib',
    '../target/debug/libtonalang.dylib',
    'target/release/libtonalang.dylib',
    'target/debug/libtonalang.dylib',
    '../target/release/deps/libtonalang.dylib',
    '../target/debug/deps/libtonalang.dylib',
    'target/release/deps/libtonalang.dylib',
    'target/debug/deps/libtonalang.dylib',
    'libtonalang.dylib',
    // Linux (`libtonalang.so`)
    '../target/release/libtonalang.so',
    '../target/debug/libtonalang.so',
    'target/release/libtonalang.so',
    'target/debug/libtonalang.so',
    '../target/release/deps/libtonalang.so',
    '../target/debug/deps/libtonalang.so',
    'target/release/deps/libtonalang.so',
    'target/debug/deps/libtonalang.so',
    'libtonalang.so',
  ];

  /// Default starter Tona composition loaded on launch (synchronized with Rust `DEFAULT_INITIAL_SCRIPT`).
  static const String defaultStarterScript = '''
bpm: 128
root: C3
scale: #minor

macro filter = 0.65 { lead.cutoff: 3khz..14khz }
macro space  = 0.5 { lead.chorus.mix: 0.2..0.5 }
macro drive  = 0.45 { lead.drive: 0.1..0.4 }
macro pump   = 0.6 { kick.punch: 0.4..0.7 }

kick  = Drum(#kick, punch: 0.56, gain: 0.72)
snare = Drum(#snare, snap: 0.4, gain: 0.52)
hat = Drum(
    #hat_closed,
    brightness: 8.6khz,
    decay: 80ms,
    tone: 0.7,
    spread: 0.85,
    gain: 0.7,
)
clap = Drum(#clap, gain: 0.6).reverb(mode: #plate, mix: 0.32)
sub = PolySynth(
    waveform: #sine,
    cutoff: 145hz,
    drive: 0.2,
    gain: 0.48,
)
    .compress(sidechain: kick, ratio: 5, thresh: -18db)
lead = PolySynth(
    waveform: #supersaw,
    waveform_secondary: #pulse,
    osc_mix: 0.4,
    fm_amount: 0.34,
    unison: 0.9,
    detune: 0.13,
    cutoff: 12.5khz,
    drive: 0.22,
    gain: 0.78,
)
    .chorus(mode: #ensemble, mix: 0.44)
    .width(1.36)

#intro 4bars {
    kick [X _ _ _  x _ _ _  X _ _ _  x _ _ _]
    hat  [_ _ x _  _ _ X _  _ _ x _  _ _ x*2 _]
    clap [x(3, 8)]
    sub  [C2@0.9 _ C2@0.7 _  Eb2 _ G2@0.7 _]
    lead [C4@0.9 Eb4@0.7 G4 Bb4  G4 Eb4@0.7 C4 G3@0.6]
}

#drop 4bars {
    kick  [X _ _ _  X _ _ _  X _ _ _  X _ x _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ x*2 x*4]
    hat   [x o X o  x o x*2 _  x o X o  x o x*2 _]
    clap  [x(3, 8)]
    sub   [C2@0.95 C2@0.7 Eb2 C2  F2@0.9 F2 G2 Bb1@0.7]
    lead  [C5@0.9 Bb4@0.7 G4 Eb4  F4@0.9 G4 Eb4 C4@0.7]
}

song {
    #intro
    #drop
}
''';

  // ---------------------------------------------------------------------------
  // Arcade Pop Studio Palette (High-Contrast Color-Coded Synth Aesthetic)
  // ---------------------------------------------------------------------------

  /// Deep indigo-slate chassis background (`#0E101D`).
  static const Color workbenchBackground = Color(0xFF0E101D);

  /// Tactile module surface / editor canvas (`#15182B`).
  static const Color canvasSurface = Color(0xFF15182B);

  /// Elevated control deck and toolbar header (`#1A1E36`).
  static const Color toolbarSurface = Color(0xFF1A1E36);

  /// Keycap surface for interactive buttons/pads (`#212642`).
  static const Color interactiveSurface = Color(0xFF212642);

  /// Active pressed/selected keycap surface (`#2C3359`).
  static const Color activeSurface = Color(0xFF2C3359);

  /// Subtle hairline divider (`#262C4D`).
  static const Color subtleDivider = Color(0xFF262C4D);

  /// Crisp cool-white primary text (`#F4F6FF`).
  static const Color primaryText = Color(0xFFF4F6FF);

  /// Luminous periwinkle label text (`#B6BFE0`).
  static const Color secondaryText = Color(0xFFB6BFE0);

  /// Quiet indigo-slate markings & line-number text (`#6C76A1`).
  static const Color mutedText = Color(0xFF6C76A1);

  /// Electric Cyan (primary encoder knob & synth highlight) (`#00E5FF`).
  static const Color accentCyan = Color(0xFF00E5FF);

  /// Sunshine Gold (secondary encoder knob, melody & velocity) (`#FFBE0B`).
  static const Color accentAmber = Color(0xFFFFBE0B);

  /// Mint Emerald (`#00F59B`).
  static const Color accentTeal = Color(0xFF00F59B);

  /// Electric Violet (`#B565FF`).
  static const Color accentLavender = Color(0xFFB565FF);

  /// Vibrant Arcade Coral (`#FF4D6D`).
  static const Color accentRose = Color(0xFFFF4D6D);

  /// Semantic alias for coral/punch-in accent (`#FF4D6D`).
  static const Color accentCoral = accentRose;

  /// Mint Studio Green (active running state, clean compile) (`#00F59B`).
  static const Color statusGreen = Color(0xFF00F59B);

  /// Sunshine Caution Gold (`#FFBE0B`).
  static const Color statusWarning = Color(0xFFFFBE0B);

  /// Vibrant Alarm Coral (`#FF4D6D`).
  static const Color statusError = Color(0xFFFF4D6D);

  // ---------------------------------------------------------------------------
  // Widget Test Keys (Centralized Strongly-Typed Key Constants)
  // ---------------------------------------------------------------------------

  static const Key playPauseButtonKey = Key('studio_play_pause_button');
  static const Key stopButtonKey = Key('studio_stop_button');
  static const Key evaluateButtonKey = Key('studio_evaluate_button');
  static const Key formatCodeButtonKey = Key('studio_format_code_button');
  static const Key presetSelectorPillKey = Key('studio_preset_selector_pill');
  static const Key sessionHashPillKey = Key('studio_session_hash_pill');
  static const Key toggleCoProducerButtonKey = Key(
    'studio_toggle_inspector_drawer_button',
  );
  static const Key statusBannerStripKey = Key('studio_status_banner_strip');
  static const Key codeEditorTextFieldKey = Key(
    'studio_code_editor_text_field',
  );
  static const Key inCodeValueRibbonKey = Key('studio_in_code_value_ribbon');
  static const Key inCodeFilterToggleKey = Key('studio_in_code_filter_toggle');
  static const Key touchAutocompleteBarKey = Key(
    'studio_touch_autocomplete_bar',
  );
  static const Key liveVisualizerBarKey = Key('studio_live_visualizer_bar');
  static const Key pianoRollCanvasKey = Key('studio_piano_roll_canvas');
  static const Key scaleLockToggleKey = Key('studio_scale_lock_toggle');
  static const Key velocityLaneCanvasKey = Key('studio_velocity_lane_canvas');
  static const Key drumMatrixGridKey = Key('studio_drum_matrix_grid');
  static const Key sectionArrangerListKey = Key('studio_section_arranger_list');
  static const Key fxChainAndPunchInPanelKey = Key(
    'studio_fx_chain_and_punch_in_panel',
  );
  static const Key punchInIntensitySliderKey = Key(
    'studio_punch_in_intensity_slider',
  );
  static const Key moduleLibraryBrowserKey = Key(
    'studio_module_library_browser',
  );
  static const Key moduleSearchFieldKey = Key('studio_module_search_field');
  static const Key coProducerDrawerKey = Key('studio_coproducer_drawer');
  static const Key coProducerPromptFieldKey = Key(
    'studio_coproducer_prompt_field',
  );
  static const Key coProducerSendButtonKey = Key(
    'studio_coproducer_send_button',
  );
  static const Key coProducerApplyCodeButtonKey = Key(
    'studio_coproducer_apply_code_button',
  );
  static const Key preferencesButtonKey = Key('studio_preferences_button');
  static const Key inPlaceMixerToggleKey = Key('studio_in_place_mixer_toggle');
  static const Key trackFileTabStripKey = Key('studio_track_file_tab_strip');
  static const Key infoViewHudKey = Key('studio_info_view_hud');
  static const Key topBarMasterMeterKey = Key('top_bar_master_meter');
}
