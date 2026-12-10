import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../constants/app_constants.dart';
import '../store/studio_preferences_store.dart';
import 'audio_input_route.dart';

export '../input/keymap_models.dart';
export '../store/studio_preferences_store.dart'
    show
        DeviceConfig,
        UserPrefs,
        ProjectPrefs,
        StudioEditorConfig,
        kDefaultLocalAgentEndpointUrl;
export 'audio_input_route.dart';

part 'studio_preferences_sections_part.dart';
part 'studio_preferences_composite_part.dart';

/// Available audio drivers across supported operating systems.
enum AudioDriverKind {
  aaudio('AAudio', 'Android Low-Latency Pro-Audio Engine', false),
  alsa('ALSA', 'Advanced Linux Sound Architecture (Direct Kernel PCM)', false),
  pipeWire(
    'PipeWire',
    'Modern Linux Audio Server with Pro-Audio Realtime Mode',
    false,
  ),
  jack(
    'JACK',
    'JACK Audio Connection Kit for Low-Latency Graph Routing',
    false,
  ),
  coreAudio(
    'CoreAudio',
    'Apple Low-Latency Audio Engine with Aggregate Devices',
    false,
  ),
  wasapi('WASAPI', 'Windows Audio Session API (Shared & Exclusive)', false),
  asio(
    'ASIO',
    'Audio Stream Input/Output for Windows Studio Interfaces',
    false,
  ),
  webAudio(
    'WebAudio Worklet',
    'High-Performance WebAudio AudioWorklet Node (Browser)',
    true,
  );

  const AudioDriverKind(this.displayName, this.description, this.isWebNative);

  final String displayName;
  final String description;
  final bool isWebNative;

  /// Returns the selectable audio backends supported on [platform] (or Web).
  static List<AudioDriverKind> choicesForPlatform({
    required bool isWeb,
    required TargetPlatform platform,
  }) {
    if (isWeb) {
      return const <AudioDriverKind>[AudioDriverKind.webAudio];
    }
    return switch (platform) {
      TargetPlatform.android => const <AudioDriverKind>[AudioDriverKind.aaudio],
      TargetPlatform.iOS || TargetPlatform.macOS => const <AudioDriverKind>[
        AudioDriverKind.coreAudio,
      ],
      TargetPlatform.windows => const <AudioDriverKind>[
        AudioDriverKind.wasapi,
        AudioDriverKind.asio,
      ],
      TargetPlatform.linux || TargetPlatform.fuchsia => const <AudioDriverKind>[
        AudioDriverKind.pipeWire,
        AudioDriverKind.alsa,
        AudioDriverKind.jack,
      ],
    };
  }

  static AudioDriverKind fromString(String raw) {
    for (final driver in AudioDriverKind.values) {
      if (driver.name.toLowerCase() == raw.toLowerCase() ||
          driver.displayName.toLowerCase() == raw.toLowerCase()) {
        return driver;
      }
    }
    return AudioDriverKind.webAudio;
  }
}

/// Rotary knob drag interaction modes.
enum KnobDragMode {
  verticalLinear(
    'Vertical Linear',
    'Drag up to increase, down to decrease (Studio Standard)',
  ),
  circular(
    'Circular Angular',
    'Drag along the knob perimeter arc (Hardware Dial)',
  ),
  horizontalLinear(
    'Horizontal Linear',
    'Drag right to increase, left to decrease',
  );

  const KnobDragMode(this.displayName, this.description);

  static const KnobDragMode vertical = KnobDragMode.verticalLinear;
  static const KnobDragMode linear = KnobDragMode.horizontalLinear;

  final String displayName;
  final String description;
}

/// UI vector animation frame rate targets.
enum FrameRateTarget {
  fps30('30 FPS (Power Saver)', 30),
  fps60('60 FPS (Studio Standard)', 60),
  fps120('120 FPS (ProMotion / Hi-Hz Displays)', 120),
  unlimited('Unlimited (V-Sync Unlocked)', 240);

  const FrameRateTarget(this.displayName, this.targetFps);

  final String displayName;
  final int targetFps;
}

/// Elastic audio warp algorithms.
enum WarpAlgorithm {
  beats(
    'Beats',
    'Optimized for rhythmic percussive material with transient slice preservation',
  ),
  tones(
    'Tones',
    'Granular stretching for mono tonal instruments (bass, solo vocals)',
  ),
  texture(
    'Texture',
    'Polyphonic granular algorithm with randomized grain diffusion',
  ),
  rePitch('Re-Pitch', 'Tape-style varispeed pitch/time coupled transposition'),
  complex('Complex', 'General-purpose polyphonic frequency-domain stretching'),
  complexPro(
    'Complex Pro',
    'Phase vocoder with formant envelope preservation for natural vocals',
  );

  const WarpAlgorithm(this.displayName, this.description);

  final String displayName;
  final String description;
}

/// Built-in studio color theme presets.
enum StudioThemePreset {
  nordicObsidian(
    'Nordic Indigo',
    'Deep indigo-obsidian dark workstation with color-coded synth controls',
    Color(0xFF0E101D),
    AppConstants.accentCyan,
    AppConstants.accentLavender,
  ),
  arcadePop(
    'Arcade Neon',
    'Playful high-contrast coral, aqua, gold, mint, and violet controls',
    Color(0xFF141129),
    Color(0xFF00F5D4),
    Color(0xFFFF5C8A),
  ),
  abletonLight(
    'Daylight Studio',
    'High-visibility daylight grey workstation with warm amber accents',
    Color(0xFFD8D8D8),
    Color(0xFFFF764D),
    Color(0xFF4A90E2),
  ),
  abletonDark(
    'Obsidian Studio',
    'Matte charcoal dark workstation with warm amber controls',
    Color(0xFF1E1E1E),
    Color(0xFFE58B3A),
    Color(0xFF50E3C2),
  ),
  cyberpunkSynthwave(
    'Cyberpunk Synthwave',
    'Neon magenta and cyan over midnight violet abyss',
    Color(0xFF12072B),
    Color(0xFFFF007F),
    Color(0xFF00F0FF),
  ),
  studioVintage(
    'Studio Vintage Slate',
    'Warm analog console slate with vintage amber meters',
    Color(0xFF1A1D20),
    Color(0xFFFFB300),
    Color(0xFF4DD0E1),
  );

  const StudioThemePreset(
    this.displayName,
    this.description,
    this.backgroundColor,
    this.accentColor,
    this.secondaryColor,
  );

  final String displayName;
  final String description;
  final Color backgroundColor;
  final Color accentColor;
  final Color secondaryColor;

  /// Alias for [StudioThemePreset.abletonDark].
  static const StudioThemePreset abletonModernDark =
      StudioThemePreset.abletonDark;

  /// Resolves an enum key, snake_case id, display title, or legacy preset name.
  static StudioThemePreset fromName(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return StudioThemePreset.nordicObsidian;
    for (final preset in StudioThemePreset.values) {
      if (preset.name == trimmed || preset.displayName == trimmed) {
        return preset;
      }
    }
    final compact = trimmed
        .toLowerCase()
        .replaceAll(' ', '')
        .replaceAll('_', '')
        .replaceAll('-', '');
    for (final preset in StudioThemePreset.values) {
      final normName = preset.name.toLowerCase();
      final normDisplay = preset.displayName.toLowerCase().replaceAll(' ', '');
      if (compact == normName || compact == normDisplay) {
        return preset;
      }
    }
    if (compact.contains('arcade') ||
        compact.contains('opxy') ||
        compact.contains('koii') ||
        compact.contains('ko2')) {
      return StudioThemePreset.arcadePop;
    }
    if (compact.contains('daylight') ||
        compact.contains('classiclight') ||
        compact == 'livelight' ||
        compact == 'abletonlight') {
      return StudioThemePreset.abletonLight;
    }
    if (compact == 'obsidianstudio' ||
        compact.contains('graphite') ||
        compact.contains('charcoal') ||
        compact.contains('moderndark') ||
        compact == 'livedark' ||
        compact == 'abletondark') {
      return StudioThemePreset.abletonDark;
    }
    if (compact.contains('synthwave') || compact.contains('cyberpunk')) {
      return StudioThemePreset.cyberpunkSynthwave;
    }
    if (compact.contains('vintage') || compact.contains('warmanalog')) {
      return StudioThemePreset.studioVintage;
    }
    if (compact.contains('nordic') || compact.contains('op1')) {
      return StudioThemePreset.nordicObsidian;
    }
    return StudioThemePreset.nordicObsidian;
  }
}

/// Canonical default brand-free keymap profile display name.
const String kDefaultStudioKeymapProfile = 'Studio Live';

/// Migrates legacy serialized DAW keymap profile names to brand-free labels
/// while preserving `'Default'`, `'Tona Pro'`, and custom user profile names.
String migrateStudioKeymapProfileLabel(String? raw) {
  final trimmed = (raw ?? '').trim();
  if (trimmed.isEmpty) return kDefaultStudioKeymapProfile;
  final compact = trimmed
      .toLowerCase()
      .replaceAll(' ', '')
      .replaceAll('_', '')
      .replaceAll('-', '');
  return switch (compact) {
    'ableton' ||
    'abletonlive' ||
    'abletonlive12' ||
    'abletonlive12match' ||
    'studiolive' ||
    'studiolivematch' => kDefaultStudioKeymapProfile,
    'bitwig' ||
    'bitwigstudio' ||
    'bitwigstudio5' ||
    'bitwigstudio5match' ||
    'modulargrid' ||
    'modulargridmatch' => 'Modular Grid',
    'logic' ||
    'logicpro' ||
    'logicpro11' ||
    'logicpro11match' ||
    'linearcomposer' ||
    'linearcomposermatch' => 'Linear Composer',
    'fl' ||
    'flstudio' ||
    'flstudio24' ||
    'flstudio24match' ||
    'patternstudio' ||
    'patternstudiomatch' => 'Pattern Studio',
    'protools' ||
    'protoolsmatch' ||
    'broadcastpost' ||
    'broadcastpostmatch' => 'Broadcast Post',
    'default' || 'defaultprofile' => 'Default',
    'tona' || 'tonapro' => 'Tona Pro',
    _ => trimmed,
  };
}

/// Display and Input settings.
class DisplayAndInputPreferences {
  const DisplayAndInputPreferences({
    this.uiScale = 1.0,
    this.knobDragMode = KnobDragMode.verticalLinear,
    this.enableTouchGestures = true,
    this.doubleClickResetToDefault = true,
    this.useTabKeyNavigation = true,
    this.frameRate = FrameRateTarget.fps60,
    this.enableHardwareAcceleration = true,
    this.keymapProfile = kDefaultStudioKeymapProfile,
  });

  final double uiScale;
  final KnobDragMode knobDragMode;
  final bool enableTouchGestures;
  final bool doubleClickResetToDefault;
  final bool useTabKeyNavigation;
  final FrameRateTarget frameRate;
  final bool enableHardwareAcceleration;
  final String keymapProfile;

  DisplayAndInputPreferences copyWith({
    double? uiScale,
    KnobDragMode? knobDragMode,
    bool? enableTouchGestures,
    bool? doubleClickResetToDefault,
    bool? useTabKeyNavigation,
    FrameRateTarget? frameRate,
    bool? enableHardwareAcceleration,
    String? keymapProfile,
  }) {
    return DisplayAndInputPreferences(
      uiScale: uiScale ?? this.uiScale,
      knobDragMode: knobDragMode ?? this.knobDragMode,
      enableTouchGestures: enableTouchGestures ?? this.enableTouchGestures,
      doubleClickResetToDefault:
          doubleClickResetToDefault ?? this.doubleClickResetToDefault,
      useTabKeyNavigation: useTabKeyNavigation ?? this.useTabKeyNavigation,
      frameRate: frameRate ?? this.frameRate,
      enableHardwareAcceleration:
          enableHardwareAcceleration ?? this.enableHardwareAcceleration,
      keymapProfile: keymapProfile ?? this.keymapProfile,
    );
  }

  Map<String, dynamic> toJson() => {
    'ui_scale': uiScale,
    'knob_drag_mode': knobDragMode.name,
    'enable_touch_gestures': enableTouchGestures,
    'double_click_reset_to_default': doubleClickResetToDefault,
    'use_tab_key_navigation': useTabKeyNavigation,
    'frame_rate': frameRate.name,
    'enable_hardware_acceleration': enableHardwareAcceleration,
    'keymap_profile': keymapProfile,
  };

  factory DisplayAndInputPreferences.fromJson(Map<String, dynamic> json) {
    return DisplayAndInputPreferences(
      uiScale: (json['ui_scale'] as num?)?.toDouble() ?? 1.0,
      knobDragMode: KnobDragMode.values.firstWhere(
        (e) => e.name == json['knob_drag_mode'],
        orElse: () => KnobDragMode.verticalLinear,
      ),
      enableTouchGestures: json['enable_touch_gestures'] as bool? ?? true,
      doubleClickResetToDefault:
          json['double_click_reset_to_default'] as bool? ?? true,
      useTabKeyNavigation: json['use_tab_key_navigation'] as bool? ?? true,
      frameRate: FrameRateTarget.values.firstWhere(
        (e) => e.name == json['frame_rate'],
        orElse: () => FrameRateTarget.fps60,
      ),
      enableHardwareAcceleration:
          json['enable_hardware_acceleration'] as bool? ?? true,
      keymapProfile: migrateStudioKeymapProfileLabel(
        json['keymap_profile'] as String?,
      ),
    );
  }
}

/// Theme & Colors settings.
class ThemeAndColorPreferences {
  const ThemeAndColorPreferences({
    this.themePreset = StudioThemePreset.nordicObsidian,
    this.highContrastText = false,
    this.trackColorAutoCycle = true,
  });

  final StudioThemePreset themePreset;
  final bool highContrastText;
  final bool trackColorAutoCycle;

  ThemeAndColorPreferences copyWith({
    StudioThemePreset? themePreset,
    bool? highContrastText,
    bool? trackColorAutoCycle,
  }) {
    return ThemeAndColorPreferences(
      themePreset: themePreset ?? this.themePreset,
      highContrastText: highContrastText ?? this.highContrastText,
      trackColorAutoCycle: trackColorAutoCycle ?? this.trackColorAutoCycle,
    );
  }

  Map<String, dynamic> toJson() => {
    'theme_preset': themePreset.name,
    'high_contrast_text': highContrastText,
    'track_color_auto_cycle': trackColorAutoCycle,
  };

  factory ThemeAndColorPreferences.fromJson(Map<String, dynamic> json) {
    final rawPreset = json['theme_preset'];
    return ThemeAndColorPreferences(
      themePreset:
          rawPreset is String
              ? StudioThemePreset.fromName(rawPreset)
              : StudioThemePreset.nordicObsidian,
      highContrastText: json['high_contrast_text'] as bool? ?? false,
      trackColorAutoCycle: json['track_color_auto_cycle'] as bool? ?? true,
    );
  }
}

/// Audio Engine I/O and buffer settings.
typedef AudioPreferences = AudioEnginePreferences;

class AudioEnginePreferences {
  const AudioEnginePreferences({
    this.driver = AudioDriverKind.webAudio,
    this.sampleRate = 48000,
    this.bufferSize = 128,
    this.exclusiveMode = true,
    this.use64BitSumming = true,
    this.inputChannelCount = 4,
    this.inputRoute = AudioInputRoute.defaultStereo,
    this.trackInputRoutes = const <String, AudioInputRoute>{},
    this.loadedWasmPlugins = const <WasmDspPluginDescriptor>[],
    this.enabledInputChannels = const [true, true, false, false],
    this.enabledOutputChannels = const [true, true, true, true],
    this.channelRoutingMatrix = const <String>{'0_0', '1_1', '2_2', '3_3'},
  });

  final AudioDriverKind driver;
  final int sampleRate;
  final int bufferSize;
  final bool exclusiveMode;
  final bool use64BitSumming;
  final int inputChannelCount;
  final AudioInputRoute inputRoute;
  final Map<String, AudioInputRoute> trackInputRoutes;
  final List<WasmDspPluginDescriptor> loadedWasmPlugins;
  final List<bool> enabledInputChannels;
  final List<bool> enabledOutputChannels;
  final Set<String> channelRoutingMatrix;

  /// Enumerates all selectable stereo pairs (`1/2`, `3/4`, ...) and mono channels (`1..N`).
  List<AudioInputRoute> get availableInputRoutes =>
      AudioInputRoute.enumerateForInterface(inputChannelCount);

  /// Calculates round-trip latency in milliseconds based on buffer size and sample rate.
  double get roundTripLatencyMs => (bufferSize / sampleRate) * 1000.0 * 2.0;

  AudioEnginePreferences copyWith({
    AudioDriverKind? driver,
    int? sampleRate,
    int? bufferSize,
    bool? exclusiveMode,
    bool? use64BitSumming,
    int? inputChannelCount,
    AudioInputRoute? inputRoute,
    Map<String, AudioInputRoute>? trackInputRoutes,
    List<WasmDspPluginDescriptor>? loadedWasmPlugins,
    List<bool>? enabledInputChannels,
    List<bool>? enabledOutputChannels,
    Set<String>? channelRoutingMatrix,
  }) {
    return AudioEnginePreferences(
      driver: driver ?? this.driver,
      sampleRate: sampleRate ?? this.sampleRate,
      bufferSize: bufferSize ?? this.bufferSize,
      exclusiveMode: exclusiveMode ?? this.exclusiveMode,
      use64BitSumming: use64BitSumming ?? this.use64BitSumming,
      inputChannelCount: inputChannelCount ?? this.inputChannelCount,
      inputRoute: inputRoute ?? this.inputRoute,
      trackInputRoutes: trackInputRoutes ?? this.trackInputRoutes,
      loadedWasmPlugins: loadedWasmPlugins ?? this.loadedWasmPlugins,
      enabledInputChannels: enabledInputChannels ?? this.enabledInputChannels,
      enabledOutputChannels:
          enabledOutputChannels ?? this.enabledOutputChannels,
      channelRoutingMatrix: channelRoutingMatrix ?? this.channelRoutingMatrix,
    );
  }

  Map<String, dynamic> toJson() => {
    'driver': driver.name,
    'sample_rate': sampleRate,
    'buffer_size': bufferSize,
    'exclusive_mode': exclusiveMode,
    'use_64bit_summing': use64BitSumming,
    'input_channel_count': inputChannelCount,
    'input_route': inputRoute.shortSpec,
    'track_input_routes': <String, String>{
      for (final entry in trackInputRoutes.entries)
        entry.key: entry.value.shortSpec,
    },
    'loaded_wasm_plugins': <Map<String, dynamic>>[
      for (final plugin in loadedWasmPlugins) plugin.toJson(),
    ],
    'enabled_input_channels': enabledInputChannels,
    'enabled_output_channels': enabledOutputChannels,
    'channel_routing_matrix': channelRoutingMatrix.toList()..sort(),
  };

  factory AudioEnginePreferences.fromJson(Map<String, dynamic> json) {
    final parsedCount = ((json['input_channel_count'] as num?)?.toInt() ?? 4)
        .clamp(1, kMaxAudioInputChannels);
    final rawRoute = json['input_route'] as String?;
    final parsedRoute =
        (rawRoute != null ? AudioInputRoute.tryParse(rawRoute) : null) ??
        AudioInputRoute.defaultStereo;
    final rawTrackMap = json['track_input_routes'];
    final parsedTrackRoutes = <String, AudioInputRoute>{};
    if (rawTrackMap is Map<String, dynamic>) {
      for (final entry in rawTrackMap.entries) {
        final spec = entry.value;
        if (spec is String) {
          final r = AudioInputRoute.tryParse(spec);
          if (r != null) {
            parsedTrackRoutes[entry.key] = r;
          }
        }
      }
    }
    final rawPlugins = json['loaded_wasm_plugins'];
    final parsedPlugins = <WasmDspPluginDescriptor>[
      if (rawPlugins is List<dynamic>)
        for (final Object? item in rawPlugins)
          if (item is Map<String, dynamic>)
            WasmDspPluginDescriptor.fromJson(item),
    ];
    return AudioEnginePreferences(
      driver: AudioDriverKind.fromString(
        json['driver'] as String? ?? 'webAudio',
      ),
      sampleRate: json['sample_rate'] as int? ?? 48000,
      bufferSize: json['buffer_size'] as int? ?? 128,
      exclusiveMode: json['exclusive_mode'] as bool? ?? true,
      use64BitSumming: json['use_64bit_summing'] as bool? ?? true,
      inputChannelCount: parsedCount,
      inputRoute: parsedRoute,
      trackInputRoutes: Map<String, AudioInputRoute>.unmodifiable(
        parsedTrackRoutes,
      ),
      loadedWasmPlugins: List<WasmDspPluginDescriptor>.unmodifiable(
        parsedPlugins,
      ),
      enabledInputChannels:
          (json['enabled_input_channels'] as List<dynamic>?)
              ?.map((e) => e as bool)
              .toList() ??
          const [true, true, false, false],
      enabledOutputChannels:
          (json['enabled_output_channels'] as List<dynamic>?)
              ?.map((e) => e as bool)
              .toList() ??
          const [true, true, true, true],
      channelRoutingMatrix:
          (json['channel_routing_matrix'] as List<dynamic>?)
              ?.map((e) => e.toString())
              .toSet() ??
          const <String>{'0_0', '1_1', '2_2', '3_3'},
    );
  }
}

/// MIDI and Ableton Link synchronization settings.
class MidiAndLinkPreferences {
  const MidiAndLinkPreferences({
    this.enableAbletonLink = true,
    this.linkStartStopSync = true,
    this.enableMpe = true,
    this.sendMidiClock = false,
  });

  final bool enableAbletonLink;
  final bool linkStartStopSync;
  final bool enableMpe;
  final bool sendMidiClock;

  MidiAndLinkPreferences copyWith({
    bool? enableAbletonLink,
    bool? linkStartStopSync,
    bool? enableMpe,
    bool? sendMidiClock,
  }) {
    return MidiAndLinkPreferences(
      enableAbletonLink: enableAbletonLink ?? this.enableAbletonLink,
      linkStartStopSync: linkStartStopSync ?? this.linkStartStopSync,
      enableMpe: enableMpe ?? this.enableMpe,
      sendMidiClock: sendMidiClock ?? this.sendMidiClock,
    );
  }

  Map<String, dynamic> toJson() => {
    'enable_ableton_link': enableAbletonLink,
    'link_start_stop_sync': linkStartStopSync,
    'enable_mpe': enableMpe,
    'send_midi_clock': sendMidiClock,
  };

  factory MidiAndLinkPreferences.fromJson(Map<String, dynamic> json) =>
      MidiAndLinkPreferences(
        enableAbletonLink:
            (json['enable_tempo_link'] as bool?) ??
            (json['enable_ableton_link'] as bool?) ??
            true,
        linkStartStopSync: json['link_start_stop_sync'] as bool? ?? true,
        enableMpe: json['enable_mpe'] as bool? ?? true,
        sendMidiClock: json['send_midi_clock'] as bool? ?? false,
      );
}

/// File, `.tona` V3 Seekable Bundle, and Embedded Jujutsu (`jj`) VCS settings (`Tracks AN.1 & AO.1`).
class WorkspaceAndFilePreferences {
  const WorkspaceAndFilePreferences({
    this.bundleCompression = 'Zstd Level 3 (Fast)',
    this.autoSnapshotJjWorkingCopy = true,
    this.casDeduplicateSamples = true,
    this.zeroExtractionMmapStreaming = true,
    this.defaultProjectDirectory = '~/TonaProjects',
  });

  final String bundleCompression;
  final bool autoSnapshotJjWorkingCopy;
  final bool casDeduplicateSamples;
  final bool zeroExtractionMmapStreaming;
  final String defaultProjectDirectory;

  WorkspaceAndFilePreferences copyWith({
    String? bundleCompression,
    bool? autoSnapshotJjWorkingCopy,
    bool? casDeduplicateSamples,
    bool? zeroExtractionMmapStreaming,
    String? defaultProjectDirectory,
  }) {
    return WorkspaceAndFilePreferences(
      bundleCompression: bundleCompression ?? this.bundleCompression,
      autoSnapshotJjWorkingCopy:
          autoSnapshotJjWorkingCopy ?? this.autoSnapshotJjWorkingCopy,
      casDeduplicateSamples:
          casDeduplicateSamples ?? this.casDeduplicateSamples,
      zeroExtractionMmapStreaming:
          zeroExtractionMmapStreaming ?? this.zeroExtractionMmapStreaming,
      defaultProjectDirectory:
          defaultProjectDirectory ?? this.defaultProjectDirectory,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
    'bundle_compression': bundleCompression,
    'auto_snapshot_jj_working_copy': autoSnapshotJjWorkingCopy,
    'cas_deduplicate_samples': casDeduplicateSamples,
    'zero_extraction_mmap_streaming': zeroExtractionMmapStreaming,
    'default_project_directory': defaultProjectDirectory,
  };

  factory WorkspaceAndFilePreferences.fromJson(Map<String, dynamic> json) {
    return WorkspaceAndFilePreferences(
      bundleCompression:
          json['bundle_compression'] as String? ?? 'Zstd Level 3 (Fast)',
      autoSnapshotJjWorkingCopy:
          json['auto_snapshot_jj_working_copy'] as bool? ?? true,
      casDeduplicateSamples: json['cas_deduplicate_samples'] as bool? ?? true,
      zeroExtractionMmapStreaming:
          json['zero_extraction_mmap_streaming'] as bool? ?? true,
      defaultProjectDirectory:
          json['default_project_directory'] as String? ?? '~/TonaProjects',
    );
  }
}
